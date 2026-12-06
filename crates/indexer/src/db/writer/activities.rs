//! Activity builder: derives per-owner position changes from parsed block data.
//!
//! Produces `TxActions` — one per transaction — containing protocol actions,
//! type/lock calls, and per-participant deltas (CKB, items, tags).

use crate::parser::registry::Network;
use anyhow::{anyhow, bail, Result};
use ckbadger_common::TokenBalance;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use ckbadger_store::types::{
    IdentityStandard, ItemDelta, ItemKind, LockCallEntry, ParticipantDelta, ParticipantId,
    ProtocolAction, TxActions, TypeCallEntry, TypeCode, TAG_CELLBASE, TAG_DAO, TAG_INPUT,
    TAG_LOCK_CALL, TAG_PROTOCOL, TAG_TYPE_CALL,
};

use crate::parser::dao::{DaoParser, DaoPhase};
use crate::parser::protocol_cell::CellProtocolFacts;
use crate::parser::{dotcell::DotCellNameData, udt::UdtParser};

/// Asset kind for single-lookup classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AssetKind {
    Udt,
    Dao,
    DidCkb,
    Spore,
    Cluster,
    MnftToken,
    Dotbit,
    BitCell,
    DotCell,
}

/// What the activity builder reads of a script, by its pair on the store's
/// network, through the one registry lookup (`PROTOCOL_REGISTRY.script_on`).
struct CodeHashes {
    network: Network,
}

impl CodeHashes {
    fn new(network: Network) -> Self {
        Self { network }
    }

    /// The asset a cell under this type script carries: its pair's, and for
    /// the one pair whose cells the type args tell apart, by `type_args` too.
    /// Only the asset-bearing protocols receive an AssetKind. `.bit Cell`,
    /// AccountCell, Spore, and the Web5 did:ckb contract are distinct
    /// protocol identities and must not share lifecycle calculations; every
    /// other registry protocol (mNFT issuer/class, all locks, the
    /// fiber/stablepp/utxoswap scripts, the `.cell` Account Lock, Sale Lock
    /// and Price cell) carries none. UDTs use UdtParser's shared classifier
    /// so activity, live sync and bulk sync cannot disagree about
    /// xUDT-compatible deployments.
    ///
    /// A cell under the did:ckb type script carries a did:ckb identity only
    /// when it is an item (`DidCkbParser::is_item_id`, the one decision the
    /// sync paths classify by: type args of 20 to 32 bytes). With other args
    /// it carries none: an ordinary cell, whose type script is a type call
    /// like any the builder does not recognise (lane "rvom harvest", P2d).
    fn classify(
        &self,
        code_hash: &[u8],
        hash_type: i16,
        type_args: Option<&[u8]>,
    ) -> Option<AssetKind> {
        use crate::parser::registry::{ProtocolScript, PROTOCOL_REGISTRY};
        let kind = match PROTOCOL_REGISTRY.protocol_on(self.network, code_hash, hash_type) {
            Some(ProtocolScript::Dao) => Some(AssetKind::Dao),
            Some(ProtocolScript::DidCkb) => type_args
                .is_some_and(crate::parser::DidCkbParser::is_item_id)
                .then_some(AssetKind::DidCkb),
            Some(ProtocolScript::SporeNft) => Some(AssetKind::Spore),
            Some(ProtocolScript::Cluster) => Some(AssetKind::Cluster),
            Some(ProtocolScript::MnftToken) => Some(AssetKind::MnftToken),
            Some(ProtocolScript::DotbitAccount) => Some(AssetKind::Dotbit),
            Some(ProtocolScript::BitCell) => Some(AssetKind::BitCell),
            Some(ProtocolScript::DotCellAccount) => Some(AssetKind::DotCell),
            _ => None,
        };
        kind.or_else(|| {
            UdtParser::is_udt_code_hash_bytes(self.network, code_hash, hash_type)
                .map(|_| AssetKind::Udt)
        })
    }

    /// A standard lock (access control only, no protocol semantics): a pair
    /// the registry's standard locks run on the store's network.
    fn is_standard_lock(&self, code_hash: &[u8], hash_type: i16) -> bool {
        crate::parser::registry::PROTOCOL_REGISTRY.is_standard_lock_on(
            self.network,
            code_hash,
            hash_type,
        )
    }
}

/// Input cell info needed for activity building.
#[derive(Clone, Copy)]
pub struct InputCellView<'a> {
    pub previous_tx_hash: &'a [u8],
    pub previous_output_index: u32,
    pub lock_script_hash: &'a [u8],
    pub lock_code_hash: &'a [u8],
    pub lock_hash_type: i16,
    pub lock_args: &'a [u8],
    pub capacity: i64,
    pub occupied_capacity: i64,
    pub type_code_hash: Option<&'a [u8]>,
    pub type_hash_type: Option<i16>,
    pub type_script_hash: Option<&'a [u8]>,
    pub type_args: Option<&'a [u8]>,
    /// The amount recorded for the cell when it was created, for a cell of a
    /// UDT pair whose data holds one. Read with `data_size` by the one
    /// function ([`consumed_udt_amount`]), never alone: none recorded is a
    /// cell that holds none only when its data is shorter than an amount.
    pub udt_amount: Option<u128>,
    /// The path's verdict on the consumed cell, as its creation recorded it
    /// (re-sync round C, rule 1): the id of the item it was
    /// (`CellProtocolFacts::item_id`), or `None`: no item protocol's cell, or
    /// one its creation's one read could not read (the unindexed-protocol
    /// marker). Bulk passes the id of the creation's facts, live the id its
    /// consume pass resolved from the item rows, the tx-pool mirror the id
    /// its read gives the consumed cell. The builder and every detector
    /// decide an input's item from this (and `dotcell`), never from data.
    pub item_id: Option<&'a [u8]>,
    /// The `.cell` name this input consumed, as it stood before the spend.
    /// Both sync paths must fill it — bulk from the cell's stored protocol
    /// facts, live from the identity entry the consume path just read — because
    /// an input cell reaches the activity builder without its data.
    pub dotcell: Option<&'a DotCellNameData>,
    /// The consumed cell's own data length. `data` is not the cell's data in
    /// every path (live and bulk pass a `.bit` account id or nothing), so a
    /// reader that needs the cell's data size reads it here: the Fiber
    /// funding-cell arbiter, identically for inputs and outputs, and the
    /// reading of a UDT cell's amount ([`consumed_udt_amount`]).
    pub data_size: i32,
    pub data: &'a [u8],
    pub is_dao_withdraw_request: bool,
    pub dao_compensation: Option<i64>,
}

/// Output cell info needed for activity building (borrowed from facts or ParsedCell).
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub struct OutputCellView<'a> {
    pub capacity: i64,
    pub lock_code_hash: &'a [u8],
    pub lock_hash_type: i16,
    pub lock_args: &'a [u8],
    pub lock_script_hash: &'a [u8],
    pub type_code_hash: Option<&'a [u8]>,
    pub type_hash_type: Option<i16>,
    pub type_args: Option<&'a [u8]>,
    pub type_script_hash: Option<&'a [u8]>,
    pub data_hash: &'a [u8],
    pub data_size: i32,
    pub data: &'a [u8],
    /// The path's verdict on this output (re-sync round C, rule 1): the facts
    /// the one protocol read (`parser::protocol_cell`) gave it, or `None`:
    /// no item protocol's cell, or one that read could not read (an ordinary
    /// cell). Bulk passes the cell's facts, live its writer's read, the
    /// tx-pool mirror its own. The builder and every detector decide an
    /// output's item from this, never from data.
    pub item: Option<&'a CellProtocolFacts>,
}

/// Transaction data needed for activity building.
pub struct TxView<'a> {
    pub tx_hash: &'a [u8],
    pub block_hash: &'a [u8],
    pub tx_index: i32,
    pub block_number: i64,
    pub timestamp: i64,
    pub is_cellbase: bool,
    /// The action string of the transaction's DAS `ActionData` witness
    /// (`DotbitParser::parse_das_action`), verbatim; `None` for a transaction
    /// that carries none. Every path that builds a `TxView` parses it from the
    /// same witnesses: live sync, bulk facts, and the tx-pool mirror.
    pub dotbit_action: Option<&'a str>,
    pub inputs: Vec<InputCellView<'a>>,
    pub outputs: Vec<OutputCellView<'a>>,
    /// The type script hashes of this transaction's outputs that are under
    /// an item protocol's type script and that the read refused (protocol
    /// infrastructure excluded): the set the freeze rule reads
    /// (`protocol_cell::freezes`). Both sync paths fill it from the verdicts
    /// their read already gave (empty, without an allocation, for a
    /// transaction with none); the tx-pool mirror fills it the same way from
    /// the verdicts of its own read of a pending transaction's outputs.
    pub unread_item_type_scripts: Vec<&'a [u8]>,
    /// The frozen items this transaction reads back with their consumed side
    /// (`protocol_cell::reads_back_with_consumed_side`, store layout 15):
    /// each one's frozen state is a consumed item of the transaction, held by
    /// its frozen holder, as if the unreadable cell it consumed had been
    /// readable and unchanged from that state. Both sync paths fill it (bulk
    /// from the freeze the sequencer recorded, live from the item's row);
    /// empty, without an allocation, for every other transaction. The tx-pool
    /// mirror fills it for a pending transaction as the live path does, from
    /// the item's row in the store it reads and the same rule
    /// (`ckbadger-api`'s `pool::resolve::frozen_rereads`).
    pub rereads: Vec<RereadView<'a>>,
}

/// A frozen item a transaction reads back with its consumed side, from its
/// frozen state (never from the unreadable cell the transaction consumes):
/// the item (its standard and id), for a `.cell` name its frozen name (the
/// classifier's consumed side; a name's holders are in its data), and the
/// frozen holder, the lock hash of its last readable cell (read only for an
/// item its cell's lock holds).
#[derive(Clone, Copy)]
pub struct RereadView<'a> {
    pub standard: crate::parser::protocol_cell::ItemStandard,
    pub id: &'a [u8],
    pub dotcell: Option<&'a DotCellNameData>,
    pub owner_lock_hash: &'a [u8],
}

/// The protocol id of the DAO actions the activity builder emits itself (DAO
/// lifecycle comes from cell accounting, not a detector) — the key of its
/// `docs/metadata/protocols.toml` entry.
pub const DAO_PROTOCOL: &str = "dao";

/// Detects protocol-level actions by analyzing cross-layer signals.
pub trait ProtocolDetector: Send + Sync {
    /// The protocol id this detector reports its actions under — the key of
    /// its `docs/metadata/protocols.toml` entry, where its display name lives.
    /// Every action `detect` returns must carry it.
    fn protocol(&self) -> &'static str;

    /// Batch-level pre-filter: returns false if no code_hash in the entire batch
    /// matches this detector. Called once per batch (not per TX).
    /// Default implementation returns true (opt-in optimization).
    fn might_apply_batch(
        &self,
        _lock_code_hashes: &std::collections::HashSet<[u8; 32]>,
        _type_code_hashes: &std::collections::HashSet<[u8; 32]>,
    ) -> bool {
        true // default: don't skip
    }

    /// Fast pre-filter: returns false if this detector definitely has no match for the tx.
    /// Called once per tx (not per owner). Implementations should check lock/type code_hashes
    /// without allocating or building data structures.
    fn might_apply(&self, tx: &TxView<'_>) -> bool;

    /// Detect protocol actions for one owner of `tx`.
    ///
    /// Returns `Err` when the transaction violates a protocol invariant the
    /// detector cannot honestly summarise — that halts the batch rather than
    /// silently dropping the action.
    fn detect(
        &self,
        tx: &TxView<'_>,
        owner_lock_hash: &[u8],
        accum: &OwnerAccum<'_>,
        item_deltas: &[ItemDelta],
        type_calls: &[TypeCallEntry],
        lock_calls: &[LockCallEntry],
    ) -> Result<Vec<ProtocolAction>>;

    /// Emission model of this detector, which decides whether its actions may
    /// be deduplicated across owners.
    ///
    /// `true` (default): `detect` summarises ONE tx-level event and re-derives
    /// the same action for every participating owner, so owner-duplicates must
    /// collapse into a single action.
    ///
    /// `false`: `detect` emits one action per on-chain cell that belongs to the
    /// queried owner. Those never duplicate across owners, and two distinct
    /// cells can carry byte-identical payloads — deduping by
    /// (protocol, action, metadata) would silently merge separate events.
    fn emits_tx_level_actions(&self) -> bool {
        true
    }

    /// Name the parties this transaction affects that may hold no cell in it.
    ///
    /// A protocol that writes a party's identity into cell data or script args
    /// (a `.cell` owner/manager, a cheque lock's receiver and sender) knows that
    /// party even when no cell of theirs appears. Default: names nobody.
    fn name_participants(&self, _tx: &TxView<'_>) -> Result<Vec<NamedParticipant>> {
        Ok(Vec::new())
    }
}

/// A party named by a 20-byte prefix and a party named by a whole lock hash
/// whose first 20 bytes the prefix is are one party
/// ([`ParticipantId::is_same_party`]), named by the whole hash (store layout
/// 15, lane "protocol drift", V): a `.cell` name of data layout 3 names its
/// owner and manager by a prefix, one of layout 4 by the whole lock hash, and
/// a frozen holder is named by the whole hash, so one holder can be named
/// both ways in one transaction. Their item deltas are summed per item and a
/// name that nets to zero is dropped (Layer 2 records position changes only:
/// a holder who gave a name up under one width and received it under the
/// other holds what they held), their roles joined. A prefix that begins two
/// named whole hashes would name two parties at once; that is an error
/// naming both (a 2^-160 event, as for two cell holders; guessing which one
/// is meant would be inventing data).
fn merge_prefix_parties_into_whole_hashes(
    named_by_id: &mut BTreeMap<ParticipantId, NamedParticipant>,
    tx_hash: &[u8],
) -> Result<()> {
    let prefixes: Vec<[u8; 20]> = named_by_id
        .keys()
        .filter_map(|id| match id {
            ParticipantId::LockPrefix(prefix) => Some(*prefix),
            ParticipantId::Lock(_) => None,
        })
        .collect();
    for prefix in prefixes {
        let prefix_id = ParticipantId::LockPrefix(prefix);
        let wholes: Vec<ParticipantId> = named_by_id
            .keys()
            .filter(|id| matches!(id, ParticipantId::Lock(_)) && id.is_same_party(&prefix_id))
            .copied()
            .collect();
        let whole = match wholes.as_slice() {
            [] => continue,
            [whole] => *whole,
            [first, second, ..] => bail!(
                "ambiguous participant prefix in tx 0x{}: the named prefix 0x{} begins {} named lock hashes (0x{}, 0x{})",
                hex::encode(tx_hash),
                hex::encode(prefix),
                wholes.len(),
                hex::encode(first.as_bytes()),
                hex::encode(second.as_bytes())
            ),
        };
        let Some(by_prefix) = named_by_id.remove(&prefix_id) else {
            continue;
        };
        let merged = named_by_id
            .get_mut(&whole)
            .expect("the whole hash was found among the named parties");
        merged.item_deltas.extend(by_prefix.item_deltas);
        merged.roles |= by_prefix.roles;
        net_named_item_deltas(merged);
    }
    Ok(())
}

/// One named party's item deltas summed per (kind, item): an item it gave up
/// and received in equal measure is no change and is dropped; otherwise the
/// net is kept in its own sign.
fn net_named_item_deltas(named: &mut NamedParticipant) {
    let mut net: Vec<(ItemKind, Vec<u8>, [ckbadger_common::TokenBalance; 2])> = Vec::new();
    for delta in named.item_deltas.drain(..) {
        let side = usize::from(delta.negative);
        match net
            .iter_mut()
            .find(|(kind, item, _)| *kind == delta.kind && *item == delta.item_id)
        {
            Some((_, _, sums)) => {
                sums[side] = sums[side]
                    .checked_add(&delta.magnitude)
                    .expect("a sum of item counts of one transaction fits 256 bits");
            }
            None => {
                let mut sums: [ckbadger_common::TokenBalance; 2] = Default::default();
                sums[side] = delta.magnitude;
                net.push((delta.kind, delta.item_id, sums));
            }
        }
    }
    for (kind, item_id, [received, given]) in net {
        if received == given {
            continue;
        }
        let (magnitude, negative) = if received > given {
            (
                received
                    .checked_sub(&given)
                    .expect("received exceeds given"),
                false,
            )
        } else {
            (
                given
                    .checked_sub(&received)
                    .expect("given exceeds received"),
                true,
            )
        };
        named.item_deltas.push(ItemDelta {
            item_id,
            kind,
            magnitude,
            negative,
        });
    }
}

/// A party a protocol names in transaction data, with what it did to their items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedParticipant {
    pub id: ParticipantId,
    pub item_deltas: Vec<ItemDelta>,
    pub roles: u8,
}

/// Whether a participant holds an input / output cell in this transaction.
///
/// What the row emitter needs to pick an `AddrTxValue` tx_type; it travels
/// beside `TxActions.participants`. The inputs' side is also kept in the row,
/// as the participant's [`TAG_INPUT`] bit, set from the same field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParticipantIo {
    pub has_inputs: bool,
    pub has_outputs: bool,
}

/// `TxActions` plus the per-participant IO flags the row emitter needs.
#[derive(Debug, Clone)]
pub struct BuiltTxActions {
    pub actions: TxActions,
    pub participant_io: Vec<ParticipantIo>,
}

/// Lets a test install extra detectors for the live and bulk write paths.
///
/// Phase 1a ships no production detector that names participants, so the only
/// way to exercise the named-party write paths end to end is to inject one.
/// Compiled only under `cfg(test)`; production assembles its detector list from
/// [`production_detectors`] alone.
#[cfg(test)]
pub(crate) mod test_detector_override {
    use super::ProtocolDetector;
    use std::sync::{Mutex, MutexGuard};

    type Factory = fn() -> Vec<Box<dyn ProtocolDetector>>;

    static FACTORY: Mutex<Option<Factory>> = Mutex::new(None);
    /// Held for the lifetime of a [`Guard`] so two tests never install at once.
    static SERIAL: Mutex<()> = Mutex::new(());

    pub(crate) struct Guard(#[allow(dead_code)] MutexGuard<'static, ()>);

    impl Drop for Guard {
        fn drop(&mut self) {
            *FACTORY.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    #[must_use = "the override is uninstalled when the guard drops"]
    pub(crate) fn install(factory: Factory) -> Guard {
        let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        *FACTORY.lock().unwrap_or_else(|e| e.into_inner()) = Some(factory);
        Guard(serial)
    }

    /// Take the same lock without installing anything.
    ///
    /// The override is process-wide, so a test that asserts on the *absence* of
    /// named participants must hold this for its duration — otherwise a
    /// concurrently installed override is visible to it and the assertion is a
    /// coin flip. Any in-crate test that drives a live write or a bulk build and
    /// asserts on participants or addr_txs rows needs one of the two guards.
    #[must_use = "the lock is released when the guard drops"]
    pub(crate) fn without_extra_detectors() -> Guard {
        let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        *FACTORY.lock().unwrap_or_else(|e| e.into_inner()) = None;
        Guard(serial)
    }

    pub(crate) fn extra_detectors() -> Vec<Box<dyn ProtocolDetector>> {
        match *FACTORY.lock().unwrap_or_else(|e| e.into_inner()) {
            Some(factory) => factory(),
            None => Vec::new(),
        }
    }
}

/// Detectors that exist only to drive the participant-model tests.
///
/// Phase 1a ships no production detector that names participants, so the live
/// and bulk write paths are exercised through an injected one. Kept beside the
/// builder (rather than in one test module) because `sync/batch.rs` and
/// `bulk_build/mod.rs` both need it.
#[cfg(test)]
pub(crate) mod test_detectors {
    use super::LockCallEntry;
    use super::{
        ItemDelta, NamedParticipant, OwnerAccum, ParticipantId, ProtocolAction, ProtocolDetector,
        Result, TxView, TypeCallEntry,
    };
    use ckbadger_store::types::{IdentityStandard, ItemKind};

    /// Names exactly one party, with one identity item delta.
    pub(crate) struct NamingDetector {
        pub(crate) id: ParticipantId,
        pub(crate) delta_negative: bool,
        pub(crate) roles: u8,
    }

    impl ProtocolDetector for NamingDetector {
        fn protocol(&self) -> &'static str {
            "test"
        }

        fn might_apply(&self, tx: &TxView<'_>) -> bool {
            !tx.is_cellbase
        }

        fn detect(
            &self,
            _tx: &TxView<'_>,
            _owner_lock_hash: &[u8],
            _accum: &OwnerAccum<'_>,
            _item_deltas: &[ItemDelta],
            _type_calls: &[TypeCallEntry],
            _lock_calls: &[LockCallEntry],
        ) -> Result<Vec<ProtocolAction>> {
            Ok(vec![ProtocolAction::new(
                "test",
                "named",
                serde_json::json!({}),
            )])
        }

        fn name_participants(&self, _tx: &TxView<'_>) -> Result<Vec<NamedParticipant>> {
            Ok(vec![NamedParticipant {
                id: self.id,
                item_deltas: vec![ItemDelta {
                    item_id: vec![0xEE; 20],
                    kind: ItemKind::Identity(IdentityStandard::DotCell),
                    magnitude: 1.into(),
                    negative: self.delta_negative,
                }],
                roles: self.roles,
            }])
        }
    }
}

/// Whether the activity builder recognises the type script (`code_hash`, `hash_type`, `type_args`)
/// of a cell as an asset's or a protocol's, through the one registry (`PROTOCOL_REGISTRY`, the same
/// lookup a protocol's pair is read by, and `UdtParser`'s pairs): `TxActions::recognized_type_codes`
/// holds exactly the pairs it recognises that ran (C7). The pair decides, but for a cell under the
/// did:ckb type script, recognised only when its type args are an item id (`CodeHashes::classify`).
/// The verify check of that list reads the one classification here.
pub(crate) fn is_recognized_type(
    network: Network,
    code_hash: &[u8],
    hash_type: i16,
    type_args: &[u8],
) -> bool {
    CodeHashes::new(network)
        .classify(code_hash, hash_type, Some(type_args))
        .is_some()
}

/// Build `TxActions` for all transactions in a block (no protocol detectors).
#[cfg(test)]
pub fn build_tx_actions_for_block_no_detectors(txs: &[TxView<'_>]) -> Result<Vec<TxActions>> {
    // The tests' transactions are mainnet's unless a test says otherwise.
    build_tx_actions_for_block(crate::parser::registry::Network::Mainnet, txs, &[])
}

/// `tx` with every cell locked by `code_hash` locked by it with `hash_type`
/// instead: a protocol lock's code hash under a pair the protocol does not
/// run (resync/protocol-pairs' tests).
#[cfg(test)]
pub(crate) fn with_lock_by<'a>(tx: &TxView<'a>, code_hash: &[u8], hash_type: i16) -> TxView<'a> {
    TxView {
        unread_item_type_scripts: Vec::new(),
        rereads: Vec::new(),
        tx_hash: tx.tx_hash,
        block_hash: tx.block_hash,
        tx_index: tx.tx_index,
        block_number: tx.block_number,
        timestamp: tx.timestamp,
        is_cellbase: tx.is_cellbase,
        dotbit_action: tx.dotbit_action,
        inputs: tx
            .inputs
            .iter()
            .map(|cell| {
                let mut cell = *cell;
                if cell.lock_code_hash == code_hash {
                    cell.lock_hash_type = hash_type;
                }
                cell
            })
            .collect(),
        outputs: tx
            .outputs
            .iter()
            .map(|cell| {
                let mut cell = *cell;
                if cell.lock_code_hash == code_hash {
                    cell.lock_hash_type = hash_type;
                }
                cell
            })
            .collect(),
    }
}

/// The resync/protocol-pairs check of one protocol lock: `tx` as built (the
/// registered pair) carries an action of `protocol`; the same transaction with
/// the lock's code hash under `data` carries none, and that lock stays a
/// called lock (`lock_calls`).
#[cfg(test)]
pub(crate) fn assert_protocol_runs_only_its_pair(
    tx: &TxView<'_>,
    detectors: &[Box<dyn ProtocolDetector>],
    code_hashes: &[&[u8]],
    protocol: &str,
) {
    let network = crate::parser::registry::Network::Mainnet;
    let registered =
        build_tx_actions_for_block(network, std::slice::from_ref(tx), detectors).unwrap();
    assert!(
        registered[0]
            .protocol_actions
            .iter()
            .any(|a| a.protocol == protocol),
        "the registered pair: a {protocol} action ({:?})",
        registered[0].protocol_actions
    );
    let mut other = with_lock_by(tx, code_hashes[0], 0);
    for code_hash in &code_hashes[1..] {
        other = with_lock_by(&other, code_hash, 0);
    }
    let actions = build_tx_actions_for_block(network, &[other], detectors).unwrap();
    assert!(
        !actions[0]
            .protocol_actions
            .iter()
            .any(|a| a.protocol == protocol),
        "by data, not {protocol}: {:?}",
        actions[0].protocol_actions
    );
    // The called locks are the registered pair's, that lock by data: a lock
    // that is not the protocol's is still a lock the transaction calls.
    let expected: Vec<(Vec<u8>, i16, Vec<u8>)> = registered[0]
        .lock_calls
        .iter()
        .map(|call| {
            let hash_type = if code_hashes.contains(&call.lock_code_hash.as_slice()) {
                0
            } else {
                call.lock_hash_type
            };
            (
                call.lock_code_hash.clone(),
                hash_type,
                call.lock_args.clone(),
            )
        })
        .collect();
    let called: Vec<(Vec<u8>, i16, Vec<u8>)> = actions[0]
        .lock_calls
        .iter()
        .map(|call| {
            (
                call.lock_code_hash.clone(),
                call.lock_hash_type,
                call.lock_args.clone(),
            )
        })
        .collect();
    let (mut called, mut expected) = (called, expected);
    called.sort();
    expected.sort();
    assert_eq!(called, expected, "by data, still called locks");
}

/// Build `TxActions` for all transactions in a block with protocol detectors,
/// on the store's `network` (the registry's pairs of that network).
pub fn build_tx_actions_for_block(
    network: Network,
    txs: &[TxView<'_>],
    detectors: &[Box<dyn ProtocolDetector>],
) -> Result<Vec<TxActions>> {
    Ok(build_tx_actions_for_block_with_io(network, txs, detectors)?
        .into_iter()
        .map(|b| b.actions)
        .collect())
}

/// Build `TxActions` for all transactions in a block, keeping each participant's
/// input/output presence beside it. The addr_txs row emitters take this form.
pub fn build_tx_actions_for_block_with_io(
    network: Network,
    txs: &[TxView<'_>],
    detectors: &[Box<dyn ProtocolDetector>],
) -> Result<Vec<BuiltTxActions>> {
    let hashes = CodeHashes::new(network);
    txs.iter()
        .map(|tx| build_tx_actions(tx, &hashes, detectors))
        .collect()
}

/// The protocol detectors production runs, for one network.
///
/// This is the ONLY place the production list exists. Live sync, bulk build and
/// the API's tx-pool mirror all take it from here, so a transaction is
/// interpreted identically no matter which path reaches it. Callers that
/// already know a batch's code hashes may narrow the returned list with
/// [`ProtocolDetector::might_apply_batch`]; that is a pre-filter over this
/// list, never a second definition of it.
pub fn production_detectors(network: Network) -> Vec<Box<dyn ProtocolDetector>> {
    vec![
        Box::new(super::rgbpp_detector::RgbppDetector::new(network)) as Box<dyn ProtocolDetector>,
        Box::new(super::fiber_detector::FiberDetector::new(network)),
        Box::new(super::stablepp_detector::StableppDetector::new(network)),
        Box::new(super::utxoswap_detector::UtxoSwapDetector::new(network)),
        Box::new(super::dotcell_detector::DotCellDetector::new(network)),
        Box::new(super::dotbit_detector::DotbitDetector::new(network)),
    ]
}

/// Build `TxActions` with the production detector list for `network`.
///
/// The entry point for callers that hold transactions but no batch-wide code
/// hash sets — notably the API's tx-pool mirror, which interprets one pool
/// transaction at a time.
pub fn build_tx_actions_with_production_detectors(
    txs: &[TxView<'_>],
    network: Network,
) -> Result<Vec<TxActions>> {
    build_tx_actions_for_block(network, txs, &production_detectors(network))
}

/// Same as [`build_tx_actions_with_production_detectors`], keeping each
/// participant's input/output presence so the caller can derive `addr_txs` rows
/// through [`super::participant_rows::addr_tx_rows`] — the derivation the
/// indexer's own write paths use.
pub fn build_tx_actions_with_production_detectors_with_io(
    txs: &[TxView<'_>],
    network: Network,
) -> Result<Vec<BuiltTxActions>> {
    build_tx_actions_for_block_with_io(network, txs, &production_detectors(network))
}

/// A party's tokens in one transaction: for each token (by type script
/// hash) what the party's consumed cells held of it and what its created
/// cells hold, and the order in which each side's cells first show a token.
///
/// It gives the STORED order of the party's token deltas, the chain's, stated
/// as its object and identity deltas are (`emit_object_item_deltas`,
/// `emit_identity_item_deltas`): the tokens that ARRIVED (more created than
/// consumed) first, in the order each first appears among the party's
/// created cells; then the tokens that DEPARTED, in the order each first
/// appears among its consumed cells. A token whose two sides are equal is no
/// delta. An arrived token has an amount above zero on the created side, so
/// a created cell shows it, and a departed one a consumed cell: every delta
/// has its place by its own side, and none by a hash.
///
/// It was a `HashMap` iterated as it lay, and each map of a process lies in
/// its own order: one transaction built twice stored a party's tokens in two
/// orders, so two syncs of one chain wrote different rows, and the bulk sync
/// and the live path agreed on such a row by chance.
///
/// What it costs, on the hot path of both syncs (every party of every
/// transaction): no allocation for a party with no token, as the empty map;
/// for a party's first token one allocation (the `Vec`), as the map's one.
/// A cell finds its token by comparing type script hashes through the `Vec`
/// (one or two comparisons of 32 bytes for a typical party) where the map
/// hashed the 32 bytes and probed. Each side's order is a list threaded
/// through the entries (the place of the next token the side showed), so
/// reading the deltas out walks two lists and sorts nothing. A party with
/// [`Self::INDEXED_FROM`] tokens or more in one transaction finds a token by
/// a hash index, built at that size: its cost per cell is the map's again,
/// and a transaction full of one party's distinct tokens stays linear.
///
/// The sums are the wide type ([`TokenBalance`], round 5). A party's side of
/// a token is a SUM of cell amounts, and a valid chain takes it above
/// `u128::MAX`: in owner mode the token scripts check no amount, so the
/// owner can mint two cells of `u128::MAX` to one lock. The sides were
/// `u128` with a checked add, and both sync paths stopped at such a
/// transaction for good ("udt input / output delta overflow"). A sum of cell
/// amounts cannot overflow 256 bits ([`TokenBalance::add_cell_amount`]), so
/// adding a cell returns nothing to check and no refusal is left here.
pub(crate) struct UdtDeltas<'a> {
    tokens: Vec<UdtDelta<'a>>,
    /// Per side ([`Side`]): the first and the last token the side's cells
    /// showed, as places in `tokens`; [`NO_TOKEN`] while it showed none.
    first: [u32; 2],
    last: [u32; 2],
    /// From [`Self::INDEXED_FROM`] tokens on: each token's place in `tokens`.
    index: Option<HashMap<&'a [u8], u32>>,
}

struct UdtDelta<'a> {
    type_script_hash: &'a [u8],
    /// Per side: the sum of the amounts of the party's cells of this token.
    amounts: [TokenBalance; 2],
    /// Per side: whether a cell of that side has shown this token, and the
    /// token the side showed for the first time after this one.
    shown: [bool; 2],
    next: [u32; 2],
}

/// No place in [`UdtDeltas`]'s `tokens`: the end of a side's list.
const NO_TOKEN: u32 = u32::MAX;

/// The two sides of a party's cells in a transaction.
#[derive(Clone, Copy)]
enum Side {
    Consumed = 0,
    Created = 1,
}

impl Default for UdtDeltas<'_> {
    fn default() -> Self {
        Self {
            tokens: Vec::new(),
            first: [NO_TOKEN; 2],
            last: [NO_TOKEN; 2],
            index: None,
        }
    }
}

impl<'a> UdtDeltas<'a> {
    /// The number of a party's tokens in one transaction from which a token
    /// is found by a hash index instead of by looking through them.
    const INDEXED_FROM: usize = 16;

    /// The token's place in `tokens`, made if this is its first cell.
    fn place(&mut self, type_script_hash: &'a [u8]) -> usize {
        let found = match &self.index {
            Some(index) => index.get(type_script_hash).map(|place| *place as usize),
            None => self
                .tokens
                .iter()
                .position(|token| token.type_script_hash == type_script_hash),
        };
        if let Some(place) = found {
            return place;
        }
        let place = self.tokens.len();
        self.tokens.push(UdtDelta {
            type_script_hash,
            amounts: [TokenBalance::zero(), TokenBalance::zero()],
            shown: [false; 2],
            next: [NO_TOKEN; 2],
        });
        if let Some(index) = &mut self.index {
            index.insert(type_script_hash, place as u32);
        } else if self.tokens.len() == Self::INDEXED_FROM {
            self.index = Some(
                self.tokens
                    .iter()
                    .enumerate()
                    .map(|(place, token)| (token.type_script_hash, place as u32))
                    .collect(),
            );
        }
        place
    }

    /// One more cell of the token on `side`, holding `amount` (the cell's
    /// own amount, a `u128`), added to the side's sum.
    fn add(&mut self, side: Side, type_script_hash: &'a [u8], amount: u128) {
        let place = self.place(type_script_hash);
        let side = side as usize;
        if !self.tokens[place].shown[side] {
            self.tokens[place].shown[side] = true;
            match self.last[side] {
                NO_TOKEN => self.first[side] = place as u32,
                last => self.tokens[last as usize].next[side] = place as u32,
            }
            self.last[side] = place as u32;
        }
        self.tokens[place].amounts[side].add_cell_amount(amount);
    }

    /// A consumed cell of the party holding `amount` of the token.
    fn consumed(&mut self, type_script_hash: &'a [u8], amount: u128) {
        self.add(Side::Consumed, type_script_hash, amount)
    }

    /// A created cell of the party holding `amount` of the token.
    fn created(&mut self, type_script_hash: &'a [u8], amount: u128) {
        self.add(Side::Created, type_script_hash, amount)
    }

    /// The tokens `side`'s cells showed, in the order of each one's first
    /// cell on that side.
    fn shown_by(&self, side: Side) -> impl Iterator<Item = &UdtDelta<'a>> + '_ {
        let side = side as usize;
        let mut next = self.first[side];
        std::iter::from_fn(move || {
            // `NO_TOKEN` is no place in `tokens`: the list ends
            let token = self.tokens.get(next as usize)?;
            next = token.next[side];
            Some(token)
        })
    }

    /// The party's token deltas, pushed in their stored order: the arrived
    /// as its created cells first show them, then the departed as its
    /// consumed cells do. A delta is the difference of the two sides, the
    /// larger less the smaller, in the wide type: exact whatever the sides
    /// hold.
    fn push_item_deltas(&self, item_deltas: &mut Vec<ItemDelta>) {
        for token in self.shown_by(Side::Created) {
            let [consumed, created] = &token.amounts;
            if created > consumed {
                item_deltas.push(ItemDelta {
                    item_id: token.type_script_hash.to_vec(),
                    kind: ItemKind::Token,
                    magnitude: created
                        .checked_sub(consumed)
                        .expect("the created side is the larger"),
                    negative: false,
                });
            }
        }
        for token in self.shown_by(Side::Consumed) {
            let [consumed, created] = &token.amounts;
            if consumed > created {
                item_deltas.push(ItemDelta {
                    item_id: token.type_script_hash.to_vec(),
                    kind: ItemKind::Token,
                    magnitude: consumed
                        .checked_sub(created)
                        .expect("the consumed side is the larger"),
                    negative: true,
                });
            }
        }
    }
}

/// Accumulator for per-owner position within one transaction.
///
/// Public because it appears in [`ProtocolDetector::detect`]; its fields stay
/// crate-private, so only the activity builder can construct or mutate one.
#[derive(Default)]
pub struct OwnerAccum<'a> {
    pub(crate) lock_code_hash: Option<&'a [u8]>,
    pub(crate) lock_hash_type: Option<i16>,
    pub(crate) lock_args: Option<&'a [u8]>,
    pub(crate) input_capacity: i128,
    pub(crate) output_capacity: i128,
    /// This owner's lock is the lock of at least one input: it sent. Decided
    /// by the input being there, not by its capacity ([`TAG_INPUT`]).
    pub(crate) has_input: bool,
    /// This owner's lock is the lock of at least one output.
    pub(crate) has_output: bool,
    pub(crate) input_used: i64,
    pub(crate) output_used: i64,
    /// UDT: per token what this owner's consumed cells held and what its
    /// created cells hold (u128 amounts, per the sUDT/xUDT standard), in the
    /// order its cells show them; the signed net deltas are derived, in their
    /// stored order, at emit time ([`UdtDeltas`]).
    pub(crate) udt_deltas: UdtDeltas<'a>,
    /// DAO deposits (output cells with DAO type and data == 0x00..00)
    pub(crate) dao_deposits: Vec<i64>,
    /// DAO withdraw requests (output cells with DAO type and non-zero deposit block)
    pub(crate) dao_withdraw_requests: Vec<(i64, i64)>,
    /// DAO withdraw completes (input cells with DAO withdraw request consumed without DAO output)
    /// Each entry is (capacity, compensation).
    pub(crate) dao_withdraw_completes: Vec<(i64, i64)>,
    /// Spore/DOB IDs seen as inputs
    pub(crate) spore_inputs: Vec<&'a [u8]>,
    /// Spore/DOB IDs seen as outputs
    pub(crate) spore_outputs: Vec<&'a [u8]>,
    /// mNFT IDs seen as inputs
    pub(crate) nft_inputs: Vec<&'a [u8]>,
    /// mNFT IDs seen as outputs
    pub(crate) nft_outputs: Vec<&'a [u8]>,
    /// DotBit IDs seen as inputs
    pub(crate) dotbit_inputs: Vec<Vec<u8>>,
    /// DotBit IDs seen as outputs
    pub(crate) dotbit_outputs: Vec<Vec<u8>>,
    /// `.bit Cell` identity IDs seen as inputs
    pub(crate) bit_cell_inputs: Vec<Vec<u8>>,
    /// `.bit Cell` identity IDs seen as outputs
    pub(crate) bit_cell_outputs: Vec<Vec<u8>>,
    /// did:ckb IDs seen as inputs
    pub(crate) did_ckb_inputs: Vec<&'a [u8]>,
    /// did:ckb IDs seen as outputs
    pub(crate) did_ckb_outputs: Vec<&'a [u8]>,
    /// Distinct script code_hashes involved (lock + type)
    pub(crate) involved_scripts: BTreeSet<&'a [u8]>,
    /// Whether any cell for this owner has a type script
    pub(crate) has_type_script: bool,
    /// Unrecognized type script instances keyed by (code_hash, hash_type, args)
    pub(crate) unrecognized_type_calls: BTreeSet<(&'a [u8], i16, &'a [u8])>,
    /// The type script codes the classifier recognises that ran on this owner's cells, by
    /// (code_hash, hash_type): the transaction's `recognized_type_codes` are their union.
    pub(crate) recognized_type_codes: BTreeSet<(&'a [u8], i16)>,
    /// Non-standard lock scripts seen on output cells in this tx, keyed by (code_hash, hash_type, args)
    pub(crate) unrecognized_lock_calls: BTreeSet<(&'a [u8], i16, &'a [u8])>,
}

fn record_owner_lock_script<'a>(
    accum: &mut OwnerAccum<'a>,
    lock_code_hash: &'a [u8],
    lock_hash_type: i16,
    lock_args: &'a [u8],
) -> Result<()> {
    match (accum.lock_code_hash, accum.lock_hash_type, accum.lock_args) {
        (Some(existing_code_hash), Some(existing_hash_type), Some(existing_args)) => {
            if existing_code_hash != lock_code_hash {
                bail!(
                    "owner lock_code_hash mismatch for same lock hash: existing=0x{}, new=0x{}",
                    hex::encode(existing_code_hash),
                    hex::encode(lock_code_hash)
                );
            }
            if existing_hash_type != lock_hash_type {
                bail!(
                    "owner lock_hash_type mismatch for same lock hash: existing={}, new={}, lock_code_hash=0x{}",
                    existing_hash_type,
                    lock_hash_type,
                    hex::encode(lock_code_hash)
                );
            }
            if existing_args != lock_args {
                bail!(
                    "owner lock_args mismatch for same lock hash: existing_len={}, new_len={}, lock_code_hash=0x{}",
                    existing_args.len(),
                    lock_args.len(),
                    hex::encode(lock_code_hash)
                );
            }
        }
        (None, None, None) => {
            accum.lock_code_hash = Some(lock_code_hash);
            accum.lock_hash_type = Some(lock_hash_type);
            accum.lock_args = Some(lock_args);
        }
        _ => bail!(
            "owner lock script state partially initialized: code_hash={}, hash_type={}, args={}",
            accum.lock_code_hash.is_some(),
            accum.lock_hash_type.is_some(),
            accum.lock_args.is_some()
        ),
    }
    Ok(())
}

fn build_tx_actions<'a>(
    tx: &TxView<'a>,
    hashes: &CodeHashes,
    detectors: &[Box<dyn ProtocolDetector>],
) -> Result<BuiltTxActions> {
    let mut owners: HashMap<&'a [u8], OwnerAccum<'a>> = HashMap::new();

    // Process inputs — lock_script_hash must always be exactly 32 bytes
    for (input_idx, input) in tx.inputs.iter().enumerate() {
        if input.lock_script_hash.len() != 32 {
            bail!(
                "input lock_script_hash has invalid length: len={}, expected=32, \
                 tx_hash={}, input_idx={}, block_number={}",
                input.lock_script_hash.len(),
                hex::encode(tx.tx_hash),
                input_idx,
                tx.block_number,
            );
        }
        let accum = owners.entry(input.lock_script_hash).or_default();
        record_owner_lock_script(
            accum,
            input.lock_code_hash,
            input.lock_hash_type,
            input.lock_args,
        )?;
        accum.involved_scripts.insert(input.lock_code_hash);
        accum.has_input = true;
        accum.input_capacity += input.capacity as i128;
        accum.input_used += input.occupied_capacity;

        if let Some(type_code_hash) = input.type_code_hash {
            accum.involved_scripts.insert(type_code_hash);
            classify_input(accum, tx, input_idx, input, type_code_hash, hashes)?;
        }
    }

    // Process outputs
    for (output_index, cell) in tx.outputs.iter().enumerate() {
        let accum = owners.entry(cell.lock_script_hash).or_default();
        record_owner_lock_script(
            accum,
            cell.lock_code_hash,
            cell.lock_hash_type,
            cell.lock_args,
        )?;
        accum.involved_scripts.insert(cell.lock_code_hash);
        accum.has_output = true;
        accum.output_capacity += cell.capacity as i128;

        // Compute occupied for output
        let type_args_len = if cell.type_code_hash.is_some() {
            Some(
                cell.type_args
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "missing type script args in block {}, tx {}, output {}",
                            tx.block_number,
                            hex::encode(tx.tx_hash),
                            output_index
                        )
                    })?
                    .len(),
            )
        } else {
            None
        };
        let occupied = super::cells::compute_occupied_capacity_shannons(
            cell.data_size as usize,
            cell.lock_args.len(),
            type_args_len,
        )?;
        accum.output_used += occupied;

        if let Some(type_code_hash) = cell.type_code_hash {
            accum.involved_scripts.insert(type_code_hash);
            classify_output(
                accum,
                type_code_hash,
                cell.type_hash_type,
                cell.type_script_hash,
                cell.type_args,
                cell.data,
                cell.item,
                hashes,
                cell.capacity,
            )?;
        }
    }

    // The frozen items read back with their consumed side (store layout 15):
    // the frozen holder gave the item up in this transaction, as the
    // consumed cell of the frozen state would show it. A holder who holds a
    // cell of the transaction is that participant (the item nets out where
    // they also receive it: an update); one who holds none is a party the
    // item's row names, with no CKB position (a named participant, below).
    let mut reread_holders: Vec<NamedParticipant> = Vec::new();
    for reread in &tx.rereads {
        // The holder's consumed list of the item's kind, and its delta.
        enum Consumed {
            Spore,
            Nft,
            Dotbit,
            BitCell,
        }
        use crate::parser::protocol_cell::ItemStandard;
        let id = reread.id;
        let (list, kind) = match reread.standard {
            ItemStandard::Spore | ItemStandard::Cluster => (Consumed::Spore, ItemKind::Object),
            ItemStandard::MnftToken => (Consumed::Nft, ItemKind::Object),
            ItemStandard::DotbitAccount => (
                Consumed::Dotbit,
                ItemKind::Identity(IdentityStandard::DotBit),
            ),
            ItemStandard::BitCell => (
                Consumed::BitCell,
                ItemKind::Identity(IdentityStandard::BitCell),
            ),
            // No item delta on either side: an m-NFT issuer or class is no
            // collected item; a `.cell` name's holders are its data's (the
            // classifier's consumed side); did:ckb items never freeze.
            ItemStandard::MnftIssuer
            | ItemStandard::MnftClass
            | ItemStandard::DotCellName
            | ItemStandard::DidCkb => continue,
        };
        match owners.get_mut(reread.owner_lock_hash) {
            Some(accum) => match list {
                Consumed::Spore => accum.spore_inputs.push(id),
                Consumed::Nft => accum.nft_inputs.push(id),
                Consumed::Dotbit => accum.dotbit_inputs.push(id.to_vec()),
                Consumed::BitCell => accum.bit_cell_inputs.push(id.to_vec()),
            },
            None => {
                let owner: [u8; 32] = reread.owner_lock_hash.try_into().map_err(|_| {
                    anyhow!(
                        "a frozen holder's lock hash is not 32 bytes: tx=0x{}",
                        hex::encode(tx.tx_hash)
                    )
                })?;
                reread_holders.push(NamedParticipant {
                    id: ParticipantId::Lock(owner),
                    item_deltas: vec![ItemDelta {
                        item_id: id.to_vec(),
                        kind,
                        magnitude: 1.into(),
                        negative: true,
                    }],
                    roles: 0,
                });
            }
        }
    }

    // Detect non-standard output locks and record as lock_calls for sending owners
    for cell in &tx.outputs {
        if !hashes.is_standard_lock(cell.lock_code_hash, cell.lock_hash_type) {
            // Record on all owners who are sending CKB (input_capacity > 0)
            // and who are NOT the output cell's owner
            for (lock_hash, accum) in owners.iter_mut() {
                if *lock_hash != cell.lock_script_hash && accum.input_capacity > 0 {
                    accum.unrecognized_lock_calls.insert((
                        cell.lock_code_hash,
                        cell.lock_hash_type,
                        cell.lock_args,
                    ));
                }
            }
        }
    }

    let mut owner_hashes: Vec<&[u8]> = owners.keys().copied().collect();
    owner_hashes.sort();

    // Pre-filter detectors once per tx (not per owner)
    let applicable_detectors: Vec<&dyn ProtocolDetector> = detectors
        .iter()
        .filter(|d| d.might_apply(tx))
        .map(|d| d.as_ref())
        .collect();

    // --- Named participants: parties the protocol points at, cell or no cell ---
    //
    // One party may be named more than once in the same tx (owner_to and
    // manager_to of the same name), so collapse by id first; then decide, per
    // named party, whether it IS one of the cell owners.
    let mut named_by_id: BTreeMap<ParticipantId, NamedParticipant> = BTreeMap::new();
    let mut name = |n: NamedParticipant| {
        let e = named_by_id.entry(n.id).or_insert_with(|| NamedParticipant {
            id: n.id,
            item_deltas: Vec::new(),
            roles: 0,
        });
        e.item_deltas.extend(n.item_deltas);
        e.roles |= n.roles;
    };
    for detector in &applicable_detectors {
        for n in detector.name_participants(tx)? {
            name(n);
        }
    }
    for n in reread_holders {
        name(n);
    }
    merge_prefix_parties_into_whole_hashes(&mut named_by_id, tx.tx_hash)?;
    let mut attached: HashMap<&'a [u8], NamedParticipant> = HashMap::new();
    let mut standalone: Vec<NamedParticipant> = Vec::new();
    for (id, n) in named_by_id {
        let matches: Vec<&'a [u8]> = match id {
            ParticipantId::Lock(h) => owners.keys().filter(|k| ***k == h[..]).copied().collect(),
            ParticipantId::LockPrefix(p) => owners
                .keys()
                .filter(|k| k[..20] == p[..])
                .copied()
                .collect(),
        };
        match matches.len() {
            // Nobody in the tx holds this lock: a full participant whose CKB
            // position happens to be exactly zero.
            0 => standalone.push(n),
            // Exactly one cell owner shares this identity — it IS that party.
            1 => {
                let e = attached
                    .entry(matches[0])
                    .or_insert_with(|| NamedParticipant {
                        id,
                        item_deltas: Vec::new(),
                        roles: 0,
                    });
                e.item_deltas.extend(n.item_deltas);
                e.roles |= n.roles;
            }
            _ => bail!(
                "ambiguous participant prefix in tx 0x{}: 0x{} matches {} lock participants (0x{}, 0x{})",
                hex::encode(tx.tx_hash),
                hex::encode(id.as_bytes()),
                matches.len(),
                hex::encode(matches[0]),
                hex::encode(matches[1])
            ),
        }
    }

    // --- Phase 1: Per-owner item deltas and DAO protocol actions ---
    // `all_protocol_actions` holds per-CELL DAO actions (deposit/withdraw_request/
    // withdraw_complete below) and must keep every legitimate repeat — one tx can
    // create/consume N cells with identical capacity for one lock, and each is a
    // distinct on-chain event. Detector-derived actions are collected separately
    // in `detector_protocol_actions` because those are emitted once per
    // participating OWNER for the same tx-level event and must be deduped before
    // joining the final list (see the dedup call below).
    let mut all_protocol_actions: Vec<ProtocolAction> = Vec::new();
    let mut detector_protocol_actions: Vec<ProtocolAction> = Vec::new();
    let mut tx_type_calls: BTreeSet<(&[u8], i16, &[u8])> = BTreeSet::new();
    let mut tx_lock_calls: BTreeSet<(&[u8], i16, &[u8])> = BTreeSet::new();
    let mut tx_recognized_types: BTreeSet<(&[u8], i16)> = BTreeSet::new();
    let mut participants = Vec::with_capacity(owner_hashes.len());
    let mut participant_io: Vec<ParticipantIo> = Vec::with_capacity(owner_hashes.len());

    for lock_hash in &owner_hashes {
        let accum = owners
            .get(lock_hash)
            .expect("owner hash collected from owners map must exist");
        let ckb_delta = accum.output_capacity - accum.input_capacity;
        let used_delta = accum.output_used - accum.input_used;

        // Build item deltas
        let mut item_deltas: Vec<ItemDelta> = Vec::new();

        // UDT changes → ItemDelta (token), in the chain's order: the arrived
        // as this owner's created cells show them, then the departed as its
        // consumed cells do ([`UdtDeltas`]).
        accum.udt_deltas.push_item_deltas(&mut item_deltas);

        // Spore/DOB changes → ItemDelta (object, +1/-1)
        emit_object_item_deltas(&accum.spore_inputs, &accum.spore_outputs, &mut item_deltas);

        // mNFT changes → ItemDelta (object, +1/-1)
        emit_object_item_deltas(&accum.nft_inputs, &accum.nft_outputs, &mut item_deltas);

        // DotBit changes → ItemDelta (identity, +1/-1)
        emit_identity_item_deltas(
            IdentityStandard::DotBit,
            &accum.dotbit_inputs,
            &accum.dotbit_outputs,
            &mut item_deltas,
        );

        // `.bit Cell` changes → independent identity ItemDelta.
        emit_identity_item_deltas(
            IdentityStandard::BitCell,
            &accum.bit_cell_inputs,
            &accum.bit_cell_outputs,
            &mut item_deltas,
        );

        // did:ckb changes → ItemDelta (identity, +1/-1)
        emit_identity_item_deltas(
            IdentityStandard::DidCkb,
            &accum.did_ckb_inputs,
            &accum.did_ckb_outputs,
            &mut item_deltas,
        );

        // DAO → ProtocolAction (collected at TX level)
        let has_dao = !accum.dao_deposits.is_empty()
            || !accum.dao_withdraw_requests.is_empty()
            || !accum.dao_withdraw_completes.is_empty();

        for capacity in &accum.dao_deposits {
            all_protocol_actions.push(ProtocolAction::new(
                DAO_PROTOCOL,
                "deposit",
                serde_json::json!({
                    "capacity": *capacity,
                    "lockHash": hex::encode(lock_hash),
                }),
            ));
        }

        for (capacity, deposit_block) in &accum.dao_withdraw_requests {
            all_protocol_actions.push(ProtocolAction::new(
                DAO_PROTOCOL,
                "withdraw_request",
                serde_json::json!({
                    "capacity": *capacity,
                    "depositBlock": *deposit_block,
                    "lockHash": hex::encode(lock_hash),
                }),
            ));
        }

        for (capacity, compensation) in &accum.dao_withdraw_completes {
            all_protocol_actions.push(ProtocolAction::new(
                DAO_PROTOCOL,
                "withdraw_complete",
                serde_json::json!({
                    "capacity": *capacity,
                    "compensation": *compensation,
                    "lockHash": hex::encode(lock_hash),
                }),
            ));
        }

        // Collect type_calls and lock_calls for TX-level dedup
        for entry in &accum.unrecognized_type_calls {
            tx_type_calls.insert(*entry);
        }
        for entry in &accum.unrecognized_lock_calls {
            tx_lock_calls.insert(*entry);
        }
        tx_recognized_types.extend(accum.recognized_type_codes.iter().copied());

        // Per-owner type/lock call refs for detector compatibility
        let owner_type_calls: Vec<TypeCallEntry> = accum
            .unrecognized_type_calls
            .iter()
            .map(|(code_hash, hash_type, args)| TypeCallEntry {
                type_code_hash: code_hash.to_vec(),
                type_hash_type: *hash_type,
                type_args: args.to_vec(),
            })
            .collect();

        let owner_lock_calls: Vec<LockCallEntry> = accum
            .unrecognized_lock_calls
            .iter()
            .map(|(code_hash, hash_type, args)| LockCallEntry {
                lock_code_hash: code_hash.to_vec(),
                lock_hash_type: *hash_type,
                lock_args: args.to_vec(),
            })
            .collect();

        // Run detectors per-owner, collect at TX level. Tx-level detector output
        // goes into its own vec so the cross-owner dedup below never touches the
        // per-cell DAO actions pushed earlier in this loop — nor the per-cell
        // detector output, which is already one action per on-chain cell. A
        // detector that reports an invariant violation aborts the batch rather
        // than contributing a partial action set.
        for detector in &applicable_detectors {
            let detector_actions = detector.detect(
                tx,
                lock_hash,
                accum,
                &item_deltas,
                &owner_type_calls,
                &owner_lock_calls,
            )?;
            if let Some(foreign) = detector_actions
                .iter()
                .find(|action| action.protocol != detector.protocol())
            {
                bail!(
                    "protocol detector `{}` emitted an action under protocol `{}` (action `{}`): tx=0x{}",
                    detector.protocol(),
                    foreign.protocol,
                    foreign.action,
                    hex::encode(tx.tx_hash)
                );
            }
            if detector.emits_tx_level_actions() {
                detector_protocol_actions.extend(detector_actions);
            } else {
                all_protocol_actions.extend(detector_actions);
            }
        }

        // Compute tags bitmask
        let mut tags: u16 = item_kind_tags(&item_deltas);
        if has_dao {
            tags |= TAG_DAO;
        }
        if tx.is_cellbase {
            tags |= TAG_CELLBASE;
        }
        if !accum.unrecognized_type_calls.is_empty() {
            tags |= TAG_TYPE_CALL;
        }
        if !accum.unrecognized_lock_calls.is_empty() {
            tags |= TAG_LOCK_CALL;
        }
        // The senders bit: this lock holds at least one of the transaction's
        // inputs. The one place it is set, for live sync and bulk build alike.
        if accum.has_input {
            tags |= TAG_INPUT;
        }

        // A named party that IS this cell owner contributes its item deltas and
        // roles here rather than becoming a second participant for one person.
        let mut roles: u8 = 0;
        if let Some(n) = attached.get(*lock_hash) {
            item_deltas.extend(n.item_deltas.iter().cloned());
            roles |= n.roles;
            tags |= item_kind_tags(&n.item_deltas);
        }
        // A recognised type script ran on this owner's cells and moved none of its items (a
        // wallet merging its own token cells, an identity's cell rewritten in place): as for an
        // unrecognised one, a type script ran for this party that moved nothing it holds, so the
        // transaction is a script call, never a CKB transfer (resync/type-codes, C7).
        if !accum.recognized_type_codes.is_empty() && item_deltas.is_empty() && !has_dao {
            tags |= TAG_TYPE_CALL;
        }

        participants.push(ParticipantDelta {
            id: ParticipantId::lock(lock_hash)?,
            ckb_delta,
            used_delta,
            item_deltas,
            tags,
            roles,
        });
        // Which sides this participant had a cell on, by the cells being there
        // (the senders bit above is the inputs' side, from the same field).
        // Cellbase has no inputs, which reads as `has_inputs: false` on its
        // own.
        participant_io.push(ParticipantIo {
            has_inputs: accum.has_input,
            has_outputs: accum.has_output,
        });
    }

    // Parties nobody in the tx shares a lock with: zero CKB position, their own
    // row. Their tags come from their item deltas alone.
    for n in standalone {
        let mut tags = item_kind_tags(&n.item_deltas);
        if tx.is_cellbase {
            tags |= TAG_CELLBASE;
        }
        participants.push(ParticipantDelta {
            id: n.id,
            ckb_delta: 0,
            used_delta: 0,
            item_deltas: n.item_deltas,
            tags,
            roles: n.roles,
        });
        participant_io.push(ParticipantIo {
            has_inputs: false,
            has_outputs: false,
        });
    }

    // `participants` and `participant_io` are two views of one list and must stay
    // index-aligned: sort them together. For Lock-only txs this is the same order
    // `owner_hashes.sort()` already produced, so existing output is unchanged.
    {
        let mut order: Vec<usize> = (0..participants.len()).collect();
        order.sort_by_key(|i| participants[*i].id);
        let mut sorted_participants = Vec::with_capacity(participants.len());
        let mut sorted_io = Vec::with_capacity(participant_io.len());
        for i in order {
            sorted_participants.push(participants[i].clone());
            sorted_io.push(participant_io[i]);
        }
        participants = sorted_participants;
        participant_io = sorted_io;
    }

    // Deduplicate tx-level detector output only: those detectors re-derive one
    // tx-level event per participating owner (stablepp/fiber/rgbpp), so
    // owner-duplicates must collapse to one. `all_protocol_actions` is NOT
    // deduped — it holds per-cell actions (DAO deposits/withdrawals, and
    // detectors that report `emits_tx_level_actions() == false` such as
    // utxoswap intents). Those are emitted once per cell and legitimately
    // repeat: one tx creating six equal-capacity DAO deposits for one lock must
    // keep all six `dao:deposit` actions, and a batch settle consuming five
    // intent cells with byte-identical payloads is five settlements.
    dedup_protocol_actions(&mut detector_protocol_actions);
    all_protocol_actions.extend(detector_protocol_actions);

    // If any protocol_actions exist, set TAG_PROTOCOL on all participants
    if !all_protocol_actions.is_empty() {
        for p in &mut participants {
            p.tags |= TAG_PROTOCOL;
        }
    }

    // Build TX-level deduped type_calls and lock_calls
    let type_calls: Vec<TypeCallEntry> = tx_type_calls
        .iter()
        .map(|(code_hash, hash_type, args)| TypeCallEntry {
            type_code_hash: code_hash.to_vec(),
            type_hash_type: *hash_type,
            type_args: args.to_vec(),
        })
        .collect();

    let lock_calls: Vec<LockCallEntry> = tx_lock_calls
        .iter()
        .map(|(code_hash, hash_type, args)| LockCallEntry {
            lock_code_hash: code_hash.to_vec(),
            lock_hash_type: *hash_type,
            lock_args: args.to_vec(),
        })
        .collect();

    let recognized_type_codes = tx_recognized_types
        .into_iter()
        .map(|(code_hash, hash_type)| {
            Ok(TypeCode {
                code_hash: code_hash.try_into().map_err(|_| {
                    anyhow!(
                        "recognised type code hash of {} bytes in tx 0x{}",
                        code_hash.len(),
                        hex::encode(tx.tx_hash)
                    )
                })?,
                hash_type,
            })
        })
        .collect::<Result<Vec<_>>>()?;

    Ok(BuiltTxActions {
        actions: TxActions {
            recognized_type_codes,
            tx_hash: tx.tx_hash.to_vec(),
            block_hash: tx.block_hash.to_vec(),
            block_number: tx.block_number,
            tx_index: tx.tx_index,
            timestamp: tx.timestamp,
            is_cellbase: tx.is_cellbase,
            protocol_actions: all_protocol_actions,
            type_calls,
            lock_calls,
            participants,
        },
        participant_io,
    })
}

/// Deduplicate protocol actions by (protocol, action, metadata_raw).
///
/// Callers must only pass detector-derived actions here (see `build_tx_actions`):
/// a detector re-derives the same tx-level event once per participating owner,
/// so owner-duplicates need collapsing. Per-cell DAO actions (deposit/
/// withdraw_request/withdraw_complete) must never pass through this function —
/// they are emitted once per cell and legitimately repeat within one tx.
fn dedup_protocol_actions(actions: &mut Vec<ProtocolAction>) {
    let mut seen = HashSet::new();
    actions.retain(|a| {
        let key = (
            a.protocol.clone(),
            a.action.clone(),
            a.metadata.raw().to_string(),
        );
        seen.insert(key)
    });
}

/// The amount a consumed UDT cell held, as the activity builder and its
/// detectors read it; `None` for a cell that held none. Only for an input
/// whose type pair is a UDT pair (`UdtParser::is_udt_code_hash_bytes`).
///
/// A consumed cell reaches the builder without its data on both sync paths.
/// What it brings is the amount recorded when it was created (`udt_amount`)
/// and its data length (`data_size`); the API's pool mirror, the third caller
/// of the builder, hands over the same two, read by the same rule from the
/// node's copy of the cell. The reading is the one rule's
/// ([`UdtParser::recorded_amount`]); its refusal, an amount the indexer lost,
/// is an error here that names the cell, of one type on every path
/// ([`LostUdtAmountAt`](crate::parser::udt::LostUdtAmountAt)). The builder
/// does not say what the loss means: its caller's path does.
///
/// - The bulk sync ends with it: the amount came from the build's own
///   in-memory facts, so the defect is the running build's.
/// - The live batch turns it into the rebuild-required stop
///   (`super::lost_stored_udt_amount`): the amount came from a stored
///   payload, which no retry and no restart repairs. The batch commits
///   nothing and is not retried, the indexer exits 78, and the supervisor
///   does not start it again.
/// - The pool mirror records the pending transaction as failed, with the
///   error's words.
///
/// On the path that has an amount this is one test of `udt_amount`; the data
/// size is read only when there is none, and the error is built apart.
#[inline]
pub(crate) fn consumed_udt_amount(
    tx: &TxView<'_>,
    input_index: usize,
    input: &InputCellView<'_>,
) -> Result<Option<u128>> {
    UdtParser::recorded_amount(input.udt_amount, input.data_size)
        .map_err(|lost| lost_consumed_udt_amount(lost, tx, input_index, input))
}

/// [`consumed_udt_amount`]'s error: the builder's place for a consumed cell
/// (the block, the transaction, the input, its out point and its data size).
#[cold]
fn lost_consumed_udt_amount(
    lost: crate::parser::udt::LostUdtAmount,
    tx: &TxView<'_>,
    input_index: usize,
    input: &InputCellView<'_>,
) -> anyhow::Error {
    anyhow::Error::new(lost.at(
        "activity builder: consumed UDT cell",
        (
            input.previous_tx_hash,
            i64::from(input.previous_output_index),
        ),
        format!(
            "block={}, tx_hash=0x{}, tx_index={}, input_index={}, prev_outpoint=0x{}:{}, \
             data_size={}",
            tx.block_number,
            hex::encode(tx.tx_hash),
            tx.tx_index,
            input_index,
            hex::encode(input.previous_tx_hash),
            input.previous_output_index,
            input.data_size
        ),
    ))
}

/// One typed input's part in its owner's position: `input`, the consumed
/// cell at `input_index` of `tx`, whose type script's code hash is
/// `type_code_hash`.
fn classify_input<'a>(
    accum: &mut OwnerAccum<'a>,
    tx: &TxView<'_>,
    input_index: usize,
    input: &InputCellView<'a>,
    type_code_hash: &'a [u8],
    hashes: &CodeHashes,
) -> Result<()> {
    let InputCellView {
        type_hash_type,
        type_script_hash,
        type_args,
        item_id,
        is_dao_withdraw_request,
        dao_compensation,
        capacity,
        ..
    } = *input;
    accum.has_type_script = true;
    let type_hash_type = type_hash_type.ok_or_else(|| {
        anyhow!(
            "a type script without a hash type: code_hash=0x{}",
            hex::encode(type_code_hash)
        )
    })?;
    let kind = hashes.classify(type_code_hash, type_hash_type, type_args);
    if kind.is_some() {
        record_recognized_type(accum, type_code_hash, type_hash_type);
    }
    match kind {
        Some(AssetKind::Udt) => {
            // The one reading of a consumed UDT cell (`consumed_udt_amount`):
            // its recorded amount; none for a cell too short to hold one,
            // which moves nothing of its owner's; an error naming the cell
            // for an amount the indexer lost. `classify` reads a pair as a
            // UDT from the amount rule's own test and nothing else
            // (`every_pair_the_builder_reads_as_a_udt_is_a_udt_pair_of_the_amount_rule`).
            let amount = consumed_udt_amount(tx, input_index, input)?;
            if let (Some(tsh), Some(amount)) = (type_script_hash, amount) {
                accum.udt_deltas.consumed(tsh, amount);
            }
        }
        Some(AssetKind::Dao) => {
            if is_dao_withdraw_request {
                let compensation = dao_compensation.ok_or_else(|| {
                    anyhow!(
                        "DAO withdraw-complete input has is_dao_withdraw_request=true but \
                         dao_compensation is None (pre-computation failed or missing)"
                    )
                })?;
                accum.dao_withdraw_completes.push((capacity, compensation));
            }
        }
        // An item protocol's input moves the item its creation was indexed
        // under (`item_id`, the path's verdict) and nothing when there was
        // none: a cell its creation's read could not read is an ordinary
        // cell (re-sync round C).
        Some(AssetKind::DidCkb) => accum.did_ckb_inputs.extend(item_id),
        Some(AssetKind::Spore | AssetKind::Cluster) => accum.spore_inputs.extend(item_id),
        Some(AssetKind::MnftToken) => accum.nft_inputs.extend(item_id),
        Some(AssetKind::Dotbit) => accum.dotbit_inputs.extend(item_id.map(<[u8]>::to_vec)),
        // `.cell` ownership lives in the cell's DATA, not in its lock: every
        // name cell carries the same Account Lock, so attributing the name to
        // the lock of the cell would credit the protocol's own lock for every
        // name. `DotCellDetector` names the real parties instead, so nothing
        // is collected per lock owner here.
        Some(AssetKind::DotCell) => {}
        Some(AssetKind::BitCell) => accum.bit_cell_inputs.extend(item_id.map(<[u8]>::to_vec)),
        None => {
            record_script_call(accum, type_code_hash, Some(type_hash_type), type_args)?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn classify_output<'a>(
    accum: &mut OwnerAccum<'a>,
    type_code_hash: &'a [u8],
    type_hash_type: Option<i16>,
    type_script_hash: Option<&'a [u8]>,
    type_args: Option<&'a [u8]>,
    cell_data: &'a [u8],
    item: Option<&'a CellProtocolFacts>,
    hashes: &CodeHashes,
    capacity: i64,
) -> Result<()> {
    accum.has_type_script = true;
    let type_hash_type = type_hash_type.ok_or_else(|| {
        anyhow!(
            "a type script without a hash type: code_hash=0x{}",
            hex::encode(type_code_hash)
        )
    })?;
    let kind = hashes.classify(type_code_hash, type_hash_type, type_args);
    if kind.is_some() {
        record_recognized_type(accum, type_code_hash, type_hash_type);
    }
    match kind {
        Some(AssetKind::Udt) => {
            if let Some(tsh) = type_script_hash {
                if let Some(amount) = UdtParser::parse_amount(cell_data) {
                    accum.udt_deltas.created(tsh, amount);
                }
            }
        }
        // The one rule (`DaoParser::phase`): a deposit, a withdrawal request,
        // or a cell in no DAO lifecycle (`DaoPhase::Unspendable`, data of
        // another length), which makes no DAO action: an ordinary output of
        // its lock under a recognised type script.
        Some(AssetKind::Dao) => match DaoParser::phase(cell_data) {
            DaoPhase::Deposit => accum.dao_deposits.push(capacity),
            DaoPhase::Withdrawing { deposit_block } => {
                let deposit_block_i64 = i64::try_from(deposit_block).map_err(|_| {
                    anyhow!(
                        "DAO deposit block number exceeds i64 range: deposit_block={}",
                        deposit_block
                    )
                })?;
                accum
                    .dao_withdraw_requests
                    .push((capacity, deposit_block_i64));
            }
            DaoPhase::Unspendable { .. } => {}
        },
        // An item protocol's output is the item the path's one read gave it
        // (`item`), and no item when that read could not read it: an
        // ordinary cell (re-sync round C). Facts of another protocol under
        // this pair are a caller's mistake (every path reads the cell it
        // hands over), an error.
        Some(AssetKind::DidCkb) => match item {
            Some(CellProtocolFacts::DidCkb(did)) => accum.did_ckb_outputs.push(&did.did_id),
            other => ensure_no_other_item(other, "did:ckb", type_code_hash)?,
        },
        Some(AssetKind::Spore) => match item {
            Some(CellProtocolFacts::Spore(spore)) => accum.spore_outputs.push(&spore.spore_id),
            other => ensure_no_other_item(other, "Spore", type_code_hash)?,
        },
        Some(AssetKind::Cluster) => match item {
            Some(CellProtocolFacts::Cluster(cluster)) => {
                accum.spore_outputs.push(&cluster.cluster_id)
            }
            other => ensure_no_other_item(other, "Cluster", type_code_hash)?,
        },
        Some(AssetKind::MnftToken) => match item {
            Some(CellProtocolFacts::MnftToken(token)) => accum.nft_outputs.push(&token.token_id),
            other => ensure_no_other_item(other, "m-NFT token", type_code_hash)?,
        },
        // The DAS root AccountCell and too-short data name no account: the
        // read gives them no facts.
        Some(AssetKind::Dotbit) => match item {
            Some(CellProtocolFacts::Dotbit(account)) => {
                accum.dotbit_outputs.push(account.account_id.to_vec())
            }
            other => ensure_no_other_item(other, ".bit AccountCell", type_code_hash)?,
        },
        Some(AssetKind::BitCell) => match item {
            Some(CellProtocolFacts::BitCell(bit_cell)) => {
                accum.bit_cell_outputs.push(bit_cell.identity_id.to_vec())
            }
            other => ensure_no_other_item(other, ".bit Cell", type_code_hash)?,
        },
        // See `classify_input`: `.cell` ownership is in the data, never in the
        // lock, so the name never becomes an item of the cell's lock owner.
        Some(AssetKind::DotCell) => {}
        None => {
            record_script_call(accum, type_code_hash, Some(type_hash_type), type_args)?;
        }
    }
    Ok(())
}

/// An output of an item protocol's pair handed over with no item (`None`,
/// an ordinary cell) is no item; one handed over with ANOTHER protocol's
/// facts is the caller's mistake: every path hands over the read of the cell
/// itself.
fn ensure_no_other_item(
    item: Option<&CellProtocolFacts>,
    protocol: &str,
    type_code_hash: &[u8],
) -> Result<()> {
    match item {
        None => Ok(()),
        Some(other) => bail!(
            "a {protocol} output carries another protocol's read: code_hash=0x{}, facts={other:?}",
            hex::encode(type_code_hash)
        ),
    }
}

/// A type script the classifier recognises by its pair ran on one of this owner's cells: its pair,
/// once (`TxActions::recognized_type_codes`). The hash type is the one `classify_input` /
/// `classify_output` required of every type script before classifying it (one rule, one error).
fn record_recognized_type<'a>(
    accum: &mut OwnerAccum<'a>,
    type_code_hash: &'a [u8],
    hash_type: i16,
) {
    accum
        .recognized_type_codes
        .insert((type_code_hash, hash_type));
}

fn record_script_call<'a>(
    accum: &mut OwnerAccum<'a>,
    type_code_hash: &'a [u8],
    type_hash_type: Option<i16>,
    type_args: Option<&'a [u8]>,
) -> Result<()> {
    let hash_type = type_hash_type.ok_or_else(|| {
        anyhow::anyhow!(
            "missing type_hash_type while recording script call: type_code_hash=0x{}",
            hex::encode(type_code_hash)
        )
    })?;
    let args = type_args.ok_or_else(|| {
        anyhow::anyhow!(
            "missing type_args while recording script call: type_code_hash=0x{}",
            hex::encode(type_code_hash)
        )
    })?;
    accum
        .unrecognized_type_calls
        .insert((type_code_hash, hash_type, args));
    Ok(())
}

/// Emit object ItemDeltas by comparing input vs output ID sets.
///
/// - Output-only IDs → delta +1 (arrived)
/// - Input-only IDs → delta -1 (departed)
/// - IDs in both → skipped (same owner, data change is Layer 3)
fn emit_object_item_deltas<T: AsRef<[u8]>>(
    inputs: &[T],
    outputs: &[T],
    item_deltas: &mut Vec<ItemDelta>,
) {
    // Output-only → +1
    for id in outputs {
        let id = id.as_ref();
        if !inputs.iter().any(|i| i.as_ref() == id) {
            item_deltas.push(ItemDelta {
                item_id: id.to_vec(),
                kind: ItemKind::Object,
                magnitude: 1.into(),
                negative: false,
            });
        }
    }
    // Input-only → -1
    for id in inputs {
        let id = id.as_ref();
        if !outputs.iter().any(|o| o.as_ref() == id) {
            item_deltas.push(ItemDelta {
                item_id: id.to_vec(),
                kind: ItemKind::Object,
                magnitude: 1.into(),
                negative: true,
            });
        }
    }
}

/// The tag bits a set of item deltas sets on its participant.
fn item_kind_tags(item_deltas: &[ItemDelta]) -> u16 {
    item_deltas.iter().fold(0, |tags, d| tags | d.kind.tag())
}

/// Emit identity ItemDeltas by comparing input vs output ID sets.
///
/// Same +1/-1 logic as objects. `standard` is the identity standard whose
/// cells produced these ids; it travels with every delta so a reader can link
/// the item without guessing from an id that several standards share a width
/// with.
fn emit_identity_item_deltas<T: AsRef<[u8]>>(
    standard: IdentityStandard,
    inputs: &[T],
    outputs: &[T],
    item_deltas: &mut Vec<ItemDelta>,
) {
    // Output-only → +1
    for id in outputs {
        let id = id.as_ref();
        if !inputs.iter().any(|i| i.as_ref() == id) {
            item_deltas.push(ItemDelta {
                item_id: id.to_vec(),
                kind: ItemKind::Identity(standard),
                magnitude: 1.into(),
                negative: false,
            });
        }
    }
    // Input-only → -1
    for id in inputs {
        let id = id.as_ref();
        if !outputs.iter().any(|o| o.as_ref() == id) {
            item_deltas.push(ItemDelta {
                item_id: id.to_vec(),
                kind: ItemKind::Identity(standard),
                magnitude: 1.into(),
                negative: true,
            });
        }
    }
}

/// Owned fixtures for the builder tests, shared with `participant_rows`.
///
/// They live outside one test module because the single row derivation is
/// proven equal to the old cell derivation over exactly these transactions.
#[cfg(test)]
pub(crate) mod test_fixtures {
    use super::{InputCellView, OutputCellView, TxView};

    /// Owned data for constructing test OutputCellView instances.
    /// A fixture's typed cell is under its code hash's registered pair (the
    /// registry's first pair with that code hash, on either network: a
    /// fixture may be either network's capture; `type` for a code hash the
    /// registry does not know), unless the fixture sets a hash type.
    pub(crate) fn registered_hash_type(code_hash: &[u8]) -> i16 {
        use crate::parser::registry::{Network, PROTOCOL_REGISTRY};
        PROTOCOL_REGISTRY
            .protocol_pairs_on(Network::Mainnet)
            .chain(PROTOCOL_REGISTRY.protocol_pairs_on(Network::Testnet))
            .filter(|((hash, _), _)| *hash == code_hash)
            .map(|((_, hash_type), _)| i16::from(hash_type))
            .min()
            .unwrap_or(1)
    }

    /// The verdict a sync path's one protocol read gives a fixture cell
    /// (`parser::protocol_cell::read_classified_cell`, no own-index witness):
    /// what a path hands the builder in `OutputCellView::item`. Read under
    /// the mainnet `.cell` namespace, then the testnet one (a fixture's name
    /// cell may be either network's capture).
    pub(crate) fn fixture_protocol_item(
        type_code_hash: Option<&[u8]>,
        type_hash_type: Option<i16>,
        type_args: Option<&[u8]>,
        type_script_hash: Option<&[u8]>,
        data: &[u8],
    ) -> Option<super::CellProtocolFacts> {
        use crate::parser::protocol_cell::{read_classified_cell, ProtocolCellBytes};
        let (type_code_hash, type_hash_type) = type_code_hash.zip(type_hash_type)?;
        let bytes = ProtocolCellBytes {
            type_code_hash,
            type_hash_type,
            type_args: type_args.unwrap_or_default(),
            type_script_hash: type_script_hash.unwrap_or(&[0; 32]),
            data,
        };
        [
            crate::parser::registry::Network::Mainnet,
            crate::parser::registry::Network::Testnet,
        ]
        .into_iter()
        .find_map(|network| read_classified_cell(bytes, network, None).into_item())
    }

    /// The id a sync path hands over for a fixture input that models an
    /// indexed item cell (`InputCellView::item_id`): what its creation was
    /// indexed under. Spore / Cluster / did:ckb / m-NFT token ids are their
    /// args; a `.bit` account or `.bit Cell` id comes from the fixture's data
    /// (an indexed 20-byte id, or the cell's real data), as the paths
    /// resolved it.
    pub(crate) fn fixture_input_item_id(
        type_code_hash: Option<&[u8]>,
        type_hash_type: Option<i16>,
        type_args: Option<&[u8]>,
        data: &[u8],
    ) -> Option<Vec<u8>> {
        let (code_hash, hash_type) = type_code_hash.zip(type_hash_type)?;
        let args = type_args.unwrap_or_default();
        // A fixture may be either network's capture.
        let kind = [
            crate::parser::registry::Network::Mainnet,
            crate::parser::registry::Network::Testnet,
        ]
        .into_iter()
        .find_map(|network| {
            super::CodeHashes::new(network).classify(code_hash, hash_type, type_args)
        })?;
        match kind {
            super::AssetKind::DidCkb
            | super::AssetKind::Spore
            | super::AssetKind::Cluster
            | super::AssetKind::MnftToken => (!args.is_empty()).then(|| args.to_vec()),
            super::AssetKind::Dotbit if data.len() == 20 && data.iter().any(|&byte| byte != 0) => {
                Some(data.to_vec())
            }
            super::AssetKind::Dotbit => crate::parser::protocol_cell::read_dotbit_account(
                data,
                &crate::parser::dotbit::DotbitWitnessBundle::default(),
            )
            .ok()
            .map(|account| account.account_id.to_vec()),
            super::AssetKind::BitCell => crate::parser::protocol_cell::read_bit_cell(args, data)
                .ok()
                .map(|bit_cell| bit_cell.identity_id.to_vec()),
            super::AssetKind::Udt | super::AssetKind::Dao | super::AssetKind::DotCell => None,
        }
    }

    pub(crate) struct OwnedOutput {
        pub(crate) lock_script_hash: Vec<u8>,
        pub(crate) lock_code_hash: Vec<u8>,
        pub(crate) lock_args: Vec<u8>,
        pub(crate) type_code_hash: Option<Vec<u8>>,
        pub(crate) type_hash_type: Option<i16>,
        pub(crate) type_script_hash: Option<Vec<u8>>,
        pub(crate) type_args: Option<Vec<u8>>,
        pub(crate) data: Vec<u8>,
        pub(crate) capacity: i64,
        /// The path's verdict, read on first view from the fields above.
        pub(crate) item: std::cell::OnceCell<Option<super::CellProtocolFacts>>,
    }

    impl OwnedOutput {
        pub(crate) fn view(&self) -> OutputCellView<'_> {
            let type_hash_type = self
                .type_hash_type
                .or_else(|| self.type_code_hash.as_deref().map(registered_hash_type));
            let item = self.item.get_or_init(|| {
                fixture_protocol_item(
                    self.type_code_hash.as_deref(),
                    type_hash_type,
                    self.type_args.as_deref(),
                    self.type_script_hash.as_deref(),
                    &self.data,
                )
            });
            OutputCellView {
                capacity: self.capacity,
                lock_code_hash: &self.lock_code_hash,
                lock_hash_type: 1,
                lock_args: &self.lock_args,
                lock_script_hash: &self.lock_script_hash,
                type_code_hash: self.type_code_hash.as_deref(),
                type_hash_type: self
                    .type_hash_type
                    .or_else(|| self.type_code_hash.as_deref().map(registered_hash_type)),
                type_args: self.type_args.as_deref(),
                type_script_hash: self.type_script_hash.as_deref(),
                data_hash: &[],
                data_size: self.data.len() as i32,
                data: &self.data,
                item: item.as_ref(),
            }
        }
    }

    pub(crate) fn make_output(
        lock_hash_byte: u8,
        capacity: i64,
        type_code_hash: Option<Vec<u8>>,
        type_script_hash: Option<Vec<u8>>,
        type_args: Option<Vec<u8>>,
        data: Vec<u8>,
    ) -> OwnedOutput {
        OwnedOutput {
            lock_script_hash: vec![lock_hash_byte; 32],
            lock_code_hash: vec![0x11; 32],
            lock_args: vec![0x22; 20],
            type_code_hash,
            type_hash_type: None,
            type_script_hash,
            type_args,
            data,
            capacity,
            item: std::cell::OnceCell::new(),
        }
    }

    /// Owned data for constructing test InputCellView instances.
    pub(crate) struct OwnedInput {
        pub(crate) dotcell: Option<super::DotCellNameData>,
        pub(crate) lock_script_hash: Vec<u8>,
        pub(crate) lock_code_hash: Vec<u8>,
        pub(crate) lock_args: Vec<u8>,
        pub(crate) type_code_hash: Option<Vec<u8>>,
        pub(crate) type_script_hash: Option<Vec<u8>>,
        pub(crate) type_args: Option<Vec<u8>>,
        pub(crate) udt_amount: Option<u128>,
        pub(crate) data: Vec<u8>,
        pub(crate) capacity: i64,
        pub(crate) occupied_capacity: i64,
        pub(crate) type_hash_type: Option<i16>,
        pub(crate) is_dao_withdraw_request: bool,
        pub(crate) dao_compensation: Option<i64>,
        /// The creation's verdict, on first view (see `fixture_input_item_id`).
        pub(crate) item_id: std::cell::OnceCell<Option<Vec<u8>>>,
    }

    impl OwnedInput {
        pub(crate) fn view(&self) -> InputCellView<'_> {
            let type_hash_type = self
                .type_hash_type
                .or_else(|| self.type_code_hash.as_deref().map(registered_hash_type));
            let item_id = self.item_id.get_or_init(|| {
                fixture_input_item_id(
                    self.type_code_hash.as_deref(),
                    type_hash_type,
                    self.type_args.as_deref(),
                    &self.data,
                )
            });
            InputCellView {
                previous_tx_hash: &[0u8; 32],
                previous_output_index: 0,
                lock_script_hash: &self.lock_script_hash,
                lock_code_hash: &self.lock_code_hash,
                lock_hash_type: 1,
                lock_args: &self.lock_args,
                capacity: self.capacity,
                occupied_capacity: self.occupied_capacity,
                type_code_hash: self.type_code_hash.as_deref(),
                type_hash_type: self
                    .type_hash_type
                    .or_else(|| self.type_code_hash.as_deref().map(registered_hash_type)),
                type_script_hash: self.type_script_hash.as_deref(),
                type_args: self.type_args.as_deref(),
                udt_amount: self.udt_amount,
                item_id: item_id.as_deref(),
                dotcell: self.dotcell.as_ref(),
                data_size: 0,
                data: &self.data,
                is_dao_withdraw_request: self.is_dao_withdraw_request,
                dao_compensation: self.dao_compensation,
            }
        }
    }

    pub(crate) fn make_input(lock_hash_byte: u8, capacity: i64, occupied: i64) -> OwnedInput {
        OwnedInput {
            dotcell: None,
            lock_script_hash: vec![lock_hash_byte; 32],
            lock_code_hash: vec![0x11; 32],
            lock_args: vec![0x22; 20],
            type_code_hash: None,
            type_script_hash: None,
            type_args: None,
            udt_amount: None,
            data: vec![],
            capacity,
            occupied_capacity: occupied,
            type_hash_type: None,
            is_dao_withdraw_request: false,
            dao_compensation: None,
            item_id: std::cell::OnceCell::new(),
        }
    }

    /// One owned transaction: the shapes the old cell-derived `addr_txs` writer
    /// had to get right — plain transfer, self-transfer, fan-out to several
    /// locks, and a cellbase (outputs only, no inputs).
    pub(crate) struct OwnedTx {
        pub(crate) name: &'static str,
        pub(crate) tx_hash: [u8; 32],
        pub(crate) is_cellbase: bool,
        pub(crate) inputs: Vec<OwnedInput>,
        pub(crate) outputs: Vec<OwnedOutput>,
    }

    impl OwnedTx {
        pub(crate) fn view(&self) -> TxView<'_> {
            TxView {
                unread_item_type_scripts: Vec::new(),
                rereads: Vec::new(),
                tx_hash: &self.tx_hash,
                block_hash: &[0xBB; 32],
                tx_index: 1,
                block_number: 7,
                timestamp: 0,
                is_cellbase: self.is_cellbase,
                dotbit_action: None,
                inputs: self.inputs.iter().map(|i| i.view()).collect(),
                outputs: self.outputs.iter().map(|o| o.view()).collect(),
            }
        }
    }

    pub(crate) fn legacy_fixture_txs() -> Vec<OwnedTx> {
        vec![
            OwnedTx {
                name: "1-in-1-out transfer between two locks",
                tx_hash: [0x01; 32],
                is_cellbase: false,
                inputs: vec![make_input(0x11, 100_000_000_000, 6_100_000_000)],
                outputs: vec![make_output(0x22, 99_900_000_000, None, None, None, vec![])],
            },
            OwnedTx {
                name: "self transfer (same lock on both sides)",
                tx_hash: [0x02; 32],
                is_cellbase: false,
                inputs: vec![make_input(0x11, 100_000_000_000, 6_100_000_000)],
                outputs: vec![make_output(0x11, 99_900_000_000, None, None, None, vec![])],
            },
            OwnedTx {
                name: "one payer, three payees",
                tx_hash: [0x03; 32],
                is_cellbase: false,
                inputs: vec![make_input(0x11, 300_000_000_000, 6_100_000_000)],
                outputs: vec![
                    make_output(0x22, 100_000_000_000, None, None, None, vec![]),
                    make_output(0x33, 100_000_000_000, None, None, None, vec![]),
                    make_output(0x44, 99_900_000_000, None, None, None, vec![]),
                ],
            },
            OwnedTx {
                name: "two payers merging into one payee",
                tx_hash: [0x04; 32],
                is_cellbase: false,
                inputs: vec![
                    make_input(0x11, 50_000_000_000, 6_100_000_000),
                    make_input(0x22, 50_000_000_000, 6_100_000_000),
                ],
                outputs: vec![make_output(0x33, 99_900_000_000, None, None, None, vec![])],
            },
            OwnedTx {
                name: "cellbase: outputs only",
                tx_hash: [0x05; 32],
                is_cellbase: true,
                inputs: vec![],
                outputs: vec![make_output(0x55, 106_500_000_000, None, None, None, vec![])],
            },
            OwnedTx {
                name: "same lock appearing on two outputs",
                tx_hash: [0x06; 32],
                is_cellbase: false,
                inputs: vec![make_input(0x11, 100_000_000_000, 6_100_000_000)],
                outputs: vec![
                    make_output(0x22, 40_000_000_000, None, None, None, vec![]),
                    make_output(0x22, 59_900_000_000, None, None, None, vec![]),
                ],
            },
        ]
    }
}

// Tests rewritten for TxActions/ItemDelta model.
#[cfg(test)]
#[allow(clippy::useless_vec)]
mod tests {
    use super::test_fixtures::*;
    use super::*;
    use ckbadger_store::types::{participant_roles, TAG_IDENTITY, TAG_OBJECT, TAG_TOKEN};

    /// Helper: find participant by lock_hash byte pattern in a TxActions.
    fn find_participant(actions: &TxActions, lock_byte: u8) -> &ParticipantDelta {
        actions
            .participants
            .iter()
            .find(|p| p.id == ParticipantId::Lock([lock_byte; 32]))
            .unwrap_or_else(|| panic!("participant 0x{:02x} not found", lock_byte))
    }

    #[test]
    fn test_build_tx_actions_preserves_participant_lock_hash() {
        let owner = 0xAA;
        let input = make_input(owner, 100_00000000, 61_00000000);

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x21; 32],
            block_hash: &[0xA1; 32],
            tx_index: 1,
            block_number: 1000,
            timestamp: 1_700_000_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![input.view()],
            outputs: vec![],
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        assert_eq!(actions_list.len(), 1);
        assert_eq!(actions_list[0].participants.len(), 1);
        assert_eq!(
            actions_list[0].participants[0].id,
            ParticipantId::Lock([owner; 32])
        );
    }

    #[test]
    fn test_build_tx_actions_sorts_participants_by_lock_hash() {
        let alice = 0xAA;
        let bob = 0xBB;
        let outputs = vec![
            make_output(alice, 100_00000000, None, None, None, vec![]),
            make_output(bob, 100_00000000, None, None, None, vec![]),
        ];

        let bob_input = make_input(bob, 200_00000000, 61_00000000);
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x22; 32],
            block_hash: &[0xA2; 32],
            tx_index: 1,
            block_number: 1001,
            timestamp: 1_700_000_010,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![bob_input.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        assert_eq!(actions_list.len(), 1);
        let hashes: Vec<Vec<u8>> = actions_list[0]
            .participants
            .iter()
            .map(|p| p.id.as_bytes().to_vec())
            .collect();
        assert_eq!(hashes, vec![vec![alice; 32], vec![bob; 32]]);
    }

    #[test]
    fn test_simple_ckb_transfer() {
        // Alice sends 100 CKB to Bob
        let alice = 0xAA;
        let bob = 0xBB;

        let outputs = vec![
            make_output(bob, 100_00000000, None, None, None, vec![]),
            make_output(alice, 200_00000000, None, None, None, vec![]),
        ];

        let alice_input_owned = make_input(alice, 300_00000000, 61_00000000);
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x01; 32],
            block_hash: &[0xA1; 32],
            tx_index: 1,
            block_number: 1000,
            timestamp: 1_700_000_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![alice_input_owned.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        assert_eq!(actions_list.len(), 1);
        let actions = &actions_list[0];
        assert_eq!(actions.participants.len(), 2);

        let alice_p = find_participant(actions, alice);
        assert_eq!(alice_p.ckb_delta, -100_00000000);
        assert!(!actions.is_cellbase);

        let bob_p = find_participant(actions, bob);
        assert_eq!(bob_p.ckb_delta, 100_00000000);
    }

    #[test]
    fn test_cellbase_reward() {
        let miner = 0xCC;
        let outputs = vec![make_output(miner, 5000_00000000, None, None, None, vec![])];

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x02; 32],
            block_hash: &[0xA2; 32],
            tx_index: 0,
            block_number: 500,
            timestamp: 1_700_000_000,
            is_cellbase: true,
            dotbit_action: None,
            inputs: vec![],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        assert_eq!(actions_list.len(), 1);
        let actions = &actions_list[0];
        assert!(actions.is_cellbase);
        assert_eq!(actions.participants.len(), 1);
        let miner_p = find_participant(actions, miner);
        assert_eq!(miner_p.ckb_delta, 5000_00000000);
        assert!(miner_p.tags & TAG_CELLBASE != 0);
    }

    #[test]
    fn test_used_delta_computed() {
        let alice = 0xAA;
        let outputs = vec![make_output(
            alice,
            100_00000000,
            None,
            None,
            None,
            vec![0u8; 100], // 100 bytes of data
        )];

        let alice_input_owned = make_input(alice, 100_00000000, 61_00000000);
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x03; 32],
            block_hash: &[0xA3; 32],
            tx_index: 1,
            block_number: 1000,
            timestamp: 1_700_000_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![alice_input_owned.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        assert_eq!(actions_list.len(), 1);
        let alice_p = find_participant(&actions_list[0], alice);
        assert_eq!(alice_p.ckb_delta, 0);
        // Output occupied = (8 + (32+1+20) + 0 + 100) * 100_000_000 = 16_100_000_000
        // used_delta = 16_100_000_000 - 6_100_000_000 = 10_000_000_000
        assert_eq!(alice_p.used_delta, 100_00000000);
    }

    #[test]
    fn test_three_party_participants() {
        let alice = 0xAA;
        let bob = 0xBB;
        let carol = 0xCC;

        let outputs = vec![
            make_output(bob, 100_00000000, None, None, None, vec![]),
            make_output(carol, 100_00000000, None, None, None, vec![]),
            make_output(alice, 100_00000000, None, None, None, vec![]),
        ];

        let alice_input_owned = make_input(alice, 300_00000000, 61_00000000);
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x04; 32],
            block_hash: &[0xA4; 32],
            tx_index: 1,
            block_number: 1000,
            timestamp: 1_700_000_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![alice_input_owned.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        assert_eq!(actions_list.len(), 1);
        assert_eq!(actions_list[0].participants.len(), 3);
    }

    #[test]
    fn test_multiple_txs_in_block() {
        let alice = 0xAA;
        let bob = 0xBB;

        let outputs1 = vec![make_output(alice, 500_00000000, None, None, None, vec![])];

        let tx1 = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x01; 32],
            block_hash: &[0xB1; 32],
            tx_index: 0,
            block_number: 100,
            timestamp: 1_700_000_000,
            is_cellbase: true,
            dotbit_action: None,
            inputs: vec![],
            outputs: outputs1.iter().map(|o| o.view()).collect(),
        };

        let outputs2 = vec![make_output(bob, 200_00000000, None, None, None, vec![])];

        let alice_input_owned = make_input(alice, 200_00000000, 61_00000000);
        let tx2 = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x02; 32],
            block_hash: &[0xB1; 32],
            tx_index: 1,
            block_number: 100,
            timestamp: 1_700_000_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![alice_input_owned.view()],
            outputs: outputs2.iter().map(|o| o.view()).collect(),
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx1, tx2]).unwrap();
        // One TxActions per transaction
        assert_eq!(actions_list.len(), 2);
        // First tx: cellbase with alice
        assert_eq!(actions_list[0].participants.len(), 1);
        // Second tx: alice + bob
        assert_eq!(actions_list[1].participants.len(), 2);
    }

    #[test]
    fn test_udt_token_transfer() {
        let alice = 0xAA;
        let bob = 0xBB;
        let sudt_code_hash = crate::rpc::parse_hex_to_bytes(crate::parser::udt::SUDT_CODE_HASH);
        let type_script_hash = vec![0xDD; 32];

        let mut alice_input = make_input(alice, 200_00000000, 61_00000000);
        alice_input.type_code_hash = Some(sudt_code_hash.clone());
        alice_input.type_script_hash = Some(type_script_hash.clone());
        alice_input.udt_amount = Some(5000);

        let outputs = vec![
            make_output(
                bob,
                142_00000000,
                Some(sudt_code_hash.clone()),
                Some(type_script_hash.clone()),
                Some(vec![0xEE; 20]),
                1000u128.to_le_bytes().to_vec(),
            ),
            make_output(
                alice,
                58_00000000,
                Some(sudt_code_hash),
                Some(type_script_hash.clone()),
                Some(vec![0xEE; 20]),
                4000u128.to_le_bytes().to_vec(),
            ),
        ];

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x05; 32],
            block_hash: &[0xA5; 32],
            tx_index: 1,
            block_number: 1000,
            timestamp: 1_700_000_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![alice_input.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        let actions = &actions_list[0];

        let alice_p = find_participant(actions, alice);
        assert!(alice_p.tags & TAG_TOKEN != 0);
        let alice_token = alice_p
            .item_deltas
            .iter()
            .find(|d| d.kind == ItemKind::Token)
            .expect("alice should have token item delta");
        assert_eq!(alice_token.magnitude, 1000);
        assert!(alice_token.negative);
        assert_eq!(alice_token.item_id, type_script_hash);

        let bob_p = find_participant(actions, bob);
        let bob_token = bob_p
            .item_deltas
            .iter()
            .find(|d| d.kind == ItemKind::Token)
            .expect("bob should have token item delta");
        assert_eq!(bob_token.magnitude, 1000);
        assert!(!bob_token.negative);
    }

    #[test]
    fn udt_item_delta_above_i128_max_is_not_wrapped() {
        // Regression: an activity-feed token delta for a valid sUDT amount > i128::MAX must
        // not wrap. The amount is the one on record, 0x00…704ea6403c0ca7 (LE) = 2.22e38: "seen
        // on testnet block 4743232" by the first fix for it (commit 78aa7d1f).
        // Under the old `delta: i128` / `amount as i128` code this stored a wrapped-negative
        // delta (~-1.18e38); now it must be magnitude = big, negative = false.
        let big: u128 = 222_044_604_925_031_325_468_940_491_728_862_838_784;
        let bob = 0xBB;
        let sudt_code_hash = crate::rpc::parse_hex_to_bytes(crate::parser::udt::SUDT_CODE_HASH);
        let type_script_hash = vec![0xDD; 32];

        // Plain (non-UDT) funding input; a single sUDT mint output of `big` to bob.
        let alice_input = make_input(0xAA, 300_00000000, 61_00000000);
        let outputs = vec![make_output(
            bob,
            142_00000000,
            Some(sudt_code_hash),
            Some(type_script_hash.clone()),
            Some(vec![0xEE; 20]),
            big.to_le_bytes().to_vec(),
        )];

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x06; 32],
            block_hash: &[0xA6; 32],
            tx_index: 1,
            block_number: 4_743_232,
            timestamp: 1_700_000_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![alice_input.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        let actions = &actions_list[0];
        let bob_p = find_participant(actions, bob);
        let bob_token = bob_p
            .item_deltas
            .iter()
            .find(|d| d.kind == ItemKind::Token)
            .expect("bob should have token item delta");
        assert_eq!(bob_token.magnitude, big);
        assert!(!bob_token.negative);
    }

    #[test]
    fn test_udt_token_transfer_uses_prefetched_input_amount_when_input_data_is_empty() {
        let alice = 0xAA;
        let bob = 0xBB;
        let sudt_code_hash = crate::rpc::parse_hex_to_bytes(crate::parser::udt::SUDT_CODE_HASH);
        let type_script_hash = vec![0xDD; 32];

        let mut alice_input = make_input(alice, 200_00000000, 61_00000000);
        alice_input.type_code_hash = Some(sudt_code_hash.clone());
        alice_input.type_script_hash = Some(type_script_hash.clone());
        alice_input.udt_amount = Some(5000);
        // Real sync path does not populate input raw data.
        alice_input.data = vec![];

        let outputs = vec![
            make_output(
                bob,
                142_00000000,
                Some(sudt_code_hash.clone()),
                Some(type_script_hash.clone()),
                Some(vec![0xEE; 20]),
                1000u128.to_le_bytes().to_vec(),
            ),
            make_output(
                alice,
                58_00000000,
                Some(sudt_code_hash),
                Some(type_script_hash.clone()),
                Some(vec![0xEE; 20]),
                4000u128.to_le_bytes().to_vec(),
            ),
        ];

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x06; 32],
            block_hash: &[0xA6; 32],
            tx_index: 1,
            block_number: 1000,
            timestamp: 1_700_000_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![alice_input.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        let alice_p = find_participant(&actions_list[0], alice);
        let alice_token = alice_p
            .item_deltas
            .iter()
            .find(|d| d.kind == ItemKind::Token)
            .expect("alice should have token item delta");
        assert_eq!(alice_token.magnitude, 1000);
        assert!(alice_token.negative);
    }

    #[test]
    fn test_no_actions_for_empty_block() {
        let actions_list = build_tx_actions_for_block_no_detectors(&[]).unwrap();
        assert!(actions_list.is_empty());
    }

    #[test]
    fn test_dotbit_output_falls_back_to_account_id_in_cell_data_when_type_args_empty() {
        let owner = 0xAA;
        let dotbit_code_hash =
            crate::rpc::parse_hex_to_bytes(crate::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID);
        let account_id = vec![0x5a; 20];

        let mut dotbit_data = vec![0x00; 32];
        dotbit_data.extend_from_slice(&account_id);

        let outputs = vec![make_output(
            owner,
            100_00000000,
            Some(dotbit_code_hash),
            Some(vec![0x11; 32]),
            Some(vec![]),
            dotbit_data,
        )];

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x07; 32],
            block_hash: &[0xA7; 32],
            tx_index: 0,
            block_number: 123,
            timestamp: 1_700_000_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        assert_eq!(actions_list.len(), 1);
        let owner_p = find_participant(&actions_list[0], owner);
        assert!(owner_p.tags & TAG_IDENTITY != 0);
        let identity_delta = owner_p
            .item_deltas
            .iter()
            .find(|d| d.kind == ItemKind::Identity(IdentityStandard::DotBit))
            .expect("dotbit identity item delta must carry the DotBit standard");
        assert_eq!(identity_delta.item_id, account_id);
        assert_eq!(identity_delta.magnitude, 1); // output-only = +1
        assert!(!identity_delta.negative);
    }

    fn dotbit_identity_deltas(actions: &TxActions, owner: u8) -> Vec<ItemDelta> {
        find_participant(actions, owner)
            .item_deltas
            .iter()
            .filter(|d| d.kind == ItemKind::Identity(IdentityStandard::DotBit))
            .cloned()
            .collect()
    }

    /// A real mainnet AccountCell as the same owner consumes and re-creates it
    /// (e.g. a records edit). Its type args are EMPTY; the id is only in
    /// `data[32..52]`. Live and bulk hand the consumed cell over with the id it
    /// was indexed under, so input −1 cancels output +1.
    #[test]
    fn test_dotbit_in_place_update_of_real_account_cell_nets_zero_identity_delta() {
        use crate::parser::dotbit::fixtures::{MAINNET_ACCOUNT_CELL_DATA, MAINNET_ACCOUNT_CELL_ID};
        let owner = 0xAA;
        let dotbit_code_hash =
            crate::rpc::parse_hex_to_bytes(crate::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID);
        let account_id = crate::rpc::parse_hex_to_bytes(MAINNET_ACCOUNT_CELL_ID);

        let mut input = make_input(owner, 216_00000000, 216_00000000);
        input.type_code_hash = Some(dotbit_code_hash.clone());
        input.type_hash_type = Some(1);
        input.type_args = Some(vec![]);
        input.type_script_hash = Some(vec![0x11; 32]);
        input.data = account_id.clone();

        let outputs = vec![make_output(
            owner,
            215_99994517,
            Some(dotbit_code_hash),
            Some(vec![0x11; 32]),
            Some(vec![]),
            crate::rpc::parse_hex_to_bytes(MAINNET_ACCOUNT_CELL_DATA),
        )];
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x91; 32],
            block_hash: &[0xA9; 32],
            tx_index: 0,
            block_number: 5_867_661,
            timestamp: 1_700_000_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![input.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        let identity_deltas = dotbit_identity_deltas(&actions_list[0], owner);
        assert!(
            identity_deltas.is_empty(),
            "in-place .bit update must net to no identity item delta, got {identity_deltas:?}"
        );
    }

    /// The DAS root AccountCell (all-zero id) is no identity on either side: a
    /// consumed root (handed over with no id) re-created as a root yields no
    /// identity delta at all.
    #[test]
    fn test_dotbit_root_account_cell_recreation_yields_no_identity_delta() {
        use crate::parser::dotbit::fixtures::MAINNET_ROOT_ACCOUNT_CELL_DATA;
        let owner = 0xAB;
        let dotbit_code_hash =
            crate::rpc::parse_hex_to_bytes(crate::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID);

        let mut input = make_input(owner, 300_00000000, 300_00000000);
        input.type_code_hash = Some(dotbit_code_hash.clone());
        input.type_hash_type = Some(1);
        input.type_args = Some(vec![]);
        input.type_script_hash = Some(vec![0x11; 32]);
        input.data = vec![];
        let outputs = vec![make_output(
            owner,
            300_00000000,
            Some(dotbit_code_hash),
            Some(vec![0x11; 32]),
            Some(vec![]),
            crate::rpc::parse_hex_to_bytes(MAINNET_ROOT_ACCOUNT_CELL_DATA),
        )];
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x92; 32],
            block_hash: &[0xAA; 32],
            tx_index: 0,
            block_number: 4_872_342,
            timestamp: 1_700_000_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![input.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        assert!(dotbit_identity_deltas(&actions_list[0], owner).is_empty());
    }

    #[test]
    fn test_bit_cell_changes_are_labeled_as_independent_identity() {
        let owner = 0xBB;
        let bit_cell_code_hash =
            crate::rpc::parse_hex_to_bytes(crate::parser::bit_cell::BIT_CELL_CODE_HASH_TESTNET);
        let identity_id = crate::rpc::parse_hex_to_bytes(
            "0x81d34cd1dfc27716073d1018a63712926d8e3ab36345847129d0cc4135d1ffd4",
        );
        let bit_cell_data = crate::rpc::parse_hex_to_bytes(
            "0x000000003c00000010000000240000002c000000a7d4860aaf1dc83daedf75d6022811d2c2ae250b1b46fc69000000000c00000032303234303530372e626974",
        );

        let outputs = vec![make_output(
            owner,
            100_00000000,
            Some(bit_cell_code_hash),
            Some(vec![0x22; 32]),
            Some(Vec::new()),
            bit_cell_data,
        )];

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x08; 32],
            block_hash: &[0xA8; 32],
            tx_index: 0,
            block_number: 124,
            timestamp: 1_700_000_100,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions_list =
            build_tx_actions_for_block(crate::parser::registry::Network::Testnet, &[tx], &[])
                .unwrap();
        assert_eq!(actions_list.len(), 1);
        let owner_p = find_participant(&actions_list[0], owner);
        assert!(owner_p.tags & TAG_IDENTITY != 0);
        let identity_delta = owner_p
            .item_deltas
            .iter()
            .find(|d| d.kind == ItemKind::Identity(IdentityStandard::BitCell))
            .expect(".bit Cell identity item delta must carry the BitCell standard");
        assert_eq!(identity_delta.item_id, identity_id);
        assert_eq!(identity_delta.magnitude, 1); // output-only = +1
        assert!(!identity_delta.negative);
    }

    #[test]
    fn test_did_ckb_changes_are_labeled_as_identity() {
        use crate::parser::test_helpers::real_did_ckb;

        let owner = 0xCD;
        let did_code_hash = crate::rpc::parse_hex_to_bytes(real_did_ckb::TYPE_CODE_HASH_TESTNET);
        // Item id = the full type-script args of the real audited testnet cell.
        let item_id = crate::rpc::parse_hex_to_bytes(real_did_ckb::CELL_32_ARGS);
        let did_data = crate::rpc::parse_hex_to_bytes(real_did_ckb::CELL_32_DATA);

        let outputs = vec![make_output(
            owner,
            350_00000000,
            Some(did_code_hash),
            Some(vec![0x33; 32]),
            Some(item_id.clone()),
            did_data,
        )];

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x09; 32],
            block_hash: &[0xA9; 32],
            tx_index: 0,
            block_number: 125,
            timestamp: 1_700_000_200,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions_list =
            build_tx_actions_for_block(crate::parser::registry::Network::Testnet, &[tx], &[])
                .unwrap();
        assert_eq!(actions_list.len(), 1);
        let owner_p = find_participant(&actions_list[0], owner);
        assert!(
            owner_p.tags & TAG_IDENTITY != 0,
            "did:ckb output must tag the participant as identity"
        );
        let identity_delta = owner_p
            .item_deltas
            .iter()
            .find(|d| d.kind == ItemKind::Identity(IdentityStandard::DidCkb))
            .expect("did:ckb identity item delta must carry the DidCkb standard");
        assert_eq!(identity_delta.item_id, item_id);
        assert_eq!(identity_delta.magnitude, 1); // output-only = +1
        assert!(!identity_delta.negative);
    }

    #[test]
    fn test_dao_withdraw_complete_produces_protocol_action() {
        let owner = 0xAA;
        let dao_code_hash = crate::rpc::parse_hex_to_bytes(crate::parser::dao::DAO_CODE_HASH);

        let mut dao_input = make_input(owner, 102_00000000, 102_00000000);
        dao_input.type_code_hash = Some(dao_code_hash);
        dao_input.is_dao_withdraw_request = true;
        dao_input.dao_compensation = Some(5_00000000);

        let outputs: Vec<OwnedOutput> = vec![];

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x09; 32],
            block_hash: &[0xA9; 32],
            tx_index: 1,
            block_number: 200,
            timestamp: 1_700_000_200,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![dao_input.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        assert_eq!(actions_list.len(), 1);
        let actions = &actions_list[0];
        let owner_p = find_participant(actions, owner);
        assert!(owner_p.tags & TAG_DAO != 0);
        // DAO withdraw_complete is now a TX-level protocol_action
        let dao_action = actions
            .protocol_actions
            .iter()
            .find(|a| a.protocol == "dao" && a.action == "withdraw_complete")
            .expect("should have dao withdraw_complete protocol action");
        let meta = dao_action.metadata_value().unwrap();
        assert_eq!(meta["capacity"], 102_00000000i64);
        assert_eq!(meta["compensation"], 5_00000000i64);
    }

    #[test]
    fn test_dao_deposit_multiplicity_preserved_for_repeated_identical_outputs() {
        // Regression: mainnet tx
        // 0x2ee6d00a2840ff050336bc1e412c7ca2f0d73c3669596006897d9525fa3c880a
        // (block 19841165) creates SIX identical nervos-dao deposit outputs for
        // one lock — same capacity, same lock hash. `dedup_protocol_actions`
        // used to run over the whole TX-level action list (including these
        // per-cell DAO actions) and collapsed the six legitimate deposits down
        // to one, silently depressing DailyActivityStats.dao_deposit_count and
        // contradicting the owner's ckbDelta (which reflects all six deposits
        // leaving the account).
        let dao_code_hash = crate::rpc::parse_hex_to_bytes(crate::parser::dao::DAO_CODE_HASH);
        let owner_lock_hash = crate::rpc::parse_hex_to_bytes(
            "0xb73b6ab39d79390c6de90a09c96b290c331baf1798ed6f97aed02590929734e8",
        );
        let tx_hash = crate::rpc::parse_hex_to_bytes(
            "0x2ee6d00a2840ff050336bc1e412c7ca2f0d73c3669596006897d9525fa3c880a",
        );
        let deposit_capacity: i64 = 12_001_863_105_591;

        let mut outputs: Vec<OwnedOutput> = Vec::new();
        for _ in 0..6 {
            let mut output = make_output(
                0xAA,
                deposit_capacity,
                Some(dao_code_hash.clone()),
                None,
                Some(vec![]),
                vec![0u8; 8], // 8 zero bytes: deposit_block == 0 => deposit
            );
            output.lock_script_hash = owner_lock_hash.clone();
            outputs.push(output);
        }

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &tx_hash,
            block_hash: &[0xD1; 32],
            tx_index: 1,
            block_number: 19_841_165,
            timestamp: 1_700_300_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        assert_eq!(actions_list.len(), 1);
        let actions = &actions_list[0];

        let deposit_actions: Vec<_> = actions
            .protocol_actions
            .iter()
            .filter(|a| a.protocol == "dao" && a.action == "deposit")
            .collect();
        assert_eq!(
            deposit_actions.len(),
            6,
            "six identical DAO deposit outputs for one owner must produce six \
             dao:deposit protocol actions, not be collapsed by dedup"
        );
        for action in &deposit_actions {
            let meta = action.metadata_value().unwrap();
            assert_eq!(meta["capacity"], deposit_capacity);
            assert_eq!(
                meta["lockHash"].as_str().unwrap(),
                hex::encode(&owner_lock_hash)
            );
        }
    }

    /// lane exactness, part B6: in one transaction where three locks take three kinds of Nervos DAO step, each
    /// action names the owner of the cell that took it (`lockHash`, the cell's lock hash): a
    /// deposit the output deposit cell's lock, a withdrawal request the output request cell's, a
    /// completed withdrawal the input request cell's. The route sends it in the action's metadata,
    /// so a page can say whose step each is.
    #[test]
    fn each_dao_action_names_the_owner_of_its_cell() {
        let dao_code_hash = crate::rpc::parse_hex_to_bytes(crate::parser::dao::DAO_CODE_HASH);
        let deposit = make_output(
            0xA1,
            300_00000000,
            Some(dao_code_hash.clone()),
            None,
            Some(vec![]),
            vec![0u8; 8],
        );
        let request = make_output(
            0xB2,
            250_00000000,
            Some(dao_code_hash.clone()),
            None,
            Some(vec![]),
            19_800_000u64.to_le_bytes().to_vec(),
        );
        let mut completed = make_input(0xC3, 100_00000000, 102_00000000);
        completed.type_code_hash = Some(dao_code_hash.clone());
        completed.type_args = Some(vec![]);
        completed.is_dao_withdraw_request = true;
        completed.dao_compensation = Some(1_50000000);
        let mut previous = make_input(0xB2, 250_00000000, 102_00000000);
        previous.type_code_hash = Some(dao_code_hash);
        previous.type_args = Some(vec![]);
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x6B; 32],
            block_hash: &[0xD1; 32],
            tx_index: 1,
            block_number: 19_900_000,
            timestamp: 1_700_300_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![completed.view(), previous.view()],
            outputs: vec![deposit.view(), request.view()],
        };
        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        let owners: Vec<(String, String)> = actions_list[0]
            .protocol_actions
            .iter()
            .filter(|a| a.protocol == "dao")
            .map(|a| {
                let meta = a.metadata_value().unwrap();
                (
                    a.action.clone(),
                    meta["lockHash"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        let mut owners = owners;
        owners.sort();
        assert_eq!(
            owners,
            vec![
                ("deposit".to_string(), hex::encode([0xA1u8; 32])),
                ("withdraw_complete".to_string(), hex::encode([0xC3u8; 32])),
                ("withdraw_request".to_string(), hex::encode([0xB2u8; 32])),
            ]
        );
    }

    /// Lane X7 (after lane B7's one rule): the builder reads a Nervos DAO
    /// output's phase by the one rule (`DaoParser::phase`). 8 zero bytes are a
    /// deposit and any other 8 bytes a withdrawal request naming its
    /// deposit's block, as before; a Nervos DAO output whose data is not 8
    /// bytes (0, 7, 9 or 16, the lengths a dev chain committed) is in no DAO
    /// lifecycle and makes no DAO action, beside a request or alone, and the
    /// transaction's other actions are as they are.
    #[test]
    fn a_dao_output_is_read_by_the_one_rule_and_one_of_another_length_makes_no_dao_action() {
        let dao_code_hash = crate::rpc::parse_hex_to_bytes(crate::parser::dao::DAO_CODE_HASH);
        let dao_output = |data: Vec<u8>| {
            make_output(
                0xA1,
                300_00000000,
                Some(dao_code_hash.clone()),
                None,
                Some(vec![]),
                data,
            )
        };
        let build = |output: &OwnedOutput| {
            build_tx_actions_for_block_no_detectors(&[TxView {
                unread_item_type_scripts: Vec::new(),
                rereads: Vec::new(),
                tx_hash: &[0x6C; 32],
                block_hash: &[0xD1; 32],
                tx_index: 1,
                block_number: 19_900_000,
                timestamp: 1_700_300_000,
                is_cellbase: false,
                dotbit_action: None,
                inputs: vec![],
                outputs: vec![
                    make_output(0xB2, 61_00000000, None, None, None, vec![]).view(),
                    output.view(),
                ],
            }])
        };
        let dao_actions = |output: &OwnedOutput| -> Vec<(String, serde_json::Value)> {
            build(output).unwrap()[0]
                .protocol_actions
                .iter()
                .filter(|a| a.protocol == "dao")
                .map(|a| (a.action.clone(), a.metadata_value().unwrap()))
                .collect()
        };

        let deposit = dao_actions(&dao_output(vec![0u8; 8]));
        assert_eq!(deposit.len(), 1);
        assert_eq!(deposit[0].0, "deposit");
        assert_eq!(deposit[0].1["capacity"], 300_00000000i64);
        let request = dao_actions(&dao_output(19_800_000u64.to_le_bytes().to_vec()));
        assert_eq!(request.len(), 1);
        assert_eq!(request[0].0, "withdraw_request");
        assert_eq!(request[0].1["depositBlock"], 19_800_000i64);

        for len in [0usize, 7, 9, 16] {
            assert!(
                dao_actions(&dao_output(vec![0u8; len])).is_empty(),
                "{len} bytes"
            );
            // Beside a request in one transaction: the request's action alone.
            let actions = build_tx_actions_for_block_no_detectors(&[TxView {
                unread_item_type_scripts: Vec::new(),
                rereads: Vec::new(),
                tx_hash: &[0x6D; 32],
                block_hash: &[0xD1; 32],
                tx_index: 1,
                block_number: 19_900_000,
                timestamp: 1_700_300_000,
                is_cellbase: false,
                dotbit_action: None,
                inputs: vec![],
                outputs: vec![
                    dao_output(19_800_000u64.to_le_bytes().to_vec()).view(),
                    dao_output(vec![0u8; len]).view(),
                ],
            }])
            .unwrap();
            let dao: Vec<&str> = actions[0]
                .protocol_actions
                .iter()
                .filter(|a| a.protocol == "dao")
                .map(|a| a.action.as_str())
                .collect();
            assert_eq!(dao, ["withdraw_request"], "{len} bytes");
        }
    }

    #[test]
    fn test_dao_withdraw_request_multiplicity_preserved_for_repeated_identical_outputs() {
        // Same legitimate-repeat shape as the deposit case above: a single tx
        // can create multiple withdraw-request cells with identical
        // capacity/deposit-block for one lock (e.g. splitting one big deposit
        // into several requests). Each is a distinct on-chain cell and must
        // produce its own protocol action.
        let dao_code_hash = crate::rpc::parse_hex_to_bytes(crate::parser::dao::DAO_CODE_HASH);
        let owner = 0xAA;
        let capacity: i64 = 12_001_863_105_591;
        let deposit_block: u64 = 19_800_000;

        let mut outputs: Vec<OwnedOutput> = Vec::new();
        for _ in 0..3 {
            outputs.push(make_output(
                owner,
                capacity,
                Some(dao_code_hash.clone()),
                None,
                Some(vec![]),
                deposit_block.to_le_bytes().to_vec(),
            ));
        }

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x51; 32],
            block_hash: &[0xD2; 32],
            tx_index: 1,
            block_number: 19_841_200,
            timestamp: 1_700_300_100,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        let actions = &actions_list[0];

        let requests: Vec<_> = actions
            .protocol_actions
            .iter()
            .filter(|a| a.protocol == "dao" && a.action == "withdraw_request")
            .collect();
        assert_eq!(
            requests.len(),
            3,
            "three identical DAO withdraw_request outputs for one owner must produce \
             three dao:withdraw_request protocol actions, not be collapsed by dedup"
        );
        for action in &requests {
            let meta = action.metadata_value().unwrap();
            assert_eq!(meta["capacity"], capacity);
            assert_eq!(meta["depositBlock"], deposit_block as i64);
        }
    }

    #[test]
    fn test_dao_withdraw_complete_multiplicity_preserved_for_repeated_identical_inputs() {
        // Same legitimate-repeat shape on the input side: a tx can complete
        // several withdraw-request cells with identical capacity/compensation
        // for one lock in a single transaction. Each consumed cell is a
        // distinct withdrawal and must produce its own protocol action.
        let dao_code_hash = crate::rpc::parse_hex_to_bytes(crate::parser::dao::DAO_CODE_HASH);
        let owner = 0xAA;
        let capacity: i64 = 12_001_863_105_591;
        let compensation: i64 = 5_00000000;

        let mut inputs: Vec<OwnedInput> = Vec::new();
        for _ in 0..4 {
            let mut input = make_input(owner, capacity, capacity);
            input.type_code_hash = Some(dao_code_hash.clone());
            input.is_dao_withdraw_request = true;
            input.dao_compensation = Some(compensation);
            inputs.push(input);
        }

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x52; 32],
            block_hash: &[0xD3; 32],
            tx_index: 1,
            block_number: 19_841_300,
            timestamp: 1_700_300_200,
            is_cellbase: false,
            dotbit_action: None,
            inputs: inputs.iter().map(|i| i.view()).collect(),
            outputs: vec![],
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        let actions = &actions_list[0];

        let completes: Vec<_> = actions
            .protocol_actions
            .iter()
            .filter(|a| a.protocol == "dao" && a.action == "withdraw_complete")
            .collect();
        assert_eq!(
            completes.len(),
            4,
            "four identical DAO withdraw_complete inputs for one owner must produce \
             four dao:withdraw_complete protocol actions, not be collapsed by dedup"
        );
        for action in &completes {
            let meta = action.metadata_value().unwrap();
            assert_eq!(meta["capacity"], capacity);
            assert_eq!(meta["compensation"], compensation);
        }
    }

    /// Every protocol id the activity builder can emit — each production
    /// detector's and the builder's own DAO id — has a display name in the
    /// bundled registry (`docs/metadata/protocols.toml`), so the API never
    /// meets an emitted id it cannot name.
    #[test]
    fn test_every_emitted_protocol_has_a_registry_display_name() {
        for network in [Network::Mainnet, Network::Testnet] {
            for detector in production_detectors(network) {
                assert!(
                    crate::parser::registry::protocol_display_name(detector.protocol()).is_some(),
                    "protocol `{}` ({network:?}) has no entry in docs/metadata/protocols.toml",
                    detector.protocol()
                );
            }
        }
        assert_eq!(
            crate::parser::registry::protocol_display_name(DAO_PROTOCOL),
            Some("Nervos DAO")
        );
        assert_eq!(
            crate::parser::registry::protocol_display_name("unlisted"),
            None
        );
    }

    /// A detector's actions carry its declared protocol id; one emitted under
    /// another id would escape the registry check above, so it halts the
    /// batch.
    #[test]
    fn test_detector_emitting_a_foreign_protocol_id_is_an_error() {
        struct MislabelledDetector;
        impl ProtocolDetector for MislabelledDetector {
            fn protocol(&self) -> &'static str {
                "fiber"
            }
            fn might_apply(&self, _tx: &TxView<'_>) -> bool {
                true
            }
            fn detect(
                &self,
                _tx: &TxView<'_>,
                _owner_lock_hash: &[u8],
                _accum: &OwnerAccum<'_>,
                _item_deltas: &[ItemDelta],
                _type_calls: &[TypeCallEntry],
                _lock_calls: &[LockCallEntry],
            ) -> anyhow::Result<Vec<ProtocolAction>> {
                Ok(vec![ProtocolAction::new(
                    "fibre",
                    "channel_open",
                    serde_json::json!({}),
                )])
            }
        }

        let outputs = [make_output(0xBB, 100_00000000, None, None, None, vec![])];
        let input = make_input(0xAA, 300_00000000, 61_00000000);
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x54; 32],
            block_hash: &[0xD5; 32],
            tx_index: 1,
            block_number: 3001,
            timestamp: 1_700_400_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![input.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };
        let detectors: Vec<Box<dyn ProtocolDetector>> = vec![Box::new(MislabelledDetector)];
        let err = build_tx_actions_for_block(
            crate::parser::registry::Network::Mainnet,
            &[tx],
            &detectors,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("`fiber`") && err.contains("`fibre`"), "{err}");
    }

    #[test]
    fn test_detector_actions_dedup_across_owners_still_collapses() {
        // Regression guard for the DAO-dedup fix above: detector-derived
        // actions represent ONE tx-level event that gets re-derived once per
        // participating owner (see `applicable_detectors` in
        // `build_tx_actions`), so owner-duplicates must still collapse to a
        // single action — this must keep working even though per-cell DAO
        // actions now bypass dedup entirely.
        struct ConstantActionDetector;

        impl ProtocolDetector for ConstantActionDetector {
            fn protocol(&self) -> &'static str {
                "mock"
            }

            fn might_apply(&self, _tx: &TxView<'_>) -> bool {
                true
            }

            fn detect(
                &self,
                _tx: &TxView<'_>,
                _owner_lock_hash: &[u8],
                _accum: &OwnerAccum<'_>,
                _item_deltas: &[ItemDelta],
                _type_calls: &[TypeCallEntry],
                _lock_calls: &[LockCallEntry],
            ) -> anyhow::Result<Vec<ProtocolAction>> {
                Ok(vec![ProtocolAction::new(
                    "mock",
                    "shared_event",
                    serde_json::json!({ "txScoped": true }),
                )])
            }
        }

        let alice = 0xAA;
        let bob = 0xBB;

        let outputs = vec![
            make_output(bob, 100_00000000, None, None, None, vec![]),
            make_output(alice, 200_00000000, None, None, None, vec![]),
        ];

        let alice_input_owned = make_input(alice, 300_00000000, 61_00000000);
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x53; 32],
            block_hash: &[0xD4; 32],
            tx_index: 1,
            block_number: 3000,
            timestamp: 1_700_400_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![alice_input_owned.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let detectors: Vec<Box<dyn ProtocolDetector>> = vec![Box::new(ConstantActionDetector)];
        let actions_list = build_tx_actions_for_block(
            crate::parser::registry::Network::Mainnet,
            &[tx],
            &detectors,
        )
        .unwrap();
        assert_eq!(actions_list.len(), 1);
        let actions = &actions_list[0];

        let mock_actions: Vec<_> = actions
            .protocol_actions
            .iter()
            .filter(|a| a.protocol == "mock" && a.action == "shared_event")
            .collect();
        assert_eq!(
            mock_actions.len(),
            1,
            "the same detector action re-derived for 2 different owners must dedup to \
             exactly one"
        );
    }

    #[test]
    fn test_unrecognized_type_script_produces_type_call() {
        let alice = 0xAA;
        let bob = 0xBB;
        let unknown_code_hash = vec![0xFF; 32];
        let alice_type_args = vec![0xAB; 20];
        let bob_type_args = vec![0xEE; 20];

        let mut alice_input = make_input(alice, 200_00000000, 61_00000000);
        alice_input.type_code_hash = Some(unknown_code_hash.clone());
        alice_input.type_script_hash = Some(vec![0xDD; 32]);
        alice_input.type_hash_type = Some(1);
        alice_input.type_args = Some(alice_type_args.clone());

        let outputs = vec![make_output(
            bob,
            200_00000000,
            Some(unknown_code_hash.clone()),
            Some(vec![0xDD; 32]),
            Some(bob_type_args.clone()),
            vec![],
        )];
        let mut outputs = outputs;
        outputs[0].type_hash_type = Some(1);

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x0A; 32],
            block_hash: &[0xAA; 32],
            tx_index: 1,
            block_number: 1000,
            timestamp: 1_700_000_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![alice_input.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        let actions = &actions_list[0];

        // Type calls are now TX-level (deduplicated)
        // Both alice_type_args and bob_type_args should appear since they differ
        assert!(!actions.type_calls.is_empty());
        assert!(actions
            .type_calls
            .iter()
            .any(|tc| tc.type_code_hash == vec![0xFF; 32]));

        // Participants should have TYPE_CALL tag
        let alice_p = find_participant(actions, alice);
        assert!(alice_p.tags & TAG_TYPE_CALL != 0);
        assert!(alice_p.item_deltas.is_empty());

        let bob_p = find_participant(actions, bob);
        assert!(bob_p.tags & TAG_TYPE_CALL != 0);
        assert!(bob_p.item_deltas.is_empty());
    }

    #[test]
    fn test_pure_ckb_transfer_has_no_asset_tags() {
        let alice = 0xAA;
        let bob = 0xBB;

        let outputs = vec![
            make_output(bob, 100_00000000, None, None, None, vec![]),
            make_output(alice, 200_00000000, None, None, None, vec![]),
        ];

        let alice_input_owned = make_input(alice, 300_00000000, 61_00000000);
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x0B; 32],
            block_hash: &[0xAB; 32],
            tx_index: 1,
            block_number: 1000,
            timestamp: 1_700_000_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![alice_input_owned.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        let actions = &actions_list[0];
        for p in &actions.participants {
            // Pure CKB: no token/object/identity/dao/type_call
            // (lock_call may be set because test helper uses non-standard lock code_hash 0x11..11)
            let asset_mask = TAG_TOKEN | TAG_OBJECT | TAG_IDENTITY | TAG_DAO | TAG_TYPE_CALL;
            assert_eq!(p.tags & asset_mask, 0);
            assert!(p.item_deltas.is_empty());
        }
    }

    #[test]
    fn test_mixed_known_and_unknown_scripts_in_same_tx() {
        let alice = 0xAA;
        let sudt_code_hash = crate::rpc::parse_hex_to_bytes(crate::parser::udt::SUDT_CODE_HASH);
        let unknown_code_hash = vec![0xFF; 32];
        let type_script_hash = vec![0xDD; 32];

        let mut udt_input = make_input(alice, 200_00000000, 61_00000000);
        udt_input.type_code_hash = Some(sudt_code_hash.clone());
        udt_input.type_script_hash = Some(type_script_hash.clone());
        udt_input.data = 5000u128.to_le_bytes().to_vec();

        let outputs = vec![
            make_output(
                alice,
                100_00000000,
                Some(sudt_code_hash),
                Some(type_script_hash),
                Some(vec![0xEE; 20]),
                3000u128.to_le_bytes().to_vec(),
            ),
            make_output(
                alice,
                100_00000000,
                Some(unknown_code_hash.clone()),
                Some(vec![0xCC; 32]),
                Some(vec![0xEE; 20]),
                vec![],
            ),
        ];
        let mut outputs = outputs;
        outputs[1].type_hash_type = Some(1);

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x0C; 32],
            block_hash: &[0xAC; 32],
            tx_index: 1,
            block_number: 1000,
            timestamp: 1_700_000_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![udt_input.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        let actions = &actions_list[0];
        let alice_p = find_participant(actions, alice);
        // Has token item delta
        assert!(alice_p.tags & TAG_TOKEN != 0);
        assert!(alice_p
            .item_deltas
            .iter()
            .any(|d| d.kind == ItemKind::Token));
        // Type calls at TX level
        assert_eq!(actions.type_calls.len(), 1);
        assert_eq!(actions.type_calls[0].type_code_hash, unknown_code_hash);
        assert_eq!(actions.type_calls[0].type_hash_type, 1);
        assert_eq!(actions.type_calls[0].type_args, vec![0xEE; 20]);
    }

    /// Lane "rvom harvest", P2d: a cell under the did:ckb type script carries
    /// a did:ckb identity exactly when its type args are an item id (20 to
    /// 32 bytes); with other args, or none given, it carries nothing and its
    /// type script is not a recognised type. Every other pair is classified
    /// whatever the args.
    #[test]
    fn test_a_did_ckb_typed_cell_is_an_identity_exactly_when_its_type_args_are_an_id() {
        let network = crate::parser::registry::Network::Mainnet;
        use crate::rpc::parse_hex_to_bytes;
        let hashes = CodeHashes::new(network);
        let did =
            parse_hex_to_bytes(crate::parser::test_helpers::real_did_ckb::TYPE_CODE_HASH_MAINNET);
        for (len, is_item) in [
            (0usize, false),
            (19, false),
            (20, true),
            (32, true),
            (33, false),
        ] {
            let args = vec![0x5a; len];
            assert_eq!(
                hashes.classify(&did, 1, Some(&args)),
                is_item.then_some(AssetKind::DidCkb),
                "{len} bytes of type args"
            );
            assert_eq!(
                is_recognized_type(network, &did, 1, &args),
                is_item,
                "{len} bytes"
            );
            // the DAO by its pair, whatever the args
            let dao = parse_hex_to_bytes(crate::parser::dao::DAO_CODE_HASH);
            assert_eq!(hashes.classify(&dao, 1, Some(&args)), Some(AssetKind::Dao));
        }
        assert_eq!(hashes.classify(&did, 1, None), None, "no args given");
    }

    #[test]
    fn test_xudt_compatible_code_hash_classified_as_udt() {
        let network = crate::parser::registry::Network::Mainnet;
        use crate::rpc::parse_hex_to_bytes;
        let hashes = CodeHashes::new(network);

        // Stable++ Asset (mainnet) — xudt_compatible, decoderType "udt" in script labels
        let stablepp = parse_hex_to_bytes(
            "0x26a33e0815888a4a0614a0b7d09fa951e0993ff21e55905510104a0b1312032b",
        );
        assert_eq!(
            hashes.classify(&stablepp, 1, None),
            Some(AssetKind::Udt),
            "Stable++ Asset should be classified as Udt"
        );

        // ccBTC Asset (mainnet)
        let ccbtc = parse_hex_to_bytes(
            "0x092c2c4a26ea475a8e860c29cf00502103add677705e2ccd8d6fe5af3caa5ae3",
        );
        assert_eq!(
            hashes.classify(&ccbtc, 1, None),
            Some(AssetKind::Udt),
            "ccBTC Asset should be classified as Udt"
        );

        // Random unknown code_hash should still be None
        assert_eq!(hashes.classify(&[0x99; 32], 1, None), None);
    }

    // --- A consumed UDT cell's amount: recorded, none to hold, or lost ------

    /// One pair of each UDT standard: sUDT and xUDT by their mainnet
    /// references, and a pair of the registry's compatible list.
    fn a_pair_of_each_udt_standard() -> [(Vec<u8>, i16); 3] {
        let network = crate::parser::registry::Network::Mainnet;
        use crate::parser::udt::{SUDT_CODE_HASH, XUDT_CODE_HASH_TYPE_MAINNET};
        use crate::rpc::parse_hex_to_bytes;
        let (compatible, compatible_hash_type) =
            crate::parser::registry::a_compatible_pair_for_test();
        let pairs = [
            (parse_hex_to_bytes(SUDT_CODE_HASH), 1),
            (parse_hex_to_bytes(XUDT_CODE_HASH_TYPE_MAINNET), 1),
            (compatible.to_vec(), i16::from(compatible_hash_type)),
        ];
        assert_eq!(
            pairs
                .iter()
                .map(|(code_hash, hash_type)| {
                    UdtParser::is_udt_code_hash_bytes(network, code_hash, *hash_type)
                        .map(|standard| standard.as_str())
                })
                .collect::<Vec<_>>(),
            vec![Some("sudt"), Some("xudt"), Some("xudt_compatible")]
        );
        pairs
    }

    const UDT_OWNER: u8 = 0xA1;
    const UDT_TYPE_HASH: [u8; 32] = [0x7A; 32];

    /// What the builder makes of a transaction of block 14,000,000 (index 2)
    /// whose second input, the out point 0xEF…:3, is a cell of `UDT_OWNER`
    /// under the UDT pair `pair`, as a consumed cell reaches the builder:
    /// without its data, with the amount recorded for it and its data length.
    /// With the production detectors (the live path, the bulk path and the
    /// pool mirror run them) or without.
    fn build_tx_consuming_a_udt_cell(
        pair: &(Vec<u8>, i16),
        udt_amount: Option<u128>,
        data_size: i32,
        detectors: bool,
    ) -> Result<TxActions> {
        let plain = make_input(UDT_OWNER, 100_00000000, 61_00000000);
        let mut token = make_input(UDT_OWNER, 142_00000000, 142_00000000);
        token.type_code_hash = Some(pair.0.clone());
        token.type_hash_type = Some(pair.1);
        token.type_script_hash = Some(UDT_TYPE_HASH.to_vec());
        token.type_args = Some(vec![0x5C; 32]);
        token.udt_amount = udt_amount;
        let mut token_view = token.view();
        token_view.previous_tx_hash = &[0xEF; 32];
        token_view.previous_output_index = 3;
        token_view.data_size = data_size;
        let output = make_output(UDT_OWNER, 241_00000000, None, None, None, vec![]);
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x9A; 32],
            block_hash: &[0x9B; 32],
            tx_index: 2,
            block_number: 14_000_000,
            timestamp: 1_700_000_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![plain.view(), token_view],
            outputs: vec![output.view()],
        };
        let mut built = if detectors {
            build_tx_actions_with_production_detectors(&[tx], Network::Mainnet)?
        } else {
            build_tx_actions_for_block_no_detectors(&[tx])?
        };
        Ok(built.pop().expect("one transaction"))
    }

    /// The four tokens of the order tests, by type script hash: as bytes
    /// A < B < C < D.
    const TOKEN_A: [u8; 32] = [0x1A; 32];
    const TOKEN_B: [u8; 32] = [0x2B; 32];
    const TOKEN_C: [u8; 32] = [0x3C; 32];
    const TOKEN_D: [u8; 32] = [0x4D; 32];

    /// The transaction of the order tests, as the builder reads it. Its one
    /// party, `UDT_OWNER`, consumes cells of D (7 units), A (10) and C
    /// (1,000), in that order, and creates cells of B (90), A (510) and C
    /// (200), in that order. So B and A arrive (+90, +500) and D and C depart
    /// (-7, -800).
    fn build_tx_of_four_token_deltas() -> TxActions {
        let (code_hash, hash_type) = a_pair_of_each_udt_standard()[1].clone();
        let consumed: Vec<_> = [(TOKEN_D, 7u128), (TOKEN_A, 10), (TOKEN_C, 1000)]
            .into_iter()
            .map(|(token, amount)| {
                let mut cell = make_input(UDT_OWNER, 142_00000000, 142_00000000);
                cell.type_code_hash = Some(code_hash.clone());
                cell.type_hash_type = Some(hash_type);
                cell.type_script_hash = Some(token.to_vec());
                cell.type_args = Some(token.to_vec());
                cell.udt_amount = Some(amount);
                cell
            })
            .collect();
        let created: Vec<_> = [(TOKEN_B, 90u128), (TOKEN_A, 510), (TOKEN_C, 200)]
            .into_iter()
            .map(|(token, amount)| {
                let mut cell = make_output(
                    UDT_OWNER,
                    142_00000000,
                    Some(code_hash.clone()),
                    Some(token.to_vec()),
                    Some(token.to_vec()),
                    amount.to_le_bytes().to_vec(),
                );
                cell.type_hash_type = Some(hash_type);
                cell
            })
            .collect();
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x9A; 32],
            block_hash: &[0x9B; 32],
            tx_index: 2,
            block_number: 14_000_000,
            timestamp: 1_700_000_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: consumed
                .iter()
                .map(|cell| {
                    let mut view = cell.view();
                    view.data_size = 16;
                    view
                })
                .collect(),
            outputs: created.iter().map(|cell| cell.view()).collect(),
        };
        build_tx_actions_for_block_no_detectors(&[tx])
            .unwrap()
            .pop()
            .expect("one transaction")
    }

    /// `UDT_OWNER`'s token deltas in `actions`, in their stored order: each
    /// token and its signed amount.
    fn udt_owner_token_deltas(actions: &TxActions) -> Vec<([u8; 32], i128)> {
        find_participant(actions, UDT_OWNER)
            .item_deltas
            .iter()
            .filter(|delta| delta.kind == ItemKind::Token)
            .map(|delta| {
                let amount = i128::try_from(delta.magnitude.to_u128().unwrap()).unwrap();
                (
                    <[u8; 32]>::try_from(delta.item_id.as_slice()).unwrap(),
                    if delta.negative { -amount } else { amount },
                )
            })
            .collect()
    }

    /// Lane "token row and delta order" (B): one transaction builds one row.
    /// A party's token deltas were pushed in the order a `HashMap` held them,
    /// and each map of a process has its own order: one transaction, built
    /// many times over, gave a party with four token deltas many byte
    /// strings, so two syncs of one chain stored different rows and a
    /// comparison of the bulk sync with the live path failed by chance.
    #[test]
    fn a_party_with_four_token_deltas_builds_to_one_byte_string_every_time() {
        const BUILDS: usize = 64;
        let rows: Vec<Vec<u8>> = (0..BUILDS)
            .map(|_| bincode::serialize(&build_tx_of_four_token_deltas()).unwrap())
            .collect();
        let mut distinct = rows.clone();
        distinct.sort();
        distinct.dedup();
        let orders: std::collections::BTreeSet<Vec<i128>> = (0..BUILDS)
            .map(|_| {
                udt_owner_token_deltas(&build_tx_of_four_token_deltas())
                    .into_iter()
                    .map(|(_, amount)| amount)
                    .collect()
            })
            .collect();
        assert_eq!(
            distinct.len(),
            1,
            "{BUILDS} builds of one transaction gave {} different rows; the party's token \
             deltas, by amount, came in these orders in {BUILDS} more builds: {orders:?}",
            distinct.len()
        );
    }

    /// The order itself, the chain's, stated as a party's object and identity
    /// deltas already are (`emit_object_item_deltas`): the tokens that ARRIVED
    /// first, in the order each first appears among the party's created
    /// cells; then the tokens that DEPARTED, in the order each first appears
    /// among its consumed cells. A token whose two sides are equal is no
    /// delta.
    ///
    /// The party's cells are interleaved so that no other order gives this
    /// list: created B, A, C and consumed D, A, C, with A arriving though a
    /// consumed cell shows it before any created one, and C departing though
    /// a created cell shows it too.
    #[test]
    fn a_partys_token_deltas_are_the_arrived_in_created_order_then_the_departed_in_consumed_order()
    {
        let stored = udt_owner_token_deltas(&build_tx_of_four_token_deltas());
        let the_rule = vec![
            // arrived, as the created cells show them: B (output 0), A (output 1)
            (TOKEN_B, 90),
            (TOKEN_A, 500),
            // departed, as the consumed cells show them: D (input 0), C (input 2)
            (TOKEN_D, -7),
            (TOKEN_C, -800),
        ];
        assert_eq!(stored, the_rule);

        // No other order one might take for it gives the same list.
        let reordered = |key: &dyn Fn(&([u8; 32], i128)) -> i128| {
            let mut other = the_rule.clone();
            other.sort_by_key(key);
            other
        };
        let first_touch = |token: [u8; 32]| {
            // the party's cells in the builder's own order of reading:
            // consumed D, A, C, then created B
            [TOKEN_D, TOKEN_A, TOKEN_C, TOKEN_B]
                .iter()
                .position(|touched| *touched == token)
                .unwrap() as i128
        };
        for (other_order, list) in [
            (
                "the type script hashes'",
                reordered(&|delta| i128::from(delta.0[0])),
            ),
            ("the amounts', rising", reordered(&|delta| delta.1)),
            ("the amounts', falling", reordered(&|delta| -delta.1)),
            ("the magnitudes', rising", reordered(&|delta| delta.1.abs())),
            (
                "the magnitudes', falling",
                reordered(&|delta| -delta.1.abs()),
            ),
            (
                "the first cell's, consumed before created",
                reordered(&|delta| first_touch(delta.0)),
            ),
        ] {
            assert_ne!(
                list, the_rule,
                "the fixture tells the rule from {other_order} order"
            );
        }
    }

    /// The structure behind it, at the size where it changes how it finds a
    /// token: a party with forty tokens in one transaction (a hash index
    /// from sixteen on) has them in the same order, the arrived as its
    /// created cells show them, the departed as its consumed cells do.
    #[test]
    fn a_party_with_many_token_deltas_has_them_in_the_same_order() {
        let (code_hash, hash_type) = a_pair_of_each_udt_standard()[1].clone();
        // Token n's hash runs against n, so no hash order is the cell order.
        let token = |n: u8| [0xF0 - n; 32];
        // Consumed: tokens 39 down to 20, 100 units each (they depart).
        // Created: tokens 0 to 19, 5 units each (they arrive), with token
        // 30's 100 units created again between them (no delta).
        let consumed: Vec<_> = (20..40u8)
            .rev()
            .map(|n| {
                let mut cell = make_input(UDT_OWNER, 142_00000000, 142_00000000);
                cell.type_code_hash = Some(code_hash.clone());
                cell.type_hash_type = Some(hash_type);
                cell.type_script_hash = Some(token(n).to_vec());
                cell.type_args = Some(token(n).to_vec());
                cell.udt_amount = Some(100);
                cell
            })
            .collect();
        let mut created_tokens: Vec<(u8, u128)> = (0..20u8).map(|n| (n, 5)).collect();
        created_tokens.insert(10, (30, 100));
        let created: Vec<_> = created_tokens
            .iter()
            .map(|(n, amount)| {
                let mut cell = make_output(
                    UDT_OWNER,
                    142_00000000,
                    Some(code_hash.clone()),
                    Some(token(*n).to_vec()),
                    Some(token(*n).to_vec()),
                    amount.to_le_bytes().to_vec(),
                );
                cell.type_hash_type = Some(hash_type);
                cell
            })
            .collect();
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x9A; 32],
            block_hash: &[0x9B; 32],
            tx_index: 2,
            block_number: 14_000_000,
            timestamp: 1_700_000_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: consumed
                .iter()
                .map(|cell| {
                    let mut view = cell.view();
                    view.data_size = 16;
                    view
                })
                .collect(),
            outputs: created.iter().map(|cell| cell.view()).collect(),
        };
        let actions = build_tx_actions_for_block_no_detectors(&[tx])
            .unwrap()
            .pop()
            .expect("one transaction");
        let expected: Vec<([u8; 32], i128)> = (0..20u8)
            .map(|n| (token(n), 5))
            .chain(
                (20..40u8)
                    .rev()
                    .filter(|n| *n != 30)
                    .map(|n| (token(n), -100)),
            )
            .collect();
        assert_eq!(udt_owner_token_deltas(&actions), expected);
    }

    /// What the builder makes of one transaction of `UDT_OWNER` alone that
    /// consumes and creates these cells, in these orders: each a token (by a
    /// number: its type script hash is `[number; 32]`) and its amount.
    fn build_tx_of_token_cells(consumed: &[(u8, u128)], created: &[(u8, u128)]) -> TxActions {
        let (code_hash, hash_type) = a_pair_of_each_udt_standard()[1].clone();
        let consumed: Vec<_> = consumed
            .iter()
            .map(|(token, amount)| {
                let mut cell = make_input(UDT_OWNER, 142_00000000, 142_00000000);
                cell.type_code_hash = Some(code_hash.clone());
                cell.type_hash_type = Some(hash_type);
                cell.type_script_hash = Some(vec![*token; 32]);
                cell.type_args = Some(vec![*token; 32]);
                cell.udt_amount = Some(*amount);
                cell
            })
            .collect();
        let created: Vec<_> = created
            .iter()
            .map(|(token, amount)| {
                let mut cell = make_output(
                    UDT_OWNER,
                    142_00000000,
                    Some(code_hash.clone()),
                    Some(vec![*token; 32]),
                    Some(vec![*token; 32]),
                    amount.to_le_bytes().to_vec(),
                );
                cell.type_hash_type = Some(hash_type);
                cell
            })
            .collect();
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x9A; 32],
            block_hash: &[0x9B; 32],
            tx_index: 2,
            block_number: 14_000_000,
            timestamp: 1_700_000_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: consumed
                .iter()
                .map(|cell| {
                    let mut view = cell.view();
                    view.data_size = 16;
                    view
                })
                .collect(),
            outputs: created.iter().map(|cell| cell.view()).collect(),
        };
        build_tx_actions_for_block_no_detectors(&[tx])
            .unwrap()
            .pop()
            .expect("one transaction")
    }

    /// Lane "token row and delta order", round 2 (3): the structure at the
    /// size where it changes how it finds a token. Up to fifteen tokens of a
    /// party it looks through them; the sixteenth builds a hash index, and
    /// every later token is put into it. A party with exactly 15, 16 and 17
    /// tokens in one transaction: it consumes 50 units of one token it
    /// creates none of and 4 units of token 0, and creates the others once
    /// each (5 units) in the order of their numbers. Three are met again:
    /// token 2 right after token 3 (before any index); token 1 after the
    /// last one (from sixteen tokens on: a token from before the index,
    /// found through it); and the NEWEST token once more at the very end
    /// (with sixteen tokens it is the one whose arrival built the index;
    /// with seventeen it was first met after the index was built, and is
    /// found through it). The deltas are the rule's: the arrived in the
    /// order of their first created cell, each with its net (token 0, which
    /// a consumed cell shows first, among them), then the departed.
    #[test]
    fn a_party_with_15_16_and_17_tokens_has_them_in_order_with_their_nets() {
        for tokens in [15u8, 16, 17] {
            // one token is only consumed: the others are numbers 0..=newest
            let newest = tokens - 2;
            let consumed = [(200u8, 50u128), (0, 4)];
            let mut created: Vec<(u8, u128)> = Vec::new();
            for token in 0..=newest {
                created.push((token, 5));
                if token == 3 {
                    created.push((2, 3));
                }
            }
            created.push((1, 7));
            created.push((newest, 9));

            let actions = build_tx_of_token_cells(&consumed, &created);
            let expected: Vec<([u8; 32], i128)> = (0..=newest)
                .map(|token| {
                    let net = match token {
                        token if token == newest => 14,
                        // 5 created, 4 consumed
                        0 => 1,
                        1 => 12,
                        2 => 8,
                        _ => 5,
                    };
                    ([token; 32], net)
                })
                .chain([([200u8; 32], -50)])
                .collect();
            assert_eq!(expected.len(), usize::from(tokens));
            assert_eq!(
                udt_owner_token_deltas(&actions),
                expected,
                "a party with {tokens} tokens in one transaction"
            );
        }
    }

    /// `UDT_OWNER`'s token delta in `actions`, as `(magnitude, negative)`.
    fn udt_owner_token_delta(actions: &TxActions) -> Option<(u128, bool)> {
        find_participant(actions, UDT_OWNER)
            .item_deltas
            .iter()
            .find(|delta| delta.kind == ItemKind::Token && delta.item_id == UDT_TYPE_HASH)
            .map(|delta| {
                (
                    delta
                        .magnitude
                        .to_u128()
                        .expect("a token delta of these fixtures fits u128"),
                    delta.negative,
                )
            })
    }

    /// The defect of the re-sync set (2026-11-21), as the builder met it: the
    /// bulk sync recorded no amount for an xUDT-compatible cell, the builder
    /// skipped each consumed one in silence, and its owner's position showed
    /// no token leaving (a transfer read as a mint to the receiver alone). A
    /// consumed cell under a UDT pair whose data holds an amount (16 bytes,
    /// or 48: an amount and extension data) and for which none is recorded is
    /// a lost amount of the indexer's own: the block stops there, naming the
    /// cell, with the production detectors or without.
    #[test]
    fn a_consumed_udt_cell_with_an_amount_in_its_data_and_none_recorded_stops_the_block() {
        for pair in a_pair_of_each_udt_standard() {
            // As the chain has it: 5,000 units leave the owner.
            let actions = build_tx_consuming_a_udt_cell(&pair, Some(5000), 16, true).unwrap();
            assert_eq!(udt_owner_token_delta(&actions), Some((5000, true)));

            for data_size in [16, 48] {
                for detectors in [false, true] {
                    let error =
                        match build_tx_consuming_a_udt_cell(&pair, None, data_size, detectors) {
                            Ok(actions) => panic!(
                                "a consumed UDT cell with a lost amount was skipped (0x{} by hash \
                             type {}, {data_size} bytes): the owner's token delta is {:?}",
                                hex::encode(&pair.0),
                                pair.1,
                                udt_owner_token_delta(&actions)
                            ),
                            Err(error) => format!("{error:#}"),
                        };
                    for part in [
                        "activity builder: consumed UDT cell",
                        "the amount written when the cell was created is lost",
                        "block=14000000",
                        &format!("tx_hash=0x{}", hex::encode([0x9A; 32])),
                        "tx_index=2",
                        // the token cell is the transaction's second input
                        "input_index=1",
                        &format!("prev_outpoint=0x{}:3", hex::encode([0xEF; 32])),
                        &format!("data_size={data_size}"),
                    ] {
                        assert!(error.contains(part), "the error names {part}: {error}");
                    }
                }
            }
        }
    }

    /// Round 3 (1): the builder is one function on three paths, so it does
    /// not say what a lost amount means. Its refusal is the amount rule's one
    /// typed error with the cell's out point (`LostUdtAmountAt`) and no
    /// rebuild-required error: the bulk sync ends with it as it is and the
    /// pool mirror records a failed pending transaction. Only the live batch
    /// reads it as a corrupt stored row (`lost_stored_udt_amount`):
    /// rebuild-required, with every word of the refusal kept, under a context
    /// layer too; and that reading leaves any other error as it is.
    #[test]
    fn the_builders_refusal_of_a_lost_amount_is_typed_and_only_the_live_path_gives_it_a_class() {
        use crate::parser::udt::LostUdtAmountAt;

        for pair in a_pair_of_each_udt_standard() {
            for detectors in [false, true] {
                let error = build_tx_consuming_a_udt_cell(&pair, None, 16, detectors)
                    .expect_err("a lost amount stops the block");
                let lost = error
                    .downcast_ref::<LostUdtAmountAt>()
                    .unwrap_or_else(|| panic!("the refusal is the rule's typed error: {error:#}"));
                assert_eq!(lost.out_point(), (&[0xEF; 32][..], 3));
                assert!(
                    !crate::lifecycle::is_rebuild_required(&error),
                    "the builder gives its refusal no class: {error:#}"
                );
                let said = format!("{error:#}");
                // The pool mirror's words for a failed interpretation take
                // the error's own line (`{e}`): all of it is there.
                assert_eq!(error.to_string(), said);

                for under_context in [false, true] {
                    let refusal = build_tx_consuming_a_udt_cell(&pair, None, 16, detectors)
                        .expect_err("a lost amount stops the block");
                    let refusal = if under_context {
                        refusal.context("live batch 102-102")
                    } else {
                        refusal
                    };
                    let live = crate::db::writer::lost_stored_udt_amount(refusal);
                    assert!(
                        crate::lifecycle::is_rebuild_required(&live),
                        "on the live path it is rebuild-required: {live:#}"
                    );
                    let live = format!("{live:#}");
                    assert!(live.contains(&said), "the refusal's words are kept: {live}");
                    assert!(
                        live.contains(
                            "a stored UDT cell is without the amount recorded when it was created"
                        ) && live.contains("delete RocksDB and re-sync from genesis"),
                        "{live}"
                    );
                }
            }
        }

        // any other error passes through as it is (the words are a stand-in:
        // the builder's "udt input delta overflow" stood here until round 5
        // removed that refusal)
        let other = crate::db::writer::lost_stored_udt_amount(anyhow!("another error"));
        assert!(!crate::lifecycle::is_rebuild_required(&other), "{other:#}");
        assert_eq!(other.to_string(), "another error");
    }

    /// A consumed cell under a UDT pair whose data is shorter than an amount
    /// holds none (the token rule records none for it on both sync paths): it
    /// adds nothing to its owner's token position, and no warning says
    /// otherwise. A recorded amount is the amount, whatever data size the
    /// view carries beside it.
    #[test]
    fn a_consumed_udt_cell_is_read_by_the_one_rule() {
        use crate::label_import::test_log_capture::capture_warnings;

        for pair in a_pair_of_each_udt_standard() {
            for short in [0, 8, 15] {
                let (actions, logs) = capture_warnings(|| {
                    build_tx_consuming_a_udt_cell(&pair, None, short, true).unwrap()
                });
                assert_eq!(udt_owner_token_delta(&actions), None, "{short} bytes");
                assert_eq!(logs, "", "{short} bytes");
            }
            for data_size in [0, 16, 48] {
                let actions =
                    build_tx_consuming_a_udt_cell(&pair, Some(5000), data_size, true).unwrap();
                assert_eq!(
                    udt_owner_token_delta(&actions),
                    Some((5000, true)),
                    "{data_size} bytes"
                );
            }
        }
    }

    /// The builder stops a block at a consumed cell it reads as a UDT cell
    /// when no amount is recorded for data that holds one. That is a lost
    /// amount only while every pair the builder reads as a UDT
    /// (`CodeHashes::classify` giving `AssetKind::Udt`) is a UDT pair of the
    /// amount rule (`UdtParser::is_udt_code_hash_bytes`, by which the live
    /// path, the bulk path and the pool mirror record a cell's amount): a pair
    /// the builder called a UDT and the rule did not would have no amount
    /// recorded for any of its cells, and every transaction consuming one of
    /// 16 bytes or more would stop its block. The two are one set, over the
    /// registry itself: every code hash it knows (each protocol's pairs and
    /// the whole `udt` category, both networks) under every hash type, and a
    /// code hash it does not know.
    #[test]
    fn every_pair_the_builder_reads_as_a_udt_is_a_udt_pair_of_the_amount_rule() {
        let network = crate::parser::registry::Network::Mainnet;
        use crate::parser::registry::{udt_category_pairs_for_test, HASH_TYPES, PROTOCOL_REGISTRY};

        let mut code_hashes: Vec<Vec<u8>> = PROTOCOL_REGISTRY
            .protocol_pairs_on(network)
            .map(|((code_hash, _), _)| code_hash.to_vec())
            .collect();
        code_hashes.extend(
            udt_category_pairs_for_test(network)
                .into_iter()
                .map(|(_, code_hash, _)| code_hash.to_vec()),
        );
        code_hashes.push(vec![0x99; 32]);
        code_hashes.sort();
        code_hashes.dedup();

        let hashes = CodeHashes::new(network);
        let mut standards = BTreeSet::new();
        let mut udt_pairs = 0;
        for code_hash in &code_hashes {
            for hash_type in HASH_TYPES {
                let by_rule = UdtParser::is_udt_code_hash_bytes(network, code_hash, hash_type);
                assert_eq!(
                    hashes.classify(code_hash, hash_type, None) == Some(AssetKind::Udt),
                    by_rule.is_some(),
                    "0x{} by hash type {hash_type}",
                    hex::encode(code_hash)
                );
                if let Some(standard) = by_rule {
                    standards.insert(standard.as_str());
                    udt_pairs += 1;
                }
            }
        }
        assert_eq!(
            standards.into_iter().collect::<Vec<_>>(),
            vec!["sudt", "xudt", "xudt_compatible"],
            "every standard is among the pairs"
        );
        assert_eq!(
            udt_pairs,
            udt_category_pairs_for_test(network,).len(),
            "the UDT pairs are the registry's `udt` category, each once"
        );
    }

    #[test]
    fn test_registry_preserves_exact_old_asset_coverage() {
        let network = crate::parser::registry::Network::Mainnet;
        // Regression guard: every code_hash the pre-registry const `entries`
        // array covered must still classify to the *exact same* AssetKind after
        // the migration to PROTOCOL_REGISTRY. If the bundled registry ever drops
        // one of these hashes (or a slug remaps), this fails loudly instead of
        // silently regressing activity classification.
        use crate::parser::bit_cell::BIT_CELL_CODE_HASH_MAINNET;
        use crate::parser::dao::DAO_CODE_HASH;
        use crate::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID;
        use crate::parser::mnft::MNFT_TOKEN_CODE_HASH;
        use crate::parser::spore::{
            CLUSTER_CODE_HASH_MAINNET_V2, CLUSTER_CODE_HASH_TESTNET_V1,
            CLUSTER_CODE_HASH_TESTNET_V2, SPORE_CODE_HASH_MAINNET_V2, SPORE_CODE_HASH_TESTNET_V1,
            SPORE_CODE_HASH_TESTNET_V2,
        };
        use crate::parser::udt::{
            SUDT_CODE_HASH, XUDT_CODE_HASH_DATA1, XUDT_CODE_HASH_TYPE_MAINNET,
        };
        use crate::rpc::parse_hex_to_bytes;

        let hashes = CodeHashes::new(network);
        let expected: &[(&str, AssetKind)] = &[
            (SUDT_CODE_HASH, AssetKind::Udt),
            (XUDT_CODE_HASH_DATA1, AssetKind::Udt),
            (XUDT_CODE_HASH_TYPE_MAINNET, AssetKind::Udt),
            (DAO_CODE_HASH, AssetKind::Dao),
            (BIT_CELL_CODE_HASH_MAINNET, AssetKind::BitCell),
            (SPORE_CODE_HASH_MAINNET_V2, AssetKind::Spore),
            (SPORE_CODE_HASH_TESTNET_V2, AssetKind::Spore),
            (SPORE_CODE_HASH_TESTNET_V1, AssetKind::Spore),
            (CLUSTER_CODE_HASH_MAINNET_V2, AssetKind::Cluster),
            (CLUSTER_CODE_HASH_TESTNET_V2, AssetKind::Cluster),
            (CLUSTER_CODE_HASH_TESTNET_V1, AssetKind::Cluster),
            (MNFT_TOKEN_CODE_HASH, AssetKind::MnftToken),
            (DOTBIT_ACCOUNT_CELL_TYPE_ID, AssetKind::Dotbit),
        ];
        for (hex, kind) in expected {
            // each by its registered pair (resync/protocol-pairs)
            let code_hash = parse_hex_to_bytes(hex);
            assert_eq!(
                hashes.classify(&code_hash, registered_hash_type(&code_hash), None),
                Some(*kind),
                "old-const code_hash {hex} must still classify as {kind:?}"
            );
        }

        // Negative coverage must also hold: mNFT issuer/class and lock scripts
        // were NOT asset-classified by the old map and must stay unclassified.
        assert_eq!(
            hashes.classify(
                &parse_hex_to_bytes(crate::parser::mnft::MNFT_ISSUER_CODE_HASH),
                1,
                None
            ),
            None,
            "mNFT issuer must not be classified as an asset"
        );
        assert_eq!(
            hashes.classify(
                &parse_hex_to_bytes(crate::parser::mnft::MNFT_CLASS_CODE_HASH),
                1,
                None
            ),
            None,
            "mNFT class must not be classified as an asset"
        );
    }

    #[test]
    fn test_testnet_sudt_classifies_as_udt() {
        let network = crate::parser::registry::Network::Testnet;
        use crate::rpc::parse_hex_to_bytes;
        let hashes = CodeHashes::new(network);
        // Testnet sUDT code_hash — absent from the old mainnet-only const map,
        // now classified via the ProtocolRegistry's testnet pairs.
        let testnet_sudt = parse_hex_to_bytes(
            "0xc5e5dcf215925f7ef4dfaf5f4b4f105bc321c02776d6e7d52a1db3fcd9d011a4",
        );
        assert_eq!(
            hashes.classify(&testnet_sudt, 1, None),
            Some(AssetKind::Udt),
            "testnet sUDT should classify as Udt via the registry"
        );
        // Sanity: this is the testnet hash, distinct from the mainnet sUDT const.
        assert_ne!(
            testnet_sudt,
            parse_hex_to_bytes(crate::parser::udt::SUDT_CODE_HASH),
            "testnet sUDT must differ from mainnet sUDT"
        );
    }

    #[test]
    fn test_testnet_mnft_token_classifies_as_mnft_token() {
        let network = crate::parser::registry::Network::Testnet;
        use crate::rpc::parse_hex_to_bytes;
        let hashes = CodeHashes::new(network);
        // Testnet mNFT token code_hash — mainnet-only in the old const map,
        // now classified via the registry.
        let testnet_mnft = parse_hex_to_bytes(
            "0xb1837b5ad01a88558731953062d1f5cb547adf89ece01e8934a9f0aeed2d959f",
        );
        assert_eq!(
            hashes.classify(&testnet_mnft, 1, None),
            Some(AssetKind::MnftToken),
            "testnet mNFT token should classify as MnftToken via the registry"
        );
    }

    #[test]
    fn test_xudt_compatible_produces_token_item_delta_not_type_call() {
        use crate::rpc::parse_hex_to_bytes;

        let alice = 0xAA;
        let bob = 0xBB;

        // Stable++ Asset (mainnet) code_hash
        let stablepp_code_hash = parse_hex_to_bytes(
            "0x26a33e0815888a4a0614a0b7d09fa951e0993ff21e55905510104a0b1312032b",
        );
        let type_script_hash = vec![0x71; 32];
        let type_args = vec![0x36; 32];

        // Alice has 100 tokens, sends to Bob
        let amount: u128 = 100_00000000;

        let mut alice_input = make_input(alice, 200_00000000, 102_00000000);
        alice_input.type_code_hash = Some(stablepp_code_hash.clone());
        alice_input.type_script_hash = Some(type_script_hash.clone());
        alice_input.type_hash_type = Some(1);
        alice_input.type_args = Some(type_args.clone());
        alice_input.udt_amount = Some(amount);

        let mut bob_output = make_output(
            bob,
            200_00000000,
            Some(stablepp_code_hash),
            Some(type_script_hash),
            Some(type_args),
            amount.to_le_bytes().to_vec(),
        );
        bob_output.type_hash_type = Some(1);

        let outputs = vec![bob_output];
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x0B; 32],
            block_hash: &[0xBB; 32],
            tx_index: 1,
            block_number: 2000,
            timestamp: 1_700_000_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![alice_input.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        let actions = &actions_list[0];

        // No type_calls at TX level (xudt is recognized, not an unknown script)
        assert!(
            actions.type_calls.is_empty(),
            "xudt_compatible should not produce type_calls"
        );

        // Alice should have a token item delta
        let alice_p = find_participant(actions, alice);
        assert!(
            alice_p
                .item_deltas
                .iter()
                .any(|d| d.kind == ItemKind::Token),
            "xudt_compatible should produce Token item delta"
        );
    }

    #[test]
    fn test_non_standard_output_lock_recorded_as_lock_call() {
        // Alice (standard lock) sends CKB to an output with a non-standard lock
        let alice = 0xAA;
        let non_standard_lock_code_hash = vec![0xDD; 32]; // not in standard_locks
        let non_standard_lock_args = vec![0x01, 0x02, 0x03];

        let mut output = make_output(0xCC, 50_00000000, None, None, None, vec![]);
        output.lock_code_hash = non_standard_lock_code_hash.clone();
        output.lock_args = non_standard_lock_args.clone();

        let outputs = vec![output];

        let alice_input_owned = make_input(alice, 100_00000000, 61_00000000);
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x30; 32],
            block_hash: &[0xB0; 32],
            tx_index: 0,
            block_number: 2000,
            timestamp: 1_700_100_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![alice_input_owned.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        let actions = &actions_list[0];

        // Lock calls are TX-level
        assert_eq!(actions.lock_calls.len(), 1);
        assert_eq!(
            actions.lock_calls[0].lock_code_hash,
            non_standard_lock_code_hash
        );
        assert_eq!(actions.lock_calls[0].lock_hash_type, 1);
        assert_eq!(actions.lock_calls[0].lock_args, non_standard_lock_args);

        // Alice should have LOCK_CALL tag
        let alice_p = find_participant(actions, alice);
        assert!(alice_p.tags & TAG_LOCK_CALL != 0);
    }

    #[test]
    fn test_standard_lock_output_not_recorded_as_lock_call() {
        // Alice sends to Bob who uses standard secp256k1 lock — no lock_call
        let alice = 0xAA;
        let secp_code_hash = crate::rpc::parse_hex_to_bytes(
            "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8",
        );

        let mut output = make_output(0xBB, 50_00000000, None, None, None, vec![]);
        output.lock_code_hash = secp_code_hash;

        let outputs = vec![output];

        let alice_input_owned = make_input(alice, 100_00000000, 61_00000000);
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x31; 32],
            block_hash: &[0xB1; 32],
            tx_index: 0,
            block_number: 2001,
            timestamp: 1_700_100_010,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![alice_input_owned.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions_list = build_tx_actions_for_block_no_detectors(&[tx]).unwrap();
        let actions = &actions_list[0];
        assert!(actions.lock_calls.is_empty());
    }

    // ---- RGB++ detector tests ----

    use crate::db::writer::rgbpp_detector::RgbppDetector;
    use crate::parser::rgbpp::RGBPP_LOCK_CODE_HASH_MAINNET;

    /// Build rgbpp lock args from an out_index and btc_txid hex string.
    fn make_rgbpp_lock_args(out_index: u32, btc_txid_hex: &str) -> Vec<u8> {
        let mut args = Vec::with_capacity(36);
        args.extend_from_slice(&out_index.to_le_bytes());
        let mut txid_bytes = hex::decode(btc_txid_hex).expect("valid hex for btc txid");
        txid_bytes.reverse(); // BTC txid is stored reversed
        args.extend_from_slice(&txid_bytes);
        args
    }

    fn make_input_with_lock(
        lock_hash_byte: u8,
        lock_code_hash: Vec<u8>,
        lock_args: Vec<u8>,
        capacity: i64,
        type_code_hash: Option<Vec<u8>>,
        type_args: Option<Vec<u8>>,
    ) -> OwnedInput {
        OwnedInput {
            dotcell: None,
            lock_script_hash: vec![lock_hash_byte; 32],
            lock_code_hash,
            lock_args,
            capacity,
            occupied_capacity: 61_00000000,
            type_code_hash,
            type_hash_type: Some(1),
            type_script_hash: None,
            type_args,
            udt_amount: None,
            data: vec![],
            is_dao_withdraw_request: false,
            dao_compensation: None,
            item_id: std::cell::OnceCell::new(),
        }
    }

    fn make_output_with_lock(
        lock_hash_byte: u8,
        lock_code_hash: Vec<u8>,
        lock_args: Vec<u8>,
        capacity: i64,
        type_code_hash: Option<Vec<u8>>,
        type_args: Option<Vec<u8>>,
    ) -> OwnedOutput {
        OwnedOutput {
            capacity,
            lock_code_hash,
            lock_args,
            lock_script_hash: vec![lock_hash_byte; 32],
            type_code_hash,
            type_hash_type: Some(1),
            type_args,
            type_script_hash: None,
            data: vec![],
            item: std::cell::OnceCell::new(),
        }
    }

    #[test]
    fn test_rgbpp_leap_to_ckb() {
        let network = crate::parser::registry::Network::Mainnet;
        // Input cell with rgbpp lock + xUDT type, output cell with standard lock + same type
        let rgbpp_owner = 0xAA; // owner with rgbpp lock
        let ckb_owner = 0xBB; // owner with standard CKB lock

        let rgbpp_code_hash = crate::rpc::parse_hex_to_bytes(RGBPP_LOCK_CODE_HASH_MAINNET);
        let standard_lock = vec![0x11; 32];
        let xudt_code_hash = vec![0x77; 32]; // some type script
        let type_args = vec![0x88; 32];

        let rgbpp_args = make_rgbpp_lock_args(
            0,
            "aabbccddaabbccddaabbccddaabbccddaabbccddaabbccddaabbccddaabbccdd",
        );

        let input = make_input_with_lock(
            rgbpp_owner,
            rgbpp_code_hash,
            rgbpp_args,
            200_00000000,
            Some(xudt_code_hash.clone()),
            Some(type_args.clone()),
        );

        let outputs = vec![make_output_with_lock(
            ckb_owner,
            standard_lock,
            vec![0x22; 20],
            200_00000000,
            Some(xudt_code_hash),
            Some(type_args),
        )];

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x40; 32],
            block_hash: &[0xC0; 32],
            tx_index: 1,
            block_number: 5000,
            timestamp: 1_700_200_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![input.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let detectors: Vec<Box<dyn ProtocolDetector>> = vec![Box::new(RgbppDetector::new(network))];
        let actions_list = build_tx_actions_for_block(network, &[tx], &detectors).unwrap();

        assert_eq!(actions_list.len(), 1);
        let actions = &actions_list[0];

        // Protocol actions are TX-level; check for leap_to_ckb
        assert!(actions
            .protocol_actions
            .iter()
            .any(|a| a.protocol == "rgbpp" && a.action == "leap_to_ckb"));

        // Both participants should have TAG_PROTOCOL
        let ckb_p = find_participant(actions, ckb_owner);
        assert!(ckb_p.tags & TAG_PROTOCOL != 0);

        let rgbpp_p = find_participant(actions, rgbpp_owner);
        assert!(rgbpp_p.tags & TAG_PROTOCOL != 0);
    }

    /// resync/protocol-pairs: a standard lock (no protocol, no lock call) is a
    /// pair the registry's standard locks run: their registered references
    /// and their binaries by the data hash types. The default lock's code
    /// hash by `data` (no such binary runs) is a lock the transaction calls;
    /// its binary by `data1` (the default lock's code) is not.
    #[test]
    fn standard_locks_are_the_pairs_they_run() {
        let network = crate::parser::registry::Network::Mainnet;
        let default_lock = crate::rpc::parse_hex_to_bytes(
            "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8",
        );
        let default_binary = crate::rpc::parse_hex_to_bytes(
            "0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649",
        );
        let called = |code_hash: &[u8], hash_type: i16| -> Vec<(Vec<u8>, i16)> {
            let input = make_input_with_lock(
                0xAA,
                default_lock.clone(),
                vec![0x22; 20],
                200_00000000,
                None,
                None,
            );
            let outputs = [make_output_with_lock(
                0xAB,
                code_hash.to_vec(),
                vec![0x33; 20],
                200_00000000,
                None,
                None,
            )];
            let tx = TxView {
                unread_item_type_scripts: Vec::new(),
                rereads: Vec::new(),
                tx_hash: &[0x42; 32],
                block_hash: &[0xC2; 32],
                tx_index: 1,
                block_number: 5002,
                timestamp: 1_700_200_020,
                is_cellbase: false,
                dotbit_action: None,
                inputs: vec![input.view()],
                outputs: outputs.iter().map(|o| o.view()).collect(),
            };
            // the sender's lock stays the default lock by type
            let mut tx = with_lock_by(&tx, code_hash, hash_type);
            tx.inputs[0].lock_hash_type = 1;
            build_tx_actions_for_block(network, &[tx], &[]).unwrap()[0]
                .lock_calls
                .iter()
                .map(|call| (call.lock_code_hash.clone(), call.lock_hash_type))
                .collect()
        };
        assert!(
            called(&default_lock, 1).is_empty(),
            "the default lock by type"
        );
        assert!(
            called(&default_binary, 2).is_empty(),
            "the default lock's binary by data1 runs the default lock"
        );
        assert_eq!(
            called(&default_lock, 0),
            vec![(default_lock.clone(), 0)],
            "the default lock's code hash by data runs nothing registered"
        );
    }

    /// resync/protocol-pairs: the RGB++ lock and the BTC time lock are
    /// protocol locks by their registered pairs only. A cell under either code
    /// hash by `data` (a pair anyone can lock a cell with; no such binary
    /// runs) writes no RGB++ action and stays a called lock.
    #[test]
    fn rgbpp_locks_act_only_by_their_registered_pairs() {
        let network = crate::parser::registry::Network::Mainnet;
        let rgbpp_code_hash = crate::rpc::parse_hex_to_bytes(RGBPP_LOCK_CODE_HASH_MAINNET);
        let btc_time_code_hash =
            crate::rpc::parse_hex_to_bytes(crate::parser::rgbpp::BTC_TIME_LOCK_CODE_HASH_MAINNET);
        let xudt_code_hash = vec![0x77; 32];
        let type_args = vec![0x88; 32];
        let detectors: Vec<Box<dyn ProtocolDetector>> = vec![Box::new(RgbppDetector::new(network))];
        for (code_hash, args) in [
            (
                rgbpp_code_hash,
                make_rgbpp_lock_args(
                    0,
                    "1111111111111111111111111111111111111111111111111111111111111111",
                ),
            ),
            (btc_time_code_hash, vec![0x5a; 80]),
        ] {
            let input = make_input_with_lock(
                0xAA,
                code_hash.clone(),
                args,
                200_00000000,
                Some(xudt_code_hash.clone()),
                Some(type_args.clone()),
            );
            let outputs = [make_output_with_lock(
                0xAB,
                vec![0x11; 32],
                vec![0x22; 20],
                200_00000000,
                Some(xudt_code_hash.clone()),
                Some(type_args.clone()),
            )];
            let tx = TxView {
                unread_item_type_scripts: Vec::new(),
                rereads: Vec::new(),
                tx_hash: &[0x41; 32],
                block_hash: &[0xC1; 32],
                tx_index: 1,
                block_number: 5001,
                timestamp: 1_700_200_010,
                is_cellbase: false,
                dotbit_action: None,
                inputs: vec![input.view()],
                outputs: outputs.iter().map(|o| o.view()).collect(),
            };
            assert_protocol_runs_only_its_pair(&tx, &detectors, &[&code_hash], "rgbpp");
        }
    }

    #[test]
    fn test_rgbpp_transfer() {
        let network = crate::parser::registry::Network::Mainnet;
        // Input and output both have rgbpp lock + same type but different BTC UTXO args.
        // Different lock_args means different lock_script_hash, so we use different owner bytes.
        let input_owner = 0xAA;
        let output_owner = 0xAB;

        let rgbpp_code_hash = crate::rpc::parse_hex_to_bytes(RGBPP_LOCK_CODE_HASH_MAINNET);
        let xudt_code_hash = vec![0x77; 32];
        let type_args = vec![0x88; 32];

        let input_args = make_rgbpp_lock_args(
            0,
            "1111111111111111111111111111111111111111111111111111111111111111",
        );
        let output_args = make_rgbpp_lock_args(
            1,
            "2222222222222222222222222222222222222222222222222222222222222222",
        );

        let input = make_input_with_lock(
            input_owner,
            rgbpp_code_hash.clone(),
            input_args,
            200_00000000,
            Some(xudt_code_hash.clone()),
            Some(type_args.clone()),
        );

        // Output with different rgbpp lock args (different BTC UTXO) = different lock_script_hash
        let outputs = vec![make_output_with_lock(
            output_owner,
            rgbpp_code_hash,
            output_args,
            200_00000000,
            Some(xudt_code_hash),
            Some(type_args),
        )];

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x41; 32],
            block_hash: &[0xC1; 32],
            tx_index: 1,
            block_number: 5001,
            timestamp: 1_700_200_010,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![input.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let detectors: Vec<Box<dyn ProtocolDetector>> = vec![Box::new(RgbppDetector::new(network))];
        let actions_list = build_tx_actions_for_block(network, &[tx], &detectors).unwrap();

        assert_eq!(actions_list.len(), 1);
        let actions = &actions_list[0];

        // Protocol actions are TX-level; check for transfer
        let transfer_action = actions
            .protocol_actions
            .iter()
            .find(|a| a.protocol == "rgbpp" && a.action == "transfer")
            .expect("should have rgbpp transfer action");

        // Both participants should have TAG_PROTOCOL
        let input_p = find_participant(actions, input_owner);
        assert!(input_p.tags & TAG_PROTOCOL != 0);

        let output_p = find_participant(actions, output_owner);
        assert!(output_p.tags & TAG_PROTOCOL != 0);

        // Verify metadata contains btcTxid
        let metadata = transfer_action.metadata_value().unwrap();
        assert!(metadata.get("btcTxid").is_some());
        assert!(metadata.get("outIndex").is_some());
    }

    #[test]
    fn test_no_rgbpp_action_for_standard_locks() {
        let network = crate::parser::registry::Network::Mainnet;
        // No rgbpp locks in tx — expect no protocol actions
        let alice = 0xAA;
        let bob = 0xBB;
        let standard_lock = vec![0x11; 32];
        let xudt_code_hash = vec![0x77; 32];
        let type_args = vec![0x88; 32];

        let input = make_input_with_lock(
            alice,
            standard_lock.clone(),
            vec![0x22; 20],
            200_00000000,
            Some(xudt_code_hash.clone()),
            Some(type_args.clone()),
        );

        let outputs = vec![make_output_with_lock(
            bob,
            standard_lock,
            vec![0x33; 20],
            200_00000000,
            Some(xudt_code_hash),
            Some(type_args),
        )];

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x42; 32],
            block_hash: &[0xC2; 32],
            tx_index: 1,
            block_number: 5002,
            timestamp: 1_700_200_020,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![input.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let detectors: Vec<Box<dyn ProtocolDetector>> = vec![Box::new(RgbppDetector::new(network))];
        let actions_list = build_tx_actions_for_block(network, &[tx], &detectors).unwrap();

        assert_eq!(actions_list.len(), 1);
        assert!(
            actions_list[0].protocol_actions.is_empty(),
            "no rgbpp actions expected for standard-lock-only tx"
        );
    }

    #[test]
    fn test_protocol_detector_might_apply_filters_irrelevant_tx() {
        let network = crate::parser::registry::Network::Mainnet;
        use super::super::fiber_detector::FiberDetector;
        use super::super::rgbpp_detector::RgbppDetector;
        use super::super::stablepp_detector::StableppDetector;
        use super::super::utxoswap_detector::UtxoSwapDetector;

        let plain_lock = vec![0u8; 32];
        let input_lock_hash = vec![0xAA; 32];
        let input_lock_args = vec![0x22; 20];
        let input_data: Vec<u8> = vec![];
        let output_lock_args = vec![0x33; 20];
        let output_lock_hash = vec![0xBB; 32];
        let output_data: Vec<u8> = vec![];

        // Build a TxView with plain lock code_hash on input and output (no protocol scripts)
        let input = InputCellView {
            previous_tx_hash: &[0u8; 32],
            previous_output_index: 0,
            lock_script_hash: &input_lock_hash,
            lock_code_hash: &plain_lock,
            lock_hash_type: 1,
            lock_args: &input_lock_args,
            capacity: 200_00000000,
            occupied_capacity: 61_00000000,
            type_code_hash: None,
            type_hash_type: None,
            type_script_hash: None,
            type_args: None,
            udt_amount: None,
            item_id: None,
            dotcell: None,
            data_size: 0,
            data: &input_data,
            is_dao_withdraw_request: false,
            dao_compensation: None,
        };

        let output = OutputCellView {
            capacity: 200_00000000,
            lock_code_hash: &plain_lock,
            lock_hash_type: 1,
            lock_args: &output_lock_args,
            lock_script_hash: &output_lock_hash,
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            type_script_hash: None,
            data_hash: &[],
            data_size: 0,
            data: &output_data,
            item: None,
        };

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x99; 32],
            block_hash: &[0xCC; 32],
            tx_index: 1,
            block_number: 1000,
            timestamp: 1_700_100_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![input],
            outputs: vec![output],
        };

        let rgbpp = RgbppDetector::new(network);
        let fiber = FiberDetector::new(Network::Mainnet);
        let stablepp = StableppDetector::new(Network::Mainnet);
        let utxoswap = UtxoSwapDetector::new(Network::Mainnet);

        assert!(
            !rgbpp.might_apply(&tx),
            "rgbpp should not apply to plain tx"
        );
        assert!(
            !fiber.might_apply(&tx),
            "fiber should not apply to plain tx"
        );
        assert!(
            !stablepp.might_apply(&tx),
            "stablepp should not apply to plain tx"
        );
        assert!(
            !utxoswap.might_apply(&tx),
            "utxoswap should not apply to plain tx"
        );
    }

    #[test]
    fn test_might_apply_batch_empty_sets_returns_false() {
        let network = crate::parser::registry::Network::Mainnet;
        use super::super::fiber_detector::FiberDetector;
        use super::super::rgbpp_detector::RgbppDetector;
        use super::super::stablepp_detector::StableppDetector;
        use super::super::utxoswap_detector::UtxoSwapDetector;
        use std::collections::HashSet;

        let empty_locks: HashSet<[u8; 32]> = HashSet::new();
        let empty_types: HashSet<[u8; 32]> = HashSet::new();

        let rgbpp = RgbppDetector::new(network);
        let fiber = FiberDetector::new(Network::Mainnet);
        let stablepp = StableppDetector::new(Network::Mainnet);
        let utxoswap = UtxoSwapDetector::new(Network::Mainnet);

        assert!(!rgbpp.might_apply_batch(&empty_locks, &empty_types));
        assert!(!fiber.might_apply_batch(&empty_locks, &empty_types));
        assert!(!stablepp.might_apply_batch(&empty_locks, &empty_types));
        assert!(!utxoswap.might_apply_batch(&empty_locks, &empty_types));
    }

    #[test]
    fn test_might_apply_batch_with_matching_code_hash() {
        let network = crate::parser::registry::Network::Mainnet;
        use super::super::fiber_detector::FiberDetector;
        use super::super::rgbpp_detector::RgbppDetector;
        use super::super::stablepp_detector::StableppDetector;
        use super::super::utxoswap_detector::UtxoSwapDetector;
        use crate::parser::fiber::FUNDING_LOCK_CODE_HASH_MAINNET;
        use crate::parser::rgbpp::RGBPP_LOCK_CODE_HASH_MAINNET;
        use crate::parser::utxoswap::INTENT_LOCK_CODE_HASH_MAINNET;
        use crate::rpc::parse_hex_to_bytes;
        use std::collections::HashSet;

        let empty_types: HashSet<[u8; 32]> = HashSet::new();

        // RgbppDetector should match when rgbpp lock code_hash is in the set
        let rgbpp_hash = parse_hex_to_bytes(RGBPP_LOCK_CODE_HASH_MAINNET);
        let mut locks: HashSet<[u8; 32]> = HashSet::new();
        let mut h = [0u8; 32];
        h.copy_from_slice(&rgbpp_hash);
        locks.insert(h);
        let rgbpp = RgbppDetector::new(network);
        assert!(rgbpp.might_apply_batch(&locks, &empty_types));

        // FiberDetector should match when funding lock code_hash is in the set
        let fiber_hash = parse_hex_to_bytes(FUNDING_LOCK_CODE_HASH_MAINNET);
        let mut locks: HashSet<[u8; 32]> = HashSet::new();
        let mut h = [0u8; 32];
        h.copy_from_slice(&fiber_hash);
        locks.insert(h);
        let fiber = FiberDetector::new(Network::Mainnet);
        assert!(fiber.might_apply_batch(&locks, &empty_types));

        // StableppDetector should match when the corrected vault lock code_hash is in the set
        let stablepp_hash = parse_hex_to_bytes(
            "0x4ed68fcb7eaa4ff78d46a2fad88a32ce9caffd4b96a0a4bba96ff4871f018675",
        );
        let mut locks: HashSet<[u8; 32]> = HashSet::new();
        let mut h = [0u8; 32];
        h.copy_from_slice(&stablepp_hash);
        locks.insert(h);
        let stablepp = StableppDetector::new(Network::Mainnet);
        assert!(stablepp.might_apply_batch(&locks, &empty_types));

        // UtxoSwapDetector should match when intent lock code_hash is in the set
        let utxoswap_hash = parse_hex_to_bytes(INTENT_LOCK_CODE_HASH_MAINNET);
        let mut locks: HashSet<[u8; 32]> = HashSet::new();
        let mut h = [0u8; 32];
        h.copy_from_slice(&utxoswap_hash);
        locks.insert(h);
        let utxoswap = UtxoSwapDetector::new(Network::Mainnet);
        assert!(utxoswap.might_apply_batch(&locks, &empty_types));
    }

    #[test]
    fn test_might_apply_batch_unrelated_code_hash_returns_false() {
        let network = crate::parser::registry::Network::Mainnet;
        use super::super::fiber_detector::FiberDetector;
        use super::super::rgbpp_detector::RgbppDetector;
        use super::super::stablepp_detector::StableppDetector;
        use super::super::utxoswap_detector::UtxoSwapDetector;
        use std::collections::HashSet;

        // An unrelated code_hash should not trigger any detector
        let unrelated = [0xFFu8; 32];
        let mut locks: HashSet<[u8; 32]> = HashSet::new();
        locks.insert(unrelated);
        let mut types: HashSet<[u8; 32]> = HashSet::new();
        types.insert(unrelated);

        assert!(!RgbppDetector::new(network,).might_apply_batch(&locks, &types));
        assert!(!FiberDetector::new(Network::Mainnet).might_apply_batch(&locks, &types));
        assert!(!StableppDetector::new(Network::Mainnet).might_apply_batch(&locks, &types));
        assert!(!UtxoSwapDetector::new(Network::Mainnet).might_apply_batch(&locks, &types));
    }

    /// The production detector list is defined once and every production caller
    /// (live sync, bulk build, the API's pool mirror) takes it from here. If a
    /// detector is dropped from that single list, the protocol it recognises
    /// silently disappears from activities — so assert each one is present by
    /// its own batch pre-filter, which is the cheapest observable proof.
    #[test]
    fn test_production_detectors_contain_every_protocol() {
        use crate::parser::fiber::FUNDING_LOCK_CODE_HASH_MAINNET;
        use crate::parser::rgbpp::RGBPP_LOCK_CODE_HASH_MAINNET;
        use crate::parser::stablepp::INTENT_LOCK_CODE_HASH_MAINNET as STABLEPP_INTENT_LOCK_CODE_HASH_MAINNET;
        use crate::parser::utxoswap::INTENT_LOCK_CODE_HASH_MAINNET;
        use crate::rpc::parse_hex_to_bytes;
        use std::collections::HashSet;

        for network in [Network::Mainnet, Network::Testnet] {
            let detectors = production_detectors(network);
            let empty_types: HashSet<[u8; 32]> = HashSet::new();

            for (label, code_hash_hex) in [
                ("rgbpp", RGBPP_LOCK_CODE_HASH_MAINNET),
                ("fiber", FUNDING_LOCK_CODE_HASH_MAINNET),
                ("stablepp", STABLEPP_INTENT_LOCK_CODE_HASH_MAINNET),
                ("utxoswap", INTENT_LOCK_CODE_HASH_MAINNET),
            ] {
                let mut lock_code_hash = [0u8; 32];
                lock_code_hash.copy_from_slice(&parse_hex_to_bytes(code_hash_hex));
                let mut locks: HashSet<[u8; 32]> = HashSet::new();
                locks.insert(lock_code_hash);

                assert!(
                    detectors
                        .iter()
                        .any(|d| d.might_apply_batch(&locks, &empty_types)),
                    "production detector list ({network:?}) is missing the {label} detector"
                );
            }

            // `.cell` is detected from the name cell's TYPE script, not a lock.
            let empty_locks: HashSet<[u8; 32]> = HashSet::new();
            for (label, code_hash_hex) in [
                (
                    "dotcell mainnet",
                    crate::parser::test_helpers::real_dotcell::ACCOUNT_TYPE_CODE_HASH_MAINNET,
                ),
                (
                    "dotcell testnet",
                    crate::parser::test_helpers::real_dotcell::ACCOUNT_TYPE_CODE_HASH_TESTNET,
                ),
            ] {
                let mut type_code_hash = [0u8; 32];
                type_code_hash.copy_from_slice(&parse_hex_to_bytes(code_hash_hex));
                let mut types: HashSet<[u8; 32]> = HashSet::new();
                types.insert(type_code_hash);

                assert!(
                    detectors
                        .iter()
                        .any(|d| d.might_apply_batch(&empty_locks, &types)),
                    "production detector list ({network:?}) is missing the {label} detector"
                );
            }
        }
    }

    /// The production entry point must run the production list, not an empty
    /// one: a tx that only a detector can explain has to come back explained.
    #[test]
    fn test_build_tx_actions_with_production_detectors_runs_the_detectors() {
        use crate::parser::rgbpp::RGBPP_LOCK_CODE_HASH_MAINNET;
        use crate::rpc::parse_hex_to_bytes;

        let rgbpp_lock_code_hash = parse_hex_to_bytes(RGBPP_LOCK_CODE_HASH_MAINNET);
        let type_script_hash = vec![0x77u8; 32];
        let type_code_hash = parse_hex_to_bytes(
            "0x50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95",
        );
        let owner_lock_hash = vec![0xB1u8; 32];
        let rgbpp_lock_script_hash = vec![0xA1u8; 32];
        let btc_txid_args = vec![0x01u8; 36];
        let owner_args = vec![0x02u8; 20];
        let amount_le = 1000u128.to_le_bytes().to_vec();
        let tx_hash = vec![0x01u8; 32];
        let block_hash = vec![0x02u8; 32];

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &tx_hash,
            block_hash: &block_hash,
            tx_index: 0,
            block_number: 100,
            timestamp: 1_700_000_000_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![InputCellView {
                previous_tx_hash: &tx_hash,
                previous_output_index: 0,
                lock_script_hash: &rgbpp_lock_script_hash,
                lock_code_hash: &rgbpp_lock_code_hash,
                lock_hash_type: 1,
                lock_args: &btc_txid_args,
                capacity: 20_000_000_000,
                occupied_capacity: 15_000_000_000,
                type_code_hash: Some(&type_code_hash),
                type_hash_type: Some(1),
                type_script_hash: Some(&type_script_hash),
                type_args: Some(&[]),
                udt_amount: Some(1000),
                item_id: None,
                dotcell: None,
                data_size: 0,
                data: &[],
                is_dao_withdraw_request: false,
                dao_compensation: None,
            }],
            outputs: vec![OutputCellView {
                capacity: 20_000_000_000,
                lock_code_hash: &[0x99u8; 32],
                lock_hash_type: 1,
                lock_args: &owner_args,
                lock_script_hash: &owner_lock_hash,
                type_code_hash: Some(&type_code_hash),
                type_hash_type: Some(1),
                type_args: Some(&[]),
                type_script_hash: Some(&type_script_hash),
                data_hash: &[0u8; 32],
                data_size: 16,
                data: &amount_le,
                item: None,
            }],
        };

        let actions_list =
            build_tx_actions_with_production_detectors(&[tx], Network::Mainnet).unwrap();
        assert!(
            actions_list[0]
                .protocol_actions
                .iter()
                .any(|a| a.protocol == "rgbpp"),
            "production entry point must run the production detectors; got {:?}",
            actions_list[0].protocol_actions
        );
    }

    // ---- C7: the recognised type codes that ran ----

    /// Stable++ Asset (mainnet), an xUDT-compatible token code the classifier recognises.
    fn c7_udt_code() -> Vec<u8> {
        crate::rpc::parse_hex_to_bytes(
            "0x26a33e0815888a4a0614a0b7d09fa951e0993ff21e55905510104a0b1312032b",
        )
    }

    fn c7_udt_input(owner: u8, amount: u128) -> OwnedInput {
        let mut input = make_input(owner, 200_00000000, 102_00000000);
        input.type_code_hash = Some(c7_udt_code());
        input.type_script_hash = Some(vec![0x71; 32]);
        input.type_hash_type = Some(1);
        input.type_args = Some(vec![0x36; 32]);
        input.udt_amount = Some(amount);
        input
    }

    fn c7_udt_output(owner: u8, amount: u128) -> OwnedOutput {
        let mut output = make_output(
            owner,
            200_00000000,
            Some(c7_udt_code()),
            Some(vec![0x71; 32]),
            Some(vec![0x36; 32]),
            amount.to_le_bytes().to_vec(),
        );
        output.type_hash_type = Some(1);
        output
    }

    fn c7_tx<'a>(inputs: &'a [OwnedInput], outputs: &'a [OwnedOutput]) -> TxView<'a> {
        TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0xC7; 32],
            block_hash: &[0xBB; 32],
            tx_index: 1,
            block_number: 2000,
            timestamp: 1_700_000_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: inputs.iter().map(|i| i.view()).collect(),
            outputs: outputs.iter().map(|o| o.view()).collect(),
        }
    }

    fn c7_code(code_hash: &[u8], hash_type: i16) -> ckbadger_store::types::TypeCode {
        ckbadger_store::types::TypeCode {
            code_hash: code_hash.try_into().unwrap(),
            hash_type,
        }
    }

    /// Every type script code the classifier recognises that ran, on an input or an output, is
    /// recorded once (code hash, hash type), sorted; a code it does not recognise stays a type
    /// call with its args and is not recorded here.
    #[test]
    fn the_recognized_type_codes_are_every_recognised_code_that_ran_once() {
        let dao_code = crate::rpc::parse_hex_to_bytes(crate::parser::dao::DAO_CODE_HASH);
        let inputs = [c7_udt_input(0xAA, 60), c7_udt_input(0xAA, 40)];
        let mut dao_deposit = make_output(
            0xDD,
            1000_00000000,
            Some(dao_code.clone()),
            Some(vec![0x82; 32]),
            Some(vec![]),
            vec![0; 8],
        );
        dao_deposit.type_hash_type = Some(1);
        let mut unknown = make_output(
            0xCC,
            200_00000000,
            Some(vec![0x3a; 32]),
            Some(vec![0x3b; 32]),
            Some(vec![0x01]),
            vec![],
        );
        unknown.type_hash_type = Some(1);
        let outputs = [c7_udt_output(0xBB, 100), dao_deposit, unknown];
        let actions = build_tx_actions_for_block_no_detectors(&[c7_tx(&inputs, &outputs)])
            .unwrap()
            .remove(0);
        let mut expected = vec![c7_code(&c7_udt_code(), 1), c7_code(&dao_code, 1)];
        expected.sort();
        assert_eq!(actions.recognized_type_codes, expected);
        assert_eq!(actions.type_calls.len(), 1, "{:?}", actions.type_calls);
        assert_eq!(actions.type_calls[0].type_code_hash, vec![0x3a; 32]);
        assert_eq!(actions.type_calls[0].type_args, vec![0x01]);
    }

    /// The case the list is for: a wallet merging its own token cells changes no amount, so no item
    /// delta says the token's code ran. The row records the code, and the owner's tags say a type
    /// script ran that moved none of its items (TAG_TYPE_CALL): the transaction counts under Script,
    /// as an unrecognised call does, not as a CKB transfer.
    #[test]
    fn a_wallet_merging_its_own_token_cells_records_the_code_and_is_a_script_call() {
        let inputs = [c7_udt_input(0xAA, 60), c7_udt_input(0xAA, 40)];
        let outputs = [c7_udt_output(0xAA, 100)];
        let actions = build_tx_actions_for_block_no_detectors(&[c7_tx(&inputs, &outputs)])
            .unwrap()
            .remove(0);
        assert_eq!(
            actions.recognized_type_codes,
            vec![c7_code(&c7_udt_code(), 1)]
        );
        assert!(actions.type_calls.is_empty());
        let owner = find_participant(&actions, 0xAA);
        assert!(owner.item_deltas.is_empty(), "{:?}", owner.item_deltas);
        assert_ne!(owner.tags & TAG_TYPE_CALL, 0, "tags {:#b}", owner.tags);
        assert_eq!(
            ckbadger_store::classify_global_bucket(&actions),
            Some(ckbadger_store::GlobalBucket::Script)
        );
    }

    /// A token that changed hands keeps its kind: the code is recorded, the parties carry the
    /// token's tag, and none carries the type-call tag.
    #[test]
    fn a_token_transfer_records_its_code_and_stays_a_token() {
        let inputs = [c7_udt_input(0xAA, 100)];
        let outputs = [c7_udt_output(0xBB, 30), c7_udt_output(0xAA, 70)];
        let actions = build_tx_actions_for_block_no_detectors(&[c7_tx(&inputs, &outputs)])
            .unwrap()
            .remove(0);
        assert_eq!(
            actions.recognized_type_codes,
            vec![c7_code(&c7_udt_code(), 1)]
        );
        for party in &actions.participants {
            assert_ne!(party.tags & TAG_TOKEN, 0, "tags {:#b}", party.tags);
            assert_eq!(party.tags & TAG_TYPE_CALL, 0, "tags {:#b}", party.tags);
        }
        assert_eq!(
            ckbadger_store::classify_global_bucket(&actions),
            Some(ckbadger_store::GlobalBucket::Token)
        );
    }

    /// resync fix round T1 (tests report SHOULD-1): a recognised code that ran on an INPUT only is
    /// recorded. A full burn of a token to plain CKB: two token cells in, no token cell out. The
    /// code ran (the inputs' type script) and the row says so.
    #[test]
    fn a_token_burned_in_full_records_its_code_from_the_inputs_alone() {
        let inputs = [c7_udt_input(0xAA, 60), c7_udt_input(0xAA, 40)];
        let outputs = [make_output(0xAA, 399_00000000, None, None, None, vec![])];
        let actions = build_tx_actions_for_block_no_detectors(&[c7_tx(&inputs, &outputs)])
            .unwrap()
            .remove(0);
        assert_eq!(
            actions.recognized_type_codes,
            vec![c7_code(&c7_udt_code(), 1)],
            "the token's code ran on the inputs alone"
        );
        assert!(actions.type_calls.is_empty(), "{:?}", actions.type_calls);
    }

    /// T1, the DAO: a withdrawal's completion consumes the withdrawing cell (the DAO type) and
    /// creates plain CKB. The DAO's code ran on the input alone, and the row records it.
    #[test]
    fn a_dao_withdrawal_completion_records_the_dao_code_from_its_input_alone() {
        let dao_code = crate::rpc::parse_hex_to_bytes(crate::parser::dao::DAO_CODE_HASH);
        let mut withdrawing = make_input(0xAA, 1000_00000000, 102_00000000);
        withdrawing.type_code_hash = Some(dao_code.clone());
        withdrawing.type_hash_type = Some(1);
        withdrawing.type_script_hash = Some(vec![0x82; 32]);
        withdrawing.type_args = Some(vec![]);
        withdrawing.data = 1_000u64.to_le_bytes().to_vec();
        withdrawing.is_dao_withdraw_request = true;
        withdrawing.dao_compensation = Some(5_00000000);
        let inputs = [withdrawing];
        let outputs = [make_output(0xAA, 1004_00000000, None, None, None, vec![])];
        let actions = build_tx_actions_for_block_no_detectors(&[c7_tx(&inputs, &outputs)])
            .unwrap()
            .remove(0);
        assert_eq!(
            actions.recognized_type_codes,
            vec![c7_code(&dao_code, 1)],
            "the DAO's code ran on the input alone"
        );
    }

    /// A type script with no hash type is an invariant violation, named with its code hash, never
    /// classified or recorded as some default: the one rule of `classify_input` /
    /// `classify_output` (resync/protocol-pairs), which C7's list records under (re-pinned at the
    /// merge into resync/final: C7 refused it with a second error of its own).
    #[test]
    fn a_type_script_without_its_hash_type_is_an_error() {
        let inputs = [c7_udt_input(0xAA, 100)];
        let outputs = [c7_udt_output(0xAA, 100)];
        let mut tx = c7_tx(&inputs, &outputs);
        // the view the builder reads, with no hash type beside the type's code
        tx.inputs[0].type_hash_type = None;
        let err = build_tx_actions_for_block_no_detectors(&[tx])
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("a type script without a hash type")
                && err.contains(&hex::encode(c7_udt_code())),
            "{err}"
        );
    }

    // ---- The senders bit (TAG_INPUT) ----

    /// A participant carries `TAG_INPUT` exactly when its lock is the lock of
    /// at least one of the transaction's inputs: the payer of a transfer, a
    /// self transfer's one lock, each of two payers; never a payee holding no
    /// input, never a cellbase's party. The addr_txs side (`has_inputs`) says
    /// the same, from the same field.
    #[test]
    fn senders_bit_marks_exactly_the_locks_of_the_inputs() {
        let network = crate::parser::registry::Network::Mainnet;
        for owned in legacy_fixture_txs() {
            let tx = owned.view();
            let input_locks: std::collections::BTreeSet<&[u8]> =
                tx.inputs.iter().map(|i| i.lock_script_hash).collect();
            let built = build_tx_actions_for_block_with_io(network, std::slice::from_ref(&tx), &[])
                .unwrap()
                .remove(0);
            for (p, io) in built.actions.participants.iter().zip(&built.participant_io) {
                let holds = input_locks.contains(p.id.as_bytes());
                assert_eq!(
                    p.sent(),
                    holds,
                    "{}: participant 0x{} tags {:#b}",
                    owned.name,
                    hex::encode(p.id.as_bytes()),
                    p.tags
                );
                assert_eq!(io.has_inputs, holds, "{}", owned.name);
            }
            if owned.is_cellbase {
                assert!(
                    built.actions.participants.iter().all(|p| !p.sent()),
                    "a cellbase has no sender"
                );
            }
        }
    }

    /// The edge the rule decides: an input of zero capacity is still an input
    /// ("its lock is the lock of at least one input", not "its inputs' capacity
    /// is above zero"), and an output of zero capacity still an output. The
    /// chain holds no such cell (every cell's capacity covers its occupied
    /// bytes), so the rule and the capacity test agree on chain; the builder
    /// decides by the cell being there.
    #[test]
    fn a_zero_capacity_input_still_makes_its_lock_a_sender() {
        let network = crate::parser::registry::Network::Mainnet;
        let input = make_input(0x11, 0, 0);
        let output = make_output(0x22, 0, None, None, None, vec![]);
        let tx = one_transfer_tx(&input, &output);
        let built = build_tx_actions_for_block_with_io(network, &[tx], &[])
            .unwrap()
            .remove(0);
        let payer = find_participant(&built.actions, 0x11);
        let payee = find_participant(&built.actions, 0x22);
        assert!(payer.sent(), "tags {:#b}", payer.tags);
        assert!(!payee.sent(), "tags {:#b}", payee.tags);
        let io = |id: &ParticipantDelta| {
            let at = built
                .actions
                .participants
                .iter()
                .position(|p| p.id == id.id)
                .unwrap();
            built.participant_io[at]
        };
        assert_eq!(
            io(payer),
            ParticipantIo {
                has_inputs: true,
                has_outputs: false
            }
        );
        assert_eq!(
            io(payee),
            ParticipantIo {
                has_inputs: false,
                has_outputs: true
            }
        );
    }

    /// A party a protocol names and whose lock holds no cell in the
    /// transaction did not send; a named party that IS a cell owner who spent
    /// keeps that owner's bit.
    #[test]
    fn a_named_party_sends_only_as_the_cell_owner_it_is() {
        let network = crate::parser::registry::Network::Mainnet;
        let input = make_input(0x11, 1000, 61);
        let output = make_output(0x11, 990, None, None, None, vec![]);
        for (named, sent) in [
            (ParticipantId::LockPrefix([0x77; 20]), false),
            (ParticipantId::LockPrefix([0x11; 20]), true),
        ] {
            let detectors: Vec<Box<dyn ProtocolDetector>> =
                vec![Box::new(test_detectors::NamingDetector {
                    id: named,
                    delta_negative: false,
                    roles: participant_roles::OWNER_TO,
                })];
            let built = build_tx_actions_for_block_with_io(
                network,
                &[one_transfer_tx(&input, &output)],
                &detectors,
            )
            .unwrap()
            .remove(0);
            let owner = find_participant(&built.actions, 0x11);
            assert!(owner.sent(), "the spending owner sent");
            let party = built
                .actions
                .participants
                .iter()
                .find(|p| p.id == named || (sent && p.id == ParticipantId::Lock([0x11; 32])))
                .unwrap();
            assert_eq!(party.sent(), sent, "{named:?}");
        }
    }

    // ---- Phase 1a: protocol-named participants ----

    fn one_transfer_tx<'a>(input: &'a OwnedInput, output: &'a OwnedOutput) -> TxView<'a> {
        TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0xAA; 32],
            block_hash: &[0xBB; 32],
            tx_index: 1,
            block_number: 7,
            timestamp: 0,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![input.view()],
            outputs: vec![output.view()],
        }
    }

    #[test]
    fn named_prefix_participant_without_cell_becomes_standalone_participant() {
        let network = crate::parser::registry::Network::Mainnet;
        let input = make_input(0x11, 1000, 61);
        let output = make_output(0x11, 990, None, None, None, vec![]);
        let tx = one_transfer_tx(&input, &output);
        let detectors: Vec<Box<dyn ProtocolDetector>> =
            vec![Box::new(test_detectors::NamingDetector {
                id: ParticipantId::LockPrefix([0x77; 20]),
                delta_negative: false,
                roles: participant_roles::OWNER_TO,
            })];
        let built = build_tx_actions_for_block_with_io(network, &[tx], &detectors)
            .unwrap()
            .remove(0);
        let a = &built.actions;
        assert_eq!(a.participants.len(), 2);
        assert_eq!(a.participants[0].id, ParticipantId::Lock([0x11; 32])); // Lock 先
        let named = &a.participants[1];
        assert_eq!(named.id, ParticipantId::LockPrefix([0x77; 20]));
        assert_eq!((named.ckb_delta, named.used_delta), (0, 0));
        assert_eq!(named.item_deltas.len(), 1);
        assert_eq!(named.roles, participant_roles::OWNER_TO);
        assert_ne!(named.tags & TAG_IDENTITY, 0);
        assert_ne!(named.tags & TAG_PROTOCOL, 0);
        assert_eq!(
            built.participant_io[1],
            ParticipantIo {
                has_inputs: false,
                has_outputs: false
            }
        );
        assert_eq!(
            built.participant_io[0],
            ParticipantIo {
                has_inputs: true,
                has_outputs: true
            }
        );
    }

    #[test]
    fn named_prefix_participant_merges_into_matching_lock_participant() {
        let network = crate::parser::registry::Network::Mainnet;
        let input = make_input(0x11, 1000, 61);
        let output = make_output(0x11, 990, None, None, None, vec![]);
        let tx = one_transfer_tx(&input, &output);
        let mut p = [0u8; 20];
        p.copy_from_slice(&[0x11; 20]);
        let detectors: Vec<Box<dyn ProtocolDetector>> =
            vec![Box::new(test_detectors::NamingDetector {
                id: ParticipantId::LockPrefix(p),
                delta_negative: true,
                roles: participant_roles::OWNER_FROM,
            })];
        let built = build_tx_actions_for_block_with_io(network, &[tx], &detectors)
            .unwrap()
            .remove(0);
        assert_eq!(
            built.actions.participants.len(),
            1,
            "前缀参与方并入同前缀的 Lock 参与方"
        );
        let only = &built.actions.participants[0];
        assert_eq!(only.id, ParticipantId::Lock([0x11; 32]));
        assert_eq!(only.ckb_delta, -10);
        assert!(only
            .item_deltas
            .iter()
            .any(|d| matches!(d.kind, ItemKind::Identity(_)) && d.negative));
        assert_eq!(only.roles, participant_roles::OWNER_FROM);
    }

    #[test]
    fn two_lock_participants_sharing_a_prefix_is_an_error() {
        let network = crate::parser::registry::Network::Mainnet;
        let input = make_input(0x11, 1000, 61);
        let mut other = make_output(0x11, 990, None, None, None, vec![]);
        other.lock_script_hash[31] = 0x00; // 同前 20 字节，不同完整哈希
        let tx = one_transfer_tx(&input, &other);
        let mut p = [0u8; 20];
        p.copy_from_slice(&[0x11; 20]);
        let detectors: Vec<Box<dyn ProtocolDetector>> =
            vec![Box::new(test_detectors::NamingDetector {
                id: ParticipantId::LockPrefix(p),
                delta_negative: false,
                roles: 0,
            })];
        let err = build_tx_actions_for_block_with_io(network, &[tx], &detectors).unwrap_err();
        assert!(
            err.to_string().contains("ambiguous participant prefix"),
            "{err}"
        );
    }

    /// A transaction no protocol is involved in gets no named participants
    /// from any production detector — naming is a protocol fact, never a
    /// default.
    #[test]
    fn production_detectors_name_nobody_in_a_plain_transfer() {
        let input = make_input(0x11, 1000, 61);
        let output = make_output(0x22, 990, None, None, None, vec![]);
        let tx = one_transfer_tx(&input, &output);
        for network in [Network::Mainnet, Network::Testnet] {
            for d in production_detectors(network) {
                assert!(
                    d.name_participants(&tx).unwrap().is_empty(),
                    "a plain transfer names nobody"
                );
            }
        }
    }

    #[test]
    fn build_tx_actions_for_block_still_returns_plain_actions() {
        let network = crate::parser::registry::Network::Mainnet;
        // 兼容包装：无 detector 时与旧函数逐字段一致（participants 用 id 表达）
        let input = make_input(0x11, 1000, 61);
        let output = make_output(0x22, 990, None, None, None, vec![]);
        let tx = one_transfer_tx(&input, &output);
        let plain = build_tx_actions_for_block(network, &[tx], &[]).unwrap();
        assert_eq!(
            plain[0]
                .participants
                .iter()
                .map(|p| p.id)
                .collect::<Vec<_>>(),
            vec![
                ParticipantId::Lock([0x11; 32]),
                ParticipantId::Lock([0x22; 32])
            ]
        );
    }

    #[test]
    fn output_type_script_requires_its_args_even_when_empty() {
        let network = crate::parser::registry::Network::Mainnet;
        let input = make_input(0x11, 1000, 61);
        let mut output = make_output(0x22, 990, None, None, None, vec![]);
        output.type_code_hash = Some(vec![0x77; 32]);
        output.type_hash_type = Some(1);
        output.type_args = None;
        let tx = one_transfer_tx(&input, &output);
        let error = build_tx_actions_for_block(network, &[tx], &[]).unwrap_err();
        let message = format!("{error:#}");
        assert!(message.contains("type script args"), "{message}");
        assert!(message.contains("output 0"), "{message}");
        assert!(message.contains("block 7"), "{message}");
    }
}
