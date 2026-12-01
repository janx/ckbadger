//! S46: Nervos DAO cells the chain has consumed, held to the record each
//! resolves to. Red-first stub (lane D7): registered so its tests compile; it
//! verifies nothing yet.

use super::checks::*;

pub struct DaoConsumedCellsMatchNode;

impl Check for DaoConsumedCellsMatchNode {
    fn name(&self) -> &'static str {
        "dao_consumed_cells_match_node"
    }

    fn description(&self) -> &'static str {
        "Every sampled Nervos DAO cell the chain has consumed resolves to the record that states its phase, deposit block, request and completion as the node does"
    }

    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }

    fn requires_rpc(&self) -> bool {
        true
    }

    fn requires_sampling(&self) -> bool {
        true
    }

    fn run(
        &self,
        _ctx: &CheckContext,
        _progress: &ProgressReporter,
    ) -> anyhow::Result<CheckResult> {
        anyhow::bail!("dao_consumed_cells_match_node verifies nothing yet (red-first stub)")
    }
}
