//! API-based checks — validates data via the ckbadger REST API.
//!
//! Fast tier (F1-F12): few API calls, seconds.
//! Sampling tier (S1-S23): N API calls or chart validation, minutes.

use super::checks::*;
use super::report::format_number;
use super::sampling::LcgSampler;
use ckbadger_common::TokenBalance;
use std::collections::{BTreeSet, HashMap};

const SYNC_COMPLETE_MAX_LAG_BLOCKS: i64 = 100;
const SHANNONS_PER_CKB: i128 = 100_000_000;
const TOKEN_ACTIVITY_ADDRESS_LIMIT: usize = 20;
const TOKEN_ACTIVITY_PAGE_LIMIT: usize = 100;
const TOKEN_ACTIVITY_MAX_PAGES_PER_ADDRESS: usize = 3;
const TOKEN_TRANSFER_PAGE_LIMIT: usize = 100;
const SPORE_CLUSTER_LIST_LIMIT: usize = 100;
const SPORE_CLUSTER_SAMPLE_MAX: usize = 20;
const SPORE_CLUSTER_SPORE_PAGE_LIMIT: usize = 100;
const SPORE_PER_CLUSTER_SAMPLE: usize = 2;
const SPORE_OWNER_PAGE_LIMIT: usize = 100;
const SPORE_OWNER_MAX_PAGES: usize = 50;
const OBJECT_ASSET_LIST_LIMIT: usize = 100;
const OBJECT_COLLECTION_SAMPLE_MAX: usize = 20;
const TOP_ASSET_LIMIT: usize = 10;
const TOP_HOLDER_LIMIT: usize = 10;
const IDENTITY_HOLDER_SPOT_CHECK_LIMIT: usize = 10;
const ADDRESS_TOKENS_LIMIT: usize = 100;
const ADDRESS_BALANCE_CANDIDATE_LIMIT: usize = 500;
const ADDRESS_BALANCE_ACTIVE_DAYS: usize = 365;
const ADDRESS_BALANCE_SAMPLE_MAX: usize = 10;
const ADDRESS_BALANCE_CELL_PAGE_LIMIT: usize = 100;
/// The address-balance check is a sampling check, not an exhaustive scan.
/// Every selected address is still checked exactly, but candidate selection
/// rejects whale addresses so the total HTTP expansion has a fixed bound.
const ADDRESS_BALANCE_MAX_LIVE_CELLS_PER_SAMPLE: usize = 1_000;
const ADDRESS_BALANCE_MAX_TOTAL_LIVE_CELLS: usize = 5_000;
/// `cell_by_lock` contains historical outputs and filters consumed cells while
/// scanning. Bound address activity as well as returned live cells so a nearly
/// empty but extremely hot address is not an accidentally exhaustive query.
const ADDRESS_BALANCE_MAX_TXS_PER_SAMPLE: i64 = 10_000;
const ADDRESS_BALANCE_MAX_TOTAL_TXS: i64 = 50_000;
// Safety cap for paginating /addresses/{addr}/tokens when searching for a
// specific top-holder's token. 1000 pages x 100 = 100k tokens; exceeding this
// is almost certainly a data bug, so hitting the cap is reported as a finding.
const ADDRESS_TOKENS_MAX_PAGES: usize = 1000;

// ---------------------------------------------------------------------------
// Lightweight API response types (deserialized from ckbadger API JSON).
// These are intentionally minimal — only the fields we need for verification.
// ---------------------------------------------------------------------------

/// Wrapper for chart endpoints that return `{ "data": [...] }`.
#[derive(serde::Deserialize)]
struct ChartWrapper<T> {
    data: Vec<T>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct NetworkStats {
    latest_block: i64,
    sync_status: SyncStatus,
    deep_fork_status: DeepForkStatus,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncStatus {
    is_syncing: bool,
    synced_block: i64,
    tip_block: i64,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeepForkStatus {
    detected: bool,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct BlockResponse {
    number: i64,
    hash: String,
    parent_hash: String,
    transactions_count: i32,
    proposals_count: i32,
    uncles_count: i32,
    compact_target: String,
    difficulty: String,
    #[serde(default)]
    miner_address: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DaoStatisticsResponse {
    total_deposited: String,
    estimated_apc: String,
    live_cells_count: i64,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DaoGenesisBaselineResponse {
    genesis_baseline_burnt: String,
}

fn genesis_baseline_burnt(ctx: &CheckContext) -> anyhow::Result<i128> {
    let stats: DaoGenesisBaselineResponse = api_get(ctx, "dao/statistics")?;
    parse_non_negative_i128(&stats.genesis_baseline_burnt).ok_or_else(|| {
        anyhow::anyhow!(
            "invalid /dao/statistics genesisBaselineBurnt '{}'",
            stats.genesis_baseline_burnt
        )
    })
}

#[derive(Clone, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddressCandidateResponse {
    lock_script_hash: String,
    live_cells_count: i64,
    transactions_count: i64,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CellResponse {
    capacity: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CellListResponse {
    data: Vec<CellResponse>,
    next_cursor: Option<String>,
}

/// The `CursorPaginatedResponse` envelope every cursor-paged list endpoint
/// serves (`{data, limit, hasMore, nextCursor}`).
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CursorPage<T> {
    pub(super) data: Vec<T>,
    pub(super) next_cursor: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CursorPageWithTotal<T> {
    data: Vec<T>,
    total: Option<i64>,
}

/// The block an API answer says it was read at.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AnchorRecord {
    pub(super) block_number: i64,
    pub(super) block_hash: String,
}

/// A key that must be on the wire and may be `null`: `null` is a statement,
/// an absent key is an API that does not say.
fn required_nullable<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    serde::Deserialize::deserialize(deserializer)
}

/// One page of `/assets`. The API answers it from an in-memory snapshot it
/// rebuilds when the tip moves, not from the store view of the request, so the
/// page names the block that snapshot was built at.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssetListPage<T> {
    data: Vec<T>,
    /// `null` when the tip moved while the snapshot was built: its rows then
    /// span more than one block.
    #[serde(deserialize_with = "required_nullable")]
    anchor: Option<AnchorRecord>,
}

#[derive(serde::Deserialize)]
struct ViewAnchorRecord {
    #[serde(deserialize_with = "required_nullable")]
    anchor: Option<AnchorRecord>,
}

/// The block the API's store view stands at. Every request is answered from
/// one pinned view, and `/assets/summary` is a request that states its tip.
pub(super) fn api_view_anchor(ctx: &CheckContext) -> anyhow::Result<Option<AnchorRecord>> {
    Ok(api_get::<ViewAnchorRecord>(ctx, "assets/summary")?.anchor)
}

/// How long one check run re-reads count differences before leaving them
/// unclassified. A snapshot standing at the tip exists from each rebuild until
/// the next block, and the API rests 30 s between rebuilds
/// (`refresh_assets_cache_loop`); this waits for three of them.
#[cfg(not(test))]
const COUNT_SETTLE_WAIT: std::time::Duration = std::time::Duration::from_secs(100);
#[cfg(not(test))]
const COUNT_SETTLE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);
#[cfg(test)]
const COUNT_SETTLE_WAIT: std::time::Duration = std::time::Duration::from_millis(300);
#[cfg(test)]
const COUNT_SETTLE_INTERVAL: std::time::Duration = std::time::Duration::from_millis(10);

/// One reading of an asset's counts: its `/assets` row against the endpoints
/// that read the store live.
struct CountReading<T> {
    /// The block the list snapshot holding the row was built at.
    list_anchor: Option<AnchorRecord>,
    /// Every count on which the row and the live endpoints differ.
    differences: Vec<String>,
    /// What the reading fetched for the rest of the check.
    live: T,
}

/// The count differences of one check run, classified by the block they were
/// read at.
///
/// A list row and a detail are comparable only at one block. The first reading
/// of an asset is not bracketed; when it differs, the asset is re-read until a
/// reading agrees (the first one compared two blocks) or until the list
/// snapshot and the API's view before and after the live reads all stand at
/// the same block — a difference there is the index's.
#[derive(Default)]
struct CountSettlement {
    /// Assets whose first reading differed and a re-read agreed.
    agreed: u64,
    /// Assets whose difference was never read at one block.
    unsettled: Vec<String>,
    waited: std::time::Duration,
}

impl CountSettlement {
    /// Classify `first`, re-reading with `reread` while it differs (`None`:
    /// the asset is not on the list page any more). Pushes the finding when the
    /// difference stands at one block and returns the live side of the reading
    /// that decided the asset.
    fn resolve<T>(
        &mut self,
        ctx: &CheckContext,
        entity: &str,
        first: CountReading<T>,
        findings: &mut Vec<Finding>,
        mut reread: impl FnMut() -> anyhow::Result<Option<CountReading<T>>>,
    ) -> anyhow::Result<T> {
        if first.differences.is_empty() {
            return Ok(first.live);
        }
        let started = std::time::Instant::now();
        let budget = COUNT_SETTLE_WAIT.saturating_sub(self.waited);
        let mut last = first;
        let mut readings = 1u32;
        let unsettled = loop {
            let before = api_view_anchor(ctx)?;
            let reading = reread()?;
            let after = api_view_anchor(ctx)?;
            let views = match reading {
                Some(reading) => {
                    readings += 1;
                    if reading.differences.is_empty() {
                        self.agreed += 1;
                        self.waited += started.elapsed();
                        return Ok(reading.live);
                    }
                    let one_block = match (&reading.list_anchor, &before, &after) {
                        (Some(list), Some(before), Some(after))
                            if list == before && before == after =>
                        {
                            Some(list.clone())
                        }
                        _ => None,
                    };
                    if let Some(anchor) = one_block {
                        let mut details = reading.differences;
                        details.push(format!(
                            "every read at block {} ({})",
                            anchor.block_number, anchor.block_hash
                        ));
                        findings.push(Finding {
                            entity: entity.to_string(),
                            details,
                        });
                        self.waited += started.elapsed();
                        return Ok(reading.live);
                    }
                    let views = format!(
                        "{}, {}",
                        describe_list_anchor(&reading.list_anchor),
                        describe_view_anchors(&before, &after)
                    );
                    last = reading;
                    views
                }
                None => "its row left the list page".to_string(),
            };
            if started.elapsed() >= budget {
                break format!(
                    "{entity}: {} — not read at one block in {readings} reading(s) over {:.1}s \
                     (last: {views})",
                    last.differences.join("; "),
                    started.elapsed().as_secs_f64()
                );
            }
            std::thread::sleep(COUNT_SETTLE_INTERVAL);
        };
        self.waited += started.elapsed();
        self.unsettled.push(unsettled);
        Ok(last.live)
    }

    /// The check's result. A finding fails it; a difference never read at one
    /// block says nothing about the index, so it is inconclusive, not a pass;
    /// the re-reads that agreed stay on the result line.
    fn finish(self, checked: u64, findings: Vec<Finding>, pass_detail: String) -> CheckResult {
        let agreed = (self.agreed > 0).then(|| {
            format!(
                "{} asset(s) agreed on a re-read (the first read compared two blocks)",
                self.agreed
            )
        });
        let unsettled = (!self.unsettled.is_empty()).then(|| {
            format!(
                "{} asset(s) differ from their /assets row and no reading was taken at one \
                 block — rerun: {}",
                self.unsettled.len(),
                self.unsettled.join(" | ")
            )
        });
        if !findings.is_empty() {
            // The findings decide the status; what was left unclassified beside
            // them stays on the result line rather than being dropped.
            let notes: Vec<String> = agreed.into_iter().chain(unsettled).collect();
            return CheckResult {
                detail: (!notes.is_empty()).then(|| notes.join("; ")),
                ..CheckResult::fail(checked, findings)
            };
        }
        if let Some(unsettled) = unsettled {
            return CheckResult::inconclusive(unsettled);
        }
        CheckResult::pass_with_detail(
            checked,
            match agreed {
                Some(agreed) => format!("{pass_detail}, {agreed}"),
                None => pass_detail,
            },
        )
    }
}

fn describe_list_anchor(anchor: &Option<AnchorRecord>) -> String {
    match anchor {
        Some(anchor) => format!("list snapshot at block {}", anchor.block_number),
        None => "list snapshot spans more than one block".to_string(),
    }
}

fn describe_view_anchors(before: &Option<AnchorRecord>, after: &Option<AnchorRecord>) -> String {
    match (before, after) {
        (Some(before), Some(after)) if before == after => {
            format!("live reads at block {}", before.block_number)
        }
        (Some(before), Some(after)) => format!(
            "live reads between block {} ({}) and block {} ({})",
            before.block_number, before.block_hash, after.block_number, after.block_hash
        ),
        _ => "live reads on a store with no block".to_string(),
    }
}

/// One row of an address activity feed. Page one leads with the address's
/// tx-pool rows, which have no chain position yet (`blockNumber: null`) and
/// carry `poolStatus` instead; every committed row has its block.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddressActivityRecord {
    tx_hash: String,
    block_number: Option<i64>,
    pool_status: Option<String>,
    item_deltas: Vec<serde_json::Value>,
}

/// One party of a global activity row, with its item deltas.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct GlobalParticipantApiRecord {
    lock_hash: Option<String>,
    lock_hash_prefix: Option<String>,
    item_deltas: Vec<ItemDeltaApiRecord>,
}

/// One item delta of a party: the item by its kind and id (an identity's standard too), and its
/// signed change (a token's an exact decimal string, an object's or an identity's ±1).
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItemDeltaApiRecord {
    kind: String,
    type_script_hash: Option<String>,
    object_id: Option<String>,
    identity_id: Option<String>,
    standard: Option<String>,
    delta: serde_json::Value,
}

/// One item a row states once (lane feed, part 4): what it is, its movement, how many parties'
/// holdings of it changed and a token's amount moved.
#[derive(Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct RowItemApiRecord {
    kind: String,
    type_script_hash: Option<String>,
    object_id: Option<String>,
    identity_id: Option<String>,
    standard: Option<String>,
    movement: String,
    amount: Option<String>,
    parties: usize,
}

/// A feed row of `/activities`: it sends in full only the parties it draws, names every party of
/// its transaction by its short id (`partyIds`, `[id, tags]`) beside their count, and states its
/// items once (`items`).
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct GlobalActivityApiRecord {
    tx_hash: String,
    block_number: i64,
    participant_count: usize,
    party_ids: Vec<(String, u16)>,
    items: Vec<RowItemApiRecord>,
}

/// An unsigned integer of 256 bits, little-endian limbs: wide enough for any transaction's sum of
/// token amounts (each a u128), exact, for holding a row's stated amounts against its parties.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Wide([u64; 4]);

impl Wide {
    fn parse(digits: &str) -> anyhow::Result<Self> {
        anyhow::ensure!(
            !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()),
            "not a decimal amount: {digits:?}"
        );
        let mut value = Self::default();
        for digit in digits.bytes() {
            value = value.mul_add(10, u64::from(digit - b'0'))?;
        }
        Ok(value)
    }

    fn mul_add(self, factor: u64, addend: u64) -> anyhow::Result<Self> {
        let mut out = [0u64; 4];
        let mut carry = u128::from(addend);
        for (limb, value) in out.iter_mut().zip(self.0) {
            let wide = u128::from(value) * u128::from(factor) + carry;
            *limb = wide as u64;
            carry = wide >> 64;
        }
        anyhow::ensure!(carry == 0, "an amount past 256 bits");
        Ok(Self(out))
    }

    fn add(self, other: Self) -> anyhow::Result<Self> {
        let mut out = [0u64; 4];
        let mut carry = false;
        for (i, limb) in out.iter_mut().enumerate() {
            let (sum, over_a) = self.0[i].overflowing_add(other.0[i]);
            let (sum, over_b) = sum.overflowing_add(u64::from(carry));
            *limb = sum;
            carry = over_a || over_b;
        }
        anyhow::ensure!(!carry, "an amount past 256 bits");
        Ok(Self(out))
    }

    /// `self − other`, where `self ≥ other`.
    fn sub(self, other: Self) -> Self {
        let mut out = [0u64; 4];
        let mut borrow = false;
        for (i, limb) in out.iter_mut().enumerate() {
            let (diff, under_a) = self.0[i].overflowing_sub(other.0[i]);
            let (diff, under_b) = diff.overflowing_sub(u64::from(borrow));
            *limb = diff;
            borrow = under_a || under_b;
        }
        out.into()
    }

    fn decimal(self) -> String {
        const CHUNK: u64 = 10_000_000_000_000_000_000;
        let mut limbs = self.0;
        let mut chunks = Vec::new();
        loop {
            let mut remainder = 0u128;
            for limb in limbs.iter_mut().rev() {
                let value = (remainder << 64) | u128::from(*limb);
                *limb = (value / u128::from(CHUNK)) as u64;
                remainder = value % u128::from(CHUNK);
            }
            chunks.push(remainder as u64);
            if limbs.iter().all(|limb| *limb == 0) {
                break;
            }
        }
        let mut out = chunks.pop().unwrap_or(0).to_string();
        for chunk in chunks.iter().rev() {
            out.push_str(&format!("{chunk:019}"));
        }
        out
    }
}

impl From<[u64; 4]> for Wide {
    fn from(limbs: [u64; 4]) -> Self {
        Self(limbs)
    }
}

impl PartialOrd for Wide {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Wide {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.iter().rev().cmp(other.0.iter().rev())
    }
}

/// What every party of a transaction moves of each item, as a row states it (lane feed, part 4):
/// each item once in the order it first appears among the parties, each party's deltas of it
/// netted first; `parties` the parties whose holdings changed; `movement` `mint` where they gained
/// more than they gave, `burn` where they gave more, `transfer` where the two are equal; a token's
/// `amount` the larger of the two. Computed here from the transaction's own activity, the
/// verifier's own reading, to hold the route's statement against.
fn items_moved_by(parties: &[GlobalParticipantApiRecord]) -> anyhow::Result<Vec<RowItemApiRecord>> {
    type Key = (
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let key = |d: &ItemDeltaApiRecord| -> Key {
        (
            d.kind.clone(),
            d.type_script_hash.clone(),
            d.object_id.clone(),
            d.identity_id.clone(),
            d.standard.clone(),
        )
    };
    let mut totals: Vec<(Key, Wide, Wide, usize)> = Vec::new();
    for party in parties {
        let mut nets: Vec<(Key, Wide, Wide)> = Vec::new();
        for delta in &party.item_deltas {
            let text = match &delta.delta {
                serde_json::Value::String(text) => text.clone(),
                serde_json::Value::Number(number) => number.to_string(),
                other => anyhow::bail!("an item delta of {other}"),
            };
            let (negative, digits) = match text.strip_prefix('-') {
                Some(digits) => (true, digits),
                None => (false, text.as_str()),
            };
            let amount = Wide::parse(digits)?;
            let k = key(delta);
            let at = match nets.iter().position(|(n, _, _)| *n == k) {
                Some(at) => at,
                None => {
                    nets.push((k, Wide::default(), Wide::default()));
                    nets.len() - 1
                }
            };
            let (_, gained, gave) = &mut nets[at];
            if negative {
                *gave = gave.add(amount)?;
            } else {
                *gained = gained.add(amount)?;
            }
        }
        for (k, gained, gave) in nets {
            let at = match totals.iter().position(|(t, _, _, _)| *t == k) {
                Some(at) => at,
                None => {
                    totals.push((k, Wide::default(), Wide::default(), 0));
                    totals.len() - 1
                }
            };
            let (_, received, sent, movers) = &mut totals[at];
            match gained.cmp(&gave) {
                std::cmp::Ordering::Greater => *received = received.add(gained.sub(gave))?,
                std::cmp::Ordering::Less => *sent = sent.add(gave.sub(gained))?,
                std::cmp::Ordering::Equal => continue,
            }
            *movers += 1;
        }
    }
    Ok(totals
        .into_iter()
        .map(
            |(
                (kind, type_script_hash, object_id, identity_id, standard),
                received,
                sent,
                parties,
            )| {
                let movement = match received.cmp(&sent) {
                    std::cmp::Ordering::Greater => "mint",
                    std::cmp::Ordering::Less => "burn",
                    std::cmp::Ordering::Equal => "transfer",
                };
                let amount = (kind == "token").then(|| std::cmp::max(received, sent).decimal());
                RowItemApiRecord {
                    kind,
                    type_script_hash,
                    object_id,
                    identity_id,
                    standard,
                    movement: movement.to_string(),
                    amount,
                    parties,
                }
            },
        )
        .collect())
}

/// A transaction's own activity (`/transactions/{hash}/activity`): every party in full.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct TransactionActivityApiRecord {
    participant_count: usize,
    participants: Vec<GlobalParticipantApiRecord>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddressTxHashRecord {
    tx_hash: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct TokenTransferApiRecord {
    tx_hash: String,
    block_number: i64,
    from_lock_hash: Option<String>,
    to_lock_hash: String,
    amount: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SporeClusterApiRecord {
    cluster_id: String,
}

#[derive(Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SporeApiRecord {
    spore_id: String,
    owner_lock_hash: String,
    cluster_id: Option<String>,
    is_live: bool,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssetListApiRecord {
    id: String,
    asset_type: String,
    standard: String,
    holders_count: i64,
}

/// Object supply counts items ever created; liveCount counts surviving items.
/// transfersCount is token-only and is not part of the object wire contract.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ObjectAssetListApiRecord {
    #[serde(flatten)]
    asset: AssetListApiRecord,
    total_supply: String,
    live_count: i64,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddressBalanceApiRecord {
    balance: String,
    live_cells_count: i64,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct NftCollectionDetailApiRecord {
    collection_id: String,
    total_count: i64,
    live_count: i64,
    holders_count: i64,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct TokenDetailApiRecord {
    type_script_hash: String,
    holders_count: i64,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SporeClusterDetailApiRecord {
    cluster_id: String,
    holders_count: i64,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct TokenHolderApiRecord {
    lock_script_hash: String,
    balance: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct NftHolderApiRecord {
    lock_script_hash: String,
    item_count: i64,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddressDetailApiRecord {
    lock_script_hash: String,
    live_cells_count: i64,
    transactions_count: i64,
    recent_activities_count: i64,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddressTokenApiRecord {
    type_script_hash: String,
    balance: String,
}

/// Simple chart point with a single value (e.g. transaction-count).
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChartDataPoint {
    date: String,
    value: String,
    #[serde(default)]
    value2: Option<String>,
}

/// Stacked chart point with named series (e.g. cell-count, total-supply).
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct StackedChartDataPoint {
    date: String,
    values: std::collections::HashMap<String, String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SecondaryIssuancePoint {
    date: String,
    values: std::collections::HashMap<String, String>,
    protocol_total_shannons: Option<String>,
    phase1_compensation_shannons: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct MinerDistributionDataPoint {
    miner_lock_hash: String,
    address: Option<String>,
    blocks_mined: i64,
    percentage: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct MinerDistributionResponse {
    data: Vec<MinerDistributionDataPoint>,
    total_blocks: i64,
}

/// Fetch network stats (used by multiple fast checks).
fn fetch_network_stats(ctx: &CheckContext) -> anyhow::Result<NetworkStats> {
    api_get(ctx, "statistics/network")
}

fn sampling_tip_from_stats(stats: &NetworkStats) -> anyhow::Result<u64> {
    let candidates = [
        stats.latest_block,
        stats.sync_status.synced_block,
        stats.sync_status.tip_block,
    ];
    let tip = candidates
        .into_iter()
        .filter(|v| *v >= 0)
        .min()
        .ok_or_else(|| anyhow::anyhow!(
            "cannot sample API checks before genesis: latest_block={}, synced_block={}, tip_block={}",
            stats.latest_block, stats.sync_status.synced_block, stats.sync_status.tip_block
        ))?;
    Ok(tip as u64)
}

fn normalize_hex_key(raw: &str) -> String {
    let trimmed = raw.trim();
    trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed)
        .to_ascii_lowercase()
}

fn address_balance_sample_bucket(live_cells_count: usize) -> usize {
    match live_cells_count {
        0..=1 => 0,
        2..=10 => 1,
        11..=100 => 2,
        _ => 3,
    }
}

/// Select a reproducible, cardinality-diverse set of addresses while placing
/// a hard bound on the work performed by the sampling-tier balance check.
///
/// Candidate data is deduplicated by lock hash before sampling. No cells are
/// sampled within an address: once selected, all of that address's live cells
/// are checked exactly.
fn select_address_balance_samples(
    candidates: Vec<AddressCandidateResponse>,
    requested: usize,
    seed: u64,
) -> anyhow::Result<Vec<AddressCandidateResponse>> {
    if requested == 0 {
        return Ok(Vec::new());
    }

    let mut seen = std::collections::HashMap::<String, (i64, i64)>::new();
    let mut buckets: [Vec<AddressCandidateResponse>; 4] = std::array::from_fn(|_| Vec::new());

    for candidate in candidates {
        let normalized_hash = normalize_hex_key(&candidate.lock_script_hash);
        let decoded_hash = hex::decode(&normalized_hash).map_err(|e| {
            anyhow::anyhow!(
                "invalid address candidate lock hash '{}': {}",
                candidate.lock_script_hash,
                e
            )
        })?;
        if decoded_hash.len() != 32 {
            anyhow::bail!(
                "invalid address candidate lock hash length: lock_hash={}, bytes={}",
                candidate.lock_script_hash,
                decoded_hash.len()
            );
        }
        if candidate.live_cells_count < 0 {
            anyhow::bail!(
                "negative address candidate liveCellsCount: lock_hash={}, live_cells_count={}",
                candidate.lock_script_hash,
                candidate.live_cells_count
            );
        }
        if candidate.transactions_count < 0 {
            anyhow::bail!(
                "negative address candidate transactionsCount: lock_hash={}, transactions_count={}",
                candidate.lock_script_hash,
                candidate.transactions_count
            );
        }

        let metrics = (candidate.live_cells_count, candidate.transactions_count);
        if let Some(previous) = seen.get(&normalized_hash) {
            if *previous != metrics {
                anyhow::bail!(
                    "conflicting duplicate address candidate: lock_hash={}, first_live_cells={}, first_transactions={}, duplicate_live_cells={}, duplicate_transactions={}",
                    candidate.lock_script_hash,
                    previous.0,
                    previous.1,
                    candidate.live_cells_count,
                    candidate.transactions_count
                );
            }
            continue;
        }
        seen.insert(normalized_hash, metrics);

        let live_cells_count = usize::try_from(candidate.live_cells_count).map_err(|e| {
            anyhow::anyhow!(
                "address candidate liveCellsCount does not fit usize: lock_hash={}, live_cells_count={}, error={}",
                candidate.lock_script_hash,
                candidate.live_cells_count,
                e
            )
        })?;
        if live_cells_count > ADDRESS_BALANCE_MAX_LIVE_CELLS_PER_SAMPLE
            || candidate.transactions_count > ADDRESS_BALANCE_MAX_TXS_PER_SAMPLE
        {
            continue;
        }

        buckets[address_balance_sample_bucket(live_cells_count)].push(candidate);
    }

    let mut sampler = LcgSampler::new(seed.wrapping_add(0xA44D_5233_5A11_9EED));
    for bucket in &mut buckets {
        sampler.shuffle(bucket);
    }

    let requested = requested.min(ADDRESS_BALANCE_SAMPLE_MAX);
    let mut selected = Vec::with_capacity(requested);
    let mut positions = [0usize; 4];
    let mut selected_live_cells = 0usize;
    let mut selected_transactions = 0i64;

    while selected.len() < requested {
        let mut selected_in_round = false;
        for bucket_index in 0..buckets.len() {
            while let Some(candidate) = buckets[bucket_index].get(positions[bucket_index]) {
                positions[bucket_index] += 1;
                let live_cells_count = usize::try_from(candidate.live_cells_count).map_err(|e| {
                    anyhow::anyhow!(
                        "selected liveCellsCount does not fit usize: lock_hash={}, live_cells_count={}, error={}",
                        candidate.lock_script_hash,
                        candidate.live_cells_count,
                        e
                    )
                })?;
                let next_live_cells = selected_live_cells
                    .checked_add(live_cells_count)
                    .ok_or_else(|| {
                        anyhow::anyhow!("address balance sample live-cell budget overflow")
                    })?;
                let next_transactions = selected_transactions
                    .checked_add(candidate.transactions_count)
                    .ok_or_else(|| {
                        anyhow::anyhow!("address balance sample transaction budget overflow")
                    })?;
                if next_live_cells > ADDRESS_BALANCE_MAX_TOTAL_LIVE_CELLS
                    || next_transactions > ADDRESS_BALANCE_MAX_TOTAL_TXS
                {
                    continue;
                }

                selected_live_cells = next_live_cells;
                selected_transactions = next_transactions;
                selected.push(candidate.clone());
                selected_in_round = true;
                break;
            }

            if selected.len() >= requested {
                break;
            }
        }
        if !selected_in_round {
            break;
        }
    }

    Ok(selected)
}

/// Parse an exact aggregate token balance. Holder balances may sum many u128 cells.
fn parse_token_balance_strict(raw: &str, field_name: &str) -> anyhow::Result<TokenBalance> {
    raw.parse::<TokenBalance>()
        .map_err(|e| anyhow::anyhow!("invalid {} '{}': {}", field_name, raw, e))
}

/// Parse a signed UDT delta decimal string (e.g. "-1000", "222...784") into
/// (magnitude, negative). A party's net of a token is a sum of cell amounts:
/// it does not fit i128, and a valid chain takes it above u128 (owner mode),
/// so the magnitude is the wide type, carried with its sign. "0"/"-0"
/// normalize to (0, false). (It was parsed as a u128, as a transfer's amount
/// was: a sum above it failed this check's own parse.)
fn parse_signed_decimal(raw: &str, field_name: &str) -> anyhow::Result<(TokenBalance, bool)> {
    let (neg, digits) = match raw.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, raw),
    };
    let magnitude = parse_token_balance_strict(digits, field_name)
        .map_err(|e| anyhow::anyhow!("invalid {} '{}': {:#}", field_name, raw, e))?;
    let negative = !magnitude.is_zero() && neg;
    Ok((magnitude, negative))
}

/// Render a signed-magnitude value as a canonical decimal string ("0", "130", "-100").
fn signed_decimal_string(magnitude: &TokenBalance, negative: bool) -> String {
    if negative && !magnitude.is_zero() {
        format!("-{}", magnitude)
    } else {
        magnitude.to_string()
    }
}

#[derive(Clone)]
struct AddressCountSnapshot {
    lock_script_hash: String,
    live_cells_count: i64,
    transactions_count: i64,
    recent_activities_count: i64,
    tx_total: i64,
    live_cell_total: i64,
}

fn fetch_address_count_snapshot(
    ctx: &CheckContext,
    holder_lock_hash: &str,
) -> anyhow::Result<AddressCountSnapshot> {
    let address: AddressDetailApiRecord = api_get(ctx, &format!("addresses/{}", holder_lock_hash))?;

    // Read the pre-computed totals exposed by the transaction and live-cell
    // endpoints instead of paginating through every record.
    let tx_page: CursorPageWithTotal<serde_json::Value> = api_get(
        ctx,
        &format!("addresses/{}/transactions?limit=1", holder_lock_hash),
    )?;
    // Address activities are a different set from address transactions
    // (cellbase rows are absent); their `total` subtracts the persisted
    // cellbase count, which `address_cellbase_count_consistency` verifies.
    // Here, probe the endpoint and its cursor contract for every sampled holder.
    let _: CursorPage<serde_json::Value> = api_get(
        ctx,
        &format!("addresses/{}/activities?limit=1", holder_lock_hash),
    )?;
    let live_cell_page: CursorPageWithTotal<serde_json::Value> = api_get(
        ctx,
        &format!("cells/live?lock_script_hash={}&limit=1", holder_lock_hash),
    )?;

    let tx_total = tx_page.total.ok_or_else(|| {
        anyhow::anyhow!(
            "transactions endpoint missing total for {}",
            holder_lock_hash
        )
    })?;
    let live_cell_total = live_cell_page.total.ok_or_else(|| {
        anyhow::anyhow!("live cells endpoint missing total for {}", holder_lock_hash)
    })?;

    Ok(AddressCountSnapshot {
        lock_script_hash: address.lock_script_hash,
        live_cells_count: address.live_cells_count,
        transactions_count: address.transactions_count,
        recent_activities_count: address.recent_activities_count,
        tx_total,
        live_cell_total,
    })
}

fn address_count_mismatch_details(
    holder_lock_hash: &str,
    snapshot: &AddressCountSnapshot,
) -> Vec<String> {
    let mut details = vec![];
    if normalize_hex_key(&snapshot.lock_script_hash) != normalize_hex_key(holder_lock_hash) {
        details.push(format!(
            "address lock_script_hash mismatch: address=0x{}, holder=0x{}",
            normalize_hex_key(&snapshot.lock_script_hash),
            normalize_hex_key(holder_lock_hash)
        ));
    }
    if snapshot.transactions_count != snapshot.recent_activities_count {
        details.push(format!(
            "address transactionsCount={} != recentActivitiesCount={}",
            snapshot.transactions_count, snapshot.recent_activities_count
        ));
    }
    if snapshot.tx_total != snapshot.transactions_count {
        details.push(format!(
            "transactions endpoint total={} != address transactionsCount={}",
            snapshot.tx_total, snapshot.transactions_count
        ));
    }
    if snapshot.live_cell_total != snapshot.live_cells_count {
        details.push(format!(
            "live cells endpoint total={} != address liveCellsCount={}",
            snapshot.live_cell_total, snapshot.live_cells_count
        ));
    }
    details
}

fn token_holder_balance_mismatch_details(
    ctx: &CheckContext,
    token_type_hash: &str,
    holder_lock_hash: &str,
    holder_balance: &str,
) -> anyhow::Result<Vec<String>> {
    let mut details = vec![];
    let holder_balance_value = parse_token_balance_strict(holder_balance, "token holder balance")?;
    let token_key = normalize_hex_key(token_type_hash);

    // The address-tokens list is sorted by balance DESC, so a holder with
    // more than ADDRESS_TOKENS_LIMIT (100) distinct tokens can legitimately
    // have the target token beyond page 1 — e.g. a whale wallet whose other
    // positions have larger raw balances than this token. Paginate through
    // the full list until we find the target or exhaust the pages.
    let mut cursor: Option<String> = None;
    let mut pages_scanned = 0usize;
    let mut found_balance: Option<TokenBalance> = None;
    loop {
        let path = match cursor.as_deref() {
            Some(c) => format!(
                "addresses/{}/tokens?limit={}&cursor={}",
                holder_lock_hash, ADDRESS_TOKENS_LIMIT, c
            ),
            None => format!(
                "addresses/{}/tokens?limit={}",
                holder_lock_hash, ADDRESS_TOKENS_LIMIT
            ),
        };
        let page: CursorPage<AddressTokenApiRecord> = api_get(ctx, &path)?;
        pages_scanned += 1;

        if let Some(entry) = page
            .data
            .iter()
            .find(|entry| normalize_hex_key(&entry.type_script_hash) == token_key)
        {
            found_balance = Some(parse_token_balance_strict(
                &entry.balance,
                "address token balance",
            )?);
            break;
        }

        match page.next_cursor {
            Some(next) => {
                if pages_scanned >= ADDRESS_TOKENS_MAX_PAGES {
                    details.push(format!(
                        "address tokens scan exceeded cap of {} pages (~{} tokens) without finding 0x{}",
                        ADDRESS_TOKENS_MAX_PAGES,
                        ADDRESS_TOKENS_MAX_PAGES * ADDRESS_TOKENS_LIMIT,
                        token_key
                    ));
                    return Ok(details);
                }
                cursor = Some(next);
            }
            None => break,
        }
    }

    match found_balance {
        Some(address_balance) => {
            if address_balance != holder_balance_value {
                details.push(format!(
                    "token balance mismatch: holders={} address_tokens={}",
                    holder_balance_value, address_balance
                ));
            }
        }
        None => {
            details.push(format!(
                "address tokens list missing token 0x{} after scanning {} page(s)",
                token_key, pages_scanned
            ));
        }
    }

    Ok(details)
}

fn load_address_snapshot(
    ctx: &CheckContext,
    cache: &mut std::collections::HashMap<String, AddressCountSnapshot>,
    holder_lock_hash: &str,
) -> anyhow::Result<AddressCountSnapshot> {
    let holder_key = normalize_hex_key(holder_lock_hash);
    if holder_key.is_empty() {
        anyhow::bail!("holder lock script hash is empty");
    }
    if let Some(snapshot) = cache.get(&holder_key) {
        return Ok(snapshot.clone());
    }

    let snapshot = fetch_address_count_snapshot(ctx, holder_lock_hash)?;
    cache.insert(holder_key, snapshot.clone());
    Ok(snapshot)
}

/// The block of a committed activity row, or `None` for a tx-pool row (not
/// chain data: it has no transfer rows until it commits). The feed's contract
/// is that a pool row is told apart by `poolStatus` alone and appears only in
/// page one's leading segment, so any other shape is an API bug, not a row
/// to skip.
fn committed_activity_block(
    activity: &AddressActivityRecord,
    lock_script_hash: &str,
    on_cursor_page: bool,
) -> anyhow::Result<Option<i64>> {
    match (activity.block_number, activity.pool_status.as_deref()) {
        (Some(block_number), None) => Ok(Some(block_number)),
        (None, Some(_)) if on_cursor_page => anyhow::bail!(
            "tx-pool activity row on a cursor page of address {}: tx_hash={} (pool rows are \
             a page-one-only segment)",
            lock_script_hash,
            activity.tx_hash
        ),
        (None, Some(_)) => Ok(None),
        (None, None) => anyhow::bail!(
            "activity row of address {} has neither blockNumber nor poolStatus: tx_hash={}",
            lock_script_hash,
            activity.tx_hash
        ),
        (Some(block_number), Some(status)) => anyhow::bail!(
            "tx-pool activity row of address {} carries a block number: tx_hash={} \
             poolStatus={status} blockNumber={block_number}",
            lock_script_hash,
            activity.tx_hash
        ),
    }
}

fn extract_activity_token_deltas(
    activity: &AddressActivityRecord,
) -> anyhow::Result<Vec<(String, (TokenBalance, bool))>> {
    let mut deltas = Vec::new();

    for item in &activity.item_deltas {
        if item.get("kind").and_then(|v| v.as_str()) != Some("token") {
            continue;
        }

        let Some(type_hash) = item.get("typeScriptHash").and_then(|v| v.as_str()) else {
            continue;
        };
        let delta_raw = item.get("delta").and_then(|v| v.as_str()).ok_or_else(|| {
            anyhow::anyhow!("token activity missing delta: tx_hash={}", activity.tx_hash)
        })?;
        let delta = parse_signed_decimal(delta_raw, "token activity delta")?;

        deltas.push((normalize_hex_key(type_hash), delta));
    }

    Ok(deltas)
}

fn apply_transfer_delta_to_lookup(
    lookup: &mut std::collections::HashMap<(String, String, String), (TokenBalance, TokenBalance)>,
    token_type_hash: &str,
    transfer: &TokenTransferApiRecord,
) -> anyhow::Result<()> {
    let token_key = normalize_hex_key(token_type_hash);
    let tx_key = normalize_hex_key(&transfer.tx_hash);
    let amount = parse_token_balance_strict(&transfer.amount, "token transfer amount")?;

    // Per (token, tx, lock) net delta carried as (received, sent) sums in the wide type; the
    // signed net is derived by difference at comparison time.
    let to_lock_key = normalize_hex_key(&transfer.to_lock_hash);
    if !to_lock_key.is_empty() {
        let key = (token_key.clone(), tx_key.clone(), to_lock_key);
        let entry = lookup.entry(key).or_default();
        entry.0 = entry.0.checked_add(&amount).ok_or_else(|| {
            anyhow::anyhow!(
                "token transfer received overflow: tx_hash={}, token_type_hash={}",
                transfer.tx_hash,
                token_type_hash
            )
        })?;
    }

    if let Some(from_lock_hash) = transfer.from_lock_hash.as_deref() {
        let from_lock_key = normalize_hex_key(from_lock_hash);
        if !from_lock_key.is_empty() {
            let key = (token_key, tx_key, from_lock_key);
            let entry = lookup.entry(key).or_default();
            entry.1 = entry.1.checked_add(&amount).ok_or_else(|| {
                anyhow::anyhow!(
                    "token transfer sent overflow: tx_hash={}, token_type_hash={}",
                    transfer.tx_hash,
                    token_type_hash
                )
            })?;
        }
    }

    Ok(())
}

fn sample_indices_with_cap(seed: u64, total: usize, desired: usize, cap: usize) -> Vec<usize> {
    if total == 0 || desired == 0 || cap == 0 {
        return vec![];
    }
    let target = desired.min(cap).min(total);
    if target == total {
        return (0..total).collect();
    }
    let mut sampler = LcgSampler::new(seed);
    sampler
        .sample_range(target, total as u64)
        .into_iter()
        .map(|v| v as usize)
        .collect()
}

// ============================================
// FAST CHECKS (F1-F8)
// ============================================

/// F1: GET /statistics/network returns 200, latestBlock > 0.
pub struct ApiReachable;

impl Check for ApiReachable {
    fn name(&self) -> &'static str {
        "api_reachable"
    }
    fn description(&self) -> &'static str {
        "API reachable, latestBlock > 0"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Fast
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let stats = fetch_network_stats(ctx)?;
        if stats.latest_block > 0 {
            Ok(CheckResult::pass_with_detail(
                1,
                format!(
                    "latestBlock = #{}",
                    format_number(stats.latest_block as u64)
                ),
            ))
        } else {
            Ok(CheckResult::fail(
                1,
                vec![Finding {
                    entity: "api".to_string(),
                    details: vec![format!(
                        "latestBlock = {}, expected > 0",
                        stats.latest_block
                    )],
                }],
            ))
        }
    }
}

/// F2: syncStatus.isSyncing == false, lag <= 100 blocks.
pub struct SyncComplete;

impl Check for SyncComplete {
    fn name(&self) -> &'static str {
        "sync_complete"
    }
    fn description(&self) -> &'static str {
        "Sync complete (isSyncing=false, lag <= 100 blocks)"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Fast
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let stats = fetch_network_stats(ctx)?;
        let ss = &stats.sync_status;
        let lag = ss.tip_block - ss.synced_block;
        let findings = sync_complete_findings(ss);

        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                1,
                if lag == 0 {
                    format!("synced to #{}", format_number(ss.synced_block as u64))
                } else {
                    format!(
                        "near tip: synced #{} (lag {} blocks)",
                        format_number(ss.synced_block as u64),
                        format_number(lag as u64),
                    )
                },
            ))
        } else {
            Ok(CheckResult::fail(1, findings))
        }
    }
}

fn sync_complete_findings(ss: &SyncStatus) -> Vec<Finding> {
    let mut findings = vec![];
    let lag = ss.tip_block - ss.synced_block;
    if lag < 0 {
        findings.push(Finding {
            entity: "sync_status".to_string(),
            details: vec![format!(
                "synced block ahead of tip (synced={}, tip={}, lag={})",
                ss.synced_block, ss.tip_block, lag
            )],
        });
    }

    if ss.is_syncing {
        findings.push(Finding {
            entity: "sync_status".to_string(),
            details: vec![format!(
                "isSyncing=true (synced={}, tip={}, lag={})",
                ss.synced_block, ss.tip_block, lag,
            )],
        });
    }

    if lag > SYNC_COMPLETE_MAX_LAG_BLOCKS {
        findings.push(Finding {
            entity: "sync_status".to_string(),
            details: vec![format!(
                "lag {} > {} blocks (synced={}, tip={})",
                lag, SYNC_COMPLETE_MAX_LAG_BLOCKS, ss.synced_block, ss.tip_block,
            )],
        });
    }

    findings
}

/// F3: GET /blocks/0 returns valid genesis block.
pub struct GenesisBlock;

impl Check for GenesisBlock {
    fn name(&self) -> &'static str {
        "genesis_block"
    }
    fn description(&self) -> &'static str {
        "Block 0 exists with valid genesis hash"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Fast
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let block: BlockResponse = api_get(ctx, "blocks/0")?;

        if block.number != 0 {
            return Ok(CheckResult::fail(
                1,
                vec![Finding {
                    entity: "block_0".to_string(),
                    details: vec![format!("number = {}, expected 0", block.number)],
                }],
            ));
        }
        if block.hash.is_empty() {
            return Ok(CheckResult::fail(
                1,
                vec![Finding {
                    entity: "block_0".to_string(),
                    details: vec!["hash is empty".to_string()],
                }],
            ));
        }

        Ok(CheckResult::pass_with_detail(
            1,
            format!("hash={}", &block.hash[..18]),
        ))
    }
}

/// F4: GET /blocks/{latestBlock} exists, transactionsCount > 0.
pub struct TipBlock;

impl Check for TipBlock {
    fn name(&self) -> &'static str {
        "tip_block"
    }
    fn description(&self) -> &'static str {
        "Tip block exists with transactionsCount > 0"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Fast
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let stats = fetch_network_stats(ctx)?;
        let tip = stats.latest_block;

        let block: BlockResponse = api_get(ctx, &format!("blocks/{}", tip))?;

        let mut findings = vec![];
        if block.transactions_count <= 0 {
            findings.push(Finding {
                entity: format!("block_{}", tip),
                details: vec![format!(
                    "transactionsCount = {}, expected > 0",
                    block.transactions_count,
                )],
            });
        }

        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                1,
                format!(
                    "tip #{}, {} txs",
                    format_number(tip as u64),
                    block.transactions_count
                ),
            ))
        } else {
            Ok(CheckResult::fail(1, findings))
        }
    }
}

/// F5: GET /forks/recent → deepFork.detected == false.
pub struct DeepForkClear;

impl Check for DeepForkClear {
    fn name(&self) -> &'static str {
        "deep_fork_clear"
    }
    fn description(&self) -> &'static str {
        "No unresolved deep fork detected"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Fast
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let stats = fetch_network_stats(ctx)?;
        if !stats.deep_fork_status.detected {
            Ok(CheckResult::pass(1))
        } else {
            Ok(CheckResult::fail(
                1,
                vec![Finding {
                    entity: "deep_fork".to_string(),
                    details: vec!["deep_fork_status.detected = true".to_string()],
                }],
            ))
        }
    }
}

/// F6: GET /dao/statistics → totalDeposited > 0, estimatedApc > 0, liveCellsCount > 0.
pub struct DaoStatisticsSane;

impl Check for DaoStatisticsSane {
    fn name(&self) -> &'static str {
        "dao_statistics_sane"
    }
    fn description(&self) -> &'static str {
        "DAO statistics: deposits > 0, APC > 0, live DAO cells > 0"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Fast
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let dao: DaoStatisticsResponse = api_get(ctx, "dao/statistics")?;
        let mut findings = vec![];

        let total_deposited: f64 = match dao.total_deposited.parse() {
            Ok(v) => v,
            Err(_) => {
                findings.push(Finding {
                    entity: "dao_statistics".to_string(),
                    details: vec![format!(
                        "could not parse totalDeposited: '{}'",
                        dao.total_deposited
                    )],
                });
                return Ok(CheckResult::fail(1, findings));
            }
        };
        if total_deposited <= 0.0 {
            findings.push(Finding {
                entity: "dao_statistics".to_string(),
                details: vec![format!("totalDeposited = {}", dao.total_deposited)],
            });
        }

        let apc: f64 = match dao.estimated_apc.parse() {
            Ok(v) => v,
            Err(_) => {
                findings.push(Finding {
                    entity: "dao_statistics".to_string(),
                    details: vec![format!(
                        "could not parse estimatedApc: '{}'",
                        dao.estimated_apc
                    )],
                });
                return Ok(CheckResult::fail(1, findings));
            }
        };
        if apc <= 0.0 {
            findings.push(Finding {
                entity: "dao_statistics".to_string(),
                details: vec![format!("estimatedApc = {}", dao.estimated_apc)],
            });
        }

        if dao.live_cells_count <= 0 {
            findings.push(Finding {
                entity: "dao_statistics".to_string(),
                details: vec![format!("liveCellsCount = {}", dao.live_cells_count)],
            });
        }

        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                1,
                format!(
                    "deposited={}, apc={}%, deposits={}",
                    dao.total_deposited, dao.estimated_apc, dao.live_cells_count
                ),
            ))
        } else {
            Ok(CheckResult::fail(1, findings))
        }
    }
}

/// F7: The latest completed-day burnt gap equals the active network's
/// persisted genesis economic baseline.
///
/// The verify harness is purely API-backed and has no store handle, so this
/// check observes the baseline through the API rather than reading
/// `store.get_genesis_baseline()` directly:
///  - Presence: both `/charts/total-supply` and `/charts/secondary-issuance`
///    are derived from `GenesisBaseline` on the API side and fail-fast if it
///    was never derived, so a successful fetch proves the baseline is present.
///  - Value: `total-supply.burnt - secondary-issuance.burnt` isolates the
///    genesis burnt and is compared with `/dao/statistics.genesisBaselineBurnt`,
///    read from the same canonical persisted baseline.
///
/// Both endpoints publish only complete UTC+8 days from the same indexed DAO
/// daily snapshot history. Their day boundaries depend on the indexed monotone
/// chain-time calendar; this check does not independently re-verify that clock.
///
/// This is the Fast-tier counterpart to S17 (`BurntSupplyGenesisInvariant`),
/// which checks every overlapping completed date.
pub struct GenesisBaselineBurntInvariant;

impl Check for GenesisBaselineBurntInvariant {
    fn name(&self) -> &'static str {
        "genesis_baseline_burnt_invariant"
    }
    fn description(&self) -> &'static str {
        "Latest completed-day burnt gap equals exact genesis burnt (shannons)"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Fast
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let supply: ChartWrapper<StackedChartDataPoint> = api_get(ctx, "charts/total-supply")?;
        let secondary: ChartWrapper<StackedChartDataPoint> =
            api_get(ctx, "charts/secondary-issuance")?;
        let BurntGapEvidence { gaps, mut findings } =
            exact_burnt_gaps(ctx, &supply.data, &secondary.data)?;
        if let Some((date, gap)) = gaps.last() {
            let expected = genesis_baseline_burnt(ctx)?;
            if *gap != expected {
                findings.push(Finding {
                    entity: date.clone(),
                    details: vec![format!("genesis burnt gap = {gap} shannons, persisted genesis baseline = {expected} shannons")],
                });
            }
        }
        let checked = u64::from(!gaps.is_empty());
        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                checked,
                if let Some((date, gap)) = gaps.last() {
                    format!("genesis burnt = {gap} shannons at {date}; indexed calendar is the chart's day-boundary dependency")
                } else {
                    "no completed DAO snapshot day yet; supply, secondary and deposit charts are empty".to_string()
                },
            ))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

/// F8: `cell_by_data_hash` files a row exactly for a code cell
/// (`keys::is_code_cell`: data that starts with the ELF magic; a Type ID cell
/// holding state is not code), on chain data from the node:
///
/// - the hash of empty data names no row — an empty cell is never code (a
///   bulk build used to file every empty-data cell under it, D-2);
/// - every output of the genesis block (the system scripts' binaries, their
///   dep group, the secp256k1 data, the issuance cells) is named by a row
///   under the hash of its data iff it is a code cell.
///
/// Read through the bounded raw export `GET /verify/data-hash-rows`, which
/// also fails on a dangling row.
pub struct DataHashIndexFilesOnlyCodeCells;

/// Rows the check asks for under one data hash: enough to name the offending
/// cells, and to find a genesis output (block 0 rows sort first).
const DATA_HASH_ROWS_SAMPLE: usize = 16;

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DataHashRowsPage {
    rows: Vec<DataHashRowEvidence>,
    complete: bool,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DataHashRowEvidence {
    tx_hash: String,
    output_index: i64,
    created_at_block: i64,
    live: bool,
    data_size: i64,
}

impl DataHashRowEvidence {
    fn describe(&self) -> String {
        format!(
            "{}:{} filed at block {} ({}, data_size {})",
            self.tx_hash,
            self.output_index,
            self.created_at_block,
            if self.live { "live" } else { "consumed" },
            self.data_size
        )
    }
}

/// One output of a node block: its outpoint and data, as the node's JSON
/// carries them.
struct NodeOutput {
    tx_hash: String,
    index: i64,
    data: Vec<u8>,
}

/// Every output of a `get_block_by_number` result; any malformed field is an
/// error naming it.
fn node_block_outputs(block: &serde_json::Value) -> anyhow::Result<Vec<NodeOutput>> {
    let txs = block["transactions"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("node block has no transactions array"))?;
    let mut outputs = Vec::new();
    for tx in txs {
        let tx_hash = tx["hash"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("node transaction has no hash"))?
            .to_ascii_lowercase();
        let cells = tx["outputs"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("node transaction {tx_hash} has no outputs"))?;
        let data = tx["outputs_data"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("node transaction {tx_hash} has no outputs_data"))?;
        anyhow::ensure!(
            cells.len() == data.len(),
            "node transaction {tx_hash} has {} outputs but {} outputs_data",
            cells.len(),
            data.len()
        );
        for (index, data) in data.iter().enumerate() {
            let data = data
                .as_str()
                .and_then(|hex| hex::decode(hex.trim_start_matches("0x")).ok())
                .ok_or_else(|| {
                    anyhow::anyhow!("node output {tx_hash}:{index} has malformed data")
                })?;
            outputs.push(NodeOutput {
                tx_hash: tx_hash.clone(),
                index: index as i64,
                data,
            });
        }
    }
    Ok(outputs)
}

impl Check for DataHashIndexFilesOnlyCodeCells {
    fn name(&self) -> &'static str {
        "data_hash_index_only_code_cells"
    }
    fn description(&self) -> &'static str {
        "cell_by_data_hash files a row iff the cell is a code cell (the empty-data hash names \
         none; every genesis output is checked both ways)"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Fast
    }
    fn requires_rpc(&self) -> bool {
        true
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let rpc_url = ctx
            .rpc_url
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("data_hash_index_only_code_cells needs --rpc-url"))?;
        let rows_under = |data_hash: &[u8; 32]| -> anyhow::Result<DataHashRowsPage> {
            api_get(
                ctx,
                &format!(
                    "verify/data-hash-rows?data_hash=0x{}&limit={DATA_HASH_ROWS_SAMPLE}",
                    hex::encode(data_hash)
                ),
            )
        };
        let mut findings = Vec::new();
        let mut checked = 1u64;

        let empty_data_hash = crate::parser::script::ScriptParser::compute_data_hash(&[]);
        let page = rows_under(&empty_data_hash)?;
        if !page.rows.is_empty() {
            let mut details: Vec<String> = page
                .rows
                .iter()
                .map(DataHashRowEvidence::describe)
                .collect();
            if !page.complete {
                details.push(format!(
                    "more rows follow the first {}: the index files empty-data cells",
                    page.rows.len()
                ));
            }
            findings.push(Finding {
                entity: format!("cell_by_data_hash 0x{}", hex::encode(empty_data_hash)),
                details,
            });
        }

        let genesis = rpc_get_block(ctx, rpc_url, 0)?
            .ok_or_else(|| anyhow::anyhow!("the node has no genesis block"))?;
        let mut code_cells = 0u64;
        for output in node_block_outputs(&genesis)? {
            if output.data.is_empty() {
                continue;
            }
            checked += 1;
            let code = ckbadger_store::keys::is_code_cell(&output.data);
            let data_hash = crate::parser::script::ScriptParser::compute_data_hash(&output.data);
            let page = rows_under(&data_hash)?;
            let filed = page.rows.iter().any(|row| {
                row.tx_hash.eq_ignore_ascii_case(&output.tx_hash)
                    && row.output_index == output.index
            });
            let outpoint = format!("{}:{}", output.tx_hash, output.index);
            if code {
                code_cells += 1;
                if !filed {
                    findings.push(Finding {
                        entity: format!("genesis code cell {outpoint}"),
                        details: vec![format!(
                            "a code cell ({} data bytes) with no row under 0x{}{}",
                            output.data.len(),
                            hex::encode(data_hash),
                            if page.complete {
                                ""
                            } else {
                                " (among the first rows of an incomplete page)"
                            }
                        )],
                    });
                }
            } else if filed {
                findings.push(Finding {
                    entity: format!("genesis non-code cell {outpoint}"),
                    details: vec![format!(
                        "not a code cell ({} data bytes) but filed under 0x{}",
                        output.data.len(),
                        hex::encode(data_hash)
                    )],
                });
            }
        }
        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                checked,
                format!(
                    "no row under the empty-data hash; the {} genesis outputs with data are \
                     filed iff code ({code_cells} code cells)",
                    checked - 1
                ),
            ))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

/// The Type ID script's code hash: a cell under it carries a type whose hash
/// stands for the code in its data however that data changes.
const TYPE_ID_CODE_HASH_HEX: &str =
    "0x00000000000000000000000000000000000000000000000000545950455f4944";

/// The hash types a script can have on chain, by their JSON-RPC labels.
const SCRIPT_HASH_TYPE_LABELS: [&str; 4] = ["type", "data", "data1", "data2"];

/// One answer of `POST /scripts/lookup`: the pair's own name and figures.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScriptLookupRecord {
    name: String,
    /// The pair's hash type where the pair is not the registry's reference
    /// for the code it runs; `None` otherwise.
    #[serde(default)]
    name_by: Option<String>,
    hash_type: String,
    live_cells_count: i64,
}

/// Ask `POST /scripts/lookup` for `pairs` (code hash, hash type label); the
/// answers are keyed `"<code hash>:<hash type>"`, a pair with neither a label
/// nor a usage row unanswered.
fn lookup_script_pairs(
    ctx: &CheckContext,
    pairs: &[(String, &str)],
) -> anyhow::Result<HashMap<String, ScriptLookupRecord>> {
    let scripts: Vec<serde_json::Value> = pairs
        .iter()
        .map(|(code_hash, hash_type)| {
            serde_json::json!({ "codeHash": code_hash, "hashType": hash_type })
        })
        .collect();
    api_post(
        ctx,
        "scripts/lookup",
        &serde_json::json!({ "scripts": scripts }),
    )
}

/// A genesis output deployed under Type ID whose data is code.
#[derive(Debug)]
struct GenesisTypeIdBinary {
    outpoint: String,
    /// The hash of its Type ID type script: what a script names the code by
    /// `type`.
    type_id_hash: String,
    /// The hash of its data: what a script names the code by `data`,
    /// `data1` or `data2`.
    data_hash: String,
}

/// Every output of a node block deployed under Type ID whose data is code
/// (`keys::is_code_cell`); any malformed field is an error naming it.
fn genesis_type_id_binaries(block: &serde_json::Value) -> anyhow::Result<Vec<GenesisTypeIdBinary>> {
    let decode = |value: &serde_json::Value, what: &str| -> anyhow::Result<Vec<u8>> {
        value
            .as_str()
            .and_then(|hex| hex::decode(hex.trim_start_matches("0x")).ok())
            .ok_or_else(|| anyhow::anyhow!("node {what} is not hex: {value}"))
    };
    let txs = block["transactions"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("node block has no transactions array"))?;
    let mut binaries = Vec::new();
    for tx in txs {
        let tx_hash = tx["hash"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("node transaction has no hash"))?
            .to_ascii_lowercase();
        let cells = tx["outputs"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("node transaction {tx_hash} has no outputs"))?;
        let data = tx["outputs_data"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("node transaction {tx_hash} has no outputs_data"))?;
        anyhow::ensure!(
            cells.len() == data.len(),
            "node transaction {tx_hash} has {} outputs but {} outputs_data",
            cells.len(),
            data.len()
        );
        for (index, (cell, data)) in cells.iter().zip(data).enumerate() {
            let type_script = &cell["type"];
            if type_script.is_null() {
                continue;
            }
            let outpoint = format!("{tx_hash}:{index}");
            let code_hash = type_script["code_hash"].as_str().ok_or_else(|| {
                anyhow::anyhow!("node output {outpoint} has a type script without a code hash")
            })?;
            let hash_type = type_script["hash_type"].as_str().ok_or_else(|| {
                anyhow::anyhow!("node output {outpoint} has a type script without a hash type")
            })?;
            if !(code_hash.eq_ignore_ascii_case(TYPE_ID_CODE_HASH_HEX) && hash_type == "type") {
                continue;
            }
            let data = decode(data, &format!("output {outpoint} data"))?;
            if !ckbadger_store::keys::is_code_cell(&data) {
                continue;
            }
            let code_hash = decode(
                &type_script["code_hash"],
                &format!("output {outpoint} type code hash"),
            )?;
            let args = decode(
                &type_script["args"],
                &format!("output {outpoint} type args"),
            )?;
            let type_id_hash = ckbadger_common::script_hash(
                &code_hash,
                ckbadger_common::hash_type_from_label("type")
                    .ok_or_else(|| anyhow::anyhow!("the hash type table has no `type`"))?,
                &args,
            );
            binaries.push(GenesisTypeIdBinary {
                outpoint,
                type_id_hash: format!("0x{}", hex::encode(type_id_hash)),
                data_hash: format!(
                    "0x{}",
                    hex::encode(crate::parser::script::ScriptParser::compute_data_hash(
                        &data
                    ))
                ),
            });
        }
    }
    Ok(binaries)
}

/// F10 (lane rd/api-lock-names, fix round M1): the store the API serves was
/// built with this build's layout (`ckbadger_store::STORE_LAYOUT`, the domain
/// store's `store_layout` stamp, read through `/statistics/network`
/// `storeLayout`). A store an older build wrote has no stamp, and an API from
/// before the stamp states none: either way the re-sync this layout needs was
/// skipped, and the check says so.
pub struct StoreLayoutMatchesBuild;

/// What the API states of its store's layout, against this build's.
fn store_layout_finding(stats: &serde_json::Value) -> anyhow::Result<Option<Finding>> {
    let expected = ckbadger_store::STORE_LAYOUT;
    let problem = match stats.get("storeLayout") {
        None => "the API states no storeLayout: it is a build from before store layouts were \
                 stamped"
            .to_string(),
        Some(serde_json::Value::Null) => "the store carries no layout stamp: it was built before \
                                          store layouts were stamped"
            .to_string(),
        Some(value) => {
            let found = value.as_u64().ok_or_else(|| {
                anyhow::anyhow!("/statistics/network storeLayout is not a number: {value}")
            })?;
            if found == u64::from(expected) {
                return Ok(None);
            }
            format!("the store was built with layout {found}")
        }
    };
    Ok(Some(Finding {
        entity: "store layout".to_string(),
        details: vec![format!(
            "{problem}; this build reads layout {expected} ({}): delete RocksDB and re-sync from \
             genesis",
            ckbadger_store::STORE_LAYOUT_CHANGE
        )],
    }))
}

impl Check for StoreLayoutMatchesBuild {
    fn name(&self) -> &'static str {
        "store_layout_matches_build"
    }
    fn description(&self) -> &'static str {
        "The store the API serves was built with this build's store layout (a skipped re-sync \
         fails here)"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Fast
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let stats: serde_json::Value = api_get(ctx, "statistics/network")?;
        Ok(match store_layout_finding(&stats)? {
            None => CheckResult::pass_with_detail(
                1,
                format!("store layout {}", ckbadger_store::STORE_LAYOUT),
            ),
            Some(finding) => CheckResult::fail(1, vec![finding]),
        })
    }
}

/// F11 (protocol drift round, lane W): every item protocol's Type ID reference
/// runs a binary the registry lists. A script referenced by Type ID can have
/// its binary replaced at any block by whoever holds its code cell; the
/// indexer follows the upgrade (the new binary is the family's version by its
/// Type ID lineage) and goes on reading the protocol's cells by the layout and
/// the rules its reading was written for. `GET /protocol-reads` states, for
/// each protocol the indexer reads as items, the binary each registered
/// reference runs and whether the registry lists it for the protocol's
/// family (lane X). A Type ID reference running a binary the registry does
/// not list, or another family's binary (the binary's own family is not the
/// protocol's), leaves the check `inconclusive`, naming each (protocol,
/// reference, binary, block) and, for the second, the binary's family: the
/// reading was not checked against that binary, which proves no row wrong.
/// Not `fail`: a Type ID upgrade the registry has not listed yet is a standing
/// state for as long as nobody lists it (testnet's `.cell` Type ID was one
/// until lane "protocol drift", V listed its binaries of 2026-11), and a check
/// that is always red is not read. With no
/// item protocol's Type ID reference running a binary on the network (none
/// deployed, or every one retired) it is `notApplicable`.
pub struct ProtocolBinariesRegistered;

/// `/protocol-reads`, as F11 reads it.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProtocolReadsAnswer {
    network: String,
    protocols: Vec<ProtocolReadAnswer>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProtocolReadAnswer {
    family_id: String,
    references: Vec<ProtocolReferenceAnswer>,
    unreadable_cells: UnreadableCellsAnswer,
    unread_items: Option<i64>,
}

/// `/protocol-reads`' cells a protocol's read refused, as F12 reads them.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct UnreadableCellsAnswer {
    total: u64,
    live: u64,
    by_reason: Vec<UnreadableReasonAnswer>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct UnreadableReasonAnswer {
    protocol: String,
    reason: String,
    total: u64,
    live: u64,
    first_live: Option<UnreadableCellAtAnswer>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct UnreadableCellAtAnswer {
    block_number: i64,
    tx_hash: String,
    output_index: i64,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProtocolReferenceAnswer {
    code_hash: String,
    hash_type: String,
    binary: Option<ProtocolBinaryAnswer>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProtocolBinaryAnswer {
    version_hash: String,
    /// Registered for the protocol's family (lane X).
    registered: bool,
    /// The binary's own family: the protocol's (or none) for a binary the
    /// registry lists nowhere, another family's for that family's binary.
    family_id: Option<String>,
    code_cell: Option<ProtocolCodeCellAnswer>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProtocolCodeCellAnswer {
    tx_hash: String,
    output_index: i64,
    block_number: i64,
}

/// F11's verdict on the route's answer.
fn protocol_binaries_verdict(answer: &ProtocolReadsAnswer) -> anyhow::Result<CheckResult> {
    let mut running = 0u64;
    let mut findings = Vec::new();
    // Not registered for the protocol's family is one of two things, told
    // apart by the binary's own family (lane X): a binary the registry lists
    // nowhere, or another family's binary. Either way the reading was not
    // checked against it.
    let (mut unlisted, mut other_family) = (0usize, 0usize);
    for protocol in &answer.protocols {
        for reference in &protocol.references {
            if reference.hash_type != "type" {
                continue; // a data-hash reference is its own binary, listed by definition
            }
            let Some(binary) = &reference.binary else {
                continue; // no code cell under the Type ID: it runs nothing here
            };
            let cell = binary.code_cell.as_ref().ok_or_else(|| {
                anyhow::anyhow!(
                    "GET /protocol-reads: {}'s Type ID {} runs {} and names no code cell",
                    protocol.family_id,
                    reference.code_hash,
                    binary.version_hash
                )
            })?;
            running += 1;
            if binary.registered {
                continue;
            }
            let detail = match binary
                .family_id
                .as_deref()
                .filter(|family| *family != protocol.family_id)
            {
                None => {
                    unlisted += 1;
                    format!(
                        "runs the binary {} (code cell {}:{}, created at block {}), which the \
                         registry does not list: this explorer's reading of {} cells was not \
                         checked against it",
                        binary.version_hash,
                        cell.tx_hash,
                        cell.output_index,
                        cell.block_number,
                        protocol.family_id
                    )
                }
                Some(family) => {
                    other_family += 1;
                    format!(
                        "runs {family}'s binary {} (code cell {}:{}, created at block {}): this \
                         explorer's reading of {} cells was not checked against it",
                        binary.version_hash,
                        cell.tx_hash,
                        cell.output_index,
                        cell.block_number,
                        protocol.family_id
                    )
                }
            };
            findings.push(Finding {
                entity: format!("{} · Type ID {}", protocol.family_id, reference.code_hash),
                details: vec![detail],
            });
        }
    }
    if running == 0 {
        return Ok(CheckResult::not_applicable(format!(
            "GET /protocol-reads: no Type ID reference of the {} item protocols runs a binary on \
             {}",
            answer.protocols.len(),
            answer.network
        )));
    }
    if findings.is_empty() {
        return Ok(CheckResult::pass_with_detail(
            running,
            format!("{running} item-protocol Type ID references run binaries the registry lists"),
        ));
    }
    Ok(CheckResult {
        status: CheckStatus::Inconclusive,
        items_checked: running,
        // a binary the registry does not list proves no row wrong: no item failed
        items_failed: 0,
        detail: Some(match (unlisted, other_family) {
            (unlisted, 0) => format!(
                "{unlisted} of {running} item-protocol Type ID references run a binary the \
                 registry does not list; this explorer's reading of their cells was not checked \
                 against it"
            ),
            (0, other) => format!(
                "{other} of {running} item-protocol Type ID references run another family's \
                 binary; this explorer's reading of their cells was not checked against it"
            ),
            (unlisted, other) => format!(
                "{unlisted} of {running} item-protocol Type ID references run a binary the \
                 registry does not list and {other} another family's binary; this explorer's \
                 reading of their cells was not checked against it"
            ),
        }),
        findings,
    })
}

impl Check for ProtocolBinariesRegistered {
    fn name(&self) -> &'static str {
        "protocol_binaries_registered"
    }
    fn description(&self) -> &'static str {
        "Every item protocol's Type ID reference runs a binary the registry lists (inconclusive \
         where one does not: the reading of its cells was not checked against that binary)"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Fast
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let answer: ProtocolReadsAnswer = api_get(ctx, "protocol-reads")?;
        protocol_binaries_verdict(&answer)
    }
}

/// F12 (protocol drift round, lane U): no live cell under an item protocol's
/// type script is one the protocol's read refused. The indexer reads such a
/// cell as an ordinary cell (ruling A) and records its out point with the
/// unreadable-protocol marker, protocol and reason; an item whose successor
/// it is stays at its last readable state with an unread mark. Neither is an
/// indexing error, but each is a part of the chain this explorer does not
/// read: a live one `fail`s, one finding per (protocol, reason) with how many
/// are live and the first live one by position (block, out point). Spent
/// ones are history and pass. On mainnet the whole-chain bulk log of
/// 2026-12-02 named none, so a `fail` there is news.
pub struct ProtocolCellsReadable;

/// F12's verdict on `/protocol-reads`.
fn protocol_cells_verdict(answer: &ProtocolReadsAnswer) -> anyhow::Result<CheckResult> {
    let mut findings = Vec::new();
    let mut spent = 0u64;
    for protocol in &answer.protocols {
        let cells = &protocol.unreadable_cells;
        anyhow::ensure!(
            cells.live <= cells.total
                && cells
                    .by_reason
                    .iter()
                    .map(|reason| reason.total)
                    .sum::<u64>()
                    == cells.total
                && cells
                    .by_reason
                    .iter()
                    .map(|reason| reason.live)
                    .sum::<u64>()
                    == cells.live,
            "GET /protocol-reads: {}'s unreadable cells do not add up: {} total, {} live, by \
             reason {:?}",
            protocol.family_id,
            cells.total,
            cells.live,
            cells
                .by_reason
                .iter()
                .map(|reason| (reason.total, reason.live))
                .collect::<Vec<_>>()
        );
        spent += cells.total - cells.live;
        for reason in cells.by_reason.iter().filter(|reason| reason.live > 0) {
            let first = reason.first_live.as_ref().ok_or_else(|| {
                anyhow::anyhow!(
                    "GET /protocol-reads: {} has {} live cells its read refused ({}) and names \
                     no first one",
                    protocol.family_id,
                    reason.live,
                    reason.reason
                )
            })?;
            findings.push(Finding {
                entity: format!("{} · {}", protocol.family_id, reason.reason),
                details: vec![format!(
                    "{} live cells under the {} type script are ones this explorer's read of \
                     {} refuses ({} ever); the first live one: {}:{} at block {}",
                    reason.live,
                    protocol.family_id,
                    reason.protocol,
                    reason.total,
                    first.tx_hash,
                    first.output_index,
                    first.block_number
                )],
            });
        }
    }
    let checked = answer.protocols.len() as u64;
    if findings.is_empty() {
        return Ok(CheckResult::pass_with_detail(
            checked,
            format!(
                "no live cell under the {checked} item protocols' type scripts is one their read \
                 refuses ({spent} such cells, all spent)"
            ),
        ));
    }
    Ok(CheckResult::fail(checked, findings))
}

impl Check for ProtocolCellsReadable {
    fn name(&self) -> &'static str {
        "protocol_cells_readable"
    }
    fn description(&self) -> &'static str {
        "No live cell under an item protocol's type script is one the protocol's read refuses \
         (fail: one finding per protocol and reason, with the count and the first live cell)"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Fast
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let answer: ProtocolReadsAnswer = api_get(ctx, "protocol-reads")?;
        protocol_cells_verdict(&answer)
    }
}

/// F9 (lane rd/api-lock-names): a script is named by the code its pair (code
/// hash, hash type) runs, never by its code hash alone. Each genesis binary
/// deployed under Type ID gives eight pairs on its two hashes:
///
/// - four no script can be: its Type ID hash by `data`, `data1` or `data2` (a
///   Type ID hash is no code's data hash) and its code's data hash by `type`
///   (it is no type script's hash). They run no code, so the lookup names
///   none of them — the store that kept one label row per code hash named a
///   cell on (Type ID hash, data) after the script of (Type ID hash, type);
/// - four that run the binary: its Type ID hash by `type` and its data hash by
///   `data`, `data1` and `data2`. Where the lookup names the Type ID pair, it
///   names each data pair the same (the same code), with no other hash type
///   beside the name than the pair's own.
///
/// Every pair asked is answered as itself (its `hashType`), no pair is answered
/// that was not asked, and at least one binary must be named by its Type ID:
/// a lookup that names none (answering `{}`, say) proves nothing and fails.
pub struct ScriptNamesByPair;

impl Check for ScriptNamesByPair {
    fn name(&self) -> &'static str {
        "script_names_by_pair"
    }
    fn description(&self) -> &'static str {
        "A script is named by the code its pair runs: each genesis Type ID binary's Type ID \
         hash by data and its data hash by type are named by none, its data hash by data* as \
         its Type ID, and every pair asked is answered as itself"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Fast
    }
    fn requires_rpc(&self) -> bool {
        true
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let rpc_url = ctx
            .rpc_url
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("script_names_by_pair needs --rpc-url"))?;
        let genesis = rpc_get_block(ctx, rpc_url, 0)?
            .ok_or_else(|| anyhow::anyhow!("the node has no genesis block"))?;
        let binaries = genesis_type_id_binaries(&genesis)?;
        anyhow::ensure!(
            !binaries.is_empty(),
            "the node's genesis block deploys no code under Type ID: script_names_by_pair has \
             no pair to ask"
        );

        // Every pair on each binary's two hashes, and why a pair is no script.
        let mut asked: Vec<(String, &str, Option<String>)> = Vec::new();
        for binary in &binaries {
            for hash_type in SCRIPT_HASH_TYPE_LABELS {
                let impossible = (hash_type != "type").then(|| {
                    format!(
                        "{} is the Type ID hash of genesis {}, no code's data hash",
                        binary.type_id_hash, binary.outpoint
                    )
                });
                asked.push((binary.type_id_hash.clone(), hash_type, impossible));
            }
            for hash_type in SCRIPT_HASH_TYPE_LABELS {
                let impossible = (hash_type == "type").then(|| {
                    format!(
                        "{} is the data hash of genesis {}'s code, no type script's hash",
                        binary.data_hash, binary.outpoint
                    )
                });
                asked.push((binary.data_hash.clone(), hash_type, impossible));
            }
        }
        let pairs: Vec<(String, &str)> = asked
            .iter()
            .map(|(code_hash, hash_type, _)| (code_hash.clone(), *hash_type))
            .collect();
        let answers = lookup_script_pairs(ctx, &pairs)?;

        let mut findings = Vec::new();
        let mut impossible_pairs = 0u64;
        let asked_keys: BTreeSet<String> = pairs
            .iter()
            .map(|(code_hash, hash_type)| format!("{code_hash}:{hash_type}"))
            .collect();
        for (code_hash, hash_type, impossible) in &asked {
            let key = format!("{code_hash}:{hash_type}");
            if impossible.is_some() {
                impossible_pairs += 1;
            }
            let Some(answer) = answers.get(&key) else {
                continue;
            };
            let mut details = Vec::new();
            if answer.hash_type != *hash_type {
                details.push(format!(
                    "asked by {hash_type}, answered as hash type {:?}",
                    answer.hash_type
                ));
            }
            if let Some(why) = impossible {
                if answer.name != "Unknown" {
                    let type_pair_name = answers
                        .get(&format!("{code_hash}:type"))
                        .map(|other| other.name.as_str());
                    details.push(format!(
                        "named {:?} ({} live cells), but {why}: no script is this pair{}",
                        answer.name,
                        answer.live_cells_count,
                        match type_pair_name {
                            Some(name) if name == answer.name && *hash_type != "type" =>
                                format!("; the name is ({code_hash}, type)'s"),
                            _ => String::new(),
                        }
                    ));
                }
            }
            if !details.is_empty() {
                findings.push(Finding {
                    entity: format!("script ({code_hash}, {hash_type})"),
                    details,
                });
            }
        }
        for key in answers.keys() {
            if !asked_keys.contains(key) {
                findings.push(Finding {
                    entity: format!("script lookup answer {key}"),
                    details: vec!["answered a pair that was not asked".to_string()],
                });
            }
        }
        // The pairs that run each binary: named alike where its Type ID is.
        let mut named_binaries = 0u64;
        let mut runs_named = 0u64;
        for binary in &binaries {
            let Some(type_answer) = answers
                .get(&format!("{}:type", binary.type_id_hash))
                .filter(|answer| answer.name != "Unknown")
            else {
                continue;
            };
            named_binaries += 1;
            for hash_type in SCRIPT_HASH_TYPE_LABELS.iter().filter(|ht| **ht != "type") {
                let entity = format!("script ({}, {hash_type})", binary.data_hash);
                let mut details = Vec::new();
                match answers.get(&format!("{}:{hash_type}", binary.data_hash)) {
                    None => details.push(format!(
                        "runs genesis {}'s code, which ({}, type) names {:?}, and the lookup \
                         did not answer it",
                        binary.outpoint, binary.type_id_hash, type_answer.name
                    )),
                    Some(answer) => {
                        if answer.name != type_answer.name {
                            details.push(format!(
                                "named {:?}, but it runs genesis {}'s code, which ({}, type) \
                                 names {:?}",
                                answer.name, binary.outpoint, binary.type_id_hash, type_answer.name
                            ));
                        }
                        if answer.name_by.as_deref().is_some_and(|by| by != *hash_type) {
                            details.push(format!(
                                "named {:?} by {:?}, not by its own hash type",
                                answer.name, answer.name_by
                            ));
                        }
                    }
                }
                if details.is_empty() {
                    runs_named += 1;
                } else {
                    findings.push(Finding { entity, details });
                }
            }
        }
        if named_binaries == 0 {
            findings.push(Finding {
                entity: "script lookup".to_string(),
                details: vec![format!(
                    "answered {} of the {} pairs asked and named none of the {} genesis Type ID \
                     binaries by its Type ID: no name to hold to the rule",
                    answers.len(),
                    asked.len(),
                    binaries.len()
                )],
            });
        }
        let checked = asked.len() as u64;
        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                checked,
                format!(
                    "{} genesis Type ID binaries ({named_binaries} named by their Type ID): \
                     {checked} pairs asked, {} answered, each as itself; the {runs_named} that \
                     run a named binary by its data hash named as its Type ID; the \
                     {impossible_pairs} that no script can be named by none",
                    binaries.len(),
                    answers.len()
                ),
            ))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

// ============================================
// SAMPLING CHECKS (S1-S19)
// ============================================

/// S1: N random blocks: GET /blocks/{n} → hash, GET /blocks/{hash} → number matches.
pub struct BlockHashRoundtrip;

impl Check for BlockHashRoundtrip {
    fn name(&self) -> &'static str {
        "block_hash_roundtrip"
    }

    /// Reads the sample count: at 0 it has nothing to select.
    fn requires_sampling(&self) -> bool {
        true
    }
    fn description(&self) -> &'static str {
        "Block number → hash → number roundtrip consistency"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn estimated_total(&self, ctx: &CheckContext) -> Option<u64> {
        Some(ctx.sample_count as u64)
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let stats = fetch_network_stats(ctx)?;
        let tip = sampling_tip_from_stats(&stats)?;
        if tip == 0 {
            return Ok(CheckResult::pass(0));
        }

        let mut sampler = LcgSampler::new(ctx.seed);
        let blocks = sampler.sample_range(ctx.sample_count, tip + 1);
        let mut findings = vec![];

        for block_num in &blocks {
            let by_number: BlockResponse = api_get(ctx, &format!("blocks/{}", block_num))?;

            // Now look up by hash
            let by_hash: BlockResponse = api_get(ctx, &format!("blocks/{}", by_number.hash))?;

            if by_hash.number != *block_num as i64 {
                findings.push(Finding {
                    entity: format!("block #{}", block_num),
                    details: vec![format!(
                        "hash {} → block_number = {}, expected {}",
                        by_number.hash, by_hash.number, block_num,
                    )],
                });
            }
            progress.inc(1);
        }

        let checked = blocks.len() as u64;
        if findings.is_empty() {
            Ok(CheckResult::pass(checked))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

/// S2: N random blocks: GET /blocks/{n} and /blocks/{n-1} → parentHash matches.
pub struct BlockParentChain;

impl Check for BlockParentChain {
    fn name(&self) -> &'static str {
        "block_parent_chain"
    }

    /// Reads the sample count: at 0 it has nothing to select.
    fn requires_sampling(&self) -> bool {
        true
    }
    fn description(&self) -> &'static str {
        "Block parentHash matches previous block hash"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn estimated_total(&self, ctx: &CheckContext) -> Option<u64> {
        Some(ctx.sample_count as u64)
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let stats = fetch_network_stats(ctx)?;
        let tip = sampling_tip_from_stats(&stats)?;
        if tip <= 1 {
            return Ok(CheckResult::pass(0));
        }

        // Sample from [1, tip] so we can always look at n-1
        let mut sampler = LcgSampler::new(ctx.seed.wrapping_add(2));
        let blocks = sampler.sample_range(ctx.sample_count, tip);
        let mut findings = vec![];

        for block_num in &blocks {
            let n = *block_num + 1; // shift range [0, tip-1) to [1, tip)
            let current: BlockResponse = api_get(ctx, &format!("blocks/{}", n))?;
            let parent: BlockResponse = api_get(ctx, &format!("blocks/{}", n - 1))?;

            if current.parent_hash != parent.hash {
                findings.push(Finding {
                    entity: format!("block #{}", n),
                    details: vec![format!(
                        "parentHash = {}, but block #{} hash = {}",
                        &current.parent_hash[..18],
                        n - 1,
                        &parent.hash[..18],
                    )],
                });
            }
            progress.inc(1);
        }

        let checked = blocks.len() as u64;
        if findings.is_empty() {
            Ok(CheckResult::pass(checked))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

/// One address sample checked against the live-cell endpoint.
struct AddressSampleOutcome {
    /// Live cells actually paginated through for this attempt.
    cells_scanned: usize,
    /// Empty when stored state and the live-cell endpoint agree.
    details: Vec<String>,
}

/// Read one sampled address's stored state and reconcile it against every live
/// cell the endpoint reports for that lock hash.
///
/// Returns the disagreement rather than a `Finding`, so the caller can decide
/// whether it is a real bug or an artefact of the tip moving mid-check.
fn verify_address_balance_sample(
    ctx: &CheckContext,
    addr: &AddressCandidateResponse,
    cells_scanned_before: usize,
) -> anyhow::Result<AddressSampleOutcome> {
    let address_balance: AddressBalanceApiRecord =
        api_get(ctx, &format!("addresses/{}", addr.lock_script_hash))?;
    let stored_balance: i128 = address_balance.balance.parse().map_err(|e| {
        anyhow::anyhow!(
            "failed to parse balance '{}' for lock_hash {}: {}",
            address_balance.balance,
            addr.lock_script_hash,
            e
        )
    })?;

    if address_balance.live_cells_count < 0 {
        anyhow::bail!(
            "negative liveCellsCount for sampled address: lock_hash={}, live_cells_count={}",
            addr.lock_script_hash,
            address_balance.live_cells_count
        );
    }
    let stored_live_cells = usize::try_from(address_balance.live_cells_count).map_err(|e| {
        anyhow::anyhow!(
            "sampled address liveCellsCount does not fit usize: lock_hash={}, live_cells_count={}, error={}",
            addr.lock_script_hash,
            address_balance.live_cells_count,
            e
        )
    })?;
    let next_declared_total = cells_scanned_before
        .checked_add(stored_live_cells)
        .ok_or_else(|| anyhow::anyhow!("address balance sampled live-cell count overflow"))?;
    if stored_live_cells > ADDRESS_BALANCE_MAX_LIVE_CELLS_PER_SAMPLE
        || next_declared_total > ADDRESS_BALANCE_MAX_TOTAL_LIVE_CELLS
    {
        return Ok(AddressSampleOutcome {
            cells_scanned: 0,
            details: vec![format!(
                "sample grew beyond verification budget before expansion: candidate_live_cells={}, current_live_cells={}, per_address_limit={}, total_limit={}",
                addr.live_cells_count,
                stored_live_cells,
                ADDRESS_BALANCE_MAX_LIVE_CELLS_PER_SAMPLE,
                ADDRESS_BALANCE_MAX_TOTAL_LIVE_CELLS,
            )],
        });
    }

    // Paginate through all live cells for this lock_script_hash
    let mut computed_balance: i128 = 0;
    let mut computed_count = 0usize;
    let mut cursor: Option<String> = None;
    let mut scan_complete = true;
    let mut details = vec![];
    loop {
        let path = match &cursor {
            Some(c) => format!(
                "cells/live?lock_script_hash={}&limit={}&cursor={}",
                addr.lock_script_hash, ADDRESS_BALANCE_CELL_PAGE_LIMIT, c
            ),
            None => format!(
                "cells/live?lock_script_hash={}&limit={}",
                addr.lock_script_hash, ADDRESS_BALANCE_CELL_PAGE_LIMIT
            ),
        };
        let resp: CellListResponse = api_get(ctx, &path)?;
        for cell in &resp.data {
            let cap: i128 = cell.capacity.parse().map_err(|e| {
                anyhow::anyhow!(
                    "failed to parse cell capacity '{}' for lock_hash {}: {}",
                    cell.capacity,
                    addr.lock_script_hash,
                    e
                )
            })?;
            computed_balance = computed_balance.checked_add(cap).ok_or_else(|| {
                anyhow::anyhow!(
                    "computed address balance overflow: lock_hash={}, current={}, capacity={}",
                    addr.lock_script_hash,
                    computed_balance,
                    cap
                )
            })?;
        }
        computed_count = computed_count.checked_add(resp.data.len()).ok_or_else(|| {
            anyhow::anyhow!(
                "computed live-cell count overflow: lock_hash={}",
                addr.lock_script_hash
            )
        })?;
        let total_cells_after_page = cells_scanned_before
            .checked_add(computed_count)
            .ok_or_else(|| anyhow::anyhow!("address balance total scanned-cell count overflow"))?;

        cursor = resp.next_cursor;
        if computed_count > ADDRESS_BALANCE_MAX_LIVE_CELLS_PER_SAMPLE
            || total_cells_after_page > ADDRESS_BALANCE_MAX_TOTAL_LIVE_CELLS
        {
            details.push(format!(
                "live-cell endpoint exceeded verification budget: stored_live_cells={}, scanned_at_least={}, per_address_limit={}, total_limit={}",
                stored_live_cells,
                computed_count,
                ADDRESS_BALANCE_MAX_LIVE_CELLS_PER_SAMPLE,
                ADDRESS_BALANCE_MAX_TOTAL_LIVE_CELLS,
            ));
            scan_complete = false;
            break;
        }
        if cursor.is_some() && computed_count >= stored_live_cells {
            details.push(format!(
                "live cells: stored={}, endpoint has more than {}",
                stored_live_cells, computed_count
            ));
            scan_complete = false;
            break;
        }
        if cursor.is_none() {
            break;
        }
    }

    if scan_complete {
        if stored_balance != computed_balance {
            let delta = computed_balance
                .checked_sub(stored_balance)
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "address balance delta overflow: lock_hash={}, computed={}, stored={}",
                        addr.lock_script_hash,
                        computed_balance,
                        stored_balance
                    )
                })?;
            details.push(format!(
                "balance: stored={}, computed from cells={} (Δ {})",
                stored_balance, computed_balance, delta,
            ));
        }
        if stored_live_cells != computed_count {
            details.push(format!(
                "live cells: stored={}, actual={}",
                stored_live_cells, computed_count
            ));
        }
    }

    Ok(AddressSampleOutcome {
        cells_scanned: computed_count,
        details,
    })
}

/// S3: Select bounded address samples, then sum every live-cell capacity for each sample.
pub struct AddressBalanceSpotCheck;

impl Check for AddressBalanceSpotCheck {
    fn name(&self) -> &'static str {
        "address_balance_spot_check"
    }

    /// Reads the sample count: at 0 it has nothing to select.
    fn requires_sampling(&self) -> bool {
        true
    }
    fn description(&self) -> &'static str {
        "Bounded address samples match their exact live-cell balances"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn estimated_total(&self, ctx: &CheckContext) -> Option<u64> {
        Some(ctx.sample_count.min(ADDRESS_BALANCE_SAMPLE_MAX) as u64)
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let requested = ctx.sample_count.min(ADDRESS_BALANCE_SAMPLE_MAX);
        if requested == 0 {
            return Ok(CheckResult::pass_with_detail(0, "sample-count is zero"));
        }

        let candidates: Vec<AddressCandidateResponse> = api_get(
            ctx,
            &format!(
                "addresses/active?limit={}&days={}",
                ADDRESS_BALANCE_CANDIDATE_LIMIT, ADDRESS_BALANCE_ACTIVE_DAYS
            ),
        )?;
        let candidate_count = candidates.len();
        let sampled_addresses = select_address_balance_samples(candidates, requested, ctx.seed)?;
        if sampled_addresses.is_empty() {
            anyhow::bail!(
                "no bounded address-balance samples available: candidates={}, max_live_cells_per_address={}, max_transactions_per_address={}",
                candidate_count,
                ADDRESS_BALANCE_MAX_LIVE_CELLS_PER_SAMPLE,
                ADDRESS_BALANCE_MAX_TXS_PER_SAMPLE
            );
        }

        // The three reads below (candidates, address detail, paginated live
        // cells) are independent and race a live-syncing tip. Bracket the check
        // so a mismatch can be classified as a real bug or as a straddled block.
        let tip_before = sampling_tip_from_stats(&fetch_network_stats(ctx)?)?;

        let mut findings = vec![];
        let mut skipped: Vec<String> = vec![];
        let mut checked = 0u64;
        let mut cells_scanned = 0usize;
        let mut tip_after = tip_before;

        for addr in &sampled_addresses {
            let outcome = verify_address_balance_sample(ctx, addr, cells_scanned)?;
            cells_scanned = cells_scanned
                .checked_add(outcome.cells_scanned)
                .ok_or_else(|| {
                    anyhow::anyhow!("address balance total scanned-cell count overflow")
                })?;

            if !outcome.details.is_empty() {
                // Re-read exactly once. If the second read agrees, the first one
                // straddled a block — not a bug.
                let retry = verify_address_balance_sample(ctx, addr, cells_scanned)?;
                cells_scanned =
                    cells_scanned
                        .checked_add(retry.cells_scanned)
                        .ok_or_else(|| {
                            anyhow::anyhow!("address balance total scanned-cell count overflow")
                        })?;

                if !retry.details.is_empty() {
                    tip_after = sampling_tip_from_stats(&fetch_network_stats(ctx)?)?;
                    if tip_after > tip_before {
                        // The chain moved under the check. A stored-vs-actual
                        // difference is expected here and proves nothing.
                        skipped.push(format!(
                            "lock_hash {}: {}",
                            &addr.lock_script_hash[..18],
                            retry.details.join("; ")
                        ));
                    } else {
                        // Tip held still across both reads: the difference is real.
                        findings.push(Finding {
                            entity: format!("lock_hash: {}", &addr.lock_script_hash[..18]),
                            details: retry.details,
                        });
                    }
                }
            }

            checked += 1;
            progress.inc(1);
        }

        let skip_note = if skipped.is_empty() {
            String::new()
        } else {
            format!(
                ", {} skipped (tip advanced {}→{} during the check): {}",
                skipped.len(),
                tip_before,
                tip_after,
                skipped.join(" | ")
            )
        };
        let detail = format!(
            "{} addresses verified from {} live cells{}",
            checked,
            format_number(cells_scanned as u64),
            skip_note
        );

        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(checked, detail))
        } else {
            Ok(CheckResult {
                detail: Some(detail),
                ..CheckResult::fail(checked, findings)
            })
        }
    }
}

/// S4: GET /charts/transaction-count → all values > 0, monotonically ordered dates.
pub struct ChartTxCountPositive;

impl Check for ChartTxCountPositive {
    fn name(&self) -> &'static str {
        "chart_tx_count_positive"
    }
    fn description(&self) -> &'static str {
        "Transaction count chart: values > 0, dates ordered"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let chart: ChartWrapper<ChartDataPoint> = api_get(ctx, "charts/transaction-count")?;
        let mut findings = vec![];
        let mut prev_date = String::new();

        for point in &chart.data {
            let value: i64 = point.value.parse().map_err(|e| {
                anyhow::anyhow!(
                    "invalid transaction count chart value on {}: {:?}: {e}",
                    point.date,
                    point.value
                )
            })?;
            if value <= 0 {
                findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!(
                        "transaction count = {} (expected > 0)",
                        point.value
                    )],
                });
            }
            if !prev_date.is_empty() && point.date <= prev_date {
                findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!(
                        "date {} <= previous date {} (not monotonically ordered)",
                        point.date, prev_date,
                    )],
                });
            }
            prev_date = point.date.clone();
        }

        let checked = chart.data.len() as u64;
        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                checked,
                format!("{} data points", checked),
            ))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

/// S39: every complete day's activity kinds — each non-cellbase transaction
/// counted in exactly one (F-6) — plus its cellbases are the day's
/// transactions, as the block-level daily stats count them.
///
/// The two sides are written by different code from different inputs: the
/// kinds and the cellbase count by the activity accumulator, one classified
/// transaction at a time (`/stats/daily-activities`); the transaction count by
/// the chain stats writer from each block's transaction list
/// (`DailyStats.transactions_count`, `/charts/transaction-count`). A
/// transaction counted in no kind (the F-6 fault), or in two, breaks the sum.
/// The cellbase count comes from the activity rows themselves: the API sends
/// no independent per-day block count, so a transaction misfiled as a
/// cellbase would not be caught here.
pub struct DailyActivityKindsPartitionTransactions;

#[derive(serde::Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct DailyActivityKindRow {
    date: String,
    kind_counts: std::collections::BTreeMap<String, u64>,
    coinbase_count: u64,
}

impl Check for DailyActivityKindsPartitionTransactions {
    fn name(&self) -> &'static str {
        "daily_activity_kinds_partition_transactions"
    }
    fn description(&self) -> &'static str {
        "Each complete day's activity kinds and cellbases sum to its transactions (block-level daily stats)"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        // The activity rows are read before and after the independent count:
        // a day whose row moved between the two reads (a reorg across the
        // day's end) is not compared, and the result says so.
        let before: Vec<DailyActivityKindRow> = api_get(ctx, "stats/daily-activities?days=0")?;
        let chart: ChartWrapper<ChartDataPoint> = api_get(ctx, "charts/transaction-count")?;
        let after: Vec<DailyActivityKindRow> = api_get(ctx, "stats/daily-activities?days=0")?;

        let kinds: BTreeSet<&str> = ckbadger_store::GlobalBucket::ALL
            .iter()
            .map(|kind| kind.as_filter())
            .collect();
        let mut transactions = HashMap::new();
        for point in &chart.data {
            let date = point.date.replace('-', "");
            let count: u64 = point.value.parse().map_err(|e| {
                anyhow::anyhow!(
                    "transaction count chart value on {} is not a count: {:?}: {e}",
                    point.date,
                    point.value
                )
            })?;
            if transactions.insert(date, count).is_some() {
                anyhow::bail!("transaction count chart lists {} twice", point.date);
            }
        }
        let after_by_date: HashMap<&str, &DailyActivityKindRow> =
            after.iter().map(|row| (row.date.as_str(), row)).collect();

        let mut findings = vec![];
        let mut moved = vec![];
        let mut checked = 0u64;
        for row in &before {
            let row_kinds: BTreeSet<&str> = row.kind_counts.keys().map(String::as_str).collect();
            anyhow::ensure!(
                row_kinds == kinds,
                "daily activity row {} counts the kinds {row_kinds:?}, expected the global \
                 activity filter's {kinds:?}",
                row.date
            );
            if after_by_date.get(row.date.as_str()) != Some(&row) {
                moved.push(row.date.clone());
                continue;
            }
            let Some(&day_transactions) = transactions.get(&row.date) else {
                findings.push(Finding {
                    entity: row.date.clone(),
                    details: vec!["the day has activity counts but no transaction count in \
                         /charts/transaction-count (daily stats)"
                        .to_string()],
                });
                continue;
            };
            checked += 1;
            let in_kinds: u64 = row.kind_counts.values().sum();
            let counted = in_kinds + row.coinbase_count;
            if counted != day_transactions {
                let kinds_line = row
                    .kind_counts
                    .iter()
                    .map(|(kind, count)| format!("{kind} {count}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let gap = if counted < day_transactions {
                    format!(
                        "{} transaction(s) counted in no kind",
                        day_transactions - counted
                    )
                } else {
                    format!(
                        "{} transaction(s) counted twice",
                        counted - day_transactions
                    )
                };
                findings.push(Finding {
                    entity: row.date.clone(),
                    details: vec![format!(
                        "kinds ({kinds_line}) sum to {in_kinds}, plus {} cellbases = \
                             {counted}, but the day's blocks carry {day_transactions} \
                             transactions: {gap}",
                        row.coinbase_count
                    )],
                });
            }
        }
        // A day the blocks carry transactions on but the activity rows never
        // counted (in both reads, so not a day that completed in between).
        let counted_days: BTreeSet<&str> = before
            .iter()
            .chain(after.iter())
            .map(|row| row.date.as_str())
            .collect();
        let mut uncounted: Vec<&String> = transactions
            .keys()
            .filter(|date| !counted_days.contains(date.as_str()))
            .collect();
        uncounted.sort();
        for date in uncounted {
            findings.push(Finding {
                entity: date.clone(),
                details: vec![format!(
                    "the day's blocks carry {} transactions but it has no activity row",
                    transactions[date]
                )],
            });
        }

        let moved_note = if moved.is_empty() {
            String::new()
        } else {
            format!(
                "; {} day(s) not compared, their rows moved between reads: {}",
                moved.len(),
                moved.join(", ")
            )
        };
        if !findings.is_empty() {
            let mut result = CheckResult::fail(checked, findings);
            if !moved_note.is_empty() {
                result.detail = Some(moved_note.trim_start_matches("; ").to_string());
            }
            return Ok(result);
        }
        if checked == 0 {
            return Ok(CheckResult::inconclusive(format!(
                "no complete day compared{moved_note}"
            )));
        }
        Ok(CheckResult::pass_with_detail(
            checked,
            format!(
                "{checked} complete days: kinds + cellbases = the day's transactions{moved_note}"
            ),
        ))
    }
}

/// S5: GET /charts/cell-count → live + dead values present and consistent.
pub struct ChartCellCountConsistency;

impl Check for ChartCellCountConsistency {
    fn name(&self) -> &'static str {
        "chart_cell_count_consistency"
    }
    fn description(&self) -> &'static str {
        "Cell count chart: live + dead values present, dates ordered"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let chart: ChartWrapper<StackedChartDataPoint> = api_get(ctx, "charts/cell-count")?;
        let mut findings = vec![];
        let mut prev_date = String::new();
        let mut prev_dead: Option<i128> = None;
        let mut prev_total: Option<i128> = None;

        for point in &chart.data {
            // Check dates are ordered
            if !prev_date.is_empty() && point.date <= prev_date {
                findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!(
                        "date not monotonically ordered (prev={})",
                        prev_date
                    )],
                });
            }
            prev_date = point.date.clone();

            // Check both series exist (API uses liveCells/deadCells keys)
            let has_live = point.values.contains_key("liveCells");
            let has_dead = point.values.contains_key("deadCells");
            if !has_live || !has_dead {
                findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!(
                        "missing series: liveCells={}, deadCells={}",
                        has_live, has_dead
                    )],
                });
                continue;
            }

            let live = point
                .values
                .get("liveCells")
                .and_then(|value| value.parse::<i128>().ok());
            let dead = point
                .values
                .get("deadCells")
                .and_then(|value| value.parse::<i128>().ok());
            let (Some(live), Some(dead)) = (live, dead) else {
                findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec!["liveCells/deadCells must be exact integers".to_string()],
                });
                continue;
            };
            if live < 0 || dead < 0 {
                findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!(
                        "negative cell count: liveCells={}, deadCells={}",
                        live, dead
                    )],
                });
                continue;
            }
            let Some(total) = live.checked_add(dead) else {
                findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!(
                        "cell count overflow: liveCells={}, deadCells={}",
                        live, dead
                    )],
                });
                continue;
            };
            if let Some(previous) = prev_dead {
                if dead < previous {
                    findings.push(Finding {
                        entity: point.date.clone(),
                        details: vec![format!(
                            "cumulative deadCells decreased: previous={}, current={}",
                            previous, dead
                        )],
                    });
                }
            }
            if let Some(previous) = prev_total {
                if total < previous {
                    findings.push(Finding {
                        entity: point.date.clone(),
                        details: vec![format!(
                            "cumulative outputs (live+dead) decreased: previous={}, current={}",
                            previous, total
                        )],
                    });
                }
            }
            prev_dead = Some(dead);
            prev_total = Some(total);
        }

        let checked = chart.data.len() as u64;
        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                checked,
                format!("{} data points", checked),
            ))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

/// S6: GET /charts/total-supply → its five bands, which make C, never decrease across dates.
pub struct ChartTotalSupplyMonotonic;

impl Check for ChartTotalSupplyMonotonic {
    fn name(&self) -> &'static str {
        "chart_total_supply_monotonic"
    }
    fn description(&self) -> &'static str {
        "Total supply chart: its five bands (C) never decrease"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let chart: ChartWrapper<StackedChartDataPoint> = api_get(ctx, "charts/total-supply")?;
        let mut findings = vec![];
        let dates: Vec<_> = chart.data.iter().map(|point| point.date.as_str()).collect();
        validate_chart_dates(&dates, "total-supply", &mut findings);
        if chart.data.is_empty() {
            validate_empty_dao_chart_history(ctx, &mut findings)?;
        }
        let mut previous: Option<(String, i128)> = None;

        for point in &chart.data {
            let mut total = 0i128;
            let mut valid = true;
            // the five bands that make C (lane exactness, part B1)
            for key in [
                "outsideDao",
                "daoDeposited",
                "daoWithdrawing",
                "unclaimedCompensation",
                "burnt",
            ] {
                match point
                    .values
                    .get(key)
                    .and_then(|raw| parse_ckb_to_shannons(raw))
                {
                    Some(value) => match total.checked_add(value) {
                        Some(sum) => total = sum,
                        None => {
                            valid = false;
                            findings.push(Finding {
                                entity: point.date.clone(),
                                details: vec![format!("total-supply {key} sum overflow")],
                            });
                        }
                    },
                    None => {
                        valid = false;
                        findings.push(Finding {
                            entity: point.date.clone(),
                            details: vec![format!("missing or invalid total-supply {key} value")],
                        });
                    }
                }
            }
            if !valid {
                continue;
            }
            if let Some((previous_date, previous_total)) = &previous {
                if total < *previous_total {
                    findings.push(Finding {
                        entity: point.date.clone(),
                        details: vec![format!(
                            "total supply decreased: {} → {} shannons (prev={})",
                            previous_total, total, previous_date,
                        )],
                    });
                }
            }
            previous = Some((point.date.clone(), total));
        }

        let checked = chart.data.len() as u64;
        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                checked,
                format!("{} data points", checked),
            ))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

/// S7: GET /charts/block-time-distribution → buckets/ratios sane and, with the intervals beyond the
/// drawn range, sum ≈ 100%.
pub struct ChartBlockTimeDistributionSane;

/// The block-intervals chart: its buckets and the window's whole, of which the intervals beyond
/// the drawn range are in no bucket (lane D1's third round).
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct BlockTimeDistributionWrapper {
    data: Vec<ChartDataPoint>,
    intervals: u64,
    beyond_range: u64,
}

impl Check for ChartBlockTimeDistributionSane {
    fn name(&self) -> &'static str {
        "chart_block_time_distribution_sane"
    }
    fn description(&self) -> &'static str {
        "Block time distribution: buckets ordered, ratios in range, sum near 100%"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let chart: BlockTimeDistributionWrapper = api_get(ctx, "charts/block-time-distribution")?;
        let mut findings = vec![];
        let mut prev_bucket: Option<f64> = None;
        // the intervals beyond the drawn range are in the whole, in no bucket
        let mut ratio_sum = if chart.intervals > 0 {
            chart.beyond_range as f64 * 100.0 / chart.intervals as f64
        } else {
            0.0
        };
        let mut has_non_zero = false;

        if chart.data.is_empty() {
            findings.push(Finding {
                entity: "chart".to_string(),
                details: vec!["no block-time distribution data points returned".to_string()],
            });
        }

        for point in &chart.data {
            match point.date.parse::<f64>() {
                Ok(bucket) if bucket >= 0.0 => {
                    if let Some(prev) = prev_bucket {
                        if bucket < prev {
                            findings.push(Finding {
                                entity: point.date.clone(),
                                details: vec![format!(
                                    "bucket {} < previous bucket {} (not ordered)",
                                    bucket, prev
                                )],
                            });
                        }
                    }
                    prev_bucket = Some(bucket);
                }
                _ => findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!("invalid bucket '{}'", point.date)],
                }),
            }

            match point.value.parse::<f64>() {
                Ok(ratio) if (0.0..=100.0).contains(&ratio) => {
                    ratio_sum += ratio;
                    if ratio > 0.0 {
                        has_non_zero = true;
                    }
                }
                Ok(ratio) => findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!("ratio out of range [0,100]: {}", ratio)],
                }),
                Err(_) => findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!("invalid ratio '{}'", point.value)],
                }),
            }
        }

        if !chart.data.is_empty() && (ratio_sum - 100.0).abs() > 1.0 {
            findings.push(Finding {
                entity: "chart".to_string(),
                details: vec![format!(
                    "ratio sum = {:.3}% (expected around 100%)",
                    ratio_sum
                )],
            });
        }

        if !chart.data.is_empty() && !has_non_zero {
            findings.push(Finding {
                entity: "chart".to_string(),
                details: vec!["all bucket ratios are zero".to_string()],
            });
        }

        let checked = chart.data.len() as u64;
        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                checked,
                format!("{} data points, ratio sum {:.3}%", checked, ratio_sum),
            ))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

/// S8: GET /charts/epoch-time-distribution → buckets/counts sane.
pub struct ChartEpochTimeDistributionSane;

impl Check for ChartEpochTimeDistributionSane {
    fn name(&self) -> &'static str {
        "chart_epoch_time_distribution_sane"
    }
    fn description(&self) -> &'static str {
        "Epoch time distribution: buckets ordered, counts non-negative"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let chart: ChartWrapper<ChartDataPoint> = api_get(ctx, "charts/epoch-time-distribution")?;
        let mut findings = vec![];
        let mut prev_bucket: Option<f64> = None;
        let mut total_count: i64 = 0;

        if chart.data.is_empty() {
            findings.push(Finding {
                entity: "chart".to_string(),
                details: vec!["no epoch-time distribution data points returned".to_string()],
            });
        }

        for point in &chart.data {
            match point.date.parse::<f64>() {
                Ok(bucket) if bucket > 0.0 => {
                    if let Some(prev) = prev_bucket {
                        if bucket < prev {
                            findings.push(Finding {
                                entity: point.date.clone(),
                                details: vec![format!(
                                    "bucket {} < previous bucket {} (not ordered)",
                                    bucket, prev
                                )],
                            });
                        }
                    }
                    prev_bucket = Some(bucket);
                }
                _ => findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!("invalid epoch-time bucket '{}'", point.date)],
                }),
            }

            match point.value.parse::<i64>() {
                Ok(count) if count >= 0 => total_count += count,
                Ok(count) => findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!("negative epoch count {}", count)],
                }),
                Err(_) => findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!("invalid epoch count '{}'", point.value)],
                }),
            }
        }

        if !chart.data.is_empty() && total_count <= 0 {
            findings.push(Finding {
                entity: "chart".to_string(),
                details: vec!["epoch-time distribution total count is zero".to_string()],
            });
        }

        let checked = chart.data.len() as u64;
        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                checked,
                format!("{} data points, total epochs {}", checked, total_count),
            ))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

/// S9: GET /charts/epoch-time-length → epoch sequence and values sane.
pub struct ChartEpochTimeLengthSane;

impl Check for ChartEpochTimeLengthSane {
    fn name(&self) -> &'static str {
        "chart_epoch_time_length_sane"
    }
    fn description(&self) -> &'static str {
        "Epoch time length chart: epoch numbers ordered, durations (ms) and blocks positive"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let chart: ChartWrapper<ChartDataPoint> = api_get(ctx, "charts/epoch-time-length")?;
        let mut findings = vec![];
        let mut prev_epoch: Option<i64> = None;

        if chart.data.is_empty() {
            findings.push(Finding {
                entity: "chart".to_string(),
                details: vec!["no epoch-time-length data points returned".to_string()],
            });
        }

        for point in &chart.data {
            match point.date.parse::<i64>() {
                Ok(epoch) if epoch >= 0 => {
                    if let Some(prev) = prev_epoch {
                        if epoch <= prev {
                            findings.push(Finding {
                                entity: point.date.clone(),
                                details: vec![format!(
                                    "epoch {} <= previous epoch {} (not strictly increasing)",
                                    epoch, prev
                                )],
                            });
                        }
                    }
                    prev_epoch = Some(epoch);
                }
                _ => findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!("invalid epoch number '{}'", point.date)],
                }),
            }

            match point.value.parse::<i64>() {
                Ok(ms) if ms > 0 => {}
                Ok(ms) => findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!("epoch duration must be > 0 ms, got {}", ms)],
                }),
                Err(_) => findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!("invalid epoch duration '{}'", point.value)],
                }),
            }

            match point.value2.as_ref().and_then(|v| v.parse::<i64>().ok()) {
                Some(blocks) if blocks > 0 => {}
                Some(blocks) => findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!("epoch blocks must be > 0, got {}", blocks)],
                }),
                None => findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec!["missing or invalid value2 (epoch blocks)".to_string()],
                }),
            }
        }

        let checked = chart.data.len() as u64;
        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                checked,
                format!("{} data points", checked),
            ))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

/// Upper sanity bound for a daily average block time, in seconds.
///
/// CKB targets ~8s. Real chains stall far above that: testnet's 2020-05-22 daily
/// average is 311.43s (pinned by
/// `average_block_time_accepts_historical_testnet_stall`), so the bound must
/// leave generous headroom above it. 1800s (30 min) does, while still catching
/// the regression the bound exists for — a milliseconds value reported as
/// seconds, which lands three orders of magnitude too high.
const MAX_AVERAGE_BLOCK_TIME_SECONDS: f64 = 1800.0;
/// The same bound in the whole ms the route sends (lane D1's third round).
const MAX_AVERAGE_BLOCK_TIME_MS: i64 = (MAX_AVERAGE_BLOCK_TIME_SECONDS as i64) * 1000;

/// S10: GET /charts/average-block-time → positive values within a sane bound.
pub struct ChartAverageBlockTimeSane;

impl Check for ChartAverageBlockTimeSane {
    fn name(&self) -> &'static str {
        "chart_average_block_time_sane"
    }
    fn description(&self) -> &'static str {
        "Average block time chart: positive values, dates ordered"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let chart: ChartWrapper<ChartDataPoint> = api_get(ctx, "charts/average-block-time")?;
        let mut findings = vec![];
        let mut prev_date = String::new();

        if chart.data.is_empty() {
            findings.push(Finding {
                entity: "chart".to_string(),
                details: vec!["no average-block-time data points returned".to_string()],
            });
        }

        for point in &chart.data {
            if !prev_date.is_empty() && point.date <= prev_date {
                findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!(
                        "date {} <= previous date {} (not ordered)",
                        point.date, prev_date
                    )],
                });
            }
            prev_date = point.date.clone();

            match point.value.parse::<i64>() {
                Ok(ms) if ms > 0 && ms <= MAX_AVERAGE_BLOCK_TIME_MS => {}
                Ok(ms) => findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!(
                        "average block time must be in (0, {}] ms: {} ms",
                        MAX_AVERAGE_BLOCK_TIME_MS, ms
                    )],
                }),
                Err(_) => findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!("invalid average block time '{}'", point.value)],
                }),
            }
        }

        let checked = chart.data.len() as u64;
        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                checked,
                format!("{} data points", checked),
            ))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

/// S11: GET /charts/miner-address-distribution → top list internally consistent.
pub struct ChartMinerDistributionConsistency;

impl Check for ChartMinerDistributionConsistency {
    fn name(&self) -> &'static str {
        "chart_miner_distribution_consistency"
    }
    fn description(&self) -> &'static str {
        "Miner distribution: lock hash, optional address, totals, and percentages sane"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let chart: MinerDistributionResponse = api_get(ctx, "charts/miner-address-distribution")?;
        let mut findings = vec![];
        let mut sum_blocks = 0i64;
        let mut sum_percentage = 0.0f64;

        if chart.data.len() > 100 {
            findings.push(Finding {
                entity: "chart".to_string(),
                details: vec![format!(
                    "returned {} miners (expected at most 100)",
                    chart.data.len()
                )],
            });
        }
        if chart.total_blocks < 0 {
            findings.push(Finding {
                entity: "chart".to_string(),
                details: vec![format!("totalBlocks is negative: {}", chart.total_blocks)],
            });
        }
        if chart.total_blocks > 0 && chart.data.is_empty() {
            findings.push(Finding {
                entity: "chart".to_string(),
                details: vec!["totalBlocks > 0 but data is empty".to_string()],
            });
        }

        for miner in &chart.data {
            if !miner.miner_lock_hash.starts_with("0x") || miner.miner_lock_hash.len() != 66 {
                findings.push(Finding {
                    entity: miner.miner_lock_hash.clone(),
                    details: vec![format!(
                        "invalid miner lock hash format: '{}'",
                        miner.miner_lock_hash
                    )],
                });
            }
            if let Some(address) = &miner.address {
                if !address.starts_with("ckb1") && !address.starts_with("ckt1") {
                    findings.push(Finding {
                        entity: miner.miner_lock_hash.clone(),
                        details: vec![format!("invalid resolved miner address: '{}'", address)],
                    });
                }
            }

            if miner.blocks_mined < 0 {
                findings.push(Finding {
                    entity: miner.miner_lock_hash.clone(),
                    details: vec![format!("negative blocksMined: {}", miner.blocks_mined)],
                });
            } else {
                sum_blocks += miner.blocks_mined;
            }

            match miner.percentage.parse::<f64>() {
                Ok(pct) if (0.0..=100.0).contains(&pct) => sum_percentage += pct,
                Ok(pct) => findings.push(Finding {
                    entity: miner.miner_lock_hash.clone(),
                    details: vec![format!("percentage out of range [0,100]: {}", pct)],
                }),
                Err(_) => findings.push(Finding {
                    entity: miner.miner_lock_hash.clone(),
                    details: vec![format!("invalid percentage '{}'", miner.percentage)],
                }),
            }
        }

        if chart.total_blocks >= 0 && sum_blocks > chart.total_blocks {
            findings.push(Finding {
                entity: "chart".to_string(),
                details: vec![format!(
                    "sum(blocksMined)={} > totalBlocks={}",
                    sum_blocks, chart.total_blocks
                )],
            });
        }
        if sum_percentage > 100.1 {
            findings.push(Finding {
                entity: "chart".to_string(),
                details: vec![format!("sum(percentage)={:.4}% > 100%", sum_percentage)],
            });
        }

        let checked = chart.data.len() as u64;
        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                checked,
                format!(
                    "{} miners, sum(blocks)={}, sum(percentage)={:.4}%",
                    checked, sum_blocks, sum_percentage
                ),
            ))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

/// S12: GET /charts/nominal-apc → deterministic sequence sanity.
pub struct ChartNominalApcSane;

impl Check for ChartNominalApcSane {
    fn name(&self) -> &'static str {
        "chart_nominal_apc_sane"
    }
    fn description(&self) -> &'static str {
        "Nominal APC chart: expected point count, 0.25y step, non-increasing values"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let chart: ChartWrapper<ChartDataPoint> = api_get(ctx, "charts/nominal-apc")?;
        let mut findings = vec![];
        let mut prev_year: Option<f64> = None;
        let mut prev_value: Option<f64> = None;

        if chart.data.len() != 81 {
            findings.push(Finding {
                entity: "chart".to_string(),
                details: vec![format!(
                    "expected 81 data points (0..20y at 0.25y), got {}",
                    chart.data.len()
                )],
            });
        }

        for point in &chart.data {
            let year = match point.date.parse::<f64>() {
                Ok(y) if y >= 0.0 => y,
                _ => {
                    findings.push(Finding {
                        entity: point.date.clone(),
                        details: vec![format!("invalid year '{}'", point.date)],
                    });
                    continue;
                }
            };
            let value = match point.value.parse::<f64>() {
                Ok(v) if (0.0..=10.0).contains(&v) => v,
                Ok(v) => {
                    findings.push(Finding {
                        entity: point.date.clone(),
                        details: vec![format!("APC out of range [0,10]: {}", v)],
                    });
                    continue;
                }
                Err(_) => {
                    findings.push(Finding {
                        entity: point.date.clone(),
                        details: vec![format!("invalid APC '{}'", point.value)],
                    });
                    continue;
                }
            };

            if let Some(prev) = prev_year {
                let step = year - prev;
                if (step - 0.25).abs() > 0.0001 {
                    findings.push(Finding {
                        entity: point.date.clone(),
                        details: vec![format!("year step is {}, expected 0.25", step)],
                    });
                }
            }
            if let Some(prev) = prev_value {
                if value > prev + 1e-9 {
                    findings.push(Finding {
                        entity: point.date.clone(),
                        details: vec![format!("APC increased: {:.6} -> {:.6}", prev, value)],
                    });
                }
            }

            prev_year = Some(year);
            prev_value = Some(value);
        }

        let checked = chart.data.len() as u64;
        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                checked,
                format!("{} data points", checked),
            ))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

/// S13: GET /charts/inflation-rate → realized nominal/real relationship and date sanity.
pub struct ChartInflationRateSane;

impl Check for ChartInflationRateSane {
    fn name(&self) -> &'static str {
        "chart_inflation_rate_sane"
    }
    fn description(&self) -> &'static str {
        "Inflation chart: chronological daily dates and nominal >= real"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let chart: ChartWrapper<ChartDataPoint> = api_get(ctx, "charts/inflation-rate")?;
        let mut findings = vec![];
        let mut prev_date: Option<chrono::NaiveDate> = None;

        for point in &chart.data {
            let date = match chrono::NaiveDate::parse_from_str(&point.date, "%Y-%m-%d") {
                Ok(date) => date,
                _ => {
                    findings.push(Finding {
                        entity: point.date.clone(),
                        details: vec![format!("invalid YYYY-MM-DD date '{}'", point.date)],
                    });
                    continue;
                }
            };
            let nominal = match point.value.parse::<f64>() {
                Ok(v) if v >= 0.0 => v,
                Ok(v) => {
                    findings.push(Finding {
                        entity: point.date.clone(),
                        details: vec![format!("nominal inflation is negative: {}", v)],
                    });
                    continue;
                }
                Err(_) => {
                    findings.push(Finding {
                        entity: point.date.clone(),
                        details: vec![format!("invalid nominal inflation '{}'", point.value)],
                    });
                    continue;
                }
            };
            let real = match point.value2.as_ref().and_then(|v| v.parse::<f64>().ok()) {
                Some(v) if v >= 0.0 => v,
                Some(v) => {
                    findings.push(Finding {
                        entity: point.date.clone(),
                        details: vec![format!("real inflation is negative: {}", v)],
                    });
                    continue;
                }
                None => {
                    findings.push(Finding {
                        entity: point.date.clone(),
                        details: vec!["missing or invalid real inflation value2".to_string()],
                    });
                    continue;
                }
            };

            if real > nominal + 1e-9 {
                findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!(
                        "real inflation {:.6} > nominal inflation {:.6}",
                        real, nominal
                    )],
                });
            }
            if let Some(prev) = prev_date {
                let step = date.signed_duration_since(prev).num_days();
                if step != 1 {
                    findings.push(Finding {
                        entity: point.date.clone(),
                        details: vec![format!("date step is {} days, expected 1", step)],
                    });
                }
            }

            prev_date = Some(date);
        }

        let checked = chart.data.len() as u64;
        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                checked,
                format!("{} data points", checked),
            ))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

const HODL_WAVE_BANDS: [&str; 8] = [
    "24h", "1d1w", "1w1m", "1m3m", "3m6m", "6m1y", "1y3y", "gt3y",
];

fn validate_required_holder_count(
    values: &std::collections::HashMap<String, String>,
) -> Option<String> {
    match values.get("holderCount") {
        Some(raw) if raw.parse::<u64>().is_ok() => None,
        Some(raw) => Some(format!("invalid holderCount '{}'", raw)),
        None => Some("missing holderCount".to_string()),
    }
}

fn parse_non_negative_i128(raw: &str) -> Option<i128> {
    let value = raw.trim().parse::<i128>().ok()?;
    (value >= 0).then_some(value)
}

fn parse_ckb_to_shannons(raw: &str) -> Option<i128> {
    let s = raw.trim();
    if s.is_empty() || s.starts_with('-') {
        return None;
    }

    let mut parts = s.split('.');
    let whole = parts.next()?;
    let frac = parts.next();
    if parts.next().is_some() {
        return None;
    }

    let whole_part = whole.parse::<i128>().ok()?;
    let frac_part = match frac {
        Some(f) => {
            if f.len() > 8 || !f.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let mut padded = f.to_string();
            while padded.len() < 8 {
                padded.push('0');
            }
            padded.parse::<i128>().ok()?
        }
        None => 0,
    };

    whole_part
        .checked_mul(SHANNONS_PER_CKB)?
        .checked_add(frac_part)
}

/// S14: GET /charts/hodl-wave → required series present and percentage sum sane.
pub struct ChartHodlWaveConsistency;

impl Check for ChartHodlWaveConsistency {
    fn name(&self) -> &'static str {
        "chart_hodl_wave_consistency"
    }
    fn description(&self) -> &'static str {
        "HODL wave chart: required bands + holderCount present, percentages sum to ~100%"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let chart: ChartWrapper<StackedChartDataPoint> = api_get(ctx, "charts/hodl-wave")?;
        let mut findings = vec![];
        let mut prev_date = String::new();

        if chart.data.is_empty() {
            findings.push(Finding {
                entity: "chart".to_string(),
                details: vec!["no hodl-wave data points returned".to_string()],
            });
        }

        for point in &chart.data {
            if !prev_date.is_empty() && point.date <= prev_date {
                findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!(
                        "date {} <= previous date {} (not ordered)",
                        point.date, prev_date
                    )],
                });
            }
            prev_date = point.date.clone();

            let mut band_sum = 0.0f64;
            for band in HODL_WAVE_BANDS {
                match point.values.get(band).and_then(|v| v.parse::<f64>().ok()) {
                    Some(v) if v >= 0.0 => band_sum += v,
                    Some(v) => findings.push(Finding {
                        entity: point.date.clone(),
                        details: vec![format!("band {} has negative value {}", band, v)],
                    }),
                    None => findings.push(Finding {
                        entity: point.date.clone(),
                        details: vec![format!("missing or invalid band {}", band)],
                    }),
                }
            }

            if let Some(detail) = validate_required_holder_count(&point.values) {
                findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![detail],
                });
            }

            if band_sum > 0.0 && (band_sum - 100.0).abs() > 0.3 {
                findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!(
                        "band percentage sum is {:.4}% (expected around 100%)",
                        band_sum
                    )],
                });
            }
        }

        let checked = chart.data.len() as u64;
        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                checked,
                format!("{} data points", checked),
            ))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

/// S15: GET /charts/knowledge-size and /charts/common-knowledge-composition are exactly aligned.
pub struct ChartKnowledgeCompositionExact;

impl Check for ChartKnowledgeCompositionExact {
    fn name(&self) -> &'static str {
        "chart_knowledge_composition_exact"
    }
    fn description(&self) -> &'static str {
        "Knowledge size equals exact sum of composition series (shannons)"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let knowledge: ChartWrapper<ChartDataPoint> = api_get(ctx, "charts/knowledge-size")?;
        let composition: ChartWrapper<StackedChartDataPoint> =
            api_get(ctx, "charts/common-knowledge-composition")?;

        let mut findings = vec![];
        let mut knowledge_by_date = std::collections::HashMap::<String, i128>::new();
        for point in &knowledge.data {
            match parse_ckb_to_shannons(&point.value) {
                Some(v) => {
                    knowledge_by_date.insert(point.date.clone(), v);
                }
                None => findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!("invalid knowledge-size value '{}'", point.value)],
                }),
            }
        }

        let mut checked = 0u64;
        for point in &composition.data {
            let mut sum = 0i128;
            for key in ["transfer", "dao", "udt", "nftSpore", "otherContracts"] {
                let raw = point.values.get(key).map(|v| v.as_str()).unwrap_or("");
                match parse_ckb_to_shannons(raw) {
                    Some(v) => sum += v,
                    None => findings.push(Finding {
                        entity: point.date.clone(),
                        details: vec![format!(
                            "missing or invalid composition series '{}' value '{}'",
                            key, raw
                        )],
                    }),
                }
            }

            if let Some(expected) = knowledge_by_date.get(&point.date) {
                checked += 1;
                if sum != *expected {
                    findings.push(Finding {
                        entity: point.date.clone(),
                        details: vec![format!(
                            "composition sum {} shannons != knowledge size {} shannons",
                            sum, expected
                        )],
                    });
                }
            }
        }

        if checked == 0 {
            return Ok(CheckResult::pass_with_detail(
                0,
                "no overlapping dates between knowledge and composition charts".to_string(),
            ));
        }

        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                checked,
                format!("{} overlapping date points", checked),
            ))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

/// The API's indexed chain-time calendar selects completed days. An HTTP-only
/// verifier cannot re-derive that boundary from its wall clock: local sync can
/// lag, and fixture chains can run ahead. This checks the chart's date syntax
/// and ordering, leaving completion to the API's explicit calendar dependency.
fn validate_chart_dates(dates: &[&str], chart: &str, findings: &mut Vec<Finding>) {
    let mut previous: Option<&str> = None;
    for &date in dates {
        let canonical = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
            .is_ok_and(|parsed| parsed.format("%Y-%m-%d").to_string() == date);
        if !canonical {
            findings.push(Finding {
                entity: date.to_string(),
                details: vec![format!("{chart} contains an invalid date {date}")],
            });
        }
        if let Some(before) = previous.filter(|before| date <= *before) {
            findings.push(Finding {
                entity: date.to_string(),
                details: vec![format!(
                    "{chart} dates are not strictly increasing after {before}"
                )],
            });
        }
        previous = Some(date);
    }
}

fn validate_empty_dao_chart_history(
    ctx: &CheckContext,
    findings: &mut Vec<Finding>,
) -> anyhow::Result<()> {
    let deposit: ChartWrapper<ChartDataPoint> = api_get(ctx, "dao/charts/total-deposit")?;
    if !deposit.data.is_empty() {
        findings.push(Finding {
            entity: "chart-date-coverage".to_string(),
            details: vec![format!(
                "DAO deposit chart has {} completed days but supply/secondary history is empty",
                deposit.data.len()
            )],
        });
    }
    Ok(())
}

struct BurntGapEvidence {
    gaps: Vec<(String, i128)>,
    findings: Vec<Finding>,
}

fn exact_burnt_gaps(
    ctx: &CheckContext,
    supply: &[StackedChartDataPoint],
    secondary: &[StackedChartDataPoint],
) -> anyhow::Result<BurntGapEvidence> {
    // The public endpoints emit indexed-calendar-complete days; this verifier
    // checks date syntax/order and exact same-date amounts without a wall-clock
    // claim about completion.
    let supply_dates: Vec<_> = supply.iter().map(|point| point.date.as_str()).collect();
    let secondary_dates: Vec<_> = secondary.iter().map(|point| point.date.as_str()).collect();
    let mut findings = vec![];
    validate_chart_dates(&supply_dates, "total-supply", &mut findings);
    validate_chart_dates(&secondary_dates, "secondary-issuance", &mut findings);
    if supply_dates != secondary_dates {
        findings.push(Finding {
            entity: "chart-date-coverage".to_string(),
            details: vec![format!(
                "total-supply dates {:?} differ from secondary-issuance dates {:?}",
                supply_dates, secondary_dates
            )],
        });
    }
    if supply.is_empty() && secondary.is_empty() {
        validate_empty_dao_chart_history(ctx, &mut findings)?;
    }
    let mut gaps = vec![];
    for (left, right) in supply.iter().zip(secondary) {
        if left.date != right.date {
            continue;
        }
        let total = left
            .values
            .get("burnt")
            .and_then(|raw| parse_ckb_to_shannons(raw));
        let secondary_burnt = right
            .values
            .get("burnt")
            .and_then(|raw| parse_ckb_to_shannons(raw));
        match (total, secondary_burnt) {
            (Some(total), Some(secondary_burnt)) => {
                gaps.push((left.date.clone(), total - secondary_burnt))
            }
            (None, _) => findings.push(Finding {
                entity: left.date.clone(),
                details: vec!["missing or invalid total-supply burnt CKB value".to_string()],
            }),
            (_, None) => findings.push(Finding {
                entity: left.date.clone(),
                details: vec!["missing or invalid secondary-issuance burnt CKB value".to_string()],
            }),
        }
    }
    Ok(BurntGapEvidence { gaps, findings })
}

/// S16: Each complete-day secondary issuance partition conserves the
/// independently materialized protocol secondary total at that date. This
/// checks partition identity, not independent historical category attribution.
pub struct SecondaryIssuancePartitionConservation;

impl Check for SecondaryIssuancePartitionConservation {
    fn name(&self) -> &'static str {
        "secondary_issuance_partition_conservation"
    }
    fn description(&self) -> &'static str {
        "Each completed-day secondary issuance partition equals its exact protocol total (shannons)"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let secondary: ChartWrapper<SecondaryIssuancePoint> =
            api_get(ctx, "charts/secondary-issuance")?;
        let supply: ChartWrapper<StackedChartDataPoint> = api_get(ctx, "charts/total-supply")?;
        let mut findings = vec![];
        let secondary_dates: Vec<_> = secondary
            .data
            .iter()
            .map(|point| point.date.as_str())
            .collect();
        let supply_dates: Vec<_> = supply
            .data
            .iter()
            .map(|point| point.date.as_str())
            .collect();
        validate_chart_dates(&secondary_dates, "secondary-issuance", &mut findings);
        validate_chart_dates(&supply_dates, "total-supply", &mut findings);
        if secondary_dates != supply_dates {
            findings.push(Finding {
                entity: "chart-date-coverage".to_string(),
                details: vec![format!(
                    "secondary-issuance dates {:?} differ from total-supply dates {:?}",
                    secondary_dates, supply_dates
                )],
            });
        }
        if secondary.data.is_empty() {
            validate_empty_dao_chart_history(ctx, &mut findings)?;
        }
        for point in &secondary.data {
            let mut components = [0i128; 3];
            if point.values.len() != 3 {
                findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec![format!("secondary-issuance requires exactly compensation, mining and burnt; got {:?}", point.values.keys().collect::<Vec<_>>())],
                });
            }
            let mut valid = true;
            for (index, key) in ["compensation", "mining", "burnt"].iter().enumerate() {
                match point
                    .values
                    .get(*key)
                    .and_then(|raw| parse_ckb_to_shannons(raw))
                {
                    Some(value) => components[index] = value,
                    None => {
                        valid = false;
                        findings.push(Finding {
                            entity: point.date.clone(),
                            details: vec![format!(
                                "missing or invalid secondary-issuance {key} CKB value"
                            )],
                        });
                    }
                }
            }
            let protocol = point
                .protocol_total_shannons
                .as_deref()
                .and_then(parse_non_negative_i128);
            let phase1 = point
                .phase1_compensation_shannons
                .as_deref()
                .and_then(parse_non_negative_i128);
            if protocol.is_none() {
                findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec!["missing or invalid protocolTotalShannons".to_string()],
                });
            }
            if phase1.is_none() {
                findings.push(Finding {
                    entity: point.date.clone(),
                    details: vec!["missing or invalid phase1CompensationShannons".to_string()],
                });
            }
            if let Some(phase1) = phase1 {
                if valid && phase1 > components[0] {
                    findings.push(Finding { entity: point.date.clone(), details: vec![format!("phase1CompensationShannons {phase1} exceeds cumulative DAO compensation {}", components[0])] });
                }
            }
            if valid {
                let sum = components
                    .into_iter()
                    .try_fold(0i128, |sum, value| sum.checked_add(value));
                match (sum, protocol) {
                    (Some(sum), Some(protocol)) if sum != protocol => findings.push(Finding {
                        entity: point.date.clone(),
                        details: vec![format!("completed-day secondary partition {sum} shannons != protocolTotalShannons {protocol} shannons")],
                    }),
                    (None, _) => findings.push(Finding { entity: point.date.clone(), details: vec!["secondary-issuance partition overflow".to_string()] }),
                    _ => {}
                }
            }
        }
        let checked = secondary.data.len() as u64;
        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(checked, format!("{checked} exact completed-day partitions; indexed calendar is the chart's day-boundary dependency")))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

/// S17: Every completed date has an exact burnt gap equal to the persisted
/// active-network genesis burnt.
/// The indexed monotone chain-time calendar defines the day boundaries; this
/// chart-level check does not independently prove the calendar itself.
pub struct BurntSupplyGenesisInvariant;

impl Check for BurntSupplyGenesisInvariant {
    fn name(&self) -> &'static str {
        "burnt_supply_genesis_invariant"
    }
    fn description(&self) -> &'static str {
        "Every completed-day total-supply.burnt minus secondary-issuance.burnt equals exact genesis burnt (shannons)"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn run(&self, ctx: &CheckContext, _progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let supply: ChartWrapper<StackedChartDataPoint> = api_get(ctx, "charts/total-supply")?;
        let secondary: ChartWrapper<StackedChartDataPoint> =
            api_get(ctx, "charts/secondary-issuance")?;
        let BurntGapEvidence { gaps, mut findings } =
            exact_burnt_gaps(ctx, &supply.data, &secondary.data)?;
        if !gaps.is_empty() {
            let expected = genesis_baseline_burnt(ctx)?;
            for (date, gap) in &gaps {
                if *gap != expected {
                    findings.push(Finding {
                        entity: date.clone(),
                        details: vec![format!("burnt gap={gap} shannons, persisted genesis baseline={expected} shannons")],
                    });
                }
            }
        }
        let checked = gaps.len() as u64;
        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                checked,
                if checked == 0 {
                    "no completed DAO snapshot day yet; supply, secondary and deposit charts are empty".to_string()
                } else {
                    format!("{checked} exact completed-day burnt gaps; indexed calendar is the chart's day-boundary dependency")
                },
            ))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

/// S18: N random blocks: compare API vs CKB RPC (hash, txCount). Skipped without --rpc-url.
pub struct RpcBlockSpotCheck;

impl Check for RpcBlockSpotCheck {
    fn name(&self) -> &'static str {
        "rpc_block_spot_check"
    }

    /// Reads the sample count: at 0 it has nothing to select.
    fn requires_sampling(&self) -> bool {
        true
    }
    fn description(&self) -> &'static str {
        "Compare block data against CKB RPC node"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn requires_rpc(&self) -> bool {
        true
    }
    fn estimated_total(&self, ctx: &CheckContext) -> Option<u64> {
        Some(ctx.sample_count as u64)
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let rpc_url = ctx
            .rpc_url
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("RPC URL not available"))?;

        let stats = fetch_network_stats(ctx)?;
        let tip = sampling_tip_from_stats(&stats)?;
        if tip == 0 {
            return Ok(CheckResult::pass(0));
        }

        let mut sampler = LcgSampler::new(ctx.seed.wrapping_add(3));
        let blocks = sampler.sample_range(ctx.sample_count, tip + 1);
        let mut findings = vec![];

        for block_num in &blocks {
            // Fetch from our API
            let our_block: BlockResponse = api_get(ctx, &format!("blocks/{}", block_num))?;

            // One RPC fetch covers every compared field.
            let rpc_block = rpc_get_block(ctx, rpc_url, *block_num)?;

            let mut details = vec![];
            if let Some(rpc_block) = rpc_block {
                compare_block_vs_rpc(ctx, &our_block, &rpc_block, *block_num, &mut details);
            }

            if !details.is_empty() {
                findings.push(Finding {
                    entity: format!("block #{}", block_num),
                    details,
                });
            }
            progress.inc(1);
        }

        let checked = blocks.len() as u64;
        if findings.is_empty() {
            Ok(CheckResult::pass(checked))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

#[derive(Clone)]
struct TokenActivitySample {
    lock_hash: String,
    tx_hash: String,
    block_number: i64,
    token_type_hash: String,
    /// Signed net delta as (magnitude, negative), the magnitude in the wide type.
    delta: (TokenBalance, bool),
}

/// S19: sampled token activity entries must match token transfers for tx/token/address net delta.
pub struct TokenActivityTransferBidirectional;

impl Check for TokenActivityTransferBidirectional {
    fn name(&self) -> &'static str {
        "token_activity_transfer_bidirectional"
    }

    /// Reads the sample count: at 0 it has nothing to select.
    fn requires_sampling(&self) -> bool {
        true
    }
    fn description(&self) -> &'static str {
        "Token activity net delta matches token transfers (address/tx/token)"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn estimated_total(&self, ctx: &CheckContext) -> Option<u64> {
        Some(ctx.sample_count as u64)
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let top_addresses: Vec<AddressCandidateResponse> = api_get(ctx, "addresses/top")?;
        if top_addresses.is_empty() || ctx.sample_count == 0 {
            return Ok(CheckResult::pass_with_detail(
                0,
                "no addresses available for token activity sampling".to_string(),
            ));
        }

        let mut candidates = Vec::<TokenActivitySample>::new();
        let mut pool_rows_skipped = 0u64;
        for addr in top_addresses.iter().take(TOKEN_ACTIVITY_ADDRESS_LIMIT) {
            let mut cursor: Option<String> = None;
            let lock_key = normalize_hex_key(&addr.lock_script_hash);

            for _ in 0..TOKEN_ACTIVITY_MAX_PAGES_PER_ADDRESS {
                let path = match cursor.as_ref() {
                    Some(c) => format!(
                        "addresses/{}/activities?filter=token&limit={}&cursor={}",
                        addr.lock_script_hash, TOKEN_ACTIVITY_PAGE_LIMIT, c
                    ),
                    None => format!(
                        "addresses/{}/activities?filter=token&limit={}",
                        addr.lock_script_hash, TOKEN_ACTIVITY_PAGE_LIMIT
                    ),
                };
                let on_cursor_page = cursor.is_some();
                let page: CursorPage<AddressActivityRecord> = api_get(ctx, &path)?;

                for activity in &page.data {
                    let Some(block_number) =
                        committed_activity_block(activity, &addr.lock_script_hash, on_cursor_page)?
                    else {
                        pool_rows_skipped += 1;
                        continue;
                    };
                    for (token_type_hash, delta) in extract_activity_token_deltas(activity)? {
                        candidates.push(TokenActivitySample {
                            lock_hash: lock_key.clone(),
                            tx_hash: normalize_hex_key(&activity.tx_hash),
                            block_number,
                            token_type_hash,
                            delta,
                        });
                    }
                }

                cursor = page.next_cursor;
                if cursor.is_none() {
                    break;
                }
            }

            if candidates.len() >= ctx.sample_count {
                break;
            }
        }

        if candidates.is_empty() {
            return Ok(CheckResult::pass_with_detail(
                0,
                format!(
                    "no committed token activity entries found in sampled addresses \
                     ({pool_rows_skipped} tx-pool rows skipped)"
                ),
            ));
        }

        let target = ctx.sample_count.min(candidates.len());
        let samples = if target == candidates.len() {
            candidates
        } else {
            let mut sampler = LcgSampler::new(ctx.seed.wrapping_add(19));
            let idxs = sampler.sample_range(target, candidates.len() as u64);
            idxs.into_iter()
                .map(|i| candidates[i as usize].clone())
                .collect()
        };

        let mut min_block_by_token = std::collections::HashMap::<String, i64>::new();
        for sample in &samples {
            min_block_by_token
                .entry(sample.token_type_hash.clone())
                .and_modify(|current| *current = (*current).min(sample.block_number))
                .or_insert(sample.block_number);
        }

        let mut transfer_delta_lookup = std::collections::HashMap::<
            (String, String, String),
            (TokenBalance, TokenBalance),
        >::new();

        for (token_type_hash, min_block) in min_block_by_token {
            let mut cursor: Option<String> = None;
            let mut seen_cursors = std::collections::HashSet::<String>::new();
            loop {
                let path = match cursor.as_ref() {
                    Some(c) => format!(
                        "tokens/0x{}/transfers?limit={}&cursor={}",
                        token_type_hash, TOKEN_TRANSFER_PAGE_LIMIT, c
                    ),
                    None => format!(
                        "tokens/0x{}/transfers?limit={}",
                        token_type_hash, TOKEN_TRANSFER_PAGE_LIMIT
                    ),
                };
                let page: CursorPage<TokenTransferApiRecord> = api_get(ctx, &path)?;

                let mut reached_min_block = false;
                for transfer in &page.data {
                    apply_transfer_delta_to_lookup(
                        &mut transfer_delta_lookup,
                        &token_type_hash,
                        transfer,
                    )?;
                    if transfer.block_number < min_block {
                        reached_min_block = true;
                    }
                }

                if reached_min_block {
                    break;
                }

                let Some(next_cursor) = page.next_cursor else {
                    break;
                };
                if !seen_cursors.insert(next_cursor.clone()) {
                    anyhow::bail!(
                        "repeated transfer cursor while scanning token 0x{}: {}",
                        token_type_hash,
                        next_cursor
                    );
                }
                cursor = Some(next_cursor);
            }
        }

        let mut findings = vec![];
        let mut checked = 0u64;

        for sample in &samples {
            let (recv, sent) = transfer_delta_lookup
                .get(&(
                    sample.token_type_hash.clone(),
                    sample.tx_hash.clone(),
                    sample.lock_hash.clone(),
                ))
                .cloned()
                .unwrap_or_default();
            // Net-difference, the larger less the smaller; a zero net is (0, false).
            let (amag, aneg) = if recv >= sent {
                (recv.checked_sub(&sent).expect("recv is the larger"), false)
            } else {
                (sent.checked_sub(&recv).expect("sent is the larger"), true)
            };
            let negative = !amag.is_zero() && aneg;
            let actual = (amag, negative);
            if actual != sample.delta {
                findings.push(Finding {
                    entity: format!(
                        "tx=0x{} lock=0x{} token=0x{}",
                        sample.tx_hash, sample.lock_hash, sample.token_type_hash
                    ),
                    details: vec![format!(
                        "activity delta={} but transfer delta={}",
                        signed_decimal_string(&sample.delta.0, sample.delta.1),
                        signed_decimal_string(&actual.0, actual.1)
                    )],
                });
            }
            checked += 1;
            progress.inc(1);
        }

        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                checked,
                format!(
                    "{checked} sampled token activity entries ({pool_rows_skipped} tx-pool rows \
                     skipped: not chain data)"
                ),
            ))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

fn fetch_owner_spore_map(
    ctx: &CheckContext,
    owner_lock_hash: &str,
) -> anyhow::Result<std::collections::HashMap<String, Option<String>>> {
    let mut map = std::collections::HashMap::<String, Option<String>>::new();
    let mut cursor: Option<String> = None;
    let mut seen_cursors = std::collections::HashSet::<String>::new();

    for _ in 0..SPORE_OWNER_MAX_PAGES {
        let path = match cursor.as_ref() {
            Some(c) => format!(
                "spore/owner/{}?limit={}&cursor={}",
                owner_lock_hash, SPORE_OWNER_PAGE_LIMIT, c
            ),
            None => format!(
                "spore/owner/{}?limit={}",
                owner_lock_hash, SPORE_OWNER_PAGE_LIMIT
            ),
        };
        let page: CursorPage<SporeApiRecord> = api_get(ctx, &path)?;

        for spore in &page.data {
            map.insert(
                normalize_hex_key(&spore.spore_id),
                spore.cluster_id.as_ref().map(|v| normalize_hex_key(v)),
            );
        }

        let Some(next_cursor) = page.next_cursor else {
            break;
        };
        if !seen_cursors.insert(next_cursor.clone()) {
            anyhow::bail!(
                "repeated owner cursor while scanning spore owner {}: {}",
                owner_lock_hash,
                next_cursor
            );
        }
        cursor = Some(next_cursor);
    }

    Ok(map)
}

/// S20: sampled live spores in clusters must be discoverable via owner endpoint (roundtrip).
pub struct SporeOwnerRoundtrip;

impl Check for SporeOwnerRoundtrip {
    fn name(&self) -> &'static str {
        "spore_owner_roundtrip"
    }

    /// Reads the sample count: at 0 it has nothing to select.
    fn requires_sampling(&self) -> bool {
        true
    }
    fn description(&self) -> &'static str {
        "Spore cluster items roundtrip through owner endpoint"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn estimated_total(&self, ctx: &CheckContext) -> Option<u64> {
        let cap = SPORE_CLUSTER_SAMPLE_MAX.saturating_mul(SPORE_PER_CLUSTER_SAMPLE);
        Some(ctx.sample_count.min(cap) as u64)
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let clusters: CursorPage<SporeClusterApiRecord> = api_get(
            ctx,
            &format!("spore/clusters?limit={}", SPORE_CLUSTER_LIST_LIMIT),
        )?;
        if clusters.data.is_empty() || ctx.sample_count == 0 {
            return Ok(CheckResult::pass_with_detail(
                0,
                "no spore clusters available for sampling".to_string(),
            ));
        }

        let cluster_indices = sample_indices_with_cap(
            ctx.seed.wrapping_add(20),
            clusters.data.len(),
            ctx.sample_count,
            SPORE_CLUSTER_SAMPLE_MAX,
        );

        let mut owner_cache = std::collections::HashMap::<
            String,
            std::collections::HashMap<String, Option<String>>,
        >::new();
        let mut findings = vec![];
        let mut checked = 0u64;

        for cluster_idx in cluster_indices {
            let cluster_id_raw = &clusters.data[cluster_idx].cluster_id;
            let cluster_id = normalize_hex_key(cluster_id_raw);
            let spores_path = format!(
                "spore/clusters/{}/spores?limit={}",
                cluster_id_raw, SPORE_CLUSTER_SPORE_PAGE_LIMIT
            );
            let spores_page: CursorPage<SporeApiRecord> = api_get(ctx, &spores_path)?;
            if spores_page.data.is_empty() {
                continue;
            }

            let spore_indices = sample_indices_with_cap(
                ctx.seed.wrapping_add(21) ^ (cluster_idx as u64),
                spores_page.data.len(),
                SPORE_PER_CLUSTER_SAMPLE,
                SPORE_PER_CLUSTER_SAMPLE,
            );

            for spore_idx in spore_indices {
                let spore = &spores_page.data[spore_idx];
                let spore_id = normalize_hex_key(&spore.spore_id);
                if !spore.is_live {
                    findings.push(Finding {
                        entity: format!("spore=0x{}", spore_id),
                        details: vec![
                            "cluster spores endpoint returned non-live spore entry".to_string()
                        ],
                    });
                    checked += 1;
                    progress.inc(1);
                    continue;
                }

                match spore.cluster_id.as_ref().map(|v| normalize_hex_key(v)) {
                    Some(ref cid) if cid == &cluster_id => {}
                    other => {
                        findings.push(Finding {
                            entity: format!("spore=0x{}", spore_id),
                            details: vec![format!(
                                "cluster mismatch: expected 0x{}, endpoint returned {:?}",
                                cluster_id, other
                            )],
                        });
                    }
                }

                let owner_key = normalize_hex_key(&spore.owner_lock_hash);
                if owner_key.is_empty() {
                    findings.push(Finding {
                        entity: format!("spore=0x{}", spore_id),
                        details: vec!["spore owner lock hash is empty".to_string()],
                    });
                    checked += 1;
                    progress.inc(1);
                    continue;
                }

                let owner_spores = if let Some(cached) = owner_cache.get(&owner_key) {
                    cached
                } else {
                    let fetched = fetch_owner_spore_map(ctx, &spore.owner_lock_hash)?;
                    owner_cache.insert(owner_key.clone(), fetched);
                    owner_cache
                        .get(&owner_key)
                        .ok_or_else(|| anyhow::anyhow!("owner cache insert failed"))?
                };

                match owner_spores.get(&spore_id) {
                    None => findings.push(Finding {
                        entity: format!(
                            "spore=0x{} owner=0x{} cluster=0x{}",
                            spore_id, owner_key, cluster_id
                        ),
                        details: vec!["owner endpoint missing sampled cluster spore".to_string()],
                    }),
                    Some(owner_cluster) => {
                        if owner_cluster.as_deref() != Some(cluster_id.as_str()) {
                            findings.push(Finding {
                                entity: format!(
                                    "spore=0x{} owner=0x{} cluster=0x{}",
                                    spore_id, owner_key, cluster_id
                                ),
                                details: vec![format!(
                                    "owner endpoint cluster mismatch: {:?}",
                                    owner_cluster
                                )],
                            });
                        }
                    }
                }

                checked += 1;
                progress.inc(1);
            }
        }

        if checked == 0 {
            return Ok(CheckResult::pass_with_detail(
                0,
                "no live spores sampled from selected clusters".to_string(),
            ));
        }

        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                checked,
                format!("{} sampled spores roundtripped", checked),
            ))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

/// S21: Object asset list/detail/items totals must stay internally consistent.
pub struct ObjectAssetCollectionConsistency;

impl Check for ObjectAssetCollectionConsistency {
    fn name(&self) -> &'static str {
        "object_asset_collection_consistency"
    }

    /// Reads the sample count: at 0 it has nothing to select.
    fn requires_sampling(&self) -> bool {
        true
    }
    fn description(&self) -> &'static str {
        "Object list/detail/items totals are consistent"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn estimated_total(&self, ctx: &CheckContext) -> Option<u64> {
        Some(ctx.sample_count.min(OBJECT_COLLECTION_SAMPLE_MAX) as u64)
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let list_path = format!("assets?type=object&limit={}", OBJECT_ASSET_LIST_LIMIT);
        let assets: AssetListPage<ObjectAssetListApiRecord> = api_get(ctx, &list_path)?;
        if assets.data.is_empty() || ctx.sample_count == 0 {
            return Ok(CheckResult::pass_with_detail(
                0,
                "no object collections available for sampling".to_string(),
            ));
        }

        let sample_indices = sample_indices_with_cap(
            ctx.seed.wrapping_add(30),
            assets.data.len(),
            ctx.sample_count,
            OBJECT_COLLECTION_SAMPLE_MAX,
        );

        let mut findings = vec![];
        let mut checked = 0u64;
        let mut settlement = CountSettlement::default();

        for idx in sample_indices {
            let object = &assets.data[idx];
            let asset = &object.asset;
            let entity = format!("asset={}", asset.id);

            if asset.asset_type != "object" {
                findings.push(Finding {
                    entity,
                    details: vec![format!(
                        "unexpected asset type '{}' in object asset list",
                        asset.asset_type
                    )],
                });
                checked += 1;
                progress.inc(1);
                continue;
            }

            if asset.standard.eq_ignore_ascii_case("spore") {
                progress.inc(1);
                continue;
            }

            let first = read_object_collection_counts(ctx, object, assets.anchor.clone())?;
            let contract = settlement.resolve(ctx, &entity, first, &mut findings, || {
                let page: AssetListPage<ObjectAssetListApiRecord> = api_get(ctx, &list_path)?;
                page.data
                    .iter()
                    .find(|row| row.asset.id == asset.id)
                    .map(|row| read_object_collection_counts(ctx, row, page.anchor.clone()))
                    .transpose()
            })?;
            findings.extend(contract.into_iter().map(|detail| Finding {
                entity: entity.clone(),
                details: vec![detail],
            }));

            checked += 1;
            progress.inc(1);
        }

        let pass_detail = if checked == 0 {
            "no non-spore object collections sampled".to_string()
        } else {
            format!("{} sampled object collections", checked)
        };
        Ok(settlement.finish(checked, findings, pass_detail))
    }
}

/// One reading of an object collection: its `/assets` row against its detail
/// and its item page. The live side is the contract violations no re-read can
/// change.
fn read_object_collection_counts(
    ctx: &CheckContext,
    object: &ObjectAssetListApiRecord,
    list_anchor: Option<AnchorRecord>,
) -> anyhow::Result<CountReading<Vec<String>>> {
    let asset = &object.asset;
    let total_count = object.total_supply.parse::<i64>().map_err(|error| {
        anyhow::anyhow!(
            "asset={} invalid list totalSupply '{}': {}",
            asset.id,
            object.total_supply,
            error
        )
    })?;
    anyhow::ensure!(
        total_count >= 0,
        "asset={} invalid negative list totalSupply={}",
        asset.id,
        total_count
    );
    anyhow::ensure!(
        object.live_count >= 0,
        "asset={} invalid negative list liveCount={}",
        asset.id,
        object.live_count
    );

    let mut contract = vec![];
    let mut differences = vec![];

    let collection_detail: NftCollectionDetailApiRecord =
        api_get(ctx, &format!("assets/objects/{}", asset.id))?;
    let detail_id = normalize_hex_key(&collection_detail.collection_id);
    let asset_id = normalize_hex_key(&asset.id);
    if detail_id != asset_id {
        contract.push(format!(
            "detail collectionId mismatch: detail=0x{}, list=0x{}",
            detail_id, asset_id
        ));
    }
    if collection_detail.total_count != total_count {
        differences.push(format!(
            "detail totalCount={} != list totalSupply={}",
            collection_detail.total_count, total_count
        ));
    }
    if collection_detail.live_count != object.live_count {
        differences.push(format!(
            "detail liveCount={} != list liveCount={}",
            collection_detail.live_count, object.live_count
        ));
    }
    if collection_detail.holders_count != asset.holders_count {
        differences.push(format!(
            "detail holdersCount={} != list holdersCount={}",
            collection_detail.holders_count, asset.holders_count
        ));
    }

    let items: CursorPageWithTotal<serde_json::Value> =
        api_get(ctx, &format!("assets/objects/{}/items?limit=1", asset.id))?;
    match items.total {
        Some(total) if total == collection_detail.total_count => {}
        Some(total) => differences.push(format!(
            "items total={} != detail totalCount={}",
            total, collection_detail.total_count
        )),
        None => contract.push("items response missing total".to_string()),
    }

    Ok(CountReading {
        list_anchor,
        differences,
        live: contract,
    })
}

/// S22: Top token/object asset holders must align with address-page invariants.
pub struct AssetTopHoldersAddressConsistency;

impl Check for AssetTopHoldersAddressConsistency {
    fn name(&self) -> &'static str {
        "asset_top_holders_address_consistency"
    }
    fn description(&self) -> &'static str {
        "Top asset holders align with address, activity-page, cell, and transaction invariants"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn estimated_total(&self, _ctx: &CheckContext) -> Option<u64> {
        Some((TOP_ASSET_LIMIT * TOP_HOLDER_LIMIT * 2) as u64)
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let token_list_path = format!("assets?type=token&limit={}", TOP_ASSET_LIMIT);
        let object_list_path = format!("assets?type=object&limit={}", TOP_ASSET_LIMIT);
        let token_assets: AssetListPage<AssetListApiRecord> = api_get(ctx, &token_list_path)?;
        let object_assets: AssetListPage<AssetListApiRecord> = api_get(ctx, &object_list_path)?;

        if token_assets.data.is_empty() && object_assets.data.is_empty() {
            return Ok(CheckResult::pass_with_detail(
                0,
                "no token/object assets available for holder consistency checks".to_string(),
            ));
        }

        let mut findings = vec![];
        let mut checked = 0u64;
        let mut settlement = CountSettlement::default();
        let mut address_cache = std::collections::HashMap::<String, AddressCountSnapshot>::new();

        for asset in token_assets.data.iter().take(TOP_ASSET_LIMIT) {
            let entity = format!("token={}", asset.id);
            let first = read_token_holder_counts(ctx, asset, token_assets.anchor.clone())?;
            let live = settlement.resolve(ctx, &entity, first, &mut findings, || {
                let page: AssetListPage<AssetListApiRecord> = api_get(ctx, &token_list_path)?;
                page.data
                    .iter()
                    .find(|row| row.id == asset.id)
                    .map(|row| read_token_holder_counts(ctx, row, page.anchor.clone()))
                    .transpose()
            })?;
            if !live.contract.is_empty() {
                findings.push(Finding {
                    entity,
                    details: live.contract,
                });
            }
            let holders = live.holders;

            for holder in holders.data.iter().take(TOP_HOLDER_LIMIT) {
                let mut holder_details = vec![];
                if normalize_hex_key(&holder.lock_script_hash).is_empty() {
                    holder_details.push("holder lock script hash is empty".to_string());
                } else {
                    let snapshot =
                        load_address_snapshot(ctx, &mut address_cache, &holder.lock_script_hash)?;
                    holder_details.extend(address_count_mismatch_details(
                        &holder.lock_script_hash,
                        &snapshot,
                    ));
                }
                holder_details.extend(token_holder_balance_mismatch_details(
                    ctx,
                    &asset.id,
                    &holder.lock_script_hash,
                    &holder.balance,
                )?);

                if !holder_details.is_empty() {
                    findings.push(Finding {
                        entity: format!("token={} holder={}", asset.id, holder.lock_script_hash),
                        details: holder_details,
                    });
                }
                checked += 1;
                progress.inc(1);
            }
        }

        for asset in object_assets.data.iter().take(TOP_ASSET_LIMIT) {
            if asset.asset_type != "object" {
                findings.push(Finding {
                    entity: format!("object={} standard={}", asset.id, asset.standard),
                    details: vec![format!(
                        "unexpected asset type '{}' in object list",
                        asset.asset_type
                    )],
                });
                checked += 1;
                progress.inc(1);
                continue;
            }
            let entity = format!("object={} standard={}", asset.id, asset.standard);
            let first = read_object_holder_counts(ctx, asset, object_assets.anchor.clone())?;
            let live = settlement.resolve(ctx, &entity, first, &mut findings, || {
                let page: AssetListPage<AssetListApiRecord> = api_get(ctx, &object_list_path)?;
                page.data
                    .iter()
                    .find(|row| row.id == asset.id && row.asset_type == "object")
                    .map(|row| read_object_holder_counts(ctx, row, page.anchor.clone()))
                    .transpose()
            })?;
            if !live.contract.is_empty() {
                findings.push(Finding {
                    entity,
                    details: live.contract,
                });
            }
            let holders = live.holders;

            for holder in holders.data.iter().take(TOP_HOLDER_LIMIT) {
                let mut holder_details = vec![];
                if holder.item_count <= 0 {
                    holder_details.push(format!(
                        "holder itemCount={} expected > 0",
                        holder.item_count
                    ));
                }
                if normalize_hex_key(&holder.lock_script_hash).is_empty() {
                    holder_details.push("holder lock script hash is empty".to_string());
                } else {
                    let snapshot =
                        load_address_snapshot(ctx, &mut address_cache, &holder.lock_script_hash)?;
                    holder_details.extend(address_count_mismatch_details(
                        &holder.lock_script_hash,
                        &snapshot,
                    ));
                }

                if !holder_details.is_empty() {
                    findings.push(Finding {
                        entity: format!(
                            "object={} holder={} standard={}",
                            asset.id, holder.lock_script_hash, asset.standard
                        ),
                        details: holder_details,
                    });
                }
                checked += 1;
                progress.inc(1);
            }
        }

        let pass_detail = if checked == 0 {
            "no holders returned by top token/object assets".to_string()
        } else {
            format!(
                "{} holder address checks across top {} token + top {} object assets",
                checked, TOP_ASSET_LIMIT, TOP_ASSET_LIMIT
            )
        };
        Ok(settlement.finish(checked, findings, pass_detail))
    }
}

/// The live side of one asset's holder reading: its top holder page, and the
/// contract violations no re-read can change.
struct HolderCountsLive<H> {
    contract: Vec<String>,
    holders: CursorPageWithTotal<H>,
}

/// One reading of a token's holder count: its `/assets` row against its detail
/// and its holder page.
fn read_token_holder_counts(
    ctx: &CheckContext,
    asset: &AssetListApiRecord,
    list_anchor: Option<AnchorRecord>,
) -> anyhow::Result<CountReading<HolderCountsLive<TokenHolderApiRecord>>> {
    let mut contract = vec![];
    let mut differences = vec![];
    if asset.asset_type != "token" {
        contract.push(format!(
            "unexpected asset type '{}' in token list",
            asset.asset_type
        ));
    }

    let detail: TokenDetailApiRecord = api_get(ctx, &format!("tokens/{}", asset.id))?;
    let detail_id = normalize_hex_key(&detail.type_script_hash);
    let asset_id = normalize_hex_key(&asset.id);
    if detail_id != asset_id {
        contract.push(format!(
            "detail typeScriptHash mismatch: detail=0x{}, list=0x{}",
            detail_id, asset_id
        ));
    }
    if detail.holders_count != asset.holders_count {
        differences.push(format!(
            "detail holdersCount={} != list holdersCount={}",
            detail.holders_count, asset.holders_count
        ));
    }

    let holders: CursorPageWithTotal<TokenHolderApiRecord> = api_get(
        ctx,
        &format!("tokens/{}/holders?limit={}", asset.id, TOP_HOLDER_LIMIT),
    )?;
    match holders.total {
        Some(total) if total == detail.holders_count => {}
        Some(total) => differences.push(format!(
            "holders total={} != detail holdersCount={}",
            total, detail.holders_count
        )),
        None => contract.push("holders response missing total".to_string()),
    }

    Ok(CountReading {
        list_anchor,
        differences,
        live: HolderCountsLive { contract, holders },
    })
}

/// One reading of an object collection's holder count: its `/assets` row
/// against its detail and its holder page (a Spore cluster's own endpoints for
/// the `spore` standard).
fn read_object_holder_counts(
    ctx: &CheckContext,
    asset: &AssetListApiRecord,
    list_anchor: Option<AnchorRecord>,
) -> anyhow::Result<CountReading<HolderCountsLive<NftHolderApiRecord>>> {
    let (detail_id, detail_holders_count, holders): (
        String,
        i64,
        CursorPageWithTotal<NftHolderApiRecord>,
    ) = if asset.standard.eq_ignore_ascii_case("spore") {
        let detail: SporeClusterDetailApiRecord =
            api_get(ctx, &format!("spore/clusters/{}", asset.id))?;
        let holders_page: CursorPageWithTotal<NftHolderApiRecord> = api_get(
            ctx,
            &format!(
                "spore/clusters/{}/holders?limit={}",
                asset.id, TOP_HOLDER_LIMIT
            ),
        )?;
        (detail.cluster_id, detail.holders_count, holders_page)
    } else {
        let detail: NftCollectionDetailApiRecord =
            api_get(ctx, &format!("assets/objects/{}", asset.id))?;
        let holders_page: CursorPageWithTotal<NftHolderApiRecord> = api_get(
            ctx,
            &format!(
                "assets/objects/{}/holders?limit={}",
                asset.id, TOP_HOLDER_LIMIT
            ),
        )?;
        (detail.collection_id, detail.holders_count, holders_page)
    };

    let mut contract = vec![];
    let mut differences = vec![];
    let detail_id_key = normalize_hex_key(&detail_id);
    let asset_id_key = normalize_hex_key(&asset.id);
    if detail_id_key != asset_id_key {
        contract.push(format!(
            "detail id mismatch: detail=0x{}, list=0x{}",
            detail_id_key, asset_id_key
        ));
    }
    if detail_holders_count != asset.holders_count {
        differences.push(format!(
            "detail holdersCount={} != list holdersCount={}",
            detail_holders_count, asset.holders_count
        ));
    }
    match holders.total {
        Some(total) if total == detail_holders_count => {}
        Some(total) => differences.push(format!(
            "holders total={} != detail holdersCount={}",
            total, detail_holders_count
        )),
        None => contract.push("holders response missing total".to_string()),
    }

    Ok(CountReading {
        list_anchor,
        differences,
        live: HolderCountsLive { contract, holders },
    })
}

/// S23: Identity collection holder counts match aggregate, and top holders'
/// identity counts do not exceed their live cell counts (each identity = 1 cell).
pub struct IdentityCollectionHolderConsistency;

impl Check for IdentityCollectionHolderConsistency {
    fn name(&self) -> &'static str {
        "identity_collection_holder_consistency"
    }
    fn description(&self) -> &'static str {
        "Identity holder counts match aggregate and do not exceed live cell counts"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn estimated_total(&self, _ctx: &CheckContext) -> Option<u64> {
        Some(2) // dotbit + did:ckb
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let identity_collections = ["dotbit", "did_ckb"];
        let mut findings = vec![];
        let mut checked = 0u64;

        for collection_slug in &identity_collections {
            // 1. Fetch the collection aggregate.
            let detail: NftCollectionDetailApiRecord =
                match api_get(ctx, &format!("assets/identities/{}", collection_slug)) {
                    Ok(d) => d,
                    Err(_) => {
                        progress.inc(1);
                        continue; // Collection may not exist yet
                    }
                };

            // 2. Fetch top holders (already sorted by count desc).
            let holders: CursorPageWithTotal<NftHolderApiRecord> = api_get(
                ctx,
                &format!(
                    "assets/identities/{}/holders?limit={}",
                    collection_slug, IDENTITY_HOLDER_SPOT_CHECK_LIMIT
                ),
            )?;

            // 3. Check holders_count consistency with aggregate.
            match holders.total {
                Some(total) if total == detail.holders_count => {}
                Some(total) => findings.push(Finding {
                    entity: format!("identity_collection={}", collection_slug),
                    details: vec![format!(
                        "holders total={} != aggregate holders_count={}",
                        total, detail.holders_count
                    )],
                }),
                None => findings.push(Finding {
                    entity: format!("identity_collection={}", collection_slug),
                    details: vec!["holders response missing total".to_string()],
                }),
            }

            // 4. For each top holder, verify identity count <= live cell count.
            // Each identity (dotbit/.bit account, did:ckb) is stored in a cell
            // locked by the owner's lock script, so the address must have at
            // least as many live cells as identity items.
            for holder in holders.data.iter().take(IDENTITY_HOLDER_SPOT_CHECK_LIMIT) {
                if holder.item_count <= 0 {
                    findings.push(Finding {
                        entity: format!(
                            "identity_collection={} holder={}",
                            collection_slug, holder.lock_script_hash
                        ),
                        details: vec![format!(
                            "holder item_count={} expected > 0",
                            holder.item_count
                        )],
                    });
                    continue;
                }

                let addr: AddressDetailApiRecord =
                    match api_get(ctx, &format!("addresses/{}", holder.lock_script_hash)) {
                        Ok(a) => a,
                        Err(_) => continue, // address may not be resolvable
                    };

                if holder.item_count > addr.live_cells_count {
                    findings.push(Finding {
                        entity: format!(
                            "identity_collection={} holder={}",
                            collection_slug, holder.lock_script_hash
                        ),
                        details: vec![format!(
                            "identity count={} > live_cells_count={} \
                             (each identity is a cell, indicates over-counting)",
                            holder.item_count, addr.live_cells_count
                        )],
                    });
                }
            }

            checked += 1;
            progress.inc(1);
        }

        if checked == 0 {
            return Ok(CheckResult::pass_with_detail(
                0,
                "no identity collections found".to_string(),
            ));
        }

        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                checked,
                format!("{} identity collections validated", checked),
            ))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

// ---------------------------------------------------------------------------
// CKB RPC helpers (blocking, used only by S18)
// ---------------------------------------------------------------------------

#[derive(serde::Serialize)]
struct JsonRpcRequest {
    jsonrpc: &'static str,
    id: u64,
    method: &'static str,
    params: Vec<serde_json::Value>,
}

#[derive(serde::Deserialize)]
struct JsonRpcResponse {
    result: Option<serde_json::Value>,
}

fn rpc_call(
    ctx: &CheckContext,
    rpc_url: &str,
    method: &'static str,
    params: Vec<serde_json::Value>,
) -> anyhow::Result<Option<serde_json::Value>> {
    let req = JsonRpcRequest {
        jsonrpc: "2.0",
        id: 1,
        method,
        params,
    };
    let resp: JsonRpcResponse = ctx.http.post(rpc_url).json(&req).send()?.json()?;
    Ok(resp.result)
}

fn rpc_get_block(
    ctx: &CheckContext,
    rpc_url: &str,
    block_num: u64,
) -> anyhow::Result<Option<serde_json::Value>> {
    let hex_num = format!("0x{:x}", block_num);
    rpc_call(
        ctx,
        rpc_url,
        "get_block_by_number",
        vec![serde_json::Value::String(hex_num)],
    )
}

/// Compare a block response against the node's `get_block_by_number` JSON:
/// hash, tx/proposal/uncle counts, compact_target, exact difficulty, and the
/// miner address rendered from the cellbase witness lock. Fields the RPC JSON
/// does not carry are skipped (mock servers may return partial blocks).
fn compare_block_vs_rpc(
    ctx: &CheckContext,
    ours: &BlockResponse,
    rpc_block: &serde_json::Value,
    block_num: u64,
    details: &mut Vec<String>,
) {
    if let Some(rpc_hash) = rpc_block
        .get("header")
        .and_then(|h| h.get("hash"))
        .and_then(|h| h.as_str())
    {
        if ours.hash != rpc_hash {
            details.push(format!(
                "hash mismatch: ours={}, rpc={}",
                &ours.hash[..ours.hash.len().min(18)],
                &rpc_hash[..rpc_hash.len().min(18)],
            ));
        }
    }

    if let Some(txs) = rpc_block.get("transactions").and_then(|t| t.as_array()) {
        let rpc_tc = txs.len() as i32;
        if ours.transactions_count != rpc_tc {
            details.push(format!(
                "tx_count: ours={}, rpc={}",
                ours.transactions_count, rpc_tc,
            ));
        }
    }

    if let Some(proposals) = rpc_block.get("proposals").and_then(|p| p.as_array()) {
        let rpc_pc = proposals.len() as i32;
        if ours.proposals_count != rpc_pc {
            details.push(format!(
                "proposals_count: ours={}, rpc={}",
                ours.proposals_count, rpc_pc,
            ));
        }
    }

    if let Some(uncles) = rpc_block.get("uncles").and_then(|u| u.as_array()) {
        let rpc_uc = uncles.len() as i32;
        if ours.uncles_count != rpc_uc {
            details.push(format!(
                "uncles_count: ours={}, rpc={}",
                ours.uncles_count, rpc_uc,
            ));
        }
    }

    if let Some(rpc_compact_hex) = rpc_block
        .get("header")
        .and_then(|h| h.get("compact_target"))
        .and_then(|c| c.as_str())
    {
        if let Ok(rpc_compact) = u32::from_str_radix(rpc_compact_hex.trim_start_matches("0x"), 16) {
            let ours_compact = ours.compact_target.trim_start_matches("0x").to_string();
            if u32::from_str_radix(&ours_compact, 16) != Ok(rpc_compact) {
                details.push(format!(
                    "compact_target: ours={}, rpc={}",
                    ours.compact_target, rpc_compact_hex,
                ));
            }
            let rpc_difficulty =
                ckb_types::utilities::compact_to_difficulty(rpc_compact).to_string();
            if ours.difficulty != rpc_difficulty {
                details.push(format!(
                    "difficulty: ours={}, rpc={}",
                    ours.difficulty, rpc_difficulty,
                ));
            }
        }
    }

    // Miner address: rendered from the cellbase witness lock (the block's own
    // miner per RFC-0022). Skipped when the API omits it (direct-read mode
    // disabled) and for the unmined genesis block.
    if block_num > 0 {
        if let Some(ours_miner) = ours.miner_address.as_deref() {
            let rpc_witness = rpc_block
                .get("transactions")
                .and_then(|t| t.as_array())
                .and_then(|txs| txs.first())
                .and_then(|cellbase| cellbase.get("witnesses"))
                .and_then(|w| w.as_array())
                .and_then(|w| w.first())
                .and_then(|w| w.as_str());
            if let Some(witness_hex) = rpc_witness {
                match miner_address_from_witness(witness_hex, ctx.network) {
                    Ok(expected) => {
                        if ours_miner != expected {
                            details.push(format!(
                                "miner_address: ours={}, rpc_witness={}",
                                ours_miner, expected,
                            ));
                        }
                    }
                    Err(error) => details.push(format!(
                        "miner_address: rpc_witness cannot be rendered: {error} (ours={ours_miner})"
                    )),
                }
            }
        }
    }
}

/// Render the miner address from a cellbase first-witness hex string, by the
/// one encoding (`ckbadger_common::script_to_address`; every lock has an
/// address, RFC 0021 sets no length limit). Consensus admits a cellbase only
/// with a `CellbaseWitness` whose lock hash type is a CKB one, so a witness
/// that is not hex, not a `CellbaseWitness` or whose lock does not encode is
/// an error naming why, never a skipped comparison.
fn miner_address_from_witness(witness_hex: &str, network: &str) -> Result<String, String> {
    use ckb_types::prelude::*;
    let bytes = hex::decode(witness_hex.trim_start_matches("0x"))
        .map_err(|error| format!("not hex: {error}"))?;
    let reader = ckb_types::packed::CellbaseWitnessReader::from_slice(&bytes)
        .map_err(|error| format!("not a CellbaseWitness: {error}"))?;
    let lock = reader.to_entity().lock();
    let code_hash = lock.code_hash().raw_data().to_vec();
    let hash_type = i16::from(lock.hash_type().as_bytes()[0]);
    let args = lock.args().raw_data().to_vec();
    ckbadger_common::script_to_address(&code_hash, hash_type, &args, network)
        .map_err(|error| format!("lock: {error}"))
}

// ============================================
// Registration
// ============================================

/// Return all API-based checks (fast + sampling).
/// S24: every DAO deposit is listed under its own status, and no status listing
/// carries an outpoint the deposit table does not.
///
/// `dao_by_status_block` keys embed a *mutable* field, so every 0→1→2
/// transition has to delete the old index row and write the new one in the same
/// atomic batch. A leaked row is invisible until someone pages onto it — and
/// then it fails that request outright — so this is a full-table cross-check
/// rather than a sample: coverage cannot depend on which pages a user happens
/// to open.
///
/// Exact on live data. The chain advances during the walk and DAO status only
/// moves forward, so walking the unfiltered listing first and the status
/// listings in ascending order makes a concurrent transition unambiguous: the
/// deposit turns up in a listing at or after its recorded status, never before
/// it. A reorg can move status backwards, so one is detected and reported
/// instead of being folded into findings.
pub struct DaoStatusIndexMatchesDeposits;

const DAO_DEPOSITS_PAGE_LIMIT: usize = 100;
/// Runaway guard: mainnet holds ~92k deposits (~920 pages). Reaching this means
/// the cursor is not advancing, which is itself a defect — so it errors instead
/// of silently truncating the walk.
const DAO_DEPOSITS_MAX_PAGES: usize = 50_000;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DaoDepositRecord {
    tx_hash: String,
    output_index: i32,
    status: String,
    deposit_block_number: i64,
}

fn dao_status_label(status: i16) -> &'static str {
    match status {
        0 => "deposited",
        1 => "withdrawing",
        2 => "withdrawn",
        _ => "unknown",
    }
}

fn dao_status_rank(label: &str) -> Option<i16> {
    match label {
        "deposited" => Some(0),
        "withdrawing" => Some(1),
        "withdrawn" => Some(2),
        _ => None,
    }
}

fn dao_outpoint_key(tx_hash: &str, output_index: i32) -> String {
    format!("{}:{}", tx_hash.to_lowercase(), output_index)
}

/// Walk `/dao/deposits` (one status, or every deposit) to its last page.
///
/// Generic over the row type so a check decodes exactly the fields it reads.
pub(super) fn walk_dao_deposits<T: serde::de::DeserializeOwned>(
    ctx: &CheckContext,
    progress: &ProgressReporter,
    status: Option<i16>,
) -> anyhow::Result<Vec<T>> {
    let status_query = match status {
        Some(status) => format!("status={status}&"),
        None => String::new(),
    };
    let mut rows: Vec<T> = Vec::new();
    let mut cursor: Option<String> = None;

    for _ in 0..DAO_DEPOSITS_MAX_PAGES {
        let path = match cursor.as_deref() {
            Some(cursor) => format!(
                "dao/deposits?{status_query}limit={DAO_DEPOSITS_PAGE_LIMIT}&cursor={cursor}"
            ),
            None => format!("dao/deposits?{status_query}limit={DAO_DEPOSITS_PAGE_LIMIT}"),
        };
        let page: CursorPage<T> = api_get(ctx, &path)?;
        progress.inc(page.data.len() as u64);
        rows.extend(page.data);
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => return Ok(rows),
        }
    }

    anyhow::bail!(
        "dao/deposits walk did not terminate within {} pages (status={:?}, rows collected={})",
        DAO_DEPOSITS_MAX_PAGES,
        status,
        rows.len()
    )
}

/// One row observed in a status listing.
#[derive(Clone, Copy)]
struct DaoIndexRow {
    status: i16,
    deposit_block: i64,
}

/// What the walks observed, in the form the verdict is derived from.
struct DaoStatusIndexObservation {
    /// outpoint -> (status rank reported by the unfiltered listing, deposit block)
    recorded: HashMap<String, (i16, i64)>,
    /// outpoint -> every status listing row it appeared in, in ascending order
    indexed: HashMap<String, Vec<DaoIndexRow>>,
    /// Deposit block of the newest deposit at the moment the walk started.
    /// Anything above it entered the table mid-check.
    newest_deposit_block: i64,
}

/// Absorbed observations that are legitimate on a live chain, not findings.
#[derive(Default, PartialEq, Eq, Debug)]
struct DaoStatusIndexAbsorbed {
    /// Deposits that moved to a later status while the check was running.
    transitions: u64,
    /// Deposits created after the unfiltered walk read its newest page.
    created_mid_check: u64,
}

/// Classify the observation. Pure so the live-chain rules are testable.
fn evaluate_dao_status_index(
    observed: &DaoStatusIndexObservation,
) -> (Vec<Finding>, DaoStatusIndexAbsorbed) {
    let mut findings = Vec::new();
    let mut absorbed = DaoStatusIndexAbsorbed::default();

    for (outpoint, (recorded_rank, deposit_block)) in &observed.recorded {
        match observed.indexed.get(outpoint) {
            None => findings.push(Finding {
                entity: outpoint.clone(),
                details: vec![format!(
                    "deposit appears in no status listing: status={}, deposit_block={}",
                    dao_status_label(*recorded_rank),
                    deposit_block
                )],
            }),
            Some(rows) => {
                for row in rows {
                    match row.status.cmp(recorded_rank) {
                        std::cmp::Ordering::Equal => {}
                        // Status only moves forward, so a later listing means the
                        // deposit transitioned while this check was running.
                        std::cmp::Ordering::Greater => absorbed.transitions += 1,
                        std::cmp::Ordering::Less => findings.push(Finding {
                            entity: outpoint.clone(),
                            details: vec![format!(
                                "status listing is behind the deposit: indexed under {}, deposit reports {}",
                                dao_status_label(row.status),
                                dao_status_label(*recorded_rank)
                            )],
                        }),
                    }
                }
            }
        }
    }

    for (outpoint, rows) in &observed.indexed {
        if observed.recorded.contains_key(outpoint) {
            continue;
        }
        // A deposit created after the unfiltered walk read its newest page is
        // expected to be missing from it.
        if rows
            .iter()
            .all(|row| row.deposit_block > observed.newest_deposit_block)
        {
            absorbed.created_mid_check += 1;
            continue;
        }
        findings.push(Finding {
            entity: outpoint.clone(),
            details: vec![format!(
                "status listing {} has an outpoint the deposit listing does not",
                rows.iter()
                    .map(|row| dao_status_label(row.status))
                    .collect::<Vec<_>>()
                    .join(", ")
            )],
        });
    }

    (findings, absorbed)
}

impl Check for DaoStatusIndexMatchesDeposits {
    fn name(&self) -> &'static str {
        "dao_status_index_matches_deposits"
    }

    fn description(&self) -> &'static str {
        "Every DAO deposit is listed under its own status and no status listing is stale"
    }

    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }

    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let tip_height = fetch_network_stats(ctx)?.latest_block;
        let tip_before: BlockResponse = api_get(ctx, &format!("blocks/{tip_height}"))?;

        progress.set_message("dao/deposits (all)");
        let deposits = walk_dao_deposits::<DaoDepositRecord>(ctx, progress, None)?;

        // The unfiltered listing is ordered by deposit block DESC.
        let newest_deposit_block = deposits
            .first()
            .map(|record| record.deposit_block_number)
            .unwrap_or(i64::MIN);

        let mut recorded: HashMap<String, (i16, i64)> = HashMap::with_capacity(deposits.len());
        let mut findings: Vec<Finding> = Vec::new();
        for record in &deposits {
            let outpoint = dao_outpoint_key(&record.tx_hash, record.output_index);
            let Some(rank) = dao_status_rank(&record.status) else {
                findings.push(Finding {
                    entity: outpoint,
                    details: vec![format!("unknown deposit status '{}'", record.status)],
                });
                continue;
            };
            if recorded
                .insert(outpoint.clone(), (rank, record.deposit_block_number))
                .is_some()
            {
                findings.push(Finding {
                    entity: outpoint,
                    details: vec!["deposit listed twice by the unfiltered listing".to_string()],
                });
            }
        }

        let mut indexed: HashMap<String, Vec<DaoIndexRow>> = HashMap::with_capacity(recorded.len());
        let mut index_rows = 0u64;
        for status in [0i16, 1, 2] {
            progress.set_message(&format!("dao/deposits?status={status}"));
            for record in walk_dao_deposits::<DaoDepositRecord>(ctx, progress, Some(status))? {
                index_rows += 1;
                let outpoint = dao_outpoint_key(&record.tx_hash, record.output_index);
                let expected = dao_status_label(status);
                if record.status != expected {
                    findings.push(Finding {
                        entity: outpoint.clone(),
                        details: vec![format!(
                            "status listing {status} returned a deposit reporting '{}' (expected '{expected}')",
                            record.status
                        )],
                    });
                }
                indexed.entry(outpoint).or_default().push(DaoIndexRow {
                    status,
                    deposit_block: record.deposit_block_number,
                });
            }
        }

        let observed = DaoStatusIndexObservation {
            recorded,
            indexed,
            newest_deposit_block,
        };
        let (cross_findings, absorbed) = evaluate_dao_status_index(&observed);
        findings.extend(cross_findings);

        // A reorg can move a deposit's status backwards, which is the one thing
        // that looks like the defect this check hunts. Detect it and say so
        // rather than reporting findings the chain, not the index, produced.
        let tip_after: BlockResponse = api_get(ctx, &format!("blocks/{tip_height}"))?;
        let reorged = tip_after.hash != tip_before.hash;

        let deposits_checked = observed.recorded.len() as u64;
        if reorged {
            // The anchor this walk was pinned to no longer exists, so neither
            // the findings nor their absence say anything about the index. An
            // anchor change is inconclusive on its own evidence — reporting a
            // green line with the word INCONCLUSIVE inside it hid exactly that.
            return Ok(CheckResult::inconclusive(format!(
                "block {} changed hash during the walk (reorg); {} deposit(s) and {} finding(s) \
                 discarded because the anchor moved — rerun",
                tip_height,
                deposits_checked,
                findings.len()
            )));
        }

        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(
                deposits_checked,
                format!(
                    "{} deposits, {} status index rows, {} concurrent transition(s) and {} new deposit(s) absorbed",
                    format_number(deposits_checked),
                    format_number(index_rows),
                    absorbed.transitions,
                    absorbed.created_mid_check
                ),
            ))
        } else {
            Ok(CheckResult::fail(deposits_checked, findings))
        }
    }
}

/// Every participant of a transaction must be able to find it again.
///
/// The whole point of the participant model is that `addr_txs` rows are derived
/// from `TxActions.participants` rather than from cells: one derivation, no
/// join to drift. This check reads it back from the other end — for each party
/// of a recent activity, the party's own transaction index must contain that
/// transaction. A `Lock` party is looked up by address, a protocol-named party
/// by its 20-byte prefix.
///
/// A feed row sends in full only the parties it draws (lane feed, ruling 14 of
/// gate P), so every party is read from the transaction's own activity, which
/// draws them all; the feed row's `participantCount` and `partyIds` are held
/// against those parties, one finding naming the transaction where they differ.
pub struct ParticipantRowsConsistency;

/// How many recent activities the check walks, and how deep it pages each
/// party's transaction list looking for the transaction.
const PARTICIPANT_ROWS_ACTIVITY_LIMIT: usize = 50;
const PARTICIPANT_ROWS_TX_LOOKUP_LIMIT: usize = 100;

impl Check for ParticipantRowsConsistency {
    fn name(&self) -> &'static str {
        "participant_rows_consistency"
    }
    fn description(&self) -> &'static str {
        "Every participant of a recent activity finds that transaction in its own tx index"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn requires_rpc(&self) -> bool {
        false
    }
    /// The recent-activity sample is sized by `--sample-count`.
    fn requires_sampling(&self) -> bool {
        true
    }
    fn estimated_total(&self, ctx: &CheckContext) -> Option<u64> {
        Some(ctx.sample_count.min(PARTICIPANT_ROWS_ACTIVITY_LIMIT) as u64)
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let limit = ctx.sample_count.min(PARTICIPANT_ROWS_ACTIVITY_LIMIT);
        if limit == 0 {
            anyhow::bail!(
                "participant_rows_consistency was run with --sample-count 0: an empty sample \
                 verifies nothing"
            );
        }
        let page: CursorPage<GlobalActivityApiRecord> =
            api_get(ctx, &format!("activities?limit={}", limit))?;

        let mut findings = vec![];
        let mut checked = 0u64;
        for activity in &page.data {
            let own: TransactionActivityApiRecord =
                api_get(ctx, &format!("transactions/{}/activity", activity.tx_hash))?;
            // the feed row names every party the transaction's own activity draws, in its order
            let named: Vec<Option<String>> = own
                .participants
                .iter()
                .map(|p| {
                    p.lock_hash
                        .as_deref()
                        .map(|hash| hash.get(..42).unwrap_or(hash).to_string())
                        .or_else(|| p.lock_hash_prefix.clone())
                })
                .collect();
            let feed: Vec<Option<String>> = activity
                .party_ids
                .iter()
                .map(|(id, _)| Some(id.clone()))
                .collect();
            if activity.participant_count != own.participants.len()
                || own.participant_count != own.participants.len()
                || feed != named
            {
                findings.push(Finding {
                    entity: format!("tx={}", activity.tx_hash),
                    details: vec![format!(
                        "the feed row counts {} parties and its partyIds name {} ({}); the \
                         transaction's own activity counts {} and draws {}",
                        activity.participant_count,
                        activity.party_ids.len(),
                        if feed == named {
                            "the transaction's parties, in its order"
                        } else {
                            "not the transaction's parties in its order"
                        },
                        own.participant_count,
                        own.participants.len(),
                    )],
                });
            }
            // the row's items, stated once, against what every party moves (lane feed, part 4)
            let moved = items_moved_by(&own.participants)?;
            if activity.items != moved {
                let said = |items: &[RowItemApiRecord]| {
                    items
                        .iter()
                        .map(|i| {
                            format!(
                                "{} {} {}{} by {}",
                                i.kind,
                                i.type_script_hash
                                    .as_deref()
                                    .or(i.object_id.as_deref())
                                    .or(i.identity_id.as_deref())
                                    .unwrap_or("?"),
                                i.movement,
                                i.amount
                                    .as_deref()
                                    .map(|a| format!(" {a}"))
                                    .unwrap_or_default(),
                                i.parties
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("; ")
                };
                findings.push(Finding {
                    entity: format!("tx={}", activity.tx_hash),
                    details: vec![format!(
                        "the row states its items as [{}]; every party of its own activity moves [{}]",
                        said(&activity.items),
                        said(&moved)
                    )],
                });
            }
            for participant in &own.participants {
                let (path, entity) = match (&participant.lock_hash, &participant.lock_hash_prefix) {
                    // Resolved or plain cell participant: its full lock hash is
                    // the address index key.
                    (Some(lock_hash), _) => (
                        format!(
                            "addresses/{}/transactions?limit={}",
                            lock_hash, PARTICIPANT_ROWS_TX_LOOKUP_LIMIT
                        ),
                        format!("lock_hash={}", lock_hash),
                    ),
                    // Named but unresolved: only the prefix index can answer.
                    (None, Some(prefix)) => (
                        format!(
                            "addresses/prefix/{}/transactions?limit={}",
                            prefix, PARTICIPANT_ROWS_TX_LOOKUP_LIMIT
                        ),
                        format!("lock_hash_prefix={}", prefix),
                    ),
                    (None, None) => {
                        findings.push(Finding {
                            entity: format!("tx={}", activity.tx_hash),
                            details: vec![
                                "participant carries neither lockHash nor lockHashPrefix"
                                    .to_string(),
                            ],
                        });
                        continue;
                    }
                };
                let rows: CursorPage<AddressTxHashRecord> = api_get(ctx, &path)?;
                if !rows.data.iter().any(|row| row.tx_hash == activity.tx_hash) {
                    findings.push(Finding {
                        entity,
                        details: vec![format!(
                            "participant of tx={} (block {}) has no row for it in its own transaction index",
                            activity.tx_hash, activity.block_number
                        )],
                    });
                }
            }
            checked += 1;
            progress.inc(1);
        }

        if findings.is_empty() {
            Ok(CheckResult::pass(checked))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

// ── Participant sent matches the input locks ───────────────────────────────

/// The route a check reads a transaction's cells from, its inputs and outputs
/// each with its lock and type script: `/transactions/{hash}/detail`.
/// `/transactions/{hash}` answers the summary, no cell (lane "scripts list",
/// round 2, item 7: S40 `participant_sent_matches_input_locks` and S42
/// `activity_recognized_types_match_cells` read it and erred on every real
/// activity). The one path for every check that reads a transaction's cells.
///
/// What the route reads where: the transaction itself (its inputs' out points,
/// its outputs with their scripts) from the node's own store, through the
/// API's direct CKB RocksDB reader; each input's cell (its lock, its type) from
/// ckbadger's stores, as the domain store's consumed marker and the
/// append-only payload hold it, a missing one the API's 500 (no input is
/// answered without its cell). With the reader not open the route answers 500
/// "details unavailable: CKB RocksDB reader is not open", which a check
/// reports as its error, naming that.
pub fn transaction_cells_path(tx_hash: &str) -> String {
    format!("transactions/{tx_hash}/detail")
}

/// Every party of a sampled activity states that it sent (`sent`, the
/// indexer's senders bit `TAG_INPUT`) exactly when its lock is the lock of at
/// least one input of the transaction. The inputs' cells are read from
/// ckbadger's own stores (`/transactions/{hash}/detail`'s inputs,
/// [`transaction_cells_path`]: each consumed cell as the domain and
/// append-only stores hold it, the transaction's input list from the node's
/// own transaction through the API's CKB RocksDB reader, which must be open),
/// their locks hashed here, so the bit is checked against an independent
/// record. A party sends with no input of its
/// lock, holds an input without sending, or an input's lock is no sending
/// party: a finding naming the transaction and the lock. A store synced before
/// the bit existed reads as "nobody sent" and fails here.
///
/// The parties are read where every one is drawn: the transaction's own
/// activity (`/transactions/{hash}/activity`); a feed row draws at most six
/// (lane feed), so an input of an undrawn sender would read as no party's. And
/// the feed row's own statement of the bit, the tags of each party it names
/// (`partyIds`, from which a folded run counts its senders), must say what
/// `sent` says.
pub struct ParticipantSentMatchesInputLocks;

/// How many recent activities the check reads (each costs one transaction read).
const PARTICIPANT_SENT_ACTIVITY_LIMIT: usize = 50;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SentParticipantRecord {
    lock_hash: Option<String>,
    lock_hash_prefix: Option<String>,
    sent: bool,
}

/// A sampled feed row: its transaction, and every party by its short id with
/// its tags (`partyIds`, lane feed).
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SentFeedRecord {
    tx_hash: String,
    block_number: i64,
    party_ids: Vec<(String, u16)>,
}

/// The transaction's own activity: every party drawn, each with `sent`.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SentActivityRecord {
    participants: Vec<SentParticipantRecord>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct InputLockRecord {
    code_hash: String,
    hash_type: String,
    args: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct TransactionInputRecord {
    lock: Option<InputLockRecord>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct TransactionInputsRecord {
    inputs: Vec<TransactionInputRecord>,
}

/// The lock hash of an input as the API states its lock script.
fn input_lock_hash(lock: &InputLockRecord) -> anyhow::Result<String> {
    let hash_type = ckbadger_common::hash_type_from_label(&lock.hash_type)
        .ok_or_else(|| anyhow::anyhow!("input lock hash type {:?} is unknown", lock.hash_type))?;
    let code_hash = parse_hex_bytes(&lock.code_hash)
        .map_err(|e| anyhow::anyhow!("input lock code hash {:?}: {e}", lock.code_hash))?;
    let args = parse_hex_bytes(&lock.args)
        .map_err(|e| anyhow::anyhow!("input lock args {:?}: {e}", lock.args))?;
    Ok(format!(
        "0x{}",
        hex::encode(ckbadger_common::script_hash(&code_hash, hash_type, &args))
    ))
}

fn parse_hex_bytes(value: &str) -> Result<Vec<u8>, String> {
    let stripped = value
        .strip_prefix("0x")
        .ok_or_else(|| "no 0x prefix".to_string())?;
    hex::decode(stripped).map_err(|e| e.to_string())
}

/// The findings of one activity against its inputs' locks: every party's
/// `sent` (its transaction's own activity, every party drawn) must equal "its
/// lock is an input's lock", every input's lock must be a party that sent,
/// and the feed row must name every party with the senders bit `sent` says.
fn participant_sent_findings(
    feed: &SentFeedRecord,
    activity: &SentActivityRecord,
    inputs: &TransactionInputsRecord,
) -> anyhow::Result<Vec<Finding>> {
    let entity = format!("tx={} (block {})", feed.tx_hash, feed.block_number);
    let mut details = vec![];
    let mut input_locks = std::collections::BTreeSet::new();
    for (index, input) in inputs.inputs.iter().enumerate() {
        match &input.lock {
            Some(lock) => {
                input_locks.insert(normalize_hex_key(
                    &input_lock_hash(lock)
                        .map_err(|e| anyhow::anyhow!("{entity}: input {index}: {e}"))?,
                ));
            }
            // Not reached through the routes as they are: the feed holds no
            // cellbase row (`ensure_no_cellbase_activity`), and the detail
            // route answers a non-cellbase input whose cell the store does
            // not hold with a 500 (`required_committed_input_cell`), which
            // this check reports as its error. A lockless input here is a
            // route that answered one.
            None => details.push(format!(
                "input {index} states no lock: the detail route answered a non-cellbase input \
                 without its cell"
            )),
        }
    }
    let mut senders = std::collections::BTreeSet::new();
    for party in &activity.participants {
        let (name, holds) = match (&party.lock_hash, &party.lock_hash_prefix) {
            (Some(lock_hash), _) => {
                let key = normalize_hex_key(lock_hash);
                let holds = input_locks.contains(&key);
                if party.sent {
                    senders.insert(key);
                }
                (format!("lock {lock_hash}"), holds)
            }
            // A protocol-named party no lock resolves: it holds no cell here.
            (None, Some(prefix)) => (format!("prefix {prefix}"), false),
            (None, None) => {
                details.push("a party carries neither lockHash nor lockHashPrefix".to_string());
                continue;
            }
        };
        if party.sent != holds {
            details.push(if party.sent {
                format!("{name} states sent, but no input of the transaction has its lock")
            } else {
                format!("{name} holds an input of the transaction but states it did not send")
            });
        }
    }
    for lock in input_locks.difference(&senders) {
        if !activity
            .participants
            .iter()
            .any(|p| p.lock_hash.as_deref().map(normalize_hex_key).as_deref() == Some(lock))
        {
            details.push(format!("input lock 0x{lock} is no party of the activity"));
        }
    }
    // the feed row's statement of the bit: every party by its short id with
    // its tags, the senders bit there the one a folded run counts
    if feed.party_ids.len() != activity.participants.len() {
        details.push(format!(
            "the feed row names {} parties; the transaction's own activity draws {}",
            feed.party_ids.len(),
            activity.participants.len()
        ));
    }
    for party in &activity.participants {
        let (name, id) = match (&party.lock_hash, &party.lock_hash_prefix) {
            (Some(lock_hash), _) => (
                format!("lock {lock_hash}"),
                lock_hash.get(..42).unwrap_or(lock_hash),
            ),
            (None, Some(prefix)) => (format!("prefix {prefix}"), prefix.as_str()),
            // said above: a party carries neither
            (None, None) => continue,
        };
        let key = normalize_hex_key(id);
        match feed
            .party_ids
            .iter()
            .find(|(named, _)| normalize_hex_key(named) == key)
        {
            None => details.push(format!("the feed row does not name {name} ({id})")),
            Some((named, tags)) => {
                let bit = tags & ckbadger_store::types::TAG_INPUT != 0;
                if bit != party.sent {
                    details.push(format!(
                        "the feed row names {name} by {named} with tags {tags}, {} the senders \
                         bit; the transaction's own activity states it {}",
                        if bit { "with" } else { "without" },
                        if party.sent { "sent" } else { "did not send" }
                    ));
                }
            }
        }
    }
    Ok(if details.is_empty() {
        vec![]
    } else {
        vec![Finding { entity, details }]
    })
}

impl Check for ParticipantSentMatchesInputLocks {
    fn name(&self) -> &'static str {
        "participant_sent_matches_input_locks"
    }
    fn description(&self) -> &'static str {
        "Each party of a recent activity states it sent exactly when its lock is an input's lock"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn requires_rpc(&self) -> bool {
        false
    }
    /// The recent-activity sample is sized by `--sample-count`.
    fn requires_sampling(&self) -> bool {
        true
    }
    fn estimated_total(&self, ctx: &CheckContext) -> Option<u64> {
        Some(ctx.sample_count.min(PARTICIPANT_SENT_ACTIVITY_LIMIT) as u64)
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let limit = ctx.sample_count.min(PARTICIPANT_SENT_ACTIVITY_LIMIT);
        if limit == 0 {
            anyhow::bail!(
                "participant_sent_matches_input_locks was run with --sample-count 0: an empty \
                 sample verifies nothing"
            );
        }
        let page: CursorPage<SentFeedRecord> = api_get(ctx, &format!("activities?limit={limit}"))?;
        if page.data.is_empty() {
            anyhow::bail!("/activities lists no activity: there is nothing to check the bit on");
        }
        let mut findings = vec![];
        let mut checked = 0u64;
        for feed in &page.data {
            // every party, drawn: a feed row draws some of a larger transaction's
            let activity: SentActivityRecord =
                api_get(ctx, &format!("transactions/{}/activity", feed.tx_hash))?;
            let inputs: TransactionInputsRecord =
                api_get(ctx, &transaction_cells_path(&feed.tx_hash))?;
            findings.extend(participant_sent_findings(feed, &activity, &inputs)?);
            checked += 1;
            progress.inc(1);
        }
        if findings.is_empty() {
            Ok(CheckResult::pass(checked))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

// ── An activity's recognised types vs its cells ───────────────────────────

/// Every sampled activity's `recognizedTypes` (the row's `recognized_type_codes`, C7) is exactly
/// the set of type script codes the indexer recognises among the type scripts of its
/// transaction's input and output cells (`/transactions/{hash}/detail`,
/// [`transaction_cells_path`]): each input's type script as ckbadger's stores hold the consumed
/// cell, each output's as the node's own transaction states it, read by the API's direct CKB
/// RocksDB reader (which must be open: the route's 500 otherwise, this check's error naming it),
/// the recognition being the activity builder's own, by the pair (`is_recognized_type`, the one
/// registry a protocol's pair is read by) and, for a cell under the did:ckb type script, by its
/// type args too (a did:ckb item only: an id of 20 to 32 bytes). A code that ran but
/// is not stated, or a stated code no cell carries, is a finding naming the transaction and the
/// code. A store synced before the list reads as rows in which no recognised type ran and fails
/// on every activity whose cells carry one.
pub struct ActivityRecognizedTypesMatchCells;

/// How many recent activities the check reads (each costs one transaction read).
const RECOGNIZED_TYPES_ACTIVITY_LIMIT: usize = 50;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecognizedTypeRecord {
    type_code_hash: String,
    type_hash_type: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecognizedTypesActivityRecord {
    tx_hash: String,
    block_number: i64,
    recognized_types: Vec<RecognizedTypeRecord>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CellScriptsRecord {
    lock: Option<InputLockRecord>,
    #[serde(rename = "type")]
    type_script: Option<InputLockRecord>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct TransactionCellsRecord {
    inputs: Vec<CellScriptsRecord>,
    outputs: Vec<CellScriptsRecord>,
}

/// The findings of one activity: its stated codes against the recognised codes of its cells.
fn recognized_types_findings(
    network: crate::parser::registry::Network,
    activity: &RecognizedTypesActivityRecord,
    tx: &TransactionCellsRecord,
) -> anyhow::Result<Vec<Finding>> {
    let entity = format!("tx={} (block {})", activity.tx_hash, activity.block_number);
    let mut details = vec![];
    let mut carried = std::collections::BTreeSet::new();
    for (side, cells) in [("input", &tx.inputs), ("output", &tx.outputs)] {
        for (index, cell) in cells.iter().enumerate() {
            // Not reached through the routes as they are: an output's lock is
            // the node's, the feed holds no cellbase row and an input the
            // store does not hold is the detail route's 500 (S40's lockless
            // input says how).
            if cell.lock.is_none() {
                details.push(format!(
                    "{side} {index} states no lock: the detail route answered a cell without its \
                     lock"
                ));
                continue;
            }
            if let Some(script) = &cell.type_script {
                let code = parse_hex_bytes(&script.code_hash)
                    .map_err(|e| anyhow::anyhow!("{entity}: {side} {index} type code hash: {e}"))?;
                let hash_type = ckbadger_common::hash_type_from_label(&script.hash_type)
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "{entity}: {side} {index} type hash type {:?} is not a CKB hash type",
                            script.hash_type
                        )
                    })?;
                let args = parse_hex_bytes(&script.args)
                    .map_err(|e| anyhow::anyhow!("{entity}: {side} {index} type args: {e}"))?;
                if crate::db::writer::activities::is_recognized_type(
                    network,
                    &code,
                    i16::from(hash_type),
                    &args,
                ) {
                    carried.insert((
                        normalize_hex_key(&script.code_hash),
                        script.hash_type.clone(),
                    ));
                }
            }
        }
    }
    let stated: std::collections::BTreeSet<(String, String)> = activity
        .recognized_types
        .iter()
        .map(|t| {
            (
                normalize_hex_key(&t.type_code_hash),
                t.type_hash_type.clone(),
            )
        })
        .collect();
    for (code, hash_type) in carried.difference(&stated) {
        details.push(format!(
            "recognised type 0x{code} by {hash_type} ran on a cell, but the row does not state it"
        ));
    }
    for (code, hash_type) in stated.difference(&carried) {
        details.push(format!(
            "the row states 0x{code} by {hash_type}, which no input or output of the transaction \
             carries as a recognised type"
        ));
    }
    Ok(if details.is_empty() {
        vec![]
    } else {
        vec![Finding { entity, details }]
    })
}

impl Check for ActivityRecognizedTypesMatchCells {
    fn name(&self) -> &'static str {
        "activity_recognized_types_match_cells"
    }
    fn description(&self) -> &'static str {
        "Each recent activity states exactly the recognised type codes its cells carry"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn requires_rpc(&self) -> bool {
        false
    }
    /// The recent-activity sample is sized by `--sample-count`.
    fn requires_sampling(&self) -> bool {
        true
    }
    fn estimated_total(&self, ctx: &CheckContext) -> Option<u64> {
        Some(ctx.sample_count.min(RECOGNIZED_TYPES_ACTIVITY_LIMIT) as u64)
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let limit = ctx.sample_count.min(RECOGNIZED_TYPES_ACTIVITY_LIMIT);
        let network = ctx.registry_network()?;
        if limit == 0 {
            anyhow::bail!(
                "activity_recognized_types_match_cells was run with --sample-count 0: an empty \
                 sample verifies nothing"
            );
        }
        let page: CursorPage<RecognizedTypesActivityRecord> =
            api_get(ctx, &format!("activities?limit={limit}"))?;
        if page.data.is_empty() {
            anyhow::bail!("/activities lists no activity: there is nothing to check the list on");
        }
        let mut findings = vec![];
        let mut checked = 0u64;
        for activity in &page.data {
            let tx: TransactionCellsRecord =
                api_get(ctx, &transaction_cells_path(&activity.tx_hash))?;
            findings.extend(recognized_types_findings(network, activity, &tx)?);
            checked += 1;
            progress.inc(1);
        }
        if findings.is_empty() {
            Ok(CheckResult::pass(checked))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

// ── Live code cells by type (resync fix round 2, E) ────────────────────────

/// S43: `live_code_cells_by_type` (resync fix round S3: the index a generic
/// type reference is settled from, on both sync paths and in the API; since
/// lane "scripts list" a row for every live code cell with a type script,
/// Type ID included, with its Type ID flag and its lock) held to the node,
/// both ways on a sample:
///
/// - every sampled row names a cell the node holds live (`get_live_cell`),
///   under a type script whose hash is the row's type hash and which is the
///   consensus Type ID script exactly when the row's flag says so, under the
///   row's lock, with data that hashes to the row's binary and is code
///   (`keys::is_code_cell`); a row that fails one is stale;
/// - for each sampled row's type script, every live code cell the node lists
///   under it (`get_cells`, up to [`LIVE_CODE_CELLS_NODE_PAGES`] pages) has its
///   row (`/verify/live-code-cells?type_hash=`); a cell without one is a
///   missing row; and every row under it is one of those cells, or is held to
///   the node as a sampled row is (resync fix round 3, item 2: a stale row at
///   any position of its type, not only its first);
/// - each sampled code index row (`cell_by_data_hash`, every code cell ever
///   created) whose cell the node holds live under a type script has its row
///   under that type (lane "scripts list", round 2): a type that lost every
///   row, a Type ID reference's one cell, a cell that is not the first to
///   carry its binary, all reached this way.
///
/// The rows are sampled from `--sample-count` random keys of the seed (at
/// most [`LIVE_CODE_CELLS_SAMPLE_MAX`]), each the first row at or after its
/// key (`/verify/live-code-cells?from=`), wrapping to the first row of the
/// index past its last. The code index is walked whole through the API
/// ([`walk_code_index`]) and `--sample-count` of its rows drawn uniformly
/// (every row when it holds no more). A finding stands only if it still holds
/// at a second read taken once the indexer has caught up with the node: the
/// API's synced block at or past the node's tip read just before it
/// ([`wait_for_indexer_at_node_tip`]); the type's rows read again, and a
/// missing cell read again at the node. So a code cell created or consumed in
/// a block the node has and the indexer had not reached is not reported. A
/// type with more live cells than the walk reads, or more rows than one answer
/// holds, is named in the pass detail as not compared, never counted as
/// verified.
pub struct LiveCodeCellsIndexMatchesChain;

const LIVE_CODE_CELLS_SAMPLE_MAX: usize = 32;
const LIVE_CODE_CELLS_NODE_PAGE: u64 = 100;
const LIVE_CODE_CELLS_NODE_PAGES: usize = 10;
/// How many times the check reads the API's synced block, and how long it
/// waits between reads, for the indexer to reach the node's tip.
const LIVE_CODE_CELLS_CATCH_UP_READS: u32 = 60;
const LIVE_CODE_CELLS_CATCH_UP_INTERVAL: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_millis(5)
} else {
    std::time::Duration::from_secs(1)
};

/// Wait until the indexer has indexed the node's tip as the node states it
/// now (the API's synced block at or past it), so a read taken after this
/// sees every block the node had when it was read before it (resync fix round
/// 3, item 2). `Err` names both blocks when it does not, in time: S43 and S44
/// end there ([`wait_for_indexer_at_node_tip`]); S45 goes on, and holds to
/// the node only what stood still since the indexer's block.
pub(super) fn indexer_reaches_node_tip(
    ctx: &CheckContext,
    rpc_url: &str,
) -> anyhow::Result<Result<(), String>> {
    let tip = rpc_call(ctx, rpc_url, "get_tip_block_number", vec![])?
        .and_then(|tip| tip.as_str().map(str::to_string))
        .ok_or_else(|| anyhow::anyhow!("the node answers no tip block number"))?;
    let tip = i64::from_str_radix(tip.trim_start_matches("0x"), 16)
        .map_err(|e| anyhow::anyhow!("the node's tip block number {tip}: {e}"))?;
    let mut synced = None;
    for _ in 0..LIVE_CODE_CELLS_CATCH_UP_READS {
        let block = fetch_network_stats(ctx)?.sync_status.synced_block;
        if block >= tip {
            return Ok(Ok(()));
        }
        synced = Some(block);
        std::thread::sleep(LIVE_CODE_CELLS_CATCH_UP_INTERVAL);
    }
    Ok(Err(format!(
        "the indexer stands at block {} and the node at {tip} after {} reads of the API's synced \
         block",
        synced.map_or_else(|| "?".to_string(), |block| block.to_string()),
        LIVE_CODE_CELLS_CATCH_UP_READS
    )))
}

/// [`indexer_reaches_node_tip`], or the error that names both blocks: a
/// finding of S43 or S44 is never confirmed against an index behind the node.
fn wait_for_indexer_at_node_tip(ctx: &CheckContext, rpc_url: &str) -> anyhow::Result<()> {
    indexer_reaches_node_tip(ctx, rpc_url)?.map_err(|behind| {
        anyhow::anyhow!(
            "{behind}: a finding is confirmed only once the index has caught up with the node"
        )
    })
}

/// Whether the node holds `tx_hash:index` live, as code, under the type
/// script hashed `type_hash`.
fn node_holds_live_code(
    ctx: &CheckContext,
    rpc_url: &str,
    type_hash: &str,
    tx_hash: &str,
    index: i64,
) -> anyhow::Result<bool> {
    let cell = rpc_call(
        ctx,
        rpc_url,
        "get_live_cell",
        vec![
            serde_json::json!({"tx_hash": tx_hash, "index": format!("0x{index:x}")}),
            serde_json::Value::Bool(true),
        ],
    )?;
    let Some(cell) = cell else {
        return Ok(false);
    };
    if cell["status"] != "live" {
        return Ok(false);
    }
    let Some(script) = node_type_script(&cell["cell"]["output"])? else {
        return Ok(false);
    };
    let hash = crate::parser::script::ScriptParser::compute_script_hash(&script);
    if !type_hash.eq_ignore_ascii_case(&format!("0x{}", hex::encode(&hash))) {
        return Ok(false);
    }
    let data = node_hex(&cell["cell"]["data"]["content"], "cell data")?;
    Ok(ckbadger_store::keys::is_code_cell(&data))
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct LiveCodeCellsPage {
    rows: Vec<LiveCodeCellEvidence>,
    complete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct LiveCodeCellEvidence {
    type_hash: String,
    tx_hash: String,
    output_index: i64,
    binary: String,
    /// The row says its type script is the consensus Type ID script.
    native_type_id: bool,
    lock_code_hash: String,
    lock_hash_type: String,
    lock_args: String,
}

/// One code index row as `GET /verify/code-cells` exports it (lane "scripts
/// list").
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeIndexRowEvidence {
    pub data_hash: String,
    pub block_number: i64,
    pub tx_hash: String,
    pub output_index: i64,
    pub tx_index: i64,
    pub timestamp_ms: i64,
    /// The store holds a live marker at the row's out point (round 4).
    pub live_marker: bool,
    /// The store holds a consumed marker at the row's out point.
    pub consumed_marker: bool,
}

#[derive(Debug, serde::Deserialize)]
struct CodeIndexPage {
    rows: Vec<CodeIndexRowEvidence>,
    complete: bool,
}

impl CodeIndexRowEvidence {
    /// The row's out point holds neither a live nor a consumed marker: it
    /// names no cell (round 4).
    pub fn names_no_cell(&self) -> bool {
        !self.live_marker && !self.consumed_marker
    }

    /// The same key as `other`.
    fn same_key(&self, other: &Self) -> bool {
        (
            &self.data_hash,
            self.block_number,
            &self.tx_hash,
            self.output_index,
        ) == (
            &other.data_hash,
            other.block_number,
            &other.tx_hash,
            other.output_index,
        )
    }

    /// Filed as `other` is: the same key and the same value (place and
    /// time), whatever the markers.
    fn filed_as(&self, other: &Self) -> bool {
        self.same_key(other)
            && (self.tx_index, self.timestamp_ms) == (other.tx_index, other.timestamp_ms)
    }

    /// The row's full code index key, in hex: binary ‖ block (8 bytes BE) ‖
    /// tx hash ‖ output index (2 bytes BE).
    pub fn key_hex(&self) -> anyhow::Result<String> {
        let hash = |value: &str, what: &str| -> anyhow::Result<String> {
            let hex = value.trim_start_matches("0x").to_ascii_lowercase();
            anyhow::ensure!(
                hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()),
                "code index row {what} {value} is not 32 bytes of hex"
            );
            Ok(hex)
        };
        let block = u64::try_from(self.block_number)
            .map_err(|_| anyhow::anyhow!("code index row at block {}", self.block_number))?;
        let index = u16::try_from(self.output_index).map_err(|_| {
            anyhow::anyhow!("code index row with output index {}", self.output_index)
        })?;
        Ok(format!(
            "{}{block:016x}{}{index:04x}",
            hash(&self.data_hash, "binary")?,
            hash(&self.tx_hash, "tx hash")?
        ))
    }
}

/// Rows per `GET /verify/code-cells` answer the walk asks for.
const CODE_INDEX_PAGE: usize = 64;

/// The whole code index, walked by key through `GET /verify/code-cells`
/// (lane "scripts list", round 2): each answer continues after the last
/// row's full key. API reads only, one request per 64 rows (mainnet's 903
/// rows at block 21,065,524: 15 requests), and the export decodes every row's value,
/// so a malformed value anywhere fails the walk.
pub fn walk_code_index(ctx: &CheckContext) -> anyhow::Result<Vec<CodeIndexRowEvidence>> {
    let mut rows: Vec<CodeIndexRowEvidence> = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let path = match &after {
            None => format!("verify/code-cells?limit={CODE_INDEX_PAGE}"),
            Some(key) => format!("verify/code-cells?limit={CODE_INDEX_PAGE}&after=0x{key}"),
        };
        let page: CodeIndexPage = api_get(ctx, &path)?;
        let complete = page.complete;
        let last = page
            .rows
            .last()
            .map(CodeIndexRowEvidence::key_hex)
            .transpose()?;
        rows.extend(page.rows);
        if complete {
            return Ok(rows);
        }
        let last = last.ok_or_else(|| {
            anyhow::anyhow!("GET /verify/code-cells answered no row and more to come")
        })?;
        anyhow::ensure!(
            after.as_ref().is_none_or(|previous| last > *previous),
            "GET /verify/code-cells did not move past key 0x{}",
            after.unwrap_or_default()
        );
        after = Some(last);
    }
}

/// A uniform sample of `count` of `rows` (every row when there are no more),
/// drawn by the run's seed, in key order: every row of the index can be drawn,
/// not only the first row of a binary.
fn uniform_sample(
    rows: &[CodeIndexRowEvidence],
    count: usize,
    seed: u64,
) -> Vec<&CodeIndexRowEvidence> {
    let mut drawn: Vec<usize> = (0..rows.len()).collect();
    LcgSampler::new(seed).shuffle(&mut drawn);
    drawn.truncate(count);
    drawn.sort_unstable();
    drawn.into_iter().map(|index| &rows[index]).collect()
}

/// The hash of the type script the node holds `tx_hash:index` live under,
/// if it holds it live, with a type script, and its data is code.
fn node_live_code_cell_type(
    ctx: &CheckContext,
    rpc_url: &str,
    tx_hash: &str,
    index: i64,
) -> anyhow::Result<Option<String>> {
    let cell = rpc_call(
        ctx,
        rpc_url,
        "get_live_cell",
        vec![
            serde_json::json!({"tx_hash": tx_hash, "index": format!("0x{index:x}")}),
            serde_json::Value::Bool(true),
        ],
    )?;
    let Some(cell) = cell else {
        return Ok(None);
    };
    if cell["status"] != "live" {
        return Ok(None);
    }
    let Some(script) = node_type_script(&cell["cell"]["output"])? else {
        return Ok(None);
    };
    let data = node_hex(&cell["cell"]["data"]["content"], "cell data")?;
    if !ckbadger_store::keys::is_code_cell(&data) {
        return Ok(None);
    }
    let hash = crate::parser::script::ScriptParser::compute_script_hash(&script);
    Ok(Some(format!("0x{}", hex::encode(hash))))
}

impl LiveCodeCellEvidence {
    fn names(&self, tx_hash: &str, index: i64) -> bool {
        self.tx_hash.eq_ignore_ascii_case(tx_hash) && self.output_index == index
    }
}

/// The type script of a node cell's JSON output, parsed.
fn node_type_script(output: &serde_json::Value) -> anyhow::Result<Option<crate::rpc::Script>> {
    match output.get("type") {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(script) => Ok(Some(serde_json::from_value(script.clone())?)),
    }
}

fn node_hex(value: &serde_json::Value, what: &str) -> anyhow::Result<Vec<u8>> {
    let hex = value
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("node {what} is not a hex string"))?;
    Ok(hex::decode(hex.trim_start_matches("0x"))?)
}

/// Why the node says `row` is not a live code cell under its type, if it
/// does; and the cell's type script when it is one.
fn live_code_cell_row_at_node(
    ctx: &CheckContext,
    rpc_url: &str,
    row: &LiveCodeCellEvidence,
) -> anyhow::Result<Result<crate::rpc::Script, String>> {
    let cell = rpc_call(
        ctx,
        rpc_url,
        "get_live_cell",
        vec![
            serde_json::json!({
                "tx_hash": row.tx_hash,
                "index": format!("0x{:x}", row.output_index),
            }),
            serde_json::Value::Bool(true),
        ],
    )?;
    let Some(cell) = cell else {
        return Ok(Err("the node answers nothing for the cell".to_string()));
    };
    if cell["status"] != "live" {
        return Ok(Err(format!("the node says the cell is {}", cell["status"])));
    }
    let Some(script) = node_type_script(&cell["cell"]["output"])? else {
        return Ok(Err("the node's cell has no type script".to_string()));
    };
    let type_hash = crate::parser::script::ScriptParser::compute_script_hash(&script);
    if !row
        .type_hash
        .eq_ignore_ascii_case(&format!("0x{}", hex::encode(&type_hash)))
    {
        return Ok(Err(format!(
            "the node's cell is under type 0x{}",
            hex::encode(&type_hash)
        )));
    }
    let code_hash = node_hex(
        &serde_json::Value::String(script.code_hash.clone()),
        "code hash",
    )?;
    // Lane "scripts list": a Type ID code cell has its row too, flagged.
    let native_type_id = ckbadger_store::keys::is_type_id_script(
        &code_hash,
        crate::parser::script::ScriptParser::hash_type_to_i16(&script.hash_type),
    );
    if native_type_id != row.native_type_id {
        return Ok(Err(format!(
            "the row's Type ID flag is {}, and the node's type script is {}Type ID",
            row.native_type_id,
            if native_type_id { "" } else { "not " }
        )));
    }
    let lock: crate::rpc::Script = serde_json::from_value(cell["cell"]["output"]["lock"].clone())
        .map_err(|e| anyhow::anyhow!("the node's cell lock: {e}"))?;
    if !(lock.code_hash.eq_ignore_ascii_case(&row.lock_code_hash)
        && lock.hash_type == row.lock_hash_type
        && lock.args.eq_ignore_ascii_case(&row.lock_args))
    {
        return Ok(Err(format!(
            "the node's cell is locked by {} {} {}, the row says {} {} {}",
            lock.code_hash,
            lock.hash_type,
            lock.args,
            row.lock_code_hash,
            row.lock_hash_type,
            row.lock_args
        )));
    }
    let data = node_hex(&cell["cell"]["data"]["content"], "cell data")?;
    let data_hash = crate::parser::script::ScriptParser::compute_data_hash(&data);
    if !row
        .binary
        .eq_ignore_ascii_case(&format!("0x{}", hex::encode(data_hash)))
    {
        return Ok(Err(format!(
            "the node's cell data hashes to 0x{}",
            hex::encode(data_hash)
        )));
    }
    if !ckbadger_store::keys::is_code_cell(&data) {
        return Ok(Err(format!(
            "the node's cell data ({} bytes) is not code",
            data.len()
        )));
    }
    Ok(Ok(script))
}

/// The live code cells the node lists under `script`, `None` when the walk
/// ends before the node's list does.
fn node_live_code_cells(
    ctx: &CheckContext,
    rpc_url: &str,
    script: &crate::rpc::Script,
) -> anyhow::Result<Option<Vec<(String, i64)>>> {
    let mut cells = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..LIVE_CODE_CELLS_NODE_PAGES {
        let mut params = vec![
            serde_json::json!({
                "script": script,
                "script_type": "type",
                "script_search_mode": "exact",
                "with_data": true,
            }),
            serde_json::Value::String("asc".to_string()),
            serde_json::Value::String(format!("0x{LIVE_CODE_CELLS_NODE_PAGE:x}")),
        ];
        if let Some(cursor) = &cursor {
            params.push(serde_json::Value::String(cursor.clone()));
        }
        let page = rpc_call(ctx, rpc_url, "get_cells", params)?
            .ok_or_else(|| anyhow::anyhow!("the node answers no get_cells page"))?;
        let objects = page["objects"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("get_cells page has no objects"))?;
        for object in objects {
            let data = node_hex(&object["output_data"], "output data")?;
            if !ckbadger_store::keys::is_code_cell(&data) {
                continue;
            }
            let tx_hash = object["out_point"]["tx_hash"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("get_cells object has no tx hash"))?
                .to_ascii_lowercase();
            let index = object["out_point"]["index"]
                .as_str()
                .and_then(|hex| i64::from_str_radix(hex.trim_start_matches("0x"), 16).ok())
                .ok_or_else(|| anyhow::anyhow!("get_cells object has no output index"))?;
            cells.push((tx_hash, index));
        }
        if (objects.len() as u64) < LIVE_CODE_CELLS_NODE_PAGE {
            return Ok(Some(cells));
        }
        cursor = page["last_cursor"].as_str().map(str::to_string);
        if cursor.is_none() {
            return Ok(Some(cells));
        }
    }
    Ok(None)
}

impl Check for LiveCodeCellsIndexMatchesChain {
    fn name(&self) -> &'static str {
        "live_code_cells_index_matches_chain"
    }
    fn description(&self) -> &'static str {
        "live_code_cells_by_type holds a row for exactly the live code cells under each sampled \
         type script, Type ID included, by the node (each sampled row live, under its type, Type \
         ID as flagged, its lock, its binary, code; each sampled type's code cells all filed; each \
         sampled code index cell the node holds live under a type filed)"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn requires_rpc(&self) -> bool {
        true
    }
    /// Both samples are sized by `--sample-count`: the row sample (at most
    /// 32) and the uniform draw of code index rows.
    fn requires_sampling(&self) -> bool {
        true
    }
    /// The rows held to the node: the row sample (at most 32) and the code
    /// index sample (at most `--sample-count`); the real number once both
    /// are drawn (`ProgressReporter::set_length`).
    fn estimated_total(&self, ctx: &CheckContext) -> Option<u64> {
        Some((ctx.sample_count.min(LIVE_CODE_CELLS_SAMPLE_MAX) + ctx.sample_count) as u64)
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let rpc_url = ctx.rpc_url.as_deref().ok_or_else(|| {
            anyhow::anyhow!("live_code_cells_index_matches_chain needs --rpc-url")
        })?;
        let samples = ctx.sample_count.min(LIVE_CODE_CELLS_SAMPLE_MAX);
        if samples == 0 {
            anyhow::bail!(
                "live_code_cells_index_matches_chain was run with --sample-count 0: an empty \
                 sample verifies nothing"
            );
        }
        let first_from = |from: &[u8]| -> anyhow::Result<Option<LiveCodeCellEvidence>> {
            let page: LiveCodeCellsPage = api_get(
                ctx,
                &format!(
                    "verify/live-code-cells?from=0x{}&limit=1",
                    hex::encode(from)
                ),
            )?;
            Ok(page.rows.into_iter().next())
        };
        let rows_under = |type_hash: &str| -> anyhow::Result<LiveCodeCellsPage> {
            api_get(
                ctx,
                &format!("verify/live-code-cells?type_hash={type_hash}&limit=64"),
            )
        };

        // The sample: the first row at or after each random key, wrapping to
        // the first row of the index past its last.
        let mut sampler = LcgSampler::new(ctx.seed.wrapping_add(43));
        let mut sampled: Vec<LiveCodeCellEvidence> = Vec::new();
        for _ in 0..samples {
            let key: Vec<u8> = sampler
                .sample_range(4, u64::MAX)
                .into_iter()
                .flat_map(u64::to_be_bytes)
                .collect();
            let row = match first_from(&key)? {
                Some(row) => Some(row),
                None => first_from(&[0u8; 32])?,
            };
            match row {
                Some(row) if !sampled.contains(&row) => sampled.push(row),
                // a repeat, or an index with no row: the code index sample
                // below still looks for missing rows
                _ => {}
            }
        }
        // The code index, every code cell ever created (lane "scripts list"):
        // walked whole (API reads only), and a uniform sample of its rows held
        // to the node, so a live code cell whose type has no row at all (a
        // Type ID reference's one cell, any cell that is not the first to
        // carry its binary) is reached too (round 2). Each sampled row is one
        // `get_live_cell` WITH its data (a code cell's data is its binary, the
        // test that it is code reads it): measured on the bed at 20667827,
        // 903 rows (174 live under a type) in 271 ms.
        let code_index = walk_code_index(ctx)?;
        let code_sampled =
            uniform_sample(&code_index, ctx.sample_count, ctx.seed.wrapping_add(4343));
        progress.set_length((sampled.len() + code_sampled.len()) as u64);

        let mut findings = Vec::new();
        let mut checked = 0u64;
        let mut not_compared = Vec::new();
        // the types whose cells and rows were held both ways (resync fix
        // round 4, NOTE-3: counted, never derived from `not_compared`, which
        // also names rows)
        let mut types_compared = 0usize;
        let mut types: Vec<(String, crate::rpc::Script)> = Vec::new();
        // The candidates, each confirmed at a second read (below).
        let mut stale: Vec<(LiveCodeCellEvidence, String)> = Vec::new();
        let mut missing: Vec<(String, String, i64)> = Vec::new();
        for row in &sampled {
            checked += 1;
            progress.inc(1);
            match live_code_cell_row_at_node(ctx, rpc_url, row)? {
                Ok(script) => {
                    if !types
                        .iter()
                        .any(|(type_hash, _)| type_hash == &row.type_hash)
                    {
                        types.push((row.type_hash.clone(), script));
                    }
                }
                Err(reason) => stale.push((row.clone(), reason)),
            }
        }

        for (type_hash, script) in &types {
            let Some(node_cells) = node_live_code_cells(ctx, rpc_url, script)? else {
                not_compared.push(format!(
                    "{type_hash} (more than {} live cells)",
                    LIVE_CODE_CELLS_NODE_PAGE * LIVE_CODE_CELLS_NODE_PAGES as u64
                ));
                continue;
            };
            let filed = rows_under(type_hash)?;
            if !filed.complete {
                not_compared.push(format!("{type_hash} (more rows than one answer holds)"));
                continue;
            }
            for (tx, index) in &node_cells {
                if !filed.rows.iter().any(|row| row.names(tx, *index)) {
                    missing.push((type_hash.clone(), tx.clone(), *index));
                }
            }
            // The converse, over the type's full rows: a row the node does not
            // list as live code under the type is held to the node as a
            // sampled row is (a row made after the list was read passes).
            for row in &filed.rows {
                if node_cells.iter().any(|(tx, index)| row.names(tx, *index))
                    || stale.iter().any(|(candidate, _)| candidate == row)
                {
                    continue;
                }
                if let Err(reason) = live_code_cell_row_at_node(ctx, rpc_url, row)? {
                    stale.push((row.clone(), reason));
                }
            }
            types_compared += 1;
        }
        // Each sampled code cell the node holds live under a type script
        // must have its row under that type.
        let mut code_cells_held = 0usize;
        for row in &code_sampled {
            // held to the node, live under a type or not
            checked += 1;
            progress.inc(1);
            let Some(type_hash) =
                node_live_code_cell_type(ctx, rpc_url, &row.tx_hash, row.output_index)?
            else {
                continue;
            };
            code_cells_held += 1;
            let filed = rows_under(&type_hash)?;
            if !filed.complete {
                not_compared.push(format!(
                    "{}:{} under {type_hash} (its type has more rows than one answer holds)",
                    row.tx_hash, row.output_index
                ));
                continue;
            }
            let tx = row.tx_hash.to_ascii_lowercase();
            if !filed
                .rows
                .iter()
                .any(|filed| filed.names(&tx, row.output_index))
                && !missing
                    .iter()
                    .any(|(t, x, i)| t == &type_hash && x == &tx && *i == row.output_index)
            {
                missing.push((type_hash, tx, row.output_index));
            }
        }

        // The second read, once the indexer has caught up with the node: a
        // stale row still filed, a missing cell still not filed and still
        // live code at the node.
        if !stale.is_empty() || !missing.is_empty() {
            wait_for_indexer_at_node_tip(ctx, rpc_url)?;
        }
        let mut again: HashMap<String, LiveCodeCellsPage> = HashMap::new();
        for (row, reason) in stale {
            if !again.contains_key(&row.type_hash) {
                again.insert(row.type_hash.clone(), rows_under(&row.type_hash)?);
            }
            let rows = &again[&row.type_hash];
            if rows.rows.contains(&row) {
                findings.push(Finding {
                    entity: format!(
                        "live_code_cells_by_type {} {}:{}",
                        row.type_hash, row.tx_hash, row.output_index
                    ),
                    details: vec![format!("a stale row: {reason}")],
                });
            } else if !rows.complete {
                not_compared.push(format!(
                    "{} {}:{} (its type has more rows than one answer holds)",
                    row.type_hash, row.tx_hash, row.output_index
                ));
            }
        }
        for (type_hash, tx, index) in missing {
            if !again.contains_key(&type_hash) {
                again.insert(type_hash.clone(), rows_under(&type_hash)?);
            }
            let rows = &again[&type_hash];
            if rows.rows.iter().any(|row| row.names(&tx, index)) {
                continue;
            }
            // a second read that holds more rows than one answer cannot say
            // the cell has none (resync fix round 4, NOTE-3)
            if !rows.complete {
                not_compared.push(format!(
                    "{tx}:{index} under {type_hash} (its type has more rows than one answer holds)"
                ));
                continue;
            }
            if !node_holds_live_code(ctx, rpc_url, &type_hash, &tx, index)? {
                continue;
            }
            findings.push(Finding {
                entity: format!("live code cell {tx}:{index} under {type_hash}"),
                details: vec!["the node holds it live under this type, and \
                     live_code_cells_by_type has no row for it"
                    .to_string()],
            });
        }

        if !findings.is_empty() {
            return Ok(CheckResult::fail(checked, findings));
        }
        let mut detail = format!(
            "{} sampled rows held to the node; the code cells of {} type(s) compared both ways; \
             {} of {} code index rows held to the node, {} live under a type, each filed",
            sampled.len(),
            types_compared,
            code_sampled.len(),
            code_index.len(),
            code_cells_held
        );
        if !not_compared.is_empty() {
            detail.push_str(&format!("; not compared: {}", not_compared.join(", ")));
        }
        Ok(CheckResult::pass_with_detail(checked, detail))
    }
}

/// S44 (lane "scripts list"): the code index's values against the node. Each
/// `cell_by_data_hash` row states the creating transaction's index in its
/// block and the block's timestamp (`CodeCellPlace`), from which the script
/// list, a family page and the `/hardforks` marker read a version's first
/// deployment, and no longer read the transaction or the header. Each sampled
/// row is held to its block as the node states it (`get_block_by_number`):
/// the header's timestamp is the row's, the row's transaction is in the block
/// at the row's index, and its output under the row carries data that hashes
/// to the key's binary and is code (the checks the list made on every request
/// until this lane).
///
/// The index holds one row per code cell ever created, live or consumed (903
/// rows in 810 blocks on mainnet at block 21,065,524). It is walked whole
/// through the API, every row's value decoded, and the rows held to the node
/// are `--sample-count` of them drawn uniformly (every row when the index
/// holds no more: the default 1000 holds mainnet's whole index), each block
/// read once for all its sampled rows (one block read is about 3 ms at the
/// node). Every row of every binary can be drawn, the rows of a binary's
/// first block that decide its first deployment among them (lane "scripts
/// list", round 2). A finding stands only if the row is still filed as it
/// was when the index is walked again once the indexer has caught up with the
/// node (a block the indexer had and the node has since replaced).
///
/// Every walked row, sampled or not, must also name a cell: a live or a
/// consumed marker at its out point, which the export states raw (lane
/// "scripts list", round 4). The API skips a row that names none when it
/// lists a version's code cells (the state of a bulk build that has not
/// finalized), so on a finished store a dangling row would hide a deployment
/// from the family page, `/scripts/lookup` and the cell page with every
/// other check passing. Such a row is a candidate, a finding only if it
/// still names no cell at the second walk. A run during a bulk build meets
/// the bulk window's rows (each code cell still live has no marker before
/// finalize) and does not report them: the API's synced block is the sync
/// status tip, which a bulk build writes only at its last finalize step,
/// after the final snapshot has written the live markers, so while a bulk
/// row names no cell the synced block is not at the node's tip and the wait
/// for the second walk ends in the error that names both blocks, not in a
/// finding.
pub struct CodeIndexValuesMatchChain;

/// S44's reason for a row whose out point holds neither marker.
const CODE_INDEX_ROW_NAMES_NO_CELL: &str =
    "the row names no cell: its out point holds neither a live nor a consumed marker";

/// Why the node's block (`None`: the node has no block at the row's height)
/// says `row` is not what the code index states, if it does: each fault a
/// reason.
fn code_index_row_in_block(
    row: &CodeIndexRowEvidence,
    block: Option<&serde_json::Value>,
) -> anyhow::Result<Vec<String>> {
    let Some(block) = block else {
        return Ok(vec![format!("the node has no block {}", row.block_number)]);
    };
    let mut reasons = Vec::new();
    let timestamp = block["header"]["timestamp"]
        .as_str()
        .and_then(|hex| i64::from_str_radix(hex.trim_start_matches("0x"), 16).ok())
        .ok_or_else(|| anyhow::anyhow!("node block {} has no timestamp", row.block_number))?;
    if timestamp != row.timestamp_ms {
        reasons.push(format!(
            "block {} is stamped {timestamp} ms, the row's timestamp is {} ms",
            row.block_number, row.timestamp_ms
        ));
    }
    let txs = block["transactions"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("node block {} has no transactions", row.block_number))?;
    let Some(position) = txs.iter().position(|tx| {
        tx["hash"]
            .as_str()
            .is_some_and(|hash| hash.eq_ignore_ascii_case(&row.tx_hash))
    }) else {
        reasons.push(format!(
            "block {} holds no transaction {}",
            row.block_number, row.tx_hash
        ));
        return Ok(reasons);
    };
    if position as i64 != row.tx_index {
        reasons.push(format!(
            "the transaction is at index {position} of block {}; the row states transaction \
             index {}",
            row.block_number, row.tx_index
        ));
    }
    let Some(data) = usize::try_from(row.output_index)
        .ok()
        .and_then(|index| txs[position]["outputs_data"].get(index))
    else {
        reasons.push(format!(
            "the transaction has no output {}",
            row.output_index
        ));
        return Ok(reasons);
    };
    let data = node_hex(data, "output data")?;
    let data_hash = crate::parser::script::ScriptParser::compute_data_hash(&data);
    if !row
        .data_hash
        .eq_ignore_ascii_case(&format!("0x{}", hex::encode(data_hash)))
    {
        reasons.push(format!(
            "the cell's data hashes to 0x{}, the row's binary is {}",
            hex::encode(data_hash),
            row.data_hash
        ));
    } else if !ckbadger_store::keys::is_code_cell(&data) {
        reasons.push(format!(
            "the cell's data ({} bytes) is not code",
            data.len()
        ));
    }
    Ok(reasons)
}

impl Check for CodeIndexValuesMatchChain {
    fn name(&self) -> &'static str {
        "code_index_values_match_chain"
    }
    fn description(&self) -> &'static str {
        "cell_by_data_hash rows state the creating transaction's index and the block's time the \
         node states, over a cell that carries the row's binary (sampled); every row names a live \
         or a consumed cell"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn requires_rpc(&self) -> bool {
        true
    }
    /// The rows held to the node are a uniform draw of `--sample-count` rows
    /// of the whole index (every row when it holds no more).
    fn requires_sampling(&self) -> bool {
        true
    }
    /// At most `--sample-count` rows; the real number once the index is
    /// walked (`ProgressReporter::set_length`).
    fn estimated_total(&self, ctx: &CheckContext) -> Option<u64> {
        Some(ctx.sample_count as u64)
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let rpc_url = ctx
            .rpc_url
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("code_index_values_match_chain needs --rpc-url"))?;
        let samples = ctx.sample_count;
        if samples == 0 {
            anyhow::bail!(
                "code_index_values_match_chain was run with --sample-count 0: an empty sample \
                 verifies nothing"
            );
        }
        // The whole index walked (API reads only), a uniform sample of its
        // rows held to the node: any row of a binary can be drawn, the rows
        // that decide a first deployment among them (round 2).
        let code_index = walk_code_index(ctx)?;
        if code_index.is_empty() {
            return Ok(CheckResult::pass_with_detail(
                0,
                "cell_by_data_hash holds no row: no code cell on this network".to_string(),
            ));
        }
        let sampled = uniform_sample(&code_index, samples, ctx.seed.wrapping_add(44));
        progress.set_length(sampled.len() as u64);
        // Each block read once for all its sampled rows, one block in hand
        // at a time.
        let mut by_block = sampled.clone();
        by_block.sort_by_key(|row| row.block_number);
        let mut block: Option<(i64, Option<serde_json::Value>)> = None;
        let mut block_reads = 0usize;
        let mut candidates = Vec::new();
        for row in by_block {
            progress.inc(1);
            if block
                .as_ref()
                .is_none_or(|(number, _)| *number != row.block_number)
            {
                let number = u64::try_from(row.block_number)
                    .map_err(|_| anyhow::anyhow!("code index row at block {}", row.block_number))?;
                block = Some((row.block_number, rpc_get_block(ctx, rpc_url, number)?));
                block_reads += 1;
            }
            let reasons =
                code_index_row_in_block(row, block.as_ref().and_then(|(_, block)| block.as_ref()))?;
            if !reasons.is_empty() {
                candidates.push((row, reasons));
            }
        }
        // Every walked row names a cell, sampled or not (round 4): the
        // markers came with the walk, no further read.
        for row in code_index.iter().filter(|row| row.names_no_cell()) {
            match candidates
                .iter_mut()
                .find(|(candidate, _)| candidate.same_key(row))
            {
                Some((_, reasons)) => reasons.push(CODE_INDEX_ROW_NAMES_NO_CELL.to_string()),
                None => candidates.push((row, vec![CODE_INDEX_ROW_NAMES_NO_CELL.to_string()])),
            }
        }
        // The second read, once the indexer has caught up with the node.
        let mut findings = Vec::new();
        // The index walked again: a node reason stands for a row still filed
        // as it was, the missing cell for a row that still names none.
        let again = if candidates.is_empty() {
            Vec::new()
        } else {
            wait_for_indexer_at_node_tip(ctx, rpc_url)?;
            walk_code_index(ctx)?
        };
        for (row, reasons) in candidates {
            let Some(now) = again.iter().find(|again| again.same_key(row)) else {
                continue;
            };
            let standing: Vec<String> = reasons
                .into_iter()
                .filter(|reason| {
                    if reason == CODE_INDEX_ROW_NAMES_NO_CELL {
                        now.names_no_cell()
                    } else {
                        now.filed_as(row)
                    }
                })
                .collect();
            if standing.is_empty() {
                continue;
            }
            findings.push(Finding {
                entity: format!(
                    "cell_by_data_hash {} block {} {}:{}",
                    row.data_hash, row.block_number, row.tx_hash, row.output_index
                ),
                details: standing,
            });
        }
        let checked = sampled.len() as u64;
        if !findings.is_empty() {
            return Ok(CheckResult::fail(checked, findings));
        }
        Ok(CheckResult::pass_with_detail(
            checked,
            format!(
                "{} of {} code index rows held to their blocks at the node, {block_reads} \
                 block(s) read; every row names a cell",
                sampled.len(),
                code_index.len()
            ),
        ))
    }
}

// ── Token live cell count ──────────────────────────────────────────────────

/// A token's persisted live cell count (`cellsCount`: the running sum of its
/// `TokenDailyDelta.live_cells_delta` rows, IV-27) equals the live cells the
/// API lists behind the token's type index (`/cells/live?type_script_hash=`,
/// each listed row checked to carry that type script).
///
/// The API no longer walks a token's cells per request; this check is where
/// the persisted count and the type index meet. A live cell missing from the
/// index, or a count that drifted from the cells, is a finding naming the
/// token. Tokens whose count exceeds the per-token budget are named in the
/// pass detail as not sampled, never counted as verified.
pub struct TokenLiveCellsConsistency;

const TOKEN_LIVE_CELLS_SAMPLE_CAP: usize = 20;
const TOKEN_LIVE_CELLS_MAX_PER_TOKEN: i64 = 25_000;
const TOKEN_LIVE_CELLS_MAX_TOTAL: i64 = 60_000;
const TOKEN_LIVE_CELLS_PAGE_LIMIT: usize = 100;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct TokenCellsCountRecord {
    type_script_hash: String,
    cells_count: Option<i64>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct TypedCellRecord {
    tx_hash: String,
    output_index: i32,
    type_script_hash: Option<String>,
}

/// The token's live cells as `/cells/live` lists them by its type index, or
/// the details of every listed row that does not carry the token's type.
fn token_listed_live_cells(ctx: &CheckContext, token: &str) -> anyhow::Result<(i64, Vec<String>)> {
    let rows: Vec<TypedCellRecord> = all_cursor_pages(
        ctx,
        &format!("cells/live?type_script_hash={token}&limit={TOKEN_LIVE_CELLS_PAGE_LIMIT}"),
    )?;
    let mut details = vec![];
    for row in &rows {
        if row.type_script_hash.as_deref().map(normalize_hex_key) != Some(normalize_hex_key(token))
        {
            details.push(format!(
                "type index lists cell {}:{} whose type script hash is {:?}",
                row.tx_hash, row.output_index, row.type_script_hash
            ));
        }
    }
    let count = i64::try_from(rows.len())
        .map_err(|_| anyhow::anyhow!("listed live cell count overflow: token={token}"))?;
    Ok((count, details))
}

impl Check for TokenLiveCellsConsistency {
    fn name(&self) -> &'static str {
        "token_live_cells_consistency"
    }
    fn description(&self) -> &'static str {
        "Each sampled token's persisted live cell count equals the live cells behind its type index"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn requires_rpc(&self) -> bool {
        false
    }
    fn requires_sampling(&self) -> bool {
        true
    }
    fn estimated_total(&self, ctx: &CheckContext) -> Option<u64> {
        Some(ctx.sample_count.min(TOKEN_LIVE_CELLS_SAMPLE_CAP) as u64)
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        if ctx.sample_count == 0 {
            anyhow::bail!(
                "token_live_cells_consistency was run with --sample-count 0: an empty sample \
                 verifies nothing"
            );
        }
        let tokens: CursorPage<TokenCellsCountRecord> = api_get(ctx, "tokens?limit=100")?;
        let mut findings = vec![];
        let mut checked = 0u64;
        let mut scanned_cells = 0i64;
        let mut not_sampled = vec![];
        for token in &tokens.data {
            if checked as usize >= ctx.sample_count.min(TOKEN_LIVE_CELLS_SAMPLE_CAP) {
                break;
            }
            let hash = token.type_script_hash.as_str();
            let listed_count = token
                .cells_count
                .ok_or_else(|| anyhow::anyhow!("/tokens row {hash} has no cellsCount"))?;
            let detail: TokenCellsCountRecord = api_get(ctx, &format!("tokens/{hash}"))?;
            let stored = detail
                .cells_count
                .ok_or_else(|| anyhow::anyhow!("/tokens/{hash} has no cellsCount"))?;
            let mut details = vec![];
            if stored != listed_count {
                details.push(format!(
                    "detail cellsCount={stored} != /tokens row cellsCount={listed_count}"
                ));
            }
            if stored > TOKEN_LIVE_CELLS_MAX_PER_TOKEN
                || scanned_cells + stored > TOKEN_LIVE_CELLS_MAX_TOTAL
            {
                not_sampled.push(format!("{hash} ({stored} cells)"));
                if !details.is_empty() {
                    findings.push(Finding {
                        entity: format!("token={hash}"),
                        details,
                    });
                }
                continue;
            }
            let (indexed, mut row_details) = token_listed_live_cells(ctx, hash)?;
            scanned_cells += indexed;
            details.append(&mut row_details);
            if indexed != stored {
                details.push(format!(
                    "persisted cellsCount={stored} != live cells behind the type index={indexed}"
                ));
            }
            if !details.is_empty() {
                findings.push(Finding {
                    entity: format!("token={hash}"),
                    details,
                });
            }
            checked += 1;
            progress.inc(1);
        }
        if checked == 0 && not_sampled.is_empty() {
            return Ok(CheckResult::pass_with_detail(
                0,
                "no tokens to sample".to_string(),
            ));
        }
        if !findings.is_empty() {
            return Ok(CheckResult::fail(checked, findings));
        }
        let mut detail = format!("{checked} sampled tokens, {scanned_cells} live cells listed");
        if !not_sampled.is_empty() {
            detail.push_str(&format!(
                "; over the {TOKEN_LIVE_CELLS_MAX_PER_TOKEN}-cell / {TOKEN_LIVE_CELLS_MAX_TOTAL}-total budget, not sampled: {}",
                not_sampled.join(", ")
            ));
        }
        Ok(CheckResult::pass_with_detail(checked, detail))
    }
}

// ── Collection daily activity counts ────────────────────────────────────────

/// A collection's persisted `collection_activity_daily` rows — served folded
/// into completed weeks as the insights `weeklyActivity` — equal its activity
/// rows folded by the same rule (`CollectionActivityDailyCounts::of_actions`)
/// into the UTC+8 week of each row's `chainTime`; and the rows the activity
/// list pages equal the collection's `activitiesCount`.
///
/// The API no longer walks a collection's activity rows for its calendar;
/// this check is where the daily rows meet them. Weeks after `completeThrough`
/// are on neither side. Collections above the row budget are named in the pass
/// detail as not sampled, never counted as verified.
pub struct CollectionDailyActivityConsistency;

const COLLECTION_DAILY_SAMPLE_CAP: usize = 10;
const COLLECTION_DAILY_MAX_ROWS_PER_COLLECTION: i64 = 5_000;
const COLLECTION_DAILY_MAX_ROWS_TOTAL: i64 = 20_000;
const COLLECTION_DAILY_PAGE_LIMIT: usize = 100;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CollectionCountRecord {
    id: String,
    activities_count: Option<i64>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CollectionDetailCountRecord {
    activities_count: i64,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CollectionWeekRecord {
    week_start: String,
    mint_transactions: u64,
    transfer_transactions: u64,
    burn_transactions: u64,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CollectionCalendarRecord {
    weekly_activity: Vec<CollectionWeekRecord>,
    complete_through: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CollectionActivityRowRecord {
    tx_hash: String,
    chain_time: String,
    actions: Vec<String>,
}

fn parse_collection_action(action: &str) -> anyhow::Result<ckbadger_store::AssetAction> {
    use ckbadger_store::AssetAction;
    Ok(match action {
        "mint" => AssetAction::Mint,
        "transfer" => AssetAction::Transfer,
        "burn" => AssetAction::Burn,
        "recycle" => AssetAction::Recycle,
        "renew" => AssetAction::Renew,
        "update" => AssetAction::Update,
        other => anyhow::bail!("unknown collection activity action {other:?}"),
    })
}

/// The Monday (UTC+8) of the stats day of `chain_time_ms`.
fn utc8_week_start(chain_time_ms: i64) -> anyhow::Result<chrono::NaiveDate> {
    use chrono::Datelike;
    let day = ckbadger_common::stats_bucket::stats_day(chain_time_ms)?;
    Ok(day - chrono::Duration::days(i64::from(day.weekday().num_days_from_monday())))
}

/// Per completed week, the collection's rows folded by the daily-count rule,
/// and the number of rows listed (every week).
fn collection_weeks_from_rows(
    ctx: &CheckContext,
    id: &str,
    complete_through: Option<chrono::NaiveDate>,
) -> anyhow::Result<(std::collections::BTreeMap<chrono::NaiveDate, [u64; 3]>, i64)> {
    let rows: Vec<CollectionActivityRowRecord> = all_cursor_pages(
        ctx,
        &format!("assets/objects/{id}/activities?limit={COLLECTION_DAILY_PAGE_LIMIT}"),
    )?;
    let mut weeks = std::collections::BTreeMap::new();
    for row in &rows {
        let chain_time: i64 = row.chain_time.parse().map_err(|e| {
            anyhow::anyhow!(
                "collection {id} row {} has chainTime {:?}: {e}",
                row.tx_hash,
                row.chain_time
            )
        })?;
        let day = ckbadger_common::stats_bucket::stats_day(chain_time)?;
        if complete_through.is_none_or(|through| day > through) {
            continue;
        }
        let actions = row
            .actions
            .iter()
            .map(|action| parse_collection_action(action))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let counts = ckbadger_store::CollectionActivityDailyCounts::of_actions(&actions);
        let week: &mut [u64; 3] = weeks.entry(utc8_week_start(chain_time)?).or_default();
        week[0] += counts.mint_transactions;
        week[1] += counts.transfer_transactions;
        week[2] += counts.burn_transactions;
    }
    let listed = i64::try_from(rows.len())
        .map_err(|_| anyhow::anyhow!("collection {id} row count overflow"))?;
    Ok((weeks, listed))
}

impl Check for CollectionDailyActivityConsistency {
    fn name(&self) -> &'static str {
        "collection_daily_activity_consistency"
    }
    fn description(&self) -> &'static str {
        "Each sampled collection's weekly calendar (persisted daily counts) equals its activity rows folded by chain-time week"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn requires_rpc(&self) -> bool {
        false
    }
    fn requires_sampling(&self) -> bool {
        true
    }
    fn estimated_total(&self, ctx: &CheckContext) -> Option<u64> {
        Some(ctx.sample_count.min(COLLECTION_DAILY_SAMPLE_CAP) as u64)
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        if ctx.sample_count == 0 {
            anyhow::bail!(
                "collection_daily_activity_consistency was run with --sample-count 0: an empty \
                 sample verifies nothing"
            );
        }
        let mut candidates: Vec<CollectionCountRecord> = Vec::new();
        for kind in ["object", "identity"] {
            let page: CursorPage<CollectionCountRecord> =
                api_get(ctx, &format!("assets?type={kind}&limit=100"))?;
            candidates.extend(page.data);
        }
        let cap = ctx.sample_count.min(COLLECTION_DAILY_SAMPLE_CAP);
        let mut findings = vec![];
        let mut checked = 0u64;
        let mut listed_rows = 0i64;
        let mut not_sampled = vec![];
        for collection in &candidates {
            if checked as usize >= cap {
                break;
            }
            let id = collection.id.as_str();
            let count = collection
                .activities_count
                .ok_or_else(|| anyhow::anyhow!("/assets row {id} has no activitiesCount"))?;
            if count > COLLECTION_DAILY_MAX_ROWS_PER_COLLECTION
                || listed_rows + count > COLLECTION_DAILY_MAX_ROWS_TOTAL
            {
                not_sampled.push(format!("{id} ({count} rows)"));
                continue;
            }
            let calendar: CollectionCalendarRecord =
                api_get(ctx, &format!("assets/objects/{id}/insights"))?;
            let complete_through = calendar
                .complete_through
                .as_deref()
                .map(|day| chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d"))
                .transpose()
                .map_err(|e| anyhow::anyhow!("collection {id} completeThrough: {e}"))?;
            let (from_rows, listed) = collection_weeks_from_rows(ctx, id, complete_through)?;
            listed_rows += listed;
            let mut served = std::collections::BTreeMap::new();
            for week in &calendar.weekly_activity {
                let start = chrono::NaiveDate::parse_from_str(&week.week_start, "%Y-%m-%d")
                    .map_err(|e| anyhow::anyhow!("collection {id} weekStart: {e}"))?;
                served.insert(
                    start,
                    [
                        week.mint_transactions,
                        week.transfer_transactions,
                        week.burn_transactions,
                    ],
                );
            }
            let mut details = vec![];
            let weeks: BTreeSet<_> = served.keys().chain(from_rows.keys()).copied().collect();
            for week in weeks {
                let served_counts = served.get(&week).copied().unwrap_or_default();
                let row_counts = from_rows.get(&week).copied().unwrap_or_default();
                if served_counts != row_counts {
                    details.push(format!(
                        "week {week}: daily counts [mint, transfer, burn] = {served_counts:?}, activity rows = {row_counts:?}"
                    ));
                }
            }
            if listed != count {
                // The tip may have moved while paging: only a count that the
                // detail confirms after the walk is a finding.
                let detail: CollectionDetailCountRecord =
                    api_get(ctx, &format!("assets/objects/{id}"))?;
                if detail.activities_count == count {
                    details.push(format!(
                        "activitiesCount={count} != activity rows listed={listed}"
                    ));
                }
            }
            if !details.is_empty() {
                findings.push(Finding {
                    entity: format!("collection={id}"),
                    details,
                });
            }
            checked += 1;
            progress.inc(1);
        }
        if checked == 0 && not_sampled.is_empty() {
            return Ok(CheckResult::pass_with_detail(
                0,
                "no collections to sample".to_string(),
            ));
        }
        if !findings.is_empty() {
            return Ok(CheckResult::fail(checked, findings));
        }
        let mut detail = format!("{checked} sampled collections, {listed_rows} activity rows");
        if !not_sampled.is_empty() {
            detail.push_str(&format!(
                "; over the {COLLECTION_DAILY_MAX_ROWS_PER_COLLECTION}-row / {COLLECTION_DAILY_MAX_ROWS_TOTAL}-total budget, not sampled: {}",
                not_sampled.join(", ")
            ));
        }
        Ok(CheckResult::pass_with_detail(checked, detail))
    }
}

// ── Global activity bucket index ───────────────────────────────────────────

/// `CF_TX_ACTIONS_BY_BUCKET` agrees with the classification of the
/// transactions it indexes.
///
/// For each sampled block and each bucket, two API reads must name the same
/// transactions: the block listing filtered by the bucket (which classifies
/// every canonical transaction of the block from its own `TxActions` row) and
/// the bucket listing positioned at that block (which reads the index). A
/// transaction only in the first has no bucket row; one only in the second is
/// an index row for a transaction that does not classify there. An index row
/// whose `TxActions` row is missing makes the bucket listing itself fail with
/// its position, which this check reports as an error.
pub struct GlobalActivityBucketIndexConsistency;

/// How many distinct recent blocks the check walks, at most.
const GLOBAL_BUCKET_SAMPLE_BLOCK_CAP: usize = 20;
const GLOBAL_BUCKET_PAGE_LIMIT: usize = 100;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct BucketActivityRecord {
    tx_hash: String,
    block_number: i64,
    tx_index: i32,
}

/// The `(tx_index, tx_hash)` rows of `block` that the bucket listing (the
/// index) serves for `filter`, paging from just above the block until the
/// listing moves below it.
fn bucket_index_rows_for_block(
    ctx: &CheckContext,
    filter: &str,
    block: i64,
) -> anyhow::Result<BTreeSet<(i32, String)>> {
    let mut rows = BTreeSet::new();
    let mut cursor = format!("{}:0", block + 1);
    loop {
        let page: CursorPage<BucketActivityRecord> = api_get(
            ctx,
            &format!("activities?filter={filter}&limit={GLOBAL_BUCKET_PAGE_LIMIT}&cursor={cursor}"),
        )?;
        for row in &page.data {
            if row.block_number > block {
                anyhow::bail!(
                    "bucket listing filter={filter} returned block {} above its cursor {cursor}",
                    row.block_number
                );
            }
            if row.block_number < block {
                return Ok(rows);
            }
            rows.insert((row.tx_index, row.tx_hash.clone()));
        }
        match page.next_cursor {
            Some(next) if !page.data.is_empty() => cursor = next,
            _ => return Ok(rows),
        }
    }
}

impl Check for GlobalActivityBucketIndexConsistency {
    fn name(&self) -> &'static str {
        "global_activity_bucket_index_consistency"
    }
    fn description(&self) -> &'static str {
        "Every sampled block's transactions sit in exactly the global activity buckets they classify into"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn requires_rpc(&self) -> bool {
        false
    }
    /// The recent-activity sample that picks the blocks is sized by
    /// `--sample-count`.
    fn requires_sampling(&self) -> bool {
        true
    }
    fn estimated_total(&self, ctx: &CheckContext) -> Option<u64> {
        Some(ctx.sample_count.min(GLOBAL_BUCKET_SAMPLE_BLOCK_CAP) as u64)
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        if ctx.sample_count == 0 {
            anyhow::bail!(
                "global_activity_bucket_index_consistency was run with --sample-count 0: an \
                 empty sample verifies nothing"
            );
        }
        let recent: CursorPage<BucketActivityRecord> = api_get(
            ctx,
            &format!("activities?limit={}", ctx.sample_count.min(100)),
        )?;
        let mut blocks: Vec<i64> = Vec::new();
        for row in &recent.data {
            if !blocks.contains(&row.block_number) {
                blocks.push(row.block_number);
            }
        }
        blocks.truncate(ctx.sample_count.min(GLOBAL_BUCKET_SAMPLE_BLOCK_CAP));
        if blocks.is_empty() {
            anyhow::bail!(
                "global_activity_bucket_index_consistency found no recent activity to sample"
            );
        }

        let mut findings = vec![];
        let mut checked = 0u64;
        for &block in &blocks {
            for bucket in ckbadger_store::GlobalBucket::ALL {
                let filter = bucket.as_filter();
                let classified: Vec<BucketActivityRecord> = all_cursor_pages(
                    ctx,
                    &format!(
                        "activities?blockNumber={block}&filter={filter}&limit={GLOBAL_BUCKET_PAGE_LIMIT}"
                    ),
                )?;
                let mut by_classification = BTreeSet::new();
                for row in classified {
                    if row.block_number != block {
                        anyhow::bail!(
                            "block listing blockNumber={block} filter={filter} returned a row of block {}",
                            row.block_number
                        );
                    }
                    by_classification.insert((row.tx_index, row.tx_hash));
                }
                let by_index = bucket_index_rows_for_block(ctx, filter, block)?;

                let mut details = vec![];
                for (tx_index, tx_hash) in by_classification.difference(&by_index) {
                    details.push(format!(
                        "tx={tx_hash} (index {tx_index}) classifies as {filter} but has no {filter} bucket row"
                    ));
                }
                for (tx_index, tx_hash) in by_index.difference(&by_classification) {
                    details.push(format!(
                        "{filter} bucket row at index {tx_index} names tx={tx_hash}, which does not classify as {filter} in this block"
                    ));
                }
                if !details.is_empty() {
                    findings.push(Finding {
                        entity: format!("block={block} bucket={filter}"),
                        details,
                    });
                }
            }
            checked += 1;
            progress.inc(1);
        }

        if findings.is_empty() {
            Ok(CheckResult::pass(checked))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

// ── Address cellbase counts ────────────────────────────────────────────────

/// `AddressBalance.cellbase_txs_count` — what the unfiltered address activity
/// total subtracts from the address's transaction count — against the block
/// headers of a sampled set of blocks.
///
/// For each sampled block whose reward is already paid, the block's miner
/// (`minerAddress`, its cellbase-witness lock) must hold the paying cellbase
/// (`miningRewardTxHash`, at `rewardPaidAtBlock`) in its own transaction index,
/// flagged as a cellbase. For a miner with at most 10,000 transactions the
/// check then pages its whole index: the committed rows must equal
/// `transactionsCount`, and the persisted cellbase count — `transactionsCount`
/// minus the activity `total` — must equal the cellbase rows exactly. A larger
/// miner gets the row check and `1 <= cellbase count <= transactionsCount`.
pub struct AddressCellbaseCountConsistency;

/// How many distinct sampled blocks the check walks, at most.
const CELLBASE_COUNT_SAMPLE_BLOCK_CAP: usize = 20;
const CELLBASE_COUNT_PAGE_LIMIT: usize = 100;
/// Separates this check's block sample from other checks run with the same seed.
const CELLBASE_COUNT_SEED_SALT: u64 = 0xCE11_BA5E_C0FF_EE05;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct BlockRewardApiRecord {
    miner_address: Option<String>,
    mining_reward_tx_hash: Option<String>,
    reward_paid_at_block: Option<i64>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddressTxRowApiRecord {
    tx_hash: String,
    /// Null for a tx-pool row (page one only): not a committed transaction.
    block_number: Option<i64>,
    is_cellbase: bool,
}

/// Whether `miner`'s transaction index holds `cellbase` at block `paid`, as a
/// cellbase row. Pages from just above `paid` until the listing moves below it.
fn miner_holds_reward_cellbase(
    ctx: &CheckContext,
    miner: &str,
    paid: i64,
    cellbase: &str,
) -> anyhow::Result<bool> {
    let mut cursor = format!("{}:0", paid + 1);
    loop {
        let page: CursorPage<AddressTxRowApiRecord> = api_get(
            ctx,
            &format!(
                "addresses/{miner}/transactions?limit={CELLBASE_COUNT_PAGE_LIMIT}&cursor={cursor}"
            ),
        )?;
        for row in &page.data {
            let block = row.block_number.ok_or_else(|| {
                anyhow::anyhow!(
                    "transactions of {miner} at cursor {cursor} served a pool row (pool rows are page-one only)"
                )
            })?;
            if block > paid {
                anyhow::bail!(
                    "transactions of {miner} returned block {block} above its cursor {cursor}"
                );
            }
            if block < paid {
                return Ok(false);
            }
            if normalize_hex_key(&row.tx_hash) == normalize_hex_key(cellbase) {
                return Ok(row.is_cellbase);
            }
        }
        match page.next_cursor {
            Some(next) if !page.data.is_empty() => cursor = next,
            _ => return Ok(false),
        }
    }
}

/// The findings for one sampled block, and whether its miner was counted
/// exactly (bounded) or checked by position only.
struct CellbaseCountOutcome {
    details: Vec<String>,
    exact: bool,
}

fn verify_cellbase_count_sample(
    ctx: &CheckContext,
    block: u64,
    miner: &str,
    paid: i64,
    cellbase: &str,
) -> anyhow::Result<CellbaseCountOutcome> {
    let mut details = vec![];
    if !miner_holds_reward_cellbase(ctx, miner, paid, cellbase)? {
        details.push(format!(
            "block {block}'s reward cellbase {cellbase} (block {paid}) is not a cellbase row of its miner's transaction index"
        ));
    }
    let address: AddressDetailApiRecord = api_get(ctx, &format!("addresses/{miner}"))?;
    let activities: CursorPageWithTotal<serde_json::Value> =
        api_get(ctx, &format!("addresses/{miner}/activities?limit=1"))?;
    let activity_total = activities
        .total
        .ok_or_else(|| anyhow::anyhow!("unfiltered activities of {miner} declare no total"))?;
    let cellbase_count = address
        .transactions_count
        .checked_sub(activity_total)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "{miner}: transactionsCount {} - activities total {activity_total} overflows",
                address.transactions_count
            )
        })?;
    if cellbase_count < 1 || cellbase_count > address.transactions_count {
        details.push(format!(
            "persisted cellbase count {cellbase_count} (transactionsCount {} - activities total {activity_total}) is outside 1..=transactionsCount for a miner paid at block {paid}",
            address.transactions_count
        ));
    }
    if address.transactions_count > ADDRESS_BALANCE_MAX_TXS_PER_SAMPLE {
        return Ok(CellbaseCountOutcome {
            details,
            exact: false,
        });
    }
    let rows: Vec<AddressTxRowApiRecord> = all_cursor_pages(
        ctx,
        &format!("addresses/{miner}/transactions?limit={CELLBASE_COUNT_PAGE_LIMIT}"),
    )?;
    let committed: Vec<&AddressTxRowApiRecord> = rows
        .iter()
        .filter(|row| row.block_number.is_some())
        .collect();
    let committed_rows = i64::try_from(committed.len())?;
    let cellbase_rows = i64::try_from(committed.iter().filter(|row| row.is_cellbase).count())?;
    if committed_rows != address.transactions_count {
        details.push(format!(
            "transactionsCount {} != {committed_rows} committed transaction rows",
            address.transactions_count
        ));
    }
    if cellbase_count != cellbase_rows {
        details.push(format!(
            "persisted cellbase count {cellbase_count} (transactionsCount {} - activities total {activity_total}) != {cellbase_rows} cellbase rows",
            address.transactions_count
        ));
    }
    Ok(CellbaseCountOutcome {
        details,
        exact: true,
    })
}

impl Check for AddressCellbaseCountConsistency {
    fn name(&self) -> &'static str {
        "address_cellbase_count_consistency"
    }
    fn description(&self) -> &'static str {
        "Sampled blocks' reward cellbases sit in their miners' transaction indexes, and bounded miners' persisted cellbase counts equal their cellbase rows"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn requires_rpc(&self) -> bool {
        false
    }
    /// The block sample is sized by `--sample-count`.
    fn requires_sampling(&self) -> bool {
        true
    }
    fn estimated_total(&self, ctx: &CheckContext) -> Option<u64> {
        Some(ctx.sample_count.min(CELLBASE_COUNT_SAMPLE_BLOCK_CAP) as u64)
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        if ctx.sample_count == 0 {
            anyhow::bail!(
                "address_cellbase_count_consistency was run with --sample-count 0: an empty \
                 sample verifies nothing"
            );
        }
        let tip_before = sampling_tip_from_stats(&fetch_network_stats(ctx)?)?;
        let tip_i64 = i64::try_from(tip_before)?;
        // Blocks 1..=tip: genesis has no miner.
        let blocks: Vec<u64> = LcgSampler::new(ctx.seed.wrapping_add(CELLBASE_COUNT_SEED_SALT))
            .sample_range(
                ctx.sample_count.min(CELLBASE_COUNT_SAMPLE_BLOCK_CAP),
                tip_before,
            )
            .into_iter()
            .map(|offset| offset + 1)
            .collect();

        let mut findings = vec![];
        let mut skipped: Vec<String> = vec![];
        let (mut exact, mut positional, mut unpaid) = (0u64, 0u64, 0u64);
        for &block in &blocks {
            let record: BlockRewardApiRecord = api_get(ctx, &format!("blocks/{block}"))?;
            let (Some(miner), Some(cellbase), Some(paid)) = (
                record.miner_address.as_deref(),
                record.mining_reward_tx_hash.as_deref(),
                record.reward_paid_at_block,
            ) else {
                unpaid += 1;
                progress.inc(1);
                continue;
            };
            if paid > tip_i64 {
                unpaid += 1;
                progress.inc(1);
                continue;
            }
            let mut outcome = verify_cellbase_count_sample(ctx, block, miner, paid, cellbase)?;
            if !outcome.details.is_empty() {
                // Re-read once: the reads race a live-syncing tip.
                outcome = verify_cellbase_count_sample(ctx, block, miner, paid, cellbase)?;
            }
            if !outcome.details.is_empty() {
                let tip_after = sampling_tip_from_stats(&fetch_network_stats(ctx)?)?;
                if tip_after > tip_before {
                    skipped.push(format!(
                        "block {block} (tip advanced {tip_before}→{tip_after}): {}",
                        outcome.details.join("; ")
                    ));
                } else {
                    findings.push(Finding {
                        entity: format!("block={block} miner={miner}"),
                        details: outcome.details,
                    });
                }
            }
            if outcome.exact {
                exact += 1;
            } else {
                positional += 1;
            }
            progress.inc(1);
        }
        let checked = exact + positional;
        if checked == 0 {
            anyhow::bail!(
                "address_cellbase_count_consistency found no sampled block with a paid reward: \
                 tip={tip_before}, sampled={}, unpaid={unpaid}",
                blocks.len()
            );
        }
        let skip_note = if skipped.is_empty() {
            String::new()
        } else {
            format!(", {} skipped: {}", skipped.len(), skipped.join(" | "))
        };
        let detail = format!(
            "{checked} sampled blocks: {exact} miners counted exactly, {positional} checked by \
             position only (more than {ADDRESS_BALANCE_MAX_TXS_PER_SAMPLE} transactions), \
             {unpaid} rewards not yet paid{skip_note}"
        );
        if findings.is_empty() {
            Ok(CheckResult::pass_with_detail(checked, detail))
        } else {
            Ok(CheckResult {
                detail: Some(detail),
                ..CheckResult::fail(checked, findings)
            })
        }
    }
}

// ── `.cell` (DotCell) names ────────────────────────────────────────────────

/// How many `.cell` names a records-parity sample may read back from the node.
const DOTCELL_RECORDS_SAMPLE_CAP: usize = 20;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DotCellItemListRecord {
    nft_id: String,
    name: Option<String>,
    is_live: bool,
    /// Set on a name at its last readable state (lane "protocol drift", U).
    unread: Option<serde_json::Value>,
}

/// The address name list has its own wire contract, distinct from collection
/// items (`nftId`, `isLive`). Require its identity field even when only counting.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DotCellOwnerNameApiRecord {
    #[serde(rename = "identityId")]
    _identity_id: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DotCellRingApiRecord {
    first_id: String,
    live_count: i64,
    /// The ring root's unread mark: its cell was rewritten into one the read
    /// refuses (lane "protocol drift", U).
    unread: Option<serde_json::Value>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DotCellItemDetailApiRecord {
    identity_id: String,
    label: String,
    is_live: bool,
    next_id: String,
    records_hash: String,
    live_out_point: Option<DotCellOutPointApiRecord>,
    /// The name's unread mark: the name is at its last readable state
    /// (lane "protocol drift", U).
    unread: Option<serde_json::Value>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DotCellOutPointApiRecord {
    tx_hash: String,
    index: i16,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DotCellHolderApiRecord {
    owner_hash_prefix: Option<String>,
    address: Option<String>,
    item_count: i64,
}

/// Why a `.cell` check has nothing to verify on this network.
const DOTCELL_NOT_DEPLOYED: &str =
    "GET assets/identities/dotcell returned 404: no .cell deployment on this network";

/// The `.cell` collection, or `None` when this network has no deployment.
///
/// Only a 404 means "not deployed". A 5xx, a transport failure or a body that
/// does not decode is an error: reading those as "no collection" turned every
/// broken API into four green checks over zero items.
fn dotcell_collection(ctx: &CheckContext) -> anyhow::Result<Option<NftCollectionDetailApiRecord>> {
    api_get_or_not_found(ctx, "assets/identities/dotcell")
}

/// Every row of a cursor-paged listing: `first_path` (which already carries
/// its query string), then `&cursor=<next>` until the API stops handing one out.
fn all_cursor_pages<T: serde::de::DeserializeOwned>(
    ctx: &CheckContext,
    first_path: &str,
) -> anyhow::Result<Vec<T>> {
    let mut rows = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let path = match &cursor {
            Some(cursor) => format!("{first_path}&cursor={cursor}"),
            None => first_path.to_string(),
        };
        let page: CursorPage<T> = api_get(ctx, &path)?;
        let page_len = page.data.len();
        rows.extend(page.data);
        match page.next_cursor {
            Some(next) if page_len > 0 => cursor = Some(next),
            _ => break,
        }
    }
    Ok(rows)
}

/// Every live `.cell` name, paged out of the collection listing.
fn dotcell_live_items(ctx: &CheckContext) -> anyhow::Result<Option<Vec<DotCellItemListRecord>>> {
    if dotcell_collection(ctx)?.is_none() {
        return Ok(None);
    }
    all_cursor_pages(ctx, "assets/identities/dotcell/items?limit=100&status=live").map(Some)
}

/// What of `.cell` this explorer has not read on the network (lane
/// "protocol drift", U): the names at their last readable state (a
/// transaction made their cell one the read refuses: `/protocol-reads`'
/// `unreadItems` of `dotcell-account`), the live cells under the `.cell` type
/// script the read refuses (names it never read, or the successors of the
/// unread ones) and whether the ring root is at its last readable state. The
/// ring passes through all of them.
struct DotCellUnread {
    names: i64,
    live_cells: u64,
    root: bool,
}

impl DotCellUnread {
    /// `ring`: the ring answer, where the check reads the ring (`None`: the
    /// root is not asked about).
    fn read(ctx: &CheckContext, ring: Option<&DotCellRingApiRecord>) -> anyhow::Result<Self> {
        let answer: ProtocolReadsAnswer = api_get(ctx, "protocol-reads")?;
        let dotcell = answer
            .protocols
            .iter()
            .find(|protocol| protocol.family_id == "dotcell-account")
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "GET /protocol-reads names no dotcell-account protocol on {}, whose .cell \
                     collection is indexed",
                    answer.network
                )
            })?;
        let names = dotcell.unread_items.ok_or_else(|| {
            anyhow::anyhow!("GET /protocol-reads counts no unread items of dotcell-account")
        })?;
        Ok(Self {
            names,
            live_cells: dotcell.unreadable_cells.live,
            root: ring.is_some_and(|ring| ring.unread.is_some()),
        })
    }

    fn any(&self) -> bool {
        self.names > 0 || self.live_cells > 0 || self.root
    }

    /// The words of the state, for a result's detail.
    fn words(&self) -> String {
        format!(
            "{} .cell names are at the last state this explorer read (a transaction made their \
             cell one its read refuses), {} live cells under the .cell type script are ones its \
             read refuses{}",
            self.names,
            self.live_cells,
            if self.root {
                ", and the ring root is at the last state it read"
            } else {
                ""
            }
        )
    }
}

fn parse_hex20(label: &str, value: &str) -> anyhow::Result<[u8; 20]> {
    let bytes = hex::decode(value.trim_start_matches("0x"))
        .map_err(|e| anyhow::anyhow!("{label} is not hex: {value}: {e}"))?;
    bytes
        .try_into()
        .map_err(|_| anyhow::anyhow!("{label} is not 20 bytes: {value}"))
}

pub struct DotCellRingIntegrity;

impl Check for DotCellRingIntegrity {
    fn name(&self) -> &'static str {
        "dotcell_ring_integrity"
    }
    fn description(&self) -> &'static str {
        "Walking the .cell uniqueness ring from its root visits every live name exactly once, in ascending id order"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let Some(items) = dotcell_live_items(ctx)? else {
            return Ok(CheckResult::not_applicable(DOTCELL_NOT_DEPLOYED));
        };
        let ring: DotCellRingApiRecord = api_get(ctx, "assets/identities/dotcell/ring")?;
        // The ring passes through every cell under the `.cell` type script:
        // where the read has not read some of them, the walk meets names it
        // does not know and can prove nothing (lane "protocol drift", U).
        let unread = DotCellUnread::read(ctx, Some(&ring))?;
        if unread.any() {
            return Ok(CheckResult::inconclusive(format!(
                "{}: the ring passes through cells this explorer does not read, so a walk of it \
                 cannot conclude",
                unread.words()
            )));
        }

        // The listing gives only ids; `next` comes from each item's detail.
        let mut next_by_id: std::collections::HashMap<[u8; 20], [u8; 20]> =
            std::collections::HashMap::new();
        for item in &items {
            let detail: DotCellItemDetailApiRecord = api_get(
                ctx,
                &format!("assets/identities/dotcell/items/{}", item.nft_id),
            )?;
            next_by_id.insert(
                parse_hex20("item id", &detail.identity_id)?,
                parse_hex20("next id", &detail.next_id)?,
            );
            progress.inc(1);
        }

        let mut findings = vec![];
        let mut visited: std::collections::HashSet<[u8; 20]> = std::collections::HashSet::new();
        let mut current = parse_hex20("ring first id", &ring.first_id)?;
        let mut previous: Option<[u8; 20]> = None;
        while current != [0u8; 20] {
            if !visited.insert(current) {
                findings.push(Finding {
                    entity: format!("dotcell_id=0x{}", hex::encode(current)),
                    details: vec!["the ring revisits this name: it is a cycle".to_string()],
                });
                break;
            }
            if let Some(previous) = previous {
                if current <= previous {
                    findings.push(Finding {
                        entity: format!("dotcell_id=0x{}", hex::encode(current)),
                        details: vec![format!(
                            "ring is not ascending: previous=0x{}",
                            hex::encode(previous)
                        )],
                    });
                }
            }
            let Some(next) = next_by_id.get(&current).copied() else {
                findings.push(Finding {
                    entity: format!("dotcell_id=0x{}", hex::encode(current)),
                    details: vec!["the ring points at a name that is not live".to_string()],
                });
                break;
            };
            previous = Some(current);
            current = next;
        }

        let visited_count = visited.len() as i64;
        if visited_count != ring.live_count {
            findings.push(Finding {
                entity: "dotcell_ring".to_string(),
                details: vec![format!(
                    "walk visited {} names, ring reports live_count={}",
                    visited_count, ring.live_count
                )],
            });
        }
        if visited_count != items.len() as i64 {
            findings.push(Finding {
                entity: "dotcell_ring".to_string(),
                details: vec![format!(
                    "walk visited {} names, the collection lists {} live",
                    visited_count,
                    items.len()
                )],
            });
        }

        let checked = items.len() as u64;
        if findings.is_empty() {
            Ok(CheckResult::pass(checked))
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

pub struct DotCellIdIsLabelHash;

fn required_dotcell_label<'a>(name: Option<&'a str>, nft_id: &str) -> anyhow::Result<&'a str> {
    let name = name.filter(|name| !name.is_empty()).ok_or_else(|| {
        anyhow::anyhow!("live .cell item has no name while verifying id: nft_id={nft_id}")
    })?;
    name.strip_suffix(".cell").ok_or_else(|| {
        anyhow::anyhow!("live .cell item name lacks .cell suffix: nft_id={nft_id} name={name:?}")
    })
}

impl Check for DotCellIdIsLabelHash {
    fn name(&self) -> &'static str {
        "dotcell_id_is_label_hash"
    }
    fn description(&self) -> &'static str {
        "Every .cell name's id is blake2b(label)[..20]"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let Some(items) = dotcell_live_items(ctx)? else {
            return Ok(CheckResult::not_applicable(DOTCELL_NOT_DEPLOYED));
        };
        let mut findings = vec![];
        for item in &items {
            // The listing's `name` is the label plus ".cell".
            let label = required_dotcell_label(item.name.as_deref(), &item.nft_id)?;
            let expected = ckbadger_store::types::derive_dotcell_id(label);
            let actual = parse_hex20("item id", &item.nft_id)?;
            if expected != actual {
                findings.push(Finding {
                    entity: format!("dotcell_id={}", item.nft_id),
                    details: vec![format!(
                        "label {:?} hashes to 0x{}",
                        label,
                        hex::encode(expected)
                    )],
                });
            }
            progress.inc(1);
        }
        let checked = items.len() as u64;
        // A name at its last readable state keeps the id and label the read
        // read: the id is still that label's hash, so the check concludes
        // over it, and says how many such names it checked.
        let unread = items.iter().filter(|item| item.unread.is_some()).count();
        if findings.is_empty() {
            Ok(if unread == 0 {
                CheckResult::pass(checked)
            } else {
                CheckResult::pass_with_detail(checked, unread_names_checked(unread))
            })
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

/// A `.cell` check's detail when some names it checked are at their last
/// readable state (lane "protocol drift", U).
fn unread_names_checked(unread: usize) -> String {
    format!(
        "{unread} of the names checked are at the last state this explorer read (a transaction \
         made their cell one its read refuses): checked as that state"
    )
}

pub struct DotCellOwnerIndexConsistency;

impl Check for DotCellOwnerIndexConsistency {
    fn name(&self) -> &'static str {
        "dotcell_owner_index_consistency"
    }
    fn description(&self) -> &'static str {
        "Per-owner .cell counts sum to live_count, and each resolvable owner's name list matches its count"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let Some(detail) = dotcell_collection(ctx)? else {
            return Ok(CheckResult::not_applicable(DOTCELL_NOT_DEPLOYED));
        };

        let holders: Vec<DotCellHolderApiRecord> =
            all_cursor_pages(ctx, "assets/identities/dotcell/holders?limit=100")?;

        let mut findings = vec![];
        let sum: i64 = holders.iter().map(|holder| holder.item_count).sum();
        if sum != detail.live_count {
            findings.push(Finding {
                entity: "dotcell_holders".to_string(),
                details: vec![format!(
                    "per-owner counts sum to {}, aggregate live_count={}",
                    sum, detail.live_count
                )],
            });
        }
        if holders.len() as i64 != detail.holders_count {
            findings.push(Finding {
                entity: "dotcell_holders".to_string(),
                details: vec![format!(
                    "{} holder rows, aggregate holders_count={}",
                    holders.len(),
                    detail.holders_count
                )],
            });
        }

        // Spot-check the resolvable owners: their own name list must match the
        // counter. An owner whose 20-byte prefix resolves to no known lock has
        // no address page to ask, and that is not a defect.
        let mut checked = 0u64;
        for holder in holders.iter().take(IDENTITY_HOLDER_SPOT_CHECK_LIMIT) {
            progress.inc(1);
            let Some(address) = holder.address.as_deref() else {
                continue;
            };
            // The owner's whole list, not its first page: an owner with more
            // names than one page holds would otherwise always disagree.
            let names: Vec<DotCellOwnerNameApiRecord> = all_cursor_pages(
                ctx,
                &format!("addresses/{}/dotcell-names?limit=100", address),
            )?;
            checked += 1;
            if names.len() as i64 != holder.item_count {
                findings.push(Finding {
                    entity: format!(
                        "dotcell_owner={}",
                        holder.owner_hash_prefix.as_deref().unwrap_or(address)
                    ),
                    details: vec![format!(
                        "address lists {} names, counter says {}",
                        names.len(),
                        holder.item_count
                    )],
                });
            }
        }

        // Names at their last readable state keep their owner and are
        // counted as the read left them (a freeze moves no count): the
        // counters still answer each other, so the check concludes, and says
        // how many such names its counts hold.
        let unread = DotCellUnread::read(ctx, None)?;
        let checked = checked.max(holders.len() as u64);
        if findings.is_empty() {
            Ok(if unread.names == 0 {
                CheckResult::pass(checked)
            } else {
                CheckResult::pass_with_detail(
                    checked,
                    unread_names_checked(usize::try_from(unread.names).map_err(|_| {
                        anyhow::anyhow!("negative .cell unread name count {}", unread.names)
                    })?),
                )
            })
        } else {
            Ok(CheckResult::fail(checked, findings))
        }
    }
}

pub struct DotCellRecordsHashParity;

impl Check for DotCellRecordsHashParity {
    fn name(&self) -> &'static str {
        "dotcell_records_hash_parity"
    }
    fn description(&self) -> &'static str {
        "A sampled .cell name's live cell data and its creating witness agree with the stored records hash"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn requires_rpc(&self) -> bool {
        true
    }
    /// The names read back from the node are sized by `--sample-count`.
    fn requires_sampling(&self) -> bool {
        true
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let Some(rpc_url) = ctx.rpc_url.clone() else {
            anyhow::bail!("dotcell_records_hash_parity needs a CKB RPC URL");
        };
        let Some(items) = dotcell_live_items(ctx)? else {
            return Ok(CheckResult::not_applicable(DOTCELL_NOT_DEPLOYED));
        };

        let sample = ctx.sample_count.min(DOTCELL_RECORDS_SAMPLE_CAP);
        let mut findings = vec![];
        let mut checked = 0u64;
        // A name at its last readable state has no live cell the read reads:
        // the cell it last read is spent, and the chain's cell is one its
        // read refuses. It is not sampled (lane "protocol drift", U).
        let unread = items
            .iter()
            .filter(|item| item.is_live && item.unread.is_some())
            .count();
        for item in items
            .iter()
            .filter(|item| item.is_live && item.unread.is_none())
            .take(sample)
        {
            progress.inc(1);
            let detail: DotCellItemDetailApiRecord = api_get(
                ctx,
                &format!("assets/identities/dotcell/items/{}", item.nft_id),
            )?;
            anyhow::ensure!(
                detail.unread.is_none(),
                "the .cell listing calls {} read and its detail carries an unread mark",
                item.nft_id
            );
            checked += 1;
            if !detail.is_live {
                findings.push(Finding {
                    entity: format!("dotcell_id={}", item.nft_id),
                    details: vec![
                        "the live listing returned a name the detail route calls recycled"
                            .to_string(),
                    ],
                });
                continue;
            }
            let Some(outpoint) = detail.live_out_point.as_ref() else {
                findings.push(Finding {
                    entity: format!("dotcell_id={}", item.nft_id),
                    details: vec!["a live name has no live outpoint".to_string()],
                });
                continue;
            };
            let (tx_hash, output_index) = (outpoint.tx_hash.as_str(), outpoint.index);

            let cell = rpc_call(
                ctx,
                &rpc_url,
                "get_live_cell",
                vec![
                    serde_json::json!({
                        "tx_hash": tx_hash,
                        "index": format!("0x{:x}", output_index),
                    }),
                    serde_json::Value::Bool(true),
                ],
            )?;
            let data_hex = cell
                .as_ref()
                .and_then(|cell| cell.get("cell"))
                .and_then(|cell| cell.get("data"))
                .and_then(|data| data.get("content"))
                .and_then(|content| content.as_str());
            let Some(data_hex) = data_hex else {
                findings.push(Finding {
                    entity: format!("dotcell_id={}", item.nft_id),
                    details: vec![format!(
                        "node has no live cell at {}:{}",
                        tx_hash, output_index
                    )],
                });
                continue;
            };
            let data = hex::decode(data_hex.trim_start_matches("0x"))?;
            if data.len() < 33 {
                findings.push(Finding {
                    entity: format!("dotcell_id={}", item.nft_id),
                    details: vec![format!("cell data is {} bytes", data.len())],
                });
                continue;
            }
            let on_chain_records_hash = format!("0x{}", hex::encode(&data[1..33]));
            if on_chain_records_hash != detail.records_hash {
                findings.push(Finding {
                    entity: format!("dotcell_id={}", item.nft_id),
                    details: vec![format!(
                        "stored recordsHash={} but cell data[1..33]={}",
                        detail.records_hash, on_chain_records_hash
                    )],
                });
            }

            // The records payload itself lives in the witness at this output's
            // own index in the creating transaction.
            let tx = rpc_call(
                ctx,
                &rpc_url,
                "get_transaction",
                vec![serde_json::Value::String(tx_hash.to_string())],
            )?;
            let witness = tx
                .as_ref()
                .and_then(|tx| tx.get("transaction"))
                .and_then(|tx| tx.get("witnesses"))
                .and_then(|witnesses| witnesses.as_array())
                .and_then(|witnesses| witnesses.get(output_index as usize))
                .and_then(|witness| witness.as_str());
            let Some(witness) = witness else {
                findings.push(Finding {
                    entity: format!("dotcell_id={}", item.nft_id),
                    details: vec![format!(
                        "creating tx {} has no witness at index {}",
                        tx_hash, output_index
                    )],
                });
                continue;
            };
            let expected: [u8; 32] = hex::decode(detail.records_hash.trim_start_matches("0x"))?
                .try_into()
                .map_err(|_| {
                    anyhow::anyhow!("recordsHash is not 32 bytes: {}", detail.records_hash)
                })?;
            if let Err(e) = crate::parser::DotCellParser::parse_witness_records(witness, &expected)
            {
                findings.push(Finding {
                    entity: format!("dotcell_id={} label={}", item.nft_id, detail.label),
                    details: vec![format!("witness records do not verify: {e}")],
                });
            }
        }

        let left_out = (unread > 0).then(|| {
            format!(
                "{unread} live names at the last state this explorer read (a transaction made \
                 their cell one its read refuses) are not sampled: the cell it last read is spent"
            )
        });
        if !findings.is_empty() {
            let mut result = CheckResult::fail(checked, findings);
            result.detail = left_out;
            return Ok(result);
        }
        Ok(match left_out {
            None => CheckResult::pass(checked),
            Some(left_out) if checked == 0 => CheckResult::inconclusive(left_out),
            Some(left_out) => CheckResult::pass_with_detail(checked, left_out),
        })
    }
}

// ── Derived DAO aggregate (round 3 L1) ─────────────────────────────────────

/// `dao_live_agg` agrees with the DAO lifecycle rows it is derived from.
///
/// One walk of `/dao/depositors` (every page at one anchor tip `T`) must sum
/// to `/dao/evidence`'s phase-0 totals at `T` and count its current
/// depositors (the global row equals the sum of the depositor rows). Then,
/// for a sample of depositors (the largest and the smallest), the depositor
/// row must equal that lock's deposits that were phase-0 at `T`, read from
/// `/dao/deposits/{lock}`: deposited at or before `T` and not requested by
/// `T` (each row's own transition blocks give its state at `T`, so a tip that
/// moves during the walk is not a finding).
pub struct DaoDepositorAggregateConsistency;

const DAO_DEPOSITOR_SAMPLE_CAP: usize = 20;
const DAO_DEPOSITOR_WALK_ATTEMPTS: usize = 3;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DaoAnchorRecord {
    block_number: i64,
    block_hash: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DaoDepositorRecord {
    rank: usize,
    lock_script_hash: String,
    capacity: String,
    deposit_count: u64,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DaoDepositorsPage {
    anchor: DaoAnchorRecord,
    data: Vec<DaoDepositorRecord>,
    total: usize,
    next_cursor: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DaoEvidenceAmount {
    capacity: String,
    count: u64,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DaoEvidenceConcentration {
    current_depositors: usize,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DaoEvidenceRecord {
    tip_block_number: i64,
    phase0: DaoEvidenceAmount,
    concentration: DaoEvidenceConcentration,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DaoLockDepositRecord {
    capacity: String,
    deposit_block_number: i64,
    withdraw_request_block: Option<i64>,
}

/// Every `/dao/depositors` page, provided all pages were ranked at one tip.
fn walk_dao_depositors(
    ctx: &CheckContext,
) -> anyhow::Result<Option<(DaoAnchorRecord, usize, Vec<DaoDepositorRecord>)>> {
    let mut rows = Vec::new();
    let mut anchor: Option<DaoAnchorRecord> = None;
    let mut total = 0;
    let mut cursor: Option<String> = None;
    for _ in 0..DAO_DEPOSITS_MAX_PAGES {
        let path = match cursor.as_deref() {
            Some(cursor) => format!("dao/depositors?limit=100&cursor={cursor}"),
            None => "dao/depositors?limit=100".to_string(),
        };
        let page: DaoDepositorsPage = api_get(ctx, &path)?;
        match &anchor {
            Some(first) if first.block_hash != page.anchor.block_hash => return Ok(None),
            Some(_) => {}
            None => {
                total = page.total;
                anchor = Some(page.anchor);
            }
        }
        rows.extend(page.data);
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => {
                let anchor = anchor.expect("at least one page was read");
                return Ok(Some((anchor, total, rows)));
            }
        }
    }
    anyhow::bail!("dao/depositors walk did not terminate within {DAO_DEPOSITS_MAX_PAGES} pages")
}

/// One lock's phase-0 capacity and cells at block `tip`, from its lifecycle
/// rows.
fn dao_lock_phase0_at(
    ctx: &CheckContext,
    lock_hash: &str,
    tip: i64,
) -> anyhow::Result<(i128, u64)> {
    let mut capacity = 0i128;
    let mut cells = 0u64;
    let mut cursor: Option<String> = None;
    for _ in 0..DAO_DEPOSITS_MAX_PAGES {
        let path = match cursor.as_deref() {
            Some(cursor) => format!("dao/deposits/{lock_hash}?limit=100&cursor={cursor}"),
            None => format!("dao/deposits/{lock_hash}?limit=100"),
        };
        let page: CursorPage<DaoLockDepositRecord> = api_get(ctx, &path)?;
        for row in page.data {
            let requested_by_tip = row.withdraw_request_block.is_some_and(|block| block <= tip);
            if row.deposit_block_number <= tip && !requested_by_tip {
                capacity += row
                    .capacity
                    .parse::<i128>()
                    .map_err(|e| anyhow::anyhow!("deposit capacity {:?}: {e}", row.capacity))?;
                cells += 1;
            }
        }
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => return Ok((capacity, cells)),
        }
    }
    anyhow::bail!("dao/deposits/{lock_hash} walk did not terminate")
}

impl Check for DaoDepositorAggregateConsistency {
    fn name(&self) -> &'static str {
        "dao_depositor_aggregate_consistency"
    }
    fn description(&self) -> &'static str {
        "The derived DAO depositor rows sum to the global row and equal each sampled depositor's phase-0 lifecycle rows"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn requires_rpc(&self) -> bool {
        false
    }
    fn requires_sampling(&self) -> bool {
        true
    }
    fn estimated_total(&self, ctx: &CheckContext) -> Option<u64> {
        Some(ctx.sample_count.min(DAO_DEPOSITOR_SAMPLE_CAP) as u64 + 1)
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        if ctx.sample_count == 0 {
            anyhow::bail!(
                "dao_depositor_aggregate_consistency was run with --sample-count 0: an empty \
                 sample verifies nothing"
            );
        }
        let mut walked = None;
        for _ in 0..DAO_DEPOSITOR_WALK_ATTEMPTS {
            if let Some(found) = walk_dao_depositors(ctx)? {
                walked = Some(found);
                break;
            }
        }
        let Some((anchor, total, rows)) = walked else {
            return Ok(CheckResult::inconclusive(format!(
                "the tip moved during each of {DAO_DEPOSITOR_WALK_ATTEMPTS} /dao/depositors walks"
            )));
        };
        let evidence: DaoEvidenceRecord = api_get(ctx, "dao/evidence")?;
        let mut findings = Vec::new();
        let mut sum = 0i128;
        let mut cells = 0u64;
        for (index, row) in rows.iter().enumerate() {
            if row.rank != index + 1 {
                findings.push(Finding {
                    entity: format!("depositor={}", row.lock_script_hash),
                    details: vec![format!("rank {} at position {}", row.rank, index + 1)],
                });
            }
            sum += row
                .capacity
                .parse::<i128>()
                .map_err(|e| anyhow::anyhow!("depositor capacity {:?}: {e}", row.capacity))?;
            cells += row.deposit_count;
        }
        if total != rows.len() {
            findings.push(Finding {
                entity: "dao/depositors".to_string(),
                details: vec![format!("total={total} but {} rows were listed", rows.len())],
            });
        }
        if evidence.tip_block_number == anchor.block_number {
            let phase0 = evidence
                .phase0
                .capacity
                .parse::<i128>()
                .map_err(|e| anyhow::anyhow!("evidence phase0 capacity: {e}"))?;
            let mut details = Vec::new();
            if phase0 != sum || evidence.phase0.count != cells {
                details.push(format!(
                    "global phase-0 row = {phase0} shannons in {} cells, depositor rows sum to {sum} in {cells}",
                    evidence.phase0.count
                ));
            }
            if evidence.concentration.current_depositors != rows.len() {
                details.push(format!(
                    "currentDepositors={} but {} depositor rows",
                    evidence.concentration.current_depositors,
                    rows.len()
                ));
            }
            if !details.is_empty() {
                findings.push(Finding {
                    entity: format!("dao/evidence@{}", anchor.block_number),
                    details,
                });
            }
        }
        progress.inc(1);
        let cap = ctx.sample_count.min(DAO_DEPOSITOR_SAMPLE_CAP);
        let mut sample: Vec<&DaoDepositorRecord> = rows.iter().take(cap.div_ceil(2)).collect();
        sample.extend(rows.iter().rev().take(cap / 2));
        sample.sort_by_key(|row| row.rank);
        sample.dedup_by_key(|row| row.rank);
        for row in &sample {
            let (capacity, count) =
                dao_lock_phase0_at(ctx, &row.lock_script_hash, anchor.block_number)?;
            let served: i128 = row
                .capacity
                .parse()
                .map_err(|e| anyhow::anyhow!("depositor capacity {:?}: {e}", row.capacity))?;
            if served != capacity || row.deposit_count != count {
                findings.push(Finding {
                    entity: format!("depositor={}", row.lock_script_hash),
                    details: vec![format!(
                        "aggregate row = {served} shannons in {} cells, its lifecycle rows phase-0 at block {} = {capacity} in {count}",
                        row.deposit_count, anchor.block_number
                    )],
                });
            }
            progress.inc(1);
        }
        let checked = 1 + sample.len() as u64;
        if !findings.is_empty() {
            return Ok(CheckResult::fail(checked, findings));
        }
        Ok(CheckResult::pass_with_detail(
            checked,
            format!(
                "{} depositors at block {} sum to the global row; {} sampled depositors match their lifecycle rows",
                rows.len(),
                anchor.block_number,
                sample.len()
            ),
        ))
    }
}

// ── Derived cluster activity count (round 3 L2) ────────────────────────────

/// Each sampled Spore cluster's `activitiesCount` — the derived
/// `object_collection_activity_count` row — equals the cluster's activity
/// rows listed by `/spore/clusters/{id}/activities`, the same form as the
/// collection calendar check's count assertion.
pub struct ClusterActivitiesCountConsistency;

const CLUSTER_ACTIVITY_SAMPLE_CAP: usize = 10;
const CLUSTER_ACTIVITY_MAX_ROWS_PER_CLUSTER: i64 = 5_000;
const CLUSTER_ACTIVITY_MAX_ROWS_TOTAL: i64 = 20_000;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ObjectAssetRecord {
    id: String,
    standard: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClusterActivitiesCountRecord {
    activities_count: i64,
}

fn count_cluster_activity_rows(ctx: &CheckContext, id: &str) -> anyhow::Result<i64> {
    let mut rows = 0i64;
    let mut cursor: Option<String> = None;
    for _ in 0..DAO_DEPOSITS_MAX_PAGES {
        let path = match cursor.as_deref() {
            Some(cursor) => format!("spore/clusters/{id}/activities?limit=100&cursor={cursor}"),
            None => format!("spore/clusters/{id}/activities?limit=100"),
        };
        let page: CursorPage<serde_json::Value> = api_get(ctx, &path)?;
        rows += page.data.len() as i64;
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => return Ok(rows),
        }
    }
    anyhow::bail!("spore/clusters/{id}/activities walk did not terminate")
}

impl Check for ClusterActivitiesCountConsistency {
    fn name(&self) -> &'static str {
        "cluster_activities_count_consistency"
    }
    fn description(&self) -> &'static str {
        "Each sampled Spore cluster's derived activitiesCount equals its listed activity rows"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn requires_rpc(&self) -> bool {
        false
    }
    fn requires_sampling(&self) -> bool {
        true
    }
    fn estimated_total(&self, ctx: &CheckContext) -> Option<u64> {
        Some(ctx.sample_count.min(CLUSTER_ACTIVITY_SAMPLE_CAP) as u64)
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        if ctx.sample_count == 0 {
            anyhow::bail!(
                "cluster_activities_count_consistency was run with --sample-count 0: an empty \
                 sample verifies nothing"
            );
        }
        let page: CursorPage<ObjectAssetRecord> = api_get(ctx, "assets?type=object&limit=100")?;
        let cap = ctx.sample_count.min(CLUSTER_ACTIVITY_SAMPLE_CAP);
        let mut findings = Vec::new();
        let mut checked = 0u64;
        let mut listed_total = 0i64;
        let mut not_sampled = Vec::new();
        for asset in page.data.iter().filter(|asset| asset.standard == "spore") {
            if checked as usize >= cap {
                break;
            }
            let id = asset.id.as_str();
            let before: ClusterActivitiesCountRecord =
                api_get(ctx, &format!("spore/clusters/{id}"))?;
            let count = before.activities_count;
            if count > CLUSTER_ACTIVITY_MAX_ROWS_PER_CLUSTER
                || listed_total + count > CLUSTER_ACTIVITY_MAX_ROWS_TOTAL
            {
                not_sampled.push(format!("{id} ({count} rows)"));
                continue;
            }
            let listed = count_cluster_activity_rows(ctx, id)?;
            listed_total += listed;
            if listed != count {
                // The tip may have moved while paging: only a count the
                // detail confirms after the walk is a finding.
                let after: ClusterActivitiesCountRecord =
                    api_get(ctx, &format!("spore/clusters/{id}"))?;
                if after.activities_count == count {
                    findings.push(Finding {
                        entity: format!("cluster={id}"),
                        details: vec![format!(
                            "activitiesCount={count} != activity rows listed={listed}"
                        )],
                    });
                }
            }
            checked += 1;
            progress.inc(1);
        }
        if !findings.is_empty() {
            return Ok(CheckResult::fail(checked, findings));
        }
        let mut detail = format!("{checked} sampled clusters, {listed_total} activity rows");
        if !not_sampled.is_empty() {
            detail.push_str(&format!(
                "; over the {CLUSTER_ACTIVITY_MAX_ROWS_PER_CLUSTER}-row / {CLUSTER_ACTIVITY_MAX_ROWS_TOTAL}-total budget, not sampled: {}",
                not_sampled.join(", ")
            ));
        }
        Ok(CheckResult::pass_with_detail(checked, detail))
    }
}

// ── Derived .bit → .bit Cell index (round 3 L3) ────────────────────────────

/// `bit_cell_by_account` agrees with the `.bit Cell` items it is derived
/// from, both ways. For a sample of `.bit Cell` items: a live one names its
/// account (`blake2b(name)[..20]`, the `.bit` identity id), and that `.bit`
/// identity's `bitCells` lists it; every `.bit Cell` a sampled `.bit`
/// identity lists is live and names that account.
pub struct BitCellAccountIndexConsistency;

const BIT_CELL_SAMPLE_CAP: usize = 20;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct IdentityItemRecord {
    nft_id: String,
    name: Option<String>,
    is_live: bool,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct BitCellRefRecord {
    id: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DotbitDetailRecord {
    bit_cells: Vec<BitCellRefRecord>,
}

/// The `.bit` account id a `.bit Cell` names: `blake2b(account)[..20]`.
fn dotbit_account_id(account: &str) -> String {
    let mut hasher = ckb_hash::new_blake2b();
    hasher.update(account.as_bytes());
    let mut hash = [0u8; 32];
    hasher.finalize(&mut hash);
    format!("0x{}", hex::encode(&hash[..20]))
}

impl Check for BitCellAccountIndexConsistency {
    fn name(&self) -> &'static str {
        "bit_cell_account_index_consistency"
    }
    fn description(&self) -> &'static str {
        "The derived .bit → .bit Cell index lists exactly the live .bit Cells naming each sampled account"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn requires_rpc(&self) -> bool {
        false
    }
    fn requires_sampling(&self) -> bool {
        true
    }
    fn estimated_total(&self, ctx: &CheckContext) -> Option<u64> {
        Some(ctx.sample_count.min(BIT_CELL_SAMPLE_CAP) as u64)
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        if ctx.sample_count == 0 {
            anyhow::bail!(
                "bit_cell_account_index_consistency was run with --sample-count 0: an empty \
                 sample verifies nothing"
            );
        }
        let cap = ctx.sample_count.min(BIT_CELL_SAMPLE_CAP);
        let page: CursorPage<IdentityItemRecord> = api_get(
            ctx,
            &format!("assets/identities/bit_cell/items?limit={cap}"),
        )?;
        let mut findings = Vec::new();
        let mut checked = 0u64;
        let mut unindexed_accounts = Vec::new();
        for item in page.data.iter().take(cap) {
            let Some(account) = item.name.as_deref() else {
                findings.push(Finding {
                    entity: format!("bit_cell={}", item.nft_id),
                    details: vec!["the .bit Cell carries no account name".to_string()],
                });
                continue;
            };
            let account_id = dotbit_account_id(account);
            let Some(dotbit) = api_get_or_not_found::<DotbitDetailRecord>(
                ctx,
                &format!("assets/identities/dotbit/items/{account_id}"),
            )?
            else {
                // The account has no .bit AccountCell on this chain: the index
                // row exists but no detail serves it.
                unindexed_accounts.push(account.to_string());
                checked += 1;
                progress.inc(1);
                continue;
            };
            let listed = dotbit
                .bit_cells
                .iter()
                .any(|cell| cell.id.eq_ignore_ascii_case(&item.nft_id));
            if listed != item.is_live {
                findings.push(Finding {
                    entity: format!("bit_cell={}", item.nft_id),
                    details: vec![format!(
                        "isLive={} but .bit {account} ({account_id}) {} it in bitCells",
                        item.is_live,
                        if listed { "lists" } else { "does not list" }
                    )],
                });
            }
            for cell in &dotbit.bit_cells {
                let detail: IdentityItemRecord = api_get(
                    ctx,
                    &format!("assets/identities/bit-cell/items/{}", cell.id),
                )?;
                if !detail.is_live || detail.name.as_deref() != Some(account) {
                    findings.push(Finding {
                        entity: format!("dotbit={account_id}"),
                        details: vec![format!(
                            "bitCells lists {} (isLive={}, name={:?}), which is not a live .bit Cell naming {account}",
                            cell.id, detail.is_live, detail.name
                        )],
                    });
                }
            }
            checked += 1;
            progress.inc(1);
        }
        if !findings.is_empty() {
            return Ok(CheckResult::fail(checked, findings));
        }
        let mut detail = format!("{checked} sampled .bit Cells");
        if !unindexed_accounts.is_empty() {
            detail.push_str(&format!(
                "; {} name an account with no .bit identity: {}",
                unindexed_accounts.len(),
                unindexed_accounts.join(", ")
            ));
        }
        Ok(CheckResult::pass_with_detail(checked, detail))
    }
}

/// Rows a by-script walk reads per page, and the rows it reads of one pair and
/// one kind before it stops and checks only the lower bound.
const BY_SCRIPT_PAGE_LIMIT: usize = 100;
const SCRIPT_WALK_CAP: usize = 1_000;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ActivitySummaryScripts {
    script_counts: Vec<ScriptCountRecord>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScriptCountRecord {
    code_hash: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ByScriptPage {
    data: Vec<serde_json::Value>,
    has_more: bool,
    next_cursor: Option<String>,
}

/// The live cells the index lists for a pair as `kind` (`lock` or `type`),
/// walked page by page up to [`SCRIPT_WALK_CAP`] rows: `(rows, complete)`,
/// `complete` false where rows remain past the cap.
fn walk_live_cells_by_script(
    ctx: &CheckContext,
    code_hash: &str,
    hash_type: &str,
    kind: &str,
) -> anyhow::Result<(usize, bool)> {
    let mut rows = 0usize;
    let mut cursor: Option<String> = None;
    loop {
        let mut path = format!(
            "cells/by-script?code_hash={code_hash}&hash_type={hash_type}&script_kind={kind}\
             &limit={BY_SCRIPT_PAGE_LIMIT}"
        );
        if let Some(cursor) = &cursor {
            path.push_str(&format!("&cursor={cursor}"));
        }
        let page: ByScriptPage = api_get(ctx, &path)?;
        rows += page.data.len();
        if !page.has_more {
            return Ok((rows, true));
        }
        if rows >= SCRIPT_WALK_CAP {
            return Ok((rows, false));
        }
        let next = page.next_cursor.ok_or_else(|| {
            anyhow::anyhow!(
                "cells/by-script ({code_hash}, {hash_type}) as {kind}: hasMore without a \
                 nextCursor after {rows} rows"
            )
        })?;
        anyhow::ensure!(
            cursor.as_deref() != Some(next.as_str()),
            "cells/by-script ({code_hash}, {hash_type}) as {kind}: the next cursor repeats the \
             one asked after {rows} rows"
        );
        cursor = Some(next);
    }
}

/// One pair's live cells two ways: the lookup's figure (its usage row) and
/// the cells the index lists by the pair, as lock and as type.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PairLiveReading {
    code_hash: String,
    /// The hash type asked.
    hash_type: &'static str,
    /// `None`: the lookup did not answer the pair (no label, no usage row).
    counted: Option<i64>,
    /// The hash type the lookup answered the pair as, where it answered.
    answered_as: Option<String>,
    listed: usize,
    /// Whether both walks reached the end of the index's rows.
    complete: bool,
}

/// How a pair's two readings disagree, or `None` where they agree: equal when
/// the walks reached the end, the figure at least the rows walked when not.
impl PairLiveReading {
    /// The pair as findings name it: `(code hash, hash type)`.
    fn pair(&self) -> String {
        format!("({}, {})", self.code_hash, self.hash_type)
    }
}

fn pair_live_difference(reading: &PairLiveReading) -> Option<String> {
    let pair = reading.pair();
    let listed = reading.listed;
    if let Some(answered_as) = &reading.answered_as {
        if answered_as != reading.hash_type {
            return Some(format!("{pair}: answered as hash type {answered_as:?}"));
        }
    }
    match (reading.counted, reading.complete) {
        (None, _) if listed == 0 => None,
        (None, true) => Some(format!(
            "{pair}: the lookup has no figures, the index lists {listed} live cells"
        )),
        (None, false) => Some(format!(
            "{pair}: the lookup has no figures, the index lists more than {listed} live cells"
        )),
        (Some(counted), true) if counted == listed as i64 => None,
        (Some(counted), true) => Some(format!(
            "{pair}: liveCellsCount {counted}, the index lists {listed} live cells"
        )),
        (Some(counted), false) if counted >= listed as i64 => None,
        (Some(counted), false) => Some(format!(
            "{pair}: liveCellsCount {counted}, the index lists more than {listed} live cells"
        )),
    }
}

/// Every pair on `code_hash` (its four hash types), read once: the lookup's
/// figures in one request, then each pair's rows as lock and as type.
fn read_code_hash_pairs(
    ctx: &CheckContext,
    code_hash: &str,
) -> anyhow::Result<Vec<PairLiveReading>> {
    let pairs: Vec<(String, &'static str)> = SCRIPT_HASH_TYPE_LABELS
        .iter()
        .map(|hash_type| (code_hash.to_string(), *hash_type))
        .collect();
    let answers = lookup_script_pairs(ctx, &pairs)?;
    let mut readings = Vec::with_capacity(pairs.len());
    for (code_hash, hash_type) in pairs {
        let (lock_rows, lock_complete) =
            walk_live_cells_by_script(ctx, &code_hash, hash_type, "lock")?;
        let (type_rows, type_complete) =
            walk_live_cells_by_script(ctx, &code_hash, hash_type, "type")?;
        let answer = answers.get(&format!("{code_hash}:{hash_type}"));
        readings.push(PairLiveReading {
            code_hash,
            hash_type,
            counted: answer.map(|answer| answer.live_cells_count),
            answered_as: answer.map(|answer| answer.hash_type.clone()),
            listed: lock_rows + type_rows,
            complete: lock_complete && type_complete,
        });
    }
    Ok(readings)
}

/// S41 (lane rd/api-lock-names): each script's figures are its own. For every
/// code hash used in the last 24 hours of chain time, by each of its four
/// hash types, the lookup's live cells of the pair (its `script_reference_info`
/// row, as lock plus as type) equal the live cells the index lists by that
/// pair (`/cells/by-script`, walked to its end; past [`SCRIPT_WALK_CAP`] rows
/// the figure is only held to the rows walked, and the pair is named). The
/// store that kept one usage row per code hash answered (X, data) with the
/// cells of (X, type) as well. A difference counts only where it stands at one
/// block (the API's view before and after the reads); one never read at one
/// block leaves the check inconclusive.
pub struct ScriptReferenceLiveCellsConsistency;

impl Check for ScriptReferenceLiveCellsConsistency {
    fn name(&self) -> &'static str {
        "script_reference_live_cells_consistency"
    }
    fn description(&self) -> &'static str {
        "Each pair (code hash, hash type) of the scripts used in 24 h: the lookup's live cells \
         equal the live cells the index lists by that pair"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let summary: ActivitySummaryScripts = api_get(ctx, "stats/activity-summary-24h")?;
        let code_hashes: BTreeSet<String> = summary
            .script_counts
            .iter()
            .map(|entry| entry.code_hash.to_ascii_lowercase())
            .collect();
        if code_hashes.is_empty() {
            return Ok(CheckResult::inconclusive(
                "no script was used in the last 24 hours of chain time: no pair to read",
            ));
        }
        let mut findings = Vec::new();
        let mut unsettled = Vec::new();
        let mut walked_in_part = Vec::new();
        let mut agreed_on_reread = 0u64;
        let mut waited = std::time::Duration::ZERO;
        let mut checked = 0u64;
        for code_hash in &code_hashes {
            let started = std::time::Instant::now();
            let mut readings_taken = 0u32;
            loop {
                let before = api_view_anchor(ctx)?;
                let readings = read_code_hash_pairs(ctx, code_hash)?;
                let after = api_view_anchor(ctx)?;
                readings_taken += 1;
                let differences: Vec<String> =
                    readings.iter().filter_map(pair_live_difference).collect();
                if differences.is_empty() {
                    checked += readings.len() as u64;
                    walked_in_part.extend(
                        readings
                            .iter()
                            .filter(|reading| !reading.complete)
                            .map(PairLiveReading::pair),
                    );
                    if readings_taken > 1 {
                        agreed_on_reread += 1;
                        waited += started.elapsed();
                    }
                    break;
                }
                let one_block = match (&before, &after) {
                    (Some(before), Some(after)) if before == after => Some(before.clone()),
                    _ => None,
                };
                if let Some(anchor) = one_block {
                    let mut details = differences;
                    details.push(format!(
                        "every read at block {} ({})",
                        anchor.block_number, anchor.block_hash
                    ));
                    findings.push(Finding {
                        entity: format!("code hash {code_hash}"),
                        details,
                    });
                    checked += readings.len() as u64;
                    if readings_taken > 1 {
                        waited += started.elapsed();
                    }
                    break;
                }
                if waited + started.elapsed() >= COUNT_SETTLE_WAIT {
                    unsettled.push(format!(
                        "{code_hash}: {} — not read at one block in {readings_taken} reading(s) \
                         (last: {})",
                        differences.join("; "),
                        describe_view_anchors(&before, &after)
                    ));
                    waited += started.elapsed();
                    break;
                }
                std::thread::sleep(COUNT_SETTLE_INTERVAL);
            }
            progress.inc(1);
        }
        let mut notes = Vec::new();
        if agreed_on_reread > 0 {
            notes.push(format!(
                "{agreed_on_reread} code hash(es) agreed on a re-read (the first read spanned \
                 two blocks)"
            ));
        }
        if !walked_in_part.is_empty() {
            notes.push(format!(
                "walked to {SCRIPT_WALK_CAP} rows a kind only: for these pairs the check proves \
                 liveCellsCount is at least the rows walked and cannot see an overcount (the \
                 by-script route's total is the same per-pair counter, no independent figure): \
                 {}",
                walked_in_part.join(", ")
            ));
        }
        if !findings.is_empty() {
            if !unsettled.is_empty() {
                notes.push(format!("not read at one block: {}", unsettled.join(" | ")));
            }
            return Ok(CheckResult {
                detail: (!notes.is_empty()).then(|| notes.join("; ")),
                ..CheckResult::fail(checked, findings)
            });
        }
        if !unsettled.is_empty() {
            return Ok(CheckResult::inconclusive(format!(
                "{} code hash(es) differ and no reading was taken at one block — rerun: {}",
                unsettled.len(),
                unsettled.join(" | ")
            )));
        }
        let mut detail = format!(
            "{checked} pairs on the {} code hashes used in 24 h: each pair's live cells are the \
             ones the index lists by it",
            code_hashes.len()
        );
        for note in notes {
            detail.push_str("; ");
            detail.push_str(&note);
        }
        Ok(CheckResult::pass_with_detail(checked, detail))
    }
}

pub fn api_checks() -> Vec<Box<dyn Check>> {
    vec![
        // Fast
        Box::new(ApiReachable),
        Box::new(SyncComplete),
        Box::new(GenesisBlock),
        Box::new(TipBlock),
        Box::new(DeepForkClear),
        Box::new(DaoStatisticsSane),
        Box::new(GenesisBaselineBurntInvariant),
        Box::new(DataHashIndexFilesOnlyCodeCells),
        Box::new(ScriptNamesByPair),
        Box::new(StoreLayoutMatchesBuild),
        Box::new(ProtocolBinariesRegistered),
        Box::new(ProtocolCellsReadable),
        // Sampling
        Box::new(BlockHashRoundtrip),
        Box::new(BlockParentChain),
        Box::new(AddressBalanceSpotCheck),
        Box::new(ChartTxCountPositive),
        Box::new(ChartCellCountConsistency),
        Box::new(ChartTotalSupplyMonotonic),
        Box::new(ChartBlockTimeDistributionSane),
        Box::new(ChartEpochTimeDistributionSane),
        Box::new(ChartEpochTimeLengthSane),
        Box::new(ChartAverageBlockTimeSane),
        Box::new(ChartMinerDistributionConsistency),
        Box::new(ChartNominalApcSane),
        Box::new(ChartInflationRateSane),
        Box::new(ChartHodlWaveConsistency),
        Box::new(ChartKnowledgeCompositionExact),
        Box::new(SecondaryIssuancePartitionConservation),
        Box::new(BurntSupplyGenesisInvariant),
        Box::new(RpcBlockSpotCheck),
        Box::new(TokenActivityTransferBidirectional),
        Box::new(SporeOwnerRoundtrip),
        Box::new(ObjectAssetCollectionConsistency),
        Box::new(AssetTopHoldersAddressConsistency),
        Box::new(IdentityCollectionHolderConsistency),
        Box::new(DaoStatusIndexMatchesDeposits),
        Box::new(ParticipantRowsConsistency),
        Box::new(ParticipantSentMatchesInputLocks),
        Box::new(ActivityRecognizedTypesMatchCells),
        Box::new(GlobalActivityBucketIndexConsistency),
        Box::new(DailyActivityKindsPartitionTransactions),
        Box::new(TokenLiveCellsConsistency),
        Box::new(CollectionDailyActivityConsistency),
        Box::new(AddressCellbaseCountConsistency),
        Box::new(DotCellRingIntegrity),
        Box::new(DotCellIdIsLabelHash),
        Box::new(DotCellOwnerIndexConsistency),
        Box::new(DotCellRecordsHashParity),
        Box::new(DaoDepositorAggregateConsistency),
        Box::new(ClusterActivitiesCountConsistency),
        Box::new(BitCellAccountIndexConsistency),
        Box::new(ScriptReferenceLiveCellsConsistency),
        Box::new(LiveCodeCellsIndexMatchesChain),
        Box::new(CodeIndexValuesMatchChain),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dotcell_id_check_rejects_missing_or_malformed_label() {
        assert_eq!(
            required_dotcell_label(Some("alice.cell"), "0xaa").unwrap(),
            "alice"
        );
        for name in [None, Some(""), Some("alice")] {
            let err = required_dotcell_label(name, "0xaa").unwrap_err();
            assert!(err.to_string().contains("nft_id=0xaa"), "{err:#}");
        }
    }

    fn dao_observation(
        recorded: &[(&str, i16, i64)],
        indexed: &[(&str, i16, i64)],
        newest_deposit_block: i64,
    ) -> DaoStatusIndexObservation {
        let mut recorded_map: HashMap<String, (i16, i64)> = HashMap::new();
        for (outpoint, status, block) in recorded {
            recorded_map.insert((*outpoint).to_string(), (*status, *block));
        }
        let mut indexed_map: HashMap<String, Vec<DaoIndexRow>> = HashMap::new();
        for (outpoint, status, block) in indexed {
            indexed_map
                .entry((*outpoint).to_string())
                .or_default()
                .push(DaoIndexRow {
                    status: *status,
                    deposit_block: *block,
                });
        }
        DaoStatusIndexObservation {
            recorded: recorded_map,
            indexed: indexed_map,
            newest_deposit_block,
        }
    }

    #[test]
    fn dao_status_index_accepts_a_consistent_observation() {
        let observed = dao_observation(
            &[("0xaa:0", 0, 30), ("0xbb:0", 1, 20), ("0xcc:0", 2, 10)],
            &[("0xaa:0", 0, 30), ("0xbb:0", 1, 20), ("0xcc:0", 2, 10)],
            30,
        );
        let (findings, absorbed) = evaluate_dao_status_index(&observed);
        assert!(findings.is_empty(), "unexpected findings: {findings:?}");
        assert_eq!(absorbed, DaoStatusIndexAbsorbed::default());
    }

    #[test]
    fn dao_status_index_flags_a_listing_behind_the_deposit() {
        // The reported bug: the deposit moved to withdrawing, the status-0
        // listing still carries it.
        let observed = dao_observation(&[("0xaa:0", 1, 30)], &[("0xaa:0", 0, 30)], 30);
        let (findings, absorbed) = evaluate_dao_status_index(&observed);
        assert_eq!(findings.len(), 1);
        assert!(
            findings[0].details[0].contains("status listing is behind the deposit"),
            "{:?}",
            findings[0]
        );
        assert_eq!(absorbed, DaoStatusIndexAbsorbed::default());
    }

    #[test]
    fn dao_status_index_absorbs_a_transition_that_lands_mid_walk() {
        // Recorded as deposited, found in the withdrawing listing walked later:
        // status only moves forward, so this is the chain, not the index.
        let observed = dao_observation(&[("0xaa:0", 0, 30)], &[("0xaa:0", 1, 30)], 30);
        let (findings, absorbed) = evaluate_dao_status_index(&observed);
        assert!(findings.is_empty(), "unexpected findings: {findings:?}");
        assert_eq!(absorbed.transitions, 1);
    }

    #[test]
    fn dao_status_index_flags_a_deposit_missing_from_every_listing() {
        let observed = dao_observation(&[("0xaa:0", 0, 30)], &[], 30);
        let (findings, _) = evaluate_dao_status_index(&observed);
        assert_eq!(findings.len(), 1);
        assert!(
            findings[0].details[0].contains("appears in no status listing"),
            "{:?}",
            findings[0]
        );
    }

    #[test]
    fn dao_status_index_flags_an_index_row_with_no_deposit() {
        let observed = dao_observation(&[], &[("0xaa:0", 0, 25)], 30);
        let (findings, absorbed) = evaluate_dao_status_index(&observed);
        assert_eq!(findings.len(), 1);
        assert!(
            findings[0].details[0].contains("the deposit listing does not"),
            "{:?}",
            findings[0]
        );
        assert_eq!(absorbed.created_mid_check, 0);
    }

    #[test]
    fn dao_status_index_absorbs_a_deposit_created_mid_check() {
        // Newer than the newest deposit the unfiltered walk could have seen.
        let observed = dao_observation(&[], &[("0xaa:0", 0, 31)], 30);
        let (findings, absorbed) = evaluate_dao_status_index(&observed);
        assert!(findings.is_empty(), "unexpected findings: {findings:?}");
        assert_eq!(absorbed.created_mid_check, 1);
    }
    use serde_json::json;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

    fn test_ctx() -> CheckContext {
        CheckContext {
            network: ckbadger_common::hardfork::NETWORK_MAINNET,
            api_url: "http://localhost:3001/api/v1".to_string(),
            rpc_url: None,
            explorer_url: None,
            http: reqwest::blocking::Client::new(),
            sample_count: 10,
            seed: 42,
            tolerance: 0.001,
            cache_dir: None,
            entities: Vec::new(),
            verify_source_path: None,
            evidence_dir: None,
            entity_budget: Default::default(),
            source_profile: std::sync::Mutex::new(None),
        }
    }

    /// Vector: mainnet block 12,000,000 cellbase witness. The rendered miner
    /// address must equal the true miner (args 0x8211f1b9…) — the exact
    /// address the official explorer reports for that block.
    #[test]
    fn test_miner_address_from_witness_mainnet_vector() {
        let witness = "0x7a0000000c00000055000000490000001000000030000000310000009bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce801140000008211f1b938a107cd53b6302cc752a6fc3965638d210000000000000020302e3131332e3020283832383731613320323032342d30312d303929";
        let addr = miner_address_from_witness(witness, "mainnet").unwrap();
        assert_eq!(
            addr,
            "ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqvzz8cmjw9pqlx48d3s9nr49fhu89jk8rgycece5"
        );
    }

    /// A cellbase witness (`CellbaseWitness`: lock, message) as the RPC writes
    /// it, `0x`-hex, with the lock's hash type as a raw byte.
    fn cellbase_witness_hex(code_hash: [u8; 32], hash_type: u8, args: &[u8]) -> String {
        use ckb_types::{packed, prelude::*};
        let lock = packed::Script::new_builder()
            .code_hash(code_hash.pack())
            .hash_type(packed::Byte::new(hash_type))
            .args(ckb_types::bytes::Bytes::copy_from_slice(args).pack())
            .build();
        let witness = packed::CellbaseWitness::new_builder()
            .lock(lock)
            .message(ckb_types::bytes::Bytes::from_static(b"pool").pack())
            .build();
        format!("0x{}", hex::encode(witness.as_slice()))
    }

    const SECP_CODE_HASH: [u8; 32] = [
        0x9b, 0xd7, 0xe0, 0x6f, 0x3e, 0xcf, 0x4b, 0xe0, 0xf2, 0xfc, 0xd2, 0x18, 0x8b, 0x23, 0xf1,
        0xb9, 0xfc, 0xc8, 0x8e, 0x5d, 0x4b, 0x65, 0xa8, 0x63, 0x7b, 0x17, 0x72, 0x3b, 0xbd, 0xa3,
        0xcc, 0xe8,
    ];

    /// secp256k1-blake160, hash_type `type`, args 0x11 × 600, mainnet: 1,025
    /// characters. From an independent BIP-350 encoder with no length cap
    /// (`lane-A-bip350-reference.py` of the 2026-11-12 review's lane A), not
    /// from the encoder under test.
    const SECP_ARGS_600_OF_11_MAINNET: &str = "ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg9zd4mt";

    /// A miner lock has an address however long its args (RFC 0021 sets no
    /// length limit): the verify suite renders the witness's miner as the API
    /// does, past the `bech32` crate's 1,023 characters too.
    #[test]
    fn test_miner_address_from_witness_with_600_bytes_of_args() {
        let witness = cellbase_witness_hex(SECP_CODE_HASH, 1, &[0x11; 600]);
        assert_eq!(
            miner_address_from_witness(&witness, "mainnet").unwrap(),
            SECP_ARGS_600_OF_11_MAINNET
        );
    }

    /// A1 (lane "address without a length limit"): the miner check read the
    /// RPC witness's address with `.ok()`, so a witness it could not render
    /// skipped the comparison and the check passed. Consensus admits no such
    /// witness (a cellbase's witness is a `CellbaseWitness` whose lock hash
    /// type is a CKB one), so it is a finding naming why, never a skip.
    #[test]
    fn test_compare_block_vs_rpc_reports_a_miner_witness_it_cannot_render() {
        let ctx = test_ctx();
        let ours = BlockResponse {
            number: 42,
            hash: "0xaa".to_string(),
            parent_hash: "0x".to_string(),
            transactions_count: 1,
            proposals_count: 0,
            uncles_count: 0,
            compact_target: "0x190df964".to_string(),
            difficulty: "1320058941807520729".to_string(),
            miner_address: Some(
                "ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqvzz8cmjw9pqlx48d3s9nr49fhu89jk8rgycece5"
                    .to_string(),
            ),
        };
        let block = |witness: &str| {
            serde_json::json!({
                "header": {"hash": "0xaa", "compact_target": "0x190df964"},
                "transactions": [{"witnesses": [witness]}],
                "proposals": [],
                "uncles": [],
            })
        };
        for (witness, why) in [
            (
                cellbase_witness_hex(SECP_CODE_HASH, 3, &[0x11; 20]),
                "Unknown hash_type: 3",
            ),
            ("0x0102".to_string(), "not a CellbaseWitness"),
            ("0xzz".to_string(), "not hex"),
        ] {
            let mut details = vec![];
            compare_block_vs_rpc(&ctx, &ours, &block(&witness), 42, &mut details);
            assert!(
                details.len() == 1
                    && details[0].starts_with("miner_address: rpc_witness cannot be rendered")
                    && details[0].contains(why),
                "witness {witness}: {details:?}"
            );
        }
    }

    #[test]
    fn test_compare_block_vs_rpc_flags_field_mismatches() {
        let ctx = test_ctx();
        let ours = BlockResponse {
            number: 42,
            hash: "0xaa".to_string(),
            parent_hash: "0x".to_string(),
            transactions_count: 1,
            proposals_count: 0,
            uncles_count: 0,
            compact_target: "0x190df964".to_string(),
            difficulty: "1320058941807520729".to_string(),
            miner_address: None,
        };
        let rpc_block = serde_json::json!({
            "header": {"hash": "0xaa", "compact_target": "0x190df964"},
            "transactions": [{"witnesses": []}],
            "proposals": ["0x1234567890abcdef1234"],
            "uncles": [],
        });
        let mut details = vec![];
        compare_block_vs_rpc(&ctx, &ours, &rpc_block, 42, &mut details);
        assert_eq!(
            details,
            vec!["proposals_count: ours=0, rpc=1".to_string()],
            "only the proposals mismatch should be flagged"
        );

        // Matching values produce no findings.
        let rpc_clean = serde_json::json!({
            "header": {"hash": "0xaa", "compact_target": "0x190df964"},
            "transactions": [{"witnesses": []}],
            "proposals": [],
            "uncles": [],
        });
        let mut clean = vec![];
        compare_block_vs_rpc(&ctx, &ours, &rpc_clean, 42, &mut clean);
        assert!(clean.is_empty(), "unexpected findings: {clean:?}");
    }

    #[test]
    fn test_api_checks_registered() {
        let checks = api_checks();
        // 12 fast + 42 sampling: F9 script_names_by_pair and F10
        // store_layout_matches_build (lane rd/api-lock-names), F11
        // protocol_binaries_registered (protocol drift round, lane W), F12
        // protocol_cells_readable (protocol drift round, lane U), S39
        // daily_activity_kinds_partition_transactions, S40
        // participant_sent_matches_input_locks (resync/int), S41
        // script_reference_live_cells_consistency (lane rd/api-lock-names) and
        // S42 activity_recognized_types_match_cells (resync/type-codes, C7);
        // S43 live_code_cells_index_matches_chain (resync fix round 2, E);
        // S44 code_index_values_match_chain (lane "scripts list").
        assert_eq!(checks.len(), 54);
        // Verify names are unique
        let names: Vec<&str> = checks.iter().map(|c| c.name()).collect();
        let unique: std::collections::HashSet<&str> = names.iter().copied().collect();
        assert_eq!(names.len(), unique.len(), "Duplicate check names found");
        assert!(names.contains(&"genesis_baseline_burnt_invariant"));
        assert!(names.contains(&"data_hash_index_only_code_cells"));
        assert!(names.contains(&"script_names_by_pair"));
        assert!(names.contains(&"store_layout_matches_build"));
        assert!(names.contains(&"protocol_binaries_registered"));
        assert!(names.contains(&"protocol_cells_readable"));
        assert!(names.contains(&"script_reference_live_cells_consistency"));
        assert!(names.contains(&"chart_block_time_distribution_sane"));
        assert!(names.contains(&"chart_epoch_time_distribution_sane"));
        assert!(names.contains(&"chart_epoch_time_length_sane"));
        assert!(names.contains(&"chart_average_block_time_sane"));
        assert!(names.contains(&"chart_miner_distribution_consistency"));
        assert!(names.contains(&"chart_nominal_apc_sane"));
        assert!(names.contains(&"chart_inflation_rate_sane"));
        assert!(names.contains(&"chart_hodl_wave_consistency"));
        assert!(names.contains(&"chart_knowledge_composition_exact"));
        assert!(names.contains(&"secondary_issuance_partition_conservation"));
        assert!(names.contains(&"burnt_supply_genesis_invariant"));
        assert!(names.contains(&"token_activity_transfer_bidirectional"));
        assert!(names.contains(&"spore_owner_roundtrip"));
        assert!(names.contains(&"object_asset_collection_consistency"));
        assert!(names.contains(&"asset_top_holders_address_consistency"));
        assert!(names.contains(&"identity_collection_holder_consistency"));
        assert!(names.contains(&"dao_status_index_matches_deposits"));
        assert!(names.contains(&"participant_rows_consistency"));
        assert!(names.contains(&"global_activity_bucket_index_consistency"));
        assert!(names.contains(&"daily_activity_kinds_partition_transactions"));
        assert!(names.contains(&"participant_sent_matches_input_locks"));
        assert!(names.contains(&"activity_recognized_types_match_cells"));
        assert!(names.contains(&"live_code_cells_index_matches_chain"));
        assert!(names.contains(&"token_live_cells_consistency"));
        assert!(names.contains(&"collection_daily_activity_consistency"));
        assert!(names.contains(&"address_cellbase_count_consistency"));
        assert!(names.contains(&"dotcell_ring_integrity"));
        assert!(names.contains(&"dotcell_id_is_label_hash"));
        assert!(names.contains(&"dotcell_owner_index_consistency"));
        assert!(names.contains(&"dotcell_records_hash_parity"));
        assert!(names.contains(&"dao_depositor_aggregate_consistency"));
        assert!(names.contains(&"cluster_activities_count_consistency"));
        assert!(names.contains(&"bit_cell_account_index_consistency"));
    }

    /// The derived-aggregate checks (round 3 L1–L3) are Sampling, read only
    /// the API, and sample.
    #[test]
    fn derived_aggregate_checks_declare_their_tier_and_needs() {
        let checks = api_checks();
        for name in [
            "dao_depositor_aggregate_consistency",
            "cluster_activities_count_consistency",
            "bit_cell_account_index_consistency",
        ] {
            let check = checks
                .iter()
                .find(|c| c.name() == name)
                .unwrap_or_else(|| panic!("missing check {name}"));
            assert_eq!(check.tier(), CheckTier::Sampling, "{name}");
            assert!(!check.requires_rpc(), "{name}");
            assert!(check.requires_sampling(), "{name}");
        }
    }

    /// The `.cell` checks are Sampling, and only the one that reads cells and
    /// witnesses back from the node needs RPC.
    #[test]
    fn dotcell_checks_declare_their_tier_and_rpc_need() {
        let checks = api_checks();
        for name in [
            "dotcell_ring_integrity",
            "dotcell_id_is_label_hash",
            "dotcell_owner_index_consistency",
            "dotcell_records_hash_parity",
        ] {
            let check = checks
                .iter()
                .find(|c| c.name() == name)
                .unwrap_or_else(|| panic!("missing check {name}"));
            assert_eq!(check.tier(), CheckTier::Sampling, "{name}");
            assert_eq!(
                check.requires_rpc(),
                name == "dotcell_records_hash_parity",
                "{name}"
            );
        }
    }

    /// `.cell` names live under the protocol's own Account Lock, so the
    /// "an owner holds at least as many live cells as items" premise of
    /// `identity_collection_holder_consistency` does not hold for them.
    /// `dotcell_owner_index_consistency` replaces it.
    #[test]
    fn identity_holder_consistency_does_not_cover_dotcell() {
        let source = include_str!("api_checks.rs");
        let start = source
            .find("impl Check for IdentityCollectionHolderConsistency")
            .expect("the check exists");
        let body = &source[start..start + 2_000];
        assert!(
            !body.contains("dotcell"),
            "identity_collection_holder_consistency must not claim .cell: its premise is that \
             each identity sits in a cell under the owner's own lock, and every .cell name sits \
             under the protocol's Account Lock"
        );
    }

    #[test]
    fn test_check_tiers() {
        let checks = api_checks();
        let fast_count = checks
            .iter()
            .filter(|c| c.tier() == CheckTier::Fast)
            .count();
        let sampling_count = checks
            .iter()
            .filter(|c| c.tier() == CheckTier::Sampling)
            .count();
        // F1-F12 (F11 protocol_binaries_registered: protocol drift round, lane W;
        // F12 protocol_cells_readable: lane U)
        assert_eq!(fast_count, 12);
        // 42 here; with the entity-history, DAO-cell, consumed-DAO-cell and
        // token-cell checks (their own modules), the 46 of S1-S46.
        assert_eq!(sampling_count, 42);
    }

    #[test]
    fn average_block_time_accepts_historical_testnet_stall() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/charts/average-block-time"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    // whole ms since lane D1's third round (was "311.43" s)
                    "data": [{ "date": "20200522", "value": "311430" }]
                })))
                .mount(&server)
                .await;
        });

        let result = ChartAverageBlockTimeSane
            .run(&mock_ctx(&server), &ProgressReporter::new(None))
            .unwrap();
        assert!(result.passed(), "findings: {:?}", result.findings);
    }

    /// S3 reads three independent endpoints (active-address candidates →
    /// address detail → paginated live cells). Against a live-syncing tip those
    /// reads can straddle a block, so a mismatch is not automatically a bug.
    ///
    /// Mount S3's endpoints with a persistent stored/actual mismatch. `tips`
    /// supplies the network-stats tip for the before and after reads.
    fn network_stats_body(tip: i64) -> serde_json::Value {
        json!({
            "latestBlock": tip,
            "syncStatus": { "isSyncing": true, "syncedBlock": tip, "tipBlock": tip },
            "deepForkStatus": { "detected": false }
        })
    }

    /// S3 brackets itself with the node tip to tell a real mismatch apart from a
    /// straddled block, so its tests must serve `statistics/network`.
    fn mount_static_network_tip(runtime: &tokio::runtime::Runtime, server: &MockServer, tip: i64) {
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/statistics/network"))
                .respond_with(ResponseTemplate::new(200).set_body_json(network_stats_body(tip)))
                .mount(server)
                .await;
        });
    }

    fn mount_address_balance_race_fixture(
        runtime: &tokio::runtime::Runtime,
        server: &MockServer,
        tip_before: i64,
        tip_after: i64,
    ) {
        let lock_hash = format!("0x{}", "aa".repeat(32));
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/statistics/network"))
                .respond_with(
                    ResponseTemplate::new(200).set_body_json(network_stats_body(tip_before)),
                )
                .up_to_n_times(1)
                .with_priority(1)
                .mount(server)
                .await;
            Mock::given(method("GET"))
                .and(path("/api/v1/statistics/network"))
                .respond_with(
                    ResponseTemplate::new(200).set_body_json(network_stats_body(tip_after)),
                )
                .with_priority(2)
                .mount(server)
                .await;

            Mock::given(method("GET"))
                .and(path("/api/v1/addresses/active"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
                    "lockScriptHash": lock_hash,
                    "liveCellsCount": 2,
                    "transactionsCount": 5
                }])))
                .mount(server)
                .await;

            // Stored state claims 2 live cells / 300 shannons...
            Mock::given(method("GET"))
                .and(path(format!("/api/v1/addresses/{lock_hash}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "balance": "300",
                    "liveCellsCount": 2
                })))
                .mount(server)
                .await;

            // ...while the live-cell endpoint returns only one 100-shannon cell.
            Mock::given(method("GET"))
                .and(path("/api/v1/cells/live"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "data": [{ "capacity": "100" }],
                    "nextCursor": null
                })))
                .mount(server)
                .await;
        });
    }

    #[test]
    fn address_balance_mismatch_with_static_tip_is_a_hard_failure() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        mount_address_balance_race_fixture(&runtime, &server, 5_000, 5_000);

        let result = AddressBalanceSpotCheck
            .run(&mock_ctx(&server), &ProgressReporter::new(None))
            .unwrap();

        assert!(
            !result.passed(),
            "a persistent mismatch at a static tip is a real bug"
        );
        assert!(result.items_failed > 0);
    }

    #[test]
    fn address_balance_mismatch_while_tip_advances_is_skipped() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        mount_address_balance_race_fixture(&runtime, &server, 5_000, 5_004);

        let result = AddressBalanceSpotCheck
            .run(&mock_ctx(&server), &ProgressReporter::new(None))
            .unwrap();

        assert!(
            result.passed(),
            "a mismatch against a moving tip must not be reported as a failure: {:?}",
            result.findings
        );
        let detail = result.detail.unwrap_or_default();
        assert!(
            detail.contains("skipped"),
            "the skip must be noted, not silent: {detail}"
        );
    }

    /// The answer of `/verify/data-hash-rows` under `data_hash`.
    fn mount_data_hash_rows(
        runtime: &tokio::runtime::Runtime,
        server: &MockServer,
        data_hash: [u8; 32],
        body: serde_json::Value,
    ) {
        let data_hash = format!("0x{}", hex::encode(data_hash));
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/verify/data-hash-rows"))
                .and(query_param("data_hash", data_hash.as_str()))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .mount(server)
                .await;
        });
    }

    const GENESIS_CELLBASE: &str =
        "0x1111111111111111111111111111111111111111111111111111111111111111";
    const GENESIS_DEP_GROUP_TX: &str =
        "0x2222222222222222222222222222222222222222222222222222222222222222";

    fn type_id_script() -> serde_json::Value {
        json!({
            "code_hash": "0x00000000000000000000000000000000000000000000000000545950455f4944",
            "hash_type": "type",
            "args": "0x01",
        })
    }

    fn genesis_lock() -> serde_json::Value {
        json!({"code_hash": format!("0x{}", "00".repeat(32)), "hash_type": "data", "args": "0x"})
    }

    /// A genesis block like mainnet's, in miniature: an issuance cell without
    /// data, a system binary under Type ID, a Type ID cell whose data is state
    /// (not ELF, so not code), a data cell that is not code, and a dep group.
    fn genesis_block() -> serde_json::Value {
        let cell = |type_script: serde_json::Value| json!({"capacity": "0x1", "lock": genesis_lock(), "type": type_script});
        json!({
            "header": {"number": "0x0"},
            "transactions": [
                {
                    "hash": GENESIS_CELLBASE,
                    "outputs": [
                        cell(serde_json::Value::Null),
                        cell(type_id_script()),
                        cell(type_id_script()),
                        cell(serde_json::Value::Null),
                    ],
                    "outputs_data": ["0x", GENESIS_BINARY, "0x7374617465", "0x736563703235366b31"],
                },
                {
                    "hash": GENESIS_DEP_GROUP_TX,
                    "outputs": [cell(serde_json::Value::Null)],
                    "outputs_data": [GENESIS_DEP_GROUP],
                },
            ],
        })
    }

    const GENESIS_BINARY: &str = "0x7f454c46020101";
    const GENESIS_DEP_GROUP: &str = "0x0100000011";

    fn hash_of(data_hex: &str) -> [u8; 32] {
        crate::parser::script::ScriptParser::compute_data_hash(
            &hex::decode(data_hex.trim_start_matches("0x")).unwrap(),
        )
    }

    fn row(tx_hash: &str, output_index: i64, data_size: i64) -> serde_json::Value {
        json!({"txHash": tx_hash, "outputIndex": output_index, "createdAtBlock": 0,
               "live": true, "dataSize": data_size})
    }

    fn rows(rows: Vec<serde_json::Value>) -> serde_json::Value {
        json!({"dataHash": "0x", "rows": rows, "complete": true})
    }

    /// Mount the node's genesis and the store's rows: `empty` under the
    /// empty-data hash, and under each genesis data hash the rows `filed`
    /// says (`[binary, Type ID state cell, data cell, dep group]`).
    fn mount_data_hash_fixture(
        runtime: &tokio::runtime::Runtime,
        server: &MockServer,
        empty: serde_json::Value,
        filed: [bool; 4],
    ) {
        mount_data_hash_rows(runtime, server, hash_of("0x"), empty);
        for ((data, tx, index), filed) in [
            (GENESIS_BINARY, GENESIS_CELLBASE, 1),
            ("0x7374617465", GENESIS_CELLBASE, 2),
            ("0x736563703235366b31", GENESIS_CELLBASE, 3),
            (GENESIS_DEP_GROUP, GENESIS_DEP_GROUP_TX, 0),
        ]
        .into_iter()
        .zip(filed)
        {
            let size = (data.len() as i64 - 2) / 2;
            let body = if filed {
                rows(vec![row(tx, index, size)])
            } else {
                rows(vec![])
            };
            mount_data_hash_rows(runtime, server, hash_of(data), body);
        }
        let genesis = genesis_block();
        runtime.block_on(async {
            Mock::given(method("POST"))
                .and(path("/"))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_body_json(json!({"jsonrpc": "2.0", "id": 1, "result": genesis})),
                )
                .mount(server)
                .await;
        });
    }

    fn rpc_ctx(server: &MockServer) -> CheckContext {
        CheckContext {
            rpc_url: Some(server.uri()),
            ..mock_ctx(server)
        }
    }

    fn run_data_hash_check(empty: serde_json::Value, filed: [bool; 4]) -> CheckResult {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        mount_data_hash_fixture(&runtime, &server, empty, filed);
        DataHashIndexFilesOnlyCodeCells
            .run(&rpc_ctx(&server), &ProgressReporter::new(None))
            .unwrap()
    }

    // ── live_code_cells_index_matches_chain (resync fix round 2, E) ──────

    /// A generic type script and the two live code cells the node holds
    /// under it (A at 0xa1:0, B at 0xa2:1), plus cell C at 0xa3:0, which the
    /// node says is dead.
    fn live_code_type() -> crate::rpc::Script {
        crate::rpc::Script {
            code_hash: format!("0x{}", "61".repeat(32)),
            hash_type: "type".to_string(),
            args: "0x01".to_string(),
        }
    }

    const LIVE_CODE: &str = "0x7f454c4602010100";

    fn live_code_type_hash() -> String {
        format!(
            "0x{}",
            hex::encode(crate::parser::script::ScriptParser::compute_script_hash(
                &live_code_type()
            ))
        )
    }

    fn live_code_row(tx: u8, index: i64) -> serde_json::Value {
        json!({
            "typeHash": live_code_type_hash(),
            "txHash": format!("0x{}", hex::encode([tx; 32])),
            "outputIndex": index,
            "binary": format!("0x{}", hex::encode(hash_of(LIVE_CODE))),
            "nativeTypeId": false,
            "lockCodeHash": format!("0x{}", "00".repeat(32)),
            "lockHashType": "data",
            "lockArgs": "0x",
        })
    }

    /// The code index row of a code cell (S43 samples the code index for
    /// live code cells the live code cell index lacks).
    fn code_index_row(tx: u8, index: i64, data: &str) -> serde_json::Value {
        json!({
            "dataHash": format!("0x{}", hex::encode(hash_of(data))),
            "blockNumber": 5,
            "txHash": format!("0x{}", hex::encode([tx; 32])),
            "outputIndex": index,
            "txIndex": 1,
            "timestampMs": 0,
            "liveMarker": true,
            "consumedMarker": false,
        })
    }

    /// A row's full key in the code index's order, as hex: its binary, its
    /// block (8 bytes BE), its out point (tx hash, index 2 bytes BE).
    fn code_index_row_key(row: &serde_json::Value) -> String {
        format!(
            "{}{:016x}{}{:04x}",
            row["dataHash"]
                .as_str()
                .unwrap()
                .trim_start_matches("0x")
                .to_ascii_lowercase(),
            row["blockNumber"].as_i64().unwrap(),
            row["txHash"]
                .as_str()
                .unwrap()
                .trim_start_matches("0x")
                .to_ascii_lowercase(),
            row["outputIndex"].as_i64().unwrap(),
        )
    }

    /// `GET /verify/code-cells` over `rows`, in the code index's key order:
    /// the first `limit` rows after the full key `after` (from the first row
    /// without it).
    fn code_index_answer(
        rows: &[serde_json::Value],
        query: &HashMap<String, String>,
    ) -> serde_json::Value {
        let limit: usize = query["limit"].parse().unwrap();
        let mut rows = rows.to_vec();
        rows.sort_by_key(code_index_row_key);
        assert!(
            !query.contains_key("from"),
            "the walk pages by after: {query:?}"
        );
        let after = query
            .get("after")
            .map(|after| after.trim_start_matches("0x").to_ascii_lowercase());
        let after: Vec<serde_json::Value> = rows
            .into_iter()
            .filter(|row| {
                after
                    .as_ref()
                    .is_none_or(|after| code_index_row_key(row) > *after)
            })
            .collect();
        let complete = after.len() <= limit;
        json!({"rows": after.into_iter().take(limit).collect::<Vec<_>>(), "complete": complete})
    }

    /// A cell as the node holds it, by its outpoint (`tx` repeated, `index`):
    /// listed under its type script by `get_cells` when `listed`, answered by
    /// `get_live_cell` as live when `live`.
    #[derive(Clone)]
    struct NodeCell {
        tx: u8,
        index: i64,
        listed: bool,
        live: bool,
        script: crate::rpc::Script,
        data: String,
    }

    /// A live cell of `data` under the test's type script.
    fn node_cell(tx: u8, index: i64, data: &str) -> NodeCell {
        NodeCell {
            tx,
            index,
            listed: true,
            live: true,
            script: live_code_type(),
            data: data.to_string(),
        }
    }

    /// The node of S43's tests: A (0xa1:0) and B (0xa2:1) live code under
    /// the type, C (0xa3:0) consumed, D (0xa4:0) a live cell under the type
    /// whose data is not code.
    fn default_node() -> Vec<NodeCell> {
        vec![
            node_cell(0xa1, 0, LIVE_CODE),
            node_cell(0xa2, 1, LIVE_CODE),
            NodeCell {
                listed: false,
                live: false,
                ..node_cell(0xa3, 0, LIVE_CODE)
            },
            node_cell(0xa4, 0, "0x0100"),
        ]
    }

    /// The node's tip in S43's tests.
    const LIVE_CODE_TIP: i64 = 100;

    /// The API and the node of S43's tests. The API answers a `from` with the
    /// first of `filed` at or after the key, in the index's key order (type
    /// hash, then outpoint), wrapping to nothing past the last; and a type
    /// with its rows: `filed` while the API's synced block is behind the
    /// node's tip, `filed_late` (when given) once it has reached it (the rows
    /// as the indexer wrote them in blocks the node had first). The synced
    /// block reaches the tip at the `catch_up`-th read of
    /// `statistics/network` (1: at the first).
    struct LiveCodeCellsResponder {
        filed: Vec<serde_json::Value>,
        filed_late: Option<Vec<serde_json::Value>>,
        /// The `complete` of the type's rows once caught up (true unless a
        /// test says the second read holds more rows than one answer).
        late_complete: bool,
        /// The `complete` of the type's rows before (true unless a test says
        /// the first read holds more rows than one answer).
        early_complete: bool,
        node: Vec<NodeCell>,
        /// The code index's rows (`GET /verify/code-cells`): by default the
        /// default node's code cells A, B and C.
        code_index: Vec<serde_json::Value>,
        catch_up: usize,
        stats_reads: std::sync::atomic::AtomicUsize,
    }

    impl LiveCodeCellsResponder {
        fn new(filed: Vec<serde_json::Value>) -> Self {
            Self {
                filed,
                filed_late: None,
                late_complete: true,
                early_complete: true,
                node: default_node(),
                code_index: vec![
                    code_index_row(0xa1, 0, LIVE_CODE),
                    code_index_row(0xa2, 1, LIVE_CODE),
                    code_index_row(0xa3, 0, LIVE_CODE),
                ],
                catch_up: 1,
                stats_reads: std::sync::atomic::AtomicUsize::new(0),
            }
        }

        fn caught_up(&self) -> bool {
            self.stats_reads.load(std::sync::atomic::Ordering::SeqCst) >= self.catch_up
        }

        fn output(cell: &NodeCell) -> serde_json::Value {
            json!({"capacity": "0x1", "lock": genesis_lock(), "type": cell.script})
        }
    }

    /// A row's key in the index's order: its type hash, then its outpoint.
    fn live_code_row_key(row: &serde_json::Value) -> (String, String, i64) {
        (
            row["typeHash"]
                .as_str()
                .unwrap()
                .trim_start_matches("0x")
                .to_ascii_lowercase(),
            row["txHash"].as_str().unwrap().to_ascii_lowercase(),
            row["outputIndex"].as_i64().unwrap(),
        )
    }

    impl Respond for LiveCodeCellsResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            if request.url.path() == "/api/v1/statistics/network" {
                let read = self
                    .stats_reads
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                    + 1;
                let mut body = network_stats_body(LIVE_CODE_TIP);
                body["syncStatus"]["syncedBlock"] = json!(if read >= self.catch_up {
                    LIVE_CODE_TIP
                } else {
                    LIVE_CODE_TIP - 1
                });
                return ResponseTemplate::new(200).set_body_json(body);
            }
            if request.url.path() == "/api/v1/verify/code-cells" {
                let query: HashMap<String, String> = request
                    .url
                    .query_pairs()
                    .map(|(key, value)| (key.into_owned(), value.into_owned()))
                    .collect();
                return ResponseTemplate::new(200)
                    .set_body_json(code_index_answer(&self.code_index, &query));
            }
            if request.url.path() == "/api/v1/verify/live-code-cells" {
                let query: HashMap<String, String> = request
                    .url
                    .query_pairs()
                    .map(|(key, value)| (key.into_owned(), value.into_owned()))
                    .collect();
                let under = query
                    .get("type_hash")
                    .map(|type_hash| type_hash.trim_start_matches("0x").to_ascii_lowercase());
                let late = under.is_some() && self.caught_up();
                let mut rows = match (&self.filed_late, late) {
                    (Some(filed_late), true) => filed_late.clone(),
                    _ => self.filed.clone(),
                };
                let complete = match (under.is_some(), late) {
                    (true, true) => self.late_complete,
                    (true, false) => self.early_complete,
                    (false, _) => true,
                };
                rows.sort_by_key(live_code_row_key);
                let rows: Vec<serde_json::Value> = match under {
                    Some(under) => rows
                        .into_iter()
                        .filter(|row| live_code_row_key(row).0 == under)
                        .collect(),
                    None => {
                        let from = query["from"].trim_start_matches("0x").to_ascii_lowercase();
                        rows.into_iter()
                            .filter(|row| live_code_row_key(row).0 >= from)
                            .take(1)
                            .collect()
                    }
                };
                return ResponseTemplate::new(200)
                    .set_body_json(json!({"rows": rows, "complete": complete}));
            }
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
            let result = match body["method"].as_str().unwrap_or_default() {
                "get_tip_block_number" => json!(format!("0x{LIVE_CODE_TIP:x}")),
                "get_live_cell" => {
                    let tx = body["params"][0]["tx_hash"]
                        .as_str()
                        .unwrap()
                        .to_ascii_lowercase();
                    let index = i64::from_str_radix(
                        body["params"][0]["index"]
                            .as_str()
                            .unwrap()
                            .trim_start_matches("0x"),
                        16,
                    )
                    .unwrap();
                    match self.node.iter().find(|cell| {
                        format!("0x{}", hex::encode([cell.tx; 32])) == tx && cell.index == index
                    }) {
                        Some(cell) if cell.live => json!({
                            "cell": {"output": Self::output(cell), "data": {"content": cell.data}},
                            "status": "live",
                        }),
                        Some(_) => json!({"cell": null, "status": "dead"}),
                        None => json!({"cell": null, "status": "unknown"}),
                    }
                }
                "get_cells" => {
                    let script = &body["params"][0]["script"];
                    let objects: Vec<serde_json::Value> = self
                        .node
                        .iter()
                        .filter(|cell| {
                            cell.listed && &serde_json::to_value(&cell.script).unwrap() == script
                        })
                        .map(|cell| {
                            json!({
                                "output": Self::output(cell),
                                "output_data": cell.data,
                                "out_point": {
                                    "tx_hash": format!("0x{}", hex::encode([cell.tx; 32])),
                                    "index": format!("0x{:x}", cell.index),
                                },
                            })
                        })
                        .collect();
                    json!({"objects": objects, "last_cursor": "0x00"})
                }
                other => panic!("unexpected RPC method {other}"),
            };
            ResponseTemplate::new(200)
                .set_body_json(json!({"jsonrpc": "2.0", "id": 1, "result": result}))
        }
    }

    fn run_live_code_cells_responder(responder: LiveCodeCellsResponder) -> CheckResult {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        runtime.block_on(async {
            Mock::given(wiremock::matchers::any())
                .respond_with(responder)
                .mount(&server)
                .await;
        });
        LiveCodeCellsIndexMatchesChain
            .run(&rpc_ctx(&server), &ProgressReporter::new(None))
            .unwrap()
    }

    /// S43 over `filed`, the default node, the API caught up with it.
    fn run_live_code_cells_check(filed: Vec<serde_json::Value>) -> CheckResult {
        run_live_code_cells_responder(LiveCodeCellsResponder::new(filed))
    }

    /// The entities of a result's stale-row findings.
    fn stale_row_entities(result: &CheckResult) -> Vec<String> {
        result
            .findings
            .iter()
            .filter(|finding| {
                finding
                    .details
                    .iter()
                    .any(|detail| detail.starts_with("a stale row: "))
            })
            .map(|finding| finding.entity.clone())
            .collect()
    }

    /// resync fix round 3, item 2 (logic SHOULD-1): a stale row anywhere in
    /// a sampled type is found, not only the type's first row (the one a
    /// sample reaches): every row of the type is held to the node's live code
    /// cells under it, the converse of a missing row. a3 is consumed.
    #[test]
    fn live_code_cells_check_finds_a_stale_row_after_the_first_of_its_type() {
        let result = run_live_code_cells_check(vec![
            live_code_row(0xa1, 0),
            live_code_row(0xa2, 1),
            live_code_row(0xa3, 0),
        ]);
        assert!(!result.passed(), "{:?}", result.detail);
        assert_eq!(
            stale_row_entities(&result),
            vec![format!(
                "live_code_cells_by_type {} 0x{}:0",
                live_code_type_hash(),
                hex::encode([0xa3; 32])
            )],
            "{:?}",
            result.findings
        );
        assert_eq!(result.findings.len(), 1, "{:?}", result.findings);
    }

    /// A row of `binary_data`'s hash under `type_hash`, at `tx:index`.
    fn live_code_row_of(
        type_hash: &str,
        tx: u8,
        index: i64,
        binary_data: &str,
    ) -> serde_json::Value {
        json!({
            "typeHash": type_hash,
            "txHash": format!("0x{}", hex::encode([tx; 32])),
            "outputIndex": index,
            "binary": format!("0x{}", hex::encode(hash_of(binary_data))),
            "nativeTypeId": false,
            "lockCodeHash": format!("0x{}", "00".repeat(32)),
            "lockHashType": "data",
            "lockArgs": "0x",
        })
    }

    fn script_hash_hex(script: &crate::rpc::Script) -> String {
        format!(
            "0x{}",
            hex::encode(crate::parser::script::ScriptParser::compute_script_hash(
                script
            ))
        )
    }

    /// resync fix round 3, item 2 (tests SHOULD-3): S43 fails on each of its
    /// five stale-row conditions, each row alone in the index, one finding
    /// naming it: its cell consumed; under another type script; under Type
    /// ID; holding another binary; holding data that is not code.
    #[test]
    fn live_code_cells_check_fails_on_each_stale_row_condition() {
        let other_type = crate::rpc::Script {
            args: "0x02".to_string(),
            ..live_code_type()
        };
        let type_id = crate::rpc::Script {
            code_hash: "0x00000000000000000000000000000000000000000000000000545950455f4944"
                .to_string(),
            hash_type: "type".to_string(),
            args: format!("0x{}", "11".repeat(32)),
        };
        let cases = [
            (
                "consumed",
                live_code_row(0xa3, 0),
                None,
                "the node says the cell is \"dead\"",
            ),
            (
                "under another type",
                live_code_row_of(&live_code_type_hash(), 0xa5, 0, LIVE_CODE),
                Some(NodeCell {
                    script: other_type.clone(),
                    ..node_cell(0xa5, 0, LIVE_CODE)
                }),
                "the node's cell is under type",
            ),
            (
                "under Type ID, flagged not Type ID",
                live_code_row_of(&script_hash_hex(&type_id), 0xa6, 0, LIVE_CODE),
                Some(NodeCell {
                    script: type_id.clone(),
                    ..node_cell(0xa6, 0, LIVE_CODE)
                }),
                "the row's Type ID flag is false, and the node's type script is Type ID",
            ),
            (
                "another binary",
                live_code_row_of(&live_code_type_hash(), 0xa7, 0, "0x0200"),
                Some(node_cell(0xa7, 0, LIVE_CODE)),
                "the node's cell data hashes to",
            ),
            (
                "not code",
                live_code_row_of(&live_code_type_hash(), 0xa8, 0, "0x0100"),
                Some(NodeCell {
                    listed: false,
                    ..node_cell(0xa8, 0, "0x0100")
                }),
                "is not code",
            ),
        ];
        for (case, row, cell, reason) in cases {
            let mut responder = LiveCodeCellsResponder::new(vec![row.clone()]);
            responder.node.extend(cell);
            // the stale-row conditions alone: the code index sample, which
            // finds the type's other live code cells missing here, is held
            // by its own tests
            responder.code_index.clear();
            let result = run_live_code_cells_responder(responder);
            assert_eq!(result.findings.len(), 1, "{case}: {:?}", result.findings);
            let finding = &result.findings[0];
            assert!(
                finding.entity.contains(&hex::encode(
                    hex::decode(row["txHash"].as_str().unwrap().trim_start_matches("0x")).unwrap()
                )) && finding.details.iter().any(|detail| {
                    detail.starts_with("a stale row: ") && detail.contains(reason)
                }),
                "{case}: {finding:?}"
            );
        }
    }

    /// resync fix round 3, tests NOTE-5: a finding stands only if the second
    /// read still shows it. A stale row whose consumption the indexer files
    /// in a block the node had first is gone from the second read; a missing
    /// cell the node no longer holds live when read again is no finding.
    #[test]
    fn live_code_cells_check_reports_only_what_its_second_read_still_shows() {
        let result = run_live_code_cells_responder(LiveCodeCellsResponder {
            filed_late: Some(vec![live_code_row(0xa1, 0), live_code_row(0xa2, 1)]),
            ..LiveCodeCellsResponder::new(vec![
                live_code_row(0xa1, 0),
                live_code_row(0xa2, 1),
                live_code_row(0xa3, 0),
            ])
        });
        assert!(
            result.passed(),
            "stale, then consumed: {:?}",
            result.findings
        );

        let mut responder = LiveCodeCellsResponder::new(vec![live_code_row(0xa1, 0)]);
        responder.node[1].live = false;
        let result = run_live_code_cells_responder(responder);
        assert!(
            result.passed(),
            "listed, then consumed: {:?}",
            result.findings
        );
    }

    /// resync fix round 3, tests NOTE-5: the sampler reads the first row at
    /// or after each random key, wrapping to the index's first row past its
    /// last: one type whose hash is low (nearly every key falls past it) is
    /// sampled through the wrap, held to the node and compared.
    #[test]
    fn live_code_cells_check_samples_through_the_wrap_to_the_first_row() {
        let low = (0u8..=255)
            .map(|arg| crate::rpc::Script {
                args: format!("0x{arg:02x}"),
                ..live_code_type()
            })
            .find(|script| {
                crate::parser::script::ScriptParser::compute_script_hash(script)[0] < 0x08
            })
            .expect("a type script whose hash begins below 0x08");
        let mut responder = LiveCodeCellsResponder::new(vec![live_code_row_of(
            &script_hash_hex(&low),
            0xb1,
            0,
            LIVE_CODE,
        )]);
        responder.node = vec![NodeCell {
            script: low,
            ..node_cell(0xb1, 0, LIVE_CODE)
        }];
        let result = run_live_code_cells_responder(responder);
        assert!(result.passed(), "{:?}", result.findings);
        let detail = result.detail.unwrap_or_default();
        assert!(
            detail.starts_with("1 sampled rows held to the node; the code cells of 1 type(s)"),
            "{detail}"
        );
    }

    /// resync fix round 4 (the third read's NOTE-3): two stale rows of one
    /// type whose second read holds more rows than one answer are named as
    /// not compared, and the pass detail counts the TYPES compared, one
    /// thing (it subtracted rows from types, and underflowed here).
    #[test]
    fn live_code_cells_check_counts_the_types_compared_and_names_rows_not_compared() {
        let mut responder = LiveCodeCellsResponder {
            filed_late: Some(vec![live_code_row(0xa1, 0), live_code_row(0xa2, 1)]),
            late_complete: false,
            ..LiveCodeCellsResponder::new(vec![
                live_code_row(0xa1, 0),
                live_code_row(0xa2, 1),
                live_code_row(0xa3, 0),
                live_code_row(0xa9, 0),
            ])
        };
        responder.node.push(NodeCell {
            listed: false,
            live: false,
            ..node_cell(0xa9, 0, LIVE_CODE)
        });
        let result = run_live_code_cells_responder(responder);
        assert!(result.passed(), "{:?}", result.findings);
        let detail = result.detail.unwrap_or_default();
        assert!(
            detail.contains("the code cells of 1 type(s) compared both ways")
                && detail.contains(&format!("0x{}:0", hex::encode([0xa3; 32])))
                && detail.contains(&format!("0x{}:0", hex::encode([0xa9; 32]))),
            "{detail}"
        );
    }

    /// resync fix round 4 (the third read's NOTE-4): an indexer that never
    /// reaches the node's tip ends the check with an error naming both
    /// blocks; no finding is confirmed against an index behind the node.
    #[test]
    fn live_code_cells_check_errs_when_the_indexer_never_catches_up() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        runtime.block_on(async {
            Mock::given(wiremock::matchers::any())
                .respond_with(LiveCodeCellsResponder {
                    catch_up: usize::MAX,
                    ..LiveCodeCellsResponder::new(vec![live_code_row(0xa1, 0)])
                })
                .mount(&server)
                .await;
        });
        let error = LiveCodeCellsIndexMatchesChain
            .run(&rpc_ctx(&server), &ProgressReporter::new(None))
            .expect_err("the index never caught up");
        let words = format!("{error:#}");
        assert!(
            words.contains(&format!(
                "the indexer stands at block {} and the node at {LIVE_CODE_TIP}",
                LIVE_CODE_TIP - 1
            )),
            "{words}"
        );
    }

    /// resync fix round 4 (the third read's NOTE-4): a type whose first read
    /// holds more rows than one answer is named as not compared, never held
    /// to the node's list (it would read its unlisted rows as missing).
    #[test]
    fn live_code_cells_check_names_a_type_with_more_rows_than_an_answer_as_not_compared() {
        let result = run_live_code_cells_responder(LiveCodeCellsResponder {
            early_complete: false,
            ..LiveCodeCellsResponder::new(vec![live_code_row(0xa1, 0)])
        });
        assert!(result.passed(), "{:?}", result.findings);
        let detail = result.detail.unwrap_or_default();
        assert!(
            detail.contains("the code cells of 0 type(s) compared both ways")
                && detail.contains(&format!(
                    "{} (more rows than one answer holds)",
                    live_code_type_hash()
                )),
            "{detail}"
        );
    }

    /// resync fix round 3, item 2 (logic N-6): a code cell the node holds in
    /// a block the indexer has not reached yet is no missing row. The second
    /// read is taken once the API's synced block has reached the node's tip,
    /// and the indexer has filed the cell by then.
    #[test]
    fn live_code_cells_check_takes_its_second_read_once_the_indexer_has_caught_up() {
        let result = run_live_code_cells_responder(LiveCodeCellsResponder {
            filed_late: Some(vec![live_code_row(0xa1, 0), live_code_row(0xa2, 1)]),
            catch_up: 3,
            ..LiveCodeCellsResponder::new(vec![live_code_row(0xa1, 0)])
        });
        assert!(result.passed(), "{:?}", result.findings);
    }

    /// The index holds exactly the node's live code cells under the type (a
    /// non-code cell under it is no row): the check passes.
    /// The consensus Type ID script of S43's Type ID tests.
    fn s43_type_id_script() -> crate::rpc::Script {
        crate::rpc::Script {
            code_hash: "0x00000000000000000000000000000000000000000000000000545950455f4944"
                .to_string(),
            hash_type: "type".to_string(),
            args: format!("0x{}", "11".repeat(32)),
        }
    }

    /// The Type ID code cell's data: another binary than `LIVE_CODE`.
    const TYPE_ID_CODE: &str = "0x7f454c4602010101";

    /// A live code cell row under the Type ID script, flagged Type ID.
    fn type_id_code_row(tx: u8) -> serde_json::Value {
        let mut row =
            live_code_row_of(&script_hash_hex(&s43_type_id_script()), tx, 0, TYPE_ID_CODE);
        row["nativeTypeId"] = json!(true);
        row
    }

    /// The Type ID code cell at `tx`:0, as the node holds it.
    fn type_id_node_cell(tx: u8) -> NodeCell {
        NodeCell {
            script: s43_type_id_script(),
            ..node_cell(tx, 0, TYPE_ID_CODE)
        }
    }

    /// The stale-row findings' details of a result.
    fn stale_details(result: &CheckResult) -> Vec<String> {
        result
            .findings
            .iter()
            .flat_map(|finding| finding.details.iter().cloned())
            .filter(|detail| detail.starts_with("a stale row: "))
            .collect()
    }

    /// Lane "scripts list": a live Type ID code cell's row (flag 1, its
    /// lock, its binary) that matches the node passes, held both ways.
    #[test]
    fn live_code_cells_check_passes_on_a_type_id_row_that_matches_the_node() {
        let mut responder = LiveCodeCellsResponder::new(vec![
            live_code_row(0xa1, 0),
            live_code_row(0xa2, 1),
            type_id_code_row(0xb1),
        ]);
        responder.node.push(type_id_node_cell(0xb1));
        responder
            .code_index
            .push(code_index_row(0xb1, 0, TYPE_ID_CODE));
        let result = run_live_code_cells_responder(responder);
        assert!(result.passed(), "{:?}", result.findings);
    }

    /// Lane "scripts list": a row whose lock is not the node's cell's lock is
    /// a stale row, named.
    #[test]
    fn live_code_cells_check_fails_on_a_wrong_lock() {
        let mut wrong = live_code_row(0xa1, 0);
        wrong["lockArgs"] = json!("0x01");
        let result = run_live_code_cells_check(vec![wrong, live_code_row(0xa2, 1)]);
        assert!(!result.passed(), "{:?}", result.detail);
        let details = stale_details(&result);
        assert!(
            details.len() == 1 && details[0].contains("the node's cell is locked by"),
            "{:?}",
            result.findings
        );
    }

    /// Lane "scripts list": a row whose Type ID flag is not what the node's
    /// type script is: a stale row, named.
    #[test]
    fn live_code_cells_check_fails_on_a_wrong_type_id_flag() {
        let mut wrong = live_code_row(0xa1, 0);
        wrong["nativeTypeId"] = json!(true);
        let result = run_live_code_cells_check(vec![wrong, live_code_row(0xa2, 1)]);
        assert!(!result.passed(), "{:?}", result.detail);
        let details = stale_details(&result);
        assert!(
            details.len() == 1 && details[0].contains("Type ID flag"),
            "{:?}",
            result.findings
        );
    }

    /// Lane "scripts list": a live Type ID code cell the node holds and the
    /// index has no row for is found, though its type has no row to sample:
    /// the check samples the code index (every code cell ever created) and
    /// holds each live one the node holds under a type script to the index.
    #[test]
    fn live_code_cells_check_finds_a_missing_type_id_row() {
        let mut responder =
            LiveCodeCellsResponder::new(vec![live_code_row(0xa1, 0), live_code_row(0xa2, 1)]);
        responder.node.push(type_id_node_cell(0xb1));
        responder
            .code_index
            .push(code_index_row(0xb1, 0, TYPE_ID_CODE));
        let result = run_live_code_cells_responder(responder);
        let entities: Vec<&str> = result.findings.iter().map(|f| f.entity.as_str()).collect();
        assert_eq!(
            entities,
            [format!(
                "live code cell 0x{}:0 under {}",
                hex::encode([0xb1; 32]),
                script_hash_hex(&s43_type_id_script())
            )
            .as_str()],
            "{:?}",
            result.findings
        );
    }

    /// Lane "scripts list": a Type ID row whose cell the node says is dead
    /// is a stale row, named.
    #[test]
    fn live_code_cells_check_fails_on_a_stale_type_id_row() {
        let mut responder = LiveCodeCellsResponder::new(vec![type_id_code_row(0xb2)]);
        responder.node.push(NodeCell {
            listed: false,
            live: false,
            ..type_id_node_cell(0xb2)
        });
        let result = run_live_code_cells_responder(responder);
        let details = stale_details(&result);
        assert!(
            details.len() == 1 && details[0].contains("dead"),
            "{:?}",
            result.findings
        );
    }

    /// S44's node block: block 7, stamped `CODE_INDEX_TIME`, a cellbase, then
    /// tx 0xd1 (output 0: `CODE_X`), tx 0xd2 (output 1: `CODE_Y`) and tx 0xd3
    /// (output 0: `CODE_X` again, the binary's second cell in the block).
    const CODE_INDEX_TIME: i64 = 1_700_000_007_000;
    const CODE_X: &str = "0x7f454c460201010a";
    const CODE_Y: &str = "0x7f454c460201010b";

    fn code_index_block() -> serde_json::Value {
        let tx = |hash: u8, data: Vec<&str>| {
            json!({
                "hash": format!("0x{}", hex::encode([hash; 32])),
                "outputs": data.iter().map(|_| json!({"capacity": "0x1", "lock": genesis_lock()})).collect::<Vec<_>>(),
                "outputs_data": data,
            })
        };
        json!({
            "header": {"number": "0x7", "timestamp": format!("0x{CODE_INDEX_TIME:x}")},
            "transactions": [
                tx(0xc7, vec!["0x"]),
                tx(0xd1, vec![CODE_X]),
                tx(0xd2, vec!["0x", CODE_Y]),
                tx(0xd3, vec![CODE_X]),
            ],
        })
    }

    /// A code index row as the API exports it.
    fn code_row(
        data: &str,
        tx: u8,
        index: i64,
        tx_index: i64,
        timestamp_ms: i64,
    ) -> serde_json::Value {
        json!({
            "dataHash": format!("0x{}", hex::encode(hash_of(data))),
            "blockNumber": 7,
            "txHash": format!("0x{}", hex::encode([tx; 32])),
            "outputIndex": index,
            "txIndex": tx_index,
            "timestampMs": timestamp_ms,
            "liveMarker": true,
            "consumedMarker": false,
        })
    }

    /// `row` as the export states it when its out point has neither a live
    /// nor a consumed marker: a row that names no cell (lane "scripts list",
    /// round 4).
    fn naming_no_cell(mut row: serde_json::Value) -> serde_json::Value {
        row["liveMarker"] = json!(false);
        row["consumedMarker"] = json!(false);
        row
    }

    /// The API (the code index `rows`, synced to the node) and the node
    /// (block 7) of S44's tests.
    struct CodeIndexResponder {
        rows: Vec<serde_json::Value>,
        /// The rows once the API's synced block has been read (the indexer
        /// caught up): `rows` when `None`.
        rows_late: Option<Vec<serde_json::Value>>,
        caught_up: std::sync::atomic::AtomicBool,
        /// The API's synced block (the node's tip is 10).
        synced_block: i64,
    }

    impl CodeIndexResponder {
        /// The index `rows` (then `rows_late`), synced to the node's tip.
        fn new(rows: Vec<serde_json::Value>, rows_late: Option<Vec<serde_json::Value>>) -> Self {
            Self {
                rows,
                rows_late,
                caught_up: std::sync::atomic::AtomicBool::new(false),
                synced_block: 10,
            }
        }
    }

    impl Respond for CodeIndexResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            if request.url.path() == "/api/v1/statistics/network" {
                self.caught_up
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                return ResponseTemplate::new(200)
                    .set_body_json(network_stats_body(self.synced_block));
            }
            if request.url.path() == "/api/v1/verify/code-cells" {
                let query: HashMap<String, String> = request
                    .url
                    .query_pairs()
                    .map(|(key, value)| (key.into_owned(), value.into_owned()))
                    .collect();
                let rows = match &self.rows_late {
                    Some(late) if self.caught_up.load(std::sync::atomic::Ordering::SeqCst) => late,
                    _ => &self.rows,
                };
                return ResponseTemplate::new(200).set_body_json(code_index_answer(rows, &query));
            }
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
            let result = match body["method"].as_str().unwrap_or_default() {
                "get_tip_block_number" => json!("0xa"),
                "get_block_by_number" => {
                    if body["params"][0] == "0x7" {
                        code_index_block()
                    } else {
                        serde_json::Value::Null
                    }
                }
                other => panic!("unexpected RPC method {other}"),
            };
            ResponseTemplate::new(200)
                .set_body_json(json!({"jsonrpc": "2.0", "id": 1, "result": result}))
        }
    }

    fn run_code_index_check(rows: Vec<serde_json::Value>) -> CheckResult {
        run_code_index_check_through(rows, None)
    }

    /// S44 over `rows`, and `rows_late` once the indexer has caught up.
    fn run_code_index_check_through(
        rows: Vec<serde_json::Value>,
        rows_late: Option<Vec<serde_json::Value>>,
    ) -> CheckResult {
        run_code_index_check_sampling(rows, rows_late, None)
    }

    /// [`run_code_index_check_through`] with `--sample-count` `samples` (the
    /// mock context's when `None`).
    fn run_code_index_check_sampling(
        rows: Vec<serde_json::Value>,
        rows_late: Option<Vec<serde_json::Value>>,
        samples: Option<usize>,
    ) -> CheckResult {
        run_code_index_responder(CodeIndexResponder::new(rows, rows_late), samples).unwrap()
    }

    /// S44 against `responder` with `--sample-count` `samples` (the mock
    /// context's when `None`): the check's own outcome, an error included.
    fn run_code_index_responder(
        responder: CodeIndexResponder,
        samples: Option<usize>,
    ) -> anyhow::Result<CheckResult> {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        runtime.block_on(async {
            Mock::given(wiremock::matchers::any())
                .respond_with(responder)
                .mount(&server)
                .await;
        });
        let ctx = rpc_ctx(&server);
        let ctx = CheckContext {
            sample_count: samples.unwrap_or(ctx.sample_count),
            ..ctx
        };
        CodeIndexValuesMatchChain.run(&ctx, &ProgressReporter::new(None))
    }

    /// The one finding of `result`, whose details name `reason`.
    fn assert_one_code_index_finding(result: &CheckResult, tx: u8, reason: &str) {
        assert!(!result.passed(), "{:?}", result.detail);
        assert_eq!(result.findings.len(), 1, "{:?}", result.findings);
        let finding = &result.findings[0];
        assert!(
            finding.entity.contains(&hex::encode([tx; 32]))
                && finding.details.iter().any(|detail| detail.contains(reason)),
            "{reason}: {finding:?}"
        );
    }

    /// Lane "scripts list", round 2, (a): a live Type ID code cell that is the
    /// SECOND cell to carry its binary (the first consumed) and whose type
    /// has no row is found: the code index arm draws its sample from every
    /// row of the index, not only the first row of a binary.
    #[test]
    fn live_code_cells_check_finds_a_missing_row_of_a_binarys_second_cell() {
        let mut responder =
            LiveCodeCellsResponder::new(vec![live_code_row(0xa1, 0), live_code_row(0xa2, 1)]);
        // C (0xb1:0) carried the binary first and is consumed; C' (0xb3:0)
        // carries it now under the same Type ID script, with no row.
        responder.node.push(NodeCell {
            listed: false,
            live: false,
            ..type_id_node_cell(0xb1)
        });
        responder.node.push(type_id_node_cell(0xb3));
        responder
            .code_index
            .push(code_index_row(0xb1, 0, TYPE_ID_CODE));
        responder
            .code_index
            .push(code_index_row(0xb3, 0, TYPE_ID_CODE));
        let result = run_live_code_cells_responder(responder);
        let entities: Vec<&str> = result.findings.iter().map(|f| f.entity.as_str()).collect();
        assert_eq!(
            entities,
            [format!(
                "live code cell 0x{}:0 under {}",
                hex::encode([0xb3; 32]),
                script_hash_hex(&s43_type_id_script())
            )
            .as_str()],
            "{:?}",
            result.findings
        );
    }

    /// Lane "scripts list", round 2, (b): a wrong transaction index on a row
    /// that is not the first of its binary by key (two rows of one binary in
    /// one block, the later key's wrong) is found: S44 draws its sample from
    /// every row of the index.
    #[test]
    fn code_index_check_finds_a_wrong_transaction_index_on_a_binarys_second_row() {
        let result = run_code_index_check(vec![
            code_row(CODE_X, 0xd1, 0, 1, CODE_INDEX_TIME),
            code_row(CODE_X, 0xd3, 0, 2, CODE_INDEX_TIME),
        ]);
        assert_one_code_index_finding(&result, 0xd3, "transaction index 2");
    }

    /// Lane "scripts list", round 3, B: a row naming an output its
    /// transaction does not have is a finding (the request-time refusal
    /// "output … is outside canonical output count …" is S44's alone since
    /// round 2).
    #[test]
    fn code_index_check_finds_a_row_naming_an_output_its_transaction_lacks() {
        let result = run_code_index_check(vec![code_row(CODE_X, 0xd1, 5, 1, CODE_INDEX_TIME)]);
        assert_one_code_index_finding(&result, 0xd1, "the transaction has no output 5");
    }

    /// Round 3, B: a row at a block the node does not have is a finding.
    #[test]
    fn code_index_check_finds_a_row_at_a_block_the_node_lacks() {
        let mut row = code_row(CODE_X, 0xd1, 0, 1, CODE_INDEX_TIME);
        row["blockNumber"] = json!(9);
        let result = run_code_index_check(vec![row]);
        assert_one_code_index_finding(&result, 0xd1, "the node has no block 9");
    }

    /// Round 3, B: a row whose cell's data hashes to its binary but is not
    /// code (no code index row names data that is not code) is a finding.
    #[test]
    fn code_index_check_finds_a_row_whose_cell_is_not_code() {
        // tx 0xd2's output 0 holds empty data: the row names its hash
        let result = run_code_index_check(vec![code_row("0x", 0xd2, 0, 2, CODE_INDEX_TIME)]);
        assert_one_code_index_finding(&result, 0xd2, "is not code");
    }

    /// Round 3, B: a candidate the second walk no longer holds as it was is
    /// no finding: the indexer, caught up with the node, filed the row anew
    /// (its time changed) or holds it no more (a block the node replaced).
    #[test]
    fn code_index_check_drops_a_candidate_the_second_walk_no_longer_holds() {
        for rows_late in [vec![code_row(CODE_X, 0xd1, 0, 1, CODE_INDEX_TIME)], vec![]] {
            let result = run_code_index_check_through(
                vec![code_row(CODE_X, 0xd1, 0, 1, CODE_INDEX_TIME + 1)],
                Some(rows_late),
            );
            assert!(result.passed(), "{:?}", result.findings);
            assert_eq!(result.items_checked, 1);
        }
        // the same candidate, still filed at the second walk, stands
        let result = run_code_index_check_through(
            vec![code_row(CODE_X, 0xd1, 0, 1, CODE_INDEX_TIME + 1)],
            Some(vec![code_row(CODE_X, 0xd1, 0, 1, CODE_INDEX_TIME + 1)]),
        );
        assert_one_code_index_finding(&result, 0xd1, "the row's timestamp");
    }

    /// Lane "scripts list", round 4, 1: every code index row names a cell
    /// (a live or a consumed marker at its out point) on a store whose bulk
    /// build has finalized; the API skips a row that names none (the bulk
    /// window's state), so verify holds it. The walk reads every row's
    /// markers, so every row is held, not only the sample: with a sample of
    /// one, both rows that name no cell are findings, each naming the row.
    #[test]
    fn code_index_check_finds_every_row_that_names_no_cell_in_the_whole_index() {
        let result = run_code_index_check_sampling(
            vec![
                code_row(CODE_X, 0xd1, 0, 1, CODE_INDEX_TIME),
                naming_no_cell(code_row(CODE_Y, 0xd2, 1, 2, CODE_INDEX_TIME)),
                naming_no_cell(code_row(CODE_X, 0xd3, 0, 3, CODE_INDEX_TIME)),
            ],
            None,
            Some(1),
        );
        assert!(!result.passed(), "{:?}", result.detail);
        assert_eq!(result.items_checked, 1, "one row held to the node");
        assert_eq!(result.findings.len(), 2, "{:?}", result.findings);
        for tx in [0xd2u8, 0xd3] {
            assert!(
                result.findings.iter().any(|finding| {
                    finding.entity.contains(&hex::encode([tx; 32]))
                        && finding
                            .details
                            .iter()
                            .any(|detail| detail.contains("names no cell"))
                }),
                "{tx:#x}: {:?}",
                result.findings
            );
        }
    }

    /// Round 4, 1: a row that names no cell at the first walk and whose cell
    /// has its marker at the second (a bulk build that finalized, the
    /// indexer caught up) is no finding, live or consumed; one that still
    /// names none stands.
    #[test]
    fn code_index_check_drops_a_row_whose_cell_gains_its_marker_before_the_second_walk() {
        let mut consumed = code_row(CODE_X, 0xd1, 0, 1, CODE_INDEX_TIME);
        consumed["liveMarker"] = json!(false);
        consumed["consumedMarker"] = json!(true);
        for late in [code_row(CODE_X, 0xd1, 0, 1, CODE_INDEX_TIME), consumed] {
            let result = run_code_index_check_through(
                vec![naming_no_cell(code_row(
                    CODE_X,
                    0xd1,
                    0,
                    1,
                    CODE_INDEX_TIME,
                ))],
                Some(vec![late]),
            );
            assert!(result.passed(), "{:?}", result.findings);
        }
        let still = naming_no_cell(code_row(CODE_X, 0xd1, 0, 1, CODE_INDEX_TIME));
        let result = run_code_index_check_through(vec![still.clone()], Some(vec![still]));
        assert_one_code_index_finding(&result, 0xd1, "names no cell");
    }

    /// Lane "scripts list", round 5, 1: rows that name no cell while the
    /// API's synced block stays behind the node's tip for the whole wait (a
    /// verify run during a bulk build, which writes the synced block only at
    /// finalize, after the live markers) end the check in the wait's error
    /// naming both blocks: no finding, no pass. A candidate that only names
    /// no cell goes through the wait as a node reason does; the rows here are
    /// right at the node, so naming no cell is their only reason.
    #[test]
    fn code_index_check_errs_on_rows_naming_no_cell_while_the_indexer_is_behind_the_node() {
        let outcome = run_code_index_responder(
            CodeIndexResponder {
                synced_block: 9,
                ..CodeIndexResponder::new(
                    vec![
                        naming_no_cell(code_row(CODE_X, 0xd1, 0, 1, CODE_INDEX_TIME)),
                        naming_no_cell(code_row(CODE_Y, 0xd2, 1, 2, CODE_INDEX_TIME)),
                    ],
                    None,
                )
            },
            None,
        );
        let words = match outcome {
            Ok(result) => panic!(
                "the bulk window was judged: passed={}, findings={:?}",
                result.passed(),
                result.findings
            ),
            Err(error) => format!("{error:#}"),
        };
        assert!(
            words.contains("the indexer stands at block 9 and the node at 10"),
            "{words}"
        );
    }

    /// Round 5, 2: a node reason survives its cell's markers changing
    /// between the walks ("markers aside", `filed_as`): a row that states a
    /// wrong transaction index, its cell live at the first walk and consumed
    /// at the second (the live marker gone, the consumed one there), is
    /// still a finding.
    #[test]
    fn code_index_check_keeps_a_wrong_place_whose_cell_is_consumed_between_the_walks() {
        // 0xd1 is transaction 1 of block 7; the row states 2
        let live = code_row(CODE_X, 0xd1, 0, 2, CODE_INDEX_TIME);
        let mut consumed = live.clone();
        consumed["liveMarker"] = json!(false);
        consumed["consumedMarker"] = json!(true);
        let result = run_code_index_check_through(vec![live], Some(vec![consumed]));
        assert_one_code_index_finding(&result, 0xd1, "the row states transaction index 2");
        assert!(
            !result.findings[0]
                .details
                .iter()
                .any(|detail| detail.contains("names no cell")),
            "{:?}",
            result.findings
        );
    }

    /// Lane "scripts list", S44: rows that state the place and time the
    /// chain states, over cells that carry their binary, pass.
    #[test]
    fn code_index_check_passes_on_rows_that_match_the_chain() {
        let result = run_code_index_check(vec![
            code_row(CODE_X, 0xd1, 0, 1, CODE_INDEX_TIME),
            code_row(CODE_Y, 0xd2, 1, 2, CODE_INDEX_TIME),
            code_row(CODE_X, 0xd3, 0, 3, CODE_INDEX_TIME),
        ]);
        assert!(result.passed(), "{:?}", result.findings);
        // round 2: every row when the index holds no more than the sample,
        // their one block read once
        assert_eq!(
            result.detail.as_deref(),
            Some(
                "3 of 3 code index rows held to their blocks at the node, 1 block(s) read; every \
                 row names a cell"
            )
        );
    }

    /// Lane "scripts list", round 2: the walk reads the whole code index by
    /// key, page after page, each row exactly once in key order; the sample
    /// is drawn uniformly from all rows (every row when there are no more),
    /// so a row that is not the first of its binary can be drawn.
    #[test]
    fn the_code_index_walk_reads_every_row_once_and_the_sample_draws_from_all() {
        // 130 rows of one binary: three answers of 64
        let rows: Vec<serde_json::Value> = (0..130u8)
            .map(|n| code_row(CODE_X, n, i64::from(n % 3), 1, CODE_INDEX_TIME))
            .collect();
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        let requests = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        runtime.block_on(async {
            let rows = rows.clone();
            let requests = requests.clone();
            Mock::given(wiremock::matchers::any())
                .respond_with(move |request: &Request| {
                    requests.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let query: HashMap<String, String> = request
                        .url
                        .query_pairs()
                        .map(|(key, value)| (key.into_owned(), value.into_owned()))
                        .collect();
                    ResponseTemplate::new(200).set_body_json(code_index_answer(&rows, &query))
                })
                .mount(&server)
                .await;
        });
        let walked = walk_code_index(&mock_ctx(&server)).unwrap();
        assert_eq!(requests.load(std::sync::atomic::Ordering::SeqCst), 3);
        let keys: Vec<String> = walked.iter().map(|row| row.key_hex().unwrap()).collect();
        let mut sorted = keys.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(keys, sorted, "each row once, in key order");
        assert_eq!(keys.len(), 130);

        let every = uniform_sample(&walked, 1000, 42);
        assert_eq!(every.len(), 130, "every row when the index holds no more");
        let some = uniform_sample(&walked, 10, 42);
        assert_eq!(some.len(), 10);
        assert_eq!(
            some,
            uniform_sample(&walked, 10, 42),
            "the run's seed decides"
        );
        assert!(
            some.iter().any(|row| row.key_hex().unwrap() != keys[0]),
            "a row that is not the binary's first is drawn"
        );
    }

    /// S44: a row stating another transaction index than the transaction's
    /// place in its block is a finding naming both.
    #[test]
    fn code_index_check_finds_a_row_with_another_transaction_index() {
        let result = run_code_index_check(vec![code_row(CODE_Y, 0xd2, 1, 1, CODE_INDEX_TIME)]);
        assert_one_code_index_finding(&result, 0xd2, "transaction index 1");
    }

    /// S44: a row stating another time than its block's is a finding naming
    /// both.
    #[test]
    fn code_index_check_finds_a_row_with_another_block_time() {
        let result = run_code_index_check(vec![code_row(CODE_X, 0xd1, 0, 1, CODE_INDEX_TIME + 1)]);
        assert_one_code_index_finding(&result, 0xd1, "timestamp");
    }

    /// S44: a row whose cell carries another binary than its key's is a
    /// finding (the check the script list made on every request until lane
    /// "scripts list").
    #[test]
    fn code_index_check_finds_a_row_whose_cell_carries_another_binary() {
        let result = run_code_index_check(vec![code_row(CODE_Y, 0xd1, 0, 1, CODE_INDEX_TIME)]);
        assert_one_code_index_finding(&result, 0xd1, "data hashes to");
    }

    /// S44: a row naming a transaction its block does not hold is a finding.
    #[test]
    fn code_index_check_finds_a_row_whose_transaction_is_not_in_its_block() {
        let result = run_code_index_check(vec![code_row(CODE_X, 0xd9, 0, 1, CODE_INDEX_TIME)]);
        assert_one_code_index_finding(&result, 0xd9, "holds no transaction");
    }

    #[test]
    fn live_code_cells_check_passes_on_an_index_that_matches_the_node() {
        let result =
            run_live_code_cells_check(vec![live_code_row(0xa1, 0), live_code_row(0xa2, 1)]);
        assert!(result.passed(), "{:?}", result.findings);
    }

    /// A live code cell the node lists under the type has no row: a finding
    /// naming it.
    #[test]
    fn live_code_cells_check_fails_on_a_missing_row() {
        let result = run_live_code_cells_check(vec![live_code_row(0xa1, 0)]);
        assert!(!result.passed());
        let entities: Vec<&str> = result.findings.iter().map(|f| f.entity.as_str()).collect();
        assert_eq!(
            entities,
            [format!(
                "live code cell 0x{}:1 under {}",
                hex::encode([0xa2; 32]),
                live_code_type_hash()
            )
            .as_str()],
            "{:?}",
            result.findings
        );
    }

    /// A row whose cell the node says is dead: a stale row, named.
    #[test]
    fn live_code_cells_check_fails_on_a_stale_row() {
        let result = run_live_code_cells_check(vec![
            live_code_row(0xa3, 0),
            live_code_row(0xa1, 0),
            live_code_row(0xa2, 1),
        ]);
        assert!(!result.passed());
        assert!(
            result
                .findings
                .iter()
                .any(|finding| finding.entity.contains(&hex::encode([0xa3; 32]))
                    && finding
                        .details
                        .iter()
                        .any(|detail| detail.contains("stale row"))),
            "{:?}",
            result.findings
        );
    }

    #[test]
    fn data_hash_index_check_passes_when_exactly_the_code_cells_are_filed() {
        let result = run_data_hash_check(rows(vec![]), [true, false, false, false]);
        assert!(result.passed(), "{:?}", result.findings);
        assert!(
            result
                .detail
                .as_deref()
                .unwrap_or_default()
                .contains("(1 code cells)"),
            "{:?}",
            result.detail
        );
    }

    #[test]
    fn data_hash_index_check_requires_the_node() {
        assert!(DataHashIndexFilesOnlyCodeCells.requires_rpc());
    }

    /// The bulk build used to file every empty-data cell under the hash of
    /// empty data; such a store must fail, naming the cells.
    #[test]
    fn data_hash_index_check_fails_naming_empty_data_cells_it_filed() {
        let empty = json!({
            "dataHash": "0x",
            "rows": [{"txHash": "0xc0c0", "outputIndex": 0, "createdAtBlock": 100, "live": true, "dataSize": 0}],
            "complete": false,
        });
        let result = run_data_hash_check(empty, [true, false, false, false]);
        assert!(!result.passed());
        let details = result.findings[0].details.join("\n");
        assert!(
            details.contains("0xc0c0:0 filed at block 100 (live, data_size 0)")
                && details.contains("more rows follow"),
            "{details}"
        );
    }

    /// C-2: a code cell (a binary) without its row fails.
    #[test]
    fn data_hash_index_check_fails_on_a_code_cell_without_a_row() {
        let result = run_data_hash_check(rows(vec![]), [false, false, false, false]);
        assert!(!result.passed());
        assert_eq!(result.findings.len(), 1, "{:?}", result.findings);
        assert_eq!(
            result.findings[0].entity,
            format!("genesis code cell {GENESIS_CELLBASE}:1")
        );
    }

    /// C-2: a cell with data that is not code — a Type ID cell holding state
    /// (finding 7: code is ELF data only), a plain data cell, a dep group —
    /// must have no row (the old predicate filed every data cell).
    #[test]
    fn data_hash_index_check_fails_on_a_filed_cell_that_is_not_code() {
        let result = run_data_hash_check(rows(vec![]), [true, true, true, true]);
        assert!(!result.passed());
        let entities: Vec<&str> = result
            .findings
            .iter()
            .map(|finding| finding.entity.as_str())
            .collect();
        assert_eq!(
            entities,
            vec![
                format!("genesis non-code cell {GENESIS_CELLBASE}:2").as_str(),
                format!("genesis non-code cell {GENESIS_CELLBASE}:3").as_str(),
                format!("genesis non-code cell {GENESIS_DEP_GROUP_TX}:0").as_str(),
            ]
        );
    }

    /// The upper bound exists to catch unit regressions. Without it the check
    /// accepted any finite positive number. Re-pinned for lane D1's third round:
    /// the route sends whole ms, so 8,000 s is "8000000", and a rounded second
    /// ("8.00") is no whole ms at all.
    #[test]
    fn average_block_time_rejects_a_value_off_its_unit() {
        for value in ["8000000", "8.00"] {
            let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
            let server = runtime.block_on(MockServer::start());
            runtime.block_on(async {
                Mock::given(method("GET"))
                    .and(path("/api/v1/charts/average-block-time"))
                    .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                        "data": [{ "date": "20260720", "value": value }]
                    })))
                    .mount(&server)
                    .await;
            });

            let result = ChartAverageBlockTimeSane
                .run(&mock_ctx(&server), &ProgressReporter::new(None))
                .unwrap();
            assert!(!result.passed(), "{value} must fail the sanity bound");
        }
    }

    #[test]
    fn cell_count_consistency_allows_live_decline_when_chain_totals_grow() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/charts/cell-count"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "data": [
                        { "date": "20260720", "values": { "liveCells": "100", "deadCells": "50" } },
                        { "date": "20260721", "values": { "liveCells": "90", "deadCells": "70" } }
                    ]
                })))
                .mount(&server)
                .await;
        });

        let result = ChartCellCountConsistency
            .run(&mock_ctx(&server), &ProgressReporter::new(None))
            .unwrap();
        assert!(result.passed(), "findings: {:?}", result.findings);
    }

    #[test]
    fn cell_count_consistency_rejects_cumulative_regression() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/charts/cell-count"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "data": [
                        { "date": "20260720", "values": { "liveCells": "100", "deadCells": "50" } },
                        { "date": "20260721", "values": { "liveCells": "90", "deadCells": "49" } }
                    ]
                })))
                .mount(&server)
                .await;
        });

        let result = ChartCellCountConsistency
            .run(&mock_ctx(&server), &ProgressReporter::new(None))
            .unwrap();
        assert!(!result.passed());
        assert!(result.findings.iter().any(|finding| finding
            .details
            .iter()
            .any(|detail| detail.contains("cumulative deadCells decreased"))));
        assert!(result.findings.iter().any(|finding| finding
            .details
            .iter()
            .any(|detail| detail.contains("cumulative outputs (live+dead) decreased"))));
    }

    fn mock_ctx(server: &MockServer) -> CheckContext {
        CheckContext {
            network: ckbadger_common::hardfork::NETWORK_MAINNET,
            api_url: format!("{}/api/v1", server.uri()),
            rpc_url: None,
            explorer_url: None,
            http: reqwest::blocking::Client::new(),
            sample_count: 10,
            seed: 42,
            tolerance: 0.001,
            cache_dir: None,
            entities: Vec::new(),
            verify_source_path: None,
            evidence_dir: None,
            entity_budget: Default::default(),
            source_profile: std::sync::Mutex::new(None),
        }
    }

    fn asset_contract_object() -> serde_json::Value {
        json!({
            "id": "0x1234", "assetType": "object", "standard": "m-nft",
            "holdersCount": 0, "totalSupply": "7", "liveCount": 0,
            "activitiesCount": 19
        })
    }

    fn mount_asset_contract(
        runtime: &tokio::runtime::Runtime,
        server: &MockServer,
        object: serde_json::Value,
        items_total: i64,
        holders_total: i64,
    ) {
        // The list snapshot and every live read stand at one block, so a count
        // difference in this fixture is the index's.
        mount_view_anchor(runtime, server, 1);
        runtime.block_on(async {
            for (asset_type, data) in [("token", json!([])), ("object", json!([object]))] {
                Mock::given(method("GET"))
                    .and(path("/api/v1/assets"))
                    .and(query_param("type", asset_type))
                    .respond_with(
                        ResponseTemplate::new(200).set_body_json(list_snapshot_json(data, Some(1))),
                    )
                    .mount(server)
                    .await;
            }
            for (endpoint, response) in [
                (
                    "/api/v1/assets/objects/0x1234",
                    json!({
                        "collectionId": "0x1234", "totalCount": 7,
                        "liveCount": 0, "holdersCount": 0, "activitiesCount": 19
                    }),
                ),
                (
                    "/api/v1/assets/objects/0x1234/items",
                    json!({
                        "data": [], "total": items_total, "nextCursor": null
                    }),
                ),
                (
                    "/api/v1/assets/objects/0x1234/holders",
                    json!({
                        "data": [], "total": holders_total, "nextCursor": null
                    }),
                ),
            ] {
                Mock::given(method("GET"))
                    .and(path(endpoint))
                    .respond_with(ResponseTemplate::new(200).set_body_json(response))
                    .mount(server)
                    .await;
            }
        });
    }

    #[test]
    fn asset_contract_object_counts_use_total_supply_and_live_count() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let server = runtime.block_on(MockServer::start());
        mount_asset_contract(&runtime, &server, asset_contract_object(), 7, 0);
        let ctx = mock_ctx(&server);
        let progress = ProgressReporter::new(None);
        let result = ObjectAssetCollectionConsistency
            .run(&ctx, &progress)
            .unwrap();
        assert!(result.passed(), "{:?}", result.findings);
        assert_eq!(result.items_checked, 1);
        let result = AssetTopHoldersAddressConsistency
            .run(&ctx, &progress)
            .unwrap();
        assert!(result.passed(), "{:?}", result.findings);
        assert_eq!(result.items_checked, 0);
    }

    #[test]
    fn asset_contract_object_count_mismatches_are_failures() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let server = runtime.block_on(MockServer::start());
        let mut object = asset_contract_object();
        object["totalSupply"] = json!("9");
        object["liveCount"] = json!(2);
        mount_asset_contract(&runtime, &server, object, 6, 0);
        let result = ObjectAssetCollectionConsistency
            .run(&mock_ctx(&server), &ProgressReporter::new(None))
            .unwrap();
        assert!(!result.passed());
        assert_eq!(result.items_checked, 1);
        for expected in [
            "detail totalCount=7 != list totalSupply=9",
            "detail liveCount=0 != list liveCount=2",
            "items total=6 != detail totalCount=7",
        ] {
            assert!(
                result
                    .findings
                    .iter()
                    .flat_map(|finding| &finding.details)
                    .any(|detail| detail == expected),
                "missing {expected}: {:?}",
                result.findings
            );
        }
    }

    #[test]
    fn asset_contract_required_object_counts_reject_missing_and_malformed_values() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        for (field, value, expected_error) in [
            ("totalSupply", None, "totalSupply"),
            ("totalSupply", Some(json!(null)), "invalid type"),
            ("totalSupply", Some(json!(7)), "invalid type"),
            ("totalSupply", Some(json!("-1")), "totalSupply"),
            ("totalSupply", Some(json!("7.5")), "totalSupply"),
            (
                "totalSupply",
                Some(json!("9223372036854775808")),
                "totalSupply",
            ),
            ("liveCount", None, "liveCount"),
            ("liveCount", Some(json!(null)), "invalid type"),
            ("liveCount", Some(json!("0")), "invalid type"),
            ("liveCount", Some(json!(-1)), "liveCount"),
        ] {
            let server = runtime.block_on(MockServer::start());
            let mut object = asset_contract_object();
            if let Some(value) = value {
                object[field] = value;
            } else {
                object.as_object_mut().unwrap().remove(field);
            }
            mount_asset_contract(&runtime, &server, object, 7, 0);
            let completed = execute_check(
                &ObjectAssetCollectionConsistency,
                &mock_ctx(&server),
                &ProgressReporter::new(None),
            );
            assert_eq!(
                completed.status,
                CheckStatus::Error,
                "{field}: {completed:?}"
            );
            assert!(
                completed
                    .status_reason
                    .as_deref()
                    .unwrap()
                    .contains(expected_error),
                "{completed:?}"
            );
        }
    }

    #[test]
    fn asset_contract_empty_holder_page_does_not_discard_mismatches() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let server = runtime.block_on(MockServer::start());
        let mut object = asset_contract_object();
        object["holdersCount"] = json!(1);
        // Isolate the pre-existing early-Pass bug from the separate old DTO bug:
        // this extra legacy field lets the old consumer reach the result branch.
        object["transfersCount"] = json!(7);
        mount_asset_contract(&runtime, &server, object, 7, 2);
        let result = AssetTopHoldersAddressConsistency
            .run(&mock_ctx(&server), &ProgressReporter::new(None))
            .unwrap();
        assert!(
            !result.passed(),
            "empty holders must not erase count mismatches"
        );
        assert_eq!(result.items_checked, 0);
        for expected in [
            "detail holdersCount=0 != list holdersCount=1",
            "holders total=2 != detail holdersCount=0",
        ] {
            assert!(
                result
                    .findings
                    .iter()
                    .flat_map(|finding| &finding.details)
                    .any(|detail| detail == expected),
                "missing {expected}: {:?}",
                result.findings
            );
        }
    }

    #[test]
    fn asset_contract_object_filter_rejects_identity_rows() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let server = runtime.block_on(MockServer::start());
        let mut object = asset_contract_object();
        object["assetType"] = json!("identity");
        mount_asset_contract(&runtime, &server, object, 7, 0);
        let ctx = mock_ctx(&server);
        let progress = ProgressReporter::new(None);
        for check in [
            &ObjectAssetCollectionConsistency as &dyn Check,
            &AssetTopHoldersAddressConsistency,
        ] {
            let result = check.run(&ctx, &progress).unwrap();
            assert!(!result.passed(), "{}", check.name());
            assert!(
                result
                    .findings
                    .iter()
                    .flat_map(|finding| &finding.details)
                    .any(|detail| detail.contains("unexpected asset type 'identity'")),
                "{:?}",
                result.findings
            );
        }
    }

    const RACE_TOKEN: &str = "0x797bfd0b7b883bc9dba43678e285999507c6d0b971a2740c76623f70636f4080";

    fn anchor_json(block_number: i64) -> serde_json::Value {
        json!({ "blockNumber": block_number, "blockHash": format!("0x{block_number:064x}") })
    }

    /// One answer of the cached `/assets` list: the count it holds and the
    /// block its snapshot was built at (`None`: built across more than one).
    #[derive(Clone, Copy)]
    struct ListSnapshot {
        count: i64,
        anchor: Option<i64>,
    }

    fn list_snapshot_json(rows: serde_json::Value, anchor: Option<i64>) -> serde_json::Value {
        json!({
            "data": rows, "total": rows.as_array().unwrap().len(), "nextCursor": null,
            "anchor": anchor.map(anchor_json)
        })
    }

    /// `/assets?type=<asset_type>` answering `stale` for its first
    /// `stale_reads` reads and `fresh` from then on — the snapshot before and
    /// after the API rebuilt it. `row` builds the one list row from a count.
    fn mount_asset_list_snapshots(
        runtime: &tokio::runtime::Runtime,
        server: &MockServer,
        asset_type: &str,
        row: impl Fn(i64) -> serde_json::Value,
        stale: Option<(ListSnapshot, u64)>,
        fresh: ListSnapshot,
    ) {
        runtime.block_on(async {
            if let Some((stale, stale_reads)) = stale {
                Mock::given(method("GET"))
                    .and(path("/api/v1/assets"))
                    .and(query_param("type", asset_type))
                    .respond_with(
                        ResponseTemplate::new(200).set_body_json(list_snapshot_json(
                            json!([row(stale.count)]),
                            stale.anchor,
                        )),
                    )
                    .up_to_n_times(stale_reads)
                    .with_priority(1)
                    .mount(server)
                    .await;
            }
            Mock::given(method("GET"))
                .and(path("/api/v1/assets"))
                .and(query_param("type", asset_type))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_body_json(list_snapshot_json(json!([row(fresh.count)]), fresh.anchor)),
                )
                .with_priority(2)
                .mount(server)
                .await;
        });
    }

    /// The API's own view: every live read answers at block `view`.
    fn mount_view_anchor(runtime: &tokio::runtime::Runtime, server: &MockServer, view: i64) {
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/assets/summary"))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_body_json(json!({ "anchor": anchor_json(view) })),
                )
                .mount(server)
                .await;
        });
    }

    /// The top token list holds one token; its detail and its holder page
    /// (no holder rows — only the counts are under test) are read live at
    /// block `view`; no object collection exists.
    fn mount_token_count_fixture(
        runtime: &tokio::runtime::Runtime,
        server: &MockServer,
        stale: Option<(ListSnapshot, u64)>,
        fresh: ListSnapshot,
        live_holders: i64,
        view: i64,
    ) {
        mount_asset_list_snapshots(
            runtime,
            server,
            "token",
            |count| {
                json!({
                    "id": RACE_TOKEN, "assetType": "token", "standard": "sudt",
                    "holdersCount": count
                })
            },
            stale,
            fresh,
        );
        mount_view_anchor(runtime, server, view);
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/assets"))
                .and(query_param("type", "object"))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_body_json(list_snapshot_json(json!([]), Some(view))),
                )
                .mount(server)
                .await;
            Mock::given(method("GET"))
                .and(path(format!("/api/v1/tokens/{RACE_TOKEN}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "typeScriptHash": RACE_TOKEN, "holdersCount": live_holders
                })))
                .mount(server)
                .await;
            Mock::given(method("GET"))
                .and(path(format!("/api/v1/tokens/{RACE_TOKEN}/holders")))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "data": [], "total": live_holders, "nextCursor": null,
                    "anchor": anchor_json(view)
                })))
                .mount(server)
                .await;
        });
    }

    fn finding_details(result: &CheckResult) -> Vec<&str> {
        result
            .findings
            .iter()
            .flat_map(|finding| &finding.details)
            .map(String::as_str)
            .collect()
    }

    /// Regression (mainnet 2026-11-15, run 20261115T023435Z-c99ffc6a): block
    /// 21016902 gave USDC its 865th holder 22 s before the check read it.
    /// `/assets` answers from a snapshot the API rebuilds when the tip moves,
    /// so it still held 864 while the detail, read live, held 865 — two reads
    /// of two blocks, reported as `detail holdersCount=865 != list
    /// holdersCount=864`. Once the snapshot reaches the block the detail was
    /// read at, the two agree.
    #[test]
    fn asset_top_holders_list_snapshot_behind_the_tip_is_not_a_count_mismatch() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let server = runtime.block_on(MockServer::start());
        mount_token_count_fixture(
            &runtime,
            &server,
            Some((
                ListSnapshot {
                    count: 864,
                    anchor: Some(21_016_901),
                },
                2,
            )),
            ListSnapshot {
                count: 865,
                anchor: Some(21_016_902),
            },
            865,
            21_016_902,
        );
        let completed = execute_check(
            &AssetTopHoldersAddressConsistency,
            &mock_ctx(&server),
            &ProgressReporter::new(None),
        );
        assert_eq!(completed.status, CheckStatus::Pass, "{completed:?}");
        let detail = completed.result.unwrap().detail.unwrap();
        assert!(
            detail.contains("1 asset(s) agreed on a re-read"),
            "the re-read must be on the result line: {detail}"
        );
    }

    /// The other side of the same rule: a difference seen with the list
    /// snapshot and every live read at one block is the index's, and fails.
    #[test]
    fn asset_top_holders_count_mismatch_at_one_block_is_a_failure() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let server = runtime.block_on(MockServer::start());
        mount_token_count_fixture(
            &runtime,
            &server,
            None,
            ListSnapshot {
                count: 864,
                anchor: Some(21_016_902),
            },
            865,
            21_016_902,
        );
        let result = AssetTopHoldersAddressConsistency
            .run(&mock_ctx(&server), &ProgressReporter::new(None))
            .unwrap();
        assert_eq!(result.status, CheckStatus::Fail, "{result:?}");
        let details = finding_details(&result);
        assert!(
            details.contains(&"detail holdersCount=865 != list holdersCount=864"),
            "{details:?}"
        );
        assert!(
            details
                .iter()
                .any(|detail| detail.contains("every read at block 21016902")),
            "a failure names the block it was read at: {details:?}"
        );
    }

    /// A snapshot that never reaches the block the live reads answer at proves
    /// nothing either way: neither a pass nor a failure.
    #[test]
    fn asset_top_holders_mismatch_never_read_at_one_block_is_inconclusive() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let server = runtime.block_on(MockServer::start());
        mount_token_count_fixture(
            &runtime,
            &server,
            None,
            ListSnapshot {
                count: 864,
                anchor: Some(21_016_901),
            },
            865,
            21_016_902,
        );
        let completed = execute_check(
            &AssetTopHoldersAddressConsistency,
            &mock_ctx(&server),
            &ProgressReporter::new(None),
        );
        assert_eq!(completed.status, CheckStatus::Inconclusive, "{completed:?}");
        let reason = completed.status_reason.unwrap();
        for expected in [
            RACE_TOKEN,
            "detail holdersCount=865 != list holdersCount=864",
            "list snapshot at block 21016901",
            "live reads at block 21016902",
        ] {
            assert!(reason.contains(expected), "missing {expected}: {reason}");
        }
    }

    /// A snapshot built while the tip moved has no single block (`anchor:
    /// null`); a difference against it is not comparable either.
    #[test]
    fn asset_top_holders_mismatch_against_an_unanchored_snapshot_is_inconclusive() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let server = runtime.block_on(MockServer::start());
        mount_token_count_fixture(
            &runtime,
            &server,
            None,
            ListSnapshot {
                count: 864,
                anchor: None,
            },
            865,
            21_016_902,
        );
        let completed = execute_check(
            &AssetTopHoldersAddressConsistency,
            &mock_ctx(&server),
            &ProgressReporter::new(None),
        );
        assert_eq!(completed.status, CheckStatus::Inconclusive, "{completed:?}");
        assert!(
            completed
                .status_reason
                .as_deref()
                .unwrap()
                .contains("list snapshot spans more than one block"),
            "{completed:?}"
        );
    }

    /// What a run reports once its count differences are classified: a
    /// finding decides the status and keeps the unclassified beside it; with
    /// no finding, an unclassified difference is inconclusive, never a pass.
    #[test]
    fn count_settlement_result_never_drops_an_unclassified_difference() {
        let settlement = |agreed: u64, unsettled: &[&str]| CountSettlement {
            agreed,
            unsettled: unsettled.iter().map(|s| s.to_string()).collect(),
            waited: std::time::Duration::ZERO,
        };
        let finding = || Finding {
            entity: "token=0xaa".to_string(),
            details: vec!["detail holdersCount=2 != list holdersCount=1".to_string()],
        };

        let pass = settlement(0, &[]).finish(4, vec![], "4 checks".to_string());
        assert_eq!(pass.status, CheckStatus::Pass);
        assert_eq!(pass.detail.as_deref(), Some("4 checks"));

        let reread = settlement(2, &[]).finish(4, vec![], "4 checks".to_string());
        assert_eq!(reread.status, CheckStatus::Pass);
        assert_eq!(
            reread.detail.as_deref(),
            Some("4 checks, 2 asset(s) agreed on a re-read (the first read compared two blocks)")
        );

        let unclassified = settlement(1, &["token=0xbb: x"]).finish(4, vec![], "4".to_string());
        assert_eq!(unclassified.status, CheckStatus::Inconclusive);
        assert!(unclassified
            .detail
            .as_deref()
            .unwrap()
            .contains("token=0xbb: x"));

        let failed = settlement(1, &["token=0xbb: x"]).finish(4, vec![finding()], "4".to_string());
        assert_eq!(failed.status, CheckStatus::Fail);
        assert_eq!(failed.items_failed, 1);
        let detail = failed.detail.unwrap();
        assert!(
            detail.contains("1 asset(s) agreed on a re-read"),
            "{detail}"
        );
        assert!(detail.contains("token=0xbb: x"), "{detail}");
    }

    /// `anchor: null` is a statement; a list without the key is an API that
    /// does not say what it read, and the check cannot classify against it.
    #[test]
    fn asset_list_without_an_anchor_key_is_a_contract_error() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let server = runtime.block_on(MockServer::start());
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/assets"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "data": [], "total": 0, "nextCursor": null
                })))
                .mount(&server)
                .await;
        });
        for check in [
            &ObjectAssetCollectionConsistency as &dyn Check,
            &AssetTopHoldersAddressConsistency,
        ] {
            let completed = execute_check(check, &mock_ctx(&server), &ProgressReporter::new(None));
            assert_eq!(completed.status, CheckStatus::Error, "{completed:?}");
            assert!(
                completed
                    .status_reason
                    .as_deref()
                    .unwrap()
                    .contains("anchor"),
                "{completed:?}"
            );
        }
    }

    /// The object list/detail check reads the same snapshot: a collection
    /// whose live count moved after the snapshot was built is not a mismatch.
    #[test]
    fn object_collection_list_snapshot_behind_the_tip_is_not_a_count_mismatch() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let server = runtime.block_on(MockServer::start());
        let row = |live_count: i64| {
            json!({
                "id": "0x1234", "assetType": "object", "standard": "m-nft",
                "holdersCount": 0, "totalSupply": "7", "liveCount": live_count
            })
        };
        mount_asset_list_snapshots(
            &runtime,
            &server,
            "object",
            row,
            Some((
                ListSnapshot {
                    count: 2,
                    anchor: Some(100),
                },
                2,
            )),
            ListSnapshot {
                count: 3,
                anchor: Some(101),
            },
        );
        mount_view_anchor(&runtime, &server, 101);
        runtime.block_on(async {
            for (endpoint, response) in [
                (
                    "/api/v1/assets/objects/0x1234",
                    json!({
                        "collectionId": "0x1234", "totalCount": 7,
                        "liveCount": 3, "holdersCount": 0
                    }),
                ),
                (
                    "/api/v1/assets/objects/0x1234/items",
                    json!({ "data": [], "total": 7, "nextCursor": null }),
                ),
            ] {
                Mock::given(method("GET"))
                    .and(path(endpoint))
                    .respond_with(ResponseTemplate::new(200).set_body_json(response))
                    .mount(&server)
                    .await;
            }
        });
        let completed = execute_check(
            &ObjectAssetCollectionConsistency,
            &mock_ctx(&server),
            &ProgressReporter::new(None),
        );
        assert_eq!(completed.status, CheckStatus::Pass, "{completed:?}");
        let result = completed.result.unwrap();
        assert_eq!(result.items_checked, 1);
        assert!(
            result
                .detail
                .as_deref()
                .unwrap()
                .contains("1 asset(s) agreed on a re-read"),
            "{result:?}"
        );
    }

    fn mount_burnt_charts(
        runtime: &tokio::runtime::Runtime,
        server: &MockServer,
        total_supply_burnt_ckb: &str,
        secondary_burnt_ckb: &str,
    ) {
        mount_burnt_chart_data(
            runtime,
            server,
            json!([{ "date": "2024-01-01", "values": { "burnt": total_supply_burnt_ckb } }]),
            json!([{ "date": "2024-01-01", "values": { "burnt": secondary_burnt_ckb } }]),
        );
    }

    fn mount_burnt_chart_data(
        runtime: &tokio::runtime::Runtime,
        server: &MockServer,
        total_supply_data: serde_json::Value,
        secondary_data: serde_json::Value,
    ) {
        mount_burnt_chart_data_with_baseline(
            runtime,
            server,
            total_supply_data,
            secondary_data,
            "840000000000000000",
        );
    }

    fn mount_burnt_chart_data_with_baseline(
        runtime: &tokio::runtime::Runtime,
        server: &MockServer,
        total_supply_data: serde_json::Value,
        secondary_data: serde_json::Value,
        baseline_burnt: &str,
    ) {
        let total = json!({ "data": total_supply_data });
        let secondary = json!({ "data": secondary_data });
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/dao/statistics"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "genesisBaselineBurnt": baseline_burnt
                })))
                .mount(server)
                .await;
            Mock::given(method("GET"))
                .and(path("/api/v1/charts/total-supply"))
                .respond_with(ResponseTemplate::new(200).set_body_json(total))
                .mount(server)
                .await;
            Mock::given(method("GET"))
                .and(path("/api/v1/charts/secondary-issuance"))
                .respond_with(ResponseTemplate::new(200).set_body_json(secondary))
                .mount(server)
                .await;
        });
    }

    fn mount_secondary_partition_data(
        runtime: &tokio::runtime::Runtime,
        server: &MockServer,
        supply_data: serde_json::Value,
        secondary_data: serde_json::Value,
    ) {
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/charts/total-supply"))
                .respond_with(
                    ResponseTemplate::new(200).set_body_json(json!({"data": supply_data})),
                )
                .mount(server)
                .await;
            Mock::given(method("GET"))
                .and(path("/api/v1/charts/secondary-issuance"))
                .respond_with(
                    ResponseTemplate::new(200).set_body_json(json!({"data": secondary_data})),
                )
                .mount(server)
                .await;
        });
    }

    #[test]
    fn test_genesis_baseline_burnt_invariant_passes_when_gap_is_8_4b() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        // total burnt - secondary burnt = 8,400,000,000 CKB (the network invariant).
        mount_burnt_charts(&runtime, &server, "8400001000", "1000");

        let ctx = mock_ctx(&server);
        let progress = ProgressReporter::new(None);
        let result = GenesisBaselineBurntInvariant.run(&ctx, &progress).unwrap();
        assert!(
            result.passed(),
            "expected pass, got findings: {:?}",
            result.findings
        );
    }

    #[test]
    fn test_genesis_baseline_burnt_invariant_fails_on_wrong_gap() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        // Gap is 8,399,999,000 CKB — off by 1000, must fail.
        mount_burnt_charts(&runtime, &server, "8400000000", "1000");

        let ctx = mock_ctx(&server);
        let progress = ProgressReporter::new(None);
        let result = GenesisBaselineBurntInvariant.run(&ctx, &progress).unwrap();
        assert!(!result.passed());
        assert_eq!(result.findings.len(), 1);
        assert!(result.findings[0].details[0].contains("persisted genesis baseline"));

        let sampling = BurntSupplyGenesisInvariant.run(&ctx, &progress).unwrap();
        assert!(!sampling.passed(), "completed-day mismatch must still fail");
        assert_eq!(sampling.items_checked, 1);
        assert_eq!(sampling.findings.len(), 1);
    }

    #[test]
    fn burnt_gap_uses_active_network_baseline_instead_of_mainnet_literal() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        mount_burnt_chart_data_with_baseline(
            &runtime,
            &server,
            json!([{"date": "2024-01-01", "values": {"burnt": "1.23456789"}}]),
            json!([{"date": "2024-01-01", "values": {"burnt": "1"}}]),
            "23456789",
        );
        let ctx = mock_ctx(&server);
        let progress = ProgressReporter::new(None);
        assert!(GenesisBaselineBurntInvariant
            .run(&ctx, &progress)
            .unwrap()
            .passed());
        assert!(BurntSupplyGenesisInvariant
            .run(&ctx, &progress)
            .unwrap()
            .passed());
    }

    #[test]
    fn burnt_genesis_checks_reject_mismatch_on_wall_current_day() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        let today = ckbadger_common::now_datetime_utc8().date();
        let yesterday = today - chrono::Duration::days(1);

        mount_burnt_chart_data(
            &runtime,
            &server,
            json!([
                {
                    "date": yesterday.format("%Y-%m-%d").to_string(),
                    "values": { "burnt": "8400001000" }
                },
                {
                    "date": today.format("%Y-%m-%d").to_string(),
                    "values": { "burnt": "8400000698" }
                }
            ]),
            json!([
                {
                    "date": yesterday.format("%Y-%m-%d").to_string(),
                    "values": { "burnt": "1000" }
                },
                {
                    "date": today.format("%Y-%m-%d").to_string(),
                    "values": { "burnt": "1000" }
                }
            ]),
        );

        let ctx = mock_ctx(&server);
        let progress = ProgressReporter::new(None);

        let fast = GenesisBaselineBurntInvariant.run(&ctx, &progress).unwrap();
        assert!(
            !fast.passed(),
            "the wall-current chain day has a wrong exact burnt gap"
        );
        assert!(fast
            .findings
            .iter()
            .flat_map(|finding| &finding.details)
            .any(|detail| detail.contains("persisted genesis baseline")));

        let sampling = BurntSupplyGenesisInvariant.run(&ctx, &progress).unwrap();
        assert!(!sampling.passed());
        assert!(sampling
            .findings
            .iter()
            .flat_map(|finding| &finding.details)
            .any(|detail| detail.contains("persisted genesis baseline")));
    }

    #[test]
    fn chart_dates_do_not_depend_on_verifier_wall_clock() {
        let today = ckbadger_common::now_datetime_utc8()
            .date()
            .format("%Y-%m-%d")
            .to_string();
        let tomorrow = (ckbadger_common::now_datetime_utc8().date() + chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string();
        let mut findings = Vec::new();
        validate_chart_dates(
            &[today.as_str(), tomorrow.as_str()],
            "total-supply",
            &mut findings,
        );
        assert!(
            findings.is_empty(),
            "wall clock rejected chain dates: {findings:?}"
        );
    }

    #[test]
    fn secondary_partition_uses_exact_completed_day_not_newer_live_statistics() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/charts/secondary-issuance"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "data": [{
                        "date": "2024-01-01",
                        "values": {"compensation": "1.00000001", "mining": "2.00000002", "burnt": "3.00000003"},
                        "protocolTotalShannons": "600000005",
                        "phase1CompensationShannons": "100000000"
                    }]
                })))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/api/v1/charts/total-supply"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [{"date": "2024-01-01", "values": {"outsideDao": "1", "daoDeposited": "1", "burnt": "8400000000"}}]})))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/api/v1/dao/statistics"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "totalDeposited": "1000000000", "estimatedApc": "2.0", "liveCellsCount": 1,
                    "miningReward": "900000000000", "depositCompensation": "900000000000", "burnt": "900000000000"
                })))
                .mount(&server)
                .await;
        });
        let result = SecondaryIssuancePartitionConservation
            .run(&mock_ctx(&server), &ProgressReporter::new(None))
            .unwrap();
        assert!(
            !result.passed(),
            "one-shannon historical mismatch must fail"
        );
        assert!(result
            .findings
            .iter()
            .any(|finding| finding.entity == "2024-01-01"));
        assert!(
            result
                .findings
                .iter()
                .flat_map(|finding| &finding.details)
                .any(|detail| detail.contains("600000005") && detail.contains("600000006")),
            "must fail at the completed-day protocol total: {:?}",
            result.findings
        );
    }

    #[test]
    fn secondary_partition_accepts_exact_fractional_conservation_without_live_stats() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        mount_secondary_partition_data(
            &runtime,
            &server,
            json!([{"date": "2024-01-01", "values": {"outsideDao": "10", "daoDeposited": "2", "burnt": "8400000000"}}]),
            json!([{"date": "2024-01-01", "values": {"compensation": "1.00000001", "mining": "2.00000002", "burnt": "3.00000003"}, "protocolTotalShannons": "600000006", "phase1CompensationShannons": "100000000"}]),
        );
        let result = SecondaryIssuancePartitionConservation
            .run(&mock_ctx(&server), &ProgressReporter::new(None))
            .unwrap();
        assert!(
            result.passed(),
            "exact completed-day partition: {:?}",
            result.findings
        );
        assert_eq!(result.items_checked, 1);
    }

    #[test]
    fn secondary_partition_cannot_prove_a_redistribution_with_unchanged_total() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        mount_secondary_partition_data(
            &runtime,
            &server,
            json!([{"date": "2024-01-01", "values": {"outsideDao": "10", "daoDeposited": "2", "burnt": "8400000000"}}]),
            json!([{"date": "2024-01-01", "values": {"compensation": "0", "mining": "3", "burnt": "3"}, "protocolTotalShannons": "600000000", "phase1CompensationShannons": "0"}]),
        );
        let result = SecondaryIssuancePartitionConservation
            .run(&mock_ctx(&server), &ProgressReporter::new(None))
            .unwrap();
        assert!(
            result.passed(),
            "conservation alone cannot attribute each category: {:?}",
            result.findings
        );
    }

    #[test]
    fn secondary_partition_rejects_phase1_overflow_and_missing_protocol_total() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        mount_secondary_partition_data(
            &runtime,
            &server,
            json!([{"date": "2024-01-01", "values": {"outsideDao": "10", "daoDeposited": "2", "burnt": "8400000000"}}]),
            json!([{"date": "2024-01-01", "values": {"compensation": "1", "mining": "2", "burnt": "3"}, "protocolTotalShannons": "600000000", "phase1CompensationShannons": "100000001"}]),
        );
        let result = SecondaryIssuancePartitionConservation
            .run(&mock_ctx(&server), &ProgressReporter::new(None))
            .unwrap();
        assert!(!result.passed());
        assert!(result
            .findings
            .iter()
            .flat_map(|finding| &finding.details)
            .any(|detail| detail.contains("phase1CompensationShannons")));
    }

    #[test]
    fn secondary_partition_rejects_missing_required_wire_field() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        mount_secondary_partition_data(
            &runtime,
            &server,
            json!([{"date": "2024-01-01", "values": {"outsideDao": "10", "daoDeposited": "2", "burnt": "8400000000"}}]),
            json!([{"date": "2024-01-01", "values": {"compensation": "1", "mining": "2", "burnt": "3"}, "phase1CompensationShannons": "0"}]),
        );
        let result = SecondaryIssuancePartitionConservation
            .run(&mock_ctx(&server), &ProgressReporter::new(None))
            .unwrap();
        assert!(!result.passed());
        assert!(result
            .findings
            .iter()
            .flat_map(|finding| &finding.details)
            .any(|detail| detail.contains("protocolTotalShannons")));
    }

    #[test]
    fn secondary_partition_rejects_duplicate_dates() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        let row = json!({"date": "2024-01-01", "values": {"compensation": "1", "mining": "2", "burnt": "3"}, "protocolTotalShannons": "600000000", "phase1CompensationShannons": "0"});
        mount_secondary_partition_data(
            &runtime,
            &server,
            json!([{"date": "2024-01-01", "values": {"outsideDao": "10", "daoDeposited": "2", "burnt": "8400000000"}}]),
            json!([row.clone(), row]),
        );
        let result = SecondaryIssuancePartitionConservation
            .run(&mock_ctx(&server), &ProgressReporter::new(None))
            .unwrap();
        assert!(!result.passed());
        assert!(result
            .findings
            .iter()
            .flat_map(|finding| &finding.details)
            .any(|detail| detail.contains("not strictly increasing")));
    }

    #[test]
    fn dao_chart_checks_reject_empty_history_when_deposit_history_exists() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        mount_secondary_partition_data(&runtime, &server, json!([]), json!([]));
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/dao/statistics"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "genesisBaselineBurnt": "840000000000000000"
                })))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/api/v1/dao/charts/total-deposit"))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_body_json(json!({"data": [{"date": "2024-01-01", "value": "0"}]})),
                )
                .mount(&server)
                .await;
        });
        let ctx = mock_ctx(&server);
        let progress = ProgressReporter::new(None);
        for check in [
            &SecondaryIssuancePartitionConservation as &dyn Check,
            &GenesisBaselineBurntInvariant,
            &BurntSupplyGenesisInvariant,
        ] {
            let result = check.run(&ctx, &progress).unwrap();
            assert!(
                !result.passed(),
                "{} accepted missing completed history",
                check.name()
            );
            assert!(result
                .findings
                .iter()
                .flat_map(|finding| &finding.details)
                .any(|detail| detail.contains("history is empty")));
        }
    }

    #[test]
    fn fractional_genesis_burnt_gap_fails_by_one_shannon() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        mount_burnt_charts(&runtime, &server, "8400001000.00000001", "1000.00000002");
        let ctx = mock_ctx(&server);
        let progress = ProgressReporter::new(None);
        assert!(!GenesisBaselineBurntInvariant
            .run(&ctx, &progress)
            .unwrap()
            .passed());
        assert!(!BurntSupplyGenesisInvariant
            .run(&ctx, &progress)
            .unwrap()
            .passed());
    }

    #[test]
    fn burnt_gap_checks_reject_different_completed_date_coverage() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        mount_burnt_chart_data(
            &runtime,
            &server,
            json!([{"date": "2024-01-01", "values": {"burnt": "8400000001"}}]),
            json!([{"date": "2024-01-02", "values": {"burnt": "1"}}]),
        );
        let ctx = mock_ctx(&server);
        let progress = ProgressReporter::new(None);
        for check in [
            &GenesisBaselineBurntInvariant as &dyn Check,
            &BurntSupplyGenesisInvariant,
        ] {
            let result = check.run(&ctx, &progress).unwrap();
            assert!(
                !result.passed(),
                "{} silently skipped disjoint dates",
                check.name()
            );
            assert!(result
                .findings
                .iter()
                .flat_map(|finding| &finding.details)
                .any(|detail| detail.contains("dates")));
        }
    }

    #[test]
    fn total_supply_monotonic_detects_one_shannon_decrease_above_f64_precision() {
        // lane exactness, part B (the third read's M1): the five bands the route sends, so the two
        // totals are compared (on four keys every point was refused for a missing daoWithdrawing
        // and the decrease was never read); the finding is the decrease, by its words
        let result = run_total_supply_check(json!([
            {"date": "2024-01-01", "values": {"outsideDao": "9007199254740992.00000001", "daoDeposited": "0", "daoWithdrawing": "0", "unclaimedCompensation": "0", "burnt": "0"}},
            {"date": "2024-01-02", "values": {"outsideDao": "9007199254740992", "daoDeposited": "0", "daoWithdrawing": "0", "unclaimedCompensation": "0", "burnt": "0"}}
        ]));
        assert!(
            !result.passed(),
            "one-shannon decrease must remain visible above f64 precision"
        );
        let details: Vec<&String> = result
            .findings
            .iter()
            .flat_map(|finding| &finding.details)
            .collect();
        assert_eq!(details.len(), 1, "{details:?}");
        assert!(
            details[0].starts_with(
                "total supply decreased: 900719925474099200000001 → 900719925474099200000000 shannons"
            ),
            "{details:?}"
        );
    }

    /// The positive control (the third read's M1): a five-band series whose total rises passes.
    #[test]
    fn total_supply_monotonic_passes_a_rising_five_band_series() {
        let result = run_total_supply_check(json!([
            {"date": "2024-01-01", "values": {"outsideDao": "100", "daoDeposited": "20", "daoWithdrawing": "3", "unclaimedCompensation": "1", "burnt": "50"}},
            {"date": "2024-01-02", "values": {"outsideDao": "99", "daoDeposited": "21", "daoWithdrawing": "3", "unclaimedCompensation": "1.00000001", "burnt": "50"}}
        ]));
        assert!(result.passed(), "{:?}", result.findings);
    }

    /// Lane D1's four bands, without the withdrawing band, are refused by its name (the tests
    /// reader's MUST-1).
    #[test]
    fn total_supply_monotonic_refuses_a_four_band_chart_by_the_missing_band() {
        let result = run_total_supply_check(json!([
            {"date": "2024-01-01", "values": {"outsideDao": "100", "daoDeposited": "20", "unclaimedCompensation": "1", "burnt": "50"}}
        ]));
        assert!(!result.passed());
        let details: Vec<&String> = result
            .findings
            .iter()
            .flat_map(|finding| &finding.details)
            .collect();
        assert_eq!(
            details,
            vec!["missing or invalid total-supply daoWithdrawing value"],
            "{details:?}"
        );
    }

    fn run_total_supply_check(data: serde_json::Value) -> CheckResult {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/charts/total-supply"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": data })))
                .mount(&server)
                .await;
        });
        ChartTotalSupplyMonotonic
            .run(&mock_ctx(&server), &ProgressReporter::new(None))
            .unwrap()
    }

    #[test]
    fn total_supply_monotonic_rejects_malformed_component_instead_of_default_zero() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/charts/total-supply"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [
                    {"date": "2024-01-01", "values": {"outsideDao": "1", "daoDeposited": "0", "daoWithdrawing": "0", "unclaimedCompensation": "0", "burnt": "0"}},
                    {"date": "2024-01-02", "values": {"outsideDao": "broken", "daoDeposited": "0", "daoWithdrawing": "0", "unclaimedCompensation": "0", "burnt": "0"}}
                ]})))
                .mount(&server)
                .await;
        });
        let result = ChartTotalSupplyMonotonic
            .run(&mock_ctx(&server), &ProgressReporter::new(None))
            .unwrap();
        assert!(!result.passed());
        assert!(result
            .findings
            .iter()
            .flat_map(|finding| &finding.details)
            .any(|detail| detail.contains("invalid total-supply outsideDao")));
    }

    #[test]
    fn test_rpc_spot_check_requires_rpc() {
        let check = RpcBlockSpotCheck;
        assert!(check.requires_rpc());
        // Should be skipped when no rpc_url
        let ctx = test_ctx();
        let progress = ProgressReporter::new(None);
        let completed = execute_check(&check, &ctx, &progress);
        assert!(completed.skipped());
    }

    #[test]
    fn test_sync_complete_allows_small_lag_when_not_syncing() {
        let ss = SyncStatus {
            is_syncing: false,
            synced_block: 1_000,
            tip_block: 1_005,
        };

        let findings = sync_complete_findings(&ss);
        assert!(findings.is_empty());
    }

    #[test]
    fn test_sync_complete_fails_when_lag_exceeds_threshold() {
        let ss = SyncStatus {
            is_syncing: false,
            synced_block: 1_000,
            tip_block: 1_101,
        };

        let findings = sync_complete_findings(&ss);
        assert_eq!(findings.len(), 1);
        assert!(findings[0].details[0].contains("lag 101 > 100 blocks"));
    }

    #[test]
    fn test_sync_complete_fails_when_is_syncing_true() {
        let ss = SyncStatus {
            is_syncing: true,
            synced_block: 1_000,
            tip_block: 1_005,
        };

        let findings = sync_complete_findings(&ss);
        assert_eq!(findings.len(), 1);
        assert!(findings[0].details[0].contains("isSyncing=true"));
    }

    struct WarmupPendingThenOk {
        calls: Arc<AtomicUsize>,
    }

    impl Respond for WarmupPendingThenOk {
        fn respond(&self, _request: &Request) -> ResponseTemplate {
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            if call == 0 {
                ResponseTemplate::new(503).set_body_json(json!({
                    "error": "warmup_pending",
                    "message": "object cache unavailable; warmup in progress"
                }))
            } else {
                ResponseTemplate::new(200).set_body_json(json!({
                    "data": [],
                    "total": 0
                }))
            }
        }
    }

    #[test]
    fn test_api_get_retries_warmup_pending_until_cache_ready() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        let calls = Arc::new(AtomicUsize::new(0));

        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/assets"))
                .respond_with(WarmupPendingThenOk {
                    calls: calls.clone(),
                })
                .mount(&server)
                .await;
        });

        let ctx = CheckContext {
            network: ckbadger_common::hardfork::NETWORK_MAINNET,
            api_url: format!("{}/api/v1", server.uri()),
            rpc_url: None,
            explorer_url: None,
            http: reqwest::blocking::Client::new(),
            sample_count: 10,
            seed: 42,
            tolerance: 0.001,
            cache_dir: None,
            entities: Vec::new(),
            verify_source_path: None,
            evidence_dir: None,
            entity_budget: Default::default(),
            source_profile: std::sync::Mutex::new(None),
        };

        let response: CursorPageWithTotal<serde_json::Value> =
            api_get(&ctx, "assets?type=object&limit=100").expect("api_get should retry warmup");

        assert!(response.data.is_empty());
        assert_eq!(response.total, Some(0));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    /// Mock responder that returns a pre-computed list of response bodies
    /// in call order. Used to simulate multi-page paginated endpoints.
    struct SequentialPagesResponder {
        calls: Arc<AtomicUsize>,
        pages: Vec<serde_json::Value>,
    }

    impl Respond for SequentialPagesResponder {
        fn respond(&self, _: &Request) -> ResponseTemplate {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            let body = self
                .pages
                .get(n)
                .cloned()
                .unwrap_or_else(|| json!({ "data": [], "nextCursor": null }));
            ResponseTemplate::new(200).set_body_json(body)
        }
    }

    /// Serves one page for every call, counting them. Unlike
    /// `SequentialPagesResponder` this is stateless across calls, so a re-scan
    /// sees the same page a real endpoint would return.
    struct RepeatingPageResponder {
        calls: Arc<AtomicUsize>,
        page: serde_json::Value,
    }

    impl Respond for RepeatingPageResponder {
        fn respond(&self, _: &Request) -> ResponseTemplate {
            self.calls.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(self.page.clone())
        }
    }

    fn address_balance_candidate(hash_byte: u8, live_cells_count: i64) -> serde_json::Value {
        json!({
            "lockScriptHash": format!("0x{}", format!("{:02x}", hash_byte).repeat(32)),
            "balance": "100",
            "liveCellsCount": live_cells_count,
            "transactionsCount": 1,
            "lastActivityBlock": 1,
        })
    }

    fn address_balance_candidate_record(
        hash_byte: u8,
        live_cells_count: i64,
        transactions_count: i64,
    ) -> AddressCandidateResponse {
        AddressCandidateResponse {
            lock_script_hash: format!("0x{}", format!("{:02x}", hash_byte).repeat(32)),
            live_cells_count,
            transactions_count,
        }
    }

    #[test]
    fn test_select_address_balance_samples_is_deterministic_and_bounded() {
        let candidates = vec![
            address_balance_candidate_record(0x01, 9_714_014, 9_738_668),
            address_balance_candidate_record(0x02, 1, 1),
            address_balance_candidate_record(0x03, 5, 20),
            address_balance_candidate_record(0x04, 50, 100),
            address_balance_candidate_record(0x05, 500, 1_000),
            address_balance_candidate_record(0x06, 900, 2_000),
            address_balance_candidate_record(0x07, 2, 20_000),
            address_balance_candidate_record(0x08, 10, 30),
            address_balance_candidate_record(0x09, 100, 200),
            address_balance_candidate_record(0x0a, 1_000, 3_000),
        ];

        let first = select_address_balance_samples(candidates.clone(), 10, 42).unwrap();
        let second = select_address_balance_samples(candidates, 10, 42).unwrap();
        let first_hashes: Vec<&str> = first
            .iter()
            .map(|candidate| candidate.lock_script_hash.as_str())
            .collect();
        let second_hashes: Vec<&str> = second
            .iter()
            .map(|candidate| candidate.lock_script_hash.as_str())
            .collect();

        assert_eq!(first_hashes, second_hashes);
        assert!(!first_hashes
            .iter()
            .any(|hash| hash.contains(&"01".repeat(32))));
        assert!(!first_hashes
            .iter()
            .any(|hash| hash.contains(&"07".repeat(32))));
        assert!(first.iter().all(|candidate| {
            candidate.live_cells_count <= ADDRESS_BALANCE_MAX_LIVE_CELLS_PER_SAMPLE as i64
                && candidate.transactions_count <= ADDRESS_BALANCE_MAX_TXS_PER_SAMPLE
        }));
        assert!(
            first
                .iter()
                .map(|candidate| candidate.live_cells_count as usize)
                .sum::<usize>()
                <= ADDRESS_BALANCE_MAX_TOTAL_LIVE_CELLS
        );
        assert!(
            first
                .iter()
                .map(|candidate| candidate.transactions_count)
                .sum::<i64>()
                <= ADDRESS_BALANCE_MAX_TOTAL_TXS
        );
    }

    /// Regression: the sampling-tier address check must not expand a whale
    /// address into millions of `/cells/live` records. Candidate discovery may
    /// see the address, but the bounded sampler must select the small address.
    #[test]
    fn test_address_balance_spot_check_skips_unbounded_whale_address() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        let whale_hash = format!("0x{}", "11".repeat(32));
        let small_hash = format!("0x{}", "22".repeat(32));
        let whale_cell_calls = Arc::new(AtomicUsize::new(0));
        let small_cell_calls = Arc::new(AtomicUsize::new(0));

        runtime.block_on(async {
            let candidates = json!([
                address_balance_candidate(0x11, 9_714_014),
                address_balance_candidate(0x22, 1),
            ]);
            Mock::given(method("GET"))
                .and(path("/api/v1/addresses/top"))
                .respond_with(ResponseTemplate::new(200).set_body_json(candidates.clone()))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/api/v1/addresses/active"))
                .respond_with(ResponseTemplate::new(200).set_body_json(candidates))
                .mount(&server)
                .await;

            for (hash, live_cells_count) in [(&whale_hash, 9_714_014), (&small_hash, 1)] {
                Mock::given(method("GET"))
                    .and(path(format!("/api/v1/addresses/{}", hash)))
                    .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                        "balance": "100",
                        "liveCellsCount": live_cells_count,
                    })))
                    .mount(&server)
                    .await;
            }

            Mock::given(method("GET"))
                .and(path("/api/v1/cells/live"))
                .and(query_param("lock_script_hash", whale_hash.clone()))
                .respond_with(SequentialPagesResponder {
                    calls: whale_cell_calls.clone(),
                    pages: vec![json!({
                        "data": [{ "capacity": "100" }],
                        "nextCursor": null,
                    })],
                })
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/api/v1/cells/live"))
                .and(query_param("lock_script_hash", small_hash.clone()))
                .respond_with(SequentialPagesResponder {
                    calls: small_cell_calls.clone(),
                    pages: vec![json!({
                        "data": [{ "capacity": "100" }],
                        "nextCursor": null,
                    })],
                })
                .mount(&server)
                .await;
        });

        mount_static_network_tip(&runtime, &server, 5_000);
        let mut ctx = mock_ctx(&server);
        ctx.sample_count = 10;
        let result = AddressBalanceSpotCheck
            .run(&ctx, &ProgressReporter::new(None))
            .expect("address balance check should run");

        assert!(
            result.passed(),
            "unexpected findings: {:?}",
            result.findings
        );
        assert_eq!(result.items_checked, 1);
        assert_eq!(whale_cell_calls.load(Ordering::SeqCst), 0);
        assert_eq!(small_cell_calls.load(Ordering::SeqCst), 1);
    }

    /// Regression: the original check compared only capacity. A stale
    /// `live_cells_count` therefore passed whenever the remaining cells happened
    /// to sum to the stored balance.
    #[test]
    fn test_address_balance_spot_check_detects_live_cell_count_mismatch() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        let address_hash = format!("0x{}", "33".repeat(32));

        runtime.block_on(async {
            let candidates = json!([address_balance_candidate(0x33, 2)]);
            Mock::given(method("GET"))
                .and(path("/api/v1/addresses/top"))
                .respond_with(ResponseTemplate::new(200).set_body_json(candidates.clone()))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/api/v1/addresses/active"))
                .respond_with(ResponseTemplate::new(200).set_body_json(candidates))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path(format!("/api/v1/addresses/{}", address_hash)))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "balance": "100",
                    "liveCellsCount": 2,
                })))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/api/v1/cells/live"))
                .and(query_param("lock_script_hash", address_hash))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "data": [{ "capacity": "100" }],
                    "nextCursor": null,
                })))
                .mount(&server)
                .await;
        });

        mount_static_network_tip(&runtime, &server, 5_000);
        let result = AddressBalanceSpotCheck
            .run(&mock_ctx(&server), &ProgressReporter::new(None))
            .expect("address balance check should run");

        assert!(!result.passed());
        assert!(result.findings[0]
            .details
            .iter()
            .any(|detail| detail.contains("live cells: stored=2, actual=1")));
    }

    /// The resource bound must not trust a corrupt, under-reported count. Once
    /// the endpoint proves there are more cells than declared, the check stops
    /// immediately and reports the invariant violation.
    #[test]
    fn test_address_balance_spot_check_stops_when_actual_cells_exceed_declared_count() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        let address_hash = format!("0x{}", "44".repeat(32));
        let cell_calls = Arc::new(AtomicUsize::new(0));
        let second_page_calls = Arc::new(AtomicUsize::new(0));

        runtime.block_on(async {
            let candidates = json!([address_balance_candidate(0x44, 1)]);
            Mock::given(method("GET"))
                .and(path("/api/v1/addresses/active"))
                .respond_with(ResponseTemplate::new(200).set_body_json(candidates))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path(format!("/api/v1/addresses/{}", address_hash)))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "balance": "100",
                    "liveCellsCount": 1,
                })))
                .mount(&server)
                .await;

            let first_page_cells: Vec<_> = (0..ADDRESS_BALANCE_CELL_PAGE_LIMIT)
                .map(|_| json!({ "capacity": "1" }))
                .collect();
            // Cursor-driven pages, like the real endpoint: every fresh scan
            // starts at page 1, so a re-read sees the same first page.
            Mock::given(method("GET"))
                .and(path("/api/v1/cells/live"))
                .and(query_param("lock_script_hash", address_hash.clone()))
                .and(query_param("cursor", "more_cells_exist"))
                .respond_with(RepeatingPageResponder {
                    calls: second_page_calls.clone(),
                    page: json!({
                        "data": [{ "capacity": "1" }],
                        "nextCursor": null,
                    }),
                })
                .with_priority(1)
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/api/v1/cells/live"))
                .and(query_param("lock_script_hash", address_hash))
                .respond_with(RepeatingPageResponder {
                    calls: cell_calls.clone(),
                    page: json!({
                        "data": first_page_cells,
                        "nextCursor": "more_cells_exist",
                    }),
                })
                .with_priority(2)
                .mount(&server)
                .await;
        });

        mount_static_network_tip(&runtime, &server, 5_000);
        let result = AddressBalanceSpotCheck
            .run(&mock_ctx(&server), &ProgressReporter::new(None))
            .expect("address balance check should run");

        assert!(!result.passed());
        // Two attempts (the mismatch triggers exactly one tip-aware re-read),
        // each stopping after its FIRST page: the second page is never fetched.
        assert_eq!(cell_calls.load(Ordering::SeqCst), 2);
        assert_eq!(second_page_calls.load(Ordering::SeqCst), 0);
        assert!(
            result.findings[0]
                .details
                .iter()
                .any(|detail| detail.contains("stored=1, endpoint has more than 100")),
            "findings: {:?}",
            result.findings
        );
    }

    fn decoy_address_tokens_page(count: usize) -> Vec<serde_json::Value> {
        (0..count)
            .map(|i| {
                json!({
                    "typeScriptHash": format!("0x{:064x}", i + 1),
                    "balance": "99999999999999",
                })
            })
            .collect()
    }

    fn address_tokens_ctx(server: &MockServer) -> CheckContext {
        CheckContext {
            network: ckbadger_common::hardfork::NETWORK_MAINNET,
            api_url: format!("{}/api/v1", server.uri()),
            rpc_url: None,
            explorer_url: None,
            http: reqwest::blocking::Client::new(),
            sample_count: 10,
            seed: 42,
            tolerance: 0.001,
            cache_dir: None,
            entities: Vec::new(),
            verify_source_path: None,
            evidence_dir: None,
            entity_budget: Default::default(),
            source_profile: std::sync::Mutex::new(None),
        }
    }

    /// Regression: a top holder of token T may own more distinct UDTs than
    /// fit on a single page of `/addresses/{addr}/tokens` (which is sorted
    /// by raw balance DESC). The check used to fetch only page 1 and then
    /// spuriously report "truncated and missing" whenever the target token
    /// sat beyond position 100 in the holder's own balance ranking.
    /// The fix paginates until the token is found.
    #[test]
    fn test_token_holder_balance_paginates_across_pages_until_found() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        let calls = Arc::new(AtomicUsize::new(0));

        let holder = "0xdeadbeef";
        let target_hash = "0x8328e4b543901b123b17f4e5f5b5af2a98a3901627feddef21a0a539b3a3fe35";
        let target_balance = "12345";

        let pages = vec![
            json!({
                "data": decoy_address_tokens_page(100),
                "nextCursor": "cursor_to_page_2",
            }),
            json!({
                "data": [
                    {
                        "typeScriptHash": target_hash,
                        "balance": target_balance,
                    }
                ],
                "nextCursor": null,
            }),
        ];

        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path(format!("/api/v1/addresses/{}/tokens", holder)))
                .respond_with(SequentialPagesResponder {
                    calls: calls.clone(),
                    pages,
                })
                .mount(&server)
                .await;
        });

        let ctx = address_tokens_ctx(&server);
        let details =
            token_holder_balance_mismatch_details(&ctx, target_hash, holder, target_balance)
                .expect("no transport error");
        assert!(
            details.is_empty(),
            "expected no findings when token is found on a later page, got: {:?}",
            details
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    /// The check must still flag a truly missing token after exhausting all
    /// pages (next_cursor = null). This guards against the fix silently
    /// masking a real indexer inconsistency between
    /// `token_holders_by_balance` and `addr_tokens_by_balance`.
    #[test]
    fn test_token_holder_balance_reports_missing_after_full_scan() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        let calls = Arc::new(AtomicUsize::new(0));

        let holder = "0xcafef00d";
        let target_hash = "0x8328e4b543901b123b17f4e5f5b5af2a98a3901627feddef21a0a539b3a3fe35";

        let pages = vec![
            json!({
                "data": decoy_address_tokens_page(100),
                "nextCursor": "c1",
            }),
            json!({
                "data": decoy_address_tokens_page(50),
                "nextCursor": null,
            }),
        ];

        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path(format!("/api/v1/addresses/{}/tokens", holder)))
                .respond_with(SequentialPagesResponder {
                    calls: calls.clone(),
                    pages,
                })
                .mount(&server)
                .await;
        });

        let ctx = address_tokens_ctx(&server);
        let details = token_holder_balance_mismatch_details(&ctx, target_hash, holder, "1000")
            .expect("no transport error");
        assert_eq!(details.len(), 1);
        assert!(
            details[0].contains("missing token") && details[0].contains("after scanning 2 page(s)"),
            "unexpected details: {:?}",
            details
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    /// When the target token is found on a later page but its balance does
    /// not match the value reported by the token holders list, the check
    /// must still flag the mismatch.
    #[test]
    fn test_token_holder_balance_detects_mismatch_on_later_page() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        let calls = Arc::new(AtomicUsize::new(0));

        let holder = "0xbeefcafe";
        let target_hash = "0x8328e4b543901b123b17f4e5f5b5af2a98a3901627feddef21a0a539b3a3fe35";

        let pages = vec![
            json!({
                "data": decoy_address_tokens_page(100),
                "nextCursor": "c1",
            }),
            json!({
                "data": [
                    {
                        "typeScriptHash": target_hash,
                        "balance": "500",
                    }
                ],
                "nextCursor": null,
            }),
        ];

        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path(format!("/api/v1/addresses/{}/tokens", holder)))
                .respond_with(SequentialPagesResponder {
                    calls: calls.clone(),
                    pages,
                })
                .mount(&server)
                .await;
        });

        let ctx = address_tokens_ctx(&server);
        let details = token_holder_balance_mismatch_details(&ctx, target_hash, holder, "1000")
            .expect("no transport error");
        assert_eq!(details.len(), 1);
        assert!(
            details[0].contains("token balance mismatch")
                && details[0].contains("holders=1000")
                && details[0].contains("address_tokens=500"),
            "unexpected details: {:?}",
            details
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn test_validate_required_holder_count_missing_is_error() {
        let values = std::collections::HashMap::new();
        assert_eq!(
            validate_required_holder_count(&values),
            Some("missing holderCount".to_string())
        );
    }

    #[test]
    fn test_validate_required_holder_count_invalid_is_error() {
        let mut values = std::collections::HashMap::new();
        values.insert("holderCount".to_string(), "not-a-number".to_string());
        assert_eq!(
            validate_required_holder_count(&values),
            Some("invalid holderCount 'not-a-number'".to_string())
        );
    }

    #[test]
    fn test_validate_required_holder_count_valid_is_ok() {
        let mut values = std::collections::HashMap::new();
        values.insert("holderCount".to_string(), "42".to_string());
        assert_eq!(validate_required_holder_count(&values), None);
    }

    #[test]
    fn test_parse_ckb_to_shannons_parses_exact_values() {
        assert_eq!(parse_ckb_to_shannons("1"), Some(100_000_000));
        assert_eq!(parse_ckb_to_shannons("1.5"), Some(150_000_000));
        assert_eq!(parse_ckb_to_shannons("1.00000001"), Some(100_000_001));
        assert_eq!(parse_ckb_to_shannons("0"), Some(0));
    }

    #[test]
    fn test_parse_ckb_to_shannons_rejects_invalid_values() {
        assert_eq!(parse_ckb_to_shannons(""), None);
        assert_eq!(parse_ckb_to_shannons("-1"), None);
        assert_eq!(parse_ckb_to_shannons("1.123456789"), None);
        assert_eq!(parse_ckb_to_shannons("1.2.3"), None);
        assert_eq!(parse_ckb_to_shannons("abc"), None);
    }

    #[test]
    fn test_exact_ckb_parser_rejects_overflow_instead_of_rounding() {
        assert_eq!(parse_ckb_to_shannons("1.49999999"), Some(149_999_999));
        assert_eq!(
            parse_ckb_to_shannons("170141183460469231731687303715884105727"),
            None
        );
    }

    #[test]
    fn test_sampling_tip_from_stats_uses_smallest_non_negative_tip() {
        let stats = NetworkStats {
            latest_block: 120,
            sync_status: SyncStatus {
                is_syncing: false,
                synced_block: 100,
                tip_block: 105,
            },
            deep_fork_status: DeepForkStatus { detected: false },
        };
        assert_eq!(sampling_tip_from_stats(&stats).unwrap(), 100);
        let empty = NetworkStats {
            latest_block: -1,
            sync_status: SyncStatus {
                is_syncing: true,
                synced_block: -1,
                tip_block: -1,
            },
            deep_fork_status: DeepForkStatus { detected: false },
        };
        assert!(sampling_tip_from_stats(&empty)
            .unwrap_err()
            .to_string()
            .contains("before genesis"));
    }

    #[test]
    fn block_response_requires_all_reported_chain_fields() {
        let complete = serde_json::json!({
            "number": 1,
            "hash": "0x01",
            "parentHash": "0x00",
            "transactionsCount": 0,
            "proposalsCount": 0,
            "unclesCount": 0,
            "compactTarget": "0x190df964",
            "difficulty": "1"
        });
        assert!(serde_json::from_value::<BlockResponse>(complete.clone()).is_ok());
        for field in [
            "proposalsCount",
            "unclesCount",
            "compactTarget",
            "difficulty",
        ] {
            let mut missing = complete.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(
                serde_json::from_value::<BlockResponse>(missing).is_err(),
                "missing {field} must be a response error"
            );
        }
    }

    #[test]
    fn dotcell_id_check_requires_the_name_it_hashes() {
        assert_eq!(
            required_dotcell_label(Some("alice.cell"), "0x01").unwrap(),
            "alice"
        );
        let error = required_dotcell_label(None, "0x01")
            .unwrap_err()
            .to_string();
        assert!(error.contains("0x01") && error.contains("name"), "{error}");
    }

    #[test]
    fn test_extract_activity_token_deltas_skips_non_token_changes() {
        let activity = AddressActivityRecord {
            tx_hash: "0xabc".to_string(),
            block_number: Some(123),
            pool_status: None,
            item_deltas: vec![
                serde_json::json!({
                    "kind": "token",
                    "typeScriptHash": "0xAABB",
                    "delta": "-10"
                }),
                serde_json::json!({
                    "kind": "object",
                    "objectId": "0x1234",
                    "delta": 1
                }),
                serde_json::json!({
                    "kind": "token",
                    "typeScriptHash": "0xccdd",
                    "delta": "25"
                }),
            ],
        };

        let parsed = extract_activity_token_deltas(&activity).unwrap();
        assert_eq!(
            parsed,
            vec![
                ("aabb".to_string(), (TokenBalance::from(10u128), true)),
                ("ccdd".to_string(), (TokenBalance::from(25u128), false)),
            ]
        );
    }

    #[test]
    fn test_extract_activity_token_deltas_requires_delta_field() {
        let activity = AddressActivityRecord {
            tx_hash: "0xabc".to_string(),
            block_number: Some(123),
            pool_status: None,
            item_deltas: vec![serde_json::json!({
                "kind": "token",
                "typeScriptHash": "0xAABB"
            })],
        };

        let err = extract_activity_token_deltas(&activity)
            .unwrap_err()
            .to_string();
        assert!(err.contains("missing delta"));
        assert!(err.contains("0xabc"));
    }

    #[test]
    fn test_extract_activity_token_deltas_skips_missing_type_script_hash() {
        let activity = AddressActivityRecord {
            tx_hash: "0xabc".to_string(),
            block_number: Some(123),
            pool_status: None,
            item_deltas: vec![serde_json::json!({
                "kind": "token",
                "delta": "10"
            })],
        };

        let parsed = extract_activity_token_deltas(&activity).unwrap();
        assert!(parsed.is_empty());
    }

    #[test]
    fn test_apply_transfer_delta_to_lookup_handles_transfer_mint_and_burn() {
        let mut lookup = std::collections::HashMap::<
            (String, String, String),
            (TokenBalance, TokenBalance),
        >::new();

        let transfer = TokenTransferApiRecord {
            tx_hash: "0x01".to_string(),
            block_number: 10,
            from_lock_hash: Some("0xaaaa".to_string()),
            to_lock_hash: "0xbbbb".to_string(),
            amount: "100".to_string(),
        };
        apply_transfer_delta_to_lookup(&mut lookup, "0xTT", &transfer).unwrap();

        let mint = TokenTransferApiRecord {
            tx_hash: "0x01".to_string(),
            block_number: 10,
            from_lock_hash: None,
            to_lock_hash: "0xbbbb".to_string(),
            amount: "50".to_string(),
        };
        apply_transfer_delta_to_lookup(&mut lookup, "0xTT", &mint).unwrap();

        let burn = TokenTransferApiRecord {
            tx_hash: "0x01".to_string(),
            block_number: 10,
            from_lock_hash: Some("0xbbbb".to_string()),
            to_lock_hash: "0x".to_string(),
            amount: "20".to_string(),
        };
        apply_transfer_delta_to_lookup(&mut lookup, "0xTT", &burn).unwrap();

        // aaaa: sent 100 -> (received 0, sent 100), net -100.
        assert_eq!(
            lookup
                .get(&("tt".to_string(), "01".to_string(), "aaaa".to_string()))
                .cloned(),
            Some((TokenBalance::from(0), TokenBalance::from(100)))
        );
        // bbbb: received 100+50=150, sent 20 -> net +130.
        assert_eq!(
            lookup
                .get(&("tt".to_string(), "01".to_string(), "bbbb".to_string()))
                .cloned(),
            Some((TokenBalance::from(150), TokenBalance::from(20)))
        );
    }

    #[test]
    fn test_apply_transfer_delta_to_lookup_ignores_empty_lock_hashes() {
        let mut lookup = std::collections::HashMap::<
            (String, String, String),
            (TokenBalance, TokenBalance),
        >::new();
        let transfer = TokenTransferApiRecord {
            tx_hash: "0x01".to_string(),
            block_number: 10,
            from_lock_hash: Some("0x".to_string()),
            to_lock_hash: "0x".to_string(),
            amount: "100".to_string(),
        };

        apply_transfer_delta_to_lookup(&mut lookup, "0xTT", &transfer).unwrap();
        assert!(lookup.is_empty());
    }

    #[test]
    fn test_parse_signed_decimal_and_render() {
        let wide = |n: u128| TokenBalance::from(n);
        assert_eq!(
            parse_signed_decimal("-1000", "x").unwrap(),
            (wide(1000), true)
        );
        assert_eq!(parse_signed_decimal("25", "x").unwrap(), (wide(25), false));
        assert_eq!(parse_signed_decimal("0", "x").unwrap(), (wide(0), false));
        assert_eq!(parse_signed_decimal("-0", "x").unwrap(), (wide(0), false)); // -0 normalizes
                                                                                // round 5: a net above u128 (2 × u128::MAX) parses and renders exactly, where the
                                                                                // u128 parse refused it
        let twice_max = "680564733841876926926749214863536422910";
        let (magnitude, negative) = parse_signed_decimal(&format!("-{twice_max}"), "x").unwrap();
        assert_eq!(
            (magnitude.to_string().as_str(), negative),
            (twice_max, true)
        );
        assert_eq!(magnitude.to_u128(), None);
        assert_eq!(
            signed_decimal_string(&magnitude, negative),
            format!("-{twice_max}")
        );
        let big = "222044604925031325468940491728862838784"; // 2.22e38 > i128::MAX
        assert_eq!(
            parse_signed_decimal(big, "x").unwrap(),
            (
                wide(222_044_604_925_031_325_468_940_491_728_862_838_784u128),
                false
            )
        );
        assert!(parse_signed_decimal("nope", "x").is_err());
        assert_eq!(signed_decimal_string(&wide(1000), true), "-1000");
        assert_eq!(signed_decimal_string(&wide(25), false), "25");
        assert_eq!(signed_decimal_string(&wide(0), true), "0"); // zero never shows a sign
    }

    #[test]
    fn test_extract_activity_token_deltas_handles_amount_above_i128_max() {
        // A canonical sUDT can have a per-tx net delta > i128::MAX (2.22e38, "seen on testnet
        // block 4743232" by commit 78aa7d1f, the datum's first record);
        // the activity delta string must parse without the old i128 error.
        let big = "222044604925031325468940491728862838784";
        let activity = AddressActivityRecord {
            tx_hash: "0xabc".to_string(),
            block_number: Some(4_743_232),
            pool_status: None,
            item_deltas: vec![
                serde_json::json!({ "kind": "token", "typeScriptHash": "0xDD", "delta": big }),
                serde_json::json!({ "kind": "token", "typeScriptHash": "0xEE", "delta": format!("-{}", big) }),
            ],
        };
        let parsed = extract_activity_token_deltas(&activity).unwrap();
        assert_eq!(
            parsed,
            vec![
                (
                    "dd".to_string(),
                    (
                        TokenBalance::from(222_044_604_925_031_325_468_940_491_728_862_838_784u128),
                        false
                    )
                ),
                (
                    "ee".to_string(),
                    (
                        TokenBalance::from(222_044_604_925_031_325_468_940_491_728_862_838_784u128),
                        true
                    )
                ),
            ]
        );
    }

    #[test]
    fn test_apply_transfer_delta_to_lookup_handles_amount_above_i128_max() {
        let mut lookup = std::collections::HashMap::<
            (String, String, String),
            (TokenBalance, TokenBalance),
        >::new();
        let mint = TokenTransferApiRecord {
            tx_hash: "0x01".to_string(),
            block_number: 10,
            from_lock_hash: None,
            to_lock_hash: "0xbbbb".to_string(),
            amount: "222044604925031325468940491728862838784".to_string(), // 2.22e38 > i128::MAX
        };
        // Under the old parse_u128_to_i128_strict this errored on `i128::try_from`; now it accumulates.
        apply_transfer_delta_to_lookup(&mut lookup, "0xTT", &mint).unwrap();
        assert_eq!(
            lookup
                .get(&("tt".to_string(), "01".to_string(), "bbbb".to_string()))
                .cloned(),
            Some((
                TokenBalance::from(222_044_604_925_031_325_468_940_491_728_862_838_784u128),
                TokenBalance::zero()
            ))
        );
    }

    /// Round 6 (C5): the transfer lookup of S19 above u128. One transaction
    /// of one token: a transfer row of 2 × `u128::MAX` from A to B, a mint
    /// row of 3 × `u128::MAX` to B, and two rows of `u128::MAX` each to C
    /// (each fits a cell; their sum does not). The lookup holds, per lock,
    /// what it received and what it sent, exactly: B 5 × MAX received, A 2 ×
    /// MAX sent, C 2 × MAX received.
    #[test]
    fn test_apply_transfer_delta_to_lookup_sums_rows_above_u128_exactly() {
        const MAX: &str = "340282366920938463463374607431768211455";
        const TWICE_MAX: &str = "680564733841876926926749214863536422910";
        const THRICE_MAX: &str = "1020847100762815390390123822295304634365";
        const FIVE_MAX: &str = "1701411834604692317316873037158841057275";
        let mut lookup = std::collections::HashMap::<
            (String, String, String),
            (TokenBalance, TokenBalance),
        >::new();
        for (from, to, amount) in [
            (Some("0xaaaa"), "0xbbbb", TWICE_MAX),
            (None, "0xbbbb", THRICE_MAX),
            (None, "0xcccc", MAX),
            (None, "0xcccc", MAX),
        ] {
            let row = TokenTransferApiRecord {
                tx_hash: "0x01".to_string(),
                block_number: 10,
                from_lock_hash: from.map(str::to_string),
                to_lock_hash: to.to_string(),
                amount: amount.to_string(),
            };
            apply_transfer_delta_to_lookup(&mut lookup, "0xTT", &row).unwrap();
        }
        let mut held: Vec<(String, String, String)> = lookup
            .iter()
            .map(|((_, _, lock), (received, sent))| {
                (lock.clone(), received.to_string(), sent.to_string())
            })
            .collect();
        held.sort();
        assert_eq!(
            held,
            vec![
                ("aaaa".to_string(), "0".to_string(), TWICE_MAX.to_string()),
                ("bbbb".to_string(), FIVE_MAX.to_string(), "0".to_string()),
                ("cccc".to_string(), TWICE_MAX.to_string(), "0".to_string()),
            ]
        );
    }

    /// Round 6 (C5): S19 end to end above u128, over a mocked API. An
    /// address's committed activity states a token delta of + 2 ×
    /// `u128::MAX`, and the token's transfers hold the mint row of 2 ×
    /// `u128::MAX` to that address: the check parses both in the wide type
    /// and passes, one entry checked. With the transfer row narrowed to 128
    /// bits (what a u128 reader would have made of it) it fails, and the
    /// finding states both sides exactly.
    #[test]
    fn token_activity_check_holds_a_delta_above_u128_to_its_transfer_rows() {
        const TWICE_MAX: &str = "680564733841876926926749214863536422910";
        const NARROWED: &str = "340282366920938463463374607431768211454";
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let lock = format!("0x{}", "aa".repeat(32));
        let token = format!("0x{}", "cc".repeat(32));
        let mint_tx = format!("0x{}", "22".repeat(32));
        let run = |transfer_amount: &str| {
            let server = runtime.block_on(MockServer::start());
            runtime.block_on(async {
                Mock::given(method("GET"))
                    .and(path("/api/v1/addresses/top"))
                    .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
                        "lockScriptHash": lock, "balance": "1",
                        "liveCellsCount": 2, "transactionsCount": 1
                    }])))
                    .mount(&server)
                    .await;
                Mock::given(method("GET"))
                    .and(path(format!("/api/v1/addresses/{lock}/activities")))
                    .and(query_param("filter", "token"))
                    .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                        "data": [{
                            "txHash": mint_tx, "blockNumber": 500, "txIndex": 1,
                            "timestamp": "1700000000000",
                            "itemDeltas": [{
                                "kind": "token", "typeScriptHash": token, "delta": TWICE_MAX
                            }]
                        }],
                        "limit": 100, "hasMore": false, "nextCursor": null,
                        "pool": { "enabled": true, "healthy": true, "count": 0 }
                    })))
                    .mount(&server)
                    .await;
                Mock::given(method("GET"))
                    .and(path(format!("/api/v1/tokens/{token}/transfers")))
                    .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                        "data": [{
                            "txHash": mint_tx, "blockNumber": 500,
                            "fromLockHash": null, "toLockHash": lock,
                            "amount": transfer_amount
                        }],
                        "limit": 100, "hasMore": false, "nextCursor": null
                    })))
                    .mount(&server)
                    .await;
            });
            TokenActivityTransferBidirectional
                .run(&mock_ctx(&server), &ProgressReporter::new(None))
                .unwrap()
        };

        let exact = run(TWICE_MAX);
        assert!(exact.passed(), "findings: {:?}", exact.findings);
        assert_eq!(exact.items_checked, 1, "{:?}", exact.detail);

        let narrowed = run(NARROWED);
        assert!(!narrowed.passed(), "a narrowed transfer row passed");
        let details: Vec<&String> = narrowed
            .findings
            .iter()
            .flat_map(|finding| &finding.details)
            .collect();
        assert_eq!(
            details,
            vec![&format!(
                "activity delta={TWICE_MAX} but transfer delta={NARROWED}"
            )]
        );
    }

    #[test]
    fn test_sample_indices_with_cap_respects_bounds() {
        let indices = sample_indices_with_cap(42, 100, 50, 10);
        assert_eq!(indices.len(), 10);
        assert!(indices.iter().all(|i| *i < 100));
    }

    #[test]
    fn test_sample_indices_with_cap_is_deterministic() {
        let a = sample_indices_with_cap(7, 20, 8, 8);
        let b = sample_indices_with_cap(7, 20, 8, 8);
        assert_eq!(a, b);
    }

    #[test]
    fn test_fetch_address_count_snapshot_accepts_activity_page_without_total() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        let lock_hash = "0x45da319453058ab9c22b145107070b77ec97269c1816397f4881d727232c049c";

        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path(format!("/api/v1/addresses/{lock_hash}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "lockScriptHash": lock_hash,
                    "liveCellsCount": 3,
                    "transactionsCount": 5,
                    "recentActivitiesCount": 5
                })))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path(format!("/api/v1/addresses/{lock_hash}/transactions")))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "data": [],
                    "total": 5
                })))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path(format!("/api/v1/addresses/{lock_hash}/activities")))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "data": [],
                    "limit": 1,
                    "hasMore": false,
                    "nextCursor": null
                })))
                .expect(1)
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/api/v1/cells/live"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "data": [],
                    "total": 3
                })))
                .mount(&server)
                .await;
        });

        let snapshot = fetch_address_count_snapshot(&mock_ctx(&server), lock_hash)
            .expect("cursor-only activities response is the declared API contract");

        assert_eq!(snapshot.lock_script_hash, lock_hash);
        assert_eq!(snapshot.transactions_count, 5);
        assert_eq!(snapshot.tx_total, 5);
        assert_eq!(snapshot.live_cells_count, 3);
        assert_eq!(snapshot.live_cell_total, 3);
        runtime.block_on(server.verify());
    }

    #[test]
    fn test_address_count_mismatch_details_empty_when_consistent() {
        let snapshot = AddressCountSnapshot {
            lock_script_hash: "0xabc".to_string(),
            live_cells_count: 3,
            transactions_count: 5,
            recent_activities_count: 5,
            tx_total: 5,
            live_cell_total: 3,
        };

        let details = address_count_mismatch_details("0xabc", &snapshot);
        assert!(details.is_empty());
    }

    #[test]
    fn test_address_count_mismatch_details_reports_mismatches() {
        let snapshot = AddressCountSnapshot {
            lock_script_hash: "0xdef".to_string(),
            live_cells_count: 7,
            transactions_count: 6,
            recent_activities_count: 4,
            tx_total: 3,
            live_cell_total: 9,
        };

        let details = address_count_mismatch_details("0xabc", &snapshot);
        assert!(details
            .iter()
            .any(|line| line.contains("lock_script_hash mismatch")));
        assert!(details
            .iter()
            .any(|line| line.contains("transactionsCount=6 != recentActivitiesCount=4")));
        assert!(details
            .iter()
            .any(|line| line
                .contains("transactions endpoint total=3 != address transactionsCount=6")));
        assert!(details
            .iter()
            .any(|line| line.contains("live cells endpoint total=9 != address liveCellsCount=7")));
    }

    #[test]
    fn test_normalize_hex_key_handles_uppercase_prefix() {
        assert_eq!(normalize_hex_key("0XABcd"), "abcd");
    }

    fn block_body(number: i64, hash: &str) -> serde_json::Value {
        json!({
            "number": number,
            "hash": hash,
            "parentHash": format!("0x{}", "00".repeat(32)),
            "transactionsCount": 0,
            "proposalsCount": 0,
            "unclesCount": 0,
            "compactTarget": "0x190df964",
            "difficulty": "1",
        })
    }

    /// An anchor that moved mid-walk is `Inconclusive`, whether or not the walk
    /// produced findings. The previous shape returned a *green* result whose
    /// detail line began with the word INCONCLUSIVE, so a run over a reorging
    /// chain exited 0 and counted as a passed check.
    #[test]
    fn dao_status_index_reports_an_anchor_change_as_inconclusive_not_pass() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        let before = format!("0x{}", "11".repeat(32));
        let after = format!("0x{}", "22".repeat(32));

        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/statistics/network"))
                .respond_with(ResponseTemplate::new(200).set_body_json(network_stats_body(100)))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/api/v1/blocks/100"))
                .respond_with(ResponseTemplate::new(200).set_body_json(block_body(100, &before)))
                .up_to_n_times(1)
                .with_priority(1)
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/api/v1/blocks/100"))
                .respond_with(ResponseTemplate::new(200).set_body_json(block_body(100, &after)))
                .with_priority(2)
                .mount(&server)
                .await;
            // No deposits at all: the walk itself finds nothing wrong.
            Mock::given(method("GET"))
                .and(path("/api/v1/dao/deposits"))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_body_json(json!({ "data": [], "nextCursor": null })),
                )
                .mount(&server)
                .await;
        });

        let result = DaoStatusIndexMatchesDeposits
            .run(&mock_ctx(&server), &ProgressReporter::new(None))
            .expect("the check itself must not error on a reorg");

        assert_eq!(result.status, CheckStatus::Inconclusive);
        assert!(!result.passed(), "a moved anchor proves nothing");
        let detail = result.detail.clone().unwrap_or_default();
        assert!(detail.contains("changed hash during the walk"), "{detail}");
    }

    // ---- `.cell` checks: only a 404 means "no deployment" (review #8) ----

    const DOTCELL_CHECK_NAMES: [&str; 4] = [
        "dotcell_ring_integrity",
        "dotcell_id_is_label_hash",
        "dotcell_owner_index_consistency",
        "dotcell_records_hash_parity",
    ];

    fn registered_check(name: &str) -> Box<dyn Check> {
        api_checks()
            .into_iter()
            .find(|check| check.name() == name)
            .unwrap_or_else(|| panic!("missing check {name}"))
    }

    /// The node and the API are one mock server: RPC posts to `/`.
    fn dotcell_ctx(server: &MockServer) -> CheckContext {
        CheckContext {
            rpc_url: Some(server.uri()),
            ..mock_ctx(server)
        }
    }

    fn mount_dotcell_collection_status(
        runtime: &tokio::runtime::Runtime,
        server: &MockServer,
        status: u16,
    ) {
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/assets/identities/dotcell"))
                .respond_with(ResponseTemplate::new(status).set_body_json(json!({
                    "error": "status",
                    "message": format!("fixture status {status}"),
                })))
                .mount(server)
                .await;
        });
    }

    /// Answers the two node calls the records-parity check makes with the
    /// real creating transaction of mainnet name `support` (M2, output 1).
    /// The node's answers for one real name cell: output `index` of `tx`.
    struct DotCellNodeResponder {
        tx: &'static crate::parser::dotcell_fixtures::TxFixture,
        index: usize,
    }

    impl Respond for DotCellNodeResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
            let tx = self.tx;
            let result = match body["method"].as_str().unwrap_or_default() {
                "get_live_cell" => json!({
                    "cell": {"data": {"content": tx.outputs[self.index].data}},
                    "status": "live",
                }),
                "get_transaction" => json!({
                    "transaction": {"hash": tx.tx_hash, "witnesses": tx.witnesses},
                    "tx_status": {"status": "committed"},
                }),
                other => panic!("unexpected RPC method {other}"),
            };
            ResponseTemplate::new(200)
                .set_body_json(json!({"jsonrpc": "2.0", "id": 1, "result": result}))
        }
    }

    /// One real, internally consistent `.cell` deployment with a single live
    /// name, served by every route the four checks read.
    fn mount_dotcell_single_name(runtime: &tokio::runtime::Runtime, server: &MockServer) {
        mount_dotcell_single_name_read(runtime, server, false);
    }

    /// [`mount_dotcell_single_name`]; with `unread`, the name is at its last
    /// readable state (lane "protocol drift", U): its row and detail carry the
    /// unread mark, its detail no live out point, and `/protocol-reads` counts
    /// it and one live cell under the `.cell` type script the read refuses.
    fn mount_dotcell_single_name_read(
        runtime: &tokio::runtime::Runtime,
        server: &MockServer,
        unread: bool,
    ) {
        use crate::parser::test_helpers::real_dotcell as fixture;
        mount_dotcell_name(runtime, server, &fixture::M2_REGISTER_SUPPORT, 1, unread);
    }

    /// [`mount_dotcell_single_name_read`] for output `index` of `tx`, a real
    /// name cell of any first byte the read knows.
    fn mount_dotcell_name(
        runtime: &tokio::runtime::Runtime,
        server: &MockServer,
        tx: &'static crate::parser::dotcell_fixtures::TxFixture,
        index: usize,
        unread: bool,
    ) {
        let data = hex::decode(tx.outputs[index].data.trim_start_matches("0x")).unwrap();
        let name = crate::parser::DotCellParser::parse_name_data(&data).unwrap();
        let id = format!("0x{}", hex::encode(name.id));
        let mark = if unread {
            json!({"blockNumber": 2, "txIndex": 1})
        } else {
            serde_json::Value::Null
        };
        let item = json!({
            "nftId": id,
            "name": format!("{}.cell", name.label),
            "isLive": true,
            "unread": mark,
        });
        let address = "ckb1qfixtureowner";
        runtime.block_on(async {
            let get = |route: &str, body: serde_json::Value| {
                Mock::given(method("GET"))
                    .and(path(format!("/api/v1/{route}")))
                    .respond_with(ResponseTemplate::new(200).set_body_json(body))
            };
            get(
                "assets/identities/dotcell",
                json!({
                    "collectionId": "dotcell",
                    "totalCount": 1,
                    "liveCount": 1,
                    "holdersCount": 1,
                }),
            )
            .mount(server)
            .await;
            get(
                "assets/identities/dotcell/items",
                json!({"data": [item.clone()], "nextCursor": null}),
            )
            .mount(server)
            .await;
            get(
                "assets/identities/dotcell/ring",
                json!({"firstId": id, "liveCount": 1, "unread": null}),
            )
            .mount(server)
            .await;
            get(
                &format!("assets/identities/dotcell/items/{id}"),
                json!({
                    "identityId": id,
                    "label": name.label,
                    "isLive": true,
                    "nextId": format!("0x{}", "00".repeat(20)),
                    "recordsHash": format!("0x{}", hex::encode(name.records_hash)),
                    "liveOutPoint": if unread {
                        serde_json::Value::Null
                    } else {
                        json!({"txHash": tx.tx_hash, "index": index})
                    },
                    "unread": mark,
                }),
            )
            .mount(server)
            .await;
            get(
                "protocol-reads",
                json!({
                    "network": "mainnet",
                    "protocols": [{
                        "familyId": "dotcell-account",
                        "references": [],
                        "unreadableCells": {
                            "total": u64::from(unread),
                            "live": u64::from(unread),
                            "byReason": [],
                        },
                        "unreadItems": i64::from(unread),
                    }],
                }),
            )
            .mount(server)
            .await;
            get(
                "assets/identities/dotcell/holders",
                json!({
                    "data": [{
                        "ownerHashPrefix": format!("0x{}", hex::encode(name.owner.prefix20())),
                        "address": address,
                        "itemCount": 1,
                    }],
                    "nextCursor": null,
                }),
            )
            .mount(server)
            .await;
            get(
                &format!("addresses/{address}/dotcell-names"),
                json!({"data": [{
                    "identityId": id,
                    "label": name.label,
                    "name": format!("{}.cell", name.label),
                    "expiredAt": 1_821_507_678u64,
                }], "nextCursor": null}),
            )
            .mount(server)
            .await;
            Mock::given(method("POST"))
                .and(path("/"))
                .respond_with(DotCellNodeResponder { tx, index })
                .mount(server)
                .await;
        });
    }

    /// A network with no `.cell` deployment answers 404 on the collection:
    /// that, and only that, is "not applicable".
    #[test]
    fn dotcell_checks_are_not_applicable_on_a_404_collection() {
        for name in DOTCELL_CHECK_NAMES {
            let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
            let server = runtime.block_on(MockServer::start());
            mount_dotcell_collection_status(&runtime, &server, 404);

            let check = registered_check(name);
            let completed = execute_check(
                check.as_ref(),
                &dotcell_ctx(&server),
                &ProgressReporter::new(None),
            );
            assert_eq!(completed.status, CheckStatus::NotApplicable, "{name}");
            let reason = completed.status_reason.unwrap_or_default();
            assert!(reason.contains("404"), "{name}: {reason}");
        }
    }

    /// A 500 on the collection is a broken API, never an absent protocol: the
    /// check must end Error, not a vacuous pass over zero items.
    #[test]
    fn dotcell_checks_error_on_a_500_collection() {
        for name in DOTCELL_CHECK_NAMES {
            let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
            let server = runtime.block_on(MockServer::start());
            mount_dotcell_collection_status(&runtime, &server, 500);

            let check = registered_check(name);
            let completed = execute_check(
                check.as_ref(),
                &dotcell_ctx(&server),
                &ProgressReporter::new(None),
            );
            assert_eq!(completed.status, CheckStatus::Error, "{name}");
            let reason = completed.status_reason.unwrap_or_default();
            assert!(reason.contains("500"), "{name}: {reason}");
        }
    }

    /// A deployment that answers 200 is verified item by item.
    #[test]
    fn dotcell_checks_run_on_a_200_collection() {
        for name in DOTCELL_CHECK_NAMES {
            let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
            let server = runtime.block_on(MockServer::start());
            mount_dotcell_single_name(&runtime, &server);

            let check = registered_check(name);
            let completed = execute_check(
                check.as_ref(),
                &dotcell_ctx(&server),
                &ProgressReporter::new(None),
            );
            let result = completed.result.expect("a completed run has a result");
            assert_eq!(
                completed.status,
                CheckStatus::Pass,
                "{name}: {:?} {:?}",
                completed.status_reason,
                result.findings
            );
            assert_eq!(result.items_checked, 1, "{name}");
        }
    }

    /// Lane "protocol drift", V: the four `.cell` checks hold on names of data
    /// layout 4 and on first bytes with the high bit: their ids, `next`, the
    /// records hash at `[1..33]` and the owner's 20-byte prefix the holders
    /// and name-list routes key by are where they are under layout 3. Real
    /// cells: `up1127consent` in layout 4 (T10, 0x04), `deedctl1128` (T21,
    /// 0x84) and `v3-first-name` (T22, 0x83).
    #[test]
    fn dotcell_checks_pass_on_names_of_layout_4_and_with_the_first_bytes_high_bit() {
        use crate::parser::test_helpers::real_dotcell as fixture;
        for (tx, index) in [
            (&fixture::T10_EDIT_INTO_LAYOUT_4, 0),
            (&fixture::T21_EDIT_RECORDS_04_TO_84, 0),
            (&fixture::T22_EDIT_RECORDS_BY_MANAGER_03_TO_83, 0),
        ] {
            for name in DOTCELL_CHECK_NAMES {
                let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
                let server = runtime.block_on(MockServer::start());
                mount_dotcell_name(&runtime, &server, tx, index, false);
                let check = registered_check(name);
                let completed = execute_check(
                    check.as_ref(),
                    &dotcell_ctx(&server),
                    &ProgressReporter::new(None),
                );
                let result = completed.result.expect("a completed run has a result");
                assert_eq!(
                    completed.status,
                    CheckStatus::Pass,
                    "{}, {name}: {:?} {:?}",
                    tx.label,
                    completed.status_reason,
                    result.findings
                );
                assert_eq!(result.items_checked, 1, "{}, {name}", tx.label);
            }
        }
    }

    /// Lane "protocol drift", U: where the read has not read part of `.cell`
    /// (a name at its last readable state, a live cell it refuses), the ring
    /// walk and the records parity cannot conclude (`inconclusive`, naming
    /// the counts), never a `fail` that sends a reader after an indexing bug;
    /// the id and the owner counters still conclude over the rows, saying
    /// how many names they checked at their last readable state.
    #[test]
    fn dotcell_checks_where_the_read_has_not_read_part_of_dotcell() {
        for (name, expected, words) in [
            (
                "dotcell_ring_integrity",
                CheckStatus::Inconclusive,
                "1 .cell names are at the last state this explorer read",
            ),
            (
                "dotcell_records_hash_parity",
                CheckStatus::Inconclusive,
                "1 live names at the last state this explorer read",
            ),
            (
                "dotcell_id_is_label_hash",
                CheckStatus::Pass,
                "1 of the names checked are at the last state this explorer read",
            ),
            (
                "dotcell_owner_index_consistency",
                CheckStatus::Pass,
                "1 of the names checked are at the last state this explorer read",
            ),
        ] {
            let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
            let server = runtime.block_on(MockServer::start());
            mount_dotcell_single_name_read(&runtime, &server, true);
            let check = registered_check(name);
            let completed = execute_check(
                check.as_ref(),
                &dotcell_ctx(&server),
                &ProgressReporter::new(None),
            );
            assert_eq!(
                completed.status, expected,
                "{name}: {:?} {:?}",
                completed.status_reason, completed.result
            );
            let said = completed
                .status_reason
                .clone()
                .or_else(|| completed.result.as_ref().and_then(|r| r.detail.clone()))
                .unwrap_or_default();
            assert!(said.contains(words), "{name}: {said}");
        }
    }

    /// F11 (lane U, fourth dispatch): `registered: false` is a binary the
    /// registry lists nowhere (the binary's own family is the protocol's) or
    /// another family's binary; each is said by a sentence true of it, and
    /// the detail counts the two apart. Both leave the check inconclusive.
    #[test]
    fn f11_counts_an_unlisted_binary_and_another_familys_binary_apart() {
        let reference = |code: &str, binary: &str, family: &str| {
            json!({
                "codeHash": code,
                "hashType": "type",
                "binary": {
                    "versionHash": binary,
                    "registered": false,
                    "familyId": family,
                    "codeCell": {"txHash": "0xb1", "outputIndex": 0, "blockNumber": 7},
                },
            })
        };
        let quiet = json!({"total": 0, "live": 0, "byReason": []});
        let answer: ProtocolReadsAnswer = serde_json::from_value(json!({
            "network": "testnet",
            "protocols": [
                {
                    "familyId": "dotcell-account",
                    "references": [reference("0xe070", "0x4e4e", "dotcell-account")],
                    "unreadableCells": quiet,
                    "unreadItems": 0,
                },
                {
                    "familyId": "m-nft",
                    "references": [reference("0x2a2a", "0x50bd", "xudt")],
                    "unreadableCells": quiet,
                    "unreadItems": 0,
                },
            ],
        }))
        .unwrap();
        let verdict = protocol_binaries_verdict(&answer).unwrap();
        assert_eq!(verdict.status, CheckStatus::Inconclusive, "{verdict:?}");
        assert_eq!((verdict.items_checked, verdict.items_failed), (2, 0));
        assert_eq!(
            verdict.detail.as_deref(),
            Some(
                "1 of 2 item-protocol Type ID references run a binary the registry does not \
                 list and 1 another family's binary; this explorer's reading of their cells \
                 was not checked against it"
            )
        );
        let details: Vec<&str> = verdict
            .findings
            .iter()
            .map(|finding| finding.details[0].as_str())
            .collect();
        assert_eq!(
            details,
            vec![
                "runs the binary 0x4e4e (code cell 0xb1:0, created at block 7), which the \
                 registry does not list: this explorer's reading of dotcell-account cells was \
                 not checked against it",
                "runs xudt's binary 0x50bd (code cell 0xb1:0, created at block 7): this \
                 explorer's reading of m-nft cells was not checked against it",
            ]
        );
    }

    /// F12: no live cell the read refuses passes; a live one fails, one
    /// finding per (protocol, reason) with how many are live and the first
    /// live one; an answer whose counts do not add up is refused.
    #[test]
    fn f12_fails_on_a_live_cell_an_item_protocols_read_refuses() {
        let answer = |total: u64,
                      live: u64,
                      first_live: serde_json::Value|
         -> ProtocolReadsAnswer {
            serde_json::from_value(json!({
                    "network": "testnet",
                    "protocols": [{
                        "familyId": "dotcell-account",
                        "references": [],
                        "unreadableCells": {
                            "total": total,
                            "live": live,
                            "byReason": if total == 0 { json!([]) } else { json!([{
                                "protocol": ".cell name",
                                // The words the route says of a stored first
                                // byte the read does not know (lane
                                // "protocol drift", V: it quoted layout 4's,
                                // which the read reads now).
                                "reason": "dotcell first byte 0x05 unsupported (the read knows 0x03, 0x04, 0x83, 0x84)",
                                "total": total,
                                "live": live,
                                "firstLive": first_live,
                            }]) },
                        },
                        "unreadItems": 1,
                    }],
                }))
                .unwrap()
        };
        let pass = protocol_cells_verdict(&answer(0, 0, serde_json::Value::Null)).unwrap();
        assert_eq!(pass.status, CheckStatus::Pass);
        let spent = protocol_cells_verdict(&answer(3, 0, serde_json::Value::Null)).unwrap();
        assert_eq!(spent.status, CheckStatus::Pass);
        assert!(spent.detail.unwrap().contains("(3 such cells, all spent)"));
        let first = json!({
            "blockNumber": 23_206_788,
            "txIndex": 1,
            "txHash": format!("0x{}", "13".repeat(32)),
            "outputIndex": 0,
        });
        let fail = protocol_cells_verdict(&answer(5, 2, first)).unwrap();
        assert_eq!(fail.status, CheckStatus::Fail);
        assert_eq!(fail.findings.len(), 1);
        assert_eq!(
            fail.findings[0].entity,
            "dotcell-account · dotcell first byte 0x05 unsupported (the read knows 0x03, 0x04, 0x83, 0x84)"
        );
        assert_eq!(
            fail.findings[0].details,
            vec![format!(
                "2 live cells under the dotcell-account type script are ones this explorer's \
                 read of .cell name refuses (5 ever); the first live one: 0x{}:0 at block \
                 23206788",
                "13".repeat(32)
            )]
        );
        assert!(protocol_cells_verdict(&answer(1, 2, serde_json::Value::Null)).is_err());
        assert!(protocol_cells_verdict(&answer(2, 1, serde_json::Value::Null)).is_err());
    }

    /// Both checks size their sample from `--sample-count`; at 0 they used to
    /// pass over an empty selection. Declaring it hands 0 to the framework,
    /// which refuses the run instead of reporting a vacuous Pass.
    #[test]
    fn sample_count_readers_refuse_a_zero_sample() {
        for name in [
            "participant_rows_consistency",
            "dotcell_records_hash_parity",
        ] {
            let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
            let server = runtime.block_on(MockServer::start());
            mount_dotcell_single_name(&runtime, &server);
            let ctx = CheckContext {
                sample_count: 0,
                ..dotcell_ctx(&server)
            };
            let check = registered_check(name);
            assert!(check.requires_sampling(), "{name}");
            let completed = execute_check(check.as_ref(), &ctx, &ProgressReporter::new(None));
            assert_eq!(completed.status, CheckStatus::Error, "{name}");
            assert!(
                completed
                    .status_reason
                    .unwrap_or_default()
                    .contains("--sample-count 0"),
                "{name}"
            );
        }
    }

    /// Lane feed (ruling 14 of gate P): a feed row sends in full only the parties it draws, so
    /// `participant_rows_consistency` reads EVERY party of each sampled activity from the
    /// transaction's own activity (which draws them all), holds the feed row's
    /// `participantCount` and `partyIds` against them, and looks each one up. Eight parties, five
    /// drawn on the feed: a party the feed does not draw whose own index lacks the transaction
    /// is a finding naming it; ids or a count that disagree with the transaction's parties are a
    /// finding; every party found passes, one item a sampled activity as before.
    #[test]
    fn participant_rows_check_reads_every_party_not_only_the_drawn() {
        const TX: &str = "0x5555555555555555555555555555555555555555555555555555555555555555";
        let lock = |i: usize| format!("0x{i:02x}{}", "ab".repeat(31));
        let party =
            |i: usize| json!({ "lockHash": lock(i), "lockHashPrefix": null, "itemDeltas": [] });
        let ids = |n: usize| -> Vec<serde_json::Value> {
            (0..n)
                .map(|i| json!([lock(i)[..42].to_string(), 0]))
                .collect()
        };
        let run = |feed_ids: Vec<serde_json::Value>, missing: Option<usize>| {
            let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
            let server = runtime.block_on(MockServer::start());
            runtime.block_on(async {
                let get = |route: String, body: serde_json::Value| {
                    Mock::given(method("GET"))
                        .and(path(format!("/api/v1/{route}")))
                        .respond_with(ResponseTemplate::new(200).set_body_json(body))
                };
                get(
                    "activities".into(),
                    json!({"data": [{
                        "txHash": TX,
                        "blockNumber": 9,
                        "participantCount": 8,
                        "partyIds": feed_ids,
                        "feePayer": null,
                        "items": [],
                        "participants": (0..5).map(party).collect::<Vec<_>>(),
                    }], "nextCursor": null}),
                )
                .mount(&server)
                .await;
                get(
                    format!("transactions/{TX}/activity"),
                    json!({
                        "txHash": TX,
                        "blockNumber": 9,
                        "participantCount": 8,
                        "partyIds": ids(8),
                        "feePayer": null,
                        "participants": (0..8).map(party).collect::<Vec<_>>(),
                    }),
                )
                .mount(&server)
                .await;
                for i in 0..8 {
                    let rows = if missing == Some(i) {
                        json!([])
                    } else {
                        json!([{ "txHash": TX }])
                    };
                    get(
                        format!("addresses/{}/transactions", lock(i)),
                        json!({"data": rows, "nextCursor": null}),
                    )
                    .mount(&server)
                    .await;
                }
            });
            let check = registered_check("participant_rows_consistency");
            let completed = execute_check(
                check.as_ref(),
                &mock_ctx(&server),
                &ProgressReporter::new(None),
            );
            let result = completed.result.expect("a completed run has a result");
            (completed.status, result)
        };

        let (status, result) = run(ids(8), None);
        assert_eq!(status, CheckStatus::Pass, "{:?}", result.findings);
        assert_eq!(result.items_checked, 1);

        // party 7 is not drawn on the feed; its own index lacks the transaction
        let (status, result) = run(ids(8), Some(7));
        assert_eq!(status, CheckStatus::Fail, "{:?}", result.findings);
        assert_eq!(result.findings.len(), 1, "{:?}", result.findings);
        assert_eq!(result.findings[0].entity, format!("lock_hash={}", lock(7)));

        // the feed row names seven of the eight parties it counts
        let (status, result) = run(ids(7), None);
        assert_eq!(status, CheckStatus::Fail, "{:?}", result.findings);
        assert_eq!(result.findings[0].entity, format!("tx={TX}"));
        assert!(
            result.findings[0].details[0].contains("partyIds"),
            "{:?}",
            result.findings
        );
    }

    /// Lane feed, part 4: a row states its items once (`items`), computed by the route from every
    /// party, and draws no party for moving one; the check holds that statement against every
    /// party of the transaction's own activity: each item once in the order it first appears, its
    /// movement, how many parties' holdings changed (each party's deltas netted first) and a
    /// token's amount moved (the larger of what holders gained and gave). A statement right in
    /// all passes; a wrong amount, mover count or movement is a finding naming the transaction.
    /// The verifier's sums of token amounts are exact past a u128 (a transaction's amounts of one
    /// token can sum past one): two u128::MAX make 2^129 − 2, written back in full.
    #[test]
    fn wide_amounts_sum_past_a_u128_exactly() {
        let max = Wide::parse(&u128::MAX.to_string()).unwrap();
        let twice = max.add(max).unwrap();
        assert_eq!(twice.decimal(), "680564733841876926926749214863536422910");
        assert_eq!(twice.sub(max), max);
        assert!(twice > max);
        assert_eq!(Wide::parse("0").unwrap().decimal(), "0");
        assert!(Wide::parse("-1").is_err());
    }

    #[test]
    fn participant_rows_check_holds_the_row_items_against_every_party() {
        const TX: &str = "0x6666666666666666666666666666666666666666666666666666666666666666";
        let t = format!("0x{}", "71".repeat(32));
        let u = format!("0x{}", "72".repeat(32));
        let o = format!("0x{}", "73".repeat(32));
        let lock = |i: usize| format!("0x{i:02x}{}", "cd".repeat(31));
        let token = |id: &str, delta: &str| json!({ "kind": "token", "typeScriptHash": id, "delta": delta });
        // T: 0 gives 10, 1 and 2 take 4 and 6; O: 3 gains an object no one gave; U: 4 gives 5 from
        // one cell and takes 3 back in another (−2), 5 takes 2
        let deltas = [
            json!([token(&t, "-10")]),
            json!([token(&t, "4")]),
            json!([token(&t, "6")]),
            json!([{ "kind": "object", "objectId": o, "delta": 1 }]),
            json!([token(&u, "-5"), token(&u, "3")]),
            json!([token(&u, "2")]),
        ];
        let stated = |t_amount: &str, o_movement: &str, u_parties: usize| {
            json!([
                { "kind": "token", "typeScriptHash": t, "movement": "transfer", "amount": t_amount, "parties": 3 },
                { "kind": "object", "objectId": o, "movement": o_movement, "parties": 1 },
                { "kind": "token", "typeScriptHash": u, "movement": "transfer", "amount": "2", "parties": u_parties },
            ])
        };
        let run = |items: serde_json::Value| {
            let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
            let server = runtime.block_on(MockServer::start());
            let parties: Vec<serde_json::Value> = deltas
                .iter()
                .enumerate()
                .map(|(i, d)| json!({ "lockHash": lock(i), "lockHashPrefix": null, "itemDeltas": d }))
                .collect();
            let ids: Vec<serde_json::Value> = (0..6)
                .map(|i| json!([lock(i)[..42].to_string(), 1]))
                .collect();
            runtime.block_on(async {
                let get = |route: String, body: serde_json::Value| {
                    Mock::given(method("GET"))
                        .and(path(format!("/api/v1/{route}")))
                        .respond_with(ResponseTemplate::new(200).set_body_json(body))
                };
                get(
                    "activities".into(),
                    json!({"data": [{
                        "txHash": TX,
                        "blockNumber": 9,
                        "participantCount": 6,
                        "partyIds": ids,
                        "feePayer": null,
                        "items": items,
                        "participants": parties[..5].to_vec(),
                    }], "nextCursor": null}),
                )
                .mount(&server)
                .await;
                get(
                    format!("transactions/{TX}/activity"),
                    json!({
                        "txHash": TX,
                        "participantCount": 6,
                        "partyIds": ids,
                        "feePayer": null,
                        "items": items,
                        "participants": parties,
                    }),
                )
                .mount(&server)
                .await;
                for i in 0..6 {
                    get(
                        format!("addresses/{}/transactions", lock(i)),
                        json!({"data": [{ "txHash": TX }], "nextCursor": null}),
                    )
                    .mount(&server)
                    .await;
                }
            });
            let check = registered_check("participant_rows_consistency");
            let completed = execute_check(
                check.as_ref(),
                &mock_ctx(&server),
                &ProgressReporter::new(None),
            );
            let result = completed.result.expect("a completed run has a result");
            (completed.status, result)
        };

        let (status, result) = run(stated("10", "mint", 2));
        assert_eq!(status, CheckStatus::Pass, "{:?}", result.findings);
        for wrong in [
            stated("9", "mint", 2),
            stated("10", "transfer", 2),
            stated("10", "mint", 3),
        ] {
            let (status, result) = run(wrong.clone());
            assert_eq!(status, CheckStatus::Fail, "{wrong}: {:?}", result.findings);
            assert_eq!(result.findings.len(), 1, "{:?}", result.findings);
            assert_eq!(result.findings[0].entity, format!("tx={TX}"));
            assert!(
                result.findings[0].details[0].contains("items"),
                "{:?}",
                result.findings
            );
        }
    }

    /// An owner holding more names than one `dotcell-names` page must be read
    /// to the end before its list is compared with its counter. The address
    /// endpoint returns `identityId`, `label`, `name`, and `expiredAt`, not the
    /// collection items' `nftId` and `isLive` fields.
    #[test]
    fn dotcell_owner_index_pages_through_an_owners_names() {
        const NAMES: usize = 101;
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        let address = "ckb1qfixturebigowner";
        let item = |i: usize| {
            json!({
                "identityId": format!("0x{i:040x}"),
                "label": format!("name{i}"),
                "name": format!("name{i}.cell"),
                "expiredAt": 1_821_507_678u64,
            })
        };
        let first_page: Vec<_> = (0..100).map(item).collect();
        let second_page: Vec<_> = (100..NAMES).map(item).collect();
        let cursor = format!("0x{:040x}", 99);
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/assets/identities/dotcell"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "collectionId": "dotcell",
                    "totalCount": NAMES,
                    "liveCount": NAMES,
                    "holdersCount": 1,
                })))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/api/v1/assets/identities/dotcell/holders"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "data": [{
                        "ownerHashPrefix": format!("0x{}", "ab".repeat(20)),
                        "address": address,
                        "itemCount": NAMES,
                    }],
                    "nextCursor": null,
                })))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path(format!("/api/v1/addresses/{address}/dotcell-names")))
                .and(query_param("cursor", cursor.as_str()))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "data": second_page,
                    "nextCursor": null,
                })))
                .with_priority(1)
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path(format!("/api/v1/addresses/{address}/dotcell-names")))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "data": first_page,
                    "nextCursor": cursor,
                })))
                .mount(&server)
                .await;
            // No name at its last readable state (lane "protocol drift", U).
            Mock::given(method("GET"))
                .and(path("/api/v1/protocol-reads"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "network": "mainnet",
                    "protocols": [{
                        "familyId": "dotcell-account",
                        "references": [],
                        "unreadableCells": {"total": 0, "live": 0, "byReason": []},
                        "unreadItems": 0,
                    }],
                })))
                .mount(&server)
                .await;
        });

        let result = registered_check("dotcell_owner_index_consistency")
            .run(&dotcell_ctx(&server), &ProgressReporter::new(None))
            .unwrap();
        assert_eq!(
            result.status,
            CheckStatus::Pass,
            "an owner's second page of names must be read: {:?}",
            result.findings
        );
    }

    #[test]
    fn dotcell_owner_index_rejects_a_wrong_count_or_malformed_name() {
        for (data, expected_status) in [
            (json!([]), CheckStatus::Fail),
            (json!([{"name": "support.cell"}]), CheckStatus::Error),
        ] {
            let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
            let server = runtime.block_on(MockServer::start());
            mount_dotcell_single_name(&runtime, &server);
            runtime.block_on(async {
                Mock::given(method("GET"))
                    .and(path("/api/v1/addresses/ckb1qfixtureowner/dotcell-names"))
                    .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                        "data": data,
                        "nextCursor": null,
                    })))
                    .with_priority(1)
                    .mount(&server)
                    .await;
            });

            let check = registered_check("dotcell_owner_index_consistency");
            let completed = execute_check(
                check.as_ref(),
                &dotcell_ctx(&server),
                &ProgressReporter::new(None),
            );
            assert_eq!(completed.status, expected_status);
            if expected_status == CheckStatus::Fail {
                let result = completed.result.unwrap();
                assert!(
                    result.findings[0].details[0].contains("address lists 0 names, counter says 1")
                );
            } else {
                assert!(completed.status_reason.unwrap().contains("identityId"));
            }
        }
    }

    // ── address_cellbase_count_consistency ─────────────────────────────────

    const CELLBASE_MINER: &str = "ckb1qcellbaseminer";

    fn cellbase_hash() -> String {
        format!("0x{}", "cb".repeat(32))
    }

    fn address_tx_row(byte: u8, block: Option<i64>, is_cellbase: bool) -> serde_json::Value {
        json!({
            "txHash": format!("0x{}", format!("{byte:02x}").repeat(32)),
            "blockNumber": block,
            "isCellbase": is_cellbase,
        })
    }

    /// Every sampled block (tip 100) was mined by `CELLBASE_MINER`, whose
    /// reward is paid at block 50 by `cellbase_hash()`. Returns the call
    /// counter of the miner's full (cursor-less) transaction listing.
    fn mount_cellbase_count_fixture(
        runtime: &tokio::runtime::Runtime,
        server: &MockServer,
        transactions_count: i64,
        activities_total: i64,
        rows_at_paid_block: serde_json::Value,
        full_listing: serde_json::Value,
    ) -> Arc<AtomicUsize> {
        use wiremock::matchers::{path_regex, query_param_is_missing};
        let full_listing_calls = Arc::new(AtomicUsize::new(0));
        let base = format!("/api/v1/addresses/{CELLBASE_MINER}");
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path_regex(r"^/api/v1/blocks/[0-9]+$"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "minerAddress": CELLBASE_MINER,
                    "miningRewardTxHash": cellbase_hash(),
                    "rewardPaidAtBlock": 50,
                })))
                .mount(server)
                .await;
            Mock::given(method("GET"))
                .and(path(format!("{base}/transactions")))
                .and(query_param("cursor", "51:0"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "data": rows_at_paid_block,
                    "nextCursor": null,
                })))
                .mount(server)
                .await;
            Mock::given(method("GET"))
                .and(path(format!("{base}/transactions")))
                .and(query_param_is_missing("cursor"))
                .respond_with(RepeatingPageResponder {
                    calls: full_listing_calls.clone(),
                    page: json!({ "data": full_listing, "nextCursor": null }),
                })
                .mount(server)
                .await;
            Mock::given(method("GET"))
                .and(path(base.clone()))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "lockScriptHash": format!("0x{}", "aa".repeat(32)),
                    "liveCellsCount": 1,
                    "transactionsCount": transactions_count,
                    "recentActivitiesCount": transactions_count,
                })))
                .mount(server)
                .await;
            Mock::given(method("GET"))
                .and(path(format!("{base}/activities")))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "data": [],
                    "total": activities_total,
                    "nextCursor": null,
                })))
                .mount(server)
                .await;
        });
        mount_static_network_tip(runtime, server, 100);
        full_listing_calls
    }

    /// A bounded miner whose activity total leaves exactly its cellbase rows:
    /// three committed transactions, two of them cellbases (one the sampled
    /// reward), one activity. The page-one pool row is not a committed row.
    fn bounded_miner_rows() -> (serde_json::Value, serde_json::Value) {
        let at_paid = json!([address_tx_row(0x45, Some(50), false), {
            "txHash": cellbase_hash(), "blockNumber": 50, "isCellbase": true,
        }]);
        let full = json!([
            address_tx_row(0xee, None, false),
            address_tx_row(0x45, Some(50), false),
            { "txHash": cellbase_hash(), "blockNumber": 50, "isCellbase": true },
            address_tx_row(0x40, Some(40), true),
        ]);
        (at_paid, full)
    }

    #[test]
    fn cellbase_count_check_passes_when_the_counter_equals_the_cellbase_rows() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        let (at_paid, full) = bounded_miner_rows();
        let calls = mount_cellbase_count_fixture(&runtime, &server, 3, 1, at_paid, full);
        let mut ctx = mock_ctx(&server);
        ctx.sample_count = 1;
        let result = AddressCellbaseCountConsistency
            .run(&ctx, &ProgressReporter::new(None))
            .expect("check runs");
        assert!(result.passed(), "{:?}", result.findings);
        assert_eq!(result.items_checked, 1);
        assert!(
            result
                .detail
                .as_deref()
                .is_some_and(|d| d.contains("1 miners counted exactly")),
            "{:?}",
            result.detail
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn cellbase_count_check_flags_a_counter_that_disagrees_with_the_cellbase_rows() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        let (at_paid, full) = bounded_miner_rows();
        // Activity total 2 declares one cellbase; the index holds two.
        mount_cellbase_count_fixture(&runtime, &server, 3, 2, at_paid, full);
        let mut ctx = mock_ctx(&server);
        ctx.sample_count = 1;
        let result = AddressCellbaseCountConsistency
            .run(&ctx, &ProgressReporter::new(None))
            .expect("check runs");
        assert!(!result.passed());
        assert!(
            result.findings[0].details.iter().any(|d| d.contains(
                "persisted cellbase count 1 (transactionsCount 3 - activities total 2) != 2 cellbase rows"
            )),
            "{:?}",
            result.findings
        );
    }

    #[test]
    fn cellbase_count_check_flags_a_missing_reward_row_without_paging_a_large_miner() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        // The listing at the paying block holds no cellbase: it jumps to block 49.
        let at_paid = json!([address_tx_row(0x49, Some(49), true)]);
        let calls =
            mount_cellbase_count_fixture(&runtime, &server, 4_727_769, 1_682, at_paid, json!([]));
        let mut ctx = mock_ctx(&server);
        ctx.sample_count = 1;
        let result = AddressCellbaseCountConsistency
            .run(&ctx, &ProgressReporter::new(None))
            .expect("check runs");
        assert!(!result.passed());
        assert!(
            result.findings[0]
                .details
                .iter()
                .any(|d| d.contains("is not a cellbase row of its miner's transaction index")),
            "{:?}",
            result.findings
        );
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "a miner above the bound is never paged in full"
        );
    }

    // ── token_live_cells_consistency ──────────────────────────────────────

    /// Serves `/cells/live?type_script_hash=…` for one token: `cells` rows of
    /// `(tx byte, type script hash)`, paged by `limit` with an index cursor.
    struct FakeTypeIndex {
        cells: Vec<(u8, String)>,
    }

    impl Respond for FakeTypeIndex {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let query: HashMap<String, String> = request.url.query_pairs().into_owned().collect();
            let limit: usize = query["limit"].parse().unwrap();
            let start: usize = query.get("cursor").map_or(0, |c| c.parse().unwrap());
            let page: Vec<serde_json::Value> = self
                .cells
                .iter()
                .skip(start)
                .take(limit)
                .map(|(tx, type_hash)| {
                    json!({ "txHash": format!("0x{}", hex::encode([*tx; 32])), "outputIndex": 0,
                            "capacity": "100", "typeScriptHash": type_hash })
                })
                .collect();
            let next = (start + limit < self.cells.len()).then(|| (start + limit).to_string());
            ResponseTemplate::new(200).set_body_json(json!({ "data": page, "nextCursor": next }))
        }
    }

    /// One token whose persisted count is `stored` and whose type index lists
    /// `cells` (count, then any row whose type differs).
    fn run_token_live_cells_check(stored: i64, cells: Vec<(u8, String)>) -> CompletedCheck {
        let token = format!("0x{}", "71".repeat(32));
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let server = runtime.block_on(MockServer::start());
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/tokens"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "data": [{ "typeScriptHash": token, "cellsCount": stored }],
                    "nextCursor": null
                })))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path(format!("/api/v1/tokens/{token}")))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_body_json(json!({ "typeScriptHash": token, "cellsCount": stored })),
                )
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/api/v1/cells/live"))
                .and(query_param("type_script_hash", token.as_str()))
                .respond_with(FakeTypeIndex { cells })
                .mount(&server)
                .await;
        });
        execute_check(
            registered_check("token_live_cells_consistency").as_ref(),
            &mock_ctx(&server),
            &ProgressReporter::new(None),
        )
    }

    fn token_cells(count: u8) -> Vec<(u8, String)> {
        (0..count)
            .map(|tx| (tx, format!("0x{}", "71".repeat(32))))
            .collect()
    }

    #[test]
    fn token_live_cells_check_passes_when_the_count_matches_the_type_index() {
        // 250 cells span three pages of the listing.
        let completed = run_token_live_cells_check(250, token_cells(250));
        let result = completed.result.expect("a completed run has a result");
        assert_eq!(completed.status, CheckStatus::Pass, "{:?}", result.findings);
        assert_eq!(result.items_checked, 1);
    }

    #[test]
    fn token_live_cells_check_fails_naming_the_token_on_a_drifted_count_or_a_foreign_row() {
        let token = format!("0x{}", "71".repeat(32));
        // The persisted count says 3; the index lists two of the token's cells.
        let completed = run_token_live_cells_check(3, token_cells(2));
        assert_eq!(completed.status, CheckStatus::Fail);
        let findings = completed.result.expect("result").findings;
        assert_eq!(findings[0].entity, format!("token={token}"));
        assert!(
            findings[0]
                .details
                .iter()
                .any(|d| d == "persisted cellsCount=3 != live cells behind the type index=2"),
            "{:?}",
            findings[0].details
        );

        // A listed row whose payload carries another type script.
        let mut cells = token_cells(2);
        cells[1].1 = format!("0x{}", "55".repeat(32));
        let completed = run_token_live_cells_check(2, cells);
        assert_eq!(completed.status, CheckStatus::Fail);
        let findings = completed.result.expect("result").findings;
        assert!(
            findings[0]
                .details
                .iter()
                .any(|d| d.starts_with("type index lists cell 0x0101") && d.contains("5555")),
            "{:?}",
            findings[0].details
        );
    }

    // ── activity_recognized_types_match_cells ────────────────────────────

    const C7_DAO_CODE: &str = "0x82d76d1b75fe2fd9a27dfbaa65a039221a380d76c926f378d3f81cf3e7e13f2e";

    fn c7_script(code_hash: &str, hash_type: &str) -> serde_json::Value {
        json!({ "codeHash": code_hash, "hashType": hash_type, "args": "0x" })
    }

    fn c7_lock() -> serde_json::Value {
        c7_script(
            "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8",
            "type",
        )
    }

    /// Serves `/activities` as one activity stating `recognized` and its
    /// `/transactions/{hash}` with an input of type `input_type` and outputs of
    /// the types `output_types`.
    fn run_recognized_types_check(
        recognized: serde_json::Value,
        input_type: serde_json::Value,
        output_types: &[serde_json::Value],
    ) -> CompletedCheck {
        let tx = format!("0x{}", "c7".repeat(32));
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let server = runtime.block_on(MockServer::start());
        let outputs: Vec<_> = output_types
            .iter()
            .map(|t| json!({ "lock": c7_lock(), "type": t }))
            .collect();
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/activities"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "data": [{ "txHash": tx, "blockNumber": 100, "recognizedTypes": recognized }],
                    "nextCursor": null, "hasMore": false, "limit": 10
                })))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path(format!("/api/v1/{}", transaction_cells_path(&tx))))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "inputs": [{ "lock": c7_lock(), "type": input_type }],
                    "outputs": outputs,
                })))
                .mount(&server)
                .await;
        });
        execute_check(
            registered_check("activity_recognized_types_match_cells").as_ref(),
            &mock_ctx(&server),
            &ProgressReporter::new(None),
        )
    }

    /// A DAO deposit's input carries no type, its outputs the DAO's (twice) and an unrecognised
    /// type: the row states the DAO's code once, and the unrecognised one is no recognised type.
    #[test]
    fn recognized_types_check_passes_when_the_row_states_the_cells_recognised_codes() {
        let completed = run_recognized_types_check(
            json!([{ "typeCodeHash": C7_DAO_CODE, "typeHashType": "type", "scriptName": null }]),
            serde_json::Value::Null,
            &[
                c7_script(C7_DAO_CODE, "type"),
                c7_script(C7_DAO_CODE, "type"),
                c7_script(&format!("0x{}", "3a".repeat(32)), "type"),
            ],
        );
        let result = completed.result.expect("a completed run has a result");
        assert_eq!(completed.status, CheckStatus::Pass, "{:?}", result.findings);
        assert_eq!(result.items_checked, 1);
    }

    /// A store synced before the list reads as a row in which no recognised type ran: the DAO's
    /// code on the cells, none on the row, is a finding naming the transaction and the code.
    #[test]
    fn recognized_types_check_fails_on_a_row_that_states_none_of_its_cells_codes() {
        let completed = run_recognized_types_check(json!([]), c7_script(C7_DAO_CODE, "type"), &[]);
        let result = completed.result.expect("a completed run has a result");
        assert_eq!(completed.status, CheckStatus::Fail);
        assert_eq!(
            result.findings[0].entity,
            format!("tx=0x{} (block 100)", "c7".repeat(32))
        );
        assert_eq!(
            result.findings[0].details,
            vec![format!(
                "recognised type {C7_DAO_CODE} by type ran on a cell, but the row does not state it"
            )]
        );
    }

    /// A row that states a code no cell of its transaction carries is a finding too.
    #[test]
    fn recognized_types_check_fails_on_a_code_no_cell_carries() {
        let other = format!("0x{}", "4a".repeat(32));
        let completed = run_recognized_types_check(
            json!([{ "typeCodeHash": other, "typeHashType": "data1", "scriptName": null }]),
            serde_json::Value::Null,
            &[],
        );
        let result = completed.result.expect("a completed run has a result");
        assert_eq!(completed.status, CheckStatus::Fail);
        assert_eq!(
            result.findings[0].details,
            vec![format!(
                "the row states {other} by data1, which no input or output of the transaction carries as a recognised type"
            )]
        );
    }

    /// At the merge into resync/final (protocols by their pair): a code is recognised by its pair,
    /// the one registry's question. The Nervos DAO is its consensus reference alone (by type), so
    /// a cell under the DAO's code hash by data1 runs no recognised type: a row that states none
    /// for it passes, as the builder records none.
    #[test]
    fn recognized_types_check_reads_a_code_by_its_pair() {
        let completed = run_recognized_types_check(
            json!([]),
            c7_script(C7_DAO_CODE, "data1"),
            &[c7_script(C7_DAO_CODE, "data1")],
        );
        let result = completed.result.expect("a completed run has a result");
        assert_eq!(completed.status, CheckStatus::Pass, "{:?}", result.findings);
    }

    /// did:ckb, mainnet, by type (`docs/metadata/scripts/did-ckb.toml`).
    const C7_DID_CKB_CODE: &str =
        "0x4a06164dc34dccade5afe3e847a97b6db743e79f5477fa3295acf02849c5984a";

    /// A cell under the did:ckb type script with these type args, as the transaction detail
    /// states it.
    fn c7_did_ckb_script(type_args: &[u8]) -> serde_json::Value {
        json!({
            "codeHash": C7_DID_CKB_CODE,
            "hashType": "type",
            "args": format!("0x{}", hex::encode(type_args)),
        })
    }

    fn c7_did_ckb_stated() -> serde_json::Value {
        json!([{ "typeCodeHash": C7_DID_CKB_CODE, "typeHashType": "type", "scriptName": null }])
    }

    /// Lane "rvom harvest, re-sync set", round A, part 3 (P2d; the reader's T1): the check reads
    /// a cell under the did:ckb type script by its type args, as the activity builder does
    /// (`is_recognized_type` with the cell's own args). A cell whose type args are no id (33
    /// bytes, 19 bytes, none: an id is 20 to 32 bytes) is no did:ckb item and runs no recognised
    /// type: a row that states none for it passes, and a row that states did:ckb is a finding.
    /// (The check handed a fixed id, or any 32 bytes, would count did:ckb as run and fail the
    /// first and pass the second.)
    #[test]
    fn recognized_types_check_reads_a_did_ckb_cell_whose_type_args_are_no_id_as_no_recognised_type()
    {
        for type_args in [vec![0x18u8; 33], vec![0x19; 19], vec![]] {
            let width = type_args.len();
            let cell = c7_did_ckb_script(&type_args);
            let unstated =
                run_recognized_types_check(json!([]), cell.clone(), &[cell.clone(), cell.clone()]);
            let result = unstated.result.expect("a completed run has a result");
            assert_eq!(
                unstated.status,
                CheckStatus::Pass,
                "{width} bytes of type args, the row states none: {:?}",
                result.findings
            );

            let stated = run_recognized_types_check(c7_did_ckb_stated(), cell.clone(), &[cell]);
            let result = stated.result.expect("a completed run has a result");
            assert_eq!(
                stated.status,
                CheckStatus::Fail,
                "{width} bytes of type args, the row states did:ckb"
            );
            assert_eq!(
                result.findings[0].details,
                vec![format!(
                    "the row states {C7_DID_CKB_CODE} by type, which no input or output of the \
                     transaction carries as a recognised type"
                )],
                "{width} bytes of type args, the row states did:ckb"
            );
        }
    }

    /// ... and a cell whose type args are an id (32 bytes, 20 bytes) is a did:ckb item and runs
    /// did:ckb: a row that states it passes, and a row that states none is a finding naming
    /// the code. (The check handed no args, or args of no id, would count did:ckb as not run and
    /// fail the first and pass the second.)
    #[test]
    fn recognized_types_check_reads_a_did_ckb_cell_whose_type_args_are_an_id_as_did_ckb() {
        for type_args in [vec![0x16u8; 32], vec![0x17; 20]] {
            let width = type_args.len();
            let cell = c7_did_ckb_script(&type_args);
            let stated = run_recognized_types_check(
                c7_did_ckb_stated(),
                cell.clone(),
                std::slice::from_ref(&cell),
            );
            let result = stated.result.expect("a completed run has a result");
            assert_eq!(
                stated.status,
                CheckStatus::Pass,
                "{width} bytes of type args, the row states did:ckb: {:?}",
                result.findings
            );

            let unstated = run_recognized_types_check(json!([]), serde_json::Value::Null, &[cell]);
            let result = unstated.result.expect("a completed run has a result");
            assert_eq!(
                unstated.status,
                CheckStatus::Fail,
                "{width} bytes of type args, the row states none"
            );
            assert_eq!(
                result.findings[0].details,
                vec![format!(
                    "recognised type {C7_DID_CKB_CODE} by type ran on a cell, but the row does \
                     not state it"
                )],
                "{width} bytes of type args, the row states none"
            );
        }
    }

    // ── participant_sent_matches_input_locks ──────────────────────────────

    /// A secp lock as the API states an input's lock script, and its lock hash.
    fn sent_check_lock(arg: u8) -> (serde_json::Value, String) {
        let code = "9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8";
        let args = [arg; 20];
        let hash = ckbadger_common::script_hash(&hex::decode(code).unwrap(), 1, &args);
        (
            json!({
                "codeHash": format!("0x{code}"),
                "hashType": "type",
                "args": format!("0x{}", hex::encode(args)),
            }),
            format!("0x{}", hex::encode(hash)),
        )
    }

    /// Serves activities written with every party: each as its transaction's
    /// own activity (`/transactions/{hash}/activity`), and in `/activities` as a
    /// feed row naming every party by its short id with the senders bit its
    /// `sent` says (re-pinned at the merge of lane feed: the check reads both;
    /// it read `/activities` alone, whose rows then drew every party), and each
    /// `/transactions/{hash}` as its inputs' locks.
    fn run_sent_check(
        activities: serde_json::Value,
        transactions: &[(String, Vec<serde_json::Value>)],
    ) -> CompletedCheck {
        let mut feed = vec![];
        let mut own = vec![];
        for activity in activities.as_array().expect("a list of activities") {
            let parties = activity["participants"].as_array().expect("its parties");
            let ids: Vec<_> = parties
                .iter()
                .map(|p| {
                    let id = p["lockHash"]
                        .as_str()
                        .map(|hash| &hash[..42])
                        .or_else(|| p["lockHashPrefix"].as_str())
                        .expect("a party's lock hash or prefix");
                    json!([id, if p["sent"] == json!(true) { 256 } else { 0 }])
                })
                .collect();
            feed.push(json!({
                "txHash": activity["txHash"],
                "blockNumber": activity["blockNumber"],
                "participants": parties,
                "participantCount": parties.len(),
                "partyIds": ids,
            }));
            own.push((
                activity["txHash"].as_str().expect("its hash").to_string(),
                json!({ "participantCount": parties.len(), "participants": parties }),
            ));
        }
        run_sent_check_on_feed(json!(feed), &own, transactions)
    }

    /// One transfer: `payer` spends its cell and pays `payee`, each party
    /// stating `sent` as given.
    fn sent_check_transfer(
        tx: &str,
        payer: &str,
        payer_sent: bool,
        payee: &str,
        payee_sent: bool,
    ) -> serde_json::Value {
        json!({
            "txHash": tx,
            "blockNumber": 100,
            "participants": [
                { "lockHash": payer, "lockHashPrefix": null, "sent": payer_sent },
                { "lockHash": payee, "lockHashPrefix": null, "sent": payee_sent },
            ]
        })
    }

    #[test]
    fn sent_check_passes_when_exactly_the_input_locks_sent() {
        let (payer_lock, payer) = sent_check_lock(0x01);
        let (_, payee) = sent_check_lock(0x02);
        let tx = format!("0x{}", "ab".repeat(32));
        let named = json!({ "lockHash": null, "lockHashPrefix": "0x1234", "sent": false });
        let mut activity = sent_check_transfer(&tx, &payer, true, &payee, false);
        activity["participants"].as_array_mut().unwrap().push(named);
        let completed = run_sent_check(json!([activity]), &[(tx, vec![payer_lock])]);
        let result = completed.result.expect("a completed run has a result");
        assert_eq!(completed.status, CheckStatus::Pass, "{:?}", result.findings);
        assert_eq!(result.items_checked, 1);
    }

    /// A store synced before the senders bit reads as "nobody sent": the
    /// payer holds the input and states it did not send.
    #[test]
    fn sent_check_fails_on_a_store_from_before_the_senders_bit() {
        let (payer_lock, payer) = sent_check_lock(0x01);
        let (_, payee) = sent_check_lock(0x02);
        let tx = format!("0x{}", "ab".repeat(32));
        let completed = run_sent_check(
            json!([sent_check_transfer(&tx, &payer, false, &payee, false)]),
            &[(tx.clone(), vec![payer_lock])],
        );
        let result = completed.result.expect("a completed run has a result");
        assert_eq!(completed.status, CheckStatus::Fail);
        assert_eq!(result.findings.len(), 1);
        assert_eq!(result.findings[0].entity, format!("tx={tx} (block 100)"));
        assert_eq!(
            result.findings[0].details,
            vec![format!(
                "lock {payer} holds an input of the transaction but states it did not send"
            )]
        );
    }

    /// A payee that states it sent, and an input whose lock is no party.
    #[test]
    fn sent_check_fails_on_a_sender_without_an_input_and_an_input_without_a_party() {
        let (payer_lock, payer) = sent_check_lock(0x01);
        let (_, payee) = sent_check_lock(0x02);
        let (stray_lock, stray) = sent_check_lock(0x03);
        let tx = format!("0x{}", "cd".repeat(32));
        let completed = run_sent_check(
            json!([sent_check_transfer(&tx, &payer, true, &payee, true)]),
            &[(tx, vec![payer_lock, stray_lock])],
        );
        let result = completed.result.expect("a completed run has a result");
        assert_eq!(completed.status, CheckStatus::Fail);
        assert_eq!(
            result.findings[0].details,
            vec![
                format!("lock {payee} states sent, but no input of the transaction has its lock"),
                format!("input lock {stray} is no party of the activity"),
            ]
        );
    }

    /// Serves `/activities` as the merged feed (lane feed: a row draws some
    /// parties and names every one in `partyIds`), each transaction's own
    /// activity (`/transactions/{hash}/activity`, every party drawn) and its
    /// inputs' locks.
    fn run_sent_check_on_feed(
        feed: serde_json::Value,
        own: &[(String, serde_json::Value)],
        transactions: &[(String, Vec<serde_json::Value>)],
    ) -> CompletedCheck {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let server = runtime.block_on(MockServer::start());
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/activities"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "data": feed, "nextCursor": null, "hasMore": false, "limit": 10
                })))
                .mount(&server)
                .await;
            for (hash, activity) in own {
                Mock::given(method("GET"))
                    .and(path(format!("/api/v1/transactions/{hash}/activity")))
                    .respond_with(ResponseTemplate::new(200).set_body_json(activity.clone()))
                    .mount(&server)
                    .await;
            }
            for (hash, locks) in transactions {
                let inputs: Vec<_> = locks.iter().map(|lock| json!({ "lock": lock })).collect();
                Mock::given(method("GET"))
                    .and(path(format!("/api/v1/{}", transaction_cells_path(hash))))
                    .respond_with(
                        ResponseTemplate::new(200).set_body_json(json!({ "inputs": inputs })),
                    )
                    .mount(&server)
                    .await;
            }
        });
        execute_check(
            registered_check("participant_sent_matches_input_locks").as_ref(),
            &mock_ctx(&server),
            &ProgressReporter::new(None),
        )
    }

    /// Eight parties, the first and the eighth sending: the feed row draws
    /// the first six and names all eight by short id and tags, the senders
    /// bit (256) on the two that sent; the transaction's own activity draws
    /// all eight with `sent`.
    fn sent_check_eight_parties(
        tx: &str,
        feed_bits: [bool; 8],
    ) -> (serde_json::Value, serde_json::Value, Vec<serde_json::Value>) {
        let parties: Vec<_> = (1..=8u8).map(sent_check_lock).collect();
        let sent = |i: usize| i == 0 || i == 7;
        let full: Vec<_> = parties
            .iter()
            .enumerate()
            .map(|(i, (_, hash))| json!({ "lockHash": hash, "lockHashPrefix": null, "sent": sent(i) }))
            .collect();
        let feed = json!({
            "txHash": tx,
            "blockNumber": 100,
            "participants": full[..6],
            "participantCount": 8,
            "partyIds": parties
                .iter()
                .enumerate()
                .map(|(i, (_, hash))| json!([&hash[..42], if feed_bits[i] { 256 } else { 0 }]))
                .collect::<Vec<_>>(),
        });
        let own = json!({ "participantCount": 8, "participants": full });
        let inputs = vec![parties[0].0.clone(), parties[7].0.clone()];
        (feed, own, inputs)
    }

    /// The feed draws six of eight parties (lane feed): the eighth sent, its
    /// input's lock is no drawn party. The check reads every party (the
    /// transaction's own activity draws them all), so nothing is wrong here.
    #[test]
    fn sent_check_reads_every_party_where_the_feed_draws_some() {
        let tx = format!("0x{}", "ef".repeat(32));
        let bits = [true, false, false, false, false, false, false, true];
        let (feed, own, inputs) = sent_check_eight_parties(&tx, bits);
        let completed =
            run_sent_check_on_feed(json!([feed]), &[(tx.clone(), own)], &[(tx, inputs)]);
        let result = completed.result.expect("a completed run has a result");
        assert_eq!(completed.status, CheckStatus::Pass, "{:?}", result.findings);
        assert_eq!(result.items_checked, 1);
    }

    /// The feed's senders bit is checked too: the eighth party sent, and the
    /// feed names it without the bit (a fold would not count it).
    #[test]
    fn sent_check_fails_on_a_feed_row_whose_party_ids_lack_the_senders_bit() {
        let tx = format!("0x{}", "ef".repeat(32));
        let bits = [true, false, false, false, false, false, false, false];
        let (feed, own, inputs) = sent_check_eight_parties(&tx, bits);
        let eighth = sent_check_lock(8).1;
        let completed =
            run_sent_check_on_feed(json!([feed]), &[(tx.clone(), own)], &[(tx.clone(), inputs)]);
        let result = completed.result.expect("a completed run has a result");
        assert_eq!(completed.status, CheckStatus::Fail);
        assert_eq!(result.findings.len(), 1);
        assert_eq!(result.findings[0].entity, format!("tx={tx} (block 100)"));
        assert_eq!(
            result.findings[0].details,
            vec![format!(
                "the feed row names lock {eighth} by {} with tags 0, without the senders bit; \
                 the transaction's own activity states it sent",
                &eighth[..42]
            )]
        );
    }

    // ── daily_activity_kinds_partition_transactions ───────────────────────

    fn activity_day(date: &str, kinds: [u64; 7], coinbase: u64) -> serde_json::Value {
        let [dao, token, object, identity, protocol, script, ckb] = kinds;
        json!({
            "date": date,
            "activityCount": kinds.iter().sum::<u64>(),
            "kindCounts": { "dao": dao, "token": token, "object": object, "identity": identity,
                            "protocol": protocol, "script": script, "ckb": ckb },
            "coinbaseCount": coinbase,
            "uniqueAddressCount": 1,
            "totalCkbMoved": "0",
            "scriptCounts": [],
            "protocolActionCounts": {}
        })
    }

    /// Serves `/stats/daily-activities` as `first` once and `then` after,
    /// and `/charts/transaction-count` as `(YYYY-MM-DD, count)` points.
    fn run_daily_kinds_check(
        first: serde_json::Value,
        then: serde_json::Value,
        transactions: &[(&str, u64)],
    ) -> CompletedCheck {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let server = runtime.block_on(MockServer::start());
        let points: Vec<_> = transactions
            .iter()
            .map(|(date, count)| json!({ "date": date, "value": count.to_string() }))
            .collect();
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/stats/daily-activities"))
                .and(query_param("days", "0"))
                .respond_with(ResponseTemplate::new(200).set_body_json(first))
                .up_to_n_times(1)
                .with_priority(1)
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/api/v1/stats/daily-activities"))
                .and(query_param("days", "0"))
                .respond_with(ResponseTemplate::new(200).set_body_json(then))
                .with_priority(2)
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/api/v1/charts/transaction-count"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "data": points, "title": "Transaction Count", "yAxisLabel": "Transactions"
                })))
                .mount(&server)
                .await;
        });
        execute_check(
            registered_check("daily_activity_kinds_partition_transactions").as_ref(),
            &mock_ctx(&server),
            &ProgressReporter::new(None),
        )
    }

    #[test]
    fn daily_kinds_check_passes_when_kinds_and_cellbases_are_the_days_transactions() {
        let days = json!([
            activity_day("20261116", [2, 3, 0, 1, 4, 5, 10], 8_600),
            activity_day("20261117", [1, 0, 0, 0, 6, 2, 3], 8_700),
        ]);
        let completed = run_daily_kinds_check(
            days.clone(),
            days,
            &[("2026-11-16", 8_625), ("2026-11-17", 8_712)],
        );
        let result = completed.result.expect("a completed run has a result");
        assert_eq!(completed.status, CheckStatus::Pass, "{:?}", result.findings);
        assert_eq!(result.items_checked, 2);
        assert!(
            result
                .detail
                .as_deref()
                .unwrap_or_default()
                .contains("2 complete days"),
            "{:?}",
            result.detail
        );
    }

    /// F-6 as mainnet showed it on 2026-11-17: six Fiber channel opens and
    /// closes counted in no kind — "All 7,847" beside kinds summing to 7,841.
    #[test]
    fn daily_kinds_check_fails_naming_the_day_whose_transactions_are_in_no_kind() {
        let days = json!([activity_day(
            "20261117",
            [30, 400, 10, 200, 0, 5_000, 2_201],
            9_000
        )]);
        let completed = run_daily_kinds_check(days.clone(), days, &[("2026-11-17", 16_847)]);
        let result = completed.result.expect("a completed run has a result");
        assert_eq!(completed.status, CheckStatus::Fail);
        assert_eq!(result.findings.len(), 1);
        assert_eq!(result.findings[0].entity, "20261117");
        let detail = &result.findings[0].details[0];
        assert!(
            detail.contains("sum to 7841, plus 9000 cellbases = 16841")
                && detail.contains("carry 16847 transactions: 6 transaction(s) counted in no kind"),
            "{detail}"
        );
        // A kind counted twice is the other side of the same fault.
        let days = json!([activity_day("20261117", [1, 1, 0, 0, 0, 0, 1], 2)]);
        let completed = run_daily_kinds_check(days.clone(), days, &[("2026-11-17", 4)]);
        assert_eq!(completed.status, CheckStatus::Fail);
        assert!(completed.result.unwrap().findings[0].details[0]
            .contains("1 transaction(s) counted twice"));
    }

    /// A day whose row changed between the two reads is not compared (a
    /// reorg across its end); with nothing left to compare the run is
    /// inconclusive, never a pass. A row whose kinds are not the filter's is
    /// an error, and a day the blocks carry but no row counts is a finding.
    #[test]
    fn daily_kinds_check_skips_a_moving_day_and_refuses_foreign_kinds() {
        let completed = run_daily_kinds_check(
            json!([activity_day("20261117", [0, 0, 0, 0, 0, 0, 5], 1)]),
            json!([activity_day("20261117", [0, 0, 0, 0, 0, 0, 6], 1)]),
            &[("2026-11-17", 7)],
        );
        assert_eq!(completed.status, CheckStatus::Inconclusive);
        assert!(
            completed
                .status_reason
                .as_deref()
                .unwrap_or_default()
                .contains("rows moved between reads: 20261117"),
            "{:?}",
            completed.status_reason
        );

        let mut foreign = activity_day("20261117", [0, 0, 0, 0, 0, 0, 5], 1);
        foreign["kindCounts"]["unknown"] = json!(0);
        let completed = run_daily_kinds_check(json!([foreign.clone()]), json!([foreign]), &[]);
        assert_eq!(completed.status, CheckStatus::Error);

        let days = json!([activity_day("20261117", [0, 0, 0, 0, 0, 0, 5], 1)]);
        let completed =
            run_daily_kinds_check(days.clone(), days, &[("2026-11-16", 3), ("2026-11-17", 6)]);
        assert_eq!(completed.status, CheckStatus::Fail);
        let findings = completed.result.unwrap().findings;
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].entity, "20261116");
        assert!(findings[0].details[0].contains("no activity row"));
    }

    // ── collection_daily_activity_consistency ─────────────────────────────

    /// Serves `/assets/objects/{id}/activities` for one collection: rows of
    /// `(chainTime ms, actions)`, newest first, paged by `limit`.
    struct FakeCollectionRows {
        rows: Vec<(i64, Vec<&'static str>)>,
    }

    impl Respond for FakeCollectionRows {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let query: HashMap<String, String> = request.url.query_pairs().into_owned().collect();
            let limit: usize = query["limit"].parse().unwrap();
            let start: usize = query.get("cursor").map_or(0, |c| c.parse().unwrap());
            let page: Vec<serde_json::Value> = self
                .rows
                .iter()
                .enumerate()
                .skip(start)
                .take(limit)
                .map(|(index, (chain_time, actions))| {
                    json!({ "txHash": format!("0x{index:064x}"), "blockNumber": index,
                            "txIndex": 0, "timestamp": chain_time.to_string(),
                            "chainTime": chain_time.to_string(), "actions": actions })
                })
                .collect();
            let next = (start + limit < self.rows.len()).then(|| (start + limit).to_string());
            ResponseTemplate::new(200).set_body_json(json!({ "data": page, "nextCursor": next }))
        }
    }

    /// UTC midnight of `day` plus 4 h: well inside that UTC+8 stats day.
    fn utc8_noonish(day: &str) -> i64 {
        chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
            .unwrap()
            .and_hms_opt(4, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp_millis()
    }

    /// One m-NFT class whose calendar serves `weekly` through 2026-10-25 and
    /// whose activity list holds `rows`; `activities_count` on the list row
    /// and the detail.
    fn run_collection_daily_check(
        weekly: serde_json::Value,
        rows: Vec<(i64, Vec<&'static str>)>,
        activities_count: i64,
    ) -> CompletedCheck {
        let id = format!("0x{}", "3c".repeat(24));
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let server = runtime.block_on(MockServer::start());
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/assets"))
                .and(query_param("type", "object"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "data": [{ "id": id, "activitiesCount": activities_count }],
                    "nextCursor": null
                })))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/api/v1/assets"))
                .and(query_param("type", "identity"))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_body_json(json!({ "data": [], "nextCursor": null })),
                )
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path(format!("/api/v1/assets/objects/{id}/insights")))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "weeklyActivity": weekly, "completeThrough": "2026-10-25"
                })))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path(format!("/api/v1/assets/objects/{id}/activities")))
                .respond_with(FakeCollectionRows { rows })
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path(format!("/api/v1/assets/objects/{id}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(
                    json!({ "collectionId": id, "activitiesCount": activities_count }),
                ))
                .mount(&server)
                .await;
        });
        execute_check(
            registered_check("collection_daily_activity_consistency").as_ref(),
            &mock_ctx(&server),
            &ProgressReporter::new(None),
        )
    }

    /// 150 rows (two pages): a mint + burn on 10-06, 149 transfers on 10-13,
    /// one update-only row (counts nowhere), and a row in the tip's
    /// incomplete week (after `completeThrough`, on neither side).
    fn collection_rows() -> Vec<(i64, Vec<&'static str>)> {
        let mut rows = vec![(utc8_noonish("2026-10-27"), vec!["mint"])];
        rows.extend((0..147).map(|_| (utc8_noonish("2026-10-13"), vec!["transfer"])));
        rows.push((utc8_noonish("2026-10-12"), vec!["update"]));
        rows.push((utc8_noonish("2026-10-06"), vec!["mint", "burn"]));
        rows
    }

    fn collection_weekly(transfers: u64) -> serde_json::Value {
        json!([
            {"weekStart": "2026-10-05", "mintTransactions": 1, "transferTransactions": 0, "burnTransactions": 1},
            {"weekStart": "2026-10-12", "mintTransactions": 0, "transferTransactions": transfers, "burnTransactions": 0},
            {"weekStart": "2026-10-19", "mintTransactions": 0, "transferTransactions": 0, "burnTransactions": 0},
        ])
    }

    #[test]
    fn collection_daily_check_passes_when_the_calendar_folds_the_rows() {
        let completed = run_collection_daily_check(collection_weekly(147), collection_rows(), 150);
        let result = completed.result.expect("a completed run has a result");
        assert_eq!(completed.status, CheckStatus::Pass, "{:?}", result.findings);
        assert_eq!(result.items_checked, 1);
    }

    #[test]
    fn collection_daily_check_fails_naming_the_week_and_the_count() {
        let id = format!("0x{}", "3c".repeat(24));
        // The daily rows lost one transfer of week 10-12; the list row
        // claims a row more than the activity list holds.
        let completed = run_collection_daily_check(collection_weekly(146), collection_rows(), 151);
        assert_eq!(completed.status, CheckStatus::Fail);
        let findings = completed.result.expect("result").findings;
        assert_eq!(findings[0].entity, format!("collection={id}"));
        assert_eq!(
            findings[0].details,
            vec![
                "week 2026-10-12: daily counts [mint, transfer, burn] = [0, 146, 0], activity rows = [0, 147, 0]"
                    .to_string(),
                "activitiesCount=151 != activity rows listed=150".to_string(),
            ]
        );
    }

    // ── global_activity_bucket_index_consistency ──────────────────────────

    /// One transaction of the fake chain: where the API's block listing
    /// classifies it, and which bucket row (if any) the index holds for it.
    #[derive(Clone)]
    struct FakeBucketTx {
        block: i64,
        index: i32,
        hash: String,
        classified: &'static str,
        indexed: Option<&'static str>,
    }

    /// Serves `/activities` the way the API does: the recent feed, the block
    /// listing filtered by classification, and the bucket listing from the
    /// index (newest first, strictly older than `block:index` cursors).
    struct FakeBucketApi {
        txs: Vec<FakeBucketTx>,
    }

    fn fake_bucket_row(tx: &FakeBucketTx) -> serde_json::Value {
        json!({ "txHash": tx.hash, "blockNumber": tx.block, "txIndex": tx.index,
                "participants": [] })
    }

    impl Respond for FakeBucketApi {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let query: HashMap<String, String> = request.url.query_pairs().into_owned().collect();
            let limit: usize = query["limit"].parse().unwrap();
            let cursor = query.get("cursor").map(|c| {
                let (b, i) = c.split_once(':').unwrap();
                (b.parse::<i64>().unwrap(), i.parse::<i32>().unwrap())
            });
            let mut txs = self.txs.clone();
            txs.sort_by_key(|t| std::cmp::Reverse((t.block, t.index)));
            let selected: Vec<&FakeBucketTx> = match (query.get("blockNumber"), query.get("filter"))
            {
                (Some(block), Some(filter)) => {
                    let block: i64 = block.parse().unwrap();
                    txs.iter()
                        .filter(|t| t.block == block && t.classified == filter)
                        .collect()
                }
                (None, Some(filter)) => txs
                    .iter()
                    .filter(|t| t.indexed == Some(filter.as_str()))
                    .filter(|t| cursor.is_none_or(|c| (t.block, t.index) < c))
                    .collect(),
                (None, None) => txs.iter().collect(),
                (Some(_), None) => panic!("unfiltered block listing is not used"),
            };
            let page: Vec<serde_json::Value> = selected
                .iter()
                .take(limit)
                .map(|t| fake_bucket_row(t))
                .collect();
            let next = (selected.len() > limit).then(|| {
                let last = selected[limit - 1];
                format!("{}:{}", last.block, last.index)
            });
            ResponseTemplate::new(200).set_body_json(json!({ "data": page, "nextCursor": next }))
        }
    }

    fn fake_bucket_chain() -> Vec<FakeBucketTx> {
        let tx = |block, index, classified, indexed| FakeBucketTx {
            block,
            index,
            hash: format!("0x{:064x}", block * 100 + i64::from(index)),
            classified,
            indexed,
        };
        let mut chain = vec![
            tx(900, 1, "dao", Some("dao")),
            tx(900, 2, "token", Some("token")),
            tx(899, 1, "ckb", Some("ckb")),
            tx(898, 3, "object", Some("object")),
            tx(898, 4, "identity", Some("identity")),
        ];
        // A long token run below the sampled blocks: the bucket listing must
        // stop at the first row of an older block, not page through them.
        for block in 700..760 {
            chain.push(tx(block, 1, "token", Some("token")));
        }
        chain
    }

    fn run_bucket_check(chain: Vec<FakeBucketTx>, sample_count: usize) -> CompletedCheck {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let server = runtime.block_on(MockServer::start());
        runtime.block_on(
            Mock::given(method("GET"))
                .and(path("/api/v1/activities"))
                .respond_with(FakeBucketApi { txs: chain })
                .mount(&server),
        );
        let ctx = CheckContext {
            sample_count,
            ..mock_ctx(&server)
        };
        execute_check(
            registered_check("global_activity_bucket_index_consistency").as_ref(),
            &ctx,
            &ProgressReporter::new(None),
        )
    }

    #[test]
    fn global_bucket_index_check_passes_when_the_index_matches_classification() {
        // The 5 most recent transactions span blocks 900, 899 and 898.
        let completed = run_bucket_check(fake_bucket_chain(), 5);
        let result = completed.result.expect("a completed run has a result");
        assert_eq!(completed.status, CheckStatus::Pass, "{:?}", result.findings);
        assert_eq!(result.items_checked, 3, "blocks 900, 899, 898");
    }

    #[test]
    fn global_bucket_index_check_fails_with_block_tx_context_on_a_missing_or_stray_row() {
        let mut chain = fake_bucket_chain();
        // 898:3 classifies as object but its bucket row is missing; 899:1 has
        // a stray token row though it classifies as ckb.
        chain[3].indexed = None;
        chain[2].indexed = Some("token");
        let completed = run_bucket_check(chain, 10);
        assert_eq!(completed.status, CheckStatus::Fail);
        let findings = completed.result.expect("result").findings;
        let rendered: Vec<String> = findings
            .iter()
            .map(|f| format!("{}: {}", f.entity, f.details.join("; ")))
            .collect();
        assert!(
            rendered
                .iter()
                .any(|f| f.starts_with("block=898 bucket=object: tx=0x")
                    && f.contains("(index 3) classifies as object but has no object bucket row")),
            "{rendered:#?}"
        );
        assert!(
            rendered.iter().any(|f| f
                .starts_with("block=899 bucket=token: token bucket row at index 1")
                && f.contains("does not classify as token in this block")),
            "{rendered:#?}"
        );
        assert!(
            rendered
                .iter()
                .any(|f| f.starts_with("block=899 bucket=ckb: tx=0x")),
            "{rendered:#?}"
        );
        assert_eq!(findings.len(), 3, "{rendered:#?}");
    }

    fn activity_row(block_number: Option<i64>, pool_status: Option<&str>) -> AddressActivityRecord {
        AddressActivityRecord {
            tx_hash: "0xfeed".to_string(),
            block_number,
            pool_status: pool_status.map(str::to_string),
            item_deltas: vec![],
        }
    }

    #[test]
    fn committed_activity_block_tells_pool_rows_from_committed_rows() {
        let lock = "0xaa";
        assert_eq!(
            committed_activity_block(&activity_row(Some(500), None), lock, false).unwrap(),
            Some(500)
        );
        assert_eq!(
            committed_activity_block(&activity_row(Some(500), None), lock, true).unwrap(),
            Some(500)
        );
        assert_eq!(
            committed_activity_block(&activity_row(None, Some("pending")), lock, false).unwrap(),
            None
        );
    }

    #[test]
    fn committed_activity_block_rejects_rows_outside_the_feed_contract() {
        let lock = "0xaa";
        let on_cursor_page =
            committed_activity_block(&activity_row(None, Some("pending")), lock, true)
                .unwrap_err()
                .to_string();
        assert!(
            on_cursor_page.contains("cursor page")
                && on_cursor_page.contains("0xfeed")
                && on_cursor_page.contains(lock),
            "{on_cursor_page}"
        );
        let neither = committed_activity_block(&activity_row(None, None), lock, false)
            .unwrap_err()
            .to_string();
        assert!(
            neither.contains("neither blockNumber nor poolStatus") && neither.contains("0xfeed"),
            "{neither}"
        );
        let both = committed_activity_block(&activity_row(Some(7), Some("proposed")), lock, false)
            .unwrap_err()
            .to_string();
        assert!(
            both.contains("carries a block number")
                && both.contains("proposed")
                && both.contains("blockNumber=7"),
            "{both}"
        );
    }

    /// Page one of an address activity feed leads with the address's tx-pool
    /// rows: no chain position yet (`blockNumber: null`), only `poolStatus`.
    /// They are not chain data and have no transfer rows, so S19 skips them
    /// and verifies the committed rows behind them.
    #[test]
    fn token_activity_check_skips_tx_pool_rows_on_page_one() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        let lock = format!("0x{}", "aa".repeat(32));
        let other = format!("0x{}", "bb".repeat(32));
        let token = format!("0x{}", "cc".repeat(32));
        let pool_tx = format!("0x{}", "11".repeat(32));
        let committed_tx = format!("0x{}", "22".repeat(32));
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/addresses/top"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
                    "lockScriptHash": lock, "balance": "1",
                    "liveCellsCount": 1, "transactionsCount": 2
                }])))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path(format!("/api/v1/addresses/{lock}/activities")))
                .and(query_param("filter", "token"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "data": [
                        {
                            "txHash": pool_tx, "blockNumber": null, "txIndex": null,
                            "timestamp": null, "poolStatus": "pending",
                            "timeAddedToPool": "2026-11-09T05:36:40.000+00:00",
                            "itemDeltas": [{
                                "kind": "token", "typeScriptHash": token, "delta": "5"
                            }]
                        },
                        {
                            "txHash": committed_tx, "blockNumber": 500, "txIndex": 1,
                            "timestamp": "1700000000000",
                            "itemDeltas": [{
                                "kind": "token", "typeScriptHash": token, "delta": "-10"
                            }]
                        }
                    ],
                    "limit": 100, "hasMore": false, "nextCursor": null,
                    "pool": { "enabled": true, "healthy": true, "count": 1 }
                })))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path(format!("/api/v1/tokens/{token}/transfers")))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "data": [{
                        "txHash": committed_tx, "blockNumber": 500,
                        "fromLockHash": lock, "toLockHash": other, "amount": "10"
                    }],
                    "limit": 100, "hasMore": false, "nextCursor": null
                })))
                .mount(&server)
                .await;
        });

        let result = TokenActivityTransferBidirectional
            .run(&mock_ctx(&server), &ProgressReporter::new(None))
            .unwrap();
        assert!(result.passed(), "findings: {:?}", result.findings);
        assert_eq!(result.items_checked, 1, "{:?}", result.detail);
        assert!(
            result
                .detail
                .as_deref()
                .unwrap_or("")
                .contains("1 tx-pool row"),
            "{:?}",
            result.detail
        );
    }
    // ---- script_names_by_pair (lane rd/api-lock-names) ----

    /// The genesis fixture's one binary under Type ID (cellbase output 1): its
    /// Type ID hash and its code's data hash.
    fn genesis_binary_hashes() -> (String, String) {
        let type_id_code = hex::decode(TYPE_ID_CODE_HASH_HEX.trim_start_matches("0x")).unwrap();
        let type_id_hash = ckbadger_common::script_hash(&type_id_code, 1, &[0x01]);
        (
            format!("0x{}", hex::encode(type_id_hash)),
            format!("0x{}", hex::encode(hash_of(GENESIS_BINARY))),
        )
    }

    fn lookup_answer(name: &str, hash_type: &str, live: i64) -> serde_json::Value {
        json!({"name": name, "hashType": hash_type, "liveCellsCount": live, "cellsCount": live})
    }

    /// The answer to the binary's data hash by `hash_type`, which runs the
    /// binary's code by another reference than the registry's (its Type ID):
    /// named as the Type ID pair, its hash type beside the name.
    fn data_pair_answer(name: &str, hash_type: &str) -> serde_json::Value {
        json!({"name": name, "nameBy": hash_type, "hashType": hash_type,
            "liveCellsCount": 0, "cellsCount": 0})
    }

    /// The node answers its genesis; the API answers the lookup with `answers`.
    fn run_script_names_check(answers: serde_json::Value) -> (CheckResult, Vec<serde_json::Value>) {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        let genesis = genesis_block();
        runtime.block_on(async {
            Mock::given(method("POST"))
                .and(path("/"))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_body_json(json!({"jsonrpc": "2.0", "id": 1, "result": genesis})),
                )
                .mount(&server)
                .await;
            Mock::given(method("POST"))
                .and(path("/api/v1/scripts/lookup"))
                .respond_with(ResponseTemplate::new(200).set_body_json(answers))
                .mount(&server)
                .await;
        });
        let result = ScriptNamesByPair
            .run(&rpc_ctx(&server), &ProgressReporter::new(None))
            .unwrap();
        let asked: Vec<serde_json::Value> = runtime
            .block_on(server.received_requests())
            .unwrap()
            .iter()
            .filter(|request| request.url.path() == "/api/v1/scripts/lookup")
            .map(|request| serde_json::from_slice(&request.body).unwrap())
            .collect();
        (result, asked)
    }

    /// The registry names the binary by its Type ID (the type pair); its data
    /// hash by data, data1 and data2 runs the same code and is named the same,
    /// its hash type beside the name; the other three pairs on the Type ID
    /// hash and the type pair on its data hash are no script, and the lookup
    /// names none of them: the check passes, having asked every pair on both
    /// hashes.
    #[test]
    fn script_names_by_pair_passes_when_each_pair_is_named_as_itself() {
        let (type_id_hash, data_hash) = genesis_binary_hashes();
        let (result, asked) = run_script_names_check(json!({
            format!("{type_id_hash}:type"): lookup_answer("SECP256K1/blake160", "type", 2),
            format!("{type_id_hash}:data"): lookup_answer("Unknown", "data", 1),
            format!("{data_hash}:data"): data_pair_answer("SECP256K1/blake160", "data"),
            format!("{data_hash}:data1"): data_pair_answer("SECP256K1/blake160", "data1"),
            format!("{data_hash}:data2"): data_pair_answer("SECP256K1/blake160", "data2"),
        }));
        assert!(result.passed(), "{:?}", result.findings);
        assert_eq!(result.items_checked, 8);
        assert!(
            result.detail.as_deref().unwrap_or_default().contains(
                "1 genesis Type ID binaries (1 named by their Type ID): 8 pairs asked, 5 \
                 answered, each as itself; the 3 that run a named binary by its data hash named \
                 as its Type ID; the 4 that no script can be named by none"
            ),
            "{:?}",
            result.detail
        );
        assert_eq!(asked.len(), 1, "one lookup: {asked:?}");
        let scripts = asked[0]["scripts"].as_array().unwrap();
        for hash_type in ["type", "data", "data1", "data2"] {
            for code_hash in [&type_id_hash, &data_hash] {
                assert!(
                    scripts.contains(&json!({"codeHash": code_hash, "hashType": hash_type})),
                    "({code_hash}, {hash_type}) not asked: {scripts:?}"
                );
            }
        }
    }

    /// The bug the check exists for: a store that keeps one label per code
    /// hash names a lock on (Type ID hash, data) after the script of (Type ID
    /// hash, type), and (data hash, type) after the code. Each is a finding
    /// naming the pair, and the first says whose name it is.
    #[test]
    fn script_names_by_pair_fails_on_a_pair_named_by_its_code_hash_alone() {
        let (type_id_hash, data_hash) = genesis_binary_hashes();
        let (result, _) = run_script_names_check(json!({
            format!("{type_id_hash}:type"): lookup_answer("Default Lock", "type", 3),
            format!("{type_id_hash}:data"): lookup_answer("Default Lock", "data", 3),
            format!("{data_hash}:type"): lookup_answer("Default Lock", "type", 0),
            format!("{data_hash}:data"): data_pair_answer("Default Lock", "data"),
            format!("{data_hash}:data1"): data_pair_answer("Default Lock", "data1"),
            format!("{data_hash}:data2"): data_pair_answer("Default Lock", "data2"),
        }));
        assert!(!result.passed());
        let entities: Vec<&str> = result.findings.iter().map(|f| f.entity.as_str()).collect();
        assert_eq!(
            entities,
            vec![
                format!("script ({type_id_hash}, data)").as_str(),
                format!("script ({data_hash}, type)").as_str(),
            ]
        );
        let first = result.findings[0].details.join("\n");
        assert!(
            first.contains("named \"Default Lock\" (3 live cells)")
                && first.contains("no code's data hash")
                && first.contains(&format!("the name is ({type_id_hash}, type)'s")),
            "{first}"
        );
        assert!(
            result.findings[1]
                .details
                .join("\n")
                .contains("no type script's hash"),
            "{:?}",
            result.findings[1]
        );
    }

    /// Every pair is answered as itself: an answer under the key of one hash
    /// type that says another, or an answer to a pair never asked, fails.
    #[test]
    fn script_names_by_pair_fails_on_a_pair_answered_as_another() {
        let (type_id_hash, data_hash) = genesis_binary_hashes();
        let (result, _) = run_script_names_check(json!({
            format!("{type_id_hash}:type"): lookup_answer("Default Lock", "type", 3),
            format!("{data_hash}:data"): data_pair_answer("Default Lock", "data"),
            format!("{data_hash}:data1"): data_pair_answer("Default Lock", "data1"),
            format!("{data_hash}:data2"): data_pair_answer("Default Lock", "data2"),
            format!("{type_id_hash}:data1"): lookup_answer("Unknown", "type", 3),
            format!("0x{}:type", "ab".repeat(32)): lookup_answer("Unknown", "type", 0),
        }));
        assert!(!result.passed());
        let details: Vec<String> = result
            .findings
            .iter()
            .map(|f| format!("{}: {}", f.entity, f.details.join("; ")))
            .collect();
        assert_eq!(
            details,
            vec![
                format!(
                    "script ({type_id_hash}, data1): asked by data1, answered as hash type \"type\""
                ),
                format!(
                    "script lookup answer 0x{}:type: answered a pair that was not asked",
                    "ab".repeat(32)
                ),
            ]
        );
    }

    /// T SHOULD-2 (fix round): a lookup that answers nothing named none of
    /// the genesis binaries, and the check that asked eight pairs fails rather
    /// than saying they were answered as themselves.
    #[test]
    fn script_names_by_pair_fails_on_a_lookup_that_names_no_binary() {
        let (result, _) = run_script_names_check(json!({}));
        assert!(!result.passed());
        let details: Vec<String> = result
            .findings
            .iter()
            .map(|f| format!("{}: {}", f.entity, f.details.join("; ")))
            .collect();
        assert_eq!(
            details,
            vec![
                "script lookup: answered 0 of the 8 pairs asked and named none of the 1 genesis \
                 Type ID binaries by its Type ID: no name to hold to the rule"
                    .to_string()
            ]
        );
    }

    /// Ruling 2 (fix round): the binary's data hash by a data hash type runs
    /// the code its Type ID names, so it is named the same, and its hash type
    /// is the one beside the name; one unanswered, one named otherwise and one
    /// written by another hash type are each a finding.
    #[test]
    fn script_names_by_pair_fails_where_a_data_pair_is_not_named_as_its_type_id() {
        let (type_id_hash, data_hash) = genesis_binary_hashes();
        let (result, _) = run_script_names_check(json!({
            format!("{type_id_hash}:type"): lookup_answer("Default Lock", "type", 3),
            format!("{data_hash}:data1"): data_pair_answer("Other Lock", "data1"),
            format!("{data_hash}:data2"): data_pair_answer("Default Lock", "data"),
        }));
        assert!(!result.passed());
        let details: Vec<String> = result
            .findings
            .iter()
            .map(|f| format!("{}: {}", f.entity, f.details.join("; ")))
            .collect();
        assert_eq!(details.len(), 4, "{details:?}");
        assert_eq!(
            details[0],
            format!("script ({data_hash}, data2): asked by data2, answered as hash type \"data\"")
        );
        assert!(
            details[1].starts_with(&format!("script ({data_hash}, data): runs genesis "))
                && details[1].ends_with(&format!(
                    "which ({type_id_hash}, type) names \"Default Lock\", and the lookup did not \
                     answer it"
                )),
            "{details:?}"
        );
        assert!(
            details[2].starts_with(&format!(
                "script ({data_hash}, data1): named \"Other Lock\", but it runs genesis "
            )),
            "{details:?}"
        );
        assert_eq!(
            details[3],
            format!(
                "script ({data_hash}, data2): named \"Default Lock\" by Some(\"data\"), not by \
                 its own hash type"
            )
        );
    }

    #[test]
    fn script_names_by_pair_is_fast_and_reads_the_node() {
        assert_eq!(ScriptNamesByPair.tier(), CheckTier::Fast);
        assert!(ScriptNamesByPair.requires_rpc());
    }

    // ---- script_reference_live_cells_consistency (lane rd/api-lock-names) ----

    fn live_reading(counted: Option<i64>, listed: usize, complete: bool) -> PairLiveReading {
        PairLiveReading {
            code_hash: "0xaa".to_string(),
            hash_type: "data",
            counted,
            answered_as: counted.map(|_| "data".to_string()),
            listed,
            complete,
        }
    }

    #[test]
    fn a_pair_reading_agrees_only_with_its_own_rows() {
        // walked to the end: the figure is the rows
        assert_eq!(pair_live_difference(&live_reading(Some(2), 2, true)), None);
        assert_eq!(
            pair_live_difference(&live_reading(Some(5), 2, true)).as_deref(),
            Some("(0xaa, data): liveCellsCount 5, the index lists 2 live cells")
        );
        // walked in part: the figure is at least the rows walked
        assert_eq!(
            pair_live_difference(&live_reading(Some(5000), 1000, false)),
            None
        );
        assert_eq!(
            pair_live_difference(&live_reading(Some(10), 1000, false)).as_deref(),
            Some("(0xaa, data): liveCellsCount 10, the index lists more than 1000 live cells")
        );
        // unanswered: no figures, and so no cells
        assert_eq!(pair_live_difference(&live_reading(None, 0, true)), None);
        assert_eq!(
            pair_live_difference(&live_reading(None, 3, true)).as_deref(),
            Some("(0xaa, data): the lookup has no figures, the index lists 3 live cells")
        );
        // answered as another hash type
        let mut other = live_reading(Some(2), 2, true);
        other.answered_as = Some("type".to_string());
        assert_eq!(
            pair_live_difference(&other).as_deref(),
            Some("(0xaa, data): answered as hash type \"type\"")
        );
    }

    /// The code hash the 24-hour summary names, the lookup's answers, the
    /// index's live rows by pair and kind, and the API's view at `view`.
    fn mount_live_cells_fixture(
        runtime: &tokio::runtime::Runtime,
        server: &MockServer,
        code_hash: &str,
        answers: serde_json::Value,
        rows: &[(&str, &str, usize)],
    ) {
        let page = |n: usize| {
            json!({"data": (0..n).map(|i| json!({"outputIndex": i})).collect::<Vec<_>>(),
                   "limit": 100, "hasMore": false, "nextCursor": null})
        };
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/stats/activity-summary-24h"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "scriptCounts": [{"codeHash": code_hash, "hashType": "type",
                                      "name": "Default Lock", "count": 3}],
                })))
                .mount(server)
                .await;
            Mock::given(method("POST"))
                .and(path("/api/v1/scripts/lookup"))
                .respond_with(ResponseTemplate::new(200).set_body_json(answers))
                .mount(server)
                .await;
            for (hash_type, kind, n) in rows {
                Mock::given(method("GET"))
                    .and(path("/api/v1/cells/by-script"))
                    .and(query_param("code_hash", code_hash))
                    .and(query_param("hash_type", *hash_type))
                    .and(query_param("script_kind", *kind))
                    .respond_with(ResponseTemplate::new(200).set_body_json(page(*n)))
                    .with_priority(1)
                    .mount(server)
                    .await;
            }
            Mock::given(method("GET"))
                .and(path("/api/v1/cells/by-script"))
                .respond_with(ResponseTemplate::new(200).set_body_json(page(0)))
                .with_priority(10)
                .mount(server)
                .await;
        });
    }

    fn run_live_cells_check(
        answers: serde_json::Value,
        rows: &[(&str, &str, usize)],
        view: Option<i64>,
    ) -> CheckResult {
        let code_hash = format!("0x{}", "9b".repeat(32));
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        mount_live_cells_fixture(&runtime, &server, &code_hash, answers, rows);
        match view {
            Some(view) => mount_view_anchor(&runtime, &server, view),
            None => runtime.block_on(async {
                // every read of the view stands at a later block: never one block
                let reads = Arc::new(AtomicUsize::new(0));
                struct MovingView(Arc<AtomicUsize>);
                impl Respond for MovingView {
                    fn respond(&self, _: &Request) -> ResponseTemplate {
                        let n = self.0.fetch_add(1, Ordering::SeqCst) as i64;
                        ResponseTemplate::new(200)
                            .set_body_json(json!({ "anchor": anchor_json(100 + n) }))
                    }
                }
                Mock::given(method("GET"))
                    .and(path("/api/v1/assets/summary"))
                    .respond_with(MovingView(reads))
                    .mount(&server)
                    .await;
            }),
        }
        ScriptReferenceLiveCellsConsistency
            .run(&mock_ctx(&server), &ProgressReporter::new(None))
            .unwrap()
    }

    /// Each pair counted as itself: (X, type) has two live locks, (X, data)
    /// one, and the lookup says so of each.
    #[test]
    fn script_live_cells_pass_when_each_pair_counts_its_own_cells() {
        let code_hash = format!("0x{}", "9b".repeat(32));
        let result = run_live_cells_check(
            json!({
                format!("{code_hash}:type"): lookup_answer("Default Lock", "type", 2),
                format!("{code_hash}:data"): lookup_answer("Unknown", "data", 1),
            }),
            &[("type", "lock", 2), ("data", "lock", 1)],
            Some(7),
        );
        assert!(result.passed(), "{:?} {:?}", result.findings, result.detail);
        assert_eq!(result.items_checked, 4);
    }

    /// The bug the check exists for: one usage row per code hash answers both
    /// pairs with the cells of both (three). At one block each is a finding.
    #[test]
    fn script_live_cells_fail_on_figures_lumped_across_hash_types() {
        let code_hash = format!("0x{}", "9b".repeat(32));
        let result = run_live_cells_check(
            json!({
                format!("{code_hash}:type"): lookup_answer("Default Lock", "type", 3),
                format!("{code_hash}:data"): lookup_answer("Default Lock", "data", 3),
            }),
            &[("type", "lock", 2), ("data", "lock", 1)],
            Some(7),
        );
        assert!(!result.passed());
        assert_eq!(result.findings.len(), 1, "{:?}", result.findings);
        assert_eq!(result.findings[0].entity, format!("code hash {code_hash}"));
        assert_eq!(
            result.findings[0].details,
            vec![
                format!("({code_hash}, type): liveCellsCount 3, the index lists 2 live cells"),
                format!("({code_hash}, data): liveCellsCount 3, the index lists 1 live cells"),
                format!("every read at block 7 (0x{:064x})", 7),
            ]
        );
    }

    /// A difference never read at one block says nothing of the index: the
    /// check is inconclusive, never a pass and never a failure.
    #[test]
    fn script_live_cells_are_inconclusive_when_never_read_at_one_block() {
        let code_hash = format!("0x{}", "9b".repeat(32));
        let result = run_live_cells_check(
            json!({ format!("{code_hash}:type"): lookup_answer("Default Lock", "type", 3) }),
            &[("type", "lock", 2)],
            None,
        );
        assert_eq!(result.status, CheckStatus::Inconclusive, "{result:?}");
        assert!(result.findings.is_empty(), "{:?}", result.findings);
    }

    #[test]
    fn script_live_cells_check_is_sampling_and_reads_only_the_api() {
        let check = ScriptReferenceLiveCellsConsistency;
        assert_eq!(check.tier(), CheckTier::Sampling);
        assert!(!check.requires_rpc());
    }

    // ---- store_layout_matches_build (lane rd/api-lock-names, fix round M1) ----

    #[test]
    fn store_layout_check_passes_only_on_the_builds_layout() {
        let expected = ckbadger_store::STORE_LAYOUT;
        assert!(store_layout_finding(&json!({ "storeLayout": expected }))
            .unwrap()
            .is_none());
        for (stats, words) in [
            (json!({}), "the API states no storeLayout"),
            (
                json!({ "storeLayout": null }),
                "the store carries no layout stamp",
            ),
            (
                json!({ "storeLayout": expected + 1 }),
                "the store was built with layout",
            ),
        ] {
            let finding = store_layout_finding(&stats).unwrap().expect("a finding");
            let details = finding.details.join("; ");
            assert!(
                details.contains(words)
                    && details.contains("delete RocksDB and re-sync from genesis"),
                "{details}"
            );
        }
        assert!(store_layout_finding(&json!({ "storeLayout": "one" })).is_err());
    }

    /// A skipped re-sync fails `verify --depth fast`: an API serving an
    /// unstamped store.
    #[test]
    fn store_layout_check_fails_on_an_api_serving_an_unstamped_store() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        runtime.block_on(async {
            Mock::given(method("GET"))
                .and(path("/api/v1/statistics/network"))
                .respond_with(
                    ResponseTemplate::new(200).set_body_json(json!({ "storeLayout": null })),
                )
                .mount(&server)
                .await;
        });
        let result = StoreLayoutMatchesBuild
            .run(&mock_ctx(&server), &ProgressReporter::new(None))
            .unwrap();
        assert!(!result.passed());
        assert_eq!(StoreLayoutMatchesBuild.tier(), CheckTier::Fast);
        assert!(!StoreLayoutMatchesBuild.requires_rpc());
    }
}
