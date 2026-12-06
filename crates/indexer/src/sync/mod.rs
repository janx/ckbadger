mod adaptive;
mod batch;
pub(crate) mod block_days;
pub(crate) mod bottleneck;
pub(crate) mod bulk_build;
pub(crate) mod dao_helpers;
pub use dao_helpers::DaoConsumedRow;
pub(crate) mod diagnostics;
pub(crate) use diagnostics::ParserCellLookupSnapshot;
mod dob_decode_error;
pub mod dob_decode_worker;
#[cfg(test)]
mod dotcell_real_shapes;
mod helpers;
mod indexer;
mod live_cell_summary;
#[doc(hidden)]
pub mod live_test_support;
mod nft_helpers;
mod pipeline;
mod progress;
mod reorg;
mod shutdown;
mod sync_mode;
pub(crate) mod token_helpers;
pub mod types;
pub(crate) mod undo;
#[cfg(test)]
mod unread_tests;

#[cfg(test)]
pub(crate) use batch::live_protocol_outputs;
#[doc(hidden)]
pub use batch::stage_entity_stats_undo_retention;
#[doc(hidden)]
pub use batch::stage_hourly_retention;
#[doc(hidden)]
pub use batch::ENTITY_STATS_UNDO_RETAIN_BLOCKS;
#[doc(hidden)]
pub use bulk_build::facts::{CellFactsSnapshot, CellSemanticTag, FactsArenaSnapshot};
#[doc(hidden)]
pub use bulk_build::live_cells::{
    LiveCellResolutionSnapshot, ResolvedInputSnapshot, ResolvedTxSnapshot,
};
#[doc(hidden)]
pub use bulk_build::materialize::MaterializationReport;
pub use pipeline::classify_type_script_semantic_tag;

pub use indexer::is_fresh_sync_tip_state;
pub use indexer::Indexer;
pub(crate) use indexer::{decide_startup_sync, StartupSyncDecision};

/// Test hook for the bulk-build completion commit point, which writes the
/// entity-stats coverage contract alongside the bulk-complete status.
#[doc(hidden)]
pub fn persist_bulk_sync_completion_status_for_test(
    store: &ckbadger_store::CkbadgerStore,
    chain_tip: u64,
    handoff_tip: i64,
) -> anyhow::Result<()> {
    indexer::persist_bulk_sync_completion_status(store, chain_tip, handoff_tip)
}

#[doc(hidden)]
pub use indexer::StartupSyncPathSnapshot;
pub use progress::SyncProgress;

#[doc(hidden)]
pub fn build_facts_arena_snapshot_for_test(
    blocks: &[crate::rpc::BlockResponseWithCycles],
) -> anyhow::Result<FactsArenaSnapshot> {
    let interner = bulk_build::interner::IdentityInterner::default();
    let (arena, _) = bulk_build::binary_facts::build_bulk_facts_arena_from_rpc_blocks(
        blocks,
        &interner,
        crate::parser::registry::Network::Mainnet,
    )?;
    Ok(FactsArenaSnapshot::from_facts_arena(&arena))
}

#[doc(hidden)]
pub fn resolve_live_cell_snapshot_for_test(
    blocks: &[crate::rpc::BlockResponseWithCycles],
) -> anyhow::Result<LiveCellResolutionSnapshot> {
    let interner = bulk_build::interner::IdentityInterner::default();
    let (arena, _) = bulk_build::binary_facts::build_bulk_facts_arena_from_rpc_blocks(
        blocks,
        &interner,
        crate::parser::registry::Network::Mainnet,
    )?;
    bulk_build::live_cells::resolve_live_cell_snapshot_for_test(&arena)
}

#[doc(hidden)]
pub fn run_sample_bulk_materialization_for_test() -> anyhow::Result<MaterializationReport> {
    bulk_build::materialize::run_sample_bulk_materialization_for_test()
}

#[doc(hidden)]
pub fn materialize_address_balances_for_test(
    blocks: &[crate::rpc::BlockResponseWithCycles],
) -> anyhow::Result<std::collections::HashMap<Vec<u8>, ckbadger_store::AddressBalance>> {
    bulk_build::owners::address::materialize_address_balances_for_test(blocks)
}

#[doc(hidden)]
pub fn materialize_script_reference_infos_for_test(
    blocks: &[crate::rpc::BlockResponseWithCycles],
) -> anyhow::Result<std::collections::HashMap<(Vec<u8>, u8), ckbadger_store::ScriptReferenceInfo>> {
    bulk_build::owners::script::materialize_script_reference_infos_for_test(blocks)
}

#[doc(hidden)]
pub use bulk_build::owners::dao::DaoStateSnapshot;
#[doc(hidden)]
pub use bulk_build::owners::token::TokenStateSnapshot;

#[doc(hidden)]
pub fn materialize_token_state_for_test(
    blocks: &[crate::rpc::BlockResponseWithCycles],
) -> anyhow::Result<TokenStateSnapshot> {
    bulk_build::owners::token::materialize_token_state_for_test(blocks)
}

#[doc(hidden)]
pub fn materialize_dao_state_for_test(
    blocks: &[crate::rpc::BlockResponseWithCycles],
) -> anyhow::Result<DaoStateSnapshot> {
    bulk_build::owners::dao::materialize_dao_state_for_test(blocks)
}

#[doc(hidden)]
pub use bulk_build::owners::object::ObjectStateSnapshot;
#[doc(hidden)]
pub use bulk_build::{BulkArtifactSnapshot, CoreOwnerStateSnapshot};

#[doc(hidden)]
pub fn materialize_object_state_for_test(
    blocks: &[crate::rpc::BlockResponseWithCycles],
) -> anyhow::Result<ObjectStateSnapshot> {
    bulk_build::owners::object::materialize_object_state_for_test(blocks)
}

#[doc(hidden)]
pub fn materialize_core_owner_state_for_test(
    blocks: &[crate::rpc::BlockResponseWithCycles],
) -> anyhow::Result<CoreOwnerStateSnapshot> {
    bulk_build::materialize_core_owner_state_for_test(blocks)
}

#[doc(hidden)]
pub fn materialize_bulk_artifacts_for_test(
    blocks: &[crate::rpc::BlockResponseWithCycles],
) -> anyhow::Result<BulkArtifactSnapshot> {
    bulk_build::materialize_bulk_artifacts_for_test(blocks)
}

#[doc(hidden)]
pub fn materialize_bulk_artifacts_with_latest_dao_for_test(
    blocks: &[crate::rpc::BlockResponseWithCycles],
) -> anyhow::Result<BulkArtifactSnapshot> {
    bulk_build::materialize_bulk_artifacts_with_latest_dao_for_test(blocks)
}

#[doc(hidden)]
pub fn materialize_bulk_stage_for_test(
    blocks: &[crate::rpc::BlockResponseWithCycles],
    chain_tip: u64,
    bulk_sync_threshold: u64,
) -> anyhow::Result<BulkArtifactSnapshot> {
    bulk_build::materialize_bulk_stage_for_test(blocks, chain_tip, bulk_sync_threshold)
}

#[doc(hidden)]
pub fn materialize_bulk_stage_then_complete_sync_status_for_test(
    blocks: &[crate::rpc::BlockResponseWithCycles],
    chain_tip: u64,
    bulk_sync_threshold: u64,
) -> anyhow::Result<ckbadger_store::SyncStatus> {
    bulk_build::materialize_bulk_stage_then_complete_sync_status_for_test(
        blocks,
        chain_tip,
        bulk_sync_threshold,
    )
}

/// Test hook: bulk-build `blocks` from genesis into the given stores and
/// complete the bulk sync at the last of them, leaving the stores as a
/// restart into live sync finds them (the bulk → live activity parity test).
/// Through the production facts builder, as every bulk test seam: the blocks
/// as the node's molecule blocks, what a bulk sync of them writes (the blocks
/// must be ones a node serves, each block's first transaction its cellbase).
#[doc(hidden)]
pub fn bulk_build_into_stores_for_test(
    domain: &std::sync::Arc<ckbadger_store::CkbadgerStore>,
    append: &std::sync::Arc<ckbadger_store::CkbadgerStore>,
    blocks: &[crate::rpc::BlockResponseWithCycles],
) -> anyhow::Result<()> {
    bulk_build::bulk_build_into_stores_for_test(domain, append, blocks)
}

/// [`bulk_build_into_stores_for_test`] for a store of the network
/// `network` names.
#[doc(hidden)]
pub fn bulk_build_into_stores_on_network_for_test(
    domain: &std::sync::Arc<ckbadger_store::CkbadgerStore>,
    append: &std::sync::Arc<ckbadger_store::CkbadgerStore>,
    blocks: &[crate::rpc::BlockResponseWithCycles],
    network: crate::parser::registry::Network,
) -> anyhow::Result<()> {
    bulk_build::bulk_build_into_stores_on_network_for_test(domain, append, blocks, network)
}

/// [`bulk_build_into_stores_on_network_for_test`] with `batch_blocks` blocks
/// a batch: a batch spanning two UTC+8 days, as a bulk sync's batches do.
#[doc(hidden)]
pub fn bulk_build_into_stores_in_batches_on_network_for_test(
    domain: &std::sync::Arc<ckbadger_store::CkbadgerStore>,
    append: &std::sync::Arc<ckbadger_store::CkbadgerStore>,
    blocks: &[crate::rpc::BlockResponseWithCycles],
    batch_blocks: usize,
    network: crate::parser::registry::Network,
) -> anyhow::Result<()> {
    bulk_build::bulk_build_into_stores_in_batches_on_network_for_test(
        domain,
        append,
        blocks,
        batch_blocks,
        network,
    )
}

/// [`bulk_build_into_stores_for_test`] under the name lane "compatible
/// amount" gave the one seam that ran the production facts builder. Since
/// lane "bulk seams" every seam runs it, and the two are the same.
#[doc(hidden)]
pub fn bulk_build_node_blocks_into_stores_for_test(
    domain: &std::sync::Arc<ckbadger_store::CkbadgerStore>,
    append: &std::sync::Arc<ckbadger_store::CkbadgerStore>,
    blocks: &[crate::rpc::BlockResponseWithCycles],
) -> anyhow::Result<()> {
    bulk_build::bulk_build_into_stores_for_test(domain, append, blocks)
}

#[doc(hidden)]
pub fn simulate_startup_sync_path_for_test(
    blocks: &[crate::rpc::BlockResponseWithCycles],
    chain_tip: u64,
    bulk_sync_threshold: u64,
    sync_tip_block: i64,
    sync_tip_hash: Option<Vec<u8>>,
) -> anyhow::Result<StartupSyncPathSnapshot> {
    indexer::simulate_startup_sync_path_for_test(
        blocks,
        chain_tip,
        bulk_sync_threshold,
        sync_tip_block,
        sync_tip_hash,
    )
}

#[doc(hidden)]
pub fn materialize_bulk_artifacts_from_batches_for_test(
    batches: &[Vec<crate::rpc::BlockResponseWithCycles>],
) -> anyhow::Result<BulkArtifactSnapshot> {
    bulk_build::materialize_bulk_artifacts_from_batches_for_test(batches)
}

/// Convert transactions_count (i32) to usize, failing if negative.
pub(crate) fn checked_tx_count(count: i32, block_number: i64) -> anyhow::Result<usize> {
    usize::try_from(count).map_err(|_| {
        anyhow::anyhow!(
            "negative transactions_count {} at block {}",
            count,
            block_number
        )
    })
}

/// A real mainnet cellbase first witness (block 12,000,000) for test
/// fixtures: block parsing requires every non-genesis cellbase to carry a
/// valid RFC-0022 `CellbaseWitness` (miner lock + message).
#[cfg(test)]
pub(crate) const TEST_CELLBASE_WITNESS: &str = "0x7a0000000c00000055000000490000001000000030000000310000009bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce801140000008211f1b938a107cd53b6302cc752a6fc3965638d210000000000000020302e3131332e3020283832383731613320323032342d30312d303929";
