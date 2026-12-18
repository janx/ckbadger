# Indexer

Instructions for AI agents working under `crates/indexer/`. This file loads only when working in this directory; project-wide rules (store boundaries, sync policies, CKB domain) are in the root `CLAUDE.md`, and bulk sync follows `docs/prompts/BULK_SYNC.md`.

## Pipeline Configuration

| Parameter               | Default | Description                             |
| ----------------------- | ------- | --------------------------------------- |
| `bulk_sync_threshold`   | `1000`  | Blocks behind tip to treat as bulk sync |
| `poll_interval_ms`      | `1000`  | Live sync new-block poll interval (ms)  |
| `bulk_memory_budget_gb` | auto    | Optional whole-indexer bulk memory cap  |

Bulk-build mode uses a `BottleneckController` (`crates/indexer/src/sync/bottleneck.rs`) with two independent dimensions: (1) batch sizing via build-time band + build/IO overlap — primary objective is build time in [2s, 5s]; below band → grow, above band → shrink; IO wait (recv + flush) is excluded from the band check because shrinking batch size cannot reduce IO-bound time; in-band the controller grows while build > IO (IO headroom exists), holds when IO ≥ build (physical limit); (2) I/O resources governed by waste classification (recv wait vs flush wait) adjusting `fetch_threads` and `bg_jobs`. Drain uses `drain_by_cells(target_cells, max_batch_bytes)` with cell count as primary budget and RAM-derived bytes as safety cap. Prefetch fill estimate uses actual cell density from the buffer (`cell_density()`) instead of hardcoded assumptions. Channel depths (prefetch + flush) are derived from system RAM.
