//! `.cell` lifecycle classification.
//!
//! One state-diff classifier over the name cells a transaction consumes and
//! creates. It is the ONLY place a `.cell` transaction is interpreted: the
//! Layer-3 `dotcell:*` actions, the named participants (spec §3), the
//! collection `AssetAction` and the per-item feed all come out of the same
//! `Vec<DotCellTransition>`, so the two sync paths cannot disagree.
//!
//! Ownership is the owner field in the cell's data, never the cell's lock:
//! every name cell carries the same Account Lock. The field is a 20-byte
//! lock-hash prefix under data layout 3 and a whole lock hash under layout 4,
//! and each party is named at the width the chain stores it
//! (`ParticipantId::{LockPrefix, Lock}`). A name's Layer-2 item follows its
//! owner uniformly — including while it is listed, when the chain says a Sale
//! Lock script instance owns it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use anyhow::{anyhow, bail, Result};
use ckbadger_store::types::{
    participant_roles::{MANAGER_TO, OWNER_FROM, OWNER_TO},
    AssetAction, IdentityStandard, ItemDelta, ItemKind, ObjectCollectionActivityEntry,
    ParticipantId, ProtocolAction,
};
use tracing::{debug, warn};

use crate::parser::dotcell::{DotCellNameData, DotCellParser, DOTCELL_GRACE_SECONDS};
use crate::parser::protocol_cell::CellProtocolFacts;
use crate::parser::registry::{ProtocolScript, PROTOCOL_REGISTRY};

use ckbadger_store::types::{LockCallEntry, TypeCallEntry};

use super::activities::{NamedParticipant, OwnerAccum, ProtocolDetector, TxView};

/// What happened to one `.cell` name in one transaction. Every party is at
/// the width the name's data stores it (a 20-byte prefix under layout 3, a
/// whole lock hash under layout 4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DotCellTransitionKind {
    Register {
        owner: ParticipantId,
        manager: ParticipantId,
        expired_at: u64,
        parent_id: Option<[u8; 20]>,
        /// The ring predecessor this registration rewrote to point at the new
        /// name (its `next` went to this id). `None` when the predecessor is
        /// the ring root, which is infrastructure, not a name.
        relinked: Option<[u8; 20]>,
    },
    /// The empty-label root of a namespace's uniqueness ring: protocol
    /// infrastructure, not an identity.
    RingRoot,
    /// `sale`: the Sale Lock instance the name's owner field names (its
    /// script hash's first 20 bytes under layout 3, the whole hash under
    /// layout 4).
    List {
        from_owner: ParticipantId,
        sale: ParticipantId,
        seller32: [u8; 32],
        price: u64,
    },
    CancelSale {
        sale: ParticipantId,
        seller32: [u8; 32],
        price: u64,
        to_owner: ParticipantId,
    },
    Buy {
        sale: ParticipantId,
        seller32: [u8; 32],
        price: u64,
        buyer: ParticipantId,
    },
    Transfer {
        from: ParticipantId,
        to: ParticipantId,
    },
    /// A new owner took a name whose expiry plus the 30-day grace had passed:
    /// a new holding (collection Mint), not a transfer from the lapsed owner.
    Takeover {
        from: ParticipantId,
        to: ParticipantId,
    },
    Renew {
        from: u64,
        to: u64,
    },
    /// The name's expiry went down while its owner stayed: a change no
    /// action this classifier models makes (`renew` extends an expiry). A
    /// rule of the Cells contracts' builds read here, not an invariant of
    /// ours: their account type is referenced by a Type ID whose binary has
    /// been replaced (testnet: three binaries in 28 hours, 2026-11), so the
    /// next one may write it (lane "protocol drift", S). Recorded as its own
    /// [`DOTCELL_EXPIRY_DECREASE_ACTION`] with the two expiries, so that the
    /// name's history says exactly what changed and claims no more: it names
    /// no contract action, moves no identity, and its change is an Update, as
    /// an unattributed ring relink's.
    ExpiryDecrease {
        from: u64,
        to: u64,
    },
    EditRecords,
    EditManager {
        from: ParticipantId,
        to: ParticipantId,
    },
    Recycle {
        owner: ParticipantId,
        /// The ring predecessor this removal rewrote past the recycled name
        /// (its `next` left this id). `None` when it is the ring root.
        relinked: Option<[u8; 20]>,
    },
    /// The name's cell was consumed and the transaction created, under the
    /// same type script, a cell this build's read refuses and no cell it
    /// reads as the name (`protocol_cell::freezes`): the name passed out of
    /// the read. Not a chain event of the protocol: what the transaction did
    /// to the name is unknown, so it moves no identity and the name's row
    /// keeps its last readable state with the unread mark (store layout 15).
    Unread,
    /// Re-created byte-identical.
    Touch,
    /// Re-created with only the data's first byte changed: its layout, its
    /// high bit or both, every other field (owner and manager by
    /// [`ParticipantId::is_same_party`]) as it was (lane "protocol drift",
    /// V; not observed on either network). No action of the contract is
    /// known to do only this, and what the first byte's high bit means is
    /// not known, so it is recorded as its own
    /// [`DOTCELL_FIRST_BYTE_CHANGE_ACTION`] saying only that: it moves no
    /// identity, and its change is an Update, as an unattributed ring
    /// relink's.
    FirstByteChange,
    /// A ring neighbour whose only change is its `next` pointer, named as
    /// `relinked` by the registration or recycle that moved it. It emits no
    /// action of its own; the name's change in the transaction is an Update
    /// (`dotcell_name_changes`: the name's history and the collection row
    /// read it from the registration's or recycle's `relinked`).
    RingLink,
    /// A ring neighbour whose only change is its `next` pointer and that no
    /// registration or recycle in the transaction names — an ambiguous or
    /// unmodelled ring rewrite. Recorded as its own `ring_relink` action so
    /// the name's history can say exactly what happened; it moves no identity,
    /// and its change is an Update, as an attributed relink's
    /// (`dotcell_name_changes`).
    UnattributedRingLink,
}

/// The `dotcell` action recorded for a [`DotCellTransitionKind::Unread`]: the
/// name's cell passed out of the read. No action of the contract is named so
/// (`register`, `edit_records`, `edit_manager`, `transfer`, `renew`,
/// `recycle`, ...), and it is not a chain event of the protocol: it says what
/// this index could not read.
pub const DOTCELL_UNREAD_ACTION: &str = "unread";

/// The `dotcell` action recorded for a [`DotCellTransitionKind::ExpiryDecrease`]:
/// what changed (the expiry went down), not an action of the contract.
pub const DOTCELL_EXPIRY_DECREASE_ACTION: &str = "expiry_decrease";

/// The `dotcell` action recorded for a
/// [`DotCellTransitionKind::FirstByteChange`]: what changed (only the data's
/// first byte), not an action of the contract.
pub const DOTCELL_FIRST_BYTE_CHANGE_ACTION: &str = "first_byte_change";

/// The words a transition's list of changes names the data's first byte by,
/// after the fields' (`owner`, `manager`, `expiry`, `records`, `next`): its
/// layout ([`DotCellNameData::layout`]) and its high bit
/// ([`DotCellNameData::first_byte_high_bit`]). Recorded whenever they change;
/// they never decide the transition's kind when a field changed too.
pub const DOTCELL_CHANGE_LAYOUT: &str = "layout";
pub const DOTCELL_CHANGE_HIGH_BIT: &str = "high_bit";

/// The `dotcell` action recorded for an [`DotCellTransitionKind::UnattributedRingLink`].
/// It names the relinked neighbour in `metadata.id`, but it is not that name's
/// own action: readers classify it as an unattributed ring relink.
pub const DOTCELL_RING_RELINK_ACTION: &str = "ring_relink";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DotCellTransition {
    pub(crate) id: [u8; 20],
    pub(crate) label: String,
    pub(crate) kind: DotCellTransitionKind,
    /// Every field that differs, in a fixed order. The transition kind is the
    /// primary fact; this is the whole truth.
    pub(crate) changes: Vec<&'static str>,
    /// The manager this transaction handed the name to, if it set one.
    pub(crate) manager_changed_to: Option<ParticipantId>,
}

fn hex0x(bytes: &[u8]) -> String {
    format!("0x{}", hex::encode(bytes))
}

/// One Sale Lock script instance a transaction touches: its own script hash
/// (what a listed name stores as its owner: the first 20 bytes under data
/// layout 3, the whole hash under layout 4, `V4-FACTS.md` section 5) and its
/// args, `seller32 ‖ price u64 LE` under both.
struct SaleInstance {
    script_hash: [u8; 32],
    seller32: [u8; 32],
    price: u64,
}

/// The sale instance a name's owner field names, if any: the one whose
/// script hash the owner is ([`ParticipantId::matches`]: whole under layout 4,
/// by its first 20 bytes under layout 3).
fn sale_named_by<'a>(sales: &'a [SaleInstance], owner: &ParticipantId) -> Option<&'a SaleInstance> {
    sales.iter().find(|sale| owner.matches(&sale.script_hash))
}

/// Every Sale Lock script instance this transaction touches. Offer cells
/// appear as outputs when listing and as inputs when buying or cancelling, so
/// both sides are scanned.
///
/// A cell under the Sale Lock CODE hash is a sale instance only when its args
/// have a sale's shape (`seller32 ‖ price u64`). CKB never runs a lock script
/// when a cell is created, so anyone can create a Sale-Lock-coded cell with
/// any args in any transaction: that is the input domain, not a broken
/// invariant (PROTO-011). Such a cell is simply not an instance; a name whose
/// owner prefix points at it classifies as an ordinary transfer.
fn sale_instances(
    network: crate::parser::registry::Network,
    tx: &TxView<'_>,
) -> Result<Vec<SaleInstance>> {
    let mut instances = Vec::new();
    let cells = tx
        .inputs
        .iter()
        .map(|input| {
            (
                input.lock_code_hash,
                input.lock_hash_type,
                input.lock_args,
                input.lock_script_hash,
            )
        })
        .chain(tx.outputs.iter().map(|output| {
            (
                output.lock_code_hash,
                output.lock_hash_type,
                output.lock_args,
                output.lock_script_hash,
            )
        }));
    for (code_hash, hash_type, args, script_hash) in cells {
        if !DotCellParser::is_sale_lock(network, code_hash, hash_type) {
            continue;
        }
        let (seller, price) = match DotCellParser::parse_sale_lock_args(args) {
            Ok(parsed) => parsed,
            Err(e) => {
                debug!(
                    tx_hash = %hex::encode(tx.tx_hash),
                    script_hash = %hex::encode(script_hash),
                    args_len = args.len(),
                    "Sale-Lock-coded cell is not a sale instance: {e}"
                );
                continue;
            }
        };
        let script_hash: [u8; 32] = script_hash.try_into().map_err(|_| {
            anyhow!(
                "tx 0x{}: sale lock script hash is {} bytes",
                hex::encode(tx.tx_hash),
                script_hash.len()
            )
        })?;
        instances.push(SaleInstance {
            script_hash,
            seller32: seller,
            price,
        });
    }
    Ok(instances)
}

/// Whether an owner change is a takeover of a lapsed name: the previous
/// expiry plus the 30-day grace the contract enforces lies strictly before the
/// block's time. The ONE definition, shared by the classifier and both
/// writers (which restart `created_at` on a takeover).
pub(crate) fn is_expired_takeover(
    previous_expired_at: u64,
    previous_owner: &ParticipantId,
    next_owner: &ParticipantId,
    block_timestamp_ms: i64,
) -> Result<bool> {
    if previous_owner.is_same_party(next_owner) {
        return Ok(false);
    }
    let block_seconds = u64::try_from(block_timestamp_ms)
        .map_err(|_| anyhow!("negative block timestamp {block_timestamp_ms} ms"))?
        / 1000;
    let grace_end = previous_expired_at
        .checked_add(DOTCELL_GRACE_SECONDS)
        .ok_or_else(|| anyhow!("dotcell expiry {previous_expired_at} + grace overflows"))?;
    Ok(grace_end < block_seconds)
}

/// The ring neighbours a transaction rewrote, keyed both ways.
///
/// A name's id is `blake2b(label)[..20]` and never changes, so owner, manager,
/// expiry, records, sale and takeover changes never move a name in the ring.
/// A neighbour's `next` is rewritten only when ring membership changes:
///
/// - a `register` / `register_subname` inserts a name after P: P's new `next`
///   is the new id;
/// - a `recycle` removes the name after P: P's old `next` is the removed id;
/// - the ring root as P is infrastructure and is never named.
///
/// Each pairing is the exact pointer change, a lookup and never a guess. The
/// Cells contracts' source (LusoCryptoLabs/cells-contracts) was read for each
/// mainnet account-type build after the deploy build (re-sync round E, round
/// 6, M7, by the node and the repo's `docs/SECURITY.md`): `f86bdba9` from
/// block 20,515,964 to 20,583,637 (source ac4780e, whose CI builds it),
/// `99ea60a4` from 20,583,638 to 20,943,807 (31e5a89), `e44bd566` from
/// 20,943,808, its code cell still live at block 21,107,598 when the node was
/// read (6d29dab2, README 36-39); the registry lists each (registry 14). In
/// each the account type relinks one predecessor a transaction: the cells
/// under its own script hash are counted (main.rs 72-74 / 73-75 / 73-75), a
/// registration spends one AccountCell and makes two (239 / 240 / 240), a
/// recycle spends two and makes one (835 / 854 / 861), every other action is
/// one in, one out (`one_in_one_out`). No
/// public commit is the source of the deploy build (8b800e1c, blocks
/// 20,515,861 to 20,515,963: it validated one transaction, the namespace's
/// genesis) or of the testnet builds (spec 2026-09-23 §0 and Non-Goals spoke
/// of all of them as closed source; re-sync round E). So for those builds
/// that one transaction cannot relink two neighbours to (or away from) the
/// same successor is observed, not a guarantee: such a successor is left
/// unattributed rather than stopping the sync, and its neighbours become
/// [`DotCellTransitionKind::UnattributedRingLink`].
struct RingRelinks {
    /// New `next` → the neighbour that now points there.
    into_new_next: HashMap<[u8; 20], [u8; 20]>,
    /// Old `next` → the neighbour that no longer points there.
    away_from_old_next: HashMap<[u8; 20], [u8; 20]>,
}

impl RingRelinks {
    fn of(
        prev: &BTreeMap<[u8; 20], &DotCellNameData>,
        next: &BTreeMap<[u8; 20], &DotCellNameData>,
        tx_hash: &[u8],
    ) -> Self {
        let mut into_new_next = HashMap::new();
        let mut away_from_old_next = HashMap::new();
        let mut ambiguous_new_next = HashSet::new();
        let mut ambiguous_old_next = HashSet::new();
        for (id, previous) in prev {
            let Some(name) = next.get(id) else {
                continue;
            };
            if previous.is_root() || name.is_root() || previous.next_id == name.next_id {
                continue;
            }
            Self::insert_unambiguous(
                &mut into_new_next,
                &mut ambiguous_new_next,
                name.next_id,
                *id,
            );
            Self::insert_unambiguous(
                &mut away_from_old_next,
                &mut ambiguous_old_next,
                previous.next_id,
                *id,
            );
        }
        for successor in ambiguous_new_next.iter().chain(ambiguous_old_next.iter()) {
            warn!(
                tx = %hex0x(tx_hash),
                successor = %hex0x(successor),
                "several .cell ring neighbours relinked around one successor in one tx; none is attributed to a registration or recycle"
            );
        }
        Self {
            into_new_next,
            away_from_old_next,
        }
    }

    fn insert_unambiguous(
        map: &mut HashMap<[u8; 20], [u8; 20]>,
        ambiguous: &mut HashSet<[u8; 20]>,
        successor: [u8; 20],
        neighbour: [u8; 20],
    ) {
        if ambiguous.contains(&successor) {
            return;
        }
        if map.insert(successor, neighbour).is_some() {
            map.remove(&successor);
            ambiguous.insert(successor);
        }
    }
}

/// The `RingLink` neighbours no `register` / `register_subname` / `recycle`
/// in the same transaction names as `relinked`. Every next-only rewrite the
/// protocol is known to make is attributed, so a non-empty result is a ring
/// change ckbadger does not model; classification turns each into an
/// [`DotCellTransitionKind::UnattributedRingLink`].
fn unattributed_ring_links(transitions: &[DotCellTransition]) -> Vec<[u8; 20]> {
    let attributed: HashSet<[u8; 20]> = transitions
        .iter()
        .filter_map(|t| match &t.kind {
            DotCellTransitionKind::Register { relinked, .. }
            | DotCellTransitionKind::Recycle { relinked, .. } => *relinked,
            _ => None,
        })
        .collect();
    transitions
        .iter()
        .filter(|t| {
            matches!(t.kind, DotCellTransitionKind::RingLink) && !attributed.contains(&t.id)
        })
        .map(|t| t.id)
        .collect()
}

/// Diff the `.cell` names on both sides of a transaction.
pub(crate) fn classify_dotcell_transitions(
    network: crate::parser::registry::Network,
    tx: &TxView<'_>,
) -> Result<Vec<DotCellTransition>> {
    let mut prev: BTreeMap<[u8; 20], &DotCellNameData> = BTreeMap::new();
    // The type script each consumed name's cell was under, for the freeze
    // rule.
    let mut prev_type_scripts: HashMap<[u8; 20], Option<&[u8]>> = HashMap::new();
    for input in &tx.inputs {
        if let Some(name) = input.dotcell {
            if prev.insert(name.id, name).is_some() {
                bail!(
                    "dotcell id 0x{} consumed twice in tx 0x{}",
                    hex::encode(name.id),
                    hex::encode(tx.tx_hash)
                );
            }
            prev_type_scripts.insert(name.id, input.type_script_hash);
        }
    }
    // A frozen name the transaction reads back with its consumed side
    // (store layout 15): its frozen state is the name the transaction
    // consumed, as if its unreadable cell had been readable and unchanged.
    for frozen in tx.rereads.iter().filter_map(|reread| reread.dotcell) {
        if prev.insert(frozen.id, frozen).is_some() {
            bail!(
                "dotcell id 0x{} consumed twice in tx 0x{} (a cell and its frozen state)",
                hex::encode(frozen.id),
                hex::encode(tx.tx_hash)
            );
        }
    }
    // An output's name is the one read's verdict on it (`item`, re-sync
    // round C): a cell under the Cells Account type script that the read
    // could not read (its data, its own witness's records, or type args
    // other than the network's namespace) is no name, an ordinary cell.
    let mut next: BTreeMap<[u8; 20], &DotCellNameData> = BTreeMap::new();
    for output in &tx.outputs {
        let Some(CellProtocolFacts::DotCell(facts)) = output.item else {
            continue;
        };
        let name = &facts.name;
        let id = name.id;
        if next.insert(id, name).is_some() {
            bail!(
                "dotcell id 0x{} created twice in tx 0x{}",
                hex::encode(id),
                hex::encode(tx.tx_hash)
            );
        }
    }
    if prev.is_empty() && next.is_empty() {
        return Ok(Vec::new());
    }

    let sales = sale_instances(network, tx)?;
    let relinks = RingRelinks::of(&prev, &next, tx.tx_hash);
    let ids: BTreeSet<[u8; 20]> = prev.keys().chain(next.keys()).copied().collect();
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let transition = match (prev.get(&id), next.get(&id)) {
            // The ring root is protocol infrastructure on either side. The two
            // sync paths do not see the same input side for it (bulk carries
            // the consumed root's facts, live has no identity to rebuild them
            // from), so its meaning must not depend on that side at all.
            (previous, name)
                if previous.is_some_and(|p| p.is_root()) || name.is_some_and(|n| n.is_root()) =>
            {
                DotCellTransition {
                    id,
                    label: String::new(),
                    kind: DotCellTransitionKind::RingRoot,
                    changes: Vec::new(),
                    manager_changed_to: None,
                }
            }
            (None, Some(name)) => DotCellTransition {
                id,
                label: name.label.clone(),
                kind: DotCellTransitionKind::Register {
                    owner: name.owner,
                    manager: name.manager,
                    expired_at: name.expired_at,
                    parent_id: name.parent_id(),
                    relinked: relinks.into_new_next.get(&id).copied(),
                },
                changes: vec!["created"],
                // A registration assigns the manager, so the manager gained a
                // right here even when it is the owner themselves.
                manager_changed_to: Some(name.manager),
            },
            // Consumed with no readable cell of the name: frozen (the one
            // rule both sync paths applied to the name's row) when the
            // transaction created an unreadable cell under the name's type
            // script, else a recycle.
            (Some(previous), None)
                if prev_type_scripts
                    .get(&id)
                    .copied()
                    .flatten()
                    .is_some_and(|type_script| {
                        crate::parser::protocol_cell::freezes(
                            &tx.unread_item_type_scripts,
                            &type_script,
                            (crate::parser::protocol_cell::ItemStandard::DotCellName, &id),
                            next.keys().map(|next_id| {
                                (
                                    crate::parser::protocol_cell::ItemStandard::DotCellName,
                                    next_id.as_slice(),
                                )
                            }),
                        )
                    }) =>
            {
                DotCellTransition {
                    id,
                    label: previous.label.clone(),
                    kind: DotCellTransitionKind::Unread,
                    changes: Vec::new(),
                    manager_changed_to: None,
                }
            }
            (Some(previous), None) => DotCellTransition {
                id,
                label: previous.label.clone(),
                kind: DotCellTransitionKind::Recycle {
                    owner: previous.owner,
                    relinked: relinks.away_from_old_next.get(&id).copied(),
                },
                changes: vec!["removed"],
                manager_changed_to: None,
            },
            (Some(previous), Some(name)) => {
                if previous.label != name.label {
                    bail!(
                        "dotcell id 0x{} changed label from {:?} to {:?} in tx 0x{} — the id is the label's hash, so this cannot happen",
                        hex::encode(id),
                        previous.label,
                        name.label,
                        hex::encode(tx.tx_hash)
                    );
                }
                // Whether the owner or the manager changed is the one answer
                // (`ParticipantId::is_same_party`): a layout 3 owner and a
                // layout 4 owner whose first 20 bytes it is are the same
                // owner, so a rewrite from layout 3 into layout 4 by its
                // owner moves nobody.
                let owner_changed = !previous.owner.is_same_party(&name.owner);
                let manager_changed = !previous.manager.is_same_party(&name.manager);
                let mut changes: Vec<&'static str> = Vec::new();
                if owner_changed {
                    changes.push("owner");
                }
                if manager_changed {
                    changes.push("manager");
                }
                if previous.expired_at != name.expired_at {
                    changes.push("expiry");
                }
                if previous.records_hash != name.records_hash {
                    changes.push("records");
                }
                if previous.next_id != name.next_id {
                    changes.push("next");
                }
                // The fields decide the kind; the first byte's changes are
                // recorded after them and decide it only when nothing else
                // changed.
                let field_changes = changes.len();
                if previous.layout() != name.layout() {
                    changes.push(DOTCELL_CHANGE_LAYOUT);
                }
                if previous.first_byte_high_bit() != name.first_byte_high_bit() {
                    changes.push(DOTCELL_CHANGE_HIGH_BIT);
                }
                let fields = &changes[..field_changes];

                let kinds = if fields.is_empty() {
                    vec![if changes.is_empty() {
                        DotCellTransitionKind::Touch
                    } else {
                        DotCellTransitionKind::FirstByteChange
                    }]
                } else if fields.iter().all(|c| *c == "next") {
                    vec![DotCellTransitionKind::RingLink]
                } else if owner_changed {
                    owner_change_kinds(previous, name, &sales, tx.timestamp)?
                } else if name.expired_at > previous.expired_at {
                    vec![DotCellTransitionKind::Renew {
                        from: previous.expired_at,
                        to: name.expired_at,
                    }]
                } else if name.expired_at < previous.expired_at {
                    vec![DotCellTransitionKind::ExpiryDecrease {
                        from: previous.expired_at,
                        to: name.expired_at,
                    }]
                } else if previous.records_hash != name.records_hash {
                    vec![DotCellTransitionKind::EditRecords]
                } else {
                    // A field other than `next` changed, and neither the
                    // owner, the expiry nor the records: the manager.
                    vec![DotCellTransitionKind::EditManager {
                        from: previous.manager,
                        to: name.manager,
                    }]
                };

                // One transaction can move a name through two owners (buy and
                // re-list). Every step carries the tx's whole list of changes;
                // the manager the tx hands the name to is named once, on the
                // step that leaves it there.
                let manager_changed_to = manager_changed.then_some(name.manager);
                let last = kinds.len() - 1;
                for (i, kind) in kinds.into_iter().enumerate() {
                    out.push(DotCellTransition {
                        id,
                        label: name.label.clone(),
                        kind,
                        manager_changed_to: if i == last { manager_changed_to } else { None },
                        changes: changes.clone(),
                    });
                }
                continue;
            }
            (None, None) => unreachable!("id came from one of the two maps"),
        };
        out.push(transition);
    }
    let unattributed: HashSet<[u8; 20]> = unattributed_ring_links(&out).into_iter().collect();
    for transition in out.iter_mut().filter(|t| unattributed.contains(&t.id)) {
        warn!(
            tx = %hex0x(tx.tx_hash),
            neighbour = %hex0x(&transition.id),
            ".cell ring neighbour relinked with no registration or recycle naming it; recorded as ring_relink"
        );
        transition.kind = DotCellTransitionKind::UnattributedRingLink;
    }
    Ok(out)
}

/// What an owner change means, from chain facts only (spec §5, plan R7).
///
/// - lapsed past expiry + grace: `Takeover`
/// - from one sale instance to another in one tx: the intermediate owner is
///   the new sale's seller (`B.seller32[..20]`); reaching it from sale A is a
///   `CancelSale` when it is A's own seller, a `Buy` otherwise, and it then
///   `List`s the name under sale B
/// - to a sale instance: `List`; from one: `CancelSale` back to the seller's
///   prefix, else `Buy`
/// - otherwise `Transfer`
///
/// Known limitation, by the spec's owner-prefix definition: a seller who
/// cancels to ANOTHER lock of their own is indistinguishable on chain from a
/// sale to that lock, and is recorded as a `Buy`.
fn owner_change_kinds(
    previous: &DotCellNameData,
    name: &DotCellNameData,
    sales: &[SaleInstance],
    block_timestamp_ms: i64,
) -> Result<Vec<DotCellTransitionKind>> {
    if is_expired_takeover(
        previous.expired_at,
        &previous.owner,
        &name.owner,
        block_timestamp_ms,
    )? {
        return Ok(vec![DotCellTransitionKind::Takeover {
            from: previous.owner,
            to: name.owner,
        }]);
    }
    let from_sale = sale_named_by(sales, &previous.owner);
    let to_sale = sale_named_by(sales, &name.owner);
    // Leaving sale `sale` to the owner `to` cancels it when `to` is its seller
    // (`ParticipantId::matches`: a whole hash whole, a prefix by the seller's
    // first 20 bytes), and buys it otherwise.
    let leave_sale = |sale: ParticipantId, from: &SaleInstance, to: ParticipantId| {
        if to.matches(&from.seller32) {
            DotCellTransitionKind::CancelSale {
                sale,
                seller32: from.seller32,
                price: from.price,
                to_owner: to,
            }
        } else {
            DotCellTransitionKind::Buy {
                sale,
                seller32: from.seller32,
                price: from.price,
                buyer: to,
            }
        }
    };
    Ok(match (from_sale, to_sale) {
        (Some(from), Some(to)) => {
            // The owner between the two sales is the new sale's seller, named
            // at the width the name's data now stores its owner (not
            // observed under layout 4: the read's structure decides).
            let intermediate = match name.owner {
                ParticipantId::Lock(_) => ParticipantId::Lock(to.seller32),
                ParticipantId::LockPrefix(_) => {
                    ParticipantId::LockPrefix(to.seller32[..20].try_into().expect("20 of 32 bytes"))
                }
            };
            vec![
                leave_sale(previous.owner, from, intermediate),
                DotCellTransitionKind::List {
                    from_owner: intermediate,
                    sale: name.owner,
                    seller32: to.seller32,
                    price: to.price,
                },
            ]
        }
        (None, Some(to)) => vec![DotCellTransitionKind::List {
            from_owner: previous.owner,
            sale: name.owner,
            seller32: to.seller32,
            price: to.price,
        }],
        (Some(from), None) => vec![leave_sale(previous.owner, from, name.owner)],
        (None, None) => vec![DotCellTransitionKind::Transfer {
            from: previous.owner,
            to: name.owner,
        }],
    })
}

/// The `dotcell:*` action name, or `None` for ring infrastructure.
pub(crate) fn action_name(kind: &DotCellTransitionKind) -> Option<&'static str> {
    use DotCellTransitionKind::*;
    Some(match kind {
        RingRoot | RingLink => return None,
        UnattributedRingLink => DOTCELL_RING_RELINK_ACTION,
        Register {
            parent_id: Some(_), ..
        } => "register_subname",
        Register { .. } => "register",
        List { .. } => "list",
        CancelSale { .. } => "cancel_sale",
        Buy { .. } => "buy",
        Transfer { .. } => "transfer",
        Takeover { .. } => "takeover",
        Renew { .. } => "renew",
        ExpiryDecrease { .. } => DOTCELL_EXPIRY_DECREASE_ACTION,
        EditRecords => "edit_records",
        EditManager { .. } => "edit_manager",
        Recycle { .. } => "recycle",
        Unread => DOTCELL_UNREAD_ACTION,
        Touch => "touch",
        FirstByteChange => DOTCELL_FIRST_BYTE_CHANGE_ACTION,
    })
}

/// The collection-level asset action one `dotcell:*` action means. Both sync
/// paths derive the collection feed from the SAME already-written
/// `protocol_actions` through this function.
///
/// The action strings are a closed set `action_name` produces, so an unknown
/// one is an invariant violation — a transition kind that gained no mapping —
/// and must stop the batch rather than quietly cost the collection one feed
/// entry. [`DOTCELL_RING_RELINK_ACTION`] is no name's own action: it names a
/// name rewritten as a ring neighbour, which [`dotcell_name_changes`] reads
/// as an Update before calling this for the own actions.
pub fn dotcell_asset_action(action: &str) -> Result<AssetAction> {
    Ok(match action {
        "register" | "register_subname" | "takeover" => AssetAction::Mint,
        "transfer" | "buy" => AssetAction::Transfer,
        "renew" => AssetAction::Renew,
        // The name passed out of the read: the most neutral action, which
        // says the name is still the collection's.
        "list"
        | "cancel_sale"
        | "edit_records"
        | "edit_manager"
        | "touch"
        | DOTCELL_UNREAD_ACTION
        | DOTCELL_EXPIRY_DECREASE_ACTION
        | DOTCELL_FIRST_BYTE_CHANGE_ACTION => AssetAction::Update,
        "recycle" => AssetAction::Recycle,
        other => bail!("unknown dotcell action {other:?}: no collection AssetAction maps to it"),
    })
}

pub(crate) fn protocol_actions_for(transitions: &[DotCellTransition]) -> Vec<ProtocolAction> {
    use DotCellTransitionKind::*;
    transitions
        .iter()
        .filter_map(|t| {
            let action = action_name(&t.kind)?;
            let mut meta = serde_json::json!({
                "label": t.label,
                "name": format!("{}.cell", t.label),
                "id": hex0x(&t.id),
                "changes": t.changes,
            });
            let fields = meta.as_object_mut().expect("json object");
            match &t.kind {
                Register {
                    owner,
                    manager,
                    expired_at,
                    parent_id,
                    relinked,
                } => {
                    fields.insert("to".into(), hex0x(owner.as_bytes()).into());
                    fields.insert("manager".into(), hex0x(manager.as_bytes()).into());
                    fields.insert("expiry".into(), (*expired_at).into());
                    if let Some(parent) = parent_id {
                        fields.insert("parentId".into(), hex0x(parent).into());
                    }
                    if let Some(neighbour) = relinked {
                        fields.insert("relinked".into(), hex0x(neighbour).into());
                    }
                }
                List {
                    from_owner,
                    sale,
                    seller32,
                    price,
                } => {
                    fields.insert("from".into(), hex0x(from_owner.as_bytes()).into());
                    fields.insert("to".into(), hex0x(sale.as_bytes()).into());
                    fields.insert("seller".into(), hex0x(seller32).into());
                    fields.insert("price".into(), price.to_string().into());
                }
                CancelSale {
                    sale,
                    seller32,
                    price,
                    to_owner,
                } => {
                    fields.insert("from".into(), hex0x(sale.as_bytes()).into());
                    fields.insert("to".into(), hex0x(to_owner.as_bytes()).into());
                    fields.insert("seller".into(), hex0x(seller32).into());
                    fields.insert("price".into(), price.to_string().into());
                }
                Buy {
                    sale,
                    seller32,
                    price,
                    buyer,
                } => {
                    fields.insert("from".into(), hex0x(sale.as_bytes()).into());
                    fields.insert("to".into(), hex0x(buyer.as_bytes()).into());
                    fields.insert("buyer".into(), hex0x(buyer.as_bytes()).into());
                    fields.insert("seller".into(), hex0x(seller32).into());
                    fields.insert("price".into(), price.to_string().into());
                }
                Transfer { from, to } | Takeover { from, to } => {
                    fields.insert("from".into(), hex0x(from.as_bytes()).into());
                    fields.insert("to".into(), hex0x(to.as_bytes()).into());
                }
                Renew { from, to } | ExpiryDecrease { from, to } => {
                    fields.insert("expiryFrom".into(), (*from).into());
                    fields.insert("expiryTo".into(), (*to).into());
                }
                EditManager { from, to } => {
                    fields.insert("managerFrom".into(), hex0x(from.as_bytes()).into());
                    fields.insert("managerTo".into(), hex0x(to.as_bytes()).into());
                }
                Recycle { owner, relinked } => {
                    fields.insert("from".into(), hex0x(owner.as_bytes()).into());
                    if let Some(neighbour) = relinked {
                        fields.insert("relinked".into(), hex0x(neighbour).into());
                    }
                }
                EditRecords | Touch | Unread | FirstByteChange => {}
                UnattributedRingLink => {}
                RingRoot | RingLink => unreachable!("filtered out by action_name"),
            }
            Some(ProtocolAction::new(PROTOCOL, action, meta))
        })
        .collect()
}

/// The parties this transaction affects, as the protocol names them in cell
/// data, each at the width its name's data stores it (a 20-byte prefix under
/// layout 3, a whole lock hash under layout 4). The builder merges these by
/// party (`ParticipantId::is_same_party`), so one party named twice (owner
/// and manager of the same name, or a holder named by a layout 3 name's
/// prefix and a layout 4 name's whole hash) ends up one party with both
/// roles.
pub(crate) fn named_participants_for(transitions: &[DotCellTransition]) -> Vec<NamedParticipant> {
    use DotCellTransitionKind::*;

    fn delta(id: &[u8; 20], negative: bool) -> ItemDelta {
        ItemDelta {
            item_id: id.to_vec(),
            kind: ItemKind::Identity(IdentityStandard::DotCell),
            magnitude: 1.into(),
            negative,
        }
    }

    let mut out: Vec<NamedParticipant> = Vec::new();
    for t in transitions {
        let mut push = |id: ParticipantId, item_deltas: Vec<ItemDelta>, roles: u8| {
            out.push(NamedParticipant {
                id,
                item_deltas,
                roles,
            })
        };
        match &t.kind {
            Register { owner, .. } => push(*owner, vec![delta(&t.id, false)], OWNER_TO),
            Transfer { from, to } | Takeover { from, to } => {
                push(*from, vec![delta(&t.id, true)], OWNER_FROM);
                push(*to, vec![delta(&t.id, false)], OWNER_TO);
            }
            List {
                from_owner, sale, ..
            } => {
                push(*from_owner, vec![delta(&t.id, true)], OWNER_FROM);
                push(*sale, vec![delta(&t.id, false)], OWNER_TO);
            }
            CancelSale { sale, to_owner, .. } => {
                push(*sale, vec![delta(&t.id, true)], OWNER_FROM);
                push(*to_owner, vec![delta(&t.id, false)], OWNER_TO);
            }
            Buy { sale, buyer, .. } => {
                push(*sale, vec![delta(&t.id, true)], OWNER_FROM);
                push(*buyer, vec![delta(&t.id, false)], OWNER_TO);
            }
            Recycle { owner, .. } => push(*owner, vec![delta(&t.id, true)], OWNER_FROM),
            // The name passed out of the read, or only its first byte, a
            // ring pointer, its expiry, records or manager changed: no party
            // gained or lost it.
            RingRoot
            | RingLink
            | UnattributedRingLink
            | Renew { .. }
            | ExpiryDecrease { .. }
            | EditRecords
            | EditManager { .. }
            | Touch
            | FirstByteChange
            | Unread => {}
        }
        if let Some(manager) = t.manager_changed_to {
            push(manager, Vec::new(), MANAGER_TO);
        }
    }
    drop_net_zero_item_deltas(&mut out);
    out
}

/// Layer 2 records position changes only. A party that received a name and
/// passed it on in the same transaction (buy, then re-list) holds exactly what
/// it held before: its +1 and -1 for that name cancel, while its roles stay.
fn drop_net_zero_item_deltas(named: &mut [NamedParticipant]) {
    // What a party received and what it gave of a name, each a sum in the
    // deltas' own type (it was one signed `i128`, the magnitude cast into
    // it): the net is zero where the two are equal.
    let mut net: HashMap<(ParticipantId, Vec<u8>), [ckbadger_common::TokenBalance; 2]> =
        HashMap::new();
    for n in named.iter() {
        for d in &n.item_deltas {
            let side =
                &mut net.entry((n.id, d.item_id.clone())).or_default()[usize::from(d.negative)];
            *side = side
                .checked_add(&d.magnitude)
                .expect("a sum of name counts of one transaction fits 256 bits");
        }
    }
    for n in named.iter_mut() {
        let id = n.id;
        n.item_deltas.retain(|d| {
            net.get(&(id, d.item_id.clone()))
                .is_none_or(|[received, given]| received != given)
        });
    }
}

/// Why a `.cell` name's cell was rewritten as a ring neighbour, with no
/// action of its own in the transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DotcellRelink {
    /// `register`, `register_subname` or `recycle` — the action whose
    /// `metadata.relinked` names the name — or `unattributed` for a rewrite
    /// recorded as [`DOTCELL_RING_RELINK_ACTION`].
    pub by: String,
    /// The registered or recycled name's id; `None` for `unattributed`.
    pub by_id: Option<String>,
}

/// What one transaction did to one `.cell` name ([`dotcell_name_changes`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DotcellNameChange {
    /// The name's one collection action: the coarse action of its own
    /// actions ([`coarse_asset_action`]), else Update for a ring relink.
    pub asset_action: AssetAction,
    /// The name's own `dotcell:*` actions (`metadata.id` is the name; never
    /// [`DOTCELL_RING_RELINK_ACTION`]), in protocol order.
    pub own_actions: Vec<String>,
    /// Set exactly when the name took no own action: the transaction only
    /// rewrote its ring `next` pointer.
    pub relink: Option<DotcellRelink>,
}

/// The one coarse action of a name that took several own protocol actions
/// in one transaction (a `.cell` buy and re-list, a cancel and re-list): the
/// most consequential step, by the fixed precedence Mint > Recycle > Burn >
/// Transfer > Renew > Update. So buy + list is a transfer, cancel_sale +
/// list an update, takeover + list a mint. This is the only place the
/// precedence is decided (it was the API's `coarse_asset_action`, moved here
/// with [`dotcell_name_changes`] in lane "the `.bit` collection row says
/// what its items' cells did", round 2).
pub(crate) fn coarse_asset_action(actions: &[AssetAction]) -> Option<AssetAction> {
    use AssetAction::*;
    let rank = |action: &AssetAction| match action {
        Mint => 0,
        Recycle => 1,
        Burn => 2,
        Transfer => 3,
        Renew => 4,
        Update => 5,
    };
    actions.iter().copied().min_by_key(rank)
}

/// What one transaction did to each `.cell` name its `dotcell:*` actions
/// touch, by the name's id (`0x` + 40 lowercase hex, `metadata.id` as the
/// detector writes it), from those actions alone: THE reading of a `.cell`
/// lifecycle transaction. The collection row (`build_dotcell_tx_activity_entry`,
/// both sync paths) and the API's item and collection feeds
/// (`dotcell_lifecycle_action`, `collectionContext`) all take it (lane "the
/// `.bit` collection row says what its items' cells did", round 2: it was
/// the API's alone, and the row read the actions another way).
///
/// - a name's own actions (`metadata.id` is the name; never `ring_relink`),
///   in protocol order, take precedence; each maps through
///   [`dotcell_asset_action`] and the name's action is [`coarse_asset_action`]
///   of them;
/// - otherwise the transaction rewrote only the name's ring `next` pointer
///   and its action is an Update: either a `register` / `register_subname` /
///   `recycle` names it in `metadata.relinked` (when both a registration and
///   a recycle relinked it, `by` is the registration, the name it now
///   points at), or the indexer recorded the rewrite as an unattributed
///   `ring_relink` naming it in `metadata.id`.
///
/// A contradiction is an error naming the transaction, and the name where the
/// action names one: a `dotcell` action whose metadata is not JSON, own
/// actions together with a
/// `ring_relink` (which the indexer writes only for a next-only rewrite), a
/// relink reference from an action that cannot relink, a relinking action
/// with no id, a `dotcell` action naming no name, an action no mapping
/// knows.
///
/// Both sync paths ask it for every transaction of the chain, cellbases
/// included, and nearly none has a `dotcell` action: such a transaction is
/// answered (no name) before anything is allocated, and the transaction hash
/// is formatted on the error paths alone (lane "the `.bit` collection row
/// says what its items' cells did", round 3, U1: it was formatted first, two
/// heap strings for every transaction of a bulk sync).
pub fn dotcell_name_changes(
    tx_hash: &[u8],
    protocol_actions: &[ProtocolAction],
) -> Result<BTreeMap<String, DotcellNameChange>> {
    if !protocol_actions
        .iter()
        .any(|action| action.protocol == "dotcell")
    {
        return Ok(BTreeMap::new());
    }
    let tx = || hex0x(tx_hash);
    let mut own: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut relinked_by: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let mut unattributed: BTreeSet<String> = BTreeSet::new();
    for action in protocol_actions
        .iter()
        .filter(|action| action.protocol == "dotcell")
    {
        let metadata = action.metadata_value().map_err(|e| {
            anyhow!(
                ".cell action {:?} in {}: metadata: {e}",
                action.action,
                tx()
            )
        })?;
        let id = metadata["id"].as_str().ok_or_else(|| {
            anyhow!(
                ".cell action {:?} in {} names no name (no metadata.id)",
                action.action,
                tx()
            )
        })?;
        if action.action == DOTCELL_RING_RELINK_ACTION {
            unattributed.insert(id.to_string());
            continue;
        }
        own.entry(id.to_string())
            .or_default()
            .push(action.action.clone());
        if let Some(neighbour) = metadata["relinked"].as_str() {
            if neighbour == id {
                continue;
            }
            if !matches!(
                action.action.as_str(),
                "register" | "register_subname" | "recycle"
            ) {
                bail!(
                    ".cell action {:?} in {} relinks {neighbour}; only register, register_subname and recycle relink a neighbour",
                    action.action,
                    tx()
                );
            }
            relinked_by
                .entry(neighbour.to_string())
                .or_default()
                .push((action.action.clone(), id.to_string()));
        }
    }

    let mut changes = BTreeMap::new();
    let names: BTreeSet<&String> = own
        .keys()
        .chain(relinked_by.keys())
        .chain(unattributed.iter())
        .collect();
    for name in names {
        let own_actions = own.get(name).cloned().unwrap_or_default();
        let ring_relink = unattributed.contains(name);
        if !own_actions.is_empty() && ring_relink {
            bail!(
                ".cell transaction {} records both own actions {own_actions:?} and an unattributed ring relink for {name}",
                tx()
            );
        }
        let asset_actions = own_actions
            .iter()
            .map(|action| dotcell_asset_action(action).map_err(|e| anyhow!("tx {}: {e}", tx())))
            .collect::<Result<Vec<_>>>()?;
        let change = match coarse_asset_action(&asset_actions) {
            Some(asset_action) => DotcellNameChange {
                asset_action,
                own_actions,
                relink: None,
            },
            None => {
                let relinks = relinked_by.get(name).map(Vec::as_slice).unwrap_or(&[]);
                let registration = relinks
                    .iter()
                    .find(|(by, _)| by == "register" || by == "register_subname");
                let relink = match registration.or(relinks.first()) {
                    Some((by, by_id)) => DotcellRelink {
                        by: by.clone(),
                        by_id: Some(by_id.clone()),
                    },
                    None => DotcellRelink {
                        by: "unattributed".to_string(),
                        by_id: None,
                    },
                };
                DotcellNameChange {
                    asset_action: AssetAction::Update,
                    own_actions: Vec::new(),
                    relink: Some(relink),
                }
            }
        };
        changes.insert(name.clone(), change);
    }
    Ok(changes)
}

/// The `.cell` collection feed entry for one transaction, derived from the
/// `dotcell:*` actions already written to `CF_TX_ACTIONS`. Both sync paths call
/// this with the same input, so the feed cannot diverge between them.
///
/// Its actions are what the transaction did to every name it touched
/// ([`dotcell_name_changes`], the reading the API's item and collection
/// feeds take), the ring neighbour a registration or a recycle rewrote
/// included (an Update), each once, in the enum's order; a transaction that
/// touched no name has no row. Before lane "the `.bit` collection row says
/// what its items' cells did", round 2, the row was the distinct actions of
/// the transaction's own `dotcell` actions: a registration that rewrote its
/// ring predecessor was a Mint alone where the feed read minted and updated
/// (91 of 216 mainnet `.cell` rows), a buy and re-list a Transfer and an
/// Update where it read transferred, and a ring relink no row.
pub(crate) fn build_dotcell_tx_activity_entry(
    actions: &[ProtocolAction],
    tx_hash: &[u8],
    block_hash: &[u8],
    timestamp_ms: i64,
) -> Result<Option<ObjectCollectionActivityEntry>> {
    let mut asset_actions: Vec<AssetAction> = dotcell_name_changes(tx_hash, actions)?
        .into_values()
        .map(|change| change.asset_action)
        .collect();
    asset_actions.sort_by_key(|action| action.compact());
    asset_actions.dedup();
    Ok(
        (!asset_actions.is_empty()).then(|| ObjectCollectionActivityEntry {
            tx_hash: tx_hash.to_vec(),
            block_hash: block_hash.to_vec(),
            timestamp_ms,
            actions: asset_actions,
        }),
    )
}

pub(crate) struct DotCellDetector {
    /// The network whose `.cell` deployments the detector reads.
    network: crate::parser::registry::Network,
    account_code_hashes: HashSet<[u8; 32]>,
    /// The builder asks a detector once per participating owner (`detect`)
    /// and once more for its named parties, all for the same transaction.
    /// The classification is kept for the transaction it was computed for,
    /// keyed by (tx hash, block hash) because a takeover depends on the block.
    last: Mutex<Option<ClassifiedTx>>,
    classifications: AtomicUsize,
}

struct ClassifiedTx {
    tx_hash: Vec<u8>,
    block_hash: Vec<u8>,
    transitions: Vec<DotCellTransition>,
}

impl DotCellDetector {
    pub(crate) fn new(network: crate::parser::registry::Network) -> Self {
        let mut account_code_hashes = HashSet::new();
        // A batch pre-filter: the code hashes of the Cells Account's
        // registered pairs on the network (the detector then reads each
        // cell's pair).
        for ((code_hash, _), protocol) in PROTOCOL_REGISTRY.protocol_pairs_on(network) {
            if protocol != ProtocolScript::DotCellAccount {
                continue;
            }
            let hash: [u8; 32] = code_hash.try_into().unwrap_or_else(|_| {
                panic!(
                    "Cells Account code hash is not 32 bytes: 0x{}",
                    hex::encode(code_hash)
                )
            });
            account_code_hashes.insert(hash);
        }
        Self {
            network,
            account_code_hashes,
            last: Mutex::new(None),
            classifications: AtomicUsize::new(0),
        }
    }

    /// The transaction's transitions, classified once however many times the
    /// builder asks.
    fn transitions(&self, tx: &TxView<'_>) -> Result<Vec<DotCellTransition>> {
        let mut last = self
            .last
            .lock()
            .map_err(|_| anyhow!("dotcell detector classification cache is poisoned"))?;
        if let Some(cached) = last.as_ref() {
            if cached.tx_hash == tx.tx_hash && cached.block_hash == tx.block_hash {
                return Ok(cached.transitions.clone());
            }
        }
        let transitions = classify_dotcell_transitions(self.network, tx)?;
        self.classifications.fetch_add(1, Ordering::Relaxed);
        *last = Some(ClassifiedTx {
            tx_hash: tx.tx_hash.to_vec(),
            block_hash: tx.block_hash.to_vec(),
            transitions: transitions.clone(),
        });
        Ok(transitions)
    }

    #[cfg(test)]
    pub(crate) fn classifications(&self) -> usize {
        self.classifications.load(Ordering::Relaxed)
    }
}

/// The protocol id of this detector's actions (`docs/metadata/protocols.toml`).
const PROTOCOL: &str = "dotcell";

impl ProtocolDetector for DotCellDetector {
    fn protocol(&self) -> &'static str {
        PROTOCOL
    }

    fn might_apply_batch(
        &self,
        _lock_code_hashes: &HashSet<[u8; 32]>,
        type_code_hashes: &HashSet<[u8; 32]>,
    ) -> bool {
        type_code_hashes
            .iter()
            .any(|hash| self.account_code_hashes.contains(hash))
    }

    fn might_apply(&self, tx: &TxView<'_>) -> bool {
        tx.inputs.iter().any(|input| input.dotcell.is_some())
            || tx.outputs.iter().any(|output| {
                output
                    .type_code_hash
                    .zip(output.type_hash_type)
                    .is_some_and(|(code_hash, hash_type)| {
                        DotCellParser::is_account_type_script(self.network, code_hash, hash_type)
                    })
            })
    }

    fn detect(
        &self,
        tx: &TxView<'_>,
        _owner_lock_hash: &[u8],
        _accum: &OwnerAccum<'_>,
        _item_deltas: &[ItemDelta],
        _type_calls: &[TypeCallEntry],
        _lock_calls: &[LockCallEntry],
    ) -> Result<Vec<ProtocolAction>> {
        // Tx-level: the builder asks once per participating owner and dedups
        // by (protocol, action, metadata). Each action's metadata carries the
        // name id, so two names in one tx never collapse into one.
        Ok(protocol_actions_for(&self.transitions(tx)?))
    }

    fn name_participants(&self, tx: &TxView<'_>) -> Result<Vec<NamedParticipant>> {
        Ok(named_participants_for(&self.transitions(tx)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::writer::activities::{
        build_tx_actions_for_block_with_io, InputCellView, OutputCellView, TxView,
    };
    use crate::parser::dotcell_fixtures::{CellFixture, TxFixture};
    use crate::parser::test_helpers::real_dotcell as fixture;
    use crate::parser::{DotCellNameData, DotCellParser, ScriptParser};
    use crate::rpc::parse_hex_to_bytes;
    use ckbadger_store::types::{
        participant_roles::{MANAGER_TO, OWNER_FROM, OWNER_TO},
        AssetAction, IdentityStandard, ItemDelta, ItemKind, ParticipantId,
    };

    // ── Fixture → TxView bridge ────────────────────────────────────────────

    struct OwnedCell {
        capacity: i64,
        lock_script_hash: Vec<u8>,
        lock_code_hash: Vec<u8>,
        lock_args: Vec<u8>,
        type_code_hash: Option<Vec<u8>>,
        type_args: Option<Vec<u8>>,
        type_script_hash: Option<Vec<u8>>,
        data: Vec<u8>,
        /// For inputs: the name this cell carried before it was spent.
        dotcell: Option<DotCellNameData>,
        /// For outputs: the one read's verdict a sync path hands over
        /// (`OutputCellView::item`), read on first view: the name its data
        /// decodes to under the Cells Account type script. The detector reads
        /// only the name of the facts, so the fixture carries no records.
        item: std::cell::OnceCell<Option<CellProtocolFacts>>,
        /// The network the fixture was captured from.
        network: crate::parser::registry::Network,
    }

    impl OwnedCell {
        fn from_fixture(network: crate::parser::registry::Network, cell: &CellFixture) -> Self {
            let lock = cell.lock_script();
            let type_script = cell.type_script();
            let data = parse_hex_to_bytes(cell.data);
            let dotcell = DotCellParser::parse_name_cell(network, &cell.output(), cell.data)
                .expect("fixture name cell must decode");
            Self {
                capacity: i64::from_str_radix(cell.capacity.trim_start_matches("0x"), 16)
                    .expect("hex capacity"),
                lock_script_hash: ScriptParser::compute_script_hash(&lock),
                lock_code_hash: parse_hex_to_bytes(cell.lock_code_hash),
                lock_args: parse_hex_to_bytes(cell.lock_args),
                type_code_hash: cell.type_code_hash.map(parse_hex_to_bytes),
                type_args: cell.type_args.map(parse_hex_to_bytes),
                type_script_hash: type_script.as_ref().map(ScriptParser::compute_script_hash),
                data,
                dotcell,
                item: std::cell::OnceCell::new(),
                network,
            }
        }

        fn item(&self) -> Option<&CellProtocolFacts> {
            let network = self.network;
            self.item
                .get_or_init(|| {
                    let is_name_cell = self.type_code_hash.as_deref().is_some_and(|code_hash| {
                        DotCellParser::is_account_type_script(network, code_hash, 1)
                    });
                    let namespace_args: [u8; 20] = self.type_args.as_deref()?.try_into().ok()?;
                    let name = DotCellParser::parse_name_data(&self.data).ok()?;
                    is_name_cell.then(|| {
                        CellProtocolFacts::DotCell(Box::new(
                            crate::parser::protocol_cell::DotCellProtocolFacts {
                                name,
                                namespace_args,
                                records: Vec::new(),
                            },
                        ))
                    })
                })
                .as_ref()
        }

        fn input_view(&self) -> InputCellView<'_> {
            InputCellView {
                previous_tx_hash: &[0u8; 32],
                previous_output_index: 0,
                lock_script_hash: &self.lock_script_hash,
                lock_code_hash: &self.lock_code_hash,
                lock_hash_type: 1,
                lock_args: &self.lock_args,
                capacity: self.capacity,
                occupied_capacity: 0,
                type_code_hash: self.type_code_hash.as_deref(),
                type_hash_type: self.type_code_hash.as_ref().map(|_| 1),
                type_script_hash: self.type_script_hash.as_deref(),
                type_args: self.type_args.as_deref(),
                udt_amount: None,
                item_id: None,
                // Both sync paths carry this; the input itself has no data.
                dotcell: self.dotcell.as_ref(),
                data_size: 0,
                data: &[],
                is_dao_withdraw_request: false,
                dao_compensation: None,
            }
        }

        fn output_view(&self) -> OutputCellView<'_> {
            OutputCellView {
                capacity: self.capacity,
                lock_code_hash: &self.lock_code_hash,
                lock_hash_type: 1,
                lock_args: &self.lock_args,
                lock_script_hash: &self.lock_script_hash,
                type_code_hash: self.type_code_hash.as_deref(),
                type_hash_type: self.type_code_hash.as_ref().map(|_| 1),
                type_args: self.type_args.as_deref(),
                type_script_hash: self.type_script_hash.as_deref(),
                data_hash: &[],
                data_size: self.data.len() as i32,
                data: &self.data,
                item: self.item(),
            }
        }
    }

    struct OwnedTx {
        tx_hash: Vec<u8>,
        block_hash: Vec<u8>,
        inputs: Vec<OwnedCell>,
        outputs: Vec<OwnedCell>,
    }

    impl OwnedTx {
        fn from_fixture(f: &TxFixture) -> Self {
            Self {
                tx_hash: parse_hex_to_bytes(f.tx_hash),
                block_hash: parse_hex_to_bytes(f.block_hash),
                inputs: f
                    .inputs
                    .iter()
                    .map(|cell| OwnedCell::from_fixture(f.registry_network(), cell))
                    .collect(),
                outputs: f
                    .outputs
                    .iter()
                    .map(|cell| OwnedCell::from_fixture(f.registry_network(), cell))
                    .collect(),
            }
        }

        fn view(&self) -> TxView<'_> {
            TxView {
                unread_item_type_scripts: Vec::new(),
                rereads: Vec::new(),
                tx_hash: &self.tx_hash,
                block_hash: &self.block_hash,
                tx_index: 1,
                block_number: 1,
                timestamp: 1_700_000_000_000,
                is_cellbase: false,
                dotbit_action: None,
                inputs: self.inputs.iter().map(OwnedCell::input_view).collect(),
                outputs: self.outputs.iter().map(OwnedCell::output_view).collect(),
            }
        }
    }

    /// Lane "protocol drift", T, step 6: the real edit of `up1127consent`
    /// (T10). With the transaction's unreadable output under the name's type
    /// script in the set (`TxView::unread_item_type_scripts`), the consumed
    /// name passed out of the read: one `unread` action, no party gains or
    /// loses it, and its collection action is an update. Without the set (the
    /// base, and the tx-pool mirror) the same view reads as a recycle.
    /// Re-pointed (lane "protocol drift", V; it was
    /// `the_real_edit_into_layout_4_is_unread_not_a_recycle`): the read knows
    /// layout 4 now, so output 0's first byte is changed from 0x04 to 0x05, a
    /// first byte it does not know; every other byte is T10's.
    #[test]
    fn an_edit_into_a_first_byte_the_read_does_not_know_is_unread_not_a_recycle() {
        let network = crate::parser::registry::Network::Testnet;
        let tx = &crate::parser::test_helpers::real_dotcell::T10_EDIT_INTO_LAYOUT_4;
        // The bridge decodes a fixture's name cells; output 0 is the one the
        // read refuses, so it is bridged with the spent name's data and then
        // given its own bytes (an output's view reads only its data).
        let mut unreadable = OwnedCell::from_fixture(
            network,
            &CellFixture {
                data: tx.inputs[0].data,
                ..tx.outputs[0]
            },
        );
        unreadable.data = parse_hex_to_bytes(tx.outputs[0].data);
        assert_eq!(
            unreadable.data[0], 0x04,
            "T10's output 0 is the name in layout 4"
        );
        unreadable.data[0] = 0x05;
        let owned = OwnedTx {
            tx_hash: parse_hex_to_bytes(tx.tx_hash),
            block_hash: parse_hex_to_bytes(tx.block_hash),
            inputs: tx
                .inputs
                .iter()
                .map(|cell| OwnedCell::from_fixture(network, cell))
                .collect(),
            outputs: vec![unreadable, OwnedCell::from_fixture(network, &tx.outputs[1])],
        };
        let mut view = owned.view();
        assert!(
            view.outputs[0].item.is_none(),
            "a first byte the read does not know is not read"
        );
        let unread = view.outputs[0].type_script_hash.expect("a typed output");
        view.unread_item_type_scripts = vec![unread];
        let transitions = classify_dotcell_transitions(network, &view).unwrap();
        assert_eq!(transitions.len(), 1, "{transitions:?}");
        assert_eq!(transitions[0].kind, DotCellTransitionKind::Unread);
        assert_eq!(transitions[0].label, "up1127consent");
        assert_eq!(
            action_name(&transitions[0].kind),
            Some(DOTCELL_UNREAD_ACTION)
        );
        assert!(named_participants_for(&transitions).is_empty());
        assert_eq!(
            dotcell_asset_action(DOTCELL_UNREAD_ACTION).unwrap(),
            AssetAction::Update
        );
        let base = classify_dotcell_transitions(network, &owned.view()).unwrap();
        assert!(
            matches!(base[0].kind, DotCellTransitionKind::Recycle { .. }),
            "{base:?}"
        );
    }

    fn hex20(hex: &str) -> [u8; 20] {
        parse_hex_to_bytes(hex).try_into().expect("20 bytes")
    }

    fn identity_plus(id: &[u8; 20]) -> ItemDelta {
        ItemDelta {
            item_id: id.to_vec(),
            kind: ItemKind::Identity(IdentityStandard::DotCell),
            magnitude: 1.into(),
            negative: false,
        }
    }

    fn identity_minus(id: &[u8; 20]) -> ItemDelta {
        ItemDelta {
            item_id: id.to_vec(),
            kind: ItemKind::Identity(IdentityStandard::DotCell),
            magnitude: 1.into(),
            negative: true,
        }
    }

    fn transitions(f: &TxFixture) -> Vec<DotCellTransition> {
        let network = f.registry_network();
        let owned = OwnedTx::from_fixture(f);
        classify_dotcell_transitions(network, &owned.view()).expect("classification")
    }

    fn actions_for(f: &TxFixture) -> Vec<ckbadger_store::types::ProtocolAction> {
        protocol_actions_for(&transitions(f))
    }

    /// The raw per-transition list, before the builder merges by party.
    fn named_for(f: &TxFixture) -> Vec<NamedParticipant> {
        named_participants_for(&transitions(f))
    }

    /// What the builder actually persists: one `ParticipantDelta` per party,
    /// with named roles merged into the lock participant when that party also
    /// holds a cell here.
    fn built_participants(f: &TxFixture) -> Vec<ckbadger_store::types::ParticipantDelta> {
        let network = f.registry_network();
        let owned = OwnedTx::from_fixture(f);
        let built = build_tx_actions_for_block_with_io(
            network,
            &[owned.view()],
            &[Box::new(DotCellDetector::new(network)) as Box<dyn ProtocolDetector>],
        )
        .expect("build");
        built
            .into_iter()
            .next()
            .expect("one tx")
            .actions
            .participants
    }

    fn kind_of<'a>(ts: &'a [DotCellTransition], label: &str) -> &'a DotCellTransitionKind {
        &ts.iter()
            .find(|t| t.label == label)
            .unwrap_or_else(|| panic!("no transition for {label}"))
            .kind
    }

    // ── Real transactions ──────────────────────────────────────────────────

    #[test]
    fn m2_registration_yields_register_and_suppresses_ring_link() {
        let ts = transitions(&fixture::M2_REGISTER_SUPPORT);
        assert_eq!(
            ts.iter()
                .filter(|t| matches!(t.kind, DotCellTransitionKind::RingLink))
                .count(),
            1,
            "the ring predecessor `cellula` only relinked: {ts:?}"
        );
        assert!(matches!(
            kind_of(&ts, "support"),
            DotCellTransitionKind::Register {
                parent_id: None,
                ..
            }
        ));

        let actions = actions_for(&fixture::M2_REGISTER_SUPPORT);
        assert_eq!(
            actions.len(),
            1,
            "the ring relink emits nothing: {actions:?}"
        );
        assert_eq!(actions[0].protocol, "dotcell");
        assert_eq!(actions[0].action, "register");
        // The relink emits no action of its own; the registration names the
        // neighbour it rewrote, so that neighbour's history can say why its
        // cell changed.
        let cellula = ts
            .iter()
            .find(|t| t.label == "cellula")
            .expect("the ring predecessor has a transition");
        assert_eq!(
            actions[0].metadata.to_value().unwrap()["relinked"],
            serde_json::json!(hex0x(&cellula.id))
        );

        let support_id = hex20("0x62d71147ac82b83c8531126cacb0d2f072bfd94a");
        let registrant20 = hex20("0x57d926a44d83fc13b21ce037b1e31f4223e3c867");
        assert_eq!(
            named_for(&fixture::M2_REGISTER_SUPPORT)
                .iter()
                .map(|n| n.id)
                .collect::<Vec<_>>(),
            vec![
                ParticipantId::LockPrefix(registrant20),
                ParticipantId::LockPrefix(registrant20)
            ],
            "owner_to and manager_to are named separately; the builder merges them"
        );

        // The registrant DOES hold cells here (it paid), so the named party is
        // the same party as that lock participant, not a second one.
        let built = built_participants(&fixture::M2_REGISTER_SUPPORT);
        let registrant = built
            .iter()
            .find(|p| p.id.as_bytes()[..20] == registrant20[..])
            .expect("registrant participates");
        assert_eq!(
            registrant.id,
            ParticipantId::lock(&parse_hex_to_bytes(
                "0x57d926a44d83fc13b21ce037b1e31f4223e3c867cfa3f60e1324d5bfd5cd742d"
            ))
            .unwrap(),
            "a named prefix that matches exactly one cell owner IS that owner"
        );
        assert_eq!(registrant.item_deltas, vec![identity_plus(&support_id)]);
        assert_eq!(registrant.roles, OWNER_TO | MANAGER_TO);

        // The Account Lock holds every name cell, and gains no identity.
        let account_lock = ScriptParser::compute_script_hash(
            &fixture::M2_REGISTER_SUPPORT.outputs[1].lock_script(),
        );
        let account_lock_party = built
            .iter()
            .find(|p| p.id == ParticipantId::lock(&account_lock).unwrap())
            .expect("the Account Lock holds the name cells");
        assert!(
            account_lock_party.item_deltas.is_empty(),
            "the protocol's own lock never owns the names it holds"
        );
    }

    #[test]
    fn m3_transfer_names_previous_and_new_owner() {
        let ts = transitions(&fixture::M3_TRANSFER_ABUSE);
        let from = hex20("0x57d926a44d83fc13b21ce037b1e31f4223e3c867");
        let to = hex20("0xac55d7dab2e9a4b85775a811bb4063e94cc98182");
        assert_eq!(
            kind_of(&ts, "abuse"),
            &DotCellTransitionKind::Transfer {
                from: ParticipantId::LockPrefix(from),
                to: ParticipantId::LockPrefix(to)
            }
        );
        let abuse_id = hex20("0xa8d5f7507b9f3d30090253a741c1c80cb0cb121c");
        let built = built_participants(&fixture::M3_TRANSFER_ABUSE);

        // The previous owner spends their own cell here, so they are a LOCK
        // participant carrying the -1.
        let sender = built
            .iter()
            .find(|p| {
                p.id == ParticipantId::lock(&parse_hex_to_bytes(
                    "0x57d926a44d83fc13b21ce037b1e31f4223e3c867cfa3f60e1324d5bfd5cd742d",
                ))
                .unwrap()
            })
            .expect("previous owner participates through its own cell");
        assert_eq!(sender.item_deltas, vec![identity_minus(&abuse_id)]);
        assert_eq!(sender.roles, OWNER_FROM);

        // The recipient holds no cell: a standalone prefix participant.
        let recipient = built
            .iter()
            .find(|p| p.id == ParticipantId::LockPrefix(to))
            .expect("recipient is named");
        assert_eq!(recipient.ckb_delta, 0);
        assert_eq!(recipient.item_deltas, vec![identity_plus(&abuse_id)]);
        assert_eq!(recipient.roles, OWNER_TO | MANAGER_TO);
        assert!(from != to);

        assert_eq!(
            actions_for(&fixture::M3_TRANSFER_ABUSE)[0].action,
            "transfer"
        );
    }

    /// The recipient of a mainnet transfer holds no cell in the transaction
    /// (0/57 mainnet owner changes did). The builder must still make them a
    /// standalone participant of their own.
    #[test]
    fn m4_transfer_recipient_absent_from_tx_is_still_named() {
        let network = crate::parser::registry::Network::Mainnet;
        let recipient = hex20("0x1e3a88ca5cc39f1bd38c091b53e33b7c29ebd019");
        let owned = OwnedTx::from_fixture(&fixture::M4_TRANSFER_APT);
        let tx = owned.view();
        assert!(
            !tx.inputs
                .iter()
                .any(|i| i.lock_script_hash[..20] == recipient[..])
                && !tx
                    .outputs
                    .iter()
                    .any(|o| o.lock_script_hash[..20] == recipient[..]),
            "the fixture's point is that the recipient holds no cell here"
        );

        let built = build_tx_actions_for_block_with_io(
            network,
            &[tx],
            &[Box::new(DotCellDetector::new(network)) as Box<dyn ProtocolDetector>],
        )
        .expect("build");
        let apt_id = hex20("0x37561deee27ed512016aa4fd60418487fec9f944");
        let party = built[0]
            .actions
            .participants
            .iter()
            .find(|p| p.id == ParticipantId::LockPrefix(recipient))
            .expect("the recipient must be a participant of this transaction");
        assert_eq!(party.ckb_delta, 0, "no cell of theirs moved");
        assert_eq!(party.item_deltas, vec![identity_plus(&apt_id)]);
        assert_eq!(party.roles, OWNER_TO | MANAGER_TO);
    }

    /// resync/protocol-pairs: the Sale Lock is `.cell`'s by its registered
    /// pair only. The real listing with the name moved under the Sale Lock's
    /// code hash by `data` instead (a pair anyone can lock a cell with; no such
    /// binary runs) is no listing: no `list` action, no sale instance, and the
    /// lock stays a called lock.
    #[test]
    fn the_sale_lock_lists_only_by_its_registered_pair() {
        let network = crate::parser::registry::Network::Mainnet;
        let sale_lock = parse_hex_to_bytes(
            "0x086c8f4e9d4272e3dfbaca399792f730e6604591e87931ee6d67047a3c900879",
        );
        let owned = OwnedTx::from_fixture(&fixture::M5_LIST_SATOSHI);
        let tx = owned.view();
        assert!(
            tx.outputs
                .iter()
                .any(|o| o.lock_code_hash == sale_lock && o.lock_hash_type == 1),
            "the fixture lists under the registered Sale Lock"
        );
        let detectors: Vec<Box<dyn crate::db::writer::activities::ProtocolDetector>> =
            vec![Box::new(DotCellDetector::new(network))];
        let registered =
            build_tx_actions_for_block_with_io(network, std::slice::from_ref(&tx), &detectors)
                .unwrap();
        assert!(registered[0]
            .actions
            .protocol_actions
            .iter()
            .any(|a| a.protocol == "dotcell" && a.action == "list"));

        let by_data = crate::db::writer::activities::with_lock_by(&tx, &sale_lock, 0);
        assert!(
            sale_instances(network, &by_data).unwrap().is_empty(),
            "no sale instance"
        );
        // a fresh detector: it caches a transaction's transitions by its hash
        let detectors: Vec<Box<dyn crate::db::writer::activities::ProtocolDetector>> =
            vec![Box::new(DotCellDetector::new(network))];
        let built = build_tx_actions_for_block_with_io(network, &[by_data], &detectors).unwrap();
        let actions = &built[0].actions;
        assert!(
            !actions
                .protocol_actions
                .iter()
                .any(|a| a.protocol == "dotcell" && a.action == "list"),
            "by data is no listing: {:?}",
            actions.protocol_actions
        );
        assert!(
            actions
                .lock_calls
                .iter()
                .any(|call| call.lock_code_hash == sale_lock && call.lock_hash_type == 0),
            "the Sale Lock's code hash by data stays a called lock: {:?}",
            actions.lock_calls
        );
    }

    #[test]
    fn m5_list_names_seller_and_sale_lock_instance() {
        let ts = transitions(&fixture::M5_LIST_SATOSHI);
        let seller20 = hex20("0xac55d7dab2e9a4b85775a811bb4063e94cc98182");
        let sale20 = hex20("0x4136f1b0aa24b8372b2e52a13e77a24b676d5689");
        assert_eq!(
            kind_of(&ts, "satoshi"),
            &DotCellTransitionKind::List {
                from_owner: ParticipantId::LockPrefix(seller20),
                sale: ParticipantId::LockPrefix(sale20),
                seller32: parse_hex_to_bytes(
                    "0xac55d7dab2e9a4b85775a811bb4063e94cc98182835681d1b7706a491abf6bcf"
                )
                .try_into()
                .unwrap(),
                price: 100_000_000_000_000,
            }
        );
        let actions = actions_for(&fixture::M5_LIST_SATOSHI);
        assert_eq!(actions[0].action, "list");
        assert_eq!(
            actions[0].metadata.to_value().unwrap()["price"],
            serde_json::json!("100000000000000")
        );

        let named = named_for(&fixture::M5_LIST_SATOSHI);
        let satoshi_id = hex20("0xc6384c03addbed0fce0a6b66a53f7b9f279e72f9");
        let seller = named
            .iter()
            .find(|n| n.id == ParticipantId::LockPrefix(seller20))
            .expect("seller named");
        assert_eq!(seller.item_deltas, vec![identity_minus(&satoshi_id)]);
        assert_eq!(seller.roles, OWNER_FROM);
        let sale = named
            .iter()
            .find(|n| n.id == ParticipantId::LockPrefix(sale20))
            .expect("sale lock instance named");
        assert_eq!(sale.item_deltas, vec![identity_plus(&satoshi_id)]);
        assert_ne!(sale.roles & OWNER_TO, 0);
    }

    #[test]
    fn t7_buy_names_sale_lock_and_buyer_not_seller() {
        let ts = transitions(&fixture::T7_BUY_CARTAOPROVA);
        let sale20 = hex20("0xcb736f437a28b77ecb038cc147c2171ed83fc371");
        let buyer20 = hex20("0x58e6c6f873af57732daae458be3c56c2c847b141");
        assert_eq!(
            kind_of(&ts, "cartaoprova3695"),
            &DotCellTransitionKind::Buy {
                sale: ParticipantId::LockPrefix(sale20),
                seller32: parse_hex_to_bytes(
                    "0x9d602bfc26415da790c79526703cbbc1e9267cbe4be38f8f98b769ad0a90e1a1"
                )
                .try_into()
                .unwrap(),
                price: 10_000_000_000,
                buyer: ParticipantId::LockPrefix(buyer20),
            }
        );
        assert_eq!(actions_for(&fixture::T7_BUY_CARTAOPROVA)[0].action, "buy");

        let named = named_for(&fixture::T7_BUY_CARTAOPROVA);
        let id = hex20("0xac485eebad1a642cc759559e02782791ad3ae89c");
        assert_eq!(
            named
                .iter()
                .find(|n| n.id == ParticipantId::LockPrefix(sale20))
                .unwrap()
                .item_deltas,
            vec![identity_minus(&id)]
        );
        assert_eq!(
            named
                .iter()
                .find(|n| n.id == ParticipantId::LockPrefix(buyer20))
                .unwrap()
                .item_deltas,
            vec![identity_plus(&id)]
        );
        let seller20 = hex20("0x9d602bfc26415da790c79526703cbbc1e9267cbe");
        assert!(
            !named
                .iter()
                .any(|n| n.id == ParticipantId::LockPrefix(seller20)),
            "the seller is paid in a cell of their own, so they are a LOCK participant, not a named one"
        );
    }

    #[test]
    fn t8_cancel_returns_name_to_seller() {
        let ts = transitions(&fixture::T8_CANCEL_CARTAOPROVA);
        let sale20 = hex20("0xe9d1bfb8a04cb4323b0b2514635dd85ba88161c1");
        let seller20 = hex20("0x58e6c6f873af57732daae458be3c56c2c847b141");
        assert_eq!(
            kind_of(&ts, "cartaoprova3695"),
            &DotCellTransitionKind::CancelSale {
                sale: ParticipantId::LockPrefix(sale20),
                seller32: parse_hex_to_bytes(
                    "0x58e6c6f873af57732daae458be3c56c2c847b14123b09908c29da905e754fc42"
                )
                .try_into()
                .unwrap(),
                price: 10_000_000_000,
                to_owner: ParticipantId::LockPrefix(seller20),
            }
        );
        assert_eq!(
            actions_for(&fixture::T8_CANCEL_CARTAOPROVA)[0].action,
            "cancel_sale"
        );
        let named = named_for(&fixture::T8_CANCEL_CARTAOPROVA);
        let id = hex20("0xac485eebad1a642cc759559e02782791ad3ae89c");
        assert_eq!(
            named
                .iter()
                .find(|n| n.id == ParticipantId::LockPrefix(sale20))
                .unwrap()
                .item_deltas,
            vec![identity_minus(&id)]
        );
        assert_eq!(
            named
                .iter()
                .find(|n| n.id == ParticipantId::LockPrefix(seller20))
                .unwrap()
                .item_deltas,
            vec![identity_plus(&id)]
        );
    }

    #[test]
    fn t4_edit_manager_names_new_manager_without_delta() {
        let ts = transitions(&fixture::T4_EDIT_MANAGER);
        let from = hex20("0xd5026c2c742a379b0c422271a4e1f59b211a6c31");
        let to = hex20("0x58e6c6f873af57732daae458be3c56c2c847b141");
        assert_eq!(
            kind_of(&ts, "v3-first-name"),
            &DotCellTransitionKind::EditManager {
                from: ParticipantId::LockPrefix(from),
                to: ParticipantId::LockPrefix(to)
            }
        );
        assert_eq!(
            actions_for(&fixture::T4_EDIT_MANAGER)[0].action,
            "edit_manager"
        );
        assert_eq!(
            named_for(&fixture::T4_EDIT_MANAGER),
            vec![NamedParticipant {
                id: ParticipantId::LockPrefix(to),
                item_deltas: vec![],
                roles: MANAGER_TO,
            }],
            "a new manager gained a right, not an item"
        );
    }

    #[test]
    fn t5_renew_has_no_named_participants() {
        let ts = transitions(&fixture::T5_RENEW);
        assert_eq!(
            kind_of(&ts, "v3-first-name"),
            &DotCellTransitionKind::Renew {
                from: 1_820_524_007,
                to: 1_852_060_007
            }
        );
        let actions = actions_for(&fixture::T5_RENEW);
        assert_eq!(actions[0].action, "renew");
        assert_eq!(
            actions[0].metadata.to_value().unwrap()["expiryFrom"],
            serde_json::json!(1_820_524_007u64)
        );
        assert_eq!(
            actions[0].metadata.to_value().unwrap()["expiryTo"],
            serde_json::json!(1_852_060_007u64)
        );
        assert!(named_for(&fixture::T5_RENEW).is_empty());
    }

    #[test]
    fn t3_subname_registration_carries_parent_id() {
        let ts = transitions(&fixture::T3_REGISTER_SUBNAME);
        let parent = hex20("0x4144e782dfaadeeb07625e11e4b6de717893aacb");
        assert!(matches!(
            kind_of(&ts, "shop.v3-first-name"),
            DotCellTransitionKind::Register {
                parent_id: Some(p),
                ..
            } if *p == parent
        ));
        assert!(
            matches!(
                kind_of(&ts, "v3-first-name"),
                DotCellTransitionKind::RingLink
            ),
            "the parent is also the ring predecessor here: only `next` changed"
        );
        let actions = actions_for(&fixture::T3_REGISTER_SUBNAME);
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].action, "register_subname");
        assert_eq!(
            actions[0].metadata.to_value().unwrap()["parentId"],
            serde_json::json!("0x4144e782dfaadeeb07625e11e4b6de717893aacb")
        );
        assert_eq!(
            actions[0].metadata.to_value().unwrap()["relinked"],
            serde_json::json!("0x4144e782dfaadeeb07625e11e4b6de717893aacb"),
            "the sub-name's ring predecessor is its parent here"
        );
    }

    #[test]
    fn t9_identical_recreation_is_touch() {
        let ts = transitions(&fixture::T9_TOUCH_REF43EUEW);
        assert_eq!(kind_of(&ts, "ref43euew"), &DotCellTransitionKind::Touch);
        assert_eq!(actions_for(&fixture::T9_TOUCH_REF43EUEW)[0].action, "touch");
        assert!(named_for(&fixture::T9_TOUCH_REF43EUEW).is_empty());
    }

    #[test]
    fn ring_root_is_not_an_identity_and_emits_nothing() {
        for f in [&fixture::M1_RING_ROOT, &fixture::T1_RING_ROOT] {
            let ts = transitions(f);
            assert_eq!(ts.len(), 1);
            assert_eq!(ts[0].kind, DotCellTransitionKind::RingRoot);
            assert!(actions_for(f).is_empty());
            assert!(named_for(f).is_empty());
        }
    }

    /// The ring root is infrastructure on EITHER side of a transaction. Bulk
    /// hands the classifier the consumed root's state; live cannot (the root
    /// is no identity, so there is no stored name to rebuild it from). Both
    /// must still read the same thing: `RingRoot`, which emits nothing.
    #[test]
    fn a_consumed_ring_root_is_ring_root_whatever_the_input_view_holds() {
        let network = crate::parser::registry::Network::Mainnet;
        let root_cell = |as_input: bool| {
            let mut cell = OwnedCell::from_fixture(
                fixture::M1_RING_ROOT.registry_network(),
                &fixture::M1_RING_ROOT.outputs[0],
            );
            if !as_input {
                cell.dotcell = None;
            }
            cell
        };
        // Re-created byte-identical, with the input view carrying the root
        // (bulk) and without it (live).
        for input_view_has_root in [true, false] {
            let owned = synthetic_tx(vec![root_cell(input_view_has_root)], vec![root_cell(false)]);
            let ts = classify_dotcell_transitions(network, &owned.view()).unwrap();
            assert_eq!(ts.len(), 1);
            assert_eq!(
                ts[0].kind,
                DotCellTransitionKind::RingRoot,
                "input view has root: {input_view_has_root}"
            );
            assert!(protocol_actions_for(&ts).is_empty());
            assert!(named_participants_for(&ts).is_empty());
        }
        // Consumed and not re-created: still infrastructure, not a recycle.
        let owned = synthetic_tx(vec![root_cell(true)], vec![]);
        let ts = classify_dotcell_transitions(network, &owned.view()).unwrap();
        assert_eq!(ts[0].kind, DotCellTransitionKind::RingRoot);
        assert!(protocol_actions_for(&ts).is_empty());
        assert!(named_participants_for(&ts).is_empty());
    }

    // ── Synthetic shapes the chain has not produced yet ────────────────────

    /// Build a name cell's data from parts, so unobserved lifecycle shapes
    /// (recycle, expiry regression, multi-change) can be exercised.
    fn name_data(
        label: &str,
        owner: [u8; 20],
        manager: [u8; 20],
        expiry: u64,
        next: [u8; 20],
        records_hash: [u8; 32],
    ) -> Vec<u8> {
        let mut data = vec![3u8];
        data.extend_from_slice(&records_hash);
        data.extend_from_slice(&next);
        data.extend_from_slice(&expiry.to_le_bytes()[..5]);
        data.extend_from_slice(&owner);
        data.extend_from_slice(&manager);
        data.extend_from_slice(label.as_bytes());
        data
    }

    fn synthetic_cell(data: Vec<u8>, as_input: bool) -> OwnedCell {
        let name = DotCellParser::parse_name_data(&data).expect("synthetic name data");
        OwnedCell {
            capacity: 240_00000000,
            lock_script_hash: vec![0x01; 32],
            lock_code_hash: parse_hex_to_bytes(fixture::ACCOUNT_LOCK_CODE_HASH_MAINNET),
            lock_args: Vec::new(),
            type_code_hash: Some(parse_hex_to_bytes(fixture::ACCOUNT_TYPE_CODE_HASH_MAINNET)),
            type_args: Some(parse_hex_to_bytes(fixture::NAMESPACE_ARGS_MAINNET)),
            type_script_hash: Some(vec![0x02; 32]),
            data: data.clone(),
            dotcell: as_input.then_some(name),
            item: std::cell::OnceCell::new(),
            network: crate::parser::registry::Network::Mainnet,
        }
    }

    fn synthetic_tx(inputs: Vec<OwnedCell>, outputs: Vec<OwnedCell>) -> OwnedTx {
        OwnedTx {
            tx_hash: vec![0xAB; 32],
            block_hash: vec![0xCD; 32],
            inputs,
            outputs,
        }
    }

    #[test]
    fn recycle_is_input_only() {
        let network = crate::parser::registry::Network::Mainnet;
        let owner = [0x44u8; 20];
        let owned = synthetic_tx(
            vec![synthetic_cell(
                name_data("gone", owner, owner, 1_700_000_000, [0u8; 20], [0u8; 32]),
                true,
            )],
            vec![],
        );
        let ts = classify_dotcell_transitions(network, &owned.view()).unwrap();
        assert_eq!(ts.len(), 1);
        assert_eq!(
            ts[0].kind,
            DotCellTransitionKind::Recycle {
                owner: ParticipantId::LockPrefix(owner),
                relinked: None
            }
        );
        let named = named_participants_for(&ts);
        assert_eq!(named.len(), 1);
        assert_eq!(named[0].id, ParticipantId::LockPrefix(owner));
        assert_eq!(named[0].roles, OWNER_FROM);
        assert_eq!(
            named[0].item_deltas,
            vec![identity_minus(&DotCellParser::derive_id("gone"))]
        );
        assert_eq!(protocol_actions_for(&ts)[0].action, "recycle");
    }

    /// A name registered right after the ring root relinks the root, which is
    /// infrastructure: the registration names no relinked neighbour.
    #[test]
    fn registration_after_the_ring_root_names_no_relinked_neighbour() {
        let network = crate::parser::registry::Network::Mainnet;
        let owner = [0x44u8; 20];
        let fresh = DotCellParser::derive_id("fresh");
        let old_successor = [0x99u8; 20];
        let root = |next: [u8; 20], as_input: bool| {
            synthetic_cell(
                name_data("", [0u8; 20], [0u8; 20], 0, next, [0u8; 32]),
                as_input,
            )
        };
        let owned = synthetic_tx(
            vec![root(old_successor, true)],
            vec![
                root(fresh, false),
                synthetic_cell(
                    name_data(
                        "fresh",
                        owner,
                        owner,
                        1_900_000_000,
                        old_successor,
                        [0u8; 32],
                    ),
                    false,
                ),
            ],
        );
        let ts = classify_dotcell_transitions(network, &owned.view()).unwrap();
        let actions = protocol_actions_for(&ts);
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].action, "register");
        assert!(
            actions[0]
                .metadata
                .to_value()
                .unwrap()
                .get("relinked")
                .is_none(),
            "the ring root is never a relinked neighbour: {:?}",
            actions[0].metadata
        );
    }

    /// Two names registered side by side: only the first rewrote an existing
    /// neighbour; the second's predecessor is the first, which is new.
    #[test]
    fn adjacent_registrations_name_only_the_rewritten_neighbour() {
        let network = crate::parser::registry::Network::Mainnet;
        let owner = [0x44u8; 20];
        let a = DotCellParser::derive_id("aaa");
        let b = DotCellParser::derive_id("bbb");
        let successor = [0xEEu8; 20];
        let p = |next: [u8; 20], as_input: bool| {
            synthetic_cell(
                name_data("ppp", owner, owner, 1_900_000_000, next, [0u8; 32]),
                as_input,
            )
        };
        let owned = synthetic_tx(
            vec![p(successor, true)],
            vec![
                p(a, false),
                synthetic_cell(
                    name_data("aaa", owner, owner, 1_900_000_000, b, [0u8; 32]),
                    false,
                ),
                synthetic_cell(
                    name_data("bbb", owner, owner, 1_900_000_000, successor, [0u8; 32]),
                    false,
                ),
            ],
        );
        let ts = classify_dotcell_transitions(network, &owned.view()).unwrap();
        let relinked = |id: [u8; 20]| match &ts.iter().find(|t| t.id == id).unwrap().kind {
            DotCellTransitionKind::Register { relinked, .. } => *relinked,
            other => panic!("not a registration: {other:?}"),
        };
        assert_eq!(relinked(a), Some(DotCellParser::derive_id("ppp")));
        assert_eq!(relinked(b), None);
    }

    /// A recycle rewrites its predecessor past the removed name; the recycle
    /// names that neighbour the same way a registration does.
    #[test]
    fn recycle_names_the_neighbour_it_relinked() {
        let network = crate::parser::registry::Network::Mainnet;
        let owner = [0x44u8; 20];
        let gone = DotCellParser::derive_id("gone");
        let after = [0x77u8; 20];
        let p = |next: [u8; 20], as_input: bool| {
            synthetic_cell(
                name_data("prev", owner, owner, 1_900_000_000, next, [0u8; 32]),
                as_input,
            )
        };
        let owned = synthetic_tx(
            vec![
                p(gone, true),
                synthetic_cell(
                    name_data("gone", owner, owner, 1_700_000_000, after, [0u8; 32]),
                    true,
                ),
            ],
            vec![p(after, false)],
        );
        let ts = classify_dotcell_transitions(network, &owned.view()).unwrap();
        let actions = protocol_actions_for(&ts);
        assert_eq!(
            actions.len(),
            1,
            "the relink itself emits nothing: {actions:?}"
        );
        assert_eq!(actions[0].action, "recycle");
        assert_eq!(
            actions[0].metadata.to_value().unwrap()["relinked"],
            serde_json::json!(hex0x(&DotCellParser::derive_id("prev")))
        );
    }

    /// Two neighbours pointing at the same new successor in one tx is a ring
    /// shape the closed-source contract is only observed, not known, to
    /// forbid. The sync must not stop: the registration names neither, and
    /// each neighbour is recorded as its own `ring_relink` (no feed entry).
    #[test]
    fn two_neighbours_relinked_to_one_successor_are_attributed_to_neither() {
        let network = crate::parser::registry::Network::Mainnet;
        let owner = [0x44u8; 20];
        let target = DotCellParser::derive_id("target");
        let cell = |label: &str, next: [u8; 20], as_input: bool| {
            synthetic_cell(
                name_data(label, owner, owner, 1_900_000_000, next, [0u8; 32]),
                as_input,
            )
        };
        let owned = synthetic_tx(
            vec![cell("one", [0x01; 20], true), cell("two", [0x02; 20], true)],
            vec![
                cell("one", target, false),
                cell("two", target, false),
                cell("target", [0x03; 20], false),
            ],
        );
        let ts =
            classify_dotcell_transitions(network, &owned.view()).expect("never stops the sync");
        let register = ts.iter().find(|t| t.id == target).unwrap();
        assert!(
            matches!(
                register.kind,
                DotCellTransitionKind::Register { relinked: None, .. }
            ),
            "{:?}",
            register.kind
        );
        let mut unattributed: Vec<[u8; 20]> = ts
            .iter()
            .filter(|t| t.kind == DotCellTransitionKind::UnattributedRingLink)
            .map(|t| t.id)
            .collect();
        unattributed.sort();
        let mut expected = vec![
            DotCellParser::derive_id("one"),
            DotCellParser::derive_id("two"),
        ];
        expected.sort();
        assert_eq!(unattributed, expected);

        let actions = protocol_actions_for(&ts);
        let mut relinked: Vec<String> = actions
            .iter()
            .filter(|a| a.action == DOTCELL_RING_RELINK_ACTION)
            .map(|a| {
                a.metadata.to_value().unwrap()["id"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect();
        relinked.sort();
        let mut expected_ids: Vec<String> = expected.iter().map(|id| hex0x(id)).collect();
        expected_ids.sort();
        assert_eq!(relinked, expected_ids);
        // The feed entry is the registration's Mint and the two unattributed
        // neighbours' Update (rewritten by lane "the `.bit` collection row says
        // what its items' cells did", round 2: it was the registration's Mint
        // alone; the feed reads every name the transaction touched).
        let entry = build_dotcell_tx_activity_entry(&actions, &[0xAA; 32], &[0xBB; 32], 1)
            .unwrap()
            .unwrap();
        assert_eq!(entry.actions, vec![AssetAction::Mint, AssetAction::Update]);
    }

    /// A neighbour relinked with no registration or recycle in the tx is a
    /// ring change ckbadger does not model: recorded exactly as a
    /// `ring_relink` naming it, with no participants; its collection row is
    /// the name's Update, as the feed reads it (rewritten by lane "the `.bit`
    /// collection row says what its items' cells did", round 2: there was no
    /// row).
    #[test]
    fn a_relink_without_registration_or_recycle_is_unattributed() {
        let network = crate::parser::registry::Network::Mainnet;
        let owner = [0x44u8; 20];
        let p = |next: [u8; 20], as_input: bool| {
            synthetic_cell(
                name_data("lone", owner, owner, 1_900_000_000, next, [0u8; 32]),
                as_input,
            )
        };
        let owned = synthetic_tx(vec![p([0x01; 20], true)], vec![p([0x02; 20], false)]);
        let ts = classify_dotcell_transitions(network, &owned.view()).unwrap();
        assert_eq!(ts[0].kind, DotCellTransitionKind::UnattributedRingLink);
        let actions = protocol_actions_for(&ts);
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].protocol, "dotcell");
        assert_eq!(actions[0].action, DOTCELL_RING_RELINK_ACTION);
        let metadata = actions[0].metadata.to_value().unwrap();
        assert_eq!(metadata["id"], hex0x(&DotCellParser::derive_id("lone")));
        assert_eq!(metadata["changes"], serde_json::json!(["next"]));
        assert!(metadata.get("relinked").is_none());
        assert!(named_participants_for(&ts).is_empty());
        assert_eq!(
            build_dotcell_tx_activity_entry(&actions, &[0xAA; 32], &[0xBB; 32], 1)
                .unwrap()
                .map(|entry| entry.actions),
            Some(vec![AssetAction::Update]),
            "the relinked name's change is an update"
        );
    }

    /// Every real transaction on both networks: each next-only neighbour
    /// rewrite is named by the registration (or recycle) that caused it. A new
    /// fixture whose relink is unattributed fails here, before the strict
    /// lifecycle API would refuse it in production.
    #[test]
    fn every_ring_link_in_real_transactions_is_attributed() {
        let all = [
            ("M1_RING_ROOT", &fixture::M1_RING_ROOT),
            ("M2_REGISTER_SUPPORT", &fixture::M2_REGISTER_SUPPORT),
            ("M3_TRANSFER_ABUSE", &fixture::M3_TRANSFER_ABUSE),
            ("M4_TRANSFER_APT", &fixture::M4_TRANSFER_APT),
            ("M5_LIST_SATOSHI", &fixture::M5_LIST_SATOSHI),
            ("T1_RING_ROOT", &fixture::T1_RING_ROOT),
            ("T2_REGISTER_JOAOM", &fixture::T2_REGISTER_JOAOM),
            ("T3_REGISTER_SUBNAME", &fixture::T3_REGISTER_SUBNAME),
            ("T4_EDIT_MANAGER", &fixture::T4_EDIT_MANAGER),
            ("T5_RENEW", &fixture::T5_RENEW),
            ("T6_LIST_CARTAOPROVA", &fixture::T6_LIST_CARTAOPROVA),
            ("T7_BUY_CARTAOPROVA", &fixture::T7_BUY_CARTAOPROVA),
            ("T8_CANCEL_CARTAOPROVA", &fixture::T8_CANCEL_CARTAOPROVA),
            ("T9_TOUCH_REF43EUEW", &fixture::T9_TOUCH_REF43EUEW),
        ];
        let mut ring_links = 0;
        for (name, f) in all {
            let ts = transitions(f);
            ring_links += ts
                .iter()
                .filter(|t| matches!(t.kind, DotCellTransitionKind::RingLink))
                .count();
            assert!(
                !ts.iter()
                    .any(|t| t.kind == DotCellTransitionKind::UnattributedRingLink),
                "{name}: unattributed ring links in {ts:?}"
            );
            assert!(
                unattributed_ring_links(&ts).is_empty(),
                "{name}: every remaining RingLink is named by a relinked"
            );
        }
        assert!(ring_links >= 2, "the fixtures exercise real relinks");
    }

    /// Re-pinned (lane "protocol drift", S; was `expiry_decrease_is_an_error`):
    /// an expiry that goes down is a rule of the Cells builds read, whose
    /// account type its Type ID replaces, so it is recorded as what changed.
    #[test]
    fn an_expiry_that_goes_down_is_recorded_as_what_changed() {
        let network = crate::parser::registry::Network::Mainnet;
        let owner = [0x44u8; 20];
        let owned = synthetic_tx(
            vec![synthetic_cell(
                name_data("back", owner, owner, 1_800_000_000, [0u8; 20], [0u8; 32]),
                true,
            )],
            vec![synthetic_cell(
                name_data("back", owner, owner, 1_700_000_000, [0u8; 20], [0u8; 32]),
                false,
            )],
        );
        let ts = classify_dotcell_transitions(network, &owned.view()).unwrap();
        assert_eq!(ts.len(), 1, "{ts:?}");
        assert_eq!(
            ts[0].kind,
            DotCellTransitionKind::ExpiryDecrease {
                from: 1_800_000_000,
                to: 1_700_000_000
            }
        );
        assert_eq!(ts[0].changes, vec!["expiry"]);
        let actions = protocol_actions_for(&ts);
        assert_eq!(actions[0].action, DOTCELL_EXPIRY_DECREASE_ACTION);
        assert!(
            named_participants_for(&ts).is_empty(),
            "nobody gains or loses it"
        );
        assert_eq!(
            dotcell_asset_action(DOTCELL_EXPIRY_DECREASE_ACTION).unwrap(),
            AssetAction::Update
        );
    }

    #[test]
    fn a_name_consumed_twice_in_one_tx_is_an_error() {
        let network = crate::parser::registry::Network::Mainnet;
        let owner = [0x44u8; 20];
        let data = name_data("dup", owner, owner, 1_700_000_000, [0u8; 20], [0u8; 32]);
        let owned = synthetic_tx(
            vec![
                synthetic_cell(data.clone(), true),
                synthetic_cell(data.clone(), true),
            ],
            vec![],
        );
        let err = classify_dotcell_transitions(network, &owned.view()).unwrap_err();
        assert!(err.to_string().contains("consumed twice"), "{err}");
    }

    #[test]
    fn multi_change_tx_emits_one_action_with_changes_list() {
        let network = crate::parser::registry::Network::Mainnet;
        let old_owner = [0x44u8; 20];
        let new_owner = [0x55u8; 20];
        let owned = synthetic_tx(
            vec![synthetic_cell(
                name_data(
                    "multi",
                    old_owner,
                    old_owner,
                    1_800_000_000,
                    [0u8; 20],
                    [0u8; 32],
                ),
                true,
            )],
            vec![synthetic_cell(
                name_data(
                    "multi",
                    new_owner,
                    new_owner,
                    1_800_000_000,
                    [0u8; 20],
                    [0x99u8; 32],
                ),
                false,
            )],
        );
        let ts = classify_dotcell_transitions(network, &owned.view()).unwrap();
        assert_eq!(ts.len(), 1);
        assert_eq!(
            ts[0].kind,
            DotCellTransitionKind::Transfer {
                from: ParticipantId::LockPrefix(old_owner),
                to: ParticipantId::LockPrefix(new_owner)
            },
            "ownership is the primary fact when several change at once"
        );
        assert_eq!(ts[0].changes, vec!["owner", "manager", "records"]);
        let actions = protocol_actions_for(&ts);
        assert_eq!(actions.len(), 1);
        assert_eq!(
            actions[0].metadata.to_value().unwrap()["changes"],
            serde_json::json!(["owner", "manager", "records"])
        );
    }

    /// A `.cell` id is 20 bytes, like a `.bit` account id and a short did:ckb
    /// id, so every identity delta the detector emits must say it is `.cell`.
    #[test]
    fn every_dotcell_item_delta_names_the_dotcell_standard() {
        let mut seen = 0;
        for f in [
            &fixture::M2_REGISTER_SUPPORT,
            &fixture::M3_TRANSFER_ABUSE,
            &fixture::M4_TRANSFER_APT,
            &fixture::M5_LIST_SATOSHI,
            &fixture::T3_REGISTER_SUBNAME,
            &fixture::T7_BUY_CARTAOPROVA,
            &fixture::T8_CANCEL_CARTAOPROVA,
        ] {
            for participant in built_participants(f) {
                for delta in &participant.item_deltas {
                    assert_eq!(
                        delta.kind,
                        ItemKind::Identity(IdentityStandard::DotCell),
                        "{}: {delta:?}",
                        f.tx_hash
                    );
                    seen += 1;
                }
            }
        }
        assert!(seen >= 7, "the fixtures must actually move names: {seen}");
    }

    // ── Sale Lock cells that are not sale instances ───────────────────────

    /// A cell under the Sale Lock CODE hash with whatever args its creator
    /// chose. CKB never runs a lock script when a cell is created, so anyone
    /// can put such a cell in any transaction.
    fn sale_lock_coded_cell(args: Vec<u8>) -> OwnedCell {
        let lock = crate::rpc::Script {
            code_hash: fixture::SALE_LOCK_CODE_HASH_MAINNET.to_string(),
            hash_type: "type".to_string(),
            args: format!("0x{}", hex::encode(&args)),
        };
        OwnedCell {
            capacity: 61_00000000,
            lock_script_hash: ScriptParser::compute_script_hash(&lock),
            lock_code_hash: parse_hex_to_bytes(fixture::SALE_LOCK_CODE_HASH_MAINNET),
            lock_args: args,
            type_code_hash: None,
            type_args: None,
            type_script_hash: None,
            data: Vec::new(),
            dotcell: None,
            item: std::cell::OnceCell::new(),
            network: crate::parser::registry::Network::Mainnet,
        }
    }

    /// PROTO-011: a Sale-Lock-coded output whose args are not 40 bytes is not
    /// a sale instance. It must neither halt the sync nor change what the
    /// transaction means.
    #[test]
    fn junk_sale_lock_output_is_not_an_instance_and_does_not_error() {
        let network = crate::parser::registry::Network::Mainnet;
        let clean = OwnedTx::from_fixture(&fixture::M2_REGISTER_SUPPORT);
        let expected =
            classify_dotcell_transitions(network, &clean.view()).expect("clean registration");

        let mut junk = OwnedTx::from_fixture(&fixture::M2_REGISTER_SUPPORT);
        junk.outputs.push(sale_lock_coded_cell(Vec::new()));
        junk.outputs.push(sale_lock_coded_cell(vec![0x5a; 39]));
        let view = junk.view();

        let transitions = classify_dotcell_transitions(network, &view)
            .expect("junk Sale Lock cells are not an error");
        assert_eq!(
            transitions, expected,
            "junk Sale Lock cells must not change the classification"
        );

        let detector = DotCellDetector::new(network);
        let accum = OwnerAccum::default();
        let actions = detector
            .detect(&view, &[], &accum, &[], &[], &[])
            .expect("detect must not error on junk Sale Lock cells");
        let shape = |actions: &[ProtocolAction]| {
            actions
                .iter()
                .map(|a| {
                    (
                        a.protocol.clone(),
                        a.action.clone(),
                        a.metadata.to_value().expect("metadata json"),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(shape(&actions), shape(&protocol_actions_for(&expected)));
        let named = detector
            .name_participants(&view)
            .expect("name_participants must not error on junk Sale Lock cells");
        assert_eq!(named, named_participants_for(&expected));
    }

    /// An owner prefix that points at a Sale-Lock-coded script whose args are
    /// not a sale's shape is an ordinary transfer to that prefix: nothing is
    /// for sale, because no sale instance exists.
    #[test]
    fn a_listing_whose_sale_lock_args_are_malformed_classifies_as_transfer() {
        let network = crate::parser::registry::Network::Mainnet;
        let owner = [0x44u8; 20];
        let offer = sale_lock_coded_cell(vec![0x5a; 39]);
        let junk_sale20: [u8; 20] = offer.lock_script_hash[..20].try_into().unwrap();
        let owned = synthetic_tx(
            vec![synthetic_cell(
                name_data("junk", owner, owner, 1_800_000_000, [0u8; 20], [0u8; 32]),
                true,
            )],
            vec![
                synthetic_cell(
                    name_data(
                        "junk",
                        junk_sale20,
                        owner,
                        1_800_000_000,
                        [0u8; 20],
                        [0u8; 32],
                    ),
                    false,
                ),
                offer,
            ],
        );
        let ts = classify_dotcell_transitions(network, &owned.view()).expect("not an error");
        assert_eq!(ts.len(), 1);
        assert_eq!(
            ts[0].kind,
            DotCellTransitionKind::Transfer {
                from: ParticipantId::LockPrefix(owner),
                to: ParticipantId::LockPrefix(junk_sale20)
            }
        );
    }

    // ── Rules for shapes the chain has not produced yet (plan R7) ─────────

    fn sale_args(seller: [u8; 32], price: u64) -> Vec<u8> {
        let mut args = seller.to_vec();
        args.extend_from_slice(&price.to_le_bytes());
        args
    }

    fn hash20_of(cell: &OwnedCell) -> [u8; 20] {
        cell.lock_script_hash[..20].try_into().unwrap()
    }

    /// Owner goes from sale A's instance to sale B's in one transaction:
    /// somebody bought the name and listed it again. The buy is not lost.
    #[test]
    fn buy_and_relist_in_one_tx_yields_buy_then_list() {
        let network = crate::parser::registry::Network::Mainnet;
        let seller_a = [0xa1u8; 32];
        let seller_b = [0xb1u8; 32];
        let offer_a = sale_lock_coded_cell(sale_args(seller_a, 10_000));
        let offer_b = sale_lock_coded_cell(sale_args(seller_b, 25_000));
        let (sale_a, sale_b) = (hash20_of(&offer_a), hash20_of(&offer_b));
        let buyer20: [u8; 20] = seller_b[..20].try_into().unwrap();
        let owned = synthetic_tx(
            vec![
                synthetic_cell(
                    name_data(
                        "resold",
                        sale_a,
                        sale_a,
                        1_800_000_000,
                        [0u8; 20],
                        [0u8; 32],
                    ),
                    true,
                ),
                offer_a,
            ],
            vec![
                synthetic_cell(
                    name_data(
                        "resold",
                        sale_b,
                        sale_b,
                        1_800_000_000,
                        [0u8; 20],
                        [0u8; 32],
                    ),
                    false,
                ),
                offer_b,
            ],
        );
        let ts = classify_dotcell_transitions(network, &owned.view()).unwrap();
        assert_eq!(
            ts.iter().map(|t| t.kind.clone()).collect::<Vec<_>>(),
            vec![
                DotCellTransitionKind::Buy {
                    sale: ParticipantId::LockPrefix(sale_a),
                    seller32: seller_a,
                    price: 10_000,
                    buyer: ParticipantId::LockPrefix(buyer20),
                },
                DotCellTransitionKind::List {
                    from_owner: ParticipantId::LockPrefix(buyer20),
                    sale: ParticipantId::LockPrefix(sale_b),
                    seller32: seller_b,
                    price: 25_000,
                },
            ]
        );
        assert_eq!(
            protocol_actions_for(&ts)
                .iter()
                .map(|a| a.action.as_str())
                .collect::<Vec<_>>(),
            vec!["buy", "list"]
        );

        let id = DotCellParser::derive_id("resold");
        let named = named_participants_for(&ts);
        let find = |p: [u8; 20]| {
            named
                .iter()
                .find(|n| n.id == ParticipantId::LockPrefix(p))
                .unwrap_or_else(|| panic!("0x{} is named", hex::encode(p)))
        };
        assert_eq!(find(sale_a).item_deltas, vec![identity_minus(&id)]);
        assert_eq!(find(sale_a).roles, OWNER_FROM);
        assert_eq!(find(sale_b).item_deltas, vec![identity_plus(&id)]);
        assert_ne!(find(sale_b).roles & OWNER_TO, 0);
        // The buyer received the name and handed it to the new sale in the
        // same transaction: both roles, and no net change in what they hold.
        let buyer_entries: Vec<_> = named
            .iter()
            .filter(|n| n.id == ParticipantId::LockPrefix(buyer20))
            .collect();
        assert!(
            buyer_entries.iter().all(|n| n.item_deltas.is_empty()),
            "{named:?}"
        );
        assert_eq!(
            buyer_entries.iter().fold(0, |roles, n| roles | n.roles) & (OWNER_TO | OWNER_FROM),
            OWNER_TO | OWNER_FROM
        );

        // Through the builder the buyer is one participant holding no cell.
        let built = build_tx_actions_for_block_with_io(
            network,
            &[owned.view()],
            &[Box::new(DotCellDetector::new(network)) as Box<dyn ProtocolDetector>],
        )
        .expect("build");
        let buyer: Vec<_> = built[0]
            .actions
            .participants
            .iter()
            .filter(|p| p.id == ParticipantId::LockPrefix(buyer20))
            .collect();
        assert_eq!(buyer.len(), 1, "one participant per party");
        assert!(buyer[0].item_deltas.is_empty());
        assert_eq!(buyer[0].ckb_delta, 0);
    }

    /// The same shape where the intermediate owner is the old seller is a
    /// re-pricing: cancel, then list.
    #[test]
    fn cancel_and_relist_in_one_tx_yields_cancel_then_list() {
        let network = crate::parser::registry::Network::Mainnet;
        let seller = [0xa1u8; 32];
        let offer_a = sale_lock_coded_cell(sale_args(seller, 10_000));
        let offer_b = sale_lock_coded_cell(sale_args(seller, 20_000));
        let (sale_a, sale_b) = (hash20_of(&offer_a), hash20_of(&offer_b));
        let seller20: [u8; 20] = seller[..20].try_into().unwrap();
        let owned = synthetic_tx(
            vec![
                synthetic_cell(
                    name_data(
                        "reprice",
                        sale_a,
                        sale_a,
                        1_800_000_000,
                        [0u8; 20],
                        [0u8; 32],
                    ),
                    true,
                ),
                offer_a,
            ],
            vec![
                synthetic_cell(
                    name_data(
                        "reprice",
                        sale_b,
                        sale_b,
                        1_800_000_000,
                        [0u8; 20],
                        [0u8; 32],
                    ),
                    false,
                ),
                offer_b,
            ],
        );
        let kinds: Vec<_> = classify_dotcell_transitions(network, &owned.view())
            .unwrap()
            .into_iter()
            .map(|t| t.kind)
            .collect();
        assert_eq!(
            kinds,
            vec![
                DotCellTransitionKind::CancelSale {
                    sale: ParticipantId::LockPrefix(sale_a),
                    seller32: seller,
                    price: 10_000,
                    to_owner: ParticipantId::LockPrefix(seller20),
                },
                DotCellTransitionKind::List {
                    from_owner: ParticipantId::LockPrefix(seller20),
                    sale: ParticipantId::LockPrefix(sale_b),
                    seller32: seller,
                    price: 20_000,
                },
            ]
        );
    }

    /// Past expiry plus the 30-day grace the contract enforces, a name is
    /// free for anyone: a new owner taking it is a takeover (a new holding,
    /// Mint semantics), not a transfer from the lapsed owner.
    #[test]
    fn expired_name_takeover_is_a_takeover_not_a_transfer() {
        let network = crate::parser::registry::Network::Mainnet;
        let lapsed = [0x44u8; 20];
        let taker = [0x55u8; 20];
        // The synthetic tx's block time is 1_700_000_000 s.
        let expired_at = 1_700_000_000 - DOTCELL_GRACE_SECONDS - 1;
        let tx_with_expiry = |expired_at: u64| {
            synthetic_tx(
                vec![synthetic_cell(
                    name_data("lapsed", lapsed, lapsed, expired_at, [0u8; 20], [0u8; 32]),
                    true,
                )],
                vec![synthetic_cell(
                    name_data("lapsed", taker, taker, 1_900_000_000, [0u8; 20], [0u8; 32]),
                    false,
                )],
            )
        };
        let ts = classify_dotcell_transitions(network, &tx_with_expiry(expired_at).view()).unwrap();
        assert_eq!(ts.len(), 1);
        assert_eq!(
            ts[0].kind,
            DotCellTransitionKind::Takeover {
                from: ParticipantId::LockPrefix(lapsed),
                to: ParticipantId::LockPrefix(taker)
            }
        );
        let actions = protocol_actions_for(&ts);
        assert_eq!(actions[0].action, "takeover");
        assert_eq!(
            dotcell_asset_action(&actions[0].action).unwrap(),
            AssetAction::Mint
        );
        let id = DotCellParser::derive_id("lapsed");
        let named = named_participants_for(&ts);
        let find = |p: [u8; 20]| {
            named
                .iter()
                .find(|n| n.id == ParticipantId::LockPrefix(p))
                .unwrap()
        };
        assert_eq!(find(lapsed).item_deltas, vec![identity_minus(&id)]);
        assert_eq!(find(lapsed).roles, OWNER_FROM);
        assert_eq!(find(taker).item_deltas, vec![identity_plus(&id)]);
        assert_ne!(find(taker).roles & OWNER_TO, 0);

        // Exactly at the end of the grace period it is still the owner's.
        let at_grace_end = 1_700_000_000 - DOTCELL_GRACE_SECONDS;
        let ts =
            classify_dotcell_transitions(network, &tx_with_expiry(at_grace_end).view()).unwrap();
        assert_eq!(
            ts[0].kind,
            DotCellTransitionKind::Transfer {
                from: ParticipantId::LockPrefix(lapsed),
                to: ParticipantId::LockPrefix(taker)
            }
        );
    }

    #[test]
    fn classification_runs_once_per_tx() {
        let network = crate::parser::registry::Network::Mainnet;
        let owned = OwnedTx::from_fixture(&fixture::M3_TRANSFER_ABUSE);
        let detector = DotCellDetector::new(network);
        let built = build_tx_actions_for_block_with_io(
            network,
            &[owned.view()],
            &[Box::new(detector) as Box<dyn ProtocolDetector>],
        )
        .expect("build");
        assert!(
            built[0].actions.participants.len() >= 2,
            "the builder asks the detector once per participating owner"
        );

        let detector = DotCellDetector::new(network);
        let view = owned.view();
        let accum = OwnerAccum::default();
        for _ in 0..3 {
            detector.detect(&view, &[], &accum, &[], &[], &[]).unwrap();
        }
        detector.name_participants(&view).unwrap();
        assert_eq!(
            detector.classifications(),
            1,
            "detect x3 + name_participants on one tx classify it once"
        );
        let other = OwnedTx::from_fixture(&fixture::M2_REGISTER_SUPPORT);
        detector.name_participants(&other.view()).unwrap();
        assert_eq!(detector.classifications(), 2, "a new tx is classified anew");
    }

    // ── Mapping and plumbing ──────────────────────────────────────────────

    #[test]
    fn dotcell_asset_action_mapping() {
        for (action, expected) in [
            ("register", Some(AssetAction::Mint)),
            ("register_subname", Some(AssetAction::Mint)),
            ("transfer", Some(AssetAction::Transfer)),
            ("buy", Some(AssetAction::Transfer)),
            ("renew", Some(AssetAction::Renew)),
            ("list", Some(AssetAction::Update)),
            ("cancel_sale", Some(AssetAction::Update)),
            ("edit_records", Some(AssetAction::Update)),
            ("edit_manager", Some(AssetAction::Update)),
            ("touch", Some(AssetAction::Update)),
            ("expiry_decrease", Some(AssetAction::Update)),
            ("recycle", Some(AssetAction::Recycle)),
        ] {
            assert_eq!(dotcell_asset_action(action).ok(), expected, "{action}");
        }
        // The action strings are a closed set this module produces itself, so
        // an unknown one is a bug (a transition kind that gained no mapping),
        // not a transaction to file with one feed entry missing.
        let err = dotcell_asset_action("not_a_dotcell_action").unwrap_err();
        assert!(err.to_string().contains("not_a_dotcell_action"), "{err}");
        // A ring relink is no name's own action, so it has no mapping: the
        // reading (`dotcell_name_changes`) takes it as the relinked name's
        // Update before it maps the own actions (since round 2 the name's
        // change in the collection row).
        assert!(dotcell_asset_action(DOTCELL_RING_RELINK_ACTION).is_err());
    }

    /// A `dotcell` protocol action naming the name `id` (and, for a
    /// registration or a recycle, the ring neighbour it `relinked`).
    fn dotcell_action(action: &str, id: &str, relinked: Option<&str>) -> ProtocolAction {
        let mut metadata = serde_json::json!({ "id": id });
        if let Some(relinked) = relinked {
            metadata["relinked"] = serde_json::json!(relinked);
        }
        ProtocolAction::new("dotcell", action, metadata)
    }

    /// The `.cell` collection row of a transaction's `dotcell` actions.
    fn dotcell_row(actions: &[ProtocolAction]) -> Option<Vec<AssetAction>> {
        build_dotcell_tx_activity_entry(actions, &[0xAA; 32], &[0xBB; 32], 1)
            .unwrap()
            .map(|entry| entry.actions)
    }

    /// Lane "the `.bit` collection row says what its items' cells did",
    /// round 2, R2: a `.cell` row holds what the transaction did to every
    /// name it touched, the relinked neighbour included, as the feed reads
    /// each (`collectionContext`: minted and updated). The real registration
    /// of `support`, which rewrote its ring predecessor `cellula`, is a Mint
    /// and an Update, in the enum's order (the row said Mint alone: 91 of 216
    /// mainnet `.cell` rows).
    #[test]
    fn a_registration_that_relinks_its_neighbour_is_its_mint_and_the_neighbours_update() {
        assert_eq!(
            dotcell_row(&actions_for(&fixture::M2_REGISTER_SUPPORT)),
            Some(vec![AssetAction::Mint, AssetAction::Update])
        );
        let a = "0x0000000000000000000000000000000000000a01";
        let b = "0x0000000000000000000000000000000000000b01";
        for by in ["register", "register_subname"] {
            assert_eq!(
                dotcell_row(&[dotcell_action(by, a, Some(b))]),
                Some(vec![AssetAction::Mint, AssetAction::Update]),
                "{by}"
            );
        }
        assert_eq!(
            dotcell_row(&[dotcell_action("recycle", a, Some(b))]),
            Some(vec![AssetAction::Recycle, AssetAction::Update]),
            "a recycle and the neighbour it relinked"
        );
    }

    /// Round 2, R2: a transaction that touches one name keeps that name's one
    /// action, its coarse action when it took several (a buy and a re-list
    /// is a transfer, as the feed reads it; the row said transfer and
    /// update).
    #[test]
    fn a_transaction_touching_one_name_has_that_names_one_action() {
        let a = "0x0000000000000000000000000000000000000a02";
        assert_eq!(
            dotcell_row(&[dotcell_action("transfer", a, None)]),
            Some(vec![AssetAction::Transfer])
        );
        assert_eq!(
            dotcell_row(&[
                dotcell_action("buy", a, None),
                dotcell_action("list", a, None)
            ]),
            Some(vec![AssetAction::Transfer])
        );
    }

    /// Counts the heap allocations of the CURRENT thread in the indexer's
    /// unit-test binary (tests run in parallel: a thread's own count keeps
    /// another test's allocations out of a measurement). The pattern of
    /// `ckbadger_common::token`'s compact-form test.
    struct CountingAllocator;

    thread_local! {
        static ALLOCATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    // SAFETY: every call is handed to the system allocator unchanged; the
    // count touches a thread-local `Cell` only and allocates nothing.
    unsafe impl std::alloc::GlobalAlloc for CountingAllocator {
        unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
            let _ = ALLOCATIONS.try_with(|count| count.set(count.get() + 1));
            std::alloc::System.alloc(layout)
        }

        unsafe fn dealloc(&self, pointer: *mut u8, layout: std::alloc::Layout) {
            std::alloc::System.dealloc(pointer, layout)
        }
    }

    #[global_allocator]
    static COUNTING: CountingAllocator = CountingAllocator;

    fn allocations_of_this_thread() -> usize {
        ALLOCATIONS.with(|count| count.get())
    }

    /// Lane "the `.bit` collection row says what its items' cells did", round
    /// 3, U1: both sync paths ask for the `.cell` row of EVERY transaction of
    /// the chain, cellbases included, and nearly none has a `dotcell` action.
    /// Such a transaction is answered (no name changed, no row) before
    /// anything is allocated, as it was before round 2: the reading formatted
    /// the transaction hash first (two heap strings for every transaction of
    /// a bulk sync); the hash is formatted on the error paths alone.
    #[test]
    fn a_transaction_without_a_dotcell_action_is_read_without_a_heap_allocation() {
        let tx_hash = [0xAA; 32];
        let others = [
            ProtocolAction::new("rgbpp", "leap_to_ckb", serde_json::json!({})),
            ProtocolAction::new("spore", "mint", serde_json::json!({ "id": "0x01" })),
        ];
        for (what, actions) in [("no action", &[][..]), ("other protocols", &others[..])] {
            let before = allocations_of_this_thread();
            let changes = dotcell_name_changes(&tx_hash, actions);
            let entry = build_dotcell_tx_activity_entry(actions, &tx_hash, &[0xBB; 32], 1);
            let allocated = allocations_of_this_thread() - before;
            assert!(changes.unwrap().is_empty(), "{what}: no name changed");
            assert!(entry.unwrap().is_none(), "{what}: no row");
            assert_eq!(allocated, 0, "{what}: heap allocations of the reading");
        }
    }

    /// The coarse action of several own actions follows the one documented
    /// precedence, whatever their order (moved here from the API with the
    /// precedence, lane "the `.bit` collection row says what its items' cells
    /// did", round 2; the API's test keeps the lifecycle half).
    #[test]
    fn coarse_asset_action_precedence() {
        use AssetAction::*;
        let order = [Mint, Recycle, Burn, Transfer, Renew, Update];
        for (i, winner) in order.iter().enumerate() {
            let mut actions = order[i..].to_vec();
            actions.reverse();
            assert_eq!(coarse_asset_action(&actions), Some(*winner), "{actions:?}");
        }
        assert_eq!(coarse_asset_action(&[]), None);
    }

    #[test]
    fn collection_activity_entry_from_protocol_actions() {
        let actions = actions_for(&fixture::M2_REGISTER_SUPPORT);
        let entry = build_dotcell_tx_activity_entry(&actions, &[0xAA; 32], &[0xBB; 32], 1_234)
            .expect("a known action maps")
            .expect("a register must reach the collection feed");
        // Rewritten by lane "the `.bit` collection row says what its items'
        // cells did", round 2: `support`'s registration rewrote its
        // predecessor `cellula`, an Update beside the Mint (it was the Mint
        // alone).
        assert_eq!(entry.actions, vec![AssetAction::Mint, AssetAction::Update]);
        assert_eq!(entry.tx_hash, vec![0xAA; 32]);
        assert_eq!(entry.block_hash, vec![0xBB; 32]);
        assert_eq!(entry.timestamp_ms, 1_234);

        assert!(
            build_dotcell_tx_activity_entry(
                &actions_for(&fixture::M1_RING_ROOT),
                &[0xAA; 32],
                &[0xBB; 32],
                1_234
            )
            .unwrap()
            .is_none(),
            "a ring root is not a collection event"
        );
        assert!(build_dotcell_tx_activity_entry(
            &[ckbadger_store::types::ProtocolAction::new(
                "rgbpp",
                "leap_to_ckb",
                serde_json::json!({})
            )],
            &[0xAA; 32],
            &[0xBB; 32],
            1_234
        )
        .unwrap()
        .is_none());

        // An unknown `dotcell:*` action stops the batch, naming the action and
        // the transaction (the regression of `dc3636ff`). The action names a
        // name, so the refusal reached is the unknown action's own: since
        // round 2 an action with no `metadata.id` stops first, at "names no
        // name", and this test, whose action had none, passed through that
        // refusal instead (lane "the `.bit` collection row says what its
        // items' cells did", round 3, U3).
        assert_eq!(
            dotcell_refusal(&[dotcell_action(
                "teleport",
                "0x0000000000000000000000000000000000000c01",
                None,
            )]),
            format!(
                "tx 0x{}: unknown dotcell action \"teleport\": no collection AssetAction maps to it",
                "aa".repeat(32)
            )
        );
    }

    /// The refusal `build_dotcell_tx_activity_entry` (both sync paths) gives
    /// for a transaction's `dotcell` actions, which must be refused.
    fn dotcell_refusal(actions: &[ProtocolAction]) -> String {
        build_dotcell_tx_activity_entry(actions, &[0xAA; 32], &[0xBB; 32], 1)
            .unwrap_err()
            .to_string()
    }

    /// Round 3, U3: a `dotcell` action naming no name (no `metadata.id`) is
    /// refused in its own words. The detector always writes the id (read A,
    /// question 5); a row built without it would lose the name.
    #[test]
    fn a_dotcell_action_naming_no_name_is_refused() {
        assert_eq!(
            dotcell_refusal(&[ProtocolAction::new(
                "dotcell",
                "transfer",
                serde_json::json!({ "to": "0x0000000000000000000000000000000000000c02" })
            )]),
            format!(
                ".cell action \"transfer\" in 0x{} names no name (no metadata.id)",
                "aa".repeat(32)
            )
        );
    }

    /// Round 4, V3: a `dotcell` action whose stored metadata is not JSON is
    /// refused in its own words, the parser's error with them (the detector
    /// writes the metadata with `ProtocolMetadata::from_value`, always JSON;
    /// a row built without it would read no name).
    #[test]
    fn a_dotcell_action_whose_metadata_is_not_json_is_refused() {
        let action: ProtocolAction = serde_json::from_value(serde_json::json!({
            "protocol": "dotcell",
            "action": "transfer",
            "metadata": "not json",
        }))
        .unwrap();
        let parse_error = serde_json::from_str::<serde_json::Value>("not json").unwrap_err();
        assert_eq!(
            dotcell_refusal(&[action]),
            format!(
                ".cell action \"transfer\" in 0x{}: metadata: {parse_error}",
                "aa".repeat(32)
            )
        );
    }

    /// Round 3, U3: own actions beside an unattributed `ring_relink` for one
    /// name are refused in their own words (the detector writes a
    /// `ring_relink` only for a name whose one change is its `next`).
    #[test]
    fn own_actions_beside_a_ring_relink_of_one_name_are_refused() {
        let a = "0x0000000000000000000000000000000000000c02";
        assert_eq!(
            dotcell_refusal(&[
                dotcell_action("edit_records", a, None),
                dotcell_action(DOTCELL_RING_RELINK_ACTION, a, None),
            ]),
            format!(
                ".cell transaction 0x{} records both own actions [\"edit_records\"] and an unattributed ring relink for {a}",
                "aa".repeat(32)
            )
        );
    }

    /// Round 3, U3: a `relinked` neighbour named by an action other than
    /// register, register_subname or recycle is refused in its own words
    /// (the detector writes `relinked` for those three alone).
    #[test]
    fn a_relink_named_by_an_action_that_cannot_relink_is_refused() {
        let a = "0x0000000000000000000000000000000000000c02";
        let b = "0x0000000000000000000000000000000000000c03";
        assert_eq!(
            dotcell_refusal(&[dotcell_action("transfer", a, Some(b))]),
            format!(
                ".cell action \"transfer\" in 0x{} relinks {b}; only register, register_subname and recycle relink a neighbour",
                "aa".repeat(32)
            )
        );
    }

    #[test]
    fn detector_batch_prefilter_skips_batches_without_account_type() {
        use std::collections::HashSet;
        // The testnet type on a testnet detector (re-sync round E, rule 1: a
        // mainnet detector reads the mainnet pairs only, below).
        let detector = DotCellDetector::new(crate::parser::registry::Network::Testnet);
        let empty: HashSet<[u8; 32]> = HashSet::new();
        assert!(!detector.might_apply_batch(&empty, &empty));

        let mut types: HashSet<[u8; 32]> = HashSet::new();
        types.insert(
            parse_hex_to_bytes(fixture::ACCOUNT_TYPE_CODE_HASH_TESTNET)
                .try_into()
                .unwrap(),
        );
        assert!(detector.might_apply_batch(&empty, &types));
        assert!(
            !DotCellDetector::new(crate::parser::registry::Network::Mainnet)
                .might_apply_batch(&empty, &types)
        );

        // The locks are not enough on their own: the name cell's TYPE script is
        // what makes a transaction a `.cell` transaction.
        let mut locks: HashSet<[u8; 32]> = HashSet::new();
        locks.insert(
            parse_hex_to_bytes(fixture::ACCOUNT_LOCK_CODE_HASH_MAINNET)
                .try_into()
                .unwrap(),
        );
        assert!(!detector.might_apply_batch(&locks, &empty));
    }

    // ── Data layouts 3 and 4 (lane "protocol drift", V) ────────────────────
    //
    // Real testnet transactions (`dotcell_fixtures` T10 … T33, every byte the
    // node's): the classifier reads a name's owner and manager at the width
    // its layout stores them, decides the kind by the fields, and records the
    // first byte's changes in the list without letting them decide.

    fn whole(hex: &str) -> [u8; 32] {
        parse_hex_to_bytes(hex).try_into().expect("32 bytes")
    }

    const LOCK_58E6: &str = "0x58e6c6f873af57732daae458be3c56c2c847b14123b09908c29da905e754fc42";
    const LOCK_9D60: &str = "0x9d602bfc26415da790c79526703cbbc1e9267cbe4be38f8f98b769ad0a90e1a1";

    fn prefix_of(hex: &str) -> ParticipantId {
        ParticipantId::LockPrefix(whole(hex)[..20].try_into().unwrap())
    }

    fn the_transition<'a>(ts: &'a [DotCellTransition], label: &str) -> &'a DotCellTransition {
        ts.iter()
            .find(|t| t.label == label)
            .unwrap_or_else(|| panic!("no transition of {label}: {ts:?}"))
    }

    /// The incident (T10, testnet block 23,206,788): `up1127consent`
    /// rewritten from layout 3 into layout 4 by its owner. Its owner's first
    /// 20 bytes are layout 3's owner, so the owner did not change: an
    /// `edit_records` whose changes are the records and the layout, nobody
    /// gains or loses the name (it was a transfer to oneself had the widths
    /// been compared as bytes).
    #[test]
    fn the_incident_is_an_edit_of_records_with_a_layout_change() {
        let f = &fixture::T10_EDIT_INTO_LAYOUT_4;
        let ts = transitions(f);
        assert_eq!(ts.len(), 1, "{ts:?}");
        assert_eq!(ts[0].kind, DotCellTransitionKind::EditRecords);
        assert_eq!(ts[0].changes, vec!["records", DOTCELL_CHANGE_LAYOUT]);
        assert_eq!(ts[0].manager_changed_to, None);
        assert!(named_participants_for(&ts).is_empty());
        let actions = actions_for(f);
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].action, "edit_records");
        assert_eq!(
            actions[0].metadata.to_value().unwrap()["changes"],
            serde_json::json!(["records", "layout"])
        );
        assert!(
            built_participants(f)
                .iter()
                .all(|p| p.item_deltas.is_empty()),
            "nobody gains or loses the name"
        );
    }

    /// T11 (block 23,206,802), the incident's next transaction: layout 4 on
    /// both sides, another `edit_records`, no first-byte change.
    #[test]
    fn the_incidents_next_transaction_is_another_edit_of_records() {
        let ts = transitions(&fixture::T11_EDIT_AFTER_LAYOUT_4);
        assert_eq!(ts.len(), 1, "{ts:?}");
        assert_eq!(ts[0].kind, DotCellTransitionKind::EditRecords);
        assert_eq!(ts[0].changes, vec!["records"]);
    }

    /// A relinked ring predecessor whose first byte goes from 0x84 to 0x04
    /// (T15, `0x72333c5f…c7a8`: `zzproxychk1342` relinked by the registration
    /// of `ref3okmxw`) is still that registration's ring link: its only field
    /// change is `next`; the high bit's change is recorded beside it and
    /// decides nothing. The registration names it, so no ring relink is
    /// unattributed.
    #[test]
    fn a_relinked_predecessor_losing_the_high_bit_is_still_the_registrations_ring_link() {
        let f = &fixture::T15_REGISTER_RELINK_84_TO_04;
        let ts = transitions(f);
        let predecessor = the_transition(&ts, "zzproxychk1342");
        assert_eq!(predecessor.kind, DotCellTransitionKind::RingLink);
        assert_eq!(predecessor.changes, vec!["next", DOTCELL_CHANGE_HIGH_BIT]);
        let registered = the_transition(&ts, "ref3okmxw");
        match &registered.kind {
            DotCellTransitionKind::Register {
                owner,
                manager,
                parent_id,
                relinked,
                ..
            } => {
                assert_eq!(*owner, ParticipantId::Lock(whole(LOCK_58E6)));
                assert_eq!(*manager, ParticipantId::Lock(whole(LOCK_58E6)));
                assert_eq!(*parent_id, None);
                assert_eq!(*relinked, Some(predecessor.id));
            }
            other => panic!("{other:?}"),
        }
        let actions = actions_for(f);
        assert_eq!(
            actions
                .iter()
                .map(|a| a.action.as_str())
                .collect::<Vec<_>>(),
            vec!["register"]
        );
        assert_eq!(
            actions[0].metadata.to_value().unwrap()["to"],
            serde_json::json!(LOCK_58E6),
            "a layout 4 owner is named by its whole lock hash"
        );
    }

    /// Renewals keep their kind whatever the first byte does (T18: 0x84 →
    /// 0x04; T19: 0x83 → 0x03; T17: 0x04 → 0x04; T16: 0x03 → 0x03).
    #[test]
    fn a_renew_is_a_renew_whatever_its_first_byte_does() {
        for (f, changes) in [
            (&fixture::T16_RENEW_03_TO_03, vec!["expiry"]),
            (&fixture::T17_RENEW_04_TO_04, vec!["expiry"]),
            (
                &fixture::T18_RENEW_84_TO_04,
                vec!["expiry", DOTCELL_CHANGE_HIGH_BIT],
            ),
            (
                &fixture::T19_RENEW_83_TO_03,
                vec!["expiry", DOTCELL_CHANGE_HIGH_BIT],
            ),
        ] {
            let ts = transitions(f);
            assert_eq!(ts.len(), 1, "{}: {ts:?}", f.label);
            assert!(
                matches!(ts[0].kind, DotCellTransitionKind::Renew { .. }),
                "{}: {:?}",
                f.label,
                ts[0].kind
            );
            assert_eq!(ts[0].changes, changes, "{}", f.label);
            assert!(named_participants_for(&ts).is_empty(), "{}", f.label);
        }
    }

    /// Edits keep their kind whatever the first byte does: by the owner (T20:
    /// 0x03 → 0x84, the owner's prefix becoming its whole lock hash; T21:
    /// 0x04 → 0x84) and by the manager alone (T22: 0x03 → 0x83; T23: 0x04 →
    /// 0x04).
    #[test]
    fn an_edit_of_records_is_an_edit_whatever_its_first_byte_does() {
        for (f, changes) in [
            (
                &fixture::T20_EDIT_RECORDS_03_TO_84,
                vec!["records", DOTCELL_CHANGE_LAYOUT, DOTCELL_CHANGE_HIGH_BIT],
            ),
            (
                &fixture::T21_EDIT_RECORDS_04_TO_84,
                vec!["records", DOTCELL_CHANGE_HIGH_BIT],
            ),
            (
                &fixture::T22_EDIT_RECORDS_BY_MANAGER_03_TO_83,
                vec!["records", DOTCELL_CHANGE_HIGH_BIT],
            ),
            (&fixture::T23_EDIT_RECORDS_BY_MANAGER_04, vec!["records"]),
        ] {
            let ts = transitions(f);
            assert_eq!(ts.len(), 1, "{}: {ts:?}", f.label);
            assert_eq!(
                ts[0].kind,
                DotCellTransitionKind::EditRecords,
                "{}",
                f.label
            );
            assert_eq!(ts[0].changes, changes, "{}", f.label);
            assert!(named_participants_for(&ts).is_empty(), "{}", f.label);
        }
    }

    /// A manager change under layout 4 (T24: 0x04 → 0x04; T25: 0x04 →
    /// 0x84) names the new manager by its whole lock hash.
    #[test]
    fn a_layout_4_manager_change_names_the_manager_by_its_whole_lock_hash() {
        let f = &fixture::T25_EDIT_MANAGER_04_TO_84;
        let ts = transitions(f);
        assert_eq!(ts.len(), 1, "{ts:?}");
        assert_eq!(
            ts[0].kind,
            DotCellTransitionKind::EditManager {
                from: ParticipantId::Lock(whole(LOCK_58E6)),
                to: ParticipantId::Lock(whole(LOCK_9D60)),
            }
        );
        assert_eq!(ts[0].changes, vec!["manager", DOTCELL_CHANGE_HIGH_BIT]);
        let named = named_participants_for(&ts);
        assert_eq!(named.len(), 1, "{named:?}");
        assert_eq!(named[0].id, ParticipantId::Lock(whole(LOCK_9D60)));
        assert_eq!(named[0].roles, MANAGER_TO);
        assert!(named[0].item_deltas.is_empty());
        let ts = transitions(&fixture::T24_EDIT_MANAGER_04_TO_04);
        assert!(matches!(
            ts[0].kind,
            DotCellTransitionKind::EditManager { .. }
        ));
        assert_eq!(ts[0].changes, vec!["manager"]);
    }

    /// Transfers: a layout 3 name sent to a layout 4 owner is a transfer from
    /// the prefix to the whole lock hash (T27 and T28 list it: the new owner
    /// is a Sale Lock instance); a layout 4 transfer moves the name between
    /// whole lock hashes (T29: a plain transfer to a lock that holds no cell
    /// before it; T30 lists it again).
    #[test]
    fn transfers_name_each_owner_at_the_width_its_side_stores() {
        let ts = transitions(&fixture::T29_TRANSFER_04_TO_04);
        let recipient = whole("0xae8808dce50b40efd0386440adbd8707dc32504d3db1e1726ebb6e3e743b6c38");
        assert_eq!(
            ts[0].kind,
            DotCellTransitionKind::Transfer {
                from: ParticipantId::Lock(whole(LOCK_58E6)),
                to: ParticipantId::Lock(recipient),
            }
        );
        assert_eq!(ts[0].changes, vec!["owner", "manager"]);
        let named = named_participants_for(&ts);
        assert!(named.contains(&NamedParticipant {
            id: ParticipantId::Lock(whole(LOCK_58E6)),
            item_deltas: vec![identity_minus(&ts[0].id)],
            roles: OWNER_FROM,
        }));
        assert!(named.contains(&NamedParticipant {
            id: ParticipantId::Lock(recipient),
            item_deltas: vec![identity_plus(&ts[0].id)],
            roles: OWNER_TO,
        }));
    }

    /// The Sale Lock under layout 4 (`V4-FACTS.md` section 5): a listed name's
    /// owner is the Sale Lock cell's whole script hash, its args still the
    /// seller's whole lock hash and the price. A listing out of layout 3 (T27,
    /// `0x55b3cd52…6537`) lists from the prefix; a cancel (T32,
    /// `0x83a3802e…7cd3`) returns the name to the seller's whole lock hash; a
    /// buy (T33, `0x7ffe4ff2…3010`) gives it to the buyer's. All three real.
    #[test]
    fn the_sale_lock_lists_cancels_and_sells_layout_4_names_by_whole_hashes() {
        let sale_cb73 = whole("0xcb736f437a28b77ecb038cc147c2171ed83fc3719203b71e81a93a49ec4ee60d");
        let ts = transitions(&fixture::T27_TRANSFER_03_TO_04);
        assert_eq!(
            ts[0].kind,
            DotCellTransitionKind::List {
                from_owner: prefix_of(LOCK_9D60),
                sale: ParticipantId::Lock(sale_cb73),
                seller32: whole(LOCK_9D60),
                price: 10_000_000_000,
            }
        );
        assert_eq!(
            ts[0].changes,
            vec!["owner", "manager", DOTCELL_CHANGE_LAYOUT]
        );
        let actions = actions_for(&fixture::T27_TRANSFER_03_TO_04);
        assert_eq!(actions[0].action, "list");

        let sale_4e81 = whole("0x4e813aeb336972e900d0891e08a7bde68cbd7b6007f90156a9d3e12888286ffd");
        let ts = transitions(&fixture::T31_LIST_04);
        assert!(matches!(
            ts[0].kind,
            DotCellTransitionKind::List { sale, .. } if sale == ParticipantId::Lock(sale_4e81)
        ));
        let ts = transitions(&fixture::T32_CANCEL_SALE_04);
        assert_eq!(
            ts[0].kind,
            DotCellTransitionKind::CancelSale {
                sale: ParticipantId::Lock(sale_4e81),
                seller32: whole(LOCK_58E6),
                price: 70_000_000_000,
                to_owner: ParticipantId::Lock(whole(LOCK_58E6)),
            }
        );
        let ts = transitions(&fixture::T33_BUY_04);
        assert_eq!(
            ts[0].kind,
            DotCellTransitionKind::Buy {
                sale: ParticipantId::Lock(sale_cb73),
                seller32: whole(LOCK_9D60),
                price: 10_000_000_000,
                buyer: ParticipantId::Lock(whole(LOCK_58E6)),
            }
        );
        assert_eq!(actions_for(&fixture::T33_BUY_04)[0].action, "buy");
    }

    /// A layout 4 name's cell under its own `name_data`: first byte, records
    /// hash, next, expiry, whole owner and manager, label.
    fn name_data_v4(
        first_byte: u8,
        label: &str,
        owner: [u8; 32],
        manager: [u8; 32],
        expiry: u64,
        next: [u8; 20],
        records_hash: [u8; 32],
    ) -> Vec<u8> {
        let mut data = vec![first_byte];
        data.extend_from_slice(&records_hash);
        data.extend_from_slice(&next);
        data.extend_from_slice(&expiry.to_le_bytes()[..5]);
        data.extend_from_slice(&owner);
        data.extend_from_slice(&manager);
        data.extend_from_slice(label.as_bytes());
        data
    }

    /// A rewrite whose only change is the first byte (not observed) is not a
    /// touch and no contract action: its own `first_byte_change`, an Update,
    /// nobody gains or loses the name. Both halves of the byte: the high bit
    /// alone (0x04 → 0x84), and the layout alone (0x03 → 0x04 with the owner
    /// and manager the same parties: layout 3's prefixes begin layout 4's
    /// whole hashes).
    #[test]
    fn a_rewrite_of_the_first_byte_alone_is_its_own_kind() {
        let network = crate::parser::registry::Network::Mainnet;
        let owner = whole(LOCK_58E6);
        let manager = whole(LOCK_9D60);
        let owner20: [u8; 20] = owner[..20].try_into().unwrap();
        let manager20: [u8; 20] = manager[..20].try_into().unwrap();
        let next = [0x33u8; 20];
        let records = [0x44u8; 32];
        let v4 = |first_byte| {
            name_data_v4(
                first_byte,
                "alone",
                owner,
                manager,
                4_000_000_000,
                next,
                records,
            )
        };
        let v3 = name_data("alone", owner20, manager20, 4_000_000_000, next, records);
        for (before, after, changes) in [
            (v4(0x04), v4(0x84), vec![DOTCELL_CHANGE_HIGH_BIT]),
            (v3.clone(), v4(0x04), vec![DOTCELL_CHANGE_LAYOUT]),
            (
                v3,
                v4(0x84),
                vec![DOTCELL_CHANGE_LAYOUT, DOTCELL_CHANGE_HIGH_BIT],
            ),
        ] {
            let owned = synthetic_tx(
                vec![synthetic_cell(before, true)],
                vec![synthetic_cell(after, false)],
            );
            let ts = classify_dotcell_transitions(network, &owned.view()).unwrap();
            assert_eq!(ts.len(), 1, "{ts:?}");
            assert_eq!(ts[0].kind, DotCellTransitionKind::FirstByteChange);
            assert_eq!(ts[0].changes, changes);
            assert!(named_participants_for(&ts).is_empty());
            let actions = protocol_actions_for(&ts);
            assert_eq!(actions.len(), 1);
            assert_eq!(actions[0].action, DOTCELL_FIRST_BYTE_CHANGE_ACTION);
            assert_eq!(
                dotcell_asset_action(&actions[0].action).unwrap(),
                AssetAction::Update
            );
        }
        // Byte-identical is still a touch.
        let owned = synthetic_tx(
            vec![synthetic_cell(v4(0x84), true)],
            vec![synthetic_cell(v4(0x84), false)],
        );
        let ts = classify_dotcell_transitions(network, &owned.view()).unwrap();
        assert_eq!(ts[0].kind, DotCellTransitionKind::Touch);
        assert!(ts[0].changes.is_empty());
    }

    /// A holder named by a layout 3 name's prefix and by a layout 4 name's
    /// whole lock hash in one transaction is ONE party, named by the whole
    /// hash (the builder merges them), so the API's "two parties share the
    /// short id" cannot fire on it: here 0x58e6… gives `gone3` (layout 3) to
    /// 0x11… and receives `came4` (layout 4) from 0x22…, holding no cell.
    #[test]
    fn a_prefix_party_and_its_whole_hash_party_are_one_party() {
        let network = crate::parser::registry::Network::Mainnet;
        let holder = whole(LOCK_58E6);
        let holder20: [u8; 20] = holder[..20].try_into().unwrap();
        let next = [0u8; 20];
        let records = [0x55u8; 32];
        let gone_before = name_data("gone3", holder20, holder20, 4_000_000_000, next, records);
        let gone_after = name_data(
            "gone3",
            [0x11; 20],
            [0x11; 20],
            4_000_000_000,
            next,
            records,
        );
        let came_before = name_data_v4(
            0x04,
            "came4",
            [0x22; 32],
            [0x22; 32],
            4_000_000_000,
            next,
            records,
        );
        let came_after = name_data_v4(0x04, "came4", holder, holder, 4_000_000_000, next, records);
        let owned = synthetic_tx(
            vec![
                synthetic_cell(gone_before, true),
                synthetic_cell(came_before, true),
            ],
            vec![
                synthetic_cell(gone_after, false),
                synthetic_cell(came_after, false),
            ],
        );
        let built = build_tx_actions_for_block_with_io(
            network,
            &[owned.view()],
            &[Box::new(DotCellDetector::new(network)) as Box<dyn ProtocolDetector>],
        )
        .expect("build")
        .remove(0)
        .actions
        .participants;
        assert!(
            !built
                .iter()
                .any(|p| p.id == ParticipantId::LockPrefix(holder20)),
            "no prefix party beside its whole hash: {built:?}"
        );
        let party = built
            .iter()
            .find(|p| p.id == ParticipantId::Lock(holder))
            .expect("the holder, by its whole lock hash");
        let gone = DotCellParser::derive_id("gone3");
        let came = DotCellParser::derive_id("came4");
        assert_eq!(party.item_deltas.len(), 2, "{party:?}");
        assert!(party.item_deltas.contains(&identity_minus(&gone)));
        assert!(party.item_deltas.contains(&identity_plus(&came)));
        assert_eq!(party.roles, OWNER_FROM | OWNER_TO | MANAGER_TO);
        let mut short_ids: Vec<[u8; 20]> = built.iter().map(|p| p.id.prefix20()).collect();
        short_ids.sort();
        short_ids.dedup();
        assert_eq!(short_ids.len(), built.len(), "one party a short id");
    }
}
