# ckbadger Postmortem - Lessons Learned

Historical fixes and their root causes. Reference this before implementing similar features.

---

## Category: NervosDAO

### DAO-001: Wrong DAO code_hash (0eeae17)

**Symptom**: No DAO deposits detected despite transactions existing on-chain.

**Root Cause**: Used incorrect mainnet DAO code_hash.

- Wrong: `0x82d76d1b...d56a12f184e06979`
- Correct: `0x82d76d1b...d3f81cf3e7e13f2e`

**Lesson**: Always verify hardcoded hashes against on-chain data (e.g., first known DAO tx `0x1fdfec93...`). Reference `docs/rfcs/rfcs/0024-ckb-genesis-script-list` for official genesis script hashes.

**Files**: `crates/indexer/src/parser/dao.rs`

---

### DAO-002: DAO cell detection using wrong hash type (bc85c0e)

**Symptom**: DAO cells not detected even with correct code_hash.

**Root Cause**: Was computing full script hash from type_script, then comparing to DAO code_hash. Should compare type_script's `code_hash` field directly.

```rust
// WRONG: Computing script hash
let type_hash = ScriptParser::compute_script_hash(type_script);
return Self::is_dao_type_script(&type_hash);

// CORRECT: Compare code_hash directly
let code_hash = parse_hex_to_bytes(&type_script.code_hash);
return Self::is_dao_code_hash(&code_hash);
```

**Lesson**: CKB script identification: `code_hash` identifies the script code, `script_hash` is the unique identity of a specific script instance (code_hash + hash_type + args). For detecting script types, compare `code_hash`, not `script_hash`.

**Reference**: `docs/rfcs/rfcs/0022-transaction-structure` - Script structure.

**Files**: `crates/indexer/src/parser/dao.rs`

---

### DAO-003: Withdrawal completion lookup by wrong field (0535f99)

**Symptom**: DAO withdrawals not being recorded as completed.

**Root Cause**: `complete_dao_withdrawal` was looking up deposits by the withdraw request cell's `tx_hash`, but `dao_deposits` tracks by original deposit `tx_hash`. Need to lookup by `withdraw_request_tx` column.

**The DAO withdrawal process**:

1. Deposit TX creates DAO cell → record in `dao_deposits(tx_hash=deposit_tx)`
2. Withdraw Request TX consumes deposit, creates request cell → update `dao_deposits.withdraw_request_tx`
3. Withdraw Completion TX consumes request cell → lookup by `withdraw_request_tx`, not by request cell's tx_hash

**Lesson**: Trace the full lifecycle of multi-phase protocols before implementing. DAO has 3 phases - each references the previous differently.

**Reference**: `docs/rfcs/rfcs/0023-dao-deposit-withdraw` - DAO lifecycle.

**Files**: `crates/indexer/src/db/writer.rs`

---

### DAO-004: Compensation calculation not following RFC-0023 (af92ac8)

**Symptom**: Incorrect compensation amounts displayed.

**Root Cause**: Multiple errors in compensation calculation:

1. Not extracting AR (accumulated rate) from block DAO field correctly (bytes 8-16, little-endian u64)
2. Using total capacity instead of free capacity (capacity - 102 CKB occupied)
3. Not fetching withdraw_request_block to get correct AR for phase 2

**Correct formula** (per RFC-0023):

```
free_capacity = capacity - 102_00000000 (occupied bytes)
compensation = free_capacity * (AR_withdraw / AR_deposit) - free_capacity
```

**DAO field structure** (32 bytes):

- Bytes 0-7: Total issuance (u64 LE)
- Bytes 8-15: Accumulated Rate (u64 LE) ← used for compensation
- Bytes 16-23: Secondary issuance accumulator
- Bytes 24-31: Occupied capacity accumulator

**Lesson**: Read the RFC thoroughly. CKB uses non-obvious encodings (LE u64 in fixed byte ranges). The 102 CKB occupied capacity is a protocol constant.

**Reference**: `docs/rfcs/rfcs/0023-dao-deposit-withdraw` - Section on compensation calculation.

**Files**: `crates/indexer/src/db/writer.rs`, `crates/api/src/routes/dao.rs`

---

### DAO-005: Circulating supply not populated (7b6ce8c)

**Symptom**: Deposit-to-circulation ratio chart showing zero.

**Root Cause**: `dao_daily_snapshots.total_issuance` was never populated. Need to extract total issuance from block DAO field (first 8 bytes, LE u64).

**Lesson**: When adding derived statistics, trace data lineage back to source. `total_issuance` requires parsing the DAO field from blocks.

**Files**: `crates/indexer/src/db/writer.rs`

---

### DAO-006: APC using wrong formula (716e355)

**Symptom**: DAO page showed ~9% APC instead of correct ~4.86%.

**Root Cause**: Was calculating APC from deposit/compensation ratio instead of AR (accumulated rate) growth.

```rust
// WRONG: Using deposit-based calculation
let apc = (total_compensation / total_deposit) * 100;

// CORRECT: Using AR growth rate
let ar_ratio = ar_current as f64 / ar_one_year_ago as f64;
let apc = (ar_ratio.powf(1.0 / years) - 1.0) * 100.0;
```

**Lesson**: APC measures the DAO's compensation rate over time. It's derived from how fast AR grows, not from summing deposits/compensations (which is affected by deposit timing and duration).

**Reference**: `docs/DAO_CALCULATIONS.md` - comprehensive calculation documentation added.

**Files**: `crates/api/src/routes/dao.rs`, `crates/indexer/src/db/writer.rs`

---

### DAO-007: Secondary issuance counting all deposits (5ce76af)

**Symptom**: Secondary issuance pie chart showed burnt at ~35% instead of correct ~65-70%.

**Root Cause**: The `total_deposit` query counted ALL deposits ever made, not just active deposits at each date. Withdrawn deposits were still being counted.

```sql
-- WRONG: Counts all deposits including withdrawn
SELECT SUM(capacity) FROM dao_deposits WHERE deposit_timestamp::date <= date

-- CORRECT: Only count active deposits (not yet withdrawn)
SELECT SUM(capacity) FROM dao_deposits
WHERE deposit_timestamp::date <= date
  AND (withdraw_timestamp IS NULL OR withdraw_timestamp::date > date)
```

**Lesson**: Point-in-time queries for cumulative statistics must filter out records that have been "removed" (withdrawn) by that point.

**Files**: `crates/indexer/src/db/writer.rs`

---

### DAO-008: Cell status check inverted in migration (829caf6)

**Symptom**: DAO withdrawal backfill migration didn't find expected cells.

**Root Cause**: Migration 009 used `c.status = 0` (live) but should have checked for consumed cells. In this schema, `status=1` means consumed.

**Lesson**: Schema semantics can change across versions. Always verify column value meanings before writing migrations, especially when backfilling data.

**Files**: `crates/indexer/src/db/writer.rs` (migration consolidated into `001_init.sql`)

---

### DAO-009: Phase 2 withdrawal not detected (e531c08)

**Symptom**: DAO withdrawal completions (Phase 2) not being recorded.

**Root Cause**: `find_consumed_dao_deposits` was only matching by `tx_hash` (original deposit). Phase 2 consumes the **withdraw request cell**, not the original deposit. Need to also match `withdraw_request_tx` for `status=1` records.

```sql
-- WRONG: Only matches original deposits
WHERE tx_hash = $1 AND output_index = $2

-- CORRECT: Match both Phase 1 and Phase 2
WHERE (tx_hash = $1 AND output_index = $2)
   OR (withdraw_request_tx = $1 AND status = 1)
```

**DAO withdrawal lifecycle reminder**:

1. Phase 1 (Withdraw Request): Consumes original deposit cell → match by `tx_hash`
2. Phase 2 (Withdrawal Completion): Consumes withdraw request cell → match by `withdraw_request_tx`

**Lesson**: Multi-phase protocols require matching against different fields depending on which phase is being processed. The consumed cell in Phase 2 is the output of Phase 1, not the original input.

**Reference**: `docs/rfcs/rfcs/0023-dao-deposit-withdraw`

**Files**: `crates/indexer/src/db/writer.rs`

---

### DAO-010: APC calculated from AR growth instead of issuance formula (8d42894)

**Symptom**: Estimated APC showing ~2.9% instead of correct ~4.8%.

**Root Cause**: Was calculating APC from AR growth rate between blocks (which measures actual depositor returns). The correct "Estimated APC" should use the theoretical formula based on secondary issuance rate.

```rust
// WRONG: AR-based calculation (measures historical returns)
let ar_ratio = ar_current as f64 / ar_one_year_ago as f64;
let apc = (ar_ratio.powf(1.0 / years) - 1.0) * 100.0;

// CORRECT: Issuance-based formula (theoretical max rate)
const SECONDARY_ISSUANCE_PER_YEAR: u64 = 1_344_000_000_00000000;
let apc = (SECONDARY_ISSUANCE_PER_YEAR as f64 / total_issuance as f64) * 100.0;
```

**Key distinction**:

- **Estimated APC** = theoretical max if 100% deposited = `secondary_issuance / total_issuance`
- **Nominal APC** = historical based on AR growth = actual returns depositors received

**Lesson**: "APC" can mean different things. Clarify which metric is being displayed and use the correct formula. See `docs/DAO_CALCULATIONS.md` for full specification.

**Files**: `crates/indexer/src/db/writer.rs`, `crates/api/src/routes/dao.rs`

---

### DAO-011: Circulation ratio using total_issuance instead of real circulating (c14b29b)

**Symptom**: Deposit-to-circulation ratio showing ~17% instead of correct ~22%.

**Root Cause**: Was dividing deposits by `total_issuance` (33.6B+ at genesis). Should divide by actual `circulating` supply which excludes burnt CKB.

```rust
// WRONG: Uses total_issuance (includes burnt)
let ratio = deposit as f64 / total_issuance as f64;

// CORRECT: Subtract all burnt CKB
const GENESIS_BURNT: u128 = 8_400_000_000_00000000;
let total_burnt = GENESIS_BURNT + secondary_burnt;
let circulating = total_issuance.saturating_sub(total_burnt);
let ratio = deposit as f64 / circulating as f64;
```

**CKB supply model**:

- `total_issuance` (dao field C) = 33.6B genesis + all issuance since
- `genesis_burnt` = 8.4B (never circulated, but counted in total_issuance)
- `secondary_burnt` = cumulative burnt secondary issuance
- `circulating` = total_issuance - genesis_burnt - secondary_burnt

**Lesson**: Always subtract burnt CKB when calculating circulation-based ratios. The 8.4B genesis burnt is "issued but never circulated". See `docs/DAO_CALCULATIONS.md` for supply model.

**Reference**: `docs/DAO_CALCULATIONS.md` - CKB Supply Model section

**Files**: `crates/api/src/routes/dao.rs`, `crates/api/src/warmup.rs`

---

### DAO-012: Total Supply chart starting at 33.6B instead of 25.2B (8d42894)

**Symptom**: Total Supply chart showed 33.6B at genesis, misleading users.

**Root Cause**: Chart displayed `total_issuance` directly. Genesis `total_issuance` is 33.6B, but 8.4B was immediately burnt and never entered circulation.

**Correct display**:

- Genesis circulating = 25.2B (not 33.6B)
- Chart should show `total_issuance - genesis_burnt - secondary_burnt`

**Lesson**: For user-facing "supply" charts, always show circulating supply (minus burnt), not raw `total_issuance`. Users expect to see tokens that actually exist in circulation.

**Files**: `crates/api/src/warmup.rs`, `crates/api/src/routes/statistics.rs`

---

### DAO-013: Circulation ratio chart showing wrong values during batch sync

**Symptom**: Deposit-to-circulation ratio chart showing suspicious/incorrect historical values.

**Root Cause**: `update_dao_daily_snapshot` used a tip-level cumulative source for all dates, so historical days inherited the same value. During batch sync, this made every past snapshot read as if it were "today".

**Correct approach**:

1. Prefer previous day's snapshot as the cumulative base (historical continuity).
2. Only fall back to current aggregate source when no previous snapshot exists.

**Lesson**: When creating historical snapshots during batch sync, cumulative values must be derived from previous snapshots, not from the current aggregate table. The aggregate table reflects the tip, not historical state.

**Reference**: Similar to STATS-001 (cumulative values wrong for new days).

**Files**: `crates/indexer/src/db/writer.rs`, `crates/indexer/src/db/writer_v2.rs`

---

### DAO-014: Secondary issuance burnt percentage regression (fbda36a)

**Symptom**: Secondary issuance chart showing abnormally low burnt percentage (~35% instead of ~65-70%).

**Root Cause**: Commit `5ce76af` correctly fixed the issue with a simple time-window predicate:

- Include deposits created on or before the target day.
- Exclude deposits already withdrawn on or before that day.

But 8 minutes later, commit `fbda36a` replaced it with complex status-branch logic.

The complex logic is flawed because:

1. `status = 0` includes deposits unconditionally, ignoring their actual withdrawal state
2. `status = 1 AND withdraw_request_timestamp IS NULL` is a contradictory condition that shouldn't exist but may match edge cases
3. The logic relies on `status` field correctness, which is a separate concern

**Lesson**:

1. Don't "improve" a working fix without understanding why it worked
2. Simpler logic is often more correct - the withdrawal state is fully determined by `withdraw_timestamp`
3. Avoid adding dependencies on field correctness (status) when a simpler field (timestamp) suffices
4. Watch for commits that immediately follow fixes - they may inadvertently revert them

**Files**: `crates/indexer/src/db/writer.rs`

---

### DAO-015: Secondary issuance dao_compensation calculated with wrong deposit value

**Symptom**: Secondary issuance chart showed burnt at ~64% instead of correct ~74%.

**Root Cause**: The calculation used **current** `total_dao_deposits` for all historical blocks, instead of the deposit amount **at that block's time**.

This caused early blocks to use inflated deposit values (~22% of total issuance) instead of the actual lower values at that time (~5-10%), resulting in overestimated `dao_compensation` and underestimated `burnt`.

**Failed fix attempt**: Tried using DAO field `S` (secondary_pool) difference between blocks. But `S` is "total unissued secondary issuance" which equals `non_miner - claimed_compensation`, not `dao_compensation`. This made burnt nearly 0%.

**Correct fix**: Use deposits active at that specific block height:

- Include deposits created no later than the target block.
- Exclude deposits consumed before or at that target boundary.
- Then apply RFC-0015: `dao_compensation = non_miner * deposit / (C - U)`.

**Key insight**:

- `C - U` equals `deposit + liquid` (total capacity minus occupied)
- `dao_compensation / non_miner = deposit / (C - U)`
- `burnt / non_miner = liquid / (C - U)`

**Lesson**:

1. Point-in-time calculations need point-in-time data, not current state
2. DAO field `S` is NOT the same as `dao_compensation` - read RFC-0023 carefully
3. Always verify calculations against known correct values (e.g., explorer.nervos.org)

**Reference**: RFC-0015 (CKB Cryptoeconomics), RFC-0023 (DAO Deposit/Withdraw)

**Files**: `crates/indexer/src/sync/indexer.rs`, `crates/indexer/src/db/writer.rs`

---

### DAO-016: Secondary issuance off-by-one in deposit query

**Symptom**: Burnt percentage showing ~48% instead of correct ~72%. DAO compensation inflated.

**Root Cause**: `get_dao_deposits_at_block` had two off-by-one errors in the active-deposit boundary conditions.

Per RFC-0023, block N's secondary issuance distribution uses `U_{i-1}` and `C_{i-1}` (previous block's state). So for calculating block N's distribution, we need deposits active at end of block N-1.

Use state at end of `N-1`:

- Deposit side: use `< N` instead of `<= N` (exclude deposits created at block `N`).
- Withdraw side: use `>= N` instead of `> N` (include withdrawals that are still active at end of `N-1`).

**Impact**:

- `deposit_block_number <= N` includes deposits made at block N that weren't yet active at end of N-1 → inflates `dao_deposits`
- `withdraw_block > N` excludes deposits withdrawn at block N that WERE still active at end of N-1 → deflates `dao_deposits`
- Net effect: During deposit growth, more deposits than withdrawals → dao_deposits inflated → burnt percentage too low

**Lesson**: When protocol calculations use "previous block state", queries must use `<` not `<=` for creation events, and `>=` not `>` for consumption events.

**Reference**: RFC-0023 line 124: `S_i = S_{i-1} - I_i + s_i - floor(s_i * U_{i-1} / C_{i-1})`

**Files**: `crates/indexer/src/db/writer.rs`

---

### DAO-017: Withdrawing cells counted as new deposits

**Symptom**: Burnt percentage showing ~57% instead of ~72%. DAO compensation approximately 2x higher than expected.

**Root Cause**: `parse_deposits_from_cells` only checked `type_code_hash == DAO && data_size == 8`, but did NOT verify that `data == [0; 8]` (deposit) vs non-zero (withdrawing cell).

Per RFC-0023:

- Deposit cell: data = 8 bytes of zeros
- Withdrawing cell: data = 8 bytes containing deposit block number (little-endian u64)

```rust
// WRONG: Both deposit and withdrawing cells pass this check
if type_code_hash == DAO && cell.data_size == 8 { ... }

// CORRECT: Only deposit cells (data is all zeros)
if type_code_hash == DAO && cell.data_size == 8 && cell.data == [0u8; 8] { ... }
```

**Impact**: Each deposit was counted TWICE in `dao_deposits`:

1. When deposit cell created (correct)
2. When withdrawing cell created in Phase 1 (incorrect - this is the same deposit!)

This inflated `dao_deposits` by ~2x, causing DAO compensation to be ~2x higher and burnt percentage to be correspondingly lower.

**Note**: The correct function `parse_deposits` (using TransactionView) DID check `dao_cell.state != DaoState::Deposit`, but the batch sync used `parse_deposits_from_cells` which lacked this check.

**Files**: `crates/indexer/src/parser/dao.rs`

---

### DAO-018: Secondary issuance overcounting from CKB S-field protocol upgrade drops

**Symptom**: Cumulative secondary issuance values (mining_reward, deposit_compensation, treasury_amount) exceeded the on-chain S field by ~4.7% (~321M CKB). Verify checks X13-X15 failed against CKB Explorer.

**Root Cause**: The CKB DAO header's S field (cumulative non-miner secondary issuance) **physically decreases** at protocol upgrade boundaries. This was observed at 6+ points in the chain's history:

| Date       | Approximate S Drop |
| ---------- | ------------------ |
| 2020-07-01 | ~1.5M CKB          |
| 2021-07-29 | ~1.2M CKB          |
| 2021-09-20 | ~0.9M CKB          |
| 2021-12-03 | ~32M CKB           |
| 2022-10-17 | ~62M CKB           |
| 2024-10-17 | ~5.4M CKB          |

The code computed `s_delta = (S_today - S_prev).max(0)`, which:

1. Clamped the negative delta to 0 (discarded the decrease)
2. **Still updated `prev_secondary_pool` to the lower S value**
3. In the next batch, `s_delta = S_next - S_low` was inflated by the amount of the drop

This was particularly destructive at **batch boundaries**: if a batch ended mid-day after an S drop, the partial-day snapshot stored the low S value. The next batch then computed an inflated s_delta from that low base, permanently overcounting the cumulative.

```rust
// WRONG: discards S drop but still updates prev to the lower value
let s_delta = (secondary_pool - prev_secondary_pool).max(0);
// ... compute split ...
prev_secondary_pool = secondary_pool; // saves the too-low S!

// CORRECT: allow negative s_delta, absorb into treasury
let s_delta = secondary_pool - prev_secondary_pool;
if s_delta >= 0 {
    // normal split
} else {
    // protocol upgrade: absorb negative into treasury
    (0, 0, s_delta)
}
prev_secondary_pool = secondary_pool;
```

**Lesson**: CKB protocol upgrades can retroactively recalculate the DAO S field, causing it to decrease. Never assume on-chain cumulative fields are monotonically increasing. When computing deltas from cumulative values, handle negative deltas explicitly rather than clamping to zero.

**Files**:

- `crates/indexer/src/sync/indexer.rs` — inline snapshot computation (2 paths)
- `crates/ckbadger-store/src/stats_ops.rs` — rebuild path

**Tests**: `stats_ops::tests::test_dao_snapshot_negative_s_delta_protocol_upgrade`, `stats_ops::tests::test_dao_snapshot_negative_s_delta_batch_boundary`

---

### DAO-019: total_deposit and depositors_count 10% too high vs explorer

**Symptom**: Verify checks nervos_dao_total_deposit (+10.4%), nervos_dao_depositors_count (+8.3%), nervos_dao_average_deposit_time (+9.7%), nervos_dao_treasury_amount (-1.25%) all failing.

**Root Cause**: CKB explorer subtracts deposits from `total_deposit` at phase-1 withdrawal (when deposit cell is consumed by withdraw request), not at phase-2 completion. Our code counted both status=0 (active deposit) and status=1 (withdraw request pending) in `total_deposited` and `total_depositors`. The ~81T shannons difference was pending withdrawal capacity.

Confirmed from explorer source: `process_withdraw_dao_events!` does `total_deposit -= withdraw_amount` at phase-1. The `depositor` scope is `DaoEvent.where(event_type: "deposit_to_dao", consumed_transaction_id: nil)` — only unconsumed deposits.

**Fix**: Changed `refresh_latest_dao_statistics` and API accumulator to only count status=0 for `total_deposited`, `total_depositors`, `average_deposit_days`, and `unclaimed_compensation`. Status=1 reported separately as `pending_withdrawal_capacity`.

**Lesson**: When comparing against an external reference, verify their exact definition — "deposited in DAO" can mean "unconsumed deposit cells only" (explorer) or "all locked CKB including pending withdrawals" (protocol-level). Read the reference implementation's source code.

**Files**: `crates/indexer/src/db/writer/statistics.rs`, `crates/api/src/routes/dao.rs`

---

### DAO-020: cumulative depositors 17% below explorer (known acceptable)

**Symptom**: Verify check explorer_total_depositors_count showing ours=66,009 vs explorer=79,276 (16.7% deviation).

**Root Cause**: Explorer uses incremental accumulation: `yesterday_total + daily_new_active_depositors`. The daily count includes returning depositors (withdrew all deposits, then deposited again), causing the cumulative total to re-count them. Our `cumulative_depositors` uses an `ever_deposited` HashSet that tracks each address exactly once (first deposit only). Our value is more accurate.

**Decision**: Accepted as known discrepancy. Widened X26 tolerance to 20%. Our definition is protocol-correct; the explorer's incremental formula has an inherent overcount.

**Files**: `crates/indexer/src/verify/explorer.rs`

---

## Category: Statistics & Charts

### STATS-001: Cumulative values wrong for new days (19ee513)

**Symptom**: `daily_statistics.cumulative_cells` and `cumulative_data_size` showed incorrect values, sometimes negative or resetting.

**Root Cause**: INSERT path was using only today's delta instead of `prev_cumulative + delta`. The update path was correct, but first-write path was wrong.

**Lesson**: Cumulative/rolling values need special handling on INSERT vs UPDATE. Test both paths - first record of the day (INSERT) vs subsequent records (UPDATE).

**Files**: `crates/indexer/src/db/writer.rs`

---

### STATS-002: Activity charts returning empty (f261854)

**Symptom**: Transaction and cell activity charts showed no data.

**Root Cause**: Charts were querying `daily_statistics` table which wasn't being populated by indexer. Changed to query directly from source tables (`transactions`, `cells`).

**Lesson**: Don't rely on denormalized/aggregated tables unless you're certain they're populated. When in doubt, query source tables directly (with appropriate aggregation).

**Files**: `crates/api/src/routes/statistics.rs`

---

### STATS-003: Incomplete latest day shown in charts (e4f4344)

**Symptom**: Charts showed misleading drop on latest day (partial data).

**Root Cause**: Daily stats for current day are incomplete (day not finished). Showing partial data misrepresents trends.

**Fix**: Exclude latest day from daily aggregation queries:

```sql
WHERE date < (SELECT MAX(date) FROM daily_block_stats)
```

**Lesson**: Time-series charts with daily aggregation should exclude incomplete periods.

**Files**: `crates/api/src/routes/statistics.rs`

---

### STATS-004: Chart edge data points not selectable (6c079c5)

**Symptom**: Mouse hover near chart edges didn't select first/last data points.

**Root Cause**: When mouse X was outside chart bounds (negative or beyond width), binary search returned invalid indices.

**Files**: `frontend/components/ui/line-chart.tsx`

---

### STATS-005: Percentage values displayed 100x too large (a487190)

**Symptom**: Charts showing percentages like 1120% instead of 11.2%.

**Root Cause**: API returned values already in percentage form (e.g., `11.20` for 11.20%), but frontend's `formatValue` multiplied by 100 again.

```typescript
// WRONG: Double multiplication
formatValue: (v) => `${(v * 100).toFixed(2)}%`;

// CORRECT: Value is already in percentage
formatValue: (v) => `${v.toFixed(2)}%`;
```

**Lesson**: Establish a contract between API and frontend for percentage values. Document whether values are 0-1 (ratio) or 0-100 (percentage). Consistency prevents this class of bugs.

**Files**: `frontend/components/ui/line-chart.tsx`

---

### STATS-006: Statistics fields not populated during batch sync (41c8786, 5e0cf52, e753200)

**Symptom**: Multiple charts showing all zeros (On-Chain Data Size, Epoch Time Distribution, Average Block Time).

**Root Cause**: `indexer_v2` batch sync mode wasn't populating these fields in `daily_statistics`. Fields were only updated in real-time sync mode.

**Affected fields**:

- `total_data_size` - cumulative on-chain data
- `epoch_time_distribution` - epoch duration histogram
- `avg_block_time_ms` - daily average block time

**Lesson**: When adding statistics fields, ensure BOTH sync modes populate them:

1. **Batch sync** (`indexer_v2.rs`) - historical data catchup
2. **Real-time sync** (`writer.rs`) - live block processing

Test by wiping database and re-syncing from genesis.

**Files**: `crates/indexer/src/db/writer_v2.rs`, `crates/indexer/src/sync/indexer_v2.rs`

---

### STATS-007: Home hashRate overstated ~20% after every epoch difficulty step

**Date**: 2026-08-01

**Symptom**: `/statistics/network` `hashRate` read 87.98 PH/s while the exact
windowed value was 73.54 PH/s, right after an epoch difficulty increase; the
error decayed over the next ~600 blocks and recurred at every epoch boundary.

**Root Cause**: `hash_rate = tip_epoch_difficulty / avg_block_time` applied the
tip epoch's difficulty to a 600-gap window that still consisted mostly of
previous-epoch (lower-difficulty) blocks — mixing one epoch's difficulty with
another epoch's block rate.

**Fix**: Estimate from actual work in the window:
`Σ per-block compact_to_difficulty(compact_target) / window span seconds`,
excluding the oldest boundary block's work (it predates the span). The
displayed `difficulty` field stays tip-epoch difficulty.

**Lesson**: A rate derived from difficulty is only valid over blocks mined at
that difficulty. Any window crossing an epoch boundary must sum per-block
work, not scale a point difficulty.

---

### STATS-008: Asset-ecosystem capacity breakdown mixed units (DAO showed 161%)

**Date**: 2026-08-01

**Symptom**: `/statistics/asset-ecosystem` `capacityBreakdown` reported DAO at
161.01% and the categories summed to 162.6%; `other` was silently clamped to 0.

**Root Cause**: Numerators were full cell capacities (DAO `total_deposited`,
token/object owned capacity) but the denominator was the DAO snapshot's
`occupied_capacity` (knowledge size — occupied bytes only, where a DAO cell
contributes ~102 CKB, not its deposit). `other = clamp(total - categorized, 0)`
masked the structural violation as a "transient warmup skew".

**Fix**: Denominator is total live capacity `C − S` from the tip header's DAO
field (every issued-but-live shannon sits in a cell); response adds
`totalLiveCapacityCkb`; `other` is the exact remainder and a negative remainder
is a hard error naming all four numbers. `totalKnowledgeSizeCkb` remains as a
standalone stat.

**Lesson**: Every ratio needs numerator and denominator in the same unit, and a
`clamp(…, 0)` on a derived remainder is a bug mask, not robustness.

---

### STATS-009: recent-blocks silently truncated the 24h window at 10,000 blocks

**Date**: 2026-08-01

**Symptom**: `/statistics/recent-blocks` fetched `list_blocks_desc(None, 10000)`
then filtered by cutoff; 2026-07-30 (UTC+8) had 10,141 mainnet blocks in 24h,
so peak days silently lost the oldest ~24 minutes of the window.

**Root Cause**: A one-shot fetch sized by the ~8,640-block estimate treated an
estimate as a bound.

**Fix**: Cursor-paginate until the first block at or before the cutoff (or
store exhaustion), with a generous safety bound that returns an explicit error
instead of truncating.

**Lesson**: Never bound a time-window query by an estimated row count; page
until the boundary condition is actually seen, and make any safety cap loud.

---

## Category: Docker & Build

### BUILD-001: Rust version compatibility (0ebb92c, 3d5e392, 2dc515e)

**Timeline**:

1. `async-graphql v7` requires Rust 1.85+ → upgraded Dockerfiles
2. `home` crate version incompatible with 1.85 → downgraded `home` crate
3. `async-graphql` later required edition 2024 (Rust 1.89+) → removed GraphQL temporarily

**Lesson**:

- Pin critical dependency versions in production
- Check MSRV (minimum supported Rust version) of dependencies before upgrading
- Have a rollback plan for major dependency changes

**Files**: `docker/Dockerfile.api`, `docker/Dockerfile.indexer`, `crates/api/Cargo.toml`

---

### BUILD-002: Frontend Docker standalone output path (05f5a42, 195d72f)

**Symptom**: Frontend Docker build failing or missing files.

**Root Cause**: Next.js standalone output path varies based on working directory structure. When building in monorepo, standalone output is at `.next/standalone/frontend/`, not `.next/standalone/`.

**Lesson**: When using Next.js standalone in monorepo, check actual output structure. The standalone folder mirrors the build context structure.

**Files**: `docker/Dockerfile.frontend`

---

### BUILD-004: Next.js typedRoutes breaking Docker (88072b9)

**Symptom**: Docker build failing with TypeScript errors.

**Root Cause**: `typedRoutes: true` in next.config requires generated route types that aren't available in Docker build context.

**Lesson**: Features that require build-time code generation may not work in isolated Docker builds. Test Docker builds early.

**Files**: `frontend/next.config.ts`

---

### BUILD-005: Host CKB node connectivity (17fefa5)

**Symptom**: Indexer in Docker can't connect to host's CKB node.

**Root Cause**: Container network isolation. Using Docker network with service name didn't work for host-running CKB node.

**Fix**: Use `network_mode: host` for indexer container when CKB runs on host.

**Lesson**: When services need to communicate with host processes, consider `network_mode: host` or proper network bridge configuration.

**Files**: `docker-compose.yml`

---

## Quick Reference: Common Pitfalls

| Area        | Pitfall                             | Prevention                                                                                  |
| ----------- | ----------------------------------- | ------------------------------------------------------------------------------------------- |
| CKB Scripts | Confusing code_hash vs script_hash  | code_hash = script type, script_hash = instance identity                                    |
| CKB Scripts | Hardcoded hashes                    | Verify against chain, reference RFC-0024                                                    |
| DAO         | Multi-phase tracking                | Map full lifecycle before implementing                                                      |
| DAO         | Compensation formula                | Follow RFC-0023 exactly, use free_capacity                                                  |
| DAO         | DAO field parsing                   | 32 bytes, 4 x u64 LE, check byte offsets                                                    |
| DAO         | APC calculation                     | Keep estimated and nominal models distinct; both use the persisted network genesis baseline |
| DAO         | Point-in-time aggregations          | Filter out withdrawn deposits for historical snapshots                                      |
| DAO         | Phase 2 withdrawal lookup           | Resolve the request outpoint through `dao_by_withdraw_tx`                                   |
| Supply      | Using total_issuance as circulating | Use exact `C - GenesisBaseline.burnt - S`                                                   |
| Supply      | Confusing issuance vs circulating   | Read `docs/DAO_CALCULATIONS.md` supply model                                                |
| Indexer     | Fields not in batch sync            | Ensure both real-time AND batch sync populate all fields                                    |
| Frontend    | Percentage double-multiply          | Establish API contract: ratio (0-1) or percent (0-100)                                      |
| Docker      | Missing files                       | Verify all runtime deps are COPY'd                                                          |
| Docker      | Network isolation                   | Use host network or proper bridging                                                         |
| Charts      | Incomplete data                     | Exclude current incomplete period                                                           |

---

## CKB-Specific Constants

```rust
// DAO
const DAO_CODE_HASH: &str = "0x82d76d1b75fe2fd9a27dfbaa65a039221a380d76c926f378d3f81cf3e7e13f2e";
const SECONDARY_ISSUANCE_PER_YEAR: u64 = 1_344_000_000_00000000; // 1.344B CKB/year

// DAO field extraction (32 bytes total)
fn extract_total_issuance(dao: &[u8]) -> u64 { u64::from_le_bytes(dao[0..8]) }
fn extract_ar(dao: &[u8]) -> u64 { u64::from_le_bytes(dao[8..16]) }

// Compensation formula: 102 CKB is only the standard secp DAO-cell case.
// Persist and use the deposit cell's exact occupied capacity.
let free = capacity - exact_occupied_capacity;
let compensation = free * ar_withdraw / ar_deposit - free;

// GenesisBaseline is derived from block 0 and persisted per network.
let baseline = store.get_genesis_baseline()?.expect("required invariant");

// Protocol circulating supply (NOT the same as total_issuance).
let circulating = total_issuance - baseline.burnt - secondary_pool_s;

// Estimated APC: explorer-compatible continuous-compounding model,
// seeded with baseline.total_issuance.
let estimated_apc = calculate_estimated_apc(
    epoch_number,
    epoch_index,
    epoch_length,
    baseline.total_issuance,
);

// Nominal chart: separate theoretical supply curve, seeded with exact genesis circulation.
let nominal_genesis_supply = baseline.total_issuance - baseline.burnt;
```

---

## Category: Testing

### TEST-001: Pre-commit hooks blocking on pre-existing warnings (a55df69)

**Symptom**: Git commits rejected by pre-commit hook due to clippy warnings.

**Root Cause**: Husky pre-commit hook runs `cargo clippy` with `-D warnings` (deny all warnings). Existing code had ~80 warnings (type complexity, manual clamp, unused variables) that predated the hook setup.

**Workaround**: Use `git commit --no-verify` for commits that don't introduce new warnings.

**Proper Fix**: Clean up existing clippy warnings in a separate PR, then enable strict mode.

**Lesson**: When adding CI/CD enforcement, ensure existing code passes first. Otherwise you create friction for unrelated changes.

**Files**: `.husky/pre-commit`, `.github/workflows/ci.yml`

---

### TEST-002: Vitest globals not recognized in test files (a55df69)

**Symptom**: TypeScript errors for `describe`, `it`, `expect` in test files.

**Root Cause**: Vitest globals need to be declared in `tsconfig.json` types array.

```json
// tsconfig.json
{
  "compilerOptions": {
    "types": ["vitest/globals", "@testing-library/jest-dom"]
  }
}
```

**Lesson**: When adding test frameworks, update TypeScript configuration to include their type definitions.

**Files**: `frontend/tsconfig.json`, `frontend/vitest.config.mts`

---

### TEST-003: MSW handlers not intercepting API calls (a55df69)

**Symptom**: Tests making real network requests instead of using mocked responses.

**Root Cause**: MSW server not started before tests. Need setup file that starts server in `beforeAll`.

```typescript
// __tests__/setup.ts
import { server } from './msw/server';

beforeAll(() => server.listen({ onUnhandledRequest: 'error' }));
afterEach(() => server.resetHandlers());
afterAll(() => server.close());
```

**Lesson**: MSW requires explicit lifecycle management. The `onUnhandledRequest: 'error'` option catches missing handlers early.

**Files**: `frontend/__tests__/setup.ts`, `frontend/__tests__/msw/server.ts`

---

### TEST-005: Background tasks interfering with tests (a55df69)

**Symptom**: API integration tests hanging or timing out.

**Root Cause**: `AppConfig` was starting background tasks (warmup cache, WebSocket broadcaster) during tests. These tasks blocked or competed with test execution.

**Fix**: Add `start_background_tasks: bool` to `AppConfig`, default to `true` in production, `false` in tests.

```rust
pub struct AppConfig {
    pub start_background_tasks: bool,  // false in tests
}
```

**Lesson**: Test environments need different behavior than production. Use configuration flags to disable async background processes in tests.

**Files**: `crates/api/src/lib.rs`, `crates/api/src/main.rs`

---

## Category: Indexer

### IDX-001: sync_status updated before DAO/UDT processing complete

**Symptom**: DAO deposits, UDT transfers, or token statistics missing after indexer restart following a crash.

**Root Cause**: In `sync_blocks_batch()`, `flush_batch_stats()` (which updates `sync_status.tip_block_number`) was called BEFORE DAO and UDT processing completed. If the indexer crashed after sync_status update but before DAO/UDT writes, the batch would not be reprocessed on restart.

```rust
// WRONG order:
flush_batch_stats(&batch_stats).await?;  // Marks batch complete
// ... then DAO processing
// ... then UDT processing
// If crash here, data lost forever

// CORRECT order:
// ... DAO processing
// ... UDT processing
flush_batch_stats(&batch_stats).await?;  // Marks batch complete LAST
```

**Lesson**: In batch processing, the "completion marker" (sync_status update) must be the LAST operation. All data writes must complete before marking the batch as processed. This ensures crash recovery will reprocess incomplete batches.

**Files**: `crates/indexer/src/sync/indexer.rs`

---

### IDX-002: Reorg did not rollback token statistics

**Symptom**: After a chain reorganization, token `total_supply`, `holders_count`, `transfers_count`, and `token_balances` were inconsistent with actual on-chain state.

**Root Cause**: `execute_reorg()` deleted `token_transfers` but did not:

1. Reverse the `total_supply` changes from mints/burns
2. Recalculate `token_balances` from remaining transfers
3. Update `holders_count` and `transfers_count`

**Fix**: Added `rollback_token_statistics()` that:

1. Identifies affected tokens
2. Reverses supply changes (subtracts mints, adds back burns)
3. Decrements transfer counts
4. Rebuilds balances from remaining transfers
5. Recalculates holder counts

**Lesson**: When implementing rollback logic, trace ALL side effects of the operations being rolled back. Token transfers affect 4 tables: `token_transfers`, `tokens` (supply, counts), `token_balances`.

**Files**: `crates/indexer/src/db/writer.rs`

---

### IDX-003: DAO daily snapshots only updated for last date in batch

**Symptom**: `dao_daily_snapshots` table missing rows for historical dates. Charts using this table (`/charts/total-supply`, `/charts/secondary-issuance`, `/dao/charts/*`) showed gaps or incorrect data after batch sync.

**Root Cause**: In `flush_batch_stats()`, when a batch spanned multiple days, only the **last** date's snapshot was created:

```rust
// WRONG: Only updates the max date
if let Some(last_date) = stats.dao_snapshot_dates.iter().max() {
    self.writer.update_dao_daily_snapshot(*last_date).await?;
}

// CORRECT: Update ALL dates in chronological order
let mut snapshot_dates: Vec<_> = stats.dao_snapshot_dates.iter().collect();
snapshot_dates.sort();
for date in snapshot_dates {
    self.writer.update_dao_daily_snapshot(*date).await?;
}
```

**Impact**: During initial sync (or any batch spanning multiple days), intermediate dates never got `dao_daily_snapshots` rows. Charts showed incomplete data series.

**Lesson**: When batch operations accumulate data for multiple time periods, ensure ALL periods are flushed, not just the latest. The chronological order matters for cumulative calculations.

**Files**: `crates/indexer/src/sync/indexer.rs`

---

### IDX-004: Pipeline batch mismatch due to fetcher/writer race condition

**Symptom**: Repeated warnings during sync:

```
WARN Pipeline batch mismatch: expected 4086800, got 4086700. Draining stale batches.
INFO Drained 2 stale batches from pipeline
```

**Root Cause**: The pipeline fetcher task re-read `db_tip` from database every iteration to calculate `start_block`. But the writer task advances `db_tip` after processing each batch. When fetcher queued multiple batches (up to `pipeline_buffer=2`) before writer processed them:

1. Fetcher reads db_tip=4086699 → queues batch 4086700-4086799
2. Fetcher reads db_tip=4086699 (stale!) → queues batch 4086700-4086799 AGAIN
3. Writer processes first batch → db_tip becomes 4086799
4. Writer receives second batch (4086700) but expects 4086800 → **mismatch**

```rust
// WRONG: Re-read db_tip every iteration
loop {
    let (db_tip, _) = repo.get_sync_tip().await?;
    let start_block = (db_tip + 1) as u64;
    // ... fetch and send
}

// CORRECT: Track next_block locally
let mut next_block: Option<u64> = None;
loop {
    let start_block = match next_block {
        Some(nb) => nb,
        None => {
            let (db_tip, db_tip_hash) = repo.get_sync_tip().await?;
            // ... calculate from db_tip
        }
    };
    // ... fetch and send
    next_block = Some(end_block + 1);  // Advance locally
}
```

**Impact**: Wasted RPC calls fetching duplicate blocks. Constant warning spam in logs. Slightly reduced sync throughput due to draining stale batches.

**Lesson**: In producer/consumer pipelines, the producer should track its own state rather than re-querying shared state that the consumer modifies. Re-read shared state only on error recovery or explicit resync signals.

**Files**: `crates/indexer/src/sync/indexer.rs`

---

### IDX-005: Pipeline stuck after reorg - fetcher not notified (2026-01-30)

**Symptom**: After a chain reorganization, the indexer becomes stuck with continuous warnings:

```
INFO Reorg completed: fork_point=18499538, depth=1, orphaned_blocks=1, orphaned_txs=6
INFO Reorg handled, draining stale batches
INFO Drained 9 stale batches from pipeline
WARN Pipeline batch mismatch: expected 18499539, got 18499550. Draining stale batches.
WARN Pipeline batch mismatch: expected 18499539, got 18499551. Draining stale batches.
# ... repeats indefinitely, sync speed drops to 0
```

**Root Cause**: The IDX-004 fix introduced `next_block` local state tracking in the fetcher task. However, when a reorg occurs:

1. Writer detects reorg, rolls back DB to fork_point (18499538)
2. Writer drains stale batches from parse channel
3. **Fetcher is unaware** - its `next_block` still holds the old value (e.g., 18499550)
4. Fetcher continues sending batches starting from wrong block
5. Writer keeps rejecting with mismatch, draining, but fetcher keeps sending wrong blocks
6. **Deadlock**: Writer expects 18499539, fetcher sends 18499550+, forever

The periodic db_tip re-check (every 1000 blocks) was not triggered because the fetcher was already past that point.

**Solution**: Added `reorg_notify_flag: Arc<AtomicBool>` for cross-task communication:

```rust
// Writer: Signal fetcher after reorg/mismatch
if start_block != expected_start {
    self.reorg_notify_flag.store(true, Ordering::SeqCst);
    Self::drain_channel(&mut parse_rx).await;
    continue;
}

// Fetcher: Check flag and reset state
if reorg_notify.swap(false, Ordering::SeqCst) {
    info!("Fetcher received reorg notification, resetting next_block");
    next_block = None;  // Force re-query from DB
}
```

**Impact**: Indexer completely stuck after any reorg. Required manual container restart to recover.

**Lesson**: When one task in a pipeline modifies shared state that affects another task's assumptions, explicit notification is required. The "drain stale batches" pattern only clears the channel buffer, but doesn't reset the producer's internal state.

**Related**: IDX-004 (introduced `next_block` tracking to fix duplicate fetches)

**Files**: `crates/indexer/src/sync/indexer.rs`

---

## Category: Performance

### IDX-005: UDT burn/send-all transactions not tracked (2026-01-26)

**Symptom**: Address page showed incorrect asset holdings:

1. `token_balances` showed balance even after all tokens sent away
2. `address_asset_transfers` missing "out" direction records for send transactions
3. Transaction history showed "Received +X Token" but not "Sent -X Token"

**Root Cause**: The UDT processing loop in both `sync_blocks_batch` (pipeline) and `sync_block_optimized` (sequential) skipped transactions that had **no UDT outputs**:

```rust
// WRONG: Skip txs without UDT outputs
let output_udts = UdtParser::parse_udt_cells(tx);
if output_udts.is_empty() {
    continue;  // BUG: Skips burns and send-all transactions!
}
```

When user A sends ALL their tokens to user B:

- Transaction has UDT **inputs** (A's tokens being consumed)
- Transaction has UDT **outputs** (B receiving tokens)
- But from A's perspective, A has no UDT outputs
- The early `continue` caused the entire transaction to be skipped for UDT processing

**Impact**:

1. `token_balances` never decremented for sender
2. `udt_cells` never marked as consumed
3. `address_asset_transfers` missing "direction: out" record
4. `token_transfers` record created but only from output perspective

**Fix**: Restructured UDT processing to:

1. Collect ALL input outpoints from ALL non-cellbase transactions
2. Query `udt_cells` table to identify which inputs are UDT cells
3. Include transactions that have either UDT outputs OR UDT inputs

```rust
// CORRECT: Check both outputs AND inputs
let has_udt_outputs = !tx_info.output_udts.is_empty();
let has_udt_inputs = tx_info.input_outpoints.iter().any(|(tx_hash, idx)| {
    input_udt_info.contains_key(&(tx_hash.clone(), *idx))
        || batch_udt_cells.contains_key(&(tx_hash.clone(), *idx))
});

if has_udt_outputs || has_udt_inputs {
    udt_tx_contexts.push(/* ... */);
}
```

**Test Coverage Added**:

- `parser/udt.rs`: `test_parse_transfers_burn_no_output`, `test_parse_transfers_to_different_address`
- `tests/asset_transfers.rs`: `test_token_balance_decremented_on_burn`, `test_asset_transfer_records_both_directions`

**Lesson**: UTXO-like models require tracking BOTH inputs (consumption) AND outputs (creation). When optimizing by skipping "uninteresting" transactions, verify the skip condition accounts for all relevant cases.

**Files**: `crates/indexer/src/sync/indexer.rs` (both pipeline and sequential modes)

---

## Category: Task Runner (Legacy)

> Historical context: this category describes a legacy task-runner + deferred-flag
> architecture that has been removed. Current bulk sync design is single-shot and
> fail-fast, with required derived data written inline on the canonical sync path
> (no defer + refill/rebuild workflow).

### TR-001 (Legacy): Circular dependency in bulk sync detection deadlocks all rebuild tasks

**Symptom**: After bulk sync completed, `index_rebuild`, `cells_status_rebuild`, and all other rebuild tasks remained in `pending` state indefinitely. Task-runner repeatedly claimed and deferred `index_rebuild` in a hot loop (~1000 times/second).

**Root Cause (legacy design)**: `is_bulk_sync_active()` checked `indexes_deferred || address_balances_deferred || token_deferred` flags in `sync_status`. But these flags are cleared BY the rebuild tasks themselves, creating a circular dependency:

1. `index_rebuild` requires `is_bulk_sync_active() = false` to run
2. `is_bulk_sync_active()` returns `true` because `indexes_deferred = true`
3. Only `index_rebuild` completion sets `indexes_deferred = false`
4. Deadlock: task can never start

**Fix (at that time)**: Changed `is_bulk_sync_active()` to check actual block sync progress via `MAX(timestamp)` from the `blocks` table. If the latest block is within 1 hour of current time, bulk sync is considered complete. This is independent of any deferred flags.

**Current Status**: The deferred flags and task-runner rebuild flow referenced here are removed from current code.

**Lesson**: Never use the output of a task as a precondition for that same task to start. Bulk sync detection should use an orthogonal signal (block recency) rather than rebuild state flags.

**Test Coverage Added**: 5 tests in `crates/task-runner/tests/bulk_sync_protection.rs` - no blocks, old blocks, recent blocks, boundary, empty table.

**Files**: `crates/task-runner/src/db.rs` - `is_bulk_sync_active()`

---

### TR-002 (Legacy): Task-runner hot loop when deferring tasks (no backoff)

**Symptom**: Task-runner consumed 100% CPU and generated millions of log lines per minute, all showing the same task being claimed and deferred.

**Root Cause (legacy design)**: `run_once()` returned `Ok(true)` after deferring a task. The `run_continuous()` loop only sleeps when `Ok(false)` (no task found) or `Err`. So the loop immediately re-claimed the same task with zero delay.

```rust
// Before: claimed + deferred → Ok(true) → no sleep → instant re-claim
self.db.defer_task(task.id, &reason).await?;
return Ok(true);  // BUG: triggers immediate retry
```

**Fix (at that time)**: Changed defer path to return `Ok(false)`, triggering the 5-second poll interval sleep before retrying.

**Lesson**: In poll loops, any path that doesn't make progress must trigger backoff. "Claimed but deferred" is not progress.

**Test Coverage Added**: `test_run_once_returns_false_when_task_deferred` and `test_run_once_returns_true_when_task_executes` in `crates/task-runner/tests/bulk_sync_protection.rs`.

**Files**: `crates/task-runner/src/executor/mod.rs` - `run_once()`

---

## Category: Numeric Safety

### IDX-006: Shannons `i64`/unchecked cast caused overflow risk and pipeline false-idle hang (2026-02-22)

**Symptom**: Bulk sync stalled with repeated idle warnings and no forward progress, while some numeric fields had potential wraparound risk under large values.

**Root Cause**:

1. **Unchecked narrowing conversions (`u64 as i64`)** on sync-critical parsing path:
   - transaction `since`
   - block hex parsing helpers
   - tx `cycles` parsing
     These could silently wrap when input exceeds `i64::MAX`.

2. **Daily shannons deltas stored as `i64`** (`ScriptDailyDelta` / `TokenDailyDelta` / `ClusterDailyDelta` / `SporeDailyDelta` / `NftDailyDelta`), leaving insufficient headroom for long-term cumulative scale.

3. **Daily/Hourly transfer and occupied-capacity aggregates stored as `i64`**
   (`DailyStats.capacity_transferred`, `DailyStats.occupied_capacity_*`, `HourlyStats.capacity_transferred`), which can exceed `i64` under sustained high churn.

4. **Pipeline idle timeout path** could keep waiting even when parser/fetcher task had already exited, creating a false "idle" loop instead of hard failure.

**Fix**:

- Replaced unchecked casts with fail-fast checked conversion (`try_from`) and explicit context in panic/error messages.
- Promoted daily shannons delta value types from `i64` to `i128` across store types, indexer writer/update paths, sync aggregation maps, and API accumulation path.
- Promoted daily/hourly shannons aggregate fields to `i128` and applied checked-add on batch merge paths to fail fast on impossible arithmetic overflow.
- Added checked-add overflow guards when applying daily deltas in writer batch updates.
- On pipeline idle timeout, detect parser/fetcher completion and return error immediately instead of waiting indefinitely.
- Added progress-stall logging (rate-limited) with pipeline stage timings + queue fill ratios to speed up root-cause diagnosis when sync appears alive but block height does not advance.

**Tests Added/Updated**:

- `parser/cell.rs`: overflow panic test for capacity parsing.
- `parser/transaction.rs`: overflow panic test for `since`.
- `parser/block.rs`: overflow panic tests for `parse_hex_i64` / `parse_hex_i32`.
- `indexer/tests/pipeline_consistency.rs`: idle-timeout abort regression test.
- `indexer/tests/daily_statistics.rs`: regression coverage for daily/hourly shannons values above `i64::MAX`.
- `indexer/src/main.rs` unit tests: stall-warning policy helper coverage.
- writer unit tests updated for `i128` daily delta behavior.

**Lesson**:

- Any on-chain amount in shannons should default to `i128` in stored/aggregated forms.
- Never use `as` for narrowing integer conversion on correctness-critical paths.
- Timeout handlers must differentiate "slow" from "producer already dead"; dead producers should fail fast.

**Files**: `crates/indexer/src/parser/cell.rs`, `crates/indexer/src/parser/transaction.rs`, `crates/indexer/src/parser/block.rs`, `crates/indexer/src/sync/indexer.rs`, `crates/indexer/src/db/writer/addresses.rs`, `crates/indexer/src/db/writer/udt.rs`, `crates/indexer/src/db/writer/spore.rs`, `crates/indexer/src/db/writer/mnft.rs`, `crates/ckbadger-store/src/types.rs`, `crates/api/src/utils/assets.rs`, `crates/api/src/routes/scripts.rs`, `crates/api/src/routes/statistics.rs`

---

## Category: NervosDAO

### DAO-021: Partial-day reorg corrupts cutoff-date snapshots and daily_block_stats uncles

**Date**: 2026-04-10
**Affected**: `dao_daily_snapshots` (all fields), `daily_block_stats.total_uncles`

**Symptom**: On mainnet with multiple tip reorgs per day, the `explorer_total_deposit`,
`explorer_daily_deposit`, and `explorer_uncle_rate` verify checks all failed.
Inspection showed `dao_daily_snapshots.total_deposited` / `cumulative_deposit_amount`
frozen at the previous day's value with tiny bumps corresponding to only the
last handful of rolled-back-and-replayed blocks, and `daily_block_stats.total_uncles`
over-counted by 1 per rolled-back block that had contained an uncle.

**Root cause**:

1. `CachedBlockHeader` did not store `uncles_count`, so the reorg rollback path
   had no way to decrement `total_uncles` — the existing code decremented only
   `block_count` with a comment dismissing the error as "negligible for shallow
   reorgs of 1-2 blocks out of ~720/day", not realizing daily block count is
   ~7500 and that errors compound across many reorgs.
2. `repair_cutoff_date_stats` had no case for `STATS_PREFIX_DAO_DAILY_SNAPSHOT`,
   so `should_delete_stats_for_replay` deleted the cutoff-date DAO snapshot
   unconditionally. When live sync replayed the rolled-back blocks, it loaded
   `latest_snapshot` (now the previous day's snapshot) and added only the
   replay-block deltas, silently dropping all contributions from the
   non-rolled-back portion of the cutoff date.

**Fix**:

1. Added `uncles_count: i32` to `CachedBlockHeader` and populated it in both
   the live-sync writer (`crates/indexer/src/db/writer/chain.rs`) and the
   bulk-build writer (`crates/indexer/src/sync/bulk_build/mod.rs`).
2. Extended `RollbackStatsDeltas` with `date_uncles` and populated it during
   the block header deletion loop.
3. Extended `repair_cutoff_date_stats`' `STATS_PREFIX_DAILY_BLOCK` case to
   subtract `total_uncles` with a fail-fast underflow check (both the
   `checked_sub` overflow guard AND an explicit `< 0` bail, because
   `i32::checked_sub` only catches arithmetic overflow, not "went negative").
4. Added `CkbadgerStore::recompute_dao_daily_snapshot_for_date` that scans
   the authoritative `dao_deposits` CF (one pass, grouping by
   deposit/phase1/phase2 block) and walks block headers forward to recompute
   a single date's snapshot from scratch, including all cumulative secondary
   issuance splits.
5. Added a new reorg stage `recompute_dao_daily_snapshots` that runs after
   `delete_stats_from_cutoff` and invokes the recompute for every date from
   `fork_point_date` through `cutoff_date`.
6. Added integration tests in `crates/indexer/tests/dao_daily_snapshot.rs`
   covering partial-day, cross-day, and phase-1-in-rollback-range cases.

**Re-sync required**: Yes. The `uncles_count` field is new and reads as `0`
for pre-existing rows via `#[serde(default)]`, so the uncles repair would
undercount if any rolled-back block has a pre-fix header. Per CLAUDE.md Sync
Bug Policy, the correct procedure is: land the fix, run `ckbadger purge`,
re-sync from genesis.

---

### DAO-022: Testnet DAO compensation diverges from protocol free-capacity accounting

**Date**: 2026-07-23

**Symptom**: Testnet verification reported cumulative DAO compensation up to
14.23% above the official explorer, with smaller daily-series drift around the
same aggregate.

**Root cause**:

1. The secondary-issuance split used each DAO cell's full capacity. RFC-0023
   compensation accrues only to free capacity, so the mandatory 102 CKB
   occupied capacity of every live DAO cell was incorrectly treated as
   interest-bearing.
2. The split paired the pre-block deposit state with block N's C/U values.
   Protocol block N uses C/U at the end of block N-1, so all three inputs did
   not describe the same point in chain history.
3. Negative S-field corrections at protocol boundaries were skipped while the
   baseline advanced. The following rebound was then counted again, breaking
   exact telescoping across the boundary (a regression of DAO-018).

**Fix**:

- Added one shared exact split in `ckbadger-common` and routed live sync, bulk
  build, and reorg snapshot recomputation through it.
- Track protocol DAO free capacity as `capacity - 102 CKB` per live DAO cell,
  while retaining full capacity for user-facing locked-capacity statistics.
- Carry the complete previous `(C, S, U)` header state and use previous C/U
  with the pre-block free-capacity state.
- Preserve negative S corrections entirely in treasury so miner and DAO
  compensation remain monotonic while `DAO + treasury` telescopes exactly.

**Tests Added/Updated**:

- Shared free-capacity, signed-delta, positive-split, and negative-S tests.
- Live/bulk DAO lifecycle coverage for the 102 CKB occupied-capacity exclusion.
- Regression coverage proving block N uses block N-1 C/U, including reorg
  snapshot recomputation.

**Re-sync required**: Yes. Historical DAO snapshots were written by the wrong
calculation path; fix the writer, purge the chain stores, and re-sync from
genesis rather than backfilling or patching persisted aggregates.

**Follow-up**: DAO-025 records why this proportional aggregate split remained
insufficient even after its free-capacity correction.

---

### DAO-023: Circulating supply included unissued DAO interest

**Date**: 2026-07-24

**Symptom**: Mainnet `explorer_circulating_supply` failed by about 1.69%
(roughly 833.1M CKB), while the burnt-supply comparison still passed.
`explorer_knowledge_size` also reported a one-day 232 CKB transition mismatch.

**Root cause**:

1. API circulation paths subtracted genesis burn and treasury
   (`S - unmade_dao_interests`) from DAO `C`. This left
   `unmade_dao_interests` in circulation even though RFC-0023 defines all of
   `S` as unissued secondary issuance.
2. The same supply formula was duplicated across statistics, DAO ratio, and
   chart handlers, including a fallback to `cum_treasury`.
3. The knowledge-size verifier compared ckbadger's DAO-U-derived
   `knowledge_size` with the explorer's independently indexed
   `occupied_capacity`. The latter carried a historical live-cell projection
   correction. The explorer's own DAO-U-derived `knowledge_size` matched
   ckbadger exactly.

**Fix**:

- Added one fail-fast API supply calculation:
  `circulating = C - genesis_burnt - S`,
  `treasury = S - unmade_dao_interests`, and
  `liquid = circulating - active_dao_principal`.
- Routed the total-supply chart, network hero metric, circulation-ratio chart,
  knowledge utilization, and treasury chart through that calculation.
- Removed the legacy `cum_treasury` fallback.
- Changed X5 to compare against explorer `knowledge_size`, preserving exact
  daily DAO-U transition validation.

**Tests Added/Updated**:

- Verifier HTTP regression proving X5 requests `knowledge_size`.
- Shared supply arithmetic and invariant tests.
- DAO, statistics, and network-response circulation regressions.

**Re-sync required**: No. The persisted DAO `C`, `S`, and unmade-interest
snapshots are correct; this was an API read-path and verifier-source bug.

---

### DAO-024: Explorer circulation check compared different policy scopes

**Date**: 2026-07-24

**Symptom**: After DAO-023 corrected the protocol supply formula,
`explorer_circulating_supply` still failed for all 30 days by about 0.2094%,
or 103,000,770 CKB. The new API values proved that the larger 833.1M CKB error
was fixed.

**Root cause**:

1. ckbadger circulation is chain-native: `C - genesis_burnt - S`.
2. The official explorer additionally subtracts policy-classified capacity:
   historical vesting allocations and the live balance of its labelled Bug
   Bounty address. After the vesting schedules ended, the latter accounted for
   the complete residual difference.
3. X11 directly compared these different definitions. Its 0.2% tolerance had
   previously hidden the semantic mismatch until the Bug Bounty balance crossed
   that relative threshold.

**Fix**:

- X11 now fetches the explorer's separately published `locked_capacity` and
  exactly adds it back to `circulating_supply` before comparison.
- Kept the ckbadger API on its CKB-native calculation instead of importing an
  off-chain address label into the supply definition.
- Limited normalization to X11's requested 30-day window. Explorer has old
  BigDecimal rows with sub-shannon fractions outside that window.
- Added an exact decimal parser that accepts integer-valued forms such as
  `4918812917022796752.0` but rejects non-zero sub-shannon fractions.
- Replaced floating-point/filtering stacked-series summation with checked exact
  shannon arithmetic, and made the 0.2% decision an exact `i128` ratio check.
- Did not widen the verification tolerance.

**Tests Added**:

- HTTP regression proving X11 requests both explorer series, ignores unrelated
  legacy fractional rows, accepts current integer-valued decimal rows, and
  restores policy locked capacity before comparison.

**Re-sync required**: No. This was a verifier semantic-normalization bug; no
stored chain or derived data changed.

---

### DAO-025: Aggregate secondary split was not exact DAO compensation

**Date**: 2026-07-24

**Symptom**: After DAO-022's free-capacity correction and a rebuild, testnet
daily `deposit_compensation` remained about 13.96% above the official explorer;
the latest NervosDAO check was about 14.03% high.

**Root cause**:

1. Historical `cum_dao_compensation` was still reconstructed by multiplying
   each block's aggregate secondary-pool delta by aggregate DAO principal.
   That is not equivalent to RFC-0023's per-deposit AR calculation. Deposits
   have different AR start values and integer flooring, and phase-1 requests
   freeze at their request AR.
2. DAO-022 subtracted a fixed 102 CKB occupied capacity per deposit. That value
   describes a standard secp256k1 DAO cell, not every possible lock script.
   Compensation must use the original cell's exact occupied capacity.
3. The testnet explorer's daily `deposit_compensation` series has a historical
   constant baseline gap. Full chain replay showed that recent daily changes
   match the exact lifecycle result, while absolute levels retain the old gap.
4. The explorer NervosDAO response mixes a daily-statistics
   `deposit_compensation` field with live `claimed_compensation` and
   `unclaimed_compensation` fields. Its live components sum to the comparable
   current value.

**Fix**:

- Persist the original DAO deposit cell's exact occupied capacity in the
  domain-store lifecycle entry.
- Make exact per-deposit lifecycle accounting the single compensation path:
  active deposits use the observation AR, phase-1 deposits use the frozen
  request AR, and completed deposits contribute their stored claimed amount.
- Retain request AR after phase-2 and validate stored claimed compensation
  against the exact request-AR calculation, so a rollback to phase-1 remains
  computable and corrupted lifecycle entries fail immediately.
- Materialize bulk daily snapshots through an event-ordered timeline that
  advances deposits, requests, and completions exactly. Live latest statistics
  and reorg repair use the same lifecycle arithmetic.
- Restrict aggregate `C/S/U` arithmetic to miner secondary issuance. Treasury
  remains the direct `S - active_unmade` derivation.
- Compare testnet daily compensation changes with the existing 0.2% tolerance,
  preserving the explorer's constant historical offset without hiding bad
  transitions.
- Compare the latest value with explorer
  `claimed_compensation + unclaimed_compensation`, using checked exact integer
  arithmetic.

**Tests Added/Updated**:

- Actual occupied-capacity compensation regression.
- Active → frozen phase-1 → claimed phase-2 lifecycle regressions in store and
  bulk materialization.
- Phase-2 rollback regression proving request AR survives and frozen
  compensation is reproduced exactly.
- Bulk event-timeline historical reconstruction regression.
- Exact rational daily-delta verifier tests for constant baseline and bad
  transition cases.
- Latest Explorer live-component sum regression.
- DAO rollback and API fixtures updated for the new persisted schema.

**Re-sync required**: Yes. `DaoDepositCacheEntry` now contains exact occupied
capacity, and historical DAO daily snapshots were written by the invalid
aggregate calculation. Purge the chain stores and sync from genesis; do not
backfill or patch the old aggregates.

---

### DAO-026: Cross-day live batch left completed compensation snapshot stale

**Date**: 2026-07-25

**Symptom**: Mainnet `explorer_deposit_compensation` failed only for the most
recent completed day. The 2026-07-23→2026-07-24 change was short by about
7,836.9 CKB. Reading the domain store showed a persisted July 24 cumulative
value of `155184037017868168`; exact lifecycle recomputation at that day's last
block produced `155184820689222572`.

**Root cause**:

1. Live snapshot construction shares the atomic domain batch with DAO lifecycle
   mutations, so compensation fields are intentionally staged from the
   pre-commit lifecycle state.
2. After the domain batch committed, `refresh_latest_dao_statistics` replaced
   the staged fields only in the lexicographically latest daily snapshot.
3. When one live batch crossed the UTC+8 day boundary, the batch wrote both the
   just-completed date and the new current date. The post-commit refresh fixed
   only the new date, permanently leaving the completed date at the preceding
   batch's cumulative compensation.

**Fix**:

- Carry every completed date and its last block from the live batch into the
  post-commit DAO refresh.
- Validate each boundary against the canonical block header and the first block
  of the following date, then run the one exact per-deposit lifecycle
  calculation at that boundary's AR.
- Materialize completed-date and live-tip compensation fields together in one
  domain-store DAO statistics batch.
- Keep bulk materialization and append-only storage unchanged.

**Tests Added**:

- Cross-day regression proving the completed snapshot is evaluated at its own
  final block/AR while the current snapshot is evaluated at the live tip.
- Boundary-selection and missing-end-block fail-fast tests.

**Re-sync required**: Yes. A completed daily snapshot already written by the
old live path remains incorrect. Fix the indexer, purge the chain stores, and
sync from genesis; do not add a repair/backfill workflow.

---

### DAO-027: Inflation chart rejected legitimate testnet blockless days

**Date**: 2026-07-31

**Symptom**: Testnet `chart_inflation_rate_sane` failed because
`/charts/inflation-rate` returned 500 for a DAO snapshot jump from 2020-05-12
to 2020-05-22.

**Root cause**:

1. The realized-inflation read path assumed persisted DAO snapshot dates were
   a dense calendar series and classified every missing date as corruption.
2. DAO snapshots are intentionally materialized only for dates containing
   blocks. Testnet block 0 is dated 2020-05-12, while consecutive block 1 is
   dated 2020-05-22, so the intervening nine complete dates have no blocks and
   correctly have no persisted snapshots.
3. The API regression fixture fabricated all 366 daily rows and therefore did
   not exercise the real testnet genesis-to-first-block timestamp gap.

**Fix**:

- Validate every observed snapshot gap against canonical block headers.
- If the first canonical block after a gap belongs to the next snapshot date,
  carry the previous state through each blockless day exactly for the
  trailing-365-calendar-day calculation.
- If any canonical block belongs to a missing snapshot date, retain the
  fail-fast 500 with the missing date and first affected block.
- Keep the densification on the API read path; no RocksDB rows are synthesized
  or written by the API.

**Tests Added**:

- Real testnet block-0/block-1 timestamps prove blockless days are filled and
  produce continuous trailing-year chart points.
- A block-bearing missing date still fails with canonical block context.

**Re-sync required**: No. The sparse persisted snapshots are correct; purging
and replaying the same chain would reproduce the same legitimate date gap.

---

## Category: API Read Path

### API-001: Lazy cycles executed historical scripts on the wrong VM version

**Date**: 2026-08-01

**Symptom**: `/transactions/{hash}/cycles` returned 1,644,449 for an epoch-264
secp transfer whose consensus-true count is 1,709,221. Every pre-Meepo
transaction with a `hash_type: "type"` script group was affected.

**Root Cause**: The lazy path shells out to `ckb-debugger` without any epoch
context; the debugger defaults to `--script-version 2`, so `hash_type: "type"`
groups always ran on the newest VM. Consensus pins VM selection to the commit
block's epoch (RFC0032 → VM1, RFC0049 → VM2).

**Fix**: `calculate_cycles` now requires a committed tx, derives the epoch from
the commit header, maps it to a script version using activation epochs fetched
from the node's `get_consensus` (`rfc "0032"` / `"0049"`; absent or null = never
activated — no hardcoded per-network tables), and passes `--script-version` for
every group. `--script-version` is a consensus _ceiling_: `data*` groups stay
pinned by their hash_type, so one per-tx value reproduces consensus exactly.
Already-persisted wrong values heal on re-sync (bulk sync stores node-reported
cycles only when present; the lazy path recomputes the rest with fixed logic).

**Lesson**: Replaying historical execution requires the historical rule set.
Any re-execution tool must be pinned to the consensus parameters of the block
being replayed — and "matches the official explorer" is not validation for
pre-Mirana history: the explorer's own cycles for that era are VM1 replays,
wrong the same way.

---

### API-002: Spore cursor pagination irrecoverably skipped same-block groups

**Date**: 2026-08-01

**Symptom**: Walking `/spore/objects` to exhaustion returned 31,975 of 37,291
live spores (15.6% missing). All 5,806 missing ids shared `createdAtBlock` with
a page-boundary cursor.

**Root Cause**: The cursor was `created_at_block` alone with a strict
`created_at_block < cursor` resume, so any entries of the cursor's block not
consumed by the previous page were skipped forever. Blocks hold up to 181
spores while the page limit caps at 100, so some blocks could never be fully
listed. The same design existed in the clusters list, per-cluster spores, and
per-owner spores paths.

**Fix**: Composite cursor `{block}:{0x-id}` over an explicit total order
`(created_at_block DESC, id ASC)`, one strict parser shared by all four
endpoints (malformed or legacy numeric cursors → 400).

**Lesson**: A pagination cursor must name a unique position in a total order.
If the sort key isn't unique, the cursor needs a tiebreaker — and the same
cursor bug rarely lives in only one endpoint.

---

### API-003: Cluster cells leaked into the spore objects list as dead links

**Date**: 2026-08-01

**Symptom**: All 490 live cluster cells appeared as rows in `/spore/objects`
(and per-owner lists) with empty contentType; their `/spore/objects/{id}`
detail returned 404.

**Root Cause**: The spore store CF holds spores and clusters together;
`SporeCache::build` filtered clusters out of `by_cluster`/`name_index` but not
out of `live_indices`/`by_owner`, while the detail handler rejects clusters.

**Fix**: Exclude cluster entries from both list indexes; clusters remain served
by their own list/detail endpoints.

**Lesson**: When one CF stores two kinds, every index built over it must state
which kind it serves; a filter applied to some indexes and not others is a
latent inconsistency.

---

### API-004: Cluster sporesCount mixed ever-minted and live semantics

**Date**: 2026-08-01

**Symptom**: `/spore/clusters/{id}` showed `sporesCount: 97` beside live-based
holders (10), items (10), and composition (10) for a cluster with 87 melted
spores; 197 of 490 clusters were affected, including one showing 20 spores
with 0 items and 0 holders.

**Root Cause**: The detail and list paths read `agg.total_count` (ever minted,
including melted) for a field displayed among live-based figures; the list
additionally consumed it through a cached field named `transfers_count`.

**Fix**: All spore-count fields on the spore surfaces read `agg.live_count`
(single path shared by list and detail); cluster existence is judged by store
presence so fully-melted clusters still resolve. The ever-minted total remains
available as `totalCount` on the `/assets` surface, which was already correct.

**Lesson**: When a response mixes counters, every counter must state its
population (live vs ever). A cached field whose name doesn't match its content
(`transfers_count` = mint total) will eventually be consumed as its name.

---

### API-005: One name, two quantities — "Knowledge Size" on the hero vs the chart

**Date**: 2026-08-02

**Symptom**: `/statistics/network` reported `knowledgeSize` 519,967,746,700,000,000
shannon — bit-identical to the node's raw DAO header `U` — while
`/charts/knowledge-size`, which the homepage tile links to, plotted
159,659,096 CKB for the same moment. The same named concept differed by 32.6×.
`/statistics/asset-ecosystem`'s `totalKnowledgeSizeCkb` had the identical defect.
The frontend compounded it: `ckbytes-card` computed
`free = circulating − knowledge − dao` from the raw-`U` value, misallocating
~5.04B CKB in the circulation bar, and hid the impossible result behind a
`Math.max(0, …)` clamp.

**Root Cause**: Both handlers passed `DaoDailySnapshot.occupied_capacity`
(documented as the DAO header `U`) straight through, without subtracting the
network's `GenesisBaseline.virtual_occupied`. The chart series applies that
subtraction at write time, so two surfaces carried two quantities under one
name. The adjacent `circulating_supply` in the very same handler already read
`genesis_baseline()` correctly, which is what made the divergence invisible.

**Fix**: One `common_knowledge_size(snapshot, virtual_occupied)` helper shared
by `/statistics/network`, `/statistics/asset-ecosystem` and the chart path; a
result below zero is a hard error naming the date, `U` and `virtual_occupied`.
The frontend clamp is replaced by a labelled allocation-error box.

**Lesson**: A derived quantity needs one function, not one formula repeated at
each call site — repetition is how two call sites end up implementing two
different definitions of the same word. When a UI clamps a value to keep a bar
renderable, the clamp is hiding the arithmetic that proves the value wrong.

---

### API-006: Silent default-empty plus a full-scan fallback hid a post-reorg gap

**Date**: 2026-08-02

**Symptom**: For ~35-40 seconds after every reorg, `/dao/top-depositors`
returned HTTP 200 with an empty leaderboard. Captured live on testnet across
three reorgs in one evening.

**Root Cause**: Rollback deleted the DAO singleton rows, and the indexer
re-derived them only after that batch committed — a real ~6s window with no
row. The handler masked the absence with
`unwrap_or_else(|| DaoTopDepositors { depositors: vec![], .. })`, then cached
that empty response for the full 30s TTL. `/dao/statistics` hid the same state
behind a silent full-scan recompute — a fallback chain that had additionally
_drifted_ from the indexer's own treasury/compensation formulas, so the two
paths would have disagreed had anyone compared them.

**Fix**: Rollback no longer deletes the singletons (they are tip-scoped rows
the indexer rewrites wholesale right after every rollback, every batch commit,
and unconditionally at startup, so deleting them bought nothing); the read path
fails fast when a singleton is genuinely missing at a synced tip and reports
`initializing` before the first block; absent/failed states are never cached;
the `/dao/statistics` recompute fallback is deleted.

**Lesson**: A silent default-empty turns a transient write-path gap into a
plausible-looking answer, and a fallback recompute keeps it invisible while
quietly drifting from the path it shadows. Both are the forbidden pattern; the
gap itself is the bug to close.

---

### API-007: Proposal scans ignored uncle proposal zones

**Date**: 2026-08-02

**Symptom**: `/transactions/{hash}/lifecycle` returned `proposedIn: null` and
`commitmentDistance: null` for consensus-valid committed transactions, so the
tx page silently dropped the "Proposed" step of two-step commitment. Measured
at 33 of 58,687 committed txs (~0.05-0.07%) in uncle-bearing eras.

**Root Cause**: The `[commit−10, commit−2]` window scan read only
`block.data().proposals()` for each main-chain block and never
`block.uncles()[i].proposals()` — even though CKB consensus counts uncle
proposal zones and the uncle data already travelled inside the very block
objects the loop had fetched. `/graph/proposals/{block_number}` had the same
defect.

**Fix**: Both scans walk embedded uncles. `proposedIn` reports the
**containing main-chain block** (the block whose proposal zone the uncle
contributes to, and the block the commitment window is measured against), so
`commitmentDistance` stays consensus-meaningful; uncle identity is surfaced as
an explicit additional field.

**Lesson**: Consensus rules that admit two sources for one fact (main
proposals ∪ uncle proposals) need both sources read, and the derived field
must stay anchored to the entity the rule is measured against — reporting the
uncle's own number would have produced a distance corresponding to no rule.

---

### API-008: Address resolution that depended on having a live cell

**Date**: 2026-08-02

**Symptom**: `/addresses/{lock_hash}` returned `address: null` with no
`lockScript` for any fully-spent address (completed DAO withdrawers, emptied
wallets) despite showing a non-zero transaction count, while
`/dao/deposits?status=2` resolved the very same locks to full addresses.
Separately, `/tokens/{type_hash}/holders` returned `address: null` for every
holder.

**Root Cause**: Two divergent resolution paths. The address handler derived the
lock script from _one live cell_ instead of `get_lock_script`, so it degraded
to null exactly when an address had no live cells. The holders handler simply
hardcoded `address: None` while the module's own `resolve_lock_addresses` —
used by the sibling transfers/activities handlers — sat unused.

**Fix**: Both handlers use the stored lock script and the shared resolver;
`CF_LOCK_SCRIPTS` is written by both sync paths from the same fields the old
code read off the cell and is never deleted, so the resolution is exact and
outlives the cells. The `_ => "data"` hash-type fallback is replaced by a
fail-fast conversion.

**Lesson**: Deriving a durable fact from a transient artifact (a live cell)
gives an answer that disappears with the artifact. When one module already has
a resolver, a second call site that returns null is not a missing feature — it
is a second path that will drift.

---

### API-009: Failed script replays were harvested as authoritative cycle counts

**Date**: 2026-08-02

**Symptom**: Every Nervos DAO phase-1 and phase-2 transaction served wrong
cycles as `status: done`. Example: phase-2
`0x6fa94cb21df82144505c5a9e5d3197e431ea0296a09c55a3e83e669f9ac01ab9` served
3,374,403 against a consensus-true 3,380,228. Genesis transactions served
15,511 for a run that had in fact failed.

**Root Cause**: Two composed defects. The mock transaction carried no header
association, so the DAO type script's `load_header(source=Input)` hit
ItemMissing and the group aborted after ~8k cycles. And the runner never
checked the child exit code or the `Run result:` line, so the aborted group's
partial count was summed into the total and persisted as a completed value —
which no later request would recompute.

**Fix**: `MockInput`/`MockCellDep` carry a required committing-block hash
(an unresolvable one is an invariant violation, not a `None`), and a group is
accepted only when `Run result: 0` _and_ exit code 0; anything else is an
error, which the existing worker persists as the `-1` failed marker.

**Lesson**: An external verifier's exit status is part of its answer. Parsing
its stdout for a number while ignoring "this run failed" converts an error into
a fact — and persisting that fact as `done` makes it permanent. Note the fix
does not heal stored values: they clear on re-sync.

---

### API-010: Three more unvalidated block numbers aborted the whole process

**Date**: 2026-08-02

**Symptom**: `GET /api/v1/blocks?limit=2&cursor=0` dropped the connection and
took the entire mainnet API down — every endpoint, every client — until the
supervisor restarted it (~40-60s). Verified live: `?cursor=1` answered 200,
`?cursor=0` made the listening PID vanish. Two sibling vectors were found by
sweeping the class: `/dao/calculator?deposit_block=-1` and
`/transactions?block_number=-1`.

**Root Cause**: An unvalidated negative reaches `keys::encode_block_num`, whose
`assert!(n >= 0)` is a correct internal invariant — but the release profile
sets `panic = "abort"` and the API has no catch-panic layer, so the assert
kills the process instead of the request. `/blocks` computed `cursor - 1`
(so `cursor = 0` produced `-1`, and `i64::MIN` wrapped to `i64::MAX` in
release, silently serving the newest page); `/dao/calculator` only compared
`withdraw < deposit`, which `-1` passes; `/transactions` did call
`validate_block_number` — 21 lines _after_ it had already looked the header up.

**Why a green test did not protect `/transactions`**: its regression test
asserted 400 and passed for months. Under the test profile a panic unwinds,
and the handler swallowed the result twice (`get_block_header(..).ok()` inside
a `spawn_blocking` whose `JoinError` was `.unwrap_or(0)`-ed), so control
reached the later validation and returned a reassuring 400 — while the release
binary was already dead. The fix therefore validates first _and_ deletes the
swallowing, so an ordering regression now surfaces as a 500 rather than a
passing test.

**Fix**: One validating parser at the boundary for the `/blocks` cursor
(returning the resolved scan start, so no caller can hold a value that could
go below genesis), `validate_block_number` hoisted above every store access in
the other two handlers, and the silent guards that laundered the panic removed.
The `keys.rs` assert is deliberately untouched.

**Lesson**: An internal `assert!` plus `panic = "abort"` makes every missing
boundary check a remote denial of service, so the boundary sweep has to be
exhaustive by construction rather than by memory — this is the third round in
which this family resurfaced, each time in the one shape the previous sweep's
tests did not cover (path params, then hash lengths, now bare integer query
params). And a test that asserts on a response cannot prove a panic did not
happen: if the code under test swallows failures, the test profile will hide
the crash the release profile takes.

---

### API-011: A checksum variant accepted, then echoed back as canonical

**Date**: 2026-08-03

**Symptom**: `/addresses/{addr}` answered 200 with full balance and cell counts
for an address whose checksum is invalid under RFC-0021 (the burn payload
carrying a legacy Bech32 checksum where the 0x00 full format mandates
Bech32m), and returned that invalid string back to the caller in the response's
`address` field. The official explorer 404s the same string. Separately,
an all-uppercase address — legal per the bech32 case rules — fell through to
the hex-hash branch and produced a 400 complaining about a 32-byte hex hash.

**Root Cause**: `bech32::decode` is checksum-variant agnostic, so the parser
verified only that the payload's format byte was 0x00, never that the encoding
that carried it was the one the format requires. The response then preferred
the caller's raw input over re-encoding the resolved lock script, so a rejected
string became a published one.

**Fix**: Decode explicitly under Bech32m for the full format, rejecting the
legacy variant with an error naming the reason; accept either case as the spec
allows; and always render `address` from the resolved lock script on the
serving network, never from the input.

**Lesson**: Echoing input into a response field makes the API an authority on
a string it never validated. The canonical form has to be derived from the
decoded value, which incidentally makes the wrong-checksum bug impossible to
reintroduce quietly — the derived form simply would not match.

### API-012: Two endpoints, one fact, one of them silent

**Date**: 2026-08-03

**Symptom**: `/blocks/{id}/proposals` reported `committedTxHash: null` for all
1,500 proposals of block 11988763, of which 1,410 were in fact committed within
the commit window, while `/graph/proposals/{block_number}` resolved those very
commitments for the same block.

**Root Cause**: The proposals handler hardcoded the field to `None` pending "a
dedicated proposal-to-tx reverse index", but the sibling graph endpoint already
answered the question by scanning the commit window. Consumers could not tell
"never committed" from "not computed".

**Fix**: The window scan was extracted into one helper used by both endpoints,
with the graph endpoint's matching semantics pinned by a test first so the
extraction provably changed nothing there. A proposal with no match in the
available window stays null, which is now an honest answer rather than a
placeholder.

**Lesson**: A field that is always null is indistinguishable from data, and
the justification for it ("no index exists") went stale the moment a sibling
handler computed the same thing a different way. Documented omissions need a
periodic check that they are still omissions.

### API-013: An empty array where there was no answer

**Date**: 2026-08-03

**Symptom**: `/transactions/{hash}/cell-deps` returned 200 with an empty array
both when the transaction did not exist and when the CKB store backing the
lookup was unavailable — the same response a transaction with genuinely no
cell deps would produce.

**Root Cause**: The handler mapped both failure paths to `ok(vec![])`.

**Fix**: A missing transaction is a 404 and an unavailable data source is a
500 naming what is missing; a reader that lags behind a node that reports the
transaction as committed also fails loudly rather than reporting absence.

**Lesson**: The empty collection is a legitimate answer for one question only —
"what are this transaction's cell deps" — so using it for "I could not tell"
destroys the distinction at exactly the point a client would have retried.

## Category: Ecosystem Protocol Detection

### PROTO-001: One payload layout applied to every UTXOSwap intent type

**Date**: 2026-08-03

**Symptom**: Roughly 23% of mainnet UTXOSwap protocol metadata (and 28% of
testnet) recorded amounts around 1.7e38 — add-liquidity and remove-liquidity
actions showed `amountIn: 170141183460469231731687303715884144673` where the
transaction had moved 9,969,978 shannons.

**Root Cause**: `parse_intent_args` had one catch-all branch that applied the
swap layout (`args[57]` index, `args[58..74]` and `args[74..90]` as u128s) to
every intent type that was not CreatePool. On chain the payload is per-type:
AddLiquidity is 121 bytes of four u128s, RemoveLiquidity 105 bytes of three,
and only the two swap types match the assumed shape. Reading a u128 one byte
late swallows the next field's low byte as its own high byte, which is why
every wrong value was `2^127 + (true_value >> 8)`.

**Fix**: Per-type decoding in a single decoder hoisted into `ckbadger-common`
and shared by the indexer parser and the API's live lock-args display, which
had carried its own copy of the same bug. Field names now describe what each
type actually holds; an unknown type or a length mismatch records a typed
`Unparsed` marker instead of borrowing another type's layout.

**Lesson**: A catch-all match arm over a protocol's message types is a claim
that every unlisted variant shares one layout — a claim no one verified here.
The field identities were confirmed against what the transactions actually
produce (the intent cell's own capacity and paired UDT amount), not inferred
from plausible-looking byte patterns.

### PROTO-002: Per-participant inference presented as transaction-level fact

**Date**: 2026-08-03

**Symptom**: One Stable++ transaction was labeled `borrow`, `adjust` and
`repay` at once; every one of the 68 vault closures in mainnet history also
carried `liquidation`; and about 89.5% of transactions labeled `redemption`
were ordinary RUSD transfers or DEX swaps that never touched a vault.

**Root Cause**: The detector ran once per participating owner and derived the
action from that owner's own balance deltas, so a transaction with several
participants emitted several mutually exclusive labels for one on-chain event.
The truth table also mapped any nonzero RUSD delta without a vault to
"redemption", and an `input_capacity == 0` early return skipped pure-receiver
owners, which is exactly the borrower in a borrow.

**Fix**: Classification is computed once per transaction from transaction-level
facts (vault cells in and out, intent cells consumed, RUSD supply delta). A
transaction that touches no vault, pool, or intent cell now emits no Stable++
action at all. `liquidation` was removed rather than repaired: all 68 closures
consume an intent belonging to the closing vault's own owner, so no chain
discriminator for a forced liquidation exists, and a label that fires on every
closure carries no information. `redemption` now requires RUSD actually
destroyed against a consumed intent, which currently fires zero times.

**Lesson**: When the thing being described is a property of the transaction,
computing it from one participant's view guarantees contradictions the moment
a second participant exists. And an emitted label must have a chain fact that
distinguishes it — inventing "liquidation" from the shape of a normal close
made the data actively misleading rather than merely incomplete.

### PROTO-003: A protocol pipeline nothing could reach

**Date**: 2026-08-03

**Symptom**: 421 live testnet and 32 live mainnet did:ckb identity cells were
absent from every surface — `/assets/identities/did_ckb` returned 404, item
detail 404, search empty — while the store schema, writer paths, aggregates
and API routes for exactly that data all existed and compiled.

**Root Cause**: The script registry mapped the `did-ckb` metadata slug to
`ProtocolScript::DidCkb`, but every detection site tested
`ProtocolScript::SporeDid`, a legacy variant no slug maps to. The predicate
was therefore permanently false and the entire downstream pipeline — insert,
consume, aggregate emit, live sentinels, writer paths — was unreachable code.

**Fix**: A dedicated `DidCkbParser` resolving the real registry variant, wired
symmetrically through the live and bulk paths. Wiring it exposed a second
defect the dormant code had hidden: 31 of the 421 cells carry 20-byte type
args, and both the outpoint reverse index and the forward map assumed exactly
32 bytes, so the reverse index key became variable-width (ids stay verbatim;
scans filter on exact key length and exact id bytes) and the forward map
stopped silently returning `None` for shorter ids.

**Lesson**: Dead code does not merely fail to run, it fails to be tested
against reality — this pipeline had never met a real cell, so its fixed-width
assumption survived unchallenged until classification was switched on. A
protocol is only integrated when something asserts its cells are indexed;
until then, shipped routes and schema are evidence of intent, not of function.

### PROTO-004: Curated labels attached to a hash the chain never resolves

**Date**: 2026-08-03

**Symptom**: The Fiber Funding and Commitment lock families reported zero
cells against 5,021 live funding cells on testnet, and `/scripts/lookup` for
the RGB++ BTC-testnet3 deployment answered with the signet deployment's
numbers (680 cells instead of 12,486) including signet's code cell.

**Root Cause**: Two independent faults that compound. In the metadata, ten
entries set a version's identity to the canonical reference hash — a type
script hash, which can never equal a code cell's bytecode data hash — while
the usage rollup attributes a reference to a version by reading the live code
cell's actual data hash, so the labeled version received nothing. In the API,
a version carried a single `associated_code_hash` slot used to redirect stats
lookups, but one bytecode is deployed under several independent references, so
the last label written (signet) answered for all of them.

**Fix**: The single-slot redirect is deleted rather than re-keyed, since no
one slot can express a one-to-many relation and the per-reference rollup
already holds the answer. Label import now validates a declared version
against the shapes a version hash can actually take, naming the offending TOML
and skipping the attachment instead of silently zeroing a family. The ten
metadata entries were corrected against code cells read from the node.

**Lesson**: Curated metadata is an input that can be wrong, so the code that
consumes it needs the same fail-loud posture as any other untrusted input —
here a placeholder silently produced a plausible zero, which reads as "this
script is unused" rather than "this label never matched anything".

### PROTO-005: Endianness copied from a fixture instead of the contract

**Date**: 2026-08-03

**Symptom**: mNFT item #1 displayed as token index 16777216 across all 5,209
classes; the official explorer showed 0, 1, 2 for the same items.

**Root Cause**: The parser read the 4-byte token index little-endian while the
official contract's `parse_type_args_id` reads it big-endian. The parser's own
test fixtures constructed args with `to_le_bytes`, so the tests agreed with
the bug and would have kept agreeing forever.

**Fix**: Big-endian in both parse paths, with the fixtures rebuilt from the
contract's definition, in the bulk-build tests as well.

**Lesson**: A test that builds its input with the same assumption as the code
under test asserts only self-consistency. For a format defined by someone
else, the fixture has to come from the external definition — the contract
source or bytes captured from the chain — or it is not a test of correctness.

### PROTO-006: An unsupported encoding recorded as a permanent failure

**Date**: 2026-08-03

**Symptom**: 24 of 40 sampled testnet DOB clusters failed to decode entirely
("failed to extract DNA hex from spore content"), and the failures were
persisted as deterministic so nothing would ever retry them.

**Root Cause**: The DOB spec defines a raw-binary DNA form (content byte zero
is `0x00`, DNA is the remaining bytes); the extractor only handled the text
and JSON forms, running the content through a lossy UTF-8 conversion first.
A related dispatch defect chose the protocol version from the spore's
`content_type` with a silent `unwrap_or(0)` default, where the reference
implementation dispatches on the cluster's declared `dob.ver`.

**Fix**: One shared extractor that handles all three content forms, and
cluster `dob.ver` as the dispatch authority with an undeclared version now a
typed failure rather than a silent version 0. Three read-path
re-implementations of decoder rules (range width, segment modulo, option
selector precedence) were also brought to the reference behavior; one existing
unit test had encoded the nonconforming precedence and was replaced.

**Lesson**: Classifying a decode failure as deterministic is a statement that
the input, not the decoder, is at fault — so it must not be reachable by an
input shape the decoder simply does not implement, or the classification turns
a missing feature into permanent data loss that a rebuild alone cannot heal.

---

### PROTO-007: A protocol wired into the live classifier only

**Date**: 2026-08-04

**Symptom**: Every did:ckb identity was missing — 421 live cells on testnet
(390 with 32-byte args, 31 with 20-byte), 113 on mainnet — after a full
from-genesis re-sync on the binary that had just fixed the did:ckb pipeline
(PROTO-003). The collection, every item id, and search all returned 404 while
the underlying cells were indexed and readable through `/cells/{tx}/{i}`.

**Root Cause**: `code_hash_to_semantic_tag` in `bulk_build/binary_facts.rs`
matched the protocol registry with a trailing `_ => CellSemanticTag::Plain`
arm and had no `ProtocolScript::DidCkb` case, so bulk build classified every
did:ckb cell as a plain cell and never produced protocol facts for it. Both
live-sync classifiers in `sync/pipeline.rs` did handle it. A from-genesis
re-sync runs essentially all of history through the bulk path, so the fix that
shipped was inert in the only mode that mattered.

**Fix**: Added the missing arm and removed the catch-all — the match is now
exhaustive over `ProtocolScript`, so a new variant fails to compile instead of
silently degrading to `Plain`. Added a cross-path parity test that classifies
every registered code hash through both the bulk and live classifiers and
requires them to agree; it reproduced the outage as the sole divergence.

**Lesson**: A wildcard arm over a protocol enum turns "unhandled" into
"ordinary". Where two code paths must classify the same thing, per-protocol
unit tests prove nothing unless one test drives both paths with the same
input — the did:ckb unit tests were green throughout, because they only ever
exercised the live classifier.

---

### DAO-028: The same shannons in two buckets of one partition

**Date**: 2026-08-04

**Symptom**: `/dao/statistics` (`miningReward + depositCompensation + burnt`)
and the Secondary Issuance chart (`mining + compensation + burnt`) exceeded the
protocol's total secondary issuance by 77,489,937.99 CKB on mainnet and
87,894.98 CKB on testnet. The protocol identity `mining + claimed ==
Σsecondary − S_tip + S_genesis` held at zero shannons, so the miner and claimed
series were exact and the entire excess sat in the treasury/compensation split.

**Root Cause**: `unmade_dao_interests` was written as
`DaoCompensationBreakdown::active_unmade` — the status-0 share only — and
treasury was derived as `S − unmade_dao_interests`. But RFC-0023 removes a
deposit's interest from `S` only when the phase-2 completion transaction
subtracts `withdrawed_interests`, so interest already frozen on a phase-1
withdraw-request cell is still inside `S`. That frozen amount was therefore
left in treasury while `cum_dao_compensation` (= claimed + unclaimed) already
counted it. Four sites derived treasury independently (live writer, bulk
reducer, store recompute, API read path), so the definition could drift.

**Fix**: One derivation, `dao_treasury_split(secondary_pool, unclaimed)` in
`ckbadger-store`, used by all four sites via
`DaoCompensationBreakdown::treasury`. The duplicate
`DaoDailySnapshot::unmade_dao_interests` field and the redundant
`compute_unmade_dao_interests` scan were deleted, leaving `unclaimed_compensation`
as the single stored quantity. `active_unmade` survives only as a diagnostic
and is documented as never valid for the treasury split. An API-statistics
fixture that had encoded the overlap as intended behavior was corrected.

**Lesson**: When a breakdown is presented as a partition, assert that its parts
reconstruct the whole — `treasury + unclaimed == S` is a one-line invariant
that would have failed the moment the wrong summand was chosen. Two stored
fields that differ only in a subtle qualifier are an invitation to pick the
wrong one.

---

### DAO-029: Verifier directly compared incompatible treasury partitions

**Date**: 2026-08-08

**Symptom**: After DAO-028 corrected treasury, `verify --depth sampling` failed
`explorer_burnt`, `explorer_treasury_amount`, and
`nervos_dao_treasury_amount`. On 2026-08-07 the burnt and treasury comparisons
differed by 7,750,109,300,991,488 and 7,750,109,300,991,360 shannons
respectively; the 128-shannon display-path difference is negligible beside the
shared phase-1 component, while their percentage deviations used different
denominators.

**Root Cause**: The verifier registrations were not updated with DAO-028. The
official explorer's `DailyStatistic` model includes both active and phase-1
frozen interest in `unclaimed_compensation` and therefore in
`deposit_compensation`, but still derives `treasury_amount` as `S -
unmade_dao_interests`, where `unmade_dao_interests` is only the active share.
The phase-1 amount is consequently present in both its treasury and compensation
buckets. Its NervosDAO contract endpoint forwards the latest daily treasury
with the same definition. ckbadger correctly derives `S -
unclaimed_compensation`, so direct equality is impossible while phase-1 requests
exist. The explorer API exposes no daily phase-1 series that could normalize the
definitions independently.

**Fix**: Kept all three checks, but replaced raw equality with an exact partition
conversion. The secondary-issuance API now exposes an independent protocol total
derived as `miner + S + claimed`; the verifier subtracts Explorer's comparable
`mining_reward + deposit_compensation` to reconstruct protocol treasury. The
difference between Explorer's legacy treasury and that remainder is its implied
phase-1 overlap. The burnt conversion subtracts that same overlap from
Explorer's burnt value, preserving its exact genesis component, while the
NervosDAO point check aligns its cached treasury to the same latest completed
daily row. The conversion rejects negative overlap or overlap greater than total
DAO compensation. No tolerance was widened.

**Lesson**: An external reference is useful only when both sides partition the
same quantity with the same boundaries. If an independent total and comparable
components exist, normalize both partitions to that total; otherwise a stable
definition mismatch is not noise to tolerate and raw equality has no
correctness signal.

---

### DAO-030: Same-batch phase-1 left a phantom daily deposit

**Date**: 2026-08-09

**Symptom**: Testnet `explorer_total_deposit` reported a single daily mismatch:
ckbadger increased by 25,000,000,000 shannons on 2026-08-06 while Explorer was
unchanged. The canonical 250 CKB deposit
`0x039caefa…52f1a:0` was created at block 21,995,763 and consumed by its
phase-1 withdraw request at block 21,995,783, both before the same UTC+8 day
boundary. Its end-of-day active-deposit contribution must therefore be zero.

**Root Cause**: The live daily-snapshot accumulator prefetched DAO inputs from
the domain store before processing the writer batch. It separately remembered
deposits created inside the batch, but input processing consulted only the
prefetched committed map. A deposit followed by phase-1 in the same batch added
capacity and an active depositor without applying the matching phase-1
subtraction. The canonical lifecycle row itself was correct; only the derived
`stats_dao` daily delta was wrong.

**Fix**: Same-batch deposits now retain capacity and lock identity, and both
committed and same-batch deposits enter one phase-1 delta path. That path
subtracts explorer-style active capacity and updates the unique active
depositor count while deliberately retaining protocol-deposited capacity until
phase-2. Unknown lifecycle statuses fail. If a deposit is resolved from both
sources, its capacity, lock, and active status must agree exactly; contradictory
sources fail with transaction/outpoint context.

**Re-sync required**: Yes. This corrects the indexer-owned domain-store
`stats_dao` write path. Purge the chain stores and re-sync from genesis; the
append-only store format and semantics are unchanged.

---

### DAO-031: Testnet baselines made inferred phase-1 overlap negative

**Date**: 2026-08-09

**Symptom**: DAO-029's partition conversion passed mainnet but failed all three
testnet treasury checks on 2026-08-07 with
`legacy_treasury=728634560840159901`,
`protocol_treasury=728644436851809595`, and an impossible inferred phase-1
overlap of `-9876011649694`. Comparing raw testnet treasury changes instead was
also invalid: the 2026-07-09→10 transition deviated by 0.2913%, beyond the
unchanged 0.2% tolerance.

**Root Cause**: DAO-029 reconstructed protocol treasury from ckbadger's exact
protocol total minus Explorer's absolute mining and compensation components.
Testnet Explorer's compensation series has a known historical constant baseline
gap, so those absolute components do not share one partition total. The
resulting remainder was not a treasury value and could not be used to infer
phase-1 overlap. Raw treasury changes fail whenever the real phase-1 frozen
amount changes because Explorer deliberately leaves that amount in treasury.

**Fix**: The lifecycle summation now materializes
`frozen_phase1_compensation = unclaimed - active_unmade` into every DAO daily
snapshot and exposes it exactly as `phase1CompensationShannons`. All three
checks subtract that chain-derived amount from Explorer's legacy treasury or
burnt value. Mainnet's daily checks retain absolute comparison; testnet's daily
checks compare normalized transitions so its unrelated historical baseline
cancels. The NervosDAO contract value must still equal Explorer's latest
completed daily legacy value before that point is normalized. On the previously
failing 2026-07-09→10 transition, the normalized delta differs by only
7,090,598 shannons (about 0.000002%). Across the full cached comparison window,
testnet's maximum normalized transition difference was 7,179,690 shannons (21
parts per billion), while mainnet's maximum absolute treasury difference was
10 parts per billion. No tolerance was widened or check removed.

**Re-sync required**: Yes. `DaoDailySnapshot` in the domain store gained the
exact frozen phase-1 field. All live, bulk, and reorg-recompute writers populate
it from the same lifecycle calculation. The append-only store is untouched.

---

### PROTO-008: A capacity heuristic gating on-chain evidence

**Date**: 2026-08-04

**Symptom**: Over 437 sampled mainnet UTXOSwap transactions, 6 of 228 on-chain
intent cells produced no `*_submitted` action and 8 of 228 consumed intent
cells produced no `*_settled` action.

**Root Cause**: Two independent defects. (1) The submitted branch was wrapped in
`if ckb_delta < 0`, requiring the intent owner's net capacity delta to be
negative — but an intent cell's capacity can be funded by anyone, and a
batching transaction can return more capacity than the submitter spent. Mainnet
tx `0x8fa2c828…` submits two intents and the owner of the dropped one ended
`+8,799,994,175` shannons. (2) All detector output was deduplicated by
`(protocol, action, metadata)` to collapse the copies a tx-level detector emits
once per participating owner. UTXOSwap is not tx-level: it emits one action per
intent cell, and mainnet tx `0xffedf80f…` settles five cells owned by five
different addresses whose payloads are byte-identical — five events reported as
one.

**Fix**: Deleted the capacity gate; attribution now rests solely on the owner
prefix the intent records on chain, exactly as the settled branch already did.
Added `ProtocolDetector::emits_tx_level_actions`, defaulting to the tx-level
behavior, so only detectors that genuinely summarise one event per transaction
are deduplicated across owners; UTXOSwap declares per-cell emission and joins
the per-cell DAO actions that were already exempt.

**Lesson**: Deriving a fact from a capacity heuristic when the chain states it
directly is guaranteed to be wrong at the margins. And a deduplication key must
identify the _event_: `(protocol, action, metadata)` cannot tell "one event seen
by two owners" from "two events that happen to look alike".

---

### PROTO-009: A semantic tag whose protocol facts were discarded

**Date**: 2026-09-06

**Symptom**: Testnet live sync repeatedly failed while consuming did:ckb cell
`0x324a483e…bb22:0` at block 22,326,864 because its outpoint-to-identity mapping
was absent. The API listed only two did:ckb identities, both created after the
bulk-to-live handoff, while identities created during the from-genesis bulk run
were missing.

**Root Cause**: PROTO-007 fixed the first half of binary bulk classification:
`code_hash_to_semantic_tag` returned `CellSemanticTag::DidCkb`. The immediately
following `protocol_facts` match still admitted only Spore, Cluster, mNFT,
.bit, and .bit Cell, with `_ => None`. Every bulk did:ckb cell therefore kept
its semantic tag but silently lost the `DidCkbProtocolFacts` required by
`ObjectOwner`; no identity rows or historical outpoint mappings were ever
materialized. Live sync used a different extraction path and correctly indexed
new identities, hiding the gap until one of the omitted historical cells was
consumed.

**Fix**: Route `CellSemanticTag::DidCkb` through the existing single
`parse_protocol_facts` path. Replace the wildcard with explicit scalar-only
tags, making the match exhaustive so a future protocol-backed tag cannot be
silently discarded. Add a regression using a real 20-byte testnet did:ckb cell
through `parse_block_to_facts`, asserting both the semantic tag and its DID
protocol facts.

**Re-sync required**: Yes. The missing identity entries and outpoint mappings
belong to the indexer-owned domain store and were never written during bulk
sync. Fix the writer path, purge the chain stores, and re-sync from genesis;
do not repair or backfill the existing RocksDB. The append-only cell store
format and write semantics are unchanged.

---

### PROTO-010: An outpoint index the rollback could never reach

**Date**: 2026-09-24

**Symptom**: After a reorg, `CF_STATS_SPORE`'s outpoint reverse index kept rows
for outpoints that no longer exist. Two shapes: a rolled-back mint or identity
registration left both its `outpoint -> id` and `id -> outpoint` rows behind,
and a rolled-back **transfer** of an item that survived the rollback left the
transfer's rows pointing at a transaction that had been undone. Every per-item
lifecycle feed reads that index (`/assets/objects/{id}/activities` and the
three identity item feeds), as does the DOB decoder when it picks an outpoint
to decode, so a rolled-back transaction stayed in an item's history and could
be handed to the decoder as a live cell.

**Root Cause**: Spore, did:ckb and `.bit Cell` wrote those rows with no undo
pre-image, on the assumption that the rollback's identity/object repair stage
would clean them. That stage scans `CF_IDENTITY_DATA` / `CF_SPORE_DATA` and
cleans the reverse index only for entries it can still see with
`created_at_block > rollback_to` — and neither failing case has that shape.
Production replays the undo log FIRST (`db/writer/reorg.rs:153-160`), which has
already deleted a rolled-back mint's entry, so the repair never sees it; and a
rolled-back transfer leaves the item alive with an unchanged
`created_at_block`, so it is not a delete candidate at all. The structural
rollback's own `CF_STATS_SPORE` sweep only covers the cluster-owner prefix, not
the outpoint prefixes. `.cell` had been given pre-images when it was added, so
the two conventions sat side by side in one CF.

**Fix**: One `BatchWriter::put_object_outpoint_rows` records a pre-image for
each of the two rows and then writes them; all four protocols call it, and
`.cell`'s private copy is deleted. A failed pre-image read propagates rather
than being read as "the row did not exist". Bulk build is unchanged: it writes
no undo journal because a from-genesis build is never rolled back.

**Testing**: Four regressions drive the real live write path and then the real
rollback sequence (`rollback_via_undo_log` then
`rollback_to_block_with_tx_contexts`, in that order): a rolled-back did:ckb
registration, a rolled-back `.bit Cell` registration and a rolled-back Spore
mint each leave no row in either direction; a rolled-back Spore TRANSFER leaves
exactly the mint's outpoint, with the spore still live under its original
owner. The fourth is the case the repair stage can never reach.

**Lesson**: "Another stage cleans this up" is a claim about ordering and about
which rows that stage can see. Here it was wrong on both counts, and the
surviving-item case was invisible to every existing test because those tests
only ever rolled back the block that created something.

---

### API-014: A size that could not reproduce its own fee rate

**Date**: 2026-08-04

**Symptom**: `/transactions/{hash}/detail` served `txSize: 981` and
`feeRate: 2105` for mainnet tx `0xdf615176…`, but `981` cannot produce `2105` —
`2074 * 1000 / 981` is `2114`. The official explorer reported `bytes: 985` for
the same transaction.

**Root Cause**: Fee rates divided by the protocol's serialized size in block
(molecule size + the 4-byte offset slot the transaction occupies in the block's
transactions table), while the `txSize` / `size` fields served the bare molecule
size. The divergence was deliberate and documented, but the frontend recomputes
`fee / txSize` in three places, so the UI displayed a fee rate that disagreed
with the API's own field for the same transaction, and both sizes disagreed with
the node and explorer.

**Fix**: One convention everywhere the API serves a size — `txSize`, the block
`fee-stats.totalSize`, and the fee-rate denominator all use the serialized size
in block, converted once at the response boundary (the store still holds
molecule sizes). Two tests that pinned the old split convention were updated,
and the detail test now asserts the fields reproduce each other.

**Lesson**: If two fields in one response are related by arithmetic, a client
will do that arithmetic. Serving them on different conventions makes the
response internally false no matter how well the difference is documented.

---

### API-015: A deterministic value served as null

**Date**: 2026-08-04

**Symptom**: `/dao/deposits?status=1` returned `compensation: null` for all
1,660 mainnet and 1,062 testnet pending withdraw requests, even though those
rows' compensation totalled the 77.49M CKB that DAO-028 traced through the
aggregates.

**Root Cause**: The row mapper served the stored `entry.compensation`, which is
only populated at phase-2 completion. A phase-1 request has already frozen its
compensation at the request AR, and the same process derives it for every
aggregate through `dao_frozen_request_compensation` — the listing simply never
asked.

**Fix**: The listing derives compensation through that same helper as soon as a
withdraw request exists, so the listing and `/dao/statistics` cannot disagree.

**Lesson**: `null` should mean "no answer exists", not "this code path did not
compute the answer that another path in the same process already has".

---

### API-016: A fail-fast assertion whose premise the read path had lost

**Date**: 2026-08-19

**Symptom**: `GET /dao/deposits?status=0` intermittently returned 500 on healthy
data, on mainnet and testnet:

    dao_by_status_block stale status: expected=0, actual=1

The index was not stale. A full-table audit of both live stores matched exactly
(91,508 deposits vs 91,508 index rows on mainnet, 9,288 vs 9,288 on testnet),
and the 0->1 transition it tripped on is an ordinary withdraw request.

**Root Cause**: A RocksDB secondary cannot take snapshots (`GetSnapshot` fails
with "snapshot not supported in secondary mode"), and its view advances _only_
when `try_catch_up_with_primary()` runs — every second in the API. The listing
resolves an index row and then loads the deposit it points at, so when a
catch-up landed between the two, the iterator (pinned at creation) still yielded
the pre-catch-up index row while the point lookup already saw the post-catch-up
entry. The cross-check between them then failed on a perfectly normal
transition. Reads without such a cross-check returned a torn mix of two views
and said nothing.

The snapshot-consistent version of this read existed: ca9afe04 added it, and
559e05fb dropped the snapshot again to make the path work on a secondary — on
the only path the API actually takes. Its regression test exercised the primary
branch only, so CI stayed green over the broken one. The same contract had three
copies of its checks, which is why a fix could live on one branch while the test
covered another.

**Fix**: `ckbadger_store::read_view` makes catch-up — the single mutation point
of a reader's view — exclusive with pinned read scopes, restoring per process
the guarantee `snapshot()` gives on a primary, which every multi-CF read path
already assumes. `refresh()` runs inside a `CatchUpWindow` and
`catch_up_in_window()` takes that window by reference, so "all secondaries
advance together" is checked at compile time; the API pins one view per request
in an innermost middleware, so a response cannot mix two views; the cycles
long-poll, whose contract is to observe the _next_ view, releases its pin before
waiting. Both sides are bounded (a scope arriving after a queued catch-up yields
100ms, then pins anyway; a blocked catch-up logs the stall every 5s), so a
request stream cannot starve catch-up and one wedged handler cannot freeze later
requests. The "refresh append-only before domain" ordering workaround was
deleted — one window now covers every secondary. One `DaoReadView` and one
resolver replaced the three copies of the index/entry contract, and verify
gained `dao_status_index_matches_deposits` (sampling), a full-table cross-check
that reports INCONCLUSIVE on a reorg rather than blaming the index.

**Lesson**: The assertion was right and the data was right; what had been
quietly removed was the premise the assertion was written against. When a change
drops a consistency primitive to make code run in a different mode, restore the
primitive in that mode — do not leave invariant checks standing on a premise
that no longer holds, and never silence them instead. A test that covers only
the primary branch of a primary/secondary split covers the branch production
does not take.

---

### STATS-010: Shallow rollback deleted whole entity stats buckets, losing the surviving half

**Date**: 2026-09-23

**Symptom**: Per-entity daily and hourly statistics silently lost main-chain
history wherever a shallow fork had touched the day. The testnet index could no
longer start at all: `reconcile_token_daily_deltas_on_startup` fail-fasts on
`20260915 owned_capacity=-14019999853193` — a running total that had gone
negative because the positive days under it were gone.

Measured against the chain, before any fix (`work/incident-archive/20260923/`):

| Evidence                                           | Value                                                      |
| -------------------------------------------------- | ---------------------------------------------------------- |
| testnet iCKB `0xd485c227…`                         | short by **232,171,655,021,955** shannons                  |
| — 2026-09-12                                       | whole day lost: 29,349,109,967,584                         |
| — 2026-09-13                                       | whole day lost: 131,195,364,199,711                        |
| — 2026-09-14                                       | 71,627,180,854,660 of 143,234,681,921,302 lost             |
| mainnet Clown `0x3390b8cb…`                        | 2026-09-14 short by **14,400,000,000**                     |
| mainnet `0x17e3a05e…2de8`                          | **+14,800,000,000** above live (a consume-day bucket lost) |
| mismatched entities across the five daily families | mainnet **65**, testnet **128**                            |
| shallow forks that re-triggered it on 2026-09-22   | **6**, `stats_removed` 12+2 and 23+4+2+9                   |

The iCKB gap is exactly the three days deleted by three depth-1 forks (fork
points 22,395,247 / 22,406,040 / 22,413,712); the surviving 2026-09-14 value is
exactly that day's post-fork-point contribution, and the gap was still
232,171,655,021,955 at the final tip 22,502,980.

**Root Cause**: The rollback stats sweep visited 21 prefixes, and
`repair_cutoff_date_stats` had repair branches for only six of them. The other
fifteen fell through `_ => Ok(false)` (`reorg_ops.rs:834`) to `delete_cf`
(`:3191`). For the eight per-entity families — `SCRIPT_DAILY`, `TOKEN_DAILY`,
`CLUSTER_DAILY`, `SPORE_DAILY`, `OBJECT_DAILY`, `TOKEN_HOURLY`, `SPORE_HOURLY`,
`OBJECT_HOURLY` — `should_delete_stats_for_replay` answered `date >= cutoff`
(or `hour >= cutoff_hour`), so a depth-1 fork deleted the **entire** bucket for
that day.

A bucket is keyed `(entity, time bucket)` and carries contributions from both
sides of the fork point. Replay only re-applies blocks **after** the fork point,
so everything the bucket held from earlier in the same day was gone for good.
The loss then propagated: cluster aggregates recompute capacity from the
surviving `CLUSTER_DAILY` rows (`reorg_ops.rs:4683-4726`).

The forward path could not have fixed it either. The parser flattened all five
daily delta maps across the whole batch (`pipeline.rs:1547-1556`), erasing block
identity, so nothing could say what a key was worth at the end of block N.

**Why the tests missed it**: They asserted the bug.
`test_should_delete_stats_for_replay_{token,script,cluster,spore,object}_daily_prefix`
and `..._per_asset_hourly_prefixes` all asserted that the cutoff day's and
cutoff hour's rows **are deleted** — the wrong behaviour, pinned as the
expectation. And no test anywhere compared "roll back, then replay the new
branch" against "sync the new branch directly", which is the only assertion that
catches this class.

**Fix**: One owner per prefix, and for these eight it is the undo log.

- The eight prefixes left `STATS_REPLAY_CANDIDATE_PREFIXES` (21 → 13) and
  `should_delete_stats_for_replay` now answers `false` for them at any date or
  hour, so a future re-addition to the candidate set still cannot delete them.
- The parser accumulates per block into `EntityDailyChanges<K>` in ascending
  block order.
- One `EntityStatsOverlay` per batch records, under the new
  `UndoSeqScope::EntityStats`, the value at the **end of the previous block**
  the first time a block touches a key, and writes each key exactly once in
  `stage_final` — called after the last hourly write point and immediately
  before the analytics batch merges, so rows, pre-images and the sync tip commit
  atomically.
- `sync_meta` → `entity_stats_undo_contract` states how far back this store can
  still roll these families. The floor advances with each live commit and its
  undo deletions are staged into the same batch; a rollback below it fails
  rebuild-required at all three entry points instead of half-restoring. A
  non-empty store without a contract is refused at startup — there is no honest
  migration for data already missing.
- Hourly retention moved into the writer, bounded by the undo window, so an
  expiry sweep can never race a rollback restoring the same key.

**Regressions that now pin it**: `crates/indexer/tests/entity_stats_rollback.rs`
drives the real writers and `execute_reorg` —
`rollback_then_replay_equals_direct` compares all eight families byte for byte
against a second store that only ever saw the canonical chain, plus
`token_daily_untouched_by_orphan_survives`,
`consume_in_orphan_restores_capacity_and_occupied`,
`multi_block_batch_rollback_to_middle`, `utc8_day_and_hour_boundary`,
`hourly_token_spore_object_symmetry`, `two_consecutive_reorgs`,
`append_only_bytes_unchanged`, `depth_1_and_36_recover_exactly`, and
`ickb_three_day_gap_shape_is_preserved` (the incident's exact shape). In the
store crate, `test_shallow_rollback_preserves_untouched_entity_buckets` and
`test_stats_prefix_rollback_owner_table` (the executable ownership table, one
owner per prefix) hold the line.

**Lesson**: A time-bucket row is not owned by the blocks that happen to be
rolled back — it is shared by both sides of the fork point, so "delete and let
replay rebuild it" is only correct when replay actually covers everything the
row contained. And when a test asserts a deletion, check what the deleted bytes
were, not just that the code did what it currently does: these tests were green
for the whole life of the bug because they encoded the defect as the contract.

**Files**: `crates/ckbadger-store/src/reorg_ops.rs`,
`crates/indexer/src/db/writer/entity_stats.rs`,
`crates/indexer/src/sync/{types,batch,pipeline}.rs`,
`crates/indexer/src/db/writer/{udt,addresses,spore,mnft,dotbit,statistics}.rs`

---

### IDX-007: Live sync opened every store for a build it was not doing

**Date**: 2026-09-23

**Symptom**: After eight days stopped, both networks took the live path to catch
up — 76,827 blocks on mainnet, 85,564 on testnet — and were slow in a way
nothing in the batch sizing explained: 84 min (mainnet) and 64 min (testnet) to
reach the tip, `Sync progress stalled` 74 (mainnet) / 49 (testnet) times on the
way, and — once caught up — testnet still spent 1.2-3.7 s committing a
one-transaction block. The API came off worse than the indexer: opening the
domain secondary took 596 s on testnet, ten minutes before it could serve a
single read.

Measured on 2026-09-22 (`work/run/logs/restart-sync-analysis-20260923.md`):

| Signal                                 | testnet    | mainnet          |
| -------------------------------------- | ---------- | ---------------- |
| flushes in one day                     | **15,548** | **7,395**        |
| compactions in one day                 | 4,919      | 2,072            |
| SST files                              | 7,148      | 5,343            |
| domain MANIFEST (never rolled)         | 51 MB      | —                |
| API domain secondary open              | **596 s**  | 116 s            |
| parser cell miss, inside this process  | —          | **13.15 ms/key** |
| same files, separate secondary process | —          | 0.04-1.7 ms/key  |

The domain store ran an all-CF atomic flush round about every 40 s, on memtables
holding kilobytes. The mainnet parser spent 741 s on 56,334 cell-lookup misses
during the catch-up; the same files read from a separate secondary process cost
0.04-0.8 ms per cell without direct I/O and 1.7 ms cold with it.

**Root Cause**: Three independent decisions, each defensible for bulk sync, all
applied unconditionally to a process doing live sync.

1. **VectorRep for every process.** `entry.rs:158` set
   `vector_memtable = true` before opening the domain store, with no condition,
   and the option applies to all CFs. VectorRep is an unsorted memtable: O(1)
   append, and a `Get` that sorts the whole memtable under a write lock. Bulk
   build never reads back what it writes, so it pays nothing; live sync reads
   back keys it just wrote in every batch, so parser lookups and writer inserts
   blocked each other. The repeatable release microbenchmark
   (`cargo run --release -p ckbadger-store --example memtable_read_bench`,
   20,000 rows then 512 point reads) puts the whole cost in the unflushed
   memtable — the regime live sync reads in:

   | regime  | skiplist    | vector       |
   | ------- | ----------- | ------------ |
   | hot     | **0.47 ms** | **4,915 ms** |
   | flushed | 2.46 ms     | 3.06 ms      |
   | reopen  | 1.29 ms     | 1.32 ms      |

2. **A 2 MB buffer under `atomic_flush = 1`.** `apply_normal_compaction_options`
   shrank the live per-CF write buffers to fixed 8/4/2 MB — while the same CFs
   had been _opened_ at profile sizes (up to 392 MB). With atomic flush, the
   smallest buffer in the database decides when the whole database switches
   memtables, so 2 MB became a global setting. Two per-block full rewrites kept
   hitting it: `materialize_script_versions_and_families` had no diff and
   rewrote its whole rollup every block — on testnet 3,403 rows (1,903 reference
   mappings + 1,556 versions + 56 families, ~700 KB), on mainnet 438 — and both
   trackers serialized their entire state into `sync_meta` every batch
   (~1.97 MB/block on mainnet). The result was a 26-CF flush round
   every ~40 s on KB-sized memtables, and the SST and MANIFEST counts above.
   `max_manifest_file_size` had never been set, so the 1 GB default never
   rolled the MANIFEST — and a secondary replays the primary's MANIFEST on open,
   which is the 596 s.

3. **A commit timer that wrapped the reads.** `commit_started` was taken before
   the address-balance `multi_get`, both tracker preparations, the full script
   rollup, and an append-only existence probe that issued one `get_cf` per key
   (14,000-17,000 per batch). The 66-383 s "commit" reported for a 5,000-block
   batch was mostly reading, so the number pointed at RocksDB writes — where the
   domain WAL was fsyncing zero times a day. The stall warning had the mirrored
   problem: it watched only the committed tip, which a minutes-long batch cannot
   advance, so it cried stall 74 (mainnet) / 49 (testnet) times while the
   writer was working.

**Why the tests missed it**: nothing asserted a _rate_. No test pinned which
memtable a live store opens with, no test bounded flush rounds per byte written,
and no test asserted that an unchanged rollup stages zero writes. The
measurement that motivated the change — the original memtable microbench — was a
debug-build, single-shot throwaway outside the tree, so there was nothing later
runs could be compared against.

**Fix**: Tasks 3.1-3.4 of the 2026-09-23 sync correctness and performance plan.

- **3.1 — decide once, before opening.** `open_chain_stores_for_startup()`
  probes with a skiplist, reads the bulk marker and the resume tip, calls
  `decide_startup_sync()`, and only reopens with VectorRep when this process is
  actually going to bulk build a fresh store. `Indexer::run` reuses that
  decision instead of re-sampling the node tip. Pinned by
  `startup_decision_fresh_store_far_behind_builds_in_bulk_with_vector_memtable`,
  `startup_decision_fresh_store_near_tip_uses_pipeline_with_skiplist`,
  `startup_decision_existing_store_far_behind_stays_live_with_skiplist`,
  `startup_decision_after_durable_bulk_handoff_uses_pipeline_with_skiplist`,
  `startup_decision_reports_a_node_behind_the_store_tip_without_clamping`, and
  the four `startup_open_*` integration tests on real stores.
- **3.2 — name what is being measured.** The commit window is five
  non-overlapping fields (`commit_prepare_ms`, `script_rollup_ms`,
  `append_only_commit_synced_ms`, `domain_commit_ms`, `commit_phase_total_ms`);
  `write_commit_ms` stays as the wide window's old name and is the same stored
  value. `precompute_ms` now carries a real measurement instead of a field the
  pipeline writer never set. The stall warning needs a frozen tip **and** a
  frozen writer-phase counter, which every commit part, the finalize step and
  every block of the staging body bump. Pinned by
  `live_batch_splits_the_commit_window_into_five_phases`,
  `staging_body_marks_a_writer_phase_for_every_block_in_the_batch`,
  `stall_warning_is_suppressed_while_the_writer_keeps_advancing_phases`,
  `stall_warning_fires_when_the_writer_phase_heartbeat_also_stops`, and the CSV
  schema tests `csv_header_declares_the_schema_version` /
  `an_old_header_rotates_to_a_schema_suffixed_file`.
- **3.3 — one source for the buffer size.** `live_cf_write_buffer(name, profile)`
  serves both the open-time CF options and the live restore, so a CF can no
  longer be opened at 392 MB and live-tuned to 2 MB; the 384 MB WBM cap still
  governs total memtable memory. `max_manifest_file_size` is 64 MB on the
  primary. `memory_stats()` gained `sst_files_total` (30 s cached) and
  `manifest_bytes`. Pinned by
  `live_options_never_set_cf_write_buffer_below_profile_low`,
  `live_write_buffers_do_not_flush_once_per_small_batch` (red: 24 MB of writes
  produced 9 L0 files against a ceiling of 4) and
  `memory_stats_report_sst_count_and_manifest_size`.
- **3.4 — stop rewriting what did not change.** The rollup stages only rows
  whose value differs (no empty-input early return — the single computation path
  still runs); the append-only probe is one `multi_get_cf` per 4,096-key chunk;
  the 3-second loop commits one `StoreBatch` per tick and resamples the all-CF
  memory sweep every 30 s in live mode. Pinned by
  `materialize_writes_only_changed_rollup_rows` (red: 5 staged writes for an
  unchanged rollup), `commit_inner_probe_uses_single_multi_get` (red: 64
  `get_cf` calls), `commit_inner_probe_chunks_a_batch_larger_than_the_probe_chunk`,
  the three `heartbeat_tick_*` tests,
  `memory_stats_are_sampled_every_30s_in_live_and_every_tick_in_bulk`, and
  `stale_age_follows_the_runtime_heartbeat_not_the_memory_sample`.
- **Measured, not assumed.** `tracker_state_serialization_is_a_minor_share_of_commit_prepare`
  put the whole-state tracker writes at 317,101 bytes and 1.67 ms — 0.15% of the
  smallest observed per-block commit window — so that persistence was left
  unchanged and `tracker_state_bytes` went into the log instead.

**Still unattributed**: testnet's 1.1-2.7 s per-block commit window at the tip.
Neither fsync, write volume, flush duration, rollup SST reads, tracker cloning,
direct I/O nor another in-process reader explains it — all were ruled out before
this work, and the residual does not correlate with memtable age (r=0.05) or
block content. Task 3.5
— replaying the same blocks against copies of the rebuilt stores with each
memtable kind and diffing the five commit parts — needs the post-rebuild
database and has not run.

**Lesson**: an option chosen for one execution mode must be attached to that
mode's decision, not to the process. All three parts of this are the same shape:
VectorRep was right for the build and wrong for the reader, a 2 MB buffer is a
local choice until `atomic_flush` makes it global, and a timer named `commit`
measured everything that happened to sit before the commit. Rates need tests
too: "does it still work" was green the whole time.

**Files**: `crates/indexer/src/entry.rs`,
`crates/indexer/src/sync/{indexer,batch,diagnostics}.rs`,
`crates/indexer/src/health_monitor.rs`,
`crates/indexer/src/db/writer/addresses.rs`,
`crates/ckbadger-store/src/{store,batch,sync_ops}.rs`,
`crates/ckbadger-store/examples/memtable_read_bench.rs`, `crates/tui/src/ui.rs`

---

### IDX-008: Three object writers, one undo sequence, second write overwrote the first

**Date**: 2026-09-23

**Symptom**: Two object entities written in the same block left only **one**
undo entry for that block. The first entity's pre-image was gone before rollback
ever ran, so a shallow reorg restored one of them and silently left the other at
its orphan-block value.

**Root Cause**: `SporeBatchState`, `MnftBatchState` and `DotbitBatchState` each
owned a private `undo_seq_by_block: HashMap<i64, u64>` counting from 0, while
`record_object_undo` (`db/writer.rs:59-82`) stamped all three with the same
`UndoSeqScope::Object`. The undo key is `block + seq` with
`seq = (scope << 48) | local`, so the second writer in a block computed exactly
the key the first had used — `(block, (0x0003 << 48) | 0)` — and, inside the same
`StoreBatch`, overwrote it.

**Fix**: `SharedUndoSeq` (`crates/indexer/src/sync/undo.rs`) — one block-scoped
counter per committed batch, handed to every writer that records an undo entry,
including the new `EntityStats` scope. It is `Arc<Mutex<_>>` rather than
`Rc<RefCell<_>>` because the batch write path is an async fn whose future must
stay `Send`.

**Regression**:
`db::writer::undo_seq_tests::object_scope_undo_seq_is_shared_across_entity_batch_states`
— a Spore cluster and an mNFT issuer in one block must leave two undo entries
(it found 1).

**Lesson**: A sequence number that must be unique across writers cannot be owned
by a writer. Sharing the _scope_ while privately owning the _counter_ is the
same key twice, and the loss is invisible until a reorg needs the entry.

**Files**: `crates/indexer/src/sync/undo.rs`, `crates/indexer/src/db/writer.rs`

---

### IDX-009: Bulk completion recorded the chain tip as the coverage floor

**Date**: 2026-09-23

**Symptom**: After a bulk build, the entity-stats coverage floor named a block
higher than the last block the store contained. The first shallow reorg after
handoff whose fork point fell in that gap would be refused as rebuild-required,
on a store that was in fact fine.

**Root Cause**: `run_bulk_stage_until_pipeline_handoff` stops once
`blocks_remaining <= bulk_sync_threshold`, so the handoff tip is normally below
the chain tip it last sampled — by up to a whole threshold. The completion path
wrote the sampled **chain tip** into `entity_stats_undo_contract`. The floor's
whole meaning is "the lowest block this store can still undo", which is a
statement about blocks the store **has**; naming a block bulk never wrote
claimed coverage over nothing.

**Fix**: The contract is written with `coverage_floor_block` = the handoff tip,
and `persist_bulk_sync_completion_status` fails fast if the handoff tip is above
the chain tip. Because bulk records no undo entries at all, live sync needs room
to build coverage before a legal shallow fork can reach below that floor, so
`Config::validate` now requires `indexer.bulk_sync_threshold >= DEEP_FORK_DEPTH`
(36); the generated `config.toml` writes 1000.

A fork below the floor immediately after handoff still demands a rebuild, and
that is the correct answer rather than a defect: bulk wrote no pre-images, so the
alternative is silently keeping entity statistics that are known to be wrong.

**Regressions**: `bulk_completion_writes_contract` asserts the floor equals the
handoff tip and sits at least `DEEP_FORK_DEPTH` below the sampled chain tip;
`test_bulk_sync_threshold_below_deep_fork_depth_is_rejected` pins the config
bound.

**Lesson**: A coverage claim must be derived from what was actually written, not
from the target that was being chased. When two tips are available at a handoff,
the one that describes the artifact is the one the artifact ends at.

**Files**: `crates/indexer/src/sync/indexer.rs`, `crates/indexer/src/config.rs`

---

### PROTO-011: A junk Sale-Lock output halted sync on every node

**Date**: 2026-09-24 (code review of `main` `d00ff2eb..87cab244`; latent, never triggered)

**Symptom**: Any transaction that carries a `.cell` name cell and also one output locked by the
DotCell Sale Lock code hash with args that are not 40 bytes stops the indexer at that block:
`dotcell sale lock args must be 40 bytes, got 0`. Live sync loops CleanupAndRetry forever, bulk
build exits, and every rebuild from genesis stops at the same height — on every node. CKB never
runs a lock script when a cell is created, so anyone registering a name can add such an output.

**Root Cause**: `sale_instances` treated the shape of the input domain as an invariant. It scans
every input and output of a tx that touches a name, and `parse_sale_lock_args(args)?` turned
"this cell's args are not `seller32 ‖ price`" into a hard error. A lock's args are validated only
when the cell is spent; at creation they are whatever the creator wrote.

**Fix**: `fix/review-a` a7f57abc. A Sale-Lock-coded cell with malformed args is simply not a
sale instance: it is skipped with a debug line (tx hash, script hash, args length). A name whose
owner prefix points at such a cell classifies as an ordinary Transfer. The `script_hash.len() <
20` bail stays — that is the shape of our own data.

**Why the tests missed it**: every `sale_instances` fixture used conforming 40-byte args; none
contained a Sale-Lock-coded cell that was not a sale. Regressions:
`junk_sale_lock_output_is_not_an_instance_and_does_not_error`,
`a_listing_whose_sale_lock_args_are_malformed_classifies_as_transfer` and
`junk_sale_lock_outputs_index_identically_on_both_paths` (live and bulk, identical rows).

**Lesson**: Fail fast is for invariants, not for the input domain. What the chain lets anyone
create must parse to "not an instance", never to "stop"; only a shape a type script enforces on
chain may halt sync, and then live and bulk must halt the same way (IDX-013).

**Files**: `crates/indexer/src/db/writer/dotcell_detector.rs`

---

### PROTO-012: The mNFT outpoint rows PROTO-010 left behind

**Date**: 2026-09-24

**Symptom**: After a reorg that orphans an mNFT transfer or class re-creation,
`list_mnft_token_outpoints_by_token_id` also returns the orphaned outpoint; the item lifecycle
feeds its tx hash to the tx index and `…/activities` answers 500 "nft lifecycle tx not found in
tx index".

**Root Cause**: PROTO-010 gave undo pre-images to the `stats_spore` outpoint rows of Spore,
did:ckb, `.bit Cell` and `.cell` through one helper. mNFT writes its own class and token outpoint
rows into another CF (`stats_mnft`, `put_mnft_{class,token}_outpoint`) and still wrote them bare.
The stats sweep excludes outpoint prefixes by design, so nothing rolled them back.

**Fix**: `fix/review-a` 459de75c. `put_mnft_outpoint_row` is the mNFT counterpart of
`put_object_outpoint_rows`: it reads the pre-image (a failed read is an error, never "absent"),
records it with `record_object_undo(.., CF_STATS_MNFT, ..)` under the batch's shared sequence,
then writes. Both call sites go through it; the undo log stays the only owner of these prefixes.

**Why the tests missed it**: PROTO-010's four regressions covered exactly the protocols its
helper served — the fix was scoped by the helper's callers, not by the class "live-written
reverse-index rows with no replay owner". Regressions:
`mnft_transfer_rollback_removes_the_new_outpoint_row` and
`mnft_class_recreate_rollback_removes_the_new_outpoint_row` (both assert `CF_CELLS` bytes are
unchanged).

**Follow-up (plan R6)**: the rollback's identity/Spore/mNFT repair scan used to delete any entity
still present with `created_at_block > rollback_to` — a second owner that silently papered over a
writer's missing pre-image. `fix/review-be2` 12b9a443 turns that deletion into an error naming the
CF, id, standard, `created_at_block` and `rollback_to` ("missing undo pre-image from writer"); the
refused rollback commits nothing. A future gap of this kind now stops the first reorg that meets
it instead of hiding (`rollback_refuses_an_entity_that_survived_undo_replay`).

**Lesson**: Enumerate a bug class by what the rows are, not by who calls the function you just
fixed: here, every reverse-index row written in live mode that no replay stage owns. And a
"cleanup" stage that deletes what another owner should have restored does not fix that owner's
gaps, it hides them.

**Files**: `crates/indexer/src/db/writer/mnft.rs`, `crates/indexer/src/sync/batch.rs` (tests),
`crates/ckbadger-store/src/reorg_ops.rs`

---

### IDX-010: A reorg wiped every `.cell` parent→child row

**Date**: 2026-09-24

**Symptom**: After any reorg — even one touching no `.cell` transaction —
`GET /assets/identities/dotcell/items/<parent>` returned `children: []` for every parent on the
network until a re-sync from genesis. Before that, recycled sub-names were listed as current
children (no liveness filter), behind N+1 reads and a silent 200 cap.

**Root Cause**: Rollback stage 10 range-deletes all of `identity_by_collection` and rebuilds it
from the surviving identity entries, but it rebuilt only the `(sentinel, id)` rows. The `.cell`
writers (live `db/writer/dotcell.rs`, bulk `owners/object.rs`) also file every sub-name under
`pad_id_32(parent_id)` with no undo pre-image, so those rows had no owner in rollback.

**Fix**: `fix/review-be` 3cc746d5 — the rebuild loop writes the parent row for every surviving
`IdentityExtra::DotCell` with a `parent_id`, so the index is again "every sub-name ever
registered", exactly as the forward writers produce it. `fix/review-d` 6872f5d2 — the read side
filters `is_live`, reads with one `multi_get` per chunk and pages by cursor (the detail's first 50
plus the new `…/items/{id_or_name}/children` endpoint).

**Why the tests missed it**: no rollback test seeded a sub-name; the parent rows were added to a
CF whose rebuild predates them. Regressions: `rollback_rebuilds_dotcell_parent_child_rows`
(store) and `dotcell_children_are_live_only_and_paged` (API).

**Lesson**: A stage that deletes a whole CF and rebuilds it owns every row shape any writer puts
there. Adding a row shape to such a CF is not done until its rebuild writes it too.

**Files**: `crates/ckbadger-store/src/reorg_ops.rs`, `crates/api/src/routes/identities.rs`

---

### IDX-011: Reorg repair set `last_activity` to a transaction the address was only named in

**Date**: 2026-09-24

**Symptom**: After a reorg, `addr_balance.last_activity` could point at a transaction in which
the address held no cell but was named by a protocol (for example as a `.cell` `owner_to`) —
visible in the active-address ranking and `lastActivityBlock`, and a state neither sync path
produces, so a rebuild from genesis would not reproduce it.

**Root Cause**: Stage 9a repaired `last_activity` through `list_addr_txs_recent`, which the
participant model widened to merge `addr_txs` with the protocol-named `addr_txs_by_prefix` rows.
The forward paths (bulk `owners/address.rs`, live `addresses.rs`) set it from cell participation
only. The reader's semantics changed under the repair without the repair changing.

**Fix**: `fix/review-be` bdcb3f9b. New `latest_cell_addr_tx_at_or_below` seeks `addr_txs` only
(one seek, as before) and fails fast on a malformed key or a seek above the requested block;
stage 9a uses it and `list_addr_txs_recent` stays the API's merged reader. `fix/review-a` fe7f7e16
pins the forward rule.

**Why the tests missed it**: the stage 9a test ("one seek per address", 500 noise addresses)
seeded no prefix rows. Regressions: `rollback_last_activity_ignores_prefix_rows` (red before:
`(3, tx3)`) and `named_only_participation_does_not_move_last_activity`.

**Lesson**: A shared reader whose meaning widens changes every caller. A repair must read the
same relation the forward path writes from, named for what it is ("cell participation"), not
"the address's history".

**Files**: `crates/ckbadger-store/src/{reorg_ops,address_ops,keys}.rs`

---

### IDX-012: Retention bounded itself by a tip that was not committed yet

**Date**: 2026-09-24 (latent)

**Symptom**: After a node outage or a laptop sleep longer than 1000 blocks, the first live batch
with hourly retention armed failed "missing header for the entity-stats undo window block …
store corruption": incident file, full cleanup rollback, refetch — and an operator told the store
was corrupt. The retried batch then ran no retention and said nothing. Such a batch also
committed its own below-floor `EntityStats` undo entries, which nothing ever pruned.

**Root Cause**: Both retention stages were handed the batch's own uncommitted `last_block` as
`committed_tip`. The cutoff reads the header at `tip − 1000` from the committed store before the
batch's headers are merged, and the undo prune scans committed rows only. The periodic request
was consumed by `swap(false)` inside the `if`, before anything was durable.

**Fix**: `fix/review-a` 8c6efd7f. Both stages get `committed_tip_before_batch` = `first_block − 1`,
which fails fast unless it equals the store's sync tip. The request is read without side effect
and cleared only after the domain batch commits. A long batch's own leftovers are pruned by the
next batch, whose tip has moved past them — no special case. (Plan Task 5.8, pinning a round's
cutoff at its start, is tracked separately on the same lane.)

**Why the tests missed it**: no test ran a live batch longer than the undo window with retention
armed, and the request flag had no failure-path test. Regressions:
`a_live_batch_longer_than_the_undo_window_commits_and_the_next_batch_prunes_it` (red before:
"missing header … block=1600, committed_tip=2600"), `retention_flag_survives_a_failed_batch`,
`committed_tip_before_batch_is_the_store_tip_or_an_error`.

**Lesson**: In a batch writer "the tip" means two things; maintenance that reads the store must
bound itself by the durable one. A one-shot request consumed before its work is durable is a
lost request.

**Files**: `crates/indexer/src/sync/batch.rs`, `crates/indexer/src/db/writer/statistics.rs`

---

### IDX-013: A deterministic parse error retried forever

**Date**: 2026-09-24 (latent)

**Symptom**: One committed Cells-Account-typed output that the strict `.cell` decoder rejects
(layout version ≠ 3, records hash ≠ its witness, missing own-index witness, non-UTF-8 label) puts
live sync into an endless cleanup → reset → refetch → same error loop, while bulk build exits on
the same block. Each attempt beats the writer-phase heartbeat, so the stall watchdog never fires;
the only trace is an uncapped stream of incident files. `dc3636ff`'s "stops the batch" meant
"retries forever" on the live path.

**Root Cause**: The live output pass propagated `DotCellParser` errors with a plain `?`, and
`classify_batch_write_failure` treats anything but a `PreCommitInvariantError` as transient:
CleanupAndRetry, with no cap.

**Fix**: `fix/review-a` a05ede2f — `live_dotcell_name_cells` wraps each failure in
`PreCommitInvariantError` with the block and bulk's own locator (`tx=0x…, output_index=N`), so
live stops exactly like bulk. d9133fbb — `BatchFailureTracker`: the third consecutive
CleanupAndRetry of the same start block stops live sync ("treating the error as deterministic");
a commit or a new start block resets the count (plan R5). The Account type script is closed
source, so whether it enforces these shapes could not be confirmed; all 444 name outputs on both
networks conform, and fail-fast was kept (plan R1).

**Why the tests missed it**: the failure tests drove bulk (`parse_protocol_facts`) and the parser
directly; nothing sent a malformed name through the live writer and its failure classifier, and
the retry loop had no termination test. Regressions:
`dotcell_parse_error_on_live_path_is_a_precommit_invariant`,
`a_dotcell_parse_error_stops_live_like_bulk_with_the_same_locator`,
`batch_failure_tracker_escalates_on_third_identical_range` and its two siblings.

**Lesson**: A failure policy whose default is "transient" must be bounded, or every deterministic
error the classifier has not met yet becomes an infinite loop — one that also defeats the
watchdog built to catch it.

**Later (re-sync round C, store layout 13)**: a `.cell` name the protocol's one read
(`parser::protocol_cell`) cannot read is an ordinary cell on both sync paths, with the
unindexed-protocol marker, not a pre-commit invariant; `live_dotcell_name_cells` is gone. The
round removed the stops at every cell an item protocol's read cannot read (Spore, Cluster, m-NFT
issuer / class / token, `.bit Cell`, `.bit` AccountCell, `.cell` name), at the second burn of an
m-NFT class id two cells hold, and (its second round) at the second spend of an m-NFT token id
two live cells hold ("m-NFT token already consumed" / "mnft token already consumed"). Shapes that
still stop a sync, open for a later round: a `.bit Cell` under the did-cell-type binary's
registered data-hash pairs, which no script checks by the saved source, so two with the same type
args both spent stop both paths ("`.bit Cell` identity already consumed", "consume_spore:
identity already consumed"); the `.cell` name and the `.bit` AccountCell under their binaries'
data-hash pairs, the same class, not established. (Re-sync round D, the same layout: an identity
row is keyed by its standard and its id, so a `.bit Cell` whose type args are another identity
standard's id, and a `.cell` name and a `.bit` account that share an id, are two rows and stop
neither path; the stops "collides with another identity standard" and "dotcell id collision"
are gone. Its second round closes what that left in the API: the by-id out-point index held
Spore, did:ckb, `.bit Cell` and `.cell` ids under one kind, so a did:ckb item and a `.bit Cell`
of one id answered 500 on their detail, versions, evidence, the `.bit Cell` list and their
holders' identity cells, listed each other's transactions as activities, and their collection
feeds answered 500 for a transaction that created one beside the other; each identity standard
now has its own kind there and every read by id names it. Two outputs of one id in one
transaction, both under a binary's data-hash pair, are written alike by both paths (each output
decided against the item as the transaction found it). Still open for the later round: whether
such a `.bit Cell`, `.bit` AccountCell or `.cell` name under a data-hash pair is the protocol's
item at all, and the "already consumed" stops that hang on it.)
(Lane "protocol drift", S, store layout 15: that later round. A contract's rule is no invariant of
ours where its binary can change: the m-NFT issuer, did:ckb, the `.bit Cell` and the `.bit`
AccountCell are referenced by a Type ID whose code cell's lock is a key's (secp256k1 or multisig,
read on both networks' nodes 2026-12-06), so a second live cell of one of their ids, each spent, is
no stop: both paths consume a row already consumed as they did the m-NFT class's and token's,
changing nothing of the row or of what it counts
(`two_live_cells_of_one_item_each_spent_are_written_alike_by_both_sync_paths`). Spore and Cluster
keep "already consumed" and now stop both paths alike on one id of the two standards, either way
round (`a_spore_and_a_cluster_of_one_id_stop_every_sync_path_alike`; the bulk sync stopped alone,
the live path wrote the Spore over the Cluster): their binaries are referenced by data1, and their
source makes each id the Type ID of its own creation, so only a store contradicting itself reaches
them. A `.cell` expiry that goes down is the action `dotcell:expiry_decrease`, no stop
(`a_dotcell_expiry_that_goes_down_is_recorded_as_what_changed_on_both_sync_paths`). Still open, as
lane S's STOP the owner kept: a `.cell` name with two live cells ("dotcell identity already
consumed", "consumed twice", "created twice": the live path's consumed name is the row's state, the
bulk sync's the cell's own, so the two paths part before any second consume). An identity
re-created by the transaction that spends its second live cell after the first was consumed
stopped every way ("identity action missing prior owner"); since round 2 (R7) it is a Mint by the
row view on all of them, a consume of a row already consumed recording no consumed state
(`an_identity_re_created_by_the_spend_of_its_second_live_cell_is_a_mint_on_both_sync_paths`). The
live path's one-batch skip of a `.bit` consume (`should_consume_dotbit_account`, "if a later
output re-creates the same account within the same batch") never skipped: its map was filled as
each transaction's outputs were inserted, after that transaction's consumes, so a consume never saw
a later creation (`the_live_dotbit_consume_is_never_skipped_whatever_the_order_in_a_batch`); round 3
removed it.)
The two `.cell` regressions above are re-pinned as
`dotcell_name_the_live_read_cannot_read_is_an_ordinary_cell` and
`a_dotcell_name_neither_path_can_read_is_an_ordinary_cell`; the `BatchFailureTracker` and its
tests stand.

**Files**: `crates/indexer/src/sync/{batch,pipeline}.rs`, `crates/indexer/src/parser/dotcell.rs`

---

### STATS-011: Bulk and live disagreed on which cells make up a token's capacity history

**Date**: 2026-09-24

**Symptom**: On a bulk-built index, verify's `entity_capacity_history_matches_chain` reported a
proven Fail for any token that ever had an owner-mode or other short-data sUDT/xUDT cell (data too
short for a u128 amount): the daily cumulative did not equal the token's live capacity. A
live-built index and verify's independent oracle both included those cells.

**Root Cause**: The bulk token reducer entered `TOKEN_DAILY` only through `TokenCellView`, whose
`let Some(amount) = udt_amount else { return Ok(None) }` skipped amount-less cells, while live
`accumulate_daily!` ran for every UDT-typed cell. A facet gate ("has an amount") doubled as the
membership gate on one path only, so the bulk index did not close on itself.

**Fix**: `fix/review-a` 65ca224f (plan R3): a cell belongs to a token's capacity history when its
type script is that sUDT/xUDT instance, whatever its data holds. Live uses the one predicate
`pipeline::token_daily_member`; bulk `TokenOwner` keeps per-type-hash daily deltas for every
Sudt/Xudt-tagged cell. Holders, supply, transfer counts and `TOKEN_HOURLY` still need an amount on
both paths. The verify oracle is unchanged — it was right. `docs/TESTING.md` states the rule
(`fix/review-be` b29966f2). Re-sync required.

**Why the tests missed it**: no bulk/live parity fixture contained a short-data UDT cell, though
the writer's own comments said testnet has them. Regressions:
`token_owner_counts_capacity_of_udt_cells_without_amount` and
`owner_mode_udt_cells_count_in_token_daily_on_both_paths` (`CF_TOKENS` and `CF_STATS_TOKEN`
byte-identical, daily cumulative equal to the live cells).

**Lesson**: When an independent check fails against an index, find which path wrote the index
before touching the check.

**Files**: `crates/indexer/src/sync/bulk_build/owners/token.rs`,
`crates/indexer/src/sync/pipeline.rs`

---

### API-017: Six hand-copied sentinel tables, and `.cell` missing from three

**Date**: 2026-09-24

**Symptom**: `GET /assets/identities/dotcell/activities` was always `200 []` while the detail
reported activities; the `.cell` collection page's capacity chart failed (400 on the `dotcell`
alias, 404 on the hex sentinel); a `.cell` collection search hit linked to `/objects/{sentinel}`.
The same surfaces worked for `.bit` and did:ckb.

**Root Cause**: The sentinel ↔ standard mapping was retyped by hand in six places, and three —
`is_identity_sentinel`, the `decode_object_collection_id` aliases and
`search.rs::object_collection_href` — lacked `.cell`. The shared collection readers therefore took
the object-CF branch, while both indexer paths write `.cell`'s feed to
`identity_collection_activities`.

**Fix**: `fix/review-d` f1f7defb. One table in `ckbadger_store::types` (`identity_sentinel_for`,
`identity_sentinel_standard`, `identity_aliases`/`identity_alias`, `identity_route_slug`,
`identity_display_name`), each column an exhaustive `match`, so a fifth standard does not compile
until every column has its value; all six sites delegate. The undocumented bare `cell` alias is
gone. Identity item deltas now carry their standard (`fix/review-a` 06f2784f, `fix/review-d`
7838797c), so feed links no longer 404 into the mNFT route.

**Why the tests missed it**: the `.bit` and did:ckb feeds and charts were tested; nothing hit the
`.cell` collection feed or chart. One existing unit test had even frozen a stale copy —
a `.bit Cell` hit linking to `/identities/0xfeed`, from a frontend route that had since moved.

**Lesson**: A mapping written out N times is N definitions, and a new variant updates the ones
someone remembers. Keep the table beside the enum and make every column exhaustive.

**Files**: `crates/ckbadger-store/src/types.rs`, `crates/api/src/routes/{assets,identities,search}.rs`,
`crates/api/src/utils/assets.rs`

---

### API-018: A hex lock hash served as an address

**Date**: 2026-09-24

**Symptom**: An activity participant whose lock script the store did not know got its hex lock
hash in `address` — a fabricated address — and store read errors on that path were swallowed.
The `.cell` party resolver instead answered 500 on a store error but `null` on an unencodable
script: three lock → address resolvers, three error semantics.

**Root Cause**: `resolve_lock_hash_address` fell back to the lock hash on `None` and
`.ok().flatten()`-ed errors; the `.cell` resolvers `.ok()`-ed the encoding.

**Fix**: `fix/review-d` 3e5e6bee. `utils::address::{encode_lock_address, resolve_lock_address}`
is the only path: a store error is a 500; a lock the chain view never saw is `address: null` with
`lockHash` kept; a stored script that cannot be encoded is corruption, an error naming the lock.
A pool row resolves first from its own transaction's cells — outputs and spent inputs
(`fix/review-c` 9eee4839 records the inputs' locks, 903f8085 on the integration branch makes
the resolver ask for them); the frontend renders a lock party without an address by its lock hash
(`fix/review-f` b09ec52b).

**Why the tests missed it**: `test_address_activities_include_named_participation_with_zero_ckb_delta`
asserted the other party's `address` is a string without seeding its `lock_scripts` row; it
passed only through the fabricated fallback.

**Lesson**: As in API-011, a field named `address` is derived from a lock script or it is null. A
fallback that fills it with another value of the right type lets fixtures that forgot the data
pass.

**Files**: `crates/api/src/utils/address.rs`, `crates/api/src/routes/{activities,identities}.rs`

---

### API-019: An `assert!` inside a request handler, one more time

**Date**: 2026-09-24 (latent; corrupt-row trigger)

**Symptom**: A malformed `.cell` holder row in `stats_identity` reached
`keys::decode_identity_owner20`, whose `assert!` runs inside the holders handler. The release
profile is `panic = "abort"` with no catch-panic layer, so one corrupt row would take the whole
API process — every endpoint, every client — down until the supervisor restarted it.

**Root Cause**: The API-010 class, fourth round: an internal-invariant assert in a key decoder is
correct; calling that decoder on data a handler read, with no fallible variant, is not.

**Fix**: `fix/review-d` 6872f5d2. `try_decode_identity_owner20` returns an error (the asserting
decoder delegates to it and keeps its `should_panic` test); the handler answers 500 naming the
collection and the segment.

**Why the tests missed it**: tests unwind on panic, and none seeded a malformed row. Regression:
`dotcell_malformed_holder_row_is_a_500_not_an_abort` — the test process surviving is the proof.

**Lesson**: With `panic = "abort"`, every assert reachable from stored or requested data is a
remote kill switch. Decoders that handlers call need a fallible twin, and the sweep for this class
has to be structural — asserting decoders called from `routes/` — not from memory.

**Files**: `crates/ckbadger-store/src/keys.rs`, `crates/api/src/routes/identities.rs`

---

### PROTO-014: An item whose successor the read cannot read was recorded as gone

**Date**: 2026-12-05

**Symptom**: Testnet block 23,206,788, tx `0x13a8b53a…e671`: an `edit_records` rewrote the `.cell`
name `up1127consent` from data layout 3 into layout 4, which the read does not know. Both sync
paths recorded the name as recycled: a `dotcell:recycle` action, the identity row not live, its
owner index row deleted, the collection's live count and the owner's count each one lower, `-1`
for the owner in the transaction's activity row, a Recycle in the `.cell` collection feed and the
name's day debited. The chain said none of that: the name was still held, by the same owner, in a
cell the indexer could not read. Every later change of it was invisible.

**Root cause**: Re-sync round C made a cell its protocol's read refuses an ordinary cell (right:
a shape the chain can carry never stops a sync), but stopped one step short. The spend side kept
treating "the consumed item has no readable successor" as "the item is gone", so an unreadable
successor was written as a burn or recycle at every decision point: the collection rows
(`object_activity_acc`, `IdentityTxItems`), the item rows (each `consume_*`), the activity
builder's `-1`, the item dailies, and the `.cell` classifier (`(Some(previous), None)` was always
`Recycle`). An audit found the same pattern for every item protocol but did:ckb, whose read looks
at the type args alone.

**Fix** (store layout 15): a consumed item whose cell's type script is the type script of an
output the read refused in the same transaction, and that has no readable output of the same item
there, is FROZEN, not consumed (`protocol_cell::freezes`, the one rule both sync paths and the
classifier ask): its row keeps its last readable state and gets an unread mark (the freezing
transaction's block and position, and the frozen cell's capacity and occupied capacity), its
collection aggregate counts it in `unread_count`, and nothing else about it moves (no Burn or
Recycle, no `-1`, no daily debit, no owner index or count change). The cell itself is an ordinary
consumed cell. The `.cell` classifier records the name as `dotcell:unread` (collection action
Update), a word the contract does not use and not a chain event of the protocol. The
unreadable-protocol marker now carries the protocol and the reason (protocol code, reason code,
detail; the `.cell` layout byte for this case) and the DAS root AccountCell has its own kind, so
the unreadable cells are listed by one prefix walk.

The way back is part of the same fix. A transaction that creates a readable cell of a frozen item
reads it again as a LATE CONSUME: the ordinary consume of the frozen state, from the item's row and
its mark alone (the dailies debited by the frozen cell's capacities, never the unreadable cell's),
then the ordinary insert, the mark cleared and `unread_count` back. When the transaction consumes
a cell the read refused under the item's type script
(`protocol_cell::reads_back_with_consumed_side`), the frozen state is also its consumed side in
the activity, the feeds and the item's action: what the same two cells would have made had the
unreadable one been readable and unchanged, an update or a transfer, never a Mint or Register.
Without one, the activity records what the transaction's own cells show. Testnet's `.cell` names
carry a high bit on their first byte after an owner's edit and lose it at the next renew or relink
(observed 2026-12-05), so a read that knows one form and not the other sees a name go unreadable
and come back within hours:
without the way back, its next readable cell was inserted over the still-live frozen row, the
dailies never debited and `unread_count` never brought back. The bulk sync's sequencer keeps
each frozen item's state from its freeze for the consumed side, and ends that record at the
item's next readable creation, with or without an unreadable input, where the object reducer
clears the row's mark: a record that outlived a re-read with no unreadable input once stopped the
bulk sync at a later registration of the item beside another unreadable cell, which the live
path wrote as a registration. A transaction that also consumes a readable cell of the frozen item
(two live cells of one item, which only the contract forbids) takes no consumed side from the
frozen state: one rule, asked by both paths over their consume pass's facts (the live path had
asked the row after the consume, and read the frozen state back a second time).

**Why the tests missed it**: Round C's tests put an unreadable cell BESIDE a readable item (the
item's rows had to be those of the item alone), never AFTER one under the same type script, and
every real `.cell` fixture was layout 3. The new tests drive the real transaction through both
paths (`sync::unread_tests`) and, for each item protocol, an item followed by an unreadable
successor on the three ways (`rollback_property`
`an_indexed_item_whose_successor_is_unreadable_is_never_recorded_as_gone`); for the way back, the
real next transaction of the name with its output read again (`sync::unread_tests`
`the_real_way_back_of_up1127consent_is_an_edit_not_a_register`) and, for each item protocol,
the re-read compared with the same cells as if the unreadable one were readable
(`a_reread_item_is_an_update_not_a_mint`), with its rollback, a re-read beside a freeze, two
re-reads, a re-freeze, a re-read with no unreadable input, the same item registered again later
beside an unreadable cell
(`a_freeze_record_ends_where_its_item_is_read_again_with_no_unreadable_input`) and the frozen
holder taken from the row.

**Later (lane "protocol drift", V, the same store layout)**: the read knows data layouts 3 and 4,
with and without the first byte's high bit (first bytes 0x03, 0x04, 0x83, 0x84; any other first
byte is still an ordinary cell, that byte the marker's detail), so testnet's names no longer
freeze: the incident is an `edit_records` whose changes name the layout, its owner unchanged (a
layout 3 owner is the first 20 bytes of the layout 4 one, and `ParticipantId::is_same_party`
says so), and `v3-first-name`'s 0x83 then 0x03 are an edit and a renew. The freeze and the way
back stand for every first byte the read does not know: their real-transaction tests change
T10's output's first byte to 0x05 (`sync::unread_tests`), and the real bytes are asserted as the
read reads them (`sync::dotcell_real_shapes`). A store whose names froze under the read that knew
layout 3 alone is not a way-back case: store layout 15 is a re-sync from genesis, and a store
synced with this read never froze them.

## Category: Tx-Pool Mirror

### POOL-001: `data2` mapped to 3, and a unit test enshrined it

**Date**: 2026-09-24

**Symptom**: Every pool transaction whose lock or type used `hash_type: data2` hashed to a script
hash no address has: the payee's page showed nothing pending, and `/transactions/{hash}/detail`
for it answered 500 on `hash_type_to_str(3)`. Pool and chain disagreed until the transaction
committed.

**Root Cause**: `pool/source.rs::parse_hash_type` kept its own label → byte table with
`"data2" => 3`. The wire value is 4 (the byte is a bit field: type flag + VM version), as in the
four other tables the workspace already had.

**Fix**: `fix/review-c` 9ec79c62. `ckbadger_common::hash_type` is the one table
(`hash_type_from_label`, `hash_type_label`), tested against ckb-types / ckb-jsonrpc-types as an
independent oracle; the pool parser, the indexer's `parse_hash_type`, `hash_type_to_str`,
`routes/cells.rs` and `utils/script_resolution.rs` delegate to it. 45ac2b42 (integration branch)
moved the last four copies onto it — `script_to_address`, the address parser's byte allow-list,
the verify export's `hash_type_name`, and `ckb-store-reader`'s `convert_script`, whose silent
`_ => "data"` default turned an unknown byte into a script hashing to something else.

**Why the tests missed it**: the pool unit test asserted `parse_hash_type("data2") == 3` — the
wrong constant written down as the expectation, so the test's oracle was the code under test. It
now asserts 4. Regressions: `data2_is_four_not_three`, `hash_type_table_round_trips_every_label`,
`pending_tx_with_data2_lock_is_attributed_to_its_address` (a real mirror round, then the address
feed and `/tx`).

**Lesson**: A lookup table's test needs an oracle its author did not write — here the upstream
crate's own enum. And a fifth copy of a table is how a fifth value appears.

**Files**: `crates/common/src/hash_type.rs`, `crates/api/src/pool/source.rs`

---

### POOL-002: The committed-but-unindexed `/tx` branch only worked against the mock

**Date**: 2026-09-24

**Symptom**: `/transactions/{hash}/detail` for a transaction the node had committed but this
process had not indexed yet — seconds in live sync, hours during bulk sync — answered 500
"missing fee from RPC and local computation" for every non-cellbase transaction, and would have
rendered every input with null capacity, lock and address. The tx page, once that was fixed,
threw on the provisional nulls (`committed_awaiting_index` was not treated as provisional).

**Root Cause**: A real node returns `fee: null` for a committed transaction, and resolver v1's
second step was `get_live_cell`, which reports a committed transaction's inputs — spent by
definition — as not live. No input resolved, so no fee could be computed; the mirror record that
already held the resolved outputs was ignored.

**Fix**: `fix/review-c` 559dd4d9, resolver v2 (plan R4): an input is an output of a transaction the
mirror's snapshot holds, otherwise `outputs[index]` of the parent from `get_transaction` — the
node answers for committed and pool transactions alike, and an output is what its creating
transaction says, spent or not. The `get_live_cell` path is deleted; the fee has one source
(POOL-003); an input whose parent the node does not know is a `503 service_unavailable`; a
committed answer always carries its block; the read view is released before the node round trips.
b9bae238 bounds every mirror RPC (15 s), so a black-holed node is reported unhealthy instead of
leaving a stale snapshot "healthy". `fix/review-f` f9e3a58c makes the tx page treat
`committed_awaiting_index` as provisional and keep polling, and b8b2614a (integration branch)
keeps it polling through the transient 503 instead of showing "Failed to load transaction".

**Why the tests missed it**: `test_committed_but_unindexed_transaction_is_served_provisionally`
ran against a fake node that returned what no real node returns: the fixture embedded
`"fee": "0x174"` and `mount_live_cell_rpc` kept the spent input live. It now serves `fee: null`
and the parent only through `get_transaction`, with no live-cell mock. No tx-page test fed
`committed_awaiting_index`.

**Lesson**: A mock must follow the real node's contract for the state under test (committed ⇒
`fee: null`, inputs dead), not the shape that makes the handler succeed. This branch existed for
exactly the state the mock misrepresented.

**Files**: `crates/api/src/pool/{resolve,source,refresh}.rs`, `crates/api/src/routes/transactions.rs`,
`crates/api/tests/api_transactions.rs`, `frontend/app/tx/[hash]/client-page.tsx`

---

### POOL-003: A pending DAO withdrawal's fee understated by its compensation

**Date**: 2026-09-24 (found while fixing POOL-002, beyond the review)

**Symptom**: For an uncommitted Nervos DAO phase-2 withdrawal, the local fee helper returned
`inputs − outputs` whenever that was non-negative, so a withdrawal whose compensation was smaller
than its fee was priced at `fee − compensation`; one whose compensation exceeded the fee got no
local fee at all (the node's pool fee, or a 500 on the committed branch). The builder marked such
transactions `DaoCompensationUnavailable`.

**Root Cause**: Phase-2 compensation needs `AR_deposit` and `AR_withdraw` — two headers — and v1
declared it a non-goal. The helper keyed "cannot compute" on a symptom (outputs exceed inputs)
instead of the cause (a withdraw-request input), and the symptom is absent whenever the fee is
larger than the compensation.

**Fix**: `fix/review-c` 559dd4d9. A spent withdraw-request cell is priced exactly: its capacity and
its own occupied capacity (RFC-0023 counts the request cell's, not the deposit cell's),
`AR_deposit` from `get_header_by_number` of the deposit block named in its data, `AR_withdraw` from
`get_header` of the block that committed the request, through the same
`calculate_dao_compensation_from_ar` live sync uses. The fee is `(Σ inputs + Σ compensation) −
Σ outputs`; a negative result is an invariant error. `DaoCompensationUnavailable` no longer
exists, and a withdrawal against an uncommitted request is an explicit error.

**Why the tests missed it**: `test_compute_tx_fee_from_io_returns_none_for_dao_compensation`
covered only a compensation larger than the fee, and asserted `None`; pending tests always got the
node's own fee, so the helper was never the source. Its replacement,
`test_compute_tx_fee_from_io_adds_dao_compensation_to_inputs`, covers both sides, and
`pending_dao_withdrawal_is_served_with_its_exact_fee` /
`test_dao_withdrawal_completion_is_priced_exactly` check the end-to-end value.

**Lesson**: Branch on the cause, not on a symptom that only sometimes accompanies it.

**Files**: `crates/api/src/pool/resolve.rs`, `crates/api/src/routes/transactions.rs`

---

## Category: Verification Suite

### VERIFY-001: The default run read a paginated envelope as a bare array

**Date**: 2026-09-24

**Symptom**: `ckbadger verify --depth sampling` without `--entity` always ended
`entity_capacity_history_matches_chain` Inconclusive with exit code 2, even when every entity
matched the chain exactly — the check could never go green in its documented default mode.

**Root Cause**: `default_candidates` deserialized `GET /tokens?limit=8` as `Vec<TokenListEntry>`,
but `list_tokens` returns the `CursorPaginatedResponse` envelope, so the directory read failed on
every run and set `candidate_gap`.

**Fix**: `fix/review-be` 989a46eb. It reads `api_checks`' `CursorPage<TokenListEntry>`, one
envelope type shared by both modules.

**Why the tests missed it**: every test in `verify_entity_statistics.rs` supplied a `token:`
selector, so the default path never ran. Regression:
`default_run_reads_the_token_directory_envelope`.

**Lesson**: The documented default invocation is the one most runs take; it needs its own test,
and a verifier should reuse the wire type it reads instead of re-declaring it.

**Files**: `crates/indexer/src/verify/{entity_history,api_checks}.rs`

---

### VERIFY-002: 404 and 500 were one error, so four checks passed on any failure

**Date**: 2026-09-24

**Symptom**: `dotcell_ring_integrity`, `dotcell_id_is_label_hash`, `dotcell_records_hash_parity`
and `dotcell_owner_index_consistency` reported Pass with `items_checked = 0` when the API refused
the connection, answered 500, timed out or drifted in schema — exactly the failures verify exists
to catch.

**Root Cause**: `api_get` bailed one flat error for every non-2xx status and every decode error,
and `dotcell_live_items` read any error as "no .cell collection on this network" and passed.
`CheckResult::not_applicable` existed for the real 404 case and was never used there.

**Fix**: `fix/review-be` f48bf9be. `api_get_or_not_found` maps HTTP 404 — and only 404 — to
`Ok(None)`, which becomes `not_applicable("… returned 404: no .cell deployment on this network")`;
everything else is an Error. 90bcd9e6 also makes the two `--sample-count` readers declare
`requires_sampling()` (at 0 they passed over an empty selection) and pages the owner-index check
through an owner's whole name list instead of comparing one 100-row page to its count.

**Why the tests missed it**: the four checks never ran against a failing API. Regressions:
`dotcell_checks_are_not_applicable_on_a_404_collection`, `dotcell_checks_error_on_a_500_collection`,
`api_get_or_not_found_maps_only_a_404_to_none`, `sample_count_readers_refuse_a_zero_sample`,
`dotcell_owner_index_pages_through_an_owners_names`.

**Lesson**: "Not applicable" has to be proven, never inferred from a failure. A check whose error
path is green is not checking anything.

**Files**: `crates/indexer/src/verify/{checks,api_checks}.rs`

---

### VERIFY-003: Selectors the run could not verify were silently dropped

**Date**: 2026-09-24

**Symptom**: `--entity token:0xA --entity spore:0xB` ended Pass with exit 0 and a manifest listing
only `0xA`, although `docs/TESTING.md` promised that requesting an uncovered family is
inconclusive. A bare or upper-case `--entity` id matched nothing in the export and ended
Inconclusive for no visible reason.

**Root Cause**: Selectors were partitioned into supported and unsupported, and the unsupported half
was mentioned only when the supported half was empty. Ids were compared verbatim against the
export's `0x`-lowercase form.

**Fix**: `fix/review-be` 1f981f55 — every unsupported selector joins the inconclusive list with
"family not covered by this delivery (token only)", is recorded in `manifest.json`, and the verdict
can no longer be Pass. 90bcd9e6 — `EntitySelector::parse` canonicalizes ids to `0x` + lowercase
and rejects anything that is not whole bytes of hex.

**Why the tests missed it**: tests used all-token or all-unsupported selector lists, never a mix,
and always `0x`-lowercase ids. Regressions:
`token_plus_spore_selectors_end_inconclusive_and_name_the_spore_one`,
`entity_selector_ids_are_canonical_hex`, `a_bare_uppercase_entity_id_selects_the_same_entity`.

**Lesson**: Every input the user gave must come back in the output, verified or explained. A
partition whose second half has no consumer is a silent drop.

**Files**: `crates/indexer/src/verify/entity_history.rs`

---

### VERIFY-004: The owner-name check decoded collection items, and the history budget did not fit mainnet

**Date**: 2026-09-25

**Symptom**: Sampling verification ended with 61 passes, an error in
`dotcell_owner_index_consistency` (`missing field nftId`), and an inconclusive
`entity_capacity_history_matches_chain` after its first token exhausted the 10k RPC budget.

**Root causes**: The owner-name check reused the collection-item response type (`nftId`,
`isLive`), but `/addresses/{addr}/dotcell-names` returns `identityId`, `label`, `name`, and
`expiredAt`. Its mocks repeated the same wrong shape. The history check's initial run-wide
budgets (200k records / 10k RPC requests) had never been calibrated against the full default
mainnet selection; even the first incident token needed more than 10k requests.

**Fix**: Decode owner names with their endpoint's own required identity field. Correct both
single-name and multi-page fixtures and retain errors for malformed rows and failures for count
mismatches. Raise the default history allowance to 2M records / 1M RPC requests, keeping the
600-second limit, the same eight candidates, exhaustive exact comparisons, and inconclusive
status on exhaustion. No store write path changes; no re-sync required.

**Validation**: The corrected owner-name pagination fixture reproduced the exact decode error
before the fix. A 5,001-block history reproduced the default RPC exhaustion. The unchanged
chain oracle, rerun on mainnet at anchor 20,553,546 with explicit larger limits, verified all
eight entities with zero differences: 1,418,527 records, 566,896 RPC requests, 267 seconds.
A budget regression preserves coverage of those measured totals.

**Lesson**: Mock each endpoint's actual wire contract, and measure exhaustive verification
against its documented default selection before calling a budget sufficient.

**Files**: `crates/indexer/src/verify/{api_checks,entity_history}.rs`,
`crates/indexer/tests/verify_entity_statistics.rs`, `docs/TESTING.md`

---

### VERIFY-005: Object checks required a token-only field and confused supply with transfers

**Date**: 2026-10-27

**Symptom**: Mainnet verification reported 60 passes, two errors and two inconclusive checks.
Both `object_asset_collection_consistency` and `asset_top_holders_address_consistency` failed
while decoding the object list: `missing field transfersCount`. They reached no data comparison.

**Root cause**: The object API correctly stopped exposing `transfersCount` as a collection-size
alias. It returns historical item count as the decimal string `totalSupply`, current item count
as `liveCount`, and activity count as `activitiesCount`. Verify's shared list projection still
required `transfersCount`, and its collection check compared that transfer field with detail
`totalCount`. No producer-consumer contract regression exercised these checks, so the stale
verifier projection escaped validation. The holder check also
returned success when zero holder rows were sampled, even when it had already recorded a
collection/list/holder-total mismatch.

**Fix**: The object check requires the actual collection count fields and compares exact
`totalSupply` with detail `totalCount`, `liveCount` with detail `liveCount`, and items total with
detail `totalCount`. The holder projection contains only the fields that its check consumes.
Missing or malformed required count fields remain errors, count mismatches remain failures, and
zero holder rows no longer discard existing findings. The object filter is checked as object-only;
identity collections retain their separate checks.

**Validation**: Regressions distinguish total, live and activity counts, reject malformed/missing
counts and inconsistent totals, and exercise the zero-holder mismatch. A separate API integration
test serves the real router and runs the public verifier checks against a fully burned mNFT
collection, so producer and consumer no longer rely solely on copies of the same mock schema.
At fix `b00c1944`, integrated validation passed 209 verifier tests, 16 entity-history tests,
62 asset API tests and the 2-test real-router target (289 total), plus formatting, workspace
check, strict all-target Clippy and a debug CLI build. A live mainnet rerun
`20261027T054127Z-a3a5eb12` then passed both affected checks: 9 sampled collections and 200 holder
addresses. Logs and gate metadata are retained under `.worktrees/verify-contract-fix-results/`.

**Separate source issue**: The two inconclusive chain checks used an operator declaration naming
CKB 0.209 while the running node answered 0.210. The existing index directory, matching mainnet
genesis and unfiltered configuration were checked; only the declaration's runtime versions were
updated, preserving its original operator history provenance. DAO verification then passed for
all 22,364 live cells at block 20,846,321. The capacity-history check remained correctly
inconclusive because its independent chain-time prefix needs at least 20,846,322 header RPCs and
the default run had 999,996 requests remaining. Source qualification and budget checks were not
weakened; this is not evidence of an aggregate mismatch.
That source-check rerun is `20261027T052646Z-0329c695`. Both runs were selected checks, not a new
complete 64-check verification; the capacity-history check still requires an explicitly larger
RPC/time budget to complete.

**Re-sync required**: No. The fix changes verifier reads and assertions, with no domain,
append-only or network write-path changes. The runtime declaration is local configuration;
no service restart or database rebuild is needed for that update.

**Files**: `crates/indexer/src/verify/api_checks.rs`,
`crates/api/tests/api_verify_asset_contract.rs`, `docs/TESTING.md`

---

### VERIFY-006: Entity verification required an unrelated full-chain header replay

**Date**: 2026-10-27

**Symptom**: Mainnet verification completed 63 checks but left entity capacity
history inconclusive before comparing any entity. At anchor 20,846,536, the
clock oracle required 20,846,537 header RPCs with only 999,996 requests remaining.

**Root cause**: One runtime check combined two different obligations: independently
reconstruct every historical calendar boundary, and verify selected entities'
capacity histories. The first obligation imposed a genesis-to-tip scan even for
an entity with only a few cells. Fetching headers faster retained that workload.
Fetching only entity-touch headers would instead be incorrect: a quiet block can
advance the monotone clock across midnight before a later entity event's raw
timestamp moves backward.

**Fix**: With the verification scope explicitly agreed, split algorithm testing
from runtime data comparison. Production clock rules have small complete-window
fixtures through bulk/live writers, including quiet blocks, backward timestamps,
batch boundaries and rollback/replay. The renamed runtime check,
`entity_capacity_history_matches_recorded_calendar`, still enumerates every
selected entity's chain record and prevout and compares exact daily deltas,
prefix totals and independently derived live-cell totals. Its date mapping is
explicitly the indexed calendar, exported as contiguous block intervals under
the same read pin as the entity rows. The API locates date boundaries by binary
search, and the verifier requests no header prefix. The manifest preserves that
mapping with `calendarIndependentlyVerified: false`; a shared calendar/date error
is outside this runtime check's independent guarantee. Missing or malformed
calendar evidence cannot silently switch to another calculation path.

**Validation**: Regressions cover a high anchor with a small RPC budget, no header
requests, required calendar evidence, exact one-shannon and offsetting daily
errors, final anchor changes and honest reporting of a shared date error. A real
API-to-verifier test exercises the wire contract using independent node cell
fixtures. Clock fixtures also assert append-only payloads remain unchanged by
rollback/replay. Detailed gate logs are retained in
`.worktrees/recorded-calendar-results/` and `.worktrees/clock-fixture-results/`.

At implementation commit `625e0476`, 282 relevant tests, workspace check, strict
all-target Clippy and normal commit hooks passed. Mainnet selected-check run
`20261027T073216Z-bc0ff6c4` then passed at anchor 20,847,084 with the default
eight entities, 1,379,939 records, 334,086 RPC requests and zero differences in
188.3 s. All entity coverage entries are complete; the saved 2,538 calendar
intervals explicitly remain non-independent. The other 63 checks were not
selected, so the overall report correctly retains `scopeComplete: false`.
The temporary API used separate read-only secondary directories and was stopped
afterward; the existing services and release binary were left in place.

**Re-sync required**: No. This changes read-only verification and tests; there is
no changed write path in the domain, append-only or network store. API and verifier
must both use the new build to exchange the required calendar evidence.

---

### VERIFY-007: A cached list row compared with a live detail, one block apart

**Date**: 2026-11-15

**Symptom**: Mainnet run `20261115T023435Z-c99ffc6a`: 71 pass, 1 fail.
`asset_top_holders_address_consistency` reported, for USDC (`0x797bfd0b…`),
`detail holdersCount=865 != list holdersCount=864`. Read nine hours later, both said 865.

**Root Cause**: The two sides are one calculation (`aggregate_token_holder_stats`) read at two
blocks. `/assets` answers from the snapshot `refresh_assets_cache_loop` rebuilds when the tip
moves and then rests 30 s; `/tokens/{id}` scans the store in the view of its request. Transaction
`0x16329de1…` in block 21016902 (02:34:55 UTC) paid USDC to a lock that had never held it; the
check read the token 41.8 s into the run, about 22 s after that block, while the list still
served the snapshot built before it. Nothing in the list said which block it was a list of, so
the check could not tell a snapshot one block behind from a wrong count, and compared them
anyway. It had passed for as long as no top asset's holder count moved in the half minute before
it was read. Measured on mainnet, the snapshot stood behind the API's own view in 19 of 56
samples (34 %), by up to three blocks.

**Fix**: The list says what it read: `/assets` returns `anchor`, the tip block its snapshot was
built at (`null` when the tip moved under the build, since its rows then span more than one
block). The build pins no read view; it reads the tip before its first row and after its last,
and a view only advances while a block's rows commit with its tip, so an unchanged tip means
every row was read at it. `object_asset_collection_consistency` and
`asset_top_holders_address_consistency` classify a count difference by the block it was read at
(`CountSettlement`): the asset is re-read until a reading agrees — the first one compared two
blocks, and the result line says so — or until the list `anchor` equals the API's view
(`/assets/summary` `anchor`) before and after the live reads, where a difference is the index's
and fails with the block named. A difference never read at one block within 100 s is
inconclusive, never a pass. A list without the `anchor` key is an error.

**Validation**: The verifier regression reproduces the mainnet message exactly (red: `Fail`,
`detail holdersCount=865 != list holdersCount=864`), and its counterparts hold the other three
outcomes: a difference at one block fails, one never read at one block or against an unanchored
snapshot is inconclusive, a list without the key errors. Against the real router,
`asset_contract_real_api_list_snapshot_behind_the_tip_is_not_a_mismatch` serves a snapshot one
block behind the store and passes once the API rebuilds it, and
`asset_contract_real_api_mismatch_at_the_snapshot_block_is_a_failure` changes the store under an
unchanged tip and fails with `every read at block 2`. API: 761 unit, 35 pipeline and 832
integration tests; indexer: 2,114 unit (247 of them the verifier's) and 210 integration tests;
frontend 434 files / 4,263 tests; workspace check and all-target Clippy with warnings denied.
On mainnet, a temporary API of the fixed build (its own secondary directories, port 8191; the
running services and their binary untouched) passed both checks in 86 of 86 back-to-back runs,
and the fast and sampling tiers in full (`20261115T123533Z-93c1d75e`: 47 pass, the explorer
comparisons not selected). A 25-minute watch of that API (456 polls) saw no top token's list and
detail differ, so on live data the re-read path itself was not taken; the tests above are its
evidence. That loop is also what found API-023: the same check failing for a second,
independent reason.

**Lesson**: Two reads are comparable only at one block, and a check can only know that if every
answer says which block it is of. Run a check that compares endpoints in a loop against live
data before trusting one green run: a comparison that races the tip passes most of the time.

**Re-sync required**: No. API read path, verifier and tests only; no write path in the domain,
append-only or network store changed. The API and the verifier must run the same build: the
verifier refuses an `/assets` page without `anchor`.

**Files**: `crates/indexer/src/verify/api_checks.rs`, `crates/api/src/warmup.rs`,
`crates/api/src/routes/assets.rs`, `crates/api/src/lib.rs`,
`crates/api/tests/{api_assets,api_verify_asset_contract}.rs`, `frontend/lib/api.ts`,
`docs/{API,TESTING}.md`

---

## Category: Statistics & Charts

### STATS-012: The daily hash-rate chart served H/ms under an H/s label

**Date**: 2026-10-24

**Symptom**: `/charts/hash-rate` gave `91751013574721` for 2026-10-23 — 91.8 T — while
`/statistics/network` reported 93.91 PH/s and the tip difficulty (850 P) over the ~8.4 s block
time is ~100 PH/s. Every point of the chart was 1000× low; the homepage and `/charts` pages
labelled it "Hash Rate (H/s)".

**Root Cause**: `calculate_daily_hash_rate` (`crates/api/src/routes/statistics.rs`) returned
`difficulty_sum / block_time_sum_ms` — hashes per millisecond, the official explorer's API unit
for `avg_hash_rate` (9.18e13 for the same day). The unit was chosen deliberately in March 2026
("match CKB explorer convention") so verify's X3 could compare raw numbers; the 07-28 audit
moved `/statistics/network` to true H/s and left the chart behind, so the two hash rates on one
page differed by 1000×. A unit test named `..._uses_milliseconds` enshrined the H/ms value.

**Fix**: divide the day's work by its mined span in seconds — the same form as the window
estimator `estimate_hash_rate_from_window`. Verify's X3 now converts the explorer's H/ms with a
named constant before comparing, and reports an unparseable value instead of reading it as 0.
No consumer compensated for the old unit: the frontend charts plot the value as H/s.

**Why the tests missed it**: the unit tests pinned H/ms (`100 H/ms`, `73_466_099_633.87`), and X3
compared like with like on the explorer's unit, so every check agreed with the wrong label.
Regressions: `test_calculate_daily_hash_rate_is_hashes_per_second`,
`hash_rate_check_compares_our_h_per_s_with_explorer_h_per_ms`.

**Lesson**: Matching an external system's numbers is not the same as matching its unit. Convert
at the comparison boundary (verify), never in the served value, and pin the unit in the test
name.

**Files**: `crates/api/src/routes/statistics.rs`, `crates/api/tests/api_statistics.rs`,
`crates/indexer/src/verify/explorer.rs`

---

### STATS-013: Three definitions of "today", and three daily charts with none

**Date**: 2026-10-24

**Symptom**: On 2026-10-24 `/charts/average-block-time`, `/dao/charts/total-deposit` and
`/stats/daily-activities` all ended with a point for 2026-10-24 — the partial current day — while
`/charts/hash-rate` stopped at 10-23. The homepage's daily-change bars (DAO deposits, activity)
therefore ended on a partial day, against the CLAUDE.md rule and STATS-003.

**Root Cause**: Each daily handler decided for itself which day was incomplete. Hash rate,
difficulty and uncle rate dropped the maximum row date of their own series; knowledge size and its
composition chart dropped the wall-clock UTC+8 date (`current_ckb_date_key`); the inflation chart
dropped the sync-tip block's date; and average block time, total deposit and daily activities
dropped nothing. The wall-clock rule was wrong on its own terms too: an indexer that lags the
chain (catching up after a restart) still has the tip block's day only partly indexed after
midnight, and that day was charted as complete.

**Fix** (ab5932e4, superseded by STATS-014): one API helper, `utils/stats_day.rs`, that took the
UTC+8 `block_date` of the indexed tip block as the in-progress day, treated every earlier day as
complete, and treated a row dated after the tip day as corruption. The nine handlers named above
used it and `current_ckb_date_key` was deleted. The commit and this entry first said "every daily
chart"; that was not true — transaction-count, cell-count, capacity-turnover-ratio and three DAO
charts still had no rule (STATS-014). The tip-day rule itself was also wrong: see STATS-014.

**Why the tests missed it**: no fixture seeded a tip block next to its daily rows, so "the last row
is today" was the only shape any test knew, and the three violators had no test that put a tip day
in the data at all. Regressions: `test_average_block_time_chart_excludes_the_in_progress_tip_day`,
`test_total_deposit_chart_excludes_the_in_progress_tip_day`,
`test_daily_activities_exclude_the_in_progress_tip_day`,
`test_knowledge_size_chart_excludes_a_lagging_tip_day`,
`test_knowledge_composition_chart_excludes_a_lagging_tip_day`.

**Lesson**: A rule every chart must follow needs one function every chart calls; copies drift
into different rules, and an endpoint written later copies none of them. "Complete" is a fact
about the indexed chain, not the clock.

**Files**: `crates/api/src/utils/stats_day.rs` (now `stats_bucket.rs`),
`crates/api/src/routes/{statistics,dao}.rs`, `crates/api/tests/{api_charts,api_dao,api_statistics}.rs`,
`crates/api/tests/common/mod.rs`

---

### STATS-014: A legal backward timestamp served as corruption, and two definitions of "complete"

**Date**: 2026-10-24

**Symptom**: Found in review, not yet seen live. Take a tip block dated 23:59:58 (UTC+8) on day D
whose parent is dated 00:00:02 on D+1. Every daily chart and `/statistics/tx-stats` would answer
500 ("a row … after the indexed tip block's day … no block can be dated after the tip") until a
later-dated block arrived. A reviewer scanned ~900k mainnet headers and found no backward step, but
the chain allows one. Separately, six daily charts — `/charts/transaction-count`,
`/charts/cell-count`, `/charts/capacity-turnover-ratio`, `/dao/charts/daily-deposit`,
`/daily-depositors` and `/circulation-ratio` — still charted the partial current day, because
STATS-013 never reached them.

**Root Cause**: STATS-013 assumed "the tip is the newest-dated block". CKB only requires a block's
timestamp to exceed the median time of the 37 blocks before it. A block may therefore be dated
before its parent (`reorg_ops.rs` already relied on this for DAO snapshots). The tip-day rule
called that legal state corruption. It also called a day complete too early: a tip at 00:00:30
does not stop the next block from being dated 23:59:59 the day before while the median time is
still before midnight. Meanwhile the bulk indexer already sealed activity buckets on the
median-time watermark (`bulk_build/mod.rs`), so the API and the indexer held two different
definitions of "complete".

**Current status**: Resolved by STATS-017. The median-time completion rule, raw-time day assignment, and open DAO defect described below are historical; current writers, rollback, and API completion all use the persisted monotone chain-time bucket rule. This section records the earlier fix and why it was superseded.

**Fix**: one definition for the API and the bulk sealer, `ckbadger_common::stats_bucket`: a bucket (an hour or a
UTC+8 day) is complete when its end is at or below the median time of the newest 37 indexed blocks
(`median_time_ms`, `is_bucket_complete`).

- The bulk sealer calls it unchanged (44dea317, a move).
- The API reads the window once per request (`utils::stats_bucket::ChainTime`, which fails on a gap
  in the window) and judges every daily handler with it: the nine of STATS-013 plus the six above.
- A row dated after the tip's day is in progress, not an error. Rows in a store without blocks, a
  tip hour or day with no bucket, and malformed keys stay errors.
- `/statistics/tx-stats` drops the positional "the last bucket is in progress" contract: each point
  carries `complete: bool`, because more than one trailing bucket can be in progress.
- The inflation chart's cache is keyed by the last complete day.
- `total-supply` and `secondary-issuance` still include the current day on purpose (verify S16).
- Review B: `/charts/miner-address-distribution` decided its "last 7 complete days" by the wall
  clock; it now ends at `ChainTime::last_complete_day()`.
- Review C: the median time is monotone only along one chain — a rollback lowers it to the fork
  point's, so a complete day can reopen. Daily chart caches (and the 10 s tx-stats cache) were
  keyed by name alone and could keep serving a reopened day as complete for their TTL. They are now
  keyed by the last complete day (tx-stats: the last complete hour), so a reopen or a midnight
  rollover replaces them at once. Regression:
  `test_daily_chart_cache_drops_a_day_that_a_rollback_reopened` (a real `rollback_to_block`).

**Historical defect later resolved by STATS-017 (review B)**: the live DAO daily-snapshot writer (`sync/batch.rs`,
`completed_dao_snapshot_boundaries`) still treats every date in a batch except the newest as
complete. That is correct only while timestamps never step back across midnight, and it is wrong
when one does. Take block N dated D following block N−1 dated D+1:

- **Separate batches:** the batch holding N starts its running totals from the newest stored
  snapshot (D+1), rewrites D's snapshot from D+1's totals plus N's deltas, and N's DAO deltas never
  reach D+1 or any later day. Bulk build sums deltas by date at finalize, so the two paths diverge.
- **Same batch:** D is finalized at block N. N's C/S/U and lifecycle state include block N−1, while
  D's running totals exclude it.

Swapping the predicate for the median-time rule alone would make things worse: a day that
completes in a later batch with no block of its own would keep carried-forward placeholders (the
DAO-026 class). The real decision is what a day's snapshot means when its blocks interleave with
the next day's, applied identically in the live, bulk and rollback-recompute paths, with a re-sync.
That is left for a decision. The comments that claimed "no later block can land on it" now state
the assumption.

**Why the tests missed it**: every fixture had monotonic timestamps and a lone tip header, so "tip
day = newest day" held in all of them; one test even pinned the 500. Regressions:
`test_daily_chart_serves_a_tip_dated_before_its_parent_across_midnight`,
`test_daily_chart_waits_for_the_median_time_to_pass_midnight`,
`test_tx_stats_marks_buckets_complete_by_median_time_across_an_hour`,
`test_tx_stats_marks_buckets_complete_by_median_time_across_midnight`,
`test_average_block_time_chart_treats_a_row_after_the_tip_day_as_in_progress`,
`test_transaction_and_cell_daily_charts_exclude_in_progress_days`,
`test_dao_daily_charts_exclude_in_progress_days`.

**Lesson**: Derive "can this still change?" from the consensus rule that bounds it, not from the
usual order of the data. Before adding a definition, look for one that already exists — here the
indexer had the right one. A claim like "every chart" needs a grep, not memory.

**Files**: `crates/common/src/stats_bucket.rs`, `crates/indexer/src/sync/bulk_build/mod.rs`,
`crates/api/src/utils/stats_bucket.rs`, `crates/api/src/routes/{statistics,dao}.rs`,
`crates/api/tests/{api_charts,api_dao,api_statistics}.rs`, `crates/api/tests/common/mod.rs`

---

### STATS-015: The CKBytes bar counted the DAO cells' occupied capacity twice

**Date**: 2026-10-24

**Symptom**: The homepage bar split circulation into Knowledge, Nervos DAO and Free, but its parts
summed to more than 100%. Measured against the node at block 20,820,367: 22,375 live DAO cells
occupy 2,285,438 CKB. That amount was inside Knowledge and inside the DAO segment, so Free was
understated by the same amount.

**Root Cause**: Knowledge is `U − virtual_occupied`, the occupied capacity of every live cell —
DAO cells included. The DAO segment used `totalDeposited`, the full capacity of phase-0 deposits.
No figure for the DAO cells' free capacity existed, so the frontend subtracted two overlapping
quantities from circulation.

**Fix**: the indexer's tip-scoped DAO aggregate (`DaoLatestStatistics`, domain store, rewritten
on every batch commit, every rollback and at startup) now carries:

- `dao_capacity`: the capacity of every live DAO cell;
- `dao_free_capacity`: Σ(capacity − exact occupied) over those cells, using the request cell's own
  occupied capacity for phase-1 cells.

It is computed in the existing per-commit scan, and a phase-1 entry without its request occupied
capacity is an error. `GET /statistics/ckbytes-allocation` reads `circulating = C − burnt − S`
and `knowledge = U − virtual_occupied` from the C, S and U of the block that aggregate was
computed at, stored in the same row (see the review note below). So `circulating = knowledge + daoFree + free` holds by construction at one block, and a
negative `free` is a 500. Phase-1 cells are in the segment: they remain DAO-typed and locked
until phase 2, and their occupied part is in `U` like any live cell's. `free` also holds the
capacity that is in no cell yet. `C − burnt − S` exceeds the live cells' capacity by the block
rewards not yet paid out: the primary and the miner's secondary issuance of the last 11 blocks,
paid by the cellbase 11 blocks later. It also exceeds it by the transaction fees in flight: fees
are not issuance, but capacity already removed from inputs and not yet paid back to miners by a
cellbase. No re-sync; the indexer's startup refresh writes the new layout.

Review found the first version answered 500 after every reorg until the refresh landed:
rollback deletes the headers above the fork point but keeps the aggregate row (API-006), and the
endpoint read C, S and U from the header of the row's block. The row now stores its block's C, S and
U itself (`tip_total_issuance`, `tip_secondary_pool`, `tip_occupied_capacity`), so the endpoint reads
one row. In that window it serves the pre-rollback split, labelled with the block it describes.
Rewriting the row inside the rollback commit instead was not done: the DAO refresh reads committed
lifecycle state in the indexer, while the rollback is one store-crate `WriteBatch`, so it would mean
recomputing the aggregate from uncommitted writes. Regression:
`test_ckbytes_allocation_answers_right_after_a_rollback` (a real `rollback_to_block`).

**Why the tests missed it**: nothing compared the bar's parts with the whole. Regressions:
`test_refresh_dao_statistics_sums_free_capacity_of_live_dao_cells`,
`test_ckbytes_allocation_partitions_circulation_at_one_block`,
`test_ckbytes_allocation_fails_fast_when_the_parts_exceed_circulation`.

**Lesson**: Before stacking quantities into a bar, write each one as a sum over cells. Two
quantities that both sum over the same cells cannot sit side by side.

**Files**: `crates/ckbadger-store/src/types.rs`, `crates/indexer/src/db/writer/statistics.rs`,
`crates/api/src/routes/statistics.rs`, `crates/api/src/utils/supply.rs`,
`crates/api/tests/api_statistics.rs`

---

### API-020: Exact integers handed to a reader that parses doubles

**Date**: 2026-10-24

**Symptom**: Found in review by the frontend lane, not yet seen in a live value. Activity responses
carried DAO protocol-action `capacity` and `compensation`, and a decoded Fiber commitment lock's
`delayEpoch` and `version`, as JSON numbers. A browser parses every JSON number as an IEEE double,
so any value above 2^53 was rounded before the frontend saw it. That means a DAO cell over
~90,071,992 CKB, or a relative-epoch `since` with its flag bits set (`0xa001000000000006`, which
every real commitment lock carries).

**Root Cause**: Typed response fields carry amounts as strings, but the two free-form JSON values
the API passes through did not:

- `protocolActions[].metadata`, stored by the indexer's detectors;
- `lockCalls[].decoded`, decoded per request.

Fiber and UTXOSwap metadata already wrote amounts as strings. The DAO builder and the commitment
decoder wrote numbers. Rust and serde_json kept them exact, so no Rust test could see the loss.

**Fix**: `utils::exact_json::integers_as_strings`, one function at the response boundary.
`convert_protocol_action` and `convert_lock_call` both call it. Every integer in those two values
leaves as its exact decimal string, whatever its size, so a field's type never depends on its value.
A non-integer number is an error naming its JSON path. Stored metadata is unchanged; no re-sync.
This covers `/addresses/{addr}/activities`, `/activities`, `/activities/latest` and the WebSocket
activity broadcast.

The same value also reached a typed field, which this first fix missed: `FiberChannelResponse.delay_epoch`
(`/fiber/channels`, `/fiber/channels/{id}`, `/addresses/{addr}/fiber/channels`) was a `u64`
JSON number. It is a decimal string now. An audit of the typed responses the homepage reads
(network stats, tx-stats, charts, DAO statistics, CKBytes allocation, daily and 24 h activity
stats, transactions, `/pipeline`) found no other integer that can exceed 2^53. Those responses
carry amounts as strings, and their integers are counts, block numbers, millisecond timestamps,
or sizes and cycles bounded by consensus.

**Why the tests missed it**: the loss happens in the JavaScript parser. Every Rust assertion
compared serde_json numbers, which are exact. One test even pinned `vaultCount: 2` as a number.
Regressions: `test_activity_free_form_json_carries_integers_as_exact_strings` (2^53 + 1 shannons
and a flagged `since`), `test_fiber_channel_delay_epoch_is_an_exact_decimal_string`.

**Lesson**: A JSON contract read by JavaScript has two number types: safe integers and everything
else. Any integer that comes from chain data must be a string, and that should be enforced in one
place at the boundary, not remembered per field.

**Files**: `crates/api/src/utils/exact_json.rs`, `crates/api/src/routes/{activities,fiber}.rs`,
`crates/api/tests/{api_activities,api_fiber}.rs`

---

### API-021: One optional field, two meanings, and an invented zero

**Date**: 2026-10-25

**Symptom**: Found in review. `SporeResponse.ownedCapacity`/`ownedKnowledge` was one
`Option<String>` with two meanings. The spore lists never computed it and always sent null; the
detail always computed it. The frontend could not tell "not computed" from "unknown" and failed
on a null detail.

**Root Cause**: `latest_capacity_from_chart` built the whole capacity-history chart and read its
last point back from strings. It answered `("0", "0")` for an empty history, whatever the spore's
state, and parsed the strings with `.unwrap_or(0)`, so an empty or malformed history became an
owned capacity of zero.

**Fix**: lists serve `SporeResponse` without the two fields. `/spore/objects/{id}` serves
`SporeDetailResponse`, the same fields plus required exact `ownedCapacity` and `ownedKnowledge`
strings. `spore_owned_capacity` sums the daily deltas through `accumulate_owned_capacity`, the
chart's own per-step rule, so no string is parsed.

- A live spore must come out positive.
- A melted spore must come out at exactly 0. A spore created and melted within one UTC+8 day has
  no rows at all, because zero-net day rows are not stored, and that is its exact state.
- Anything else, including a live spore with no history, is a 500 naming the spore.

**Why the tests missed it**: the only detail test used a live spore with history, so neither the
empty case nor the list's null was exercised. Regressions:
`test_spore_lists_omit_owned_capacity_and_the_detail_requires_it`,
`test_live_spore_without_capacity_history_is_an_error`,
`test_melted_spore_without_capacity_history_owns_zero`,
`test_melted_spore_with_a_capacity_remainder_is_an_error`.

**Lesson**: An `Option` in a response must mean one thing. "Not computed on this route" is a
different type, not a null.

**Files**: `crates/api/src/routes/spore.rs`, `crates/api/tests/api_spore.rs`

---

### API-022: Two secondaries caught up in the order their primaries are written

**Date**: 2026-11-12

**Symptom**: Mainnet, 2026-11-11 08:34:26: `GET /transactions?limit=20` answered 500 once; the
page's retry 1.26 s later answered 200. It came while the indexer was writing block 20983950
(08:34:26.33–27.33, commit inside). No reorg. The log held no error message, only the status.

**Root Cause**: The API's refresh round caught up the append-only secondary first and the domain
secondary second, "to match the indexer's own commit order". The indexer commits a batch's cell
payloads to append-only (synced) and then the domain batch that points at them, and it keeps
committing while the round runs: the catch-up window (API-016) keeps readers out, not the
writer. A batch committed between the round's two catch-ups therefore reached the domain view and
not the append-only view, and until the next round (one second) every read of that batch's
outputs failed: `missing canonical output payload 0x…:0`. API-016's docs had called the refresh
order "invisible to readers".

**Fix**: The round advances domain first, then append-only and the CKB node reader, the reverse
of the order their rows are written in. A row in the domain view had its payload committed before
the domain catch-up, so the append-only catch-up after it holds the payload; an append-only view
ahead of domain is harmless (payloads are write-once and read only through a domain row). The
writer's order is unchanged: crash safety needs payloads durable before the domain tip.

**The log**: `ApiError::internal` puts its message in the response body only, and the request
log wrote `completed status=500` at INFO, so the cause had to be inferred from timings. The
request log now sits inside the compression layer and reads a 5xx body: the request's line
carries `error_kind` and `error` (the API error's code and message), at ERROR for every 5xx but 503. Regression: `an_internal_error_logs_its_message_with_the_request`.

**Why the tests missed it**: test stores were single unified primaries, so no test had two
secondaries or a commit landing inside a round. Regression:
`a_block_committed_during_a_catch_up_round_never_serves_rows_without_their_payloads` opens real
primaries and secondaries, lands a commit after each of the round's catch-ups, and serves
`/transactions` (red on the old order with exactly the mainnet error).

**Lesson**: Excluding readers during catch-up does not make catch-up atomic across stores while
a writer is still writing. When readers follow references from store A into store B and the
writer commits B before A, the reader must advance A before B.

**Files**: `crates/api/src/store_readiness.rs`, `crates/api/tests/api_store_readiness.rs`,
`docs/STORE_SCHEMA.md`, `crates/api/src/request_log.rs`, `crates/api/src/lib.rs`,
`crates/api/tests/api_transactions.rs`

---

### API-023: The address detail's memo named the address, not the block

**Date**: 2026-11-15

**Symptom**: Found while validating VERIFY-007 on mainnet: the verifier's
`asset_top_holders_address_consistency`, run back to back against one API, failed 11 of 76 runs
with `transactions endpoint total=2036204 != address transactionsCount=2036203` for one holder
(`0xd1a7459f…`, a lock that transacts every two minutes), always in runs of three to five
consecutive failures — 15 to 25 s — after each of its transactions.

**Root Cause**: `GET /addresses/{addr}` kept its chain view (balance, live cells, transaction
count) for 30 s under `ckbadger:addr:balance:{addr}`: a key that names the address and not the
block the view is of. `/addresses/{addr}/transactions` and `/cells/live` read the store on every
request, and both sides call the same `address_tx_count`. So within 30 s of any earlier request
for the same address — another check of the same run, an open address page — the detail answered
one block behind the totals of its own page, while `docs/API.md` said the count "can never
disagree with the merged transaction list beneath it". One calculation path, two blocks.

**Fix**: The memo's key carries the tip of the request's pinned read view, number and hash
(`CacheKeys::address_balance_at`), the rule `TipMemo` already states: a value computed for one
tip is the answer for that tip only, and a different block at the same height is a miss. Within
one block the detail is still served from the memo; the TTL only bounds how long a retired entry
stays in memory.

**Validation**: `test_address_detail_is_never_served_from_an_earlier_block` (red on the old key:
detail 1, list 2) and `test_address_detail_is_memoized_within_one_block`; the key's shape is
pinned by `test_cache_key_address_balance_at_names_the_tip_block`. On mainnet, with a temporary
API of the fixed build on its own secondary directories, the same back-to-back loop passed 86 of
86 runs in 8 minutes while the holder made further transactions.

**Lesson**: A cached chain value is a statement about a block. Either its key names the block
(a memo) or its response does (an anchor, VERIFY-007); a TTL names neither, and the staleness it
allows is invisible to every reader that also reads the store.

**Re-sync required**: No. Read path only; no write path in the domain, append-only or network
store changed.

**Files**: `crates/api/src/routes/cells.rs`, `crates/api/src/cache/mod.rs`,
`crates/api/tests/api_cells.rs`, `docs/API.md`

---

## Category: NervosDAO

### DAO-032: A completion whose request was written earlier in the same live batch was dropped

**Date**: 2026-10-25 (fix 73a9b930, verify S31 8adf8c5c)

**Symptom**: Three Nervos DAO deposits stayed at phase 1 although the node had spent their
withdraw-request cells in ordinary phase-2 transactions:

| Deposit         | Request block | Completion tx | Completion block | Live batch            |
| --------------- | ------------- | ------------- | ---------------- | --------------------- |
| `0x2048d010…:0` | 20,708,166    | `0x11e7d788…` | 20,709,591       | 20,707,314–20,710,903 |
| `0x795a0f65…:0` | 20,730,592    | `0xe764d894…` | 20,731,017       | 20,730,213–20,735,212 |
| `0x20add078…:0` | 20,801,305    | `0x23a6302f…` | 20,805,024       | 20,800,213–20,805,212 |

`/dao/statistics` counted them: `activeDeposits` 22,378 against 22,375 live DAO cells and
`pendingWithdrawalCapacity` 15,870,540,476,690 shannons (158,705.40 CKB) above the chain, with
their frozen compensation still in `unclaimedCompensation`. The three completion txs were stored
with the parser's `fee = 0` placeholder. The cell layer had seen the spends: the live-cell
summary's DAO class was right (22,374 against the lifecycle's 22,377 at block 20,821,645).

**Root Cause**: The indexer restarted on 2026-10-23 107,968 blocks behind and caught up through
the live path in 24 batches of 2,000–5,000 blocks. A request and its completion never share a
block — the completion header-deps the request block — and that was the only case the live writer
considered (`sync/batch.rs`: "a consumed withdraw-request outpoint always references a request
committed in an earlier batch"). Every DAO input was resolved against committed state only:
`find_consumed_dao_deposits_batch` (twice: lifecycle and daily stats) and
`pre_compute_dao_compensations`. The one same-batch overlay held deposit outpoints, never request
outpoints. A completion spending a request created earlier in the same batch matched nothing and
was skipped without an error, by four consumers at once: the lifecycle row (status stayed 1), the
fee correction (placeholder kept), the activity views (no DAO-withdraw classification or
compensation) and the daily DAO deltas (withdrawal and protocol-capacity decrement missed). The
store's pre-commit overlay justified the same assumption with a false premise ("at least 180
epochs between a withdraw request and its completion" — the lock runs from the deposit; these
three completed 425–3,719 blocks after their requests).

Ruled out: reorgs (the first after the restart was at 20,809,237, after the catch-up ended),
the bulk↔live boundary (bulk ended at 20,552,613), and `dao_by_withdraw_tx` keying (every
completion whose request was committed by an earlier batch — 124 live, 272 bulk-era — was
recorded; every one whose request shared its batch — exactly these three — was lost).

**Fix**: `LiveDaoBatch` (`db/writer/dao.rs`) resolves a live batch's DAO lifecycle once, in chain
order, inputs before outputs, against the committed store shadowed by the batch's own transitions
— the way the bulk reducer resolves against its in-memory state. A DAO-typed input that resolves
to no lifecycle entry is a `PreCommitInvariantError`. The fee correction, activity views, daily
DAO deltas, snapshot overlays and staged rows all read that one resolution; the claimed amount
comes from `dao_frozen_request_compensation` alone. Before every live commit the post-batch
count of status-0/1 entries must equal the live-cell summary's DAO class, so a lost or duplicated
transition stops the batch that would commit it.

**Why the tests missed it**: every live DAO test wrote one block per batch. The class assertion
is "one batch equals the same blocks written one by one":
`test_live_dao_rows_do_not_depend_on_batch_boundaries` compares the DAO CFs, `stats_dao`,
`tx_index` and `tx_actions` byte for byte (red before the fix), beside
`test_live_batch_completes_withdrawal_requested_in_same_batch` (the incident's shape) and
`test_live_batch_refuses_to_commit_over_a_lost_dao_completion` (the invariant on the store the
incident left).

**Detection**: `dao_live_cells_match_node` (verify S31) compares every live DAO cell on the node
with the lifecycle at one block, plus the statistics and live-cell summary. On the incident store
it reports exactly the three requests and both statistics excesses.

**Re-sync required**: Yes. The fix corrects the domain-store write path (`dao_deposits`, its
secondary indexes, `stats_dao`, `tx_index`, `tx_actions`); rows already written stay wrong, and the
new pre-commit invariant refuses to extend a store that carries them. Purge the chain stores and
re-sync from genesis. The append-only store is untouched.

**Lesson**: Batch boundaries are an artefact of how fast the indexer caught up. Any per-block
argument ("these two events cannot share a block") says nothing about a batch, and any lookup
that reads only committed state inside a multi-block batch needs the batch's own writes. Test it
the one way that catches the class: batched equals unbatched.

**Files**: `crates/indexer/src/db/writer/dao.rs`, `crates/indexer/src/sync/batch.rs`,
`crates/ckbadger-store/src/dao_ops.rs`, `crates/indexer/src/verify/dao_cells.rs`

---

### DAO-033: Deposits paired with withdraw requests by a capacity/lock heuristic

**Date**: 2026-10-25 (fix bc52b9a6)

**Symptom**: Latent. Both the live writer and the bulk DAO reducer paired each phase-1 deposit
input with a request output by `(capacity, deposit block)`, preferring a matching lock, and
carried a "known limitation" comment. Two same-block, same-capacity deposits withdrawn in one
transaction with swapped request locks were each given the other's request outpoint and request
occupied capacity, so the completion of one would complete the other — at the other's
compensation if their lock sizes differed. Mainnet as indexed on 2026-10-25 has 7 phase-1
transactions with such a group and none is mis-paired.

**Root Cause**: RFC-0023 and the DAO script pair by position: "for a deposit cell at input index
`i`, a withdrawing cell MUST be created at output index `i`" (`dao.c`
`validate_withdrawing_cell(index, …)` loads `CKB_SOURCE_OUTPUT` at the absolute input index).
The bulk sequencer already used that rule for request ARs; the two reducers did not.

**Fix**: Both pair the deposit at input `i` with output `i` and fail if that output is not its
withdraw request (DAO cell, same capacity, its own deposit block in the data). The request's lock
is free and plays no part.

**Tests**: `test_live_dao_batch_pairs_each_deposit_with_the_output_at_its_input_index` and
`dao_owner_pairs_each_deposit_with_the_output_at_its_input_index` (red before the fix), plus
rejection tests for an output that is not the paired request.

**Re-sync required**: Covered by DAO-032's. No currently indexed mainnet deposit changes.

**Files**: `crates/indexer/src/db/writer/dao.rs`,
`crates/indexer/src/sync/bulk_build/owners/dao.rs`

---

### DAO-034: A chain-valid Nervos DAO cell of another data length stopped the indexer

**Date**: 2026-12-02 (lane X7)

**Symptom**: Latent on mainnet (no such cell there, to block 21,155,237), measured on a CKB dev
chain: one valid transaction stops every instance. On the recorded chain the bulk build stopped at
its facts builder, the live path at its DAO lifecycle, each at block 49: "Nervos DAO cell
0x1773fba5…7023:32 on mainnet, created in block 49, holds 0 bytes of data; this indexer reads only
8-byte Nervos DAO data …". The tx-pool mirror refused the pending transaction that creates one (an
entry error), and the holdings route and the cell page refused a stored one as a broken store.

**Root Cause**: The one rule (`DaoParser::phase`, lane B7) read a Nervos DAO-typed cell as a
deposit or a withdrawing cell and refused every other data length, on the premise that the chain
holds none. The deployed DAO script (`dao.c` v0.5.4) marks the outputs it has checked in a 64-bit
mask with a 32-bit shift, so a DAO output 32 places from a deposit being withdrawn is never
data-checked, and the node's own output-data rule admits all-zero data of any length. Executed on
a dev chain (`ckb 0.210.0`): the node accepted and committed such cells of 0, 1, 7, 9 and 16 zero
bytes, and refused a spend of one (`-4`: the script refuses a DAO input whose data is not 8 bytes).

**Fix**: A third reading in the one rule, by the data's length alone: `DaoPhase::Unspendable {
data_len }` for any length but 8, whatever its bytes. Every site handles it on purpose: no DAO
record or transition (live writer, bulk owner), no DAO action (activity builder), no DAO delta,
and no total built from the deposit and withdrawal records (the two counts by type script, the
Nervos DAO script family's cell count and the knowledge composition's `dao` row, do count it);
the live-cell summary's `dao` class is the cells in the DAO lifecycle and such a cell is a
typed cell outside it (no stored value changes for a chain without one); verify reads it and
reports it; the API serves `daoPhase` `unspendable`, the cell decode `dao_unspendable_cell`, a
`script` holding; the mirror lists the transaction. A DAO input of another length is refused,
naming it (the chain cannot spend one).

**Tests**: from blocks 0 to 111 recorded from the dev chain (`tests/fixtures/x7_dev_chain_0_111.bin`):
live sync, the bulk build and the three-way comparison, a rollback of the creating block, a
restart, the API's answers, verify S31 / S46 against a node of the same blocks, the pool mirror.

**Re-sync required**: No. No key, layout or stored value changes for a chain without such a cell
(lane B7's three-way dump, byte-equal); a store that holds one could not exist before (both paths
stopped).

**Files**: `crates/indexer/src/parser/dao.rs`, `crates/indexer/src/sync/live_cell_summary.rs`,
`crates/indexer/src/sync/batch.rs`,
`crates/indexer/src/db/writer/{dao,activities}.rs`, `crates/indexer/src/sync/dao_helpers.rs`,
`crates/indexer/src/sync/bulk_build/{binary_facts,facts,owners/dao,mod,sequencer,live_cells}.rs`,
`crates/indexer/src/verify/{dao_cells,dao_consumed}.rs`, `crates/api/src/routes/{cells,
transactions,address_holdings}.rs`, `crates/api/src/pool/resolve.rs`

---

### DAO-035: A withdrawing Nervos DAO cell no deposit stands behind split the two sync paths

**Date**: 2026-12-04 (code review, lane D)

**Symptom**: Latent on mainnet: there is no such cell, to block 21,155,237. Measured on a
synthetic chain (lane D): a transaction withdraws the deposit at input 0 into output 0, and its
output 32 holds 8 bytes naming a block where it spends no deposit.

- The live path stopped at that block at the pre-commit lifecycle invariant ("DAO lifecycle
  disagrees with the live DAO cells … a DAO transition was lost or duplicated"). It named the
  block and no cell, and blamed a writer.
- The bulk build passed the block, recorded the cell as a second `dao:withdraw_request`, and
  stopped only at the cell's spend ("missing DAO compensation ARs").
- A bulk build taken over by the live path stopped at its first live batch.

**Root Cause**: No site decided whether a deposit stands behind a withdrawing cell. The one rule
(`DaoParser::phase`) reads a withdrawing cell by its data alone, as it must. But:

- the live writer and the bulk sequencer each paired requests only from the deposits' side;
- the live-cell summary counted the cell by its length;
- the activity builder read it as a request.
  So each site gave its own answer. The chain can hold one: `dao.c` v0.5.4's 32-bit output mark
  lets an output 32 places from a request through in a block the script alone checked. Today's
  node refuses it (`DaoScriptSizeVerifier`, lane X7 case 08).

**Fix**: One pairing, `DaoParser::first_unpaired_withdrawing_output`: output `k` is a deposit's
withdrawing cell exactly when input `k` is a Nervos DAO deposit. One refusal,
`UnpairedWithdrawingCellError`, names the cell's out point, its block, the block its data names,
and why. The live DAO writer (`LiveDaoBatch`, cellbases included) and the bulk sequencer
(`resolve_request_output_ars`) both refuse such a cell at the block that creates it, before
anything of that block is written. The two paths stop at the same block in the same words; no
later site can meet the cell. Reading it instead (its compensation in the treasury partition, a
store change, a re-sync) is the owner's to rule (lane D's DESIGN.md, option A).

**Tests**: `rollback_property.rs`:

- the live path refuses at the block and writes nothing;
- the bulk build refuses at the same block in the same words, with no request for the cell;
- the first live batch after a bulk build refuses at the cell;
- guards: a request at its deposit's index beside other outputs, and 62 requests in one
  transaction, each paired.
  Unit tests cover the pairing, the refusal's words and the sequencer's refusal.

**Re-sync required**: No. Nothing changes for a chain without such a cell. An earlier build over a
chain with one either stopped at it (the live path) or wrote it as a false request (a bulk build
that ended before its spend). Such a store then stopped at its first live batch. Mainnet holds none.

**Files**: `crates/indexer/src/parser/dao.rs`, `crates/indexer/src/db/writer/dao.rs`,
`crates/indexer/src/sync/bulk_build/sequencer.rs`

---

### STATS-016: Daily work was rounded before storage and not reversed on rollback

**Date**: 2026-10-25

**Root cause**: Both indexer paths divided daily work by block count, discarded the remainder, and stored the average as `f64`. Live batches repeatedly multiplied and re-averaged that rounded number. Rollback removed blocks but kept the old average, so the repaired day retained orphaned work.

**Fix**: `DailyBlockStats` stores checked `u128 difficulty_sum`. Bulk and live writers sum each block's exact compact-target difficulty; rollback sums removed headers' difficulty and subtracts it from the cutoff day's row. Daily difficulty is `round_half_up(difficulty_sum / block_count)`, and daily/window hash rate is `round_half_up(difficulty_sum × 1000 / span_ms)`. Both chart values remain decimal integer strings. The network display rounds to two decimal places using integers, and returns null when no measurable span exists.

**Re-sync required**: Yes. The domain-store daily-block row layout and write path changed. Append-only and network stores are untouched.

**Regression checks**: exact work across live batches above `2^53`, exact rollback subtraction, integer half-up boundaries and overflow, and chart values as decimal strings.

---

### STATS-017: Raw block time split one canonical chain across incompatible calendar buckets

**Date**: 2026-10-25

**Root cause**: CKB permits a block's raw timestamp to be earlier than its parent's. The live and bulk writers, rollback, DAO snapshots, hourly object counters, API completion checks, and verifier did not share one monotone calendar clock. A raw-timestamp binary search could also search a sequence that was not ordered. The API's completed-day cache keyed only by date could reuse a prior fork's answer after a same-day reorg.

**Fix**: Every canonical block header persists `chain_time_ms`, the running maximum of raw timestamps from genesis through that block. One shared bucket definition assigns daily and hourly aggregates and marks a bucket complete at its exclusive end. Live, bulk, and rollback use the same chain time; DAO daily snapshots use one checked reducer fed by exact lifecycle and header facts. The original header timestamp remains in immutable chain payloads and displays. A completed-day cache entry binds to the first block of the current incomplete day, so a fork changing the completed day invalidates it without invalidating on every later tip block.

**Detection and tests**: Fixtures with a parent across midnight or an hour boundary followed by a backward raw timestamp verify that subsequent work stays in the parent's day and hour, including mNFT transfer counters and zero inter-block gaps. Single-batch, split-batch, and rollback/replay tests compare persisted DAO and statistics rows. Store rollback fixtures now include the exact histogram rows their synthetic forward chain would have written; an absent or corrupt row remains an error.

**Re-sync required**: Yes. `CachedBlockHeader` gained a required persisted field and existing date/hour aggregates were written under the old calendar rule. Rebuild the mutable domain store from genesis. The append-only cell payload store and network-observation store do not change.

---

### STATS-018: Homepage daily changes rejected legitimate blockless dates

**Date**: 2026-10-25

**Symptom**: The knowledge-size and DAO-deposit change charts displayed errors
when their recent history included a blockless date, such as testnet's gap
between genesis on May 12, 2020 and its first mined block on May 22.

**Root cause**: The frontend correctly requires consecutive dates for daily
subtraction, but both cumulative chart endpoints returned sparse stored rows.
Those rows are valid: chain state cannot change during days without blocks.
The inflation endpoint already verified and expanded such gaps (DAO-027),
but the two homepage producers did not share that contract.

**Fix**: Extract the inflation endpoint's canonical chain-time gap proof into
one API utility. Both cumulative chart endpoints carry their exact value
strings across verified blockless days, including trailing days before the
incomplete tip day. Missing rows on block-bearing dates still fail with the
date and first affected block. The frontend's consecutive-date check remains.

**Regression checks**: Both endpoints serve every complete date across the
genesis and trailing gaps, preserve single-shannon differences and secondary values,
exclude the incomplete tip, and reject interior and trailing block-bearing
gaps. Existing inflation regressions cover the shared proof.

**Re-sync required**: No. The sparse persisted data is correct. All changes
are on the API read path; no domain, append-only, or network writes change.

---

### STATS-019: Transactions counted in no activity kind, and an `unknown` counter that could not move (F-6)

**Date**: 2026-11-18

**Symptom**: The Activities and Transactions pages showed "All 7,847" for 2026-11-17 beside kind
chips summing to 7,841. The six missing transactions were CKB-only Fiber channel opens (4) and
closes (2); 2026-11-16 had 56. The "Protocols" chip had no count at all, and `unknown_count`,
documented as the signal of a classification bug, stayed 0.

**Root cause**: Two classifications of one transaction. The activity and transaction filters list
a transaction under one global bucket (`classify_global_bucket`: DAO, token, object, identity,
protocol, script, CKB, by precedence). The daily counters were a second, per-layer rule in
`DailyActivityStats::accumulate_from_tx_actions`: DAO counted per action, token / object / identity
from participant tags, script calls from unrecognized type scripts, and "transfer" or `unknown` only
when nothing else matched. A protocol action made a transaction "matched", but among protocol
actions only `dao` had a counter, so a transaction whose only signal was a non-DAO protocol action
was counted nowhere. The reach was every non-DAO protocol the detectors know: a CKB-only action of
`fiber`, `rgbpp`, `stablepp` or `utxoswap` (listed under Protocol) and an in-place `.bit` or `.cell`
action that moves no name — a renewal, an edit, a proposal (listed under Identity). The two rules
also disagreed where they did count: a lock call alone was a "transfer" to the counters and
"script" to the filter; a token transfer with an unrecognized type script counted in two kinds;
a batch of DAO deposits counted once per deposit; an RGB++ token leap counted as "token" while the
filter listed it under protocol. Over 9,216 combinations of tags, protocol actions and type / lock
calls, 4,382 were not counted in exactly the kind their filter lists.

**Why `unknown_count` could not catch it**: it moved only for a transaction with no match and a
type-call tag. The builder sets `TAG_TYPE_CALL` exactly when it records an unrecognized type call,
and a recorded type call is itself a match, so the branch was unreachable: a counter that cannot
move is not a bug signal. The fault had no signal at all.

**Fix** (owner's ruling of 2026-11-18, option A: one classification for the filter and the daily
counts):

- `ClassifiedTxActions` pairs a `TxActions` with its bucket and can only be made by `classify`.
  Each sync path classifies a transaction once — live sync per transaction of a block, bulk build
  in `build_history_rows_for_block` — and writes both its `tx_actions_by_bucket` row and its kind
  count from that value. The API's rolling 24 h window classifies each transaction it reads the
  same way.
- `DailyActivityStats` stores `kind_counts`, one transaction count per bucket, beside
  `coinbase_count`, `unique_address_count`, `total_ckb_moved`, `script_counts` and
  `protocol_action_counts`. `transfer_count`, the three `dao_*` counts, `token_count`,
  `object_count`, `identity_count`, `script_call_count` and `unknown_count` are gone. A cellbase
  counts only as a cellbase. The DAO split by action is read from `protocol_action_counts`.
- The stored row starts with the layout tag `ACTIVITY_STATS_LAYOUT`, and
  `DailyActivityStats::decode` (strict bincode) refuses any other layout: "written by an older
  layout, re-sync from genesis". The live writer raises it as rebuild-required. A new binary never
  misreads an old store, and there is no compatibility read.
- `/stats/daily-activities` and `/stats/activity-summary-24h` send `kindCounts` (keyed by the
  filter's values), `activityCount` (their sum) and `protocolActionCounts`.

**Follow-ups** (same ruling): the Transactions page had no Protocol kind — `/transactions` and
`/transactions/pool` refused `activity_type=protocol` though both already read every bucket — so its
chips and the cellbases fell short of All by the protocol transactions; the routes now accept it
and the page has the chip (`transaction_protocol_kind_lists_exactly_the_protocol_bucket`). And the
24 h summary's `coinbaseCount` was always 0, because the window accumulated `activities` rows and a
cellbase has none; the window now counts one cellbase per canonical block it holds, read at the
block's `tx_index` position 0
(`the_window_counts_one_cellbase_per_block_and_kinds_plus_cellbases_are_its_transactions`).

**Regression checks**: `a_fiber_channel_open_alone_is_counted_in_the_protocol_kind` and
`every_transaction_is_counted_in_exactly_the_kind_its_filter_lists` (store; red first: `[]` for the
Fiber open, 4,382 of 9,216 combinations), `a_ckb_only_action_of_every_known_protocol_lands_in_its_filter_kind`
(indexer, over `production_detectors` on both networks; red first for dotbit, dotcell, fiber, rgbpp,
stablepp and utxoswap), `a_rolled_back_block_takes_its_kind_counts_back_out` (journal rollback, kind
by kind), `activity_stats_rows_decode_only_in_the_one_kind_layout` and
`activity_rows_of_an_older_layout_are_refused_by_every_reader`, and on the API
`daily_activity_kinds_are_what_the_activity_filter_lists_and_sum_to_all` (each kind's count equals
what `/activities?filter=<kind>` lists, the kinds sum to the unfiltered feed, the 24 h window agrees).

**Lesson**: A count shown beside a filter must be computed by the filter's own function, from the
same call. Two rules that agree on the common cases drift on the rest, and a fallback counter
defined as "whatever the first rule missed" cannot see what the first rule silently absorbed.

**Re-sync required**: Yes. The domain-store `stats_chain` activity rows (`ACTIVITY_DAILY` /
`ACTIVITY_HOURLY`) change layout and meaning. Delete the domain store and re-sync from genesis;
the append-only and network stores are untouched, and no append-only write path changed. The API
and the indexer ship together with the re-sync: the new API refuses the old rows.

**Files**: `crates/ckbadger-store/src/{types,global_bucket,batch,stats_ops,lib}.rs`,
`crates/indexer/src/db/writer/statistics.rs`, `crates/indexer/src/sync/{batch,undo}.rs`,
`crates/indexer/src/sync/bulk_build/mod.rs`, `crates/api/src/cache/activity_window.rs`,
`crates/api/src/routes/statistics.rs`, `crates/api/tests/api_statistics.rs`,
`docs/{STORE_SCHEMA,ACTIVITY_SYSTEM,API,SITE_REDESIGN_EXECUTION}.md`,
`docs/prompts/ACTIVITY_DESIGN.md`

---

### PROTO-013: Startup label cleanup erased families learned from mainnet Type ID history

**Date**: 2026-10-27

**Symptom**: Mainnet completed all 625 bulk batches and finalization at 03:31:28 UTC,
at block 20,844,328, then exited cleanly for the required bulk-to-live handoff. Every subsequent
indexer process exited with status 1 during startup script-reference refresh. The supervisor
retried with exponential backoff up to 60 seconds. The fatal invariant named JoyID at block
17,117,990 or M-NFT Issuer at block 5,360,614: a registered Type ID's observed binary had
`version_family=None`. API, frontend and crawler processes remained running.

**Root cause**: Bundled metadata listed those two bytecodes under testnet, but the bytecodes
also occurred in mainnet's registered Type ID histories. Bulk correctly attributed them to their
families from mainnet chain observations. On the next process start, label import treated the
other-network metadata entry as evidence that the binary did not belong on mainnet. It cleared
the persisted family, label and indexes while retaining the deployment history. The strict
membership check then correctly rejected the contradictory state. Local node RPC independently
confirmed both deployment outputs, their ELF bytecode hashes and their native Type ID hashes.
The initial clean restart was expected; the later error exits were not a bulk failure or crawler
failure.

**Fix**: The indexer's importer retains an already-known binary family and its label/indexes
when the local store has Type ID deployment observations. It revokes imported anchors separately
and preserves chain-derived display references. Unobserved foreign-only labels are still removed.
This does not register arbitrary copied Type IDs or infer historical family attribution.
Explicit metadata can still label the exact previously unknown binary it declares. Preflight
first validates persisted membership, then checks active registrations against observations before
any import writes, so new metadata cannot hide existing damage and a contradiction cannot be
reduced to an import warning and ignored. The existing membership invariant remains unchanged.

**Why the tests missed it**: First-import and chain-rollup tests passed independently. They did
not close and reopen a populated store and repeat the startup import before refreshing rollups.
The new regressions reproduce both real failures before the fix, apply the 471 recorded deployment
observations plus the verified JoyID observation, and perform two complete reopen/import/refresh
cycles. They compare version and index rows before refresh, compare six relevant script domain CFs
afterward, and retain an immutable append-only payload. Unit regressions cover both network
directions, revoked anchors, stale foreign labels and fail-fast preflight errors.

**Store boundary / re-sync required**: Yes for stores already damaged by the old importer.
Only indexer-owned domain metadata writes change; append-only cell payloads and the separate
network store are unchanged. The fix prevents the bad write and does not repair an already
cleared family in place. Use the fixed binary, then rebuild the chain stores from genesis.
No service restart or user-store mutation is part of this source fix.

**Files**: `crates/indexer/src/label_import.rs`,
`crates/indexer/src/db/writer/addresses.rs`,
`crates/indexer/tests/fixtures/native_typeid_lineage_mainnet_startup_cases.json`

### PROTO-015: A registered Type ID running another family's binary stopped a testnet sync

**Date**: 2026-12-06

**Symptom**: The protocol drift round's first testnet bed (a scratch store from genesis, by the
integration build of 2026-12-05) read every block to 23,287,707 and stopped in bulk finalize,
phase 5 `owners_build`: a WARN `type-id lineage priority: rebinding binary to registered template
family block=15069956 reference=0xcc9dc33e…7037 binary=0x50bd8d66…1b95 expected=Some("usdi-asset")
actual=xudt`, then `registered type-id resolved outside its observed binary family:
reference=0x25c29dc3…75bb binary=0x50bd8d66…1b95 family=Some("xudt")`. No store of main had met
testnet before; no release tag holds the code.

**Chain facts** (a testnet node, read 2026-12-06): USDI Asset's registered Type ID
`0xcc9dc33e…7037` (args `0xf0bad054…0f0b`, `usdi-asset.toml`) first deployed, at block 15,069,956
(`0x03d02948…4e61:0`), the standard xUDT binary `0x50bd8d66…1b95` (33,696 bytes), which
`xudt.toml` lists under xUDT's own Type ID `0x25c29dc3…75bb`; block 15,880,637
(`0xaec423c2…4fee:0`) replaced it with USDI Asset's own `0x28a734e1…94d8` (107,920 bytes, live).
For 810,681 blocks one binary ran under two registered Type IDs of two families. Mainnet met the
shape once (USDI's mainnet Type ID deploys the xUDT binary) and it was answered by a registry
edit (`ee1f3a1e`), which a later deployer undoes.

**Root cause**: The script registry code held "one binary, one family" as an invariant about
other people's deployments. `apply_type_id_lineage` re-labelled the binary as the Type ID's family
(name, words, registrations cleared: a false row), the rollup then refused xUDT's own Type ID
running its own binary, and the same assertion stood in `ScriptFamilyMembershipIndex::new` /
`resolve_family` (which the API builds per request: every script route would answer 500) and in
label import's preflight (every restart refused).

**Fix** (lane X; the rule is the lead's proposal for the owner's gate): the two facts are stated
by their own rows and never asserted to agree. A binary's family is the registry's word for it,
else the family of the registered Type ID first observed deploying it (chain order on both sync
paths: the bulk path recorded deployments by block only and ordered a block's by type hash; it
now keeps block, transaction and output), else none; no deployment re-labels it. A registered Type
ID reference's family is its registration's, whatever it runs. The rollup counts a version by the
references that run it now and a family by its reference forms; nothing stops on the shape. The
API answers which registered Type IDs of other families deployed a version and which binaries of
other families a family's Type IDs ran, and "registered" (lane W) is registered for the
reference's family.

**Store boundary / re-sync required**: `domain` only (version and family rows, the same CFs);
no append-only write. Layout 15 (unreleased) carries the change; a testnet store must be built by
a build with the fix.

**Files**: `crates/ckbadger-store/src/script_reference_ops.rs`,
`crates/indexer/src/db/writer/addresses.rs`, `crates/indexer/src/sync/bulk_build/owners/script.rs`,
`crates/indexer/src/label_import.rs`, `crates/api/src/utils/script_naming.rs`,
`crates/api/src/routes/{scripts,cells,protocol_reads}.rs`

_Last updated: 2026-12-06_
