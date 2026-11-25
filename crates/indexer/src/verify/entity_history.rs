//! Chain-derived expectation for one entity's capacity history.
//!
//! This is the verifier's independent amount oracle. It takes an entity selector and a
//! qualified CKB node, enumerates every input and output that ever touched that
//! entity between genesis and the anchor, and recomputes capacity and occupied
//! capacity from the cells themselves. Day assignment comes from the indexed
//! calendar in the same pinned API export as the values under comparison.
//!
//! Independence is the property that makes it worth anything, so:
//!
//! * it never calls the production writer, parser or `PROTOCOL_REGISTRY` — the
//!   selector plus the chain records fully determine the expectation, which is
//!   why a code hash the registry has never seen produces the same numbers;
//! * amount expectations reuse only shared primitives: `ckb_types` for the script hash,
//!   `ckbadger_common::dao::occupied_capacity_shannons` for the one definition
//!   of occupied capacity;
//! * the indexed calendar is a declared dependency, not an independent clock
//!   oracle. Its structure is validated and its full buckets are retained in
//!   the manifest. This check does not reconstruct or independently verify time;
//! * arithmetic is checked `i128` throughout, compared with zero tolerance.
//!   `--tolerance` belongs to the explorer comparisons and is not inherited
//!   here: one shannon is a failure.
//!
//! The three facets — per-day deltas, running prefix totals, and the current
//! live value — share this one scan. They are diagnostics on the same
//! invariant, so a report says which of them differed and where.

use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use anyhow::{anyhow, Context as _};

use super::checks::{
    Check, CheckContext, CheckResult, CheckTier, EntitySelector, Finding, ProgressReporter,
};
use super::manifest::{EntityCoverage, VerifyManifest};
use super::source::{
    collect_transactions, qualify_source, reverify_anchor, RunBudget, SourceAnchor,
    SourceDeclaration, SourceQualification,
};
use crate::rpc::{CkbRpcClient, IndexerIoType, IndexerSearchKey, IndexerTxRecord, Script};

/// Independent run-wide budget. The original 10k-request allowance could not
/// finish even the first mainnet incident token. Keep enough room for the full
/// default candidate set; exhaustion is still `Inconclusive`, never a pass.
pub const MAX_ENTITIES_PER_RUN: usize = 16;
pub const MAX_HISTORY_RECORDS: usize = 2_000_000;
pub const MAX_RPC_REQUESTS: usize = 1_000_000;
pub const MAX_WALL_SECONDS: u64 = 600;
const PAGE_LIMIT: u32 = 1_000;
const MAX_PAGES: usize = 10_000;

/// The budget one run of the chain-derived checks may spend.
///
/// V3 states the initial values are *not* proven defaults: they are measured
/// per network and raised explicitly. Exposing them is what keeps "the run did
/// not fit" from being answered by narrowing scope until it does — the only
/// other way to finish a large entity, and the one the plan forbids.
#[derive(Debug, Clone, Copy)]
pub struct EntityBudget {
    pub max_records: usize,
    pub max_rpc_requests: usize,
    pub wall_seconds: u64,
}

impl Default for EntityBudget {
    fn default() -> Self {
        Self {
            max_records: MAX_HISTORY_RECORDS,
            max_rpc_requests: MAX_RPC_REQUESTS,
            wall_seconds: MAX_WALL_SECONDS,
        }
    }
}

impl EntityBudget {
    pub fn to_run_budget(self) -> RunBudget {
        RunBudget::new(
            self.max_records,
            self.max_rpc_requests,
            Duration::from_secs(self.wall_seconds),
        )
    }
}

/// Selectors for entities known to have been damaged by the shallow-fork
/// rollback this verification exists to catch. Always in the default candidate
/// set so a regression cannot quietly stop being sampled.
/// By the network's carrier, matched exhaustively (re-sync round E, round 6,
/// M3: a name no network has gave no selector).
fn incident_selectors(network: crate::parser::registry::Network) -> Vec<EntitySelector> {
    use crate::parser::registry::Network;
    let ids: &[&str] = match network {
        Network::Testnet => &["0xd485c2271949c232e3f5d46128336c716f90bcbf3cb278696083689fbbcd407a"],
        Network::Mainnet => &[
            "0x3390b8cb174b5623fd72a2dc5af13ea428ff171573f500b0e796e1f7336bcabe",
            "0x17e3a05e0a33dd00eb601ee4f0115039168930a5ce98c5455e5be456e2ba2de8",
        ],
    };
    ids.iter()
        .map(|id| EntitySelector {
            kind: "token".to_string(),
            id: (*id).to_string(),
        })
        .collect()
}

/// A capacity/occupied pair in shannons.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeltaPair {
    pub capacity: i128,
    pub occupied: i128,
}

impl DeltaPair {
    fn add(&mut self, capacity: i128, occupied: i128) -> anyhow::Result<()> {
        self.capacity = self
            .capacity
            .checked_add(capacity)
            .ok_or_else(|| anyhow!("capacity accumulation overflowed i128"))?;
        self.occupied = self
            .occupied
            .checked_add(occupied)
            .ok_or_else(|| anyhow!("occupied accumulation overflowed i128"))?;
        Ok(())
    }
}

/// Chain-derived amounts grouped by the explicitly recorded indexed calendar.
#[derive(Debug, Clone, Default)]
pub struct TokenHistoryExpectation {
    /// Net change per UTC+8 day.
    pub daily: BTreeMap<u32, DeltaPair>,
    /// Cumulative totals from genesis through each day that has a delta.
    pub prefix: BTreeMap<u32, DeltaPair>,
    /// Live totals at the anchor.
    pub current: DeltaPair,
    pub records: usize,
}

impl TokenHistoryExpectation {
    /// Build the running prefix totals from the daily map.
    ///
    /// Deliberately does **not** set `current`: that comes from the chain's
    /// live cell set, computed on a different pass over the same scan. Deriving
    /// it here would make the Current facet a restatement of the daily one.
    fn build_prefix(&mut self) -> anyhow::Result<()> {
        let mut running = DeltaPair::default();
        self.prefix.clear();
        for (date, delta) in &self.daily {
            running.add(delta.capacity, delta.occupied)?;
            self.prefix.insert(*date, running);
        }
        Ok(())
    }

    /// The prefix total at the last day with activity.
    fn prefix_total(&self) -> DeltaPair {
        self.prefix
            .values()
            .next_back()
            .copied()
            .unwrap_or_default()
    }
}

/// Which of the three diagnostics differed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Facet {
    Daily,
    Prefix,
    Current,
}

impl Facet {
    fn as_str(self) -> &'static str {
        match self {
            Facet::Daily => "daily",
            Facet::Prefix => "prefix",
            Facet::Current => "current",
        }
    }
}

#[derive(Debug, Clone)]
pub struct FacetDifference {
    pub facet: Facet,
    /// `capacity` or `knowledge` (the occupied-capacity component).
    pub component: &'static str,
    pub date: Option<u32>,
    pub expected: i128,
    pub actual: i128,
}

impl FacetDifference {
    fn render(&self) -> String {
        let where_ = match self.date {
            Some(date) => format!("{} {}", self.facet.as_str(), date),
            None => self.facet.as_str().to_string(),
        };
        // Both operands are already in the line, so a difference too wide for
        // i128 says so rather than wrapping into a plausible-looking number.
        let diff = match self.actual.checked_sub(self.expected) {
            Some(diff) => diff.to_string(),
            None => "overflow".to_string(),
        };
        format!(
            "{where_} {}: expected {} but the index has {} (diff {diff})",
            self.component, self.expected, self.actual,
        )
    }
}

// ---------------------------------------------------------------------------
// The typed export, as this crate consumes it.
// ---------------------------------------------------------------------------

/// Mirrors the API's `verify::Anchor`, field for field and type for type.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportAnchor {
    pub block_number: i64,
    pub block_hash: String,
}

impl ExportAnchor {
    /// The chain-side anchor: node heights are unsigned, so a negative
    /// export anchor is refused here rather than reinterpreted.
    pub fn source_anchor(&self) -> anyhow::Result<SourceAnchor> {
        let block_number = u64::try_from(self.block_number).map_err(|_| {
            anyhow!(
                "the typed export pinned anchor block {} ({}), which is not a chain height",
                self.block_number,
                self.block_hash
            )
        })?;
        Ok(SourceAnchor {
            block_number,
            block_hash: self.block_hash.clone(),
        })
    }
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportDailyRow {
    pub date: u32,
    pub capacity_delta: String,
    pub knowledge_delta: String,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedScript {
    pub code_hash: String,
    pub hash_type: String,
    pub args: String,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedEntity {
    pub kind: String,
    pub id: String,
    pub present: Option<bool>,
    pub row_count: Option<u64>,
    /// The entity's identifying script, from the same pinned read as the rows.
    #[serde(default)]
    pub type_script: Option<ExportedScript>,
    pub complete: bool,
    /// The index's own current live totals, as decimal strings.
    #[serde(default)]
    pub current_capacity: Option<String>,
    #[serde(default)]
    pub current_knowledge: Option<String>,
    /// Why the index could not compute them, when it could not.
    #[serde(default)]
    pub current_error: Option<String>,
    pub daily: Vec<ExportDailyRow>,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityStatisticsExport {
    pub anchor: ExportAnchor,
    pub complete: bool,
    pub entities: Vec<ExportedEntity>,
    pub calendar: Option<RecordedCalendar>,
}

/// Exact indexed UTC+8 block-to-day mapping from the export's pinned view.
/// The labels are required wire evidence, never inferred from missing fields.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordedCalendar {
    pub source: String,
    pub independently_verified: bool,
    pub complete: bool,
    pub buckets: Vec<RecordedCalendarBucket>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordedCalendarBucket {
    pub date: u32,
    pub start_block: i64,
    pub end_block: i64,
}

struct ValidatedCalendar<'a> {
    evidence: &'a RecordedCalendar,
    anchor: u64,
}

impl RecordedCalendar {
    fn validate(&self, anchor: u64) -> anyhow::Result<ValidatedCalendar<'_>> {
        if self.source != "indexed_chain_time" || self.independently_verified {
            anyhow::bail!(
                "calendar at anchor {anchor} must declare source=indexed_chain_time and independentlyVerified=false; got source='{}' independentlyVerified={}",
                self.source, self.independently_verified
            );
        }
        let mut next_block = 0u64;
        let mut previous_date = None;
        for (index, bucket) in self.buckets.iter().enumerate() {
            let year = i32::try_from(bucket.date / 10_000)?;
            let month = (bucket.date / 100) % 100;
            let day = bucket.date % 100;
            if !(10_000_000..=99_991_231).contains(&bucket.date)
                || chrono::NaiveDate::from_ymd_opt(year, month, day).is_none()
            {
                anyhow::bail!(
                    "calendar bucket {index} has invalid UTC+8 date {} at anchor {anchor}",
                    bucket.date
                );
            }
            if previous_date.is_some_and(|previous| bucket.date <= previous) {
                anyhow::bail!(
                    "calendar bucket {index} date {} is not strictly increasing at anchor {anchor}",
                    bucket.date
                );
            }
            let start = u64::try_from(bucket.start_block).with_context(|| {
                format!(
                    "calendar bucket {index} has negative startBlock {}",
                    bucket.start_block
                )
            })?;
            let end = u64::try_from(bucket.end_block).with_context(|| {
                format!(
                    "calendar bucket {index} has negative endBlock {}",
                    bucket.end_block
                )
            })?;
            if start != next_block || end < start || end > anchor {
                anyhow::bail!(
                    "calendar bucket {index} range {}..={} does not extend the contiguous prefix at {next_block} within anchor {anchor}",
                    bucket.start_block, bucket.end_block
                );
            }
            next_block = end
                .checked_add(1)
                .ok_or_else(|| anyhow!("calendar block range overflow at {end}"))?;
            previous_date = Some(bucket.date);
        }
        if self.complete
            && self.buckets.last().map(|bucket| bucket.end_block as u64) != Some(anchor)
        {
            anyhow::bail!("complete calendar must cover 0..={anchor}; covered prefix ends before block {next_block}");
        }
        Ok(ValidatedCalendar {
            evidence: self,
            anchor,
        })
    }
}

impl ValidatedCalendar<'_> {
    fn date_for_block(&self, block: u64) -> anyhow::Result<u32> {
        if block > self.anchor {
            anyhow::bail!(
                "record block {block} exceeds calendar anchor {}",
                self.anchor
            );
        }
        let index = self
            .evidence
            .buckets
            .partition_point(|bucket| (bucket.end_block as u64) < block);
        let bucket = self.evidence.buckets.get(index).ok_or_else(|| {
            anyhow!(
                "calendar at anchor {} does not cover record block {block}",
                self.anchor
            )
        })?;
        if (bucket.start_block as u64) > block {
            anyhow::bail!("calendar gap at record block {block}");
        }
        Ok(bucket.date)
    }
}

impl ExportedEntity {
    /// The index's current live totals, as checked `i128`.
    ///
    /// An export that publishes none has nothing to compare on this facet;
    /// substituting the sum of its own daily rows would make the comparison
    /// vacuous, so this is an error the caller reports as uncovered.
    fn current_totals(&self) -> anyhow::Result<(i128, i128)> {
        if let Some(reason) = self.current_error.as_deref() {
            anyhow::bail!(
                "the index could not compute a current value for {}: {reason}",
                self.id
            );
        }
        let parse = |raw: &Option<String>, field: &str| -> anyhow::Result<i128> {
            let raw = raw.as_deref().ok_or_else(|| {
                anyhow!(
                    "the export published no {field} for {}: the current facet cannot be verified",
                    self.id
                )
            })?;
            raw.parse().with_context(|| {
                format!("{field} '{raw}' for {} is not a decimal integer", self.id)
            })
        };
        Ok((
            parse(&self.current_capacity, "currentCapacity")?,
            parse(&self.current_knowledge, "currentKnowledge")?,
        ))
    }

    /// Parse the wire strings into checked `i128`. A value that is not an exact
    /// decimal integer is an error, never a coerced zero.
    fn daily_pairs(&self) -> anyhow::Result<BTreeMap<u32, DeltaPair>> {
        let mut rows = BTreeMap::new();
        for row in &self.daily {
            let capacity: i128 = row.capacity_delta.parse().with_context(|| {
                format!(
                    "capacityDelta '{}' for {} on {} is not a decimal integer",
                    row.capacity_delta, self.id, row.date
                )
            })?;
            let occupied: i128 = row.knowledge_delta.parse().with_context(|| {
                format!(
                    "knowledgeDelta '{}' for {} on {} is not a decimal integer",
                    row.knowledge_delta, self.id, row.date
                )
            })?;
            if rows
                .insert(row.date, DeltaPair { capacity, occupied })
                .is_some()
            {
                anyhow::bail!("export listed {} twice for {}", row.date, self.id);
            }
        }
        Ok(rows)
    }
}

/// What comparing one entity produced.
#[derive(Debug, Clone, Default)]
pub struct HistoryComparison {
    pub differences: Vec<FacetDifference>,
    /// Facets that could not be compared at all, and why. Separate from
    /// `differences`: an uncovered facet is absence of evidence, and must not
    /// be counted as agreement.
    pub uncovered: Vec<String>,
}

/// Compare chain-derived amounts under the indexed calendar against export rows.
///
/// A day assigned non-zero chain amounts by that calendar but omitted by the
/// index is a difference against zero; an extra non-zero row also differs.
/// A genuinely zero net day may legitimately have no row.
pub fn compare_token_history(
    expected: &TokenHistoryExpectation,
    exported: &ExportedEntity,
) -> anyhow::Result<HistoryComparison> {
    let actual_daily = exported.daily_pairs()?;
    let mut differences = Vec::new();

    let mut dates: Vec<u32> = expected.daily.keys().copied().collect();
    dates.extend(actual_daily.keys().copied());
    dates.sort_unstable();
    dates.dedup();

    for date in &dates {
        let want = expected.daily.get(date).copied().unwrap_or_default();
        let got = actual_daily.get(date).copied().unwrap_or_default();
        if want.capacity != got.capacity {
            differences.push(FacetDifference {
                facet: Facet::Daily,
                component: "capacity",
                date: Some(*date),
                expected: want.capacity,
                actual: got.capacity,
            });
        }
        if want.occupied != got.occupied {
            differences.push(FacetDifference {
                facet: Facet::Daily,
                component: "knowledge",
                date: Some(*date),
                expected: want.occupied,
                actual: got.occupied,
            });
        }
    }

    // Prefix totals over the union of dates, so a missing day shifts every
    // later cumulative value and is reported as such.
    let mut running = DeltaPair::default();
    for date in &dates {
        let got = actual_daily.get(date).copied().unwrap_or_default();
        running.add(got.capacity, got.occupied)?;
        let Some(want) = expected.prefix.get(date) else {
            continue;
        };
        if want.capacity != running.capacity {
            differences.push(FacetDifference {
                facet: Facet::Prefix,
                component: "capacity",
                date: Some(*date),
                expected: want.capacity,
                actual: running.capacity,
            });
        }
        if want.occupied != running.occupied {
            differences.push(FacetDifference {
                facet: Facet::Prefix,
                component: "knowledge",
                date: Some(*date),
                expected: want.occupied,
                actual: running.occupied,
            });
        }
    }

    // The Current facet compares the chain's live cell set against the value
    // the *index* reports, not against a restatement of the rows just checked.
    // That is what makes it an independent diagnostic rather than an echo of
    // the daily one.
    //
    // An index that could not compute its own current value has published
    // evidence, not a verdict: the facet goes uncovered while the daily rows
    // above still prove exactly which day is wrong.
    if let Some(reason) = exported.current_error.as_deref() {
        return Ok(HistoryComparison {
            differences,
            uncovered: vec![format!(
                "current facet not compared: the index could not compute a current value ({reason})"
            )],
        });
    }
    let (actual_capacity, actual_knowledge) = exported.current_totals()?;
    if expected.current.capacity != actual_capacity {
        differences.push(FacetDifference {
            facet: Facet::Current,
            component: "capacity",
            date: None,
            expected: expected.current.capacity,
            actual: actual_capacity,
        });
    }
    if expected.current.occupied != actual_knowledge {
        differences.push(FacetDifference {
            facet: Facet::Current,
            component: "knowledge",
            date: None,
            expected: expected.current.occupied,
            actual: actual_knowledge,
        });
    }

    Ok(HistoryComparison {
        differences,
        uncovered: Vec::new(),
    })
}

// ---------------------------------------------------------------------------
// Chain-side collection
// ---------------------------------------------------------------------------

/// Everything one entity's enumeration consumed and could not cover.
#[derive(Debug, Clone)]
pub struct TokenExpectationOutcome {
    pub expectation: TokenHistoryExpectation,
    pub complete: bool,
    pub uncovered: Vec<String>,
}

/// One collector shares chain transactions, the declared indexed calendar and
/// the run-wide allowance across every selected entity. Calendar lookups do not
/// fetch headers or establish independent calendar correctness.
pub(crate) struct Collector<'a> {
    client: &'a CkbRpcClient,
    txs: HashMap<String, crate::rpc::TransactionView>,
    calendar: &'a ValidatedCalendar<'a>,
    budget: &'a mut RunBudget,
}

#[derive(Debug)]
struct HistoryBudgetExhausted(String);

impl std::fmt::Display for HistoryBudgetExhausted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for HistoryBudgetExhausted {}

impl<'a> Collector<'a> {
    fn new(
        client: &'a CkbRpcClient,
        budget: &'a mut RunBudget,
        calendar: &'a ValidatedCalendar<'a>,
    ) -> Self {
        Self {
            client,
            txs: HashMap::new(),
            calendar,
            budget,
        }
    }

    /// Fetch and cache a committed transaction. Missing chain evidence remains
    /// uncovered; it never becomes an output with zero capacity.
    async fn transaction(
        &mut self,
        hash: &str,
    ) -> anyhow::Result<Option<crate::rpc::TransactionView>> {
        if let Some(tx) = self.txs.get(hash) {
            return Ok(Some(tx.clone()));
        }
        if let Some(reason) = self.budget.request_exhausted() {
            return Err(HistoryBudgetExhausted(format!(
                "transaction {hash} not fetched: {reason}"
            ))
            .into());
        }
        self.budget.charge_request();
        let Some(with_status) = self.client.get_transaction(hash).await? else {
            return Ok(None);
        };
        let Some(tx) = with_status.transaction else {
            return Ok(None);
        };
        self.txs.insert(hash.to_string(), tx.clone());
        Ok(Some(tx))
    }
}

/// Exact occupied capacity of one output, in shannons.
///
/// Reuses the single shared definition (`8 + 33 + lock args + 33 + type args +
/// data`) rather than restating it, so the verifier and the writer can never
/// drift on what "occupied" means.
fn output_occupied(output: &crate::rpc::CellOutput, data_hex: &str) -> anyhow::Result<i128> {
    let data_len = hex_byte_len(data_hex).context("output data")?;
    let lock_args_len = hex_byte_len(&output.lock.args).context("lock args")?;
    let type_args_len = match output.type_.as_ref() {
        Some(script) => Some(hex_byte_len(&script.args).context("type args")?),
        None => None,
    };
    let occupied =
        ckbadger_common::dao::occupied_capacity_shannons(data_len, lock_args_len, type_args_len)?;
    Ok(i128::from(occupied))
}

fn hex_byte_len(raw: &str) -> anyhow::Result<usize> {
    let stripped = raw.strip_prefix("0x").unwrap_or(raw);
    if !stripped.len().is_multiple_of(2) {
        anyhow::bail!("'{raw}' is not a whole number of bytes");
    }
    if !stripped.chars().all(|c| c.is_ascii_hexdigit()) {
        anyhow::bail!("'{raw}' is not hex");
    }
    Ok(stripped.len() / 2)
}

fn parse_capacity_shannons(raw: &str) -> anyhow::Result<i128> {
    let stripped = raw.strip_prefix("0x").unwrap_or(raw);
    let value = u64::from_str_radix(stripped, 16)
        .with_context(|| format!("capacity '{raw}' is not a hex integer"))?;
    Ok(i128::from(value))
}

/// Collect the full `[0, anchor]` history of one token type script.
///
/// Takes the run's collector so this entity reuses what earlier entities
/// already fetched and spends the same run-wide budget.
pub(crate) async fn collect_token_expectation(
    collector: &mut Collector<'_>,
    type_script: &Script,
    anchor_height: u64,
) -> anyhow::Result<TokenExpectationOutcome> {
    // `block_range` is half-open, so `anchor + 1` includes the anchor.
    let range_end = anchor_height.checked_add(1).ok_or_else(|| {
        anyhow!("anchor height {anchor_height} has no successor: cannot build a block range")
    })?;
    let search_key = IndexerSearchKey::exact_type(type_script.clone(), Some((0, range_end)));

    let client = collector.client;
    let page =
        collect_transactions(client, &search_key, PAGE_LIMIT, MAX_PAGES, collector.budget).await?;

    let mut expectation = TokenHistoryExpectation::default();
    let mut uncovered: Vec<String> = Vec::new();
    let mut complete = page.complete;
    let mut seen: HashMap<(String, u8, u32), u64> = HashMap::new();
    // Outpoints created in [0, anchor], and those consumed within it. What
    // remains is the live set at the anchor.
    let mut created: HashMap<(String, u32), (i128, i128)> = HashMap::new();
    let mut consumed: std::collections::HashSet<(String, u32)> = std::collections::HashSet::new();

    for record in &page.records {
        if let Some(reason) = collector.budget.exhausted() {
            complete = false;
            uncovered.push(format!(
                "{reason}; stopped after folding in {} record(s) for this entity",
                expectation.records
            ));
            break;
        }
        if record.block_number > anchor_height {
            // Impossible under the half-open block_range: a node that ignores
            // the filter is returning records the export never saw, and
            // skipping them quietly would hide that.
            anyhow::bail!(
                "node indexer returned record {} at block {} above the requested range \
                 [0, {anchor_height}]: the block_range filter was not applied",
                record.tx_hash,
                record.block_number
            );
        }

        let identity = (
            record.tx_hash.clone(),
            match record.io_type {
                IndexerIoType::Input => 0u8,
                IndexerIoType::Output => 1u8,
            },
            record.io_index,
        );
        if let Some(previous) = seen.insert(identity.clone(), record.block_number) {
            if previous != record.block_number {
                anyhow::bail!(
                    "node indexer returned {}#{:?}[{}] at two different blocks ({previous} and {})",
                    record.tx_hash,
                    record.io_type,
                    record.io_index,
                    record.block_number
                );
            }
            // Same record twice at the same height: the enumeration is the
            // source's, and counting it twice would invent capacity.
            continue;
        }

        let date = collector.calendar.date_for_block(record.block_number)?;

        let cell = match resolve_cell(collector, record).await {
            Ok(cell) => cell,
            Err(error) if error.downcast_ref::<HistoryBudgetExhausted>().is_some() => {
                complete = false;
                uncovered.push(error.to_string());
                break;
            }
            Err(error) => return Err(error),
        };
        match cell {
            Some(cell) => {
                let signed = match record.io_type {
                    IndexerIoType::Output => (cell.capacity, cell.occupied),
                    IndexerIoType::Input => (-cell.capacity, -cell.occupied),
                };
                expectation
                    .daily
                    .entry(date)
                    .or_default()
                    .add(signed.0, signed.1)?;
                // The live set, tracked by outpoint so the current value comes
                // from the cells that were never consumed rather than from a
                // sum of the daily map.
                match record.io_type {
                    IndexerIoType::Output => {
                        created.insert(cell.outpoint, (cell.capacity, cell.occupied));
                    }
                    IndexerIoType::Input => {
                        consumed.insert(cell.outpoint);
                    }
                }
                expectation.records += 1;
            }
            None => {
                complete = false;
                uncovered.push(format!(
                    "could not resolve {:?} {}[{}] at block {}",
                    record.io_type, record.tx_hash, record.io_index, record.block_number
                ));
            }
        }
    }

    if !page.complete {
        // Say which limit stopped it: "incomplete" without a cause reads as a
        // short history rather than an exhausted allowance.
        let cause = collector
            .budget
            .exhausted()
            .unwrap_or_else(|| format!("page limit of {MAX_PAGES} reached"));
        uncovered.push(format!(
            "enumeration stopped after {} page(s) with {} record(s): {cause}",
            page.pages,
            page.records.len()
        ));
    }

    expectation.build_prefix()?;

    // The current value is the live set: outputs in [0, anchor] whose outpoint
    // never appears as a consumed input in the same range.
    let mut live = DeltaPair::default();
    for (outpoint, (capacity, occupied)) in &created {
        if !consumed.contains(outpoint) {
            live.add(*capacity, *occupied)?;
        }
    }
    expectation.current = live;

    // Two independent passes over the same scan must agree: every cell of this
    // entity was created inside [0, anchor] (the range starts at genesis), so
    // the live set and the prefix total are the same quantity computed two
    // ways. A disagreement is a defect in this collector, not in the index, and
    // publishing either number would be publishing a wrong expectation.
    if complete {
        let prefix_total = expectation.prefix_total();
        if prefix_total != live {
            anyhow::bail!(
                "collector invariant violated: the live cell set totals \
                 (capacity {}, occupied {}) but the daily deltas accumulate to \
                 (capacity {}, occupied {}) over {} record(s)",
                live.capacity,
                live.occupied,
                prefix_total.capacity,
                prefix_total.occupied,
                expectation.records
            );
        }
    }

    Ok(TokenExpectationOutcome {
        expectation,
        complete,
        uncovered,
    })
}

/// One resolved cell: its own outpoint and its exact capacities.
struct ResolvedCell {
    /// The cell's own outpoint — for an input record, the prevout it consumed.
    outpoint: (String, u32),
    capacity: i128,
    occupied: i128,
}

/// Resolve the cell a history record refers to: the output itself, or the
/// previous output an input consumed.
async fn resolve_cell(
    collector: &mut Collector<'_>,
    record: &IndexerTxRecord,
) -> anyhow::Result<Option<ResolvedCell>> {
    let Some(tx) = collector.transaction(&record.tx_hash).await? else {
        return Ok(None);
    };

    let (owner_tx, index, outpoint) = match record.io_type {
        IndexerIoType::Output => (
            tx,
            record.io_index as usize,
            (record.tx_hash.clone(), record.io_index),
        ),
        IndexerIoType::Input => {
            let input = tx.inputs.get(record.io_index as usize).ok_or_else(|| {
                anyhow!(
                    "transaction {} has no input {}",
                    record.tx_hash,
                    record.io_index
                )
            })?;
            let previous = input.previous_output.clone();
            let prev_index = usize::try_from(
                u64::from_str_radix(previous.index.trim_start_matches("0x"), 16).with_context(
                    || format!("previous_output index '{}' is not hex", previous.index),
                )?,
            )?;
            let Some(prev_tx) = collector.transaction(&previous.tx_hash).await? else {
                return Ok(None);
            };
            let outpoint = (previous.tx_hash.clone(), u32::try_from(prev_index)?);
            (prev_tx, prev_index, outpoint)
        }
    };

    let output = owner_tx
        .outputs
        .get(index)
        .ok_or_else(|| anyhow!("transaction {} has no output {index}", owner_tx.hash))?;
    let data = owner_tx
        .outputs_data
        .get(index)
        .ok_or_else(|| anyhow!("transaction {} has no outputs_data {index}", owner_tx.hash))?;

    Ok(Some(ResolvedCell {
        outpoint,
        capacity: parse_capacity_shannons(&output.capacity)?,
        occupied: output_occupied(output, data)?,
    }))
}

// ---------------------------------------------------------------------------
// The check
// ---------------------------------------------------------------------------

/// Compute the token type script's hash exactly as CKB does.
fn script_hash(script: &Script) -> anyhow::Result<String> {
    use ckb_types::prelude::*;

    let code: [u8; 32] = hex::decode(script.code_hash.trim_start_matches("0x"))
        .with_context(|| format!("code_hash '{}' is not hex", script.code_hash))?
        .try_into()
        .map_err(|_| anyhow!("code_hash '{}' is not 32 bytes", script.code_hash))?;
    let hash_type = match script.hash_type.as_str() {
        "data" => 0u8,
        "type" => 1,
        "data1" => 2,
        "data2" => 4,
        other => anyhow::bail!("unknown hash_type '{other}'"),
    };
    let args = hex::decode(script.args.trim_start_matches("0x"))
        .with_context(|| format!("args '{}' is not hex", script.args))?;
    let packed = ckb_types::packed::Script::new_builder()
        .code_hash(code.pack())
        .hash_type(ckb_types::packed::Byte::new(hash_type))
        .args(args.pack())
        .build();
    let bytes: [u8; 32] = packed.calc_script_hash().unpack();
    Ok(format!("0x{}", hex::encode(bytes)))
}

/// Resolve `token:<type_hash>` to its full type script, from the export.
///
/// Deliberately not from the public token endpoint: that endpoint also
/// accumulates the daily rows, so it fails with a 500 exactly when those rows
/// are corrupt — which is the case this check exists to investigate. The
/// export publishes the script from the same pinned read as the rows and
/// computes nothing.
///
/// The export supplies the candidate, but the selector is only accepted once
/// the script hashes back to the requested id, so a wrong or stale script
/// cannot redirect the verification onto a different entity.
fn resolve_token_script(exported: &ExportedEntity, type_hash: &str) -> anyhow::Result<Script> {
    let published = exported.type_script.as_ref().ok_or_else(|| {
        anyhow!("the export published no type script for {type_hash}: it holds no such entity")
    })?;
    let script = Script {
        code_hash: published.code_hash.clone(),
        hash_type: published.hash_type.clone(),
        args: published.args.clone(),
    };
    let computed = script_hash(&script)?;
    if !computed.eq_ignore_ascii_case(type_hash) {
        anyhow::bail!(
            "the script the index reports for {type_hash} hashes to {computed}: \
             the selector cannot be resolved to that entity"
        );
    }
    Ok(script)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct TokenListEntry {
    type_script_hash: String,
}

/// Default candidates: the known incident selectors plus the head of the API's
/// token directory. The directory is a risk hint only — it can never prove its
/// own completeness, which is why it does not decide the verdict.
///
/// Returns the reason the directory contributed nothing, when it did not: a
/// candidate set built from a directory that could not be read is narrower than
/// the run claims, and swallowing that error hid it.
fn default_candidates(ctx: &CheckContext) -> anyhow::Result<(Vec<EntitySelector>, Option<String>)> {
    let mut candidates = incident_selectors(ctx.registry_network()?);
    // `GET /tokens` is cursor-paged: the entries sit in the envelope's `data`.
    let listed: Result<super::api_checks::CursorPage<TokenListEntry>, _> =
        super::checks::api_get(ctx, "tokens?limit=8");
    let uncovered = match listed {
        Ok(page) => {
            for entry in page.data {
                if candidates.len() >= MAX_ENTITIES_PER_RUN {
                    break;
                }
                let selector = EntitySelector {
                    kind: "token".to_string(),
                    id: entry.type_script_hash,
                };
                if !candidates.contains(&selector) {
                    candidates.push(selector);
                }
            }
            None
        }
        Err(error) => Some(format!(
            "the token directory could not be listed ({error:#}), so only the known incident \
             selectors were considered"
        )),
    };
    Ok((candidates, uncovered))
}

/// Qualified chain identity and amount coverage are independent of the
/// declared calendar mapping and of whether the run's work budget suffices.
struct ChainWork {
    qualification: SourceQualification,
    outcomes: Vec<TokenExpectationOutcome>,
    coverage_gap: Option<String>,
    rpc_requests: usize,
    history_records: usize,
}

struct CalendarScope<'a> {
    calendar: &'a ValidatedCalendar<'a>,
    export_complete: bool,
}

async fn qualify_and_collect(
    client: &CkbRpcClient,
    declaration: Option<&SourceDeclaration>,
    declaration_path: &std::path::Path,
    anchor: &SourceAnchor,
    scripts: &[(EntitySelector, Script)],
    budget: &mut RunBudget,
    scope: CalendarScope<'_>,
) -> anyhow::Result<ChainWork> {
    let qualification =
        qualify_source(client, budget, declaration, declaration_path, anchor).await?;
    let mut work = ChainWork {
        qualification,
        outcomes: Vec::with_capacity(scripts.len()),
        coverage_gap: None,
        rpc_requests: budget.rpc_requests,
        history_records: budget.records,
    };
    if matches!(work.qualification, SourceQualification::Inconclusive(_)) {
        return Ok(work);
    }
    if !scope.calendar.evidence.complete || !scope.export_complete {
        work.coverage_gap = Some(format!(
            "typed export/calendar is incomplete at anchor {}; export complete={}, calendar complete={}, {} bucket(s) exported; no amount comparison was performed",
            anchor.block_number, scope.export_complete, scope.calendar.evidence.complete, scope.calendar.evidence.buckets.len()
        ));
        return Ok(work);
    }
    {
        let mut collector = Collector::new(client, budget, scope.calendar);
        for (_, script) in scripts {
            work.outcomes.push(
                collect_token_expectation(&mut collector, script, anchor.block_number).await?,
            );
        }
    }

    // A final RPC anchor/hash and indexer-tip check binds all enumerated chain
    // records to the same export anchor. Insufficient coverage never changes
    // the already-established identity of the source.
    let remaining = budget
        .max_rpc_requests()
        .checked_sub(budget.rpc_requests)
        .ok_or_else(|| anyhow!("RPC budget counter exceeded configured maximum"))?;
    work.coverage_gap = if let Some(reason) = budget.exhausted() {
        Some(format!("final anchor recheck not covered: {reason}"))
    } else if remaining < 2 {
        Some(format!(
            "final anchor recheck requires 2 RPC requests, but only {remaining} remain"
        ))
    } else {
        reverify_anchor(client, budget, anchor).await?
    };
    if work.coverage_gap.is_some() {
        work.outcomes.clear();
    }
    work.rpc_requests = budget.rpc_requests;
    work.history_records = budget.records;
    Ok(work)
}

/// Drive one future to completion on a thread of its own.
///
/// Checks run on a blocking thread that still carries the caller's tokio
/// context, and building or dropping a runtime there panics ("Cannot drop a
/// runtime in a context where blocking is not allowed"). A plain OS thread has
/// no such context, so the runtime's whole lifetime stays off the caller's.
pub(super) fn run_on_dedicated_runtime<F, T>(future: F) -> anyhow::Result<T>
where
    F: std::future::Future<Output = anyhow::Result<T>> + Send,
    T: Send,
{
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?
                    .block_on(future)
            })
            .join()
            .map_err(|_| anyhow!("the chain-history worker thread panicked"))?
    })
}

/// S25: full entity capacity amounts from chain records, grouped with the
/// declared indexed calendar. Calendar correctness is not independently proved.
pub struct EntityCapacityHistoryMatchesChain;

impl Check for EntityCapacityHistoryMatchesChain {
    fn name(&self) -> &'static str {
        "entity_capacity_history_matches_recorded_calendar"
    }

    fn description(&self) -> &'static str {
        "Chain-derived capacity amounts match daily, prefix and live totals under the indexed calendar (calendar not independently verified)"
    }

    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }

    fn requires_rpc(&self) -> bool {
        true
    }

    /// The selection is the entity list, not `--sample-count`: each selected
    /// entity is then verified exhaustively.
    fn requires_sampling(&self) -> bool {
        false
    }

    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let rpc_url = ctx
            .rpc_url
            .clone()
            .ok_or_else(|| anyhow!("entity history verification requires --rpc-url"))?;

        let mut inconclusive: Vec<(EntitySelector, String)> = Vec::new();
        let mut candidate_gap: Option<String> = None;
        let selectors: Vec<EntitySelector> = if ctx.entities.is_empty() {
            let (candidates, gap) = default_candidates(ctx)?;
            candidate_gap = gap;
            candidates
        } else {
            ctx.entities.clone()
        };
        if selectors.len() > MAX_ENTITIES_PER_RUN {
            anyhow::bail!(
                "{} entities selected, the independent budget covers at most {MAX_ENTITIES_PER_RUN}",
                selectors.len()
            );
        }
        let (supported, unsupported): (Vec<_>, Vec<_>) = selectors
            .into_iter()
            .partition(|selector| selector.kind == "token");
        if supported.is_empty() {
            return Ok(CheckResult::inconclusive(format!(
                "no token entity to verify; this delivery covers the token family only \
                 (requested: {})",
                unsupported
                    .iter()
                    .map(EntitySelector::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        // A requested selector this delivery cannot verify is an uncovered
        // entity like any other: it is named in the verdict and the manifest,
        // and the run can never end Pass while it stands.
        inconclusive.extend(unsupported.into_iter().map(|selector| {
            (
                selector,
                "family not covered by this delivery (token only)".to_string(),
            )
        }));

        // The export is one request per case, so its anchor and rows are one
        // pinned view.
        let export: EntityStatisticsExport = super::checks::api_post(
            ctx,
            "verify/entity-statistics",
            &serde_json::json!({
                "entities": supported
                    .iter()
                    .map(|s| serde_json::json!({"kind": s.kind, "id": s.id}))
                    .collect::<Vec<_>>(),
                "includeCalendar": true
            }),
        )?;

        let anchor = export.anchor.source_anchor()?;

        if !export.complete && export.calendar.is_none() {
            return Ok(CheckResult::inconclusive(format!(
                "the typed export at anchor {} is incomplete; a truncated export cannot be \
                 compared against a full history",
                anchor.block_number
            )));
        }

        let calendar = export.calendar.as_ref().ok_or_else(|| {
            anyhow!(
                "required indexed calendar is missing at anchor {}",
                anchor.block_number
            )
        })?;
        let validated_calendar = calendar.validate(anchor.block_number)?;

        let declaration_path = ctx
            .verify_source_path
            .clone()
            .unwrap_or_else(|| std::path::PathBuf::from("verify-source.toml"));
        let declaration = SourceDeclaration::load(&declaration_path)?;

        // Resolving each selector to its full type script is a blocking API
        // read, so it happens before the chain work moves to its own thread.
        let mut scripts: Vec<(EntitySelector, Script)> = Vec::with_capacity(supported.len());
        for selector in &supported {
            match export
                .entities
                .iter()
                .find(|entity| entity.id.eq_ignore_ascii_case(&selector.id))
            {
                None => inconclusive.push((
                    selector.clone(),
                    "the export did not return this entity".to_string(),
                )),
                Some(exported) if !exported.complete => inconclusive.push((
                    selector.clone(),
                    "the export of this entity is incomplete".to_string(),
                )),
                // An entity the index does not hold has no script to query
                // history with. That is a coverage gap, not a tool failure:
                // whether its absence is itself wrong is a different check.
                Some(exported) if exported.type_script.is_none() => inconclusive.push((
                    selector.clone(),
                    "the index holds no such entity, so no chain query can be built".to_string(),
                )),
                Some(exported) => scripts.push((
                    selector.clone(),
                    resolve_token_script(exported, &selector.id)?,
                )),
            }
        }

        let client = CkbRpcClient::new(rpc_url);
        let mut budget = ctx.entity_budget.to_run_budget();
        let work = run_on_dedicated_runtime(qualify_and_collect(
            &client,
            declaration.as_ref(),
            &declaration_path,
            &anchor,
            &scripts,
            &mut budget,
            CalendarScope {
                calendar: &validated_calendar,
                export_complete: export.complete,
            },
        ))?;

        // Publish what the expected values rest on, whether or not it
        // qualified: a run whose source was rejected must say so in its report.
        *ctx.source_profile
            .lock()
            .expect("verify source profile lock poisoned") = Some(work.qualification.to_report());

        let mut manifest = VerifyManifest::new(
            ctx.network,
            anchor.block_number,
            &anchor.block_hash,
            work.qualification.to_report(),
        );
        manifest.budget_records = ctx.entity_budget.max_records;
        manifest.budget_rpc_requests = ctx.entity_budget.max_rpc_requests;
        manifest.budget_seconds = ctx.entity_budget.wall_seconds;
        if let SourceQualification::Qualified(profile) = &work.qualification {
            manifest.index_start_block = profile.index_start_block;
        }
        manifest.calendar = Some(calendar.clone());
        // Run-wide, counted once: summing per-entity counters over a shared
        // cache would report requests that were never made.
        manifest.rpc_requests = work.rpc_requests;
        manifest.history_records = work.history_records;

        let coverage_gap = match &work.qualification {
            SourceQualification::Inconclusive(reason) => {
                Some(format!("history source not qualified: {reason}"))
            }
            SourceQualification::Qualified(_) => work.coverage_gap.clone(),
        };
        if let Some(reason) = coverage_gap {
            inconclusive.extend(
                scripts
                    .iter()
                    .map(|(selector, _)| (selector.clone(), reason.clone())),
            );
        }

        // Coverage is attached by identity: matching a selector to its reason by
        // substring mis-attributes whenever one id contains another.
        for (selector, reason) in &inconclusive {
            manifest
                .entities
                .push(EntityCoverage::incomplete(selector, reason.clone()));
        }

        let mut findings: Vec<Finding> = Vec::new();
        let mut checked = 0u64;

        for ((selector, _), outcome) in scripts.iter().zip(work.outcomes.iter()) {
            progress.set_message(&selector.to_string());
            let exported = export
                .entities
                .iter()
                .find(|entity| entity.id.eq_ignore_ascii_case(&selector.id))
                .expect("only exported entities reach the chain phase");

            if !outcome.complete {
                let reason = format!(
                    "history not fully covered ({})",
                    outcome.uncovered.join("; ")
                );
                manifest
                    .entities
                    .push(EntityCoverage::incomplete(selector, reason.clone()));
                inconclusive.push((selector.clone(), reason));
                continue;
            }

            let comparison = compare_token_history(&outcome.expectation, exported)?;
            let differences = comparison.differences;
            for reason in &comparison.uncovered {
                inconclusive.push((selector.clone(), reason.clone()));
            }
            checked += 1;
            let mut coverage =
                EntityCoverage::complete(selector, outcome.expectation.records, differences.len());
            if !comparison.uncovered.is_empty() {
                coverage.complete = false;
                coverage.uncovered_reason = Some(comparison.uncovered.join("; "));
            }
            manifest.entities.push(coverage);

            if !differences.is_empty() {
                // One entity is one failed item, however many days differ.
                let mut details: Vec<String> = vec![format!(
                    "anchor {}/{}, {} chain record(s), {} difference(s)",
                    anchor.block_number,
                    anchor.block_hash,
                    outcome.expectation.records,
                    differences.len()
                )];
                details.extend(differences.iter().take(64).map(FacetDifference::render));
                if differences.len() > 64 {
                    details.push(format!("… and {} more", differences.len() - 64));
                }
                findings.push(Finding {
                    entity: selector.to_string(),
                    details,
                });
            }
            progress.inc(1);
        }

        if let Some(dir) = ctx.evidence_dir.as_deref() {
            manifest.write(dir)?;
        }

        let uncovered = |reasons: &[(EntitySelector, String)]| {
            reasons
                .iter()
                .map(|(selector, reason)| format!("{selector}: {reason}"))
                .chain(candidate_gap.clone())
                .collect::<Vec<_>>()
                .join("; ")
        };

        if !findings.is_empty() {
            let mut result = CheckResult::fail(checked, findings);
            if !inconclusive.is_empty() || candidate_gap.is_some() {
                result.detail = Some(format!("not covered: {}", uncovered(&inconclusive)));
            }
            return Ok(result);
        }
        if checked == 0 {
            return Ok(CheckResult::inconclusive(format!(
                "no entity could be verified: {}",
                uncovered(&inconclusive)
            )));
        }
        if !inconclusive.is_empty() || candidate_gap.is_some() {
            return Ok(CheckResult::inconclusive(format!(
                "{checked} entity/entities matched chain-derived amounts under indexed_chain_time (calendar not independently verified), but the run is not complete: {}",
                uncovered(&inconclusive)
            )));
        }
        Ok(CheckResult::pass_with_detail(
            checked,
            format!(
                "{checked} entity/entities: amounts independently derived from chain records at anchor {}; calendar source indexed_chain_time; calendar not independently verified",
                anchor.block_number
            ),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(capacity: i128, occupied: i128) -> DeltaPair {
        DeltaPair { capacity, occupied }
    }

    /// A consistent expectation: the live set equals the accumulated deltas,
    /// as a complete chain scan always produces.
    fn expectation(rows: &[(u32, i128, i128)]) -> TokenHistoryExpectation {
        let capacity: i128 = rows.iter().map(|(_, c, _)| c).sum();
        let occupied: i128 = rows.iter().map(|(_, _, o)| o).sum();
        expectation_with_current(rows, pair(capacity, occupied))
    }

    fn exported(rows: &[(u32, i128, i128)]) -> ExportedEntity {
        let capacity: i128 = rows.iter().map(|(_, c, _)| c).sum();
        let occupied: i128 = rows.iter().map(|(_, _, o)| o).sum();
        exported_with_current(rows, Some(capacity), Some(occupied))
    }

    fn exported_with_current(
        rows: &[(u32, i128, i128)],
        current_capacity: Option<i128>,
        current_knowledge: Option<i128>,
    ) -> ExportedEntity {
        ExportedEntity {
            kind: "token".to_string(),
            id: "0xaa".to_string(),
            present: Some(true),
            row_count: Some(rows.len() as u64),
            type_script: None,
            complete: true,
            current_capacity: current_capacity.map(|v| v.to_string()),
            current_knowledge: current_knowledge.map(|v| v.to_string()),
            current_error: None,
            daily: rows
                .iter()
                .map(|(date, capacity, occupied)| ExportDailyRow {
                    date: *date,
                    capacity_delta: capacity.to_string(),
                    knowledge_delta: occupied.to_string(),
                })
                .collect(),
        }
    }

    /// An expectation whose current value is the chain's live set, stated
    /// independently of the daily map.
    fn expectation_with_current(
        rows: &[(u32, i128, i128)],
        current: DeltaPair,
    ) -> TokenHistoryExpectation {
        let mut expectation = TokenHistoryExpectation::default();
        for (date, capacity, occupied) in rows {
            expectation.daily.insert(*date, pair(*capacity, *occupied));
        }
        expectation.build_prefix().unwrap();
        expectation.current = current;
        expectation
    }

    #[test]
    fn an_exact_match_produces_no_difference() {
        let rows = [(20260101, 100, 50), (20260102, -40, -20)];
        let differences = compare_token_history(&expectation(&rows), &exported(&rows))
            .unwrap()
            .differences;
        assert!(differences.is_empty(), "{differences:?}");
    }

    #[test]
    fn one_shannon_is_a_difference() {
        let chain = [(20260101, 100, 50)];
        let index = [(20260101, 99, 50)];
        let differences = compare_token_history(&expectation(&chain), &exported(&index))
            .unwrap()
            .differences;
        assert!(differences
            .iter()
            .any(|d| d.facet == Facet::Daily && d.component == "capacity"));
        assert!(differences.iter().any(|d| d.facet == Facet::Current));
    }

    #[test]
    fn a_zero_net_day_may_legitimately_have_no_row() {
        let chain = [(20260101, 100, 50), (20260102, 0, 0)];
        let index = [(20260101, 100, 50)];
        let differences = compare_token_history(&expectation(&chain), &exported(&index))
            .unwrap()
            .differences;
        assert!(differences.is_empty(), "{differences:?}");
    }

    #[test]
    fn a_missing_non_zero_day_is_reported_against_zero() {
        let chain = [(20260101, 100, 50), (20260102, 7, 3)];
        let index = [(20260101, 100, 50)];
        let differences = compare_token_history(&expectation(&chain), &exported(&index))
            .unwrap()
            .differences;
        let daily = differences
            .iter()
            .find(|d| d.facet == Facet::Daily && d.date == Some(20260102))
            .expect("the deleted day must be named");
        assert_eq!(daily.expected, 7);
        assert_eq!(daily.actual, 0);
    }

    #[test]
    fn an_isolated_extra_row_the_chain_does_not_have_is_reported() {
        let chain = [(20260101, 100, 50)];
        let index = [(20260101, 100, 50), (20260103, 5, 5)];
        let differences = compare_token_history(&expectation(&chain), &exported(&index))
            .unwrap()
            .differences;
        assert!(differences
            .iter()
            .any(|d| d.facet == Facet::Daily && d.date == Some(20260103)));
    }

    #[test]
    fn offsetting_days_still_differ_on_the_daily_facet_only() {
        let chain = [(20260101, 100, 0), (20260102, 100, 0)];
        let index = [(20260101, 150, 0), (20260102, 50, 0)];
        let differences = compare_token_history(&expectation(&chain), &exported(&index))
            .unwrap()
            .differences;
        assert!(differences.iter().any(|d| d.facet == Facet::Daily));
        assert!(
            !differences.iter().any(|d| d.facet == Facet::Current),
            "the totals do agree; only the history is wrong: {differences:?}"
        );
    }

    /// The index's reported current value is compared against the chain's live
    /// cell set, not against a restatement of the very rows it accumulated. A
    /// broken accumulation therefore fails on the Current facet while every
    /// day agrees.
    #[test]
    fn a_stored_current_value_off_by_a_constant_fails_only_on_the_current_facet() {
        let rows = [(20260101, 100, 50), (20260102, 40, 20)];
        let chain_live = pair(140, 70);
        let differences = compare_token_history(
            &expectation_with_current(&rows, chain_live),
            &exported_with_current(&rows, Some(140 + 7), Some(70)),
        )
        .unwrap()
        .differences;

        assert_eq!(
            differences.len(),
            1,
            "only the current facet differs: {differences:?}"
        );
        assert_eq!(differences[0].facet, Facet::Current);
        assert_eq!(differences[0].component, "capacity");
        assert_eq!(differences[0].expected, 140);
        assert_eq!(differences[0].actual, 147);
        assert!(!differences.iter().any(|d| d.facet == Facet::Daily));
    }

    #[test]
    fn a_stored_current_knowledge_off_by_a_constant_fails_on_the_knowledge_component() {
        let rows = [(20260101, 100, 50)];
        let differences = compare_token_history(
            &expectation_with_current(&rows, pair(100, 50)),
            &exported_with_current(&rows, Some(100), Some(51)),
        )
        .unwrap()
        .differences;
        assert_eq!(differences.len(), 1);
        assert_eq!(differences[0].facet, Facet::Current);
        assert_eq!(differences[0].component, "knowledge");
    }

    /// Without a published current value there is nothing to compare, and
    /// inventing one from the rows would make the facet vacuous again.
    #[test]
    fn an_export_without_a_current_value_cannot_be_compared_on_that_facet() {
        let rows = [(20260101, 100, 50)];
        let error = compare_token_history(
            &expectation_with_current(&rows, pair(100, 50)),
            &exported_with_current(&rows, None, None),
        )
        .unwrap_err();
        assert!(error.to_string().contains("current"), "{error}");
    }

    #[test]
    fn a_non_decimal_delta_is_an_error_not_a_zero() {
        let mut entity = exported(&[(20260101, 1, 1)]);
        entity.daily[0].capacity_delta = "1.5".to_string();
        let error = compare_token_history(&expectation(&[(20260101, 1, 1)]), &entity).unwrap_err();
        assert!(error.to_string().contains("decimal integer"), "{error}");
    }

    #[test]
    fn occupied_capacity_follows_the_shared_definition() {
        let output = crate::rpc::CellOutput {
            capacity: "0x0".to_string(),
            lock: Script {
                code_hash: format!("0x{}", "00".repeat(32)),
                hash_type: "type".to_string(),
                args: format!("0x{}", "11".repeat(20)),
            },
            type_: Some(Script {
                code_hash: format!("0x{}", "00".repeat(32)),
                hash_type: "type".to_string(),
                args: format!("0x{}", "22".repeat(32)),
            }),
        };
        // 8 + (33 + 20) + (33 + 32) + 16 data bytes = 142 bytes.
        let occupied = output_occupied(&output, &format!("0x{}", "33".repeat(16))).unwrap();
        assert_eq!(occupied, 142 * 100_000_000);
    }

    /// blake2b over a hand-written molecule `Script` table — an encoding path
    /// independent of `ckb_types`' builder.
    fn molecule_script_hash(code_hash: &[u8; 32], hash_type: u8, args: &[u8]) -> String {
        const HEADER_SIZE: u32 = 4 + 3 * 4;
        let offset_code_hash = HEADER_SIZE;
        let offset_hash_type = offset_code_hash + 32;
        let offset_args = offset_hash_type + 1;
        let total_size = offset_args + 4 + args.len() as u32;

        let mut buf = Vec::with_capacity(total_size as usize);
        buf.extend_from_slice(&total_size.to_le_bytes());
        buf.extend_from_slice(&offset_code_hash.to_le_bytes());
        buf.extend_from_slice(&offset_hash_type.to_le_bytes());
        buf.extend_from_slice(&offset_args.to_le_bytes());
        buf.extend_from_slice(code_hash);
        buf.push(hash_type);
        buf.extend_from_slice(&(args.len() as u32).to_le_bytes());
        buf.extend_from_slice(args);

        let mut hasher = ckb_hash::new_blake2b();
        hasher.update(&buf);
        let mut out = [0u8; 32];
        hasher.finalize(&mut out);
        format!("0x{}", hex::encode(out))
    }

    /// Cross-check rather than a golden constant: the selector resolution is
    /// only safe if this hash is CKB's, so it is checked against a second,
    /// independently written encoding.
    #[test]
    fn the_script_hash_agrees_with_an_independent_molecule_encoding() {
        let code: [u8; 32] = [0x9b; 32];
        let args = vec![0xab, 0xcd, 0xef];
        for (label, hash_type) in [("data", 0u8), ("type", 1), ("data1", 2), ("data2", 4)] {
            let script = Script {
                code_hash: format!("0x{}", hex::encode(code)),
                hash_type: label.to_string(),
                args: format!("0x{}", hex::encode(&args)),
            };
            assert_eq!(
                script_hash(&script).unwrap(),
                molecule_script_hash(&code, hash_type, &args),
                "hash_type {label}"
            );
        }
    }

    #[test]
    fn hash_type_is_part_of_the_script_identity() {
        let code = format!("0x{}", "9b".repeat(32));
        let as_data = script_hash(&Script {
            code_hash: code.clone(),
            hash_type: "data".to_string(),
            args: "0x".to_string(),
        })
        .unwrap();
        let as_type = script_hash(&Script {
            code_hash: code,
            hash_type: "type".to_string(),
            args: "0x".to_string(),
        })
        .unwrap();
        assert_ne!(as_data, as_type);
    }

    #[test]
    fn an_unknown_hash_type_is_refused_rather_than_defaulted() {
        let error = script_hash(&Script {
            code_hash: format!("0x{}", "9b".repeat(32)),
            hash_type: "type2".to_string(),
            args: "0x".to_string(),
        })
        .unwrap_err();
        assert!(error.to_string().contains("type2"), "{error}");
    }

    // -----------------------------------------------------------------
    // Run-wide budget and shared chain facts
    // -----------------------------------------------------------------

    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use wiremock::matchers::method as http_method;
    use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

    fn test_hash(seed: u64) -> String {
        format!("0x{seed:064x}")
    }

    /// One transaction creating two differently-typed token cells, so two
    /// entities' histories genuinely share a chain fact.
    struct SharedTxNode {
        tx_calls: Arc<AtomicUsize>,
        header_calls: Arc<AtomicUsize>,
        page_calls: Arc<AtomicUsize>,
        code_a: String,
        code_b: String,
    }

    impl Respond for SharedTxNode {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
            let method = body["method"].as_str().unwrap_or_default();
            let params = &body["params"];
            let result = match method {
                "get_transactions" => {
                    let n = self.page_calls.fetch_add(1, Ordering::SeqCst);
                    // Which script is being asked for decides which output.
                    let code = params[0]["script"]["code_hash"].as_str().unwrap();
                    let io_index = if code == self.code_a { "0x0" } else { "0x1" };
                    if n.is_multiple_of(2) {
                        serde_json::json!({
                            "objects": [{
                                "block_number": "0xa",
                                "io_index": io_index,
                                "io_type": "output",
                                "tx_hash": test_hash(1),
                                "tx_index": "0x0"
                            }],
                            "last_cursor": format!("0xc{n}")
                        })
                    } else {
                        serde_json::json!({"objects": [], "last_cursor": "0x"})
                    }
                }
                "get_transaction" => {
                    self.tx_calls.fetch_add(1, Ordering::SeqCst);
                    let output = |code: &str| {
                        serde_json::json!({
                            "capacity": "0x3b9aca00",
                            "lock": {"code_hash": test_hash(0xaa), "hash_type": "type", "args": "0x"},
                            "type": {"code_hash": code, "hash_type": "type", "args": "0x"}
                        })
                    };
                    serde_json::json!({
                        "transaction": {
                            "hash": test_hash(1),
                            "version": "0x0",
                            "cell_deps": [], "header_deps": [], "inputs": [],
                            "outputs": [output(&self.code_a), output(&self.code_b)],
                            "outputs_data": ["0x", "0x"],
                            "witnesses": []
                        },
                        "tx_status": {"status": "committed", "block_hash": test_hash(9), "block_number": "0xa"}
                    })
                }
                "get_header_by_number" => {
                    self.header_calls.fetch_add(1, Ordering::SeqCst);
                    let requested = params[0].as_str().unwrap();
                    let number =
                        u64::from_str_radix(requested.trim_start_matches("0x"), 16).unwrap();
                    let raw_time = if number >= 5 {
                        1_789_146_000_000u64 - 86_400_000
                    } else {
                        1_789_146_000_000u64
                    };
                    serde_json::json!({
                        "version": "0x0", "compact_target": "0x1a08a97e",
                        "timestamp": format!("0x{raw_time:x}"), "number": requested, "epoch": "0x0",
                        "parent_hash": test_hash(number.saturating_sub(1)), "transactions_root": test_hash(0),
                        "proposals_hash": test_hash(0), "extra_hash": test_hash(0),
                        "dao": format!("0x{}", "00".repeat(32)), "nonce": "0x0",
                        "hash": test_hash(number)
                    })
                }
                other => panic!("unexpected RPC {other}"),
            };
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"jsonrpc":"2.0","id":1,"result":result}))
        }
    }

    struct SharedTxFixture {
        server: MockServer,
        tx_calls: Arc<AtomicUsize>,
        header_calls: Arc<AtomicUsize>,
        page_calls: Arc<AtomicUsize>,
        script_a: Script,
        script_b: Script,
    }

    async fn shared_tx_fixture() -> SharedTxFixture {
        let code_a = test_hash(0xa1);
        let code_b = test_hash(0xb2);
        let tx_calls = Arc::new(AtomicUsize::new(0));
        let header_calls = Arc::new(AtomicUsize::new(0));
        let page_calls = Arc::new(AtomicUsize::new(0));
        let server = MockServer::start().await;
        Mock::given(http_method("POST"))
            .respond_with(SharedTxNode {
                tx_calls: tx_calls.clone(),
                header_calls: header_calls.clone(),
                page_calls: page_calls.clone(),
                code_a: code_a.clone(),
                code_b: code_b.clone(),
            })
            .mount(&server)
            .await;
        let script = |code: String| Script {
            code_hash: code,
            hash_type: "type".to_string(),
            args: "0x".to_string(),
        };
        SharedTxFixture {
            server,
            tx_calls,
            header_calls,
            page_calls,
            script_a: script(code_a),
            script_b: script(code_b),
        }
    }

    /// V0 requires one fetched chain fact to serve every item that needs it.
    /// Per-entity caches re-fetch the same transaction for each entity, which
    /// also makes the RPC budget a per-entity budget.
    #[tokio::test]
    async fn chain_facts_are_shared_across_entities() {
        let fixture = shared_tx_fixture().await;
        let client = CkbRpcClient::new(fixture.server.uri());
        let mut budget = RunBudget::new(
            MAX_HISTORY_RECORDS,
            MAX_RPC_REQUESTS,
            Duration::from_secs(MAX_WALL_SECONDS),
        );
        let calendar = test_calendar();
        let checked = calendar.validate(100).unwrap();
        let mut collector = Collector::new(&client, &mut budget, &checked);

        collect_token_expectation(&mut collector, &fixture.script_a, 100)
            .await
            .unwrap();
        collect_token_expectation(&mut collector, &fixture.script_b, 100)
            .await
            .unwrap();

        assert_eq!(
            fixture.tx_calls.load(Ordering::SeqCst),
            1,
            "the second entity must reuse the transaction the first already fetched"
        );
        assert_eq!(
            fixture.header_calls.load(Ordering::SeqCst),
            0,
            "amount verification uses recorded calendar without fetching headers"
        );
    }

    #[test]
    fn recorded_calendar_assigns_boundaries_and_skips_dates_without_blocks() {
        let calendar = RecordedCalendar {
            source: "indexed_chain_time".into(),
            independently_verified: false,
            complete: true,
            buckets: vec![
                RecordedCalendarBucket {
                    date: 20260912,
                    start_block: 0,
                    end_block: 4,
                },
                RecordedCalendarBucket {
                    date: 20260914,
                    start_block: 5,
                    end_block: 100,
                },
            ],
        };
        let checked = calendar.validate(100).unwrap();
        for block in [0, 4] {
            assert_eq!(checked.date_for_block(block).unwrap(), 20260912);
        }
        for block in [5, 10, 100] {
            assert_eq!(checked.date_for_block(block).unwrap(), 20260914);
        }
        assert!(checked
            .date_for_block(101)
            .unwrap_err()
            .to_string()
            .contains("101"));
    }

    fn test_calendar() -> RecordedCalendar {
        RecordedCalendar {
            source: "indexed_chain_time".into(),
            independently_verified: false,
            complete: true,
            buckets: vec![RecordedCalendarBucket {
                date: 20260912,
                start_block: 0,
                end_block: 100,
            }],
        }
    }

    /// Pagination used to run before the collector existed, so its requests
    /// were counted in neither the RPC budget nor the deadline.
    #[tokio::test]
    async fn pagination_requests_count_against_the_run_budget() {
        let fixture = shared_tx_fixture().await;
        let client = CkbRpcClient::new(fixture.server.uri());
        let mut budget = RunBudget::new(
            MAX_HISTORY_RECORDS,
            MAX_RPC_REQUESTS,
            Duration::from_secs(MAX_WALL_SECONDS),
        );
        let calendar = test_calendar();
        let checked = calendar.validate(100).unwrap();
        let mut collector = Collector::new(&client, &mut budget, &checked);
        collect_token_expectation(&mut collector, &fixture.script_a, 100)
            .await
            .unwrap();

        let pages = fixture.page_calls.load(Ordering::SeqCst);
        assert_eq!(pages, 2, "one page of records plus the terminating page");
        assert_eq!(
            budget.rpc_requests, 3,
            "2 pages + 1 transaction all spend the same budget; calendar lookup adds none"
        );
    }

    /// The budget is one run-wide allowance across all entities, so an entity
    /// that exhausts it leaves the next one uncovered rather than starting
    /// again with a fresh allowance.
    #[tokio::test]
    async fn a_spent_run_budget_leaves_the_next_entity_uncovered() {
        let fixture = shared_tx_fixture().await;
        let client = CkbRpcClient::new(fixture.server.uri());
        // Enough for the first entity's walk, not for a second.
        let mut budget = RunBudget::new(MAX_HISTORY_RECORDS, 3, Duration::from_secs(600));
        let calendar = test_calendar();
        let checked = calendar.validate(100).unwrap();
        let mut collector = Collector::new(&client, &mut budget, &checked);

        let first = collect_token_expectation(&mut collector, &fixture.script_a, 100)
            .await
            .unwrap();
        assert!(first.complete, "{:?}", first.uncovered);

        let second = collect_token_expectation(&mut collector, &fixture.script_b, 100)
            .await
            .unwrap();
        assert!(
            !second.complete,
            "a spent run budget must not be refilled per entity"
        );
        assert!(
            second.uncovered.iter().any(|r| r.contains("budget")),
            "{:?}",
            second.uncovered
        );
    }

    #[test]
    fn malformed_calendar_dates_cannot_acquire_a_plausible_bucket() {
        for date in [0, 20260001, 20261301, 20260230, 100_000_101] {
            let mut calendar = test_calendar();
            calendar.buckets[0].date = date;
            assert!(calendar.validate(100).is_err(), "{date}");
        }
        let mut calendar = test_calendar();
        calendar.buckets[0].date = 20240229;
        assert!(calendar.validate(100).is_ok());
    }

    #[test]
    fn a_difference_too_wide_for_i128_renders_as_overflow_not_a_wrapped_number() {
        let rendered = FacetDifference {
            facet: Facet::Current,
            component: "capacity",
            date: None,
            expected: i128::MIN,
            actual: i128::MAX,
        }
        .render();
        assert!(rendered.contains("overflow"), "{rendered}");
        assert!(rendered.contains(&i128::MAX.to_string()), "{rendered}");
        assert!(rendered.contains(&i128::MIN.to_string()), "{rendered}");
    }

    /// V3 states the initial budget is "not a proven default": it is measured
    /// per network and raised explicitly. A budget that can only be changed by
    /// editing a constant forces the alternative the plan forbids — narrowing
    /// scope until the run finishes.
    #[test]
    fn the_budget_is_explicit_and_defaults_to_the_published_limits() {
        let default = EntityBudget::default();
        assert_eq!(default.max_rpc_requests, MAX_RPC_REQUESTS);
        assert_eq!(default.max_records, MAX_HISTORY_RECORDS);
        assert_eq!(default.wall_seconds, MAX_WALL_SECONDS);

        let raised = EntityBudget {
            max_rpc_requests: 400_000,
            max_records: 1_000_000,
            wall_seconds: 3_600,
        };
        let budget = raised.to_run_budget();
        assert_eq!(budget.max_rpc_requests(), 400_000);
        assert_eq!(budget.max_records(), 1_000_000);
    }

    #[test]
    fn recorded_calendar_handles_maximum_export_anchor_without_prefix_allocation() {
        let mut calendar = test_calendar();
        calendar.buckets[0].end_block = i64::MAX;
        let checked = calendar.validate(i64::MAX as u64).unwrap();
        assert_eq!(checked.date_for_block(i64::MAX as u64).unwrap(), 20260912);
        assert!(checked.date_for_block(u64::MAX).is_err());
        calendar.buckets[0].end_block -= 1;
        assert!(calendar.validate(i64::MAX as u64).is_err());
    }

    /// Mainnet's unchanged eight-candidate selection at anchor 20,553,546
    /// (2026-09-25) completed in 267 s. Neither its records nor its RPC calls
    /// fitted the original defaults. Keep that measured workload covered.
    #[test]
    fn default_budget_covers_the_measured_mainnet_candidate_set() {
        let defaults = EntityBudget::default();
        let mut budget = defaults.to_run_budget();
        budget.charge_records(1_418_527);
        for _ in 0..566_896 {
            budget.charge_request();
        }
        assert_eq!(budget.exhausted(), None);
        assert!(defaults.wall_seconds > 267);
    }

    /// `ExportAnchor` mirrors the API's `Anchor`, whose `blockNumber` is `i64`.
    /// The chain side needs a `u64` height, so the one conversion refuses a
    /// negative anchor explicitly instead of letting a wire-type mismatch
    /// decide.
    #[test]
    fn export_anchor_mirrors_the_api_i64_and_converts_explicitly() {
        let anchor: ExportAnchor =
            serde_json::from_value(serde_json::json!({"blockNumber": 100, "blockHash": "0xb1"}))
                .unwrap();
        let _: i64 = anchor.block_number;
        assert_eq!(
            anchor.source_anchor().unwrap(),
            SourceAnchor {
                block_number: 100,
                block_hash: "0xb1".to_string(),
            }
        );

        let negative: ExportAnchor =
            serde_json::from_value(serde_json::json!({"blockNumber": -1, "blockHash": "0xb1"}))
                .expect("the mirror decodes every value the API type can carry");
        let err = negative.source_anchor().unwrap_err();
        assert!(format!("{err:#}").contains("-1"), "{err:#}");
    }

    #[test]
    fn incident_selectors_are_always_candidates() {
        use crate::parser::registry::Network;
        let mainnet = incident_selectors(Network::Mainnet);
        assert_eq!(mainnet.len(), 2);
        assert!(mainnet.iter().all(|s| s.kind == "token"));
        assert_eq!(incident_selectors(Network::Testnet).len(), 1);
    }
}
