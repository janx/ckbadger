//! `collectionContext`: what one transaction did to the items of ONE
//! collection (OB-C13).
//!
//! A collection feed row is a whole transaction, and a transaction can touch
//! several collections at once (block 18,883,769 moved twelve Nervape spores,
//! burned a thirteenth and minted another cluster's spore). The row's label
//! must come from this collection's items only, so the API computes it here,
//! once per row, and the frontend displays it.
//!
//! Each item's change is the item feed's own meaning
//! ([`assets::nft_item_tx_meaning`]) — never a second classification. Which
//! items of the collection the transaction touched comes from two facts the
//! indexer persisted: the participants' item deltas (Layer 2: arrivals and
//! departures) and the item outpoint index of the transaction's outputs (the
//! item cells it created, which also finds a cell rewritten for its holder,
//! the one change Layer 2 does not record).

use std::collections::{BTreeMap, HashMap};

use ckbadger_store::{
    types::{derive_dotcell_id, identity_sentinel_standard, ItemKind},
    CkbadgerStore, IdentityStandard, ItemById, TxActions,
};
use serde::Serialize;

use super::assets::{self, NftLifecycleStandard, ObjectCollectionSource};
use crate::response::{ApiError, ApiRouteError};

/// Bytes an m-NFT token id adds to its class id (`type_args` = class id (24
/// bytes) + token index (4 bytes)).
const MNFT_TOKEN_INDEX_LEN: usize = 4;

/// Which items belong to a collection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum CollectionMembers {
    /// Spores whose `collection_id` is this cluster (the Sole Spores sentinel
    /// for clusterless spores).
    SporeCluster(Vec<u8>),
    /// m-NFT tokens whose id is this class id plus a token index.
    MnftClass(Vec<u8>),
    /// Identities of one standard.
    Identity(IdentityStandard),
}

impl CollectionMembers {
    pub(super) fn of(source: ObjectCollectionSource, id: &[u8]) -> Result<Self, ApiRouteError> {
        Ok(match source {
            ObjectCollectionSource::SporeCluster => Self::SporeCluster(id.to_vec()),
            ObjectCollectionSource::Mnft => Self::MnftClass(id.to_vec()),
            ObjectCollectionSource::Identity => {
                Self::Identity(identity_sentinel_standard(id).ok_or_else(|| {
                    ApiError::internal(format!(
                        "identity collection 0x{} is not an identity sentinel",
                        hex::encode(id)
                    ))
                })?)
            }
        })
    }

    fn lifecycle_standard(&self) -> NftLifecycleStandard {
        match self {
            Self::SporeCluster(_) => NftLifecycleStandard::Spore,
            Self::MnftClass(_) => NftLifecycleStandard::MnftToken,
            Self::Identity(IdentityStandard::DotBit) => NftLifecycleStandard::DotBit,
            Self::Identity(IdentityStandard::BitCell) => NftLifecycleStandard::BitCell,
            Self::Identity(IdentityStandard::DidCkb) => NftLifecycleStandard::DidCkb,
            Self::Identity(IdentityStandard::DotCell) => NftLifecycleStandard::DotCell,
        }
    }

    /// Whether an item delta of `kind` can be an item of this collection.
    fn delta_kind_matches(&self, kind: ItemKind) -> bool {
        match self {
            Self::SporeCluster(_) | Self::MnftClass(_) => kind == ItemKind::Object,
            Self::Identity(standard) => kind == ItemKind::Identity(*standard),
        }
    }

    /// The item id held by each output of `tx_hash` that carries one of this
    /// collection's item standard, by output index.
    ///
    /// Spore, did:ckb, `.bit Cell` and `.cell` share one out-point kind, so an
    /// output's id there says nothing of its standard: the output is this
    /// standard's when the standard's own reverse index by id holds it
    /// (re-sync round D, round 2, R5; a `.bit Cell` and a did:ckb item of one
    /// id created in one transaction are two items of two collections).
    /// Whether the id is an item of the collection is [`Self::members`]'s.
    fn created_items(
        &self,
        store: &CkbadgerStore,
        tx_hash: &[u8],
        outputs_count: i16,
    ) -> anyhow::Result<Vec<(i16, Vec<u8>)>> {
        let outpoints: Vec<(&[u8], i16)> = (0..outputs_count).map(|i| (tx_hash, i)).collect();
        let item = match self {
            Self::MnftClass(_) => {
                return Ok(Self::by_output(
                    store.get_mnft_token_ids_by_outpoints_batch(&outpoints)?,
                ))
            }
            Self::SporeCluster(_) => ItemById::Spore,
            Self::Identity(standard) => match ItemById::of_identity(*standard) {
                Some(item) => item,
                // `.bit`'s by-id rows are its own codec's.
                None => {
                    return Ok(Self::by_output(
                        store.get_dotbit_account_ids_by_outpoints_batch(&outpoints)?,
                    ))
                }
            },
        };
        let mut created = Vec::new();
        for (output, id) in Self::by_output(store.get_spore_ids_by_outpoints_batch(&outpoints)?) {
            if store.has_item_outpoint(item, &id, tx_hash, output)? {
                created.push((output, id));
            }
        }
        Ok(created)
    }

    fn by_output(found: Vec<(Vec<u8>, i16, Vec<u8>)>) -> Vec<(i16, Vec<u8>)> {
        found
            .into_iter()
            .map(|(_, output, id)| (output, id))
            .collect()
    }

    /// The subset of `candidates` that are items of this collection;
    /// `named_by_delta` are the candidates an item delta names.
    fn members(
        &self,
        store: &CkbadgerStore,
        candidates: Vec<Vec<u8>>,
        named_by_delta: &std::collections::HashSet<Vec<u8>>,
    ) -> anyhow::Result<Vec<Vec<u8>>> {
        match self {
            Self::SporeCluster(cluster) => Ok(store
                .get_spores_batch(&candidates)?
                .into_iter()
                .filter(|(_, entry)| {
                    entry
                        .as_ref()
                        .is_some_and(|entry| entry.collection_id.as_deref() == Some(cluster))
                })
                .map(|(id, _)| id)
                .collect()),
            Self::MnftClass(class) => Ok(candidates
                .into_iter()
                .filter(|id| {
                    id.len() == class.len() + MNFT_TOKEN_INDEX_LEN && id.starts_with(class)
                })
                .collect()),
            // An identity collection's items are the ids its standard has an
            // `identity_data` row of, what its item list is read from (re-sync
            // round E, round 2, F1). The by-id row says which standard an
            // OUTPUT is under (`created_items`); the row says whether the id
            // is an item: the `.cell` ring root has out-point rows under the
            // `.cell` kind and no identity row, so a registration or recycle
            // that re-creates it touches the name alone.
            // One multi-get a row (re-sync round E, round 4, J3). The skip is
            // what the chain makes, by name (round 6, L5): of the outputs the
            // writers give a by-id out-point row, the `.cell` ring root alone
            // has, by design, no identity row (`insert_dotcell_name`, live and
            // bulk: its id is `derive_dotcell_id("")`, every namespace's);
            // `.bit`, `.bit Cell` and did:ckb write the item's row with every
            // out-point row, and a cell the index could not read has the
            // unindexed-protocol marker, no by-id row (re-sync round C). Any
            // other id with no row, named by an item delta or by an out-point
            // row alone (a renewal, an edit, a relink), is the store
            // contradicting itself. The skip is the ring root's CREATED
            // OUTPUT: an item delta naming the root's id is written by no
            // writer, so it stays the error (round 7, P5). The reason (round
            // 8, T5): `.cell` item deltas are the detector's named
            // participants', and a transition with the ring root on either
            // side is `RingRoot` (`dotcell_detector.rs`, the transition's
            // match), which names no party (the deltas' match), on both sync
            // paths (one builder).
            Self::Identity(standard) => {
                let ring_root = derive_dotcell_id("");
                let rows = store.get_identities(*standard, &candidates)?;
                let mut items = Vec::with_capacity(candidates.len());
                for (id, row) in candidates.into_iter().zip(rows) {
                    match row {
                        Some(_) => items.push(id),
                        None if *standard == IdentityStandard::DotCell
                            && id.as_slice() == ring_root.as_slice()
                            && !named_by_delta.contains(&id) => {}
                        None => anyhow::bail!(
                            "{} item 0x{} of the transaction has no identity row (only the \
                             `.cell` ring root's created output has none)",
                            standard.as_str(),
                            hex::encode(&id)
                        ),
                    }
                }
                Ok(items)
            }
        }
    }
}

/// One item of the collection and what the transaction did to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct CollectionItemChange {
    pub(super) id: String,
    /// The item's id as bytes, what `id` writes in hex: what the feed's row is about, its entity
    /// (polish lane S; READ-S S9: the feed decoded the hex it had just written). Not sent.
    #[serde(skip)]
    pub(super) id_bytes: Vec<u8>,
    pub(super) change: &'static str,
}

/// What one transaction did to the items of one collection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct CollectionContext {
    /// The single non-zero kind (`mint`, `burn`, `transfer`, `remake`,
    /// `update`, `unread`), or `mixed` when more than one kind is non-zero.
    pub(super) action: &'static str,
    pub(super) minted: u32,
    pub(super) burned: u32,
    pub(super) transferred: u32,
    /// Items of a classified standard (Spore, m-NFT: no recorded action) whose
    /// cell the transaction consumed and created again under the same lock: a
    /// created cell no holder gained (the indexer writes no item delta for an
    /// id on both sides of one lock). Their classified action is a transfer;
    /// nobody received them. Always 0 for an identity collection, whose
    /// transfer is the indexer's recorded action.
    #[serde(rename = "remadeSameLock")]
    pub(super) remade_same_lock: u32,
    pub(super) updated: u32,
    /// Items the transaction made a cell of that the read refuses: at their
    /// last readable state since (lane "protocol drift", U).
    pub(super) unread: u32,
    /// Only items of this collection, by item id.
    pub(super) items: Vec<CollectionItemChange>,
}

/// An item's change from the collection's side: the item feed's action,
/// in the collection vocabulary, the one mapping the collection's daily
/// counts count by too (`AssetAction::collection_change`), but for a Spore's
/// or an m-NFT's classified transfer that no holder gained and no holder lost,
/// which the context calls `remadeSameLock` and the daily counts a transfer
/// (lane M, READ-M5 M5-4).
fn change_of(action: assets::ItemTxAction) -> &'static str {
    match action {
        assets::ItemTxAction::Asset(action) => action.collection_change().as_str(),
        assets::ItemTxAction::Unread => UNREAD,
    }
}

/// An item's change, and the count's name, for an item the transaction
/// made a cell of that the read refuses (lane "protocol drift", U): it is
/// at its last readable state since; not a burn, not an update.
const UNREAD: &str = "unread";

/// An item's change, and the count's name, for a classified item's cell
/// remade under its lock (see [`CollectionContext::remade_same_lock`]).
const REMADE_SAME_LOCK: &str = "remadeSameLock";

#[derive(Default)]
struct ItemFacts {
    arrived: u32,
    departed: u32,
    created_output: Option<i16>,
}

/// The `collectionContext` of one canonical transaction for one collection.
///
/// Fails when the facts contradict each other (an item arriving twice, an
/// arrival without a created cell, an item created twice) or when the
/// transaction — which the collection's activity index lists — touched no
/// item of the collection.
pub(super) fn collection_context(
    store: &CkbadgerStore,
    members: &CollectionMembers,
    actions: &TxActions,
    outputs_count: i16,
) -> Result<CollectionContext, ApiRouteError> {
    let tx = format!("0x{}", hex::encode(&actions.tx_hash));
    let internal =
        |message: String| ApiError::internal(format!("collection context tx={tx}: {message}"));
    let mut facts: BTreeMap<Vec<u8>, ItemFacts> = BTreeMap::new();
    for participant in &actions.participants {
        for delta in &participant.item_deltas {
            if !members.delta_kind_matches(delta.kind) {
                continue;
            }
            let item = facts.entry(delta.item_id.clone()).or_default();
            if delta.negative {
                item.departed += 1;
            } else {
                item.arrived += 1;
            }
        }
    }
    // A `.cell` name the transaction froze (lane "protocol drift", U): the
    // indexer's `dotcell:unread` names it, and it has neither a delta nor a
    // created cell; its meaning is that recorded action.
    if matches!(
        members,
        CollectionMembers::Identity(IdentityStandard::DotCell)
    ) {
        for action in actions
            .protocol_actions
            .iter()
            .filter(|action| action.protocol == "dotcell" && action.action == assets::UNREAD_ACTION)
        {
            let metadata = action
                .metadata_value()
                .map_err(|e| internal(format!(".cell action metadata: {e}")))?;
            let id = metadata["id"]
                .as_str()
                .and_then(|id| hex::decode(id.trim_start_matches("0x")).ok())
                .ok_or_else(|| {
                    internal(format!(
                        ".cell action unread names no hex id: {}",
                        metadata["id"]
                    ))
                })?;
            facts.entry(id).or_default();
        }
    }
    // Rule M (re-sync round E, round 4, J1): an m-NFT token id can have
    // several cells (round C, round 2, R1), so one transaction can create,
    // or consume, more than one cell of it: its created cell is the one
    // created last (the highest output index of the transaction). Its item
    // deltas are by presence, not by count (`emit_object_item_deltas`): a
    // holder with cells of the id among the outputs and none among the
    // inputs has an arrival a cell, one with cells among the inputs and none
    // among the outputs a departure a cell, one on both sides none whatever
    // the counts (spends one cell, receives two: no arrival); the id arrived
    // if any holder has an arrival and departed if any has a departure, each
    // once (round 6, L7). Every other item has one cell an id: a second is
    // the store contradicting itself.
    let several = matches!(members, CollectionMembers::MnftClass(_));
    for (output, id) in members
        .created_items(store, &actions.tx_hash, outputs_count)
        .map_err(|e| internal(format!("{e:#}")))?
    {
        let item = facts.entry(id.clone()).or_default();
        match item.created_output {
            Some(first) if !several => {
                return Err(internal(format!(
                    "item 0x{} created at outputs {first} and {output}",
                    hex::encode(&id)
                )))
            }
            Some(first) => item.created_output = Some(first.max(output)),
            None => item.created_output = Some(output),
        }
    }
    let member_ids: HashMap<Vec<u8>, ()> = members
        .members(
            store,
            facts.keys().cloned().collect(),
            &facts
                .iter()
                .filter(|(_, item)| item.arrived > 0 || item.departed > 0)
                .map(|(id, _)| id.clone())
                .collect(),
        )
        .map_err(|e| internal(format!("{e:#}")))?
        .into_iter()
        .map(|id| (id, ()))
        .collect();

    let standard = members.lifecycle_standard();
    // The standards whose item action the route classifies (no recorded
    // action: `nft_item_tx_meaning`); their "transfer" is any cell consumed
    // and created again, so the holders' deltas tell who received it.
    let classified = matches!(
        standard,
        NftLifecycleStandard::Spore | NftLifecycleStandard::MnftToken
    );
    let mut context = CollectionContext {
        action: "mixed",
        minted: 0,
        burned: 0,
        transferred: 0,
        remade_same_lock: 0,
        updated: 0,
        unread: 0,
        items: Vec::new(),
    };
    for (id, item) in facts {
        if !member_ids.contains_key(&id) {
            continue;
        }
        let mut item = item;
        if several {
            item.arrived = item.arrived.min(1);
            item.departed = item.departed.min(1);
        }
        if item.arrived > 1 || item.departed > 1 {
            return Err(internal(format!(
                "item 0x{} arrived {} and departed {} times",
                hex::encode(&id),
                item.arrived,
                item.departed
            )));
        }
        if item.arrived == 1 && item.created_output.is_none() {
            return Err(internal(format!(
                "item 0x{} arrived without a created cell",
                hex::encode(&id)
            )));
        }
        // A departure consumed the item's cell; so did a rewrite: a created
        // cell no holder gained (a mint always records its arrival).
        let consumed = item.departed == 1 || (item.created_output.is_some() && item.arrived == 0);
        // The deltas carry a re-read's consumed side (the frozen holder's
        // departure) and no freeze lists an item here but a `.cell` name's,
        // whose meaning is its recorded `dotcell:unread`.
        let meaning = assets::nft_item_tx_meaning(
            store,
            standard,
            &id,
            &actions.tx_hash,
            item.created_output,
            consumed,
            assets::ReadPassage::None,
            &actions.protocol_actions,
        )?;
        let mut change = change_of(meaning.action);
        // A classified transfer no holder gained AND no holder lost is a cell
        // remade under its lock (lane M, READ-M4 M4-1: the collection's row
        // said "Transferred" of it, its item's own page "Remade, same lock";
        // READ-M5 M5-1 b: a departure with no arrival is a holder that lost
        // it, a transfer). For an m-NFT id of several cells the deltas are by
        // presence: a holder on both sides of the transaction has none,
        // whatever its counts, so a token remade into two cells under its lock
        // is remade, and one handed on to a holder it was not with, or lost by
        // one, is transferred.
        if classified && change == "transferred" && item.arrived == 0 && item.departed == 0 {
            change = REMADE_SAME_LOCK;
        }
        match change {
            "minted" => context.minted += 1,
            "burned" => context.burned += 1,
            "transferred" => context.transferred += 1,
            REMADE_SAME_LOCK => context.remade_same_lock += 1,
            UNREAD => context.unread += 1,
            _ => context.updated += 1,
        }
        context.items.push(CollectionItemChange {
            id: format!("0x{}", hex::encode(&id)),
            id_bytes: id,
            change,
        });
    }
    let kinds = [
        ("mint", context.minted),
        ("burn", context.burned),
        ("transfer", context.transferred),
        ("remake", context.remade_same_lock),
        ("update", context.updated),
        ("unread", context.unread),
    ];
    let mut non_zero = kinds.iter().filter(|(_, count)| *count > 0);
    context.action = match (non_zero.next(), non_zero.next()) {
        (Some((kind, _)), None) => kind,
        (Some(_), Some(_)) => "mixed",
        (None, _) => return Err(internal(
            "the collection's activity index lists it, but it touched no item of the collection"
                .to_string(),
        )),
    };
    Ok(context)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ckbadger_store::types::SOLE_SPORES_SENTINEL_COLLECTION;
    use ckbadger_store::AssetAction;

    #[test]
    fn collection_change_vocabulary_covers_every_item_action() {
        use assets::ItemTxAction::{Asset, Unread};
        assert_eq!(change_of(Asset(AssetAction::Mint)), "minted");
        assert_eq!(change_of(Asset(AssetAction::Burn)), "burned");
        assert_eq!(change_of(Asset(AssetAction::Recycle)), "burned");
        assert_eq!(change_of(Asset(AssetAction::Transfer)), "transferred");
        assert_eq!(change_of(Asset(AssetAction::Renew)), "updated");
        assert_eq!(change_of(Asset(AssetAction::Update)), "updated");
        assert_eq!(change_of(Unread), "unread");
    }

    #[test]
    fn sole_spores_is_a_cluster_membership() {
        assert_eq!(
            CollectionMembers::of(
                ObjectCollectionSource::SporeCluster,
                &SOLE_SPORES_SENTINEL_COLLECTION
            )
            .unwrap(),
            CollectionMembers::SporeCluster(SOLE_SPORES_SENTINEL_COLLECTION.to_vec())
        );
    }
}
