use anyhow::{bail, Result};
use std::collections::{HashMap, HashSet};

use ckbadger_store::batch::StoreBatch;
use ckbadger_store::keys;
use ckbadger_store::types::{
    CompositionTier, MnftCollectionAggregate, MnftTypeIndex, ObjectEntry, ObjectExtra,
    ObjectStandard,
};
use ckbadger_store::CkbadgerStore;

use crate::parser::media_source::analyze_renderer_tier;
use crate::parser::mnft::{ParsedMnftClass, ParsedMnftIssuer, ParsedMnftToken};

use super::entity_stats::{apply_daily_pair, EntityStatsOverlay, SharedEntityStatsOverlay};
use crate::sync::types::{EntityDailyChanges, EntityDateKey};

use super::BatchWriter;

/// Which mNFT outpoint reverse index a row belongs to.
#[derive(Debug, Clone, Copy)]
enum MnftOutpointKind {
    Class,
    Token,
}

pub(crate) struct MnftBatchState {
    tokens: HashMap<Vec<u8>, Option<ObjectEntry>>,
    /// The tokens a transaction consumed, by (token id, tx hash): what the
    /// bulk sync hands `ObjectOwner::insert_mnft_token` as
    /// `consumed_in_same_tx`, read by the token's re-creation in that
    /// transaction.
    tokens_consumed_in_tx: HashSet<(Vec<u8>, Vec<u8>)>,
    collection_aggs: HashMap<Vec<u8>, Option<MnftCollectionAggregate>>,
    collection_owner_counts: HashMap<(Vec<u8>, Vec<u8>), i64>,
    stats: SharedEntityStatsOverlay,
}

impl MnftBatchState {
    fn get_token(&mut self, store: &CkbadgerStore, token_id: &[u8]) -> Result<Option<ObjectEntry>> {
        if let Some(cached) = self.tokens.get(token_id) {
            return Ok(cached.clone());
        }
        let loaded = store.get_mnft(token_id)?;
        self.tokens.insert(token_id.to_vec(), loaded.clone());
        Ok(loaded)
    }

    fn put_token(&mut self, token_id: &[u8], entry: ObjectEntry) {
        self.tokens.insert(token_id.to_vec(), Some(entry));
    }

    fn get_collection_aggregate(
        &mut self,
        store: &CkbadgerStore,
        collection_id: &[u8],
    ) -> Result<Option<MnftCollectionAggregate>> {
        if let Some(cached) = self.collection_aggs.get(collection_id) {
            return Ok(cached.clone());
        }
        let loaded = store.get_mnft_collection_aggregate(collection_id)?;
        self.collection_aggs
            .insert(collection_id.to_vec(), loaded.clone());
        Ok(loaded)
    }

    fn put_collection_aggregate(
        &mut self,
        collection_id: &[u8],
        agg: MnftCollectionAggregate,
        batch: &mut StoreBatch,
    ) {
        batch.put_mnft_collection_aggregate(collection_id, &agg);
        self.collection_aggs
            .insert(collection_id.to_vec(), Some(agg));
    }

    /// Add `rows` collection activity rows of `block` to the collection's
    /// `activities_count`, on top of the aggregate this batch left (else the
    /// committed one), in the block's scope (`batch`). `false` when the
    /// collection has no mNFT aggregate.
    pub(crate) fn add_collection_activities(
        &mut self,
        store: &CkbadgerStore,
        collection_id: &[u8],
        rows: i64,
        block: i64,
        batch: &mut StoreBatch,
    ) -> Result<bool> {
        let Some(mut agg) = self.get_collection_aggregate(store, collection_id)? else {
            return Ok(false);
        };
        agg.activities_count = super::object_activity_acc::added_activities(
            agg.activities_count,
            rows,
            "object",
            collection_id,
            block,
        )?;
        self.put_collection_aggregate(collection_id, agg, batch);
        Ok(true)
    }

    /// Test seam: an aggregate this batch already wrote.
    #[cfg(test)]
    pub(crate) fn seed_collection_aggregate(
        &mut self,
        collection_id: &[u8],
        agg: MnftCollectionAggregate,
        batch: &mut StoreBatch,
    ) {
        self.put_collection_aggregate(collection_id, agg, batch);
    }

    fn get_collection_owner_count(
        &mut self,
        store: &CkbadgerStore,
        collection_id: &[u8],
        lock_hash: &[u8],
    ) -> Result<i64> {
        let key = (collection_id.to_vec(), lock_hash.to_vec());
        if let Some(cached) = self.collection_owner_counts.get(&key) {
            return Ok(*cached);
        }
        let loaded = store.get_mnft_collection_owner_count(collection_id, lock_hash)?;
        self.collection_owner_counts.insert(key, loaded);
        Ok(loaded)
    }

    fn put_collection_owner_count(
        &mut self,
        collection_id: &[u8],
        lock_hash: &[u8],
        count: i64,
        batch: &mut StoreBatch,
    ) {
        batch.put_mnft_collection_owner_count(collection_id, lock_hash, count);
        self.collection_owner_counts
            .insert((collection_id.to_vec(), lock_hash.to_vec()), count);
    }

    fn delete_collection_owner(
        &mut self,
        collection_id: &[u8],
        lock_hash: &[u8],
        batch: &mut StoreBatch,
    ) {
        batch.delete_mnft_collection_owner(collection_id, lock_hash);
        self.collection_owner_counts
            .insert((collection_id.to_vec(), lock_hash.to_vec()), 0);
    }
}

impl BatchWriter {
    pub(crate) fn new_mnft_batch_state(&self, stats: SharedEntityStatsOverlay) -> MnftBatchState {
        MnftBatchState {
            tokens: HashMap::new(),
            tokens_consumed_in_tx: HashSet::new(),
            collection_aggs: HashMap::new(),
            collection_owner_counts: HashMap::new(),
            stats,
        }
    }

    fn apply_mnft_owner_transition(
        &self,
        collection_id: &[u8],
        old_owner: Option<&[u8]>,
        new_owner: Option<&[u8]>,
        agg: &mut MnftCollectionAggregate,
        batch: &mut StoreBatch,
        state: &mut MnftBatchState,
    ) -> Result<()> {
        if old_owner == new_owner {
            return Ok(());
        }

        if let Some(old_lock) = old_owner {
            let old_count =
                state.get_collection_owner_count(self.store.as_ref(), collection_id, old_lock)?;
            if old_count <= 0 {
                return Err(super::aggregate_underflow(format!(
                    "mnft owner count underflow: class_id=0x{}, lock_hash=0x{}, owner_count={}",
                    hex::encode(collection_id),
                    hex::encode(old_lock),
                    old_count
                )));
            } else if old_count == 1 {
                if agg.holders_count <= 0 {
                    return Err(super::aggregate_underflow(format!(
                        "mnft collection holders_count underflow: class_id=0x{}, holders_count={}",
                        hex::encode(collection_id),
                        agg.holders_count
                    )));
                }
                state.delete_collection_owner(collection_id, old_lock, batch);
                agg.holders_count -= 1;
            } else {
                state.put_collection_owner_count(collection_id, old_lock, old_count - 1, batch);
            }
        }

        if let Some(new_lock) = new_owner {
            let current =
                state.get_collection_owner_count(self.store.as_ref(), collection_id, new_lock)?;
            if current == 0 {
                agg.holders_count = agg.holders_count.checked_add(1).ok_or_else(|| {
                    anyhow::anyhow!(
                        "mnft collection holders_count overflow: class_id=0x{}, lock_hash=0x{}",
                        hex::encode(collection_id),
                        hex::encode(new_lock)
                    )
                })?;
            }
            let next = current.checked_add(1).ok_or_else(|| {
                anyhow::anyhow!(
                    "mnft owner count overflow: class_id=0x{}, lock_hash=0x{}, current={}",
                    hex::encode(collection_id),
                    hex::encode(new_lock),
                    current
                )
            })?;
            state.put_collection_owner_count(collection_id, new_lock, next, batch);
        }

        Ok(())
    }

    /// Get the storage tier for an mNFT class from its ObjectEntry.
    fn mnft_class_tier(entry: &ObjectEntry) -> CompositionTier {
        match &entry.extra {
            ObjectExtra::MnftClass {
                composition_tier, ..
            } => *composition_tier,
            _ => CompositionTier::Unknown,
        }
    }

    /// Look up the storage tier of the class that owns a given token's collection.
    fn resolve_mnft_token_tier(
        &self,
        class_id: &[u8],
        state: &mut MnftBatchState,
    ) -> Result<CompositionTier> {
        let class_entry = state.get_token(self.store.as_ref(), class_id)?;
        Ok(class_entry
            .as_ref()
            .map(Self::mnft_class_tier)
            .unwrap_or(CompositionTier::Unknown))
    }

    fn adjust_collection_tier_count(
        collection_id: &[u8],
        agg: &mut MnftCollectionAggregate,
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
                "mnft collection tier count overflow: collection_id=0x{}, tier={}, current={}, delta={}, context={}",
                hex::encode(collection_id),
                tier.as_str(),
                *slot,
                delta,
                context
            )
        })?;
        if next < 0 {
            return Err(super::aggregate_underflow(format!(
                "mnft collection tier count underflow: collection_id=0x{}, tier={}, current={}, delta={}, context={}",
                hex::encode(collection_id),
                tier.as_str(),
                *slot,
                delta,
                context
            )));
        }
        *slot = next;
        Ok(())
    }

    pub(crate) fn insert_mnft_issuer(
        &self,
        issuer: &ParsedMnftIssuer,
        tx_hash: &[u8],
        _output_index: i16,
        block_number: i64,
        batch: &mut StoreBatch,
        state: &mut MnftBatchState,
    ) -> Result<()> {
        let existing = state.get_token(self.store.as_ref(), &issuer.issuer_id)?;
        let entry = ObjectEntry {
            unread: None,
            standard: ObjectStandard::MnftIssuer,
            collection_id: None,
            token_id: None,
            owner_lock_hash: Some(issuer.owner_lock_hash.clone()),
            name: issuer.name.clone(),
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
            extra: ObjectExtra::MnftIssuer {
                class_count: issuer.class_count,
                set_count: issuer.set_count,
                info: issuer.info.clone(),
            },
        };
        batch.put_mnft(&issuer.issuer_id, &entry);
        state.put_token(&issuer.issuer_id, entry);
        Ok(())
    }

    pub(crate) fn insert_mnft_class_with_state(
        &self,
        class: &ParsedMnftClass,
        tx_hash: &[u8],
        output_index: i16,
        block_number: i64,
        batch: &mut StoreBatch,
        state: &mut MnftBatchState,
    ) -> Result<()> {
        let existing = state.get_token(self.store.as_ref(), &class.class_id)?;
        let new_tier = analyze_renderer_tier(class.renderer.as_deref());
        // The tier the class's live tokens are counted under, by the one rule
        // their inserts and consumes read (`resolve_mnft_token_tier`): the
        // class row's, or `Unknown` while the class has no row (a token
        // created before its class, earlier in the class's creating
        // transaction or while its cell was unreadable); when the class's
        // row takes another tier, its live tokens move with it, as at a
        // renderer change (lane "protocol drift", S, round 2, R11). The bulk
        // sync's `ObjectOwner::insert_mnft_class` alike.
        let counted_tier = self.resolve_mnft_token_tier(&class.class_id, state)?;
        let entry = ObjectEntry {
            unread: None,
            standard: ObjectStandard::MnftClass,
            collection_id: Some(class.issuer_id.clone()),
            token_id: None,
            owner_lock_hash: Some(class.owner_lock_hash.clone()),
            name: class.name.clone(),
            description: class.description.clone(),
            is_live: true,
            created_at_block: existing
                .as_ref()
                .map(|e| e.created_at_block)
                .unwrap_or(block_number),
            created_at_tx: existing
                .as_ref()
                .map(|e| e.created_at_tx.clone())
                .unwrap_or_else(|| tx_hash.to_vec()),
            extra: ObjectExtra::MnftClass {
                description: class.description.clone(),
                renderer: class.renderer.clone(),
                total: class.total,
                issued: class.issued,
                configure: class.configure,
                composition_tier: new_tier,
            },
        };
        batch.put_mnft(&class.class_id, &entry);
        state.put_token(&class.class_id, entry);

        // Create/update object collection aggregate
        let mut agg = state
            .get_collection_aggregate(self.store.as_ref(), &class.class_id)?
            .unwrap_or_default();
        agg.name = class.name.clone();
        agg.standard = ObjectStandard::MnftClass;
        // The class's tier changed (a renderer change, or its first row):
        // shift all live tokens from the tier they were counted under to it.
        if counted_tier != new_tier && agg.live_count > 0 {
            let count = agg.live_count;
            Self::adjust_collection_tier_count(
                &class.class_id,
                &mut agg,
                counted_tier,
                -count,
                "mnft class tier changed (old)",
            )?;
            Self::adjust_collection_tier_count(
                &class.class_id,
                &mut agg,
                new_tier,
                count,
                "mnft class tier changed (new)",
            )?;
        }
        state.put_collection_aggregate(&class.class_id, agg, batch);
        self.put_mnft_outpoint_row(
            MnftOutpointKind::Class,
            &class.class_id,
            tx_hash,
            output_index,
            batch,
        )
    }

    /// Write one mNFT outpoint reverse-index row (`outpoint -> class id` or
    /// `outpoint -> token id` in `CF_STATS_MNFT`) in the writing block's
    /// scope.
    ///
    /// Same contract as the Spore/identity `put_object_outpoint_rows`: the
    /// block journal records the row's previous value, so a rolled-back mint
    /// or transfer takes its row with it instead of leaving an orphan row
    /// pointing at a transaction that no longer exists (the item's lifecycle
    /// feed would 500 on it).
    fn put_mnft_outpoint_row(
        &self,
        kind: MnftOutpointKind,
        id: &[u8],
        tx_hash: &[u8],
        output_index: i16,
        batch: &mut StoreBatch,
    ) -> Result<()> {
        match kind {
            MnftOutpointKind::Class => batch.put_mnft_class_outpoint(tx_hash, output_index, id),
            MnftOutpointKind::Token => batch.put_mnft_token_outpoint(tx_hash, output_index, id),
        }
        Ok(())
    }

    pub fn get_mnft_class_id_by_outpoint(
        &self,
        tx_hash: &[u8],
        output_index: i16,
    ) -> Result<Option<Vec<u8>>> {
        self.store
            .get_mnft_class_id_by_outpoint(tx_hash, output_index)
    }

    pub(crate) fn insert_mnft_token_with_state(
        &self,
        token: &ParsedMnftToken,
        tx_hash: &[u8],
        output_index: i16,
        block_number: i64,
        timestamp_ms: i64,
        batch: &mut StoreBatch,
        state: &mut MnftBatchState,
    ) -> Result<()> {
        let existing = state.get_token(self.store.as_ref(), &token.token_id)?;
        let was_live = existing.as_ref().is_some_and(|entry| entry.is_live);
        let consumed_in_same_tx = state
            .tokens_consumed_in_tx
            .contains(&(token.token_id.clone(), tx_hash.to_vec()));
        let old_owner = if was_live {
            existing
                .as_ref()
                .and_then(|entry| entry.owner_lock_hash.clone())
        } else {
            None
        };
        let entry = ObjectEntry {
            unread: None,
            standard: ObjectStandard::MnftToken,
            collection_id: Some(token.class_id.clone()),
            token_id: Some(token.token_id.clone()),
            owner_lock_hash: Some(token.owner_lock_hash.clone()),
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
            extra: ObjectExtra::MnftToken {
                token_index: token.token_index,
                characteristic: token.characteristic.clone(),
                configure: token.configure,
                state: token.state,
            },
        };
        batch.put_mnft(&token.token_id, &entry);
        state.put_token(&token.token_id, entry);
        let should_upsert_collection_index = !existing
            .as_ref()
            .is_some_and(|e| e.is_live && e.collection_id.as_ref() == Some(&token.class_id));
        if should_upsert_collection_index {
            batch.put_mnft_by_collection(&token.class_id, &token.token_id);
        }

        // Resolve storage tier from the parent class
        let token_tier = self.resolve_mnft_token_tier(&token.class_id, state)?;

        // Update collection aggregate if this is a new token
        if existing.is_none() {
            let mut agg = state
                .get_collection_aggregate(self.store.as_ref(), &token.class_id)?
                .unwrap_or_default();
            agg.total_count = agg.total_count.checked_add(1).ok_or_else(|| {
                anyhow::anyhow!(
                    "mnft collection total_count overflow: class_id=0x{}, token_id=0x{}, total_count={}",
                    hex::encode(&token.class_id),
                    hex::encode(&token.token_id),
                    agg.total_count
                )
            })?;
            agg.live_count = agg.live_count.checked_add(1).ok_or_else(|| {
                anyhow::anyhow!(
                    "mnft collection live_count overflow: class_id=0x{}, token_id=0x{}, live_count={}",
                    hex::encode(&token.class_id),
                    hex::encode(&token.token_id),
                    agg.live_count
                )
            })?;
            Self::adjust_collection_tier_count(
                &token.class_id,
                &mut agg,
                token_tier,
                1,
                "insert new mnft token",
            )?;
            self.apply_mnft_owner_transition(
                &token.class_id,
                None,
                Some(token.owner_lock_hash.as_slice()),
                &mut agg,
                batch,
                state,
            )?;
            state.put_collection_aggregate(&token.class_id, agg, batch);
        } else if !was_live {
            let Some(mut agg) =
                state.get_collection_aggregate(self.store.as_ref(), &token.class_id)?
            else {
                bail!(
                    "mnft collection aggregate missing while re-activating token: class_id=0x{}, token_id=0x{}",
                    hex::encode(&token.class_id),
                    hex::encode(&token.token_id)
                );
            };
            agg.live_count = agg.live_count.checked_add(1).ok_or_else(|| {
                anyhow::anyhow!(
                    "mnft collection live_count overflow while re-activating token: class_id=0x{}, token_id=0x{}, live_count={}",
                    hex::encode(&token.class_id),
                    hex::encode(&token.token_id),
                    agg.live_count
                )
            })?;
            Self::adjust_collection_tier_count(
                &token.class_id,
                &mut agg,
                token_tier,
                1,
                "reactivate mnft token",
            )?;
            self.apply_mnft_owner_transition(
                &token.class_id,
                None,
                Some(token.owner_lock_hash.as_slice()),
                &mut agg,
                batch,
                state,
            )?;
            state.put_collection_aggregate(&token.class_id, agg, batch);
            // A token created again by the transaction that consumed it is a
            // transfer, as the bulk sync counts it
            // (`ObjectOwner::insert_mnft_token`, `if consumed_in_same_tx`). A
            // transaction's inputs are consumed before its outputs are
            // inserted, so a token moved by one transaction lands in this
            // branch, never in the still-live one below: its transfer was
            // never counted while only that one counted (lane "rvom
            // harvest", K1).
            if consumed_in_same_tx {
                self.count_mnft_hourly_transfer(token, block_number, timestamp_ms, state)?;
            }
        } else {
            if old_owner.is_none() {
                bail!(
                    "mnft live token missing owner_lock_hash during transfer: class_id=0x{}, token_id=0x{}",
                    hex::encode(&token.class_id),
                    hex::encode(&token.token_id)
                );
            }
            let Some(mut agg) =
                state.get_collection_aggregate(self.store.as_ref(), &token.class_id)?
            else {
                bail!(
                    "mnft collection aggregate missing while transferring token: class_id=0x{}, token_id=0x{}",
                    hex::encode(&token.class_id),
                    hex::encode(&token.token_id)
                );
            };
            self.apply_mnft_owner_transition(
                &token.class_id,
                old_owner.as_deref(),
                Some(token.owner_lock_hash.as_slice()),
                &mut agg,
                batch,
                state,
            )?;
            state.put_collection_aggregate(&token.class_id, agg, batch);

            // Re-insert (transfer) — increment hourly bucket for 24h tracking
            self.count_mnft_hourly_transfer(token, block_number, timestamp_ms, state)?;
        }
        self.put_mnft_outpoint_row(
            MnftOutpointKind::Token,
            &token.token_id,
            tx_hash,
            output_index,
            batch,
        )
    }

    /// One hourly transfer of `token`'s class in the hour of `timestamp_ms`,
    /// journaled in the block's scope. Domain store (`stats_mnft`).
    fn count_mnft_hourly_transfer(
        &self,
        token: &ParsedMnftToken,
        block_number: i64,
        timestamp_ms: i64,
        state: &mut MnftBatchState,
    ) -> Result<()> {
        let hour_bucket = ckbadger_common::stats_bucket::stats_hour_index(timestamp_ms)?;
        let key = ckbadger_store::keys::encode_object_hourly_key(&token.class_id, hour_bucket);
        state
            .stats
            .mutate_hourly(self.store.as_ref(), block_number, &key, 1, &|| {
                format!(
                    "object_hourly class_id=0x{} hour_bucket={} block={} token_id=0x{}",
                    hex::encode(&token.class_id),
                    hour_bucket,
                    block_number,
                    hex::encode(&token.token_id)
                )
            })
    }

    /// The row of an m-NFT issuer, class or token when it is frozen (store
    /// layout 15: it carries the unread mark), else `None`.
    pub(crate) fn frozen_mnft_row(
        &self,
        id: &[u8],
        state: &mut MnftBatchState,
    ) -> Result<Option<ObjectEntry>> {
        Ok(state
            .get_token(self.store.as_ref(), id)?
            .filter(|entry| entry.unread.is_some()))
    }

    /// The late consume of a frozen m-NFT issuer, class or token read again
    /// (store layout 15, the way back): the ordinary consume of its row, a
    /// token's class unread count back where its freeze counted it. Nothing
    /// when the row is not frozen. Without a consumed side of the item (the
    /// frozen state, `protocol_cell::reads_back_with_consumed_side`, or a
    /// readable cell of it the transaction consumes), the record that this
    /// transaction consumed the token (which makes its insert a move) is
    /// taken back; with one it stays, also where a grouped token's input
    /// deferred its consume to this one. The item dailies' debit is
    /// `batch::consumed_item_dailies`'s.
    pub(crate) fn late_consume_frozen_mnft(
        &self,
        id: &[u8],
        with_consumed_side: bool,
        block_number: i64,
        tx_hash: &[u8],
        batch: &mut StoreBatch,
        state: &mut MnftBatchState,
    ) -> Result<()> {
        let Some(entry) = self.frozen_mnft_row(id, state)? else {
            return Ok(());
        };
        match entry.standard {
            ObjectStandard::MnftToken => {
                let class =
                    self.consume_mnft_token_with_state(id, block_number, tx_hash, batch, state)?;
                if !with_consumed_side {
                    state
                        .tokens_consumed_in_tx
                        .remove(&(id.to_vec(), tx_hash.to_vec()));
                }
                if let Some(class) = class {
                    if let Some(mut agg) =
                        state.get_collection_aggregate(self.store.as_ref(), &class)?
                    {
                        agg.unread_count = super::checked_unread_dec(agg.unread_count, id)?;
                        state.put_collection_aggregate(&class, agg, batch);
                    }
                }
            }
            standard @ (ObjectStandard::MnftIssuer | ObjectStandard::MnftClass) => {
                if !self.consume_mnft_issuer_or_class(
                    id,
                    standard,
                    block_number,
                    tx_hash,
                    batch,
                    state,
                )? {
                    anyhow::bail!(
                        "a frozen m-NFT row vanished at its late consume: 0x{}",
                        hex::encode(id)
                    );
                }
            }
            other => anyhow::bail!(
                "an m-NFT row of the {other:?} standard: 0x{}",
                hex::encode(id)
            ),
        }
        Ok(())
    }

    /// Freeze an m-NFT issuer, class or token (the freeze rule,
    /// `protocol_cell::freezes`): its row gets the unread mark; a token's
    /// class aggregate, where one exists, counts it unread; nothing else
    /// changes.
    pub(crate) fn freeze_mnft(
        &self,
        id: &[u8],
        mark: ckbadger_store::UnreadMark,
        batch: &mut StoreBatch,
        state: &mut MnftBatchState,
    ) -> Result<()> {
        let mut entry = state.get_token(self.store.as_ref(), id)?.ok_or_else(|| {
            anyhow::anyhow!(
                "frozen m-NFT item 0x{} has no row: block={} tx_index={}",
                hex::encode(id),
                mark.block_number,
                mark.tx_index
            )
        })?;
        let (mark, first) = ckbadger_store::UnreadMark::after_freeze(entry.unread, mark)?;
        entry.unread = Some(mark);
        let class = (entry.standard == ObjectStandard::MnftToken && first)
            .then(|| entry.collection_id.clone())
            .flatten();
        batch.put_mnft(id, &entry);
        state.put_token(id, entry);
        if let Some(class) = class {
            if let Some(mut agg) = state.get_collection_aggregate(self.store.as_ref(), &class)? {
                agg.unread_count = super::checked_unread_inc(agg.unread_count, id)?;
                state.put_collection_aggregate(&class, agg, batch);
            }
        }
        Ok(())
    }

    /// The consumption of an m-NFT issuer or class cell its creation read as
    /// one (re-sync round C, rule 5): its entry is no longer live and has no
    /// owner, the bulk sync's `ObjectOwner::consume_mnft_issuer` /
    /// `consume_mnft_class`; an update then writes it again from the
    /// transaction's output. Domain store (`mnft_data`), journaled in the
    /// block's scope.
    ///
    /// `Ok(false)` when the id has no entry: its caller, which found no
    /// unindexed-protocol marker either, names the out point (a readable
    /// cell's creation writes the entry, an unreadable one's the marker). The
    /// entry must be of `standard`: ids are 20 (issuer), 24 (class) and 28 or
    /// more (token) bytes, so no id names two standards, and that check is the
    /// store contradicting itself.
    ///
    /// An issuer's entry that is already not live is a chain shape, as a
    /// class's (store layout 15, lane "protocol drift", S): what the issuer
    /// contract's source says below holds for the binaries read, and the
    /// issuer type is referenced by a Type ID whose code cell's lock is a
    /// multisig (read on both networks' nodes 2026-12-06), so the next binary
    /// may admit two live cells of one issuer id; the protocol-drift plan's
    /// section 0, rule 3, makes no contract's rule an invariant of ours. Its
    /// consume then changes nothing, as a class's.
    ///
    /// What the issuer contract's source says (ckb-nft-scripts v0.1.0, v0.2.0,
    /// v0.3.0, v0.4.0, develop): its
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
    ///
    /// A class's need not be live even by the source read: one class id can
    /// have two live cells, by two
    /// routes in ckb-nft-scripts (re-sync round C, round 2, R1):
    /// - (a) one transaction creates the class id under the class's `type`
    ///   reference and again under its binary by a data hash type (both are
    ///   the m-NFT class here, by the registry's pairs): from v0.2.0 the class
    ///   contract counts a creation's outputs by its OWN code hash and hash
    ///   type (`check_class_type`: `type_.code_hash().as_slice() ==
    ///   class_type.code_hash().as_slice() && type_.hash_type().as_slice() ==
    ///   class_type.hash_type().as_slice()`), so each group sees one output
    ///   against the issuer's one `class_count` increment (v0.2.0, v0.3.0,
    ///   v0.4.0, develop). v0.1.0 counts class cells by their type args alone
    ///   (`check_class_args`: `type_args.len() == CLASS_TYPE_ARGS_LEN &&
    ///   type_args[0..ISSUER_TYPE_ARGS_LEN] == class_args[0..ISSUER_TYPE_ARGS_LEN]`),
    ///   counts both outputs against the increment and refuses it
    ///   (`ClassCellsCountError`);
    /// - (b) every version (v0.1.0 to develop): `check_issuer_id` matches any
    ///   input whose type script HASH starts with the class args' 20 bytes
    ///   (`type_hash[0..ISSUER_TYPE_ARGS_LEN] ==
    ///   class_args[0..ISSUER_TYPE_ARGS_LEN]`, through
    ///   `count_cells_by_type_hash` and `load_cell_data_by_type_hash`), so an
    ///   "issuer" under anyone's own type script can raise its `class_count`
    ///   from 0 to 1, be set back to 0 and raise it again: two class cells
    ///   under the one `type` class script with the same 24 bytes.
    ///
    /// The id keeps ONE row; consuming it while it is not live changes
    /// nothing, on both paths: not live, no owner.
    pub(crate) fn consume_mnft_issuer_or_class(
        &self,
        id: &[u8],
        standard: ObjectStandard,
        block_number: i64,
        tx_hash: &[u8],
        batch: &mut StoreBatch,
        state: &mut MnftBatchState,
    ) -> Result<bool> {
        let Some(mut entry) = state.get_token(self.store.as_ref(), id)? else {
            return Ok(false);
        };
        if entry.standard != standard {
            bail!(
                "consume_mnft_issuer_or_class expected a {standard:?} entry, found {:?}: id=0x{}, block={}, tx=0x{}",
                entry.standard,
                hex::encode(id),
                block_number,
                hex::encode(tx_hash)
            );
        }
        entry.is_live = false;
        entry.owner_lock_hash = None;
        batch.put_mnft(id, &entry);
        state.put_token(id, entry);
        Ok(true)
    }

    /// The consumption of an m-NFT token cell its creation read as one.
    ///
    /// One token id can have two live cells (re-sync round C, round 2, R1),
    /// by two routes in ckb-nft-scripts:
    /// - (a) one transaction issues token `n` under the token's `type`
    ///   reference and again under its binary by a data hash type (both are
    ///   the m-NFT token here, by the registry's pairs): from v0.2.0 the
    ///   token contract counts a creation's outputs by its OWN code hash and
    ///   hash type (`check_nft_type`: `type_.code_hash() == nft_type.code_hash()
    ///   && type_.hash_type() == nft_type.hash_type()`), so each group sees
    ///   one output against the class's one `issued` increment (v0.2.0,
    ///   v0.3.0, v0.4.0, develop; v0.1.0 counts by type args alone,
    ///   `check_nft_args`, and refuses it);
    /// - (b) two class cells of one class id each issue token `n` in their
    ///   own transaction (every version read, v0.1.0 to develop): the class
    ///   contract's `check_issuer_id` takes any input whose type script HASH
    ///   starts with the class args' 20 bytes, so anyone's own "issuer"
    ///   script can raise its count from 0 twice.
    ///
    /// The id keeps ONE row, as the bulk sync's (`ObjectOwner::consume_mnft_token`):
    /// a creation over a live row rewrites it as a transfer does; consuming a
    /// row that is not live changes nothing of the row or of what the row's
    /// state counts (no owner count, no live or tier count). What the spent
    /// CELL is stays as for every item cell, on both paths, by the cell: the
    /// class's day leaves its capacity (`batch::consumed_item_dailies`), the
    /// transaction is an activity of the class (the class id is returned for
    /// the caller to record, as the bulk sync's
    /// `build_object_collection_activity_rows` records every consumed token
    /// cell), and a token created again by the same transaction counts its
    /// move (`tokens_consumed_in_tx`).
    pub(crate) fn consume_mnft_token_with_state(
        &self,
        token_id: &[u8],
        block_number: i64,
        tx_hash: &[u8],
        batch: &mut StoreBatch,
        state: &mut MnftBatchState,
    ) -> Result<Option<Vec<u8>>> {
        if let Some(mut entry) = state.get_token(self.store.as_ref(), token_id)? {
            if !entry.is_live {
                state
                    .tokens_consumed_in_tx
                    .insert((token_id.to_vec(), tx_hash.to_vec()));
                return Ok(entry.collection_id);
            }
            let collection_id = entry.collection_id.clone();
            let old_owner = entry.owner_lock_hash.clone();
            if old_owner.is_none() {
                bail!(
                    "mnft live token missing owner_lock_hash during consume: token_id=0x{}, block={}, tx=0x{}",
                    hex::encode(token_id),
                    block_number,
                    hex::encode(tx_hash)
                );
            }
            entry.is_live = false;
            entry.owner_lock_hash = None;
            batch.put_mnft(token_id, &entry);
            state.put_token(token_id, entry);
            state
                .tokens_consumed_in_tx
                .insert((token_id.to_vec(), tx_hash.to_vec()));

            // Decrement collection's live_count
            if let Some(ref cid) = collection_id {
                let Some(mut agg) = state.get_collection_aggregate(self.store.as_ref(), cid)?
                else {
                    bail!(
                        "mnft collection aggregate missing: class_id=0x{}, token_id=0x{}, block={}, tx=0x{}",
                        hex::encode(cid),
                        hex::encode(token_id),
                        block_number,
                        hex::encode(tx_hash)
                    );
                };
                if agg.live_count <= 0 {
                    // The class aggregate no longer counts a token its rows
                    // say is live: rebuild-required (Lane B carry-over, like
                    // B-7 F2).
                    return Err(anyhow::Error::new(
                        crate::lifecycle::RebuildRequiredError::new(format!(
                            "mnft collection live_count underflow: class_id=0x{}, token_id=0x{}, current={}, delta=-1, block={}, tx=0x{}",
                            hex::encode(cid),
                            hex::encode(token_id),
                            agg.live_count,
                            block_number,
                            hex::encode(tx_hash)
                        )),
                    ));
                }
                agg.live_count -= 1;
                let token_tier = self.resolve_mnft_token_tier(cid, state)?;
                Self::adjust_collection_tier_count(
                    cid,
                    &mut agg,
                    token_tier,
                    -1,
                    "consume mnft token",
                )?;
                self.apply_mnft_owner_transition(
                    cid,
                    old_owner.as_deref(),
                    None,
                    &mut agg,
                    batch,
                    state,
                )?;
                state.put_collection_aggregate(cid, agg, batch);
            } else {
                bail!(
                    "mnft token missing class_id: token_id=0x{}, block={}, tx=0x{}",
                    hex::encode(token_id),
                    block_number,
                    hex::encode(tx_hash)
                );
            }
            return Ok(collection_id);
        }
        Ok(None)
    }

    pub fn get_mnft_token_id_by_outpoint(
        &self,
        tx_hash: &[u8],
        output_index: i16,
    ) -> Result<Option<Vec<u8>>> {
        self.store
            .get_mnft_token_id_by_outpoint(tx_hash, output_index)
    }

    /// Batch lookup: find token_ids for multiple outpoints.
    pub fn get_mnft_token_ids_by_outpoints_batch(
        &self,
        tx_hashes: &[Vec<u8>],
        output_indices: &[i16],
    ) -> Result<Vec<(Vec<u8>, i16, Vec<u8>)>> {
        let outpoints: Vec<(&[u8], i16)> = tx_hashes
            .iter()
            .zip(output_indices.iter())
            .map(|(hash, idx)| (hash.as_slice(), *idx))
            .collect();
        self.store.get_mnft_token_ids_by_outpoints_batch(&outpoints)
    }

    pub fn update_object_type_index_batch(
        &self,
        changes: &HashMap<Vec<u8>, MnftTypeIndex>,
        batch: &mut StoreBatch,
    ) -> Result<()> {
        for (type_script_hash, index) in changes {
            batch.put_mnft_type_index(type_script_hash, index);
        }
        Ok(())
    }

    /// Per-block object (mNFT / identity) daily capacity/knowledge deltas.
    ///
    /// Every mutation goes through the batch overlay, which records the value
    /// as of the end of the previous block the first time a given block touches
    /// a given key. Its block journal entry is what restores these rows
    /// after a shallow fork.
    pub fn update_object_daily_deltas_batch(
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
                let (collection_id, date_yyyymmdd) = key_parts;
                prefetch_keys
                    .push(keys::encode_object_daily_key(collection_id, *date_yyyymmdd).to_vec());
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
                let (collection_id, date_yyyymmdd) = key_parts;
                let key = keys::encode_object_daily_key(collection_id, *date_yyyymmdd).to_vec();
                let ctx = || {
                    format!(
                        "object_daily collection_id=0x{} date={}",
                        hex::encode(collection_id),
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
    pub(crate) fn update_object_daily_deltas_batch_flat_for_test(
        &self,
        changes: &HashMap<(Vec<u8>, u32), (i128, i128)>,
        batch: &mut StoreBatch,
    ) -> Result<()> {
        let mut by_block = EntityDailyChanges::new();
        for (key, (capacity_delta, knowledge_delta)) in changes {
            by_block.add(1, key.clone(), *capacity_delta, *knowledge_delta)?;
        }
        let mut overlay = EntityStatsOverlay::standalone(self.store())?;
        self.update_object_daily_deltas_batch(&by_block, &mut overlay)?;
        overlay.stage_final(batch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::writer::BatchWriter;
    use ckbadger_store::store::CkbadgerStore;
    use std::sync::Arc;

    /// Run `f` against one batch's writer state, built the way
    /// `write_parsed_batch` builds it: one entity-stats overlay for every
    /// write in the batch, staged at the end.
    fn in_one_batch<R>(
        writer: &BatchWriter,
        batch: &mut StoreBatch,
        f: impl FnOnce(&mut StoreBatch, &mut MnftBatchState) -> Result<R>,
    ) -> Result<R> {
        let entity_stats = SharedEntityStatsOverlay::standalone(writer.store()).unwrap();
        let mut state = writer.new_mnft_batch_state(entity_stats.clone());
        let out = f(batch, &mut state)?;
        entity_stats.stage_final(batch)?;
        Ok(out)
    }

    fn sample_class() -> ParsedMnftClass {
        ParsedMnftClass {
            class_id: vec![0x11; 24],
            type_script_hash: vec![0x21; 32],
            issuer_id: vec![0x31; 20],
            name: Some("Class".to_string()),
            description: None,
            renderer: None,
            total: 0,
            issued: 0,
            configure: 0,
            owner_lock_hash: vec![0x41; 32],
        }
    }

    fn sample_token(token_byte: u8, class_id: Vec<u8>, owner_byte: u8) -> ParsedMnftToken {
        ParsedMnftToken {
            token_id: vec![token_byte; 28],
            type_script_hash: vec![0x22; 32],
            class_id,
            token_index: u32::from(token_byte),
            characteristic: vec![],
            configure: 0,
            state: 0,
            owner_lock_hash: vec![owner_byte; 32],
        }
    }

    #[test]
    fn test_update_object_type_index_and_daily_deltas_batch_and_delete_zero_net() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let store = Arc::new(store);
        let writer = BatchWriter::new(store.clone(), store.clone());

        let type_script_hash = vec![0x11; 32];
        let collection_id = vec![0x22; 24];
        let date = 20260219;

        let mut batch = StoreBatch::new(writer.store());
        let mut index_changes = HashMap::new();
        index_changes.insert(
            type_script_hash.clone(),
            MnftTypeIndex {
                collection_id: collection_id.clone(),
            },
        );
        writer
            .update_object_type_index_batch(&index_changes, &mut batch)
            .unwrap();

        let mut daily_changes = HashMap::new();
        daily_changes.insert((collection_id.clone(), date), (100, 61));
        writer
            .update_object_daily_deltas_batch_flat_for_test(&daily_changes, &mut batch)
            .unwrap();
        batch.commit().unwrap();

        let idx = writer
            .store()
            .get_mnft_type_index(&type_script_hash)
            .unwrap()
            .unwrap();
        assert_eq!(idx.collection_id, collection_id);

        let daily = writer
            .store()
            .get_mnft_daily_delta(&[0x22; 24], date)
            .unwrap()
            .unwrap();
        assert_eq!(daily.owned_capacity_delta, 100);
        assert_eq!(daily.owned_knowledge_delta, 61);

        let mut batch = StoreBatch::new(writer.store());
        let mut daily_changes = HashMap::new();
        daily_changes.insert((collection_id.clone(), date), (-100, -61));
        writer
            .update_object_daily_deltas_batch_flat_for_test(&daily_changes, &mut batch)
            .unwrap();
        batch.commit().unwrap();

        let daily = writer
            .store()
            .get_mnft_daily_delta(&collection_id, date)
            .unwrap();
        assert!(daily.is_none());
    }

    #[test]
    fn test_mnft_outpoint_lookups_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let store = Arc::new(store);
        let writer = BatchWriter::new(store.clone(), store.clone());

        let class = sample_class();
        let token = sample_token(0x12, class.class_id.clone(), 0x42);
        let tx_hash = vec![0x51; 32];

        let mut batch = StoreBatch::new(writer.store());
        in_one_batch(&writer, &mut batch, |batch, state| {
            writer.insert_mnft_class_with_state(&class, &tx_hash, 7, 1, batch, state)?;
            writer.insert_mnft_token_with_state(&token, &tx_hash, 8, 1, 0, batch, state)
        })
        .unwrap();
        batch.commit().unwrap();

        let loaded_class = writer
            .get_mnft_class_id_by_outpoint(&tx_hash, 7)
            .unwrap()
            .unwrap();
        let loaded_token = writer
            .get_mnft_token_id_by_outpoint(&tx_hash, 8)
            .unwrap()
            .unwrap();
        assert_eq!(loaded_class, class.class_id);
        assert_eq!(loaded_token, token.token_id);

        let batch_loaded = writer
            .get_mnft_token_ids_by_outpoints_batch(std::slice::from_ref(&tx_hash), &[8])
            .unwrap();
        assert_eq!(batch_loaded.len(), 1);
        assert_eq!(batch_loaded[0].0, tx_hash);
        assert_eq!(batch_loaded[0].1, 8);

        let collection_ids = writer
            .store()
            .list_mnft_ids_by_collection(&class.class_id, None, 10)
            .unwrap();
        assert_eq!(collection_ids, vec![token.token_id]);
    }

    #[test]
    fn test_insert_mnft_tokens_with_state_accumulates_collection_counts_in_same_batch() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let store = Arc::new(store);
        let writer = BatchWriter::new(store.clone(), store.clone());

        let class = sample_class();
        let token_a = sample_token(0x12, class.class_id.clone(), 0x42);
        let token_b = sample_token(0x13, class.class_id.clone(), 0x43);
        let tx_hash = vec![0x51; 32];

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_mnft_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_mnft_class_with_state(&class, &tx_hash, 7, 1, &mut batch, &mut state)
            .unwrap();
        writer
            .insert_mnft_token_with_state(&token_a, &tx_hash, 8, 1, 0, &mut batch, &mut state)
            .unwrap();
        writer
            .insert_mnft_token_with_state(&token_b, &tx_hash, 9, 1, 0, &mut batch, &mut state)
            .unwrap();
        batch.commit().unwrap();

        let agg = writer
            .store()
            .get_mnft_collection_aggregate(&class.class_id)
            .unwrap()
            .unwrap();
        assert_eq!(agg.total_count, 2);
        assert_eq!(agg.live_count, 2);
        assert_eq!(agg.holders_count, 2);
    }

    #[test]
    fn test_insert_mnft_token_with_state_accumulates_hourly_transfers_in_same_batch() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let store = Arc::new(store);
        let writer = BatchWriter::new(store.clone(), store.clone());

        let class = sample_class();
        let token = sample_token(0x12, class.class_id.clone(), 0x42);
        let tx_hash = vec![0x51; 32];
        let hour_bucket = 3_600_000_i64 / 3_600_000;

        let mut seed = StoreBatch::new(writer.store());
        in_one_batch(&writer, &mut seed, |batch, state| {
            writer.insert_mnft_class_with_state(&class, &tx_hash, 7, 1, batch, state)?;
            writer.insert_mnft_token_with_state(&token, &tx_hash, 8, 1, 0, batch, state)
        })
        .unwrap();
        seed.commit().unwrap();

        let mut batch = StoreBatch::new(writer.store());
        let entity_stats = SharedEntityStatsOverlay::standalone(writer.store()).unwrap();
        let mut state = writer.new_mnft_batch_state(entity_stats.clone());
        let transfer_a = sample_token(0x12, class.class_id.clone(), 0x55);
        let transfer_b = sample_token(0x12, class.class_id.clone(), 0x66);
        writer
            .insert_mnft_token_with_state(
                &transfer_a,
                &tx_hash,
                8,
                2,
                3_600_000,
                &mut batch,
                &mut state,
            )
            .unwrap();
        writer
            .insert_mnft_token_with_state(
                &transfer_b,
                &tx_hash,
                8,
                3,
                3_600_000,
                &mut batch,
                &mut state,
            )
            .unwrap();
        entity_stats.stage_final(&mut batch).unwrap();
        batch.commit().unwrap();

        let key = ckbadger_store::keys::encode_object_hourly_key(&class.class_id, hour_bucket);
        let value = writer.store().get_stats_key(&key).unwrap().unwrap();
        let transfer_count = i64::from_le_bytes(value[..8].try_into().unwrap());
        assert_eq!(transfer_count, 2);
    }

    /// Lane "rvom harvest", K1, by the bulk sync's expression
    /// (`ObjectOwner::insert_mnft_token`, `if consumed_in_same_tx`): a token
    /// whose cell one transaction consumes and creates again counts one
    /// hourly transfer of its class; a token consumed by one transaction and
    /// created by another counts none.
    #[test]
    fn test_a_token_moved_by_one_transaction_is_one_hourly_transfer() {
        let class = sample_class();
        let key = ckbadger_store::keys::encode_object_hourly_key(&class.class_id, 1);
        for (what, recreated_by_the_consuming_tx, expected) in [
            ("moved by one transaction", true, 1i64),
            ("consumed by one transaction, created by another", false, 0),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
            let writer = BatchWriter::new(store.clone(), store.clone());
            let token = sample_token(0x12, class.class_id.clone(), 0x42);
            let mut seed = StoreBatch::new(writer.store());
            in_one_batch(&writer, &mut seed, |batch, state| {
                writer.insert_mnft_class_with_state(&class, &[0x51; 32], 7, 1, batch, state)?;
                writer.insert_mnft_token_with_state(&token, &[0x51; 32], 8, 1, 0, batch, state)
            })
            .unwrap();
            seed.commit().unwrap();

            let consuming_tx = [0x52u8; 32];
            let creating_tx = if recreated_by_the_consuming_tx {
                consuming_tx
            } else {
                [0x53; 32]
            };
            let mut batch = StoreBatch::new(writer.store());
            let stats = SharedEntityStatsOverlay::standalone(writer.store()).unwrap();
            let mut state = writer.new_mnft_batch_state(stats.clone());
            writer
                .consume_mnft_token_with_state(
                    &token.token_id,
                    2,
                    &consuming_tx,
                    &mut batch,
                    &mut state,
                )
                .unwrap();
            writer
                .insert_mnft_token_with_state(
                    &sample_token(0x12, class.class_id.clone(), 0x55),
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
    fn test_insert_mnft_class_with_state_preserves_inflight_collection_counts() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let store = Arc::new(store);
        let writer = BatchWriter::new(store.clone(), store.clone());

        let class = sample_class();
        let token_a = sample_token(0x12, class.class_id.clone(), 0x42);
        let token_b = sample_token(0x13, class.class_id.clone(), 0x43);
        let tx_hash = vec![0x51; 32];

        // Seed class with one token so the DB aggregate starts at 1.
        let mut seed = StoreBatch::new(writer.store());
        let mut seed_state = writer
            .new_mnft_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_mnft_class_with_state(&class, &tx_hash, 7, 1, &mut seed, &mut seed_state)
            .unwrap();
        writer
            .insert_mnft_token_with_state(&token_a, &tx_hash, 8, 1, 0, &mut seed, &mut seed_state)
            .unwrap();
        seed.commit().unwrap();

        // In one uncommitted batch, add a new token then re-write class metadata.
        // Class upsert must not clobber collection counts already updated in this batch.
        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_mnft_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_mnft_token_with_state(&token_b, &tx_hash, 9, 2, 0, &mut batch, &mut state)
            .unwrap();
        writer
            .insert_mnft_class_with_state(&class, &tx_hash, 7, 2, &mut batch, &mut state)
            .unwrap();
        batch.commit().unwrap();

        let agg = writer
            .store()
            .get_mnft_collection_aggregate(&class.class_id)
            .unwrap()
            .unwrap();
        assert_eq!(agg.total_count, 2);
        assert_eq!(agg.live_count, 2);
        assert_eq!(agg.holders_count, 2);
    }

    #[test]
    fn test_get_hourly_transfer_errors_on_invalid_existing_value_length() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let store = Arc::new(store);
        let writer = BatchWriter::new(store.clone(), store.clone());
        let state = writer
            .new_mnft_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());

        let collection_id = vec![0x88; 24];
        let key = ckbadger_store::keys::encode_object_hourly_key(&collection_id, 1);
        let mut seed = StoreBatch::new(writer.store());
        seed.put_stats(&key, &[1, 2, 3, 4]);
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
    fn test_consume_mnft_tokens_with_state_decrements_live_count_in_same_batch() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let store = Arc::new(store);
        let writer = BatchWriter::new(store.clone(), store.clone());

        let class = sample_class();
        let token_a = sample_token(0x12, class.class_id.clone(), 0x42);
        let token_b = sample_token(0x13, class.class_id.clone(), 0x43);
        let tx_hash = vec![0x51; 32];

        let mut seed = StoreBatch::new(writer.store());
        let mut seed_state = writer
            .new_mnft_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_mnft_class_with_state(&class, &tx_hash, 7, 1, &mut seed, &mut seed_state)
            .unwrap();
        writer
            .insert_mnft_token_with_state(&token_a, &tx_hash, 8, 1, 0, &mut seed, &mut seed_state)
            .unwrap();
        writer
            .insert_mnft_token_with_state(&token_b, &tx_hash, 9, 1, 0, &mut seed, &mut seed_state)
            .unwrap();
        seed.commit().unwrap();

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_mnft_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .consume_mnft_token_with_state(&token_a.token_id, 2, &tx_hash, &mut batch, &mut state)
            .unwrap();
        writer
            .consume_mnft_token_with_state(&token_b.token_id, 2, &tx_hash, &mut batch, &mut state)
            .unwrap();
        batch.commit().unwrap();

        let agg = writer
            .store()
            .get_mnft_collection_aggregate(&class.class_id)
            .unwrap()
            .unwrap();
        assert_eq!(agg.total_count, 2);
        assert_eq!(agg.live_count, 0);
        assert_eq!(agg.holders_count, 0);
    }

    /// Finding 13: the mNFT owner-transition and tier-count underflows are
    /// rebuild-required like F2.
    #[test]
    fn owner_and_tier_underflows_are_rebuild_required() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_mnft_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        let (class, old) = (vec![0xb1; 32], vec![0xb2; 32]);
        let check = |err: anyhow::Error, what: &str| {
            assert!(crate::lifecycle::is_rebuild_required(&err), "{err:#}");
            assert!(err.to_string().contains(what), "{what}: {err:#}");
        };

        check(
            writer
                .apply_mnft_owner_transition(
                    &class,
                    Some(&old),
                    None,
                    &mut MnftCollectionAggregate::default(),
                    &mut batch,
                    &mut state,
                )
                .unwrap_err(),
            "mnft owner count underflow",
        );
        state.put_collection_owner_count(&class, &old, 1, &mut batch);
        check(
            writer
                .apply_mnft_owner_transition(
                    &class,
                    Some(&old),
                    None,
                    &mut MnftCollectionAggregate::default(),
                    &mut batch,
                    &mut state,
                )
                .unwrap_err(),
            "mnft collection holders_count underflow",
        );
        check(
            BatchWriter::adjust_collection_tier_count(
                &class,
                &mut MnftCollectionAggregate::default(),
                CompositionTier::PureCkb,
                -1,
                "finding 13",
            )
            .unwrap_err(),
            "mnft collection tier count underflow",
        );
    }

    #[test]
    fn test_consume_mnft_token_errors_on_live_count_underflow() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let store = Arc::new(store);
        let writer = BatchWriter::new(store.clone(), store.clone());

        let class = sample_class();
        let token = sample_token(0x12, class.class_id.clone(), 0x42);
        let tx_hash = vec![0x51; 32];

        let mut batch = StoreBatch::new(writer.store());
        in_one_batch(&writer, &mut batch, |batch, state| {
            writer.insert_mnft_class_with_state(&class, &tx_hash, 7, 1, batch, state)?;
            writer.insert_mnft_token_with_state(&token, &tx_hash, 8, 1, 0, batch, state)
        })
        .unwrap();
        batch.commit().unwrap();

        let mut agg = writer
            .store()
            .get_mnft_collection_aggregate(&class.class_id)
            .unwrap()
            .unwrap();
        agg.live_count = 0;
        let mut batch = StoreBatch::new(writer.store());
        batch.put_mnft_collection_aggregate(&class.class_id, &agg);
        batch.commit().unwrap();

        let mut batch = StoreBatch::new(writer.store());
        let err = in_one_batch(&writer, &mut batch, |batch, state| {
            writer.consume_mnft_token_with_state(&token.token_id, 2, &tx_hash, batch, state)
        })
        .unwrap_err();
        assert!(err.to_string().contains("live_count underflow"));
    }

    /// Lane B carry-over 4(a): the class aggregate no longer counts a live
    /// token: rebuild-required, like the spore cluster underflows.
    #[test]
    fn a_class_live_count_underflow_on_consume_is_rebuild_required() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let class = sample_class();
        let token = sample_token(0x14, class.class_id.clone(), 0x44);
        let tx_hash = vec![0x53; 32];
        let mut batch = StoreBatch::new(writer.store());
        in_one_batch(&writer, &mut batch, |batch, state| {
            writer.insert_mnft_class_with_state(&class, &tx_hash, 7, 1, batch, state)?;
            writer.insert_mnft_token_with_state(&token, &tx_hash, 8, 1, 0, batch, state)
        })
        .unwrap();
        batch.commit().unwrap();
        let mut agg = writer
            .store()
            .get_mnft_collection_aggregate(&class.class_id)
            .unwrap()
            .unwrap();
        agg.live_count = 0;
        let mut batch = StoreBatch::new(writer.store());
        batch.put_mnft_collection_aggregate(&class.class_id, &agg);
        batch.commit().unwrap();

        let mut batch = StoreBatch::new(writer.store());
        let err = in_one_batch(&writer, &mut batch, |batch, state| {
            writer.consume_mnft_token_with_state(&token.token_id, 2, &tx_hash, batch, state)
        })
        .unwrap_err();
        assert!(crate::lifecycle::is_rebuild_required(&err), "{err:#}");
        let text = err.to_string();
        assert!(
            text.contains("mnft collection live_count underflow"),
            "{text}"
        );
        assert!(text.contains(&hex::encode(&class.class_id)), "{text}");
        assert!(text.contains("current=0"), "{text}");
        assert!(text.contains("delta=-1"), "{text}");
        assert!(text.contains(&hex::encode(&token.token_id)), "{text}");
    }

    /// Re-pinned (re-sync round C, round 2, R1; was
    /// `test_consume_mnft_token_errors_on_double_consume`, which pinned the
    /// "mnft token already consumed" stop): one token id can have two live
    /// cells (`consume_mnft_token_with_state` names both routes), so the
    /// consumption of a token whose row is already not live is a chain shape.
    /// It changes nothing: the token's row, the class's row and aggregate and
    /// the holder count are as they were, and the class is still named for
    /// the transaction's activity.
    #[test]
    fn test_consume_mnft_token_whose_row_is_not_live_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let store = Arc::new(store);
        let writer = BatchWriter::new(store.clone(), store.clone());

        let class = sample_class();
        let token = sample_token(0x12, class.class_id.clone(), 0x42);
        let tx_hash = vec![0x51; 32];

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_mnft_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_mnft_class_with_state(&class, &tx_hash, 7, 1, &mut batch, &mut state)
            .unwrap();
        writer
            .insert_mnft_token_with_state(&token, &tx_hash, 8, 1, 0, &mut batch, &mut state)
            .unwrap();
        batch.commit().unwrap();

        let mut batch = StoreBatch::new(writer.store());
        in_one_batch(&writer, &mut batch, |batch, state| {
            writer.consume_mnft_token_with_state(&token.token_id, 2, &tx_hash, batch, state)
        })
        .unwrap();
        batch.commit().unwrap();

        let snapshot = |store: &CkbadgerStore| {
            format!(
                "{:?} | {:?} | {:?} | {}",
                store.get_mnft(&token.token_id).unwrap(),
                store.get_mnft(&class.class_id).unwrap(),
                store
                    .get_mnft_collection_aggregate(&class.class_id)
                    .unwrap(),
                store
                    .get_mnft_collection_owner_count(&class.class_id, &[0x42; 32])
                    .unwrap(),
            )
        };
        let before = snapshot(&store);
        let row = store.get_mnft(&token.token_id).unwrap().unwrap();
        assert!(!row.is_live, "the first consumption made the row not live");
        assert_eq!(row.owner_lock_hash, None);

        let mut batch = StoreBatch::new(writer.store());
        let named = in_one_batch(&writer, &mut batch, |batch, state| {
            writer.consume_mnft_token_with_state(&token.token_id, 3, &tx_hash, batch, state)
        })
        .unwrap();
        batch.commit().unwrap();
        assert_eq!(named, Some(class.class_id.clone()), "the class is named");
        assert_eq!(
            snapshot(&store),
            before,
            "a consumption of a row not live changes nothing"
        );
    }
}
