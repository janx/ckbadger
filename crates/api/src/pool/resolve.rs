//! One resolver from an uncommitted transaction to the cells it spends and
//! creates.
//!
//! Shared by the tx-pool mirror (which then runs the indexer's activity
//! interpreter over the result) and by the `/tx/{hash}` pending branch, so a
//! transaction's inputs are resolved exactly one way no matter which endpoint
//! asked.
//!
//! Resolution order is a DEFINITION, not a retry ladder:
//!   1. an output of a transaction the mirror's snapshot holds (a chained
//!      unconfirmed spend whose parent the mirror has already resolved);
//!   2. otherwise `outputs[index]` / `outputs_data[index]` of the parent
//!      transaction as the node returns it from `get_transaction(prev_tx_hash)`,
//!      each parent fetched once per call.
//!
//! Step 2 holds for every input of every uncommitted transaction: the node
//! answers `get_transaction` for committed AND pool transactions, and a
//! previous output is what its creating transaction says it is whether or not
//! it has been spent since. That is what lets `/tx/{hash}` serve a transaction
//! the node committed a moment ago (its inputs are spent by then), and lets a
//! chained pool spend resolve with the mirror switched off.
//!
//! A parent the node does not know leaves the input unresolved; the caller
//! retries (the mirror on its next poll, `/tx` with a 503). It is never filled
//! in from somewhere else, and never defaulted to zero. A node that fails to
//! answer is an error: "the node did not answer" and "the node does not know
//! this transaction" are different facts.
//!
//! A spent Nervos DAO withdraw-request cell additionally carries the exact
//! compensation completing its withdrawal pays (RFC-0023), priced from the
//! deposit block's and the request block's accumulated rates — two more
//! header reads per distinct block.
//!
//! Resolving through the node rather than the local store is deliberate: the
//! node holds the primitive truth, the store's `LiveCellInfo` carries no `data`
//! bytes (which DAO / `.bit` / UDT interpretation needs), and this path keeps
//! working while the indexer is still in bulk sync.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::Future;

use ckb_store_reader::RpcTransactionView;
use ckbadger_indexer::db::{InputCellView, OutputCellView, RereadView, TxView};
use ckbadger_indexer::parser::dao::{DaoParser, DaoPhase};
use ckbadger_indexer::parser::protocol_cell::{
    read_classified_cell, reads_back_with_consumed_side, CellProtocolFacts, ItemStandard,
    ProtocolCellBytes, ProtocolCellRead,
};
use ckbadger_indexer::parser::udt::UdtParser;
use ckbadger_store::types::{
    derive_dotcell_id, DotCellNameData, IdentityEntry, IdentityExtra, IdentityStandard,
};
use ckbadger_store::CkbadgerStore;
use futures::StreamExt;

use super::source::{
    parse_hash_type, parse_hex_bytes, parse_hex_hash32, parse_hex_u64, NodeHeader, NodeTxStatus,
    PoolSource,
};
use crate::utils::address::compute_script_hash;

/// A previous output, identified the way CKB identifies one.
pub type OutPointKey = ([u8; 32], u32);

/// How many node calls one resolution (or one mirror step) keeps in flight.
pub const TX_FETCH_CONCURRENCY: usize = 16;

/// Run `fetch` for every key with at most [`TX_FETCH_CONCURRENCY`] in flight,
/// returning the results in key order.
pub(crate) async fn fetch_bounded<K, T, F, Fut>(keys: Vec<K>, fetch: F) -> Vec<(K, T)>
where
    K: Copy,
    F: Fn(K) -> Fut,
    Fut: Future<Output = T>,
{
    futures::stream::iter(keys)
        .map(|key| {
            let pending = fetch(key);
            async move { (key, pending.await) }
        })
        .buffered(TX_FETCH_CONCURRENCY)
        .collect()
        .await
}

/// A cell resolved into everything the activity interpreter and the API need,
/// owned so the borrowed `TxView` can be built from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedCell {
    pub capacity: i64,
    pub lock_code_hash: Vec<u8>,
    pub lock_hash_type: i16,
    pub lock_args: Vec<u8>,
    pub lock_script_hash: Vec<u8>,
    pub type_code_hash: Option<Vec<u8>>,
    pub type_hash_type: Option<i16>,
    pub type_args: Option<Vec<u8>>,
    pub type_script_hash: Option<Vec<u8>>,
    pub data: Vec<u8>,
    /// Exact occupied capacity in shannons, through the one shared formula the
    /// indexer writes into `LiveCellInfo.occupied_capacity`.
    pub occupied_capacity: i64,
    /// UDT amount when this cell's type script is a UDT and its data carries a
    /// u128 amount. Mirrors the indexer's own rule: classify by
    /// (code_hash, hash_type), then parse; a short payload yields no amount
    /// rather than a zero.
    pub udt_amount: Option<u128>,
    /// The indexer's one read of this cell (`protocol_cell::read_classified_cell`,
    /// re-sync round C, rule 1), made once here with the witness at the cell's
    /// own output index in its creating transaction: the item it is, or
    /// `None` (no item protocol's cell, or one the read cannot read, an
    /// ordinary cell). The activity views take it (`OutputCellView::item`,
    /// `InputCellView::item_id`), never the data.
    pub protocol_item: Option<CellProtocolFacts>,
    /// The `.cell` name this cell carries: the name of [`Self::protocol_item`]
    /// when it is a `.cell` name. A `.cell` name's ownership lives in the
    /// cell's DATA, and the classifier learns a consumed name's previous state
    /// only from `InputCellView.dotcell`; leaving it empty would make every
    /// touch of an existing name read as a brand-new registration.
    pub dotcell: Option<DotCellNameData>,
    /// For a Nervos DAO withdraw-request cell spent as an input: the exact
    /// compensation completing its withdrawal pays, from the deposit and
    /// request headers' accumulated rates and THIS cell's occupied capacity
    /// (RFC-0023 counts the withdrawing cell's). Set only by
    /// [`resolve_previous_outputs`]; `None` for every other cell.
    pub dao_compensation: Option<i64>,
    /// A Nervos DAO cell's phase, read once here from its data by the
    /// indexer's one rule (`DaoParser::phase`); `None` for every cell of
    /// another type. A Nervos DAO cell whose data is not 8 bytes is read as
    /// one in no DAO lifecycle (`DaoPhase::Unspendable`, lane X7): no
    /// withdrawal request, no DAO action. A pending transaction that creates
    /// one is listed; one that spends one is refused
    /// ([`resolve_previous_outputs`]).
    pub dao_phase: Option<DaoPhase>,
    /// Whether the cell is under an item protocol's type script and the one
    /// read refused it (protocol infrastructure excluded): what the sync
    /// paths record with the unreadable-protocol marker. The mirror passes
    /// the outputs that are as the freeze rule's set, as both sync paths do
    /// (`TxView::unread_item_type_scripts`; lane "protocol drift", U).
    pub unread_item_protocol: bool,
}

impl ResolvedCell {
    /// `network` is the API's network (`ckb_network`), by which the one read
    /// names the `.cell` namespace; `own_witness` is the raw witness at the
    /// cell's own output index in its creating transaction (a `.cell` name's
    /// records), `None` when there is none.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        capacity: i64,
        lock_code_hash: Vec<u8>,
        lock_hash_type: i16,
        lock_args: Vec<u8>,
        type_script: Option<(Vec<u8>, i16, Vec<u8>)>,
        data: Vec<u8>,
        network: ckbadger_indexer::parser::registry::Network,
        own_witness: Option<&[u8]>,
    ) -> Result<Self, String> {
        let lock_script_hash =
            compute_script_hash(&lock_code_hash, lock_hash_type as u8, &lock_args);
        let occupied_capacity = ckbadger_common::dao::occupied_capacity_shannons(
            data.len(),
            lock_args.len(),
            type_script.as_ref().map(|(_, _, args)| args.len()),
        )
        .map_err(|e| format!("occupied capacity for pool cell: {e}"))?;

        let (
            type_code_hash,
            type_hash_type,
            type_args,
            type_script_hash,
            udt_amount,
            protocol_item,
        ) = match type_script {
            Some((code_hash, hash_type, args)) => {
                let script_hash = compute_script_hash(&code_hash, hash_type as u8, &args);
                let udt_amount = UdtParser::is_udt_code_hash_bytes(network, &code_hash, hash_type)
                    .and_then(|_| UdtParser::parse_amount(&data));
                // The one read: a cell under an item protocol's type script
                // it cannot read is an ordinary cell here as on both sync
                // paths, never an error.
                let read = read_classified_cell(
                    ProtocolCellBytes {
                        type_code_hash: &code_hash,
                        type_hash_type: hash_type,
                        type_args: &args,
                        type_script_hash: &script_hash,
                        data: &data,
                    },
                    network,
                    own_witness,
                );
                let unread =
                    matches!(&read, ProtocolCellRead::Unreadable(cell) if !cell.infrastructure);
                (
                    Some(code_hash),
                    Some(hash_type),
                    Some(args),
                    Some(script_hash),
                    udt_amount,
                    (read.into_item(), unread),
                )
            }
            None => (None, None, None, None, None, (None, false)),
        };
        let (protocol_item, unread_item_protocol) = protocol_item;
        let dotcell = match &protocol_item {
            Some(CellProtocolFacts::DotCell(facts)) => Some(facts.name.clone()),
            _ => None,
        };
        let is_dao =
            type_code_hash
                .as_deref()
                .zip(type_hash_type)
                .is_some_and(|(code_hash, hash_type)| {
                    DaoParser::is_dao_code_hash(network, code_hash, hash_type)
                });
        let dao_phase = is_dao.then(|| DaoParser::phase(&data));

        Ok(Self {
            capacity,
            lock_code_hash,
            lock_hash_type,
            lock_args,
            lock_script_hash,
            type_code_hash,
            type_hash_type,
            type_args,
            type_script_hash,
            data,
            occupied_capacity,
            udt_amount,
            protocol_item,
            dotcell,
            dao_compensation: None,
            dao_phase,
            unread_item_protocol,
        })
    }

    /// Whether this cell is a Nervos DAO withdraw *request* (phase 1 output):
    /// its phase ([`Self::dao_phase`]) is withdrawing.
    pub fn is_dao_withdraw_request(&self) -> bool {
        matches!(self.dao_phase, Some(DaoPhase::Withdrawing { .. }))
    }
}

/// Where step 1 of the resolution order looks: outputs of transactions that are
/// themselves in the pool.
pub trait PoolParentCells: Send + Sync {
    fn output_cell(&self, tx_hash: &[u8; 32], index: u32) -> Option<ResolvedCell>;
}

/// No pool parents — the `/tx/{hash}` branch when the mirror is off.
pub struct NoPoolParents;

impl PoolParentCells for NoPoolParents {
    fn output_cell(&self, _tx_hash: &[u8; 32], _index: u32) -> Option<ResolvedCell> {
        None
    }
}

impl PoolParentCells for HashMap<OutPointKey, ResolvedCell> {
    fn output_cell(&self, tx_hash: &[u8; 32], index: u32) -> Option<ResolvedCell> {
        self.get(&(*tx_hash, index)).cloned()
    }
}

/// One input of a pool transaction, with the cell it spends when that cell
/// could be resolved.
#[derive(Debug, Clone)]
pub struct ResolvedInput {
    pub previous_tx_hash: [u8; 32],
    pub previous_output_index: u32,
    pub since: String,
    pub cell: Option<ResolvedCell>,
}

/// An uncommitted transaction with its inputs resolved as far as the node
/// allows.
#[derive(Debug, Clone)]
pub struct ResolvedPoolTx {
    pub tx_hash: [u8; 32],
    pub inputs: Vec<ResolvedInput>,
    pub outputs: Vec<ResolvedCell>,
    pub witnesses: Vec<String>,
    /// The DAS ActionData action in `witnesses`, parsed by the indexer's own
    /// parser so a pending `.bit` transaction gets the same `dotbit:*`
    /// actions it will get once committed.
    pub dotbit_action: Option<String>,
    pub is_cellbase: bool,
}

impl ResolvedPoolTx {
    /// Outpoints whose cell could not be resolved. A cellbase's pseudo-input
    /// spends no cell, so it is never one of them.
    pub fn unresolved_inputs(&self) -> Vec<OutPointKey> {
        self.inputs
            .iter()
            .filter(|input| input.cell.is_none() && !is_cellbase_outpoint(&input.previous_tx_hash))
            .map(|input| (input.previous_tx_hash, input.previous_output_index))
            .collect()
    }

    /// A `TxView` over this transaction for the indexer's activity interpreter.
    ///
    /// `None` when any input is unresolved: with a missing input the spender's
    /// CKB position cannot be computed, and a position that is merely
    /// *probably* right is worse than none.
    ///
    /// The block fields are provisional (`block_number = 0`, zero block hash,
    /// `tx_index = 0`); callers render from the record's pool status, never
    /// from these, and API rows built from pool records carry null chain
    /// positions.
    ///
    /// `rereads` are the frozen items the transaction reads back with their
    /// consumed side ([`frozen_rereads`] over the store), as both sync paths
    /// pass them.
    pub fn tx_view<'a>(
        &'a self,
        zero_block_hash: &'a [u8; 32],
        timestamp_ms: i64,
        rereads: &'a [FrozenReread],
    ) -> Option<TxView<'a>> {
        let mut inputs = Vec::with_capacity(self.inputs.len());
        for input in &self.inputs {
            let cell = input.cell.as_ref()?;
            inputs.push(InputCellView {
                previous_tx_hash: &input.previous_tx_hash,
                previous_output_index: input.previous_output_index,
                lock_script_hash: &cell.lock_script_hash,
                lock_code_hash: &cell.lock_code_hash,
                lock_hash_type: cell.lock_hash_type,
                lock_args: &cell.lock_args,
                capacity: cell.capacity,
                occupied_capacity: cell.occupied_capacity,
                type_code_hash: cell.type_code_hash.as_deref(),
                type_hash_type: cell.type_hash_type,
                type_script_hash: cell.type_script_hash.as_deref(),
                type_args: cell.type_args.as_deref(),
                udt_amount: cell.udt_amount,
                // The id the one read gives the consumed cell (the mirror has
                // its creating transaction), as the sync paths hand over the
                // id its creation was indexed under.
                item_id: cell
                    .protocol_item
                    .as_ref()
                    .and_then(CellProtocolFacts::item_id),
                // `.cell` is the exception: the classifier reads a consumed
                // name's previous state from this field, never from the data.
                dotcell: cell.dotcell.as_ref(),
                // The node's copy of the cell: its true data length, beside
                // the amount `ResolvedCell::new` read from that data by the
                // amount rule. The builder reads a consumed UDT cell's amount
                // from the two (`consumed_udt_amount`).
                data_size: cell.data.len() as i32,
                data: &cell.data,
                // Same two fields live sync fills from its DAO map: the
                // resolver priced every spent withdraw-request cell, so the
                // builder emits `dao:withdraw_complete` with the exact
                // compensation (and refuses a request cell without one).
                is_dao_withdraw_request: cell.is_dao_withdraw_request(),
                dao_compensation: cell.dao_compensation,
            });
        }

        let outputs = self
            .outputs
            .iter()
            .map(|cell| OutputCellView {
                capacity: cell.capacity,
                lock_code_hash: &cell.lock_code_hash,
                lock_hash_type: cell.lock_hash_type,
                lock_args: &cell.lock_args,
                lock_script_hash: &cell.lock_script_hash,
                type_code_hash: cell.type_code_hash.as_deref(),
                type_hash_type: cell.type_hash_type,
                type_args: cell.type_args.as_deref(),
                type_script_hash: cell.type_script_hash.as_deref(),
                data_hash: &[],
                data_size: cell.data.len() as i32,
                data: &cell.data,
                item: cell.protocol_item.as_ref(),
            })
            .collect();

        // The outputs the read refused, as both sync paths pass them: the set
        // the freeze rule reads (`protocol_cell::freezes`).
        let unread_item_type_scripts = self
            .outputs
            .iter()
            .filter(|cell| cell.unread_item_protocol)
            .filter_map(|cell| cell.type_script_hash.as_deref())
            .collect();
        Some(TxView {
            unread_item_type_scripts,
            rereads: rereads.iter().map(FrozenReread::view).collect(),
            tx_hash: &self.tx_hash,
            block_hash: zero_block_hash,
            tx_index: 0,
            block_number: 0,
            timestamp: timestamp_ms,
            is_cellbase: self.is_cellbase,
            dotbit_action: self.dotbit_action.as_deref(),
            inputs,
            outputs,
        })
    }

    /// `semantic_tags` for this transaction, derived through the indexer's one
    /// shared classifier over every input and output type script — the same
    /// rule (outputs OR inputs) the live-sync tx_index writer applies.
    pub fn semantic_tags(&self, network: ckbadger_indexer::parser::registry::Network) -> u16 {
        if self.is_cellbase {
            return 0;
        }
        let mut tags = 0u16;
        for cell in self
            .outputs
            .iter()
            .chain(self.inputs.iter().filter_map(|input| input.cell.as_ref()))
        {
            tags |= ckbadger_indexer::sync::classify_type_script_semantic_tag(
                network,
                cell.type_code_hash.as_deref(),
                cell.type_hash_type,
                cell.type_args.as_deref(),
            )
            .to_bit();
        }
        tags
    }
}

/// A frozen item a pending transaction reads back with its consumed side
/// (lane "protocol drift", U, the tx-pool mirror): what the live path's way
/// back (`sync::batch`'s `LiveReread`) passes the activity builder, from the
/// same frozen row and the same rule, for `TxView::rereads`. Owned, so the
/// view of the transaction can borrow it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrozenReread {
    pub standard: ItemStandard,
    pub id: Vec<u8>,
    /// The frozen holder: the lock hash of the cell that was frozen, as the
    /// row's unread mark keeps it (lane "protocol drift", S), never the row's
    /// owner (a second live cell's creation rewrites that). The activity
    /// builder reads it for an item its cell's lock holds, not for a `.cell`
    /// name (whose holders are its frozen name's).
    pub owner_lock_hash: [u8; 32],
    /// A `.cell` name's frozen name: the classifier's consumed side.
    pub dotcell: Option<DotCellNameData>,
}

impl FrozenReread {
    pub fn view(&self) -> RereadView<'_> {
        RereadView {
            standard: self.standard,
            id: &self.id,
            dotcell: self.dotcell.as_ref(),
            owner_lock_hash: &self.owner_lock_hash,
        }
    }
}

/// The frozen items `tx` reads back with their consumed side, as the live
/// path finds them: each readable output that is an item (its facts' item
/// key), under the type script of a consumed cell the read refused, when the
/// transaction consumes no readable cell of the same item
/// (`protocol_cell::reads_back_with_consumed_side`, the one rule), whose row
/// in `store` carries the unread mark; one an item, the `.cell` ring root
/// aside (its frozen row is the insert's alone). Nothing is read from the
/// store for a transaction that consumes no cell the read refused, nor for
/// one with an input not resolved (it gets no view: [`ResolvedPoolTx::tx_view`]).
/// A row naming a `.cell` name whose label does not hash to its id is the
/// store contradicting itself.
pub fn frozen_rereads(
    store: &CkbadgerStore,
    tx: &ResolvedPoolTx,
) -> anyhow::Result<Vec<FrozenReread>> {
    let mut unread_inputs: Vec<&[u8]> = Vec::new();
    let mut consumed_readable_items = Vec::new();
    for input in &tx.inputs {
        let Some(cell) = input.cell.as_ref() else {
            return Ok(Vec::new());
        };
        if cell.unread_item_protocol {
            unread_inputs.push(cell.type_script_hash.as_deref().ok_or_else(|| {
                anyhow::anyhow!(
                    "pool tx 0x{}: a consumed cell the read refused has no type script: 0x{}:{}",
                    hex::encode(tx.tx_hash),
                    hex::encode(input.previous_tx_hash),
                    input.previous_output_index
                )
            })?);
        }
        if let Some(key) = cell
            .protocol_item
            .as_ref()
            .and_then(CellProtocolFacts::item_key)
        {
            consumed_readable_items.push(key);
        }
    }
    if unread_inputs.is_empty() {
        return Ok(Vec::new());
    }
    let ring_root = derive_dotcell_id("");
    let mut rereads: Vec<FrozenReread> = Vec::new();
    for (index, cell) in tx.outputs.iter().enumerate() {
        let Some((standard, id)) = cell
            .protocol_item
            .as_ref()
            .and_then(CellProtocolFacts::item_key)
        else {
            continue;
        };
        let script = cell.type_script_hash.as_deref().ok_or_else(|| {
            anyhow::anyhow!(
                "pool tx 0x{}: item output {index} has no type script",
                hex::encode(tx.tx_hash)
            )
        })?;
        if !reads_back_with_consumed_side(
            &unread_inputs,
            &script,
            (standard, id),
            consumed_readable_items.iter().copied(),
        ) {
            continue;
        }
        if rereads
            .iter()
            .any(|reread| reread.standard == standard && reread.id == id)
        {
            continue;
        }
        if standard == ItemStandard::DotCellName && id == ring_root.as_slice() {
            continue;
        }
        let (mark, dotcell) = match standard {
            ItemStandard::Spore | ItemStandard::Cluster => {
                (store.get_spore(id)?.and_then(|row| row.unread), None)
            }
            ItemStandard::MnftIssuer | ItemStandard::MnftClass | ItemStandard::MnftToken => {
                (store.get_mnft(id)?.and_then(|row| row.unread), None)
            }
            ItemStandard::DotbitAccount => (
                store
                    .get_identity(IdentityStandard::DotBit, id)?
                    .and_then(|row| row.unread),
                None,
            ),
            ItemStandard::BitCell => (
                store
                    .get_identity(IdentityStandard::BitCell, id)?
                    .and_then(|row| row.unread),
                None,
            ),
            ItemStandard::DidCkb => (
                store
                    .get_identity(IdentityStandard::DidCkb, id)?
                    .and_then(|row| row.unread),
                None,
            ),
            ItemStandard::DotCellName => match store.get_identity(IdentityStandard::DotCell, id)? {
                Some(row) if row.unread.is_some() => (row.unread, Some(frozen_name(&row, id)?)),
                _ => (None, None),
            },
        };
        let Some(mark) = mark else {
            continue;
        };
        rereads.push(FrozenReread {
            standard,
            id: id.to_vec(),
            owner_lock_hash: mark.lock_hash,
            dotcell,
        });
    }
    Ok(rereads)
}

/// A frozen `.cell` name's frozen name, from its row: the fields the
/// indexer's live path reads back into the classifier's consumed side
/// (`db::writer::dotcell`'s `dotcell_name_from_extra`, not exported). A row
/// of another kind, or a label that does not hash to the id, is the store
/// contradicting itself.
fn frozen_name(row: &IdentityEntry, id: &[u8]) -> anyhow::Result<DotCellNameData> {
    let IdentityExtra::DotCell {
        label,
        layout_version,
        expired_at,
        owner_hash20,
        manager_hash20,
        next_id,
        records_hash,
        ..
    } = &row.extra
    else {
        anyhow::bail!(
            "frozen .cell name 0x{} carries no .cell extra",
            hex::encode(id)
        );
    };
    let derived = derive_dotcell_id(label);
    anyhow::ensure!(
        derived.as_slice() == id,
        "frozen .cell name 0x{} stores label {label:?}, which hashes to 0x{}",
        hex::encode(id),
        hex::encode(derived)
    );
    Ok(DotCellNameData {
        layout_version: *layout_version,
        records_hash: *records_hash,
        next_id: *next_id,
        expired_at: *expired_at,
        owner_hash20: *owner_hash20,
        manager_hash20: *manager_hash20,
        label: label.clone(),
        id: derived,
    })
}

/// The outpoints a transaction spends, in input order, skipping the cellbase
/// pseudo-input.
fn input_outpoints(tx: &RpcTransactionView) -> Result<Vec<(OutPointKey, String)>, String> {
    tx.inputs
        .iter()
        .map(|input| {
            let tx_hash = parse_hex_hash32(
                &input.previous_output.tx_hash,
                "input.previous_output.tx_hash",
            )?;
            let index = u32::try_from(parse_hex_u64(
                &input.previous_output.index,
                "input.previous_output.index",
            )?)
            .map_err(|_| {
                format!(
                    "input.previous_output.index '{}' exceeds u32",
                    input.previous_output.index
                )
            })?;
            Ok(((tx_hash, index), input.since.clone()))
        })
        .collect()
}

fn is_cellbase_outpoint(tx_hash: &[u8; 32]) -> bool {
    tx_hash.iter().all(|byte| *byte == 0)
}

/// Resolve every previous output of `tx`, in the fixed order defined above.
///
/// Returns the map of what could be resolved. An outpoint whose parent the node
/// does not know is simply absent; an RPC failure is an error.
pub async fn resolve_previous_outputs(
    source: &dyn PoolSource,
    tx: &RpcTransactionView,
    pool_parents: &dyn PoolParentCells,
    network: ckbadger_indexer::parser::registry::Network,
) -> Result<HashMap<OutPointKey, ResolvedCell>, String> {
    let outpoints = input_outpoints(tx)?;
    let mut resolved: HashMap<OutPointKey, ResolvedCell> = HashMap::with_capacity(outpoints.len());
    // Step 2's work list: each parent once, with every index spent from it.
    let mut from_node: BTreeMap<[u8; 32], BTreeSet<u32>> = BTreeMap::new();

    for ((tx_hash, index), _since) in outpoints {
        if is_cellbase_outpoint(&tx_hash) || resolved.contains_key(&(tx_hash, index)) {
            continue;
        }
        // 1) a parent the mirror's snapshot holds
        if let Some(cell) = pool_parents.output_cell(&tx_hash, index) {
            resolved.insert((tx_hash, index), cell);
            continue;
        }
        from_node.entry(tx_hash).or_default().insert(index);
    }

    // 2) the parent transaction, as the node returns it
    let parents: Vec<[u8; 32]> = from_node.keys().copied().collect();
    let lookups = fetch_bounded(parents, |hash| async move {
        source.get_transaction(&hash).await
    })
    .await;
    // Withdraw-request inputs, keyed to the block that committed their request.
    let mut request_blocks: HashMap<OutPointKey, [u8; 32]> = HashMap::new();
    for (parent_hash, lookup) in lookups {
        let context = || format!("previous transaction 0x{}", hex::encode(parent_hash));
        let Some(lookup) = lookup.map_err(|e| format!("{}: {e}", context()))? else {
            continue;
        };
        let parent_tx = match (&lookup.transaction, lookup.status) {
            (Some(parent_tx), _) => parent_tx,
            // The node does not know it (or has dropped it): the input stays
            // unresolved.
            (None, NodeTxStatus::Unknown | NodeTxStatus::Rejected) => continue,
            (None, status) => {
                return Err(format!(
                    "{}: node reported {status:?} without a transaction body",
                    context()
                ))
            }
        };
        for index in &from_node[&parent_hash] {
            let cell = output_cell(parent_tx, *index, network)
                .map_err(|e| format!("{}, output {index}: {e}", context()))?;
            if cell.is_dao_withdraw_request() {
                match (lookup.status, lookup.block_hash) {
                    (NodeTxStatus::Committed, Some(block_hash)) => {
                        request_blocks.insert((parent_hash, *index), block_hash);
                    }
                    (status, _) => {
                        return Err(format!(
                            "{}, output {index}: a DAO withdraw-request cell whose request is \
                             {status:?}, not committed; its withdrawal cannot complete yet",
                            context()
                        ))
                    }
                }
            }
            resolved.insert((parent_hash, *index), cell);
        }
    }

    // A spent cell in no DAO lifecycle (lane X7): the DAO script refuses a
    // DAO input whose data is not 8 bytes, so no node's pool holds a
    // transaction that spends one.
    for ((parent_hash, index), cell) in &resolved {
        match cell.dao_phase {
            None | Some(DaoPhase::Deposit) | Some(DaoPhase::Withdrawing { .. }) => {}
            Some(DaoPhase::Unspendable { data_len }) => {
                return Err(format!(
                    "previous transaction 0x{}, output {index}: a Nervos DAO-typed cell of \
                     {data_len} bytes of data, in no DAO lifecycle, is spent: the Nervos DAO \
                     script refuses such an input",
                    hex::encode(parent_hash)
                ))
            }
        }
    }

    price_dao_withdrawals(source, &mut resolved, &request_blocks).await?;
    Ok(resolved)
}

/// Attach the exact compensation to every spent DAO withdraw-request cell.
///
/// The same arithmetic live sync runs (`calculate_dao_compensation_from_ar`),
/// fed the same inputs: the request cell's capacity and exact occupied
/// capacity, `AR_deposit` from the block its data names, `AR_withdraw` from the
/// block that committed the request.
async fn price_dao_withdrawals(
    source: &dyn PoolSource,
    resolved: &mut HashMap<OutPointKey, ResolvedCell>,
    request_blocks: &HashMap<OutPointKey, [u8; 32]>,
) -> Result<(), String> {
    let mut withdrawals: Vec<(OutPointKey, [u8; 32], u64)> = Vec::new();
    for (outpoint, cell) in resolved.iter() {
        let Some(DaoPhase::Withdrawing { deposit_block }) = cell.dao_phase else {
            continue;
        };
        let describe = || {
            format!(
                "DAO withdraw-request input 0x{}:{}",
                hex::encode(outpoint.0),
                outpoint.1
            )
        };
        let Some(request_block) = request_blocks.get(outpoint) else {
            return Err(format!(
                "{} is an output of a transaction still in the pool; its withdrawal cannot \
                 complete before the request is committed",
                describe()
            ));
        };
        withdrawals.push((*outpoint, *request_block, deposit_block));
    }
    if withdrawals.is_empty() {
        return Ok(());
    }

    let mut request_hashes: Vec<[u8; 32]> = withdrawals.iter().map(|(_, hash, _)| *hash).collect();
    request_hashes.sort_unstable();
    request_hashes.dedup();
    let mut deposit_numbers: Vec<u64> = withdrawals.iter().map(|(_, _, number)| *number).collect();
    deposit_numbers.sort_unstable();
    deposit_numbers.dedup();

    let mut ar_by_hash: HashMap<[u8; 32], u64> = HashMap::new();
    for (hash, header) in fetch_bounded(request_hashes, |hash| async move {
        source.get_header(&hash).await
    })
    .await
    {
        let label = format!("DAO request block 0x{}", hex::encode(hash));
        ar_by_hash.insert(hash, accumulated_rate(header, &label)?);
    }
    let mut ar_by_number: HashMap<u64, u64> = HashMap::new();
    for (number, header) in fetch_bounded(deposit_numbers, |number| async move {
        source.get_header_by_number(number).await
    })
    .await
    {
        let label = format!("DAO deposit block #{number}");
        ar_by_number.insert(number, accumulated_rate(header, &label)?);
    }

    for (outpoint, request_block, deposit_block) in withdrawals {
        let cell = resolved
            .get_mut(&outpoint)
            .expect("withdrawals are collected from the resolved map");
        let compensation = ckbadger_common::dao::calculate_dao_compensation_from_ar(
            cell.capacity,
            cell.occupied_capacity,
            ar_by_number[&deposit_block],
            ar_by_hash[&request_block],
        )
        .map_err(|e| {
            format!(
                "DAO compensation for input 0x{}:{} (deposit #{deposit_block}, request 0x{}): {e}",
                hex::encode(outpoint.0),
                outpoint.1,
                hex::encode(request_block)
            )
        })?;
        cell.dao_compensation = Some(compensation);
    }
    Ok(())
}

fn accumulated_rate(
    header: Result<Option<NodeHeader>, String>,
    label: &str,
) -> Result<u64, String> {
    let header = header
        .map_err(|e| format!("{label}: {e}"))?
        .ok_or_else(|| format!("{label}: the node does not know this header"))?;
    DaoParser::extract_ar_from_dao_field(&header.dao)
        .ok_or_else(|| format!("{label}: DAO field carries no accumulated rate"))
}

/// `outputs[index]` of `tx`, with its data, as a resolved cell. The ONE parse of
/// an RPC output: [`resolve_pool_tx`] builds a transaction's own outputs through
/// it, and step 2 builds a parent's.
fn output_cell(
    tx: &RpcTransactionView,
    index: u32,
    network: ckbadger_indexer::parser::registry::Network,
) -> Result<ResolvedCell, String> {
    let position = index as usize;
    let (Some(output), Some(data_hex)) = (tx.outputs.get(position), tx.outputs_data.get(position))
    else {
        return Err(format!(
            "output {index} out of range ({} outputs, {} outputs_data)",
            tx.outputs.len(),
            tx.outputs_data.len()
        ));
    };
    let context = |field: &str| format!("output[{index}].{field}");
    let capacity = i64::try_from(parse_hex_u64(&output.capacity, &context("capacity"))?)
        .map_err(|_| format!("output[{index}].capacity exceeds i64"))?;
    let type_script = output
        .type_
        .as_ref()
        .map(|script| -> Result<_, String> {
            Ok((
                parse_hex_hash32(&script.code_hash, &context("type.code_hash"))?.to_vec(),
                parse_hash_type(&script.hash_type)?,
                parse_hex_bytes(&script.args, &context("type.args"))?,
            ))
        })
        .transpose()?;
    let own_witness = tx
        .witnesses
        .get(position)
        .map(|witness| parse_hex_bytes(witness, &format!("witness[{index}]")))
        .transpose()?;
    ResolvedCell::new(
        capacity,
        parse_hex_hash32(&output.lock.code_hash, &context("lock.code_hash"))?.to_vec(),
        parse_hash_type(&output.lock.hash_type)?,
        parse_hex_bytes(&output.lock.args, &context("lock.args"))?,
        type_script,
        parse_hex_bytes(data_hex, &context("data"))?,
        network,
        own_witness.as_deref(),
    )
}

/// Build the owned cell view of a pool transaction from its RPC form plus the
/// previous outputs already resolved for it.
pub fn resolve_pool_tx(
    tx: &RpcTransactionView,
    previous_outputs: &HashMap<OutPointKey, ResolvedCell>,
    network: ckbadger_indexer::parser::registry::Network,
) -> Result<ResolvedPoolTx, String> {
    if tx.outputs.len() != tx.outputs_data.len() {
        return Err(format!(
            "transaction {} has {} outputs but {} outputs_data entries",
            tx.hash,
            tx.outputs.len(),
            tx.outputs_data.len()
        ));
    }

    let tx_hash = parse_hex_hash32(&tx.hash, "transaction.hash")?;
    let outpoints = input_outpoints(tx)?;
    let is_cellbase = outpoints
        .first()
        .is_some_and(|((hash, _), _)| is_cellbase_outpoint(hash));

    let inputs = outpoints
        .into_iter()
        .map(
            |((previous_tx_hash, previous_output_index), since)| ResolvedInput {
                cell: if is_cellbase_outpoint(&previous_tx_hash) {
                    None
                } else {
                    previous_outputs
                        .get(&(previous_tx_hash, previous_output_index))
                        .cloned()
                },
                previous_tx_hash,
                previous_output_index,
                since,
            },
        )
        .collect::<Vec<_>>();

    let outputs = (0..tx.outputs.len())
        .map(|position| {
            let index = u32::try_from(position)
                .map_err(|_| format!("transaction {} has more than u32::MAX outputs", tx.hash))?;
            // The transaction's own output, named (READ-B7 B6): a refusal of its
            // cell says which output.
            output_cell(tx, index, network).map_err(|e| format!("output {index}: {e}"))
        })
        .collect::<Result<Vec<_>, String>>()?;

    // A cellbase transaction can never be in the tx pool, but the same resolver
    // serves `/tx/{hash}`, which can be asked about one.
    Ok(ResolvedPoolTx {
        tx_hash,
        inputs,
        outputs,
        witnesses: tx.witnesses.clone(),
        dotbit_action: ckbadger_indexer::parser::DotbitParser::parse_das_action(&tx.witnesses),
        is_cellbase,
    })
}
