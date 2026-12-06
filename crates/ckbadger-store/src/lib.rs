//! `ckbadger-store` — RocksDB-based embedded storage engine for ckbadger.
//!
//! Replaces PostgreSQL with RocksDB column families for all indexed/derived data.
//! The CKB node's own RocksDB (via `ckb-store-reader`) remains unchanged
//! for raw block/transaction data.
//!
//! # Usage
//!
//! ```no_run
//! use ckbadger_store::CkbadgerStore;
//!
//! // Primary (read-write) — used by indexer
//! let store = CkbadgerStore::open_domain("./data/ckbadger-store").unwrap();
//!
//! // Secondary (read-only) — used by API/TUI
//! let reader = CkbadgerStore::open_domain_secondary(
//!     "./data/ckbadger-store",
//!     "./data/ckbadger-store-secondary",
//! ).unwrap();
//! reader.refresh().unwrap();
//! ```

pub mod batch;
pub mod block_overlay;
pub mod dao_snapshot;
pub mod global_bucket;
pub mod indexer_activity;
pub mod keys;
pub mod network_keys;
pub mod network_types;
pub mod read_view;
pub mod store;
pub mod types;
pub mod unread;

// Domain operation modules (impl blocks on CkbadgerStore)
mod activity_ops;
mod address_ops;
mod background_task_ops;
mod block_ops;
mod cell_ops;
mod cluster_ops;
pub mod code_cells;
mod dao_ops;
pub mod derive_ops;
mod dotbit_ops;
mod dotcell_ops;
mod fiber_ops;
mod identity_ops;
mod layout_ops;
mod mnft_ops;
mod network_ops;
mod object_ops;
mod pointer_ops;
mod proposal_ops;
mod reorg_ops;
mod script_family_ops;
mod script_reference_ops;
mod spore_ops;
mod stats_ops;
mod sync_ops;
mod token_metadata;
mod token_ops;
mod tracker_ops;
mod tx_ops;

/// Convert bytes to lowercase hex string (no `0x` prefix).
pub fn bytes_to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub use activity_ops::{
    ensure_no_cellbase_activity, ResolvedTx, TxActionsPage, LATEST_ACTIVITIES_MAX,
};
pub use batch::{merge_write_batches, BlockScope, StoreBatch};
pub use block_overlay::{
    commit_journaled, commit_journaled_block, decode_journal_value, encode_journal_value,
    BlockOverlay, JournalStats, JournalValue, SharedBlockOverlay,
};
pub use cell_ops::{DataHashIndexPage, DataHashIndexRow};
pub use code_cells::{
    CodeCellLock, CodeCellPlace, CodeIndexRow, FirstCodeCell, LiveCodeCellRow, LiveCodeCellValue,
    CODE_CELL_PLACE_SIZE, LIVE_CODE_CELL_VALUE_FIXED_SIZE,
};
pub use dao_ops::{dao_compensation_for_entry_at, dao_frozen_request_compensation, DaoCellRecord};
pub use global_bucket::{classify_global_bucket, ClassifiedTxActions, GlobalBucket};
pub use identity_ops::decode_identity_data_row;
pub use indexer_activity::{
    runtime_heartbeat_is_silent, IndexerActivity, RUNTIME_HEARTBEAT_INTERVAL,
    RUNTIME_HEARTBEAT_SILENT_AFTER_SECS,
};
pub use keys::ItemById;
#[cfg(any(test, feature = "test-store"))]
pub use layout_ops::earlier_layout_for_test;
pub use layout_ops::{
    domain_creation_order, inspect_domain_store, store_signature, StoreColumnFamilies,
    StoreLayoutMismatch, StoreLayoutState, StoreSignature, DOMAIN_CFS_CREATED_FIRST, STORE_LAYOUT,
    STORE_LAYOUT_CHANGE,
};
pub use network_types::*;
pub use object_ops::CollectionActivityPage;
pub use reorg_ops::{JournalEntry, RollbackResult};
pub use script_reference_ops::{ReferenceCode, ScriptFamilyMembershipIndex, ScriptFamilyUsage};
pub use stats_ops::DaoDayFacts;
pub use store::{
    cf_spec, cf_write_policy, is_append_only_cf_name, known_append_only_secondary_store_paths,
    known_domain_secondary_store_paths, secondary_store_path, BufferTier, CfCompaction,
    CfCompression, CfFlushState, CfSpec, CfStore, CfWritePolicy, CkbadgerStore, FlushStats,
    MemoryProfile, OutsideJournalScope, OutsideWriter, RollbackClass, SecondaryStoreOwner,
    StoreRuntimeConfig, ALL_CFS, BATCH_LOOP_ONLY_CFS, CF_SPECS, FINALIZE_WRITTEN_CFS,
};
pub use store::{
    APPEND_CFS, CF_ADDR_BALANCE, CF_ADDR_FIBER_CHANNELS, CF_ADDR_PREFIX_STATS,
    CF_ADDR_TOKENS_BY_BALANCE, CF_ADDR_TXS, CF_ADDR_TXS_BY_PREFIX, CF_BIT_CELL_BY_ACCOUNT,
    CF_BLOCK_HASH_INDEX, CF_BLOCK_HEADERS, CF_CELLS, CF_CELL_BY_DATA_HASH, CF_CELL_BY_LOCK,
    CF_CELL_BY_LOCK_CODE, CF_CELL_BY_TYPE, CF_CELL_BY_TYPE_CODE, CF_CELL_DIST_COHORT_BY_MONTH,
    CF_CLUSTER_AGG, CF_COLLECTION_ACTIVITY_DAILY, CF_CONSUMED_CELLS, CF_DAO_BY_BLOCK,
    CF_DAO_BY_LOCK_BLOCK, CF_DAO_BY_STATUS_BLOCK, CF_DAO_BY_WITHDRAW_TX, CF_DAO_DEPOSITS,
    CF_DAO_LIVE_AGG, CF_DOTCELL_NAME_BY_OWNER, CF_DOTCELL_RING, CF_FIBER_CHANNELS,
    CF_FIBER_CHANNEL_BY_COMMITMENT, CF_HODL_CAPACITY_BY_DATE, CF_IDENTITY_AGG,
    CF_IDENTITY_COLLECTION_ACTIVITIES, CF_IDENTITY_DATA, CF_LIVE_CELLS, CF_LIVE_CODE_CELLS_BY_TYPE,
    CF_LOCK_SCRIPTS, CF_MNFT_BY_COLLECTION, CF_MNFT_COLLECTION_AGG, CF_MNFT_DATA, CF_NET_CRAWL,
    CF_NET_NODES, CF_NET_STATS, CF_OBJECT_COLLECTION_ACTIVITIES,
    CF_OBJECT_COLLECTION_ACTIVITY_COUNT, CF_OBJECT_OUTPOINTS, CF_OBJECT_OUTPOINT_BY_ID,
    CF_PENDING_PROPOSALS, CF_REORG_EVENTS, CF_REORG_UNDO_LOG_BY_BLOCK, CF_SCRIPT_FAMILIES,
    CF_SCRIPT_FAMILY_BY_NAME, CF_SCRIPT_INFO, CF_SCRIPT_REFERENCE_INFO,
    CF_SCRIPT_REFERENCE_TO_VERSION, CF_SCRIPT_VERSIONS, CF_SCRIPT_VERSIONS_BY_FAMILY,
    CF_SCRIPT_VERSIONS_BY_LABEL, CF_SPORE_BY_CLUSTER, CF_SPORE_DATA, CF_STATS_CHAIN, CF_STATS_DAO,
    CF_STATS_HODL, CF_STATS_MNFT, CF_STATS_SCRIPT, CF_STATS_SPORE, CF_STATS_TOKEN, CF_SYNC_META,
    CF_TOKENS, CF_TOKEN_HOLDERS, CF_TOKEN_HOLDERS_BY_BALANCE, CF_TOKEN_LABELS, CF_TX_ACTIONS,
    CF_TX_ACTIONS_BY_BUCKET, CF_TX_GROUP_CYCLES, CF_TX_HASH_MAP, CF_TX_INDEX, DOMAIN_CFS,
    NETWORK_CFS,
};
pub use sync_ops::HeartbeatTick;
pub use token_ops::token_live_cells_from_daily;
pub use tx_ops::TxCyclesWrite;
pub use types::*;
pub use unread::{
    NeverAnItem, UnreadMark, UnreadableProtocolMarker, UnreadableProtocolOutpoint,
    UNREADABLE_PROTOCOL_MARKER_LEN,
};
