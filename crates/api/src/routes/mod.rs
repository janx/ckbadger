pub(crate) mod activities;
mod address_holdings;
pub(crate) mod address_pool;
pub(crate) mod address_presence;
mod asset_calendar;
mod asset_feed;
mod asset_genetics;
mod asset_history;
mod asset_protocol;
mod asset_read_feed;
mod asset_summary;
pub mod assets;
mod blocks;
pub(crate) mod cells;
mod collection_context;
mod dao;
mod fiber;
mod forks;
mod graph;
pub(crate) mod hardforks;
mod identities;
mod mempool;
mod network;
mod pipeline;
mod proposal_window;
pub(crate) mod protocol_reads;
pub(crate) mod scripts;
mod search;
mod spore;
pub(crate) mod statistics;
mod token_history;
mod tokens;
mod transactions;
pub(crate) mod tx_lookup;
/// Public so the verifier's own wire types can be kept in step with the
/// endpoint's, and so the export's shape is part of the crate's API surface.
pub mod verify;

use axum::Router;
use std::sync::Arc;

use crate::AppState;

/// Public so tests can hold `/pipeline` to its own bound.
pub use address_holdings::DaoCapacityMemo;
pub use dao::DaoDepositorRanking;
pub use fiber::FiberView;
pub use forks::ForkView;
pub use pipeline::{PipelineCommitmentsCache, PipelinePaysCache, PIPELINE_TIP_WAIT};
pub use proposal_window::ProposalZoneCache;

/// Every `/api/v1` route.
pub fn api_routes() -> Router<Arc<AppState>> {
    store_routes().merge(node_rpc_routes())
}

/// Routes that read a secondary view (domain, append-only, network store or
/// the node's RocksDB): production mounts them behind the store-readiness gate
/// (`crate::api_v1_routes`).
pub fn store_routes() -> Router<Arc<AppState>> {
    Router::new()
        .merge(activities::routes())
        .merge(assets::routes())
        .merge(asset_history::routes())
        .merge(asset_read_feed::routes())
        .merge(asset_genetics::routes())
        .merge(identities::routes())
        .merge(blocks::routes())
        .merge(transactions::routes())
        .merge(cells::routes())
        .merge(address_holdings::routes())
        .merge(statistics::routes())
        .merge(graph::routes())
        .merge(hardforks::routes())
        .merge(search::routes())
        .merge(tokens::routes())
        .merge(dao::routes())
        .merge(fiber::routes())
        .merge(spore::routes())
        .merge(mempool::store_routes())
        .merge(network::routes())
        .merge(pipeline::routes())
        .merge(scripts::routes())
        .merge(protocol_reads::routes())
        .merge(forks::routes())
        .merge(verify::routes())
}

/// Routes that read only the node's RPC and process memory — no secondary
/// view — so they answer while the store-readiness gate is closed.
pub fn node_rpc_routes() -> Router<Arc<AppState>> {
    mempool::node_rpc_routes()
}

mod pool_transactions;

mod transaction_structure;

mod transaction_cells;
