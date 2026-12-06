#![allow(clippy::type_complexity)]
#![allow(clippy::too_many_arguments)]
#![allow(clippy::manual_is_multiple_of)]

use std::sync::Arc;

use anyhow::Result;

use ckbadger_store::CkbadgerStore;

use crate::cache::CacheInvalidator;

pub use dotcell_detector::{
    dotcell_asset_action, dotcell_name_changes, DotcellNameChange, DotcellRelink,
    DOTCELL_RING_RELINK_ACTION,
};

#[derive(Clone)]
pub struct BatchWriter {
    pub(super) store: Arc<CkbadgerStore>,
    pub(super) append_only_store: Arc<CkbadgerStore>,
    pub(super) cache_invalidator: Option<CacheInvalidator>,
}

/// Whether a rollback entry point may proceed on a store that has no
/// entity-stats coverage contract yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContractRequirement {
    /// Live reorg: startup already refused any non-fresh store without a
    /// contract, so its absence here is an invariant violation.
    Required,
    /// Startup / batch cleanup: a genuinely fresh store has not written its
    /// first contract yet, and has no entity rows to protect either.
    OptionalOnFreshStore,
}

/// A derived count the chain cannot take below zero went below zero: the
/// stored aggregate no longer matches the chain, so the sync stops
/// rebuild-required (the F1 policy; B-6, F2 and their siblings, finding 13).
pub(crate) fn aggregate_underflow(diagnosis: String) -> anyhow::Error {
    anyhow::Error::new(crate::lifecycle::RebuildRequiredError::new(diagnosis))
}

/// One more unread item in a collection aggregate's `unread_count` (store
/// layout 15): moved at a freeze only, so an overflow is the store
/// contradicting itself.
pub(crate) fn checked_unread_inc(current: i64, id: &[u8]) -> Result<i64> {
    current.checked_add(1).ok_or_else(|| {
        aggregate_out_of_range(format!(
            "unread_count overflow: item=0x{}, current={current}",
            hex::encode(id)
        ))
    })
}

/// One unread item fewer in a collection aggregate's `unread_count` (store
/// layout 15): moved at a re-read only, of an item whose freeze counted it,
/// so a count already at zero is the store contradicting itself.
pub(crate) fn checked_unread_dec(current: i64, id: &[u8]) -> Result<i64> {
    if current <= 0 {
        return Err(aggregate_underflow(format!(
            "unread_count underflow at a re-read: item=0x{}, current={current}",
            hex::encode(id)
        )));
    }
    Ok(current - 1)
}

/// A stored aggregate outside the range the chain can produce (a used
/// capacity above its capacity, owned knowledge above owned capacity,
/// cellbase transactions above all transactions): like an underflow, the
/// aggregate no longer matches the chain, so the sync stops rebuild-required
/// (D-4c).
pub(crate) fn aggregate_out_of_range(diagnosis: String) -> anyhow::Error {
    anyhow::Error::new(crate::lifecycle::RebuildRequiredError::new(diagnosis))
}

/// A stored row its reader cannot hold: it does not decode, or it describes
/// a state no sync leaves (a negative or duplicated tracker row, tracker rows
/// without their cursor). Corruption the chain cannot repair, so the sync
/// stops rebuild-required (the F1 policy; finding 12 and its siblings, D-4c);
/// a failed read stays a plain error (the store failed, not the row).
pub(crate) fn corrupt_stored_row(diagnosis: String) -> anyhow::Error {
    anyhow::Error::new(crate::lifecycle::RebuildRequiredError::new(diagnosis))
}

/// What a lost recorded amount is on the LIVE path: a corrupt stored row.
///
/// `error` is what a live reader of a consumed UDT cell answered (the token
/// writer, the activity builder and its detectors). If it is the amount
/// rule's refusal ([`LostUdtAmountAt`](crate::parser::udt::LostUdtAmountAt)),
/// the cell's stored payload is without the amount its creation recorded.
/// The live path reads that payload from the store, so the store was written
/// by another rule than this build's (an older build past its layout stamp,
/// a UDT pair set that grew without a new store layout) or is corrupted: the
/// same at every attempt and after every restart. It becomes
/// [`corrupt_stored_row`], rebuild-required: the writer loop returns at once
/// (no cleanup, no retry), the process exits 78 and the supervisor does not
/// start it again. Any other error passes through as it is.
///
/// Only the live batch calls this. The readers are shared (the activity
/// builder runs on the bulk path and in the API's pool mirror too) and do not
/// decide the class: on the bulk path the same refusal is the running build's
/// own defect and ends the run as a plain error, and the pool mirror records
/// a failed pending transaction.
pub(crate) fn lost_stored_udt_amount(error: anyhow::Error) -> anyhow::Error {
    // A lost token row is the same kind of state, met by the live token
    // writer alone ([`udt::LostTokenRowAt`]): by its reader of consumed
    // cells, or by its own step for a token that moves without its row.
    if error.downcast_ref::<udt::LostTokenRowAt>().is_some() {
        return corrupt_stored_row(format!(
            "a stored UDT cell carries an amount and its token is without the row its first \
             cell with an amount gives it: a row this build wrote, or should have written, is \
             gone (the store is corrupted, or this build has a defect; an older build's store \
             is refused at start by its layout): {error:#}"
        ));
    }
    if error
        .downcast_ref::<crate::parser::udt::LostUdtAmountAt>()
        .is_none()
    {
        return error;
    }
    corrupt_stored_row(format!(
        "a stored UDT cell is without the amount recorded when it was created (the store was \
         written by a build with another amount rule or UDT pair set, or is corrupted): \
         {error:#}"
    ))
}

impl BatchWriter {
    /// Refuse any rollback that reaches below the journal coverage floor.
    ///
    /// Every `Journal`-class row is restored only by the block journal, which
    /// is pruned behind that floor. Rolling back past it would remove the
    /// blocks' headers, transactions and activity rows while every journaled
    /// row kept their effects, so the re-sync would apply them a second time.
    /// (The rollback core refuses such a target too; this check raises the
    /// rebuild-required error and requires the contract on a live reorg.)
    pub(crate) fn ensure_rollback_within_entity_stats_coverage(
        &self,
        rollback_target: i64,
        requirement: ContractRequirement,
        context: &str,
    ) -> Result<()> {
        let contract = match (self.store.get_entity_stats_undo_contract()?, requirement) {
            (Some(contract), _) => contract,
            (None, ContractRequirement::OptionalOnFreshStore) => return Ok(()),
            (None, ContractRequirement::Required) => {
                return Err(anyhow::Error::new(
                    crate::lifecycle::RebuildRequiredError::new(format!(
                        "{context} {rollback_target}: chain store has no entity stats undo \
                         contract, so nothing states how far its entity daily/hourly stats can \
                         be rolled back"
                    )),
                ));
            }
        };
        if rollback_target < contract.coverage_floor_block {
            return Err(anyhow::Error::new(
                crate::lifecycle::RebuildRequiredError::new(format!(
                    "journal coverage floor {} is above {context} {}; the block journal cannot \
                     restore the store that far back, and continuing would leave journaled rows \
                     counted twice after re-sync (contract version {}, floor last advanced at \
                     block {})",
                    contract.coverage_floor_block,
                    rollback_target,
                    contract.version,
                    contract.updated_at_block
                )),
            ));
        }
        Ok(())
    }
}

impl BatchWriter {
    pub fn new(store: Arc<CkbadgerStore>, append_only_store: Arc<CkbadgerStore>) -> Self {
        Self {
            store,
            append_only_store,
            cache_invalidator: None,
        }
    }

    pub fn with_cache(
        store: Arc<CkbadgerStore>,
        append_only_store: Arc<CkbadgerStore>,
        cache_invalidator: CacheInvalidator,
    ) -> Self {
        Self {
            store,
            append_only_store,
            cache_invalidator: Some(cache_invalidator),
        }
    }

    pub fn cache_invalidator(&self) -> Option<&CacheInvalidator> {
        self.cache_invalidator.as_ref()
    }

    pub fn store(&self) -> &Arc<CkbadgerStore> {
        &self.store
    }

    pub fn append_only_store(&self) -> &CkbadgerStore {
        &self.append_only_store
    }
}

/// Guard of the two did:ckb writers (live `insert_did_ckb_cell`, bulk
/// `ObjectOwner::insert_did`): the id they are handed is a did:ckb item's,
/// by the one decision (`DidCkbParser::is_item_id`: 20 to 32 bytes, the type
/// args verbatim; real cells carry 32 bytes, 390 of 421 live testnet cells,
/// or 20, the remaining 31).
///
/// No chain data reaches the error. A cell under the did:ckb type script
/// whose type args are no id is classified an ordinary cell by that same
/// rule on both sync paths, before any writer (lane "rvom harvest", P2d:
/// both paths stopped here at such a cell when its type args were wider
/// than 32 bytes, the bulk sync before here when they were empty, and a cell
/// of type args wider than 32 bytes is one the contract's saved source lets
/// anyone mint; that the deployed binary is that source is not established,
/// `parser::did_ckb`'s module doc says what is known and how). What
/// reaches it is a caller that hands a writer a did:ckb item it built without
/// asking the rule: an indexer bug, stopped before any write with the cell's
/// place, rather than an id that collapses identities onto one key (empty),
/// that no item route can ask for (longer than 32 bytes), or that the two
/// sync paths would not agree on.
pub(crate) fn ensure_did_ckb_item_id(
    item_id: &[u8],
    tx_hash: &[u8],
    output_index: i16,
) -> anyhow::Result<()> {
    use crate::parser::DidCkbParser;
    if !DidCkbParser::is_item_id(item_id) {
        anyhow::bail!(
            "did:ckb item id width is not indexable: item_id=0x{}, actual_len={}, \
             allowed={}..={}, tx=0x{}, output_index={} (a did:ckb writer was handed a cell the \
             item rule refuses: an indexer bug, no chain data reaches this)",
            hex::encode(item_id),
            item_id.len(),
            DidCkbParser::ITEM_ID_BYTES.start(),
            DidCkbParser::ITEM_ID_BYTES.end(),
            hex::encode(tx_hash),
            output_index
        );
    }
    Ok(())
}

/// Guard for a `.cell` name's id, recorded in the spore-outpoint reverse
/// index (`SPORE_OUTPOINT_BY_ID`), which backs the per-item lifecycle feed
/// (`/assets/identities/*/items/{id}/activities`). (The did:ckb writers have
/// their own guard, [`ensure_did_ckb_item_id`].)
///
/// What cannot be indexed is an id outside `1..=32` bytes: a zero-length id
/// would collapse distinct identities onto one key, and the API caps item
/// ids at 32 bytes (`parse_asset_id_max32`), so a longer id would be indexed
/// but permanently unqueryable. Those fail fast here with locating context
/// rather than reaching the key encoder's process-aborting assert.
pub(crate) fn ensure_outpoint_indexable_item_id(
    item_id: &[u8],
    protocol: &str,
    tx_hash: &[u8],
    output_index: i16,
) -> anyhow::Result<()> {
    if item_id.is_empty() || item_id.len() > ckbadger_store::keys::SPORE_OUTPOINT_BY_ID_MAX_ID_LEN {
        anyhow::bail!(
            "{protocol} item id width is not indexable: item_id=0x{}, actual_len={}, \
             allowed=1..={}, tx=0x{}, output_index={}",
            hex::encode(item_id),
            item_id.len(),
            ckbadger_store::keys::SPORE_OUTPOINT_BY_ID_MAX_ID_LEN,
            hex::encode(tx_hash),
            output_index
        );
    }
    Ok(())
}

pub mod activities;
mod addresses;
pub(crate) mod cell_distribution;
pub(super) mod cells;
pub use cells::CreatedAt;
mod chain;
pub(crate) mod dao;
pub(crate) mod dotbit;
pub(crate) mod dotbit_detector;
pub(crate) mod dotcell;
pub(crate) mod dotcell_detector;
pub mod entity_stats;
pub(crate) mod fiber;
pub(crate) mod fiber_detector;
pub(crate) mod fiber_tx;
pub mod hodl_wave;
mod mnft;
pub(crate) mod object_activity_acc;
pub mod participant_rows;
mod reorg;
pub(crate) mod rgbpp_detector;
mod spore;
pub(crate) mod stablepp_detector;
mod statistics;
mod sync;
pub(crate) mod udt;
pub(crate) mod utxoswap_detector;

pub use crate::sync::DaoConsumedRow;
pub(crate) use addresses::{
    apply_generic_type_code, build_script_reference_rollup_state_with_lineage,
    family_versions_counts, reference_binary, GenericTypeCodes, TypeIdCodeChange, VersionLabels,
};
pub(crate) use cells::is_cross_store_inconsistency;
pub use dao::DaoTransition;
pub(crate) use dao::LiveDaoBatch;
pub use reorg::ReorgResult;
pub use spore::IdentityTransition;
pub(crate) use spore::{
    missing_spore_at_consume, spore_id_of_another_standard, spore_or_cluster_over_the_others_row,
};
pub use statistics::calculate_knowledge_size;
pub(crate) use statistics::DaoSnapshotBoundary;

/// Test support: the block journal a live batch committed (store refactor
/// lane B).
#[cfg(test)]
pub(crate) mod journal_test_support {
    use ckbadger_store::CkbadgerStore;

    /// A header for each of `blocks`, each written in its block's journaled
    /// scope (its `block_hash_index` row is journaled), so a fixture whose
    /// rows are journaled at those blocks can be rolled back
    /// (`CkbadgerStore::rollback_to_block` rolls back the blocks up to the
    /// highest stored header).
    pub(crate) fn journaled_headers(store: &CkbadgerStore, blocks: std::ops::RangeInclusive<i64>) {
        for block in blocks {
            let mut hash = vec![0x4b; 32];
            hash[..8].copy_from_slice(&block.to_be_bytes());
            let header = ckbadger_store::CachedBlockHeader {
                hash,
                timestamp: 1_700_000_000_000 + block * 1_000,
                epoch_number: 0,
                epoch_index: 0,
                epoch_length: 1_800,
                dao: vec![0; 32],
                transactions_count: 1,
                uncles_count: 0,
                proposals_count: 0,
                compact_target: 0,
                miner_lock_hash: None,
                cycles: None,
                chain_time_ms: 1_700_000_000_000 + block * 1_000,
            };
            ckbadger_store::commit_journaled_block(store, block, |batch| {
                batch.put_block_header(block, &header)
            })
            .expect("journaled fixture header");
        }
    }

    /// Every block journal entry of `cf`, as `(block, key, previous value)`,
    /// sorted.
    pub(crate) fn journal_entries(
        store: &CkbadgerStore,
        cf: &str,
    ) -> Vec<(i64, Vec<u8>, Option<Vec<u8>>)> {
        let mut out = Vec::new();
        for item in store.iterator_cf(
            store.cf_reorg_undo_log_by_block(),
            rocksdb::IteratorMode::Start,
        ) {
            let (key, value) = item.expect("iterate the undo log");
            let (block, seq) = ckbadger_store::keys::decode_reorg_undo_log_key(&key);
            if !ckbadger_store::keys::UndoSeqScope::Journal.owns(seq) {
                continue;
            }
            let entry = ckbadger_store::decode_journal_value(&value).expect("decode a journal row");
            if entry.cf == cf {
                out.push((
                    block,
                    entry.key.to_vec(),
                    entry.previous.map(<[u8]>::to_vec),
                ));
            }
        }
        out.sort();
        out
    }
}

#[cfg(test)]
mod writer_module_tests {
    /// No writer module turns a failed pre-image serialization into an absent
    /// row (`bincode::serialize(..).ok()`) in production code.
    #[test]
    fn no_writer_module_drops_a_pre_image_serialization_error() {
        let modules: [(&str, &str); 24] = [
            ("activities.rs", include_str!("writer/activities.rs")),
            ("addresses.rs", include_str!("writer/addresses.rs")),
            (
                "cell_distribution.rs",
                include_str!("writer/cell_distribution.rs"),
            ),
            ("cells.rs", include_str!("writer/cells.rs")),
            ("chain.rs", include_str!("writer/chain.rs")),
            ("dao.rs", include_str!("writer/dao.rs")),
            ("dotbit.rs", include_str!("writer/dotbit.rs")),
            (
                "dotcell_detector.rs",
                include_str!("writer/dotcell_detector.rs"),
            ),
            ("dotcell.rs", include_str!("writer/dotcell.rs")),
            ("entity_stats.rs", include_str!("writer/entity_stats.rs")),
            (
                "fiber_detector.rs",
                include_str!("writer/fiber_detector.rs"),
            ),
            ("fiber.rs", include_str!("writer/fiber.rs")),
            ("hodl_wave.rs", include_str!("writer/hodl_wave.rs")),
            ("mnft.rs", include_str!("writer/mnft.rs")),
            (
                "object_activity_acc.rs",
                include_str!("writer/object_activity_acc.rs"),
            ),
            (
                "participant_rows.rs",
                include_str!("writer/participant_rows.rs"),
            ),
            ("reorg.rs", include_str!("writer/reorg.rs")),
            (
                "rgbpp_detector.rs",
                include_str!("writer/rgbpp_detector.rs"),
            ),
            ("spore.rs", include_str!("writer/spore.rs")),
            (
                "stablepp_detector.rs",
                include_str!("writer/stablepp_detector.rs"),
            ),
            ("statistics.rs", include_str!("writer/statistics.rs")),
            ("sync.rs", include_str!("writer/sync.rs")),
            ("udt.rs", include_str!("writer/udt.rs")),
            (
                "utxoswap_detector.rs",
                include_str!("writer/utxoswap_detector.rs"),
            ),
        ];
        for (name, src) in modules {
            let test_code_starts = src.find("#[cfg(test)]\nmod ").unwrap_or(src.len());
            for (i, line) in src[..test_code_starts].lines().enumerate() {
                assert!(
                    !(line.contains("serialize(") && line.contains(".ok()")),
                    "{name}:{} drops a serialization error: {}",
                    i + 1,
                    line.trim()
                );
            }
        }
    }
}

// Shared read contract: item and collection feeds classify the same persisted action.
