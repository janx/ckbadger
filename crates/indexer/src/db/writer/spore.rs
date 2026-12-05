use anyhow::{bail, Context, Result};
use std::collections::{HashMap, HashSet};

use crate::parser::{
    analyze_spore_media_profile, ParsedBitCell, ParsedClusterCell, ParsedDidCkbCell,
    ParsedSporeCell,
};
use ckbadger_store::batch::StoreBatch;
use ckbadger_store::keys;
use ckbadger_store::types::{
    ClusterAggregate, CompositionTier, DotCellRingRoot, IdentityCollectionAggregate, IdentityEntry,
    IdentityExtra, IdentityStandard, ObjectEntry, ObjectExtra, ObjectStandard, SporeTypeIndex,
};
use ckbadger_store::types::{
    BIT_CELL_SENTINEL_COLLECTION, DID_CKB_SENTINEL_COLLECTION, SOLE_SPORES_SENTINEL_COLLECTION,
};
use ckbadger_store::CkbadgerStore;

#[cfg(test)]
use ckbadger_store::types::SporeMediaProfile;

use super::dotbit::IdentityActionState;
use super::entity_stats::{apply_daily_pair, EntityStatsOverlay, SharedEntityStatsOverlay};
use crate::sync::types::{EntityDailyChanges, EntityDateKey};

use super::BatchWriter;
use crate::sync::dob_decode_worker::{merge_media_sources, DobOutcome};

/// The one error of a consumed Spore cell whose Spore `spore_data` holds no
/// row of, on both sync paths (re-sync round E, round 2, F3, the Spore's twin
/// of round D's R1). The consumed cell names the id: on the live path its
/// out-point row, on the bulk sync its kept facts. No chain reaches it on a
/// store one build wrote: the Spore's row and its out-point rows are written
/// together where the cell is created (live `insert_spore`, one call in the
/// creating block's scope; bulk `ObjectOwner::insert_spore` from the cell's
/// own facts, the facts its consumption reads), no writer deletes a Spore row
/// (a consume keeps it, not live), and a rollback restores both from the same
/// block's journal. The caller names the consumed cell
/// ([`super::dotbit::consumed_cell`]).
pub(crate) fn missing_spore_at_consume(spore_id: &[u8]) -> anyhow::Error {
    anyhow::anyhow!(
        "missing spore during consume: spore_id=0x{}: the consumed cell names it (live: its \
         out-point row; bulk: its kept facts) and spore_data holds no row of it, though the two \
         are written together where the cell is created: the store contradicts itself",
        hex::encode(spore_id)
    )
}

/// The one error of a consumed Spore cell whose id names another standard's
/// entry (a Cluster's), on both sync paths (re-sync round E, round 4, J5).
/// No chain reaches it: a Spore's and a Cluster's ids are each their
/// creation's Type ID (`ObjectOwner::consume_spore` quotes the contracts).
pub(crate) fn spore_id_of_another_standard(
    standard: ObjectStandard,
    spore_id: &[u8],
) -> anyhow::Error {
    anyhow::anyhow!(
        "consume_spore expected spore entry, found {standard:?}: spore_id=0x{}: a consumed Spore \
         cell's id names another standard's entry, though a Spore's and a Cluster's ids are each \
         their creation's Type ID: the store contradicts itself",
        hex::encode(spore_id)
    )
}

/// The one error of a Spore or Cluster cell whose creation finds the other
/// standard's row under its id, on both sync paths (lane "protocol drift",
/// S: the bulk sync stopped on a Spore over a Cluster's row and the live path
/// wrote it over; neither looked at a Cluster over a Spore's row). No chain
/// reaches it: the Spore and Cluster binaries are referenced by a data hash
/// (`data1`), so no binary but the ones read can run them, and in each a
/// creation's id is the Type ID of its own cell (spore-contract 0.1.0 to
/// 0.2.2-beta.2, `lib/utils/src/lib.rs`: `verify_type_id(output_index)` →
/// `calc_type_id(first_input, output_index)`, `blake2b.update(tx_first_input);
/// blake2b.update(&(output_index as u64).to_le_bytes())`, the index the
/// cell's own in `Output`; `ObjectOwner::consume_spore` quotes the group
/// checks): two creations of one id would be one input and one output index,
/// one cell. The store contradicts itself.
pub(crate) fn spore_or_cluster_over_the_others_row(
    created: ObjectStandard,
    found: ObjectStandard,
    id: &[u8],
    block_number: i64,
) -> anyhow::Error {
    anyhow::anyhow!(
        "a {created:?} cell is created under id 0x{} whose row is a {found:?}'s: block={block_number}: \
         a Spore's and a Cluster's ids are each the Type ID of their own creation, so the store \
         contradicts itself",
        hex::encode(id)
    )
}

/// How a collection's per-owner counter key encodes its owner.
///
/// Every identity standard but `.cell` stores a full 32-byte lock hash. `.cell`
/// stores what the chain stores: the first 20 bytes of the owner's lock hash,
/// written into the same fixed-width key as an explicit `owner20 ‖ 0^12`.
/// One transition algorithm, two key encodings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IdentityOwnerKeyKind {
    LockHash32,
    Prefix20,
}

pub(crate) struct SporeBatchState {
    spores: HashMap<Vec<u8>, Option<ObjectEntry>>,
    /// The Spores a transaction consumed, by (spore id, tx hash): what the
    /// bulk sync hands `ObjectOwner::insert_spore` as `consumed_in_same_tx`,
    /// read by the Spore's re-creation in that transaction.
    spores_consumed_in_tx: HashSet<(Vec<u8>, Vec<u8>)>,
    /// The batch's did:ckb, `.bit Cell` and `.cell` rows, by (standard, id):
    /// `identity_data` is keyed by the standard and the id, so two
    /// standards' items of one id are two entries here (re-sync round D).
    identities: HashMap<(IdentityStandard, Vec<u8>), Option<IdentityEntry>>,
    /// The did:ckb and `.bit Cell` items a transaction consumed, by
    /// (standard, id, tx hash), read by EVERY re-creation of the item in that
    /// transaction: each output's action is decided against the item as the
    /// transaction found it, as the bulk sync decides it (re-sync round D,
    /// round 2, R3).
    consumed_for_actions: HashMap<(IdentityStandard, Vec<u8>, Vec<u8>), IdentityActionState>,
    cluster_aggs: HashMap<Vec<u8>, ClusterAggregate>,
    cluster_owner_counts: HashMap<(Vec<u8>, Vec<u8>), i64>,
    identity_aggs: HashMap<Vec<u8>, IdentityCollectionAggregate>,
    identity_owner_counts: HashMap<(Vec<u8>, Vec<u8>), i64>,
    stats: SharedEntityStatsOverlay,
    spore_outpoints: HashMap<(Vec<u8>, i16), Vec<u8>>,
    /// The `.cell` ring root rows this batch read or wrote, by namespace (a
    /// point-read cache; `None`: the store holds none).
    dotcell_rings: HashMap<[u8; 20], Option<DotCellRingRoot>>,
    /// `.bit Cell` identity entry transitions, in write order, for the derived
    /// `bit_cell_by_account` index.
    bit_cell_transitions: Vec<IdentityTransition>,
}

/// One identity entry transition: the entry before (`None` = created) and
/// after a write in `block`.
#[derive(Debug, Clone)]
pub struct IdentityTransition {
    pub block: i64,
    pub identity_id: Vec<u8>,
    pub old: Option<IdentityEntry>,
    pub new: IdentityEntry,
}

impl SporeBatchState {
    /// The `.bit Cell` transitions this batch made, in write order.
    pub(crate) fn take_bit_cell_transitions(&mut self) -> Vec<IdentityTransition> {
        std::mem::take(&mut self.bit_cell_transitions)
    }

    fn get_spore(&mut self, store: &CkbadgerStore, spore_id: &[u8]) -> Result<Option<ObjectEntry>> {
        if let Some(cached) = self.spores.get(spore_id) {
            return Ok(cached.clone());
        }
        let loaded = store.get_spore(spore_id)?;
        self.spores.insert(spore_id.to_vec(), loaded.clone());
        Ok(loaded)
    }

    fn put_spore(&mut self, spore_id: &[u8], entry: ObjectEntry) {
        self.spores.insert(spore_id.to_vec(), Some(entry));
    }

    /// The `standard` item `identity_id`'s row as this batch sees it.
    pub(super) fn get_identity(
        &mut self,
        store: &CkbadgerStore,
        standard: IdentityStandard,
        identity_id: &[u8],
    ) -> Result<Option<IdentityEntry>> {
        let key = (standard, identity_id.to_vec());
        if let Some(cached) = self.identities.get(&key) {
            return Ok(cached.clone());
        }
        let loaded = store.get_identity(standard, identity_id)?;
        self.identities.insert(key, loaded.clone());
        Ok(loaded)
    }

    /// Cache `entry` as the row this batch wrote for its own standard's item
    /// `identity_id` (`StoreBatch::put_identity` keys it the same way).
    pub(super) fn put_identity(&mut self, identity_id: &[u8], entry: IdentityEntry) {
        self.identities
            .insert((entry.standard, identity_id.to_vec()), Some(entry));
    }

    fn get_cluster_aggregate(
        &mut self,
        store: &CkbadgerStore,
        cluster_id: &[u8],
    ) -> Result<ClusterAggregate> {
        if let Some(cached) = self.cluster_aggs.get(cluster_id) {
            return Ok(cached.clone());
        }
        let loaded = store.get_cluster_aggregate(cluster_id)?.unwrap_or_default();
        self.cluster_aggs
            .insert(cluster_id.to_vec(), loaded.clone());
        Ok(loaded)
    }

    /// The cluster's aggregate as this batch sees it, or `None` when neither
    /// the batch nor the store holds one (no default).
    fn existing_cluster_aggregate(
        &mut self,
        store: &CkbadgerStore,
        cluster_id: &[u8],
    ) -> Result<Option<ClusterAggregate>> {
        if let Some(cached) = self.cluster_aggs.get(cluster_id) {
            return Ok(Some(cached.clone()));
        }
        let loaded = store.get_cluster_aggregate(cluster_id)?;
        if let Some(agg) = &loaded {
            self.cluster_aggs.insert(cluster_id.to_vec(), agg.clone());
        }
        Ok(loaded)
    }

    fn put_cluster_aggregate(
        &mut self,
        cluster_id: &[u8],
        agg: ClusterAggregate,
        batch: &mut StoreBatch,
    ) {
        batch.put_cluster_aggregate(cluster_id, &agg);
        self.cluster_aggs.insert(cluster_id.to_vec(), agg);
    }

    fn get_cluster_owner_count(
        &mut self,
        store: &CkbadgerStore,
        cluster_id: &[u8],
        lock_hash: &[u8],
    ) -> Result<i64> {
        let key = (cluster_id.to_vec(), lock_hash.to_vec());
        if let Some(cached) = self.cluster_owner_counts.get(&key) {
            return Ok(*cached);
        }
        let loaded = store.get_cluster_owner_count(cluster_id, lock_hash)?;
        self.cluster_owner_counts.insert(key, loaded);
        Ok(loaded)
    }

    fn put_cluster_owner_count(
        &mut self,
        cluster_id: &[u8],
        lock_hash: &[u8],
        count: i64,
        batch: &mut StoreBatch,
    ) {
        batch.put_cluster_owner_count(cluster_id, lock_hash, count);
        self.cluster_owner_counts
            .insert((cluster_id.to_vec(), lock_hash.to_vec()), count);
    }

    fn delete_cluster_owner(
        &mut self,
        cluster_id: &[u8],
        lock_hash: &[u8],
        batch: &mut StoreBatch,
    ) {
        batch.delete_cluster_owner(cluster_id, lock_hash);
        self.cluster_owner_counts
            .insert((cluster_id.to_vec(), lock_hash.to_vec()), 0);
    }

    pub(super) fn get_identity_agg(
        &mut self,
        store: &CkbadgerStore,
        collection_id: &[u8],
    ) -> Result<IdentityCollectionAggregate> {
        if let Some(cached) = self.identity_aggs.get(collection_id) {
            return Ok(cached.clone());
        }
        let loaded = store
            .get_identity_collection_aggregate(collection_id)?
            .unwrap_or_default();
        self.identity_aggs
            .insert(collection_id.to_vec(), loaded.clone());
        Ok(loaded)
    }

    pub(super) fn put_identity_agg(
        &mut self,
        collection_id: &[u8],
        agg: IdentityCollectionAggregate,
        batch: &mut StoreBatch,
    ) {
        batch.put_identity_collection_aggregate(collection_id, &agg);
        self.identity_aggs.insert(collection_id.to_vec(), agg);
    }

    fn get_identity_owner_count(
        &mut self,
        store: &CkbadgerStore,
        kind: IdentityOwnerKeyKind,
        collection_id: &[u8],
        owner: &[u8],
    ) -> Result<i64> {
        let key = (collection_id.to_vec(), owner.to_vec());
        if let Some(cached) = self.identity_owner_counts.get(&key) {
            return Ok(*cached);
        }
        let loaded = match kind {
            IdentityOwnerKeyKind::LockHash32 => {
                store.get_identity_owner_count(collection_id, owner)?
            }
            IdentityOwnerKeyKind::Prefix20 => {
                let owner20: [u8; 20] = owner.try_into().map_err(|_| {
                    anyhow::anyhow!(
                        "identity owner prefix must be 20 bytes, got {}: collection_id=0x{}",
                        owner.len(),
                        hex::encode(collection_id)
                    )
                })?;
                store.get_dotcell_owner20_count(collection_id, &owner20)?
            }
        };
        self.identity_owner_counts.insert(key, loaded);
        Ok(loaded)
    }

    fn put_identity_owner_count(
        &mut self,
        kind: IdentityOwnerKeyKind,
        collection_id: &[u8],
        owner: &[u8],
        count: i64,
        batch: &mut StoreBatch,
    ) {
        match kind {
            IdentityOwnerKeyKind::LockHash32 => {
                batch.put_identity_owner_count(collection_id, owner, count)
            }
            IdentityOwnerKeyKind::Prefix20 => {
                batch.put_identity_owner20_count(collection_id, owner, count)
            }
        }
        self.identity_owner_counts
            .insert((collection_id.to_vec(), owner.to_vec()), count);
    }

    fn delete_identity_owner(
        &mut self,
        kind: IdentityOwnerKeyKind,
        collection_id: &[u8],
        owner: &[u8],
        batch: &mut StoreBatch,
    ) {
        match kind {
            IdentityOwnerKeyKind::LockHash32 => batch.delete_identity_owner(collection_id, owner),
            IdentityOwnerKeyKind::Prefix20 => batch.delete_identity_owner20(collection_id, owner),
        }
        self.identity_owner_counts
            .insert((collection_id.to_vec(), owner.to_vec()), 0);
    }

    pub(crate) fn pending_identity_aggs(&self) -> &HashMap<Vec<u8>, IdentityCollectionAggregate> {
        &self.identity_aggs
    }

    /// Whether `cluster_id` is a Spore cluster this batch touched or the
    /// store holds.
    pub(crate) fn knows_cluster(&self, store: &CkbadgerStore, cluster_id: &[u8]) -> Result<bool> {
        Ok(self.cluster_aggs.contains_key(cluster_id)
            || store.get_cluster_aggregate(cluster_id)?.is_some())
    }

    /// Test seam: a cluster this batch already touched.
    #[cfg(test)]
    pub(crate) fn seed_cluster_aggregate(&mut self, cluster_id: &[u8], agg: ClusterAggregate) {
        self.cluster_aggs.insert(cluster_id.to_vec(), agg);
    }

    /// Add `rows` identity collection activity rows of `block` to the
    /// collection's `activities_count`, on top of the aggregate this batch
    /// left (else the committed one, which must exist), in the block's scope
    /// (`batch`).
    pub(crate) fn add_identity_collection_activities(
        &mut self,
        store: &CkbadgerStore,
        collection_id: &[u8],
        rows: i64,
        block: i64,
        batch: &mut StoreBatch,
    ) -> Result<()> {
        let agg = super::object_activity_acc::identity_aggregate_with_activities(
            self.identity_aggs.get(collection_id),
            store,
            collection_id,
            rows,
            block,
        )?;
        self.put_identity_agg(collection_id, agg, batch);
        Ok(())
    }

    pub(crate) fn put_spore_outpoint(
        &mut self,
        tx_hash: &[u8],
        output_index: i16,
        spore_id: &[u8],
    ) {
        self.spore_outpoints
            .insert((tx_hash.to_vec(), output_index), spore_id.to_vec());
    }

    /// Every `.cell` namespace this store knows: the committed ring rows plus
    /// anything this batch has already written.
    pub(super) fn get_dotcell_ring(
        &mut self,
        store: &CkbadgerStore,
        namespace: &[u8; 20],
    ) -> Result<Option<DotCellRingRoot>> {
        if let Some(root) = self.dotcell_rings.get(namespace) {
            return Ok(root.clone());
        }
        let root = store.get_dotcell_ring(namespace)?;
        self.dotcell_rings.insert(*namespace, root.clone());
        Ok(root)
    }

    pub(super) fn put_dotcell_ring(&mut self, namespace: &[u8; 20], root: DotCellRingRoot) {
        self.dotcell_rings.insert(*namespace, Some(root));
    }

    pub(crate) fn get_cached_spore_id_by_outpoint(
        &self,
        tx_hash: &[u8],
        output_index: i16,
    ) -> Option<Vec<u8>> {
        self.spore_outpoints
            .get(&(tx_hash.to_vec(), output_index))
            .cloned()
    }
}

impl BatchWriter {
    pub(crate) fn new_spore_batch_state(&self, stats: SharedEntityStatsOverlay) -> SporeBatchState {
        SporeBatchState {
            spores: HashMap::new(),
            spores_consumed_in_tx: HashSet::new(),
            identities: HashMap::new(),
            consumed_for_actions: HashMap::new(),
            cluster_aggs: HashMap::new(),
            cluster_owner_counts: HashMap::new(),
            identity_aggs: HashMap::new(),
            identity_owner_counts: HashMap::new(),
            stats,
            spore_outpoints: HashMap::new(),
            dotcell_rings: HashMap::new(),
            bit_cell_transitions: Vec::new(),
        }
    }

    /// Write an item's outpoint reverse-index rows.
    ///
    /// `CF_STATS_SPORE` carries two rows per (item, outpoint): the forward
    /// `outpoint -> id` row every per-item lifecycle feed seeks, and the
    /// `id -> outpoint` row that lists them. Spore, did:ckb, `.bit Cell` and
    /// `.cell` all write them through here, so there is one definition of what
    /// a rollback has to undo.
    ///
    /// The block journal records each row's previous value in the writing
    /// block's scope: a rolled-back mint's rows and a rolled-back TRANSFER's
    /// second outpoint row (the item itself survives) both go with their
    /// block.
    pub(super) fn put_object_outpoint_rows(
        &self,
        item: keys::ItemById,
        id: &[u8],
        tx_hash: &[u8],
        output_index: i16,
        batch: &mut StoreBatch,
        state: &mut SporeBatchState,
    ) -> Result<()> {
        batch.put_item_outpoint(item, tx_hash, output_index, id);
        state.put_spore_outpoint(tx_hash, output_index, id);
        Ok(())
    }

    pub(super) fn apply_identity_owner_transition(
        &self,
        collection_id: &[u8],
        kind: IdentityOwnerKeyKind,
        old_owner: Option<&[u8]>,
        new_owner: Option<&[u8]>,
        agg: &mut IdentityCollectionAggregate,
        batch: &mut StoreBatch,
        state: &mut SporeBatchState,
    ) -> Result<()> {
        if old_owner == new_owner {
            return Ok(());
        }

        if let Some(old_lock) = old_owner {
            let old_count = state.get_identity_owner_count(
                self.store.as_ref(),
                kind,
                collection_id,
                old_lock,
            )?;
            if old_count <= 0 {
                return Err(super::aggregate_underflow(format!(
                    "identity owner count underflow: collection_id=0x{}, lock_hash=0x{}, owner_count={}",
                    hex::encode(collection_id),
                    hex::encode(old_lock),
                    old_count
                )));
            } else if old_count == 1 {
                if agg.holders_count <= 0 {
                    return Err(super::aggregate_underflow(format!(
                        "identity aggregate holders_count underflow: collection_id=0x{}, holders_count={}",
                        hex::encode(collection_id),
                        agg.holders_count
                    )));
                }
                state.delete_identity_owner(kind, collection_id, old_lock, batch);
                agg.holders_count -= 1;
            } else {
                state.put_identity_owner_count(kind, collection_id, old_lock, old_count - 1, batch);
            }
        }

        if let Some(new_lock) = new_owner {
            let cur_count = state.get_identity_owner_count(
                self.store.as_ref(),
                kind,
                collection_id,
                new_lock,
            )?;
            if cur_count == 0 {
                agg.holders_count = agg
                    .holders_count
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("identity aggregate holders_count overflow"))?;
            }
            let next = cur_count
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("identity owner count overflow"))?;
            state.put_identity_owner_count(kind, collection_id, new_lock, next, batch);
        }

        Ok(())
    }

    fn apply_owner_transition(
        &self,
        cluster_id: &[u8],
        old_owner: Option<&[u8]>,
        new_owner: Option<&[u8]>,
        agg: &mut ClusterAggregate,
        batch: &mut StoreBatch,
        state: &mut SporeBatchState,
    ) -> Result<()> {
        if old_owner == new_owner {
            return Ok(());
        }

        if let Some(old_lock) = old_owner {
            let old_count =
                state.get_cluster_owner_count(self.store.as_ref(), cluster_id, old_lock)?;
            if old_count <= 0 {
                return Err(super::aggregate_underflow(format!(
                    "spore owner count underflow: cluster_id=0x{}, lock_hash=0x{}, owner_count={}",
                    hex::encode(cluster_id),
                    hex::encode(old_lock),
                    old_count
                )));
            } else if old_count == 1 {
                if agg.owner_count <= 0 {
                    return Err(super::aggregate_underflow(format!(
                        "spore aggregate owner_count underflow: cluster_id=0x{}, owner_count={}",
                        hex::encode(cluster_id),
                        agg.owner_count
                    )));
                }
                state.delete_cluster_owner(cluster_id, old_lock, batch);
                agg.owner_count -= 1;
            } else {
                state.put_cluster_owner_count(cluster_id, old_lock, old_count - 1, batch);
            }
        }

        if let Some(new_lock) = new_owner {
            let cur_count =
                state.get_cluster_owner_count(self.store.as_ref(), cluster_id, new_lock)?;
            if cur_count == 0 {
                agg.owner_count = agg
                    .owner_count
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("spore aggregate owner_count overflow"))?;
            }
            let next = cur_count
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("spore owner count overflow"))?;
            state.put_cluster_owner_count(cluster_id, new_lock, next, batch);
        }

        Ok(())
    }

    fn spore_media_tier(entry: &ObjectEntry) -> CompositionTier {
        match &entry.extra {
            ObjectExtra::Spore { media_profile, .. } => media_profile.tier,
            _ => CompositionTier::Unknown,
        }
    }

    fn adjust_cluster_tier_count(
        &self,
        cluster_id: &[u8],
        agg: &mut ClusterAggregate,
        tier: CompositionTier,
        delta: i64,
        context: &str,
    ) -> Result<()> {
        if delta == 0 {
            return Ok(());
        }
        let slot = match tier {
            CompositionTier::PureCkb => &mut agg.pure_ckb_count,
            CompositionTier::BtcCkb => &mut agg.btc_ckb_count,
            CompositionTier::DecentralizedMixture => &mut agg.decentralized_mixture_count,
            CompositionTier::CentralizedMixture => &mut agg.centralized_mixture_count,
            CompositionTier::Unknown | CompositionTier::DecodePending => &mut agg.unknown_count,
        };
        let next = slot.checked_add(delta).ok_or_else(|| {
            anyhow::anyhow!(
                "cluster tier count overflow: cluster_id=0x{}, tier={}, current={}, delta={}, context={}",
                hex::encode(cluster_id),
                tier.as_str(),
                *slot,
                delta,
                context
            )
        })?;
        // Every caller decrements the tier a spore's stored rows say it is
        // live with in this cluster (consume, cluster move, in-place tier
        // update, DOB outcome), so a negative count means the aggregate no
        // longer matches the chain: rebuild-required on every path (B-6, E5).
        if next < 0 {
            return Err(anyhow::Error::new(
                crate::lifecycle::RebuildRequiredError::new(format!(
                    "cluster tier count underflow: cluster_id=0x{}, tier={}, current={}, delta={}, context={}",
                    hex::encode(cluster_id),
                    tier.as_str(),
                    *slot,
                    delta,
                    context
                )),
            ));
        }
        *slot = next;
        Ok(())
    }

    /// Apply one DOB decode outcome in this batch, in the block scope `batch`
    /// carries (B-5h). The worker decodes outside any block; the media
    /// profile it produces lives in the spore's `spore_data` row, its tier in
    /// the cluster's `cluster_agg` tier counts and the decode itself in the
    /// spore's `dob_decoded` row, all `Journal` rows written only here, so a
    /// rollback of the block restores all three together, and the worker's
    /// pass at the next indexer start, which lists spores without a
    /// `dob_decoded` row, decodes the spore again.
    ///
    /// A decoded outcome merges the media sources into the profile (an
    /// empty list still clears `DecodePending`); a deterministic failure moves
    /// the tier to `Unknown`. An object at the id that is the decoded
    /// instance but not a spore, a live spore without a collection id, a
    /// missing cluster aggregate or a tier count going negative means the
    /// store's derived state no longer matches the chain: a
    /// `RebuildRequiredError` naming the spore and cluster (B-6, E5). A live spore whose tier changes moves between its
    /// cluster's tier counts. A spore that no longer exists (orphaned since it
    /// was decoded) has nothing to update and gets no `dob_decoded` row, and
    /// so does an outcome whose object is no longer the decoded instance (its
    /// creating transaction differs: a reorg recreated the id, B-5i E3). The
    /// worker makes one pass per process, so a decode a rollback undoes is
    /// decoded again at the next indexer start. Returns whether the outcome
    /// was applied.
    pub(crate) fn apply_dob_outcome(
        &self,
        outcome: &DobOutcome,
        state: &mut SporeBatchState,
        batch: &mut StoreBatch,
    ) -> Result<bool> {
        let spore_id = outcome.spore_id();
        let Some(mut entry) = state.get_spore(&self.store, spore_id)? else {
            return Ok(false);
        };
        if entry.created_at_tx != outcome.created_at_tx() {
            return Ok(false);
        }
        let ObjectExtra::Spore { media_profile, .. } = &mut entry.extra else {
            return Err(anyhow::Error::new(
                crate::lifecycle::RebuildRequiredError::new(format!(
                    "DOB decode outcome for an object that is not a spore: spore_id=0x{}, standard={:?}",
                    hex::encode(spore_id),
                    entry.standard
                )),
            ));
        };
        let old_tier = media_profile.tier;
        // A decode rewrites the profile (its sources may grow at an unchanged
        // tier); a failure changes the tier only.
        let rewrite = match outcome {
            DobOutcome::Decoded { entry: decoded, .. } => {
                merge_media_sources(media_profile, &decoded.media_sources);
                true
            }
            DobOutcome::Failed { .. } => {
                media_profile.tier = CompositionTier::Unknown;
                old_tier != CompositionTier::Unknown
            }
        };
        let new_tier = media_profile.tier;
        if old_tier != new_tier && entry.is_live {
            let cluster_id = entry.collection_id.clone().ok_or_else(|| {
                anyhow::Error::new(crate::lifecycle::RebuildRequiredError::new(format!(
                    "live spore has no collection_id while applying its DOB decode: spore_id=0x{}",
                    hex::encode(spore_id)
                )))
            })?;
            let mut agg = state
                .existing_cluster_aggregate(&self.store, &cluster_id)?
                .ok_or_else(|| {
                    anyhow::Error::new(crate::lifecycle::RebuildRequiredError::new(format!(
                        "missing cluster aggregate while applying a DOB decode outcome: spore_id=0x{}, cluster_id=0x{}",
                        hex::encode(spore_id),
                        hex::encode(&cluster_id)
                    )))
                })?;
            self.adjust_cluster_tier_count(
                &cluster_id,
                &mut agg,
                old_tier,
                -1,
                "dob decode outcome",
            )?;
            self.adjust_cluster_tier_count(
                &cluster_id,
                &mut agg,
                new_tier,
                1,
                "dob decode outcome",
            )?;
            state.put_cluster_aggregate(&cluster_id, agg, batch);
        }
        if rewrite {
            batch.put_spore(spore_id, &entry);
            state.put_spore(spore_id, entry);
        }
        match outcome {
            DobOutcome::Decoded { entry: decoded, .. } => batch.put_dob_decoded(spore_id, decoded),
            DobOutcome::Failed { failure, .. } => batch.put_dob_decode_failure(spore_id, failure),
        }
        Ok(true)
    }

    pub(crate) fn insert_spore_cluster(
        &self,
        cluster: &ParsedClusterCell,
        block_number: i64,
        tx_hash: &[u8],
        batch: &mut StoreBatch,
        state: &mut SporeBatchState,
    ) -> Result<()> {
        let existing = state.get_spore(self.store.as_ref(), &cluster.cluster_id)?;
        if let Some(found) = existing
            .as_ref()
            .map(|entry| entry.standard)
            .filter(|standard| *standard != ObjectStandard::SporeCluster)
        {
            return Err(spore_or_cluster_over_the_others_row(
                ObjectStandard::SporeCluster,
                found,
                &cluster.cluster_id,
                block_number,
            ));
        }
        let entry = ObjectEntry {
            unread: None,
            standard: ObjectStandard::SporeCluster,
            collection_id: None, // This IS a cluster, not a spore in a cluster
            token_id: None,
            owner_lock_hash: Some(cluster.owner_lock_hash.clone()),
            name: cluster.name.clone(),
            description: cluster.description.clone(),
            is_live: true,
            created_at_block: existing
                .as_ref()
                .map(|e| e.created_at_block)
                .unwrap_or(block_number),
            created_at_tx: existing
                .as_ref()
                .map(|e| e.created_at_tx.clone())
                .unwrap_or_else(|| tx_hash.to_vec()),
            extra: ObjectExtra::SporeCluster,
        };
        batch.put_spore(&cluster.cluster_id, &entry);
        state.put_spore(&cluster.cluster_id, entry);

        // Update cluster aggregate with name/description
        let mut agg = state.get_cluster_aggregate(self.store.as_ref(), &cluster.cluster_id)?;
        agg.name = cluster.name.clone();
        agg.description = cluster.description.clone();
        state.put_cluster_aggregate(&cluster.cluster_id, agg, batch);

        Ok(())
    }

    /// The consumption of a Cluster cell its creation read as a cluster
    /// (re-sync round C, rule 5): its entry is no longer live and has no
    /// owner, exactly the bulk sync's `ObjectOwner::consume_cluster`; a
    /// transfer then writes it again from the transaction's output. Domain
    /// store (`spore_data`), journaled in the block's scope.
    ///
    /// `Ok(false)` when the cluster has no entry: its caller, which found no
    /// unindexed-protocol marker either, names the out point (the store
    /// contradicting itself: a readable cluster's creation writes its entry,
    /// an unreadable one's the marker). The entry must be a cluster's and be
    /// live:
    ///
    /// Why a consumed Cluster's entry is a live cluster's, by the Cluster contract
    /// (spore-contract 0.1.0, 0.2.1, 0.2.2-beta.2, master): it is never destroyed
    /// (`(1, 0) => { return Err(Error::InvalidClusterOperation); }` under "can not
    /// destroy a cluster cell"; 0.1.0 `Error::InvalidOperation`), a group holds one
    /// cell a side (`if cluster_in_output.len() > 1 { … // Conflict Creation`), and
    /// its id is its creation's Type ID (`verify_type_id(index)`,
    /// `type_id_args.as_ref()[..32] == expected_id`): one live cell an id, which
    /// is no Spore's. The checks below are the store contradicting itself
    /// (re-sync round C, round 2, R1).
    pub(crate) fn consume_spore_cluster(
        &self,
        cluster_id: &[u8],
        block_number: i64,
        tx_hash: &[u8],
        batch: &mut StoreBatch,
        state: &mut SporeBatchState,
    ) -> Result<bool> {
        let Some(mut entry) = state.get_spore(self.store.as_ref(), cluster_id)? else {
            return Ok(false);
        };
        if entry.standard != ObjectStandard::SporeCluster {
            bail!(
                "consume_spore_cluster expected a cluster entry, found {:?}: cluster_id=0x{}, block={}, tx=0x{}",
                entry.standard,
                hex::encode(cluster_id),
                block_number,
                hex::encode(tx_hash)
            );
        }
        if !entry.is_live {
            bail!(
                "cluster already consumed: cluster_id=0x{}, block={}, tx=0x{}",
                hex::encode(cluster_id),
                block_number,
                hex::encode(tx_hash)
            );
        }
        entry.is_live = false;
        entry.owner_lock_hash = None;
        batch.put_spore(cluster_id, &entry);
        state.put_spore(cluster_id, entry);
        Ok(true)
    }

    /// Insert a did:ckb item (live sync path).
    ///
    /// did:ckb entries are written to the identity store, not the spore/object
    /// store. The item id is the type-script args verbatim, of 20 to 32 bytes
    /// (`DidCkbParser::is_item_id`; live testnet holds both 32-byte and
    /// 20-byte ids). A cell under the did:ckb type script with other type
    /// args is no item and never comes here (it is tagged no protocol at
    /// classification, `protocol_cell::read_did_ckb`). Returns the item's
    /// action it records on the out point, which the transaction's did:ckb
    /// collection activity row takes (`IdentityTxItems::record_created`).
    pub(crate) fn insert_did_ckb_cell(
        &self,
        did: &ParsedDidCkbCell,
        tx_hash: &[u8],
        output_index: i16,
        block_number: i64,
        batch: &mut StoreBatch,
        state: &mut SporeBatchState,
    ) -> Result<ckbadger_store::AssetAction> {
        // The id is an item's by the one rule; no chain data fails this
        // (see the guard). Checked before any write so a refused call leaves
        // no partial state. Same guard in bulk.
        super::ensure_did_ckb_item_id(&did.did_id, tx_hash, output_index)?;

        let existing =
            state.get_identity(self.store.as_ref(), IdentityStandard::DidCkb, &did.did_id)?;
        let consumed = state
            .consumed_for_actions
            .get(&(
                IdentityStandard::DidCkb,
                did.did_id.to_vec(),
                tx_hash.to_vec(),
            ))
            .copied();
        let previous =
            IdentityActionState::for_output(consumed, existing.as_ref()).with_context(|| {
                format!(
                    "identity action snapshot: item=0x{} block={block_number} tx=0x{}",
                    hex::encode(&did.did_id),
                    hex::encode(tx_hash)
                )
            })?;
        let item_action = super::dotbit::classify_identity_output_action(
            previous.as_ref(),
            &did.owner_lock_hash,
            None,
        )?;
        let was_live = existing.as_ref().is_some_and(|e| e.is_live);
        let old_owner = if was_live {
            existing.as_ref().and_then(|e| e.owner_lock_hash.clone())
        } else {
            None
        };
        let identity = IdentityEntry {
            unread: None,
            standard: IdentityStandard::DidCkb,
            owner_lock_hash: Some(did.owner_lock_hash.clone()),
            name: None,
            is_live: true,
            created_at_block: existing
                .as_ref()
                .map(|e| e.created_at_block)
                .unwrap_or(block_number),
            created_at_tx: existing
                .as_ref()
                .map(|e| e.created_at_tx.clone())
                .unwrap_or_else(|| tx_hash.to_vec()),
            extra: IdentityExtra::DidCkb,
        };
        batch.put_identity(&did.did_id, &identity);
        state.put_identity(&did.did_id, identity);
        self.put_object_outpoint_rows(
            keys::ItemById::DidCkb,
            &did.did_id,
            tx_hash,
            output_index,
            batch,
            state,
        )?;
        batch.put_item_action(
            keys::ItemById::DidCkb,
            &did.did_id,
            tx_hash,
            output_index,
            item_action,
        );

        // Update identity collection aggregate
        let cid = &DID_CKB_SENTINEL_COLLECTION;
        let mut agg = state.get_identity_agg(self.store.as_ref(), cid)?;
        if agg.standard == IdentityStandard::default() && agg.total_count == 0 {
            agg.standard = IdentityStandard::DidCkb;
            agg.name = Some("did:ckb".to_string());
        }
        if existing.is_none() {
            // New identity — add to identity collection index
            batch.put_identity_by_collection(cid, &did.did_id);
            agg.total_count = agg.total_count.checked_add(1).ok_or_else(|| {
                anyhow::anyhow!(
                    "did:ckb identity total_count overflow: did_id=0x{}",
                    hex::encode(&did.did_id)
                )
            })?;
            agg.live_count = agg.live_count.checked_add(1).ok_or_else(|| {
                anyhow::anyhow!(
                    "did:ckb identity live_count overflow: did_id=0x{}",
                    hex::encode(&did.did_id)
                )
            })?;
        } else if !was_live {
            // Re-activate consumed identity
            agg.live_count = agg.live_count.checked_add(1).ok_or_else(|| {
                anyhow::anyhow!(
                    "did:ckb identity live_count overflow on reactivate: did_id=0x{}",
                    hex::encode(&did.did_id)
                )
            })?;
        }
        let owner_from = if was_live { old_owner.as_deref() } else { None };
        self.apply_identity_owner_transition(
            cid,
            IdentityOwnerKeyKind::LockHash32,
            owner_from,
            Some(did.owner_lock_hash.as_slice()),
            &mut agg,
            batch,
            state,
        )?;
        state.put_identity_agg(cid, agg, batch);
        Ok(item_action)
    }

    pub(crate) fn insert_spore_cell(
        &self,
        spore: &ParsedSporeCell,
        tx_hash: &[u8],
        output_index: i16,
        block_number: i64,
        timestamp_ms: i64,
        batch: &mut StoreBatch,
        state: &mut SporeBatchState,
    ) -> Result<()> {
        // A wrong-width cluster id would panic a key encoder without context or
        // truncate into another cluster's key range. No sync reaches this
        // refusal: both paths take the cluster id from the one read
        // (`protocol_cell::read_spore`, `SporeProtocolFacts.cluster_id:
        // Option<[u8; 32]>`), which refuses another width before either writer
        // sees the cell (re-sync round E, round 2, G5: the comment named
        // `parse_optional_fixed_protocol_id`, gone since round C). It guards a
        // `ParsedSporeCell` built outside that read: this writer's own tests.
        if let Some(cluster_id) = spore.cluster_id.as_deref() {
            if cluster_id.len() != 32 {
                bail!(
                    "invalid spore cluster_id length: tx=0x{}, output_index={}, spore_id=0x{}, expected=32, actual={}",
                    hex::encode(tx_hash),
                    output_index,
                    hex::encode(&spore.spore_id),
                    cluster_id.len()
                );
            }
        }

        let existing = state.get_spore(self.store.as_ref(), &spore.spore_id)?;
        if let Some(found) = existing
            .as_ref()
            .map(|entry| entry.standard)
            .filter(|standard| *standard != ObjectStandard::Spore)
        {
            return Err(spore_or_cluster_over_the_others_row(
                ObjectStandard::Spore,
                found,
                &spore.spore_id,
                block_number,
            ));
        }
        let was_live = existing.as_ref().is_some_and(|e| e.is_live);
        let consumed_in_same_tx = state
            .spores_consumed_in_tx
            .contains(&(spore.spore_id.clone(), tx_hash.to_vec()));
        let old_live_tier = if was_live {
            existing
                .as_ref()
                .map(Self::spore_media_tier)
                .unwrap_or(CompositionTier::Unknown)
        } else {
            CompositionTier::Unknown
        };
        let old_cluster = existing.as_ref().and_then(|e| e.collection_id.clone());
        let old_owner = if was_live {
            existing.as_ref().and_then(|e| e.owner_lock_hash.clone())
        } else {
            None
        };
        let new_cluster = spore.cluster_id.clone();
        let effective_cluster = new_cluster
            .clone()
            .or_else(|| Some(SOLE_SPORES_SENTINEL_COLLECTION.to_vec()));
        // Spore content/DNA is immutable. A transfer must retain the worker's
        // decoded dependencies instead of replacing them with an undecoded profile.
        let media_profile = if let Some(ObjectEntry {
            extra: ObjectExtra::Spore { media_profile, .. },
            ..
        }) = &existing
        {
            media_profile.clone()
        } else if let Some(precomputed) = &spore.media_profile {
            precomputed.clone()
        } else {
            let cluster_description = if let Some(cluster_id) = new_cluster.as_ref() {
                state
                    .get_spore(self.store.as_ref(), cluster_id)?
                    .and_then(|entry| {
                        if entry.standard == ObjectStandard::SporeCluster {
                            entry.description
                        } else {
                            None
                        }
                    })
            } else {
                None
            };
            analyze_spore_media_profile(
                &spore.content_type,
                &spore.content,
                cluster_description.as_deref(),
                false,
            )
        };
        let new_live_tier = media_profile.tier;
        let entry = ObjectEntry {
            unread: None,
            standard: ObjectStandard::Spore,
            collection_id: effective_cluster.clone(),
            token_id: None,
            owner_lock_hash: Some(spore.owner_lock_hash.clone()),
            name: None,
            description: None,
            is_live: true,
            created_at_block: existing
                .as_ref()
                .map(|e| e.created_at_block)
                .unwrap_or(block_number),
            created_at_tx: existing
                .as_ref()
                .map(|e| e.created_at_tx.clone())
                .unwrap_or_else(|| tx_hash.to_vec()),
            extra: ObjectExtra::Spore {
                content_type: spore.content_type.clone(),
                content_length: spore.content.len() as i64,
                media_profile,
            },
        };
        batch.put_spore(&spore.spore_id, &entry);
        state.put_spore(&spore.spore_id, entry);
        self.put_object_outpoint_rows(
            keys::ItemById::Spore,
            &spore.spore_id,
            tx_hash,
            output_index,
            batch,
            state,
        )?;

        if old_cluster != effective_cluster {
            if let Some(ref old_cluster_id) = old_cluster {
                batch.delete_spore_by_cluster(old_cluster_id, &spore.spore_id);

                if was_live {
                    let mut old_agg =
                        state.get_cluster_aggregate(self.store.as_ref(), old_cluster_id)?;
                    if old_agg.live_count <= 0 {
                        // The aggregate no longer counts a spore its rows
                        // say is live here: rebuild-required (B-7, F2).
                        return Err(anyhow::Error::new(
                            crate::lifecycle::RebuildRequiredError::new(format!(
                                "spore aggregate live_count underflow: cluster_id=0x{}, current={}, delta=-1, context=cluster move old cluster",
                                hex::encode(old_cluster_id),
                                old_agg.live_count
                            )),
                        ));
                    }
                    old_agg.live_count -= 1;
                    self.adjust_cluster_tier_count(
                        old_cluster_id,
                        &mut old_agg,
                        old_live_tier,
                        -1,
                        "cluster move old cluster",
                    )?;
                    self.apply_owner_transition(
                        old_cluster_id,
                        old_owner.as_deref(),
                        None,
                        &mut old_agg,
                        batch,
                        state,
                    )?;
                    state.put_cluster_aggregate(old_cluster_id, old_agg, batch);
                }
            }
        }

        // Write spore-by-cluster secondary index and update target cluster aggregates.
        if let Some(ref cluster_id) = effective_cluster {
            if !(was_live && old_cluster.as_ref() == Some(cluster_id)) {
                batch.put_spore_by_cluster(cluster_id, &spore.spore_id);
            }

            // Update cluster aggregate
            let mut agg = state.get_cluster_aggregate(self.store.as_ref(), cluster_id)?;

            if existing.is_none() {
                // New spore: increment counts
                agg.total_count = agg.total_count.checked_add(1).ok_or_else(|| {
                    anyhow::anyhow!(
                        "cluster total_count overflow while inserting spore: cluster_id=0x{}, spore_id=0x{}, current={}",
                        hex::encode(cluster_id),
                        hex::encode(&spore.spore_id),
                        agg.total_count
                    )
                })?;
                agg.live_count = agg.live_count.checked_add(1).ok_or_else(|| {
                    anyhow::anyhow!(
                        "cluster live_count overflow while inserting spore: cluster_id=0x{}, spore_id=0x{}, current={}",
                        hex::encode(cluster_id),
                        hex::encode(&spore.spore_id),
                        agg.live_count
                    )
                })?;
                self.adjust_cluster_tier_count(
                    cluster_id,
                    &mut agg,
                    new_live_tier,
                    1,
                    "insert new spore",
                )?;
            } else if !was_live || old_cluster.as_ref() != Some(cluster_id) {
                // Re-activate consumed spore or move a live spore to another cluster.
                agg.live_count = agg.live_count.checked_add(1).ok_or_else(|| {
                    anyhow::anyhow!(
                        "cluster live_count overflow while reactivating/moving spore: cluster_id=0x{}, spore_id=0x{}, current={}",
                        hex::encode(cluster_id),
                        hex::encode(&spore.spore_id),
                        agg.live_count
                    )
                })?;
                self.adjust_cluster_tier_count(
                    cluster_id,
                    &mut agg,
                    new_live_tier,
                    1,
                    "reactivate or move spore",
                )?;
                // A Spore created again by the transaction that consumed it
                // is a transfer, as the bulk sync counts it
                // (`ObjectOwner::insert_spore`, `if consumed_in_same_tx`). A
                // transaction's inputs are consumed before its outputs are
                // inserted, so a Spore moved by one transaction lands in
                // this branch, never in the still-live one below: its
                // transfer was never counted while only that one counted
                // (lane "rvom harvest", K1).
                if consumed_in_same_tx {
                    self.count_spore_hourly_transfer(
                        cluster_id,
                        &spore.spore_id,
                        block_number,
                        timestamp_ms,
                        state,
                    )?;
                }
            } else {
                // Re-insert (transfer) — increment hourly bucket for 24h tracking
                self.count_spore_hourly_transfer(
                    cluster_id,
                    &spore.spore_id,
                    block_number,
                    timestamp_ms,
                    state,
                )?;
                if old_live_tier != new_live_tier {
                    self.adjust_cluster_tier_count(
                        cluster_id,
                        &mut agg,
                        old_live_tier,
                        -1,
                        "in-place spore media tier update",
                    )?;
                    self.adjust_cluster_tier_count(
                        cluster_id,
                        &mut agg,
                        new_live_tier,
                        1,
                        "in-place spore media tier update",
                    )?;
                }
            }

            let owner_from = if was_live && old_cluster.as_ref() == Some(cluster_id) {
                old_owner.as_deref()
            } else {
                None
            };
            self.apply_owner_transition(
                cluster_id,
                owner_from,
                Some(spore.owner_lock_hash.as_slice()),
                &mut agg,
                batch,
                state,
            )?;
            state.put_cluster_aggregate(cluster_id, agg, batch);
        }

        Ok(())
    }

    /// One hourly transfer of `cluster_id` (the Spore's cluster, or the
    /// sole-Spores sentinel) in the hour of `timestamp_ms`, journaled in the
    /// block's scope. Domain store (`stats_spore`).
    fn count_spore_hourly_transfer(
        &self,
        cluster_id: &[u8],
        spore_id: &[u8],
        block_number: i64,
        timestamp_ms: i64,
        state: &mut SporeBatchState,
    ) -> Result<()> {
        let hour_bucket = ckbadger_common::stats_bucket::stats_hour_index(timestamp_ms)?;
        let key = ckbadger_store::keys::encode_spore_hourly_key(cluster_id, hour_bucket);
        state
            .stats
            .mutate_hourly(self.store.as_ref(), block_number, &key, 1, &|| {
                format!(
                    "spore_hourly cluster_id=0x{} hour_bucket={} block={} spore_id=0x{}",
                    hex::encode(cluster_id),
                    hour_bucket,
                    block_number,
                    hex::encode(spore_id)
                )
            })
    }

    /// Insert a `.bit Cell` (live sync path). Returns the item's action it
    /// records on the out point, which the transaction's `.bit Cell`
    /// collection activity row takes (`IdentityTxItems::record_created`).
    pub(crate) fn insert_bit_cell(
        &self,
        bit_cell: &ParsedBitCell,
        tx_hash: &[u8],
        output_index: i16,
        block_number: i64,
        batch: &mut StoreBatch,
        state: &mut SporeBatchState,
    ) -> Result<ckbadger_store::AssetAction> {
        let identity_id = bit_cell.identity_id.as_slice();
        // The `.bit Cell` row of the id (`identity_data` under (BitCell, id)):
        // another standard's item of the same id bytes is another row.
        let existing =
            state.get_identity(self.store.as_ref(), IdentityStandard::BitCell, identity_id)?;

        let consumed = state
            .consumed_for_actions
            .get(&(
                IdentityStandard::BitCell,
                identity_id.to_vec(),
                tx_hash.to_vec(),
            ))
            .copied();
        let previous =
            IdentityActionState::for_output(consumed, existing.as_ref()).with_context(|| {
                format!(
                    "identity action snapshot: item=0x{} block={block_number} tx=0x{}",
                    hex::encode(identity_id),
                    hex::encode(tx_hash)
                )
            })?;
        let item_action = super::dotbit::classify_identity_output_action(
            previous.as_ref(),
            &bit_cell.owner_lock_hash,
            Some(bit_cell.expired_at),
        )?;
        let was_live = existing.as_ref().is_some_and(|entry| entry.is_live);
        let old_owner = if was_live {
            existing
                .as_ref()
                .and_then(|entry| entry.owner_lock_hash.clone())
        } else {
            None
        };
        let identity = IdentityEntry {
            unread: None,
            standard: IdentityStandard::BitCell,
            owner_lock_hash: Some(bit_cell.owner_lock_hash.clone()),
            name: Some(bit_cell.account.clone()),
            is_live: true,
            created_at_block: existing
                .as_ref()
                .map(|entry| entry.created_at_block)
                .unwrap_or(block_number),
            created_at_tx: existing
                .as_ref()
                .map(|entry| entry.created_at_tx.clone())
                .unwrap_or_else(|| tx_hash.to_vec()),
            extra: IdentityExtra::BitCell {
                account_id: bit_cell.account_id.clone(),
                expired_at: bit_cell.expired_at,
            },
        };
        batch.put_identity(identity_id, &identity);
        state.bit_cell_transitions.push(IdentityTransition {
            block: block_number,
            identity_id: identity_id.to_vec(),
            old: existing.clone(),
            new: identity.clone(),
        });
        state.put_identity(identity_id, identity);
        self.put_object_outpoint_rows(
            keys::ItemById::BitCell,
            identity_id,
            tx_hash,
            output_index,
            batch,
            state,
        )?;
        batch.put_item_action(
            keys::ItemById::BitCell,
            identity_id,
            tx_hash,
            output_index,
            item_action,
        );

        let collection_id = &BIT_CELL_SENTINEL_COLLECTION;
        let mut aggregate = state.get_identity_agg(self.store.as_ref(), collection_id)?;
        if aggregate.standard == IdentityStandard::default() && aggregate.total_count == 0 {
            aggregate.standard = IdentityStandard::BitCell;
            aggregate.name = Some(".bit Cell".to_string());
        }
        if existing.is_none() {
            batch.put_identity_by_collection(collection_id, identity_id);
            aggregate.total_count = aggregate.total_count.checked_add(1).ok_or_else(|| {
                anyhow::anyhow!(
                    ".bit Cell identity total_count overflow: identity_id=0x{}",
                    hex::encode(identity_id)
                )
            })?;
            aggregate.live_count = aggregate.live_count.checked_add(1).ok_or_else(|| {
                anyhow::anyhow!(
                    ".bit Cell identity live_count overflow: identity_id=0x{}",
                    hex::encode(identity_id)
                )
            })?;
        } else if !was_live {
            aggregate.live_count = aggregate.live_count.checked_add(1).ok_or_else(|| {
                anyhow::anyhow!(
                    ".bit Cell identity live_count overflow on reactivate: identity_id=0x{}",
                    hex::encode(identity_id)
                )
            })?;
        }
        self.apply_identity_owner_transition(
            collection_id,
            IdentityOwnerKeyKind::LockHash32,
            if was_live { old_owner.as_deref() } else { None },
            Some(bit_cell.owner_lock_hash.as_slice()),
            &mut aggregate,
            batch,
            state,
        )?;
        state.put_identity_agg(collection_id, aggregate, batch);
        Ok(item_action)
    }

    /// Freeze a Spore or a Cluster (the freeze rule,
    /// `protocol_cell::freezes`): its row gets the unread mark and nothing
    /// else changes; a Spore's cluster aggregate, where one exists, counts it
    /// unread. The row must exist: the consume pass resolved its id from it.
    pub(crate) fn freeze_spore_object(
        &self,
        id: &[u8],
        mark: ckbadger_store::UnreadMark,
        batch: &mut StoreBatch,
        state: &mut SporeBatchState,
    ) -> Result<()> {
        let mut entry = state.get_spore(self.store.as_ref(), id)?.ok_or_else(|| {
            anyhow::anyhow!(
                "frozen Spore or Cluster 0x{} has no row: block={} tx_index={}",
                hex::encode(id),
                mark.block_number,
                mark.tx_index
            )
        })?;
        let (mark, first) = ckbadger_store::UnreadMark::after_freeze(entry.unread, mark)?;
        entry.unread = Some(mark);
        let cluster = (entry.standard == ObjectStandard::Spore && first)
            .then(|| entry.collection_id.clone())
            .flatten();
        batch.put_spore(id, &entry);
        state.put_spore(id, entry);
        if let Some(cluster) = cluster {
            if let Some(mut agg) =
                state.existing_cluster_aggregate(self.store.as_ref(), &cluster)?
            {
                agg.unread_count = super::checked_unread_inc(agg.unread_count, id)?;
                state.put_cluster_aggregate(&cluster, agg, batch);
            }
        }
        Ok(())
    }

    /// The row of a Spore or a Cluster when it is frozen (store layout 15:
    /// it carries the unread mark), else `None`.
    pub(crate) fn frozen_spore_object(
        &self,
        id: &[u8],
        state: &mut SporeBatchState,
    ) -> Result<Option<ObjectEntry>> {
        Ok(state
            .get_spore(self.store.as_ref(), id)?
            .filter(|entry| entry.unread.is_some()))
    }

    /// The row of a did:ckb item, a `.bit Cell` or a `.cell` name when it is
    /// frozen, else `None`.
    pub(crate) fn frozen_identity_row(
        &self,
        standard: IdentityStandard,
        id: &[u8],
        state: &mut SporeBatchState,
    ) -> Result<Option<IdentityEntry>> {
        Ok(state
            .get_identity(self.store.as_ref(), standard, id)?
            .filter(|entry| entry.unread.is_some()))
    }

    /// The late consume of a frozen Spore or Cluster read again (store
    /// layout 15, the way back): the ordinary consume of its row (what
    /// consuming its frozen cell would have done), its cluster's unread count
    /// back where its freeze counted it. Nothing when the row is not frozen.
    /// `with_consumed_side`: whether the transaction has a consumed side of
    /// the item: the frozen state (`protocol_cell::reads_back_with_consumed_side`)
    /// or a readable cell of it that it consumes; when it has none, the
    /// consume's record that this transaction consumed the Spore (which makes
    /// its insert a transfer) is taken back. The item dailies' debit is
    /// `batch::consumed_item_dailies`'s.
    pub(crate) fn late_consume_frozen_spore_object(
        &self,
        id: &[u8],
        with_consumed_side: bool,
        block_number: i64,
        tx_hash: &[u8],
        batch: &mut StoreBatch,
        state: &mut SporeBatchState,
    ) -> Result<()> {
        let Some(entry) = self.frozen_spore_object(id, state)? else {
            return Ok(());
        };
        match entry.standard {
            ObjectStandard::Spore => {
                let cluster = self.consume_spore(None, id, block_number, tx_hash, batch, state)?;
                if !with_consumed_side {
                    state
                        .spores_consumed_in_tx
                        .remove(&(id.to_vec(), tx_hash.to_vec()));
                }
                if let Some(cluster) = cluster {
                    if let Some(mut agg) =
                        state.existing_cluster_aggregate(self.store.as_ref(), &cluster)?
                    {
                        agg.unread_count = super::checked_unread_dec(agg.unread_count, id)?;
                        state.put_cluster_aggregate(&cluster, agg, batch);
                    }
                }
            }
            ObjectStandard::SporeCluster => {
                if !self.consume_spore_cluster(id, block_number, tx_hash, batch, state)? {
                    bail!(
                        "a frozen Cluster's row vanished at its late consume: 0x{}",
                        hex::encode(id)
                    );
                }
            }
            other => bail!(
                "a Spore or Cluster row of the {other:?} standard: 0x{}",
                hex::encode(id)
            ),
        }
        Ok(())
    }

    /// [`Self::late_consume_frozen_spore_object`] for a did:ckb item, a
    /// `.bit Cell` or a `.cell` name: the ordinary consume of its row, its
    /// standard's unread count back; without a consumed side of the item
    /// (the frozen state's or a readable cell's), the record that this
    /// transaction consumed it (its insert's action starts from the consumed
    /// state) is taken back.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn late_consume_frozen_identity(
        &self,
        standard: IdentityStandard,
        id: &[u8],
        with_consumed_side: bool,
        block_number: i64,
        tx_hash: &[u8],
        batch: &mut StoreBatch,
        state: &mut SporeBatchState,
    ) -> Result<()> {
        let Some(frozen) = self.frozen_identity_row(standard, id, state)? else {
            return Ok(());
        };
        match standard {
            IdentityStandard::DotCell => {
                let id20: [u8; 20] = id.try_into().map_err(|_| {
                    anyhow::anyhow!("a .cell name id is 20 bytes: 0x{}", hex::encode(id))
                })?;
                self.consume_dotcell_name(&id20, batch, state)?;
            }
            // A frozen row that is not live: a readable cell of the item, a
            // second live cell of its id, was consumed since the freeze (lane
            // "protocol drift", S). Consuming the row again changes nothing,
            // and that cell's consume left this transaction's consumed side
            // where it was this transaction's; the bulk sync's consume of the
            // row is the same no-op (`ObjectOwner::consume_did`,
            // `consume_bit_cell`).
            IdentityStandard::BitCell | IdentityStandard::DidCkb if !frozen.is_live => {}
            IdentityStandard::BitCell | IdentityStandard::DidCkb => {
                self.consume_spore(Some(standard), id, block_number, tx_hash, batch, state)?;
                if !with_consumed_side {
                    state
                        .consumed_for_actions
                        .remove(&(standard, id.to_vec(), tx_hash.to_vec()));
                }
            }
            IdentityStandard::DotBit => bail!(
                "a .bit account's late consume is the .bit writer's: 0x{}",
                hex::encode(id)
            ),
        }
        let cid = standard.sentinel_collection_id();
        let mut agg = state.get_identity_agg(self.store.as_ref(), cid)?;
        agg.unread_count = super::checked_unread_dec(agg.unread_count, id)?;
        state.put_identity_agg(cid, agg, batch);
        Ok(())
    }

    /// Freeze a did:ckb item, a `.bit Cell` or a `.cell` name (the freeze
    /// rule): its row gets the unread mark and its standard's collection
    /// aggregate counts it unread; nothing else changes.
    pub(crate) fn freeze_identity(
        &self,
        standard: IdentityStandard,
        id: &[u8],
        mark: ckbadger_store::UnreadMark,
        batch: &mut StoreBatch,
        state: &mut SporeBatchState,
    ) -> Result<()> {
        let mut entry = state
            .get_identity(self.store.as_ref(), standard, id)?
            .ok_or_else(|| super::dotbit::missing_identity_at_consume(standard, id))?;
        let (mark, first) = ckbadger_store::UnreadMark::after_freeze(entry.unread, mark)?;
        entry.unread = Some(mark);
        batch.put_identity(id, &entry);
        state.put_identity(id, entry);
        if !first {
            return Ok(());
        }
        let cid = standard.sentinel_collection_id();
        let mut agg = state.get_identity_agg(self.store.as_ref(), cid)?;
        agg.unread_count = super::checked_unread_inc(agg.unread_count, id)?;
        state.put_identity_agg(cid, agg, batch);
        Ok(())
    }

    /// Consume a Spore, or a did:ckb or `.bit Cell` identity.
    ///
    /// `identity` is the identity standard the consumed cell's type script
    /// names (did:ckb, `.bit Cell`), `None` for a Spore: the row consumed is
    /// that standard's item of the id (`identity_data` is keyed by the
    /// standard and the id), never another standard's or a Spore of the same
    /// id bytes.
    ///
    /// For an identity: marks it consumed in the identity store and returns
    /// `None` (identities have no collection hierarchy); a standard with no
    /// row of the id is [`super::dotbit::missing_identity_at_consume`] (the
    /// caller names the cell). An identity whose row is already not live is a
    /// chain shape: two live cells of one id, each spent (store layout 15,
    /// lane "protocol drift", S). Only the did:ckb and `.bit Cell` contracts
    /// forbid it, and both are referenced by a Type ID whose code cell's lock
    /// is a key's (secp256k1 or multisig, read on both networks' nodes
    /// 2026-12-06): their binary can be replaced, so their rule is no
    /// invariant of ours (the protocol-drift plan, section 0, rule 3). As the
    /// m-NFT class and token's consume (`super::mnft`), consuming it changes
    /// nothing of the row or of what the row's state counts; it records what
    /// the bulk sync records for every consumed identity cell, the row's state
    /// for the action of the item's re-creation by this transaction.
    ///
    /// For a Spore: returns the row's `collection_id`, its cluster or, for a
    /// Spore in no cluster, the Sole Spores sentinel; `None` is a row with no
    /// collection, which no writer writes (the caller then records no
    /// activity, where the bulk sync stops: "live spore missing collection_id
    /// during consume"). A Spore with no row of the id is
    /// [`missing_spore_at_consume`], one of another standard
    /// [`spore_id_of_another_standard`] (the caller names the cell), one
    /// already consumed "spore already consumed": the Spore binaries are
    /// referenced by a data hash and their source refuses two live cells of
    /// one id (`ObjectOwner::consume_spore` quotes the lines), so only the
    /// store contradicting itself reaches it.
    pub(crate) fn consume_spore(
        &self,
        identity: Option<IdentityStandard>,
        spore_id: &[u8],
        block_number: i64,
        tx_hash: &[u8],
        batch: &mut StoreBatch,
        state: &mut SporeBatchState,
    ) -> Result<Option<Vec<u8>>> {
        if let Some(standard) = identity {
            let Some(mut identity) = state.get_identity(self.store.as_ref(), standard, spore_id)?
            else {
                return Err(super::dotbit::missing_identity_at_consume(
                    standard, spore_id,
                ));
            };
            if !identity.is_live {
                state.consumed_for_actions.insert(
                    (standard, spore_id.to_vec(), tx_hash.to_vec()),
                    IdentityActionState::from_entry(&identity).with_context(|| {
                        format!(
                            "identity action snapshot: item=0x{} block={block_number} tx=0x{}",
                            hex::encode(spore_id),
                            hex::encode(tx_hash)
                        )
                    })?,
                );
                return Ok(None);
            }
            state.consumed_for_actions.insert(
                (standard, spore_id.to_vec(), tx_hash.to_vec()),
                IdentityActionState::from_entry(&identity).with_context(|| {
                    format!(
                        "identity action snapshot: item=0x{} block={block_number} tx=0x{}",
                        hex::encode(spore_id),
                        hex::encode(tx_hash)
                    )
                })?,
            );
            let old_owner = identity.owner_lock_hash.clone();
            let identity_standard = identity.standard;
            let before = identity.clone();
            identity.is_live = false;
            identity.owner_lock_hash = None;
            batch.put_identity(spore_id, &identity);
            if identity_standard == IdentityStandard::BitCell {
                state.bit_cell_transitions.push(IdentityTransition {
                    block: block_number,
                    identity_id: spore_id.to_vec(),
                    old: Some(before),
                    new: identity.clone(),
                });
            }
            state.put_identity(spore_id, identity);

            // Update the aggregate belonging to the stored identity standard.
            let cid = identity_standard.sentinel_collection_id();
            let mut agg = state.get_identity_agg(self.store.as_ref(), cid)?;
            if agg.live_count <= 0 {
                // The aggregate no longer counts an identity its rows say is
                // live: rebuild-required (Lane B carry-over, like B-7 F2).
                return Err(anyhow::Error::new(
                    crate::lifecycle::RebuildRequiredError::new(format!(
                        "identity live_count underflow on consume: standard={}, identity_id=0x{}, current={}, delta=-1, block={}, tx=0x{}",
                        identity_standard.as_str(),
                        hex::encode(spore_id),
                        agg.live_count,
                        block_number,
                        hex::encode(tx_hash)
                    )),
                ));
            }
            agg.live_count -= 1;
            self.apply_identity_owner_transition(
                cid,
                IdentityOwnerKeyKind::LockHash32,
                old_owner.as_deref(),
                None,
                &mut agg,
                batch,
                state,
            )?;
            state.put_identity_agg(cid, agg, batch);
            return Ok(None);
        }

        // Check object store (regular spore). A consumed Spore's entry is a
        // live Spore's (`ObjectOwner::consume_spore` quotes the Spore
        // contract's lines: one Type ID, one live cell): the refusal below is
        // the store contradicting itself.
        if let Some(mut entry) = state.get_spore(self.store.as_ref(), spore_id)? {
            // The bulk sync's check, one function (re-sync round E, round 4,
            // J5): a Cluster's entry under a Spore's id is refused.
            if entry.standard != ObjectStandard::Spore {
                return Err(spore_id_of_another_standard(entry.standard, spore_id));
            }
            if !entry.is_live {
                bail!(
                    "consume_spore: spore already consumed: spore_id=0x{}",
                    hex::encode(spore_id)
                );
            }

            let old_owner = entry.owner_lock_hash.clone();
            let cluster_id = entry.collection_id.clone();
            let old_tier = Self::spore_media_tier(&entry);

            entry.is_live = false;
            entry.owner_lock_hash = None;
            batch.put_spore(spore_id, &entry);
            state.put_spore(spore_id, entry);
            state
                .spores_consumed_in_tx
                .insert((spore_id.to_vec(), tx_hash.to_vec()));

            // Update cluster aggregate
            if let Some(ref cid) = cluster_id {
                let mut agg = state.get_cluster_aggregate(self.store.as_ref(), cid)?;
                if agg.live_count <= 0 {
                    // The aggregate no longer counts a spore its rows say is
                    // live here: rebuild-required (B-7, F2).
                    return Err(anyhow::Error::new(
                        crate::lifecycle::RebuildRequiredError::new(format!(
                            "spore aggregate live_count underflow: cluster_id=0x{}, current={}, delta=-1, context=consume spore",
                            hex::encode(cid),
                            agg.live_count
                        )),
                    ));
                }
                agg.live_count -= 1;
                self.adjust_cluster_tier_count(cid, &mut agg, old_tier, -1, "consume spore")?;
                self.apply_owner_transition(
                    cid,
                    old_owner.as_deref(),
                    None,
                    &mut agg,
                    batch,
                    state,
                )?;
                state.put_cluster_aggregate(cid, agg, batch);
            }
            return Ok(cluster_id);
        }
        Err(missing_spore_at_consume(spore_id))
    }

    pub fn update_spore_type_index_batch(
        &self,
        changes: &HashMap<Vec<u8>, SporeTypeIndex>,
        batch: &mut StoreBatch,
    ) -> Result<()> {
        for (type_script_hash, index) in changes {
            batch.put_spore_type_index(type_script_hash, index);
        }
        Ok(())
    }

    /// Per-block Spore daily capacity/knowledge deltas.
    ///
    /// Every mutation goes through the batch overlay, which records the value
    /// as of the end of the previous block the first time a given block touches
    /// a given key. Its block journal entry is what restores these rows
    /// after a shallow fork.
    pub fn update_spore_daily_deltas_batch(
        &self,
        changes: &EntityDailyChanges<EntityDateKey>,
        overlay: &mut EntityStatsOverlay,
    ) -> Result<()> {
        // One `multi_get` for every key this family touches, instead of a point
        // read per key inside the loop. The overlay keeps whatever a previous
        // writer already computed, so warming it can never resurrect a stale
        // pre-batch value (`prefetch_never_overwrites_a_value_the_batch_computed`).
        let mut prefetch_keys: Vec<Vec<u8>> = Vec::new();
        for (_, map) in changes.by_block() {
            for (key_parts, (capacity_delta, knowledge_delta)) in map {
                if *capacity_delta == 0 && *knowledge_delta == 0 {
                    continue;
                }
                let (spore_id, date_yyyymmdd) = key_parts;
                prefetch_keys.push(keys::encode_spore_daily_key(spore_id, *date_yyyymmdd).to_vec());
            }
        }
        prefetch_keys.sort_unstable();
        prefetch_keys.dedup();
        overlay.prefetch(self.store.as_ref(), &prefetch_keys)?;

        for (block, map) in changes.by_block() {
            for (key_parts, (capacity_delta, knowledge_delta)) in map {
                if *capacity_delta == 0 && *knowledge_delta == 0 {
                    continue;
                }
                let (spore_id, date_yyyymmdd) = key_parts;
                let key = keys::encode_spore_daily_key(spore_id, *date_yyyymmdd).to_vec();
                let ctx = || {
                    format!(
                        "spore_daily spore_id=0x{} date={}",
                        hex::encode(spore_id),
                        date_yyyymmdd
                    )
                };
                let prev = overlay.current(self.store.as_ref(), &key)?;
                let next =
                    apply_daily_pair(prev.as_deref(), *capacity_delta, *knowledge_delta, &ctx)?;
                overlay.mutate(*block, &key, next)?;
            }
        }
        Ok(())
    }

    /// Test-only adapter: run a flat `(entity, delta)` map through the real
    /// per-block writer as a single block, then stage the overlay.
    ///
    /// The value semantics these callers assert (accumulate, delete on net
    /// zero, fail on a corrupt existing row) are unchanged by Task 2.3; the
    /// per-block journal semantics are covered by `entity_stats`' own unit tests
    /// and by `tests/entity_stats_rollback.rs`.
    #[cfg(test)]
    pub(crate) fn update_spore_daily_deltas_batch_flat_for_test(
        &self,
        changes: &HashMap<(Vec<u8>, u32), (i128, i128)>,
        batch: &mut StoreBatch,
    ) -> Result<()> {
        let mut by_block = EntityDailyChanges::new();
        for (key, (capacity_delta, knowledge_delta)) in changes {
            by_block.add(1, key.clone(), *capacity_delta, *knowledge_delta)?;
        }
        let mut overlay = EntityStatsOverlay::standalone(self.store())?;
        self.update_spore_daily_deltas_batch(&by_block, &mut overlay)?;
        overlay.stage_final(batch)
    }

    /// Per-block cluster daily capacity/knowledge deltas.
    ///
    /// Every mutation goes through the batch overlay, which records the value
    /// as of the end of the previous block the first time a given block touches
    /// a given key. Its block journal entry is what restores these rows
    /// after a shallow fork.
    pub fn update_cluster_daily_deltas_batch(
        &self,
        changes: &EntityDailyChanges<EntityDateKey>,
        overlay: &mut EntityStatsOverlay,
    ) -> Result<()> {
        // One `multi_get` for every key this family touches, instead of a point
        // read per key inside the loop. The overlay keeps whatever a previous
        // writer already computed, so warming it can never resurrect a stale
        // pre-batch value (`prefetch_never_overwrites_a_value_the_batch_computed`).
        let mut prefetch_keys: Vec<Vec<u8>> = Vec::new();
        for (_, map) in changes.by_block() {
            for (key_parts, (capacity_delta, knowledge_delta)) in map {
                if *capacity_delta == 0 && *knowledge_delta == 0 {
                    continue;
                }
                let (cluster_id, date_yyyymmdd) = key_parts;
                prefetch_keys
                    .push(keys::encode_cluster_daily_key(cluster_id, *date_yyyymmdd).to_vec());
            }
        }
        prefetch_keys.sort_unstable();
        prefetch_keys.dedup();
        overlay.prefetch(self.store.as_ref(), &prefetch_keys)?;

        for (block, map) in changes.by_block() {
            for (key_parts, (capacity_delta, knowledge_delta)) in map {
                if *capacity_delta == 0 && *knowledge_delta == 0 {
                    continue;
                }
                let (cluster_id, date_yyyymmdd) = key_parts;
                let key = keys::encode_cluster_daily_key(cluster_id, *date_yyyymmdd).to_vec();
                let ctx = || {
                    format!(
                        "cluster_daily cluster_id=0x{} date={}",
                        hex::encode(cluster_id),
                        date_yyyymmdd
                    )
                };
                let prev = overlay.current(self.store.as_ref(), &key)?;
                let next =
                    apply_daily_pair(prev.as_deref(), *capacity_delta, *knowledge_delta, &ctx)?;
                overlay.mutate(*block, &key, next)?;
            }
        }
        Ok(())
    }

    /// Test-only adapter: run a flat `(entity, delta)` map through the real
    /// per-block writer as a single block, then stage the overlay.
    ///
    /// The value semantics these callers assert (accumulate, delete on net
    /// zero, fail on a corrupt existing row) are unchanged by Task 2.3; the
    /// per-block journal semantics are covered by `entity_stats`' own unit tests
    /// and by `tests/entity_stats_rollback.rs`.
    #[cfg(test)]
    pub(crate) fn update_cluster_daily_deltas_batch_flat_for_test(
        &self,
        changes: &HashMap<(Vec<u8>, u32), (i128, i128)>,
        batch: &mut StoreBatch,
    ) -> Result<()> {
        let mut by_block = EntityDailyChanges::new();
        for (key, (capacity_delta, knowledge_delta)) in changes {
            by_block.add(1, key.clone(), *capacity_delta, *knowledge_delta)?;
        }
        let mut overlay = EntityStatsOverlay::standalone(self.store())?;
        self.update_cluster_daily_deltas_batch(&by_block, &mut overlay)?;
        overlay.stage_final(batch)
    }

    /// Apply cumulative capacity deltas from cluster_daily_changes to cluster aggregates.
    /// Called after spore insert/consume so the aggregate cache is warm.
    pub(crate) fn apply_cluster_capacity_deltas(
        &self,
        changes: &HashMap<(Vec<u8>, u32), (i128, i128)>,
        batch: &mut StoreBatch,
        state: &mut SporeBatchState,
    ) -> Result<()> {
        let mut per_cluster: HashMap<Vec<u8>, (i128, i128)> = HashMap::new();
        for ((cluster_id, _date), (cap, know)) in changes {
            let e = per_cluster.entry(cluster_id.clone()).or_insert((0, 0));
            e.0 += cap;
            e.1 += know;
        }
        for (cluster_id, (cap_delta, know_delta)) in &per_cluster {
            let mut agg = state.get_cluster_aggregate(self.store.as_ref(), cluster_id)?;
            agg.owned_capacity += cap_delta;
            agg.owned_knowledge += know_delta;
            state.put_cluster_aggregate(cluster_id, agg, batch);
        }
        Ok(())
    }

    pub fn get_spore_id_by_outpoint(
        &self,
        tx_hash: &[u8],
        output_index: i16,
    ) -> Result<Option<Vec<u8>>> {
        self.store.get_spore_id_by_outpoint(tx_hash, output_index)
    }

    /// Batch lookup: find spore_ids for multiple outpoints using persisted outpoint index.
    pub fn get_spore_ids_by_outpoints_batch(
        &self,
        tx_hashes: &[Vec<u8>],
        output_indices: &[i16],
    ) -> Result<Vec<(Vec<u8>, i16, Vec<u8>)>> {
        let outpoints: Vec<(&[u8], i16)> = tx_hashes
            .iter()
            .zip(output_indices.iter())
            .map(|(hash, idx)| (hash.as_slice(), *idx))
            .collect();
        self.store.get_spore_ids_by_outpoints_batch(&outpoints)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::writer::BatchWriter;
    use ckbadger_store::store::CkbadgerStore;
    use std::sync::Arc;

    fn make_spore_entry(cluster_id: &[u8], owner_lock: &[u8]) -> ObjectEntry {
        ObjectEntry {
            unread: None,
            standard: ObjectStandard::Spore,
            collection_id: Some(cluster_id.to_vec()),
            token_id: None,
            owner_lock_hash: Some(owner_lock.to_vec()),
            name: None,
            description: None,
            is_live: true,
            created_at_block: 1,
            created_at_tx: vec![0xAA; 32],
            extra: ObjectExtra::Spore {
                content_type: "image/png".to_string(),
                content_length: 4,
                media_profile: SporeMediaProfile {
                    tier: CompositionTier::PureCkb,
                    sources: Vec::new(),
                    issues: Vec::new(),
                },
            },
        }
    }

    fn make_parsed_spore(spore_id: &[u8], cluster_id: &[u8], owner_lock: &[u8]) -> ParsedSporeCell {
        ParsedSporeCell {
            spore_id: spore_id.to_vec(),
            type_script_hash: vec![0x99; 32],
            content_type: "image/png".to_string(),
            content: vec![0x89, 0x50, 0x4e, 0x47],
            cluster_id: Some(cluster_id.to_vec()),
            owner_lock_hash: owner_lock.to_vec(),
            media_profile: None,
        }
    }

    fn make_parsed_spore_no_cluster(spore_id: &[u8], owner_lock: &[u8]) -> ParsedSporeCell {
        ParsedSporeCell {
            spore_id: spore_id.to_vec(),
            type_script_hash: vec![0x99; 32],
            content_type: "image/png".to_string(),
            content: vec![0x89, 0x50, 0x4e, 0x47],
            cluster_id: None,
            owner_lock_hash: owner_lock.to_vec(),
            media_profile: None,
        }
    }

    fn make_parsed_did(did_id: &[u8], owner_lock: &[u8]) -> ParsedDidCkbCell {
        ParsedDidCkbCell {
            did_id: did_id.to_vec(),
            owner_lock_hash: owner_lock.to_vec(),
        }
    }

    /// The outpoint reverse index must not outlive the rows it describes.
    ///
    /// `CF_STATS_SPORE`'s outpoint rows are written by four protocols and read
    /// by every per-item lifecycle feed and by the DOB decoder. A rolled-back
    /// mint's rows and a rolled-back TRANSFER of a surviving item are both
    /// exact only because every row is journaled with its previous value in
    /// the writing block's scope.
    mod outpoint_rollback {
        use super::*;

        fn header(number: i64) -> ckbadger_store::types::CachedBlockHeader {
            ckbadger_store::types::CachedBlockHeader {
                hash: vec![number as u8; 32],
                timestamp: 1_700_000_000_000 + number * 1000,
                epoch_number: 40,
                epoch_index: 0,
                epoch_length: 1800,
                dao: vec![0u8; 32],
                transactions_count: 1,
                uncles_count: 0,
                proposals_count: 0,
                compact_target: 0x1a08a97e,
                miner_lock_hash: None,
                cycles: None,
                chain_time_ms: 1_700_000_000_000 + number * 1000,
            }
        }

        fn store_with_headers() -> (Arc<CkbadgerStore>, BatchWriter, tempfile::TempDir) {
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let writer = BatchWriter::new(store.clone(), store.clone());
            // Each header in its block's journaled scope, as the live writer
            // commits it.
            ckbadger_store::commit_journaled(writer.store(), |batch| {
                for number in 198..=202i64 {
                    batch.at(number).put_block_header(number, &header(number));
                }
            })
            .unwrap();
            (store, writer, dir)
        }

        fn new_state(writer: &BatchWriter) -> SporeBatchState {
            writer.new_spore_batch_state(
                SharedEntityStatsOverlay::standalone(writer.store()).unwrap(),
            )
        }

        /// One live block through the writer functions: every write in the
        /// block's journaled scope.
        fn journaled_block(
            writer: &BatchWriter,
            block: i64,
            write: impl FnOnce(&mut StoreBatch, &mut SporeBatchState) -> Result<()>,
        ) {
            ckbadger_store::commit_journaled_block(writer.store(), block, |batch| {
                let mut state = new_state(writer);
                write(batch, &mut state).unwrap();
            })
            .unwrap();
        }

        /// The production rollback (the block journal).
        fn rollback_to(store: &Arc<CkbadgerStore>, block: i64) {
            store.rollback_to_block(block).unwrap();
        }

        fn assert_no_outpoint_rows(
            store: &Arc<CkbadgerStore>,
            writer: &BatchWriter,
            item: keys::ItemById,
            id: &[u8],
            tx_hash: &[u8],
            what: &str,
        ) {
            assert_eq!(
                store.list_item_outpoints_by_id(item, id).unwrap(),
                Vec::new(),
                "{what}: a rolled-back item must leave no by_id reverse-index row"
            );
            assert_eq!(
                writer.get_spore_id_by_outpoint(tx_hash, 0).unwrap(),
                None,
                "{what}: nor a forward outpoint row"
            );
        }

        #[test]
        fn rolled_back_did_ckb_registration_leaves_no_outpoint_rows() {
            let (store, writer, _dir) = store_with_headers();
            let did_id = vec![0xB7u8; 32];
            let tx_hash = vec![0x91u8; 32];

            journaled_block(&writer, 200, |batch, state| {
                writer
                    .insert_did_ckb_cell(
                        &make_parsed_did(&did_id, &[0x31; 32]),
                        &tx_hash,
                        0,
                        200,
                        batch,
                        state,
                    )
                    .unwrap();
                Ok(())
            });
            assert_eq!(
                store
                    .list_item_outpoints_by_id(keys::ItemById::DidCkb, &did_id)
                    .unwrap(),
                vec![(tx_hash.clone(), 0i16)]
            );

            rollback_to(&store, 199);
            assert!(store
                .get_identity(IdentityStandard::DidCkb, &did_id)
                .unwrap()
                .is_none());
            assert_no_outpoint_rows(
                &store,
                &writer,
                keys::ItemById::DidCkb,
                &did_id,
                &tx_hash,
                "did:ckb",
            );
        }

        #[test]
        fn rolled_back_bit_cell_registration_leaves_no_outpoint_rows() {
            let (store, writer, _dir) = store_with_headers();
            let identity_id = vec![0xC3u8; 32];
            let tx_hash = vec![0x92u8; 32];
            let bit_cell = crate::parser::ParsedBitCell {
                identity_id: identity_id.clone(),
                account_id: vec![0xD4; 20],
                account: "example.bit".to_string(),
                expired_at: 1_900_000_000,
                type_script_hash: vec![0x99; 32],
                owner_lock_hash: vec![0x32; 32],
            };

            journaled_block(&writer, 200, |batch, state| {
                writer
                    .insert_bit_cell(&bit_cell, &tx_hash, 0, 200, batch, state)
                    .unwrap();
                Ok(())
            });
            assert_eq!(
                store
                    .list_item_outpoints_by_id(keys::ItemById::BitCell, &identity_id)
                    .unwrap(),
                vec![(tx_hash.clone(), 0i16)]
            );

            rollback_to(&store, 199);
            assert!(store
                .get_identity(IdentityStandard::BitCell, &identity_id)
                .unwrap()
                .is_none());
            assert_no_outpoint_rows(
                &store,
                &writer,
                keys::ItemById::BitCell,
                &identity_id,
                &tx_hash,
                ".bit Cell",
            );
        }

        fn bit_cell_index_rows(store: &CkbadgerStore) -> Vec<Vec<u8>> {
            let mut rows = Vec::new();
            store
                .scan_derived_prefix(ckbadger_store::CF_BIT_CELL_BY_ACCOUNT, &[], |key, value| {
                    assert_eq!(value, vec![1]);
                    rows.push(key.to_vec());
                    Ok(())
                })
                .unwrap();
            rows
        }

        /// One live batch through the production writer functions: the
        /// entity writes, then the derived deltas of the transitions they
        /// reported, in the same domain batch.
        fn write_bit_cell_block(
            store: &Arc<CkbadgerStore>,
            writer: &BatchWriter,
            block: i64,
            write: impl FnOnce(&mut StoreBatch, &mut SporeBatchState) -> Result<()>,
        ) {
            // One live block: every write in the block's journaled scope.
            let overlay = ckbadger_store::SharedBlockOverlay::new(store.as_ref()).unwrap();
            let mut journaled = StoreBatch::journaled(writer.store(), &overlay, 0);
            let mut batch = journaled.at(block);
            let mut state = new_state(writer);
            write(&mut batch, &mut state).unwrap();
            let transitions = state.take_bit_cell_transitions();
            let blocks = [crate::derive::LiveBlockPoint {
                number: block,
                epoch_number: 1,
                epoch_index: 0,
                epoch_length: 1,
            }];
            let ctx = crate::derive::LiveDeriveCtx {
                store: store.as_ref(),
                blocks: &blocks,
                dao_transitions: &[],
                object_collection_activity_rows: &[],
                identity_transitions: &transitions,
            };
            crate::derive::apply_live_batch(
                store.as_ref(),
                &crate::derive::registry(),
                &ctx,
                &mut batch,
            )
            .unwrap();
            drop(batch);
            let mut counters = std::collections::HashMap::new();
            journaled
                .stage_journal(&mut |block| {
                    ckbadger_store::block_overlay::journal_seq(&mut counters, block)
                })
                .unwrap();
            journaled.commit().unwrap();
        }

        /// L3 (J3): the `.bit Cell` transitions the live writer reports keep
        /// `bit_cell_by_account` exact — a mint adds account → cell, a cell
        /// re-created with data naming another account moves to it, a consume
        /// removes it — each equal to a from-scratch rebuild, and the journal
        /// restores the rows of every earlier block.
        #[test]
        fn bit_cell_transitions_maintain_the_account_index() {
            use ckbadger_store::derive_ops::bit_cell_by_account;
            let (store, writer, _dir) = store_with_headers();
            crate::derive::derive_to_completion(store.as_ref()).unwrap();
            let identity_id = vec![0xC4u8; 32];
            let parsed = |account: u8| crate::parser::ParsedBitCell {
                identity_id: identity_id.clone(),
                account_id: vec![account; 20],
                account: "example.bit".to_string(),
                expired_at: 1_900_000_000,
                type_script_hash: vec![0x99; 32],
                owner_lock_hash: vec![0x32; 32],
            };
            let key = |account: u8| bit_cell_by_account::key(&[account; 20], &identity_id).unwrap();
            let rebuilt = |store: &Arc<CkbadgerStore>| {
                let live = bit_cell_index_rows(store);
                crate::derive::rederive_to_completion(store.as_ref()).unwrap();
                assert_eq!(
                    bit_cell_index_rows(store),
                    live,
                    "rebuild equals the live rows"
                );
                live
            };

            write_bit_cell_block(&store, &writer, 200, |batch, state| {
                writer
                    .insert_bit_cell(&parsed(0xD4), &[0x92; 32], 0, 200, batch, state)
                    .map(|_| ())
            });
            assert_eq!(rebuilt(&store), vec![key(0xD4)], "mint at 200");

            write_bit_cell_block(&store, &writer, 201, |batch, state| {
                writer.consume_spore(
                    Some(IdentityStandard::BitCell),
                    &identity_id,
                    201,
                    &[0x93; 32],
                    batch,
                    state,
                )?;
                writer
                    .insert_bit_cell(&parsed(0xD5), &[0x93; 32], 0, 201, batch, state)
                    .map(|_| ())
            });
            assert_eq!(rebuilt(&store), vec![key(0xD5)], "re-pointed at 201");

            write_bit_cell_block(&store, &writer, 202, |batch, state| {
                writer
                    .consume_spore(
                        Some(IdentityStandard::BitCell),
                        &identity_id,
                        202,
                        &[0x94; 32],
                        batch,
                        state,
                    )
                    .map(|_| ())
            });
            assert_eq!(rebuilt(&store), Vec::<Vec<u8>>::new(), "burnt at 202");

            // The journal alone restores each earlier block's rows (the
            // reset-or-replay rule of `invalidate_for_rollback` is the
            // framework tests' to pin).
            for (fork_point, expected) in [(201, vec![key(0xD5)]), (200, vec![key(0xD4)])] {
                store.rollback_to_block(fork_point).unwrap();
                assert_eq!(
                    bit_cell_index_rows(&store),
                    expected,
                    "fork_point={fork_point}"
                );
            }
        }

        #[test]
        fn rolled_back_spore_mint_leaves_no_outpoint_rows() {
            let (store, writer, _dir) = store_with_headers();
            let spore_id = vec![0xA1u8; 32];
            let tx_hash = vec![0x93u8; 32];

            journaled_block(&writer, 200, |batch, state| {
                writer
                    .insert_spore_cell(
                        &make_parsed_spore_no_cluster(&spore_id, &[0x41; 32]),
                        &tx_hash,
                        0,
                        200,
                        1_700_000_200_000,
                        batch,
                        state,
                    )
                    .unwrap();
                Ok(())
            });
            assert_eq!(
                store
                    .list_item_outpoints_by_id(keys::ItemById::Spore, &spore_id)
                    .unwrap(),
                vec![(tx_hash.clone(), 0i16)]
            );

            rollback_to(&store, 199);
            assert!(store.get_spore(&spore_id).unwrap().is_none());
            assert_no_outpoint_rows(
                &store,
                &writer,
                keys::ItemById::Spore,
                &spore_id,
                &tx_hash,
                "spore mint",
            );
        }

        /// The item SURVIVES the rollback, yet the transfer wrote a second
        /// outpoint row that must go.
        #[test]
        fn rolled_back_spore_transfer_leaves_only_the_mint_outpoint() {
            let (store, writer, _dir) = store_with_headers();
            let spore_id = vec![0xA2u8; 32];
            let mint_tx = vec![0x94u8; 32];
            let transfer_tx = vec![0x95u8; 32];
            let owner_a = vec![0x41u8; 32];
            let owner_b = vec![0x42u8; 32];

            journaled_block(&writer, 200, |batch, state| {
                writer
                    .insert_spore_cell(
                        &make_parsed_spore_no_cluster(&spore_id, &owner_a),
                        &mint_tx,
                        0,
                        200,
                        1_700_000_200_000,
                        batch,
                        state,
                    )
                    .unwrap();
                Ok(())
            });

            // Block 201: the same spore is consumed and re-created elsewhere.
            journaled_block(&writer, 201, |batch, state| {
                writer
                    .consume_spore(None, &spore_id, 201, &transfer_tx, batch, state)
                    .unwrap();
                writer
                    .insert_spore_cell(
                        &make_parsed_spore_no_cluster(&spore_id, &owner_b),
                        &transfer_tx,
                        0,
                        201,
                        1_700_000_201_000,
                        batch,
                        state,
                    )
                    .unwrap();
                Ok(())
            });

            let mut before = store
                .list_item_outpoints_by_id(keys::ItemById::Spore, &spore_id)
                .unwrap();
            before.sort();
            assert_eq!(
                before,
                vec![(mint_tx.clone(), 0i16), (transfer_tx.clone(), 0i16)]
            );

            rollback_to(&store, 200);

            let entry = store
                .get_spore(&spore_id)
                .unwrap()
                .expect("the spore itself survives a rollback to its mint block");
            assert!(entry.is_live);
            assert_eq!(entry.owner_lock_hash.as_deref(), Some(owner_a.as_slice()));
            assert_eq!(
                store
                    .list_item_outpoints_by_id(keys::ItemById::Spore, &spore_id)
                    .unwrap(),
                vec![(mint_tx.clone(), 0i16)],
                "the rolled-back transfer's outpoint row must be gone, the mint's must stay"
            );
            assert_eq!(
                writer.get_spore_id_by_outpoint(&transfer_tx, 0).unwrap(),
                None,
                "and so must its forward row"
            );
            assert_eq!(
                writer.get_spore_id_by_outpoint(&mint_tx, 0).unwrap(),
                Some(spore_id.clone())
            );
        }
    }

    #[test]
    fn test_update_spore_daily_and_cluster_daily_deltas_batch_accumulates_and_deletes_zero_net() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let store = Arc::new(store);
        let writer = BatchWriter::new(store.clone(), store.clone());

        let spore_id = vec![0x11; 32];
        let cluster_id = vec![0x22; 32];
        let date = 20260219;

        {
            let mut batch = StoreBatch::new(writer.store());
            let mut spore_changes = HashMap::new();
            spore_changes.insert((spore_id.clone(), date), (100, 61));
            writer
                .update_spore_daily_deltas_batch_flat_for_test(&spore_changes, &mut batch)
                .unwrap();

            let mut cluster_changes = HashMap::new();
            cluster_changes.insert((cluster_id.clone(), date), (1000, 610));
            writer
                .update_cluster_daily_deltas_batch_flat_for_test(&cluster_changes, &mut batch)
                .unwrap();
            batch.commit().unwrap();
        }

        {
            let mut batch = StoreBatch::new(writer.store());
            let mut spore_changes = HashMap::new();
            spore_changes.insert((spore_id.clone(), date), (-20, -11));
            writer
                .update_spore_daily_deltas_batch_flat_for_test(&spore_changes, &mut batch)
                .unwrap();

            let mut cluster_changes = HashMap::new();
            cluster_changes.insert((cluster_id.clone(), date), (-200, -110));
            writer
                .update_cluster_daily_deltas_batch_flat_for_test(&cluster_changes, &mut batch)
                .unwrap();
            batch.commit().unwrap();
        }

        let spore = writer
            .store()
            .get_spore_daily_delta(&spore_id, date)
            .unwrap()
            .unwrap();
        assert_eq!(spore.owned_capacity_delta, 80);
        assert_eq!(spore.owned_knowledge_delta, 50);

        let cluster = writer
            .store()
            .get_cluster_daily_delta(&cluster_id, date)
            .unwrap()
            .unwrap();
        assert_eq!(cluster.owned_capacity_delta, 800);
        assert_eq!(cluster.owned_knowledge_delta, 500);

        {
            let mut batch = StoreBatch::new(writer.store());
            let mut spore_changes = HashMap::new();
            spore_changes.insert((spore_id.clone(), date), (-80, -50));
            writer
                .update_spore_daily_deltas_batch_flat_for_test(&spore_changes, &mut batch)
                .unwrap();

            let mut cluster_changes = HashMap::new();
            cluster_changes.insert((cluster_id.clone(), date), (-800, -500));
            writer
                .update_cluster_daily_deltas_batch_flat_for_test(&cluster_changes, &mut batch)
                .unwrap();
            batch.commit().unwrap();
        }

        let spore = writer
            .store()
            .get_spore_daily_delta(&spore_id, date)
            .unwrap();
        assert!(spore.is_none());

        let cluster = writer
            .store()
            .get_cluster_daily_delta(&cluster_id, date)
            .unwrap();
        assert!(cluster.is_none());
    }

    #[test]
    fn test_update_spore_type_index_batch_writes_entries() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let store = Arc::new(store);
        let writer = BatchWriter::new(store.clone(), store.clone());

        let type_script_hash = vec![0x33; 32];
        let mut changes = HashMap::new();
        changes.insert(
            type_script_hash.clone(),
            SporeTypeIndex {
                spore_id: vec![0x44; 32],
                cluster_id: Some(vec![0x55; 32]),
            },
        );

        let mut batch = StoreBatch::new(writer.store());
        writer
            .update_spore_type_index_batch(&changes, &mut batch)
            .unwrap();
        batch.commit().unwrap();

        let loaded = writer
            .store()
            .get_spore_type_index(&type_script_hash)
            .unwrap()
            .unwrap();
        assert_eq!(loaded.spore_id, vec![0x44; 32]);
        assert_eq!(loaded.cluster_id, Some(vec![0x55; 32]));
    }

    /// B-5i (review ask on E3): the batch's own blocks touch the decoded
    /// spore's rows before its outcome is applied in the last block's scope.
    /// The spore moves from owner A to owner B in block `transfer_block` (102
    /// or the last block, 103), then its decode is applied at 103, all in one
    /// journaled batch through one spore state, as a live batch does. Returns
    /// the journal of blocks 102 and 103 as (block, cf, previous) and the
    /// store.
    #[allow(clippy::type_complexity)]
    fn transfer_then_decode(
        transfer_block: i64,
    ) -> (
        tempfile::TempDir,
        Arc<CkbadgerStore>,
        Vec<(i64, &'static str, Option<Vec<u8>>)>,
    ) {
        use crate::sync::dob_decode_worker::DobOutcome;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let (cluster_id, spore_id) = (vec![0x11; 32], vec![0x22; 32]);
        let (owner_a, owner_b) = (vec![0xA1; 32], vec![0xB2; 32]);
        {
            let mut seed = StoreBatch::new(&store);
            let mut entry = make_spore_entry(&cluster_id, &owner_a);
            if let ObjectExtra::Spore {
                media_profile,
                content_type,
                ..
            } = &mut entry.extra
            {
                *content_type = "dob/0".to_string();
                media_profile.tier = CompositionTier::DecodePending;
            }
            seed.put_spore(&spore_id, &entry);
            seed.put_cluster_aggregate(
                &cluster_id,
                &ClusterAggregate {
                    total_count: 1,
                    live_count: 1,
                    owner_count: 1,
                    unknown_count: 1,
                    ..Default::default()
                },
            );
            seed.put_cluster_owner_count(&cluster_id, &owner_a, 1);
            seed.commit().unwrap();
        }
        store.enforce_journal_discipline();

        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        ckbadger_store::block_overlay::commit_journaled(&store, |batch| {
            writer
                .insert_spore_cell(
                    &make_parsed_spore(&spore_id, &cluster_id, &owner_b),
                    &[0x01; 32],
                    0,
                    transfer_block,
                    3_600_000,
                    &mut batch.at(transfer_block),
                    &mut state,
                )
                .unwrap();
            let applied = writer
                .apply_dob_outcome(
                    &DobOutcome::Decoded {
                        spore_id: spore_id.clone(),
                        created_at_tx: vec![0xAA; 32],
                        entry: ckbadger_store::types::DobDecodedEntry {
                            steps: vec![],
                            media_sources: vec![],
                            decoded_at: 1_700_000_000,
                        },
                    },
                    &mut state,
                    &mut batch.at(103),
                )
                .unwrap();
            assert!(
                applied,
                "a transfer keeps the creating tx: still the decoded instance"
            );
        })
        .unwrap();

        // Final state: both writes.
        let entry = store.get_spore(&spore_id).unwrap().unwrap();
        assert_eq!(entry.owner_lock_hash.as_deref(), Some(owner_b.as_slice()));
        let ObjectExtra::Spore { media_profile, .. } = &entry.extra else {
            panic!("not a spore")
        };
        assert_eq!(media_profile.tier, CompositionTier::PureCkb);
        let agg = store.get_cluster_aggregate(&cluster_id).unwrap().unwrap();
        assert_eq!(
            (
                agg.live_count,
                agg.owner_count,
                agg.unknown_count,
                agg.pure_ckb_count
            ),
            (1, 1, 0, 1)
        );
        assert!(store.get_dob_decoded(&spore_id).unwrap().is_some());

        let mut journal = Vec::new();
        for block in [102, 103] {
            for row in store.journal_entries(block).unwrap() {
                if row.key == spore_id || row.key == cluster_id {
                    journal.push((block, row.cf, row.previous));
                }
            }
        }
        (dir, store, journal)
    }

    fn spore_owner_and_tier(bytes: &[u8]) -> (Option<Vec<u8>>, CompositionTier) {
        let entry: ObjectEntry = bincode::deserialize(bytes).unwrap();
        let ObjectExtra::Spore { media_profile, .. } = entry.extra else {
            panic!("not a spore")
        };
        (entry.owner_lock_hash, media_profile.tier)
    }

    #[test]
    fn a_decode_after_an_earlier_block_of_the_batch_moved_the_spore() {
        let (_dir, _store, journal) = transfer_then_decode(102);
        let spore_rows: Vec<_> = journal
            .iter()
            .filter(|(_, cf, _)| *cf == ckbadger_store::CF_SPORE_DATA)
            .collect();
        assert_eq!(spore_rows.len(), 2, "one spore row per block: {journal:?}");
        // Block 102 restores the seed; block 103 the value at the end of 102:
        // owner B, still DecodePending.
        let (b102, b103) = (spore_rows[0], spore_rows[1]);
        assert_eq!(b102.0, 102);
        assert_eq!(
            spore_owner_and_tier(b102.2.as_ref().unwrap()),
            (Some(vec![0xA1; 32]), CompositionTier::DecodePending)
        );
        assert_eq!(b103.0, 103);
        assert_eq!(
            spore_owner_and_tier(b103.2.as_ref().unwrap()),
            (Some(vec![0xB2; 32]), CompositionTier::DecodePending)
        );
        // The decode's cluster tier move is journaled at 103 against the
        // value at the end of 102 (still one unknown).
        let agg_103: Vec<_> = journal
            .iter()
            .filter(|(block, cf, _)| *block == 103 && *cf == ckbadger_store::CF_CLUSTER_AGG)
            .collect();
        assert_eq!(agg_103.len(), 1, "{journal:?}");
        let previous: ClusterAggregate =
            bincode::deserialize(agg_103[0].2.as_ref().unwrap()).unwrap();
        assert_eq!((previous.unknown_count, previous.pure_ckb_count), (1, 0));
    }

    #[test]
    fn a_decode_in_the_block_that_moved_the_spore() {
        let (_dir, _store, journal) = transfer_then_decode(103);
        let spore_rows: Vec<_> = journal
            .iter()
            .filter(|(_, cf, _)| *cf == ckbadger_store::CF_SPORE_DATA)
            .collect();
        // One entry, at 103, holding the value before the block: the seed.
        assert_eq!(spore_rows.len(), 1, "{journal:?}");
        assert_eq!(spore_rows[0].0, 103);
        assert_eq!(
            spore_owner_and_tier(spore_rows[0].2.as_ref().unwrap()),
            (Some(vec![0xA1; 32]), CompositionTier::DecodePending)
        );
        assert!(
            journal.iter().all(|(block, _, _)| *block == 103),
            "{journal:?}"
        );
    }

    #[test]
    fn transferring_dob_keeps_decoded_bitcoin_profile() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let cluster_id = vec![0x11; 32];
        let spore_id = vec![0x22; 32];
        let owner_a = vec![0xA1; 32];
        let owner_b = vec![0xB2; 32];

        {
            let mut seed = StoreBatch::new(&store);
            let mut entry = make_spore_entry(&cluster_id, &owner_a);
            if let ObjectExtra::Spore {
                media_profile,
                content_type,
                ..
            } = &mut entry.extra
            {
                *content_type = "dob/0".to_string();
                media_profile.tier = CompositionTier::BtcCkb;
                media_profile
                    .sources
                    .push(ckbadger_store::SporeMediaSource {
                        uri: "btcfs://inscription".into(),
                        scheme: "btcfs".into(),
                        source_location: "dob_decoded_trait".into(),
                        dependency_tier: CompositionTier::BtcCkb,
                    });
            }
            seed.put_spore(&spore_id, &entry);
            seed.put_cluster_aggregate(
                &cluster_id,
                &ClusterAggregate {
                    total_count: 1,
                    live_count: 1,
                    owner_count: 1,
                    btc_ckb_count: 1,
                    ..Default::default()
                },
            );
            seed.put_cluster_owner_count(&cluster_id, &owner_a, 1);
            seed.commit().unwrap();
        }

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_spore_cell(
                &make_parsed_spore(&spore_id, &cluster_id, &owner_b),
                &[0x01; 32],
                0,
                10,
                3_600_000,
                &mut batch,
                &mut state,
            )
            .unwrap();
        writer
            .insert_spore_cell(
                &make_parsed_spore(&spore_id, &cluster_id, &owner_a),
                &[0x02; 32],
                0,
                10,
                3_600_001,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        let agg = store.get_cluster_aggregate(&cluster_id).unwrap().unwrap();
        assert_eq!(agg.owner_count, 1);
        assert_eq!(agg.live_count, 1);
        assert_eq!(agg.btc_ckb_count, 1);
        let entry = store.get_spore(&spore_id).unwrap().unwrap();
        let ObjectExtra::Spore { media_profile, .. } = entry.extra else {
            panic!("not a spore")
        };
        assert_eq!(media_profile.tier, CompositionTier::BtcCkb);
        assert_eq!(media_profile.sources[0].uri, "btcfs://inscription");
        assert_eq!(
            store
                .get_cluster_owner_count(&cluster_id, &owner_a)
                .unwrap(),
            1
        );
        assert_eq!(
            store
                .get_cluster_owner_count(&cluster_id, &owner_b)
                .unwrap(),
            0
        );
    }

    /// Lane "rvom harvest", K1, by the bulk sync's expression
    /// (`ObjectOwner::insert_spore`, `if consumed_in_same_tx`): a Spore
    /// whose cell one transaction consumes and creates again counts one
    /// hourly transfer of its cluster; a Spore consumed by one transaction
    /// and created by another counts none.
    #[test]
    fn test_a_spore_moved_by_one_transaction_is_one_hourly_transfer() {
        let cluster_id = vec![0x11; 32];
        let spore_id = vec![0x22; 32];
        let owner_a = vec![0xA1; 32];
        let owner_b = vec![0xB2; 32];
        let key = ckbadger_store::keys::encode_spore_hourly_key(&cluster_id, 1);
        for (what, recreated_by_the_consuming_tx, expected) in [
            ("moved by one transaction", true, 1i64),
            ("consumed by one transaction, created by another", false, 0),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
            let writer = BatchWriter::new(store.clone(), store.clone());
            let mut seed = StoreBatch::new(&store);
            seed.put_spore(&spore_id, &make_spore_entry(&cluster_id, &owner_a));
            seed.put_cluster_aggregate(
                &cluster_id,
                &ClusterAggregate {
                    total_count: 1,
                    live_count: 1,
                    owner_count: 1,
                    pure_ckb_count: 1,
                    ..Default::default()
                },
            );
            seed.put_cluster_owner_count(&cluster_id, &owner_a, 1);
            seed.commit().unwrap();

            let consuming_tx = [0x52u8; 32];
            let creating_tx = if recreated_by_the_consuming_tx {
                consuming_tx
            } else {
                [0x53; 32]
            };
            let mut batch = StoreBatch::new(writer.store());
            let stats = SharedEntityStatsOverlay::standalone(writer.store()).unwrap();
            let mut state = writer.new_spore_batch_state(stats.clone());
            writer
                .consume_spore(None, &spore_id, 2, &consuming_tx, &mut batch, &mut state)
                .unwrap();
            writer
                .insert_spore_cell(
                    &make_parsed_spore(&spore_id, &cluster_id, &owner_b),
                    &creating_tx,
                    0,
                    2,
                    3_600_000,
                    &mut batch,
                    &mut state,
                )
                .unwrap();
            assert_eq!(
                stats.current_hourly(writer.store(), &key).unwrap(),
                expected,
                "{what}"
            );
        }
    }

    #[test]
    fn test_insert_spore_cell_keeps_owner_counts_consistent_for_multi_transfer_in_one_batch() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let cluster_id = vec![0x11; 32];
        let spore_id = vec![0x22; 32];
        let owner_a = vec![0xA1; 32];
        let owner_b = vec![0xB2; 32];

        {
            let mut seed = StoreBatch::new(&store);
            seed.put_spore(&spore_id, &make_spore_entry(&cluster_id, &owner_a));
            seed.put_cluster_aggregate(
                &cluster_id,
                &ClusterAggregate {
                    total_count: 1,
                    live_count: 1,
                    owner_count: 1,
                    pure_ckb_count: 1,
                    ..Default::default()
                },
            );
            seed.put_cluster_owner_count(&cluster_id, &owner_a, 1);
            seed.commit().unwrap();
        }

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_spore_cell(
                &make_parsed_spore(&spore_id, &cluster_id, &owner_b),
                &[0x01; 32],
                0,
                10,
                3_600_000,
                &mut batch,
                &mut state,
            )
            .unwrap();
        writer
            .insert_spore_cell(
                &make_parsed_spore(&spore_id, &cluster_id, &owner_a),
                &[0x02; 32],
                0,
                10,
                3_600_001,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        let agg = store.get_cluster_aggregate(&cluster_id).unwrap().unwrap();
        assert_eq!(agg.owner_count, 1);
        assert_eq!(agg.live_count, 1);
        assert_eq!(agg.pure_ckb_count, 1);
        assert_eq!(
            store
                .get_cluster_owner_count(&cluster_id, &owner_a)
                .unwrap(),
            1
        );
        assert_eq!(
            store
                .get_cluster_owner_count(&cluster_id, &owner_b)
                .unwrap(),
            0
        );
    }

    #[test]
    fn test_insert_spore_cell_errors_on_owner_count_underflow() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let cluster_id = vec![0x33; 32];
        let spore_id = vec![0x44; 32];
        let owner_old = vec![0xC1; 32];
        let owner_new = vec![0xD2; 32];

        {
            let mut seed = StoreBatch::new(&store);
            seed.put_spore(&spore_id, &make_spore_entry(&cluster_id, &owner_old));
            // Deliberately inconsistent seed: missing owner key but aggregate says 0.
            seed.put_cluster_aggregate(
                &cluster_id,
                &ClusterAggregate {
                    total_count: 1,
                    live_count: 1,
                    owner_count: 0,
                    pure_ckb_count: 1,
                    ..Default::default()
                },
            );
            seed.commit().unwrap();
        }

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        let err = writer
            .insert_spore_cell(
                &make_parsed_spore(&spore_id, &cluster_id, &owner_new),
                &[0x03; 32],
                0,
                11,
                7_200_000,
                &mut batch,
                &mut state,
            )
            .unwrap_err();
        assert!(err.to_string().contains("owner count underflow"));
    }

    #[test]
    fn test_insert_spore_cell_errors_on_live_count_underflow() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let old_cluster = vec![0x41; 32];
        let new_cluster = vec![0x42; 32];
        let spore_id = vec![0x43; 32];
        let owner_old = vec![0x44; 32];
        let owner_new = vec![0x45; 32];

        {
            let mut seed = StoreBatch::new(&store);
            seed.put_spore(&spore_id, &make_spore_entry(&old_cluster, &owner_old));
            seed.put_cluster_aggregate(
                &old_cluster,
                &ClusterAggregate {
                    total_count: 1,
                    live_count: 0,
                    owner_count: 1,
                    pure_ckb_count: 1,
                    ..Default::default()
                },
            );
            seed.put_cluster_owner_count(&old_cluster, &owner_old, 1);
            seed.commit().unwrap();
        }

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        let err = writer
            .insert_spore_cell(
                &make_parsed_spore(&spore_id, &new_cluster, &owner_new),
                &[0x05; 32],
                0,
                12,
                10_800_000,
                &mut batch,
                &mut state,
            )
            .unwrap_err();
        assert!(err.to_string().contains("live_count underflow"));
    }

    fn assert_rebuild_required(err: &anyhow::Error, what: &str) {
        assert!(crate::lifecycle::is_rebuild_required(err), "{err:#}");
        assert!(err.to_string().contains(what), "{what}: {err:#}");
    }

    /// Finding 13: the owner-transition underflows (an owner count with no
    /// row, an aggregate that counts no owner/holder) are rebuild-required
    /// like F2, for clusters and for identities.
    #[test]
    fn owner_transition_underflows_are_rebuild_required() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        let (collection, old) = (vec![0xa1; 32], vec![0xa2; 32]);

        let err = writer
            .apply_owner_transition(
                &collection,
                Some(&old),
                None,
                &mut ClusterAggregate::default(),
                &mut batch,
                &mut state,
            )
            .unwrap_err();
        assert_rebuild_required(&err, "spore owner count underflow");
        state.put_cluster_owner_count(&collection, &old, 1, &mut batch);
        let err = writer
            .apply_owner_transition(
                &collection,
                Some(&old),
                None,
                &mut ClusterAggregate::default(),
                &mut batch,
                &mut state,
            )
            .unwrap_err();
        assert_rebuild_required(&err, "spore aggregate owner_count underflow");

        let err = writer
            .apply_identity_owner_transition(
                &collection,
                IdentityOwnerKeyKind::LockHash32,
                Some(&old),
                None,
                &mut IdentityCollectionAggregate::default(),
                &mut batch,
                &mut state,
            )
            .unwrap_err();
        assert_rebuild_required(&err, "identity owner count underflow");
        state.put_identity_owner_count(
            IdentityOwnerKeyKind::LockHash32,
            &collection,
            &old,
            1,
            &mut batch,
        );
        let err = writer
            .apply_identity_owner_transition(
                &collection,
                IdentityOwnerKeyKind::LockHash32,
                Some(&old),
                None,
                &mut IdentityCollectionAggregate::default(),
                &mut batch,
                &mut state,
            )
            .unwrap_err();
        assert_rebuild_required(&err, "identity aggregate holders_count underflow");
    }

    /// B-7 (F2): a cluster's `live_count` going negative is the same
    /// invariant class as its tier counts: rebuild-required, with the
    /// cluster, the current count, the delta and the path in the message.
    fn seed_spore_in_cluster_with_no_live_count(
        store: &CkbadgerStore,
        cluster_id: &[u8],
        spore_id: &[u8],
        owner: &[u8],
    ) {
        let mut seed = StoreBatch::new(store);
        seed.put_spore(spore_id, &make_spore_entry(cluster_id, owner));
        seed.put_cluster_aggregate(
            cluster_id,
            &ClusterAggregate {
                total_count: 1,
                live_count: 0,
                owner_count: 1,
                pure_ckb_count: 1,
                ..Default::default()
            },
        );
        seed.put_cluster_owner_count(cluster_id, owner, 1);
        seed.commit().unwrap();
    }

    #[test]
    fn a_live_count_underflow_on_cluster_move_is_rebuild_required() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let (old_cluster, new_cluster) = (vec![0x81; 32], vec![0x82; 32]);
        let spore_id = vec![0x83; 32];
        seed_spore_in_cluster_with_no_live_count(&store, &old_cluster, &spore_id, &[0x84; 32]);

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        let err = writer
            .insert_spore_cell(
                &make_parsed_spore(&spore_id, &new_cluster, &[0x85; 32]),
                &[0x05; 32],
                0,
                12,
                10_800_000,
                &mut batch,
                &mut state,
            )
            .unwrap_err();
        assert!(crate::lifecycle::is_rebuild_required(&err), "{err:#}");
        let text = err.to_string();
        assert!(text.contains("live_count underflow"), "{text}");
        assert!(text.contains(&hex::encode(&old_cluster)), "{text}");
        assert!(text.contains("current=0"), "{text}");
        assert!(text.contains("delta=-1"), "{text}");
        assert!(text.contains("cluster move"), "{text}");
    }

    #[test]
    fn a_live_count_underflow_on_consume_is_rebuild_required() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let cluster_id = vec![0x91; 32];
        let spore_id = vec![0x92; 32];
        seed_spore_in_cluster_with_no_live_count(&store, &cluster_id, &spore_id, &[0x93; 32]);

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        let err = writer
            .consume_spore(None, &spore_id, 100, &[0xAA; 32], &mut batch, &mut state)
            .unwrap_err();
        assert!(crate::lifecycle::is_rebuild_required(&err), "{err:#}");
        let text = err.to_string();
        assert!(text.contains("live_count underflow"), "{text}");
        assert!(text.contains(&hex::encode(&cluster_id)), "{text}");
        assert!(text.contains("current=0"), "{text}");
        assert!(text.contains("delta=-1"), "{text}");
        assert!(text.contains("consume spore"), "{text}");
    }

    /// Lane B carry-over 4(a): an identity aggregate that no longer counts a
    /// live identity the rows say is live is rebuild-required, like the
    /// cluster aggregate's underflows.
    #[test]
    fn an_identity_live_count_underflow_on_consume_is_rebuild_required() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let did = make_parsed_did(&[0x13; 20], &[0x23; 32]);
        let mut batch = StoreBatch::new(&store);
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_did_ckb_cell(&did, &[0x33; 32], 0, 1, &mut batch, &mut state)
            .unwrap();
        batch.commit().unwrap();
        let mut agg = store
            .get_identity_collection_aggregate(&DID_CKB_SENTINEL_COLLECTION)
            .unwrap()
            .unwrap();
        assert_eq!(agg.live_count, 1);
        agg.live_count = 0;
        let mut seed = StoreBatch::new(&store);
        seed.put_identity_collection_aggregate(&DID_CKB_SENTINEL_COLLECTION, &agg);
        seed.commit().unwrap();

        let mut batch = StoreBatch::new(&store);
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        let err = writer
            .consume_spore(
                Some(IdentityStandard::DidCkb),
                &did.did_id,
                2,
                &[0x44; 32],
                &mut batch,
                &mut state,
            )
            .unwrap_err();
        assert!(crate::lifecycle::is_rebuild_required(&err), "{err:#}");
        let text = err.to_string();
        assert!(
            text.contains("identity live_count underflow on consume"),
            "{text}"
        );
        assert!(text.contains(&hex::encode(&did.did_id)), "{text}");
        assert!(text.contains("current=0"), "{text}");
        assert!(text.contains("delta=-1"), "{text}");
        assert!(text.contains("block=2"), "{text}");
    }

    #[test]
    fn test_consume_spore_errors_on_live_count_underflow() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let cluster_id = vec![0x51; 32];
        let spore_id = vec![0x61; 32];
        let owner = vec![0x71; 32];

        {
            let mut seed = StoreBatch::new(&store);
            seed.put_spore(&spore_id, &make_spore_entry(&cluster_id, &owner));
            seed.put_cluster_aggregate(
                &cluster_id,
                &ClusterAggregate {
                    total_count: 1,
                    live_count: 0,
                    owner_count: 1,
                    pure_ckb_count: 1,
                    ..Default::default()
                },
            );
            seed.put_cluster_owner_count(&cluster_id, &owner, 1);
            seed.commit().unwrap();
        }

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        let err = writer
            .consume_spore(None, &spore_id, 100, &[0xAA; 32], &mut batch, &mut state)
            .unwrap_err();
        assert!(err.to_string().contains("live_count underflow"));
    }

    #[test]
    fn test_insert_spore_cell_cluster_move_updates_old_and_new_cluster_counts() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let old_cluster = vec![0x51; 32];
        let new_cluster = vec![0x52; 32];
        let spore_id = vec![0x61; 32];
        let owner_old = vec![0x71; 32];
        let owner_new = vec![0x72; 32];

        {
            let mut seed = StoreBatch::new(&store);
            seed.put_spore(&spore_id, &make_spore_entry(&old_cluster, &owner_old));
            seed.put_cluster_aggregate(
                &old_cluster,
                &ClusterAggregate {
                    total_count: 1,
                    live_count: 1,
                    owner_count: 1,
                    pure_ckb_count: 1,
                    ..Default::default()
                },
            );
            seed.put_cluster_owner_count(&old_cluster, &owner_old, 1);
            seed.commit().unwrap();
        }

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_spore_cell(
                &make_parsed_spore(&spore_id, &new_cluster, &owner_new),
                &[0x04; 32],
                0,
                12,
                10_800_000,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        let old_agg = store.get_cluster_aggregate(&old_cluster).unwrap().unwrap();
        let new_agg = store.get_cluster_aggregate(&new_cluster).unwrap().unwrap();
        assert_eq!(old_agg.live_count, 0);
        assert_eq!(old_agg.owner_count, 0);
        assert_eq!(old_agg.pure_ckb_count, 0);
        assert_eq!(new_agg.live_count, 1);
        assert_eq!(new_agg.owner_count, 1);
        assert_eq!(new_agg.pure_ckb_count, 1);
    }

    /// A spore's `cluster_id` is a molecule `Bytes` field with no intrinsic
    /// width guarantee. The one read refuses a wrong width before either
    /// writer sees the cell (`protocol_cell::read_spore`); the writer refuses a
    /// `ParsedSporeCell` built outside it with tx/output context, where the
    /// key encoders would truncate into another cluster's range or panic
    /// without saying which cell caused it.
    #[test]
    fn test_insert_spore_cell_rejects_cluster_id_of_the_wrong_width() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let spore_id = vec![0x91; 32];
        let owner = vec![0xA1; 32];
        let tx_hash = vec![0xB1; 32];

        for bad_width in [16usize, 31, 33, 64] {
            let cluster_id = vec![0x81; bad_width];
            let mut batch = StoreBatch::new(writer.store());
            let mut state = writer.new_spore_batch_state(
                SharedEntityStatsOverlay::standalone(writer.store()).unwrap(),
            );
            let err = writer
                .insert_spore_cell(
                    &make_parsed_spore(&spore_id, &cluster_id, &owner),
                    &tx_hash,
                    3,
                    20,
                    14_400_000,
                    &mut batch,
                    &mut state,
                )
                .expect_err(&format!(
                    "a {bad_width}-byte cluster_id must be rejected, not written"
                ));
            let msg = err.to_string();
            assert!(msg.contains("cluster_id"), "{msg}");
            assert!(msg.contains(&format!("actual={bad_width}")), "{msg}");
            // Locating the offending cell must not require a debugger.
            assert!(msg.contains(&hex::encode(&tx_hash)), "{msg}");
            assert!(msg.contains("output_index=3"), "{msg}");
        }
    }

    #[test]
    fn test_insert_spore_cell_populates_outpoint_lookup_and_batch_cache() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let cluster_id = vec![0x81; 32];
        let spore_id = vec![0x91; 32];
        let owner = vec![0xA1; 32];
        let tx_hash = vec![0xB1; 32];
        let output_index = 3i16;

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_spore_cell(
                &make_parsed_spore(&spore_id, &cluster_id, &owner),
                &tx_hash,
                output_index,
                20,
                14_400_000,
                &mut batch,
                &mut state,
            )
            .unwrap();

        // Before commit, lookup is available from in-batch cache.
        let cached = state
            .get_cached_spore_id_by_outpoint(&tx_hash, output_index)
            .unwrap();
        assert_eq!(cached, spore_id);

        batch.commit().unwrap();

        // After commit, persistent outpoint index resolves through store.
        let loaded = writer
            .get_spore_id_by_outpoint(&tx_hash, output_index)
            .unwrap()
            .unwrap();
        assert_eq!(loaded, spore_id);
    }

    #[test]
    fn did_document_update_persists_update_action_in_existing_history_row() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let mut batch = StoreBatch::new(&store);
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        let did = make_parsed_did(&[0x11; 20], &[0x22; 32]);
        writer
            .insert_did_ckb_cell(&did, &[0x33; 32], 0, 1, &mut batch, &mut state)
            .unwrap();
        writer
            .consume_spore(
                Some(IdentityStandard::DidCkb),
                &did.did_id,
                2,
                &[0x44; 32],
                &mut batch,
                &mut state,
            )
            .unwrap();
        writer
            .insert_did_ckb_cell(&did, &[0x44; 32], 0, 2, &mut batch, &mut state)
            .unwrap();
        batch.commit().unwrap();
        let key = keys::encode_item_outpoint_by_id_key(
            keys::ItemById::DidCkb,
            &did.did_id,
            &[0x44; 32],
            0,
        );
        assert_eq!(
            store
                .get_cf(store.cf_object_outpoint_by_id(), &key)
                .unwrap()
                .unwrap(),
            vec![5],
            "same-owner document edit is Update"
        );
        assert_eq!(
            store
                .get_identity_item_action(keys::ItemById::DidCkb, &did.did_id, &[0x44; 32], 0)
                .unwrap(),
            ckbadger_store::AssetAction::Update
        );
        assert_eq!(
            store
                .get_identity_item_action(keys::ItemById::DidCkb, &did.did_id, &[0x33; 32], 0)
                .unwrap(),
            ckbadger_store::AssetAction::Mint
        );
    }

    /// The did:ckb or `.bit Cell` item a case rewrites: registered in block 1
    /// under the lock hash `[0x22; 32]` (a `.bit Cell` expiring at
    /// 1,900,000,000).
    #[derive(Clone, Copy, Debug)]
    enum RewrittenItem {
        DidCkb,
        BitCell,
    }

    /// The collection activity row of a transaction (block 2) that consumes
    /// the item [`RewrittenItem`] names and, with `created` = `Some((owner,
    /// expiry))`, creates it again under the lock hash `[owner; 32]` (a
    /// `.bit Cell` expiring at `expiry`), as the live writer reduces it: the
    /// item's state before the transaction is the writer's own row.
    fn identity_row_of_a_rewrite(
        item: RewrittenItem,
        created: Option<(u8, u64)>,
    ) -> Option<Vec<ckbadger_store::AssetAction>> {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let id = vec![0xE7u8; 32];
        let bit_cell = |owner: u8, expired_at: u64| crate::parser::ParsedBitCell {
            identity_id: id.clone(),
            account_id: vec![0xE8; 20],
            account: "rewritten.bit".to_string(),
            expired_at,
            type_script_hash: vec![0x99; 32],
            owner_lock_hash: vec![owner; 32],
        };
        let insert = |owner: u8,
                      expiry: u64,
                      tx_hash: &[u8],
                      block: i64,
                      batch: &mut StoreBatch,
                      state: &mut SporeBatchState| match item {
            RewrittenItem::DidCkb => writer.insert_did_ckb_cell(
                &make_parsed_did(&id, &[owner; 32]),
                tx_hash,
                0,
                block,
                batch,
                state,
            ),
            RewrittenItem::BitCell => {
                writer.insert_bit_cell(&bit_cell(owner, expiry), tx_hash, 0, block, batch, state)
            }
        };
        let (standard, item_standard, by_id) = match item {
            RewrittenItem::DidCkb => (
                IdentityStandard::DidCkb,
                super::super::dotbit::ItemCellStandard::DidCkb,
                keys::ItemById::DidCkb,
            ),
            RewrittenItem::BitCell => (
                IdentityStandard::BitCell,
                super::super::dotbit::ItemCellStandard::BitCell,
                keys::ItemById::BitCell,
            ),
        };
        let mut batch = StoreBatch::new(&store);
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        insert(0x22, 1_900_000_000, &[0x33; 32], 1, &mut batch, &mut state).unwrap();
        batch.commit().unwrap();

        let tx_hash = [0x44u8; 32];
        let mut batch = StoreBatch::new(&store);
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        let mut items = super::super::dotbit::IdentityTxItems::new(item_standard);
        writer
            .consume_spore(Some(standard), &id, 2, &tx_hash, &mut batch, &mut state)
            .unwrap();
        items.record_consumed(&id);
        let mut recorded = None;
        if let Some((owner, expiry)) = created {
            let action = insert(owner, expiry, &tx_hash, 2, &mut batch, &mut state).unwrap();
            items.record_created(&id, action);
            recorded = Some(action);
        }
        batch.commit().unwrap();
        let row = super::super::dotbit::build_identity_tx_activity_entry(
            None,
            &items,
            &tx_hash,
            &[0xbb; 32],
            0,
        )
        .map(|entry| entry.actions);
        if let Some(action) = recorded {
            // The row took the action the writer recorded on the out point.
            assert_eq!(
                store
                    .get_identity_item_action(by_id, &id, &tx_hash, 0)
                    .unwrap(),
                action
            );
            assert!(row.as_ref().is_some_and(|row| row.contains(&action)));
        }
        row
    }

    /// Lane "the `.bit` collection row says what its items' cells did",
    /// round 2, R1: a did:ckb collection activity row holds its item's
    /// recorded action. A cell consumed and created again under the same lock
    /// is an Update, as the item's out point and the feed say (the row said
    /// Transfer: "created and consumed"); under another lock a Transfer;
    /// consumed alone a Burn.
    #[test]
    fn a_did_ckb_row_holds_its_items_recorded_action() {
        use ckbadger_store::AssetAction::*;
        let row = |created| identity_row_of_a_rewrite(RewrittenItem::DidCkb, created);
        assert_eq!(row(Some((0x22, 0))), Some(vec![Update]), "same lock");
        assert_eq!(row(Some((0x23, 0))), Some(vec![Transfer]), "another lock");
        assert_eq!(row(None), Some(vec![Burn]), "consumed alone");
    }

    /// Round 2, R1: a `.bit Cell` collection activity row holds its item's
    /// recorded action: created again under the same lock an Update, with a
    /// later expiry a Renew (counted `updated` in the collection vocabulary),
    /// under another lock a Transfer, consumed alone a Burn (the row said
    /// Transfer for the first three).
    #[test]
    fn a_bit_cell_row_holds_its_items_recorded_action() {
        use ckbadger_store::AssetAction::*;
        let row = |created| identity_row_of_a_rewrite(RewrittenItem::BitCell, created);
        assert_eq!(
            row(Some((0x22, 1_900_000_000))),
            Some(vec![Update]),
            "same lock"
        );
        assert_eq!(
            row(Some((0x22, 2_000_000_000))),
            Some(vec![Renew]),
            "a later expiry"
        );
        assert_eq!(
            row(Some((0x23, 1_900_000_000))),
            Some(vec![Transfer]),
            "another lock"
        );
        assert_eq!(row(None), Some(vec![Burn]), "consumed alone");
    }

    #[test]
    fn test_insert_did_ckb_cell_writes_identity_entry() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let did_id = vec![0xD1; 32];
        let owner = vec![0xE1; 32];

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_did_ckb_cell(
                &make_parsed_did(&did_id, &owner),
                &[0x10; 32],
                0,
                200,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        // Verify identity was written to identity store
        let identity = store
            .get_identity(IdentityStandard::DidCkb, &did_id)
            .unwrap()
            .expect("identity exists");
        assert_eq!(identity.standard, IdentityStandard::DidCkb);
        assert!(identity.is_live);
        assert_eq!(identity.owner_lock_hash, Some(owner));
        assert!(matches!(identity.extra, IdentityExtra::DidCkb));
    }

    #[test]
    fn test_real_testnet_did_ckb_cell_roundtrips_identity_store() {
        let network = crate::parser::registry::Network::Testnet;
        use crate::parser::test_helpers::real_did_ckb;

        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        // Real audited testnet cell 0x00290adc…:0 (block 18082860).
        let (output, _data_hex) = real_did_ckb::cell_32();
        let parsed = crate::parser::did_ckb::DidCkbParser::parse_did_cell(network, &output)
            .expect("real did:ckb output must be classified for the identity write path");
        let tx_hash = crate::rpc::parse_hex_to_bytes(real_did_ckb::CELL_32_TX_HASH);
        let item_id = crate::rpc::parse_hex_to_bytes(real_did_ckb::CELL_32_ARGS);

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_did_ckb_cell(&parsed, &tx_hash, 0, 18_082_860, &mut batch, &mut state)
            .unwrap();
        batch.commit().unwrap();

        // Read back exactly the way the API detail route does (get_identity by
        // the args item id).
        let identity = store
            .get_identity(IdentityStandard::DidCkb, &item_id)
            .unwrap()
            .expect("identity entry must exist under the args item id");
        assert_eq!(identity.standard, IdentityStandard::DidCkb);
        assert!(identity.is_live);
        assert!(matches!(identity.extra, IdentityExtra::DidCkb));
        let expected_owner = crate::parser::script::ScriptParser::compute_script_hash(&output.lock);
        assert_eq!(identity.owner_lock_hash, Some(expected_owner));
        assert_eq!(identity.created_at_block, 18_082_860);
        assert_eq!(identity.created_at_tx, tx_hash);

        // Collection aggregate (drives /assets?type=identity).
        let agg = store
            .get_identity_collection_aggregate(&DID_CKB_SENTINEL_COLLECTION)
            .unwrap()
            .expect("did:ckb aggregate");
        assert_eq!(agg.standard, IdentityStandard::DidCkb);
        assert_eq!(agg.name.as_deref(), Some("did:ckb"));
        assert_eq!(agg.total_count, 1);
        assert_eq!(agg.live_count, 1);
        assert_eq!(agg.holders_count, 1);

        // Items listing index (drives /assets/identities/did_ckb/items).
        let ids = store
            .list_identity_ids_by_collection(&DID_CKB_SENTINEL_COLLECTION, None, 10)
            .unwrap();
        assert_eq!(ids, vec![item_id.clone()]);

        // Outpoint → id mapping used by the live consume path.
        let mapped = writer
            .get_spore_id_by_outpoint(&tx_hash, 0)
            .unwrap()
            .expect("outpoint mapping");
        assert_eq!(mapped, item_id);
    }

    /// Real live-testnet did:ckb cells carry 20-byte type-script args (31 of
    /// 421 as of the 2026-08-01 audit). Ids are stored verbatim at their
    /// natural width, so those cells index end-to-end — including the outpoint
    /// reverse index that backs the item's `/activities` route.
    #[test]
    fn test_real_testnet_did_ckb_20_byte_item_id_roundtrips_identity_store() {
        let network = crate::parser::registry::Network::Testnet;
        use crate::parser::test_helpers::real_did_ckb;

        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        // Real testnet cell 0x1d43c10b…:0 with a 20-byte args item id.
        let (output, _data_hex) = real_did_ckb::cell_20();
        let parsed = crate::parser::did_ckb::DidCkbParser::parse_did_cell(network, &output)
            .expect("real 20-byte-args did:ckb output must be classified");
        let tx_hash = crate::rpc::parse_hex_to_bytes(real_did_ckb::CELL_20_TX_HASH);
        let item_id = crate::rpc::parse_hex_to_bytes(real_did_ckb::CELL_20_ARGS);
        assert_eq!(item_id.len(), 20);

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_did_ckb_cell(&parsed, &tx_hash, 0, 21_080_336, &mut batch, &mut state)
            .unwrap();
        batch.commit().unwrap();

        let identity = store
            .get_identity(IdentityStandard::DidCkb, &item_id)
            .unwrap()
            .expect("20-byte item id must be persisted verbatim");
        assert_eq!(identity.standard, IdentityStandard::DidCkb);
        assert!(identity.is_live);
        assert_eq!(identity.created_at_block, 21_080_336);

        let ids = store
            .list_identity_ids_by_collection(&DID_CKB_SENTINEL_COLLECTION, None, 10)
            .unwrap();
        assert_eq!(ids, vec![item_id.clone()]);

        // Forward outpoint map (live consume resolves the item through this)
        // returns the 20-byte id verbatim, not a truncated/absent value.
        assert_eq!(
            writer.get_spore_id_by_outpoint(&tx_hash, 0).unwrap(),
            Some(item_id.clone())
        );
        // Reverse index backs `/assets/identities/did/items/{id}/activities`.
        assert_eq!(
            store
                .list_item_outpoints_by_id(keys::ItemById::DidCkb, &item_id)
                .unwrap(),
            vec![(tx_hash.clone(), 0)]
        );
    }

    /// The writer's guard: a did:ckb item handed to it with an id the item
    /// rule refuses (`DidCkbParser::is_item_id`: outside 20..=32 bytes) fails
    /// fast before any write. No chain data reaches it since lane "rvom
    /// harvest", P2d (a cell with such type args is an ordinary cell before
    /// any writer: `tests/rollback_property.rs`,
    /// `a_did_ckb_typed_cell_whose_type_args_are_no_id_is_an_ordinary_cell_on_both_sync_paths`);
    /// this test hands the writer the id by hand.
    #[test]
    fn test_did_ckb_item_id_outside_indexable_width_fails_fast_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let tx_hash = vec![0x7A; 32];

        for bad_id in [Vec::new(), vec![0x01; 19], vec![0x01; 33]] {
            let mut batch = StoreBatch::new(writer.store());
            let mut state = writer.new_spore_batch_state(
                SharedEntityStatsOverlay::standalone(writer.store()).unwrap(),
            );
            let err = writer
                .insert_did_ckb_cell(
                    &make_parsed_did(&bad_id, &[0xE1; 32]),
                    &tx_hash,
                    0,
                    500,
                    &mut batch,
                    &mut state,
                )
                .expect_err("unindexable item id width must fail fast");
            let message = err.to_string();
            assert!(
                message.contains("item id width is not indexable"),
                "error must name the constraint: {message}"
            );
            assert!(
                message.contains(&hex::encode(&tx_hash)),
                "error must locate the cell: {message}"
            );
            batch.commit().unwrap();

            // Rejected before any write: no partial identity state. (An id of
            // 0 or 33 bytes has no `identity_data` key to read it under — the
            // encoder takes 1 to 32 — so "no partial identity state" is "no
            // identity row at all", which says it for every width.)
            assert!(store.list_identities(usize::MAX).unwrap().is_empty());
            assert!(store
                .get_identity_collection_aggregate(&DID_CKB_SENTINEL_COLLECTION)
                .unwrap()
                .is_none());
        }
    }

    #[test]
    fn test_get_spore_hourly_transfer_errors_on_invalid_existing_value_length() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());

        let cluster_id = vec![0xCC; 32];
        let key = ckbadger_store::keys::encode_spore_hourly_key(&cluster_id, 5);
        let mut seed = StoreBatch::new(writer.store());
        seed.put_stats(&key, &[1, 2, 3, 4, 5]);
        seed.commit().unwrap();

        let err = state
            .stats
            .current_hourly(writer.store(), &key)
            .unwrap_err();
        assert!(err
            .to_string()
            .contains("invalid entity hourly transfer value length"));
    }

    #[test]
    fn test_consume_did_ckb_cell_marks_identity_consumed() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let did_id = vec![0xF1; 32];
        let owner = vec![0xA2; 32];

        {
            let mut batch = StoreBatch::new(writer.store());
            let mut state = writer.new_spore_batch_state(
                SharedEntityStatsOverlay::standalone(writer.store()).unwrap(),
            );
            writer
                .insert_did_ckb_cell(
                    &make_parsed_did(&did_id, &owner),
                    &[0x22; 32],
                    0,
                    300,
                    &mut batch,
                    &mut state,
                )
                .unwrap();
            batch.commit().unwrap();
        }

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        let result = writer
            .consume_spore(
                Some(IdentityStandard::DidCkb),
                &did_id,
                301,
                &[0x23; 32],
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        // Identities return None (no collection hierarchy)
        assert!(result.is_none());

        let identity = store
            .get_identity(IdentityStandard::DidCkb, &did_id)
            .unwrap()
            .expect("identity exists");
        assert!(!identity.is_live);
        assert!(identity.owner_lock_hash.is_none());
    }

    #[test]
    fn test_insert_spore_cell_errors_on_cluster_total_count_overflow() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let cluster_id = vec![0xB1; 32];
        let spore_id = vec![0xB2; 32];
        let owner = vec![0xB3; 32];

        {
            let mut seed = StoreBatch::new(&store);
            seed.put_cluster_aggregate(
                &cluster_id,
                &ClusterAggregate {
                    total_count: i64::MAX,
                    live_count: 0,
                    ..Default::default()
                },
            );
            seed.commit().unwrap();
        }

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        let err = writer
            .insert_spore_cell(
                &make_parsed_spore(&spore_id, &cluster_id, &owner),
                &[0x31; 32],
                0,
                400,
                14_400_000,
                &mut batch,
                &mut state,
            )
            .unwrap_err();
        assert!(
            err.to_string().contains("cluster total_count overflow"),
            "expected overflow error, got: {}",
            err
        );
    }

    #[test]
    fn test_insert_spore_cell_errors_on_spore_hourly_transfer_overflow() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let cluster_id = vec![0xC1; 32];
        let spore_id = vec![0xC2; 32];
        let owner = vec![0xC3; 32];
        let hour_bucket = 8i64;
        let timestamp_ms = hour_bucket * 3_600_000;

        {
            let mut seed = StoreBatch::new(&store);
            seed.put_spore(&spore_id, &make_spore_entry(&cluster_id, &owner));
            seed.put_cluster_aggregate(
                &cluster_id,
                &ClusterAggregate {
                    total_count: 1,
                    live_count: 1,
                    owner_count: 1,
                    pure_ckb_count: 1,
                    ..Default::default()
                },
            );
            seed.put_cluster_owner_count(&cluster_id, &owner, 1);
            seed.put_spore_hourly_transfer(&cluster_id, hour_bucket, i64::MAX);
            seed.commit().unwrap();
        }

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        let err = writer
            .insert_spore_cell(
                &make_parsed_spore(&spore_id, &cluster_id, &owner),
                &[0x41; 32],
                0,
                500,
                timestamp_ms,
                &mut batch,
                &mut state,
            )
            .unwrap_err();
        // The overflow guard now lives on the single overlay path; it still
        // fails fast and still names the cluster, hour and spore.
        assert!(
            err.to_string().contains("entity hourly transfer overflow")
                && err.to_string().contains("spore_hourly cluster_id="),
            "expected hourly overflow error, got: {}",
            err
        );
    }

    #[test]
    fn test_insert_did_ckb_updates_identity_collection_aggregate() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let spore_id_a = vec![0x01; 32];
        let spore_id_b = vec![0x02; 32];
        let owner_a = vec![0xA1; 32];
        let owner_b = vec![0xB2; 32];
        let tx_hash_a = vec![0xF1; 32];
        let tx_hash_b = vec![0xF2; 32];

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_did_ckb_cell(
                &make_parsed_did(&spore_id_a, &owner_a),
                &tx_hash_a,
                0,
                100,
                &mut batch,
                &mut state,
            )
            .unwrap();
        writer
            .insert_did_ckb_cell(
                &make_parsed_did(&spore_id_b, &owner_b),
                &tx_hash_b,
                0,
                100,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        let agg = store
            .get_identity_collection_aggregate(&DID_CKB_SENTINEL_COLLECTION)
            .unwrap()
            .expect("identity aggregate should exist");
        assert_eq!(agg.total_count, 2);
        assert_eq!(agg.live_count, 2);
        assert_eq!(agg.holders_count, 2);
        assert_eq!(agg.standard, IdentityStandard::DidCkb);
    }

    /// Re-sync round D, round 2, R1: a consumed did:ckb or `.bit Cell` cell
    /// whose out-point row names an item `identity_data` holds no row of is
    /// the store contradicting itself: an error naming the out point, the
    /// standard and the id, as the bulk sync's. RED at bb079dc5: `Ok(None)`.
    #[test]
    fn a_consumed_identity_cell_whose_item_has_no_row_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        for (standard, id) in [
            (IdentityStandard::DidCkb, vec![0x71; 32]),
            (IdentityStandard::BitCell, vec![0x72; 32]),
        ] {
            let mut batch = StoreBatch::new(writer.store());
            let mut state = writer.new_spore_batch_state(
                SharedEntityStatsOverlay::standalone(writer.store()).unwrap(),
            );
            let error = writer
                .consume_spore(Some(standard), &id, 7, &[0x73; 32], &mut batch, &mut state)
                .map(|_| ())
                .unwrap_err()
                .to_string();
            assert!(
                error.contains(&format!(
                    "missing {} identity during consume: id=0x{}",
                    standard.as_str(),
                    hex::encode(&id)
                )),
                "{error}"
            );
        }
    }

    /// Re-sync round E, round 4, J5: a consumed Spore cell whose id names a
    /// Cluster's entry is the store contradicting itself, the bulk sync's
    /// refusal on the live path too (one check). No chain reaches it: a
    /// Spore's and a Cluster's ids are each their creation's Type ID.
    #[test]
    fn a_consumed_spore_cell_whose_id_names_a_cluster_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let cluster_id = vec![0x75; 32];
        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_spore_cluster(
                &ParsedClusterCell {
                    cluster_id: cluster_id.clone(),
                    type_script_hash: vec![0x76; 32],
                    name: Some("c".to_string()),
                    description: None,
                    owner_lock_hash: vec![0x77; 32],
                },
                7,
                &[0x78; 32],
                &mut batch,
                &mut state,
            )
            .unwrap();
        let error = writer
            .consume_spore(None, &cluster_id, 8, &[0x79; 32], &mut batch, &mut state)
            .map(|_| ())
            .unwrap_err()
            .to_string();
        assert!(
            error.starts_with(&format!(
                "consume_spore expected spore entry, found SporeCluster: spore_id=0x{}",
                hex::encode(&cluster_id)
            )),
            "{error}"
        );
    }

    /// Re-sync round E, round 2, F3 (the Spore's twin of round D's R1): a
    /// consumed Spore cell whose out-point row names a Spore `spore_data`
    /// holds no row of is the store contradicting itself: an error naming the
    /// id (the caller names the consumed cell), as the bulk sync's.
    #[test]
    fn a_consumed_spore_cell_whose_spore_has_no_row_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        let error = writer
            .consume_spore(None, &[0x74; 32], 7, &[0x73; 32], &mut batch, &mut state)
            .map(|_| ())
            .unwrap_err()
            .to_string();
        assert!(
            error.starts_with(&format!(
                "missing spore during consume: spore_id=0x{}: the consumed cell names it",
                hex::encode([0x74; 32])
            )),
            "{error}"
        );
    }

    #[test]
    fn test_consume_did_ckb_decrements_identity_aggregate() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let spore_id = vec![0x01; 32];
        let owner = vec![0xA1; 32];
        let tx_hash = vec![0xF1; 32];

        // Insert
        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_did_ckb_cell(
                &make_parsed_did(&spore_id, &owner),
                &tx_hash,
                0,
                100,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        // Consume
        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        let result = writer
            .consume_spore(
                Some(IdentityStandard::DidCkb),
                &spore_id,
                200,
                &[0xFF; 32],
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        // consume_spore returns None for identities (no collection hierarchy)
        assert!(result.is_none());

        let agg = store
            .get_identity_collection_aggregate(&DID_CKB_SENTINEL_COLLECTION)
            .unwrap()
            .expect("identity aggregate should exist");
        assert_eq!(agg.total_count, 1);
        assert_eq!(agg.live_count, 0);
        assert_eq!(agg.holders_count, 0);
    }

    #[test]
    fn test_did_ckb_same_owner_two_identities_holders_count_is_one() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let owner = vec![0xA1; 32];

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_did_ckb_cell(
                &make_parsed_did(&[0x01; 32], &owner),
                &[0xF1; 32],
                0,
                100,
                &mut batch,
                &mut state,
            )
            .unwrap();
        writer
            .insert_did_ckb_cell(
                &make_parsed_did(&[0x02; 32], &owner),
                &[0xF2; 32],
                1,
                100,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        let agg = store
            .get_identity_collection_aggregate(&DID_CKB_SENTINEL_COLLECTION)
            .unwrap()
            .unwrap();
        assert_eq!(agg.total_count, 2);
        assert_eq!(agg.live_count, 2);
        assert_eq!(agg.holders_count, 1, "same owner should count as 1 holder");
    }

    #[test]
    fn test_reactivate_did_ckb_increments_live_count_not_total() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let spore_id = vec![0x01; 32];
        let owner = vec![0xA1; 32];

        // Insert
        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_did_ckb_cell(
                &make_parsed_did(&spore_id, &owner),
                &[0xF1; 32],
                0,
                100,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        // Consume
        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .consume_spore(
                Some(IdentityStandard::DidCkb),
                &spore_id,
                200,
                &[0xFF; 32],
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        // Reactivate
        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_did_ckb_cell(
                &make_parsed_did(&spore_id, &owner),
                &[0xF3; 32],
                0,
                300,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        let agg = store
            .get_identity_collection_aggregate(&DID_CKB_SENTINEL_COLLECTION)
            .unwrap()
            .unwrap();
        assert_eq!(
            agg.total_count, 1,
            "reactivation should not increment total"
        );
        assert_eq!(agg.live_count, 1);
        assert_eq!(agg.holders_count, 1);
    }

    #[test]
    fn test_insert_clusterless_spore_uses_sole_spores_sentinel() {
        use ckbadger_store::types::SOLE_SPORES_SENTINEL_COLLECTION;

        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());

        let spore_id = [0x11u8; 32];
        let owner = [0x22u8; 32];
        let tx_hash = [0x33u8; 32];

        let spore = make_parsed_spore_no_cluster(&spore_id, &owner);
        writer
            .insert_spore_cell(&spore, &tx_hash, 0, 100, 100_000, &mut batch, &mut state)
            .unwrap();

        // Verify the spore was stored with the sentinel collection_id
        let cached = state
            .spores
            .get(spore_id.as_slice())
            .unwrap()
            .as_ref()
            .unwrap();
        assert_eq!(
            cached.collection_id.as_deref(),
            Some(SOLE_SPORES_SENTINEL_COLLECTION.as_slice()),
            "clusterless spore must get SOLE_SPORES_SENTINEL_COLLECTION"
        );

        // Verify cluster aggregate was updated
        let agg = state
            .cluster_aggs
            .get(SOLE_SPORES_SENTINEL_COLLECTION.as_slice())
            .expect("sentinel aggregate must exist");
        assert_eq!(agg.total_count, 1);
        assert_eq!(agg.live_count, 1);
        assert_eq!(agg.owner_count, 1);
    }

    #[test]
    fn test_consume_clusterless_spore_returns_sentinel_and_decrements() {
        use ckbadger_store::types::SOLE_SPORES_SENTINEL_COLLECTION;

        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());

        let spore_id = [0x11u8; 32];
        let owner = [0x22u8; 32];
        let tx_hash = [0x33u8; 32];

        // Insert a clusterless spore
        let spore = make_parsed_spore_no_cluster(&spore_id, &owner);
        writer
            .insert_spore_cell(&spore, &tx_hash, 0, 100, 100_000, &mut batch, &mut state)
            .unwrap();

        // Consume it
        let result = writer
            .consume_spore(None, &spore_id, 101, &[0x44u8; 32], &mut batch, &mut state)
            .unwrap();

        // Should return the sentinel collection_id
        assert_eq!(
            result.as_deref(),
            Some(SOLE_SPORES_SENTINEL_COLLECTION.as_slice()),
            "consuming a clusterless spore must return SOLE_SPORES_SENTINEL_COLLECTION"
        );

        // Aggregate: total_count stays 1, live_count decremented to 0
        let agg = state
            .cluster_aggs
            .get(SOLE_SPORES_SENTINEL_COLLECTION.as_slice())
            .expect("sentinel aggregate must exist");
        assert_eq!(agg.total_count, 1);
        assert_eq!(agg.live_count, 0);
        assert_eq!(agg.owner_count, 0);
    }

    #[test]
    fn test_apply_cluster_capacity_deltas_updates_aggregate() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let store = Arc::new(store);
        let writer = BatchWriter::new(store.clone(), store.clone());

        let cluster_a = vec![0x11u8; 32];
        let cluster_b = vec![0x22u8; 32];

        // Seed cluster_a with existing aggregate
        {
            let mut batch = StoreBatch::new(writer.store());
            batch.put_cluster_aggregate(
                &cluster_a,
                &ClusterAggregate {
                    total_count: 5,
                    live_count: 3,
                    ..Default::default()
                },
            );
            batch.commit().unwrap();
        }

        // Apply capacity deltas across two dates for cluster_a, one for cluster_b
        let mut changes: HashMap<(Vec<u8>, u32), (i128, i128)> = HashMap::new();
        changes.insert((cluster_a.clone(), 20260101), (1000, 400));
        changes.insert((cluster_a.clone(), 20260102), (500, 200));
        changes.insert((cluster_b.clone(), 20260101), (300, 100));

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .apply_cluster_capacity_deltas(&changes, &mut batch, &mut state)
            .unwrap();
        batch.commit().unwrap();

        let agg_a = store.get_cluster_aggregate(&cluster_a).unwrap().unwrap();
        assert_eq!(agg_a.owned_capacity, 1500);
        assert_eq!(agg_a.owned_knowledge, 600);
        assert_eq!(agg_a.total_count, 5); // unchanged
        assert_eq!(agg_a.live_count, 3); // unchanged

        let agg_b = store.get_cluster_aggregate(&cluster_b).unwrap().unwrap();
        assert_eq!(agg_b.owned_capacity, 300);
        assert_eq!(agg_b.owned_knowledge, 100);
    }

    /// Flip the first bytes of every SST file under `dir`. A block-based table
    /// starts with its data blocks, so the next read of a row in one fails
    /// RocksDB's block checksum: a real read error, not a fake store.
    fn corrupt_sst_data_blocks(dir: &std::path::Path) -> usize {
        use std::io::{Read, Seek, SeekFrom, Write};

        let mut corrupted = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("sst") {
                continue;
            }
            let mut file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&path)
                .unwrap();
            let mut head = [0u8; 16];
            file.read_exact(&mut head).unwrap();
            for byte in &mut head {
                *byte ^= 0xFF;
            }
            file.seek(SeekFrom::Start(0)).unwrap();
            file.write_all(&head).unwrap();
            file.sync_all().unwrap();
            corrupted += 1;
        }
        corrupted
    }

    /// a5241239: a failed read of an outpoint reverse-index row's previous
    /// value stops the write. Journaling it as `None` ("the row did not
    /// exist") would make a rollback delete a row that had a value — here,
    /// the forward row already sitting at the outpoint being written. Spore,
    /// did:ckb, `.bit Cell` and `.cell` all write these rows through
    /// `put_object_outpoint_rows`; the block journal reads their previous
    /// values when the batch stages it, and that read's failure fails the
    /// batch with the CF and key.
    #[test]
    fn a_failed_outpoint_previous_value_read_stops_the_batch_instead_of_journaling_absent() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let item_id = [0x5C; 20];
        let tx_hash = [0xBB; 32];

        let mut seed = StoreBatch::new(writer.store());
        seed.put_item_outpoint(keys::ItemById::DidCkb, &tx_hash, 0, &item_id);
        seed.commit().unwrap();
        store.flush_all_memtables().unwrap();
        assert!(
            corrupt_sst_data_blocks(dir.path()) > 0,
            "the seeded outpoint row must live in an SST for the read to fail"
        );

        let block_overlay = ckbadger_store::SharedBlockOverlay::new(writer.store()).unwrap();
        let mut batch = StoreBatch::journaled(writer.store(), &block_overlay, 0);
        let mut state = writer
            .new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .put_object_outpoint_rows(
                keys::ItemById::DidCkb,
                &item_id,
                &tx_hash,
                0,
                &mut batch.at(100),
                &mut state,
            )
            .unwrap();
        let mut counters = std::collections::HashMap::new();
        let err = batch
            .stage_journal(&mut |block| {
                ckbadger_store::block_overlay::journal_seq(&mut counters, block)
            })
            .expect_err("a failed previous-value read must not be journaled as an absent row");
        // Both rows `put_object_outpoint_rows` writes sit in the corrupted
        // SSTs (C-4b: one CF each); the overlay names whichever read failed
        // first, with its CF and key.
        let message = format!("{err:#}");
        let named =
            |cf: &str, key: &[u8]| message.contains(&format!("cf={cf} key=0x{}", hex::encode(key)));
        assert!(
            named(
                ckbadger_store::CF_OBJECT_OUTPOINTS,
                &keys::encode_spore_outpoint_key(&tx_hash, 0)
            ) || named(
                ckbadger_store::CF_OBJECT_OUTPOINT_BY_ID,
                &keys::encode_item_outpoint_by_id_key(
                    keys::ItemById::DidCkb,
                    &item_id,
                    &tx_hash,
                    0
                )
            ),
            "{message}"
        );
    }
}
