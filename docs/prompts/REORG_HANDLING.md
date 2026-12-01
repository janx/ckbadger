# Chain Reorganization (Reorg) Handling

This document describes how ckbadger handles blockchain reorganizations (reorgs) and deep forks in the current RocksDB architecture.

## Overview

A chain reorganization occurs when the CKB node switches to a different fork with higher accumulated proof-of-work. When this happens, the indexer must:

1. Detect the fork point (last common ancestor)
2. Roll back data from orphaned blocks
3. Re-sync from the fork point on the new canonical chain

CKBadger only needs to handle shallow fork, which means the reorg's impact has an explicit small upper bound (36 blocks). The reorg handling should use simple mechanisms and CF design, because the computation burden is very small.

Deep forks should cause failure and alert, and the way to fix a deep reorg is simply rebuild the whole db. Luckily db rebuild is very fast.

## Reorg Detection

The indexer compares the stored tip hash with the chain hash at the same height:

```text
DB Block N hash: 0xabc...
Chain Block N hash: 0xdef...  <- mismatch => reorg
```

On mismatch, it walks backward to find the fork point.

### Sync Phase Boundary (MANDATORY)

- Reorg handling runs only in **live sync** (near tip).
- During **bulk sync**, reorg handling is disabled by design: no reorg detection, no fork-point search, no rollback path execution.
- Bulk-sync behavior and failure policy are defined in `docs/prompts/BULK_SYNC.md`.
- When transitioning from bulk to live sync, reorg detection resumes automatically.

## Handling Strategies

### Automatic Reorg (depth <= 36)

For reorgs up to 36 blocks deep, the indexer:

1. Records a reorg event in `reorg_events` (`reorg:<timestamp_ms>:<uuid>`), including the first block it
   drops (`first_orphan_hash`, read from the stored headers before the rollback)
2. Calls `rollback_to_block(fork_point)` for atomic multi-CF rollback (through
   `BatchWriter::rollback_to`, see [Rollback Mechanisms](#rollback-mechanisms))
3. Range-deletes the rolled-back blocks' `block_headers`, `tx_index`, `activities` and journal rows
4. Writes every other domain row the rolled-back blocks changed — `live_cells`, `addr_txs`,
   `addr_balance`, `token_transfers`, collection activities and their counts, aggregates — back to
   its value at the end of the fork point from the block journal, in the same atomic write; nothing
   is scanned, reversed from deleted rows or rebuilt from canonical state
5. Recomputes the DAO tip summary at the new tip
6. Clears deep-fork flag if it was set
7. Updates sync cache status and continues syncing
8. Resets the pipeline (`request_pipeline_reset`, see Pipeline Coordination) and drains stale
   batches

### Pipeline Coordination

The indexer uses a three-stage pipeline (Fetcher -> Parser -> Writer). The writer is the only
stage that runs reorg handling. It runs `check_and_handle_reorg` on the stored tip in three
places:

- **Stale-fork batch**: a received batch's first block is not the child of the stored tip.
- **Tip check**: before writing a batch near the tip (lag-gated), the stored tip's hash is
  compared with the node's.
- **Orphaned tip reported by the parser**: see below. The parser has no batch it can hand over
  in this case, so neither batch-time check can run.

On reorg:

1. Writer performs rollback
2. Writer clears the cell caches, reconciles the HODL and cell-distribution trackers, and calls
   `request_pipeline_reset`, which records the reason and then bumps `pipeline_reset_epoch`. Every
   reset is made by the writer after the store change it refers to has committed
3. Writer drains stale parsed batches; the parser and the writer drop batches of an older epoch,
   and the parser aborts an input-resolution retry whose batch belongs to one
4. Fetcher loads the epoch once per fetch cycle, decides the cycle's start block under it and tags
   the batch with it. It remembers its next block together with the epoch it was computed under;
   a cycle whose epoch differs from the remembered one (`plan_fetch_start`) re-reads the DB tip
   and resumes after it. A reset that lands after a cycle's load leaves that batch with the old
   epoch, so it is dropped, and the next cycle starts from the DB tip

#### Orphaned Tip: Parser to Writer Hand-off

The fetcher does not compare hashes. When the node replaces the stored tip block (A at height N)
with B and builds N+1 on B, the fetcher fetches N+1, and the parser cannot resolve inputs that
spend outputs only B created: the store never indexed B. No writer progress can supply them, and
the writer, which receives no batch, runs neither batch-time check. In v0.8.2 the parser spent its
240-retry budget, the pipeline terminated, and every restart replayed the same state.

When a batch's inputs stay unresolved, the parser classifies the attempt against the store tip,
read through the writer's own source (`Repository::get_sync_tip`), with
`classify_unresolved_inputs` (`crates/indexer/src/sync/diagnostics.rs`):

| Cause             | Condition                                                    | Retry budget                              |
| ----------------- | ------------------------------------------------------------ | ----------------------------------------- |
| `WriterBehind`    | `start_block > db_tip + 1`: an earlier batch is in flight    | counts                                    |
| `OrphanedTip`     | `start_block == db_tip + 1`, first parent != stored tip hash | frozen; requests a writer reorg check     |
| `MissingInputs`   | `start_block == db_tip + 1`, first parent == stored tip hash | counts; fails fast when spent (real hole) |
| `WriterPastBatch` | `start_block <= db_tip`: the writer already holds the start  | none: dropped if stale, else gives up     |

There is no rollback-in-progress cause: a rollback is one atomic write (see
[`rollback_to_block(target)`](#rollback_to_blocktarget)), so the parser reads either the tip before
it or the fork point after it, never a store in between.

While the budget is frozen the parser warns at most once per 120 s and never probes the node over
RPC; counting causes warn on the first attempt and every 10th, and only `MissingInputs` probes the
node.

On `OrphanedTip` the parser puts a report (its batch's pipeline epoch, start block and first parent
hash) in `reorg_check_request` and keeps retrying. The writer takes the request on its idle branch
(it times out on the parse channel after `2 × poll_interval_ms` whenever the parser produces
nothing) and acts only if that epoch is still current. A request from an earlier epoch is dropped,
so a reset is never followed by a check for a batch it already discarded. The pick-up bound does
not hold while a deep fork is unresolved: the writer then stays in its pause loop and never reaches
the idle branch, and the parser waits with its budget frozen. A background derivation with work
pending (`docs/STORE_SCHEMA.md` → Derived Aggregates) does not delay it: the writer folds derive
chunks back to back only while no parsed batch and no reorg-check request is waiting
(`should_derive_again`), so with a request pending it falls through to the receive after at most
one chunk and takes the request on that receive's timeout. Like the stale-fork check, this check
bypasses the lag gate, because a parent mismatch is direct evidence:

- **Reorg handled**: the same post-reorg sequence as the other two checks, pipeline reset, drain.
- **Deep fork**: pipeline reset, sync paused (see Deep Fork below).
- **No divergence**: the node's block at `db_tip` is the stored one, so the parser's batch came
  from a fork the node has since left. Pipeline reset, so the fetcher refetches from `db_tip + 1`.

Every outcome resets the pipeline, so the parser's stuck batch aborts on the epoch change; an
error stops the pipeline. `run_pipeline` clears the request slot when it starts.

No divergence is a race that the reset settles. The stale-fork check and this one count such
results in one streak per store tip, ended by a handled divergence or a written batch. Ten in a row
on the same tip mean the node's block at `db_tip + 1` does not extend its own block at `db_tip`, or
the batch's parent hash is read wrongly, so the pipeline stops with the tip, the batch's start block
and parent hash, the count and the epoch instead of resetting forever, and files the same text as a
`pipeline_no_divergence_loop` incident report.

### Deep Fork (depth > 36)

For reorgs deeper than 36 blocks:

1. Writes deep-fork info into `sync_status`
2. Sets `deep_fork_detected = true`
3. Pauses sync in a wait loop
4. Broadcasts deep-fork status via WebSocket
5. Requires operator intervention and full DB rebuild before resuming normal correctness guarantees

## API Endpoints

### `GET /api/v1/forks`

Returns the persisted reorg-event history (`reorg_events` `reorg:<ms>:<uuid>` rows), newest first:
automatic switches and deep-fork detections. Each row carries its D7 address facts
(`firstOrphanHash`, `firstOrphanStatus`) and names related events (`revertedByEvent`,
`reversesEvents`) by D7 address, never by millisecond id.

### `GET /api/v1/forks/{fork_point_height}/{orphan_hash_prefix8}` (D7)

Returns one event's detail: the fork point height plus the first 8 lowercase hex digits of the first
block the switch dropped (height `fork_point + 1` on the abandoned branch). Exactly one event may
match; two matches are an error naming both events. Every automatic switch persists its first orphan
(`ReorgEvent.first_orphan_hash`): `execute_reorg` reads it from the indexer's own headers before the
rollback deletes them, after proving the stored branch — the stored header at the fork point is the
fork point hash (a header row stores no parent hash: the parent of block n is the row of block n-1,
and the live pipeline accepts a block only when its parent is the stored tip), every height up to
the old tip has a header, and the header at the old tip is the recorded old tip hash; a break is an
error before anything is rolled back. So every row's address resolves from the store
alone, without the node reader (`firstOrphanStatus` is `recorded`). A deep detection rolled nothing
back, so it has no address (`not_observed`). Without the node reader the detail is the persisted
event with `evidenceStatus: "node_reader_unavailable"` and empty branch evidence; with it, the node's
old branch must start at the persisted first orphan. The old millisecond route `/forks/{id}` is
removed.

### `GET /api/v1/forks/recent`

Returns current deep-fork status and the newest persisted event.

## WebSocket Events

Subscribe to `reorg` channel for fork-related notifications.

Current broadcaster behavior in RocksDB mode emits `deep_fork` state changes:

```json
{
  "type": "deep_fork",
  "data": {
    "detected": true,
    "depth": 50,
    "dbTip": 1000,
    "chainTip": 1050,
    "forkPoint": 1000,
    "timestamp": "2024-01-15T10:30:00Z"
  }
}
```

And resolution event:

```json
{
  "type": "deep_fork",
  "data": {
    "detected": false,
    "depth": 0,
    "dbTip": 0,
    "chainTip": 0,
    "forkPoint": 0,
    "timestamp": "2024-01-15T10:35:00Z"
  }
}
```

## Why 36 Blocks?

The 36-block limit balances:

- Safety: natural reorgs are usually shallow
- Performance: rollback remains bounded
- Practicality: deeper forks usually indicate exceptional network conditions

With ~10s block time, 36 blocks is about 6 minutes.

## Rollback Mechanisms

There is one: **the block journal**. Every column family has exactly one rollback class, the
`rollback_class` column of `CF_SPECS` (`crates/ckbadger-store/src/store.rs`), and a rollback treats
each class one way:

| Class          | Column families                                                                                                                                                                                                                                                                                                                                                                                                                                 | Rollback                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| -------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `Journal`      | every domain CF not listed below, `dob_decoded` included (the live writer applies a DOB decode, with the spore's media profile and its cluster's tier counts, in a batch's last block's scope; a rollback of that block undoes all three; the worker makes one pass per indexer process, so the spore is decoded again at the next indexer start, and a shutdown drops outcomes still queued, whose spores are decoded again at that start too) | each rolled-back block's journal entries write the key's previous value back; an absent previous value deletes the key                                                                                                                                                                                                                                                                                                                                     |
| `RangeByBlock` | `block_headers`, `tx_index`, `tx_group_cycles` (the lazy cycles records, keyed by the tx slot), `activities` (block-descending keys), `reorg_undo_log_by_block` (the journal)                                                                                                                                                                                                                                                                   | the rolled-back blocks' key range is deleted; nothing is journaled                                                                                                                                                                                                                                                                                                                                                                                         |
| `Never`        | `cells` (append-only store); `pending_proposals`; `reorg_events`; `net_nodes`, `net_stats`, `net_crawl` (network store)                                                                                                                                                                                                                                                                                                                         | not rolled back: an orphaned cell payload is unreachable once its live / consumed marker is gone; the proposal cache writes `pending_proposals` out of band from mempool snapshots with no block context, so a proposal of an orphaned block stays until it is committed or expires (pre-existing); `reorg_events` is the history of reorgs, which reorg handling writes (a rollback is recorded there, never undone); the network store is not chain data |

`RangeByBlock` is only for CFs whose key opens with the block number;
`rollback_classes_follow_the_key_layout_rule` pins the table.

### Write side: one overlay per live batch

A live batch spans many blocks and a fork can land on any of them, so the journal is kept per
block. `BlockOverlay` (`crates/ckbadger-store/src/block_overlay.rs`), one per live batch, sees every
write the batch makes to a `Journal`-class CF. The first time block N writes a key it records a
journal entry `(cf, key, previous)`: the key's value **at the end of block N-1** — which an earlier
block of the same batch may have written — or absent when the key did not exist.

- **One entry per (block, key)**, holding the pre-block value. A block that leaves a key at the
  value it found (a `lock_scripts` row of a known lock, a key created and deleted in one block)
  journals nothing.
- **One write per key**: each key is staged into the commit once, with its final value.
- **Numbered by key**: a block's entries take their sequence numbers in the order of (cf, key)
  when the overlay is staged, so the NUMBERING does not depend on the order the batch's writers
  wrote in (several walk a hash map). Only the numbering: which entries a block has, and their
  previous values, still depend on more than the chain, so two syncs of one chain do not store
  the same journal. They depend on where the batches are cut (a batch writes a sealed day's DAO
  snapshot row, `stats_dao` `0x08 ‖ day` in the sealer block's scope, only when it holds blocks of
  that day and of a later one, `write_dao_daily_snapshots`: one batch over both days journals it,
  a block a batch never writes it and the row stays as the tip summary left it, outside the
  journal; retention rows go in a batch's first block's scope and DOB decode outcomes in its last
  block's, `sync/batch.rs`); on a timer and the wall clock (the hourly retention round
  is armed every 600 s, `sync/indexer.rs`, and its journaled state row `hourly_retention_state:*`
  holds wall-clock times, `stage_hourly_retention`, with the expired hourly rows it deletes); on
  which batch a DOB outcome or a derived aggregate lands in (a live batch journals a derived
  aggregate only while its meta is running or complete, `derive/live.rs`); and on label import's
  rows (the label column families are journaled over rows written outside the journal,
  `OUTSIDE_JOURNAL` in `store.rs`).
- A previous value the batch did not read is resolved by one `multi_get` per CF when the overlay
  is staged.

The writers reach it through `StoreBatch`: `StoreBatch::journaled(store, &overlay, origin)` makes
each sub-batch of the live batch route its `Journal`-class writes into the overlay (every other
class goes to the `WriteBatch` as before), and `StoreBatch::at(block)` attributes the writes made
through it to one block. A writer whose rows are batch aggregates applies them **block by block**
(the parser keeps per-block deltas, `PerBlock`) with the same per-row function, so every block's
end state is journaled exactly; a writer that reads back a key the batch already wrote reads it
through the overlay (`StoreBatch::get_stats`, `StoreBatch::get_current_many`). `write_parsed_batch`
stages the overlay (`stage_journal`) right before the atomic domain commit, so a block's rows and
its journal rows land in one write; `Live batch journal staged` (debug) logs `journal_entries`,
`journal_bytes` and `journal_keys_written`. Row layout: `docs/STORE_SCHEMA.md` →
`reorg_undo_log_by_block`.

Fail fast — each of these is an error that fails the batch before anything is committed:

- a `Journal`-class write without a block scope (`StoreBatch::at`);
- a write to a key from an older block than the key's last one (blocks reach a key in ascending
  order);
- a key written from two sub-batches, whose merge order would decide the committed value;
- a range delete on a `Journal`-class CF of a journaled batch (the journal needs every key);
- a commit before `stage_journal`;
- a write of a never-journaled key straight to the overlay (a journaled batch stages such a key —
  see the outside-journal table below — straight into its commit instead).

Bulk sync records no journal and never builds an overlay (`docs/prompts/BULK_SYNC.md` rule 12): an
overlay on a store in bulk mode is an error, never an overlay that silently stops journaling.
`StoreBatch::into_write_batch` refuses a journaled batch (its writes live in the overlay).

### `rollback_to_block(target)`

`CkbadgerStore::rollback_to_block` (`crates/ckbadger-store/src/reorg_ops.rs`) rolls the domain store
back to the end of block `target` (`-1`: before genesis). For the blocks from the tip (the highest
stored header) down to `target + 1` it stages, into **one** `WriteBatch`:

1. the deletion of their `RangeByBlock` rows: one range delete per `RangeByBlock` CF of
   `CF_SPECS` covering every rolled-back block — `block_headers`, `tx_index`, `tx_group_cycles` and
   `reorg_undo_log_by_block` from `target + 1` up, and `activities`, whose keys open with the block
   number descending, from the tip's key through `target + 1`'s;
2. their journal entries' previous values, written back block by block from the tip down, each
   block's entries in reverse sequence order (an absent previous value deletes the key).

Each key has one entry per block holding its value at the end of the previous block, so the last
write of every key is its value at the end of `target`. There is no other stage: nothing is
reversed from deleted rows, rebuilt from surviving rows, or found by scanning a column family, but
for the one exception below.

The one exception, and it is interim: a `script_families` row. The row holds fields of two owners:
the registry's words (`name`, `description`, `website`, `category`, `retired_type_id`), which label
import writes outside the journal (the outside-journal table below), and the chain's rollup
(`deprecated`, `versions_count` and the usage), which the block writer journals and recomputes at
each block it runs (label import also writes `versions_count`). The journal records the row whole,
so the entry of a block indexed before a start that changed the registry holds the registry's words
as they were then. Its write-back therefore takes the chain's fields from the entry and keeps the
registry's fields the row holds when the rollback starts
(`ScriptFamilyInfo::with_registry_fields_of`): one point read of the same key, staged in the same
atomic batch; no other row is read to be merged. An entry whose previous value is absent still
deletes the row; an entry for a family row the store does not hold, or under a key that is not
UTF-8, fails the rollback. The exception ends when each row has one owner, the registry's words on a
row only label import writes: a layout change, made at the next planned re-sync, after which the
rule above holds without exception. It does not cover `script_versions` rows, which are written back
whole: both writers write a version's family, name, words, registrations, deprecation and canonical
reference (the block writer when Type ID lineage binds or rebinds a binary), and an entry holds the
row's value before a block, not which fields the block wrote, so the fields cannot be told apart. A
version's name and words are copies nothing reads (`docs/STORE_SCHEMA.md`); its registrations,
deprecation and canonical reference are read, so after a reorg below the tip of a start that changed
them in the registry, the next start writes them again.
Because the rollback is one atomic write it is either committed or absent; there is no
in-progress marker and nothing to resume after a crash.

The core proves its own preconditions. Errors, with nothing written: a target below -1 or above the
tip; a row of any `RangeByBlock` CF above the tip (checked first, even when `target` equals the tip,
which is when startup cleanup runs); a target below the journal coverage floor (below); a block in
`(target, tip]` with no journal row (every live block journals at least its `block_hash_index`
creation, so a block without one was pruned or never journaled); an undo-log row of a scope other
than `Journal`, or one that cannot be decoded; a journal row that names an unknown CF, a CF that is
not `Journal` (`cells` included — the append-only invariant on this path) or a never-journaled key
such as the coverage contract. The result counts the headers
and `tx_index` rows removed, the `live_cells` markers removed and restored, and the journal entries
written back (`Rollback committed`, info).

### One entry point

The three callers — `execute_reorg` (automatic reorg, target = the fork point), startup cleanup
(`init_sync_start_with_options`, target = the startup tip, or -1 when its header is missing) and
partial-batch cleanup (`cleanup_batch_range`, target = the batch's first block - 1) — share
`BatchWriter::rollback_to` (`crates/indexer/src/db/writer/reorg.rs`), which runs, in order:

1. the coverage-floor check (below);
2. the caller's reads of the store as it is — `execute_reorg` proves the stored orphaned branch and
   reads its first orphan here, before the headers are deleted;
3. `derive::invalidate_for_rollback(target)` (below);
4. `begin_rollback`, which marks a pending fork reconciliation interrupted unless the rollback is a
   cleanup that keeps its fork point;
5. `rollback_to_block(target)`;
6. `refresh_latest_dao_statistics`, the DAO tip summary at the new tip (below).

None of them touches the append-only store.

### Tip summaries and the counters journaled per block

Rows that are a function of the tip are recomputed, not journaled. `refresh_latest_dao_statistics`
(`crates/indexer/src/db/writer/statistics.rs`) writes the DAO singletons (`stats_dao`
`DAO_LATEST_STATS` 0x1B, `DAO_TOP_DEPOSITORS` 0x20) and the daily snapshot of the tip's still-open
UTC+8 day (`DAO_DAILY_SNAPSHOT` 0x08) outside the journal, from one `dao_deposits` scan, and removes
every 0x08 row of a day after the tip's (only a former tip's open-day row, which a rollback can
write back as the previous value of a sealed write). It runs after every tip change: each forward
live batch, every rollback, startup and bulk finalize. A sealed day's row (a later day's block
exists) is the forward writer's, journaled at its sealer block, the first block of the next UTC+8
day.

`sync_status` (`SyncChainStatus`: the tip number and hash, and the running totals
`total_transactions`, `total_cells_created`, `total_cells_consumed`) and `live_cell_summary:current`
(the tip and its four live-cell class counters) are **journaled per block** instead of recomputed at
the new tip: their counters cannot be derived from headers. The live writer writes both at every
block of a batch, and the rollback writes the target block's values back like any other row. The
sync status's runtime part (`sync_runtime`, `SyncRuntimeStatus`: last sync time, rate, run start,
bulk completion, deep-fork state) is the running process's, written outside the journal, so a
rollback never restores a previous run's values.

### Outside the journal: one table, checked

Some `Journal`-class keys are legitimately written outside the journal. Every one is listed, with
its owner and why a rollback need not restore it, in `OUTSIDE_JOURNAL` beside `CF_SPECS`
(`crates/ckbadger-store/src/store.rs`): the coverage contract; the sync status's runtime part;
process telemetry (`runtime_status`, `sync_progress`, `memory_stats`, `background_tasks`); the bulk
session marker; `network_identity`, `genesis_baseline`, `secondary_epoch_reward`; derive state
(`derive:*`) and the three derived aggregates' rows (derive scheduler and reset); the pending
reconciliation marker (`reorg_reconcile_pending`) and the deep-fork withdrawal of `live_cell_summary:current`;
the DAO tip summary's rows; and label import's rows (`token_labels`, `script_info`,
`script_versions` with their label / family indexes, `script_families`, `script_family_by_name`;
no `tokens` row: a token's row holds what the chain says, and label import keeps a curated label
in `token_labels` alone). Label metadata is not chain state: a rollback through a block journaled
before a label change restores that block's pre-change rows until the next import, but for a family
row's registry fields, which the rollback keeps as the row holds them (above). An entry marked
never-journaled is staged straight into the commit even by a journaled batch; the others are also
journaled by live batches in their block's scope.

An entry that covers a whole column family — the three derived aggregates and label import's seven
CFs, `script_versions` and `dao_live_agg` among them, which live batches also journal
(`script_info` and `token_labels` no batch journals) — names the **one
writer** it admits (`OutsideWriter`): the derive scheduler writes through
`StoreBatch::outside_journal(store, OutsideWriter::Derive)`, and `label_import::import_all` opens
`CkbadgerStore::outside_journal_scope(OutsideWriter::LabelImport)` for its direct writes (a scope
belongs to the thread that opened it and does not nest). Any other unjournaled write to those CFs —
an untagged batch, the other writer, a direct write outside the scope or from another thread — is
refused like an unlisted key. The two also-journaled `(cf, key prefix)` entries are bound the same
way: `live_cell_summary:current` to the deep-fork record (`OutsideWriter::DeepForkRecord`) and the
`stats_dao` open-day row (0x08) to the DAO tip summary (`OutsideWriter::DaoTipSummary`), each its
key's one unjournaled writer outside bulk sync. The never-journaled `(cf, key prefix)` entries name
narrow key ranges and admit any unjournaled writer.

The indexer turns on the **journal discipline** on its domain store before its first write
(`CkbadgerStore::enforce_journal_discipline`, `entry.rs`): from then on, outside bulk sync, an
unjournaled commit that writes a `Journal`-class key no entry covers fails with the CF and key, on
every commit path — `StoreBatch` (each write is checked as it is staged; the refused batch writes
nothing), the store's direct `put_cf` / `delete_cf`, and range deletes. A raw `WriteBatch` cannot be
checked, so it is refused under the discipline; the rollback core's own write (the rollback itself)
is the one raw write it allows. The rollback property suite drives every path under the discipline.

### Coverage floor (rebuild-required below it)

The journal is pruned behind a moving floor, and the store states how far back it can still roll:
`sync_meta` → `entity_stats_undo_contract` (`EntityStatsUndoContract { version,
coverage_floor_block, updated_at_block }`).

- Every live commit advances `coverage_floor_block` to
  `committed_tip - ENTITY_STATS_UNDO_RETAIN_BLOCKS` (1000) and deletes every journal row of the
  blocks it leaves behind (one range delete) in the same batch, so the floor and its deletions are
  never separately durable. `committed_tip` is the durable tip the batch builds on (the block before
  its first block), because the prune sees only committed rows; a batch longer than 1000 blocks
  leaves its own below-floor rows to the next batch (POSTMORTEM IDX-012). The floor never moves
  down.
- The contract describes which journal rows exist, so it is written **outside** the journal
  (`StoreBatch::put_entity_stats_undo_contract` stages it straight into the commit; the overlay
  refuses the key and the rollback refuses a journal row that names it): rolling back the block
  that advanced the floor leaves the floor where the prune put it.
- A rollback target **below** the floor fails with a rebuild-required error at **all three** entry
  points rather than deleting the rolled-back blocks' headers and transactions while every
  journaled row keeps their effects, which the re-sync would then apply a second time.
- A live reorg on a store with **no** contract at all is likewise refused; startup already rejects
  any non-empty store without one.

There is no repair path here on purpose: fabricating a row the store cannot reconstruct is exactly
the silent repair this design removes.

**Bulk → live handoff.** Bulk sync records no journal, so the first floor is the **handoff tip** —
the last block bulk actually wrote, not the chain tip it was racing. Live sync then has
`bulk_sync_threshold` blocks in which to build coverage before a legal shallow fork could reach
below the floor, which is why `indexer.bulk_sync_threshold >= DEEP_FORK_DEPTH` (36) is validated at
config load (`test_bulk_sync_threshold_below_deep_fork_depth_is_rejected`). The generated
`config.toml` writes 1000. See `docs/prompts/BULK_SYNC.md` rule 12.

### Derived aggregates (journaled, or reset)

`dao_live_agg`, `object_collection_activity_count` and `bit_cell_by_account` are the indexer's
background-derived aggregates (`docs/STORE_SCHEMA.md` → Derived Aggregates). Their live maintenance
writes every row per block through the journal like any `Journal` CF, so a rollback restores them
exactly — but only rows that were exact when their entries were recorded. Before every rollback
`derive::invalidate_for_rollback(target)` therefore resets:

- a derivation still **running**, by any rollback that removes a block (its rows mix snapshot
  contributions with live deltas, and rebuild chunks are not journaled);
- a **complete** derivation when `target` is below `completed_at_tip`, the tip at which its last
  rebuild chunk committed; at or above it, the journal owns the rollback.

A reset (`NotStarted` + range delete of the CF) commits before the journal rollback, together with
the deletion of the journal entries above the target of every aggregate the journal does not own —
the reset ones and any that are not maintained (not started, or left `Failed`) — so the rollback
cannot write stale rows into a cleared CF, and a crash anywhere in the rollback leaves the
aggregate reset and empty, never half-restored. The scheduler derives it again; meanwhile the API
serves the fields it feeds as unknown (`null`, or `503 derive_pending` for `/dao/evidence` and
`/dao/depositors`).

### The pin: the rollback property suite

`crates/indexer/tests/rollback_property.rs` writes one chain through the real live path — Spore
cluster and Spore, xUDT, mNFT, did:ckb, `.bit`, `.cell`, NervosDAO deposit / request / completion,
Fiber open / close, UTC+8 day and UTC hour boundaries, a data cell created and consumed above the
fork — rolls it back through `execute_reorg`, and requires every domain CF to be byte-equal, key by
key, to a store that synced only to the fork point with the same batch boundaries (the journal
among them, each row under its stored key `block ‖ sequence`; left out of the comparison are the
volatile `sync_meta` keys and the reorg event record, and wall-clock fields are normalised):
single-block batches, forks inside multi-block batches, 36 blocks deep, derived aggregates
`Running` or `Complete` above and below the target, the open-day DAO snapshot at forks inside
batches, and plain transfer chains. The rolled-back store must then replay to the tip byte-equal.
The suite does not know which mechanism restores a row, only that every row is restored; a change
to any writer or to the rollback is checked against it.

### Key Insights

1. One mechanism, chosen per CF by its key layout: a new `Journal` CF needs no rollback code — its
   live writer only has to write in a block scope, which the batch enforces.
2. The append-only store contains only `CF_CELLS` (immutable cell payloads). All other CFs (activities, addr_txs, collection activities, indexes, stats) are in the domain store.
3. In normal sync, append-store keys (`CF_CELLS`) are expected to be first-write-only; if a key already exists, that is an upstream bug signal. Duplicate append key writes are treated as correctness violations and should fail immediately.
