use crate::parser::registry::Network;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use rustc_hash::FxHashMap;

use anyhow::{anyhow, bail, Context, Result};
use ckbadger_store::keys;
use ckbadger_store::store::{
    CF_DOTCELL_NAME_BY_OWNER, CF_DOTCELL_RING, CF_IDENTITY_BY_COLLECTION, CF_MNFT_BY_COLLECTION,
    CF_STATS_IDENTITY,
};
use ckbadger_store::types::{
    ClusterAggregate, ClusterDailyDelta, CompositionTier, DotCellRingRoot,
    IdentityCollectionAggregate, IdentityEntry, IdentityExtra, IdentityStandard,
    MnftCollectionAggregate, MnftDailyDelta, MnftTypeIndex, ObjectEntry, ObjectExtra,
    ObjectStandard, SporeDailyDelta, SporeTypeIndex, BIT_CELL_SENTINEL_COLLECTION,
    DID_CKB_SENTINEL_COLLECTION, DOTBIT_SENTINEL_COLLECTION, DOTCELL_SENTINEL_COLLECTION,
    SOLE_SPORES_SENTINEL_COLLECTION,
};
use ckbadger_store::{
    CkbadgerStore, CF_CLUSTER_AGG, CF_IDENTITY_AGG, CF_IDENTITY_DATA, CF_MNFT_COLLECTION_AGG,
    CF_MNFT_DATA, CF_OBJECT_OUTPOINTS, CF_OBJECT_OUTPOINT_BY_ID, CF_SPORE_BY_CLUSTER,
    CF_SPORE_DATA, CF_STATS_MNFT, CF_STATS_SPORE,
};
use rocksdb::IteratorMode;

use super::{BulkReducer, ReducerContext};
use crate::db::writer::dotbit::{IdentityActionState, IdentityTxItems, ItemCellStandard};
use crate::parser::analyze_spore_media_profile;
use crate::rpc::BlockResponseWithCycles;
use crate::sync::bulk_build::binary_facts::build_bulk_facts_arena_from_rpc_blocks;
use crate::sync::bulk_build::facts::{
    CellFacts, CellProtocolFacts, Reread, ResolvedInputFacts, ResolvedTxFacts,
};
use crate::sync::bulk_build::interner::IdentityInterner;
use crate::sync::bulk_build::materialize::{MaterializedRow, Materializer};
use crate::sync::bulk_build::sequencer::BulkSequencer;
use ckbadger_store::types::AssetAction;

#[derive(Debug, Default)]
pub(crate) struct ObjectOwner {
    spore_entries: BTreeMap<Vec<u8>, ObjectEntry>,
    mnft_entries: BTreeMap<Vec<u8>, ObjectEntry>,
    /// `CF_IDENTITY_DATA` rows, keyed by the row's key `standard ‖ id`
    /// (`keys::encode_identity_data_key`), so iteration is the emitted key
    /// order; looked up by a key built on the stack. Two standards' items of
    /// one id are two entries (re-sync round D).
    identities: BTreeMap<Vec<u8>, IdentityEntry>,
    cluster_aggs: BTreeMap<Vec<u8>, ClusterAggregate>,
    object_collection_aggs: BTreeMap<Vec<u8>, MnftCollectionAggregate>,
    did_agg: Option<IdentityCollectionAggregate>,
    dotbit_agg: Option<IdentityCollectionAggregate>,
    bit_cell_agg: Option<IdentityCollectionAggregate>,
    identity_by_collection: BTreeSet<Vec<u8>>,
    spore_by_cluster: BTreeSet<Vec<u8>>,
    stats_spore_rows: BTreeMap<Vec<u8>, Vec<u8>>,
    mnft_by_collection: BTreeSet<Vec<u8>>,
    mnft_owner_counts: BTreeMap<(Vec<u8>, Vec<u8>), i64>,
    /// `CF_OBJECT_OUTPOINTS` rows: kind ‖ outpoint → object id (spore items,
    /// mNFT classes and tokens, `.bit` accounts).
    object_outpoints: BTreeMap<Vec<u8>, Vec<u8>>,
    /// `CF_OBJECT_OUTPOINT_BY_ID` rows: kind ‖ id ‖ outpoint → empty (`None`),
    /// or the identity's `AssetAction` byte; the row value is built at emit,
    /// so reduce allocates nothing per outpoint for it (finding 23).
    object_outpoint_by_id: BTreeMap<Vec<u8>, Option<u8>>,
    mnft_type_indexes: BTreeMap<Vec<u8>, MnftTypeIndex>,
    mnft_hourly_transfers: BTreeMap<Vec<u8>, i64>,
    spore_hourly_transfers: BTreeMap<Vec<u8>, i64>,
    did_owner_counts: BTreeMap<Vec<u8>, i64>,
    dotcell_agg: Option<IdentityCollectionAggregate>,
    /// Per-owner live counts keyed by the owner's 20-byte prefix (the whole
    /// owner under data layout 3, the first 20 bytes of the whole lock hash
    /// under layout 4), NOT by a lock hash.
    dotcell_owner_counts: BTreeMap<Vec<u8>, i64>,
    /// `CF_DOTCELL_NAME_BY_OWNER` keys: owner prefix ‖ name_id.
    dotcell_name_by_owner: BTreeSet<Vec<u8>>,
    dotcell_rings: BTreeMap<Vec<u8>, DotCellRingRoot>,
    dotbit_owner_counts: BTreeMap<Vec<u8>, i64>,
    bit_cell_owner_counts: BTreeMap<Vec<u8>, i64>,
    dotbit_hourly_transfers: BTreeMap<Vec<u8>, i64>,
    cluster_owner_counts: BTreeMap<(Vec<u8>, Vec<u8>), i64>,
    /// Daily capacity deltas keyed by (collection_id, date_yyyymmdd).
    /// Mirrors `object_daily_changes` in the live pipeline.
    object_daily_deltas: BTreeMap<(Vec<u8>, u32), (i128, i128)>,
    spore_daily_deltas: BTreeMap<(Vec<u8>, u32), (i128, i128)>,
    cluster_daily_deltas: BTreeMap<(Vec<u8>, u32), (i128, i128)>,
    /// The `.bit`, did:ckb and `.bit Cell` collection activity rows of the
    /// batch being reduced, in transaction order: built here, where the
    /// transaction's item cells are reduced, and taken by the engine after
    /// the batch ([`Self::take_identity_collection_rows`]) to be written with
    /// the batch's history rows. Empty between batches.
    identity_collection_rows: Vec<IdentityCollectionRow>,
}

/// One collection activity row of an item-cell identity standard (`.bit`,
/// did:ckb, `.bit Cell`) the object reducer built for a transaction of the
/// batch, with the position and the UTC+8 stats day of its block (the day
/// its `collection_activity_daily` row counts it on).
#[derive(Debug, Clone)]
pub(crate) struct IdentityCollectionRow {
    pub(crate) standard: ItemCellStandard,
    pub(crate) block_number: i64,
    pub(crate) tx_index: i32,
    pub(crate) day: u32,
    pub(crate) entry: ckbadger_store::types::ObjectCollectionActivityEntry,
}

struct ConsumedObjectActions<'a> {
    spores: &'a BTreeSet<Vec<u8>>,
    mnft_tokens: &'a BTreeSet<Vec<u8>>,
    identities: &'a BTreeMap<(IdentityStandard, &'a [u8]), ConsumedIdentityAction<'a>>,
}

struct ConsumedIdentityAction<'a> {
    state: IdentityActionState,
    // Hourly .bit transfers use the resolved input lock, while item actions
    // use stored pre-consumption state. Keep these two sources explicit.
    dotbit_input_owner: Option<&'a [u8]>,
}

impl BulkReducer for ObjectOwner {
    fn flush_sealed(&mut self, materializer: &mut Materializer<'_>) -> Result<()> {
        materializer.stream_sealed_aggregate_rows_bounded(|sink| {
            self.emit_sealed_rows(|row| sink.push(row))
        })
    }

    fn apply_tx(&mut self, tx: &ResolvedTxFacts<'_>, ctx: &ReducerContext<'_>) -> Result<()> {
        // The items the transaction froze (store layout 15): their rows get
        // the unread mark; their inputs carry no facts, so nothing below
        // consumes them.
        if let Some(unread) = tx.unread.as_deref() {
            for frozen in &unread.frozen {
                self.freeze(frozen).with_context(|| consuming_tx(tx))?;
            }
        }
        let date_yyyymmdd = keys::timestamp_ms_to_date(tx.chain_time_ms);
        // The frozen items the transaction reads back with their consumed
        // side (store layout 15, the way back): their frozen state is a
        // consumed item of this transaction, as a consumed input's would be
        // (the late consume of their rows is the inserts', where the row
        // they read carries the mark).
        let rereads: &[Reread] = tx
            .unread
            .as_deref()
            .map_or(&[], |unread| unread.rereads.as_slice());
        let consumed_items = tx
            .resolved_inputs
            .iter()
            .filter_map(|input| input.protocol_facts.as_ref())
            .chain(rereads.iter().map(|reread| &reread.facts));
        let mnft_tokens_consumed_in_tx = consumed_items
            .clone()
            .filter_map(|facts| match facts {
                CellProtocolFacts::MnftToken(token) => Some(token.token_id.clone()),
                _ => None,
            })
            .collect::<BTreeSet<_>>();
        let spores_consumed_in_tx = consumed_items
            .filter_map(|facts| match facts {
                CellProtocolFacts::Spore(spore) => Some(spore.spore_id.to_vec()),
                _ => None,
            })
            .collect::<BTreeSet<_>>();
        let mut consumed_for_actions = BTreeMap::new();
        // The identity items (`.bit` AccountCells, did:ckb items, `.bit
        // Cell`s) the transaction consumed and created, by standard, each
        // created one with the action its insert records on its out point:
        // each standard's collection activity row.
        let mut identity_items: BTreeMap<ItemCellStandard, IdentityTxItems> = BTreeMap::new();
        for input in &tx.resolved_inputs {
            let id: Option<(IdentityStandard, ItemCellStandard, &[u8])> =
                match &input.protocol_facts {
                    Some(CellProtocolFacts::Dotbit(item)) => Some((
                        IdentityStandard::DotBit,
                        ItemCellStandard::DotBit,
                        &item.account_id,
                    )),
                    Some(CellProtocolFacts::DidCkb(item)) => Some((
                        IdentityStandard::DidCkb,
                        ItemCellStandard::DidCkb,
                        &item.did_id,
                    )),
                    Some(CellProtocolFacts::BitCell(item)) => Some((
                        IdentityStandard::BitCell,
                        ItemCellStandard::BitCell,
                        &item.identity_id,
                    )),
                    _ => None,
                };
            let id = id.map(|(standard, item_standard, id)| {
                identity_items
                    .entry(item_standard)
                    .or_insert_with(|| IdentityTxItems::new(item_standard))
                    .record_consumed(id);
                (standard, id)
            });
            if let Some((standard, id)) = id {
                // The consumed item's row, which its cell's facts name: the
                // live path's error, naming the consumed cell (re-sync round
                // D, round 2, R1).
                let previous = self
                    .identities
                    .get(keys::encode_identity_data_key(standard, id).as_slice())
                    .ok_or_else(|| {
                        crate::db::writer::dotbit::missing_identity_at_consume(standard, id)
                    })
                    .with_context(|| {
                        crate::db::writer::dotbit::consumed_cell(
                            &input.outpoint.tx_hash,
                            input.outpoint.index,
                        )
                    })
                    .with_context(|| consuming_tx(tx))?;
                // A row already not live (the item's second live cell
                // spent after its first): no consumed state, so a
                // re-creation by this transaction is a Mint, by the row view
                // (lane "protocol drift", S, round 2, R7: the owner's ruling;
                // the live path's consumes record none for such a row).
                if previous.is_live {
                    consumed_for_actions.insert(
                        (standard, id),
                        ConsumedIdentityAction {
                            state: IdentityActionState::from_entry(previous).with_context(
                                || {
                                    format!(
                                        "identity action snapshot: item=0x{} block={} tx=0x{}",
                                        hex::encode(id),
                                        tx.block_number,
                                        hex::encode(tx.tx_hash)
                                    )
                                },
                            )?,
                            dotbit_input_owner: matches!(
                                input.protocol_facts,
                                Some(CellProtocolFacts::Dotbit(_))
                            )
                            .then(|| ctx.resolve_identity(input.lock_script_hash_id)),
                        },
                    );
                }
            }
            if let Some(collection_id) =
                classify_nft_collection_from_protocol(&input.protocol_facts)
            {
                let entry = self
                    .object_daily_deltas
                    .entry((collection_id, date_yyyymmdd))
                    .or_insert((0, 0));
                entry.0 -= i128::from(input.capacity);
                entry.1 -= i128::from(input.occupied_capacity);
            }
            if let Some(CellProtocolFacts::Spore(spore)) = input.protocol_facts.as_ref() {
                self.record_spore_daily_delta(
                    spore.spore_id.as_slice(),
                    spore.cluster_id.as_ref().map(|id| id.as_slice()),
                    date_yyyymmdd,
                    -i128::from(input.capacity),
                    -i128::from(input.occupied_capacity),
                );
            }
            self.apply_input(input).with_context(|| consuming_tx(tx))?;
        }
        for reread in rereads {
            self.reread_consumed_side(reread, &mut identity_items, &mut consumed_for_actions)
                .with_context(|| consuming_tx(tx))?;
        }

        for cell in tx.cells.iter() {
            if let Some(collection_id) = classify_nft_collection_from_protocol(&cell.protocol_facts)
            {
                let type_hash = cell
                    .type_script_hash_id
                    .map(|id| ctx.resolve_identity(id).to_vec())
                    .ok_or_else(|| anyhow!(
                        "object collection cell missing type_script_hash: collection_id=0x{}, outpoint=0x{}:{}, block={}",
                        hex::encode(&collection_id),
                        hex::encode(cell.outpoint.tx_hash),
                        cell.outpoint.index,
                        tx.block_number,
                    ))?;
                self.insert_mnft_type_index(
                    type_hash,
                    &collection_id,
                    &cell.outpoint.tx_hash,
                    tx.block_number,
                )?;
                let entry = self
                    .object_daily_deltas
                    .entry((collection_id, date_yyyymmdd))
                    .or_insert((0, 0));
                entry.0 += i128::from(cell.capacity);
                entry.1 += i128::from(cell.occupied_capacity);
            }
            if let Some(CellProtocolFacts::Spore(spore)) = cell.protocol_facts.as_ref() {
                self.record_spore_daily_delta(
                    spore.spore_id.as_slice(),
                    spore.cluster_id.as_ref().map(|id| id.as_slice()),
                    date_yyyymmdd,
                    i128::from(cell.capacity),
                    i128::from(cell.occupied_capacity),
                );
            }
            self.apply_output(
                cell,
                ctx,
                tx,
                &ConsumedObjectActions {
                    spores: &spores_consumed_in_tx,
                    mnft_tokens: &mnft_tokens_consumed_in_tx,
                    identities: &consumed_for_actions,
                },
                &mut identity_items,
            )?;
        }

        for (standard, items) in &identity_items {
            // The DAS action name is the `.bit` transaction's alone.
            let das_action = tx
                .dotbit_action
                .as_deref()
                .filter(|_| *standard == ItemCellStandard::DotBit);
            if let Some(entry) = crate::db::writer::dotbit::build_identity_tx_activity_entry(
                das_action,
                items,
                &tx.tx_hash,
                &tx.block_hash,
                tx.timestamp_ms,
            ) {
                self.identity_collection_rows.push(IdentityCollectionRow {
                    standard: *standard,
                    block_number: tx.block_number,
                    tx_index: tx.tx_index,
                    day: keys::stats_day_yyyymmdd(tx.chain_time_ms)?,
                    entry,
                });
            }
        }

        Ok(())
    }

    fn materialize_final(&self, materializer: &mut Materializer<'_>) -> Result<()> {
        materializer.materialize_final_snapshot_bounded(|sink| {
            self.emit_snapshot_rows(|row| sink.push(row))
        })
    }
}

impl ObjectOwner {
    pub(crate) fn emit_sealed_rows<F>(&self, mut emit: F) -> Result<()>
    where
        F: FnMut(MaterializedRow) -> Result<()>,
    {
        for (key, value) in &self.stats_spore_rows {
            emit(MaterializedRow::new(
                CF_STATS_SPORE,
                key.clone(),
                value.clone(),
            ))?;
        }
        for (key, count) in &self.spore_hourly_transfers {
            emit(MaterializedRow::new(
                CF_STATS_SPORE,
                key.clone(),
                count.to_le_bytes().to_vec(),
            ))?;
        }
        for (type_hash, index) in &self.mnft_type_indexes {
            emit(MaterializedRow::new(
                CF_STATS_MNFT,
                keys::encode_object_type_index_key(type_hash).to_vec(),
                bincode::serialize(index)?,
            ))?;
        }
        for (key, count) in &self.mnft_hourly_transfers {
            emit(MaterializedRow::new(
                CF_STATS_MNFT,
                key.clone(),
                count.to_le_bytes().to_vec(),
            ))?;
        }
        for (key, count) in &self.dotbit_hourly_transfers {
            emit(MaterializedRow::new(
                CF_STATS_MNFT,
                key.clone(),
                count.to_le_bytes().to_vec(),
            ))?;
        }
        for ((collection_id, date), (cap_delta, know_delta)) in &self.object_daily_deltas {
            if *cap_delta == 0 && *know_delta == 0 {
                continue;
            }
            emit(MaterializedRow::new(
                CF_STATS_MNFT,
                keys::encode_object_daily_key(collection_id, *date).to_vec(),
                bincode::serialize(&MnftDailyDelta {
                    owned_capacity_delta: *cap_delta,
                    owned_knowledge_delta: *know_delta,
                })?,
            ))?;
        }
        for ((spore_id, date), (cap_delta, know_delta)) in &self.spore_daily_deltas {
            if *cap_delta == 0 && *know_delta == 0 {
                continue;
            }
            emit(MaterializedRow::new(
                CF_STATS_SPORE,
                keys::encode_spore_daily_key(spore_id, *date).to_vec(),
                bincode::serialize(&SporeDailyDelta {
                    owned_capacity_delta: *cap_delta,
                    owned_knowledge_delta: *know_delta,
                })?,
            ))?;
        }
        for ((cluster_id, date), (cap_delta, know_delta)) in &self.cluster_daily_deltas {
            if *cap_delta == 0 && *know_delta == 0 {
                continue;
            }
            emit(MaterializedRow::new(
                CF_STATS_SPORE,
                keys::encode_cluster_daily_key(cluster_id, *date).to_vec(),
                bincode::serialize(&ClusterDailyDelta {
                    owned_capacity_delta: *cap_delta,
                    owned_knowledge_delta: *know_delta,
                })?,
            ))?;
        }
        for ((class_id, lock_hash), count) in &self.mnft_owner_counts {
            if *count <= 0 {
                continue;
            }
            emit(MaterializedRow::new(
                CF_STATS_MNFT,
                keys::encode_object_collection_owner_key(class_id, lock_hash).to_vec(),
                count.to_le_bytes().to_vec(),
            ))?;
        }
        Ok(())
    }

    #[cfg(test)]
    fn build_sealed_rows(&self) -> Result<Vec<MaterializedRow>> {
        let mut rows = Vec::new();
        self.emit_sealed_rows(|row| {
            rows.push(row);
            Ok(())
        })?;
        Ok(rows)
    }

    pub(crate) fn emit_snapshot_rows<F>(&self, mut emit: F) -> Result<()>
    where
        F: FnMut(MaterializedRow) -> Result<()>,
    {
        for (key, id) in &self.object_outpoints {
            emit(MaterializedRow::new(
                CF_OBJECT_OUTPOINTS,
                key.clone(),
                id.clone(),
            ))?;
        }
        for (key, action) in &self.object_outpoint_by_id {
            emit(MaterializedRow::new(
                CF_OBJECT_OUTPOINT_BY_ID,
                key.clone(),
                action.map_or_else(Vec::new, |action| vec![action]),
            ))?;
        }
        for (id, entry) in &self.spore_entries {
            emit(MaterializedRow::new(
                CF_SPORE_DATA,
                id.clone(),
                bincode::serialize(entry)?,
            ))?;
        }
        for key in &self.spore_by_cluster {
            emit(MaterializedRow::new(
                CF_SPORE_BY_CLUSTER,
                key.clone(),
                Vec::new(),
            ))?;
        }
        for (id, entry) in &self.mnft_entries {
            emit(MaterializedRow::new(
                CF_MNFT_DATA,
                id.clone(),
                bincode::serialize(entry)?,
            ))?;
        }
        for key in &self.mnft_by_collection {
            emit(MaterializedRow::new(
                CF_MNFT_BY_COLLECTION,
                key.clone(),
                Vec::new(),
            ))?;
        }
        for (key, entry) in &self.identities {
            emit(MaterializedRow::new(
                CF_IDENTITY_DATA,
                key.clone(),
                bincode::serialize(entry)?,
            ))?;
        }
        for key in &self.identity_by_collection {
            emit(MaterializedRow::new(
                CF_IDENTITY_BY_COLLECTION,
                key.clone(),
                Vec::new(),
            ))?;
        }
        if let Some(agg) = &self.did_agg {
            emit(MaterializedRow::new(
                CF_IDENTITY_AGG,
                DID_CKB_SENTINEL_COLLECTION.to_vec(),
                bincode::serialize(agg)?,
            ))?;
        }
        if let Some(agg) = &self.dotbit_agg {
            emit(MaterializedRow::new(
                CF_IDENTITY_AGG,
                DOTBIT_SENTINEL_COLLECTION.to_vec(),
                bincode::serialize(agg)?,
            ))?;
        }
        if let Some(agg) = &self.bit_cell_agg {
            emit(MaterializedRow::new(
                CF_IDENTITY_AGG,
                BIT_CELL_SENTINEL_COLLECTION.to_vec(),
                bincode::serialize(agg)?,
            ))?;
        }
        if let Some(agg) = &self.dotcell_agg {
            emit(MaterializedRow::new(
                CF_IDENTITY_AGG,
                DOTCELL_SENTINEL_COLLECTION.to_vec(),
                bincode::serialize(agg)?,
            ))?;
        }
        for key in &self.dotcell_name_by_owner {
            emit(MaterializedRow::new(
                CF_DOTCELL_NAME_BY_OWNER,
                key.clone(),
                Vec::new(),
            ))?;
        }
        for (namespace, root) in &self.dotcell_rings {
            emit(MaterializedRow::new(
                CF_DOTCELL_RING,
                namespace.clone(),
                bincode::serialize(root)?,
            ))?;
        }
        for (cluster_id, agg) in &self.cluster_aggs {
            emit(MaterializedRow::new(
                CF_CLUSTER_AGG,
                cluster_id.clone(),
                bincode::serialize(agg)?,
            ))?;
        }
        for (class_id, agg) in &self.object_collection_aggs {
            emit(MaterializedRow::new(
                CF_MNFT_COLLECTION_AGG,
                class_id.clone(),
                bincode::serialize(agg)?,
            ))?;
        }
        for (lock_hash, count) in &self.did_owner_counts {
            if *count <= 0 {
                continue;
            }
            emit(MaterializedRow::new(
                CF_STATS_IDENTITY,
                keys::encode_identity_owner_key(&DID_CKB_SENTINEL_COLLECTION, lock_hash).to_vec(),
                count.to_le_bytes().to_vec(),
            ))?;
        }
        for (lock_hash, count) in &self.dotbit_owner_counts {
            if *count <= 0 {
                continue;
            }
            emit(MaterializedRow::new(
                CF_STATS_IDENTITY,
                keys::encode_identity_owner_key(&DOTBIT_SENTINEL_COLLECTION, lock_hash).to_vec(),
                count.to_le_bytes().to_vec(),
            ))?;
        }
        for (lock_hash, count) in &self.bit_cell_owner_counts {
            if *count <= 0 {
                continue;
            }
            emit(MaterializedRow::new(
                CF_STATS_IDENTITY,
                keys::encode_identity_owner_key(&BIT_CELL_SENTINEL_COLLECTION, lock_hash).to_vec(),
                count.to_le_bytes().to_vec(),
            ))?;
        }
        for (owner20, count) in &self.dotcell_owner_counts {
            if *count <= 0 {
                continue;
            }
            emit(MaterializedRow::new(
                CF_STATS_IDENTITY,
                keys::encode_identity_owner20_key(&DOTCELL_SENTINEL_COLLECTION, owner20).to_vec(),
                count.to_le_bytes().to_vec(),
            ))?;
        }
        Ok(())
    }

    #[cfg(test)]
    fn build_snapshot_rows(&self) -> Result<Vec<MaterializedRow>> {
        let mut rows = Vec::new();
        self.emit_snapshot_rows(|row| {
            rows.push(row);
            Ok(())
        })?;
        Ok(rows)
    }

    #[cfg(test)]
    pub(crate) fn build_final_rows(&self) -> Result<super::super::materialize::OwnerFinalRows> {
        Ok(super::super::materialize::OwnerFinalRows {
            sealed_rows: self.build_sealed_rows()?,
            snapshot_rows: self.build_snapshot_rows()?,
        })
    }

    /// The `.bit`, did:ckb and `.bit Cell` collection activity rows of the
    /// batch just reduced, in transaction order, leaving none: the engine
    /// writes them with the batch's history rows, folds them into their days
    /// and counts them in their collections' activity counts.
    pub(crate) fn take_identity_collection_rows(&mut self) -> Vec<IdentityCollectionRow> {
        std::mem::take(&mut self.identity_collection_rows)
    }

    pub(crate) fn estimated_bytes(&self) -> u64 {
        self.identity_collection_rows
            .iter()
            .map(|row| {
                std::mem::size_of::<IdentityCollectionRow>() as u64
                    + crate::sync::bulk_build::accounting::serialized_bytes(&row.entry)
            })
            .sum::<u64>()
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(&self.spore_entries)
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(&self.mnft_entries)
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(&self.identities)
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(&self.cluster_aggs)
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(
                &self.object_collection_aggs,
            )
            + self
                .did_agg
                .as_ref()
                .map_or(0, crate::sync::bulk_build::accounting::serialized_bytes)
            + self
                .dotbit_agg
                .as_ref()
                .map_or(0, crate::sync::bulk_build::accounting::serialized_bytes)
            + self
                .bit_cell_agg
                .as_ref()
                .map_or(0, crate::sync::bulk_build::accounting::serialized_bytes)
            + self
                .dotcell_agg
                .as_ref()
                .map_or(0, crate::sync::bulk_build::accounting::serialized_bytes)
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(
                &self.dotcell_owner_counts,
            )
            + crate::sync::bulk_build::accounting::btree_set_serialized_bytes(
                &self.dotcell_name_by_owner,
            )
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(&self.dotcell_rings)
            + crate::sync::bulk_build::accounting::btree_set_serialized_bytes(
                &self.identity_by_collection,
            )
            + crate::sync::bulk_build::accounting::btree_set_serialized_bytes(
                &self.spore_by_cluster,
            )
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(
                &self.stats_spore_rows,
            )
            + crate::sync::bulk_build::accounting::btree_set_serialized_bytes(
                &self.mnft_by_collection,
            )
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(
                &self.mnft_owner_counts,
            )
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(
                &self.object_outpoints,
            )
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(
                &self.object_outpoint_by_id,
            )
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(
                &self.mnft_type_indexes,
            )
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(
                &self.mnft_hourly_transfers,
            )
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(
                &self.spore_hourly_transfers,
            )
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(
                &self.did_owner_counts,
            )
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(
                &self.dotbit_owner_counts,
            )
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(
                &self.bit_cell_owner_counts,
            )
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(
                &self.dotbit_hourly_transfers,
            )
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(
                &self.cluster_owner_counts,
            )
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(
                &self.object_daily_deltas,
            )
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(
                &self.spore_daily_deltas,
            )
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(
                &self.cluster_daily_deltas,
            )
    }

    pub(crate) fn apply_identity_activity_count_deltas(
        &mut self,
        deltas: &FxHashMap<Vec<u8>, i64>,
    ) -> Result<()> {
        for (collection_id, delta) in deltas {
            if *delta == 0 {
                continue;
            }
            let (label, agg) = match collection_id.as_slice() {
                x if x == DID_CKB_SENTINEL_COLLECTION => (
                    "did:ckb",
                    self.did_agg
                        .get_or_insert_with(|| IdentityCollectionAggregate {
                            name: Some("did:ckb".to_string()),
                            standard: IdentityStandard::DidCkb,
                            ..IdentityCollectionAggregate::default()
                        }),
                ),
                x if x == DOTBIT_SENTINEL_COLLECTION => (
                    ".bit",
                    self.dotbit_agg
                        .get_or_insert_with(|| IdentityCollectionAggregate {
                            name: Some(".bit".to_string()),
                            standard: IdentityStandard::DotBit,
                            ..IdentityCollectionAggregate::default()
                        }),
                ),
                x if x == BIT_CELL_SENTINEL_COLLECTION => (
                    ".bit Cell",
                    self.bit_cell_agg
                        .get_or_insert_with(|| IdentityCollectionAggregate {
                            name: Some(".bit Cell".to_string()),
                            standard: IdentityStandard::BitCell,
                            ..IdentityCollectionAggregate::default()
                        }),
                ),
                x if x == DOTCELL_SENTINEL_COLLECTION => (
                    ".cell",
                    self.dotcell_agg
                        .get_or_insert_with(|| IdentityCollectionAggregate {
                            name: Some(".cell".to_string()),
                            standard: IdentityStandard::DotCell,
                            ..IdentityCollectionAggregate::default()
                        }),
                ),
                _ => {
                    bail!(
                        "unsupported identity activity delta in object owner: collection_id=0x{} delta={}",
                        hex::encode(collection_id),
                        delta
                    );
                }
            };

            agg.activities_count = checked_next_i64(
                agg.activities_count,
                *delta,
                format_args!("{label} activities_count"),
                collection_id,
                0,
            )?;
        }

        Ok(())
    }

    pub(crate) fn apply_object_activity_count_deltas(
        &mut self,
        deltas: &FxHashMap<Vec<u8>, i64>,
    ) -> Result<()> {
        for (collection_id, delta) in deltas {
            if *delta == 0 {
                continue;
            }
            let agg = match self
                .object_collection_aggs
                .get_mut(collection_id.as_slice())
            {
                Some(agg) => agg,
                None => {
                    // Spore cluster activities share the same activity CF but their
                    // counts live in ClusterAggregate, not MnftCollectionAggregate.
                    // Skip silently if the collection_id belongs to a cluster.
                    if self.cluster_aggs.contains_key(collection_id.as_slice()) {
                        continue;
                    }
                    bail!(
                        "missing object collection aggregate while applying activity_count delta in bulk build: collection_id=0x{} delta={}",
                        hex::encode(collection_id),
                        delta
                    );
                }
            };

            agg.activities_count = checked_next_i64(
                agg.activities_count,
                *delta,
                "object collection activities_count",
                collection_id,
                0,
            )?;
        }

        Ok(())
    }

    /// Mark the row of the item a transaction froze
    /// (`facts::freeze_inputs`, the freeze rule): its unread mark, and its
    /// collection aggregate's count of unread items where one exists for
    /// it. Nothing else about the item changes (store layout 15). An item
    /// whose row is missing is the run contradicting itself: its facts were
    /// live.
    fn freeze(&mut self, frozen: &crate::sync::bulk_build::facts::FrozenInput) -> Result<()> {
        // A row frozen again while frozen (a second live cell of the item
        // spent into a cell the read refuses) keeps its first freeze's mark
        // with the second frozen cell's capacities beside its own, and its
        // aggregate does not count it again (lane "protocol drift", S;
        // `UnreadMark::after_freeze`, which the live writers call alike).
        // `true` when the row was not frozen.
        let mark = |unread: &mut Option<ckbadger_store::UnreadMark>| -> Result<bool> {
            let (mark, first) = ckbadger_store::UnreadMark::after_freeze(*unread, frozen.mark)?;
            *unread = Some(mark);
            Ok(first)
        };
        let missing = |what: &str, id: &[u8]| {
            anyhow!(
                "frozen {what} 0x{} has no row: block={} tx_index={}",
                hex::encode(id),
                frozen.mark.block_number,
                frozen.mark.tx_index
            )
        };
        let count = |unread_count: &mut i64, id: &[u8]| -> Result<()> {
            *unread_count = checked_next_i64(*unread_count, 1, "unread_count freeze", id, 0)?;
            Ok(())
        };
        match &frozen.facts {
            CellProtocolFacts::Spore(spore) => {
                let entry = self
                    .spore_entries
                    .get_mut(spore.spore_id.as_slice())
                    .ok_or_else(|| missing("Spore", &spore.spore_id))?;
                if mark(&mut entry.unread)? {
                    if let Some(agg) = entry
                        .collection_id
                        .as_ref()
                        .and_then(|cluster| self.cluster_aggs.get_mut(cluster))
                    {
                        count(&mut agg.unread_count, &spore.spore_id)?;
                    }
                }
            }
            CellProtocolFacts::Cluster(cluster) => {
                mark(
                    &mut self
                        .spore_entries
                        .get_mut(cluster.cluster_id.as_slice())
                        .ok_or_else(|| missing("Cluster", &cluster.cluster_id))?
                        .unread,
                )?;
            }
            CellProtocolFacts::MnftIssuer(issuer) => {
                mark(
                    &mut self
                        .mnft_entries
                        .get_mut(issuer.issuer_id.as_slice())
                        .ok_or_else(|| missing("m-NFT issuer", &issuer.issuer_id))?
                        .unread,
                )?;
            }
            CellProtocolFacts::MnftClass(class) => {
                mark(
                    &mut self
                        .mnft_entries
                        .get_mut(class.class_id.as_slice())
                        .ok_or_else(|| missing("m-NFT class", &class.class_id))?
                        .unread,
                )?;
            }
            CellProtocolFacts::MnftToken(token) => {
                let first = mark(
                    &mut self
                        .mnft_entries
                        .get_mut(token.token_id.as_slice())
                        .ok_or_else(|| missing("m-NFT token", &token.token_id))?
                        .unread,
                )?;
                if let Some(agg) = self
                    .object_collection_aggs
                    .get_mut(&token.class_id)
                    .filter(|_| first)
                {
                    count(&mut agg.unread_count, &token.token_id)?;
                }
            }
            CellProtocolFacts::DotCell(dotcell) if dotcell.name.is_root() => {
                mark(
                    &mut self
                        .dotcell_rings
                        .get_mut(dotcell.namespace_args.as_slice())
                        .ok_or_else(|| {
                            missing(".cell ring root of namespace", &dotcell.namespace_args)
                        })?
                        .unread,
                )?;
            }
            facts @ (CellProtocolFacts::DidCkb(_)
            | CellProtocolFacts::BitCell(_)
            | CellProtocolFacts::Dotbit(_)
            | CellProtocolFacts::DotCell(_)) => {
                let (standard, id) = match facts {
                    CellProtocolFacts::DidCkb(did) => {
                        (IdentityStandard::DidCkb, did.did_id.as_slice())
                    }
                    CellProtocolFacts::BitCell(bit) => {
                        (IdentityStandard::BitCell, bit.identity_id.as_slice())
                    }
                    CellProtocolFacts::Dotbit(account) => {
                        (IdentityStandard::DotBit, account.account_id.as_slice())
                    }
                    CellProtocolFacts::DotCell(dotcell) => {
                        (IdentityStandard::DotCell, dotcell.name.id.as_slice())
                    }
                    _ => unreachable!("the arm's facts are an identity's"),
                };
                let first = mark(
                    &mut self
                        .identities
                        .get_mut(keys::encode_identity_data_key(standard, id).as_slice())
                        .ok_or_else(|| missing(standard.as_str(), id))?
                        .unread,
                )?;
                let agg = match standard {
                    IdentityStandard::DidCkb => self.did_agg.as_mut(),
                    IdentityStandard::BitCell => self.bit_cell_agg.as_mut(),
                    IdentityStandard::DotBit => self.dotbit_agg.as_mut(),
                    IdentityStandard::DotCell => self.dotcell_agg.as_mut(),
                };
                if let Some(agg) = agg.filter(|_| first) {
                    count(&mut agg.unread_count, id)?;
                }
            }
            CellProtocolFacts::XudtExtensions(_) => bail!(
                "xUDT extension facts are no item and are never frozen: block={} tx_index={}",
                frozen.mark.block_number,
                frozen.mark.tx_index
            ),
        }
        Ok(())
    }

    /// The consumed side of a frozen item the transaction reads back with
    /// it (store layout 15, the way back), as an input of the item would
    /// have given it: an identity's collection row counts it consumed and
    /// its action starts from the frozen state, with the frozen holder as
    /// the input's owner. The item's row must carry the mark the sequencer
    /// recorded. No chain can make it carry another: the sequencer keeps a
    /// freeze record exactly while the reducer keeps the row frozen (both
    /// set at the freeze, both ended at the item's next readable creation),
    /// so a mismatch is the two disagreeing about a freeze, and the run
    /// stops naming the item rather than write a consumed side the row does
    /// not have.
    fn reread_consumed_side<'t>(
        &self,
        reread: &'t Reread,
        identity_items: &mut BTreeMap<ItemCellStandard, IdentityTxItems>,
        consumed_for_actions: &mut BTreeMap<
            (IdentityStandard, &'t [u8]),
            ConsumedIdentityAction<'t>,
        >,
    ) -> Result<()> {
        let stale = |row_mark: Option<ckbadger_store::UnreadMark>, id: &[u8]| {
            anyhow!(
                "item 0x{} read back with its consumed side, whose row carries {:?} where the sequencer's freeze record holds {:?}: the bulk sync's sequencer and object reducer disagree about the item's freeze (each ends it at the item's next readable creation; store layout 15)",
                hex::encode(id),
                row_mark,
                reread.mark
            )
        };
        let identity =
            |standard: IdentityStandard, id: &'t [u8]| -> Result<(IdentityStandard, &'t [u8])> {
                let row = self
                    .identities
                    .get(keys::encode_identity_data_key(standard, id).as_slice())
                    .ok_or_else(|| {
                        crate::db::writer::dotbit::missing_identity_at_consume(standard, id)
                    })?;
                if row.unread != Some(reread.mark) {
                    return Err(stale(row.unread, id));
                }
                Ok((standard, id))
            };
        let (standard, item_standard, id) = match &reread.facts {
            CellProtocolFacts::Dotbit(item) => {
                let (standard, id) = identity(IdentityStandard::DotBit, &item.account_id)?;
                (standard, ItemCellStandard::DotBit, id)
            }
            CellProtocolFacts::DidCkb(item) => {
                let (standard, id) = identity(IdentityStandard::DidCkb, &item.did_id)?;
                (standard, ItemCellStandard::DidCkb, id)
            }
            CellProtocolFacts::BitCell(item) => {
                let (standard, id) = identity(IdentityStandard::BitCell, &item.identity_id)?;
                (standard, ItemCellStandard::BitCell, id)
            }
            CellProtocolFacts::DotCell(item) => {
                if !item.name.is_root() {
                    identity(IdentityStandard::DotCell, &item.name.id)?;
                }
                return Ok(());
            }
            CellProtocolFacts::Spore(item) => {
                let row = self
                    .spore_entries
                    .get(item.spore_id.as_slice())
                    .ok_or_else(|| crate::db::writer::missing_spore_at_consume(&item.spore_id))?;
                return if row.unread == Some(reread.mark) {
                    Ok(())
                } else {
                    Err(stale(row.unread, &item.spore_id))
                };
            }
            CellProtocolFacts::Cluster(item) => {
                let row = self
                    .spore_entries
                    .get(item.cluster_id.as_slice())
                    .ok_or_else(|| {
                        anyhow!(
                            "re-read Cluster 0x{} has no row",
                            hex::encode(item.cluster_id)
                        )
                    })?;
                return if row.unread == Some(reread.mark) {
                    Ok(())
                } else {
                    Err(stale(row.unread, &item.cluster_id))
                };
            }
            facts @ (CellProtocolFacts::MnftIssuer(_)
            | CellProtocolFacts::MnftClass(_)
            | CellProtocolFacts::MnftToken(_)) => {
                let id = facts
                    .item_id()
                    .ok_or_else(|| anyhow!("m-NFT facts without an id: {facts:?}"))?;
                let row = self.mnft_entries.get(id).ok_or_else(|| {
                    anyhow!("re-read m-NFT item 0x{} has no row", hex::encode(id))
                })?;
                return if row.unread == Some(reread.mark) {
                    Ok(())
                } else {
                    Err(stale(row.unread, id))
                };
            }
            CellProtocolFacts::XudtExtensions(_) => {
                bail!("xUDT extension facts are no item and are never read back")
            }
        };
        identity_items
            .entry(item_standard)
            .or_insert_with(|| IdentityTxItems::new(item_standard))
            .record_consumed(id);
        let row = self
            .identities
            .get(keys::encode_identity_data_key(standard, id).as_slice())
            .ok_or_else(|| crate::db::writer::dotbit::missing_identity_at_consume(standard, id))?;
        // A frozen row a readable cell of the item (its second live cell)
        // consumed since the freeze is not live: its consumed side records no
        // consumed state, as any consume of a row already consumed (lane
        // "protocol drift", S, round 2, R7), and the re-creation is a Mint;
        // the frozen holder still gives the frozen cell up (above).
        if !row.is_live {
            return Ok(());
        }
        consumed_for_actions.insert(
            (standard, id),
            ConsumedIdentityAction {
                state: IdentityActionState::from_entry(row).with_context(|| {
                    format!(
                        "identity action snapshot of a re-read: item=0x{}",
                        hex::encode(id)
                    )
                })?,
                dotbit_input_owner: (standard == IdentityStandard::DotBit)
                    .then_some(reread.owner_lock_hash.as_slice()),
            },
        );
        Ok(())
    }

    /// The late consume of a frozen item read again (store layout 15, the
    /// way back): what consuming its frozen cell would have done, done by the
    /// transaction that reads it again — the item dailies debited by the
    /// capacities its mark keeps (never by the unreadable cell's), the
    /// ordinary consume of its row by its id — and its collection's unread
    /// count back by one where its freeze counted it. The inserts call it
    /// where the row they already read carries the mark, before they write
    /// the item's new state (no lookup an ordinary insert does not make).
    /// Whether the transaction also takes the frozen state as its consumed
    /// side is `apply_tx`'s, from the sequencer's `rereads`.
    fn late_consume_frozen_object(
        &mut self,
        id: &[u8],
        entry: &ObjectEntry,
        tx: &ResolvedTxFacts<'_>,
    ) -> Result<()> {
        let mark = entry.unread.ok_or_else(|| {
            anyhow!(
                "late consume of an item that is not frozen: 0x{}",
                hex::encode(id)
            )
        })?;
        let date = keys::timestamp_ms_to_date(tx.chain_time_ms);
        let capacity = i128::from(mark.capacity);
        let occupied = i128::from(mark.occupied_capacity);
        match entry.standard {
            ObjectStandard::Spore => {
                self.record_spore_daily_delta(
                    id,
                    entry.collection_id.as_deref(),
                    date,
                    -capacity,
                    -occupied,
                );
                self.consume_spore(id)?;
                if let Some(agg) = entry
                    .collection_id
                    .as_ref()
                    .and_then(|cluster| self.cluster_aggs.get_mut(cluster))
                {
                    agg.unread_count = checked_next_i64(
                        agg.unread_count,
                        -1,
                        "cluster unread_count re-read",
                        id,
                        tx.block_number,
                    )?;
                }
            }
            ObjectStandard::SporeCluster => {
                let cluster_id: [u8; 32] = id
                    .try_into()
                    .map_err(|_| anyhow!("a Cluster id is 32 bytes: 0x{}", hex::encode(id)))?;
                self.consume_cluster(&cluster_id)?;
            }
            ObjectStandard::MnftIssuer => {
                let issuer_id: [u8; 20] = id.try_into().map_err(|_| {
                    anyhow!("an m-NFT issuer id is 20 bytes: 0x{}", hex::encode(id))
                })?;
                self.consume_mnft_issuer(&issuer_id)?;
            }
            ObjectStandard::MnftClass => self.consume_mnft_class(id)?,
            ObjectStandard::MnftToken => {
                let class_id = entry
                    .collection_id
                    .clone()
                    .ok_or_else(|| anyhow!("m-NFT token 0x{} has no class", hex::encode(id)))?;
                let daily = self
                    .object_daily_deltas
                    .entry((class_id.clone(), date))
                    .or_insert((0, 0));
                daily.0 -= capacity;
                daily.1 -= occupied;
                self.consume_mnft_token(id)?;
                if let Some(agg) = self.object_collection_aggs.get_mut(&class_id) {
                    agg.unread_count = checked_next_i64(
                        agg.unread_count,
                        -1,
                        "m-NFT collection unread_count re-read",
                        id,
                        tx.block_number,
                    )?;
                }
            }
        }
        Ok(())
    }

    /// The object row an insert of `id` reads: the one it found, or, when
    /// that one is frozen, the row after its late consume
    /// ([`Self::late_consume_frozen_object`]; a second lookup only then).
    fn object_row_after_late_consume(
        &mut self,
        mnft: bool,
        id: &[u8],
        mut existing: Option<ObjectEntry>,
        tx: &ResolvedTxFacts<'_>,
    ) -> Result<Option<ObjectEntry>> {
        if let Some(frozen) = existing.take_if(|entry| entry.unread.is_some()) {
            self.late_consume_frozen_object(id, &frozen, tx)?;
            existing = if mnft {
                self.mnft_entries.get(id).cloned()
            } else {
                self.spore_entries.get(id).cloned()
            };
        }
        Ok(existing)
    }

    /// The identity row an insert reads under `key` (`standard ‖ id`): the
    /// one it found, or, when that one is frozen, the row after its late
    /// consume ([`Self::late_consume_frozen_identity`]).
    fn identity_row_after_late_consume(
        &mut self,
        standard: IdentityStandard,
        id: &[u8],
        key: &[u8],
        mut existing: Option<IdentityEntry>,
        tx: &ResolvedTxFacts<'_>,
    ) -> Result<Option<IdentityEntry>> {
        if let Some(frozen) = existing.take_if(|entry| entry.unread.is_some()) {
            let mark = frozen.unread.ok_or_else(|| {
                anyhow!(
                    "late consume of an identity that is not frozen: 0x{}",
                    hex::encode(id)
                )
            })?;
            self.late_consume_frozen_identity(standard, id, mark, tx)?;
            existing = self.identities.get(key).cloned();
        }
        Ok(existing)
    }

    /// [`Self::late_consume_frozen_object`] for an identity (`.bit`, `.bit
    /// Cell`, `.cell` name; did:ckb items never freeze, and are consumed
    /// alike if one were).
    fn late_consume_frozen_identity(
        &mut self,
        standard: IdentityStandard,
        id: &[u8],
        mark: ckbadger_store::UnreadMark,
        tx: &ResolvedTxFacts<'_>,
    ) -> Result<()> {
        let date = keys::timestamp_ms_to_date(tx.chain_time_ms);
        let daily = self
            .object_daily_deltas
            .entry((standard.sentinel_collection_id().to_vec(), date))
            .or_insert((0, 0));
        daily.0 -= i128::from(mark.capacity);
        daily.1 -= i128::from(mark.occupied_capacity);
        let width = |len: usize| {
            anyhow!(
                "{} id 0x{} is not {len} bytes",
                standard.as_str(),
                hex::encode(id)
            )
        };
        match standard {
            IdentityStandard::DidCkb => self.consume_did(id)?,
            IdentityStandard::DotBit => {
                self.consume_dotbit(&id.try_into().map_err(|_| width(20))?)?
            }
            IdentityStandard::BitCell => {
                self.consume_bit_cell(&id.try_into().map_err(|_| width(32))?)?
            }
            IdentityStandard::DotCell => {
                self.consume_dotcell(&id.try_into().map_err(|_| width(20))?)?
            }
        }
        let agg = match standard {
            IdentityStandard::DidCkb => self.did_agg.as_mut(),
            IdentityStandard::BitCell => self.bit_cell_agg.as_mut(),
            IdentityStandard::DotBit => self.dotbit_agg.as_mut(),
            IdentityStandard::DotCell => self.dotcell_agg.as_mut(),
        };
        if let Some(agg) = agg {
            agg.unread_count = checked_next_i64(
                agg.unread_count,
                -1,
                "identity unread_count re-read",
                id,
                tx.block_number,
            )?;
        }
        Ok(())
    }

    fn apply_input(&mut self, input: &ResolvedInputFacts) -> Result<()> {
        let Some(protocol) = input.protocol_facts.as_ref() else {
            return Ok(());
        };

        let consumed = || {
            crate::db::writer::dotbit::consumed_cell(&input.outpoint.tx_hash, input.outpoint.index)
        };
        match protocol {
            CellProtocolFacts::DidCkb(did) => self
                .consume_did(did.did_id.as_slice())
                .with_context(consumed),
            CellProtocolFacts::Spore(spore) => self
                .consume_spore(spore.spore_id.as_slice())
                .with_context(consumed),
            CellProtocolFacts::MnftIssuer(issuer) => self.consume_mnft_issuer(&issuer.issuer_id),
            CellProtocolFacts::MnftClass(class) => self.consume_mnft_class(&class.class_id),
            CellProtocolFacts::MnftToken(token) => self.consume_mnft_token(&token.token_id),
            CellProtocolFacts::Cluster(cluster) => self.consume_cluster(&cluster.cluster_id),
            CellProtocolFacts::Dotbit(dotbit) => self
                .consume_dotbit(&dotbit.account_id)
                .with_context(consumed),
            CellProtocolFacts::BitCell(bit_cell) => self
                .consume_bit_cell(&bit_cell.identity_id)
                .with_context(consumed),
            CellProtocolFacts::DotCell(facts) => {
                self.consume_dotcell(&facts.name.id).with_context(consumed)
            }
            // Token facts; never kept on a live cell (`kept_while_live`).
            CellProtocolFacts::XudtExtensions(_) => Ok(()),
        }
    }

    /// Reduce one output of `tx`. A `.bit` AccountCell's action, the one
    /// [`Self::insert_dotbit`] records on its out point, goes to
    /// `identity_items`, the transaction's collection activity row of its
    /// standard (so do a did:ckb item's and a `.bit Cell`'s).
    fn apply_output(
        &mut self,
        cell: &CellFacts,
        ctx: &ReducerContext<'_>,
        tx: &ResolvedTxFacts<'_>,
        consumed: &ConsumedObjectActions<'_>,
        identity_items: &mut BTreeMap<ItemCellStandard, IdentityTxItems>,
    ) -> Result<()> {
        let Some(protocol) = cell.protocol_facts.as_ref() else {
            if cell.semantic_tag.is_item_protocol() {
                // An output under an item protocol's type script that has no
                // facts: its protocol's one read could not read it
                // (`facts::parse_protocol_facts`), so it is an ordinary cell.
                // Live sync spends these after the handoff and must find
                // them recorded (`object_outpoints`): the unreadable-protocol
                // marker, or for protocol infrastructure its own kind, by the
                // read's verdict the transaction keeps (`TxUnread`) and the
                // one rule the live writer writes by
                // (`UnreadableProtocolCell::marker`). One test on the tag,
                // where a factless output was compared with the `.bit` tag.
                let output_index =
                    Self::as_i16_outpoint_index(&cell.outpoint, "unindexed protocol output")?;
                let verdict = tx
                    .unread
                    .as_ref()
                    .and_then(|unread| {
                        unread
                            .outputs
                            .iter()
                            .find(|(index, _)| *index == cell.outpoint.index)
                    })
                    .map(|(_, verdict)| verdict)
                    .ok_or_else(|| {
                        anyhow!(
                            "an output under an item protocol's type script has no facts and no verdict of the read: outpoint=0x{}:{}, tag={:?}",
                            hex::encode(cell.outpoint.tx_hash),
                            cell.outpoint.index,
                            cell.semantic_tag
                        )
                    })?;
                let (key, value) = match verdict.marker()? {
                    Some(marker) => (
                        keys::encode_unindexed_protocol_outpoint_key(
                            &cell.outpoint.tx_hash,
                            output_index,
                        ),
                        marker.encode().to_vec(),
                    ),
                    None => (
                        keys::encode_protocol_infrastructure_outpoint_key(
                            &cell.outpoint.tx_hash,
                            output_index,
                        ),
                        Vec::new(),
                    ),
                };
                self.object_outpoints.insert(key.to_vec(), value);
            }
            return Ok(());
        };

        match protocol {
            CellProtocolFacts::Cluster(cluster) => self.insert_cluster(cluster, cell, ctx, tx),
            CellProtocolFacts::DidCkb(did) => {
                let action = self.insert_did(
                    did,
                    cell,
                    ctx,
                    tx,
                    consumed
                        .identities
                        .get(&(IdentityStandard::DidCkb, did.did_id.as_slice()))
                        .map(|input| input.state),
                )?;
                identity_items
                    .entry(ItemCellStandard::DidCkb)
                    .or_insert_with(|| IdentityTxItems::new(ItemCellStandard::DidCkb))
                    .record_created(&did.did_id, action);
                Ok(())
            }
            CellProtocolFacts::Spore(spore) => self.insert_spore(
                spore,
                cell,
                ctx,
                tx,
                consumed.spores.contains(spore.spore_id.as_slice()),
            ),
            CellProtocolFacts::MnftIssuer(issuer) => self.insert_mnft_issuer(issuer, cell, ctx, tx),
            CellProtocolFacts::MnftClass(class) => self.insert_mnft_class(class, cell, ctx, tx),
            CellProtocolFacts::MnftToken(token) => self.insert_mnft_token(
                token,
                cell,
                ctx,
                tx,
                consumed.mnft_tokens.contains(token.token_id.as_slice()),
            ),
            CellProtocolFacts::Dotbit(dotbit) => {
                let action = self.insert_dotbit(
                    dotbit,
                    cell,
                    ctx,
                    tx,
                    consumed
                        .identities
                        .get(&(IdentityStandard::DotBit, dotbit.account_id.as_slice()))
                        .and_then(|input| input.dotbit_input_owner),
                    consumed
                        .identities
                        .get(&(IdentityStandard::DotBit, dotbit.account_id.as_slice()))
                        .map(|input| input.state),
                )?;
                identity_items
                    .entry(ItemCellStandard::DotBit)
                    .or_insert_with(|| IdentityTxItems::new(ItemCellStandard::DotBit))
                    .record_created(&dotbit.account_id, action);
                Ok(())
            }
            CellProtocolFacts::BitCell(bit_cell) => {
                let action = self.insert_bit_cell(
                    bit_cell,
                    cell,
                    ctx,
                    tx,
                    consumed
                        .identities
                        .get(&(IdentityStandard::BitCell, bit_cell.identity_id.as_slice()))
                        .map(|input| input.state),
                )?;
                identity_items
                    .entry(ItemCellStandard::BitCell)
                    .or_insert_with(|| IdentityTxItems::new(ItemCellStandard::BitCell))
                    .record_created(&bit_cell.identity_id, action);
                Ok(())
            }
            CellProtocolFacts::DotCell(facts) => self.insert_dotcell(facts, cell, tx),
            // Token facts: the token owner reads them.
            CellProtocolFacts::XudtExtensions(_) => Ok(()),
        }
    }

    fn record_spore_daily_delta(
        &mut self,
        spore_id: &[u8],
        cluster_id: Option<&[u8]>,
        date_yyyymmdd: u32,
        capacity_delta: i128,
        occupied_delta: i128,
    ) {
        let spore_entry = self
            .spore_daily_deltas
            .entry((spore_id.to_vec(), date_yyyymmdd))
            .or_insert((0, 0));
        spore_entry.0 += capacity_delta;
        spore_entry.1 += occupied_delta;

        let effective_cluster_id = cluster_id
            .map(|id| id.to_vec())
            .unwrap_or_else(|| SOLE_SPORES_SENTINEL_COLLECTION.to_vec());
        let cluster_entry = self
            .cluster_daily_deltas
            .entry((effective_cluster_id.clone(), date_yyyymmdd))
            .or_insert((0, 0));
        cluster_entry.0 += capacity_delta;
        cluster_entry.1 += occupied_delta;

        // Accumulate cumulative capacity into cluster aggregate
        let agg = self.cluster_aggs.entry(effective_cluster_id).or_default();
        agg.owned_capacity += capacity_delta;
        agg.owned_knowledge += occupied_delta;
    }

    fn insert_cluster(
        &mut self,
        cluster: &crate::sync::bulk_build::facts::ClusterProtocolFacts,
        cell: &CellFacts,
        ctx: &ReducerContext<'_>,
        tx: &ResolvedTxFacts<'_>,
    ) -> Result<()> {
        let cluster_id = cluster.cluster_id.to_vec();
        // What the insert keeps of the row it reads (its creation); a frozen
        // row is late-consumed first (store layout 15), which keeps it too.
        let (frozen, created) = match self.spore_entries.get(&cluster_id) {
            Some(entry) if entry.standard != ObjectStandard::SporeCluster => {
                return Err(crate::db::writer::spore_or_cluster_over_the_others_row(
                    ObjectStandard::SporeCluster,
                    entry.standard,
                    &cluster_id,
                    tx.block_number,
                ));
            }
            Some(entry) => (
                entry.unread.is_some().then(|| entry.clone()),
                Some((entry.created_at_block, entry.created_at_tx.clone())),
            ),
            None => (None, None),
        };
        if let Some(frozen) = frozen {
            self.late_consume_frozen_object(&cluster_id, &frozen, tx)?;
        }
        self.spore_entries.insert(
            cluster_id.clone(),
            ObjectEntry {
                unread: None,
                standard: ObjectStandard::SporeCluster,
                collection_id: None,
                token_id: None,
                owner_lock_hash: Some(ctx.resolve_identity(cell.lock_script_hash_id).to_vec()),
                name: cluster.name.clone(),
                description: cluster.description.clone(),
                is_live: true,
                created_at_block: created
                    .as_ref()
                    .map(|(block, _)| *block)
                    .unwrap_or(tx.block_number),
                created_at_tx: created
                    .map(|(_, tx_hash)| tx_hash)
                    .unwrap_or_else(|| tx.tx_hash.to_vec()),
                extra: ObjectExtra::SporeCluster,
            },
        );

        let agg = self.cluster_aggs.entry(cluster_id).or_default();
        agg.name = cluster.name.clone();
        agg.description = cluster.description.clone();
        Ok(())
    }

    fn insert_did(
        &mut self,
        did: &crate::sync::bulk_build::facts::DidCkbProtocolFacts,
        cell: &CellFacts,
        ctx: &ReducerContext<'_>,
        tx: &ResolvedTxFacts<'_>,
        consumed_for_action: Option<IdentityActionState>,
    ) -> Result<AssetAction> {
        let did_id = did.did_id.clone();
        // Same guard as the live writer, checked before any state mutation:
        // the id is an item's by the one rule. No chain data fails it (a
        // cell whose type args are no id carries no did:ckb facts).
        let output_index = i16::try_from(cell.outpoint.index).map_err(|_| {
            anyhow!(
                "did:ckb outpoint index exceeds i16: outpoint=0x{}:{}",
                hex::encode(cell.outpoint.tx_hash),
                cell.outpoint.index
            )
        })?;
        crate::db::writer::ensure_did_ckb_item_id(&did_id, &cell.outpoint.tx_hash, output_index)?;
        let owner_lock = ctx.resolve_identity(cell.lock_script_hash_id).to_vec();
        let key = keys::encode_identity_data_key(IdentityStandard::DidCkb, &did_id);
        let existing = self.identities.get(key.as_slice()).cloned();
        let existing = self.identity_row_after_late_consume(
            IdentityStandard::DidCkb,
            &did_id,
            &key,
            existing,
            tx,
        )?;
        let previous = IdentityActionState::for_output(consumed_for_action, existing.as_ref())
            .with_context(|| {
                format!(
                    "identity action snapshot: item=0x{} block={} tx=0x{}",
                    hex::encode(&did_id),
                    tx.block_number,
                    hex::encode(tx.tx_hash)
                )
            })?;
        let item_action = crate::db::writer::dotbit::classify_identity_output_action(
            previous.as_ref(),
            &owner_lock,
            None,
        )
        .map_err(|error| {
            anyhow!(
                "identity action item=0x{} block={} tx=0x{}: {error}",
                hex::encode(&did_id),
                tx.block_number,
                hex::encode(tx.tx_hash)
            )
        })?;
        let was_live = existing.as_ref().is_some_and(|entry| entry.is_live);
        let old_owner = if was_live {
            existing
                .as_ref()
                .and_then(|entry| entry.owner_lock_hash.clone())
        } else {
            None
        };

        self.identities.insert(
            key.to_vec(),
            IdentityEntry {
                unread: None,
                standard: IdentityStandard::DidCkb,
                owner_lock_hash: Some(owner_lock.clone()),
                name: None,
                is_live: true,
                created_at_block: existing
                    .as_ref()
                    .map(|entry| entry.created_at_block)
                    .unwrap_or(tx.block_number),
                created_at_tx: existing
                    .as_ref()
                    .map(|entry| entry.created_at_tx.clone())
                    .unwrap_or_else(|| tx.tx_hash.to_vec()),
                extra: IdentityExtra::DidCkb,
            },
        );

        if existing.is_none() {
            self.identity_by_collection.insert(
                keys::encode_identity_by_collection_key(&DID_CKB_SENTINEL_COLLECTION, &did_id)
                    .to_vec(),
            );
        }

        let did_owner_counts = &mut self.did_owner_counts;
        let agg = self
            .did_agg
            .get_or_insert_with(|| IdentityCollectionAggregate {
                name: Some("did:ckb".to_string()),
                standard: IdentityStandard::DidCkb,
                ..IdentityCollectionAggregate::default()
            });
        if existing.is_none() {
            agg.total_count = checked_next_i64(
                agg.total_count,
                1,
                "did:ckb total_count",
                &did_id,
                tx.block_number,
            )?;
            agg.live_count = checked_next_i64(
                agg.live_count,
                1,
                "did:ckb live_count",
                &did_id,
                tx.block_number,
            )?;
        } else if !was_live {
            agg.live_count = checked_next_i64(
                agg.live_count,
                1,
                "did:ckb live_count reactivate",
                &did_id,
                tx.block_number,
            )?;
        }

        Self::apply_identity_owner_count_transition(
            did_owner_counts,
            "did:ckb",
            old_owner.as_deref(),
            Some(owner_lock.as_slice()),
            agg,
        )?;
        self.insert_spore_outpoint_rows(keys::ItemById::DidCkb, &did_id, cell, Some(item_action))?;
        Ok(item_action)
    }

    /// Index one `.cell` name cell, or record the ring root it is. Mirrors
    /// `BatchWriter::insert_dotcell_name` field for field; the two are held
    /// together by `bulk_and_live_write_identical_dotcell_rows_for_real_registration`.
    fn insert_dotcell(
        &mut self,
        facts: &crate::sync::bulk_build::facts::DotCellProtocolFacts,
        cell: &CellFacts,
        tx: &ResolvedTxFacts<'_>,
    ) -> Result<()> {
        // The facts were read under the network's namespace
        // (`protocol_cell::read_dotcell`): a Cells Account cell under other
        // args has none and never reaches here (re-sync round C, rule 4).
        let name = &facts.name;

        let output_index = Self::as_i16_outpoint_index(&cell.outpoint, "dotcell")?;
        crate::db::writer::ensure_outpoint_indexable_item_id(
            &name.id,
            "dotcell",
            &cell.outpoint.tx_hash,
            output_index,
        )?;

        if name.is_root() {
            let namespace = facts.namespace_args.to_vec();
            let previous_root = self.dotcell_rings.get(&namespace);
            // A frozen root read again (store layout 15, the way back): the
            // late consume of its frozen cell, which owns no identity state,
            // is its day's debit by the capacities its mark keeps.
            if let Some(mark) = previous_root.and_then(|root| root.unread) {
                let daily = self
                    .object_daily_deltas
                    .entry((
                        DOTCELL_SENTINEL_COLLECTION.to_vec(),
                        keys::timestamp_ms_to_date(tx.chain_time_ms),
                    ))
                    .or_insert((0, 0));
                daily.0 -= i128::from(mark.capacity);
                daily.1 -= i128::from(mark.occupied_capacity);
            }
            let created_at_block = self
                .dotcell_rings
                .get(&namespace)
                .map(|root| root.created_at_block)
                .unwrap_or(tx.block_number);
            self.dotcell_rings.insert(
                namespace,
                DotCellRingRoot {
                    unread: None,
                    root_tx_hash: cell.outpoint.tx_hash.to_vec(),
                    root_output_index: output_index,
                    first_id: name.next_id,
                    created_at_block,
                },
            );
            let root_id = crate::db::writer::dotcell::dotcell_root_id();
            self.insert_spore_outpoint_rows(keys::ItemById::DotCell, &root_id, cell, None)?;
            return Ok(());
        }

        let id = name.id.to_vec();
        // The name's own row: another standard's item of the same id bytes
        // (the `.bit` account `alice.bit` beside the sub-name `alice` under
        // `bit`) is another row.
        let key = keys::encode_identity_data_key(IdentityStandard::DotCell, &name.id);
        let existing = self.identities.get(key.as_slice()).cloned();
        let existing = self.identity_row_after_late_consume(
            IdentityStandard::DotCell,
            &name.id,
            &key,
            existing,
            tx,
        )?;
        let was_live = existing.as_ref().is_some_and(|entry| entry.is_live);
        let old_owner20 = existing
            .as_ref()
            .filter(|_| was_live)
            .map(|entry| match &entry.extra {
                IdentityExtra::DotCell { owner, .. } => Ok(owner.prefix20().to_vec()),
                other => Err(anyhow!(
                    "dotcell identity 0x{} carries {:?} instead of DotCell extra",
                    hex::encode(&id),
                    std::mem::discriminant(other)
                )),
            })
            .transpose()?;
        let holding_starts_here = crate::db::writer::dotcell::dotcell_holding_starts_here(
            existing.as_ref(),
            name,
            tx.timestamp_ms,
        )?;
        // The owner index and the holder counts key a name by its owner's
        // 20-byte prefix, under either layout.
        let new_owner20 = name.owner.prefix20();

        self.identities.insert(
            key.to_vec(),
            IdentityEntry {
                unread: None,
                standard: IdentityStandard::DotCell,
                owner_lock_hash: crate::db::writer::dotcell::dotcell_owner_lock_hash(name),
                name: Some(format!("{}.cell", name.label)),
                is_live: true,
                created_at_block: match existing.as_ref() {
                    Some(entry) if !holding_starts_here => entry.created_at_block,
                    _ => tx.block_number,
                },
                created_at_tx: match existing.as_ref() {
                    Some(entry) if !holding_starts_here => entry.created_at_tx.clone(),
                    _ => tx.tx_hash.to_vec(),
                },
                extra: IdentityExtra::DotCell {
                    label: name.label.clone(),
                    namespace_args: facts.namespace_args,
                    first_byte: name.first_byte,
                    expired_at: name.expired_at,
                    owner: name.owner,
                    manager: name.manager,
                    next_id: name.next_id,
                    records_hash: name.records_hash,
                    records: facts.records.clone(),
                    parent_id: name.parent_id(),
                },
            },
        );

        if let Some(old) = old_owner20.as_deref() {
            if old != new_owner20 {
                self.dotcell_name_by_owner
                    .remove(&keys::encode_dotcell_name_by_owner_key(old, &name.id)[..]);
            }
        }
        self.dotcell_name_by_owner
            .insert(keys::encode_dotcell_name_by_owner_key(&new_owner20, &name.id).to_vec());

        if existing.is_none() {
            if let Some(parent) = name.parent_id() {
                self.identity_by_collection
                    .insert(keys::encode_identity_by_collection_key(
                        &keys::pad_id_32(&parent),
                        &id,
                    ));
            }
            self.identity_by_collection
                .insert(keys::encode_identity_by_collection_key(
                    &DOTCELL_SENTINEL_COLLECTION,
                    &id,
                ));
        }

        let dotcell_owner_counts = &mut self.dotcell_owner_counts;
        let agg = self
            .dotcell_agg
            .get_or_insert_with(|| IdentityCollectionAggregate {
                name: Some(".cell".to_string()),
                standard: IdentityStandard::DotCell,
                ..IdentityCollectionAggregate::default()
            });
        if existing.is_none() {
            agg.total_count = checked_next_i64(
                agg.total_count,
                1,
                "dotcell total_count",
                &id,
                tx.block_number,
            )?;
            agg.live_count = checked_next_i64(
                agg.live_count,
                1,
                "dotcell live_count",
                &id,
                tx.block_number,
            )?;
        } else if !was_live {
            agg.live_count = checked_next_i64(
                agg.live_count,
                1,
                "dotcell live_count reactivate",
                &id,
                tx.block_number,
            )?;
        }
        Self::apply_identity_owner_count_transition(
            dotcell_owner_counts,
            "dotcell",
            old_owner20.as_deref(),
            Some(&new_owner20[..]),
            agg,
        )?;
        self.insert_spore_outpoint_rows(keys::ItemById::DotCell, &name.id, cell, None)?;
        Ok(())
    }

    fn consume_dotcell(&mut self, id: &[u8; 20]) -> Result<()> {
        if *id == crate::db::writer::dotcell::dotcell_root_id() {
            // The ring root is re-created by every registration and owns no
            // identity state.
            return Ok(());
        }
        let entry = self
            .identities
            .get_mut(keys::encode_identity_data_key(IdentityStandard::DotCell, id).as_slice())
            .ok_or_else(|| {
                crate::db::writer::dotbit::missing_identity_at_consume(
                    IdentityStandard::DotCell,
                    id,
                )
            })?;
        if !entry.is_live {
            bail!(
                "dotcell identity already consumed: id=0x{}",
                hex::encode(id)
            );
        }
        let old_owner20 = match &entry.extra {
            IdentityExtra::DotCell { owner, .. } => owner.prefix20(),
            other => bail!(
                "dotcell identity 0x{} carries {:?} instead of DotCell extra",
                hex::encode(id),
                std::mem::discriminant(other)
            ),
        };
        // The extra's owner stays as it was so a recycled name still shows
        // its last owner; the live index and counters drop it, and so does
        // `owner_lock_hash` (a current holder's only), as the live consume.
        entry.is_live = false;
        entry.owner_lock_hash = None;

        self.dotcell_name_by_owner
            .remove(&keys::encode_dotcell_name_by_owner_key(&old_owner20, id)[..]);

        let dotcell_owner_counts = &mut self.dotcell_owner_counts;
        let agg = self
            .dotcell_agg
            .get_or_insert_with(|| IdentityCollectionAggregate {
                name: Some(".cell".to_string()),
                standard: IdentityStandard::DotCell,
                ..IdentityCollectionAggregate::default()
            });
        agg.live_count = checked_next_i64(agg.live_count, -1, "dotcell live_count consume", id, 0)?;
        Self::apply_identity_owner_count_transition(
            dotcell_owner_counts,
            "dotcell",
            Some(&old_owner20[..]),
            None,
            agg,
        )
    }

    fn insert_spore(
        &mut self,
        spore: &crate::sync::bulk_build::facts::SporeProtocolFacts,
        cell: &CellFacts,
        ctx: &ReducerContext<'_>,
        tx: &ResolvedTxFacts<'_>,
        consumed_in_same_tx: bool,
    ) -> Result<()> {
        let spore_id = spore.spore_id.to_vec();
        let owner_lock = ctx.resolve_identity(cell.lock_script_hash_id).to_vec();
        let existing = self.spore_entries.get(&spore_id).cloned();
        let existing = self.object_row_after_late_consume(false, &spore_id, existing, tx)?;
        if let Some(found) = existing
            .as_ref()
            .map(|entry| entry.standard)
            .filter(|standard| *standard != ObjectStandard::Spore)
        {
            return Err(crate::db::writer::spore_or_cluster_over_the_others_row(
                ObjectStandard::Spore,
                found,
                &spore_id,
                tx.block_number,
            ));
        }

        let was_live = existing.as_ref().is_some_and(|entry| entry.is_live);
        let old_owner = if was_live {
            existing
                .as_ref()
                .and_then(|entry| entry.owner_lock_hash.clone())
        } else {
            None
        };
        let old_cluster = existing
            .as_ref()
            .and_then(|entry| entry.collection_id.clone());
        let old_tier = existing
            .as_ref()
            .map(Self::spore_media_tier)
            .unwrap_or(CompositionTier::Unknown);

        let cluster_id = spore
            .cluster_id
            .map(|value| value.to_vec())
            .unwrap_or_else(|| SOLE_SPORES_SENTINEL_COLLECTION.to_vec());
        // The cluster's description when the Spore names a cluster that has
        // its row, as the live writer takes it (`insert_spore_cell`). A
        // cluster with no row is a cluster cell its read could not read (an
        // ordinary cell, re-sync round C): the Spore is still read, with no
        // description, where this stopped the bulk sync ("missing cluster
        // entry before spore media analysis", P3c).
        let cluster_description = if spore.cluster_id.is_some() {
            self.spore_entries
                .get(cluster_id.as_slice())
                .filter(|entry| entry.standard == ObjectStandard::SporeCluster)
                .and_then(|entry| entry.description.clone())
        } else {
            None
        };
        let media_profile = analyze_spore_media_profile(
            &spore.content_type,
            &spore.content,
            cluster_description.as_deref(),
            true, // skip DOB decode during bulk sync; backfilled by background worker
        );
        let new_tier = media_profile.tier;

        self.spore_entries.insert(
            spore_id.clone(),
            ObjectEntry {
                unread: None,
                standard: ObjectStandard::Spore,
                collection_id: Some(cluster_id.clone()),
                token_id: None,
                owner_lock_hash: Some(owner_lock.clone()),
                name: None,
                description: None,
                is_live: true,
                created_at_block: existing
                    .as_ref()
                    .map(|entry| entry.created_at_block)
                    .unwrap_or(tx.block_number),
                created_at_tx: existing
                    .as_ref()
                    .map(|entry| entry.created_at_tx.clone())
                    .unwrap_or_else(|| tx.tx_hash.to_vec()),
                extra: ObjectExtra::Spore {
                    content_type: spore.content_type.clone(),
                    content_length: i64::try_from(spore.content.len())
                        .expect("spore content length exceeds i64"),
                    media_profile,
                },
            },
        );

        if old_cluster.as_ref() != Some(&cluster_id) {
            if let Some(old_cluster_id) = old_cluster.as_ref() {
                self.spore_by_cluster.remove(
                    keys::encode_spore_by_cluster_key(old_cluster_id, &spore_id).as_slice(),
                );
                if was_live {
                    let old_agg = self.cluster_aggs.get_mut(old_cluster_id).ok_or_else(|| {
                        anyhow!(
                            "missing old cluster aggregate during spore move: cluster_id=0x{}, spore_id=0x{}",
                            hex::encode(old_cluster_id),
                            hex::encode(&spore_id)
                        )
                    })?;
                    old_agg.live_count = checked_next_i64(
                        old_agg.live_count,
                        -1,
                        "cluster live_count move old",
                        &spore_id,
                        tx.block_number,
                    )?;
                    Self::adjust_cluster_tier_count(
                        old_agg,
                        old_tier,
                        -1,
                        old_cluster_id,
                        &spore_id,
                    )?;
                    Self::apply_cluster_owner_transition(
                        &mut self.cluster_owner_counts,
                        &mut self.stats_spore_rows,
                        old_cluster_id,
                        old_owner.as_deref(),
                        None,
                        old_agg,
                    )?;
                }
            }
        }

        self.spore_by_cluster
            .insert(keys::encode_spore_by_cluster_key(&cluster_id, &spore_id).to_vec());

        let agg = self.cluster_aggs.entry(cluster_id.clone()).or_default();
        if existing.is_none() {
            agg.total_count = checked_next_i64(
                agg.total_count,
                1,
                "cluster total_count insert",
                &spore_id,
                tx.block_number,
            )?;
            agg.live_count = checked_next_i64(
                agg.live_count,
                1,
                "cluster live_count insert",
                &spore_id,
                tx.block_number,
            )?;
            Self::adjust_cluster_tier_count(agg, new_tier, 1, &cluster_id, &spore_id)?;
            Self::apply_cluster_owner_transition(
                &mut self.cluster_owner_counts,
                &mut self.stats_spore_rows,
                &cluster_id,
                None,
                Some(owner_lock.as_slice()),
                agg,
            )?;
        } else if !was_live || old_cluster.as_ref() != Some(&cluster_id) {
            agg.live_count = checked_next_i64(
                agg.live_count,
                1,
                "cluster live_count reactivate",
                &spore_id,
                tx.block_number,
            )?;
            Self::adjust_cluster_tier_count(agg, new_tier, 1, &cluster_id, &spore_id)?;
            Self::apply_cluster_owner_transition(
                &mut self.cluster_owner_counts,
                &mut self.stats_spore_rows,
                &cluster_id,
                None,
                Some(owner_lock.as_slice()),
                agg,
            )?;
            if consumed_in_same_tx {
                let hour_bucket =
                    ckbadger_common::stats_bucket::stats_hour_index(tx.chain_time_ms)?;
                let key = keys::encode_spore_hourly_key(&cluster_id, hour_bucket);
                let current = *self
                    .spore_hourly_transfers
                    .get(key.as_slice())
                    .unwrap_or(&0);
                let next = checked_next_i64(
                    current,
                    1,
                    "spore hourly transfer",
                    &spore_id,
                    tx.block_number,
                )?;
                self.spore_hourly_transfers.insert(key, next);
            }
        } else {
            // Same-cluster re-insert (transfer) — increment hourly bucket
            {
                let hour_bucket =
                    ckbadger_common::stats_bucket::stats_hour_index(tx.chain_time_ms)?;
                let key = keys::encode_spore_hourly_key(&cluster_id, hour_bucket);
                let current = *self
                    .spore_hourly_transfers
                    .get(key.as_slice())
                    .unwrap_or(&0);
                let next = checked_next_i64(
                    current,
                    1,
                    "spore hourly transfer",
                    &spore_id,
                    tx.block_number,
                )?;
                self.spore_hourly_transfers.insert(key, next);
            }
            if old_tier != new_tier {
                Self::adjust_cluster_tier_count(agg, old_tier, -1, &cluster_id, &spore_id)?;
                Self::adjust_cluster_tier_count(agg, new_tier, 1, &cluster_id, &spore_id)?;
            }
            Self::apply_cluster_owner_transition(
                &mut self.cluster_owner_counts,
                &mut self.stats_spore_rows,
                &cluster_id,
                old_owner.as_deref(),
                Some(owner_lock.as_slice()),
                agg,
            )?;
        }

        self.insert_spore_outpoint_rows(keys::ItemById::Spore, &spore_id, cell, None)?;
        let type_script_hash = cell
            .type_script_hash_id
            .map(|id| ctx.resolve_identity(id).to_vec())
            .ok_or_else(|| {
                anyhow!(
                    "missing type_script_hash for spore output: spore_id=0x{}, outpoint=0x{}:{}",
                    hex::encode(&spore_id),
                    hex::encode(cell.outpoint.tx_hash),
                    cell.outpoint.index
                )
            })?;
        let index = SporeTypeIndex {
            spore_id: spore_id.clone(),
            cluster_id: spore.cluster_id.map(|value| value.to_vec()),
        };
        self.stats_spore_rows.insert(
            keys::encode_spore_type_index_key(&type_script_hash).to_vec(),
            bincode::serialize(&index)?,
        );
        Ok(())
    }

    fn insert_mnft_issuer(
        &mut self,
        issuer: &crate::sync::bulk_build::facts::MnftIssuerProtocolFacts,
        cell: &CellFacts,
        ctx: &ReducerContext<'_>,
        tx: &ResolvedTxFacts<'_>,
    ) -> Result<()> {
        let issuer_id = issuer.issuer_id.to_vec();
        let owner_lock = ctx.resolve_identity(cell.lock_script_hash_id).to_vec();
        let existing = self.mnft_entries.get(&issuer_id).cloned();
        let existing = self.object_row_after_late_consume(true, &issuer_id, existing, tx)?;
        if existing
            .as_ref()
            .is_some_and(|entry| entry.standard != ObjectStandard::MnftIssuer)
        {
            bail!(
                "mNFT issuer id collides with non-issuer object entry: issuer_id=0x{} block={}",
                hex::encode(&issuer_id),
                tx.block_number
            );
        }

        self.mnft_entries.insert(
            issuer_id,
            ObjectEntry {
                unread: None,
                standard: ObjectStandard::MnftIssuer,
                collection_id: None,
                token_id: None,
                owner_lock_hash: Some(owner_lock),
                name: issuer.name.clone(),
                description: None,
                is_live: true,
                created_at_block: existing
                    .as_ref()
                    .map(|entry| entry.created_at_block)
                    .unwrap_or(tx.block_number),
                created_at_tx: existing
                    .as_ref()
                    .map(|entry| entry.created_at_tx.clone())
                    .unwrap_or_else(|| tx.tx_hash.to_vec()),
                extra: ObjectExtra::MnftIssuer {
                    class_count: issuer.class_count,
                    set_count: issuer.set_count,
                    info: issuer.info.clone(),
                },
            },
        );
        Ok(())
    }

    fn insert_mnft_class(
        &mut self,
        class: &crate::sync::bulk_build::facts::MnftClassProtocolFacts,
        cell: &CellFacts,
        ctx: &ReducerContext<'_>,
        tx: &ResolvedTxFacts<'_>,
    ) -> Result<()> {
        let class_id = class.class_id.clone();
        let owner_lock = ctx.resolve_identity(cell.lock_script_hash_id).to_vec();
        let existing = self.mnft_entries.get(&class_id).cloned();
        let existing = self.object_row_after_late_consume(true, &class_id, existing, tx)?;
        if existing
            .as_ref()
            .is_some_and(|entry| entry.standard != ObjectStandard::MnftClass)
        {
            bail!(
                "mNFT class id collides with non-class object entry: class_id=0x{} block={}",
                hex::encode(&class_id),
                tx.block_number
            );
        }
        if let Some(existing_collection_id) = existing
            .as_ref()
            .and_then(|entry| entry.collection_id.as_ref())
        {
            if existing_collection_id.as_slice() != class.issuer_id {
                bail!(
                    "mNFT class issuer changed across writes: class_id=0x{} old_issuer=0x{} new_issuer=0x{} block={}",
                    hex::encode(&class_id),
                    hex::encode(existing_collection_id),
                    hex::encode(class.issuer_id),
                    tx.block_number
                );
            }
        }
        // The tier the class's live tokens are counted under, by the one rule
        // their inserts and consumes read (`resolve_mnft_token_tier`): the
        // class row's, or `Unknown` while the class has no row. A token
        // created before its class (earlier in the class's creating
        // transaction, or while the class cell was unreadable) was counted
        // under `Unknown`; when the class's row then takes another tier, its
        // live tokens move with it, as at a renderer change (lane "protocol
        // drift", S, round 2, R11: the count made right where it is written).
        let counted_tier = self.resolve_mnft_token_tier(&class_id);

        self.mnft_entries.insert(
            class_id.clone(),
            ObjectEntry {
                unread: None,
                standard: ObjectStandard::MnftClass,
                collection_id: Some(class.issuer_id.to_vec()),
                token_id: None,
                owner_lock_hash: Some(owner_lock),
                name: class.name.clone(),
                description: class.description.clone(),
                is_live: true,
                created_at_block: existing
                    .as_ref()
                    .map(|entry| entry.created_at_block)
                    .unwrap_or(tx.block_number),
                created_at_tx: existing
                    .as_ref()
                    .map(|entry| entry.created_at_tx.clone())
                    .unwrap_or_else(|| tx.tx_hash.to_vec()),
                extra: ObjectExtra::MnftClass {
                    description: class.description.clone(),
                    renderer: class.renderer.clone(),
                    total: class.total,
                    issued: class.issued,
                    configure: class.configure,
                    composition_tier: crate::parser::media_source::analyze_renderer_tier(
                        class.renderer.as_deref(),
                    ),
                },
            },
        );

        let new_tier =
            crate::parser::media_source::analyze_renderer_tier(class.renderer.as_deref());

        let agg = self
            .object_collection_aggs
            .entry(class_id.clone())
            .or_default();
        agg.name = class.name.clone();
        agg.standard = ObjectStandard::MnftClass;
        // The class's tier changed (a renderer change, or its first row):
        // shift all live tokens from the tier they were counted under to it.
        if counted_tier != new_tier && agg.live_count > 0 {
            let count = agg.live_count;
            Self::adjust_object_collection_tier_count(
                agg,
                counted_tier,
                -count,
                &class_id,
                &class_id,
            )?;
            Self::adjust_object_collection_tier_count(agg, new_tier, count, &class_id, &class_id)?;
        }

        let output_index = Self::as_i16_outpoint_index(&cell.outpoint, "mNFT class")?;
        self.object_outpoints.insert(
            keys::encode_mnft_class_outpoint_key(&cell.outpoint.tx_hash, output_index).to_vec(),
            class_id,
        );
        Ok(())
    }

    fn insert_mnft_token(
        &mut self,
        token: &crate::sync::bulk_build::facts::MnftTokenProtocolFacts,
        cell: &CellFacts,
        ctx: &ReducerContext<'_>,
        tx: &ResolvedTxFacts<'_>,
        consumed_in_same_tx: bool,
    ) -> Result<()> {
        let token_id = token.token_id.clone();
        let class_id = token.class_id.clone();
        let owner_lock = ctx.resolve_identity(cell.lock_script_hash_id).to_vec();
        let existing = self.mnft_entries.get(&token_id).cloned();
        let existing = self.object_row_after_late_consume(true, &token_id, existing, tx)?;
        if existing
            .as_ref()
            .is_some_and(|entry| entry.standard != ObjectStandard::MnftToken)
        {
            bail!(
                "mNFT token id collides with non-token object entry: token_id=0x{} block={}",
                hex::encode(&token_id),
                tx.block_number
            );
        }
        if let Some(existing_collection_id) = existing
            .as_ref()
            .and_then(|entry| entry.collection_id.as_ref())
        {
            if existing_collection_id != &class_id {
                bail!(
                    "mNFT token class changed across writes: token_id=0x{} old_class=0x{} new_class=0x{} block={}",
                    hex::encode(&token_id),
                    hex::encode(existing_collection_id),
                    hex::encode(&class_id),
                    tx.block_number
                );
            }
        }

        let was_live = existing.as_ref().is_some_and(|entry| entry.is_live);
        let old_owner = if was_live {
            existing
                .as_ref()
                .and_then(|entry| entry.owner_lock_hash.clone())
        } else {
            None
        };
        if was_live && old_owner.is_none() {
            bail!(
                "mNFT live token missing owner_lock_hash during transfer: class_id=0x{}, token_id=0x{}",
                hex::encode(&class_id),
                hex::encode(&token_id)
            );
        }

        self.mnft_entries.insert(
            token_id.clone(),
            ObjectEntry {
                unread: None,
                standard: ObjectStandard::MnftToken,
                collection_id: Some(class_id.clone()),
                token_id: Some(token_id.clone()),
                owner_lock_hash: Some(owner_lock.clone()),
                name: None,
                description: None,
                is_live: true,
                created_at_block: existing
                    .as_ref()
                    .map(|entry| entry.created_at_block)
                    .unwrap_or(tx.block_number),
                created_at_tx: existing
                    .as_ref()
                    .map(|entry| entry.created_at_tx.clone())
                    .unwrap_or_else(|| tx.tx_hash.to_vec()),
                extra: ObjectExtra::MnftToken {
                    token_index: token.token_index,
                    characteristic: token.characteristic.clone(),
                    configure: token.configure,
                    state: token.state,
                },
            },
        );

        self.mnft_by_collection
            .insert(keys::encode_object_by_collection_key(&class_id, &token_id));

        let token_tier = self.resolve_mnft_token_tier(&class_id);
        let agg = self
            .object_collection_aggs
            .entry(class_id.clone())
            .or_default();
        agg.standard = ObjectStandard::MnftClass;
        if existing.is_none() {
            agg.total_count = checked_next_i64(
                agg.total_count,
                1,
                "mnft collection total_count insert",
                &token_id,
                tx.block_number,
            )?;
            agg.live_count = checked_next_i64(
                agg.live_count,
                1,
                "mnft collection live_count insert",
                &token_id,
                tx.block_number,
            )?;
            Self::adjust_object_collection_tier_count(agg, token_tier, 1, &class_id, &token_id)?;
            Self::apply_mnft_owner_transition(
                &mut self.mnft_owner_counts,
                &class_id,
                None,
                Some(owner_lock.as_slice()),
                agg,
            )?;
        } else if !was_live {
            agg.live_count = checked_next_i64(
                agg.live_count,
                1,
                "mnft collection live_count reactivate",
                &token_id,
                tx.block_number,
            )?;
            Self::adjust_object_collection_tier_count(agg, token_tier, 1, &class_id, &token_id)?;
            Self::apply_mnft_owner_transition(
                &mut self.mnft_owner_counts,
                &class_id,
                None,
                Some(owner_lock.as_slice()),
                agg,
            )?;
            if consumed_in_same_tx {
                self.increment_mnft_hourly_transfer(
                    &class_id,
                    &token_id,
                    tx.chain_time_ms,
                    tx.block_number,
                )?;
            }
        } else {
            // Re-insert (transfer) — increment hourly bucket unconditionally,
            // matching the live sync path in db/writer/mnft.rs.
            {
                let hour_bucket =
                    ckbadger_common::stats_bucket::stats_hour_index(tx.chain_time_ms)?;
                let key = keys::encode_object_hourly_key(&class_id, hour_bucket).to_vec();
                let current = *self.mnft_hourly_transfers.get(key.as_slice()).unwrap_or(&0);
                let next = checked_next_i64(
                    current,
                    1,
                    "mnft hourly transfer",
                    &token_id,
                    tx.block_number,
                )?;
                self.mnft_hourly_transfers.insert(key, next);
            }
            Self::apply_mnft_owner_transition(
                &mut self.mnft_owner_counts,
                &class_id,
                old_owner.as_deref(),
                Some(owner_lock.as_slice()),
                agg,
            )?;
        }

        let type_script_hash = cell
            .type_script_hash_id
            .map(|id| ctx.resolve_identity(id).to_vec())
            .ok_or_else(|| {
                anyhow!(
                    "missing type_script_hash for mNFT token output: token_id=0x{}, outpoint=0x{}:{}",
                    hex::encode(&token_id),
                    hex::encode(cell.outpoint.tx_hash),
                    cell.outpoint.index
                )
            })?;
        self.insert_mnft_type_index(type_script_hash, &class_id, &token_id, tx.block_number)?;

        let output_index = Self::as_i16_outpoint_index(&cell.outpoint, "mNFT token")?;
        self.object_outpoints.insert(
            keys::encode_mnft_token_outpoint_key(&cell.outpoint.tx_hash, output_index).to_vec(),
            token_id,
        );
        Ok(())
    }

    /// Reduce a `.bit` AccountCell `tx` created. Returns the account's action
    /// it records on the out point, which the transaction's `.bit`
    /// collection activity row takes.
    fn insert_dotbit(
        &mut self,
        dotbit: &crate::sync::bulk_build::facts::DotbitProtocolFacts,
        cell: &CellFacts,
        ctx: &ReducerContext<'_>,
        tx: &ResolvedTxFacts<'_>,
        consumed_in_same_tx_owner: Option<&[u8]>,
        consumed_for_action: Option<IdentityActionState>,
    ) -> Result<AssetAction> {
        let account_id = dotbit.account_id.to_vec();
        let owner_lock = ctx.resolve_identity(cell.lock_script_hash_id).to_vec();
        let key = keys::encode_identity_data_key(IdentityStandard::DotBit, &dotbit.account_id);
        let existing = self.identities.get(key.as_slice()).cloned();
        let existing = self.identity_row_after_late_consume(
            IdentityStandard::DotBit,
            &dotbit.account_id,
            &key,
            existing,
            tx,
        )?;
        let previous = IdentityActionState::for_output(consumed_for_action, existing.as_ref())
            .with_context(|| {
                format!(
                    "identity action snapshot: item=0x{} block={} tx=0x{}",
                    hex::encode(&account_id),
                    tx.block_number,
                    hex::encode(tx.tx_hash)
                )
            })?;
        let item_action = crate::db::writer::dotbit::classify_identity_output_action(
            previous.as_ref(),
            &owner_lock,
            dotbit.expired_at,
        )
        .map_err(|error| {
            anyhow!(
                "identity action item=0x{} block={} tx=0x{}: {error}",
                hex::encode(&account_id),
                tx.block_number,
                hex::encode(tx.tx_hash)
            )
        })?;
        let was_live = existing.as_ref().is_some_and(|entry| entry.is_live);
        let old_owner = if was_live {
            existing
                .as_ref()
                .and_then(|entry| entry.owner_lock_hash.clone())
        } else {
            None
        };
        if was_live && old_owner.is_none() {
            bail!(
                ".bit live identity missing owner_lock_hash during transfer: account_id=0x{} block={}",
                hex::encode(&account_id),
                tx.block_number
            );
        }

        // The witness-stated fields by the one rule both paths call (re-sync
        // round D, rule 3): this witness's, else the `.bit` row's (`existing`,
        // the entry the reducer already holds), else none.
        let witnessed = crate::db::writer::dotbit::merge_dotbit_witness_fields(
            crate::db::writer::dotbit::DotbitWitnessFields {
                name: dotbit.account.clone(),
                registered_at: dotbit.registered_at,
                status: dotbit.status,
            },
            existing
                .as_ref()
                .map(|row| {
                    crate::db::writer::dotbit::DotbitWitnessFields::of_row(row, &dotbit.account_id)
                })
                .transpose()?,
        );

        self.identities.insert(
            key.to_vec(),
            IdentityEntry {
                unread: None,
                standard: IdentityStandard::DotBit,
                owner_lock_hash: Some(owner_lock.clone()),
                name: witnessed.name,
                is_live: true,
                created_at_block: existing
                    .as_ref()
                    .map(|entry| entry.created_at_block)
                    .unwrap_or(tx.block_number),
                created_at_tx: existing
                    .as_ref()
                    .map(|entry| entry.created_at_tx.clone())
                    .unwrap_or_else(|| tx.tx_hash.to_vec()),
                extra: IdentityExtra::DotBit {
                    expired_at: dotbit.expired_at,
                    registered_at: witnessed.registered_at,
                    status: witnessed.status,
                },
            },
        );

        if existing.is_none() {
            self.identity_by_collection.insert(
                keys::encode_identity_by_collection_key(&DOTBIT_SENTINEL_COLLECTION, &account_id)
                    .to_vec(),
            );
        }

        let dotbit_owner_counts = &mut self.dotbit_owner_counts;
        let agg = self
            .dotbit_agg
            .get_or_insert_with(|| IdentityCollectionAggregate {
                name: Some(".bit".to_string()),
                standard: IdentityStandard::DotBit,
                ..IdentityCollectionAggregate::default()
            });
        if existing.is_none() {
            agg.total_count = checked_next_i64(
                agg.total_count,
                1,
                ".bit total_count",
                &account_id,
                tx.block_number,
            )?;
            agg.live_count = checked_next_i64(
                agg.live_count,
                1,
                ".bit live_count",
                &account_id,
                tx.block_number,
            )?;
        } else if !was_live {
            agg.live_count = checked_next_i64(
                agg.live_count,
                1,
                ".bit live_count reactivate",
                &account_id,
                tx.block_number,
            )?;
        }

        Self::apply_dotbit_owner_transition(
            dotbit_owner_counts,
            old_owner.as_deref(),
            Some(owner_lock.as_slice()),
            agg,
        )?;
        let transfer_from_owner = if was_live {
            old_owner.as_deref()
        } else {
            consumed_in_same_tx_owner
        };
        if transfer_from_owner.is_some() && transfer_from_owner != Some(owner_lock.as_slice()) {
            self.increment_dotbit_hourly_transfer(&account_id, tx.chain_time_ms, tx.block_number)?;
        }
        self.insert_dotbit_outpoint_rows(&account_id, cell, item_action)?;
        Ok(item_action)
    }

    fn insert_bit_cell(
        &mut self,
        bit_cell: &crate::sync::bulk_build::facts::BitCellProtocolFacts,
        cell: &CellFacts,
        ctx: &ReducerContext<'_>,
        tx: &ResolvedTxFacts<'_>,
        consumed_for_action: Option<IdentityActionState>,
    ) -> Result<AssetAction> {
        let identity_id = bit_cell.identity_id.to_vec();
        let owner_lock = ctx.resolve_identity(cell.lock_script_hash_id).to_vec();
        let key = keys::encode_identity_data_key(IdentityStandard::BitCell, &bit_cell.identity_id);
        let existing = self.identities.get(key.as_slice()).cloned();
        let existing = self.identity_row_after_late_consume(
            IdentityStandard::BitCell,
            &bit_cell.identity_id,
            &key,
            existing,
            tx,
        )?;
        let previous = IdentityActionState::for_output(consumed_for_action, existing.as_ref())
            .with_context(|| {
                format!(
                    "identity action snapshot: item=0x{} block={} tx=0x{}",
                    hex::encode(&identity_id),
                    tx.block_number,
                    hex::encode(tx.tx_hash)
                )
            })?;
        let item_action = crate::db::writer::dotbit::classify_identity_output_action(
            previous.as_ref(),
            &owner_lock,
            Some(bit_cell.expired_at),
        )
        .map_err(|error| {
            anyhow!(
                "identity action item=0x{} block={} tx=0x{}: {error}",
                hex::encode(&identity_id),
                tx.block_number,
                hex::encode(tx.tx_hash)
            )
        })?;
        let was_live = existing.as_ref().is_some_and(|entry| entry.is_live);
        let old_owner = if was_live {
            existing
                .as_ref()
                .and_then(|entry| entry.owner_lock_hash.clone())
        } else {
            None
        };
        if was_live && old_owner.is_none() {
            bail!(
                ".bit Cell live identity missing owner_lock_hash during transfer: identity_id=0x{} block={}",
                hex::encode(&identity_id),
                tx.block_number
            );
        }

        self.identities.insert(
            key.to_vec(),
            IdentityEntry {
                unread: None,
                standard: IdentityStandard::BitCell,
                owner_lock_hash: Some(owner_lock.clone()),
                name: Some(bit_cell.account.clone()),
                is_live: true,
                created_at_block: existing
                    .as_ref()
                    .map(|entry| entry.created_at_block)
                    .unwrap_or(tx.block_number),
                created_at_tx: existing
                    .as_ref()
                    .map(|entry| entry.created_at_tx.clone())
                    .unwrap_or_else(|| tx.tx_hash.to_vec()),
                extra: IdentityExtra::BitCell {
                    account_id: bit_cell.account_id.to_vec(),
                    expired_at: bit_cell.expired_at,
                },
            },
        );

        if existing.is_none() {
            self.identity_by_collection.insert(
                keys::encode_identity_by_collection_key(
                    &BIT_CELL_SENTINEL_COLLECTION,
                    &identity_id,
                )
                .to_vec(),
            );
        }

        let owner_counts = &mut self.bit_cell_owner_counts;
        let agg = self
            .bit_cell_agg
            .get_or_insert_with(|| IdentityCollectionAggregate {
                name: Some(".bit Cell".to_string()),
                standard: IdentityStandard::BitCell,
                ..IdentityCollectionAggregate::default()
            });
        if existing.is_none() {
            agg.total_count = checked_next_i64(
                agg.total_count,
                1,
                ".bit Cell total_count",
                &identity_id,
                tx.block_number,
            )?;
            agg.live_count = checked_next_i64(
                agg.live_count,
                1,
                ".bit Cell live_count",
                &identity_id,
                tx.block_number,
            )?;
        } else if !was_live {
            agg.live_count = checked_next_i64(
                agg.live_count,
                1,
                ".bit Cell live_count reactivate",
                &identity_id,
                tx.block_number,
            )?;
        }

        Self::apply_identity_owner_transition(
            owner_counts,
            old_owner.as_deref(),
            Some(owner_lock.as_slice()),
            agg,
            ".bit Cell",
        )?;
        self.insert_spore_outpoint_rows(
            keys::ItemById::BitCell,
            &identity_id,
            cell,
            Some(item_action),
        )?;
        Ok(item_action)
    }

    fn consume_did(&mut self, did_id: &[u8]) -> Result<()> {
        let entry = self
            .identities
            .get_mut(keys::encode_identity_data_key(IdentityStandard::DidCkb, did_id).as_slice())
            .ok_or_else(|| {
                crate::db::writer::dotbit::missing_identity_at_consume(
                    IdentityStandard::DidCkb,
                    did_id,
                )
            })?;
        // A row already not live: two live cells of one id, each spent, a
        // chain shape (lane "protocol drift", S; the live path's
        // `consume_spore` says why): consuming it changes nothing.
        if !entry.is_live {
            return Ok(());
        }
        let old_owner = entry.owner_lock_hash.clone();
        entry.is_live = false;
        entry.owner_lock_hash = None;

        let did_owner_counts = &mut self.did_owner_counts;
        let agg = self
            .did_agg
            .get_or_insert_with(|| IdentityCollectionAggregate {
                name: Some("did:ckb".to_string()),
                standard: IdentityStandard::DidCkb,
                ..IdentityCollectionAggregate::default()
            });
        agg.live_count =
            checked_next_i64(agg.live_count, -1, "did:ckb live_count consume", did_id, 0)?;
        Self::apply_identity_owner_count_transition(
            did_owner_counts,
            "did:ckb",
            old_owner.as_deref(),
            None,
            agg,
        )
    }

    /// Why a consumed Spore's entry is a live Spore's, by the Spore contract
    /// (spore-contract 0.1.0, 0.2.1, 0.2.2-beta.2, master; every registered Spore
    /// pair runs one of these binaries): a Spore's id is its creation's Type ID,
    /// checked at its creation (0.1.0 `verify_type_id(index, Output)`:
    /// `type_id[..] == verify_id[..]`; 0.2.x `verify_type_id(index)`:
    /// `type_id_args.as_ref()[..32] == expected_id`) over
    /// `calc_type_id(first_input, output_index)` (`blake2b.update(prevout_hash);
    /// blake2b.update(&(output_index as u64).to_le_bytes())`), and a group holds one
    /// cell a side (`if spore_in_output.len() > 1 { return Err(…ConflictCreation) }`,
    /// `if spore_in_input.len() > 1 { return Err(…MultipleSpend) }`). Two live
    /// cells of one id would need one first input and one output index: one cell.
    /// A Cluster's id is the same Type ID of its own cell, so no Spore id is a
    /// cluster's. The checks below are the store contradicting itself (re-sync
    /// round C, round 2, R1).
    fn consume_spore(&mut self, spore_id: &[u8]) -> Result<()> {
        let entry = self
            .spore_entries
            .get_mut(spore_id)
            .ok_or_else(|| crate::db::writer::missing_spore_at_consume(spore_id))?;
        if entry.standard != ObjectStandard::Spore {
            return Err(crate::db::writer::spore_id_of_another_standard(
                entry.standard,
                spore_id,
            ));
        }
        if !entry.is_live {
            bail!(
                "spore already consumed: spore_id=0x{}",
                hex::encode(spore_id)
            );
        }

        let old_owner = entry.owner_lock_hash.clone();
        let cluster_id = entry.collection_id.clone().ok_or_else(|| {
            anyhow!(
                "live spore missing collection_id during consume: spore_id=0x{}",
                hex::encode(spore_id)
            )
        })?;
        let old_tier = Self::spore_media_tier(entry);
        entry.is_live = false;
        entry.owner_lock_hash = None;

        let agg = self
            .cluster_aggs
            .get_mut(cluster_id.as_slice())
            .ok_or_else(|| {
                anyhow!(
                "missing cluster aggregate during spore consume: cluster_id=0x{}, spore_id=0x{}",
                hex::encode(&cluster_id),
                hex::encode(spore_id)
            )
            })?;
        agg.live_count = checked_next_i64(
            agg.live_count,
            -1,
            "cluster live_count consume",
            spore_id,
            0,
        )?;
        Self::adjust_cluster_tier_count(agg, old_tier, -1, &cluster_id, spore_id)?;
        Self::apply_cluster_owner_transition(
            &mut self.cluster_owner_counts,
            &mut self.stats_spore_rows,
            &cluster_id,
            old_owner.as_deref(),
            None,
            agg,
        )
    }

    /// Why a consumed Cluster's entry is a live cluster's, by the Cluster contract
    /// (spore-contract 0.1.0, 0.2.1, 0.2.2-beta.2, master): it is never destroyed
    /// (`(1, 0) => { return Err(Error::InvalidClusterOperation); }` under "can not
    /// destroy a cluster cell"; 0.1.0 `Error::InvalidOperation`), a group holds one
    /// cell a side (`if cluster_in_output.len() > 1 { … // Conflict Creation`), and
    /// its id is its creation's Type ID (`verify_type_id(index)`,
    /// `type_id_args.as_ref()[..32] == expected_id`): one live cell an id, which
    /// is no Spore's. The checks below are the store contradicting itself
    /// (re-sync round C, round 2, R1).
    fn consume_cluster(&mut self, cluster_id: &[u8; 32]) -> Result<()> {
        let entry = self
            .spore_entries
            .get_mut(cluster_id.as_slice())
            .ok_or_else(|| {
                anyhow!(
                    "missing cluster during consume: cluster_id=0x{}",
                    hex::encode(cluster_id)
                )
            })?;
        if entry.standard != ObjectStandard::SporeCluster {
            bail!(
                "consume_cluster expected cluster entry, found {:?}: cluster_id=0x{}",
                entry.standard,
                hex::encode(cluster_id)
            );
        }
        if !entry.is_live {
            bail!(
                "cluster already consumed: cluster_id=0x{}",
                hex::encode(cluster_id)
            );
        }

        entry.is_live = false;
        entry.owner_lock_hash = None;
        Ok(())
    }

    /// What the issuer contract's source says of a consumed issuer's entry
    /// (ckb-nft-scripts v0.1.0, v0.2.0, v0.3.0, v0.4.0, develop), which holds
    /// for the binaries read and not for the next one its Type ID may name
    /// (lane "protocol drift", S: an entry already not live is consumed as a
    /// class's, changing nothing; `db/writer/mnft.rs`
    /// `consume_mnft_issuer_or_class`): its
    /// cells are counted by the whole script from v0.2.0 (`type_.as_slice() ==
    /// issuer_type.as_slice()`) and by the type args alone in v0.1.0
    /// (`count_cells_by_type_args(source, &|type_args: &Bytes| type_args[..] ==
    /// args[..])`), `(0, 1) => Ok(Action::Create)`, `(1, 1) =>
    /// Ok(Action::Update)`, `(1, 0) => Ok(Action::Destroy)`, `_ =>
    /// Err(Error::IssuerCellsCountError)`, and in every version a creation's
    /// args are its Type ID (`if issuer_args[..] != ret[0..ISSUER_TYPE_ARGS_LEN]
    /// { return Err(Error::TypeArgsInvalid); }` over `blake2b(first_input,
    /// first_output_index)`): one creation an args, which holds the conclusion
    /// for v0.1.0 too (re-sync round E, round 2, G5). The issuer id is the first
    /// 20 bytes of the script's hash: one script, one live cell, by that source.
    /// Ids are 20 (issuer), 24 (class) and 28 or more (token) bytes, so no id
    /// names two standards: the missing entry and the standard check below are
    /// the store contradicting itself (re-sync round C, round 2, R1).
    fn consume_mnft_issuer(&mut self, issuer_id: &[u8; 20]) -> Result<()> {
        let entry = self
            .mnft_entries
            .get_mut(issuer_id.as_slice())
            .ok_or_else(|| {
                anyhow!(
                    "missing mNFT issuer during consume: issuer_id=0x{}",
                    hex::encode(issuer_id)
                )
            })?;
        if entry.standard != ObjectStandard::MnftIssuer {
            bail!(
                "consume_mnft_issuer expected issuer entry, found {:?}: issuer_id=0x{}",
                entry.standard,
                hex::encode(issuer_id)
            );
        }
        // An entry already not live: a chain shape, as a class's (lane
        // "protocol drift", S; `db/writer/mnft.rs`
        // `consume_mnft_issuer_or_class` says why): consuming it changes
        // nothing.
        if !entry.is_live {
            return Ok(());
        }
        entry.is_live = false;
        entry.owner_lock_hash = None;
        Ok(())
    }

    fn consume_mnft_class(&mut self, class_id: &[u8]) -> Result<()> {
        let entry = self.mnft_entries.get_mut(class_id).ok_or_else(|| {
            anyhow!(
                "missing mNFT class during consume: class_id=0x{}",
                hex::encode(class_id)
            )
        })?;
        if entry.standard != ObjectStandard::MnftClass {
            bail!(
                "consume_mnft_class expected class entry, found {:?}: class_id=0x{}",
                entry.standard,
                hex::encode(class_id)
            );
        }
        // An entry already not live is a chain shape, not a contradiction:
        // one class id can have two live cells, by two routes
        // (`db/writer/mnft.rs` `consume_mnft_issuer_or_class` quotes the
        // lines): (a) the class's `type` reference and its binary by a data
        // hash type in one transaction, v0.2.0 to develop; (b) two class
        // cells under the `type` reference issued from anyone's own
        // "issuer" script, every version. The id keeps ONE row; consuming it
        // while it is not live changes nothing (re-sync round C, rule 5;
        // round 2, R1).
        entry.is_live = false;
        entry.owner_lock_hash = None;
        Ok(())
    }

    fn consume_mnft_token(&mut self, token_id: &[u8]) -> Result<()> {
        let entry = self.mnft_entries.get_mut(token_id).ok_or_else(|| {
            anyhow!(
                "missing mNFT token during consume: token_id=0x{}",
                hex::encode(token_id)
            )
        })?;
        if entry.standard != ObjectStandard::MnftToken {
            bail!(
                "consume_mnft_token expected token entry, found {:?}: token_id=0x{}",
                entry.standard,
                hex::encode(token_id)
            );
        }
        // An entry already not live is a chain shape: one token id can have
        // two live cells (re-sync round C, round 2, R1; `db/writer/mnft.rs`
        // `consume_mnft_token_with_state` names both routes). The id keeps
        // ONE row; consuming it while it is not live changes nothing.
        if !entry.is_live {
            return Ok(());
        }
        let old_owner = entry.owner_lock_hash.clone().ok_or_else(|| {
            anyhow!(
                "mNFT live token missing owner_lock_hash during consume: token_id=0x{}",
                hex::encode(token_id)
            )
        })?;
        let class_id = entry.collection_id.clone().ok_or_else(|| {
            anyhow!(
                "mNFT token missing class_id during consume: token_id=0x{}",
                hex::encode(token_id)
            )
        })?;
        entry.is_live = false;
        entry.owner_lock_hash = None;

        let token_tier = self.resolve_mnft_token_tier(&class_id);
        let agg = self
            .object_collection_aggs
            .get_mut(class_id.as_slice())
            .ok_or_else(|| {
                anyhow!(
                    "mNFT collection aggregate missing during consume: class_id=0x{}, token_id=0x{}",
                    hex::encode(&class_id),
                    hex::encode(token_id)
                )
            })?;
        agg.live_count = checked_next_i64(
            agg.live_count,
            -1,
            "mnft collection live_count consume",
            token_id,
            0,
        )?;
        Self::adjust_object_collection_tier_count(agg, token_tier, -1, &class_id, token_id)?;
        Self::apply_mnft_owner_transition(
            &mut self.mnft_owner_counts,
            &class_id,
            Some(old_owner.as_slice()),
            None,
            agg,
        )
    }

    fn consume_dotbit(&mut self, account_id: &[u8; 20]) -> Result<()> {
        let entry = self
            .identities
            .get_mut(
                keys::encode_identity_data_key(IdentityStandard::DotBit, account_id).as_slice(),
            )
            .ok_or_else(|| {
                crate::db::writer::dotbit::missing_identity_at_consume(
                    IdentityStandard::DotBit,
                    account_id,
                )
            })?;
        // A row already not live: two live AccountCells of one account, each
        // spent, a chain shape (lane "protocol drift", S; the live path's
        // `consume_dotbit_account_with_state` says why): consuming it changes
        // nothing.
        if !entry.is_live {
            return Ok(());
        }
        let old_owner = entry.owner_lock_hash.clone().ok_or_else(|| {
            anyhow!(
                ".bit live account missing owner_lock_hash during consume: account_id=0x{}",
                hex::encode(account_id)
            )
        })?;
        entry.is_live = false;
        entry.owner_lock_hash = None;

        let dotbit_owner_counts = &mut self.dotbit_owner_counts;
        let agg = self
            .dotbit_agg
            .get_or_insert_with(|| IdentityCollectionAggregate {
                name: Some(".bit".to_string()),
                standard: IdentityStandard::DotBit,
                ..IdentityCollectionAggregate::default()
            });
        agg.live_count =
            checked_next_i64(agg.live_count, -1, ".bit live_count consume", account_id, 0)?;
        Self::apply_dotbit_owner_transition(
            dotbit_owner_counts,
            Some(old_owner.as_slice()),
            None,
            agg,
        )
    }

    fn consume_bit_cell(&mut self, identity_id: &[u8; 32]) -> Result<()> {
        let entry = self
            .identities
            .get_mut(
                keys::encode_identity_data_key(IdentityStandard::BitCell, identity_id).as_slice(),
            )
            .ok_or_else(|| {
                crate::db::writer::dotbit::missing_identity_at_consume(
                    IdentityStandard::BitCell,
                    identity_id,
                )
            })?;
        // A row already not live: two live cells of one id, each spent, a
        // chain shape (lane "protocol drift", S; the live path's
        // `consume_spore` says why): consuming it changes nothing.
        if !entry.is_live {
            return Ok(());
        }
        let old_owner = entry.owner_lock_hash.clone().ok_or_else(|| {
            anyhow!(
                ".bit Cell live identity missing owner_lock_hash during consume: identity_id=0x{}",
                hex::encode(identity_id)
            )
        })?;
        entry.is_live = false;
        entry.owner_lock_hash = None;

        let owner_counts = &mut self.bit_cell_owner_counts;
        let agg = self
            .bit_cell_agg
            .get_or_insert_with(|| IdentityCollectionAggregate {
                name: Some(".bit Cell".to_string()),
                standard: IdentityStandard::BitCell,
                ..IdentityCollectionAggregate::default()
            });
        agg.live_count = checked_next_i64(
            agg.live_count,
            -1,
            ".bit Cell live_count consume",
            identity_id,
            0,
        )?;
        Self::apply_identity_owner_transition(
            owner_counts,
            Some(old_owner.as_slice()),
            None,
            agg,
            ".bit Cell",
        )
    }

    fn apply_identity_owner_transition(
        owner_counts: &mut BTreeMap<Vec<u8>, i64>,
        old_owner: Option<&[u8]>,
        new_owner: Option<&[u8]>,
        agg: &mut IdentityCollectionAggregate,
        label: &str,
    ) -> Result<()> {
        if old_owner == new_owner {
            return Ok(());
        }

        if let Some(old_owner) = old_owner {
            let current = *owner_counts.get(old_owner).unwrap_or(&0);
            if current <= 0 {
                bail!(
                    "{} owner count underflow: lock_hash=0x{}, current={}",
                    label,
                    hex::encode(old_owner),
                    current
                );
            }
            if current == 1 {
                owner_counts.remove(old_owner);
                agg.holders_count = checked_next_i64(
                    agg.holders_count,
                    -1,
                    format_args!("{label} holders_count remove"),
                    old_owner,
                    0,
                )?;
            } else {
                owner_counts.insert(old_owner.to_vec(), current - 1);
            }
        }

        if let Some(new_owner) = new_owner {
            let current = *owner_counts.get(new_owner).unwrap_or(&0);
            if current == 0 {
                agg.holders_count = checked_next_i64(
                    agg.holders_count,
                    1,
                    format_args!("{label} holders_count add"),
                    new_owner,
                    0,
                )?;
            }
            owner_counts.insert(new_owner.to_vec(), current + 1);
        }

        Ok(())
    }

    /// Per-owner live counts and the collection's holder count. The owner
    /// bytes are a lock hash for every identity standard but `.cell`, whose
    /// owner is the 20-byte prefix the chain stores — one algorithm either way.
    fn apply_identity_owner_count_transition(
        did_owner_counts: &mut BTreeMap<Vec<u8>, i64>,
        standard: &str,
        old_owner: Option<&[u8]>,
        new_owner: Option<&[u8]>,
        agg: &mut IdentityCollectionAggregate,
    ) -> Result<()> {
        if old_owner == new_owner {
            return Ok(());
        }

        if let Some(old_owner) = old_owner {
            let current = *did_owner_counts.get(old_owner).unwrap_or(&0);
            if current <= 0 {
                bail!(
                    "{} owner count underflow: owner=0x{}, current={}",
                    standard,
                    hex::encode(old_owner),
                    current
                );
            }
            if current == 1 {
                did_owner_counts.remove(old_owner);
                agg.holders_count = checked_next_i64(
                    agg.holders_count,
                    -1,
                    format_args!("{standard} holders_count remove"),
                    old_owner,
                    0,
                )?;
            } else {
                did_owner_counts.insert(old_owner.to_vec(), current - 1);
            }
        }

        if let Some(new_owner) = new_owner {
            let current = *did_owner_counts.get(new_owner).unwrap_or(&0);
            if current == 0 {
                agg.holders_count = checked_next_i64(
                    agg.holders_count,
                    1,
                    format_args!("{standard} holders_count add"),
                    new_owner,
                    0,
                )?;
            }
            did_owner_counts.insert(new_owner.to_vec(), current + 1);
        }

        Ok(())
    }

    fn apply_dotbit_owner_transition(
        dotbit_owner_counts: &mut BTreeMap<Vec<u8>, i64>,
        old_owner: Option<&[u8]>,
        new_owner: Option<&[u8]>,
        agg: &mut IdentityCollectionAggregate,
    ) -> Result<()> {
        if old_owner == new_owner {
            return Ok(());
        }

        if let Some(old_owner) = old_owner {
            let current = *dotbit_owner_counts.get(old_owner).unwrap_or(&0);
            if current <= 0 {
                bail!(
                    ".bit owner count underflow: lock_hash=0x{}, current={}",
                    hex::encode(old_owner),
                    current
                );
            }
            if current == 1 {
                dotbit_owner_counts.remove(old_owner);
                agg.holders_count = checked_next_i64(
                    agg.holders_count,
                    -1,
                    ".bit holders_count remove",
                    old_owner,
                    0,
                )?;
            } else {
                dotbit_owner_counts.insert(old_owner.to_vec(), current - 1);
            }
        }

        if let Some(new_owner) = new_owner {
            let current = *dotbit_owner_counts.get(new_owner).unwrap_or(&0);
            if current == 0 {
                agg.holders_count =
                    checked_next_i64(agg.holders_count, 1, ".bit holders_count add", new_owner, 0)?;
            }
            dotbit_owner_counts.insert(new_owner.to_vec(), current + 1);
        }

        Ok(())
    }

    fn apply_mnft_owner_transition(
        mnft_owner_counts: &mut BTreeMap<(Vec<u8>, Vec<u8>), i64>,
        class_id: &[u8],
        old_owner: Option<&[u8]>,
        new_owner: Option<&[u8]>,
        agg: &mut MnftCollectionAggregate,
    ) -> Result<()> {
        if old_owner == new_owner {
            return Ok(());
        }

        if let Some(old_owner) = old_owner {
            let key = (class_id.to_vec(), old_owner.to_vec());
            let current = *mnft_owner_counts.get(&key).unwrap_or(&0);
            if current <= 0 {
                bail!(
                    "mnft owner count underflow: class_id=0x{}, lock_hash=0x{}, current={}",
                    hex::encode(class_id),
                    hex::encode(old_owner),
                    current
                );
            }
            if current == 1 {
                mnft_owner_counts.remove(&key);
                agg.holders_count = checked_next_i64(
                    agg.holders_count,
                    -1,
                    "mnft holders_count remove",
                    class_id,
                    0,
                )?;
            } else {
                mnft_owner_counts.insert(key, current - 1);
            }
        }

        if let Some(new_owner) = new_owner {
            let key = (class_id.to_vec(), new_owner.to_vec());
            let current = *mnft_owner_counts.get(&key).unwrap_or(&0);
            if current == 0 {
                agg.holders_count =
                    checked_next_i64(agg.holders_count, 1, "mnft holders_count add", class_id, 0)?;
            }
            let next = checked_next_i64(current, 1, "mnft owner count add", class_id, 0)?;
            mnft_owner_counts.insert(key, next);
        }

        Ok(())
    }

    fn apply_cluster_owner_transition(
        cluster_owner_counts: &mut BTreeMap<(Vec<u8>, Vec<u8>), i64>,
        stats_spore_rows: &mut BTreeMap<Vec<u8>, Vec<u8>>,
        cluster_id: &[u8],
        old_owner: Option<&[u8]>,
        new_owner: Option<&[u8]>,
        agg: &mut ClusterAggregate,
    ) -> Result<()> {
        if old_owner == new_owner {
            return Ok(());
        }

        if let Some(old_owner) = old_owner {
            let key = (cluster_id.to_vec(), old_owner.to_vec());
            let current = *cluster_owner_counts.get(&key).unwrap_or(&0);
            if current <= 0 {
                bail!(
                    "cluster owner count underflow: cluster_id=0x{}, lock_hash=0x{}, current={}",
                    hex::encode(cluster_id),
                    hex::encode(old_owner),
                    current
                );
            }
            if current == 1 {
                cluster_owner_counts.remove(&key);
                stats_spore_rows
                    .remove(keys::encode_cluster_owner_key(cluster_id, old_owner).as_slice());
                agg.owner_count = checked_next_i64(
                    agg.owner_count,
                    -1,
                    "cluster owner_count remove",
                    cluster_id,
                    0,
                )?;
            } else {
                let next = current - 1;
                cluster_owner_counts.insert(key, next);
                stats_spore_rows.insert(
                    keys::encode_cluster_owner_key(cluster_id, old_owner).to_vec(),
                    next.to_le_bytes().to_vec(),
                );
            }
        }

        if let Some(new_owner) = new_owner {
            let key = (cluster_id.to_vec(), new_owner.to_vec());
            let current = *cluster_owner_counts.get(&key).unwrap_or(&0);
            if current == 0 {
                agg.owner_count =
                    checked_next_i64(agg.owner_count, 1, "cluster owner_count add", cluster_id, 0)?;
            }
            let next = current + 1;
            cluster_owner_counts.insert(key, next);
            stats_spore_rows.insert(
                keys::encode_cluster_owner_key(cluster_id, new_owner).to_vec(),
                next.to_le_bytes().to_vec(),
            );
        }

        Ok(())
    }

    fn insert_mnft_type_index(
        &mut self,
        type_hash: Vec<u8>,
        class_id: &[u8],
        token_id: &[u8],
        block_number: i64,
    ) -> Result<()> {
        if let Some(existing) = self.mnft_type_indexes.get(type_hash.as_slice()) {
            if existing.collection_id != class_id {
                bail!(
                    "mNFT type index changed collection_id: type_hash=0x{}, old_class=0x{}, new_class=0x{}, token_id=0x{}, block={}",
                    hex::encode(&type_hash),
                    hex::encode(&existing.collection_id),
                    hex::encode(class_id),
                    hex::encode(token_id),
                    block_number
                );
            }
        } else {
            self.mnft_type_indexes.insert(
                type_hash,
                MnftTypeIndex {
                    collection_id: class_id.to_vec(),
                },
            );
        }
        Ok(())
    }

    fn increment_mnft_hourly_transfer(
        &mut self,
        class_id: &[u8],
        token_id: &[u8],
        timestamp_ms: i64,
        block_number: i64,
    ) -> Result<()> {
        let hour_bucket = ckbadger_common::stats_bucket::stats_hour_index(timestamp_ms)?;
        let key = keys::encode_object_hourly_key(class_id, hour_bucket).to_vec();
        let current = *self.mnft_hourly_transfers.get(key.as_slice()).unwrap_or(&0);
        let next = checked_next_i64(current, 1, "mnft hourly transfer", token_id, block_number)?;
        self.mnft_hourly_transfers.insert(key, next);
        Ok(())
    }

    fn increment_dotbit_hourly_transfer(
        &mut self,
        account_id: &[u8],
        timestamp_ms: i64,
        block_number: i64,
    ) -> Result<()> {
        let hour_bucket = ckbadger_common::stats_bucket::stats_hour_index(timestamp_ms)?;
        let key = keys::encode_object_hourly_key(&DOTBIT_SENTINEL_COLLECTION, hour_bucket).to_vec();
        let current = *self
            .dotbit_hourly_transfers
            .get(key.as_slice())
            .unwrap_or(&0);
        let next = checked_next_i64(current, 1, ".bit hourly transfer", account_id, block_number)?;
        self.dotbit_hourly_transfers.insert(key, next);
        Ok(())
    }

    fn as_i16_outpoint_index(
        outpoint: &crate::sync::bulk_build::facts::OutPointKey,
        label: &str,
    ) -> Result<i16> {
        i16::try_from(outpoint.index).map_err(|_| {
            anyhow!(
                "{} outpoint index exceeds i16: outpoint=0x{}:{}",
                label,
                hex::encode(outpoint.tx_hash),
                outpoint.index
            )
        })
    }

    /// An item's out-point rows: by out point under the shared kind, by id
    /// under the item's own kind ([`keys::ItemById`]), as the live path's
    /// `put_object_outpoint_rows`.
    fn insert_spore_outpoint_rows(
        &mut self,
        item: keys::ItemById,
        spore_id: &[u8],
        cell: &CellFacts,
        action: Option<ckbadger_store::AssetAction>,
    ) -> Result<()> {
        let output_index = i16::try_from(cell.outpoint.index).map_err(|_| {
            anyhow!(
                "spore outpoint index exceeds i16: outpoint=0x{}:{}",
                hex::encode(cell.outpoint.tx_hash),
                cell.outpoint.index
            )
        })?;
        self.object_outpoints.insert(
            keys::encode_spore_outpoint_key(&cell.outpoint.tx_hash, output_index).to_vec(),
            spore_id.to_vec(),
        );
        self.object_outpoint_by_id.insert(
            keys::encode_item_outpoint_by_id_key(
                item,
                spore_id,
                &cell.outpoint.tx_hash,
                output_index,
            ),
            action.map(ckbadger_store::AssetAction::compact),
        );
        Ok(())
    }

    fn insert_dotbit_outpoint_rows(
        &mut self,
        account_id: &[u8],
        cell: &CellFacts,
        action: ckbadger_store::AssetAction,
    ) -> Result<()> {
        let output_index = Self::as_i16_outpoint_index(&cell.outpoint, ".bit")?;
        self.object_outpoints.insert(
            keys::encode_dotbit_account_outpoint_key(&cell.outpoint.tx_hash, output_index).to_vec(),
            account_id.to_vec(),
        );
        self.object_outpoint_by_id.insert(
            keys::encode_dotbit_outpoint_by_account_id_key(
                account_id,
                &cell.outpoint.tx_hash,
                output_index,
            )
            .to_vec(),
            Some(action.compact()),
        );
        Ok(())
    }

    fn spore_media_tier(entry: &ObjectEntry) -> CompositionTier {
        match &entry.extra {
            ObjectExtra::Spore { media_profile, .. } => media_profile.tier,
            _ => CompositionTier::Unknown,
        }
    }

    fn adjust_cluster_tier_count(
        agg: &mut ClusterAggregate,
        tier: CompositionTier,
        delta: i64,
        cluster_id: &[u8],
        spore_id: &[u8],
    ) -> Result<()> {
        let slot = match tier {
            CompositionTier::PureCkb => &mut agg.pure_ckb_count,
            CompositionTier::BtcCkb => &mut agg.btc_ckb_count,
            CompositionTier::DecentralizedMixture => &mut agg.decentralized_mixture_count,
            CompositionTier::CentralizedMixture => &mut agg.centralized_mixture_count,
            CompositionTier::Unknown | CompositionTier::DecodePending => &mut agg.unknown_count,
        };
        let next = slot.checked_add(delta).ok_or_else(|| {
            anyhow!(
                "cluster tier count overflow: cluster_id=0x{}, spore_id=0x{}, tier={}, current={}, delta={}",
                hex::encode(cluster_id),
                hex::encode(spore_id),
                tier.as_str(),
                *slot,
                delta
            )
        })?;
        if next < 0 {
            bail!(
                "cluster tier count underflow: cluster_id=0x{}, spore_id=0x{}, tier={}, current={}, delta={}",
                hex::encode(cluster_id),
                hex::encode(spore_id),
                tier.as_str(),
                *slot,
                delta
            );
        }
        *slot = next;
        Ok(())
    }

    fn mnft_class_tier(entry: &ObjectEntry) -> CompositionTier {
        match &entry.extra {
            ObjectExtra::MnftClass {
                composition_tier, ..
            } => *composition_tier,
            _ => CompositionTier::Unknown,
        }
    }

    fn resolve_mnft_token_tier(&self, class_id: &[u8]) -> CompositionTier {
        self.mnft_entries
            .get(class_id)
            .map(Self::mnft_class_tier)
            .unwrap_or(CompositionTier::Unknown)
    }

    fn adjust_object_collection_tier_count(
        agg: &mut MnftCollectionAggregate,
        tier: CompositionTier,
        delta: i64,
        collection_id: &[u8],
        token_id: &[u8],
    ) -> Result<()> {
        let slot = match tier {
            CompositionTier::PureCkb => &mut agg.pure_ckb_count,
            CompositionTier::BtcCkb => &mut agg.btc_ckb_count,
            CompositionTier::DecentralizedMixture => &mut agg.decentralized_mixture_count,
            CompositionTier::CentralizedMixture => &mut agg.centralized_mixture_count,
            CompositionTier::Unknown | CompositionTier::DecodePending => &mut agg.unknown_count,
        };
        let next = slot.checked_add(delta).ok_or_else(|| {
            anyhow!(
                "mnft collection tier count overflow: collection_id=0x{}, token_id=0x{}, tier={}, current={}, delta={}",
                hex::encode(collection_id),
                hex::encode(token_id),
                tier.as_str(),
                *slot,
                delta
            )
        })?;
        if next < 0 {
            bail!(
                "mnft collection tier count underflow: collection_id=0x{}, token_id=0x{}, tier={}, current={}, delta={}",
                hex::encode(collection_id),
                hex::encode(token_id),
                tier.as_str(),
                *slot,
                delta
            );
        }
        *slot = next;
        Ok(())
    }
}

/// The consuming transaction a bulk consume error names as context, beside
/// the consumed cell (re-sync round E, round 2, F5: the bulk words named the
/// block and the transaction before round D's R1 made them the live path's).
fn consuming_tx(tx: &ResolvedTxFacts<'_>) -> String {
    format!("block={} tx=0x{}", tx.block_number, hex::encode(tx.tx_hash))
}

/// Classify a cell's protocol facts into an object collection ID for daily delta tracking
/// ([`nft_collection_of_item`]).
fn classify_nft_collection_from_protocol(
    protocol_facts: &Option<CellProtocolFacts>,
) -> Option<Vec<u8>> {
    nft_collection_of_item(protocol_facts.as_ref()?)
}

/// The collection whose object type index and daily rows an item's cell
/// counts in, from the one read's facts: the bulk sync's rule, which the live
/// precompute takes too (re-sync round C, rule 3).
pub(crate) fn nft_collection_of_item(item: &CellProtocolFacts) -> Option<Vec<u8>> {
    // Exhaustive on purpose: a protocol classified on one side but not the
    // other leaves its collection's daily row permanently wrong, and a
    // wildcard here would hide that at compile time.
    match item {
        CellProtocolFacts::MnftToken(token) => Some(token.class_id.clone()),
        CellProtocolFacts::Dotbit(_) => Some(DOTBIT_SENTINEL_COLLECTION.to_vec()),
        CellProtocolFacts::BitCell(_) => Some(BIT_CELL_SENTINEL_COLLECTION.to_vec()),
        CellProtocolFacts::DidCkb(_) => Some(DID_CKB_SENTINEL_COLLECTION.to_vec()),
        CellProtocolFacts::DotCell(_) => Some(DOTCELL_SENTINEL_COLLECTION.to_vec()),
        CellProtocolFacts::Spore(_)
        | CellProtocolFacts::Cluster(_)
        | CellProtocolFacts::MnftIssuer(_)
        | CellProtocolFacts::MnftClass(_)
        | CellProtocolFacts::XudtExtensions(_) => None,
    }
}

/// `label` is formatted only when the arithmetic fails, so callers pass a
/// `&'static str` or `format_args!` (never a `format!` built per call).
fn checked_next_i64(
    current: i64,
    delta: i64,
    label: impl std::fmt::Display,
    key: &[u8],
    block_number: i64,
) -> Result<i64> {
    let next = current.checked_add(delta).ok_or_else(|| {
        anyhow!(
            "{} overflow: key=0x{}, current={}, delta={}, block={}",
            label,
            hex::encode(key),
            current,
            delta,
            block_number
        )
    })?;
    if next < 0 {
        bail!(
            "{} underflow: key=0x{}, current={}, delta={}, block={}",
            label,
            hex::encode(key),
            current,
            delta,
            block_number
        );
    }
    Ok(next)
}

#[doc(hidden)]
#[derive(Debug, Default, Clone)]
pub struct ObjectStateSnapshot {
    pub spores: HashMap<Vec<u8>, ObjectEntry>,
    pub objects: HashMap<Vec<u8>, ObjectEntry>,
    /// By (standard, id): `identity_data`'s key.
    pub identities: HashMap<(IdentityStandard, Vec<u8>), IdentityEntry>,
    pub cluster_aggs: HashMap<Vec<u8>, ClusterAggregate>,
    pub object_collection_aggs: HashMap<Vec<u8>, MnftCollectionAggregate>,
    pub did_agg: Option<IdentityCollectionAggregate>,
    pub dotbit_agg: Option<IdentityCollectionAggregate>,
    pub bit_cell_agg: Option<IdentityCollectionAggregate>,
    pub identities_by_collection: HashMap<Vec<u8>, Vec<Vec<u8>>>,
    pub spores_by_cluster: HashMap<Vec<u8>, Vec<Vec<u8>>>,
    pub objects_by_collection: HashMap<Vec<u8>, Vec<Vec<u8>>>,
    pub did_owner_counts: HashMap<Vec<u8>, i64>,
    pub dotbit_owner_counts: HashMap<Vec<u8>, i64>,
    pub bit_cell_owner_counts: HashMap<Vec<u8>, i64>,
    pub cluster_owner_counts: HashMap<Vec<u8>, HashMap<Vec<u8>, i64>>,
    pub object_owner_counts: HashMap<Vec<u8>, HashMap<Vec<u8>, i64>>,
    pub spore_outpoints: HashMap<Vec<u8>, Vec<(Vec<u8>, i16)>>,
    pub spore_type_indexes: HashMap<Vec<u8>, SporeTypeIndex>,
    pub object_type_indexes: HashMap<Vec<u8>, MnftTypeIndex>,
    pub mnft_class_outpoints: HashMap<Vec<u8>, Vec<(Vec<u8>, i16)>>,
    pub mnft_token_outpoints: HashMap<Vec<u8>, Vec<(Vec<u8>, i16)>>,
    pub object_hourly_transfers: HashMap<Vec<u8>, HashMap<i64, i64>>,
    pub spore_daily_deltas: HashMap<Vec<u8>, HashMap<u32, SporeDailyDelta>>,
    pub cluster_daily_deltas: HashMap<Vec<u8>, HashMap<u32, ClusterDailyDelta>>,
}

#[doc(hidden)]
pub(crate) fn materialize_object_state_for_test(
    blocks: &[BlockResponseWithCycles],
) -> Result<ObjectStateSnapshot> {
    let interner = IdentityInterner::default();
    let (mut arena, _) =
        build_bulk_facts_arena_from_rpc_blocks(blocks, &interner, Network::Mainnet)?;
    let mut previous_chain_time_ms = None;
    super::super::assign_chain_times_to_facts(&mut arena, &mut previous_chain_time_ms)?;
    let frozen = interner.snapshot_for_reads();
    let resolved = BulkSequencer::default().resolve_with_view(&arena, &frozen)?;
    let ctx = ReducerContext::new(&frozen);
    let mut owner = ObjectOwner::default();

    for tx in &resolved {
        owner.apply_tx(tx, &ctx)?;
    }

    let root = super::super::unique_temp_test_dir("bulk-build-object-owner");
    std::fs::create_dir_all(&root)?;
    let domain_path = root.join("domain");
    let append_path = root.join("append-only");
    std::fs::create_dir_all(&domain_path)?;
    std::fs::create_dir_all(&append_path)?;

    let snapshot = {
        let domain_store = CkbadgerStore::open_domain(&domain_path)?;
        let append_store = CkbadgerStore::open_append_only(&append_path)?;
        let mut materializer = Materializer::new(&domain_store, &append_store);
        owner.flush_sealed(&mut materializer)?;
        owner.materialize_final(&mut materializer)?;
        let _ = materializer.finish();

        let spores = domain_store
            .list_spores(usize::MAX)?
            .into_iter()
            .collect::<HashMap<_, _>>();
        let objects = domain_store
            .list_mnfts(usize::MAX)?
            .into_iter()
            .collect::<HashMap<_, _>>();
        let identities = domain_store
            .list_identities(usize::MAX)?
            .into_iter()
            .collect::<HashMap<_, _>>();
        let cluster_aggs = domain_store
            .list_cluster_aggregates()?
            .into_iter()
            .collect::<HashMap<_, _>>();
        let object_collection_aggs = domain_store
            .list_mnft_collection_aggregates()?
            .into_iter()
            .collect::<HashMap<_, _>>();
        let did_agg =
            domain_store.get_identity_collection_aggregate(&DID_CKB_SENTINEL_COLLECTION)?;
        let dotbit_agg =
            domain_store.get_identity_collection_aggregate(&DOTBIT_SENTINEL_COLLECTION)?;
        let bit_cell_agg =
            domain_store.get_identity_collection_aggregate(&BIT_CELL_SENTINEL_COLLECTION)?;

        let mut identities_by_collection = HashMap::new();
        for collection_id in [
            &DID_CKB_SENTINEL_COLLECTION,
            &DOTBIT_SENTINEL_COLLECTION,
            &BIT_CELL_SENTINEL_COLLECTION,
        ] {
            let mut identity_ids =
                domain_store.list_identity_ids_by_collection(collection_id, None, usize::MAX)?;
            identity_ids.sort();
            if !identity_ids.is_empty() {
                identities_by_collection.insert(collection_id.to_vec(), identity_ids);
            }
        }

        let mut spores_by_cluster = HashMap::new();
        let mut cluster_owner_counts = HashMap::new();
        for cluster_id in cluster_aggs.keys() {
            let mut members = domain_store
                .list_spores_by_cluster(cluster_id, usize::MAX)?
                .into_iter()
                .map(|(spore_id, _entry)| spore_id)
                .collect::<Vec<_>>();
            members.sort();
            spores_by_cluster.insert(cluster_id.clone(), members);

            let owners = domain_store
                .list_cluster_owner_counts(cluster_id)?
                .into_iter()
                .collect::<HashMap<_, _>>();
            cluster_owner_counts.insert(cluster_id.clone(), owners);
        }

        let mut objects_by_collection = HashMap::new();
        let mut object_owner_counts = HashMap::new();
        let mut object_hourly_transfers = HashMap::new();
        for collection_id in object_collection_aggs.keys() {
            let mut members =
                domain_store.list_mnft_ids_by_collection(collection_id, None, usize::MAX)?;
            members.sort();
            if !members.is_empty() {
                objects_by_collection.insert(collection_id.clone(), members);
            }

            let owners = domain_store
                .list_mnft_collection_owner_counts(collection_id)?
                .into_iter()
                .collect::<HashMap<_, _>>();
            if !owners.is_empty() {
                object_owner_counts.insert(collection_id.clone(), owners);
            }

            let prefix = keys::encode_object_hourly_prefix(collection_id);
            let iter = domain_store.prefix_iterator_cf(domain_store.cf_stats_mnft(), &prefix);
            let mut hourly = HashMap::new();
            for item in iter {
                let (key, value) = item.map_err(|e| {
                    anyhow!(
                        "failed to iterate stats_mnft hourly rows in object snapshot helper: collection_id=0x{}, error={}",
                        hex::encode(collection_id),
                        e
                    )
                })?;
                if !key.starts_with(prefix.as_slice()) {
                    break;
                }
                if key.len() != 41 {
                    bail!(
                        "invalid mNFT hourly transfer key length in object snapshot helper: collection_id=0x{}, len={}",
                        hex::encode(collection_id),
                        key.len()
                    );
                }
                if value.len() != 8 {
                    bail!(
                        "invalid mNFT hourly transfer value length in object snapshot helper: collection_id=0x{}, len={}",
                        hex::encode(collection_id),
                        value.len()
                    );
                }
                let hour_bucket = i64::from_be_bytes(
                    key[33..41]
                        .try_into()
                        .expect("hour bucket slice length must be 8"),
                );
                let count = i64::from_le_bytes(
                    value[..8]
                        .try_into()
                        .expect("hourly transfer value length must be 8"),
                );
                hourly.insert(hour_bucket, count);
            }
            if !hourly.is_empty() {
                object_hourly_transfers.insert(collection_id.clone(), hourly);
            }
        }

        let did_owner_counts = domain_store
            .list_identity_owner_counts(&DID_CKB_SENTINEL_COLLECTION)?
            .into_iter()
            .collect::<HashMap<_, _>>();
        let dotbit_owner_counts = domain_store
            .list_identity_owner_counts(&DOTBIT_SENTINEL_COLLECTION)?
            .into_iter()
            .collect::<HashMap<_, _>>();
        let bit_cell_owner_counts = domain_store
            .list_identity_owner_counts(&BIT_CELL_SENTINEL_COLLECTION)?
            .into_iter()
            .collect::<HashMap<_, _>>();

        let mut spore_outpoints = HashMap::new();
        for (spore_id, entry) in &spores {
            if entry.standard != ObjectStandard::Spore {
                continue;
            }
            let mut outpoints =
                domain_store.list_item_outpoints_by_id(keys::ItemById::Spore, spore_id)?;
            outpoints.sort();
            spore_outpoints.insert(spore_id.clone(), outpoints);
        }

        let mut spore_daily_deltas = HashMap::new();
        for (spore_id, entry) in &spores {
            if entry.standard != ObjectStandard::Spore {
                continue;
            }
            let rows = domain_store
                .list_spore_daily_deltas(spore_id)?
                .into_iter()
                .collect::<HashMap<_, _>>();
            if !rows.is_empty() {
                spore_daily_deltas.insert(spore_id.clone(), rows);
            }
        }

        let mut cluster_daily_deltas = HashMap::new();
        let mut cluster_daily_ids = cluster_aggs.keys().cloned().collect::<Vec<_>>();
        if spores
            .values()
            .any(|entry| entry.standard == ObjectStandard::Spore && entry.collection_id.is_none())
        {
            cluster_daily_ids.push(SOLE_SPORES_SENTINEL_COLLECTION.to_vec());
        }
        for cluster_id in cluster_daily_ids {
            let rows = domain_store
                .list_cluster_daily_deltas(&cluster_id)?
                .into_iter()
                .collect::<HashMap<_, _>>();
            if !rows.is_empty() {
                cluster_daily_deltas.insert(cluster_id, rows);
            }
        }

        let mut spore_type_indexes = HashMap::new();
        let mut object_type_indexes = HashMap::new();
        let mut mnft_class_outpoints: HashMap<Vec<u8>, Vec<(Vec<u8>, i16)>> = HashMap::new();
        let mut mnft_token_outpoints: HashMap<Vec<u8>, Vec<(Vec<u8>, i16)>> = HashMap::new();
        let iter = domain_store.iterator_cf(domain_store.cf_stats_spore(), IteratorMode::Start);
        for item in iter {
            let (key, value) = item?;
            if key.len() != keys::SPORE_TYPE_INDEX_KEY_SIZE
                || key[0] != keys::STATS_PREFIX_SPORE_TYPE_INDEX
            {
                continue;
            }
            let type_hash = key[1..33].to_vec();
            let index: SporeTypeIndex = bincode::deserialize(&value).map_err(|e| {
                anyhow!(
                    "failed to deserialize SporeTypeIndex in object snapshot helper: type_hash=0x{}, error={}",
                    hex::encode(&type_hash),
                    e
                )
            })?;
            spore_type_indexes.insert(type_hash, index);
        }

        for (object_id, entry) in &objects {
            if entry.standard != ObjectStandard::MnftToken {
                continue;
            }
            let mut outpoints = domain_store.list_mnft_token_outpoints_by_token_id(object_id)?;
            outpoints.sort();
            if !outpoints.is_empty() {
                mnft_token_outpoints.insert(object_id.clone(), outpoints);
            }
        }

        let mut stats_object_iter =
            domain_store.iterator_cf(domain_store.cf_stats_mnft(), IteratorMode::Start);
        for item in &mut stats_object_iter {
            let (key, value) = item?;
            if key.first().copied() != Some(keys::STATS_PREFIX_OBJECT_TYPE_INDEX) {
                continue;
            }
            if key.len() != keys::OBJECT_TYPE_INDEX_KEY_SIZE {
                bail!(
                    "invalid object type index key length in object snapshot helper: len={}",
                    key.len()
                );
            }
            let type_hash = key[1..33].to_vec();
            let index: MnftTypeIndex = bincode::deserialize(&value).map_err(|e| {
                anyhow!(
                    "failed to deserialize MnftTypeIndex in object snapshot helper: type_hash=0x{}, error={}",
                    hex::encode(&type_hash),
                    e
                )
            })?;
            object_type_indexes.insert(type_hash, index);
        }
        let class_kind = [keys::object_outpoint_kind::MNFT_CLASS];
        for item in domain_store.prefix_iterator_cf(domain_store.cf_object_outpoints(), &class_kind)
        {
            let (key, value) = item?;
            if !key.starts_with(&class_kind) {
                break;
            }
            if key.len() != keys::MNFT_CLASS_OUTPOINT_KEY_SIZE {
                bail!(
                    "invalid mNFT class outpoint key length in object snapshot helper: len={}",
                    key.len()
                );
            }
            if value.is_empty() {
                bail!("empty mNFT class outpoint value in object snapshot helper");
            }
            let outpoint = keys::decode_outpoint(&key[1..35]);
            mnft_class_outpoints
                .entry(value.to_vec())
                .or_default()
                .push(outpoint);
        }
        for outpoints in mnft_class_outpoints.values_mut() {
            outpoints.sort();
        }

        ObjectStateSnapshot {
            spores,
            objects,
            identities,
            cluster_aggs,
            object_collection_aggs,
            did_agg,
            dotbit_agg,
            bit_cell_agg,
            identities_by_collection,
            spores_by_cluster,
            objects_by_collection,
            did_owner_counts,
            dotbit_owner_counts,
            bit_cell_owner_counts,
            cluster_owner_counts,
            object_owner_counts,
            spore_outpoints,
            spore_type_indexes,
            object_type_indexes,
            mnft_class_outpoints,
            mnft_token_outpoints,
            object_hourly_transfers,
            spore_daily_deltas,
            cluster_daily_deltas,
        }
    };

    let _ = std::fs::remove_dir_all(&root);
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::mnft::{MNFT_CLASS_CODE_HASH, MNFT_ISSUER_CODE_HASH, MNFT_TOKEN_CODE_HASH};
    use crate::rpc::{
        BlockResponseWithCycles, BlockView, CellInput, CellOutput, HeaderView, OutPoint, Script,
        TransactionView,
    };
    use crate::sync::bulk_build::build_object_collection_activity_rows;
    use crate::sync::bulk_build::facts::{
        CellFacts, CellProtocolFacts, CellSemanticTag, ClusterProtocolFacts, DidCkbProtocolFacts,
        DotbitProtocolFacts, MnftClassProtocolFacts, MnftIssuerProtocolFacts,
        MnftTokenProtocolFacts, OutPointKey, ResolvedInputFacts, ResolvedTxFacts,
        SporeProtocolFacts,
    };
    use crate::sync::bulk_build::unique_temp_test_dir;
    use crate::sync::types::InternId;
    use crate::sync::TEST_CELLBASE_WITNESS;

    /// Re-sync round D, round 2, R1: the bulk sync's consume of an identity
    /// item its map holds no row of is the live path's error, word for word
    /// (`missing_identity_at_consume`; `apply_input` names the consumed cell
    /// as the live path's caller does). RED at bb079dc5: the four messages
    /// were the bulk sync's own ("missing .bit account during consume:
    /// account_id=0x…", …).
    #[test]
    fn a_consume_of_an_identity_with_no_row_is_the_live_paths_error() {
        let mut owner = ObjectOwner::default();
        for (standard, error) in [
            (
                IdentityStandard::DidCkb,
                owner.consume_did(&[0x61; 32]).unwrap_err(),
            ),
            (
                IdentityStandard::DotBit,
                owner.consume_dotbit(&[0x61; 20]).unwrap_err(),
            ),
            (
                IdentityStandard::BitCell,
                owner.consume_bit_cell(&[0x61; 32]).unwrap_err(),
            ),
            (
                IdentityStandard::DotCell,
                owner.consume_dotcell(&[0x61; 20]).unwrap_err(),
            ),
        ] {
            let error = error.to_string();
            assert!(
                error.starts_with(&format!(
                    "missing {} identity during consume: id=0x6161",
                    standard.as_str()
                )),
                "{error}"
            );
        }
    }

    /// Re-sync round E, round 2, F3: the bulk sync's consume of a Spore its
    /// map holds no entry of is the live path's error, word for word
    /// (`missing_spore_at_consume`; `apply_input` names the consumed cell as
    /// the live path's caller does).
    #[test]
    fn a_consume_of_a_spore_with_no_row_is_the_live_paths_error() {
        let mut owner = ObjectOwner::default();
        let error = owner.consume_spore(&[0x61; 32]).unwrap_err().to_string();
        assert!(
            error.starts_with(&format!(
                "missing spore during consume: spore_id=0x{}: the consumed cell names it",
                hex::encode([0x61; 32])
            )),
            "{error}"
        );
    }

    /// Identity holder / activity counters that leave their range name the
    /// standard and counter, key, operands and block exactly as below. The
    /// label is formatted only when the arithmetic fails.
    #[test]
    fn identity_counter_errors_name_standard_and_counter() {
        let old_owner = [0x0a; 32];
        let new_owner = [0x0b; 20];

        // apply_identity_owner_transition (`.bit Cell`): the last holder leaves
        // a collection whose holder count is already zero.
        let mut owner_counts = BTreeMap::from([(old_owner.to_vec(), 1)]);
        let mut agg = IdentityCollectionAggregate::default();
        let remove_error = ObjectOwner::apply_identity_owner_transition(
            &mut owner_counts,
            Some(&old_owner),
            None,
            &mut agg,
            ".bit Cell",
        )
        .expect_err("holder count must underflow");
        assert_eq!(
            remove_error.to_string(),
            format!(
                ".bit Cell holders_count remove underflow: key=0x{}, current=0, delta=-1, block=0",
                "0a".repeat(32)
            )
        );
        let mut owner_counts = BTreeMap::new();
        let mut agg = IdentityCollectionAggregate {
            holders_count: i64::MAX,
            ..IdentityCollectionAggregate::default()
        };
        let add_error = ObjectOwner::apply_identity_owner_transition(
            &mut owner_counts,
            None,
            Some(&new_owner),
            &mut agg,
            ".bit Cell",
        )
        .expect_err("holder count must overflow");
        assert_eq!(
            add_error.to_string(),
            format!(
                ".bit Cell holders_count add overflow: key=0x{}, current={}, delta=1, block=0",
                "0b".repeat(20),
                i64::MAX
            )
        );

        // apply_identity_owner_count_transition (did:ckb, dotcell).
        for standard in ["did:ckb", "dotcell"] {
            let mut owner_counts = BTreeMap::from([(old_owner.to_vec(), 1)]);
            let mut agg = IdentityCollectionAggregate::default();
            let remove_error = ObjectOwner::apply_identity_owner_count_transition(
                &mut owner_counts,
                standard,
                Some(&old_owner),
                None,
                &mut agg,
            )
            .expect_err("holder count must underflow");
            assert_eq!(
                remove_error.to_string(),
                format!(
                    "{standard} holders_count remove underflow: key=0x{}, current=0, delta=-1, block=0",
                    "0a".repeat(32)
                )
            );
            let mut owner_counts = BTreeMap::new();
            let mut agg = IdentityCollectionAggregate {
                holders_count: i64::MAX,
                ..IdentityCollectionAggregate::default()
            };
            let add_error = ObjectOwner::apply_identity_owner_count_transition(
                &mut owner_counts,
                standard,
                None,
                Some(&new_owner),
                &mut agg,
            )
            .expect_err("holder count must overflow");
            assert_eq!(
                add_error.to_string(),
                format!(
                    "{standard} holders_count add overflow: key=0x{}, current={}, delta=1, block=0",
                    "0b".repeat(20),
                    i64::MAX
                )
            );
        }

        // apply_identity_activity_count_deltas: one batch's did:ckb delta
        // overflows the collection's activity count.
        let mut owner = ObjectOwner {
            did_agg: Some(IdentityCollectionAggregate {
                activities_count: i64::MAX,
                ..IdentityCollectionAggregate::default()
            }),
            ..ObjectOwner::default()
        };
        let activity_error = owner
            .apply_identity_activity_count_deltas(&FxHashMap::from_iter([(
                DID_CKB_SENTINEL_COLLECTION.to_vec(),
                1,
            )]))
            .expect_err("activity count must overflow");
        assert_eq!(
            activity_error.to_string(),
            format!(
                "did:ckb activities_count overflow: key=0x{}, current={}, delta=1, block=0",
                hex::encode(DID_CKB_SENTINEL_COLLECTION),
                i64::MAX
            )
        );
    }

    macro_rules! cell_facts {
        ($($body:tt)*) => {
            CellFacts {
                created_by_block_dao_ar: 0,
                $($body)*
            }
        };
    }

    macro_rules! resolved_input_facts {
        ($($body:tt)*) => {
            ResolvedInputFacts {
                created_by_block_dao_ar: 0,
                data_size: 0,
                data_hash: None,
                dao_compensation_ars: None,
                $($body)*
            }
        };
    }

    fn fixture_lock_script(args_hex: &str) -> Script {
        Script {
            code_hash: "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8"
                .to_string(),
            hash_type: "type".to_string(),
            args: args_hex.to_string(),
        }
    }

    fn fixture_header(number: u64, hash_byte: u8, timestamp_ms: u64) -> HeaderView {
        HeaderView {
            version: "0x0".to_string(),
            compact_target: "0x1a08a97e".to_string(),
            timestamp: format!("0x{timestamp_ms:x}"),
            number: format!("0x{number:x}"),
            epoch: "0x7080006000028".to_string(),
            parent_hash: format!("0x{}", "11".repeat(32)),
            transactions_root: format!("0x{}", "22".repeat(32)),
            proposals_hash: format!("0x{}", "33".repeat(32)),
            extra_hash: format!("0x{}", "44".repeat(32)),
            dao: format!("0x{}", "00".repeat(32)),
            nonce: "0x1".to_string(),
            hash: format!("0x{}", format!("{hash_byte:02x}").repeat(32)),
        }
    }

    fn create_mnft_issuer_type_script(type_id_hex: &str) -> Script {
        Script {
            code_hash: MNFT_ISSUER_CODE_HASH.to_string(),
            hash_type: "type".to_string(),
            args: type_id_hex.to_string(),
        }
    }

    fn create_mnft_class_type_script(issuer_id: &[u8; 20], class_index: u32) -> Script {
        let mut args = issuer_id.to_vec();
        args.extend_from_slice(&class_index.to_be_bytes());
        Script {
            code_hash: MNFT_CLASS_CODE_HASH.to_string(),
            hash_type: "type".to_string(),
            args: format!("0x{}", hex::encode(args)),
        }
    }

    fn create_mnft_token_type_script(class_id: &[u8], token_index: u32) -> Script {
        let mut args = class_id.to_vec();
        // Big-endian, matching the official contract's parse_type_args_id.
        args.extend_from_slice(&token_index.to_be_bytes());
        Script {
            code_hash: MNFT_TOKEN_CODE_HASH.to_string(),
            hash_type: "type".to_string(),
            args: format!("0x{}", hex::encode(args)),
        }
    }

    fn create_mnft_issuer_data(class_count: u32, set_count: u32, info: Option<&str>) -> Vec<u8> {
        let mut data = vec![0u8];
        data.extend_from_slice(&class_count.to_be_bytes());
        data.extend_from_slice(&set_count.to_be_bytes());
        if let Some(info) = info {
            data.extend_from_slice(&(info.len() as u16).to_be_bytes());
            data.extend_from_slice(info.as_bytes());
        }
        data
    }

    fn create_mnft_class_data(
        total: u32,
        issued: u32,
        configure: u8,
        name: &str,
        description: &str,
    ) -> Vec<u8> {
        let mut data = vec![0u8];
        data.extend_from_slice(&total.to_be_bytes());
        data.extend_from_slice(&issued.to_be_bytes());
        data.push(configure);
        data.extend_from_slice(&(name.len() as u16).to_be_bytes());
        data.extend_from_slice(name.as_bytes());
        data.extend_from_slice(&(description.len() as u16).to_be_bytes());
        data.extend_from_slice(description.as_bytes());
        data.extend_from_slice(&0u16.to_be_bytes());
        data
    }

    fn create_mnft_token_data(characteristic: &[u8; 8], configure: u8, state: u8) -> Vec<u8> {
        let mut data = vec![0u8];
        data.extend_from_slice(characteristic);
        data.push(configure);
        data.push(state);
        data
    }

    /// A cellbase with no output, as mainnet blocks 1 to 11 carry: every block a
    /// node serves has its cellbase first, and the bulk sync reads the first
    /// transaction as the cellbase by its position. It creates no cell and
    /// touches no balance.
    fn outputless_cellbase(hash_byte: u8) -> TransactionView {
        TransactionView {
            hash: format!("0x{}", format!("{hash_byte:02x}").repeat(32)),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![CellInput {
                since: "0x0".to_string(),
                previous_output: OutPoint {
                    tx_hash: format!("0x{}", "00".repeat(32)),
                    index: "0xffffffff".to_string(),
                },
            }],
            outputs: vec![],
            outputs_data: vec![],
            witnesses: vec![TEST_CELLBASE_WITNESS.to_string()],
        }
    }

    fn bulk_build_mnft_object_fixture() -> Vec<BlockResponseWithCycles> {
        let issuer_id = [0x44; 20];
        let mut class_id = issuer_id.to_vec();
        class_id.extend_from_slice(&7u32.to_be_bytes());
        let issuer_type_id = format!("0x{}", "ab".repeat(32));

        let create_tx = TransactionView {
            hash: format!("0x{}", "c1".repeat(32)),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![CellInput {
                since: "0x0".to_string(),
                previous_output: OutPoint {
                    tx_hash: format!("0x{}", "00".repeat(32)),
                    index: "0xffffffff".to_string(),
                },
            }],
            outputs: vec![
                CellOutput {
                    capacity: format!("0x{:x}", 250_00000000u64),
                    lock: fixture_lock_script(&format!("0x{}", "0a".repeat(20))),
                    type_: Some(create_mnft_issuer_type_script(&issuer_type_id)),
                },
                CellOutput {
                    capacity: format!("0x{:x}", 260_00000000u64),
                    lock: fixture_lock_script(&format!("0x{}", "0a".repeat(20))),
                    type_: Some(create_mnft_class_type_script(&issuer_id, 7)),
                },
                CellOutput {
                    capacity: format!("0x{:x}", 270_00000000u64),
                    lock: fixture_lock_script(&format!("0x{}", "0a".repeat(20))),
                    type_: Some(create_mnft_token_type_script(&class_id, 9)),
                },
            ],
            outputs_data: vec![
                format!(
                    "0x{}",
                    hex::encode(create_mnft_issuer_data(
                        1,
                        0,
                        Some(r#"{"name":"Test Issuer"}"#)
                    ))
                ),
                format!(
                    "0x{}",
                    hex::encode(create_mnft_class_data(
                        100,
                        1,
                        3,
                        "Genesis Class",
                        "class description"
                    ))
                ),
                format!(
                    "0x{}",
                    hex::encode(create_mnft_token_data(&[1, 2, 3, 4, 5, 6, 7, 8], 1, 0))
                ),
            ],
            witnesses: vec![TEST_CELLBASE_WITNESS.to_string()],
        };

        let transfer_tx = TransactionView {
            hash: format!("0x{}", "d1".repeat(32)),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![CellInput {
                since: "0x0".to_string(),
                previous_output: OutPoint {
                    tx_hash: create_tx.hash.clone(),
                    index: "0x2".to_string(),
                },
            }],
            outputs: vec![CellOutput {
                capacity: format!("0x{:x}", 270_00000000u64),
                lock: fixture_lock_script(&format!("0x{}", "0b".repeat(20))),
                type_: Some(create_mnft_token_type_script(&class_id, 9)),
            }],
            outputs_data: vec![format!(
                "0x{}",
                hex::encode(create_mnft_token_data(&[1, 2, 3, 4, 5, 6, 7, 8], 1, 0))
            )],
            witnesses: vec![TEST_CELLBASE_WITNESS.to_string()],
        };

        let consume_tx = TransactionView {
            hash: format!("0x{}", "e1".repeat(32)),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![CellInput {
                since: "0x0".to_string(),
                previous_output: OutPoint {
                    tx_hash: transfer_tx.hash.clone(),
                    index: "0x0".to_string(),
                },
            }],
            outputs: vec![],
            outputs_data: vec![],
            witnesses: vec![TEST_CELLBASE_WITNESS.to_string()],
        };

        vec![
            BlockResponseWithCycles {
                block: BlockView {
                    header: fixture_header(14_002_000, 0x91, 1_700_100_000_000),
                    uncles: vec![],
                    transactions: vec![create_tx],
                    proposals: vec![],
                },
                cycles: None,
            },
            BlockResponseWithCycles {
                block: BlockView {
                    header: fixture_header(14_002_001, 0x92, 1_700_100_010_000),
                    uncles: vec![],
                    transactions: vec![outputless_cellbase(0xc2), transfer_tx],
                    proposals: vec![],
                },
                cycles: None,
            },
            BlockResponseWithCycles {
                block: BlockView {
                    header: fixture_header(14_002_002, 0x93, 1_700_100_020_000),
                    uncles: vec![],
                    transactions: vec![outputless_cellbase(0xc3), consume_tx],
                    proposals: vec![],
                },
                cycles: None,
            },
        ]
    }

    /// Build a one-output did:ckb transaction carrying `did_id` as its item id.
    fn did_ckb_tx_facts(
        did_id: Vec<u8>,
        tx_hash: [u8; 32],
        lock: InternId,
        type_hash: InternId,
    ) -> ResolvedTxFacts<'static> {
        ResolvedTxFacts {
            unread: None,
            tx_hash,
            block_number: 21_080_336,
            block_hash: [0x80; 32],
            timestamp_ms: 1_753_100_000_000,
            chain_time_ms: 1_753_100_000_000,
            block_dao_ar: 0,
            tx_index: 0,
            dotbit_action: None,
            resolved_inputs: Vec::new(),
            cells: vec![cell_facts! {
                outpoint: OutPointKey::new(tx_hash, 0),
                created_at_block: 21_080_336,
                capacity: 521_00000000,
                lock_script_hash_id: lock,
                lock_code_hash_id: InternId::new(16),
                lock_hash_type: 1,
                lock_args_id: InternId::new(17),
                type_script_hash_id: Some(type_hash),
                type_code_hash_id: Some(InternId::new(19)),
                type_hash_type: Some(1),
                type_args_id: Some(InternId::new(20)),
                occupied_capacity: 61_00000000,
                data_size: 205,
                data: Vec::new(),
                data_hash: None,
                udt_amount: None,
                semantic_tag: CellSemanticTag::DidCkb,
                dao_state: None,
                protocol_facts: Some(CellProtocolFacts::DidCkb(DidCkbProtocolFacts { did_id })),
            }]
            .into(),
        }
    }

    /// Re-sync round E, round 2, F5: the bulk sync's consume error names the
    /// block and the consuming transaction as context, beside the consumed
    /// cell, as its words did before round D's R1 made them the live path's.
    #[test]
    fn a_consume_error_names_the_block_and_the_consuming_transaction() {
        let interner = IdentityInterner::default();
        let lock = interner.intern_bytes(vec![0xcc; 32]);
        let type_hash = interner.intern_bytes(vec![0x18; 32]);
        let frozen = interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);
        let mut tx = did_ckb_tx_facts(vec![0x62; 32], [0x63; 32], lock, type_hash);
        tx.cells = Vec::new().into();
        for (semantic_tag, protocol_facts) in [
            (
                CellSemanticTag::DidCkb,
                CellProtocolFacts::DidCkb(DidCkbProtocolFacts {
                    did_id: vec![0x61; 32],
                }),
            ),
            (
                CellSemanticTag::Spore,
                CellProtocolFacts::Spore(crate::parser::protocol_cell::SporeProtocolFacts {
                    spore_id: [0x64; 32],
                    content_type: String::new(),
                    content: Vec::new(),
                    cluster_id: None,
                }),
            ),
        ] {
            tx.resolved_inputs = vec![resolved_input_facts! {
                outpoint: OutPointKey::new([0x02; 32], 1),
                created_at_block: 100,
                capacity: 150_00000000,
                occupied_capacity: 61_00000000,
                udt_amount: None,
                lock_script_hash_id: lock,
                lock_code_hash_id: InternId::new(16),
                lock_hash_type: 1,
                lock_args_id: InternId::new(17),
                type_script_hash_id: Some(type_hash),
                type_code_hash_id: Some(InternId::new(18)),
                type_hash_type: Some(1),
                type_args_id: Some(InternId::new(19)),
                semantic_tag,
                dao_state: None,
                protocol_facts: Some(protocol_facts),
            }];
            let error = format!(
                "{:#}",
                ObjectOwner::default().apply_tx(&tx, &ctx).unwrap_err()
            );
            assert!(
                error.starts_with(&format!(
                    "block=21080336 tx=0x{}: consumed cell 0x{}:1: missing",
                    hex::encode([0x63; 32]),
                    hex::encode([0x02; 32])
                )),
                "{error}"
            );
        }
    }

    /// Live/bulk parity: a real-shaped 20-byte did:ckb item id indexes in the
    /// bulk reducer exactly as it does in the live writer, id kept verbatim.
    #[test]
    fn object_owner_indexes_real_20_byte_did_ckb_item_id() {
        use crate::parser::test_helpers::real_did_ckb;

        let interner = IdentityInterner::default();
        let lock = interner.intern_bytes(vec![0xcc; 32]);
        let type_hash = interner.intern_bytes(vec![0x18; 32]);
        let frozen = interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);

        let did_id = crate::rpc::parse_hex_to_bytes(real_did_ckb::CELL_20_ARGS);
        assert_eq!(did_id.len(), 20);
        let tx_hash: [u8; 32] = crate::rpc::parse_hex_to_bytes(real_did_ckb::CELL_20_TX_HASH)
            .try_into()
            .expect("32-byte tx hash");

        let tx = did_ckb_tx_facts(did_id.clone(), tx_hash, lock, type_hash);
        let mut owner = ObjectOwner::default();
        owner
            .apply_tx(&tx, &ctx)
            .expect("20-byte did:ckb must index");

        let entry = owner
            .identities
            .get(keys::encode_identity_data_key(IdentityStandard::DidCkb, &did_id).as_slice())
            .expect("identity entry keyed by did:ckb and the verbatim 20-byte id");
        assert_eq!(entry.standard, IdentityStandard::DidCkb);
        assert!(entry.is_live);
        assert_eq!(
            owner.did_agg.as_ref().expect("did aggregate").total_count,
            1
        );
        // Outpoint rows are keyed by the same verbatim id, under did:ckb's
        // by-id kind (R5).
        assert!(owner
            .object_outpoint_by_id
            .contains_key(&keys::encode_item_outpoint_by_id_key(
                keys::ItemById::DidCkb,
                &did_id,
                &tx_hash,
                0
            )));
    }

    /// Finding 23: the by-id map keeps the action byte (`Option<u8>`), not a
    /// per-outpoint `Vec`; the emitted rows are the same bytes as before —
    /// empty for a spore item, the action byte for an identity and a `.bit`
    /// account.
    #[test]
    fn object_outpoint_by_id_keeps_the_action_byte_and_emits_the_row_value() {
        let interner = IdentityInterner::default();
        let lock = interner.intern_bytes(vec![0xcc; 32]);
        let type_hash = interner.intern_bytes(vec![0x18; 32]);
        let tx = did_ckb_tx_facts(vec![0x42; 20], [0x7B; 32], lock, type_hash);
        let cell = &tx.cells[0];
        let mut owner = ObjectOwner::default();
        owner
            .insert_spore_outpoint_rows(keys::ItemById::Spore, &[0x01; 32], cell, None)
            .unwrap();
        owner
            .insert_spore_outpoint_rows(
                keys::ItemById::DidCkb,
                &[0x02; 20],
                cell,
                Some(ckbadger_store::AssetAction::Transfer),
            )
            .unwrap();
        owner
            .insert_dotbit_outpoint_rows(&[0x03; 20], cell, ckbadger_store::AssetAction::Renew)
            .unwrap();

        let spore_key = keys::encode_item_outpoint_by_id_key(
            keys::ItemById::Spore,
            &[0x01; 32],
            &[0x7B; 32],
            0,
        );
        let identity_key = keys::encode_item_outpoint_by_id_key(
            keys::ItemById::DidCkb,
            &[0x02; 20],
            &[0x7B; 32],
            0,
        );
        let dotbit_key =
            keys::encode_dotbit_outpoint_by_account_id_key(&[0x03; 20], &[0x7B; 32], 0).to_vec();
        let transfer = ckbadger_store::AssetAction::Transfer.compact();
        let renew = ckbadger_store::AssetAction::Renew.compact();
        assert_eq!(owner.object_outpoint_by_id.get(&spore_key), Some(&None));
        assert_eq!(
            owner.object_outpoint_by_id.get(&identity_key),
            Some(&Some(transfer))
        );
        assert_eq!(
            owner.object_outpoint_by_id.get(&dotbit_key),
            Some(&Some(renew))
        );

        let mut emitted = BTreeMap::new();
        owner
            .emit_snapshot_rows(|row| {
                if row.cf_name == CF_OBJECT_OUTPOINT_BY_ID {
                    emitted.insert(row.key, row.value);
                }
                Ok(())
            })
            .unwrap();
        assert_eq!(
            emitted,
            BTreeMap::from([
                (spore_key, Vec::new()),
                (identity_key, vec![transfer]),
                (dotbit_key, vec![renew]),
            ])
        );
    }

    /// Live/bulk parity for the writers' guard: did:ckb facts handed to the
    /// owner with an id the item rule refuses (`DidCkbParser::is_item_id`:
    /// outside 20..=32 bytes) are rejected, with the same actionable context.
    /// No chain data reaches it since lane "rvom harvest", P2d (a cell with
    /// such type args is tagged `Plain` and carries no facts); this test
    /// builds the facts by hand.
    #[test]
    fn object_owner_rejects_did_ckb_item_id_outside_indexable_width() {
        let interner = IdentityInterner::default();
        let lock = interner.intern_bytes(vec![0xcc; 32]);
        let type_hash = interner.intern_bytes(vec![0x18; 32]);
        let frozen = interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);

        for bad_id in [Vec::new(), vec![0x01u8; 19], vec![0x01u8; 33]] {
            let tx = did_ckb_tx_facts(bad_id.clone(), [0x7A; 32], lock, type_hash);
            let mut owner = ObjectOwner::default();
            let err = owner
                .apply_tx(&tx, &ctx)
                .expect_err("bulk reducer must fail fast on an unindexable item id");
            let message = err.to_string();
            assert!(
                message.contains("item id width is not indexable"),
                "error must name the constraint: {message}"
            );
            assert!(owner.identities.is_empty(), "no partial state on rejection");
        }
    }

    #[test]
    fn object_owner_materializes_spore_transfer_and_did_burn_without_db_reads() {
        let interner = crate::sync::bulk_build::interner::IdentityInterner::default();
        let lock_a = interner.intern_bytes(vec![0xaa; 32]);
        let lock_b = interner.intern_bytes(vec![0xbb; 32]);
        let lock_c = interner.intern_bytes(vec![0xcc; 32]);
        let spore_type_hash = interner.intern_bytes(vec![0x91; 32]);
        let did_type_hash = interner.intern_bytes(vec![0x92; 32]);
        let frozen = interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);

        let cluster_id = [0x11; 32];
        let spore_id = [0x22; 32];
        let did_id = [0x33; 32];

        let tx0 = ResolvedTxFacts {
            unread: None,
            tx_hash: [0x01; 32],
            block_number: 100,
            block_hash: [0x80; 32],
            timestamp_ms: 1_700_000_000_000,
            chain_time_ms: 1_700_000_000_000,
            block_dao_ar: 0,
            tx_index: 0,
            dotbit_action: None,
            resolved_inputs: Vec::new(),
            cells: vec![cell_facts! {
                outpoint: OutPointKey::new([0x01; 32], 0),
                created_at_block: 100,
                capacity: 200_00000000,
                lock_script_hash_id: lock_a,
                lock_code_hash_id: InternId::new(10),
                lock_hash_type: 1,
                lock_args_id: InternId::new(11),
                type_script_hash_id: None,
                type_code_hash_id: None,
                type_hash_type: None,
                type_args_id: None,
                occupied_capacity: 61_00000000,
                data_size: 0,
                data: Vec::new(),
                data_hash: None,
                udt_amount: None,
                semantic_tag: CellSemanticTag::Cluster,
                dao_state: None,
                protocol_facts: Some(CellProtocolFacts::Cluster(ClusterProtocolFacts {
                    cluster_id,
                    name: Some("Genesis Cluster".to_string()),
                    description: Some("{\"dob\":{\"ver\":1}}".to_string()),
                })),
            }]
            .into(),
        };

        let tx1 = ResolvedTxFacts {
            unread: None,
            tx_hash: [0x02; 32],
            block_number: 100,
            block_hash: [0x80; 32],
            timestamp_ms: 1_700_000_000_001,
            chain_time_ms: 1_700_000_000_001,
            block_dao_ar: 0,
            tx_index: 1,
            dotbit_action: None,
            resolved_inputs: Vec::new(),
            cells: vec![
                cell_facts! {
                    outpoint: OutPointKey::new([0x02; 32], 0),
                    created_at_block: 100,
                    capacity: 200_00000000,
                    lock_script_hash_id: lock_a,
                    lock_code_hash_id: InternId::new(12),
                    lock_hash_type: 1,
                    lock_args_id: InternId::new(13),
                    type_script_hash_id: Some(spore_type_hash),
                    type_code_hash_id: Some(InternId::new(14)),
                    type_hash_type: Some(2),
                    type_args_id: Some(InternId::new(15)),
                    occupied_capacity: 142_00000000,
                    data_size: 16,
                    data: b"spore-content".to_vec(),
                    data_hash: None,
                    udt_amount: None,
                    semantic_tag: CellSemanticTag::Spore,
                    dao_state: None,
                    protocol_facts: Some(CellProtocolFacts::Spore(SporeProtocolFacts {
                        spore_id,
                        content_type: "image/png".to_string(),
                        content: b"spore-content".to_vec(),
                        cluster_id: Some(cluster_id),
                    })),
                },
                cell_facts! {
                    outpoint: OutPointKey::new([0x02; 32], 1),
                    created_at_block: 100,
                    capacity: 150_00000000,
                    lock_script_hash_id: lock_c,
                    lock_code_hash_id: InternId::new(16),
                    lock_hash_type: 1,
                    lock_args_id: InternId::new(17),
                    type_script_hash_id: Some(did_type_hash),
                    type_code_hash_id: Some(InternId::new(18)),
                    type_hash_type: Some(1),
                    type_args_id: Some(InternId::new(19)),
                    occupied_capacity: 61_00000000,
                    data_size: 0,
                    data: Vec::new(),
                    data_hash: None,
                    udt_amount: None,
                    semantic_tag: CellSemanticTag::DidCkb,
                    dao_state: None,
                    protocol_facts: Some(CellProtocolFacts::DidCkb(DidCkbProtocolFacts {
                        did_id: did_id.to_vec(),
                    })),
                },
            ]
            .into(),
        };

        let tx2 = ResolvedTxFacts {
            unread: None,
            tx_hash: [0x03; 32],
            block_number: 100,
            block_hash: [0x80; 32],
            timestamp_ms: 1_700_000_000_002,
            chain_time_ms: 1_700_000_000_002,
            block_dao_ar: 0,
            tx_index: 2,
            dotbit_action: None,
            resolved_inputs: vec![resolved_input_facts! {
                outpoint: OutPointKey::new([0x02; 32], 0),
                created_at_block: 100,
                capacity: 200_00000000,
                occupied_capacity: 142_00000000,
                udt_amount: None,
                lock_script_hash_id: lock_a,
                lock_code_hash_id: InternId::new(12),
                lock_hash_type: 1,
                lock_args_id: InternId::new(13),
                type_script_hash_id: Some(spore_type_hash),
                type_code_hash_id: Some(InternId::new(14)),
                type_hash_type: Some(2),
                type_args_id: Some(InternId::new(15)),
                semantic_tag: CellSemanticTag::Spore,
                dao_state: None,
                protocol_facts: Some(CellProtocolFacts::Spore(SporeProtocolFacts {
                    spore_id,
                    content_type: "image/png".to_string(),
                    content: b"spore-content".to_vec(),
                    cluster_id: Some(cluster_id),
                })),
            }],
            cells: vec![cell_facts! {
                outpoint: OutPointKey::new([0x03; 32], 0),
                created_at_block: 100,
                capacity: 200_00000000,
                lock_script_hash_id: lock_b,
                lock_code_hash_id: InternId::new(20),
                lock_hash_type: 1,
                lock_args_id: InternId::new(21),
                type_script_hash_id: Some(spore_type_hash),
                type_code_hash_id: Some(InternId::new(14)),
                type_hash_type: Some(2),
                type_args_id: Some(InternId::new(15)),
                occupied_capacity: 142_00000000,
                data_size: 16,
                data: b"spore-content".to_vec(),
                data_hash: None,
                udt_amount: None,
                semantic_tag: CellSemanticTag::Spore,
                dao_state: None,
                protocol_facts: Some(CellProtocolFacts::Spore(SporeProtocolFacts {
                    spore_id,
                    content_type: "image/png".to_string(),
                    content: b"spore-content".to_vec(),
                    cluster_id: Some(cluster_id),
                })),
            }]
            .into(),
        };

        let tx3 = ResolvedTxFacts {
            unread: None,
            tx_hash: [0x04; 32],
            block_number: 100,
            block_hash: [0x80; 32],
            timestamp_ms: 1_700_000_000_003,
            chain_time_ms: 1_700_000_000_003,
            block_dao_ar: 0,
            tx_index: 3,
            dotbit_action: None,
            resolved_inputs: vec![resolved_input_facts! {
                outpoint: OutPointKey::new([0x02; 32], 1),
                created_at_block: 100,
                capacity: 150_00000000,
                occupied_capacity: 61_00000000,
                udt_amount: None,
                lock_script_hash_id: lock_c,
                lock_code_hash_id: InternId::new(16),
                lock_hash_type: 1,
                lock_args_id: InternId::new(17),
                type_script_hash_id: Some(did_type_hash),
                type_code_hash_id: Some(InternId::new(18)),
                type_hash_type: Some(1),
                type_args_id: Some(InternId::new(19)),
                semantic_tag: CellSemanticTag::DidCkb,
                dao_state: None,
                protocol_facts: Some(CellProtocolFacts::DidCkb(DidCkbProtocolFacts {
                    did_id: did_id.to_vec(),
                })),
            }],
            cells: Vec::new().into(),
        };

        let mut owner = ObjectOwner::default();
        owner.apply_tx(&tx0, &ctx).expect("apply cluster");
        owner.apply_tx(&tx1, &ctx).expect("apply create");
        owner.apply_tx(&tx2, &ctx).expect("apply transfer");
        owner.apply_tx(&tx3, &ctx).expect("apply did consume");

        let root = unique_temp_test_dir("bulk-build-object-owner");
        std::fs::create_dir_all(&root).expect("root");
        let domain_path = root.join("domain");
        let append_path = root.join("append-only");
        std::fs::create_dir_all(&domain_path).expect("domain");
        std::fs::create_dir_all(&append_path).expect("append");

        let domain_store = CkbadgerStore::open_domain(&domain_path).expect("domain store");
        let append_store = CkbadgerStore::open_append_only(&append_path).expect("append store");
        let mut materializer = Materializer::new(&domain_store, &append_store);
        owner
            .flush_sealed(&mut materializer)
            .expect("flush sealed object owner");
        owner
            .materialize_final(&mut materializer)
            .expect("materialize object owner");

        let stored_spore = domain_store
            .get_spore(&spore_id)
            .expect("get spore")
            .expect("stored spore");
        assert!(stored_spore.is_live);
        assert_eq!(stored_spore.owner_lock_hash, Some(vec![0xbb; 32]));
        assert_eq!(stored_spore.collection_id, Some(cluster_id.to_vec()));
        assert_eq!(stored_spore.created_at_block, 100);
        assert_eq!(stored_spore.created_at_tx, vec![0x02; 32]);

        let stored_cluster = domain_store
            .get_spore(&cluster_id)
            .expect("get cluster")
            .expect("stored cluster");
        assert_eq!(stored_cluster.standard, ObjectStandard::SporeCluster);
        assert_eq!(
            stored_cluster.description.as_deref(),
            Some("{\"dob\":{\"ver\":1}}")
        );

        let cluster_agg = domain_store
            .get_cluster_aggregate(&cluster_id)
            .expect("cluster agg")
            .expect("cluster agg exists");
        assert_eq!(cluster_agg.total_count, 1);
        assert_eq!(cluster_agg.live_count, 1);
        assert_eq!(cluster_agg.owner_count, 1);

        let cluster_members = domain_store
            .list_spores_by_cluster(&cluster_id, 10)
            .expect("cluster members");
        assert_eq!(cluster_members.len(), 1);
        assert_eq!(cluster_members[0].0, spore_id.to_vec());

        assert_eq!(
            domain_store
                .get_cluster_owner_count(&cluster_id, &[0xaa; 32])
                .expect("owner count a"),
            0
        );
        assert_eq!(
            domain_store
                .get_cluster_owner_count(&cluster_id, &[0xbb; 32])
                .expect("owner count b"),
            1
        );

        assert_eq!(
            domain_store
                .get_spore_id_by_outpoint(&[0x02; 32], 0)
                .expect("first outpoint")
                .expect("first outpoint value"),
            spore_id.to_vec()
        );
        assert_eq!(
            domain_store
                .get_spore_id_by_outpoint(&[0x03; 32], 0)
                .expect("second outpoint")
                .expect("second outpoint value"),
            spore_id.to_vec()
        );
        let type_index = domain_store
            .get_spore_type_index(&[0x91; 32])
            .expect("spore type index")
            .expect("spore type index exists");
        assert_eq!(type_index.spore_id, spore_id.to_vec());
        assert_eq!(type_index.cluster_id, Some(cluster_id.to_vec()));

        let did_entry = domain_store
            .get_identity(IdentityStandard::DidCkb, &did_id)
            .expect("get did")
            .expect("did entry");
        assert!(!did_entry.is_live);
        assert!(did_entry.owner_lock_hash.is_none());
        let did_agg = domain_store
            .get_identity_collection_aggregate(&DID_CKB_SENTINEL_COLLECTION)
            .expect("did agg")
            .expect("did agg exists");
        assert_eq!(did_agg.total_count, 1);
        assert_eq!(did_agg.live_count, 0);
        assert_eq!(did_agg.holders_count, 0);
        let did_ids = domain_store
            .list_identity_ids_by_collection(&DID_CKB_SENTINEL_COLLECTION, None, 10)
            .expect("did ids");
        assert_eq!(did_ids, vec![did_id.to_vec()]);
        assert_eq!(
            domain_store
                .get_identity_owner_count(&DID_CKB_SENTINEL_COLLECTION, &[0xcc; 32])
                .expect("did owner count"),
            0
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn object_owner_real_mnft_blocks_apply_activity_count_deltas() {
        let issuer_id = [0x44; 20];
        let mut class_id = issuer_id.to_vec();
        class_id.extend_from_slice(&7u32.to_be_bytes());

        let blocks = bulk_build_mnft_object_fixture();
        let interner = IdentityInterner::default();
        let (arena, _) =
            build_bulk_facts_arena_from_rpc_blocks(&blocks, &interner, Network::Mainnet)
                .expect("build facts arena");
        let resolved = BulkSequencer::default()
            .resolve(&arena)
            .expect("resolve facts arena");
        let frozen = interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);

        let mut owner = ObjectOwner::default();
        for tx in &resolved {
            owner.apply_tx(tx, &ctx).expect("apply tx");
        }

        let mut object_activity_count_deltas = FxHashMap::default();
        let rows =
            build_object_collection_activity_rows(&resolved, &mut object_activity_count_deltas)
                .expect("build activity rows");

        assert_eq!(
            rows.iter()
                .filter(|row| row.cf_name == ckbadger_store::CF_OBJECT_COLLECTION_ACTIVITIES)
                .count(),
            3,
            "fixture should materialize mint, transfer, and burn rows"
        );
        assert_eq!(
            object_activity_count_deltas.get(class_id.as_slice()),
            Some(&3),
            "fixture should accumulate three activity deltas for the mNFT class"
        );
        // What the engine reads of the object reducer for the identity
        // collections (`apply_blocks` adds them to the batch's history): an
        // m-NFT transaction makes no identity row. Round 3, U4: this asserted
        // the test helper's rows hold none, which cannot fail since round 2
        // (the helper builds object rows alone); the reducer is where an
        // identity row is built.
        assert!(
            owner.take_identity_collection_rows().is_empty(),
            "an m-NFT transaction makes no identity collection row"
        );

        owner
            .apply_object_activity_count_deltas(&object_activity_count_deltas)
            .expect("apply object activity deltas");

        // Removed when the test ends, after the stores below close.
        let root_dir = tempfile::tempdir().expect("root");
        let root = root_dir.path();
        let domain_path = root.join("domain");
        let append_path = root.join("append-only");
        std::fs::create_dir_all(&domain_path).expect("domain");
        std::fs::create_dir_all(&append_path).expect("append");

        let domain_store = CkbadgerStore::open_domain(&domain_path).expect("domain store");
        let append_store = CkbadgerStore::open_append_only(&append_path).expect("append store");
        let mut materializer = Materializer::new(&domain_store, &append_store);
        owner
            .flush_sealed(&mut materializer)
            .expect("flush sealed object owner");
        owner
            .materialize_final(&mut materializer)
            .expect("materialize object owner");

        let agg = domain_store
            .get_mnft_collection_aggregate(&class_id)
            .expect("class aggregate read")
            .expect("class aggregate exists");
        assert_eq!(agg.activities_count, 3);
    }

    #[test]
    fn object_owner_materializes_mnft_transfer_and_consume_without_db_reads() {
        let interner = crate::sync::bulk_build::interner::IdentityInterner::default();
        let owner_a = interner.intern_bytes(vec![0xaa; 32]);
        let owner_b = interner.intern_bytes(vec![0xbb; 32]);
        let issuer_type_hash = interner.intern_bytes(vec![0x71; 32]);
        let class_type_hash = interner.intern_bytes(vec![0x72; 32]);
        let token_type_hash = interner.intern_bytes(vec![0x73; 32]);
        let frozen = interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);

        let issuer_id = [0x11; 20];
        let mut class_id = issuer_id.to_vec();
        class_id.extend_from_slice(&7u32.to_be_bytes());
        let mut token_id = class_id.clone();
        token_id.extend_from_slice(&9u32.to_be_bytes());

        let tx0 = ResolvedTxFacts {
            unread: None,
            tx_hash: [0x21; 32],
            block_number: 200,
            block_hash: [0x90; 32],
            timestamp_ms: 1_700_000_100_000,
            chain_time_ms: 1_700_000_100_000,
            block_dao_ar: 0,
            tx_index: 0,
            dotbit_action: None,
            resolved_inputs: Vec::new(),
            cells: vec![
                cell_facts! {
                    outpoint: OutPointKey::new([0x21; 32], 0),
                    created_at_block: 200,
                    capacity: 250_00000000,
                    lock_script_hash_id: owner_a,
                    lock_code_hash_id: InternId::new(101),
                    lock_hash_type: 1,
                    lock_args_id: InternId::new(102),
                    type_script_hash_id: Some(issuer_type_hash),
                    type_code_hash_id: Some(InternId::new(103)),
                    type_hash_type: Some(1),
                    type_args_id: Some(InternId::new(104)),
                    occupied_capacity: 61_00000000,
                    data_size: 0,
                    data: Vec::new(),
                    data_hash: None,
                    udt_amount: None,
                    semantic_tag: CellSemanticTag::Mnft,
                    dao_state: None,
                    protocol_facts: Some(CellProtocolFacts::MnftIssuer(MnftIssuerProtocolFacts {
                        issuer_id,
                        name: Some("Test Issuer".to_string()),
                        info: Some(b"{\"name\":\"Test Issuer\"}".to_vec()),
                        class_count: 1,
                        set_count: 0,
                    })),
                },
                cell_facts! {
                    outpoint: OutPointKey::new([0x21; 32], 1),
                    created_at_block: 200,
                    capacity: 260_00000000,
                    lock_script_hash_id: owner_a,
                    lock_code_hash_id: InternId::new(105),
                    lock_hash_type: 1,
                    lock_args_id: InternId::new(106),
                    type_script_hash_id: Some(class_type_hash),
                    type_code_hash_id: Some(InternId::new(107)),
                    type_hash_type: Some(1),
                    type_args_id: Some(InternId::new(108)),
                    occupied_capacity: 61_00000000,
                    data_size: 0,
                    data: Vec::new(),
                    data_hash: None,
                    udt_amount: None,
                    semantic_tag: CellSemanticTag::Mnft,
                    dao_state: None,
                    protocol_facts: Some(CellProtocolFacts::MnftClass(MnftClassProtocolFacts {
                        class_id: class_id.clone(),
                        issuer_id,
                        name: Some("Genesis Class".to_string()),
                        description: Some("class description".to_string()),
                        renderer: Some("renderer".to_string()),
                        total: 100,
                        issued: 1,
                        configure: 3,
                    })),
                },
                cell_facts! {
                    outpoint: OutPointKey::new([0x21; 32], 2),
                    created_at_block: 200,
                    capacity: 270_00000000,
                    lock_script_hash_id: owner_a,
                    lock_code_hash_id: InternId::new(109),
                    lock_hash_type: 1,
                    lock_args_id: InternId::new(110),
                    type_script_hash_id: Some(token_type_hash),
                    type_code_hash_id: Some(InternId::new(111)),
                    type_hash_type: Some(1),
                    type_args_id: Some(InternId::new(112)),
                    occupied_capacity: 61_00000000,
                    data_size: 0,
                    data: Vec::new(),
                    data_hash: None,
                    udt_amount: None,
                    semantic_tag: CellSemanticTag::Mnft,
                    dao_state: None,
                    protocol_facts: Some(CellProtocolFacts::MnftToken(MnftTokenProtocolFacts {
                        token_id: token_id.clone(),
                        class_id: class_id.clone(),
                        token_index: 9,
                        characteristic: vec![1, 2, 3, 4],
                        configure: 1,
                        state: 0,
                    })),
                },
            ]
            .into(),
        };

        let tx1 = ResolvedTxFacts {
            unread: None,
            tx_hash: [0x22; 32],
            block_number: 201,
            block_hash: [0x91; 32],
            timestamp_ms: 1_700_000_200_000,
            chain_time_ms: 1_700_000_200_000,
            block_dao_ar: 0,
            tx_index: 0,
            dotbit_action: None,
            resolved_inputs: vec![resolved_input_facts! {
                outpoint: OutPointKey::new([0x21; 32], 2),
                created_at_block: 200,
                capacity: 270_00000000,
                occupied_capacity: 61_00000000,
                udt_amount: None,
                lock_script_hash_id: owner_a,
                lock_code_hash_id: InternId::new(109),
                lock_hash_type: 1,
                lock_args_id: InternId::new(110),
                type_script_hash_id: Some(token_type_hash),
                type_code_hash_id: Some(InternId::new(111)),
                type_hash_type: Some(1),
                type_args_id: Some(InternId::new(112)),
                semantic_tag: CellSemanticTag::Mnft,
                dao_state: None,
                protocol_facts: Some(CellProtocolFacts::MnftToken(MnftTokenProtocolFacts {
                    token_id: token_id.clone(),
                    class_id: class_id.clone(),
                    token_index: 9,
                    characteristic: vec![1, 2, 3, 4],
                    configure: 1,
                    state: 0,
                })),
            }],
            cells: vec![cell_facts! {
                outpoint: OutPointKey::new([0x22; 32], 0),
                created_at_block: 201,
                capacity: 270_00000000,
                lock_script_hash_id: owner_b,
                lock_code_hash_id: InternId::new(113),
                lock_hash_type: 1,
                lock_args_id: InternId::new(114),
                type_script_hash_id: Some(token_type_hash),
                type_code_hash_id: Some(InternId::new(111)),
                type_hash_type: Some(1),
                type_args_id: Some(InternId::new(112)),
                occupied_capacity: 61_00000000,
                data_size: 0,
                data: Vec::new(),
                data_hash: None,
                udt_amount: None,
                semantic_tag: CellSemanticTag::Mnft,
                dao_state: None,
                protocol_facts: Some(CellProtocolFacts::MnftToken(MnftTokenProtocolFacts {
                    token_id: token_id.clone(),
                    class_id: class_id.clone(),
                    token_index: 9,
                    characteristic: vec![1, 2, 3, 4],
                    configure: 1,
                    state: 0,
                })),
            }]
            .into(),
        };

        let tx2 = ResolvedTxFacts {
            unread: None,
            tx_hash: [0x23; 32],
            block_number: 202,
            block_hash: [0x92; 32],
            timestamp_ms: 1_700_000_260_000,
            chain_time_ms: 1_700_000_260_000,
            block_dao_ar: 0,
            tx_index: 0,
            dotbit_action: None,
            resolved_inputs: vec![resolved_input_facts! {
                outpoint: OutPointKey::new([0x22; 32], 0),
                created_at_block: 201,
                capacity: 270_00000000,
                occupied_capacity: 61_00000000,
                udt_amount: None,
                lock_script_hash_id: owner_b,
                lock_code_hash_id: InternId::new(113),
                lock_hash_type: 1,
                lock_args_id: InternId::new(114),
                type_script_hash_id: Some(token_type_hash),
                type_code_hash_id: Some(InternId::new(111)),
                type_hash_type: Some(1),
                type_args_id: Some(InternId::new(112)),
                semantic_tag: CellSemanticTag::Mnft,
                dao_state: None,
                protocol_facts: Some(CellProtocolFacts::MnftToken(MnftTokenProtocolFacts {
                    token_id: token_id.clone(),
                    class_id: class_id.clone(),
                    token_index: 9,
                    characteristic: vec![1, 2, 3, 4],
                    configure: 1,
                    state: 0,
                })),
            }],
            cells: Vec::new().into(),
        };

        let mut owner = ObjectOwner::default();
        owner.apply_tx(&tx0, &ctx).expect("apply create");
        owner.apply_tx(&tx1, &ctx).expect("apply transfer");
        owner.apply_tx(&tx2, &ctx).expect("apply consume");

        let root = unique_temp_test_dir("bulk-build-object-owner-mnft");
        std::fs::create_dir_all(&root).expect("root");
        let domain_path = root.join("domain");
        let append_path = root.join("append-only");
        std::fs::create_dir_all(&domain_path).expect("domain");
        std::fs::create_dir_all(&append_path).expect("append");

        let domain_store = CkbadgerStore::open_domain(&domain_path).expect("domain store");
        let append_store = CkbadgerStore::open_append_only(&append_path).expect("append store");
        let mut materializer = Materializer::new(&domain_store, &append_store);
        owner
            .flush_sealed(&mut materializer)
            .expect("flush sealed object owner");
        owner
            .materialize_final(&mut materializer)
            .expect("materialize object owner");

        let issuer_entry = domain_store
            .get_mnft(&issuer_id)
            .expect("get issuer")
            .expect("issuer entry");
        assert_eq!(issuer_entry.standard, ObjectStandard::MnftIssuer);
        assert!(issuer_entry.is_live);
        assert_eq!(issuer_entry.owner_lock_hash, Some(vec![0xaa; 32]));

        let class_entry = domain_store
            .get_mnft(&class_id)
            .expect("get class")
            .expect("class entry");
        assert_eq!(class_entry.standard, ObjectStandard::MnftClass);
        assert!(class_entry.is_live);
        assert_eq!(class_entry.collection_id, Some(issuer_id.to_vec()));

        let token_entry = domain_store
            .get_mnft(&token_id)
            .expect("get token")
            .expect("token entry");
        assert_eq!(token_entry.standard, ObjectStandard::MnftToken);
        assert!(!token_entry.is_live);
        assert!(token_entry.owner_lock_hash.is_none());
        assert_eq!(token_entry.created_at_block, 200);
        assert_eq!(token_entry.created_at_tx, vec![0x21; 32]);

        let class_agg = domain_store
            .get_mnft_collection_aggregate(&class_id)
            .expect("class agg")
            .expect("class agg exists");
        assert_eq!(class_agg.standard, ObjectStandard::MnftClass);
        assert_eq!(class_agg.name.as_deref(), Some("Genesis Class"));
        assert_eq!(class_agg.total_count, 1);
        assert_eq!(class_agg.live_count, 0);
        assert_eq!(class_agg.holders_count, 0);

        let class_members = domain_store
            .list_mnft_ids_by_collection(&class_id, None, 10)
            .expect("class members");
        assert_eq!(class_members, vec![token_id.clone()]);

        assert_eq!(
            domain_store
                .get_mnft_collection_owner_count(&class_id, &[0xaa; 32])
                .expect("owner count a"),
            0
        );
        assert_eq!(
            domain_store
                .get_mnft_collection_owner_count(&class_id, &[0xbb; 32])
                .expect("owner count b"),
            0
        );

        let type_index = domain_store
            .get_mnft_type_index(&[0x73; 32])
            .expect("object type index")
            .expect("object type index exists");
        assert_eq!(type_index.collection_id, class_id);

        let create_outpoint = domain_store
            .get_mnft_class_id_by_outpoint(&[0x21; 32], 1)
            .expect("class outpoint")
            .expect("class outpoint exists");
        assert_eq!(create_outpoint, class_id);
        let first_token_outpoint = domain_store
            .get_mnft_token_id_by_outpoint(&[0x21; 32], 2)
            .expect("first token outpoint")
            .expect("first token outpoint exists");
        assert_eq!(first_token_outpoint, token_id);
        let second_token_outpoint = domain_store
            .get_mnft_token_id_by_outpoint(&[0x22; 32], 0)
            .expect("second token outpoint")
            .expect("second token outpoint exists");
        assert_eq!(second_token_outpoint, token_id);

        let token_outpoints = domain_store
            .list_mnft_token_outpoints_by_token_id(&token_id)
            .expect("token outpoints");
        assert_eq!(token_outpoints.len(), 2);

        let hour_bucket = tx1.timestamp_ms / 3_600_000;
        let hourly_key = keys::encode_object_hourly_key(&class_id, hour_bucket);
        let hourly_value = domain_store
            .get_stats_key(&hourly_key)
            .expect("stats lookup")
            .expect("hourly stats");
        assert_eq!(
            i64::from_le_bytes(hourly_value[..8].try_into().expect("hourly bytes")),
            1
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    /// An AccountCell output whose protocol facts named no account (the DAS
    /// root AccountCell) materializes the never-an-item row live sync reads
    /// after the handoff — and no account row. Re-pinned for store layout 15
    /// (lane "protocol drift", T): the facts builder keeps the read's verdict
    /// on the transaction (`TxUnread`), which a hand-built transaction now
    /// carries, and the root, protocol infrastructure, has its own kind
    /// (0x09, value empty) instead of the unreadable-protocol marker (0x05).
    #[test]
    fn object_owner_records_unindexed_account_cell_outpoint_marker() {
        let interner = crate::sync::bulk_build::interner::IdentityInterner::default();
        let owner_lock = interner.intern_bytes(vec![0xa3; 32]);
        let frozen = interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);
        let tx = ResolvedTxFacts {
            unread: Some(Box::new(crate::sync::bulk_build::facts::TxUnread {
                outputs: vec![(
                    1,
                    crate::parser::protocol_cell::UnreadableProtocolCell {
                        protocol: crate::parser::protocol_cell::DOTBIT_ACCOUNT,
                        reason: crate::parser::protocol_cell::UnreadableReason::DasRootAccountCell,
                        infrastructure: true,
                    },
                )],
                frozen: Vec::new(),
                rereads: Vec::new(),
            })),
            tx_hash: [0x35; 32],
            block_number: 310,
            block_hash: [0xa5; 32],
            timestamp_ms: 1_700_100_000_000,
            chain_time_ms: 1_700_100_000_000,
            block_dao_ar: 0,
            tx_index: 0,
            dotbit_action: None,
            resolved_inputs: Vec::new(),
            cells: vec![cell_facts! {
                outpoint: OutPointKey::new([0x35; 32], 1),
                created_at_block: 310,
                capacity: 300_00000000,
                lock_script_hash_id: owner_lock,
                lock_code_hash_id: InternId::new(201),
                lock_hash_type: 1,
                lock_args_id: InternId::new(202),
                type_script_hash_id: Some(InternId::new(203)),
                type_code_hash_id: Some(InternId::new(204)),
                type_hash_type: Some(1),
                type_args_id: Some(InternId::new(205)),
                occupied_capacity: 200_00000000,
                data_size: 176,
                data: Vec::new(),
                data_hash: None,
                udt_amount: None,
                semantic_tag: CellSemanticTag::Dotbit,
                dao_state: None,
                protocol_facts: None,
            }]
            .into(),
        };

        let mut owner = ObjectOwner::default();
        owner.apply_tx(&tx, &ctx).expect("apply root AccountCell");

        let mut rows = Vec::new();
        owner
            .emit_sealed_rows(|row| {
                rows.push(row);
                Ok(())
            })
            .expect("emit sealed rows");
        owner
            .emit_snapshot_rows(|row| {
                rows.push(row);
                Ok(())
            })
            .expect("emit snapshot rows");
        let marker = keys::encode_protocol_infrastructure_outpoint_key(&[0x35; 32], 1).to_vec();
        assert!(
            !rows.iter().any(|row| row.cf_name == CF_OBJECT_OUTPOINTS
                && row.key
                    == keys::encode_unindexed_protocol_outpoint_key(&[0x35; 32], 1).to_vec()),
            "the root is no unreadable cell"
        );
        assert!(
            !rows.iter().any(|row| row.cf_name == CF_STATS_MNFT),
            "stats_mnft holds statistics only"
        );
        let marker_rows: Vec<_> = rows
            .iter()
            .filter(|row| row.cf_name == CF_OBJECT_OUTPOINTS && row.key == marker)
            .collect();
        assert_eq!(marker_rows.len(), 1, "one marker row for the root cell");
        assert!(marker_rows[0].value.is_empty());
        assert!(
            !rows
                .iter()
                .any(|row| row.key
                    == keys::encode_dotbit_account_outpoint_key(&[0x35; 32], 1).to_vec()),
            "a cell that names no account gets no account outpoint row"
        );
    }

    #[test]
    fn object_owner_materializes_dotbit_transfer_and_consume_without_db_reads() {
        let interner = crate::sync::bulk_build::interner::IdentityInterner::default();
        let owner_a = interner.intern_bytes(vec![0xa1; 32]);
        let owner_b = interner.intern_bytes(vec![0xb2; 32]);
        let type_hash_a = interner.intern_bytes(vec![0xcb; 32]);
        let type_hash_b = interner.intern_bytes(vec![0xcc; 32]);
        let frozen = interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);

        let account_id = [0x51; 20];

        let tx0 = ResolvedTxFacts {
            unread: None,
            tx_hash: [0x31; 32],
            block_number: 300,
            block_hash: [0xa0; 32],
            timestamp_ms: 1_700_100_000_000,
            chain_time_ms: 1_700_100_000_000,
            block_dao_ar: 0,
            tx_index: 0,
            dotbit_action: Some("confirm_proposal".to_string()),
            resolved_inputs: Vec::new(),
            cells: vec![cell_facts! {
                outpoint: OutPointKey::new([0x31; 32], 0),
                created_at_block: 300,
                capacity: 200_00000000,
                lock_script_hash_id: owner_a,
                lock_code_hash_id: InternId::new(201),
                lock_hash_type: 1,
                lock_args_id: InternId::new(202),
                type_script_hash_id: Some(type_hash_a),
                type_code_hash_id: Some(InternId::new(204)),
                type_hash_type: Some(1),
                type_args_id: Some(InternId::new(205)),
                occupied_capacity: 61_00000000,
                data_size: 0,
                data: Vec::new(),
                data_hash: None,
                udt_amount: None,
                semantic_tag: CellSemanticTag::Dotbit,
                dao_state: None,
                protocol_facts: Some(CellProtocolFacts::Dotbit(DotbitProtocolFacts {
                    account_id,
                    account: Some("alice.bit".to_string()),
                    next_account_id: None,
                    expired_at: Some(1_800_000_000),
                    registered_at: Some(1_700_000_000),
                    status: Some(0),
                })),
            }]
            .into(),
        };

        let tx1 = ResolvedTxFacts {
            unread: None,
            tx_hash: [0x32; 32],
            block_number: 301,
            block_hash: [0xa1; 32],
            timestamp_ms: 1_700_100_360_000,
            chain_time_ms: 1_700_100_360_000,
            block_dao_ar: 0,
            tx_index: 0,
            dotbit_action: Some("transfer_account".to_string()),
            resolved_inputs: vec![resolved_input_facts! {
                outpoint: OutPointKey::new([0x31; 32], 0),
                created_at_block: 300,
                capacity: 200_00000000,
                occupied_capacity: 61_00000000,
                udt_amount: None,
                lock_script_hash_id: owner_a,
                lock_code_hash_id: InternId::new(201),
                lock_hash_type: 1,
                lock_args_id: InternId::new(202),
                type_script_hash_id: Some(type_hash_a),
                type_code_hash_id: Some(InternId::new(204)),
                type_hash_type: Some(1),
                type_args_id: Some(InternId::new(205)),
                semantic_tag: CellSemanticTag::Dotbit,
                dao_state: None,
                protocol_facts: Some(CellProtocolFacts::Dotbit(DotbitProtocolFacts {
                    account_id,
                    account: Some("alice.bit".to_string()),
                    next_account_id: None,
                    expired_at: Some(1_800_000_000),
                    registered_at: Some(1_700_000_000),
                    status: Some(0),
                })),
            }],
            cells: vec![cell_facts! {
                outpoint: OutPointKey::new([0x32; 32], 0),
                created_at_block: 301,
                capacity: 200_00000000,
                lock_script_hash_id: owner_b,
                lock_code_hash_id: InternId::new(206),
                lock_hash_type: 1,
                lock_args_id: InternId::new(207),
                type_script_hash_id: Some(type_hash_b),
                type_code_hash_id: Some(InternId::new(209)),
                type_hash_type: Some(1),
                type_args_id: Some(InternId::new(210)),
                occupied_capacity: 61_00000000,
                data_size: 0,
                data: Vec::new(),
                data_hash: None,
                udt_amount: None,
                semantic_tag: CellSemanticTag::Dotbit,
                dao_state: None,
                protocol_facts: Some(CellProtocolFacts::Dotbit(DotbitProtocolFacts {
                    account_id,
                    account: Some("alice.bit".to_string()),
                    next_account_id: None,
                    expired_at: Some(1_800_000_000),
                    registered_at: Some(1_700_000_000),
                    status: Some(0),
                })),
            }]
            .into(),
        };

        let tx2 = ResolvedTxFacts {
            unread: None,
            tx_hash: [0x33; 32],
            block_number: 302,
            block_hash: [0xa2; 32],
            timestamp_ms: 1_700_100_720_000,
            chain_time_ms: 1_700_100_720_000,
            block_dao_ar: 0,
            tx_index: 0,
            dotbit_action: Some("recycle_expired_account".to_string()),
            resolved_inputs: vec![resolved_input_facts! {
                outpoint: OutPointKey::new([0x32; 32], 0),
                created_at_block: 301,
                capacity: 200_00000000,
                occupied_capacity: 61_00000000,
                udt_amount: None,
                lock_script_hash_id: owner_b,
                lock_code_hash_id: InternId::new(206),
                lock_hash_type: 1,
                lock_args_id: InternId::new(207),
                type_script_hash_id: Some(type_hash_b),
                type_code_hash_id: Some(InternId::new(209)),
                type_hash_type: Some(1),
                type_args_id: Some(InternId::new(210)),
                semantic_tag: CellSemanticTag::Dotbit,
                dao_state: None,
                protocol_facts: Some(CellProtocolFacts::Dotbit(DotbitProtocolFacts {
                    account_id,
                    account: Some("alice.bit".to_string()),
                    next_account_id: None,
                    expired_at: Some(1_800_000_000),
                    registered_at: Some(1_700_000_000),
                    status: Some(0),
                })),
            }],
            cells: Vec::new().into(),
        };

        let mut owner = ObjectOwner::default();
        owner.apply_tx(&tx0, &ctx).expect("apply create");
        owner.apply_tx(&tx1, &ctx).expect("apply transfer");
        owner.apply_tx(&tx2, &ctx).expect("apply consume");
        owner
            .apply_identity_activity_count_deltas(&FxHashMap::from_iter([(
                ckbadger_store::types::DOTBIT_SENTINEL_COLLECTION.to_vec(),
                1,
            )]))
            .expect("apply dotbit activity delta");

        let root = unique_temp_test_dir("bulk-build-object-owner-dotbit");
        std::fs::create_dir_all(&root).expect("root");
        let domain_path = root.join("domain");
        let append_path = root.join("append-only");
        std::fs::create_dir_all(&domain_path).expect("domain");
        std::fs::create_dir_all(&append_path).expect("append");

        let domain_store = CkbadgerStore::open_domain(&domain_path).expect("domain store");
        let append_store = CkbadgerStore::open_append_only(&append_path).expect("append store");
        let mut materializer = Materializer::new(&domain_store, &append_store);
        owner
            .flush_sealed(&mut materializer)
            .expect("flush sealed object owner");
        owner
            .materialize_final(&mut materializer)
            .expect("materialize object owner");

        let entry = domain_store
            .get_identity(IdentityStandard::DotBit, &account_id)
            .expect("get identity")
            .expect("identity exists");
        assert_eq!(entry.standard, IdentityStandard::DotBit);
        assert_eq!(entry.name.as_deref(), Some("alice.bit"));
        assert!(!entry.is_live);
        assert!(entry.owner_lock_hash.is_none());
        assert_eq!(entry.created_at_block, 300);
        assert_eq!(entry.created_at_tx, vec![0x31; 32]);
        assert!(matches!(
            entry.extra,
            IdentityExtra::DotBit {
                expired_at: Some(1_800_000_000),
                registered_at: Some(1_700_000_000),
                status: Some(0),
            }
        ));

        let agg = domain_store
            .get_identity_collection_aggregate(&ckbadger_store::types::DOTBIT_SENTINEL_COLLECTION)
            .expect("dotbit agg")
            .expect("dotbit agg exists");
        assert_eq!(agg.standard, IdentityStandard::DotBit);
        assert_eq!(agg.name.as_deref(), Some(".bit"));
        assert_eq!(agg.total_count, 1);
        assert_eq!(agg.live_count, 0);
        assert_eq!(agg.holders_count, 0);
        assert_eq!(agg.activities_count, 1);

        let account_ids = domain_store
            .list_identity_ids_by_collection(
                &ckbadger_store::types::DOTBIT_SENTINEL_COLLECTION,
                None,
                10,
            )
            .expect("identity ids");
        assert_eq!(account_ids, vec![account_id.to_vec()]);

        assert_eq!(
            domain_store
                .get_identity_owner_count(
                    &ckbadger_store::types::DOTBIT_SENTINEL_COLLECTION,
                    &[0xa1; 32],
                )
                .expect("owner count a"),
            0
        );
        assert_eq!(
            domain_store
                .get_identity_owner_count(
                    &ckbadger_store::types::DOTBIT_SENTINEL_COLLECTION,
                    &[0xb2; 32],
                )
                .expect("owner count b"),
            0
        );

        let first_outpoint = domain_store
            .get_dotbit_account_id_by_outpoint(&[0x31; 32], 0)
            .expect("first outpoint")
            .expect("first outpoint exists");
        assert_eq!(first_outpoint, account_id.to_vec());
        let second_outpoint = domain_store
            .get_dotbit_account_id_by_outpoint(&[0x32; 32], 0)
            .expect("second outpoint")
            .expect("second outpoint exists");
        assert_eq!(second_outpoint, account_id.to_vec());

        let outpoints = domain_store
            .list_dotbit_account_outpoints_by_account_id(&account_id)
            .expect("dotbit outpoints");
        assert_eq!(
            outpoints,
            vec![(vec![0x31; 32], 0_i16), (vec![0x32; 32], 0_i16)]
        );

        let hour_bucket = tx1.timestamp_ms / 3_600_000;
        let hourly_key = keys::encode_object_hourly_key(
            &ckbadger_store::types::DOTBIT_SENTINEL_COLLECTION,
            hour_bucket,
        );
        let hourly_value = domain_store
            .get_stats_key(&hourly_key)
            .expect("stats lookup")
            .expect("hourly stats");
        assert_eq!(
            i64::from_le_bytes(hourly_value[..8].try_into().expect("hourly bytes")),
            1
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    /// A `.bit` AccountCell output of transaction `tx_byte` (output 0) of
    /// account `account_id` under the lock interned as `owner`, its type
    /// script hash interned as `type_hash`.
    fn dotbit_account_cell(
        tx_byte: u8,
        owner: InternId,
        type_hash: InternId,
        account_id: [u8; 20],
        account: &str,
    ) -> CellFacts {
        cell_facts! {
            outpoint: OutPointKey::new([tx_byte; 32], 0),
            created_at_block: 0,
            capacity: 200_00000000,
            lock_script_hash_id: owner,
            lock_code_hash_id: InternId::new(401),
            lock_hash_type: 1,
            lock_args_id: InternId::new(402),
            type_script_hash_id: Some(type_hash),
            type_code_hash_id: Some(InternId::new(404)),
            type_hash_type: Some(1),
            type_args_id: Some(InternId::new(405)),
            occupied_capacity: 61_00000000,
            data_size: 0,
            data: Vec::new(),
            data_hash: None,
            udt_amount: None,
            semantic_tag: CellSemanticTag::Dotbit,
            dao_state: None,
            protocol_facts: Some(CellProtocolFacts::Dotbit(DotbitProtocolFacts {
                account_id,
                account: Some(account.to_string()),
                next_account_id: None,
                expired_at: Some(1_800_000_000),
                registered_at: Some(1_700_000_000),
                status: Some(0),
            })),
        }
    }

    /// The consumed AccountCell [`dotbit_account_cell`] created.
    fn dotbit_account_input(
        tx_byte: u8,
        owner: InternId,
        type_hash: InternId,
        account_id: [u8; 20],
        account: &str,
    ) -> ResolvedInputFacts {
        resolved_input_facts! {
            outpoint: OutPointKey::new([tx_byte; 32], 0),
            created_at_block: 0,
            capacity: 200_00000000,
            occupied_capacity: 61_00000000,
            udt_amount: None,
            lock_script_hash_id: owner,
            lock_code_hash_id: InternId::new(401),
            lock_hash_type: 1,
            lock_args_id: InternId::new(402),
            type_script_hash_id: Some(type_hash),
            type_code_hash_id: Some(InternId::new(404)),
            type_hash_type: Some(1),
            type_args_id: Some(InternId::new(405)),
            semantic_tag: CellSemanticTag::Dotbit,
            dao_state: None,
            protocol_facts: Some(CellProtocolFacts::Dotbit(DotbitProtocolFacts {
                account_id,
                account: Some(account.to_string()),
                next_account_id: None,
                expired_at: Some(1_800_000_000),
                registered_at: Some(1_700_000_000),
                status: Some(0),
            })),
        }
    }

    /// The `.bit` collection activity rows of the transactions the object
    /// reducer reduced, by `(block, tx_index)`, as the engine takes them.
    fn dotbit_rows_by_position(owner: &mut ObjectOwner) -> BTreeMap<(i64, i32), Vec<AssetAction>> {
        owner
            .take_identity_collection_rows()
            .into_iter()
            .map(|row| ((row.block_number, row.tx_index), row.entry.actions))
            .collect()
    }

    /// Moved here from `build_object_collection_activity_rows_materializes_
    /// dotbit_identity_activities` (`sync/bulk_build/mod.rs`) when the
    /// object reducer took the `.bit` collection rows over from the history
    /// builder (lane "the `.bit` collection row says what its items' cells
    /// did"): the same four transactions, reduced by the object reducer,
    /// which needs the row of the account the fourth consumes, so `bob.bit`
    /// is created first (block 299, no DAS action).
    #[test]
    fn object_owner_builds_the_dotbit_collection_rows_of_its_transactions() {
        let interner = crate::sync::bulk_build::interner::IdentityInterner::default();
        let owner_a = interner.intern_bytes(vec![0xa1; 32]);
        let owner_b = interner.intern_bytes(vec![0xb2; 32]);
        let type_hash = interner.intern_bytes(vec![0xcb; 32]);
        let frozen = interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);
        let account_a = [0x51; 20];
        let account_b = [0x61; 20];
        let tx = |tx_byte: u8,
                  block_number: i64,
                  dotbit_action: Option<&str>,
                  resolved_inputs: Vec<ResolvedInputFacts>,
                  cells: Vec<CellFacts>| ResolvedTxFacts {
            unread: None,
            tx_hash: [tx_byte; 32],
            block_number,
            block_hash: [block_number as u8; 32],
            timestamp_ms: 1_700_100_000_000 + (block_number - 300) * 360_000,
            chain_time_ms: 1_700_100_000_000 + (block_number - 300) * 360_000,
            block_dao_ar: 0,
            tx_index: 0,
            dotbit_action: dotbit_action.map(str::to_string),
            resolved_inputs,
            cells: cells.into(),
        };
        let txs = [
            tx(
                0x40,
                299,
                None,
                Vec::new(),
                vec![dotbit_account_cell(
                    0x40, owner_a, type_hash, account_b, "bob.bit",
                )],
            ),
            tx(
                0x31,
                300,
                Some("confirm_proposal"),
                Vec::new(),
                vec![dotbit_account_cell(
                    0x31,
                    owner_a,
                    type_hash,
                    account_a,
                    "alice.bit",
                )],
            ),
            tx(
                0x32,
                301,
                Some("transfer_account"),
                vec![dotbit_account_input(
                    0x31,
                    owner_a,
                    type_hash,
                    account_a,
                    "alice.bit",
                )],
                vec![dotbit_account_cell(
                    0x32,
                    owner_b,
                    type_hash,
                    account_a,
                    "alice.bit",
                )],
            ),
            tx(
                0x33,
                302,
                Some("recycle_expired_account"),
                vec![dotbit_account_input(
                    0x32,
                    owner_b,
                    type_hash,
                    account_a,
                    "alice.bit",
                )],
                Vec::new(),
            ),
            tx(
                0x34,
                303,
                Some("confirm_proposal"),
                vec![dotbit_account_input(
                    0x40, owner_a, type_hash, account_b, "bob.bit",
                )],
                vec![dotbit_account_cell(
                    0x34, owner_a, type_hash, account_b, "bob.bit",
                )],
            ),
        ];
        let mut owner = ObjectOwner::default();
        for tx in &txs {
            owner.apply_tx(tx, &ctx).expect("apply .bit transaction");
        }
        let rows = dotbit_rows_by_position(&mut owner);
        // Lane "the `.bit` collection row says what its items' cells did",
        // ruling 1: each row holds its AccountCells' actions. The fourth
        // transaction (block 303) rewrites `bob.bit` under its own lock: an
        // Update row (it had none: "a mapped Mint with no new account").
        assert_eq!(
            rows,
            BTreeMap::from([
                ((299, 0), vec![AssetAction::Mint]),
                ((300, 0), vec![AssetAction::Mint]),
                ((301, 0), vec![AssetAction::Transfer]),
                ((302, 0), vec![AssetAction::Recycle]),
                ((303, 0), vec![AssetAction::Update]),
            ]),
            "each transaction's row holds its AccountCells' actions"
        );
        // The actions are the ones recorded on the out points.
        for (tx_byte, account) in [
            (0x40, account_b),
            (0x31, account_a),
            (0x32, account_a),
            (0x34, account_b),
        ] {
            let key = keys::encode_dotbit_outpoint_by_account_id_key(&account, &[tx_byte; 32], 0)
                .to_vec();
            let recorded = AssetAction::from_compact(&[
                owner.object_outpoint_by_id[&key].expect("a .bit out point records its action")
            ])
            .unwrap();
            let block = match tx_byte {
                0x40 => 299,
                0x31 => 300,
                0x32 => 301,
                _ => 303,
            };
            assert_eq!(rows[&(block, 0)], vec![recorded], "tx 0x{tx_byte:02x}");
        }
        assert!(
            owner.take_identity_collection_rows().is_empty(),
            "taken rows leave none behind"
        );
    }

    #[test]
    fn test_record_spore_daily_delta_accumulates_cluster_capacity() {
        let mut owner = ObjectOwner::default();
        let cluster_id = vec![0x11u8; 32];
        let spore_a = vec![0xAAu8; 32];
        let spore_b = vec![0xBBu8; 32];

        // Spore A created: +500 capacity, +200 knowledge
        owner.record_spore_daily_delta(&spore_a, Some(&cluster_id), 20260101, 500, 200);
        // Spore B created: +300 capacity, +100 knowledge
        owner.record_spore_daily_delta(&spore_b, Some(&cluster_id), 20260101, 300, 100);

        let agg = owner.cluster_aggs.get(&cluster_id).unwrap();
        assert_eq!(agg.owned_capacity, 800);
        assert_eq!(agg.owned_knowledge, 300);
    }

    #[test]
    fn test_record_spore_daily_delta_handles_sole_spores() {
        let mut owner = ObjectOwner::default();
        let spore = vec![0xCCu8; 32];

        owner.record_spore_daily_delta(&spore, None, 20260101, 100, 50);

        let sentinel = SOLE_SPORES_SENTINEL_COLLECTION.to_vec();
        let agg = owner.cluster_aggs.get(&sentinel).unwrap();
        assert_eq!(agg.owned_capacity, 100);
        assert_eq!(agg.owned_knowledge, 50);
    }

    #[test]
    fn test_record_spore_daily_delta_negative_delta_on_consume() {
        let mut owner = ObjectOwner::default();
        let cluster_id = vec![0x22u8; 32];
        let spore = vec![0xDDu8; 32];

        owner.record_spore_daily_delta(&spore, Some(&cluster_id), 20260101, 500, 200);
        owner.record_spore_daily_delta(&spore, Some(&cluster_id), 20260102, -500, -200);

        let agg = owner.cluster_aggs.get(&cluster_id).unwrap();
        assert_eq!(agg.owned_capacity, 0);
        assert_eq!(agg.owned_knowledge, 0);
    }
}
