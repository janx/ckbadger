//! B-0 · the rollback property (store refactor lane B).
//!
//! Write blocks through the real live path (`parse_blocks_parallel` → the
//! parser's `precompute_live_batch` → `Indexer::write_parsed_batch`), roll
//! back through the live reorg entry point (`BatchWriter::execute_reorg`), and
//! the domain store must be byte-equal, CF by CF and key by key, to a store
//! that synced only up to the fork point with the same batch boundaries.
//!
//! This is the single regression net for every rollback mechanism: it does
//! not know which mechanism restores a row, only that every row is restored.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::sync::Arc;

use ckbadger_indexer::rpc::{
    BlockResponseWithCycles, BlockView, CellInput, CellOutput, HeaderView, OutPoint, Script,
    TransactionView, UncleBlockView,
};
use ckbadger_indexer::sync::live_test_support::{
    indexer_with_stores, reorg_to, restart, startup_label_import, write_live_batch,
    write_live_batches_parsed_ahead,
};
use ckbadger_indexer::sync::Indexer;
use ckbadger_store::derive_ops::{DeriveMeta, DeriveState};
use ckbadger_store::keys::{self, sync_meta_keys};
use ckbadger_store::{CkbadgerStore, DOMAIN_CFS};

// ---------------------------------------------------------------------------
// The dump
// ---------------------------------------------------------------------------

/// `sync_meta` keys that are not chain state and are skipped by the dump.
/// Each is either process runtime telemetry or the record of the rollback
/// itself, so it legitimately differs between a rolled-back store and one that
/// never saw the orphaned blocks.
const VOLATILE_SYNC_META: &[(&[u8], &str)] = &[
    (
        sync_meta_keys::RUNTIME_STATUS,
        "process runtime telemetry (phase, pid, timestamps), rewritten by the running indexer",
    ),
    (
        sync_meta_keys::SYNC_RUNTIME,
        "the sync status's runtime part (run start, last sync time, rate, deep-fork state), \
         written outside the journal",
    ),
    (
        sync_meta_keys::MEMORY_STATS,
        "RocksDB / process memory samples, wall-clock dependent",
    ),
    (
        sync_meta_keys::SYNC_PROGRESS,
        "throughput telemetry for the TUI, wall-clock dependent",
    ),
    (
        sync_meta_keys::BACKGROUND_TASKS,
        "progress mirror of background tasks for the TUI / pipeline page",
    ),
    (
        sync_meta_keys::REORG_RECONCILE_PENDING,
        "names the reorg:* event this rollback recorded, awaiting replay; part of the event record",
    ),
];

/// A derivation's start / finish wall-clock times are telemetry; its state,
/// version and run counter are compared.
fn normalize_derive_meta(value: &[u8]) -> Vec<u8> {
    let mut meta: DeriveMeta = bincode::deserialize(value).expect("decode derive meta");
    meta.started_at_ms = None;
    meta.finished_at_ms = None;
    bincode::serialize(&meta).expect("encode derive meta")
}

/// The dump's normalisation of one `sync_meta` value (wall-clock fields),
/// applied alike to rows read from a store and to values the journal oracle
/// writes back.
fn normalize_sync_meta(key: &[u8], value: &[u8]) -> Vec<u8> {
    if key.starts_with(sync_meta_keys::DERIVE_META_PREFIX) {
        normalize_derive_meta(value)
    } else {
        value.to_vec()
    }
}

/// A journal entry of a `sync_meta` key carries the key's previous value,
/// which holds the same wall-clock fields as the row itself (the previous
/// batch's `sync_status.last_synced_at`, ...): normalise it the same way.
/// Every undo-log row is a journal row (the store's journal value codec).
fn normalize_undo_entry(key: &[u8], value: &[u8]) -> Vec<u8> {
    let (block, seq) = ckbadger_store::keys::decode_reorg_undo_log_key(key);
    assert!(
        ckbadger_store::keys::UndoSeqScope::Journal.owns(seq),
        "undo-log row at block {block} seq {seq:#x} is not a journal row"
    );
    let entry = ckbadger_store::decode_journal_value(value).expect("decode a journal row");
    match entry.previous {
        Some(previous) if entry.cf == ckbadger_store::CF_SYNC_META => {
            ckbadger_store::encode_journal_value(
                entry.cf,
                entry.key,
                Some(&normalize_sync_meta(entry.key, previous)),
            )
            .expect("encode a journal row")
        }
        _ => value.to_vec(),
    }
}

pub(crate) type Dump = BTreeMap<(&'static str, Vec<u8>), Vec<u8>>;

/// Every row of every domain CF, minus the volatile `sync_meta` keys.
///
/// `reorg_undo_log_by_block` is compared RAW, key by key: a row under its
/// stored key, `block ‖ sequence`. A block's rows are numbered in the order
/// of (cf, key) (`BlockOverlay::finish`), so two stores whose blocks journal
/// the same entries hold them under the same keys; a row that changes its
/// number is a difference here. (The journal was compared per block as a
/// sorted set of entries while the numbers followed the order the batch's
/// writers wrote in.) Every comparison of two dumps in this file is of
/// stores written with the SAME batch plan; no comparison across plans
/// includes the journal, whose rows depend on where the batches are cut.
/// A value is normalised only as a `sync_meta` row is: the wall-clock
/// fields of a previous value ([`normalize_undo_entry`]).
pub(crate) fn dump_domain(store: &CkbadgerStore) -> Dump {
    let mut dump = Dump::new();
    for &cf in DOMAIN_CFS {
        // The reorg event history (`reorg_events`, `reorg:<ms>:<uuid>`) is
        // the record of the rollback itself, never chain state.
        if cf == ckbadger_store::CF_REORG_EVENTS {
            continue;
        }
        for row in store.iterator_cf(store.cf(cf), rocksdb::IteratorMode::Start) {
            let (key, value) = row.expect("iterate domain CF");
            let mut value = value.to_vec();
            if cf == ckbadger_store::CF_REORG_UNDO_LOG_BY_BLOCK {
                dump.insert((cf, key.to_vec()), normalize_undo_entry(&key, &value));
                continue;
            }
            if cf == ckbadger_store::CF_SYNC_META {
                if VOLATILE_SYNC_META
                    .iter()
                    .any(|(volatile, _)| key.as_ref() == *volatile)
                {
                    continue;
                }
                value = normalize_sync_meta(&key, &value);
            }
            dump.insert((cf, key.to_vec()), value);
        }
    }
    dump
}

fn render_key(cf: &str, key: &[u8]) -> String {
    if cf == ckbadger_store::CF_SYNC_META && key.iter().all(|b| b.is_ascii_graphic()) {
        format!("{cf}:{}", String::from_utf8_lossy(key))
    } else {
        format!("{cf}:0x{}", hex::encode(key))
    }
}

/// Compare two dumps, listing every differing row (CF, key, both values)
/// rather than the first.
pub(crate) fn compare_dumps(actual: &Dump, expected: &Dump, context: &str) -> Result<(), String> {
    let mut diffs = Vec::new();
    for ((cf, key), value) in actual {
        match expected.get(&(*cf, key.clone())) {
            None => diffs.push(format!(
                "  extra    {} = 0x{}",
                render_key(cf, key),
                hex::encode(value)
            )),
            Some(other) if other != value => diffs.push(format!(
                "  changed  {}\n           actual   0x{}\n           expected 0x{}",
                render_key(cf, key),
                hex::encode(value),
                hex::encode(other)
            )),
            Some(_) => {}
        }
    }
    for ((cf, key), value) in expected {
        if !actual.contains_key(&(*cf, key.clone())) {
            diffs.push(format!(
                "  missing  {} = 0x{}",
                render_key(cf, key),
                hex::encode(value)
            ));
        }
    }
    if diffs.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{context}: {} row(s) differ from the expected store:\n{}",
            diffs.len(),
            diffs.join("\n")
        ))
    }
}

// ---------------------------------------------------------------------------
// Stores and runs
// ---------------------------------------------------------------------------

pub(crate) struct Stores {
    pub(crate) domain: Arc<CkbadgerStore>,
    pub(crate) _append: Arc<CkbadgerStore>,
    pub(crate) indexer: Indexer,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
}

/// A domain + append-only store pair with the genesis constants an indexer
/// persists at startup, and no indexer: a fixture store, written directly.
pub(crate) struct FixtureStores {
    pub(crate) domain: Arc<CkbadgerStore>,
    pub(crate) _append: Arc<CkbadgerStore>,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
}

/// The genesis constants an indexer persists before its first write
/// (`entry.rs`): the genesis baseline and the consensus secondary epoch
/// reward.
#[derive(Debug, Clone)]
pub(crate) struct GenesisConstants {
    pub(crate) baseline: ckbadger_store::GenesisBaseline,
    pub(crate) secondary_epoch_reward: u64,
}

impl GenesisConstants {
    /// The synthetic chains' constants of this file.
    fn fixture() -> Self {
        Self {
            baseline: ckbadger_store::GenesisBaseline {
                total_issuance: GENESIS_C as i128,
                burnt: 0,
                virtual_occupied: 0,
            },
            secondary_epoch_reward: SECONDARY_EPOCH_REWARD,
        }
    }
}

fn open_fixture_stores() -> FixtureStores {
    open_fixture_stores_with(&GenesisConstants::fixture())
}

/// [`open_fixture_stores`] with `genesis`'s constants (a recorded chain's).
pub(crate) fn open_fixture_stores_with(genesis: &GenesisConstants) -> FixtureStores {
    let domain_dir = tempfile::tempdir().unwrap();
    let append_dir = tempfile::tempdir().unwrap();
    let domain = Arc::new(CkbadgerStore::open_domain(domain_dir.path()).unwrap());
    let append = Arc::new(CkbadgerStore::open_append_only(append_dir.path()).unwrap());
    domain.set_genesis_baseline(&genesis.baseline).unwrap();
    domain
        .set_secondary_epoch_reward(genesis.secondary_epoch_reward)
        .unwrap();
    FixtureStores {
        domain,
        _append: append,
        _dirs: (domain_dir, append_dir),
    }
}

/// The stores the property runs on, driven by an indexer (under the journal
/// discipline, as in production).
pub(crate) fn open_stores() -> Stores {
    open_stores_on(NETWORK)
}

/// The batches of `plan` that hold blocks of `from..=upto`, each truncated
/// to that range (a batch that crosses `upto` ends there, exactly like a store
/// whose tip stopped at `upto`).
fn plan_batches(
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    from: usize,
    upto: usize,
) -> Vec<Vec<BlockResponseWithCycles>> {
    plan.iter()
        .filter_map(|range| {
            let start = (*range.start()).max(from);
            let end = (*range.end()).min(upto);
            (start <= end).then(|| chain[start..=end].to_vec())
        })
        .collect()
}

/// Write `chain[..=upto]` as the pipeline does when its parser runs ahead of
/// its writer: every batch of `plan` parsed before any is written
/// (`write_live_batches_parsed_ahead`, re-sync round C, R2).
pub(crate) async fn sync_prefix_parsed_ahead(
    stores: &Stores,
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    upto: usize,
) -> Result<(), String> {
    write_live_batches_parsed_ahead(&stores.indexer, plan_batches(chain, plan, 0, upto))
        .await
        .map_err(|e| format!("the live path, every batch parsed before any is written: {e:#}"))
}

/// Re-sync round C, R2: the parser stage runs ahead of the writer (the
/// pipeline's channels hold 16 batches), so a batch is parsed before the
/// batches before it are written. The store the live path writes with every
/// batch of `plan` parsed before any is written must be the store it writes
/// batch by batch, whole (every domain row and every `CF_CELLS` payload).
async fn parsed_ahead_property(
    network: &str,
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    tip: usize,
) -> Result<(), String> {
    let in_turn = open_stores_on(network);
    sync_prefix(&in_turn, chain, plan, 0, tip).await;
    let ahead = open_stores_on(network);
    sync_prefix_parsed_ahead(&ahead, chain, plan, tip).await?;
    compare_dumps(
        &dump_domain(&ahead.domain),
        &dump_domain(&in_turn.domain),
        &format!("to {tip}: every batch parsed before any is written vs batch by batch"),
    )?;
    if cell_payloads(&ahead._append) != cell_payloads(&in_turn._append) {
        return Err(format!(
            "to {tip}: CF_CELLS, every batch parsed before any is written vs batch by batch"
        ));
    }
    Ok(())
}

/// Write `chain[..=upto]` as live batches following `plan` (inclusive block
/// ranges in order, covering the chain from 0); a batch that crosses `upto` is
/// truncated there, exactly like a store whose tip stopped at `upto`.
pub(crate) async fn sync_prefix(
    stores: &Stores,
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    from: usize,
    upto: usize,
) {
    for range in plan {
        let start = (*range.start()).max(from);
        let end = (*range.end()).min(upto);
        if start > end {
            continue;
        }
        write_live_batch(&stores.indexer, chain[start..=end].to_vec())
            .await
            .unwrap_or_else(|e| panic!("live batch {start}-{end}: {e:#}"));
    }
}

/// The property, in both forms:
/// - rolled back from `tip` to `fork` equals a store that synced only to
///   `fork` with the same batch boundaries;
/// - replaying `fork+1..=tip` on the rolled-back store equals the store
///   before the rollback (the rolled-back store is a correct base to sync on).
async fn rollback_property(
    network: &str,
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    tip: usize,
    fork: usize,
) -> Result<(), String> {
    rollback_property_with_derive_on(network, chain, plan, tip, fork, None).await
}

/// When the background derivation of the three derived aggregates runs,
/// relative to the chain.
#[derive(Clone, Copy)]
enum Derive {
    /// Derived to completion right after block `at` committed.
    CompleteAt(usize),
    /// The first aggregate's rebuild started (one chunk) after block `at`.
    RunningAt(usize),
}

fn run_derive(stores: &Stores, derive: Derive) {
    match derive {
        Derive::CompleteAt(_) => {
            let states = ckbadger_indexer::derive::derive_to_completion(&stores.domain)
                .expect("derive to completion");
            assert!(
                states
                    .iter()
                    .all(|(_, state)| matches!(state, DeriveState::Complete { .. })),
                "{states:?}"
            );
        }
        Derive::RunningAt(_) => {
            let mut scheduler =
                ckbadger_indexer::derive::DeriveScheduler::new(&stores.domain).with_chunk_rows(1);
            scheduler.normalize_on_startup().expect("normalize derive");
            scheduler.step().expect("start the first derivation");
            let running = ckbadger_indexer::derive::registry()
                .iter()
                .filter_map(|aggregate| {
                    stores
                        .domain
                        .get_derive_meta(aggregate.id().name)
                        .unwrap()
                        .filter(|meta| matches!(meta.state, DeriveState::Running { .. }))
                })
                .count();
            assert_eq!(running, 1, "exactly the first aggregate is Running");
        }
    }
}

/// Sync `from..=upto`, running `derive` once the chain reaches its block.
async fn sync_with_derive(
    stores: &Stores,
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    upto: usize,
    derive: Option<Derive>,
) {
    match derive {
        Some(Derive::CompleteAt(at) | Derive::RunningAt(at)) if at <= upto => {
            sync_prefix(stores, chain, plan, 0, at).await;
            run_derive(stores, derive.unwrap());
            sync_prefix(stores, chain, plan, at + 1, upto).await;
        }
        _ => sync_prefix(stores, chain, plan, 0, upto).await,
    }
}

/// The derived-aggregate rule: a rollback resets a `Running` derivation, and
/// a `Complete` one whose `completed_at_tip` is above the target. A reset
/// aggregate is `NotStarted` with an empty CF; the reference store never
/// derived, so those rows and metas are checked here and left out of the
/// comparison.
fn aggregates_reset(derive: Option<Derive>, fork: usize) -> bool {
    match derive {
        Some(Derive::RunningAt(at)) => fork >= at,
        Some(Derive::CompleteAt(at)) => fork < at,
        None => false,
    }
}

fn assert_aggregates_reset(store: &CkbadgerStore) -> Result<(), String> {
    for aggregate in ckbadger_indexer::derive::registry() {
        let id = aggregate.id();
        let meta = store.get_derive_meta(id.name).unwrap();
        if !matches!(
            meta.as_ref().map(|m| &m.state),
            None | Some(DeriveState::NotStarted)
        ) {
            return Err(format!(
                "{} is not reset after the rollback: {meta:?}",
                id.name
            ));
        }
        if store
            .iterator_cf(store.cf(id.cf_name), rocksdb::IteratorMode::Start)
            .next()
            .is_some()
        {
            return Err(format!("{} rows survive the reset", id.cf_name));
        }
    }
    Ok(())
}

fn without_aggregates(mut dump: Dump) -> Dump {
    let cfs: Vec<&str> = ckbadger_indexer::derive::registry()
        .iter()
        .map(|aggregate| aggregate.id().cf_name)
        .collect();
    dump.retain(|(cf, key), _| {
        !cfs.contains(cf)
            && !(*cf == ckbadger_store::CF_SYNC_META
                && key.starts_with(sync_meta_keys::DERIVE_META_PREFIX))
    });
    dump
}

async fn rollback_property_with_derive(
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    tip: usize,
    fork: usize,
    derive: Option<Derive>,
) -> Result<(), String> {
    rollback_property_with_derive_on(NETWORK, chain, plan, tip, fork, derive).await
}

/// [`rollback_property_with_derive`] on the stores of `network` (re-sync
/// round B, round 2: the testnet P2WSH chain): [`rolled_back_on`], then the
/// replay of `fork+1..=tip` under the same plan equals the store before the
/// rollback, the journal included.
async fn rollback_property_with_derive_on(
    network: &str,
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    tip: usize,
    fork: usize,
    derive: Option<Derive>,
) -> Result<(), String> {
    let Some((rolled, at_tip)) = rolled_back_on(network, chain, plan, tip, fork, derive).await?
    else {
        // A reset aggregate is derived again by the scheduler; the replay
        // check below needs the store as it was, so it is skipped.
        return Ok(());
    };
    sync_prefix(&rolled, chain, plan, fork + 1, tip).await;
    compare_dumps(
        &dump_domain(&rolled.domain),
        &at_tip,
        &format!("replay {} ..= {tip} after rollback to {fork}", fork + 1),
    )
}

/// The rollback half of the property: `chain` synced to `tip` under `plan`
/// and rolled back to `fork` equals, byte for byte (the journal included), a
/// store that synced only to `fork` with the same batch boundaries. The
/// rolled-back stores and the dump of the store at `tip`, for the replay;
/// `None` when the rollback reset a derived aggregate (the replay is then
/// skipped). Split out of [`rollback_property_with_derive_on`] by lane "the
/// `.bit` collection row says what its items' cells did", round 4, V1, so a
/// replay that cuts a two-day batch can be compared in its own way
/// ([`rollback_property_across_a_day_inside_a_batch`]).
async fn rolled_back_on(
    network: &str,
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    tip: usize,
    fork: usize,
    derive: Option<Derive>,
) -> Result<Option<(Stores, Dump)>, String> {
    let rolled = open_stores_on(network);
    sync_with_derive(&rolled, chain, plan, tip, derive).await;
    let at_tip = dump_domain(&rolled.domain);
    reorg_to(&rolled.indexer, fork as i64)
        .await
        .map_err(|e| format!("rollback {tip} -> {fork}: {e:#}"))?;

    let reference = open_stores_on(network);
    sync_with_derive(&reference, chain, plan, fork, derive).await;
    if aggregates_reset(derive, fork) {
        assert_aggregates_reset(&rolled.domain)?;
        compare_dumps(
            &without_aggregates(dump_domain(&rolled.domain)),
            &without_aggregates(dump_domain(&reference.domain)),
            &format!("rollback {tip} -> {fork} (aggregates reset)"),
        )?;
        return Ok(None);
    }
    compare_dumps(
        &dump_domain(&rolled.domain),
        &dump_domain(&reference.domain),
        &format!("rollback {tip} -> {fork}"),
    )?;
    Ok(Some((rolled, at_tip)))
}

/// The UTC+8 day of `block` (its header's timestamp: the block's chain-time day
/// on a chain whose timestamps rise, as `identity_row_actions_chain`'s do, the
/// one chain it is used with; nothing in `ChainBuilder` enforces it).
fn block_day(block: &BlockResponseWithCycles) -> u32 {
    let time =
        u64::from_str_radix(block.block.header.timestamp.trim_start_matches("0x"), 16).unwrap();
    keys::stats_day_yyyymmdd(time as i64).unwrap()
}

/// The sealer block of the two-day batch of `plan` that a replay from
/// `fork + 1` cuts: the batch holds `fork` and `fork + 1` and blocks of two
/// UTC+8 days, and its sealer is its first block of the later day. `None`
/// when the replay cuts no batch, or cuts a batch of one day.
fn sealer_of_the_cut_two_day_batch(
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    fork: usize,
) -> Option<usize> {
    let batch = plan
        .iter()
        .find(|batch| batch.contains(&fork) && batch.contains(&(fork + 1)))?;
    let first_day = block_day(&chain[*batch.start()]);
    batch
        .clone()
        .find(|&block| block_day(&chain[block]) != first_day)
}

/// The rollback property for a plan whose live batches may hold two UTC+8
/// days, for a fork at every block of `forks` (lane "the `.bit` collection
/// row says what its items' cells did", round 4, V1), with what holds of it
/// by design:
/// - the parser ahead of the writer writes the store the writer writes in
///   turn, and the rollback half ([`rolled_back_on`]) byte for byte, the
///   journal included;
/// - the replay: for a fork whose replay cuts no two-day batch, the whole
///   dump equals the store before the rollback, as in
///   [`rollback_property_with_derive_on`]; for a fork whose replay cuts one
///   (any fork inside the batch: under two blocks a batch, its block of the
///   earlier day), every domain row
///   outside `reorg_undo_log_by_block` equals it, and every journal row that
///   differs is a row of the batch's sealer block.
///
/// The sealer's journal may differ by design (`docs/prompts/REORG_HANDLING.md`,
/// "Numbered by key", and "Tip summaries and the counters journaled per
/// block"): a batch that holds blocks of a day and of a later one writes the
/// sealed day's DAO snapshot row (`stats_dao` `0x08 ‖ day`) in the sealer
/// block's scope, journaled; the replayed batch that starts at the sealer
/// holds one day and writes no sealed row, the row standing as the tip
/// summary left it (`write_dao_daily_snapshots`,
/// `refresh_latest_dao_statistics`). Held on its own by
/// `protocol_chain_journal_is_one_byte_string_every_time_the_live_path_writes_it`
/// and `the_open_day_dao_snapshot_is_a_function_of_the_tip`.
async fn assert_rollback_properties_across_days_inside_batches(
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    tip: usize,
    forks: &[usize],
) {
    let mut failures = Vec::new();
    if let Err(report) = parsed_ahead_property(NETWORK, chain, plan, tip).await {
        failures.push(report);
    }
    for &fork in forks {
        if let Err(report) =
            rollback_property_across_a_day_inside_a_batch(chain, plan, tip, fork).await
        {
            failures.push(report);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// One fork of [`assert_rollback_properties_across_days_inside_batches`].
async fn rollback_property_across_a_day_inside_a_batch(
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    tip: usize,
    fork: usize,
) -> Result<(), String> {
    let (rolled, at_tip) = rolled_back_on(NETWORK, chain, plan, tip, fork, None)
        .await?
        .expect("no derivation runs, so no aggregate is reset");
    sync_prefix(&rolled, chain, plan, fork + 1, tip).await;
    let replayed = dump_domain(&rolled.domain);
    let context = format!("replay {} ..= {tip} after rollback to {fork}", fork + 1);
    let Some(sealer) = sealer_of_the_cut_two_day_batch(chain, plan, fork) else {
        return compare_dumps(&replayed, &at_tip, &context);
    };
    let journal = |cf: &str| cf == ckbadger_store::CF_REORG_UNDO_LOG_BY_BLOCK;
    let outside_journal = |dump: &Dump| -> Dump {
        dump.iter()
            .filter(|((cf, _), _)| !journal(cf))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    };
    compare_dumps(
        &outside_journal(&replayed),
        &outside_journal(&at_tip),
        &format!("{context} (the cut two-day batch's sealer {sealer}), outside the journal"),
    )?;
    let journal_keys: std::collections::BTreeSet<&Vec<u8>> = replayed
        .keys()
        .chain(at_tip.keys())
        .filter(|(cf, _)| journal(cf))
        .map(|(_, key)| key)
        .collect();
    let elsewhere: Vec<String> = journal_keys
        .into_iter()
        .filter(|key| {
            let row = (ckbadger_store::CF_REORG_UNDO_LOG_BY_BLOCK, (*key).clone());
            replayed.get(&row) != at_tip.get(&row)
        })
        .filter(|key| keys::decode_reorg_undo_log_key(key).0 != sealer as i64)
        .map(|key| format!("0x{}", hex::encode(key)))
        .collect();
    if elsewhere.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{context}: journal rows outside the cut batch's sealer block {sealer} differ: {}",
            elsewhere.join(", ")
        ))
    }
}

async fn assert_rollback_property(
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    tip: usize,
    fork: usize,
) {
    assert_rollback_properties(chain, plan, tip, &[fork]).await;
}

/// Every fork of `forks`, reporting all failing forks together.
async fn assert_rollback_properties(
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    tip: usize,
    forks: &[usize],
) {
    assert_rollback_properties_on(NETWORK, chain, plan, tip, forks).await;
}

/// [`assert_rollback_properties`] on the stores of `network`.
async fn assert_rollback_properties_on(
    network: &str,
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    tip: usize,
    forks: &[usize],
) {
    let mut failures = Vec::new();
    if let Err(report) = parsed_ahead_property(network, chain, plan, tip).await {
        failures.push(report);
    }
    for &fork in forks {
        if let Err(report) = rollback_property(network, chain, plan, tip, fork).await {
            failures.push(report);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

// ---------------------------------------------------------------------------
// The senders bit through a rollback (resync/int, step 2)
// ---------------------------------------------------------------------------

/// Block `n`'s transfer as the domain store holds it: each party's lock
/// hash and whether it sent ([`ckbadger_store::types::TAG_INPUT`]).
fn transfer_senders(store: &CkbadgerStore, n: u64) -> Option<Vec<([u8; 32], bool)>> {
    let tag = 0x100 + n as u16;
    store
        .get_tx_actions(n as i64, 1, &tx_hash(tag))
        .unwrap()
        .map(|actions| {
            actions
                .participants
                .iter()
                .map(|p| match p.id {
                    ckbadger_store::types::ParticipantId::Lock(hash) => (hash, p.sent()),
                    other => panic!("block {n}: a transfer party named by {other:?}"),
                })
                .collect()
        })
}

/// The transfer chain's block `n` (1 ..) spends owner `n % 8 + 1`'s cell and
/// pays owner `(n % 8 + 1) % 8 + 1`, the change back to the spender: the
/// spender sent, the payee did not. Each lock hash is found as the one
/// party whose CKB fell (the spender's: its input less its change).
fn assert_transfer_senders(store: &CkbadgerStore, n: u64, context: &str) {
    let parties = transfer_senders(store, n)
        .unwrap_or_else(|| panic!("{context}: block {n}'s transfer has no TxActions row"));
    assert_eq!(parties.len(), 2, "{context}: block {n}: {parties:?}");
    let actions = store
        .get_tx_actions(n as i64, 1, &tx_hash(0x100 + n as u16))
        .unwrap()
        .unwrap();
    for p in &actions.participants {
        assert_eq!(
            p.sent(),
            p.ckb_delta < 0,
            "{context}: block {n}: the spender (its CKB fell) and only it sent: {:?}",
            actions.participants
        );
    }
}

/// The senders bit lives in the `TxActions` and addr_txs rows, which a
/// rollback deletes for the blocks it removes (`sync/undo.rs`): after rolling
/// back from 7 to 3 the rows of blocks 1 ..= 3 keep their senders, those of
/// 4 ..= 7 are gone, and the replay writes them again, senders and all, as the
/// property's byte comparison (both forms) holds over the bit.
#[tokio::test]
async fn a_rollback_keeps_and_restores_the_senders_bit() {
    let chain = transfer_chain(8);
    let plan = [0..=2, 3..=5, 6..=7];
    let stores = open_stores();
    sync_prefix(&stores, &chain, &plan, 0, 7).await;
    for n in 1..=7 {
        assert_transfer_senders(&stores.domain, n, "at tip 7");
    }
    reorg_to(&stores.indexer, 3).await.unwrap();
    for n in 1..=3 {
        assert_transfer_senders(&stores.domain, n, "rolled back to 3");
    }
    for n in 4..=7 {
        assert_eq!(
            transfer_senders(&stores.domain, n),
            None,
            "block {n} is rolled back"
        );
    }
    sync_prefix(&stores, &chain, &plan, 4, 7).await;
    for n in 1..=7 {
        assert_transfer_senders(&stores.domain, n, "replayed to 7");
    }
    assert_rollback_property(&chain, &plan, 7, 3).await;
}

// ---------------------------------------------------------------------------
// C7: the recognised type codes, both write paths and a rollback
// ---------------------------------------------------------------------------

/// C7 (resync/type-codes): the protocol chain's activity rows record the recognised type codes
/// that ran (its xUDT by data1, the Nervos DAO and did:ckb by type among them); the three shapes,
/// a store bulk-built to the tip, one synced live a block per batch and one synced live in one
/// batch (resync/final: the third shape added at the merge), hold byte-identical activity rows; and
/// a rollback keeps, removes and replays them as every other row (the rollback property, both
/// forms, over the chain whose rows carry them).
#[tokio::test]
async fn the_recognized_type_codes_are_written_alike_by_both_paths_and_survive_a_rollback() {
    use ckbadger_store::types::{decode_stored_tx_actions, TypeCode};
    let chain = protocol_chain(0);
    let plan = single_block_plan(chain.len());
    let tip = 16usize;
    let activity_rows = |store: &CkbadgerStore| -> Dump {
        dump_domain(store)
            .into_iter()
            .filter(|((cf, _), _)| *cf == ckbadger_store::CF_TX_ACTIONS)
            .collect()
    };

    let live = open_stores();
    sync_prefix(&live, &chain, &plan, 0, tip).await;
    let live_rows = activity_rows(&live.domain);
    let codes: std::collections::BTreeSet<TypeCode> = live_rows
        .values()
        .flat_map(|value| {
            decode_stored_tx_actions(value)
                .unwrap()
                .recognized_type_codes
        })
        .collect();
    let code = |hex: &str, hash_type: i16| TypeCode {
        code_hash: hex::decode(hex.trim_start_matches("0x"))
            .unwrap()
            .try_into()
            .unwrap(),
        hash_type,
    };
    for (name, expected) in [
        ("xUDT by data1", code(XUDT_CODE_HASH_DATA1, 2)),
        ("the Nervos DAO by type", code(DAO_CODE_HASH, 1)),
        ("did:ckb by type", code(DID_CKB_CODE_HASH, 1)),
    ] {
        assert!(
            codes.contains(&expected),
            "{name} is not recorded: {codes:?}"
        );
    }

    let FixtureStores {
        domain,
        _append: append,
        _dirs,
    } = open_fixture_stores();
    ckbadger_indexer::sync::bulk_build_into_stores_for_test(&domain, &append, &chain[..=tip])
        .unwrap_or_else(|e| panic!("bulk build to {tip}: {e:#}"));
    compare_dumps(
        &activity_rows(&domain),
        &live_rows,
        "bulk vs live activity rows",
    )
    .unwrap_or_else(|report| panic!("{report}"));

    let one_batch = open_stores();
    // one live batch: the whole chain as a single range of the plan
    let one_range: Vec<std::ops::RangeInclusive<usize>> = chunked_plan(chain.len(), chain.len());
    sync_prefix(&one_batch, &chain, &one_range, 0, tip).await;
    compare_dumps(
        &activity_rows(&one_batch.domain),
        &live_rows,
        "live in one batch vs live a block per batch activity rows",
    )
    .unwrap_or_else(|report| panic!("{report}"));

    assert_rollback_property(&chain, &plan, tip, 10).await;
}

// ---------------------------------------------------------------------------
// An item moved by one transaction is one hourly transfer, on both sync paths
// (lane "rvom harvest, re-sync set", round A, K1)
// ---------------------------------------------------------------------------

/// The item of each standard that one transaction of the protocol chain
/// moves, and the hourly transfer row the move counts: the standard, the
/// block of the move, the row's column family and its key.
///
/// - the Spore: block 6 spends its cell and creates it again under another
///   lock, in its cluster (`stats_spore`, the cluster's hour);
/// - the m-NFT token: block 9 does the same to the token (`stats_mnft`, its
///   class's hour);
/// - the `.bit` account: block 13 spends its AccountCell and creates the
///   account's cell under another lock (`stats_mnft`, the `.bit`
///   collection's hour).
///
/// The bulk sync counts each (`ObjectOwner::insert_spore`,
/// `insert_mnft_token`, `insert_dotbit`: the item's cell consumed by the
/// transaction that creates it again; for `.bit`, by another owner).
fn moved_item_hourly_rows(
    chain: &[BlockResponseWithCycles],
) -> [(&'static str, usize, &'static str, Vec<u8>); 3] {
    let hour = |block: usize| {
        let timestamp = &chain[block].block.header.timestamp;
        let ms = i64::from_str_radix(timestamp.trim_start_matches("0x"), 16).unwrap();
        ckbadger_common::stats_bucket::stats_hour_index(ms).unwrap()
    };
    let mut class_id = [0x15u8; 20].to_vec();
    class_id.extend_from_slice(&0u32.to_le_bytes());
    [
        (
            "Spore",
            6,
            ckbadger_store::CF_STATS_SPORE,
            keys::encode_spore_hourly_key(&[0x11; 32], hour(6)),
        ),
        (
            "m-NFT token",
            9,
            ckbadger_store::CF_STATS_MNFT,
            keys::encode_object_hourly_key(&class_id, hour(9)),
        ),
        (
            ".bit account",
            13,
            ckbadger_store::CF_STATS_MNFT,
            keys::encode_object_hourly_key(
                &ckbadger_store::types::DOTBIT_SENTINEL_COLLECTION,
                hour(13),
            ),
        ),
    ]
}

/// The rows of `stats_spore` and `stats_mnft`, whole.
fn object_stats_rows(store: &CkbadgerStore) -> Dump {
    dump_domain(store)
        .into_iter()
        .filter(|((cf, _), _)| {
            *cf == ckbadger_store::CF_STATS_SPORE || *cf == ckbadger_store::CF_STATS_MNFT
        })
        .collect()
}

/// K1: a Spore, an m-NFT token and a `.bit` account moved by one transaction
/// each count one hourly transfer of their collection, on the bulk sync and
/// on the live path alike: the named row holds 1 in the store the bulk sync
/// built and in the stores the live path wrote (a block per batch, and the
/// chain in one batch), and `stats_spore` and `stats_mnft` are the same,
/// whole, in the three.
///
/// The live path consumes a transaction's inputs before it inserts its
/// outputs, so the moved item's row was never live at the insert and the
/// live path counted nothing: after a bulk sync each collection's
/// `transfers24h` decayed to zero at the live tip.
#[tokio::test]
async fn an_item_moved_by_one_transaction_is_one_hourly_transfer_on_both_sync_paths() {
    let chain = protocol_chain(0);
    let tip = 16usize;

    let FixtureStores {
        domain: bulk,
        _append: append,
        _dirs,
    } = open_fixture_stores();
    ckbadger_indexer::sync::bulk_build_into_stores_for_test(&bulk, &append, &chain[..=tip])
        .unwrap_or_else(|e| panic!("bulk build to {tip}: {e:#}"));
    let bulk_rows = object_stats_rows(&bulk);

    let per_block = open_stores();
    sync_prefix(&per_block, &chain, &single_block_plan(chain.len()), 0, tip).await;
    let one_batch = open_stores();
    sync_prefix(
        &one_batch,
        &chain,
        &chunked_plan(chain.len(), chain.len()),
        0,
        tip,
    )
    .await;

    let one = 1i64.to_le_bytes().to_vec();
    let mut failures = Vec::new();
    for (standard, block, cf, key) in moved_item_hourly_rows(&chain) {
        assert_eq!(
            bulk_rows.get(&(cf, key.clone())),
            Some(&one),
            "fixture: the bulk sync counts the {standard} moved by block {block} once"
        );
        for (shape, live) in [
            ("a block per batch", &per_block),
            ("the chain in one batch", &one_batch),
        ] {
            let row = object_stats_rows(&live.domain).remove(&(cf, key.clone()));
            if row.as_ref() != Some(&one) {
                failures.push(format!(
                    "{standard} moved by block {block}, live ({shape}): {} holds {}, the bulk \
                     sync wrote 0x{}",
                    render_key(cf, &key),
                    row.map(|value| format!("0x{}", hex::encode(value)))
                        .unwrap_or_else(|| "no row".to_string()),
                    hex::encode(&one)
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));

    for (shape, live) in [
        ("a block per batch", &per_block),
        ("the chain in one batch", &one_batch),
    ] {
        compare_dumps(
            &object_stats_rows(&live.domain),
            &bulk_rows,
            &format!("stats_spore and stats_mnft, live ({shape}) vs the bulk sync"),
        )
        .unwrap_or_else(|report| panic!("{report}"));
    }
}

/// K1, the rollback: the block that moves the item wrote its hourly
/// transfer row in its own scope. With the store's tip at that block the row
/// holds 1; rolled back to the block before, the row is gone and the domain
/// store is byte-equal to a store that synced only that far; the block
/// replayed, the store is the one before the rollback again.
#[tokio::test]
async fn the_block_that_moves_an_item_rolls_its_hourly_transfer_back_byte_equal() {
    let chain = protocol_chain(0);
    let plan = single_block_plan(chain.len());
    let one = 1i64.to_le_bytes().to_vec();
    let mut failures = Vec::new();
    for (standard, block, cf, key) in moved_item_hourly_rows(&chain) {
        let rolled = open_stores();
        sync_prefix(&rolled, &chain, &plan, 0, block).await;
        let at_tip = dump_domain(&rolled.domain);
        if at_tip.get(&(cf, key.clone())) != Some(&one) {
            failures.push(format!(
                "{standard}: the live path at block {block} wrote {} for {}, not 1",
                at_tip
                    .get(&(cf, key.clone()))
                    .map(|value| format!("0x{}", hex::encode(value)))
                    .unwrap_or_else(|| "no row".to_string()),
                render_key(cf, &key)
            ));
            continue;
        }
        reorg_to(&rolled.indexer, block as i64 - 1)
            .await
            .unwrap_or_else(|e| panic!("{standard}: rollback {block} -> {}: {e:#}", block - 1));
        let rolled_back = dump_domain(&rolled.domain);
        assert_eq!(
            rolled_back.get(&(cf, key.clone())),
            None,
            "{standard}: the rollback of block {block} removes its hourly transfer row"
        );
        let reference = open_stores();
        sync_prefix(&reference, &chain, &plan, 0, block - 1).await;
        compare_dumps(
            &rolled_back,
            &dump_domain(&reference.domain),
            &format!("{standard}: rollback {block} -> {}", block - 1),
        )
        .unwrap_or_else(|report| panic!("{report}"));
        sync_prefix(&rolled, &chain, &plan, block, block).await;
        compare_dumps(
            &dump_domain(&rolled.domain),
            &at_tip,
            &format!("{standard}: replay of block {block} after its rollback"),
        )
        .unwrap_or_else(|report| panic!("{report}"));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// ---------------------------------------------------------------------------
// K1 beyond one move per standard (lane "rvom harvest, re-sync set", round A,
// part 3): two moves of one item in one block, an id created again after its
// consume, and a rollback inside a live batch of two moving blocks (an item
// re-created under another cluster or class is no chain shape: see the note
// on K1's shape 2 below)
// ---------------------------------------------------------------------------

const HOUR: u64 = 60 * MINUTE;

/// The items of [`moves_chain`]: a Spore of cluster A, an m-NFT token and a
/// `.bit` account.
const MOVES_CLUSTER_A: [u8; 32] = [0x41; 32];
const MOVES_SPORE_ID: [u8; 32] = [0x43; 32];
const MOVES_ISSUER_ID: [u8; 20] = [0x45; 20];
/// `moves.bit`'s DAS id (`blake2b("moves.bit")[..20]`): an AccountCellData
/// entity whose name does not hash to its id names no account (re-sync round
/// D, round 2, R2 (a)).
const MOVES_ACCOUNT_ID: [u8; 20] = [
    0x7e, 0xf0, 0x5e, 0x7b, 0x26, 0xb2, 0xe8, 0x5b, 0x25, 0xa2, 0xe1, 0x86, 0xbc, 0x85, 0xbb, 0x5e,
    0x9c, 0x41, 0xd6, 0x32,
];

/// The class of [`moves_chain`]'s m-NFT token: its issuer id and class index
/// 0, the first 24 bytes of the token's type args.
fn moves_class_id() -> Vec<u8> {
    let mut class_id = MOVES_ISSUER_ID.to_vec();
    class_id.extend_from_slice(&0u32.to_le_bytes());
    class_id
}

/// A chain that moves a Spore, an m-NFT token and a `.bit` account in the
/// shapes the one-move tests above do not hold, ten minutes past each UTC
/// hour from 15:00 UTC (a block's hour is its own but where said):
/// - 1 (hour 0): Spore cluster A; an m-NFT issuer and its class;
/// - 2 (hour 0): the Spore minted into A, the token, the account;
/// - 3 (hour 1): each item moved TWICE, by two transactions of the block,
///   the second spending the first's output (shape 1);
/// - 4 (hour 2): the Spore moved once more;
/// - 5 and 6 (both hour 3): each item moved once in each block (shape 4,
///   two moving blocks of one hour, so the rollback of the second leaves
///   the first's count in the same row);
/// - 7 (hour 4): each item consumed and created by no output of its
///   transaction (the Spore melts, the token burns, the account's cell is
///   spent to a plain cell);
/// - 8 (hour 5): each created again under its id, by a transaction that
///   consumes no item (shape 3);
/// - 9 (hour 6): each moved once (shape 3: the item created again moves as
///   any item).
///
/// Every move hands the item to a new lock and keeps its data whole. The
/// Spore contract's source (sporeprotocol/spore-contract, master,
/// `contracts/spore/src/entry.rs`, `process_transfer`) refuses a transfer
/// whose output's `SporeData` differs from its input's in any byte, the
/// cluster id included (`ModifySporePermanentField`); that every deployed
/// Spore binary is that source is not established. So the Spore's moves
/// here are ones that source admits. Block 8's creations again are not
/// (shape 3 says per standard what is known); the m-NFT and `.bit`
/// contracts were not read for the moves.
fn moves_chain() -> Vec<BlockResponseWithCycles> {
    let at = |hour: u64, minute: u64| T_EVENING + hour * HOUR + minute * MINUTE;
    let issuer_type = create_mnft_issuer_type_script(&format!("0x{}", hex::encode([0x44u8; 32])));
    let class_type = create_mnft_class_type_script(&MOVES_ISSUER_ID, 0);
    let token_type = create_mnft_token_type_script(&moves_class_id(), 0);
    let spore = |capacity: u64, owner: u8, cluster: &[u8; 32]| {
        typed(
            capacity,
            owner,
            create_spore_type_script(&MOVES_SPORE_ID),
            &create_spore_data("text/plain", b"moves", Some(cluster)),
        )
    };
    let token = |capacity: u64, owner: u8| {
        typed(
            capacity,
            owner,
            token_type.clone(),
            &create_mnft_token_data(&[0u8; 8], 0, 0),
        )
    };
    // Every AccountCell commits to the name witness's entity (round 3: the
    // read is the entity a cell commits to); a move without the witness
    // carries none.
    let account = |capacity: u64, owner: u8| {
        typed(
            capacity,
            owner,
            dotbit_type(),
            &dotbit_data_of(
                MOVES_ACCOUNT_ID,
                &encode_dotbit_account_cell_witness(&MOVES_ACCOUNT_ID, "moves.bit"),
            ),
        )
    };
    let named = || {
        vec![encode_dotbit_account_cell_witness(
            &MOVES_ACCOUNT_ID,
            "moves.bit",
        )]
    };
    let spend = |tag: u16, index: u32| vec![input(tx_hash(tag), index)];

    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..8).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    // 1: a cluster; an m-NFT issuer and its class.
    chain.push(
        at(0, 10),
        vec![
            tx(
                0x0101,
                vec![funding(0)],
                vec![
                    typed(
                        1_000,
                        0x01,
                        create_cluster_type_script(&MOVES_CLUSTER_A),
                        &create_cluster_data("Moves A", "moves"),
                    ),
                    plain(FUND - 1_001, 0x20),
                ],
                vec![],
            ),
            tx(
                0x0102,
                vec![funding(1)],
                vec![
                    typed(500, 0x01, issuer_type, &create_mnft_issuer_data(1, 0, None)),
                    typed(
                        500,
                        0x01,
                        class_type,
                        &create_mnft_class_data(100, 1, 0, "Moves", "moves"),
                    ),
                    plain(FUND - 1_001, 0x21),
                ],
                vec![],
            ),
        ],
    );
    // 2: the Spore into A, the token, the account.
    chain.push(
        at(0, 20),
        vec![
            tx(
                0x0201,
                vec![funding(2)],
                vec![
                    spore(1_000, 0x01, &MOVES_CLUSTER_A),
                    plain(FUND - 1_001, 0x22),
                ],
                vec![],
            ),
            tx(
                0x0202,
                vec![funding(3)],
                vec![token(1_000, 0x01), plain(FUND - 1_001, 0x23)],
                vec![],
            ),
            tx(
                0x0203,
                vec![funding(4)],
                vec![account(1_000, 0x01), plain(FUND - 1_001, 0x24)],
                named(),
            ),
        ],
    );
    // 3 (shape 1): each item moved twice in the block.
    chain.push(
        at(1, 10),
        vec![
            tx(
                0x0301,
                spend(0x0201, 0),
                vec![spore(999, 0x02, &MOVES_CLUSTER_A)],
                vec![],
            ),
            tx(
                0x0302,
                spend(0x0301, 0),
                vec![spore(998, 0x03, &MOVES_CLUSTER_A)],
                vec![],
            ),
            tx(0x0303, spend(0x0202, 0), vec![token(999, 0x02)], vec![]),
            tx(0x0304, spend(0x0303, 0), vec![token(998, 0x03)], vec![]),
            tx(0x0305, spend(0x0203, 0), vec![account(999, 0x02)], named()),
            tx(0x0306, spend(0x0305, 0), vec![account(998, 0x03)], named()),
        ],
    );
    // 4: the Spore moved once more, its data whole (in this block's place
    // stood a move into another cluster, which the Spore contract's source
    // refuses: see the note on K1's shape 2 below).
    chain.push(
        at(2, 10),
        vec![tx(
            0x0401,
            spend(0x0302, 0),
            vec![spore(997, 0x04, &MOVES_CLUSTER_A)],
            vec![],
        )],
    );
    // 5 and 6 (shape 4): each item moved once in each block, one hour.
    chain.push(
        at(3, 10),
        vec![
            tx(
                0x0501,
                spend(0x0401, 0),
                vec![spore(996, 0x05, &MOVES_CLUSTER_A)],
                vec![],
            ),
            tx(0x0502, spend(0x0304, 0), vec![token(997, 0x05)], vec![]),
            tx(0x0503, spend(0x0306, 0), vec![account(997, 0x05)], named()),
        ],
    );
    chain.push(
        at(3, 20),
        vec![
            tx(
                0x0601,
                spend(0x0501, 0),
                vec![spore(995, 0x06, &MOVES_CLUSTER_A)],
                vec![],
            ),
            tx(0x0602, spend(0x0502, 0), vec![token(996, 0x06)], vec![]),
            tx(0x0603, spend(0x0503, 0), vec![account(996, 0x06)], named()),
        ],
    );
    // 7: each item consumed, none created.
    chain.push(
        at(4, 10),
        vec![
            tx(0x0701, spend(0x0601, 0), vec![plain(994, 0x06)], vec![]),
            tx(0x0702, spend(0x0602, 0), vec![plain(995, 0x06)], vec![]),
            tx(0x0703, spend(0x0603, 0), vec![plain(995, 0x06)], vec![]),
        ],
    );
    // 8 (shape 3): each created again under its id, consuming no item.
    chain.push(
        at(5, 10),
        vec![
            tx(
                0x0801,
                vec![funding(5)],
                vec![
                    spore(1_000, 0x07, &MOVES_CLUSTER_A),
                    plain(FUND - 1_001, 0x25),
                ],
                vec![],
            ),
            tx(
                0x0802,
                vec![funding(6)],
                vec![token(1_000, 0x07), plain(FUND - 1_001, 0x26)],
                vec![],
            ),
            tx(
                0x0803,
                vec![funding(7)],
                vec![account(1_000, 0x07), plain(FUND - 1_001, 0x27)],
                named(),
            ),
        ],
    );
    // 9 (shape 3): each moved once.
    chain.push(
        at(6, 10),
        vec![
            tx(
                0x0901,
                spend(0x0801, 0),
                vec![spore(999, 0x08, &MOVES_CLUSTER_A)],
                vec![],
            ),
            tx(0x0902, spend(0x0802, 0), vec![token(999, 0x08)], vec![]),
            tx(0x0903, spend(0x0803, 0), vec![account(999, 0x08)], named()),
        ],
    );
    chain.blocks
}

/// The shapes of [`moves_chain`] that the tests below hold.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MoveShape {
    TwoMovesInOneBlock,
    IdCreatedAgain,
}

/// One named hourly transfer row of [`moves_chain`]: the shape, what the row
/// is, its column family, its key, and its count (`None`: no row).
type MovesRow = (MoveShape, &'static str, &'static str, Vec<u8>, Option<i64>);

/// The hourly transfer rows each shape of [`moves_chain`] writes (or must
/// not write), as the bulk sync counts them (`ObjectOwner::insert_spore`,
/// `insert_mnft_token`, `insert_dotbit`).
fn moves_chain_hourly_rows(chain: &[BlockResponseWithCycles]) -> Vec<MovesRow> {
    let hour = |block: usize| {
        let timestamp = &chain[block].block.header.timestamp;
        let ms = i64::from_str_radix(timestamp.trim_start_matches("0x"), 16).unwrap();
        ckbadger_common::stats_bucket::stats_hour_index(ms).unwrap()
    };
    let cluster = |cluster: &[u8; 32], block: usize| {
        (
            ckbadger_store::CF_STATS_SPORE,
            keys::encode_spore_hourly_key(cluster, hour(block)),
        )
    };
    let class = |block: usize| {
        (
            ckbadger_store::CF_STATS_MNFT,
            keys::encode_object_hourly_key(&moves_class_id(), hour(block)),
        )
    };
    let dotbit = |block: usize| {
        (
            ckbadger_store::CF_STATS_MNFT,
            keys::encode_object_hourly_key(
                &ckbadger_store::types::DOTBIT_SENTINEL_COLLECTION,
                hour(block),
            ),
        )
    };
    let row =
        |shape, what, (cf, key): (&'static str, Vec<u8>), count| (shape, what, cf, key, count);
    use MoveShape::*;
    vec![
        row(
            TwoMovesInOneBlock,
            "the Spore moved twice by block 3: cluster A's hour",
            cluster(&MOVES_CLUSTER_A, 3),
            Some(2),
        ),
        row(
            TwoMovesInOneBlock,
            "the m-NFT token moved twice by block 3: its class's hour",
            class(3),
            Some(2),
        ),
        row(
            TwoMovesInOneBlock,
            "the .bit account moved twice by block 3: the .bit collection's hour",
            dotbit(3),
            Some(2),
        ),
        row(
            IdCreatedAgain,
            "the Spore consumed by block 7: no transfer of its cluster in that hour",
            cluster(&MOVES_CLUSTER_A, 7),
            None,
        ),
        row(
            IdCreatedAgain,
            "the m-NFT token burnt by block 7: no transfer of its class in that hour",
            class(7),
            None,
        ),
        row(
            IdCreatedAgain,
            "the .bit account consumed by block 7: no transfer of the collection in that hour",
            dotbit(7),
            None,
        ),
        row(
            IdCreatedAgain,
            "the Spore created again under its id by block 8: no transfer",
            cluster(&MOVES_CLUSTER_A, 8),
            None,
        ),
        row(
            IdCreatedAgain,
            "the m-NFT token created again under its id by block 8: no transfer",
            class(8),
            None,
        ),
        row(
            IdCreatedAgain,
            "the .bit account created again under its id by block 8: no transfer",
            dotbit(8),
            None,
        ),
        row(
            IdCreatedAgain,
            "the Spore created again, then moved by block 9: one transfer",
            cluster(&MOVES_CLUSTER_A, 9),
            Some(1),
        ),
        row(
            IdCreatedAgain,
            "the m-NFT token created again, then moved by block 9: one transfer",
            class(9),
            Some(1),
        ),
        row(
            IdCreatedAgain,
            "the .bit account created again, then moved by block 9: one transfer",
            dotbit(9),
            Some(1),
        ),
    ]
}

/// The batch plans the live path syncs [`moves_chain`] by: a block a batch,
/// the chain in one batch, and two blocks a batch (block 3's two moves in
/// one batch with the mint, blocks 5 and 6 in two).
fn moves_chain_live_plans(len: usize) -> [(&'static str, Vec<RangeInclusive<usize>>); 3] {
    [
        ("a block per batch", single_block_plan(len)),
        ("the chain in one batch", chunked_plan(len, len)),
        ("two blocks a batch", chunked_plan(len, 2)),
    ]
}

/// K1, one shape of [`moves_chain`]: its rows hold their count (or are
/// absent) in the store the bulk sync built and in the stores the live path
/// wrote by every plan of [`moves_chain_live_plans`], and `stats_spore` and
/// `stats_mnft` are the same, whole, in all of them.
async fn assert_moves_shape(shape: MoveShape) {
    let chain = moves_chain();
    let FixtureStores {
        domain: bulk,
        _append: append,
        _dirs,
    } = open_fixture_stores();
    ckbadger_indexer::sync::bulk_build_into_stores_for_test(&bulk, &append, &chain)
        .unwrap_or_else(|e| panic!("bulk build of the moves chain: {e:#}"));
    let bulk_rows = object_stats_rows(&bulk);
    let mut lives = Vec::new();
    for (plan_name, plan) in moves_chain_live_plans(chain.len()) {
        let live = open_stores();
        sync_prefix(&live, &chain, &plan, 0, chain.len() - 1).await;
        lives.push((plan_name, live));
    }

    let mut failures = Vec::new();
    for (_, what, cf, key, count) in moves_chain_hourly_rows(&chain)
        .into_iter()
        .filter(|row| row.0 == shape)
    {
        let expected = count.map(|count| count.to_le_bytes().to_vec());
        assert_eq!(
            bulk_rows.get(&(cf, key.clone())),
            expected.as_ref(),
            "fixture: the bulk sync, {what} ({})",
            render_key(cf, &key)
        );
        for (plan_name, live) in &lives {
            let row = object_stats_rows(&live.domain).remove(&(cf, key.clone()));
            if row != expected {
                let show = |value: Option<&Vec<u8>>| {
                    value
                        .map(|value| format!("0x{}", hex::encode(value)))
                        .unwrap_or_else(|| "no row".to_string())
                };
                failures.push(format!(
                    "{what}, live ({plan_name}): {} holds {}, the bulk sync wrote {}",
                    render_key(cf, &key),
                    show(row.as_ref()),
                    show(expected.as_ref())
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));

    let reports: Vec<String> = lives
        .iter()
        .filter_map(|(plan_name, live)| {
            compare_dumps(
                &object_stats_rows(&live.domain),
                &bulk_rows,
                &format!("stats_spore and stats_mnft, live ({plan_name}) vs the bulk sync"),
            )
            .err()
        })
        .collect();
    assert!(reports.is_empty(), "{}", reports.join("\n\n"));
}

/// K1, shape 1: an item moved twice in ONE block, by two transactions (the
/// second spends the output the first created), is two hourly transfers of
/// its collection, on both sync paths. On the live path the second consume
/// finds the item's row the first transaction wrote in the same batch.
#[tokio::test]
async fn two_moves_of_one_item_in_one_block_are_two_hourly_transfers_on_both_sync_paths() {
    assert_moves_shape(MoveShape::TwoMovesInOneBlock).await;
}

// K1, shape 2 (an item re-created under another cluster or class by the
// transaction that consumes it) has no test, for either standard: it is no
// chain shape.
// - Spore: the Spore contract's source (sporeprotocol/spore-contract, master,
//   `contracts/spore/src/entry.rs`) takes a transaction with the Spore's
//   type script in one input and one output for a transfer, and
//   `process_transfer` compares the WHOLE serialized `SporeData` of the two:
//   `if input_data.as_slice()[..] != output_data.as_slice()[..] { return
//   Err(Error::ModifySporePermanentField); }`. The cluster id is part of
//   that data, so a node running that source refuses the block. (That every
//   deployed Spore binary is that source is not established.)
// - m-NFT token: a token's id is its type args whole and its class their
//   first 24 bytes (`MnftParser::parse_token_cell`: `token_id: args`,
//   `class_id: args[..24]`), so a token under another class is another
//   token, never the same item moved. (The bulk sync stops at a token row
//   whose class changes, "mNFT token class changed across writes", which no
//   parse reaches.)
// This part's first chain made block 4 such a Spore move, and the two sync
// paths wrote different cluster DAILY rows for it (`stats_spore` 0x11; the
// hourly rows agreed): the live precompute charges the consumed cell to the
// cluster the transaction's own output names, the bulk sync to the input's
// own cluster. Recorded at the live read (`sync/pipeline.rs`,
// `precompute_live_batch`) and in docs/STORE_SCHEMA.md under the cluster's
// daily rows; block 4 is a move with the Spore's data whole now.

/// K1, shape 3: an item consumed by one transaction and created again under
/// the same id by a later one that consumes no item (the Spore, the m-NFT
/// token, the `.bit` account) counts no transfer at its consume nor at its
/// creation, on both sync paths: the creating transaction did not consume
/// it (the live path's set is keyed by the item and the transaction). Moved
/// once afterwards, it counts one transfer, as any item.
///
/// Whether a chain can say this shape, per standard:
/// - Spore: no. Its id is a Type ID made from its creating transaction's
///   first input and the output's index (the Spore contract's source), and
///   that input is spent by the first creation, so no later transaction can
///   make the same id (that every deployed Spore binary is that source is
///   not established);
/// - m-NFT token: not established;
/// - `.bit` account: not established.
///
/// The two sync paths must agree on it anyway: parity beyond what a chain
/// can say does no harm.
#[tokio::test]
async fn an_item_created_again_under_its_id_after_its_consume_counts_no_transfer_until_it_moves() {
    assert_moves_shape(MoveShape::IdCreatedAgain).await;
}

/// K1, shape 4: a rollback INSIDE a multi-block live batch. Blocks 5 and 6
/// of [`moves_chain`] each move the Spore, the m-NFT token and the `.bit`
/// account in the same hour, and are written as one live batch; block 6 is
/// rolled back. Each collection's row of that hour holds 2 at the tip, holds
/// 1 after the rollback (block 5's count, the value the journal kept at the
/// end of block 5, not a deleted row), and 2 again after the replay. Rolled
/// back, the domain store is byte-equal to one the live path synced only to
/// block 5 with the same batch plan, and its `stats_spore` and `stats_mnft`
/// are the bulk sync's of blocks 0 to 5; replayed, the store is the one
/// before the rollback. For two plans: blocks 0 to 4 then 5 and 6 in one
/// batch, and the chain to 6 in one batch.
#[tokio::test]
async fn a_rollback_inside_a_live_batch_of_two_moving_blocks_restores_the_hourly_rows_byte_equal() {
    let chain = moves_chain();
    let (tip, fork) = (6usize, 5usize);
    let hour = {
        let timestamp = &chain[tip].block.header.timestamp;
        let ms = i64::from_str_radix(timestamp.trim_start_matches("0x"), 16).unwrap();
        ckbadger_common::stats_bucket::stats_hour_index(ms).unwrap()
    };
    let rows = [
        (
            "the Spore's cluster",
            ckbadger_store::CF_STATS_SPORE,
            keys::encode_spore_hourly_key(&MOVES_CLUSTER_A, hour),
        ),
        (
            "the m-NFT token's class",
            ckbadger_store::CF_STATS_MNFT,
            keys::encode_object_hourly_key(&moves_class_id(), hour),
        ),
        (
            "the .bit collection",
            ckbadger_store::CF_STATS_MNFT,
            keys::encode_object_hourly_key(
                &ckbadger_store::types::DOTBIT_SENTINEL_COLLECTION,
                hour,
            ),
        ),
    ];
    let count = |n: i64| Some(n.to_le_bytes().to_vec());

    let bulk_at = |upto: usize| {
        let FixtureStores {
            domain,
            _append: append,
            _dirs,
        } = open_fixture_stores();
        ckbadger_indexer::sync::bulk_build_into_stores_for_test(&domain, &append, &chain[..=upto])
            .unwrap_or_else(|e| panic!("bulk build to {upto}: {e:#}"));
        object_stats_rows(&domain)
    };
    let (bulk_tip, bulk_fork) = (bulk_at(tip), bulk_at(fork));
    for (what, cf, key) in &rows {
        assert_eq!(
            bulk_tip.get(&(*cf, key.clone())),
            count(2).as_ref(),
            "fixture: the bulk sync to block {tip}, {what}: two moves in the hour"
        );
        assert_eq!(
            bulk_fork.get(&(*cf, key.clone())),
            count(1).as_ref(),
            "fixture: the bulk sync to block {fork}, {what}: one move in the hour"
        );
    }

    for (plan_name, plan) in [
        (
            "blocks 0 to 4, then 5 and 6 in one batch",
            vec![0..=4, 5..=6],
        ),
        (
            "the chain to block 6 in one batch",
            chunked_plan(tip + 1, tip + 1),
        ),
    ] {
        let rolled = open_stores();
        sync_prefix(&rolled, &chain, &plan, 0, tip).await;
        let at_tip = dump_domain(&rolled.domain);
        for (what, cf, key) in &rows {
            assert_eq!(
                at_tip.get(&(*cf, key.clone())),
                count(2).as_ref(),
                "{plan_name}: {what} at block {tip}"
            );
        }
        reorg_to(&rolled.indexer, fork as i64)
            .await
            .unwrap_or_else(|e| panic!("{plan_name}: rollback {tip} -> {fork}: {e:#}"));
        let rolled_back = dump_domain(&rolled.domain);
        for (what, cf, key) in &rows {
            assert_eq!(
                rolled_back.get(&(*cf, key.clone())),
                count(1).as_ref(),
                "{plan_name}: {what} after the rollback of block {tip}: block {fork}'s count"
            );
        }
        let reference = open_stores();
        sync_prefix(&reference, &chain, &plan, 0, fork).await;
        compare_dumps(
            &rolled_back,
            &dump_domain(&reference.domain),
            &format!("{plan_name}: rollback {tip} -> {fork} vs a store synced to {fork}"),
        )
        .unwrap_or_else(|report| panic!("{report}"));
        compare_dumps(
            &object_stats_rows(&rolled.domain),
            &bulk_fork,
            &format!(
                "{plan_name}: stats_spore and stats_mnft rolled back to {fork} vs the bulk sync \
                 to {fork}"
            ),
        )
        .unwrap_or_else(|report| panic!("{report}"));

        sync_prefix(&rolled, &chain, &plan, fork + 1, tip).await;
        compare_dumps(
            &dump_domain(&rolled.domain),
            &at_tip,
            &format!("{plan_name}: replay of block {tip} after its rollback"),
        )
        .unwrap_or_else(|report| panic!("{report}"));
        compare_dumps(
            &object_stats_rows(&rolled.domain),
            &bulk_tip,
            &format!("{plan_name}: stats_spore and stats_mnft replayed vs the bulk sync to {tip}"),
        )
        .unwrap_or_else(|report| panic!("{report}"));
    }
}

// ---------------------------------------------------------------------------
// A cell under the did:ckb type script whose type args are no id is an
// ordinary cell (lane "rvom harvest, re-sync set", round A, P2d)
// ---------------------------------------------------------------------------

/// The did:ckb type script (mainnet, by `type`) with these type args.
/// The `identity_data` key of the did:ckb item `id`: the standard's byte,
/// then the id (re-sync round D).
fn did_identity_key(id: &[u8]) -> Vec<u8> {
    keys::encode_identity_data_key(ckbadger_store::types::IdentityStandard::DidCkb, id).to_vec()
}

fn did_type_of(args: &[u8]) -> Script {
    Script {
        code_hash: DID_CKB_CODE_HASH.to_string(),
        hash_type: "type".to_string(),
        args: format!("0x{}", hex::encode(args)),
    }
}

/// The two did:ckb items of [`did_args_chain`]: ids of the two widths the
/// chain holds (32 and 20 bytes).
const DID_ID_32: [u8; 32] = [0x16; 32];
const DID_ID_20: [u8; 20] = [0x17; 20];

/// The cells of [`did_args_chain`] under the did:ckb type script whose type
/// args are no id this index holds (an id is 20 to 32 bytes): the owner's
/// lock byte, the transaction that creates the cell, its output index, and
/// its type args. The first is what the saved contract admits (33 bytes: it
/// reads `args[0..20]` and asks nothing of the rest); the other two it
/// refuses by that reading (shorter than 20 bytes), and the rule holds them
/// the same way.
fn did_cells_without_an_id() -> [(u8, u16, u32, Vec<u8>); 3] {
    [
        (0x03, 0x0103, 0, vec![0x18; 33]),
        (0x04, 0x0104, 0, vec![0x19; 19]),
        (0x05, 0x0104, 1, vec![]),
    ]
}

/// A chain of did:ckb cells by the width of their type args.
/// 1: four transactions create a did:ckb item of a 32-byte id, one of a
///    20-byte id, a cell whose type args are 33 bytes, and two cells whose
///    type args are 19 bytes and empty.
/// 2: the 32-byte item moves to another lock.
/// 3: three transactions spend the 33-byte cell, the two short ones, and the
///    20-byte item (a burn).
fn did_args_chain() -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let [(wide_owner, _, _, wide), (short_owner, _, _, short), (empty_owner, _, _, empty)] =
        did_cells_without_an_id();
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..4).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    chain.push(
        t(1),
        vec![
            tx(
                0x0101,
                vec![funding(0)],
                vec![
                    typed(500, 0x01, did_type_of(&DID_ID_32), b"did"),
                    plain(FUND - 501, 0x20),
                ],
                vec![],
            ),
            tx(
                0x0102,
                vec![funding(1)],
                vec![
                    typed(500, 0x02, did_type_of(&DID_ID_20), b"did"),
                    plain(FUND - 501, 0x21),
                ],
                vec![],
            ),
            tx(
                0x0103,
                vec![funding(2)],
                vec![
                    typed(500, wide_owner, did_type_of(&wide), b"did"),
                    plain(FUND - 501, 0x22),
                ],
                vec![],
            ),
            tx(
                0x0104,
                vec![funding(3)],
                vec![
                    typed(500, short_owner, did_type_of(&short), b"did"),
                    typed(500, empty_owner, did_type_of(&empty), b"did"),
                    plain(FUND - 1_001, 0x23),
                ],
                vec![],
            ),
        ],
    );
    chain.push(
        t(2),
        vec![tx(
            0x0201,
            vec![input(tx_hash(0x0101), 0)],
            vec![typed(499, 0x06, did_type_of(&DID_ID_32), b"did")],
            vec![],
        )],
    );
    chain.push(
        t(3),
        vec![
            tx(
                0x0301,
                vec![input(tx_hash(0x0103), 0)],
                vec![plain(499, wide_owner)],
                vec![],
            ),
            tx(
                0x0302,
                vec![input(tx_hash(0x0104), 0), input(tx_hash(0x0104), 1)],
                vec![plain(999, short_owner)],
                vec![],
            ),
            tx(
                0x0303,
                vec![input(tx_hash(0x0102), 0)],
                vec![plain(499, 0x02)],
                vec![],
            ),
        ],
    );
    chain.blocks
}

/// The rows the bulk sync and the live path write alike, byte for byte: every
/// domain column family, whole, but
/// - `reorg_undo_log_by_block`, the block journal (the bulk sync writes none);
/// - `sync_meta` (each path's own cursors and status);
/// - the activity address rows of `stats_chain` (the bulk sync writes them
///   for the buckets open at its tip only, the live path keeps every
///   bucket's until the coverage floor leaves it).
pub(crate) fn rows_both_paths_write(store: &CkbadgerStore) -> Dump {
    use ckbadger_store::keys::stats_prefix;
    dump_domain(store)
        .into_iter()
        .filter(|((cf, key), _)| {
            *cf != ckbadger_store::CF_REORG_UNDO_LOG_BY_BLOCK
                && *cf != ckbadger_store::CF_SYNC_META
                && !(*cf == ckbadger_store::CF_STATS_CHAIN
                    && matches!(
                        key.first().copied(),
                        Some(
                            stats_prefix::ACTIVITY_DAILY_ADDR_ROW
                                | stats_prefix::ACTIVITY_HOURLY_ADDR_ROW
                        )
                    ))
        })
        .collect()
}

/// [`did_args_chain`] to `tip`, as the bulk sync builds it and as the live
/// path writes it a block per batch and in one batch; each path's stop, if it
/// stops ([`three_ways_on`] on mainnet).
async fn did_args_chain_on_three_ways(
    chain: &[BlockResponseWithCycles],
    tip: usize,
) -> Result<(FixtureStores, Stores, Stores), String> {
    three_ways_on(NETWORK, chain, tip).await
}

/// THE three-ways harness of both rounds (the join, J6): `chain` to `tip` as
/// the bulk sync builds it on `network` and as the live path writes it a
/// block per batch and in one batch on a store of `network`, and, when none
/// stops, a block per batch with every batch parsed before any is written
/// (re-sync round C, R2: the pipeline's parser runs ahead of its writer),
/// which must write the store the live path writes block by block, whole.
/// Each path's stop, if it stops.
async fn three_ways_on(
    network: &str,
    chain: &[BlockResponseWithCycles],
    tip: usize,
) -> Result<(FixtureStores, Stores, Stores), String> {
    three_ways_on_with(
        &GenesisConstants::fixture(),
        network,
        chain,
        tip,
        &single_block_plan(chain.len()),
    )
    .await
}

/// [`three_ways_on`] on stores holding `genesis`'s constants (a recorded
/// chain's), the live path's "block per batch" runs following `plan` (a
/// recorded chain's first batch holds block 0 and block 1: its genesis header
/// states epoch length 0, as CKB writes one, and a store at tip 0 has no
/// estimated APC).
pub(crate) async fn three_ways_on_with(
    genesis: &GenesisConstants,
    network: &str,
    chain: &[BlockResponseWithCycles],
    tip: usize,
    plan: &[RangeInclusive<usize>],
) -> Result<(FixtureStores, Stores, Stores), String> {
    let mut stops = Vec::new();
    let bulk = open_fixture_stores_with(genesis);
    if let Err(error) = ckbadger_indexer::sync::bulk_build_into_stores_on_network_for_test(
        &bulk.domain,
        &bulk._append,
        &chain[..=tip],
        network_named(network),
    ) {
        stops.push(format!("the bulk sync stopped: {error:#}"));
    }
    let per_block = open_stores_on_with(genesis, network);
    for batch in plan_batches(chain, plan, 0, tip) {
        let first =
            u64::from_str_radix(batch[0].block.header.number.trim_start_matches("0x"), 16).unwrap();
        if let Err(error) = write_live_batch(&per_block.indexer, batch).await {
            stops.push(format!(
                "the live path (a block per batch) stopped at block {first}: {error:#}"
            ));
            break;
        }
    }
    let one_batch = open_stores_on_with(genesis, network);
    if let Err(error) = write_live_batch(&one_batch.indexer, chain[..=tip].to_vec()).await {
        stops.push(format!(
            "the live path (the chain in one batch) stopped: {error:#}"
        ));
    }
    if stops.is_empty() {
        let ahead = open_stores_on_with(genesis, network);
        let parsed_ahead = match sync_prefix_parsed_ahead(&ahead, chain, plan, tip).await {
            Ok(()) => compare_dumps(
                &dump_domain(&ahead.domain),
                &dump_domain(&per_block.domain),
                "a block per batch, every batch parsed before any is written vs block by block",
            ),
            Err(stop) => Err(stop),
        };
        if let Err(report) = parsed_ahead {
            stops.push(report);
        }
    }
    if stops.is_empty() {
        Ok((bulk, per_block, one_batch))
    } else {
        Err(stops.join("\n"))
    }
}

/// P2d: a cell under the did:ckb type script whose type args are no id this
/// index holds (20 to 32 bytes) is no did:ckb item. It is an ordinary cell
/// on both sync paths, where it is created and where it is spent: neither
/// path stops, both write the same store, and that store holds no identity
/// row, no outpoint index row and no statistics row for it, while the two
/// items beside it (a 32-byte id, a 20-byte id) are indexed as before; the
/// activity rows class it as a cell under a type script the indexer does not
/// recognise (a type call, no identity item).
///
/// Both paths stopped at such a cell ("did:ckb item id width is not
/// indexable"); by the reading of the saved contract, anyone can create one
/// with 33 bytes of type args.
#[tokio::test]
async fn a_did_ckb_typed_cell_whose_type_args_are_no_id_is_an_ordinary_cell_on_both_sync_paths() {
    use ckbadger_store::types::{
        IdentityStandard, ItemKind, TypeCode, DID_CKB_SENTINEL_COLLECTION, TAG_IDENTITY,
        TAG_TYPE_CALL,
    };
    let chain = did_args_chain();
    let tip = 3usize;
    let (bulk, per_block, one_batch) = did_args_chain_on_three_ways(&chain, tip)
        .await
        .unwrap_or_else(|stops| panic!("{stops}"));

    // The same store, whole, and the same cell payloads.
    for (shape, live) in [
        ("a block per batch", &per_block),
        ("the chain in one batch", &one_batch),
    ] {
        compare_dumps(
            &rows_both_paths_write(&live.domain),
            &rows_both_paths_write(&bulk.domain),
            &format!("live ({shape}) vs the bulk sync"),
        )
        .unwrap_or_else(|report| panic!("{report}"));
        assert_eq!(
            cell_payloads(&live._append),
            cell_payloads(&bulk._append),
            "CF_CELLS, live ({shape}) vs the bulk sync"
        );
    }

    let did_code = TypeCode {
        code_hash: hex::decode(DID_CKB_CODE_HASH.trim_start_matches("0x"))
            .unwrap()
            .try_into()
            .unwrap(),
        hash_type: 1,
    };
    let hash_of =
        |script: &Script| ckbadger_indexer::parser::ScriptParser::compute_script_hash(script);
    for (path, store) in [
        ("bulk", &bulk.domain),
        ("live, a block per batch", &per_block.domain),
        ("live, one batch", &one_batch.domain),
    ] {
        let dump = dump_domain(store);
        let keys_of = |cf: &'static str| -> Vec<Vec<u8>> {
            dump.keys()
                .filter(|(name, _)| *name == cf)
                .map(|(_, key)| key.clone())
                .collect()
        };

        // The identity rows: the two items, no other (each key the did:ckb
        // standard's byte and the id, re-sync round D).
        let mut expected_ids = vec![did_identity_key(&DID_ID_32), did_identity_key(&DID_ID_20)];
        expected_ids.sort();
        assert_eq!(
            keys_of(ckbadger_store::CF_IDENTITY_DATA),
            expected_ids,
            "{path}: identity_data holds the two items and nothing else"
        );
        assert_eq!(
            keys_of(ckbadger_store::store::CF_IDENTITY_BY_COLLECTION).len(),
            2,
            "{path}: identity_by_collection holds the two items"
        );
        let agg = store
            .get_identity_collection_aggregate(&DID_CKB_SENTINEL_COLLECTION)
            .unwrap()
            .expect("the did:ckb collection");
        assert_eq!(
            (agg.total_count, agg.live_count, agg.holders_count),
            (2, 1, 1),
            "{path}: the did:ckb collection counts the two items (one burnt)"
        );

        for (owner, creating_tx, index, args) in did_cells_without_an_id() {
            let what = format!("{path}: the cell with {} bytes of type args", args.len());
            let outpoint = keys::encode_outpoint(&tx_hash(creating_tx), index as i16);
            // No outpoint index row, forward or reverse.
            for cf in [
                ckbadger_store::CF_OBJECT_OUTPOINTS,
                ckbadger_store::CF_OBJECT_OUTPOINT_BY_ID,
            ] {
                assert!(
                    !keys_of(cf).iter().any(|key| key.ends_with(&outpoint)),
                    "{what}: no {cf} row"
                );
            }
            // No statistics row: no owner of the collection, no type index.
            assert_eq!(
                store
                    .get_identity_owner_count(&DID_CKB_SENTINEL_COLLECTION, &hash_of(&lock(owner)))
                    .unwrap(),
                0,
                "{what}: its lock owns nothing of the did:ckb collection"
            );
            assert_eq!(
                dump.get(&(
                    ckbadger_store::CF_STATS_MNFT,
                    keys::encode_object_type_index_key(&hash_of(&did_type_of(&args))).to_vec()
                )),
                None,
                "{what}: no type index row"
            );

            // The activity rows of its creation and of its spend: the did:ckb
            // code is a type call with the cell's args, not a recognised
            // type, and no party holds an identity item.
            let spending_tx = if creating_tx == 0x0103 {
                0x0301
            } else {
                0x0302
            };
            for (event, tx) in [("creation", creating_tx), ("spend", spending_tx)] {
                let hash = tx_hash(tx);
                let (block, tx_index) = store.get_tx_location(&hash).unwrap().unwrap();
                let actions = store
                    .get_tx_actions(block, tx_index, &hash)
                    .unwrap()
                    .expect("the activity row");
                assert!(
                    !actions.recognized_type_codes.contains(&did_code),
                    "{what}, its {event}: did:ckb is no recognised type of the transaction: \
                     {actions:?}"
                );
                assert!(
                    actions
                        .type_calls
                        .iter()
                        .any(|call| call.type_code_hash == did_code.code_hash
                            && call.type_hash_type == 1
                            && call.type_args == args),
                    "{what}, its {event}: the type script is a type call: {actions:?}"
                );
                for party in &actions.participants {
                    assert!(
                        party.item_deltas.is_empty() && party.tags & TAG_IDENTITY == 0,
                        "{what}, its {event}: no party holds an item: {actions:?}"
                    );
                }
                assert!(
                    actions
                        .participants
                        .iter()
                        .any(|party| party.tags & TAG_TYPE_CALL != 0),
                    "{what}, its {event}: a party called a type script: {actions:?}"
                );
            }
        }
        // The valid items, as before: their outpoint rows, type index rows,
        // and an identity item on their creation's activity row.
        for (creating_tx, id) in [
            (0x0101u16, DID_ID_32.to_vec()),
            (0x0102, DID_ID_20.to_vec()),
        ] {
            let what = format!("{path}: the item of a {}-byte id", id.len());
            let outpoint = keys::encode_outpoint(&tx_hash(creating_tx), 0);
            assert!(
                keys_of(ckbadger_store::CF_OBJECT_OUTPOINT_BY_ID)
                    .iter()
                    .any(|key| key.ends_with(&outpoint)),
                "{what}: its outpoint is indexed by its id"
            );
            assert!(
                dump.contains_key(&(
                    ckbadger_store::CF_STATS_MNFT,
                    keys::encode_object_type_index_key(&hash_of(&did_type_of(&id))).to_vec()
                )),
                "{what}: its type index row"
            );
            let hash = tx_hash(creating_tx);
            let (block, tx_index) = store.get_tx_location(&hash).unwrap().unwrap();
            let actions = store
                .get_tx_actions(block, tx_index, &hash)
                .unwrap()
                .expect("the activity row");
            assert!(
                actions.recognized_type_codes.contains(&did_code)
                    && actions.participants.iter().any(|party| party
                        .item_deltas
                        .iter()
                        .any(|delta| delta.item_id == id
                            && delta.kind == ItemKind::Identity(IdentityStandard::DidCkb))),
                "{what}: its creation holds the did:ckb item: {actions:?}"
            );
        }
    }

    // The did:ckb collection's capacity of the day, while the three cells
    // are live (the store's tip at block 1): the two items' 1,000 CKB, on
    // both paths. The three cells' 1,500 CKB are not the collection's.
    let (bulk, per_block, _) = did_args_chain_on_three_ways(&chain, 1)
        .await
        .unwrap_or_else(|stops| panic!("{stops}"));
    for (path, store) in [("bulk", &bulk.domain), ("live", &per_block.domain)] {
        let prefix = keys::encode_object_daily_prefix(&DID_CKB_SENTINEL_COLLECTION);
        let days: Vec<i128> = dump_domain(store)
            .iter()
            .filter(|((cf, key), _)| {
                *cf == ckbadger_store::CF_STATS_MNFT && key.starts_with(&prefix)
            })
            .map(|(_, value)| i128::from_le_bytes(value[..16].try_into().unwrap()))
            .collect();
        assert_eq!(
            days,
            vec![1_000 * 100_000_000],
            "{path}: the did:ckb collection's capacity at block 1 is the two items'"
        );
    }
}

/// P2d, the rollback: the block that creates the cells whose type args are
/// no id, and the block that spends them, roll back byte for byte: rolled
/// back, the domain store equals one that synced only to the fork; replayed,
/// it is the store before the rollback. A block per batch, and the forks
/// inside one batch of the whole chain.
#[tokio::test]
async fn the_blocks_that_create_and_spend_a_did_ckb_typed_cell_without_an_id_roll_back_byte_equal()
{
    let chain = did_args_chain();
    // 3 -> 2: the spends alone; 3 -> 0: the spends and the creations;
    // 1 -> 0: the creations alone.
    assert_rollback_properties(&chain, &single_block_plan(chain.len()), 3, &[2, 0]).await;
    assert_rollback_property(&chain, &single_block_plan(chain.len()), 1, 0).await;
    assert_rollback_properties(&chain, &chunked_plan(chain.len(), chain.len()), 3, &[2, 0]).await;
}

// ---------------------------------------------------------------------------
// P2d beside an item (lane "rvom harvest, re-sync set", round A, part 3): a
// cell whose type args are no id in the transaction of a did:ckb item, and
// one whose first 32 bytes are a live item's id
// ---------------------------------------------------------------------------

/// What stands beside the did:ckb item in [`did_beside_chain`] and
/// [`did_prefix_chain`]: a cell under the did:ckb type script whose type
/// args are no id, or the same cell (capacity, lock, data) with no type
/// script, which makes the chain of the item alone.
#[derive(Clone, Copy, Debug)]
enum Beside {
    CellWithoutAnId,
    PlainCell,
}

fn beside(kind: Beside, capacity_ckb: u64, owner: u8, type_args: &[u8]) -> (CellOutput, String) {
    match kind {
        Beside::CellWithoutAnId => typed(capacity_ckb, owner, did_type_of(type_args), b"did"),
        Beside::PlainCell => (output(capacity_ckb, lock(owner), None), data(b"did")),
    }
}

/// The column families a did:ckb item's rows live in, whole: its identity
/// row, the did:ckb collection's index, aggregate, owner counts, activity
/// feed and activity days, the item's outpoint rows, and `stats_mnft` (the
/// type index, the collection's daily rows). A cell beside the item that is
/// no item writes no row in them, as a cell with no type script writes none.
const DID_ITEM_CFS: &[&str] = &[
    ckbadger_store::CF_IDENTITY_DATA,
    ckbadger_store::store::CF_IDENTITY_BY_COLLECTION,
    ckbadger_store::store::CF_STATS_IDENTITY,
    ckbadger_store::CF_IDENTITY_AGG,
    ckbadger_store::CF_IDENTITY_COLLECTION_ACTIVITIES,
    ckbadger_store::CF_COLLECTION_ACTIVITY_DAILY,
    ckbadger_store::CF_OBJECT_OUTPOINTS,
    ckbadger_store::CF_OBJECT_OUTPOINT_BY_ID,
    ckbadger_store::CF_STATS_MNFT,
];

fn did_item_rows(store: &CkbadgerStore) -> Dump {
    dump_domain(store)
        .into_iter()
        .filter(|((cf, _), _)| DID_ITEM_CFS.contains(cf))
        .collect()
}

/// What a transaction's activity row says of items, and its `tx_index`
/// semantic tags: each party (by its id) with its item deltas, the
/// recognised type codes that ran, and the tags. The type calls are left
/// out: a cell under the did:ckb type script that is no item is a type call,
/// the plain cell beside the item alone is none.
fn did_item_view_of_tx(store: &CkbadgerStore, tag: u16) -> String {
    let hash = tx_hash(tag);
    let (block, tx_index) = store
        .get_tx_location(&hash)
        .unwrap()
        .unwrap_or_else(|| panic!("tx 0x{tag:04x} is not indexed"));
    let actions = store
        .get_tx_actions(block, tx_index, &hash)
        .unwrap()
        .unwrap_or_else(|| panic!("tx 0x{tag:04x} has no activity row"));
    let mut parties: Vec<String> = actions
        .participants
        .iter()
        .map(|party| format!("{:?} items {:?}", party.id, party.item_deltas))
        .collect();
    parties.sort();
    let semantic_tags = store
        .get_tx_index(block, tx_index)
        .unwrap()
        .expect("the tx_index row")
        .semantic_tags;
    format!(
        "parties {parties:?}; recognised types {:?}; semantic tags {semantic_tags:#06x}",
        actions.recognized_type_codes
    )
}

/// The cell beside the item in [`did_beside_chain`]: 33 bytes of type args.
const DID_BESIDE_ARGS: [u8; 33] = [0x28; 33];

/// Shape 5's chain, the item and the cell beside it held by ONE lock:
/// 1: one transaction creates a did:ckb item (a 32-byte id, owner 0x01) and,
///    beside it, `beside` (owner 0x01 too);
/// 2: one transaction spends both: the item to owner 0x02, the capacity of
///    the cell beside it to a plain cell of owner 0x01.
fn did_beside_chain(kind: Beside) -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..2).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    chain.push(
        t(1),
        vec![tx(
            0x0101,
            vec![funding(0)],
            vec![
                typed(500, 0x01, did_type_of(&DID_ID_32), b"did"),
                beside(kind, 500, 0x01, &DID_BESIDE_ARGS),
                plain(FUND - 1_001, 0x20),
            ],
            vec![],
        )],
    );
    chain.push(
        t(2),
        vec![tx(
            0x0201,
            vec![input(tx_hash(0x0101), 0), input(tx_hash(0x0101), 1)],
            vec![
                typed(499, 0x02, did_type_of(&DID_ID_32), b"did"),
                plain(500, 0x01),
            ],
            vec![],
        )],
    );
    chain.blocks
}

/// The cell of [`did_prefix_chain`] whose type args are no id: 33 bytes, the
/// first 32 of them the live item's id.
fn did_prefix_args() -> Vec<u8> {
    let mut args = DID_ID_32.to_vec();
    args.push(0x29);
    args
}

/// Shape 6's chain:
/// 1: a did:ckb item of a 32-byte id (owner 0x01);
/// 2: `beside` (owner 0x03), whose type args are the item's id and one byte
///    more, created by another transaction while the item is live;
/// 3: that cell spent to a plain cell;
/// 4: the item moved to owner 0x04 (its own spend finds its rows whole).
fn did_prefix_chain(kind: Beside) -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..2).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    chain.push(
        t(1),
        vec![tx(
            0x0101,
            vec![funding(0)],
            vec![
                typed(500, 0x01, did_type_of(&DID_ID_32), b"did"),
                plain(FUND - 501, 0x20),
            ],
            vec![],
        )],
    );
    chain.push(
        t(2),
        vec![tx(
            0x0201,
            vec![funding(1)],
            vec![
                beside(kind, 500, 0x03, &did_prefix_args()),
                plain(FUND - 501, 0x21),
            ],
            vec![],
        )],
    );
    chain.push(
        t(3),
        vec![tx(
            0x0301,
            vec![input(tx_hash(0x0201), 0)],
            vec![plain(499, 0x03)],
            vec![],
        )],
    );
    chain.push(
        t(4),
        vec![tx(
            0x0401,
            vec![input(tx_hash(0x0101), 0)],
            vec![typed(499, 0x04, did_type_of(&DID_ID_32), b"did")],
            vec![],
        )],
    );
    chain.blocks
}

/// The two chains of one shape to `tip` on the three ways (the bulk sync, the
/// live path a block per batch and in one batch): the chain whose cell
/// beside the item has no id must be written alike by the three ways
/// (every row both paths write, and `CF_CELLS`), and on each way its item
/// rows ([`DID_ITEM_CFS`]) and the item's view of `txs`
/// ([`did_item_view_of_tx`]) must be those of the chain of the item alone.
/// Returns the three stores of the chain whose cell has no id.
async fn assert_did_item_rows_as_alone(
    chain_of: fn(Beside) -> Vec<BlockResponseWithCycles>,
    tip: usize,
    txs: &[u16],
) -> [(&'static str, Arc<CkbadgerStore>); 3] {
    let (bulk, per_block, one_batch) =
        did_args_chain_on_three_ways(&chain_of(Beside::CellWithoutAnId), tip)
            .await
            .unwrap_or_else(|stops| panic!("tip {tip}: {stops}"));
    let (alone_bulk, alone_per_block, alone_one_batch) =
        did_args_chain_on_three_ways(&chain_of(Beside::PlainCell), tip)
            .await
            .unwrap_or_else(|stops| panic!("tip {tip}, the item alone: {stops}"));

    for (shape, live) in [
        ("a block per batch", &per_block),
        ("the chain in one batch", &one_batch),
    ] {
        compare_dumps(
            &rows_both_paths_write(&live.domain),
            &rows_both_paths_write(&bulk.domain),
            &format!("tip {tip}: live ({shape}) vs the bulk sync"),
        )
        .unwrap_or_else(|report| panic!("{report}"));
        assert_eq!(
            cell_payloads(&live._append),
            cell_payloads(&bulk._append),
            "tip {tip}: CF_CELLS, live ({shape}) vs the bulk sync"
        );
    }

    let ways = [
        ("bulk", bulk.domain.clone(), alone_bulk.domain.clone()),
        (
            "live, a block per batch",
            per_block.domain.clone(),
            alone_per_block.domain.clone(),
        ),
        (
            "live, one batch",
            one_batch.domain.clone(),
            alone_one_batch.domain.clone(),
        ),
    ];
    for (path, store, alone) in &ways {
        compare_dumps(
            &did_item_rows(store),
            &did_item_rows(alone),
            &format!(
                "tip {tip}, {path}: the item's rows beside a cell without an id vs the item alone"
            ),
        )
        .unwrap_or_else(|report| panic!("{report}"));
        for &tag in txs {
            assert_eq!(
                did_item_view_of_tx(store, tag),
                did_item_view_of_tx(alone, tag),
                "tip {tip}, {path}: what tx 0x{tag:04x}'s rows say of items, beside a cell \
                 without an id vs the item alone"
            );
        }
    }
    ways.map(|(path, store, _)| (path, store))
}

/// P2d, shape 5: ONE transaction creates a did:ckb item and, beside it, a
/// cell under the did:ckb type script whose type args are 33 bytes (no id),
/// both under one lock; a later transaction spends both. On both sync paths
/// the item's rows are those of the item alone (the same chain with a plain
/// cell beside it), at the creation and at the spend, and nothing is written
/// for the other cell: no identity row, no outpoint row, no type-index row,
/// and its lock owns one item of the collection, not two.
#[tokio::test]
async fn a_did_ckb_item_beside_a_cell_without_an_id_in_one_transaction_has_the_rows_of_the_item_alone(
) {
    use ckbadger_store::types::DID_CKB_SENTINEL_COLLECTION;
    let hash_of =
        |script: &Script| ckbadger_indexer::parser::ScriptParser::compute_script_hash(script);
    for (tip, txs, owner_of_item) in [
        (1usize, &[0x0101u16][..], 0x01u8),
        (2, &[0x0101, 0x0201], 0x02),
    ] {
        for (path, store) in assert_did_item_rows_as_alone(did_beside_chain, tip, txs).await {
            let what = format!("tip {tip}, {path}");
            let dump = dump_domain(&store);
            let keys_of = |cf: &'static str| -> Vec<Vec<u8>> {
                dump.keys()
                    .filter(|(name, _)| *name == cf)
                    .map(|(_, key)| key.clone())
                    .collect()
            };
            assert_eq!(
                keys_of(ckbadger_store::CF_IDENTITY_DATA),
                vec![did_identity_key(&DID_ID_32)],
                "{what}: identity_data holds the item and nothing else"
            );
            let outpoint = keys::encode_outpoint(&tx_hash(0x0101), 1);
            for cf in [
                ckbadger_store::CF_OBJECT_OUTPOINTS,
                ckbadger_store::CF_OBJECT_OUTPOINT_BY_ID,
            ] {
                assert!(
                    !keys_of(cf).iter().any(|key| key.ends_with(&outpoint)),
                    "{what}: no {cf} row for the cell without an id"
                );
            }
            assert_eq!(
                dump.get(&(
                    ckbadger_store::CF_STATS_MNFT,
                    keys::encode_object_type_index_key(&hash_of(&did_type_of(&DID_BESIDE_ARGS)))
                        .to_vec()
                )),
                None,
                "{what}: no type index row for the cell without an id"
            );
            let owners: Vec<(u8, i64)> = [0x01u8, 0x02]
                .into_iter()
                .map(|owner| {
                    (
                        owner,
                        store
                            .get_identity_owner_count(
                                &DID_CKB_SENTINEL_COLLECTION,
                                &hash_of(&lock(owner)),
                            )
                            .unwrap(),
                    )
                })
                .collect();
            let expected: Vec<(u8, i64)> = [0x01u8, 0x02]
                .into_iter()
                .map(|owner| (owner, i64::from(owner == owner_of_item)))
                .collect();
            assert_eq!(
                owners, expected,
                "{what}: the item's owner holds one item of the did:ckb collection"
            );
        }
    }
}

/// P2d, shape 6: a cell under the did:ckb type script whose type args are
/// 33 bytes, the first 32 of them a LIVE item's id. Its creation (block 2)
/// and its spend (block 3) leave the item's rows and counts untouched: the
/// item's identity row is the bytes block 1 wrote, its outpoint is still
/// indexed, its owner holds one item and the cell's owner none, and every
/// item row is that of the item alone (the same chain with a plain cell),
/// on both sync paths. Block 4 moves the item: its own spend finds its rows
/// whole, and the rows are again those of the item alone.
#[tokio::test]
async fn a_cell_whose_type_args_begin_with_a_live_items_id_leaves_the_item_untouched() {
    use ckbadger_store::types::DID_CKB_SENTINEL_COLLECTION;
    let hash_of =
        |script: &Script| ckbadger_indexer::parser::ScriptParser::compute_script_hash(script);
    let identity_row = |store: &CkbadgerStore| {
        dump_domain(store)
            .remove(&(
                ckbadger_store::CF_IDENTITY_DATA,
                did_identity_key(&DID_ID_32),
            ))
            .expect("the item's identity row")
    };
    let (_, at_creation, _) = did_args_chain_on_three_ways(&did_prefix_chain(Beside::PlainCell), 1)
        .await
        .unwrap_or_else(|stops| panic!("tip 1: {stops}"));
    let created_row = identity_row(&at_creation.domain);

    for (tip, txs) in [
        (2usize, &[0x0101u16, 0x0201][..]),
        (3, &[0x0101, 0x0201, 0x0301]),
        (4, &[0x0101, 0x0201, 0x0301, 0x0401]),
    ] {
        for (path, store) in assert_did_item_rows_as_alone(did_prefix_chain, tip, txs).await {
            let what = format!("tip {tip}, {path}");
            let dump = dump_domain(&store);
            assert!(
                !dump
                    .keys()
                    .any(|(cf, key)| *cf == ckbadger_store::CF_IDENTITY_DATA
                        && key.get(1..) == Some(did_prefix_args().as_slice())),
                "{what}: no identity row for the cell without an id"
            );
            let item_owner = if tip < 4 { 0x01 } else { 0x04 };
            let item_outpoint = if tip < 4 {
                keys::encode_outpoint(&tx_hash(0x0101), 0)
            } else {
                keys::encode_outpoint(&tx_hash(0x0401), 0)
            };
            assert!(
                dump.keys()
                    .any(|(cf, key)| *cf == ckbadger_store::CF_OBJECT_OUTPOINT_BY_ID
                        && key.ends_with(&item_outpoint)),
                "{what}: the item's outpoint is indexed by its id"
            );
            if tip < 4 {
                assert_eq!(
                    identity_row(&store),
                    created_row,
                    "{what}: the item's identity row is the one its creation wrote"
                );
            }
            for (owner, expected) in [(item_owner, 1i64), (0x03, 0)] {
                assert_eq!(
                    store
                        .get_identity_owner_count(
                            &DID_CKB_SENTINEL_COLLECTION,
                            &hash_of(&lock(owner))
                        )
                        .unwrap(),
                    expected,
                    "{what}: owner 0x{owner:02x} holds {expected} item(s) of the collection"
                );
            }
            let agg = store
                .get_identity_collection_aggregate(&DID_CKB_SENTINEL_COLLECTION)
                .unwrap()
                .expect("the did:ckb collection");
            assert_eq!(
                (agg.total_count, agg.live_count, agg.holders_count),
                (1, 1, 1),
                "{what}: the did:ckb collection counts the one item"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Fiber by cell (re-sync round B): every Fiber cell is its own fact, channels
// are tracked by cell, and no chain shape stops a sync
// ---------------------------------------------------------------------------

/// The Fiber locks of the two networks, by `type` (their Type IDs).
const FIBER_FUNDING_MAINNET: &str = FIBER_FUNDING_LOCK;
const FIBER_COMMITMENT_MAINNET: &str =
    "0x2d45c4d3ed3e942f1945386ee82a5d1b7e4bb16d7fe1ab015421174ab747406c";
const FIBER_FUNDING_TESTNET: &str =
    "0x6c67887fe201ee0c7853f1682c0b77c0e6214044c156c7558269390a8afa6d7c";
const FIBER_COMMITMENT_TESTNET: &str =
    "0x740dee83f87c6f309824d8fd3fbdd3c8380ee6fc9acc90b1a748438afcdf81d8";

/// A cell under the lock `code_hash` by `type` with these args, no type, no
/// data.
fn locked(capacity_ckb: u64, code_hash: &str, args: &[u8]) -> (CellOutput, String) {
    locked_by(capacity_ckb, code_hash, "type", args, None, &[])
}

/// A cell under the lock `code_hash` by `hash_type` with these args, an
/// optional type script and its data.
fn locked_by(
    capacity_ckb: u64,
    code_hash: &str,
    hash_type: &str,
    args: &[u8],
    type_: Option<Script>,
    bytes: &[u8],
) -> (CellOutput, String) {
    (
        output(
            capacity_ckb,
            Script {
                code_hash: code_hash.to_string(),
                hash_type: hash_type.to_string(),
                args: format!("0x{}", hex::encode(args)),
            },
            type_,
        ),
        data(bytes),
    )
}

/// The live funding-lock binary (one of its three registered binaries), read
/// by its data hash on either network (the registry's binary pair: data,
/// data1, data2).
const FIBER_FUNDING_BINARY: &str =
    "0x17b1910fbcfdfc146ee2ed05587f0e862b799d33ca3c8e1c52d18f2f67716e47";

/// A type script no protocol registers: a cell under it is typed, and no
/// reader of a type knows it.
fn unregistered_type() -> Script {
    Script {
        code_hash: format!("0x{}", hex::encode([0x9d; 32])),
        hash_type: "type".to_string(),
        args: "0x".to_string(),
    }
}

/// 57-byte commitment-lock args (relative delay 6 epochs, first settlement);
/// `seed` sets the settlement hash, so two cells carry equal or different
/// args.
fn fiber_commitment_args(seed: u8) -> Vec<u8> {
    let mut args = vec![0x55; 20];
    args.extend(0xa001_0000_0000_0006u64.to_le_bytes());
    args.extend(1u64.to_be_bytes());
    args.extend([seed; 20]);
    args.push(0x00);
    args
}

/// Every Fiber shape the brief of re-sync round B names, on mainnet, one
/// funding source per shape (genesis outputs 0..=9):
/// 1: A opens (an ordinary open); one transaction opens B1 and B2 (two
///    funding outputs).
/// 2: B2, the second, is spent (a cooperative close); a commitment-lock cell
///    is made from nowhere (an ordinary cell).
/// 3: that cell is spent (an ordinary spend); A's funding is spent into a new
///    funding output S (a splice: A closes, S opens, with no party).
/// 4: one transaction opens C and D.
/// 5: C and D are force closed, each into a commitment cell of EQUAL args.
/// 6: C's commitment is spent (C settles); a second cell of the same args is
///    made from nowhere.
/// 7: that cell is spent (ordinary); D's commitment is spent into a new
///    commitment cell (a rotation).
/// 8: the cellbase locks the reward under a funding lock (M opens); D's new
///    commitment is spent (D settles).
/// 9: M's funding is spent (M closes); a cell under the TESTNET funding Type
///    ID is made (on mainnet, an ordinary cell).
/// 10: that cell is spent; B1 and S are spent into ONE commitment output (B1
///    is the first tracked input: force closed, the output its commitment; S
///    closes cooperatively).
///
/// Round 2 of the round (the lead's R1 and R7):
/// 11: one transaction opens X and makes a commitment cell K from nowhere
///    (untracked); one opens Y; one makes a typed (UDT) funding cell U with
///    a 16-byte amount (it opens a channel), a typed one with 8 bytes of data
///    (an ordinary cell: it holds no amount) and a funding cell under the
///    registered funding BINARY by data1 (it opens a channel); one makes an
///    untracked commitment cell K0.
/// 12: K is spent AHEAD of X's funding cell into one commitment output (R1,
///    the first case: the activity's first Fiber input is K, so it reads a
///    `commitment_revocation` of K and a `channel_close` of X; the store's
///    first TRACKED Fiber input is X, so X is force closed into that
///    output); Y is force closed into K1 (tracked).
/// 13: K0 is spent AHEAD of K1 into one commitment output (R1, the second
///    case: the activity reads a `commitment_revocation` of K0 and a
///    `settlement` of K1; the store rotates Y to that output); U, the short
///    typed cell and the binary-pair funding cell are spent (U and the binary
///    pair's channel close, the short typed cell is ordinary).
fn fiber_shapes_chain() -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..10).map(|i| plain(FUND, 0x30 + i as u8)).collect(),
    );
    let funding_cell =
        |capacity: u64, seed: u8| locked(capacity, FIBER_FUNDING_MAINNET, &[seed; 20]);
    let commitment_cell = |capacity: u64, seed: u8| {
        locked(
            capacity,
            FIBER_COMMITMENT_MAINNET,
            &fiber_commitment_args(seed),
        )
    };
    chain.push(
        t(1),
        vec![
            tx(
                0x0b01,
                vec![funding(0)],
                vec![funding_cell(500, 0x41), plain(FUND - 501, 0x30)],
                vec![],
            ),
            tx(
                0x0b02,
                vec![funding(1)],
                vec![
                    funding_cell(500, 0x42),
                    funding_cell(500, 0x43),
                    plain(FUND - 1_001, 0x31),
                ],
                vec![],
            ),
        ],
    );
    chain.push(
        t(2),
        vec![
            tx(
                0x0b03,
                vec![input(tx_hash(0x0b02), 1)],
                vec![plain(499, 0x31)],
                vec![],
            ),
            tx(
                0x0b04,
                vec![funding(2)],
                vec![commitment_cell(300, 0x51), plain(FUND - 301, 0x32)],
                vec![],
            ),
        ],
    );
    chain.push(
        t(3),
        vec![
            tx(
                0x0b05,
                vec![input(tx_hash(0x0b04), 0)],
                vec![plain(299, 0x32)],
                vec![],
            ),
            tx(
                0x0b06,
                vec![input(tx_hash(0x0b01), 0)],
                vec![funding_cell(499, 0x44)],
                vec![],
            ),
        ],
    );
    chain.push(
        t(4),
        vec![tx(
            0x0b07,
            vec![funding(3)],
            vec![
                funding_cell(500, 0x45),
                funding_cell(500, 0x46),
                plain(FUND - 1_001, 0x33),
            ],
            vec![],
        )],
    );
    chain.push(
        t(5),
        vec![
            tx(
                0x0b08,
                vec![input(tx_hash(0x0b07), 0)],
                vec![commitment_cell(499, 0x52)],
                vec![],
            ),
            tx(
                0x0b09,
                vec![input(tx_hash(0x0b07), 1)],
                vec![commitment_cell(499, 0x52)],
                vec![],
            ),
        ],
    );
    chain.push(
        t(6),
        vec![
            tx(
                0x0b0a,
                vec![input(tx_hash(0x0b08), 0)],
                vec![plain(498, 0x33)],
                vec![],
            ),
            tx(
                0x0b0b,
                vec![funding(4)],
                vec![commitment_cell(300, 0x52), plain(FUND - 301, 0x34)],
                vec![],
            ),
        ],
    );
    chain.push(
        t(7),
        vec![
            tx(
                0x0b0c,
                vec![input(tx_hash(0x0b0b), 0)],
                vec![plain(299, 0x34)],
                vec![],
            ),
            tx(
                0x0b0d,
                vec![input(tx_hash(0x0b09), 0)],
                vec![commitment_cell(498, 0x53)],
                vec![],
            ),
        ],
    );
    // 8: the miner's reward under a funding lock.
    let number = chain.next_number();
    chain.blocks.push(BlockResponseWithCycles {
        block: BlockView {
            header: header(number, t(8)),
            uncles: vec![],
            transactions: vec![
                cellbase(number, vec![funding_cell(1_000, 0x47)]),
                tx(
                    0x0b0e,
                    vec![input(tx_hash(0x0b0d), 0)],
                    vec![plain(497, 0x33)],
                    vec![],
                ),
            ],
            proposals: vec![],
        },
        cycles: None,
    });
    chain.push(
        t(9),
        vec![
            tx(
                0x0b0f,
                vec![input(tx_hash(0xc000 + 8), 0)],
                vec![plain(999, 0x35)],
                vec![],
            ),
            tx(
                0x0b10,
                vec![funding(5)],
                vec![
                    locked(500, FIBER_FUNDING_TESTNET, &[0x48; 20]),
                    plain(FUND - 501, 0x35),
                ],
                vec![],
            ),
        ],
    );
    chain.push(
        t(10),
        vec![
            tx(
                0x0b11,
                vec![input(tx_hash(0x0b10), 0)],
                vec![plain(499, 0x35)],
                vec![],
            ),
            tx(
                0x0b12,
                vec![input(tx_hash(0x0b02), 0), input(tx_hash(0x0b06), 0)],
                vec![commitment_cell(998, 0x54)],
                vec![],
            ),
        ],
    );
    let mut amount = 7_000u128.to_le_bytes().to_vec();
    amount.extend([0xee; 4]);
    chain.push(
        t(11),
        vec![
            tx(
                0x0b13,
                vec![funding(6)],
                vec![
                    funding_cell(500, 0x49),
                    commitment_cell(300, 0x56),
                    plain(FUND - 801, 0x36),
                ],
                vec![],
            ),
            tx(
                0x0b14,
                vec![funding(7)],
                vec![funding_cell(500, 0x4a), plain(FUND - 501, 0x37)],
                vec![],
            ),
            tx(
                0x0b15,
                vec![funding(8)],
                vec![
                    locked_by(
                        500,
                        FIBER_FUNDING_MAINNET,
                        "type",
                        &[0x4b; 20],
                        Some(xudt_type()),
                        &amount,
                    ),
                    locked_by(
                        500,
                        FIBER_FUNDING_MAINNET,
                        "type",
                        &[0x4c; 20],
                        Some(unregistered_type()),
                        &[0x01; 8],
                    ),
                    locked_by(500, FIBER_FUNDING_BINARY, "data1", &[0x4d; 20], None, &[]),
                    plain(FUND - 1_501, 0x38),
                ],
                vec![],
            ),
            tx(
                0x0b18,
                vec![funding(9)],
                vec![commitment_cell(300, 0x59), plain(FUND - 301, 0x39)],
                vec![],
            ),
        ],
    );
    chain.push(
        t(12),
        vec![
            tx(
                0x0b16,
                vec![input(tx_hash(0x0b13), 1), input(tx_hash(0x0b13), 0)],
                vec![commitment_cell(799, 0x57)],
                vec![],
            ),
            tx(
                0x0b17,
                vec![input(tx_hash(0x0b14), 0)],
                vec![commitment_cell(499, 0x58)],
                vec![],
            ),
        ],
    );
    chain.push(
        t(13),
        vec![
            tx(
                0x0b19,
                vec![input(tx_hash(0x0b18), 0), input(tx_hash(0x0b17), 0)],
                vec![commitment_cell(798, 0x5a)],
                vec![],
            ),
            tx(
                0x0b1a,
                vec![
                    input(tx_hash(0x0b15), 0),
                    input(tx_hash(0x0b15), 1),
                    input(tx_hash(0x0b15), 2),
                ],
                vec![plain(1_499, 0x38)],
                vec![],
            ),
        ],
    );
    chain.blocks
}

/// A testnet chain: a channel force closed into the 20-byte P2WSH commitment
/// of the 2024 testnet deployments, which is then spent (the channel
/// settles); and a cell under the MAINNET funding Type ID (on testnet, an
/// ordinary cell), made and spent.
fn fiber_testnet_chain() -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..2).map(|i| plain(FUND, 0x30 + i as u8)).collect(),
    );
    chain.push(
        t(1),
        vec![
            tx(
                0x0c01,
                vec![funding(0)],
                vec![
                    locked(500, FIBER_FUNDING_TESTNET, &[0x41; 20]),
                    plain(FUND - 501, 0x30),
                ],
                vec![],
            ),
            tx(
                0x0c02,
                vec![funding(1)],
                vec![
                    locked(500, FIBER_FUNDING_MAINNET, &[0x42; 20]),
                    plain(FUND - 501, 0x31),
                ],
                vec![],
            ),
        ],
    );
    chain.push(
        t(2),
        vec![
            tx(
                0x0c03,
                vec![input(tx_hash(0x0c01), 0)],
                vec![locked(499, FIBER_COMMITMENT_TESTNET, &[0x2a; 20])],
                vec![],
            ),
            tx(
                0x0c04,
                vec![input(tx_hash(0x0c02), 0)],
                vec![plain(499, 0x31)],
                vec![],
            ),
        ],
    );
    chain.push(
        t(3),
        vec![tx(
            0x0c05,
            vec![input(tx_hash(0x0c03), 0)],
            vec![plain(498, 0x30)],
            vec![],
        )],
    );
    chain.blocks
}

/// The [`Network`](ckbadger_indexer::parser::registry::Network) a store
/// configured for `network` serves: the one value the sync paths take.
fn network_named(network: &str) -> ckbadger_indexer::parser::registry::Network {
    match network {
        "mainnet" => ckbadger_indexer::parser::registry::Network::Mainnet,
        "testnet" => ckbadger_indexer::parser::registry::Network::Testnet,
        other => panic!("no CKB network is named {other}"),
    }
}

/// The stores of a network: an indexer under the journal discipline.
fn open_stores_on(network: &str) -> Stores {
    open_stores_on_with(&GenesisConstants::fixture(), network)
}

/// [`open_stores_on`] with `genesis`'s constants (a recorded chain's).
pub(crate) fn open_stores_on_with(genesis: &GenesisConstants, network: &str) -> Stores {
    let FixtureStores {
        domain,
        _append: append,
        _dirs,
    } = open_fixture_stores_with(genesis);
    // As in production (entry.rs): from the indexer's first write on, an
    // unjournaled commit may write a Journal-class key only where
    // OUTSIDE_JOURNAL covers it, so every path this suite drives is checked.
    domain.enforce_journal_discipline();
    let indexer = indexer_with_stores(domain.clone(), append.clone(), network, -1, None);
    Stores {
        domain,
        _append: append,
        indexer,
        _dirs,
    }
}

/// `chain` as the bulk sync builds it and as the live path writes it a block
/// per batch and in one batch, on `network`; each path's stop, if it stops
/// ([`three_ways_on`] to the chain's last block, the parser ahead of the
/// writer included).
async fn fiber_chain_on_three_ways(
    chain: &[BlockResponseWithCycles],
    network: &str,
) -> Result<(FixtureStores, Stores, Stores), String> {
    three_ways_on(network, chain, chain.len() - 1).await
}

/// The three ways write one store, whole, and the same cell payloads.
fn assert_three_ways_write_one_store(bulk: &FixtureStores, per_block: &Stores, one_batch: &Stores) {
    assert_three_ways_write_one_store_at("", bulk, per_block, one_batch);
}

/// [`assert_three_ways_write_one_store`], its failures prefixed by `what`
/// (the case and the tip): the one comparison of the three ways both rounds'
/// parity tests make (the join, J6).
fn assert_three_ways_write_one_store_at(
    what: &str,
    bulk: &FixtureStores,
    per_block: &Stores,
    one_batch: &Stores,
) {
    for (shape, live) in [
        ("a block per batch", per_block),
        ("the chain in one batch", one_batch),
    ] {
        compare_dumps(
            &rows_both_paths_write(&live.domain),
            &rows_both_paths_write(&bulk.domain),
            &format!("{what}live ({shape}) vs the bulk sync"),
        )
        .unwrap_or_else(|report| panic!("{report}"));
        assert_eq!(
            cell_payloads(&live._append),
            cell_payloads(&bulk._append),
            "{what}CF_CELLS, live ({shape}) vs the bulk sync"
        );
    }
}

fn fiber_channel_of(
    store: &CkbadgerStore,
    funding_tx: u16,
    index: u32,
) -> Option<ckbadger_store::types::FiberChannel> {
    store
        .get_fiber_channel(&keys::encode_fiber_channel_id(&tx_hash(funding_tx), index))
        .unwrap()
}

/// The Fiber actions of a transaction, as `(action, its cell's out point)`.
fn fiber_actions_of(store: &CkbadgerStore, tag: u16) -> Vec<(String, String)> {
    let hash = tx_hash(tag);
    let (block, tx_index) = store.get_tx_location(&hash).unwrap().unwrap();
    let actions = store
        .get_tx_actions(block, tx_index, &hash)
        .unwrap()
        .expect("the activity row");
    actions
        .protocol_actions
        .iter()
        .filter(|action| action.protocol == "fiber")
        .map(|action| {
            let metadata = action.metadata_value().unwrap();
            let key = match action.action.as_str() {
                "settlement" => "commitmentOutpoint",
                "commitment_revocation" => "oldCommitmentOutpoint",
                _ => "channelOutpoint",
            };
            (
                action.action.clone(),
                metadata[key].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn out_point_hex(tag: u16, index: u32) -> String {
    format!(
        "0x{}",
        hex::encode(keys::encode_fiber_outpoint(&tx_hash(tag), index))
    )
}

/// Re-sync round B, rules 1 to 3: every shape of [`fiber_shapes_chain`] —
/// a second funding output spent, a commitment cell from nowhere spent, a
/// splice, two channels force closed into equal args, a second commitment
/// cell of equal args, a funding output in a cellbase, the other network's
/// funding Type ID, two funding inputs into one commitment output, and an
/// ordinary open, close, force close, rotation and settlement — is indexed
/// by both sync paths, the live path a block per batch and in one batch,
/// into ONE store, whole; nothing stops. The channels and the activity's
/// Fiber actions are what the rules say.
#[tokio::test]
async fn every_fiber_shape_is_indexed_alike_by_both_sync_paths() {
    use ckbadger_store::types::FiberChannelState::{CooperativelyClosed, ForceClosed, Settled};
    let chain = fiber_shapes_chain();
    let (bulk, per_block, one_batch) = fiber_chain_on_three_ways(&chain, "mainnet")
        .await
        .unwrap_or_else(|stops| panic!("{stops}"));
    assert_three_ways_write_one_store(&bulk, &per_block, &one_batch);

    for (path, store) in [
        ("bulk", &bulk.domain),
        ("live, a block per batch", &per_block.domain),
        ("live, one batch", &one_batch.domain),
    ] {
        let state = |funding_tx: u16, index: u32| {
            fiber_channel_of(store, funding_tx, index)
                .unwrap_or_else(|| panic!("{path}: no channel 0x{funding_tx:04x}:{index}"))
                .state
        };
        // Every funding output opened its channel: A, B1, B2, S, C, D, M;
        // round 2: X, Y, U (typed) and the binary pair's (not the typed cell
        // whose data holds no amount).
        let channels = store.list_fiber_channels(1_000, None, None).unwrap();
        assert_eq!(channels.len(), 11, "{path}: {channels:?}");
        assert_eq!(state(0x0b01, 0), CooperativelyClosed, "{path}: A (spliced)");
        assert_eq!(state(0x0b02, 0), ForceClosed, "{path}: B1");
        assert_eq!(state(0x0b02, 1), CooperativelyClosed, "{path}: B2");
        assert_eq!(state(0x0b06, 0), CooperativelyClosed, "{path}: S");
        assert_eq!(state(0x0b07, 0), Settled, "{path}: C");
        assert_eq!(state(0x0b07, 1), Settled, "{path}: D");
        assert_eq!(state(0xc000 + 8, 0), CooperativelyClosed, "{path}: M");
        // The splice's new channel has no party: both its cells had a Fiber
        // role.
        assert!(
            fiber_channel_of(store, 0x0b06, 0)
                .unwrap()
                .participants
                .is_empty(),
            "{path}: S has no party"
        );
        // The other network's funding Type ID opened nothing.
        assert!(fiber_channel_of(store, 0x0b10, 0).is_none(), "{path}");
        // B1 names the commitment of the transaction that closed it.
        let b1 = fiber_channel_of(store, 0x0b02, 0).unwrap();
        assert_eq!(
            (b1.commitment_tx_hash, b1.commitment_output_index),
            (Some(tx_hash(0x0b12).to_vec()), Some(0)),
            "{path}"
        );
        // D rotated: its settled row names the cell its settlement spent.
        let d = fiber_channel_of(store, 0x0b07, 1).unwrap();
        assert_eq!(
            (d.commitment_tx_hash, d.settlement_tx_hash),
            (
                Some(tx_hash(0x0b0d).to_vec()),
                Some(tx_hash(0x0b0e).to_vec())
            ),
            "{path}"
        );
        // The commitment index: each tracked cell by its out point, equal
        // args or not; the cells from nowhere are tracked by no channel.
        let tracked = |tag: u16| {
            store
                .get_fiber_channel_id_by_commitment(&tx_hash(tag), 0)
                .unwrap()
        };
        let id = |tag: u16, index: u32| Some(keys::encode_fiber_channel_id(&tx_hash(tag), index));
        assert_eq!(tracked(0x0b08), id(0x0b07, 0), "{path}: C's commitment");
        assert_eq!(tracked(0x0b09), id(0x0b07, 1), "{path}: D's commitment");
        assert_eq!(tracked(0x0b0d), id(0x0b07, 1), "{path}: D's rotation");
        assert_eq!(tracked(0x0b12), id(0x0b02, 0), "{path}: B1's commitment");
        assert_eq!(tracked(0x0b04), None, "{path}: from nowhere");
        assert_eq!(tracked(0x0b0b), None, "{path}: equal args, from nowhere");

        // The activity: one action per Fiber cell, each naming its cell.
        assert_eq!(
            fiber_actions_of(store, 0x0b02),
            vec![
                ("channel_open".to_string(), out_point_hex(0x0b02, 0)),
                ("channel_open".to_string(), out_point_hex(0x0b02, 1)),
            ],
            "{path}: two funding outputs"
        );
        assert_eq!(
            fiber_actions_of(store, 0x0b05),
            vec![("settlement".to_string(), out_point_hex(0x0b04, 0))],
            "{path}: a commitment cell from nowhere, spent"
        );
        assert_eq!(
            fiber_actions_of(store, 0x0b06),
            vec![
                ("channel_close".to_string(), out_point_hex(0x0b01, 0)),
                ("channel_open".to_string(), out_point_hex(0x0b06, 0)),
            ],
            "{path}: the splice"
        );
        assert_eq!(
            fiber_actions_of(store, 0x0b12),
            vec![
                ("force_close".to_string(), out_point_hex(0x0b02, 0)),
                ("channel_close".to_string(), out_point_hex(0x0b06, 0)),
            ],
            "{path}: two funding inputs into one commitment output"
        );
        assert!(fiber_actions_of(store, 0x0b10).is_empty(), "{path}");
        assert!(fiber_actions_of(store, 0x0b11).is_empty(), "{path}");

        // R7: a typed (UDT) funding cell opens a channel of its token, with
        // its amount; a typed one whose data holds no amount is ordinary where
        // it is made and where it is spent; the live registered binary by data1
        // opens a channel on mainnet too. U and the binary pair's close.
        let u = fiber_channel_of(store, 0x0b15, 0).expect("U, the typed channel");
        assert_eq!(u.state, CooperativelyClosed, "{path}: U");
        assert_eq!(u.udt_amount, Some(7_000), "{path}: U's amount");
        assert_eq!(
            u.udt_type_hash.as_deref(),
            Some(
                ckbadger_indexer::parser::ScriptParser::compute_script_hash(&xudt_type())
                    .as_slice()
            ),
            "{path}: U's token"
        );
        assert!(
            fiber_channel_of(store, 0x0b15, 1).is_none(),
            "{path}: short"
        );
        assert_eq!(state(0x0b15, 2), CooperativelyClosed, "{path}: binary pair");
        assert_eq!(
            fiber_actions_of(store, 0x0b15),
            vec![
                ("channel_open".to_string(), out_point_hex(0x0b15, 0)),
                ("channel_open".to_string(), out_point_hex(0x0b15, 2)),
            ],
            "{path}: U and the binary pair open; the short typed cell does not"
        );
        assert_eq!(
            fiber_actions_of(store, 0x0b1a),
            vec![
                ("channel_close".to_string(), out_point_hex(0x0b15, 0)),
                ("channel_close".to_string(), out_point_hex(0x0b15, 2)),
            ],
            "{path}: U and the binary pair close"
        );

        // R1: an untracked commitment cell spent AHEAD of a tracked Fiber
        // input. The two rules are kept as they are: the activity's first
        // Fiber input owns the commitment output; the store's first TRACKED
        // Fiber input does. Ahead of a funding cell: the row reads a
        // revocation of K and a close of X; the store force closes X into the
        // output.
        let x = fiber_channel_of(store, 0x0b13, 0).unwrap();
        assert_eq!(x.state, ForceClosed, "{path}: X");
        assert_eq!(
            (x.commitment_tx_hash, x.commitment_output_index),
            (Some(tx_hash(0x0b16).to_vec()), Some(0)),
            "{path}: X's commitment"
        );
        assert_eq!(tracked(0x0b13), None, "{path}: K was never tracked");
        assert_eq!(tracked(0x0b16), id(0x0b13, 0), "{path}: X's commitment");
        let action_of = |tag: u16| {
            let hash = tx_hash(tag);
            let (block, tx_index) = store.get_tx_location(&hash).unwrap().unwrap();
            store
                .get_tx_actions(block, tx_index, &hash)
                .unwrap()
                .unwrap()
                .protocol_actions
                .into_iter()
                .filter(|action| action.protocol == "fiber")
                .map(|action| (action.action.clone(), action.metadata_value().unwrap()))
                .collect::<Vec<_>>()
        };
        let first = action_of(0x0b16);
        assert_eq!(
            first
                .iter()
                .map(|(action, meta)| (
                    action.as_str(),
                    meta["oldCommitmentOutpoint"].clone(),
                    meta["newCommitmentOutpoint"].clone(),
                    meta["channelOutpoint"].clone()
                ))
                .collect::<Vec<_>>(),
            vec![
                (
                    "commitment_revocation",
                    serde_json::json!(out_point_hex(0x0b13, 1)),
                    serde_json::json!(out_point_hex(0x0b16, 0)),
                    serde_json::Value::Null,
                ),
                (
                    "channel_close",
                    serde_json::Value::Null,
                    serde_json::Value::Null,
                    serde_json::json!(out_point_hex(0x0b13, 0)),
                ),
            ],
            "{path}: K ahead of X's funding cell"
        );
        // Ahead of a tracked commitment cell: the row reads a revocation of
        // K0 and a settlement of K1; the store rotates Y to the output.
        let y = fiber_channel_of(store, 0x0b14, 0).unwrap();
        assert_eq!(y.state, ForceClosed, "{path}: Y rotated, not settled");
        assert_eq!(
            (
                y.commitment_tx_hash,
                y.commitment_output_index,
                y.settlement_tx_hash
            ),
            (Some(tx_hash(0x0b19).to_vec()), Some(0), None),
            "{path}: Y's commitment"
        );
        assert_eq!(tracked(0x0b17), id(0x0b14, 0), "{path}: K1");
        assert_eq!(tracked(0x0b18), None, "{path}: K0 was never tracked");
        assert_eq!(tracked(0x0b19), id(0x0b14, 0), "{path}: Y's rotation");
        assert_eq!(
            fiber_actions_of(store, 0x0b19),
            vec![
                (
                    "commitment_revocation".to_string(),
                    out_point_hex(0x0b18, 0)
                ),
                ("settlement".to_string(), out_point_hex(0x0b17, 0)),
            ],
            "{path}: K0 ahead of K1"
        );
        assert_eq!(
            action_of(0x0b19)[0].1["newCommitmentOutpoint"],
            serde_json::json!(out_point_hex(0x0b19, 0)),
            "{path}"
        );
    }
}

/// Re-sync round B on testnet: a force close into the 20-byte P2WSH
/// commitment tracks it (no delay), its spend settles the channel; the
/// mainnet funding Type ID is an ordinary cell there. Both sync paths, one
/// store.
#[tokio::test]
async fn the_testnet_p2wsh_commitment_is_tracked_alike_by_both_sync_paths() {
    use ckbadger_store::types::FiberChannelState::Settled;
    let chain = fiber_testnet_chain();
    let (bulk, per_block, one_batch) = fiber_chain_on_three_ways(&chain, "testnet")
        .await
        .unwrap_or_else(|stops| panic!("{stops}"));
    assert_three_ways_write_one_store(&bulk, &per_block, &one_batch);
    for (path, store) in [
        ("bulk", &bulk.domain),
        ("live, a block per batch", &per_block.domain),
        ("live, one batch", &one_batch.domain),
    ] {
        let channel = fiber_channel_of(store, 0x0c01, 0).expect("the testnet channel");
        assert_eq!(channel.state, Settled, "{path}");
        assert_eq!(
            channel.commitment_tx_hash,
            Some(tx_hash(0x0c03).to_vec()),
            "{path}"
        );
        assert_eq!(channel.delay_epoch, None, "{path}: P2WSH carries no delay");
        assert_eq!(
            channel.settlement_tx_hash,
            Some(tx_hash(0x0c05).to_vec()),
            "{path}"
        );
        assert!(fiber_channel_of(store, 0x0c02, 0).is_none(), "{path}");
        assert_eq!(
            store.list_fiber_channels(1_000, None, None).unwrap().len(),
            1,
            "{path}"
        );
    }
}

/// The join of rounds B and C (J1): on round B's testnet seam a `.cell` name
/// under the TESTNET namespace ([`DOTCELL_NAMESPACE`]) is an item and one
/// under MAINNET's an ordinary cell with the marker, on both sync paths: the
/// network the one read asks is the store's, carried down from the seam.
/// 1: `alice` under the testnet namespace; 2: `bob` under mainnet's.
fn dotcell_names_on_testnet_chain() -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..2).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    for (n, tag, namespace, label) in [
        (1u64, 0x0d01u16, DOTCELL_NAMESPACE, "alice"),
        (2, 0x0d02, DOTCELL_NAMESPACE_MAINNET, "bob"),
    ] {
        chain.push(
            t(n),
            vec![tx(
                tag,
                vec![funding(n as u32 - 1)],
                vec![
                    {
                        // The testnet Cells Account type script and lock (re-sync
                        // round E, rule 1: it was mainnet's, whose Type IDs run
                        // nothing on testnet; the union read them as `.cell`'s).
                        let (mut cell, bytes) =
                            dotcell_name_under(namespace, 300, label, [0x0a; 20]);
                        cell.lock.code_hash = DOTCELL_ACCOUNT_LOCK_TESTNET.to_string();
                        cell.type_.as_mut().unwrap().code_hash =
                            DOTCELL_ACCOUNT_TYPE_TESTNET.to_string();
                        (cell, bytes)
                    },
                    plain(FUND - 301, 0x20 + n as u8),
                ],
                vec![witness_with_records(&[0, 0]), "0x".to_string()],
            )],
        );
    }
    chain.blocks
}

#[tokio::test]
async fn on_the_testnet_seam_a_dotcell_name_is_read_under_the_testnet_namespace() {
    let chain = dotcell_names_on_testnet_chain();
    let (bulk, per_block, one_batch) = fiber_chain_on_three_ways(&chain, "testnet")
        .await
        .unwrap_or_else(|stops| panic!("{stops}"));
    for (path, store) in [
        ("bulk", &bulk.domain),
        ("live, a block per batch", &per_block.domain),
        ("live, one batch", &one_batch.domain),
    ] {
        assert_eq!(
            unindexed_markers(store),
            vec![unindexed_marker_key(tx_hash(0x0d02), 0)],
            "{path}: the name under mainnet's namespace is an ordinary cell with the marker, \
             the one under testnet's is not"
        );
        let names: Vec<Vec<u8>> = dump_domain(store)
            .into_keys()
            .filter(|(cf, _)| *cf == ckbadger_store::CF_IDENTITY_DATA)
            .map(|(_, key)| key)
            .collect();
        assert_eq!(
            names.len(),
            1,
            "{path}: one `.cell` name, the one under the testnet namespace: {names:?}"
        );
    }
    assert_three_ways_write_one_store(&bulk, &per_block, &one_batch);
}

/// Re-sync round B, rule 2: a miner can take the block reward under a
/// funding lock. The bulk sync opened that channel (it applied the Fiber
/// reducer to every transaction) and the live path did not (it skipped the
/// cellbase before the Fiber writer), so the two paths differed, and the
/// live path stopped at the funding cell's spend. Both paths open it and
/// close it now, into one store.
#[tokio::test]
async fn a_funding_output_in_a_cellbase_opens_a_channel_on_both_sync_paths() {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    chain.genesis(T_EVENING - 10 * MINUTE, vec![plain(FUND, 0x30)]);
    let number = chain.next_number();
    chain.blocks.push(BlockResponseWithCycles {
        block: BlockView {
            header: header(number, t(1)),
            uncles: vec![],
            transactions: vec![cellbase(
                number,
                vec![locked(1_000, FIBER_FUNDING_MAINNET, &[0x47; 20])],
            )],
            proposals: vec![],
        },
        cycles: None,
    });
    chain.push(
        t(2),
        vec![tx(
            0x0e01,
            vec![input(tx_hash(0xc000 + 1), 0)],
            vec![plain(999, 0x35)],
            vec![],
        )],
    );
    let chain = chain.blocks;
    let (bulk, per_block, one_batch) = fiber_chain_on_three_ways(&chain, "mainnet")
        .await
        .unwrap_or_else(|stops| panic!("{stops}"));
    assert_three_ways_write_one_store(&bulk, &per_block, &one_batch);
    for (path, store) in [("bulk", &bulk.domain), ("live", &per_block.domain)] {
        let channel = fiber_channel_of(store, 0xc000 + 1, 0).expect("the miner's channel");
        assert_eq!(
            channel.state,
            ckbadger_store::types::FiberChannelState::CooperativelyClosed,
            "{path}"
        );
        assert_eq!(channel.open_block, 1, "{path}");
        assert_eq!(
            channel.close_tx_hash,
            Some(tx_hash(0x0e01).to_vec()),
            "{path}"
        );
    }
}

/// Re-sync round B: each block of [`fiber_shapes_chain`] rolls back byte for
/// byte — rolled back, the domain store equals one that synced only to the
/// fork; replayed, it is the store before the rollback — a block per batch,
/// and with every fork inside a multi-block batch. The multi-block plan cuts
/// at the UTC+8 day's turn (block 6): a batch that holds two days writes the
/// sealed day's DAO snapshot row in the journal, so a replay cut elsewhere
/// would journal another previous value (`docs/prompts/REORG_HANDLING.md`,
/// the journal depends on where the batches are cut).
#[tokio::test]
async fn every_fiber_shape_rolls_back_byte_equal() {
    let chain = fiber_shapes_chain();
    let tip = chain.len() - 1;
    let forks: Vec<usize> = (0..tip).collect();
    assert_rollback_properties(&chain, &single_block_plan(chain.len()), tip, &forks).await;
    assert_rollback_properties(&chain, &[0..=0, 1..=5, 6..=tip], tip, &forks).await;
}

/// Re-sync round B, round 2 (R7): each block of [`fiber_testnet_chain`]
/// rolls back byte for byte on a TESTNET store: the force close into the
/// 20-byte P2WSH commitment (tracked, no delay), its settlement, and the
/// mainnet funding Type ID's ordinary cell; a block per batch and the chain
/// in one batch.
#[tokio::test]
async fn the_testnet_p2wsh_chain_rolls_back_byte_equal() {
    let chain = fiber_testnet_chain();
    let tip = chain.len() - 1;
    let forks: Vec<usize> = (0..tip).collect();
    assert_rollback_properties_on(
        "testnet",
        &chain,
        &single_block_plan(chain.len()),
        tip,
        &forks,
    )
    .await;
    let one_batch = 0..=tip;
    assert_rollback_properties_on(
        "testnet",
        &chain,
        std::slice::from_ref(&one_batch),
        tip,
        &forks,
    )
    .await;
}

/// Re-sync round B, round 2 (R7): the hand-over. The bulk sync builds
/// [`fiber_shapes_chain`] to block `k` and completes; the live path takes the
/// store over (the startup steps) and writes the rest a block a batch. At
/// every cut `k` the store equals, whole, the store the live path writes from
/// genesis and the one the bulk sync builds of the whole chain. Cut at 4 it
/// holds the case the round names: D opened in the first part, force closed
/// (5), rotated (7) and settled (8) in the second; B1 opened in the first part
/// (1) and closed across the cut (10); and every later cut moves the line
/// through the other shapes (the splice, the cellbase's channel, the untracked
/// commitment spent ahead of a tracked input, the typed and binary-pair
/// channels).
#[tokio::test]
async fn a_bulk_sync_taken_over_by_the_live_path_at_any_block_writes_the_store_of_either_path() {
    let chain = fiber_shapes_chain();
    let tip = chain.len() - 1;
    // Every store starts as production's does: the label import every start
    // runs, before the first block (by either path); then the whole chain by
    // one path, for the references.
    let all_live = open_stores_on("mainnet");
    startup_label_import(&all_live.domain, "mainnet").unwrap();
    sync_prefix(&all_live, &chain, &single_block_plan(chain.len()), 0, tip).await;
    let all_bulk = open_fixture_stores();
    startup_label_import(&all_bulk.domain, "mainnet").unwrap();
    ckbadger_indexer::sync::bulk_build_into_stores_on_network_for_test(
        &all_bulk.domain,
        &all_bulk._append,
        &chain,
        ckbadger_indexer::parser::registry::Network::Mainnet,
    )
    .unwrap_or_else(|e| panic!("bulk build of the whole chain: {e:#}"));
    compare_dumps(
        &rows_both_paths_write(&all_live.domain),
        &rows_both_paths_write(&all_bulk.domain),
        "all live vs all bulk",
    )
    .unwrap_or_else(|report| panic!("{report}"));

    let mut failures = Vec::new();
    for cut in 1..tip {
        let FixtureStores {
            domain,
            _append: append,
            _dirs,
        } = open_fixture_stores();
        startup_label_import(&domain, "mainnet").unwrap();
        ckbadger_indexer::sync::bulk_build_into_stores_on_network_for_test(
            &domain,
            &append,
            &chain[..=cut],
            ckbadger_indexer::parser::registry::Network::Mainnet,
        )
        .unwrap_or_else(|e| panic!("bulk build to {cut}: {e:#}"));
        let indexer = restart(domain.clone(), append.clone(), "mainnet")
            .unwrap_or_else(|e| panic!("restart after the bulk build to {cut}: {e:#}"));
        let taken_over = Stores {
            domain,
            _append: append,
            indexer,
            _dirs,
        };
        sync_prefix(
            &taken_over,
            &chain,
            &single_block_plan(chain.len()),
            cut + 1,
            tip,
        )
        .await;
        for (name, reference, cells) in [
            ("all live", &all_live.domain, &all_live._append),
            ("all bulk", &all_bulk.domain, &all_bulk._append),
        ] {
            if let Err(report) = compare_dumps(
                &rows_both_paths_write(&taken_over.domain),
                &rows_both_paths_write(reference),
                &format!("bulk to {cut}, then live to {tip}, vs {name}"),
            ) {
                failures.push(report);
            }
            if cell_payloads(&taken_over._append) != cell_payloads(cells) {
                failures.push(format!("CF_CELLS, bulk to {cut} then live, vs {name}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

// ---------------------------------------------------------------------------
// The journal oracle (store refactor lane B, B-2 … B-4)
// ---------------------------------------------------------------------------

/// Rows whose every live write is attributed to its block, so the journal
/// alone restores them: a whole column family, or one key prefix of a `stats_*`
/// CF. Grows writer by writer through B-3; at B-5 it is every domain CF and
/// the production rollback is the journal.
const JOURNAL_COVERED: &[(&str, Option<u8>)] = &[
    // RangeByBlock: the key starts with the block number.
    (ckbadger_store::CF_BLOCK_HEADERS, None),
    (ckbadger_store::CF_TX_INDEX, None),
    (ckbadger_store::CF_TX_ACTIONS, None),
    (ckbadger_store::CF_REORG_UNDO_LOG_BY_BLOCK, None),
    // B-2: the eight entity stats families, through the stats side of the
    // block overlay.
    (
        ckbadger_store::CF_STATS_SCRIPT,
        Some(keys::STATS_PREFIX_SCRIPT_DAILY),
    ),
    (
        ckbadger_store::CF_STATS_TOKEN,
        Some(keys::STATS_PREFIX_TOKEN_DAILY),
    ),
    (
        ckbadger_store::CF_STATS_TOKEN,
        Some(keys::STATS_PREFIX_TOKEN_HOURLY),
    ),
    (
        ckbadger_store::CF_STATS_SPORE,
        Some(keys::STATS_PREFIX_CLUSTER_DAILY),
    ),
    (
        ckbadger_store::CF_STATS_SPORE,
        Some(keys::STATS_PREFIX_SPORE_DAILY),
    ),
    (
        ckbadger_store::CF_STATS_SPORE,
        Some(keys::STATS_PREFIX_SPORE_HOURLY),
    ),
    (
        ckbadger_store::CF_STATS_MNFT,
        Some(keys::STATS_PREFIX_OBJECT_DAILY),
    ),
    (
        ckbadger_store::CF_STATS_MNFT,
        Some(keys::STATS_PREFIX_OBJECT_HOURLY),
    ),
    // B-3 spore.rs: the object loop's protocol writes are scoped per block,
    // cluster capacity is folded per block, type-index rows carry their block.
    (ckbadger_store::CF_SPORE_DATA, None),
    (ckbadger_store::CF_SPORE_BY_CLUSTER, None),
    (ckbadger_store::CF_CLUSTER_AGG, None),
    (ckbadger_store::CF_STATS_SPORE, None),
    // C-4b: the object outpoint indexes (spore / did:ckb / `.bit Cell` items,
    // mNFT classes and tokens, `.bit` accounts) moved out of `stats_spore` /
    // `stats_mnft`; written by the same object-loop writes, in the block of
    // the output they index.
    (ckbadger_store::CF_OBJECT_OUTPOINTS, None),
    (ckbadger_store::CF_OBJECT_OUTPOINT_BY_ID, None),
    (ckbadger_store::CF_IDENTITY_DATA, None),
    (ckbadger_store::store::CF_IDENTITY_BY_COLLECTION, None),
    (ckbadger_store::store::CF_STATS_IDENTITY, None),
    // B-3 addresses.rs: address balances and script reference usage are
    // applied block by block. `script_info` is not here (lane
    // rd/api-lock-names, T N3): it holds the pseudo deployments' labels,
    // which label import alone writes, and a block's batch writing it is
    // refused (`store.rs` `label_import_is_the_only_writer_of_script_info`),
    // so no journal row restores it.
    (ckbadger_store::CF_ADDR_BALANCE, None),
    (ckbadger_store::store::CF_SCRIPT_REFERENCE_INFO, None),
    // B-3 addresses.rs: the script version / family rollups are recomputed
    // and written per block that moves a reference or a Type ID binding.
    (ckbadger_store::store::CF_SCRIPT_VERSIONS, None),
    (ckbadger_store::store::CF_SCRIPT_FAMILIES, None),
    (ckbadger_store::store::CF_SCRIPT_VERSIONS_BY_FAMILY, None),
    (ckbadger_store::store::CF_SCRIPT_VERSIONS_BY_LABEL, None),
    (ckbadger_store::store::CF_SCRIPT_REFERENCE_TO_VERSION, None),
    (ckbadger_store::store::CF_SCRIPT_FAMILY_BY_NAME, None),
    // B-3 statistics.rs: the chain statistics (daily, hourly, daily block,
    // miner, epoch, block / epoch time histograms) and the activity buckets
    // (with their live per-address rows) are written per block.
    (ckbadger_store::CF_STATS_CHAIN, None),
    // B-3 sync/batch.rs: the activity pass is scoped per block (addr_txs and
    // addr_txs_by_prefix rows, TxActions bucket index rows), and the
    // per-prefix participation counters and the collection activity day
    // counters are staged block by block.
    (ckbadger_store::CF_ADDR_TXS, None),
    (ckbadger_store::CF_ADDR_TXS_BY_PREFIX, None),
    (ckbadger_store::CF_TX_ACTIONS_BY_BUCKET, None),
    (ckbadger_store::CF_ADDR_PREFIX_STATS, None),
    (ckbadger_store::CF_COLLECTION_ACTIVITY_DAILY, None),
    // The Fiber channel lifecycle (`process_fiber_channel_events`, its only
    // live writer) runs inside the same per-block activity pass, so it is
    // scoped with it.
    (ckbadger_store::CF_FIBER_CHANNELS, None),
    (ckbadger_store::CF_ADDR_FIBER_CHANNELS, None),
    (ckbadger_store::CF_FIBER_CHANNEL_BY_COMMITMENT, None),
    // B-3 chain.rs: each block header's `block_hash_index` row and each
    // transaction's `tx_hash_map` row are written in their block's scope.
    (ckbadger_store::CF_BLOCK_HASH_INDEX, None),
    (ckbadger_store::CF_TX_HASH_MAP, None),
    // B-3 cells.rs: a created cell's live marker, lock script and index rows
    // in its creating block's scope; a consumed cell's consumed marker,
    // live-marker delete and index-row deletes in its consuming block's.
    (ckbadger_store::CF_LIVE_CELLS, None),
    (ckbadger_store::CF_CONSUMED_CELLS, None),
    (ckbadger_store::CF_LOCK_SCRIPTS, None),
    (ckbadger_store::CF_CELL_BY_LOCK, None),
    (ckbadger_store::CF_CELL_BY_LOCK_CODE, None),
    (ckbadger_store::CF_CELL_BY_TYPE, None),
    (ckbadger_store::CF_CELL_BY_TYPE_CODE, None),
    (ckbadger_store::CF_CELL_BY_DATA_HASH, None),
    // B-3 udt.rs: a token row and its `stats_token` transfer counter are
    // written at every block that moves them, holder rows and both
    // balance-ordered indexes block by block on top of the previous block's
    // balance, transfer records in their block's scope. `stats_token` holds
    // only the transfer counter and the two entity stats families.
    (ckbadger_store::CF_TOKENS, None),
    (ckbadger_store::CF_TOKEN_HOLDERS, None),
    (ckbadger_store::CF_TOKEN_HOLDERS_BY_BALANCE, None),
    (ckbadger_store::CF_ADDR_TOKENS_BY_BALANCE, None),
    (ckbadger_store::store::CF_TOKEN_TRANSFERS, None),
    (ckbadger_store::CF_STATS_TOKEN, None),
    // B-3 mnft.rs: the object type-index rows (`stats_mnft` 0x16) carry the
    // block whose output carried them; the mNFT entity rows were scoped with
    // the object loop (96802ea4). `stats_mnft` holds the object entity stats,
    // the type index and the collection owner counts, all written per block
    // now (the outpoint indexes and the unindexed `.bit` AccountCell markers
    // are `object_outpoints` / `object_outpoint_by_id`, C-4b).
    (ckbadger_store::CF_MNFT_DATA, None),
    (ckbadger_store::CF_MNFT_BY_COLLECTION, None),
    (ckbadger_store::CF_STATS_MNFT, None),
    // B-3 dotcell.rs: every `.cell` row the object loop writes (owner index,
    // ring roots; the names themselves are identity rows) is in its block's
    // scope since 96802ea4; the `.cell` collection aggregate's activity
    // count is the object_activity_acc.rs step.
    (ckbadger_store::CF_DOTCELL_NAME_BY_OWNER, None),
    (ckbadger_store::CF_DOTCELL_RING, None),
    // B-3 dao.rs: every DAO lifecycle transition (deposit, withdraw request,
    // completion) stages the deposit row and its three secondary index rows
    // in its own block, in chain order, and a request's dao_by_withdraw_tx
    // row at the request's block.
    (ckbadger_store::CF_DAO_DEPOSITS, None),
    (ckbadger_store::CF_DAO_BY_WITHDRAW_TX, None),
    (ckbadger_store::CF_DAO_BY_BLOCK, None),
    (ckbadger_store::CF_DAO_BY_LOCK_BLOCK, None),
    (ckbadger_store::CF_DAO_BY_STATUS_BLOCK, None),
    // B-3 derive/live.rs: the derived aggregates' live rows are written at
    // every block that moves them (exercised by the derived-aggregates case;
    // the other cases never start a derivation, so these CFs stay empty).
    (ckbadger_store::CF_DAO_LIVE_AGG, None),
    (ckbadger_store::CF_OBJECT_COLLECTION_ACTIVITY_COUNT, None),
    (ckbadger_store::CF_BIT_CELL_BY_ACCOUNT, None),
    // B-3 object_activity_acc.rs: the activity pass runs per block right
    // after the block's protocol writes; the block's object / identity
    // collection activity rows (and the `.bit` and `.cell` feeds) are written
    // in its scope and its per-collection activity counts are added to the
    // aggregate rows the block's protocol writes left, in the same block.
    (ckbadger_store::CF_OBJECT_COLLECTION_ACTIVITIES, None),
    (ckbadger_store::CF_IDENTITY_COLLECTION_ACTIVITIES, None),
    (ckbadger_store::CF_MNFT_COLLECTION_AGG, None),
    (ckbadger_store::CF_IDENTITY_AGG, None),
    // `stats_script` holds only the SCRIPT_DAILY family (above).
    (ckbadger_store::CF_STATS_SCRIPT, None),
    // B-3 DAO daily snapshot (coordinator ruling): a sealed day's row is
    // written in its sealer block's scope (the next UTC+8 day's first block);
    // the open day's row is the DAO tip summary, written after every tip
    // change outside the journal, so the oracle runs the tip summary after
    // the replay (`with_tip_summary`), as the B-5 rollback will. The rest of
    // `stats_dao` (latest stats, top depositors) is tip summary only.
    (
        ckbadger_store::CF_STATS_DAO,
        Some(keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT),
    ),
    // B-4: the HODL / cell-distribution trackers are rows (creation day →
    // capacity, cohort month → (used, balance)) written per block that moves
    // them, and the day snapshots they seal (`stats_hodl` HODL_WAVE,
    // CELL_DISTRIBUTION, ADDR_COHORT — the CF's only families) in the sealer
    // block's scope.
    (ckbadger_store::CF_HODL_CAPACITY_BY_DATE, None),
    (ckbadger_store::CF_CELL_DIST_COHORT_BY_MONTH, None),
    (ckbadger_store::CF_STATS_HODL, None),
];

/// Covered keys of a column family that is not covered as a whole: a
/// `sync_meta` key, or a key prefix, whose every live write is attributed to
/// its block.
const JOURNAL_COVERED_KEYS: &[(&str, &[u8])] = &[
    // B-3 sync/batch.rs: `sync_status` is written per block (that block's tip
    // and running totals) and each live-cell summary (current value) in its
    // block's scope.
    (ckbadger_store::CF_SYNC_META, sync_meta_keys::SYNC_STATUS),
    (
        ckbadger_store::CF_SYNC_META,
        sync_meta_keys::LIVE_CELL_SUMMARY_CURRENT,
    ),
    (
        ckbadger_store::CF_SYNC_META,
        sync_meta_keys::LIVE_CELL_SUMMARY_INITIALIZED,
    ),
    // B-3 statistics.rs: the hourly retention states depend only on the
    // committed tip and are written in the batch's first block's scope. The
    // coverage contract (`entity_stats_undo_contract`) is not covered: since
    // B-5b it is written outside the journal (it describes which journal rows
    // exist, so a rollback must not restore it); the B-0 dump compares it.
    (
        ckbadger_store::CF_SYNC_META,
        sync_meta_keys::HOURLY_RETENTION_STATE_PREFIX,
    ),
    // B-4: each tracker's cursor row is written in the scope of every block.
    (ckbadger_store::CF_SYNC_META, sync_meta_keys::HODL_CURSOR),
    (
        ckbadger_store::CF_SYNC_META,
        sync_meta_keys::CELL_DIST_CURSOR,
    ),
];

fn is_covered(cf: &str, key: &[u8]) -> bool {
    JOURNAL_COVERED.iter().any(|(covered, prefix)| {
        *covered == cf && prefix.is_none_or(|prefix| key.first() == Some(&prefix))
    }) || JOURNAL_COVERED_KEYS
        .iter()
        .any(|(covered, prefix)| *covered == cf && key.starts_with(prefix))
}

const RANGE_BY_BLOCK_CFS: &[&str] = &[
    ckbadger_store::CF_BLOCK_HEADERS,
    ckbadger_store::CF_TX_INDEX,
    ckbadger_store::CF_TX_ACTIONS,
    ckbadger_store::CF_REORG_UNDO_LOG_BY_BLOCK,
];

type JournalEntry = (u64, String, Vec<u8>, Option<Vec<u8>>);

/// Every `UndoSeqScope::Journal` row, by block: `(seq, cf, key, previous)`.
fn read_journal(store: &CkbadgerStore) -> BTreeMap<i64, Vec<JournalEntry>> {
    let mut journal: BTreeMap<i64, Vec<JournalEntry>> = BTreeMap::new();
    for row in store.iterator_cf(
        store.cf_reorg_undo_log_by_block(),
        rocksdb::IteratorMode::Start,
    ) {
        let (key, value) = row.expect("iterate the undo log");
        let (block, seq) = ckbadger_store::keys::decode_reorg_undo_log_key(&key);
        assert!(
            ckbadger_store::keys::UndoSeqScope::Journal.owns(seq),
            "undo-log row at block {block} seq {seq:#x} is not a journal row"
        );
        let entry = ckbadger_store::decode_journal_value(&value).expect("decode a journal row");
        journal.entry(block).or_default().push((
            seq,
            entry.cf.to_string(),
            entry.key.to_vec(),
            entry.previous.map(<[u8]>::to_vec),
        ));
    }
    journal
}

/// The B-5 rollback, applied to a dump: for each block from the tip down to
/// `fork + 1`, delete its `RangeByBlock` rows and write its journal entries'
/// previous values back in reverse sequence order.
fn simulate_journal_rollback(
    at_tip: &Dump,
    journal: &BTreeMap<i64, Vec<JournalEntry>>,
    tip: usize,
    fork: usize,
) -> Dump {
    let mut dump = at_tip.clone();
    for block in (fork + 1..=tip).rev() {
        // `activities` keys open with the block number descending.
        let ascending = (block as i64).to_be_bytes();
        let descending = ckbadger_store::keys::encode_desc_block_num(block as i64);
        dump.retain(|(cf, key), _| {
            let prefix: &[u8] = if *cf == ckbadger_store::CF_TX_ACTIONS {
                &descending
            } else {
                &ascending
            };
            !(RANGE_BY_BLOCK_CFS.contains(cf) && key.starts_with(prefix))
        });
        let mut entries = journal.get(&(block as i64)).cloned().unwrap_or_default();
        entries.sort_by_key(|(seq, ..)| std::cmp::Reverse(*seq));
        for (_, cf, key, previous) in entries {
            let cf: &'static str = DOMAIN_CFS
                .iter()
                .copied()
                .find(|name| *name == cf)
                .unwrap_or_else(|| panic!("journal entry names unknown CF {cf}"));
            match previous {
                Some(value) => {
                    let value = if cf == ckbadger_store::CF_SYNC_META {
                        normalize_sync_meta(&key, &value)
                    } else {
                        value
                    };
                    dump.insert((cf, key), value);
                }
                None => {
                    dump.remove(&(cf, key));
                }
            }
        }
    }
    dump
}

/// Every rollback ends, like every tip change, with the DAO tip summary
/// (`refresh_latest_dao_statistics`): the open day's `stats_dao` 0x08 row and
/// the DAO singletons are functions of the tip, written outside the journal,
/// and rows of days after the tip's are removed. Run it over the replayed
/// rows — materialised in a fresh store, the summary computed there — and
/// take that store's `stats_dao` rows.
fn with_tip_summary(mut replayed: Dump) -> Dump {
    // A fixture store (no indexer, so no journal discipline): the replayed
    // rows are written directly.
    let stores = open_fixture_stores();
    for ((cf, key), value) in &replayed {
        // The tip summary does not read the undo log.
        if *cf == ckbadger_store::CF_REORG_UNDO_LOG_BY_BLOCK {
            continue;
        }
        stores
            .domain
            .put_cf(stores.domain.cf(cf), key, value)
            .expect("materialise a replayed row");
    }
    ckbadger_indexer::db::BatchWriter::new(stores.domain.clone(), stores._append.clone())
        .refresh_latest_dao_statistics()
        .expect("the DAO tip summary over the replayed rows");
    replayed.retain(|(cf, _), _| *cf != ckbadger_store::CF_STATS_DAO);
    for row in stores.domain.iterator_cf(
        stores.domain.cf(ckbadger_store::CF_STATS_DAO),
        rocksdb::IteratorMode::Start,
    ) {
        let (key, value) = row.expect("iterate stats_dao");
        replayed.insert((ckbadger_store::CF_STATS_DAO, key.to_vec()), value.to_vec());
    }
    replayed
}

fn only_covered(mut dump: Dump) -> Dump {
    dump.retain(|(cf, key), _| is_covered(cf, key));
    dump
}

/// The journal alone restores every covered CF to the store that never saw
/// the rolled-back blocks (both stores run `derive` at the same block).
async fn journal_property(
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    tip: usize,
    fork: usize,
    derive: Option<Derive>,
) -> Result<(), String> {
    let stores = open_stores();
    sync_with_derive(&stores, chain, plan, tip, derive).await;
    let at_tip = dump_domain(&stores.domain);
    let journal = read_journal(&stores.domain);
    let simulated = with_tip_summary(simulate_journal_rollback(&at_tip, &journal, tip, fork));
    let reference = open_stores();
    sync_with_derive(&reference, chain, plan, fork, derive).await;
    // Not vacuous: the covered rows the rolled-back blocks changed outside
    // their own block keys are restored by journal entries, not by luck.
    let changed_journaled_rows = only_covered(at_tip.clone())
        .into_iter()
        .filter(|((cf, key), value)| {
            !RANGE_BY_BLOCK_CFS.contains(cf)
                && only_covered(dump_domain(&reference.domain)).get(&(*cf, key.clone()))
                    != Some(value)
        })
        .count();
    let rolled_back_entries: usize = journal
        .range(fork as i64 + 1..)
        .map(|(_, entries)| entries.len())
        .sum();
    if changed_journaled_rows > 0 && rolled_back_entries == 0 {
        return Err(format!(
            "journal replay {tip} -> {fork}: {changed_journaled_rows} covered rows changed above the fork but the journal has no entry there"
        ));
    }
    compare_dumps(
        &only_covered(simulated),
        &only_covered(dump_domain(&reference.domain)),
        &format!("journal replay {tip} -> {fork}"),
    )
}

async fn assert_journal_properties(
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    tip: usize,
    forks: &[usize],
) {
    assert_journal_properties_with_derive(chain, plan, tip, forks, None).await;
}

async fn assert_journal_properties_with_derive(
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    tip: usize,
    forks: &[usize],
    derive: Option<Derive>,
) {
    let mut failures = Vec::new();
    for &fork in forks {
        if let Err(report) = journal_property(chain, plan, tip, fork, derive).await {
            failures.push(report);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

// ---------------------------------------------------------------------------
// Chain fixtures
// ---------------------------------------------------------------------------

const NETWORK: &str = "mainnet";
const GENESIS_C: u64 = 3_360_000_000_000_000_000;
const SECONDARY_EPOCH_REWARD: u64 = 61_369_863_013_698;
const AR_BASE: u64 = 10_000_000_000_000_000;
const EPOCH_LENGTH: u64 = 1800;

/// A real mainnet cellbase first witness (block 12,000,000): every
/// non-genesis cellbase must carry a valid RFC-0022 `CellbaseWitness`.
const CELLBASE_WITNESS: &str = "0x7a0000000c00000055000000490000001000000030000000310000009bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce801140000008211f1b938a107cd53b6302cc752a6fc3965638d210000000000000020302e3131332e3020283832383731613320323032342d30312d303929";
const SECP_CODE_HASH: &str = "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8";

fn hex32(bytes: [u8; 32]) -> String {
    format!("0x{}", hex::encode(bytes))
}

fn block_hash(number: u64) -> [u8; 32] {
    let mut hash = [0x5bu8; 32];
    hash[0..8].copy_from_slice(&number.to_le_bytes());
    hash
}

fn tx_hash(tag: u16) -> [u8; 32] {
    let mut hash = [0x7au8; 32];
    hash[0..2].copy_from_slice(&tag.to_be_bytes());
    hash
}

fn lock(owner: u8) -> Script {
    Script {
        code_hash: SECP_CODE_HASH.to_string(),
        hash_type: "type".to_string(),
        args: format!("0x{}", hex::encode([owner; 20])),
    }
}

fn header(number: u64, timestamp_ms: u64) -> HeaderView {
    let mut dao = [0u8; 32];
    dao[0..8].copy_from_slice(&GENESIS_C.to_le_bytes());
    dao[8..16].copy_from_slice(&(AR_BASE + number * 1_000_000_000).to_le_bytes());
    dao[16..24].copy_from_slice(&10_000_000_000u64.to_le_bytes());
    dao[24..32].copy_from_slice(&100_000_000_000_000u64.to_le_bytes());
    let epoch = (EPOCH_LENGTH << 40) | (number << 24);
    HeaderView {
        version: "0x0".to_string(),
        compact_target: "0x1a08a97e".to_string(),
        timestamp: format!("0x{timestamp_ms:x}"),
        number: format!("0x{number:x}"),
        epoch: format!("0x{epoch:x}"),
        parent_hash: if number == 0 {
            hex32([0; 32])
        } else {
            hex32(block_hash(number - 1))
        },
        transactions_root: hex32([0x22; 32]),
        proposals_hash: hex32([0x33; 32]),
        extra_hash: hex32([0x44; 32]),
        dao: format!("0x{}", hex::encode(dao)),
        nonce: "0x1".to_string(),
        hash: hex32(block_hash(number)),
    }
}

fn cellbase(number: u64, outputs: Vec<(CellOutput, String)>) -> TransactionView {
    let (outputs, outputs_data) = outputs.into_iter().unzip();
    TransactionView {
        hash: hex32(tx_hash(0xc000 + number as u16)),
        version: "0x0".to_string(),
        cell_deps: vec![],
        header_deps: vec![],
        inputs: vec![CellInput {
            since: format!("0x{number:x}"),
            previous_output: OutPoint {
                tx_hash: hex32([0; 32]),
                index: "0xffffffff".to_string(),
            },
        }],
        outputs,
        outputs_data,
        witnesses: vec![CELLBASE_WITNESS.to_string()],
    }
}

fn output(capacity_ckb: u64, lock: Script, type_: Option<Script>) -> CellOutput {
    CellOutput {
        capacity: format!("0x{:x}", capacity_ckb * 100_000_000),
        lock,
        type_,
    }
}

fn input(tx: [u8; 32], index: u32) -> CellInput {
    CellInput {
        since: "0x0".to_string(),
        previous_output: OutPoint {
            tx_hash: hex32(tx),
            index: format!("0x{index:x}"),
        },
    }
}

fn tx(
    tag: u16,
    inputs: Vec<CellInput>,
    outputs: Vec<(CellOutput, String)>,
    witnesses: Vec<String>,
) -> TransactionView {
    let (outputs, outputs_data): (Vec<_>, Vec<_>) = outputs.into_iter().unzip();
    let witnesses = if witnesses.is_empty() {
        vec!["0x".to_string(); inputs.len().max(1)]
    } else {
        witnesses
    };
    TransactionView {
        hash: hex32(tx_hash(tag)),
        version: "0x0".to_string(),
        cell_deps: vec![],
        header_deps: vec![],
        inputs,
        outputs,
        outputs_data,
        witnesses,
    }
}

struct ChainBuilder {
    blocks: Vec<BlockResponseWithCycles>,
}

impl ChainBuilder {
    fn new() -> Self {
        Self { blocks: Vec::new() }
    }

    /// Append the genesis block: its cellbase funds `outputs` (the chain's
    /// only issuance; every later protocol event spends from it).
    fn genesis(&mut self, timestamp_ms: u64, outputs: Vec<(CellOutput, String)>) {
        assert!(self.blocks.is_empty());
        self.blocks.push(BlockResponseWithCycles {
            block: BlockView {
                header: header(0, timestamp_ms),
                uncles: vec![],
                transactions: vec![cellbase(0, outputs)],
                proposals: vec![],
            },
            cycles: None,
        });
    }

    /// Append the next block at `timestamp_ms` with `txs` after its cellbase.
    fn push(&mut self, timestamp_ms: u64, txs: Vec<TransactionView>) -> u64 {
        let number = self.blocks.len() as u64;
        let mut transactions = vec![cellbase(
            number,
            vec![(output(1_000, lock(0xc0), None), "0x".to_string())],
        )];
        transactions.extend(txs);
        self.blocks.push(BlockResponseWithCycles {
            block: BlockView {
                header: header(number, timestamp_ms),
                uncles: vec![],
                transactions,
                proposals: vec![],
            },
            cycles: None,
        });
        number
    }

    fn next_number(&self) -> u64 {
        self.blocks.len() as u64
    }
}

/// 2026-09-22 09:00:00 UTC+8.
const T0: u64 = 1_790_038_800_000;
const MINUTE: u64 = 60_000;

/// A chain of plain CKB transfers: block 0 funds owners 1..=8, then every
/// block moves one owner's cell to the next owner, so cells are created and
/// consumed inside every rolled-back range.
fn transfer_chain(blocks: u64) -> Vec<BlockResponseWithCycles> {
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T0,
        (1..=8u8)
            .map(|owner| (output(10_000, lock(owner), None), "0x".to_string()))
            .collect(),
    );
    // Each owner's current cell, as (tx, index, capacity).
    let mut cells: Vec<([u8; 32], u32, u64)> = (0..8)
        .map(|i| (tx_hash(0xc000), i as u32, 10_000))
        .collect();
    for n in 1..blocks {
        let from = (n as usize) % 8;
        let to = (from + 1) % 8;
        let (prev_tx, prev_index, capacity) = cells[from];
        let tag = 0x100 + n as u16;
        let moved = capacity - 1;
        chain.push(
            T0 + n * 10 * MINUTE,
            vec![tx(
                tag,
                vec![input(prev_tx, prev_index)],
                vec![
                    (
                        output(moved / 2, lock(to as u8 + 1), None),
                        "0x".to_string(),
                    ),
                    (
                        output(moved - moved / 2, lock(from as u8 + 1), None),
                        "0x".to_string(),
                    ),
                ],
                vec![],
            )],
        );
        cells[from] = (tx_hash(tag), 1, moved - moved / 2);
    }
    let _ = chain.next_number();
    chain.blocks
}

/// A chain longer than the rollback coverage window (`blocks` > 1000): ten
/// minutes a block from `T0`, each block's one transaction moving owner
/// `n % 8`'s cell back to that owner, less one CKB of fee, so the cells never
/// run dry and every hour sees six owners.
fn long_transfer_chain(blocks: u64) -> Vec<BlockResponseWithCycles> {
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T0,
        (1..=8u8)
            .map(|owner| (output(10_000, lock(owner), None), "0x".to_string()))
            .collect(),
    );
    let mut cells: Vec<([u8; 32], u64)> = (0..8).map(|_| (tx_hash(0xc000), 10_000)).collect();
    for n in 1..blocks {
        let owner = (n as usize) % 8;
        let (prev_tx, capacity) = cells[owner];
        let prev_index = if prev_tx == tx_hash(0xc000) {
            owner as u32
        } else {
            0
        };
        let tag = 0x4000 + n as u16;
        chain.push(
            T0 + n * 10 * MINUTE,
            vec![tx(
                tag,
                vec![input(prev_tx, prev_index)],
                vec![(
                    output(capacity - 1, lock(owner as u8 + 1), None),
                    "0x".to_string(),
                )],
                vec![],
            )],
        );
        cells[owner] = (tx_hash(tag), capacity - 1);
    }
    let _ = chain.next_number();
    chain.blocks
}

// ---------------------------------------------------------------------------
// The protocol chain: every entity kind, inside the rolled-back ranges
// ---------------------------------------------------------------------------

use crate::object_protocol_state::{
    create_bit_cell_type_script, create_cluster_data, create_cluster_type_script,
    create_mnft_class_data, create_mnft_class_type_script, create_mnft_issuer_data,
    create_mnft_issuer_type_script, create_mnft_token_data, create_mnft_token_type_script,
    create_spore_data, create_spore_type_script, encode_dotbit_account_cell_witness,
};
use ckbadger_indexer::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID;
use ckbadger_indexer::parser::udt::XUDT_CODE_HASH_DATA1;
use ckbadger_indexer::parser::DotCellParser;

const DAO_CODE_HASH: &str = "0x82d76d1b75fe2fd9a27dfbaa65a039221a380d76c926f378d3f81cf3e7e13f2e";
/// did:ckb, mainnet (`docs/metadata/scripts/did-ckb.toml`).
const DID_CKB_CODE_HASH: &str =
    "0x4a06164dc34dccade5afe3e847a97b6db743e79f5477fa3295acf02849c5984a";
/// The `.cell` namespace of testnet: on this mainnet chain, the args of a
/// Cells Account cell that is no name ([`foreign_name`]).
const DOTCELL_NAMESPACE: &str = "0x2510c78057479c9b023fe6e98ce43979e92a1353";
/// Fiber funding lock, mainnet.
const FIBER_FUNDING_LOCK: &str =
    "0xe45b1f8f21bff23137035a3ab751d75b36a981deec3e7820194b9c042967f4f1";
/// The `.bit Cell` legacy layout (testnet "20240507.bit", args `0x`).
const BIT_CELL_DATA: &str = "0x000000003c00000010000000240000002c000000a7d4860aaf1dc83daedf75d6022811d2c2ae250b1b46fc69000000000c00000032303234303530372e626974";

/// 2026-09-22 23:00:00 UTC+8 (15:00 UTC): block 6 is the first block of the
/// next UTC+8 day, and every sixth block opens a new UTC hour.
const T_EVENING: u64 = 1_790_089_200_000;

fn data(bytes: &[u8]) -> String {
    format!("0x{}", hex::encode(bytes))
}

fn plain(capacity_ckb: u64, owner: u8) -> (CellOutput, String) {
    (output(capacity_ckb, lock(owner), None), "0x".to_string())
}

fn typed(capacity_ckb: u64, owner: u8, type_: Script, bytes: &[u8]) -> (CellOutput, String) {
    (output(capacity_ckb, lock(owner), Some(type_)), data(bytes))
}

fn dao_type() -> Script {
    Script {
        code_hash: DAO_CODE_HASH.to_string(),
        hash_type: "type".to_string(),
        args: "0x".to_string(),
    }
}

fn xudt_type() -> Script {
    Script {
        code_hash: XUDT_CODE_HASH_DATA1.to_string(),
        hash_type: "data1".to_string(),
        args: format!("0x{}", hex::encode([0x31u8; 32])),
    }
}

fn did_type(id: u8) -> Script {
    Script {
        code_hash: DID_CKB_CODE_HASH.to_string(),
        hash_type: "type".to_string(),
        args: format!("0x{}", hex::encode([id; 32])),
    }
}

fn dotbit_type() -> Script {
    Script {
        code_hash: DOTBIT_ACCOUNT_CELL_TYPE_ID.to_string(),
        hash_type: "type".to_string(),
        args: "0x".to_string(),
    }
}

fn dotbit_data(account_id: [u8; 20]) -> Vec<u8> {
    let mut bytes = vec![0x21u8; 32];
    bytes.extend_from_slice(&account_id);
    bytes.extend_from_slice(&[0u8; 20]);
    bytes.extend_from_slice(&4_102_444_800u64.to_le_bytes());
    bytes
}

/// A `.cell` name of this mainnet chain: the Cells Account type script and
/// lock of mainnet under the mainnet namespace ([`dotcell_name_under`]). It
/// was the testnet deployment and namespace, which the union registry read on
/// a mainnet chain; since the namespace is a fact of the network (re-sync
/// round C, rule 4) a name under the testnet namespace is no name here, so the
/// fixture is a real mainnet name.
fn dotcell_name(capacity_ckb: u64, label: &str, owner: [u8; 20]) -> (CellOutput, String) {
    dotcell_name_under(DOTCELL_NAMESPACE_MAINNET, capacity_ckb, label, owner)
}

/// `WitnessArgs { lock: None, input_type: None, output_type: payload }`.
fn witness_with_records(payload: &[u8]) -> String {
    let total = 16 + 4 + payload.len();
    let mut witness = Vec::with_capacity(total);
    witness.extend_from_slice(&(total as u32).to_le_bytes());
    for _ in 0..3 {
        witness.extend_from_slice(&16u32.to_le_bytes());
    }
    witness.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    witness.extend_from_slice(payload);
    data(&witness)
}

fn fiber_funding(capacity_ckb: u64) -> (CellOutput, String) {
    (
        CellOutput {
            capacity: format!("0x{:x}", capacity_ckb * 100_000_000),
            lock: Script {
                code_hash: FIBER_FUNDING_LOCK.to_string(),
                hash_type: "type".to_string(),
                args: format!("0x{}", hex::encode([0x66u8; 20])),
            },
            type_: None,
        },
        "0x".to_string(),
    )
}

fn amount(units: u128) -> Vec<u8> {
    units.to_le_bytes().to_vec()
}

/// Genesis funding outputs, one per event that needs fresh capacity.
const FUND: u64 = 100_000;
fn funding(index: u32) -> CellInput {
    input(tx_hash(0xc000), index)
}

/// Every entity kind the live writer indexes, created, moved and destroyed
/// in blocks 1..=16 (10 minutes apart from 23:00 UTC+8, so the UTC+8 day and
/// two UTC hours turn inside the range), then `plain_blocks` blocks of plain
/// transfers so a 36-deep rollback can land below every event.
pub(crate) fn protocol_chain(plain_blocks: u64) -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let cluster_id = [0x11u8; 32];
    let spore_id = [0x12u8; 32];
    // `rollback.bit`'s DAS id (R2 (a)).
    let account_id = dotbit_account_id_of("rollback.bit");
    let issuer_type = create_mnft_issuer_type_script(&format!("0x{}", hex::encode([0x14u8; 32])));
    let issuer_id = [0x15u8; 20];
    let class_type = create_mnft_class_type_script(&issuer_id, 0);
    let mut class_id = issuer_id.to_vec();
    class_id.extend_from_slice(&0u32.to_le_bytes());
    let token_type = create_mnft_token_type_script(&class_id, 0);

    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..16).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    // 1: a Spore cluster.
    chain.push(
        t(1),
        vec![tx(
            0x0101,
            vec![funding(0)],
            vec![
                typed(
                    1_000,
                    0x01,
                    create_cluster_type_script(&cluster_id),
                    &create_cluster_data("Rollback", "{\"dob\":{\"ver\":1}}"),
                ),
                plain(FUND - 1_001, 0x20),
            ],
            vec![],
        )],
    );
    // 2: a Spore minted into it; an xUDT mint.
    chain.push(
        t(2),
        vec![
            tx(
                0x0201,
                vec![funding(1)],
                vec![
                    typed(
                        1_000,
                        0x01,
                        create_spore_type_script(&spore_id),
                        &create_spore_data("text/plain", b"rollback", Some(&cluster_id)),
                    ),
                    plain(FUND - 1_001, 0x21),
                ],
                vec![],
            ),
            tx(
                0x0202,
                vec![funding(2)],
                vec![
                    typed(500, 0x02, xudt_type(), &amount(1_000)),
                    plain(FUND - 501, 0x22),
                ],
                vec![],
            ),
        ],
    );
    // 3: mNFT issuer + class; a NervosDAO deposit (output 0).
    chain.push(
        t(3),
        vec![
            tx(
                0x0301,
                vec![funding(3)],
                vec![
                    typed(500, 0x03, issuer_type, &create_mnft_issuer_data(1, 0, None)),
                    typed(
                        500,
                        0x03,
                        class_type,
                        &create_mnft_class_data(100, 1, 0, "Class", "rollback"),
                    ),
                    plain(FUND - 1_001, 0x23),
                ],
                vec![],
            ),
            tx(
                0x0302,
                vec![funding(4)],
                vec![
                    typed(1_000, 0x04, dao_type(), &[0u8; 8]),
                    plain(FUND - 1_001, 0x24),
                ],
                vec![],
            ),
        ],
    );
    // 4: an mNFT token; a did:ckb.
    chain.push(
        t(4),
        vec![
            tx(
                0x0401,
                vec![funding(5)],
                vec![
                    typed(
                        500,
                        0x05,
                        token_type.clone(),
                        &create_mnft_token_data(&[0u8; 8], 0, 0),
                    ),
                    plain(FUND - 501, 0x25),
                ],
                vec![],
            ),
            tx(
                0x0402,
                vec![funding(6)],
                vec![
                    typed(500, 0x06, did_type(0x16), b"did"),
                    plain(FUND - 501, 0x26),
                ],
                vec![],
            ),
        ],
    );
    // 5: a .bit AccountCell (with its name witness); a .bit Cell.
    chain.push(
        t(5),
        vec![
            tx(
                0x0501,
                vec![funding(7)],
                vec![
                    typed(
                        1_000,
                        0x07,
                        dotbit_type(),
                        &dotbit_data_of(
                            account_id,
                            &encode_dotbit_account_cell_witness(&account_id, "rollback.bit"),
                        ),
                    ),
                    plain(FUND - 1_001, 0x27),
                ],
                vec![encode_dotbit_account_cell_witness(
                    &account_id,
                    "rollback.bit",
                )],
            ),
            tx(
                0x0502,
                vec![funding(8)],
                vec![
                    (
                        output(1_000, lock(0x08), Some(create_bit_cell_type_script())),
                        BIT_CELL_DATA.to_string(),
                    ),
                    plain(FUND - 1_001, 0x28),
                ],
                vec![],
            ),
        ],
    );
    // 6 (00:00 UTC+8, a new day and a new UTC hour): Spore transfer; xUDT
    // transfer 400 to owner 0x09.
    chain.push(
        t(6),
        vec![
            tx(
                0x0601,
                vec![input(tx_hash(0x0201), 0)],
                vec![typed(
                    999,
                    0x09,
                    create_spore_type_script(&spore_id),
                    &create_spore_data("text/plain", b"rollback", Some(&cluster_id)),
                )],
                vec![],
            ),
            tx(
                0x0602,
                vec![input(tx_hash(0x0202), 0)],
                vec![
                    typed(250, 0x09, xudt_type(), &amount(400)),
                    typed(249, 0x02, xudt_type(), &amount(600)),
                ],
                vec![],
            ),
        ],
    );
    // 7: DAO withdraw request (same output index as the deposit input).
    chain.push(
        t(7),
        vec![tx(
            0x0701,
            vec![input(tx_hash(0x0302), 0)],
            vec![typed(1_000, 0x04, dao_type(), &3u64.to_le_bytes())],
            vec![],
        )],
    );
    // 8: a .cell name (its owner is a 20-byte lock-hash prefix participant).
    chain.push(
        t(8),
        vec![tx(
            0x0801,
            vec![funding(9)],
            vec![
                dotcell_name(300, "rollback", [0x0a; 20]),
                plain(FUND - 301, 0x29),
            ],
            vec![witness_with_records(&[0, 0]), "0x".to_string()],
        )],
    );
    // 9: mNFT token transfer; did:ckb transfer.
    chain.push(
        t(9),
        vec![
            tx(
                0x0901,
                vec![input(tx_hash(0x0401), 0)],
                vec![typed(
                    499,
                    0x0b,
                    token_type,
                    &create_mnft_token_data(&[0u8; 8], 0, 0),
                )],
                vec![],
            ),
            tx(
                0x0902,
                vec![input(tx_hash(0x0402), 0)],
                vec![typed(499, 0x0b, did_type(0x16), b"did")],
                vec![],
            ),
        ],
    );
    // 10: a Fiber channel opens.
    chain.push(
        t(10),
        vec![tx(
            0x0a01,
            vec![funding(10)],
            vec![fiber_funding(1_000), plain(FUND - 1_001, 0x2a)],
            vec![],
        )],
    );
    // 11: the Spore melts; xUDT burn of 100.
    chain.push(
        t(11),
        vec![
            tx(
                0x0b01,
                vec![input(tx_hash(0x0601), 0)],
                vec![plain(998, 0x09)],
                vec![],
            ),
            tx(
                0x0b02,
                vec![input(tx_hash(0x0602), 0)],
                vec![typed(249, 0x09, xudt_type(), &amount(300))],
                vec![],
            ),
        ],
    );
    // 12 (a new UTC hour): DAO withdraw completion.
    chain.push(
        t(12),
        vec![tx(
            0x0c01,
            vec![input(tx_hash(0x0701), 0)],
            vec![plain(1_000, 0x04)],
            vec![],
        )],
    );
    // 13: the .bit account moves to a new owner; the .bit Cell burns.
    chain.push(
        t(13),
        vec![
            tx(
                0x0d01,
                vec![input(tx_hash(0x0501), 0)],
                vec![typed(
                    999,
                    0x0c,
                    dotbit_type(),
                    &dotbit_data_of(
                        account_id,
                        &encode_dotbit_account_cell_witness(&account_id, "rollback.bit"),
                    ),
                )],
                vec![encode_dotbit_account_cell_witness(
                    &account_id,
                    "rollback.bit",
                )],
            ),
            tx(
                0x0d02,
                vec![input(tx_hash(0x0502), 0)],
                vec![plain(999, 0x08)],
                vec![],
            ),
        ],
    );
    // 14: the Fiber channel closes.
    chain.push(
        t(14),
        vec![tx(
            0x0e01,
            vec![input(tx_hash(0x0a01), 0)],
            vec![plain(500, 0x0d), plain(499, 0x0e)],
            vec![],
        )],
    );
    // 15: a code cell (a `cell_by_data_hash` row) ...
    chain.push(
        t(15),
        vec![tx(
            0x0f01,
            vec![funding(11)],
            vec![
                (
                    output(1_000, lock(0x0f), None),
                    data(b"\x7fELF\x02\x01\x01code-cell-bytes"),
                ),
                plain(FUND - 1_001, 0x2b),
            ],
            vec![],
        )],
    );
    // 16: ... consumed again, inside the same rolled-back range.
    chain.push(
        t(16),
        vec![tx(
            0x1001,
            vec![input(tx_hash(0x0f01), 0)],
            vec![plain(999, 0x0f)],
            vec![],
        )],
    );
    // Plain transfers: owner 0x30+i moves a funding cell each block.
    for n in 0..plain_blocks {
        let number = chain.next_number();
        let index = 12 + (n % 4) as u32;
        let source = if n < 4 {
            funding(index)
        } else {
            input(tx_hash(0x2000 + (n - 4) as u16), 0)
        };
        let capacity = FUND - 1 - n;
        chain.push(
            t(number),
            vec![tx(
                0x2000 + n as u16,
                vec![source],
                vec![plain(capacity, 0x30 + (n % 7) as u8)],
                vec![],
            )],
        );
    }
    chain.blocks
}

// ---------------------------------------------------------------------------
// Cases
// ---------------------------------------------------------------------------

pub(crate) fn single_block_plan(len: usize) -> Vec<RangeInclusive<usize>> {
    (0..len).map(|n| n..=n).collect()
}

fn chunked_plan(len: usize, size: usize) -> Vec<RangeInclusive<usize>> {
    (0..len)
        .step_by(size)
        .map(|start| start..=(start + size - 1).min(len - 1))
        .collect()
}

#[tokio::test]
async fn protocol_chain_single_block_batches_roll_back_byte_equal() {
    let chain = protocol_chain(0);
    let plan = single_block_plan(chain.len());
    assert_rollback_properties(&chain, &plan, 16, &[13, 10, 5]).await;
}

/// The `reorg_undo_log_by_block` rows of a store, raw: key (block ‖ sequence)
/// and value, in key order.
fn raw_journal_rows(store: &CkbadgerStore) -> Vec<(Vec<u8>, Vec<u8>)> {
    store
        .iterator_cf(
            store.cf_reorg_undo_log_by_block(),
            rocksdb::IteratorMode::Start,
        )
        .map(|row| {
            let (key, value) = row.expect("iterate the undo log");
            (key.to_vec(), value.to_vec())
        })
        .collect()
}

/// Lane "token row and delta order", round 3: the block journal is stored
/// bytes, and a row's sequence number is part of its key. The journal's rows
/// of one block are numbered in the order of (cf, key)
/// (`BlockOverlay::finish`), not in the order the batch's writers wrote them
/// in: twelve writers walk a hash map while they write, so the write order is
/// each build's own. The protocol chain written by the live path several
/// times in one process, a block a batch and all blocks in one batch: every
/// row of `reorg_undo_log_by_block`, key and value, is the same bytes every
/// time the SAME plan writes it. A failure names the column families whose
/// rows changed their places.
///
/// Each plan is held to itself, not to the other: which rows a block
/// journals depends on where the batches are cut. Here the two plans differ
/// by one row (1,371 against 1,372): `stats_dao` `0x08 ‖ "20260922"`, the
/// sealed day's DAO snapshot, in the scope of block 6, the first block of
/// the next day. A batch writes a sealed day's row only when it holds
/// blocks of that day and of a later one (`write_dao_daily_snapshots`): the
/// one batch does, and journals it; with a block a batch none does, and the
/// row stays as the DAO tip summary left it, outside the journal. Nor does
/// this test hold what a timer or the wall clock adds to a real sync's
/// journal (the hourly retention round).
#[tokio::test]
async fn protocol_chain_journal_is_one_byte_string_every_time_the_live_path_writes_it() {
    const BUILDS: usize = 8;
    let chain = protocol_chain(4);
    let mut failures = Vec::new();
    for (name, plan) in [
        ("a block a batch", single_block_plan(chain.len())),
        ("one batch after genesis", vec![0..=0, 1..=chain.len() - 1]),
    ] {
        let mut builds = Vec::new();
        for _ in 0..BUILDS {
            let stores = open_stores();
            sync_prefix(&stores, &chain, &plan, 0, chain.len() - 1).await;
            builds.push(raw_journal_rows(&stores.domain));
        }
        let first = &builds[0];
        let journaled_blocks: std::collections::BTreeSet<&[u8]> =
            first.iter().map(|(key, _)| &key[..8]).collect();
        assert_eq!(
            journaled_blocks.len(),
            chain.len(),
            "{name}: every block of the chain has journal rows"
        );
        let cf_of = |row: &(Vec<u8>, Vec<u8>)| {
            ckbadger_store::decode_journal_value(&row.1)
                .expect("decode a journal row")
                .cf
                .to_string()
        };
        let mut differing_builds = 0;
        let mut moved: BTreeMap<String, usize> = BTreeMap::new();
        for build in &builds[1..] {
            if build == first {
                continue;
            }
            differing_builds += 1;
            assert_eq!(
                build.len(),
                first.len(),
                "{name}: two builds journal a different number of rows"
            );
            for (row, first_row) in build.iter().zip(first) {
                if row != first_row {
                    *moved.entry(cf_of(first_row)).or_insert(0) += 1;
                }
            }
        }
        if differing_builds != 0 {
            failures.push(format!(
                "{name}: {differing_builds} of {} more builds wrote other journal bytes than the \
                 first ({} rows); rows that are not the same bytes at the same (block, sequence), \
                 by the column family of the first build's row, summed over those builds: {}",
                BUILDS - 1,
                first.len(),
                moved
                    .iter()
                    .map(|(cf, rows)| format!("{cf} {rows}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

/// C-2: the protocol chain's one code cell (block 15) is its only
/// `cell_by_data_hash` row, kept when block 16 consumes it — so the rollback
/// cases above restore a real row; every other cell with data (the spore,
/// cluster, mNFT, `.bit`, did:ckb, `.cell` and xUDT cells) is not code.
#[tokio::test]
async fn protocol_chain_files_only_its_code_cell_by_data_hash() {
    let chain = protocol_chain(0);
    let stores = open_stores();
    sync_prefix(&stores, &chain, &single_block_plan(chain.len()), 0, 16).await;
    let store = &stores.domain;
    let rows: Vec<Vec<u8>> = store
        .iterator_cf(store.cf_cell_by_data_hash(), rocksdb::IteratorMode::Start)
        .map(|item| item.unwrap().0.to_vec())
        .collect();
    let code = b"\x7fELF\x02\x01\x01code-cell-bytes";
    let expected = keys::encode_cell_index_key(
        &ckbadger_indexer::parser::ScriptParser::compute_data_hash(code),
        15,
        &tx_hash(0x0f01),
        0,
    );
    assert_eq!(rows, vec![expected], "the code cell, and nothing else");
    assert!(
        store
            .get_cell(&tx_hash(0x0f01), 0, &stores._append)
            .unwrap()
            .is_none(),
        "block 16 consumed the code cell; its row stays"
    );
}

/// C-4b: `sync_meta` holds only fixed keys — each a `sync_meta_keys`
/// constant, or one of the closed `derive:<aggregate>` /
/// `hourly_retention_state:<family>` families — after a live sync with a
/// derivation and a reorg; the reorg's event lives in `reorg_events`.
#[tokio::test]
async fn sync_meta_holds_only_fixed_keys_and_reorg_events_their_own_cf() {
    let chain = protocol_chain(0);
    let stores = open_stores();
    sync_with_derive(
        &stores,
        &chain,
        &single_block_plan(chain.len()),
        16,
        Some(Derive::CompleteAt(4)),
    )
    .await;
    reorg_to(&stores.indexer, 13).await.unwrap();
    let fixed: &[&[u8]] = &[
        sync_meta_keys::SYNC_STATUS,
        sync_meta_keys::SYNC_RUNTIME,
        sync_meta_keys::RUNTIME_STATUS,
        sync_meta_keys::REORG_RECONCILE_PENDING,
        sync_meta_keys::HODL_CURSOR,
        sync_meta_keys::CELL_DIST_CURSOR,
        sync_meta_keys::SYNC_PROGRESS,
        sync_meta_keys::MEMORY_STATS,
        sync_meta_keys::BULK_BUILD_SESSION_IN_PROGRESS,
        sync_meta_keys::BACKGROUND_TASKS,
        sync_meta_keys::NETWORK_IDENTITY,
        sync_meta_keys::GENESIS_BASELINE,
        sync_meta_keys::SECONDARY_EPOCH_REWARD,
        sync_meta_keys::LIVE_CELL_SUMMARY_CURRENT,
        sync_meta_keys::LIVE_CELL_SUMMARY_INITIALIZED,
        sync_meta_keys::ENTITY_STATS_UNDO_CONTRACT,
        sync_meta_keys::ACTIVITY_ADDR_ROW_FLOOR,
    ];
    let families: &[&[u8]] = &[
        sync_meta_keys::DERIVE_META_PREFIX,
        sync_meta_keys::HOURLY_RETENTION_STATE_PREFIX,
    ];
    let store = &stores.domain;
    let mut keys_seen = Vec::new();
    for row in store.iterator_cf(store.cf_sync_meta(), rocksdb::IteratorMode::Start) {
        let (key, _) = row.unwrap();
        let key = key.to_vec();
        assert!(
            fixed.contains(&key.as_slice())
                || families.iter().any(|family| key.starts_with(family)),
            "sync_meta key {:?} is not a fixed key",
            String::from_utf8_lossy(&key)
        );
        keys_seen.push(key);
    }
    assert!(keys_seen
        .iter()
        .any(|key| key.starts_with(sync_meta_keys::DERIVE_META_PREFIX)));
    let events = store.list_reorg_events(10, None).unwrap();
    assert_eq!(events.len(), 1, "the reorg's event");
    assert_eq!(
        store
            .iterator_cf(store.cf_reorg_events(), rocksdb::IteratorMode::Start)
            .count(),
        1
    );
}

#[tokio::test]
async fn protocol_chain_fork_inside_multi_block_batches_rolls_back_byte_equal() {
    let chain = protocol_chain(0);
    // Batches 0, 1-4, 5-8, 9-12, 13-16: every fork below lands inside one.
    let mut plan: Vec<RangeInclusive<usize>> = single_block_plan(1);
    plan.extend(
        chunked_plan(16, 4)
            .into_iter()
            .map(|r| r.start() + 1..=r.end() + 1),
    );
    assert_rollback_properties(&chain, &plan, 16, &[14, 10, 6, 2]).await;
}

#[tokio::test]
async fn protocol_chain_rolls_back_36_blocks_byte_equal() {
    let chain = protocol_chain(30);
    let tip = chain.len() - 1;
    assert_eq!(tip, 46);
    let plan = chunked_plan(chain.len(), 7);
    assert_rollback_property(&chain, &plan, tip, tip - 36).await;
}

#[tokio::test]
async fn derived_aggregates_complete_below_the_target_roll_back_byte_equal() {
    let chain = protocol_chain(0);
    let plan = single_block_plan(chain.len());
    // Completed at 4: rollbacks to 10 and 5 are undone row by row.
    for fork in [10, 5] {
        rollback_property_with_derive(&chain, &plan, 16, fork, Some(Derive::CompleteAt(4)))
            .await
            .unwrap_or_else(|report| panic!("{report}"));
    }
}

#[tokio::test]
async fn derived_aggregates_complete_above_the_target_are_reset() {
    let chain = protocol_chain(0);
    let plan = chunked_plan(chain.len(), 3);
    rollback_property_with_derive(&chain, &plan, 16, 5, Some(Derive::CompleteAt(9)))
        .await
        .unwrap_or_else(|report| panic!("{report}"));
}

#[tokio::test]
async fn derived_aggregates_running_are_reset() {
    let chain = protocol_chain(0);
    let plan = single_block_plan(chain.len());
    rollback_property_with_derive(&chain, &plan, 16, 12, Some(Derive::RunningAt(8)))
        .await
        .unwrap_or_else(|report| panic!("{report}"));
}

#[tokio::test]
async fn journal_restores_covered_cfs_single_block_batches() {
    let chain = protocol_chain(0);
    let plan = single_block_plan(chain.len());
    assert_journal_properties(&chain, &plan, 16, &[13, 10, 5, 0]).await;
}

#[tokio::test]
async fn journal_restores_covered_cfs_forks_inside_batches() {
    let chain = protocol_chain(0);
    let mut plan: Vec<RangeInclusive<usize>> = single_block_plan(1);
    plan.extend(
        chunked_plan(16, 4)
            .into_iter()
            .map(|r| r.start() + 1..=r.end() + 1),
    );
    assert_journal_properties(&chain, &plan, 16, &[14, 10, 6, 2]).await;
}

/// The three derived aggregates, derived to completion when block 4 commits
/// and maintained by every live batch after it: their rows are written per
/// block, so the journal restores them at forks inside later batches (the
/// DAO request at 7 and completion at 12, the object collection rows, the
/// `.bit Cell` transitions at 5 and 13).
#[tokio::test]
async fn journal_restores_covered_cfs_with_derived_aggregates() {
    let chain = protocol_chain(0);
    let mut plan: Vec<RangeInclusive<usize>> = single_block_plan(1);
    plan.extend(
        chunked_plan(16, 4)
            .into_iter()
            .map(|r| r.start() + 1..=r.end() + 1),
    );
    assert_journal_properties_with_derive(
        &chain,
        &plan,
        16,
        &[14, 10, 6],
        Some(Derive::CompleteAt(4)),
    )
    .await;
}

#[tokio::test]
async fn journal_restores_covered_cfs_36_blocks_deep() {
    let chain = protocol_chain(30);
    let tip = chain.len() - 1;
    let plan = chunked_plan(chain.len(), 7);
    assert_journal_properties(&chain, &plan, tip, &[tip - 36]).await;
}

/// The whole protocol chain as ONE live batch (blocks 0..=16): one address
/// moves its balance, stats and activities in many blocks of the batch, the
/// xUDT holder is minted, transferred and burnt, the DAO cell is deposited,
/// withdrawn and completed, all inside it. The batch must commit — no key
/// written from two sub-batches, every key in ascending block order — and the
/// journal alone must restore the covered rows at forks inside the batch.
#[tokio::test]
async fn journal_restores_covered_cfs_whole_protocol_chain_in_one_batch() {
    let chain = protocol_chain(0);
    assert_eq!(chain.len(), 17);
    let plan = chunked_plan(chain.len(), chain.len());
    assert_eq!(plan, vec![0..=16]);
    let stores = open_stores();
    write_live_batch(&stores.indexer, chain.clone())
        .await
        .unwrap_or_else(|e| panic!("the one-batch protocol chain must commit: {e:#}"));
    assert_eq!(
        stores.domain.get_sync_status().unwrap().tip_block_number,
        16
    );
    assert_journal_properties(&chain, &plan, 16, &[14, 9, 4]).await;
}

/// The open day's DAO daily snapshot (`stats_dao` 0x08 of the tip's UTC+8
/// day) is the DAO tip summary, a function of the tip: the row the forward
/// path leaves at a tip, the row a rollback to that tip recomputes, and the
/// row the journal replay followed by the tip summary leaves are the same
/// bytes, and no row is left for a later day. Forks on the first day (2, 5:
/// the day block 6 sealed in the rolled-back store is open again) and on the
/// second (6: its first block, 8, 14), inside multi-block batches.
#[tokio::test]
async fn the_open_day_dao_snapshot_is_a_function_of_the_tip() {
    let chain = protocol_chain(0);
    let mut plan: Vec<RangeInclusive<usize>> = single_block_plan(1);
    plan.extend(
        chunked_plan(16, 4)
            .into_iter()
            .map(|r| r.start() + 1..=r.end() + 1),
    );
    let dao_days = |store: &CkbadgerStore| -> BTreeMap<Vec<u8>, Vec<u8>> {
        store
            .iterator_cf(
                store.cf(ckbadger_store::CF_STATS_DAO),
                rocksdb::IteratorMode::Start,
            )
            .map(|row| row.expect("iterate stats_dao"))
            .filter(|(key, _)| key.first() == Some(&keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT))
            .map(|(key, value)| (key.to_vec(), value.to_vec()))
            .collect()
    };
    let rolled_from_tip = open_stores();
    sync_prefix(&rolled_from_tip, &chain, &plan, 0, 16).await;
    let at_tip = dump_domain(&rolled_from_tip.domain);
    let journal = read_journal(&rolled_from_tip.domain);
    let days_at_tip = dao_days(&rolled_from_tip.domain);
    assert_eq!(
        days_at_tip.len(),
        2,
        "the protocol chain spans two UTC+8 days"
    );
    for fork in [2, 5, 6, 8, 14] {
        let forward = open_stores();
        sync_prefix(&forward, &chain, &plan, 0, fork).await;
        let forward_days = dao_days(&forward.domain);
        let tip_day = ckbadger_common::stats_bucket::stats_day(
            forward
                .domain
                .get_block_header(fork as i64)
                .unwrap()
                .unwrap()
                .chain_time_ms,
        )
        .unwrap();
        let open_key = keys::encode_stats_key(
            keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT,
            tip_day.format("%Y%m%d").to_string().as_bytes(),
        );
        assert_eq!(
            forward_days.keys().last(),
            Some(&open_key),
            "fork {fork}: the forward store's last day row is the open day's"
        );

        let rolled = open_stores();
        sync_prefix(&rolled, &chain, &plan, 0, 16).await;
        reorg_to(&rolled.indexer, fork as i64).await.unwrap();
        assert_eq!(
            dao_days(&rolled.domain),
            forward_days,
            "fork {fork}: the rollback's DAO daily rows differ from the forward path's"
        );

        let replayed = with_tip_summary(simulate_journal_rollback(&at_tip, &journal, 16, fork));
        let replayed_days: BTreeMap<Vec<u8>, Vec<u8>> = replayed
            .into_iter()
            .filter(|((cf, key), _)| {
                *cf == ckbadger_store::CF_STATS_DAO
                    && key.first() == Some(&keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT)
            })
            .map(|((_, key), value)| (key, value))
            .collect();
        assert_eq!(
            replayed_days, forward_days,
            "fork {fork}: the journal replay and tip summary leave other DAO daily rows"
        );
    }
}

#[tokio::test]
async fn plain_transfers_single_block_batches_roll_back_byte_equal() {
    let chain = transfer_chain(12);
    let plan = single_block_plan(chain.len());
    assert_rollback_property(&chain, &plan, 11, 8).await;
}

/// C-3: the activity address rows of the buckets behind the rollback
/// coverage floor are deleted by the live batches that move the floor past
/// them, one bucket a batch (finding 10), each in its batch's first block's
/// scope with the cursor it moves. A rollback of those blocks writes both
/// back; the replay prunes them again and ends where the first sync did.
///
/// The floor (and the journal rows its advance pruned) never moves back, so
/// the journal and the coverage contract are outside the rollback comparison,
/// and the journal outside the replay one.
#[tokio::test]
async fn activity_address_rows_behind_the_coverage_floor_are_pruned_and_restored() {
    use keys::ActivityBucketKind::{Daily, Hourly};
    // Ten minutes a block from 2026-09-22 09:00 UTC+8; block 90 opens
    // 2026-09-23. Batches of 90 to 1079 (no floor yet), then one block a
    // batch: batch b commits floor b - 1001, and prunes the oldest final
    // bucket, so the 34 buckets behind the last floor (198, 18:00 on the
    // second day: the first day's hours 09 to 23 and the day, the second
    // day's hours 00 to 17) are gone well before the tip. The batches above
    // the fork 1175 pruned the second day's hours 14 to 17.
    let chain = long_transfer_chain(1_200);
    let mut plan = chunked_plan(1_080, 90);
    plan.extend((1_080..=1_199).map(|block| block..=block));
    let (tip, fork) = (1_199usize, 1_175usize);
    let without_journal = |mut dump: Dump| {
        dump.retain(|(cf, key), _| {
            *cf != ckbadger_store::CF_REORG_UNDO_LOG_BY_BLOCK
                && !(*cf == ckbadger_store::CF_SYNC_META
                    && key.as_slice() == sync_meta_keys::ENTITY_STATS_UNDO_CONTRACT)
        });
        dump
    };
    let address_buckets = |store: &CkbadgerStore| -> Vec<(u8, String)> {
        let mut buckets = std::collections::BTreeSet::new();
        for row in store.iterator_cf(store.cf_stats_chain(), rocksdb::IteratorMode::Start) {
            let (key, _) = row.unwrap();
            let kind = match key[0] {
                keys::stats_prefix::ACTIVITY_DAILY_ADDR_ROW => Daily,
                keys::stats_prefix::ACTIVITY_HOURLY_ADDR_ROW => Hourly,
                _ => continue,
            };
            let label = String::from_utf8(key[1..1 + kind.bucket_len()].to_vec()).unwrap();
            buckets.insert((key[0], label));
        }
        buckets.into_iter().collect()
    };
    let hour_of = |store: &CkbadgerStore, block: i64| {
        Hourly
            .bucket_label(
                store
                    .get_block_header(block)
                    .unwrap()
                    .unwrap()
                    .chain_time_ms,
            )
            .unwrap()
    };

    let rolled = open_stores();
    sync_prefix(&rolled, &chain, &plan, 0, tip).await;
    let at_tip = dump_domain(&rolled.domain);
    let floor_hour = hour_of(&rolled.domain, 198);
    assert_eq!(floor_hour, "2026092318");
    assert_eq!(
        rolled
            .domain
            .get_activity_addr_row_floor()
            .unwrap()
            .as_deref(),
        Some(floor_hour.as_str())
    );
    let kept = address_buckets(&rolled.domain);
    assert!(kept.contains(&(
        keys::stats_prefix::ACTIVITY_HOURLY_ADDR_ROW,
        floor_hour.clone()
    )));
    assert!(
        kept.iter().all(|(prefix, label)| {
            if *prefix == keys::stats_prefix::ACTIVITY_DAILY_ADDR_ROW {
                label.as_str() >= &floor_hour[..8]
            } else {
                *label >= floor_hour
            }
        }),
        "no address row of a bucket before the floor's hour and day: {kept:?}"
    );

    reorg_to(&rolled.indexer, fork as i64).await.unwrap();
    // The rollback undid the prunes of blocks 1181, 1187, 1193 and 1199:
    // the second day's hours 14 to 17 have their rows again (and the rows
    // blocks 1176 to 1199 wrote are gone), and the cursor is back on hour 14
    // (block 1175's prune left it there).
    let restored = address_buckets(&rolled.domain);
    let back: Vec<(u8, String)> = restored
        .iter()
        .filter(|bucket| !kept.contains(bucket))
        .cloned()
        .collect();
    assert_eq!(
        back,
        (14..=17)
            .map(|hour| (
                keys::stats_prefix::ACTIVITY_HOURLY_ADDR_ROW,
                format!("20260923{hour}")
            ))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        rolled
            .domain
            .get_activity_addr_row_floor()
            .unwrap()
            .as_deref(),
        Some("2026092314")
    );

    let reference = open_stores();
    sync_prefix(&reference, &chain, &plan, 0, fork).await;
    compare_dumps(
        &without_journal(dump_domain(&rolled.domain)),
        &without_journal(dump_domain(&reference.domain)),
        &format!("rollback {tip} -> {fork}"),
    )
    .unwrap_or_else(|report| panic!("{report}"));

    sync_prefix(&rolled, &chain, &plan, fork + 1, tip).await;
    let without_journal_only = |mut dump: Dump| {
        dump.retain(|(cf, _), _| *cf != ckbadger_store::CF_REORG_UNDO_LOG_BY_BLOCK);
        dump
    };
    compare_dumps(
        &without_journal_only(dump_domain(&rolled.domain)),
        &without_journal_only(at_tip),
        &format!("replay {} ..= {tip} after rollback to {fork}", fork + 1),
    )
    .unwrap_or_else(|report| panic!("{report}"));
}

/// Finding 27 (bulk → live parity of the activity rows): a store bulk-built
/// to block 200 and then synced live until the coverage floor has left the
/// handoff hour and day holds the same activity rows of `stats_chain` — the
/// bucket counts and the address rows — and the same
/// `activity_addr_row_floor` cursor as a store synced live from genesis with
/// the same live batches after the handoff.
#[tokio::test]
async fn bulk_handoff_then_live_past_the_floor_writes_the_activity_rows_of_a_live_chain() {
    use keys::stats_prefix::{
        ACTIVITY_DAILY, ACTIVITY_DAILY_ADDR_ROW, ACTIVITY_HOURLY, ACTIVITY_HOURLY_ADDR_ROW,
    };
    // Ten minutes a block from 2026-09-22 09:00 UTC+8: the handoff block 200
    // is in hour 2026092318. At the tip 1260 the floor is block 259 (04:10
    // on the third day), so both stores have pruned the handoff hour, the
    // handoff day and the third day's first hours. Live batches: 100 blocks
    // a batch to block 999 (no floor before the committed tip reaches
    // 1000), then one block a batch, so the prune keeps up with the floor.
    let chain = long_transfer_chain(1_261);
    let (handoff, tip) = (200usize, 1_260usize);
    let mut plan = chunked_plan(1_000, 100);
    plan.extend((1_000..=tip).map(|block| block..=block));

    let live = open_stores();
    sync_prefix(&live, &chain, &plan, 0, tip).await;

    let FixtureStores {
        domain,
        _append: append,
        _dirs,
    } = open_fixture_stores();
    ckbadger_indexer::sync::bulk_build_into_stores_for_test(&domain, &append, &chain[..=handoff])
        .unwrap_or_else(|e| panic!("bulk build to {handoff}: {e:#}"));
    assert_eq!(
        domain.get_activity_addr_row_floor().unwrap().as_deref(),
        Some("2026092318"),
        "bulk finalize records the handoff hour"
    );
    let indexer = restart(domain.clone(), append.clone(), NETWORK)
        .unwrap_or_else(|e| panic!("restart after the bulk build: {e:#}"));
    let bulk = Stores {
        domain,
        _append: append,
        indexer,
        _dirs,
    };
    sync_prefix(&bulk, &chain, &plan, handoff + 1, tip).await;

    let activity_rows = |store: &CkbadgerStore| -> Dump {
        dump_domain(store)
            .into_iter()
            .filter(|((cf, key), _)| {
                (*cf == ckbadger_store::CF_STATS_CHAIN
                    && matches!(
                        key.first().copied(),
                        Some(
                            ACTIVITY_DAILY
                                | ACTIVITY_HOURLY
                                | ACTIVITY_DAILY_ADDR_ROW
                                | ACTIVITY_HOURLY_ADDR_ROW
                        )
                    ))
                    || (*cf == ckbadger_store::CF_SYNC_META
                        && key.as_slice() == sync_meta_keys::ACTIVITY_ADDR_ROW_FLOOR)
            })
            .collect()
    };
    let expected = activity_rows(&live.domain);
    assert_eq!(
        live.domain
            .get_activity_addr_row_floor()
            .unwrap()
            .as_deref(),
        Some("2026092404"),
        "the live store's prune caught up with the floor"
    );
    assert!(
        expected
            .keys()
            .any(|(cf, key)| *cf == ckbadger_store::CF_STATS_CHAIN
                && key[0] == ACTIVITY_HOURLY_ADDR_ROW),
        "the tip's buckets keep address rows"
    );
    compare_dumps(
        &activity_rows(&bulk.domain),
        &expected,
        &format!("bulk to {handoff} then live to {tip} vs live from genesis"),
    )
    .unwrap_or_else(|report| panic!("{report}"));
}

/// RUSD's mainnet type script: the Stable++ asset by type, a deployment of the
/// registry's xUDT-compatible list.
fn rusd_type() -> Script {
    Script {
        code_hash: ckbadger_indexer::parser::stablepp::ASSET_CODE_HASH_MAINNET.to_string(),
        hash_type: "type".to_string(),
        args: "0x360c9d87b2824c357958c23e8878f686001e88e9527a08ea229e7d9ba7fe39a7".to_string(),
    }
}

/// A compatible token's chain: genesis funds owner 1 (A); block 1 mints 1000
/// RUSD units to A beside an owner-mode RUSD cell (8 bytes, no amount);
/// block 2 consumes A's 1000 into 600 for owner 2 (B) and 400 back to A;
/// block 3 consumes A's last amount cell (a burn of 400).
fn compatible_token_chain() -> Vec<BlockResponseWithCycles> {
    let mut chain = ChainBuilder::new();
    chain.genesis(T0, vec![(output(10_000, lock(1), None), "0x".to_string())]);
    let rusd = |capacity_ckb: u64, owner: u8, units: u128| {
        (
            output(capacity_ckb, lock(owner), Some(rusd_type())),
            data(&units.to_le_bytes()),
        )
    };
    chain.push(
        T0 + 10 * MINUTE,
        vec![tx(
            0x6001,
            vec![input(tx_hash(0xc000), 0)],
            vec![
                rusd(400, 1, 1000),
                (
                    output(150, lock(1), Some(rusd_type())),
                    data(&[1, 2, 3, 4, 5, 6, 7, 8]),
                ),
                (output(10_000 - 551, lock(1), None), "0x".to_string()),
            ],
            vec![],
        )],
    );
    chain.push(
        T0 + 20 * MINUTE,
        vec![tx(
            0x6002,
            vec![input(tx_hash(0x6001), 0)],
            vec![rusd(200, 2, 600), rusd(199, 1, 400)],
            vec![],
        )],
    );
    chain.push(
        T0 + 30 * MINUTE,
        vec![tx(
            0x6003,
            vec![input(tx_hash(0x6002), 1)],
            vec![(output(198, lock(1), None), "0x".to_string())],
            vec![],
        )],
    );
    chain.blocks
}

/// The domain CFs the hand-over tests hold byte-equal: every token row, the
/// activity rows and the address rows a compatible token's cells move.
const HANDOVER_CFS: [&str; 9] = [
    ckbadger_store::CF_TOKENS,
    ckbadger_store::CF_TOKEN_HOLDERS,
    ckbadger_store::CF_TOKEN_HOLDERS_BY_BALANCE,
    ckbadger_store::CF_ADDR_TOKENS_BY_BALANCE,
    ckbadger_store::store::CF_TOKEN_TRANSFERS,
    ckbadger_store::CF_STATS_TOKEN,
    ckbadger_store::CF_TX_ACTIONS,
    ckbadger_store::CF_ADDR_TXS,
    ckbadger_store::CF_ADDR_BALANCE,
];

/// Every `CF_CELLS` payload of an append-only store, raw.
pub(crate) fn cell_payloads(store: &CkbadgerStore) -> BTreeMap<Vec<u8>, Vec<u8>> {
    store
        .iterator_cf(store.cf_cells(), rocksdb::IteratorMode::Start)
        .map(|row| {
            let (key, value) = row.expect("iterate cells");
            (key.to_vec(), value.to_vec())
        })
        .collect()
}

/// The hand-over, as a bulk sync then the live path run it: the bulk sync
/// (the production batch over the blocks as the node's molecule blocks) builds
/// `chain` to `handoff` and completes; `after_bulk` reads the store the bulk
/// sync left; the live path takes the store over (the startup steps) and syncs
/// to `tip`, a block a batch. The [`HANDOVER_CFS`] rows and every `CF_CELLS`
/// payload must be byte-equal to those of the same blocks synced live from
/// genesis. Returns (the taken-over stores, the all-live stores).
async fn bulk_then_live_against_all_live(
    chain: &[BlockResponseWithCycles],
    handoff: usize,
    tip: usize,
    after_bulk: impl FnOnce(&CkbadgerStore),
) -> (Stores, Stores) {
    bulk_then_live_against_all_live_of(chain, handoff, tip, &rusd_type(), after_bulk).await
}

/// [`bulk_then_live_against_all_live`] for a chain of `token` (whose row the
/// all-live store must hold, so that the comparison is of a token's rows).
async fn bulk_then_live_against_all_live_of(
    chain: &[BlockResponseWithCycles],
    handoff: usize,
    tip: usize,
    token: &Script,
    after_bulk: impl FnOnce(&CkbadgerStore),
) -> (Stores, Stores) {
    let plan = single_block_plan(chain.len());
    let live = open_stores();
    sync_prefix(&live, chain, &plan, 0, tip).await;

    let FixtureStores {
        domain,
        _append: append,
        _dirs,
    } = open_fixture_stores();
    ckbadger_indexer::sync::bulk_build_node_blocks_into_stores_for_test(
        &domain,
        &append,
        &chain[..=handoff],
    )
    .unwrap_or_else(|e| panic!("bulk build to {handoff}: {e:#}"));
    after_bulk(&domain);
    let indexer = restart(domain.clone(), append.clone(), NETWORK)
        .unwrap_or_else(|e| panic!("restart after the bulk build: {e:#}"));
    let bulk = Stores {
        domain,
        _append: append,
        indexer,
        _dirs,
    };
    sync_prefix(&bulk, chain, &plan, handoff + 1, tip).await;

    let rows = |store: &CkbadgerStore| -> Dump {
        dump_domain(store)
            .into_iter()
            .filter(|((cf, _), _)| HANDOVER_CFS.contains(cf))
            .collect()
    };
    let expected = rows(&live.domain);
    let type_hash = ckbadger_indexer::parser::ScriptParser::compute_script_hash(token);
    assert!(
        expected.contains_key(&(ckbadger_store::CF_TOKENS, type_hash)),
        "the live chain holds the token row"
    );
    compare_dumps(
        &rows(&bulk.domain),
        &expected,
        &format!("bulk to {handoff} then live to {tip} vs live from genesis"),
    )
    .unwrap_or_else(|report| panic!("{report}"));
    assert_eq!(
        cell_payloads(&bulk._append),
        cell_payloads(&live._append),
        "CF_CELLS, byte for byte, the bulk-written payloads among them"
    );
    (bulk, live)
}

/// The amount a stored payload carries.
fn payload_amount(store: &CkbadgerStore, tx: [u8; 32], index: i16) -> Option<u128> {
    let key = keys::encode_outpoint(&tx, index).to_vec();
    ckbadger_store::types::LiveCellInfo::decode(&cell_payloads(store)[&key])
        .unwrap()
        .udt_amount
}

/// Lane "compatible amount", round 2 (A2), the doc corrected in round 3: the
/// hand-over at block 1 of [`compatible_token_chain`], where the compatible
/// cells are created ([`bulk_then_live_against_all_live`]). The live path
/// consumes ONE cell the bulk sync wrote: block 2's transfer of `0x6001:0`,
/// whose amount it reads back from the bulk-written payload. Block 3's burn
/// consumes `0x6002:1`, a cell the live path itself created in block 2. (The
/// doc and the commit message of round 2, 3a8eb32b, said the burn read a
/// bulk-written payload too; it does not. The burn of a bulk-written cell, a
/// holder row the bulk sync wrote that the live path deletes, the bulk-written
/// owner-mode cell consumed live and a Stable++ transaction over bulk-written
/// cells are
/// `a_taken_over_store_consumes_each_kind_of_bulk_written_compatible_cell_as_a_live_chain`.)
/// The bulk sync wrote no amount into a compatible cell's payload and no token
/// row, so the live path read the consumed RUSD as no token at all.
#[tokio::test]
async fn a_compatible_token_bulk_synced_then_consumed_live_writes_the_rows_of_a_live_chain() {
    let chain = compatible_token_chain();
    let (bulk, _live) = bulk_then_live_against_all_live(&chain, 1, 3, |_| {}).await;
    assert_eq!(
        payload_amount(&bulk._append, tx_hash(0x6001), 0),
        Some(1000),
        "the bulk-written payload of the minted cell carries its amount"
    );
}

/// The Stable++ vault lock (by type) the detector recognises.
fn stablepp_vault_lock(owner: u8) -> Script {
    Script {
        code_hash: "0x4ed68fcb7eaa4ff78d46a2fad88a32ce9caffd4b96a0a4bba96ff4871f018675".to_string(),
        hash_type: "type".to_string(),
        args: format!("0x{}", hex::encode([owner; 20])),
    }
}

/// A compatible token's chain whose LIVE blocks consume what block 1 created
/// (lane "compatible amount", round 3, A). Genesis funds owner 1 (A) twice.
/// Block 1: tx 0x6101 mints 1000 RUSD to A, an owner-mode RUSD cell to A (8
/// bytes, no amount) and 300 RUSD to owner 3 (C, its only cell); tx 0x6102
/// opens a Stable++ vault beside 500 RUSD to A. Block 2 consumes A's 1000
/// into 600 for owner 2 (B) and 400 for A; block 3 burns C's 300; block 4
/// consumes the owner-mode cell into a plain cell; block 5 consumes the vault
/// and A's 500 and recreates both, the 500 unchanged (a Stable++ adjust).
fn compatible_token_takeover_chain() -> Vec<BlockResponseWithCycles> {
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T0,
        vec![
            (output(10_000, lock(1), None), "0x".to_string()),
            (output(10_000, lock(1), None), "0x".to_string()),
        ],
    );
    let rusd = |capacity_ckb: u64, owner: u8, units: u128| {
        (
            output(capacity_ckb, lock(owner), Some(rusd_type())),
            data(&units.to_le_bytes()),
        )
    };
    let plain =
        |capacity_ckb: u64, owner: u8| (output(capacity_ckb, lock(owner), None), "0x".to_string());
    let vault = || (output(500, stablepp_vault_lock(1), None), "0x".to_string());
    chain.push(
        T0 + 10 * MINUTE,
        vec![
            tx(
                0x6101,
                vec![input(tx_hash(0xc000), 0)],
                vec![
                    rusd(400, 1, 1000),
                    (
                        output(150, lock(1), Some(rusd_type())),
                        data(&[1, 2, 3, 4, 5, 6, 7, 8]),
                    ),
                    rusd(200, 3, 300),
                    plain(10_000 - 751, 1),
                ],
                vec![],
            ),
            tx(
                0x6102,
                vec![input(tx_hash(0xc000), 1)],
                vec![vault(), rusd(200, 1, 500), plain(10_000 - 701, 1)],
                vec![],
            ),
        ],
    );
    chain.push(
        T0 + 20 * MINUTE,
        vec![tx(
            0x6201,
            vec![input(tx_hash(0x6101), 0)],
            vec![rusd(200, 2, 600), rusd(199, 1, 400)],
            vec![],
        )],
    );
    chain.push(
        T0 + 30 * MINUTE,
        vec![tx(
            0x6301,
            vec![input(tx_hash(0x6101), 2)],
            vec![plain(199, 3)],
            vec![],
        )],
    );
    chain.push(
        T0 + 40 * MINUTE,
        vec![tx(
            0x6401,
            vec![input(tx_hash(0x6101), 1)],
            vec![plain(149, 1)],
            vec![],
        )],
    );
    chain.push(
        T0 + 50 * MINUTE,
        vec![tx(
            0x6501,
            vec![input(tx_hash(0x6102), 0), input(tx_hash(0x6102), 1)],
            vec![vault(), rusd(199, 1, 500)],
            vec![],
        )],
    );
    chain.blocks
}

/// A token transfer record's block, from, to, amount, mint flag and burn flag.
type TransferFacts = (i64, Option<Vec<u8>>, Vec<u8>, u128, bool, bool);

/// Lane "compatible amount", round 3 (A): a store the bulk sync built to block
/// 1 of [`compatible_token_takeover_chain`], taken over by the live path,
/// which then consumes each kind of compatible cell the bulk sync wrote:
/// 1. a transfer (block 2) and a burn (block 3) of bulk-written cells, the
///    burn taking supply from 1800 to 1500;
/// 2. C's holder row, written by the bulk sync (300) and deleted by the live
///    path when block 3 consumes C's only cell;
/// 3. the bulk-written owner-mode cell (block 4): no amount, no transfer, no
///    token delta in its activity row;
/// 4. a Stable++ transaction over the bulk-written vault and RUSD cell (block
///    5): the detector reads the consumed 500 back from the bulk-written
///    payload, so the activity row says `adjust`, supply direction `flat`.
///
/// Every row of [`HANDOVER_CFS`] and every cell payload equal those of the
/// same blocks synced live from genesis ([`bulk_then_live_against_all_live`]);
/// the four facts above are asserted on the taken-over store besides.
#[tokio::test]
async fn a_taken_over_store_consumes_each_kind_of_bulk_written_compatible_cell_as_a_live_chain() {
    let chain = compatible_token_takeover_chain();
    let type_hash = ckbadger_indexer::parser::ScriptParser::compute_script_hash(&rusd_type());
    let lock_hash =
        |owner: u8| ckbadger_indexer::parser::ScriptParser::compute_script_hash(&lock(owner));
    let holders = |store: &CkbadgerStore| -> BTreeMap<Vec<u8>, u128> {
        store
            .list_token_holders(&type_hash, 10)
            .unwrap()
            .into_iter()
            .map(|(lock, balance)| (lock, balance.to_u128().unwrap()))
            .collect()
    };
    let (bulk, _live) = bulk_then_live_against_all_live(&chain, 1, 5, |store| {
        assert_eq!(
            holders(store),
            BTreeMap::from([(lock_hash(1), 1500), (lock_hash(3), 300)]),
            "the bulk sync's holders: A 1000 + 500, C 300"
        );
    })
    .await;
    let store = bulk.domain.as_ref();

    // 1 and 2: the burn of C's bulk-written cell; C's row is gone.
    assert_eq!(
        holders(store),
        BTreeMap::from([(lock_hash(1), 900), (lock_hash(2), 600)]),
        "A 400 + 500, B 600; C's row deleted: supply 1500"
    );
    let transfers: Vec<TransferFacts> = store
        .list_token_transfers(&type_hash, 20, None)
        .unwrap()
        .into_iter()
        .map(|(block, _, record)| {
            (
                block,
                record.from_lock_hash,
                record.to_lock_hash,
                record
                    .amount
                    .to_u128()
                    .expect("a transfer of this chain fits u128"),
                record.is_mint,
                record.is_burn,
            )
        })
        .filter(|(block, ..)| *block >= 2)
        .collect();
    assert!(
        transfers.contains(&(2, Some(lock_hash(1)), lock_hash(2), 600, false, false)),
        "block 2's transfer of the bulk-written 1000: {transfers:?}"
    );
    assert!(
        transfers
            .iter()
            .any(|(block, from, _, amount, _, burn)| *block == 3
                && *from == Some(lock_hash(3))
                && *amount == 300
                && *burn),
        "block 3 burns C's bulk-written 300: {transfers:?}"
    );
    assert!(
        transfers.iter().all(|(block, ..)| *block != 4),
        "the owner-mode cell moves no amount: {transfers:?}"
    );

    let actions = |tag: u16| {
        let (block, index) = store.get_tx_location(&tx_hash(tag)).unwrap().unwrap();
        store
            .get_tx_actions(block, index, &tx_hash(tag))
            .unwrap()
            .unwrap()
    };
    // 3: the owner-mode cell's consumption carries no token delta.
    let owner_mode = actions(0x6401);
    assert!(
        owner_mode.participants.iter().all(|party| party
            .item_deltas
            .iter()
            .all(|delta| delta.kind != ckbadger_store::types::ItemKind::Token)),
        "no token delta for a cell with no amount: {:?}",
        owner_mode.participants
    );
    // 4: the Stable++ verdict over the bulk-written vault and RUSD cell.
    let stablepp = |tag: u16| -> Vec<(String, Option<String>)> {
        actions(tag)
            .protocol_actions
            .iter()
            .filter(|action| action.protocol == "stablepp")
            .map(|action| {
                (
                    action.action.clone(),
                    action.metadata_value().unwrap()["supplyDirection"]
                        .as_str()
                        .map(str::to_string),
                )
            })
            .collect()
    };
    assert_eq!(
        stablepp(0x6102),
        vec![("open_vault".to_string(), Some("mint".to_string()))],
        "block 1, written by the bulk sync"
    );
    assert_eq!(
        stablepp(0x6501),
        vec![("adjust".to_string(), Some("flat".to_string()))],
        "block 5, live, consuming the bulk-written 500"
    );
    assert_eq!(payload_amount(&bulk._append, tx_hash(0x6102), 1), Some(500));
    assert_eq!(payload_amount(&bulk._append, tx_hash(0x6101), 1), None);
}

// ---------------------------------------------------------------------------
// A token's on-chain metadata through a hand-over and through rollbacks
// (lane "token metadata one rule", round 2, T4.2 and T4.3)
// ---------------------------------------------------------------------------

/// The Unique Cell by its registered pair (the mainnet binary by `data1`),
/// under 20 bytes of `args_byte`.
fn unique_cell_type(args_byte: u8) -> Script {
    Script {
        code_hash: "0x2c8c11c985da60b0a330c61a85507416d6382c130ba67f0c47ab071e00aec628".to_string(),
        hash_type: "data1".to_string(),
        args: format!("0x{}", hex::encode([args_byte; 20])),
    }
}

/// A Unique Cell's data: decimals, name, symbol (no total supply).
fn unique_cell_info(decimals: u8, name: &str, symbol: &str) -> Vec<u8> {
    let mut data = vec![decimals, u8::try_from(name.len()).unwrap()];
    data.extend_from_slice(name.as_bytes());
    data.push(u8::try_from(symbol.len()).unwrap());
    data.extend_from_slice(symbol.as_bytes());
    data
}

/// Molecule table (and dynvec, the same layout).
fn molecule_table_of(items: &[Vec<u8>]) -> Vec<u8> {
    let header = 4 + 4 * items.len();
    let total = header + items.iter().map(Vec::len).sum::<usize>();
    let mut out = u32::try_from(total).unwrap().to_le_bytes().to_vec();
    let mut offset = header;
    for item in items {
        out.extend_from_slice(&u32::try_from(offset).unwrap().to_le_bytes());
        offset += item.len();
    }
    for item in items {
        out.extend_from_slice(item);
    }
    out
}

/// An xUDT (by `type`) whose args carry its extension scripts (flags 0x1):
/// the one extension names the Unique Cell of [`unique_cell_type`]`(0x9a)`.
fn extension_xudt_type() -> Script {
    let mut args_bytes = 20u32.to_le_bytes().to_vec();
    args_bytes.extend_from_slice(&[0x9a; 20]);
    let extension = molecule_table_of(&[vec![0xcc; 32], vec![1], args_bytes]);
    let mut args = vec![0xa7u8; 32];
    args.extend_from_slice(&1u32.to_le_bytes());
    args.extend_from_slice(&molecule_table_of(&[extension]));
    Script {
        code_hash: ckbadger_indexer::parser::udt::XUDT_CODE_HASH_TYPE_MAINNET.to_string(),
        hash_type: "type".to_string(),
        args: format!("0x{}", hex::encode(args)),
    }
}

/// What the `tokens` row of the extension token says of its metadata: its
/// first block, name, symbol, decimals and its binding; `None` without a row.
type MetadataOfRow = (
    i64,
    Option<String>,
    Option<String>,
    Option<i32>,
    Option<ckbadger_store::types::OnchainInfoBinding>,
);
fn extension_token_metadata(store: &CkbadgerStore) -> Option<MetadataOfRow> {
    let type_hash =
        ckbadger_indexer::parser::ScriptParser::compute_script_hash(&extension_xudt_type());
    store.get_token(&type_hash).unwrap().map(|row| {
        (
            row.first_seen_block,
            row.name,
            row.symbol,
            row.decimals,
            row.chain_metadata.map(|chain| chain.binding),
        )
    })
}

/// The transactions of the chains below. Each spends a funding cell of its
/// own.
/// - `early_binding`: a binding of the extension token before the chain
///   holds an amount of it: the Unique Cell its extension names ("Early
///   Name", "ERL") and a cell of the token too short for an amount.
/// - `first_amount`: the token's first cell that carries an amount.
/// - `first_amount_beside_an_unnamed_cell`: the same beside a Unique Cell no
///   extension names ("Cooc Name", "COOC"): a co-occurrence.
/// - `binding_alone`: a binding and nothing else of the token: the Unique
///   Cell its extension names ("Late Name", "LTE") and a cell of the token
///   too short for an amount.
fn metadata_tx(which: &str, tag: u16, funding_index: u32) -> TransactionView {
    let token = extension_xudt_type;
    let short = [1u8, 2, 3, 4, 5, 6, 7, 8];
    let outputs = match which {
        "early_binding" => vec![
            typed(
                300,
                0x41,
                unique_cell_type(0x9a),
                &unique_cell_info(8, "Early Name", "ERL"),
            ),
            typed(400, 0x41, token(), &short),
            plain(FUND - 701, 0x20),
        ],
        "first_amount" => vec![
            typed(400, 0x42, token(), &amount(1_000)),
            plain(FUND - 401, 0x20),
        ],
        "first_amount_beside_an_unnamed_cell" => vec![
            typed(
                300,
                0x42,
                unique_cell_type(0x9b),
                &unique_cell_info(6, "Cooc Name", "COOC"),
            ),
            typed(400, 0x42, token(), &amount(1_000)),
            plain(FUND - 701, 0x20),
        ],
        "binding_alone" => vec![
            typed(
                300,
                0x43,
                unique_cell_type(0x9a),
                &unique_cell_info(8, "Late Name", "LTE"),
            ),
            typed(400, 0x43, token(), &short),
            plain(FUND - 701, 0x20),
        ],
        other => panic!("no transaction {other}"),
    };
    tx(tag, vec![funding(funding_index)], outputs, vec![])
}

/// A chain of one transaction a block, from block 1, each of
/// [`metadata_tx`].
fn metadata_chain(transactions: &[&str]) -> Vec<BlockResponseWithCycles> {
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..4).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    for (place, which) in transactions.iter().enumerate() {
        let number = place as u64 + 1;
        chain.push(
            T_EVENING + number * 10 * MINUTE,
            vec![metadata_tx(which, 0x7000 + number as u16, place as u32)],
        );
    }
    chain.blocks
}

/// Round 2, T4.2: the hand-over. The bulk sync ends at block 1; the live
/// path takes the store over and writes block 2, where it meets a
/// co-occurrence. The token's row is then the row a bulk sync of the whole
/// chain writes (and the rows of the hand-over column families and the cell
/// payloads those of an all-live sync), in two shapes:
/// - the bulk sync ends holding only a binding from BEFORE the token's first
///   block (an extension binding in block 1, the token's first amount in
///   block 2): nothing of it is in the store, and nothing has to be, since
///   it does not count;
/// - the bulk sync ends with the token's row and no binding (the first
///   amount in block 1; block 2 mints more of it beside an unnamed Unique
///   Cell).
#[tokio::test]
async fn a_co_occurrence_met_after_the_hand_over_gives_the_row_of_a_bulk_sync_of_the_whole_chain() {
    use ckbadger_store::types::OnchainInfoBinding::IssuanceCooccurrence;
    let cooc = |first_block: i64| {
        Some((
            first_block,
            Some("Cooc Name".to_string()),
            Some("COOC".to_string()),
            Some(6),
            Some(IssuanceCooccurrence),
        ))
    };
    for (shape, transactions, after_the_bulk_sync, at_the_tip) in [
        (
            "the bulk sync held only a binding from before the first block",
            ["early_binding", "first_amount_beside_an_unnamed_cell"],
            None,
            cooc(2),
        ),
        (
            "the bulk sync wrote the row without a binding",
            ["first_amount", "first_amount_beside_an_unnamed_cell"],
            Some((1, None, None, None, None)),
            cooc(1),
        ),
    ] {
        let chain = metadata_chain(&transactions);
        let (taken_over, all_live) =
            bulk_then_live_against_all_live_of(&chain, 1, 2, &extension_xudt_type(), |store| {
                assert_eq!(
                    extension_token_metadata(store),
                    after_the_bulk_sync,
                    "{shape}: the row the bulk sync left"
                );
            })
            .await;
        let FixtureStores {
            domain: whole,
            _append: append,
            _dirs,
        } = open_fixture_stores();
        ckbadger_indexer::sync::bulk_build_into_stores_for_test(&whole, &append, &chain[..=2])
            .unwrap_or_else(|e| panic!("{shape}: bulk build of the whole chain: {e:#}"));
        let token_rows = |store: &CkbadgerStore| -> Dump {
            dump_domain(store)
                .into_iter()
                .filter(|((cf, _), _)| *cf == ckbadger_store::CF_TOKENS)
                .collect()
        };
        for (path, store) in [
            ("bulk to block 1, then live", &taken_over.domain),
            ("live from genesis", &all_live.domain),
        ] {
            compare_dumps(
                &token_rows(store),
                &token_rows(&whole),
                &format!("{shape}: `tokens`, {path} vs a bulk sync of the whole chain"),
            )
            .unwrap_or_else(|report| panic!("{report}"));
        }
        assert_eq!(extension_token_metadata(&whole), at_the_tip, "{shape}");
    }
}

/// Round 2, T4.3: rollbacks around a binding. Each chain is synced to its
/// tip (a block a batch, and the chain in one batch), rolled back one block
/// and replayed: rolled back, the domain store is byte-equal to one that
/// never had the block; replayed, it is the store before the rollback. The
/// row is stated at the three points.
/// - a block that holds a binding and nothing else of the token (block 2:
///   the Unique Cell the token's extension names and a cell of it too short
///   for an amount; the token's row is from block 1): the row loses the
///   name and has it again;
/// - a token's first block that follows an earlier binding (block 1 binds,
///   block 2 holds the first amount): the row, which has no metadata since
///   the binding is before its first block, goes with its block and comes
///   back the same: the rollback needs no memory of the earlier binding;
/// - the same, the first block holding a co-occurrence too.
#[tokio::test]
async fn a_rollback_around_a_binding_leaves_the_store_of_a_chain_that_never_had_the_block() {
    use ckbadger_store::types::OnchainInfoBinding::{IssuanceCooccurrence, XudtExtension};
    let named = |first_block: i64, name: &str, symbol: &str, decimals, binding| {
        Some((
            first_block,
            Some(name.to_string()),
            Some(symbol.to_string()),
            Some(decimals),
            Some(binding),
        ))
    };
    for (shape, transactions, at_the_fork, at_the_tip) in [
        (
            "the block of a binding and nothing else of the token",
            ["first_amount", "binding_alone"],
            Some((1, None, None, None, None)),
            named(1, "Late Name", "LTE", 8, XudtExtension),
        ),
        (
            "the token's first block, after an earlier binding",
            ["early_binding", "first_amount"],
            None,
            Some((2, None, None, None, None)),
        ),
        (
            "the token's first block with a co-occurrence, after an earlier binding",
            ["early_binding", "first_amount_beside_an_unnamed_cell"],
            None,
            named(2, "Cooc Name", "COOC", 6, IssuanceCooccurrence),
        ),
    ] {
        let chain = metadata_chain(&transactions);
        for (cut, plan) in [
            ("a block a batch", single_block_plan(chain.len())),
            ("one batch", chunked_plan(chain.len(), chain.len())),
        ] {
            let what = format!("{shape} ({cut})");
            let rolled = open_stores();
            sync_prefix(&rolled, &chain, &plan, 0, 2).await;
            let at_tip = dump_domain(&rolled.domain);
            assert_eq!(
                extension_token_metadata(&rolled.domain),
                at_the_tip,
                "{what}: the row at the tip"
            );
            reorg_to(&rolled.indexer, 1)
                .await
                .unwrap_or_else(|e| panic!("{what}: rollback 2 -> 1: {e:#}"));
            assert_eq!(
                extension_token_metadata(&rolled.domain),
                at_the_fork,
                "{what}: the row after the rollback"
            );
            let reference = open_stores();
            sync_prefix(&reference, &chain, &plan, 0, 1).await;
            compare_dumps(
                &dump_domain(&rolled.domain),
                &dump_domain(&reference.domain),
                &format!("{what}: rollback 2 -> 1"),
            )
            .unwrap_or_else(|report| panic!("{report}"));
            sync_prefix(&rolled, &chain, &plan, 2, 2).await;
            compare_dumps(
                &dump_domain(&rolled.domain),
                &at_tip,
                &format!("{what}: replay of block 2"),
            )
            .unwrap_or_else(|report| panic!("{report}"));
        }
    }
}

// ---------------------------------------------------------------------------
// Sums above u128 through a hand-over, and through the rollback of one block
// of a live batch (lane "token row and delta order", round 6, C1 and C2)
// ---------------------------------------------------------------------------

/// An sUDT whose OWNER is owner 1: its args are the hash of owner 1's lock.
/// Every transaction of [`wide_sums_chain`] has an input under that lock,
/// which is the script's owner mode: `simple_udt.c` returns success there
/// before it reads an amount, so a node serves such a transaction whatever
/// its token cells hold. Outside owner mode the script sums a transaction's
/// cells in u128 and fails on overflow.
fn owner_mode_sudt() -> Script {
    Script {
        code_hash: ckbadger_indexer::parser::udt::SUDT_CODE_HASH.to_string(),
        hash_type: "type".to_string(),
        args: format!(
            "0x{}",
            hex::encode(ckbadger_indexer::parser::ScriptParser::compute_script_hash(
                &lock(1)
            ))
        ),
    }
}

const TWO_MAX: &str = "680564733841876926926749214863536422910";
const FOUR_MAX: &str = "1361129467683753853853498429727072845820";
const SIX_MAX: &str = "2041694201525630780780247644590609268730";
const EIGHT_MAX: &str = "2722258935367507707706996859454145691640";

/// A chain whose holder balances and supply of one sUDT stay above u128
/// ([`owner_mode_sudt`]; every cell holds 200 CKB, above the 142 it
/// occupies; genesis funds owner 1, the token's owner):
/// - block 1: the owner mints four cells of `u128::MAX` to owner 2 (B):
///   B holds 4 × MAX;
/// - block 2: two of B's cells are burnt (B's two cells and the owner's
///   change are the inputs): B holds 2 × MAX, a burn of 2 × MAX;
/// - block 3: the owner mints two cells of `u128::MAX` to B and two to owner
///   3 (C): B holds 4 × MAX, C 2 × MAX, the supply is 6 × MAX.
fn wide_sums_chain() -> Vec<BlockResponseWithCycles> {
    let max = |owner: u8| typed(200, owner, owner_mode_sudt(), &amount(u128::MAX));
    let mut chain = ChainBuilder::new();
    chain.genesis(T0, vec![plain(10_000, 1)]);
    chain.push(
        T0 + 10 * MINUTE,
        vec![tx(
            0x7101,
            vec![input(tx_hash(0xc000), 0)],
            vec![max(2), max(2), max(2), max(2), plain(9_199, 1)],
            vec![],
        )],
    );
    chain.push(
        T0 + 20 * MINUTE,
        vec![tx(
            0x7201,
            vec![
                input(tx_hash(0x7101), 0),
                input(tx_hash(0x7101), 1),
                input(tx_hash(0x7101), 4),
            ],
            vec![plain(399, 2), plain(9_198, 1)],
            vec![],
        )],
    );
    chain.push(
        T0 + 30 * MINUTE,
        vec![tx(
            0x7301,
            vec![input(tx_hash(0x7201), 1)],
            vec![max(2), max(2), max(3), max(3), plain(8_397, 1)],
            vec![],
        )],
    );
    chain.blocks
}

/// A transfer row's block, from, to, amount in decimal, mint flag and burn
/// flag.
type WideTransferFacts = (i64, Option<Vec<u8>>, Vec<u8>, String, bool, bool);

/// A store's holders of [`owner_mode_sudt`], by lock hash, in decimal.
fn wide_holders(store: &CkbadgerStore) -> BTreeMap<Vec<u8>, String> {
    let type_hash = ckbadger_indexer::parser::ScriptParser::compute_script_hash(&owner_mode_sudt());
    store
        .list_token_holders(&type_hash, 10)
        .unwrap()
        .into_iter()
        .map(|(lock, balance)| (lock, balance.to_string()))
        .collect()
}

/// Round 6 (C1): the hand-over, in the order a re-synced store lives
/// through. The bulk sync writes [`wide_sums_chain`] to block 1: a holder
/// balance and a supply above u128 (B, 4 × MAX). The live path takes the
/// store over, burns two of the bulk-written cells in block 2 (it reads
/// their amounts from the bulk-written payloads and takes 2 × MAX from the
/// bulk-written holder row) and mints more to the same lock, and to another,
/// in block 3.
///
/// The taken-over store's rows of [`HANDOVER_CFS`] and every cell payload
/// equal, byte for byte, those of the same blocks synced live from genesis
/// AND those of a bulk sync of the whole chain. By named fields besides: the
/// holder rows, the supply, the transfer rows, the transfer counter, the
/// day's row and the hourly rows.
#[tokio::test]
async fn a_holder_balance_above_u128_the_bulk_sync_wrote_is_spent_and_added_to_by_the_live_path() {
    let chain = wide_sums_chain();
    let token = owner_mode_sudt();
    let type_hash = ckbadger_indexer::parser::ScriptParser::compute_script_hash(&token);
    let lock_hash =
        |owner: u8| ckbadger_indexer::parser::ScriptParser::compute_script_hash(&lock(owner));
    let supply = |store: &CkbadgerStore| {
        let (holders, supply) = store.aggregate_token_holder_stats(&type_hash).unwrap();
        (holders, supply.to_string())
    };
    let (taken_over, _live) = bulk_then_live_against_all_live_of(&chain, 1, 3, &token, |store| {
        assert_eq!(
            wide_holders(store),
            BTreeMap::from([(lock_hash(2), FOUR_MAX.to_string())]),
            "the bulk sync's holder row: B, four cells of u128::MAX"
        );
        assert_eq!(
            supply(store),
            (1, FOUR_MAX.to_string()),
            "the bulk sync's supply"
        );
    })
    .await;
    let store = taken_over.domain.as_ref();

    assert_eq!(
        wide_holders(store),
        BTreeMap::from([
            (lock_hash(2), FOUR_MAX.to_string()),
            (lock_hash(3), TWO_MAX.to_string()),
        ]),
        "B: 4 × MAX less the 2 × MAX burnt, and 2 × MAX more; C: 2 × MAX"
    );
    assert_eq!(supply(store), (2, SIX_MAX.to_string()));
    // (block, from, to, amount, mint, burn), oldest first
    let mut transfers: Vec<WideTransferFacts> = store
        .list_token_transfers(&type_hash, 20, None)
        .unwrap()
        .into_iter()
        .map(|(block, _, record)| {
            (
                block,
                record.from_lock_hash,
                record.to_lock_hash,
                record.amount.to_string(),
                record.is_mint,
                record.is_burn,
            )
        })
        .collect();
    transfers.sort();
    let mut stated = vec![
        (1, None, lock_hash(2), FOUR_MAX.to_string(), true, false),
        (
            2,
            Some(lock_hash(2)),
            Vec::new(),
            TWO_MAX.to_string(),
            false,
            true,
        ),
        (3, None, lock_hash(2), TWO_MAX.to_string(), true, false),
        (3, None, lock_hash(3), TWO_MAX.to_string(), true, false),
    ];
    stated.sort();
    assert_eq!(
        transfers, stated,
        "the bulk-written mint, the live burn of bulk-written cells, the live mints"
    );
    assert_eq!(
        store
            .get_token(&type_hash)
            .unwrap()
            .unwrap()
            .transfers_count,
        4,
        "the transfer counter"
    );
    let days: Vec<_> = store
        .list_token_daily_deltas(&type_hash)
        .unwrap()
        .into_iter()
        .map(|(_, day)| {
            (
                day.minted.to_string(),
                day.burned.to_string(),
                day.mint_count,
                day.burn_count,
                day.transfer_tx_count,
            )
        })
        .collect();
    assert_eq!(
        days,
        vec![(EIGHT_MAX.to_string(), TWO_MAX.to_string(), 3, 1, 3)],
        "the day's row: minted 4 + 2 + 2, burnt 2 (× MAX), three mints, one burn, three \
         transactions with a transfer"
    );
    assert_eq!(
        store
            .get_token_24h_transfers(&type_hash, (T0 + 30 * MINUTE) as i64)
            .unwrap(),
        4,
        "the hourly rows: a count for every transfer row"
    );
    assert_eq!(
        payload_amount(&taken_over._append, tx_hash(0x7101), 0),
        Some(u128::MAX),
        "a bulk-written cell's own amount stays the chain's u128"
    );

    // … and a bulk sync of the whole chain
    let whole = open_fixture_stores();
    ckbadger_indexer::sync::bulk_build_node_blocks_into_stores_for_test(
        &whole.domain,
        &whole._append,
        &chain[..=3],
    )
    .unwrap_or_else(|e| panic!("bulk build of the whole chain: {e:#}"));
    let rows = |store: &CkbadgerStore| -> Dump {
        dump_domain(store)
            .into_iter()
            .filter(|((cf, _), _)| HANDOVER_CFS.contains(cf))
            .collect()
    };
    compare_dumps(
        &rows(store),
        &rows(&whole.domain),
        "bulk to 1 then live to 3 vs a bulk sync of the whole chain",
    )
    .unwrap_or_else(|report| panic!("{report}"));
    assert_eq!(
        cell_payloads(&taken_over._append),
        cell_payloads(&whole._append),
        "CF_CELLS, byte for byte, against the bulk sync of the whole chain"
    );
}

/// Round 6 (C2): one block of a live batch rolled back. Blocks 1 to 3 of
/// [`wide_sums_chain`] are ONE live batch; its holder rows hold sums above
/// u128 after every block (B: 4, 2, 4 × MAX; C: 2 × MAX from block 3). The
/// LAST block alone is rolled back, through the live reorg entry: the domain
/// store then equals, byte for byte, a store that never had the block (the
/// same batch cut at block 2), so B's row is back at 2 × MAX from the
/// journal's previous value, and C's is gone with both of its
/// balance-ordered index rows; replaying block 3 gives the store before the
/// rollback, byte for byte ([`rollback_property`]).
#[tokio::test]
async fn the_last_block_of_a_live_batch_of_sums_above_u128_rolls_back_and_replays_byte_equal() {
    let chain = wide_sums_chain();
    // Batches 0 and 1-3: the fork at 2 lands inside the second.
    let plan: Vec<RangeInclusive<usize>> = vec![0..=0, 1..=3];
    let lock_hash =
        |owner: u8| ckbadger_indexer::parser::ScriptParser::compute_script_hash(&lock(owner));

    // what the batch holds at its last block, and at the one before
    let at_tip = open_stores();
    sync_prefix(&at_tip, &chain, &plan, 0, 3).await;
    assert_eq!(
        wide_holders(&at_tip.domain),
        BTreeMap::from([
            (lock_hash(2), FOUR_MAX.to_string()),
            (lock_hash(3), TWO_MAX.to_string()),
        ]),
        "the batch's holders at block 3"
    );
    reorg_to(&at_tip.indexer, 2)
        .await
        .unwrap_or_else(|e| panic!("rollback 3 -> 2: {e:#}"));
    assert_eq!(
        wide_holders(&at_tip.domain),
        BTreeMap::from([(lock_hash(2), TWO_MAX.to_string())]),
        "block 3 rolled back: B's row is the journal's previous value, above u128; C's is gone"
    );

    assert_rollback_property(&chain, &plan, 3, 2).await;
}

#[tokio::test]
async fn plain_transfers_fork_inside_a_multi_block_batch_roll_back_byte_equal() {
    let chain = transfer_chain(14);
    let plan = chunked_plan(chain.len(), 5);
    // Batches 0-4, 5-9, 10-13; fork at 7 lands inside the second batch.
    assert_rollback_property(&chain, &plan, 13, 7).await;
}

// ---------------------------------------------------------------------------
// B-5c · a restart changes no data; bulk and live write the same rollups
// ---------------------------------------------------------------------------

/// The script-reference CFs: the reference usage rows, the reference →
/// binary mapping, the version and family rollups and their two indexes.
const SCRIPT_REFERENCE_CFS: &[&str] = &[
    ckbadger_store::store::CF_SCRIPT_REFERENCE_INFO,
    ckbadger_store::store::CF_SCRIPT_REFERENCE_TO_VERSION,
    ckbadger_store::store::CF_SCRIPT_VERSIONS,
    ckbadger_store::store::CF_SCRIPT_VERSIONS_BY_FAMILY,
    ckbadger_store::store::CF_SCRIPT_VERSIONS_BY_LABEL,
    ckbadger_store::store::CF_SCRIPT_FAMILIES,
];

fn script_reference_rows(dump: &Dump) -> Dump {
    dump.iter()
        .filter(|((cf, _), _)| SCRIPT_REFERENCE_CFS.contains(cf))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// Sync `chain` along `plan` restarting the indexer (the startup label import
/// and a new `Indexer` through the production startup steps,
/// `live_test_support::restart`) after each block of `restart_after`; the
/// domain store must be byte-equal to one that synced the chain in one run
/// (one label import before its first batch) with the same batch boundaries.
/// A restart is not a computation point: chain progression is.
async fn restart_property(
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    restart_after: &[usize],
) -> Result<(), String> {
    let tip = chain.len() - 1;
    let one_run = open_stores();
    startup_label_import(&one_run.domain, NETWORK).map_err(|e| format!("{e:#}"))?;
    sync_prefix(&one_run, chain, plan, 0, tip).await;

    let mut restarted = open_stores();
    startup_label_import(&restarted.domain, NETWORK).map_err(|e| format!("{e:#}"))?;
    let mut from = 0;
    for &at in restart_after {
        sync_prefix(&restarted, chain, plan, from, at).await;
        restarted.indexer = restart(restarted.domain.clone(), restarted._append.clone(), NETWORK)
            .map_err(|e| format!("restart after block {at}: {e:#}"))?;
        from = at + 1;
    }
    sync_prefix(&restarted, chain, plan, from, tip).await;

    let expected = dump_domain(&one_run.domain);
    let actual = dump_domain(&restarted.domain);
    compare_dumps(
        &script_reference_rows(&actual),
        &script_reference_rows(&expected),
        &format!("script-reference CFs after restarts at {restart_after:?}"),
    )?;
    compare_dumps(
        &actual,
        &expected,
        &format!("domain store after restarts at {restart_after:?}"),
    )
}

#[tokio::test]
async fn protocol_chain_restarts_change_no_row() {
    let chain = protocol_chain(0);
    let plan = single_block_plan(chain.len());
    restart_property(&chain, &plan, &[0, 3, 7, 11, 15])
        .await
        .unwrap_or_else(|report| panic!("{report}"));
}

#[tokio::test]
async fn protocol_chain_restart_inside_multi_block_batches_changes_no_row() {
    let chain = protocol_chain(0);
    let mut plan: Vec<RangeInclusive<usize>> = single_block_plan(1);
    plan.extend(
        chunked_plan(16, 4)
            .into_iter()
            .map(|r| r.start() + 1..=r.end() + 1),
    );
    restart_property(&chain, &plan, &[4, 10])
        .await
        .unwrap_or_else(|report| panic!("{report}"));
}

/// Bulk finalize and the live per-block rollup classify every script
/// reference with the one routine and build the rollup with the one builder,
/// so a bulk-built store and a live-built store hold the same rows in the
/// script-reference CFs (here: the protocol chain, whose Spore, cluster and
/// xUDT references are data-hash references).
#[tokio::test]
async fn bulk_finalize_and_live_sync_write_the_same_script_reference_rows() {
    let chain = protocol_chain(0);
    let bulk = ckbadger_indexer::sync::materialize_bulk_artifacts_for_test(&chain)
        .unwrap_or_else(|e| panic!("bulk materialization: {e:#}"));
    let bulk_rows: Dump = bulk
        .script_binding_rows
        .iter()
        .map(|((cf, key), value)| ((*cf, key.clone()), value.clone()))
        .collect();
    // The fixture has no labels, so no family rows; the label-seeded parity
    // test in sync/batch.rs (five deployment cases) covers the family CFs.
    for cf in [
        ckbadger_store::store::CF_SCRIPT_REFERENCE_INFO,
        ckbadger_store::store::CF_SCRIPT_REFERENCE_TO_VERSION,
        ckbadger_store::store::CF_SCRIPT_VERSIONS,
    ] {
        assert!(
            bulk_rows.keys().any(|(row_cf, _)| *row_cf == cf),
            "{cf}: the bulk snapshot does not carry this CF, or the fixture does not exercise it"
        );
    }

    let live = open_stores();
    let tip = chain.len() - 1;
    sync_prefix(&live, &chain, &chunked_plan(chain.len(), 4), 0, tip).await;
    let live_rows = script_reference_rows(&dump_domain(&live.domain));

    let data_hash_mappings = bulk_rows
        .keys()
        .filter(|(cf, key)| {
            *cf == ckbadger_store::store::CF_SCRIPT_REFERENCE_TO_VERSION && key[0] != 1
        })
        .count();
    assert!(
        data_hash_mappings > 0,
        "the fixture must exercise data-hash reference mappings"
    );
    compare_dumps(
        &live_rows,
        &bulk_rows,
        "live script-reference rows vs bulk finalize",
    )
    .unwrap_or_else(|report| panic!("{report}"));
}

// ---------------------------------------------------------------------------
// B-5c · the lazy cycles record lives at its transaction's canonical slot
// ---------------------------------------------------------------------------

/// Persist a lazy cycles record (here a replay failure) for every
/// non-cellbase transaction of `blocks`, the way the cycles worker does after
/// the block committed: outside any batch.
fn persist_cycles_records(store: &CkbadgerStore, blocks: RangeInclusive<usize>) {
    for block in blocks {
        let block = block as i64;
        for (index, entry) in store.list_block_txs(block).unwrap() {
            if entry.is_cellbase {
                continue;
            }
            persist_replay_failure(store, block, index, &entry.tx_hash);
        }
    }
}

fn persist_replay_failure(store: &CkbadgerStore, block: i64, index: i32, tx_hash: &[u8; 32]) {
    let header = store.get_block_header(block).unwrap().unwrap();
    let block_hash: [u8; 32] = header.hash.as_slice().try_into().unwrap();
    store
        .persist_tx_cycles(
            block,
            index,
            tx_hash,
            ckbadger_store::TxCyclesWrite::ReplayFailed {
                block_hash,
                failure: ckbadger_common::cycles::ReplayFailure::NoScriptGroups,
            },
        )
        .unwrap_or_else(|e| panic!("persist cycles at block {block} tx {index}: {e:#}"));
}

/// The cycles worker writes a transaction's lazy cycles record after its
/// block committed, outside every block's journal; the record is keyed by the
/// transaction's canonical slot, so it goes with its block when the block is
/// rolled back, and the records of the blocks kept stay.
#[tokio::test]
async fn lazy_cycles_records_of_rolled_back_blocks_go_with_their_blocks() {
    let chain = protocol_chain(0);
    let plan = single_block_plan(chain.len());
    let (tip, fork) = (16, 10);

    let forward = open_stores();
    sync_prefix(&forward, &chain, &plan, 0, fork).await;
    persist_cycles_records(&forward.domain, 1..=fork);

    let rolled = open_stores();
    sync_prefix(&rolled, &chain, &plan, 0, tip).await;
    persist_cycles_records(&rolled.domain, 1..=tip);
    let records_above_fork = (fork + 1..=tip)
        .flat_map(|block| rolled.domain.list_block_txs(block as i64).unwrap())
        .filter(|(_, entry)| !entry.is_cellbase)
        .count();
    assert!(
        records_above_fork > 0,
        "the fixture must have non-cellbase transactions above the fork"
    );

    reorg_to(&rolled.indexer, fork as i64).await.unwrap();
    compare_dumps(
        &dump_domain(&rolled.domain),
        &dump_domain(&forward.domain),
        &format!("rolled back {tip} -> {fork} with lazy cycles records"),
    )
    .unwrap_or_else(|report| panic!("{report}"));
}

/// Cycles computed for a transaction of a block that is then orphaned; the
/// competing block re-includes the transaction. Read through the API's reader
/// (`get_tx_group_cycles_record`), the transaction has no record (the
/// orphaned block's went with it); computed again, it reads back exactly.
#[tokio::test]
async fn a_transaction_re_included_after_a_reorg_has_no_cycles_record_until_recomputed() {
    let chain = transfer_chain(8);
    let plan = single_block_plan(chain.len());
    let stores = open_stores();
    sync_prefix(&stores, &chain, &plan, 0, 7).await;

    let orphaned = 7i64;
    let (index, entry) = stores
        .domain
        .list_block_txs(orphaned)
        .unwrap()
        .into_iter()
        .find(|(_, entry)| !entry.is_cellbase)
        .expect("block 7 has a non-cellbase transaction");
    persist_replay_failure(&stores.domain, orphaned, index, &entry.tx_hash);
    assert!(stores
        .domain
        .get_tx_group_cycles_record(&entry.tx_hash)
        .unwrap()
        .is_some());

    reorg_to(&stores.indexer, orphaned - 1).await.unwrap();
    // The competing block at 7: same parent, same transactions, another hash.
    let mut competing = chain[7].clone();
    let mut hash = block_hash(7);
    hash[31] ^= 0xff;
    competing.block.header.hash = hex32(hash);
    write_live_batch(&stores.indexer, vec![competing])
        .await
        .unwrap_or_else(|e| panic!("competing block 7: {e:#}"));
    let (re_included_block, re_included_index, _) = stores
        .domain
        .get_tx_by_hash(&entry.tx_hash)
        .unwrap()
        .expect("the transaction is canonical again");
    assert_eq!((re_included_block, re_included_index), (orphaned, index));

    assert_eq!(
        stores
            .domain
            .get_tx_group_cycles_record(&entry.tx_hash)
            .unwrap_or_else(|e| panic!("reading the re-included transaction's cycles: {e:#}")),
        None,
        "the orphaned block's record must not survive the reorg"
    );
    persist_replay_failure(&stores.domain, orphaned, index, &entry.tx_hash);
    match stores
        .domain
        .get_tx_group_cycles_record(&entry.tx_hash)
        .unwrap()
    {
        Some(ckbadger_common::cycles_task::TxGroupCyclesRecord::Failed {
            block_hash,
            failure,
        }) => {
            assert_eq!(block_hash, hash, "recomputed against the competing block");
            assert_eq!(
                failure,
                ckbadger_common::cycles::ReplayFailure::NoScriptGroups
            );
        }
        other => panic!("recomputed record: {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// B-5c · the sync status's runtime part is not rolled back
// ---------------------------------------------------------------------------

/// The runtime part of the sync status (run start, last sync time, rate,
/// deep-fork state) belongs to the running process and is written outside
/// the journal: a rollback across a restart keeps what the restarted run
/// wrote, where the journal used to restore the previous run's fields with
/// the chain part. The chain part is the fork point's.
#[tokio::test]
async fn a_rollback_across_a_restart_keeps_the_running_processes_runtime_status() {
    let chain = transfer_chain(12);
    let plan = single_block_plan(chain.len());
    let mut stores = open_stores();
    sync_prefix(&stores, &chain, &plan, 0, 8).await;
    stores.indexer = restart(stores.domain.clone(), stores._append.clone(), NETWORK)
        .unwrap_or_else(|e| panic!("restart: {e:#}"));
    let restarted = stores.domain.get_sync_runtime().unwrap();
    assert_eq!(
        restarted.sync_started_block, 8,
        "the restarted run starts at 8"
    );
    sync_prefix(&stores, &chain, &plan, 9, 11).await;

    reorg_to(&stores.indexer, 7).await.unwrap();

    let runtime = stores.domain.get_sync_runtime().unwrap();
    assert_eq!(
        runtime.sync_started_block, 8,
        "the rollback must not restore the previous run's start block"
    );
    assert_eq!(runtime.sync_started_at, restarted.sync_started_at);
    let status = stores.domain.get_sync_status().unwrap();
    assert_eq!(status.tip_block_number, 7);
    assert_eq!(
        status.tip_block_hash,
        stores.domain.get_block_header(7).unwrap().unwrap().hash
    );
}

// ---------------------------------------------------------------------------
// B-5c · the edge-case chain: an epoch boundary, an uncle, a raw timestamp
// earlier than the parent's across a UTC+8 day boundary, a `.cell` sub-name
// ---------------------------------------------------------------------------

/// Epoch length of the edge-case chain: blocks 0..=5 are epoch 0, 6..=11
/// epoch 1, 12..=14 epoch 2.
const EDGE_EPOCH_LENGTH: u64 = 6;
/// The first block of epoch 1 (epoch index 0).
const EDGE_EPOCH_BOUNDARY: usize = 6;
/// The block that includes one uncle (a sibling of block 7).
const EDGE_UNCLE_BLOCK: usize = 8;
/// The first block of the next UTC+8 day (00:05) ...
const EDGE_NEXT_DAY: usize = 9;
/// ... and its child, whose raw timestamp (23:58) is earlier than its
/// parent's and on the previous UTC+8 day; its chain time is its parent's.
const EDGE_BACKWARD_BLOCK: usize = 10;
/// The parent `.cell` name's block and its sub-name's.
const EDGE_PARENT_NAME_BLOCK: usize = 3;
const EDGE_SUB_NAME_BLOCK: usize = 13;
const EDGE_TIP: usize = 14;
const EDGE_PARENT_LABEL: &str = "edge";
const EDGE_SUB_LABEL: &str = "sub.edge";
/// 2026-09-22 22:35 UTC+8: block n is at 22:35 + 10n minutes, so block 8 is
/// at 23:55 and block 9 at 00:05 of the next UTC+8 day.
const T_EDGE: u64 = T_EVENING - 25 * MINUTE;

/// The CKB epoch field of block `number`: number | index << 24 | length << 40.
fn edge_epoch(number: u64) -> String {
    let epoch = (EDGE_EPOCH_LENGTH << 40)
        | ((number % EDGE_EPOCH_LENGTH) << 24)
        | (number / EDGE_EPOCH_LENGTH);
    format!("0x{epoch:x}")
}

/// Plain transfers (as in `transfer_chain`: every block moves one owner's
/// cell to the next owner) over epochs of six blocks, with the four edge
/// cases inside the chain:
/// - an epoch boundary at 6 (and the next at 12);
/// - one uncle in block 8;
/// - block 10's raw timestamp is 7 minutes before block 9's and on the
///   previous UTC+8 day (block 9 opens the next day);
/// - the `.cell` name `edge` minted at 3 and its sub-name `sub.edge` at 13,
///   which writes the parent → child `identity_by_collection` row.
fn edge_case_chain() -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EDGE + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    // Outputs 0..=7 fund owners 1..=8; outputs 8 and 9 the two names.
    let mut genesis: Vec<(CellOutput, String)> =
        (1..=8u8).map(|owner| plain(10_000, owner)).collect();
    genesis.push(plain(FUND, 0x40));
    genesis.push(plain(FUND, 0x41));
    chain.genesis(t(0), genesis);
    let mut cells: Vec<([u8; 32], u32, u64)> = (0..8)
        .map(|i| (tx_hash(0xc000), i as u32, 10_000))
        .collect();
    for n in 1..=EDGE_TIP as u64 {
        let from = (n as usize) % 8;
        let to = (from + 1) % 8;
        let (prev_tx, prev_index, capacity) = cells[from];
        let tag = 0x100 + n as u16;
        let moved = capacity - 1;
        let mut txs = vec![tx(
            tag,
            vec![input(prev_tx, prev_index)],
            vec![
                plain(moved / 2, to as u8 + 1),
                plain(moved - moved / 2, from as u8 + 1),
            ],
            vec![],
        )];
        cells[from] = (tx_hash(tag), 1, moved - moved / 2);
        let name = match n as usize {
            EDGE_PARENT_NAME_BLOCK => Some((0x3001, 8, EDGE_PARENT_LABEL, [0x0a; 20], 0x40)),
            EDGE_SUB_NAME_BLOCK => Some((0x3002, 9, EDGE_SUB_LABEL, [0x0b; 20], 0x41)),
            _ => None,
        };
        if let Some((tag, funding_index, label, owner, change_owner)) = name {
            txs.push(tx(
                tag,
                vec![funding(funding_index)],
                vec![
                    dotcell_name(300, label, owner),
                    plain(FUND - 301, change_owner),
                ],
                vec![witness_with_records(&[0, 0]), "0x".to_string()],
            ));
        }
        let timestamp = if n as usize == EDGE_BACKWARD_BLOCK {
            t(EDGE_NEXT_DAY as u64) - 7 * MINUTE
        } else {
            t(n)
        };
        chain.push(timestamp, txs);
    }
    for (number, block) in chain.blocks.iter_mut().enumerate() {
        block.block.header.epoch = edge_epoch(number as u64);
    }
    // The uncle: a block 7 that lost to the canonical one.
    let sibling = EDGE_UNCLE_BLOCK as u64 - 1;
    let mut uncle = header(sibling, t(sibling) + MINUTE);
    uncle.epoch = edge_epoch(sibling);
    let mut uncle_hash = block_hash(sibling);
    uncle_hash[31] ^= 0xff;
    uncle.hash = hex32(uncle_hash);
    chain.blocks[EDGE_UNCLE_BLOCK]
        .block
        .uncles
        .push(UncleBlockView {
            header: uncle,
            proposals: vec![],
        });
    chain.blocks
}

/// The `identity_by_collection` row listing `sub.edge` under `edge`.
fn edge_sub_name_row() -> Vec<u8> {
    keys::encode_identity_by_collection_key(
        &DotCellParser::derive_id(EDGE_PARENT_LABEL),
        &DotCellParser::derive_id(EDGE_SUB_LABEL),
    )
}

fn has_edge_sub_name_row(store: &CkbadgerStore) -> bool {
    store
        .get_cf(
            store.cf(ckbadger_store::store::CF_IDENTITY_BY_COLLECTION),
            &edge_sub_name_row(),
        )
        .unwrap()
        .is_some()
}

/// The fork points: just below and just above each edge case.
const EDGE_FORKS: &[usize] = &[
    EDGE_EPOCH_BOUNDARY - 1,
    EDGE_EPOCH_BOUNDARY,
    EDGE_UNCLE_BLOCK - 1,
    EDGE_UNCLE_BLOCK,
    EDGE_BACKWARD_BLOCK - 1,
    EDGE_BACKWARD_BLOCK,
    EDGE_SUB_NAME_BLOCK - 1,
    EDGE_SUB_NAME_BLOCK,
];

/// Batches 0, 1-4, 5-8, 9-12, 13-14: the epoch boundary and the uncle block
/// are inside a batch (the boundary's previous epoch start comes from the
/// batch), the backward block's parent is in its batch (the running maximum
/// inside the batch), the sub-name opens a batch; every fork but 12 lands
/// inside a batch.
fn edge_multi_block_plan() -> Vec<RangeInclusive<usize>> {
    vec![0..=0, 1..=4, 5..=8, 9..=12, 13..=14]
}

/// Each edge case is really in the store the chain builds: two complete
/// epochs and the open third, one uncle at block 8, the backward block's
/// chain time held at its parent's across the day boundary, and the parent →
/// child row of the sub-name, gone again after a rollback below its block.
#[tokio::test]
async fn edge_case_chain_exercises_each_edge_case() {
    let chain = edge_case_chain();
    assert_eq!(chain.len(), EDGE_TIP + 1);
    let stores = open_stores();
    sync_prefix(
        &stores,
        &chain,
        &single_block_plan(chain.len()),
        0,
        EDGE_TIP,
    )
    .await;
    let store = &stores.domain;
    let header_at = |block: usize| store.get_block_header(block as i64).unwrap().unwrap();

    // (a) The epoch boundary.
    let boundary = header_at(EDGE_EPOCH_BOUNDARY);
    assert_eq!((boundary.epoch_number, boundary.epoch_index), (1, 0));
    let before = header_at(EDGE_EPOCH_BOUNDARY - 1);
    assert_eq!((before.epoch_number, before.epoch_index), (0, 5));
    for (epoch, start_block, blocks, complete) in
        [(0, 0, 6, true), (1, 6, 6, true), (2, 12, 3, false)]
    {
        let stats = store
            .get_epoch_stats(epoch)
            .unwrap()
            .unwrap_or_else(|| panic!("epoch {epoch} has no stats row at the tip"));
        assert_eq!(
            (stats.start_block, stats.blocks_count, stats.length),
            (start_block, blocks, EDGE_EPOCH_LENGTH as i32),
            "epoch {epoch}"
        );
        assert_eq!(stats.end_timestamp.is_some(), complete, "epoch {epoch}");
    }

    // (b) The uncle.
    assert_eq!(header_at(EDGE_UNCLE_BLOCK).uncles_count, 1);
    assert_eq!(header_at(EDGE_UNCLE_BLOCK - 1).uncles_count, 0);

    // (c) The raw timestamp earlier than the parent's, across the day.
    let parent = header_at(EDGE_NEXT_DAY);
    let backward = header_at(EDGE_BACKWARD_BLOCK);
    assert!(backward.timestamp < parent.timestamp);
    assert_eq!(parent.chain_time_ms, parent.timestamp);
    assert_eq!(backward.chain_time_ms, parent.chain_time_ms);
    let day = |ms: i64| ckbadger_common::stats_bucket::stats_day(ms).unwrap();
    assert_eq!(
        day(header_at(EDGE_NEXT_DAY - 1).chain_time_ms).succ_opt(),
        Some(day(parent.chain_time_ms)),
        "block {EDGE_NEXT_DAY} opens the next UTC+8 day"
    );
    assert_eq!(
        day(backward.timestamp).succ_opt(),
        Some(day(backward.chain_time_ms)),
        "the backward block's raw time is on the previous UTC+8 day"
    );

    // (d) The sub-name's parent → child row, gone below its block.
    assert!(store
        .get_identity(
            ckbadger_store::types::IdentityStandard::DotCell,
            &DotCellParser::derive_id(EDGE_PARENT_LABEL),
        )
        .unwrap()
        .is_some());
    assert!(
        has_edge_sub_name_row(store),
        "no parent → child row at the tip"
    );
    reorg_to(&stores.indexer, EDGE_SUB_NAME_BLOCK as i64 - 1)
        .await
        .unwrap();
    assert!(
        !has_edge_sub_name_row(store),
        "the parent → child row survives a rollback below the sub-name's block"
    );
    assert!(store
        .get_identity(
            ckbadger_store::types::IdentityStandard::DotCell,
            &DotCellParser::derive_id(EDGE_PARENT_LABEL),
        )
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn edge_case_chain_single_block_batches_roll_back_byte_equal() {
    let chain = edge_case_chain();
    let plan = single_block_plan(chain.len());
    assert_rollback_properties(&chain, &plan, EDGE_TIP, EDGE_FORKS).await;
}

#[tokio::test]
async fn edge_case_chain_forks_inside_multi_block_batches_roll_back_byte_equal() {
    let chain = edge_case_chain();
    assert_rollback_properties(&chain, &edge_multi_block_plan(), EDGE_TIP, EDGE_FORKS).await;
}

#[tokio::test]
async fn journal_restores_covered_cfs_of_the_edge_case_chain() {
    let chain = edge_case_chain();
    assert_journal_properties(
        &chain,
        &single_block_plan(chain.len()),
        EDGE_TIP,
        EDGE_FORKS,
    )
    .await;
    assert_journal_properties(&chain, &edge_multi_block_plan(), EDGE_TIP, EDGE_FORKS).await;
}

// ---------------------------------------------------------------------------
// B-5c · a reset derived aggregate derives again to the fork's rows
// ---------------------------------------------------------------------------

/// The rows of the three derived aggregates' CFs.
fn aggregate_rows(dump: &Dump) -> Dump {
    let cfs: Vec<&str> = ckbadger_indexer::derive::registry()
        .iter()
        .map(|aggregate| aggregate.id().cf_name)
        .collect();
    dump.iter()
        .filter(|((cf, _), _)| cfs.contains(cf))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// Derive every aggregate to completion (`derive_to_completion`, the
/// scheduler's own loop); every derivation must end `Complete`.
fn derive_complete(
    store: &CkbadgerStore,
    context: &str,
) -> Result<Vec<(&'static str, DeriveState)>, String> {
    let states = ckbadger_indexer::derive::derive_to_completion(store)
        .map_err(|e| format!("{context}: derive to completion: {e:#}"))?;
    if let Some((name, state)) = states
        .iter()
        .find(|(_, state)| !matches!(state, DeriveState::Complete { .. }))
    {
        return Err(format!(
            "{context}: {name} is not Complete after derivation: {state:?}"
        ));
    }
    Ok(states)
}

/// A rollback that resets the derived aggregates leaves them to the
/// scheduler. Derived again on the rolled-back store, the three aggregates'
/// rows must be byte-equal to a derivation on a store that synced only to the
/// fork (with the same batch boundaries, never derived before), and every
/// derivation must be `Complete` on both, at the fork, over the same rows.
/// Returns the aggregate CFs that hold rows at the fork.
async fn rederive_after_reset_property(
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    tip: usize,
    fork: usize,
    derive: Derive,
) -> Result<Vec<&'static str>, String> {
    let context = format!("re-derived after rollback {tip} -> {fork}");
    let rolled = open_stores();
    sync_with_derive(&rolled, chain, plan, tip, Some(derive)).await;
    reorg_to(&rolled.indexer, fork as i64)
        .await
        .map_err(|e| format!("rollback {tip} -> {fork}: {e:#}"))?;
    assert_aggregates_reset(&rolled.domain).map_err(|e| format!("{context}: {e}"))?;

    let reference = open_stores();
    sync_prefix(&reference, chain, plan, 0, fork).await;

    let rolled_states = derive_complete(&rolled.domain, &context)?;
    let reference_states = derive_complete(&reference.domain, "reference")?;
    for (name, state) in &rolled_states {
        if !matches!(
            state,
            DeriveState::Complete { derived_from_tip, completed_at_tip, .. }
                if *derived_from_tip == fork as i64 && *completed_at_tip == fork as i64
        ) {
            return Err(format!(
                "{context}: {name} is not complete at the fork: {state:?}"
            ));
        }
    }
    if rolled_states != reference_states {
        return Err(format!(
            "{context}: derive states differ from the reference's:\n  rolled    {rolled_states:?}\n  reference {reference_states:?}"
        ));
    }

    let rolled_rows = aggregate_rows(&dump_domain(&rolled.domain));
    if rolled_rows.is_empty() {
        return Err(format!(
            "{context}: no derived aggregate holds a row at the fork; the case exercises nothing"
        ));
    }
    compare_dumps(
        &rolled_rows,
        &aggregate_rows(&dump_domain(&reference.domain)),
        &context,
    )?;
    Ok(ckbadger_indexer::derive::registry()
        .iter()
        .map(|aggregate| aggregate.id().cf_name)
        .filter(|cf| rolled_rows.keys().any(|(row_cf, _)| row_cf == cf))
        .collect())
}

async fn assert_rederive_after_reset(
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    tip: usize,
    forks: &[usize],
    derive: Derive,
) {
    let mut failures = Vec::new();
    let mut exercised: Vec<&'static str> = Vec::new();
    for &fork in forks {
        match rederive_after_reset_property(chain, plan, tip, fork, derive).await {
            Ok(cfs) => exercised.extend(cfs),
            Err(report) => failures.push(report),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
    for aggregate in ckbadger_indexer::derive::registry() {
        let cf = aggregate.id().cf_name;
        assert!(
            exercised.contains(&cf),
            "{cf} holds no row at any fork of {forks:?}; the case does not exercise it"
        );
    }
}

/// Completed at 9: a rollback below 9 resets the aggregates (the
/// `derived_aggregates_complete_above_the_target_are_reset` case and forks
/// just below the completion and near genesis), and deriving them again
/// gives the fork's rows.
#[tokio::test]
async fn derived_aggregates_reset_below_their_completion_derive_again_to_the_forks_rows() {
    let chain = protocol_chain(0);
    assert_rederive_after_reset(
        &chain,
        &chunked_plan(chain.len(), 3),
        16,
        &[8, 5, 2],
        Derive::CompleteAt(9),
    )
    .await;
    assert_rederive_after_reset(
        &chain,
        &single_block_plan(chain.len()),
        16,
        &[5],
        Derive::CompleteAt(9),
    )
    .await;
}

/// Running since 8: every rollback resets the aggregates (the
/// `derived_aggregates_running_are_reset` case, a fork at the block the
/// derivation started at and one below it), and deriving them again gives
/// the fork's rows.
#[tokio::test]
async fn derived_aggregates_reset_while_running_derive_again_to_the_forks_rows() {
    let chain = protocol_chain(0);
    assert_rederive_after_reset(
        &chain,
        &single_block_plan(chain.len()),
        16,
        &[12, 8, 5],
        Derive::RunningAt(8),
    )
    .await;
}

// ---------------------------------------------------------------------------
// B-5c · a crash around the rollback core
// ---------------------------------------------------------------------------

/// Stores synced along `plan` to `upto` by a run that imported the labels
/// before its first batch, as every start does (`entry.rs`).
async fn synced_with_labels(
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    upto: usize,
    derive: Option<Derive>,
) -> Stores {
    let stores = open_stores();
    startup_label_import(&stores.domain, NETWORK)
        .unwrap_or_else(|e| panic!("startup label import: {e:#}"));
    sync_with_derive(&stores, chain, plan, upto, derive).await;
    stores
}

/// The CFs of the rows in which two dumps differ.
fn differing_cfs(actual: &Dump, expected: &Dump) -> Vec<&'static str> {
    let mut cfs: Vec<&'static str> = actual
        .iter()
        .filter(|(key, value)| expected.get(*key) != Some(*value))
        .map(|((cf, _), _)| *cf)
        .chain(
            expected
                .keys()
                .filter(|key| !actual.contains_key(*key))
                .map(|(cf, _)| *cf),
        )
        .collect();
    cfs.sort_unstable();
    cfs.dedup();
    cfs
}

/// The process dies right after the rollback core's one write
/// (`rollback_to_block`), before the DAO tip summary the rollback runs after
/// it. The store then holds the fork's chain state with the old tip's
/// summary, and nothing else stale; the restart's startup steps
/// (`live_test_support::restart`) bring the whole domain store to the store
/// that synced only to the fork.
async fn crash_after_the_core_property(
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    tip: usize,
    fork: usize,
) -> Result<(), String> {
    let mut crashed = synced_with_labels(chain, plan, tip, None).await;
    crashed
        .domain
        .rollback_to_block(fork as i64)
        .map_err(|e| format!("rollback core {tip} -> {fork}: {e:#}"))?;
    let reference = synced_with_labels(chain, plan, fork, None).await;
    let expected = dump_domain(&reference.domain);

    let stale = differing_cfs(&dump_domain(&crashed.domain), &expected);
    if stale != [ckbadger_store::CF_STATS_DAO] {
        return Err(format!(
            "crash after the core {tip} -> {fork}: before the restart the store must differ \
             from the fork's in the DAO tip summary (stats_dao) only, differs in {stale:?}"
        ));
    }

    crashed.indexer = restart(crashed.domain.clone(), crashed._append.clone(), NETWORK)
        .map_err(|e| format!("restart after the core {tip} -> {fork}: {e:#}"))?;
    compare_dumps(
        &dump_domain(&crashed.domain),
        &expected,
        &format!("crash after the core {tip} -> {fork}, then restart"),
    )
}

/// The process dies after the steps the rollback commits before its core —
/// the derived-aggregate reset (`derive::invalidate_for_rollback`; with no
/// pending reorg reconciliation, `begin_rollback` writes nothing) — and the
/// reorg is retried after the restart. The store must equal one whose reorg
/// ran once without a crash, aggregates reset in both.
async fn crash_before_the_core_property(
    chain: &[BlockResponseWithCycles],
    plan: &[RangeInclusive<usize>],
    tip: usize,
    fork: usize,
    derive: Derive,
) -> Result<(), String> {
    let context = format!("crash before the core {tip} -> {fork}");
    let mut crashed = synced_with_labels(chain, plan, tip, Some(derive)).await;
    ckbadger_indexer::derive::invalidate_for_rollback(&crashed.domain, fork as i64)
        .map_err(|e| format!("{context}: invalidate: {e:#}"))?;
    assert_aggregates_reset(&crashed.domain)
        .map_err(|e| format!("{context}: the pre-core step did not reset: {e}"))?;
    let crashed_tip = crashed.domain.get_sync_status().unwrap().tip_block_number;
    if crashed_tip != tip as i64 {
        return Err(format!(
            "{context}: the pre-core step moved the tip to {crashed_tip}"
        ));
    }

    crashed.indexer = restart(crashed.domain.clone(), crashed._append.clone(), NETWORK)
        .map_err(|e| format!("{context}: restart: {e:#}"))?;
    reorg_to(&crashed.indexer, fork as i64)
        .await
        .map_err(|e| format!("{context}: the retried reorg: {e:#}"))?;

    let once = synced_with_labels(chain, plan, tip, Some(derive)).await;
    reorg_to(&once.indexer, fork as i64)
        .await
        .map_err(|e| format!("rollback {tip} -> {fork} without a crash: {e:#}"))?;
    assert_aggregates_reset(&once.domain).map_err(|e| format!("{context}: {e}"))?;
    assert_aggregates_reset(&crashed.domain).map_err(|e| format!("{context}: {e}"))?;
    compare_dumps(
        &dump_domain(&crashed.domain),
        &dump_domain(&once.domain),
        &format!("{context}, restart and retried reorg vs one reorg"),
    )
}

#[tokio::test]
async fn a_crash_after_the_rollback_core_is_completed_by_the_restart() {
    let chain = protocol_chain(0);
    let mut failures = Vec::new();
    for fork in [14, 10, 6, 5, 2] {
        if let Err(report) =
            crash_after_the_core_property(&chain, &single_block_plan(chain.len()), 16, fork).await
        {
            failures.push(report);
        }
    }
    let mut plan: Vec<RangeInclusive<usize>> = single_block_plan(1);
    plan.extend(
        chunked_plan(16, 4)
            .into_iter()
            .map(|r| r.start() + 1..=r.end() + 1),
    );
    for fork in [14, 10, 6, 2] {
        if let Err(report) = crash_after_the_core_property(&chain, &plan, 16, fork).await {
            failures.push(report);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[tokio::test]
async fn a_crash_before_the_rollback_core_is_retried_after_the_restart() {
    let chain = protocol_chain(0);
    let mut failures = Vec::new();
    for (plan, fork) in [
        (chunked_plan(chain.len(), 3), 5),
        (chunked_plan(chain.len(), 3), 2),
        (single_block_plan(chain.len()), 8),
    ] {
        if let Err(report) =
            crash_before_the_core_property(&chain, &plan, 16, fork, Derive::CompleteAt(9)).await
        {
            failures.push(report);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

// ---------------------------------------------------------------------------
// Re-sync round C: a cell under a protocol's type script that the protocol's
// one read cannot read is an ordinary cell, on both sync paths
// ---------------------------------------------------------------------------

/// The Cells Account (`.cell`) type script, its lock and the network's
/// namespace, mainnet (`docs/metadata/scripts/dotcell-account*.toml`; the
/// namespace read on the node at 127.0.0.1:8114, 2026-11-24, tip 21,097,149:
/// 75 live cells under the type script, every one under these args).
const DOTCELL_ACCOUNT_TYPE_MAINNET: &str =
    "0xd96cee56727a2bb9a21408c154d278df5095fb4b4dcfd50516156424479bfe54";
const DOTCELL_ACCOUNT_LOCK_MAINNET: &str =
    "0x9f0f0ba142b58cba2fe047546cfd8481d5b1769437cd3533e6458b21b61871ab";
const DOTCELL_NAMESPACE_MAINNET: &str = "0xb4f4302965b7d6421481a520ee7eb5971a5e808c";

/// The live DAS root AccountCell's data on mainnet (176 bytes; its account id
/// is all zero, so it names no account).
const DAS_ROOT_ACCOUNT_CELL_DATA: &str = "0xd58e4b5c3c1a2e5687de0bc1ed0bc2039fd8a5918092640793b765cecea083100000000000000000000000000000000000000000ffffffffffffffffffffffffffffffffffffffffffffffffffffffff1efc6340e3f0520d03a4af6f0dd9e152453482558358e5c79b92812654136d08b8b4ab3f45492a8942ba065938d5f065e29597aeb28941efe66e2c0d420d1a421748a38ee6f920076ba87f235f7c97137e4cf45be0af58b5f55355bc0996e7d0";

/// The m-NFT class binary, mainnet (`version_hash` of
/// `docs/metadata/scripts/m-nft-class.toml`): the one class code, which the
/// registry recognises by its `type` reference and by this data hash under
/// every data hash type.
const MNFT_CLASS_BINARY_MAINNET: &str =
    "0xc9aa394982bf0b7b1f8b19fbbbae42a5437516f8d908c84e87778eb19cd95125";

/// The out point an unindexed-protocol marker is written under (tx hash,
/// index big-endian). Re-pinned for store layout 15 (lane "protocol drift",
/// T): the record of a cell that is never an item has two kinds, the
/// unreadable-protocol marker (0x05) and protocol infrastructure (0x09, the
/// DAS root AccountCell), so the marker is compared by its out point.
fn unindexed_marker_key(tx: [u8; 32], index: i16) -> Vec<u8> {
    keys::encode_outpoint(&tx, index).to_vec()
}

/// Whether an `object_outpoints` key is a record of a cell that is never an
/// item, of either kind.
fn is_never_an_item_key(key: &[u8]) -> bool {
    matches!(
        key.first().copied(),
        Some(
            keys::object_outpoint_kind::UNINDEXED_PROTOCOL_OUTPUT
                | keys::object_outpoint_kind::PROTOCOL_INFRASTRUCTURE_OUTPUT
        )
    )
}

/// Every record of a cell that is never an item a store holds (either
/// kind), as out points.
fn unindexed_markers(store: &CkbadgerStore) -> Vec<Vec<u8>> {
    dump_domain(store)
        .into_keys()
        .filter(|(cf, key)| *cf == ckbadger_store::CF_OBJECT_OUTPOINTS && is_never_an_item_key(key))
        .map(|(_, key)| key[1..].to_vec())
        .collect()
}

/// A `.cell` name cell under `namespace` (the Cells Account type script and
/// lock of mainnet): layout 3, records hash of the empty payload `00 00`,
/// owner and manager `owner`.
fn dotcell_name_under(
    namespace: &str,
    capacity_ckb: u64,
    label: &str,
    owner: [u8; 20],
) -> (CellOutput, String) {
    let mut bytes = vec![3u8];
    bytes.extend_from_slice(&DotCellParser::records_hash(&[0, 0]));
    bytes.extend_from_slice(&[0u8; 20]);
    bytes.extend_from_slice(&4_102_444_800u64.to_le_bytes()[..5]);
    bytes.extend_from_slice(&owner);
    bytes.extend_from_slice(&owner);
    bytes.extend_from_slice(label.as_bytes());
    (
        CellOutput {
            capacity: format!("0x{:x}", capacity_ckb * 100_000_000),
            lock: Script {
                code_hash: DOTCELL_ACCOUNT_LOCK_MAINNET.to_string(),
                hash_type: "type".to_string(),
                args: "0x".to_string(),
            },
            type_: Some(Script {
                code_hash: DOTCELL_ACCOUNT_TYPE_MAINNET.to_string(),
                hash_type: "type".to_string(),
                args: namespace.to_string(),
            }),
        },
        data(&bytes),
    )
}

/// A `SporeData` table whose cluster id field holds `cluster` (any width).
fn spore_data_with_cluster_bytes(content_type: &str, content: &[u8], cluster: &[u8]) -> Vec<u8> {
    let encode = crate::object_protocol_state::encode_molecule_bytes;
    let fields = [
        encode(content_type.as_bytes()),
        encode(content),
        encode(cluster),
    ];
    crate::object_protocol_state::encode_molecule_table(&fields)
}

/// The protocols whose cells a read can refuse, each with one shape it
/// refuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unreadable {
    /// A Spore whose data is no `SporeData` table.
    Spore,
    /// A Spore whose `SporeData` names a 3-byte cluster id.
    SporeClusterIdWidth,
    /// A Cluster whose data is no `ClusterData` table.
    Cluster,
    /// An m-NFT issuer, class and token whose data is one byte.
    MnftIssuer,
    MnftClass,
    MnftToken,
    /// A `.bit Cell` whose data names no `.bit` account.
    BitCell,
    /// The DAS root AccountCell (its account id is all zero).
    DasRootAccountCell,
    /// A `.cell` name cell whose data is 10 bytes.
    DotcellName,
}

const UNREADABLE_CASES: [Unreadable; 9] = [
    Unreadable::Spore,
    Unreadable::SporeClusterIdWidth,
    Unreadable::Cluster,
    Unreadable::MnftIssuer,
    Unreadable::MnftClass,
    Unreadable::MnftToken,
    Unreadable::BitCell,
    Unreadable::DasRootAccountCell,
    Unreadable::DotcellName,
];

/// The readable item of `case`'s protocol (`owner`'s), the cell its protocol
/// cannot read, and the witnesses a transaction that creates or moves the
/// item carries (output 0 is the item).
struct UnreadableCase {
    setup: Vec<(CellOutput, String)>,
    item: Box<dyn Fn(u8) -> (CellOutput, String)>,
    unreadable: (CellOutput, String),
    witnesses: Vec<String>,
}

/// `item.bit`'s DAS id (R2 (a)).
const ITEM_ACCOUNT_ID: [u8; 20] = [
    0x05, 0xaf, 0x71, 0x66, 0x44, 0x69, 0xb0, 0xc7, 0x6b, 0xcc, 0xba, 0x0d, 0x56, 0xd9, 0xa0, 0xf9,
    0x5d, 0xee, 0xed, 0x91,
];

fn unreadable_case(case: Unreadable) -> UnreadableCase {
    let no_setup = Vec::new;
    match case {
        Unreadable::Spore | Unreadable::SporeClusterIdWidth => UnreadableCase {
            setup: no_setup(),
            item: Box::new(|owner| {
                typed(
                    500,
                    owner,
                    create_spore_type_script(&[0x51; 32]),
                    &create_spore_data("text/plain", b"item", None),
                )
            }),
            unreadable: if case == Unreadable::Spore {
                typed(500, 0x01, create_spore_type_script(&[0x52; 32]), &[1, 2, 3])
            } else {
                typed(
                    500,
                    0x01,
                    create_spore_type_script(&[0x53; 32]),
                    &spore_data_with_cluster_bytes("text/plain", b"x", &[7, 7, 7]),
                )
            },
            witnesses: vec![],
        },
        Unreadable::Cluster => UnreadableCase {
            setup: no_setup(),
            item: Box::new(|owner| {
                typed(
                    500,
                    owner,
                    create_cluster_type_script(&[0x54; 32]),
                    &create_cluster_data("Item", "readable"),
                )
            }),
            unreadable: typed(
                500,
                0x01,
                create_cluster_type_script(&[0x55; 32]),
                &[1, 2, 3],
            ),
            witnesses: vec![],
        },
        Unreadable::MnftIssuer => UnreadableCase {
            setup: no_setup(),
            item: Box::new(|owner| {
                typed(
                    500,
                    owner,
                    create_mnft_issuer_type_script(&format!("0x{}", hex::encode([0x56u8; 32]))),
                    &create_mnft_issuer_data(0, 0, None),
                )
            }),
            unreadable: typed(
                500,
                0x01,
                create_mnft_issuer_type_script(&format!("0x{}", hex::encode([0x57u8; 32]))),
                &[0],
            ),
            witnesses: vec![],
        },
        Unreadable::MnftClass => UnreadableCase {
            setup: no_setup(),
            item: Box::new(|owner| {
                typed(
                    500,
                    owner,
                    create_mnft_class_type_script(&[0x58; 20], 0),
                    &create_mnft_class_data(10, 0, 0, "Class", "item"),
                )
            }),
            unreadable: typed(
                500,
                0x01,
                create_mnft_class_type_script(&[0x58; 20], 1),
                &[0],
            ),
            witnesses: vec![],
        },
        Unreadable::MnftToken => {
            let mut class_id = [0x59u8; 20].to_vec();
            class_id.extend_from_slice(&0u32.to_le_bytes());
            let token_class = class_id.clone();
            UnreadableCase {
                setup: vec![typed(
                    500,
                    0x03,
                    create_mnft_class_type_script(&[0x59; 20], 0),
                    &create_mnft_class_data(10, 2, 0, "Class", "tokens"),
                )],
                item: Box::new(move |owner| {
                    typed(
                        500,
                        owner,
                        create_mnft_token_type_script(&token_class, 0),
                        &create_mnft_token_data(&[0u8; 8], 0, 0),
                    )
                }),
                unreadable: typed(500, 0x01, create_mnft_token_type_script(&class_id, 1), &[0]),
                witnesses: vec![],
            }
        }
        Unreadable::BitCell => UnreadableCase {
            setup: no_setup(),
            item: Box::new(|owner| {
                (
                    output(500, lock(owner), Some(create_bit_cell_type_script())),
                    BIT_CELL_DATA.to_string(),
                )
            }),
            unreadable: typed(500, 0x01, create_bit_cell_type_script(), &[1, 2, 3]),
            witnesses: vec![],
        },
        Unreadable::DasRootAccountCell => UnreadableCase {
            setup: no_setup(),
            item: Box::new(|owner| {
                typed(
                    500,
                    owner,
                    dotbit_type(),
                    &dotbit_data_of(
                        ITEM_ACCOUNT_ID,
                        &encode_dotbit_account_cell_witness(&ITEM_ACCOUNT_ID, "item.bit"),
                    ),
                )
            }),
            unreadable: (
                output(500, lock(0x01), Some(dotbit_type())),
                DAS_ROOT_ACCOUNT_CELL_DATA.to_string(),
            ),
            witnesses: vec![encode_dotbit_account_cell_witness(
                &ITEM_ACCOUNT_ID,
                "item.bit",
            )],
        },
        Unreadable::DotcellName => UnreadableCase {
            setup: no_setup(),
            item: Box::new(|owner| {
                dotcell_name_under(DOTCELL_NAMESPACE_MAINNET, 500, "item", [owner; 20])
            }),
            unreadable: {
                let (cell, _) =
                    dotcell_name_under(DOTCELL_NAMESPACE_MAINNET, 500, "short", [0x01; 20]);
                (cell, data(&[3u8; 10]))
            },
            witnesses: vec![witness_with_records(&[0, 0]), "0x".to_string()],
        },
    }
}

/// `case`'s chain, with the cell its protocol cannot read beside the item
/// (`with_unreadable`) or, for the chain of the item alone, a cell of the
/// same capacity, lock and data under no type script:
/// 1: `setup` (an m-NFT token's class), when the case has one;
/// 2: ONE transaction (0x0201) creates the item (output 0, owner 0x01) and
///    the other cell (output 1, owner 0x01);
/// 3: ONE transaction (0x0301) spends both: the item moves to owner 0x02, the
///    other cell's capacity goes to a plain cell of owner 0x01.
fn unreadable_beside_chain(
    case: Unreadable,
    with_unreadable: bool,
) -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let UnreadableCase {
        setup,
        item,
        unreadable,
        witnesses,
    } = unreadable_case(case);
    let beside = if with_unreadable {
        unreadable
    } else {
        let (cell, bytes) = unreadable;
        (
            CellOutput {
                type_: None,
                ..cell
            },
            bytes,
        )
    };
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..2).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    let setup_capacity: u64 = 500 * setup.len() as u64;
    let mut setup_outputs = setup;
    setup_outputs.push(plain(FUND - setup_capacity - 1, 0x21));
    chain.push(
        t(1),
        vec![tx(0x0101, vec![funding(1)], setup_outputs, vec![])],
    );
    chain.push(
        t(2),
        vec![tx(
            0x0201,
            vec![funding(0)],
            vec![item(0x01), beside, plain(FUND - 1_001, 0x20)],
            witnesses.clone(),
        )],
    );
    chain.push(
        t(3),
        vec![tx(
            0x0301,
            vec![input(tx_hash(0x0201), 0), input(tx_hash(0x0201), 1)],
            vec![item(0x02), plain(500, 0x01)],
            witnesses,
        )],
    );
    chain.blocks
}

/// The column families an item's rows live in: the object, identity and
/// collection rows, their indexes, aggregates, owner counts, activity feeds
/// and days, the out point rows and the protocol statistics (type indexes,
/// dailies). The marker of a cell its protocol cannot read is left out
/// ([`unindexed_markers`] holds it); a cell beside the item that is no item
/// writes no other row in them, as a cell under no type script writes none.
const ITEM_ROW_CFS: &[&str] = &[
    ckbadger_store::CF_SPORE_DATA,
    ckbadger_store::CF_MNFT_DATA,
    ckbadger_store::CF_MNFT_BY_COLLECTION,
    ckbadger_store::CF_IDENTITY_DATA,
    ckbadger_store::store::CF_IDENTITY_BY_COLLECTION,
    ckbadger_store::store::CF_STATS_IDENTITY,
    ckbadger_store::CF_STATS_SPORE,
    ckbadger_store::CF_STATS_MNFT,
    ckbadger_store::CF_SPORE_BY_CLUSTER,
    ckbadger_store::CF_CLUSTER_AGG,
    ckbadger_store::CF_MNFT_COLLECTION_AGG,
    ckbadger_store::CF_IDENTITY_AGG,
    ckbadger_store::CF_OBJECT_COLLECTION_ACTIVITIES,
    ckbadger_store::CF_IDENTITY_COLLECTION_ACTIVITIES,
    ckbadger_store::CF_OBJECT_COLLECTION_ACTIVITY_COUNT,
    ckbadger_store::CF_COLLECTION_ACTIVITY_DAILY,
    ckbadger_store::CF_BIT_CELL_BY_ACCOUNT,
    ckbadger_store::CF_DOTCELL_NAME_BY_OWNER,
    ckbadger_store::CF_DOTCELL_RING,
    ckbadger_store::CF_OBJECT_OUTPOINTS,
    ckbadger_store::CF_OBJECT_OUTPOINT_BY_ID,
];

fn item_rows(store: &CkbadgerStore) -> Dump {
    dump_domain(store)
        .into_iter()
        .filter(|((cf, key), _)| {
            ITEM_ROW_CFS.contains(cf)
                && !(*cf == ckbadger_store::CF_OBJECT_OUTPOINTS && is_never_an_item_key(key))
        })
        .collect()
}

/// What a transaction's activity row says of items: each party with its item
/// deltas, the recognised type codes that ran, and the `tx_index` semantic
/// tags. Type calls are left out (a cell under no type script makes none).
fn item_view_of_tx(store: &CkbadgerStore, tag: u16) -> String {
    did_item_view_of_tx(store, tag)
}

/// `chain` to `tip` on the three ways (the bulk sync, the live path a block a
/// batch, the chain in one batch); each way's stop, if it stops.
async fn on_three_ways(
    chain: &[BlockResponseWithCycles],
    tip: usize,
) -> Result<(FixtureStores, Stores, Stores), String> {
    did_args_chain_on_three_ways(chain, tip).await
}

/// One case to `tip`: the chain with the unreadable cell is written alike by
/// the three ways (every row both paths write, and `CF_CELLS`); on each way
/// the item's rows ([`ITEM_ROW_CFS`]) and its transactions' view of items are
/// those of the chain of the item alone; the unreadable cell's out point, and
/// no other, carries the marker.
async fn assert_unreadable_case(case: Unreadable, tip: usize) {
    let (bulk, per_block, one_batch) = on_three_ways(&unreadable_beside_chain(case, true), tip)
        .await
        .unwrap_or_else(|stops| panic!("{case:?}, tip {tip}: {stops}"));
    let (alone_bulk, alone_per_block, alone_one_batch) =
        on_three_ways(&unreadable_beside_chain(case, false), tip)
            .await
            .unwrap_or_else(|stops| panic!("{case:?}, tip {tip}, the item alone: {stops}"));
    assert_three_ways_write_one_store_at(
        &format!("{case:?}, tip {tip}: "),
        &bulk,
        &per_block,
        &one_batch,
    );
    let txs: &[u16] = if tip >= 3 {
        &[0x0201, 0x0301]
    } else {
        &[0x0201]
    };
    for (path, store, alone) in [
        ("bulk", &bulk.domain, &alone_bulk.domain),
        (
            "live, a block per batch",
            &per_block.domain,
            &alone_per_block.domain,
        ),
        (
            "live, one batch",
            &one_batch.domain,
            &alone_one_batch.domain,
        ),
    ] {
        compare_dumps(
            &item_rows(store),
            &item_rows(alone),
            &format!("{case:?}, tip {tip}, {path}: the item's rows beside the unreadable cell vs the item alone"),
        )
        .unwrap_or_else(|report| panic!("{report}"));
        for &tag in txs {
            assert_eq!(
                item_view_of_tx(store, tag),
                item_view_of_tx(alone, tag),
                "{case:?}, tip {tip}, {path}: what tx 0x{tag:04x}'s rows say of items"
            );
        }
        assert_eq!(
            unindexed_markers(store),
            vec![unindexed_marker_key(tx_hash(0x0201), 1)],
            "{case:?}, tip {tip}, {path}: the unreadable cell's out point carries the marker, \
             and no other does"
        );
    }
}

macro_rules! unreadable_case_tests {
    ($($name:ident => $case:expr,)+) => {
        $(
            /// A cell under the protocol's type script that its one read
            /// cannot read, beside a readable item of the protocol in ONE
            /// transaction, created then spent beside the item's move: no path
            /// stops, both write the same store, the item's rows are those of
            /// the item alone, the cell carries the unindexed-protocol marker
            /// (re-sync round C, rules 1 to 3).
            #[tokio::test]
            async fn $name() {
                assert_unreadable_case($case, 2).await;
                assert_unreadable_case($case, 3).await;
            }
        )+
    };
}

unreadable_case_tests! {
    an_unreadable_spore_beside_a_spore_is_an_ordinary_cell_on_both_sync_paths => Unreadable::Spore,
    a_spore_naming_a_three_byte_cluster_id_is_an_ordinary_cell_on_both_sync_paths =>
        Unreadable::SporeClusterIdWidth,
    an_unreadable_cluster_beside_a_cluster_is_an_ordinary_cell_on_both_sync_paths =>
        Unreadable::Cluster,
    an_unreadable_mnft_issuer_beside_an_issuer_is_an_ordinary_cell_on_both_sync_paths =>
        Unreadable::MnftIssuer,
    an_unreadable_mnft_class_beside_a_class_is_an_ordinary_cell_on_both_sync_paths =>
        Unreadable::MnftClass,
    an_unreadable_mnft_token_beside_a_token_is_an_ordinary_cell_on_both_sync_paths =>
        Unreadable::MnftToken,
    an_unreadable_bit_cell_beside_a_bit_cell_is_an_ordinary_cell_on_both_sync_paths =>
        Unreadable::BitCell,
    the_das_root_account_cell_beside_an_account_is_in_no_daily_row_on_both_sync_paths =>
        Unreadable::DasRootAccountCell,
    an_unreadable_dotcell_name_beside_a_name_is_an_ordinary_cell_on_both_sync_paths =>
        Unreadable::DotcellName,
}

/// The blocks that create and spend the unreadable cell roll back byte for
/// byte, the marker with them: rolled back, the domain store equals one that
/// synced only to the fork; replayed, it is the store before. A block per
/// batch, and the forks inside one batch of the whole chain.
#[tokio::test]
async fn the_blocks_that_create_and_spend_an_unreadable_protocol_cell_roll_back_byte_equal() {
    for case in UNREADABLE_CASES {
        let chain = unreadable_beside_chain(case, true);
        assert_rollback_properties(&chain, &single_block_plan(chain.len()), 3, &[2, 1]).await;
        assert_rollback_properties(&chain, &chunked_plan(chain.len(), chain.len()), 3, &[2, 1])
            .await;
    }
}

/// `CF_CELLS` (append-only) is touched by the round's paths only by the one
/// append every created cell gets: the unreadable cell's payload is written
/// at its out point as every cell's is (the chain with the same cell untyped
/// differs in that one payload alone), and a rollback of the blocks that
/// create and spend it, and their replay, delete and rewrite no payload.
#[tokio::test]
async fn an_unreadable_protocol_cells_payload_is_appended_once_and_a_rollback_leaves_cf_cells_as_it_was(
) {
    for case in UNREADABLE_CASES {
        let chain = unreadable_beside_chain(case, true);
        let plan = single_block_plan(chain.len());
        let stores = open_stores();
        sync_prefix(&stores, &chain, &plan, 0, 3).await;
        let alone = open_stores();
        sync_prefix(&alone, &unreadable_beside_chain(case, false), &plan, 0, 3).await;

        let cells = cell_payloads(&stores._append);
        let alone_cells = cell_payloads(&alone._append);
        assert_eq!(
            cells.keys().collect::<Vec<_>>(),
            alone_cells.keys().collect::<Vec<_>>(),
            "{case:?}: the same out points carry a payload"
        );
        let differing: Vec<&Vec<u8>> = cells
            .iter()
            .filter(|(key, payload)| alone_cells[*key] != **payload)
            .map(|(key, _)| key)
            .collect();
        assert_eq!(differing.len(), 1, "{case:?}: {differing:?}");
        assert!(
            differing[0].starts_with(&tx_hash(0x0201)),
            "{case:?}: the one payload that differs is the unreadable cell's"
        );

        reorg_to(&stores.indexer, 1).await.unwrap();
        assert_eq!(
            cell_payloads(&stores._append),
            cells,
            "{case:?}: a rollback deletes and rewrites no payload"
        );
        sync_prefix(&stores, &chain, &plan, 2, 3).await;
        assert_eq!(
            cell_payloads(&stores._append),
            cells,
            "{case:?}: the replay appends nothing new"
        );
    }
}

/// The bulk sync writes the marker of the unreadable cells it built; the live
/// path that takes the store over spends them as ordinary cells, and the
/// store is the one a live sync from genesis writes.
#[tokio::test]
async fn a_bulk_written_unreadable_protocol_cell_is_spent_by_the_live_path_as_an_ordinary_cell() {
    for case in UNREADABLE_CASES {
        let chain = unreadable_beside_chain(case, true);
        let plan = single_block_plan(chain.len());
        // The live store takes the label import the restart below runs, so
        // the two stores differ by nothing a sync does not write.
        let live = open_stores();
        startup_label_import(&live.domain, NETWORK).unwrap();
        sync_prefix(&live, &chain, &plan, 0, 3).await;

        let FixtureStores {
            domain,
            _append: append,
            _dirs,
        } = open_fixture_stores();
        ckbadger_indexer::sync::bulk_build_into_stores_for_test(&domain, &append, &chain[..=2])
            .unwrap_or_else(|e| panic!("{case:?}: bulk build to 2: {e:#}"));
        let indexer = restart(domain.clone(), append.clone(), NETWORK)
            .unwrap_or_else(|e| panic!("{case:?}: restart after the bulk build: {e:#}"));
        let taken_over = Stores {
            domain,
            _append: append,
            indexer,
            _dirs,
        };
        write_live_batch(&taken_over.indexer, vec![chain[3].clone()])
            .await
            .unwrap_or_else(|e| panic!("{case:?}: the live spend after the bulk sync: {e:#}"));
        compare_dumps(
            &rows_both_paths_write(&taken_over.domain),
            &rows_both_paths_write(&live.domain),
            &format!("{case:?}: bulk to 2 then live 3 vs live from genesis"),
        )
        .unwrap_or_else(|report| panic!("{report}"));
    }
}

/// A protocol cell spent with neither its item row nor the marker is the
/// store contradicting itself: the live batch stops, naming the block, the
/// spending transaction and the out point. (The marker is taken out of a
/// store written without the journal discipline.)
#[tokio::test]
async fn a_protocol_cell_spent_with_neither_its_item_row_nor_the_marker_stops_the_live_batch() {
    // R6 (round 2): the m-NFT issuer and class too. They have no out-point
    // row: their spend finds the row by the id the cell's own script gives
    // (an issuer's the first 20 bytes of its type script hash, a class's the
    // first 24 of its type args), so "neither" is: no marker at the out point
    // and no row of that id.
    for case in [
        Unreadable::Spore,
        Unreadable::Cluster,
        Unreadable::MnftIssuer,
        Unreadable::MnftClass,
        Unreadable::MnftToken,
        Unreadable::BitCell,
        Unreadable::DotcellName,
    ] {
        let chain = unreadable_beside_chain(case, true);
        let FixtureStores {
            domain,
            _append: append,
            _dirs,
        } = open_fixture_stores();
        let indexer = indexer_with_stores(domain.clone(), append.clone(), NETWORK, -1, None);
        for block in &chain[..=2] {
            write_live_batch(&indexer, vec![block.clone()])
                .await
                .unwrap_or_else(|e| panic!("{case:?}: {e:#}"));
        }
        domain
            .delete_cf(
                domain.cf(ckbadger_store::CF_OBJECT_OUTPOINTS),
                &keys::encode_unindexed_protocol_outpoint_key(&tx_hash(0x0201), 1),
            )
            .unwrap();
        let error = write_live_batch(&indexer, vec![chain[3].clone()])
            .await
            .expect_err("a spend with neither the item row nor the marker must stop");
        let message = format!("{error:#}");
        for expected in [
            "neither its item row nor the unindexed-protocol marker".to_string(),
            "block=3".to_string(),
            format!("0x{}:1", hex::encode(tx_hash(0x0201))),
        ] {
            assert!(
                message.contains(&expected),
                "{case:?}: `{expected}` missing in: {message}"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Round C, rule 3: the live precompute goes by the cell's own verdict
// ---------------------------------------------------------------------------

/// A Spore's cell in cluster A spent and the Spore created again in cluster B
/// by ONE transaction (a shape the Spore contract's source refuses: a
/// transfer keeps the whole `SporeData`; still a shape the two paths must
/// write alike). 1: clusters A and B; 2: the Spore in A; 3: the move to B.
fn spore_changes_cluster_chain() -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let cluster_a = [0x41u8; 32];
    let cluster_b = [0x42u8; 32];
    let spore = [0x43u8; 32];
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..2).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    chain.push(
        t(1),
        vec![tx(
            0x0101,
            vec![funding(0)],
            vec![
                typed(
                    500,
                    0x01,
                    create_cluster_type_script(&cluster_a),
                    &create_cluster_data("A", "a"),
                ),
                typed(
                    500,
                    0x01,
                    create_cluster_type_script(&cluster_b),
                    &create_cluster_data("B", "b"),
                ),
                plain(FUND - 1_001, 0x20),
            ],
            vec![],
        )],
    );
    chain.push(
        t(2),
        vec![tx(
            0x0201,
            vec![funding(1)],
            vec![
                typed(
                    998,
                    0x02,
                    create_spore_type_script(&spore),
                    &create_spore_data("text/plain", b"moves", Some(&cluster_a)),
                ),
                plain(FUND - 999, 0x21),
            ],
            vec![],
        )],
    );
    chain.push(
        t(3),
        vec![tx(
            0x0301,
            vec![input(tx_hash(0x0201), 0)],
            vec![typed(
                997,
                0x03,
                create_spore_type_script(&spore),
                &create_spore_data("text/plain", b"moves", Some(&cluster_b)),
            )],
            vec![],
        )],
    );
    chain.blocks
}

/// Rule 3: the live precompute charged the consumed Spore cell to the cluster
/// its own transaction's NEW cell names (it read the Spore's type index after
/// the transaction's outputs had replaced it), the bulk sync to the cluster
/// the consumed cell's own data names. Both now go by the consumed cell's
/// own: the three ways write the same store.
#[tokio::test]
async fn a_consumed_spore_cell_is_charged_to_its_own_cluster_on_both_sync_paths() {
    let chain = spore_changes_cluster_chain();
    let (bulk, per_block, one_batch) = on_three_ways(&chain, 3)
        .await
        .unwrap_or_else(|stops| panic!("{stops}"));
    for (shape, live) in [
        ("a block per batch", &per_block),
        ("the chain in one batch", &one_batch),
    ] {
        compare_dumps(
            &rows_both_paths_write(&live.domain),
            &rows_both_paths_write(&bulk.domain),
            &format!("live ({shape}) vs the bulk sync"),
        )
        .unwrap_or_else(|report| panic!("{report}"));
    }
    assert_rollback_properties(&chain, &single_block_plan(chain.len()), 3, &[2]).await;
}

// ---------------------------------------------------------------------------
// Round C, rule 5: a Cluster, an m-NFT issuer and an m-NFT class consumed
// ---------------------------------------------------------------------------

/// The m-NFT class type script by the class binary's data hash (`data1`):
/// the class code by a pair the registry recognises beside its `type` one.
fn mnft_class_by_binary(issuer_id: &[u8; 20], class_index: u32) -> Script {
    let script = create_mnft_class_type_script(issuer_id, class_index);
    Script {
        code_hash: MNFT_CLASS_BINARY_MAINNET.to_string(),
        hash_type: "data1".to_string(),
        ..script
    }
}

/// 1: a Cluster, an m-NFT issuer (no class) and an m-NFT class (none issued),
///    owner 0x01;
/// 2: the three burned (spent into plain cells);
/// 3: two cells of ONE class id, one under the class's `type` reference and
///    one under its binary by `data1` (each group of the class contract
///    checks only its own outputs against the issuer's one increment);
/// 4: the first burned; 5: the second burned.
fn burns_chain() -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let issuer_type = create_mnft_issuer_type_script(&format!("0x{}", hex::encode([0x61u8; 32])));
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..2).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    chain.push(
        t(1),
        vec![tx(
            0x0101,
            vec![funding(0)],
            vec![
                typed(
                    500,
                    0x01,
                    create_cluster_type_script(&[0x60; 32]),
                    &create_cluster_data("Burned", "cluster"),
                ),
                typed(500, 0x01, issuer_type, &create_mnft_issuer_data(0, 0, None)),
                typed(
                    500,
                    0x01,
                    create_mnft_class_type_script(&[0x62; 20], 0),
                    &create_mnft_class_data(10, 0, 0, "Burned", "class"),
                ),
                plain(FUND - 1_501, 0x20),
            ],
            vec![],
        )],
    );
    chain.push(
        t(2),
        vec![tx(
            0x0201,
            vec![
                input(tx_hash(0x0101), 0),
                input(tx_hash(0x0101), 1),
                input(tx_hash(0x0101), 2),
            ],
            vec![plain(1_499, 0x01)],
            vec![],
        )],
    );
    chain.push(
        t(3),
        vec![tx(
            0x0301,
            vec![funding(1)],
            vec![
                typed(
                    500,
                    0x02,
                    create_mnft_class_type_script(&[0x63; 20], 0),
                    &create_mnft_class_data(10, 0, 0, "Twice", "by type"),
                ),
                typed(
                    500,
                    0x03,
                    mnft_class_by_binary(&[0x63; 20], 0),
                    &create_mnft_class_data(10, 0, 0, "Twice", "by data1"),
                ),
                plain(FUND - 1_001, 0x21),
            ],
            vec![],
        )],
    );
    chain.push(
        t(4),
        vec![tx(
            0x0401,
            vec![input(tx_hash(0x0301), 0)],
            vec![plain(499, 0x02)],
            vec![],
        )],
    );
    chain.push(
        t(5),
        vec![tx(
            0x0501,
            vec![input(tx_hash(0x0301), 1)],
            vec![plain(499, 0x03)],
            vec![],
        )],
    );
    chain.blocks
}

/// Rule 5: the bulk sync marks a consumed Cluster, m-NFT issuer or m-NFT
/// class entry not live with no owner, the live path had no such step; and
/// two live class cells of one class id (chain shape 3, reachable by the
/// issuer's owner by the class contract's source) stopped the bulk sync at
/// the second burn ("mNFT class already consumed"). Both paths now write the
/// same store at every block, and neither stops.
#[tokio::test]
async fn burned_cluster_issuer_and_class_cells_are_written_alike_by_both_sync_paths() {
    let chain = burns_chain();
    for tip in 2..=5 {
        let (bulk, per_block, one_batch) = on_three_ways(&chain, tip)
            .await
            .unwrap_or_else(|stops| panic!("tip {tip}: {stops}"));
        for (shape, live) in [
            ("a block per batch", &per_block),
            ("the chain in one batch", &one_batch),
        ] {
            compare_dumps(
                &rows_both_paths_write(&live.domain),
                &rows_both_paths_write(&bulk.domain),
                &format!("tip {tip}: live ({shape}) vs the bulk sync"),
            )
            .unwrap_or_else(|report| panic!("{report}"));
        }
    }
    assert_rollback_properties(&chain, &single_block_plan(chain.len()), 5, &[4, 3, 1]).await;
}

// ---------------------------------------------------------------------------
// Round C, round 2, R1: two live m-NFT token cells of one token id
// ---------------------------------------------------------------------------

/// The m-NFT token binary by its data hash (`data1`), mainnet
/// (`docs/metadata/scripts/m-nft.toml` `version_hash`): the token code by a
/// pair the registry recognises beside its `type` one.
const MNFT_TOKEN_BINARY_MAINNET: &str =
    "0xf677aac8b653741126c760f1c76a24bd9f49e01949cb68f67f998cf62ac350df";

fn mnft_token_by_binary(class_id: &[u8], token_index: u32) -> Script {
    Script {
        code_hash: MNFT_TOKEN_BINARY_MAINNET.to_string(),
        hash_type: "data1".to_string(),
        ..create_mnft_token_type_script(class_id, token_index)
    }
}

/// Route (a) of R1: ONE transaction issues token 0 of a class twice, under the
/// token's `type` reference and under its binary by `data1` (from v0.2.0
/// `check_nft_type` counts the outputs of its OWN code hash and hash type
/// against the class's one increment, so each group passes).
/// 1: the class (issued 0), owner 0x02; 2: the issue (the class consumed and
/// created again, issued 1; the two token cells, owners 0x03 and 0x04);
/// 3: the first token cell spent; 4: the second.
fn one_token_id_twice_in_one_tx_chain() -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let issuer = [0x71u8; 20];
    let mut class_id = issuer.to_vec();
    class_id.extend_from_slice(&0u32.to_le_bytes());
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..2).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    chain.push(
        t(1),
        vec![tx(
            0x0101,
            vec![funding(0)],
            vec![
                typed(
                    500,
                    0x02,
                    create_mnft_class_type_script(&issuer, 0),
                    &create_mnft_class_data(10, 0, 0, "Twice", "issued twice"),
                ),
                plain(FUND - 501, 0x20),
            ],
            vec![],
        )],
    );
    chain.push(
        t(2),
        vec![tx(
            0x0201,
            vec![input(tx_hash(0x0101), 0), funding(1)],
            vec![
                typed(
                    500,
                    0x02,
                    create_mnft_class_type_script(&issuer, 0),
                    &create_mnft_class_data(10, 1, 0, "Twice", "issued twice"),
                ),
                typed(
                    500,
                    0x03,
                    create_mnft_token_type_script(&class_id, 0),
                    &create_mnft_token_data(&[0u8; 8], 0, 0),
                ),
                typed(
                    500,
                    0x04,
                    mnft_token_by_binary(&class_id, 0),
                    &create_mnft_token_data(&[0u8; 8], 0, 0),
                ),
                plain(FUND - 1_001, 0x21),
            ],
            vec![],
        )],
    );
    chain.push(
        t(3),
        vec![tx(
            0x0301,
            vec![input(tx_hash(0x0201), 1)],
            vec![plain(499, 0x03)],
            vec![],
        )],
    );
    chain.push(
        t(4),
        vec![tx(
            0x0401,
            vec![input(tx_hash(0x0201), 2)],
            vec![plain(499, 0x04)],
            vec![],
        )],
    );
    chain.blocks
}

/// Route (b) of R1: two class cells of ONE class id under the class's `type`
/// reference (the class contract's `check_issuer_id` takes any input whose
/// type script HASH starts with the class args' 20 bytes, so an "issuer" of
/// anyone's own type script raises its count twice from 0), each issuing
/// token 0 in its own transaction.
/// 1: the first class cell; 2: the second; 3: the first issues token 0
/// (owner 0x03); 4: the second issues token 0 (owner 0x04); 5: the first
/// token cell spent; 6: the second.
fn one_token_id_from_two_class_cells_chain() -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let issuer = [0x72u8; 20];
    let mut class_id = issuer.to_vec();
    class_id.extend_from_slice(&0u32.to_le_bytes());
    let class = |issued: u32| {
        typed(
            500,
            0x02,
            create_mnft_class_type_script(&issuer, 0),
            &create_mnft_class_data(10, issued, 0, "Twice", "two class cells"),
        )
    };
    let token = |owner: u8| {
        typed(
            500,
            owner,
            create_mnft_token_type_script(&class_id, 0),
            &create_mnft_token_data(&[0u8; 8], 0, 0),
        )
    };
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..4).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    chain.push(
        t(1),
        vec![tx(
            0x0101,
            vec![funding(0)],
            vec![class(0), plain(FUND - 501, 0x20)],
            vec![],
        )],
    );
    chain.push(
        t(2),
        vec![tx(
            0x0201,
            vec![funding(1)],
            vec![class(0), plain(FUND - 501, 0x21)],
            vec![],
        )],
    );
    chain.push(
        t(3),
        vec![tx(
            0x0301,
            vec![input(tx_hash(0x0101), 0), funding(2)],
            vec![class(1), token(0x03), plain(FUND - 501, 0x22)],
            vec![],
        )],
    );
    chain.push(
        t(4),
        vec![tx(
            0x0401,
            vec![input(tx_hash(0x0201), 0), funding(3)],
            vec![class(1), token(0x04), plain(FUND - 501, 0x23)],
            vec![],
        )],
    );
    chain.push(
        t(5),
        vec![tx(
            0x0501,
            vec![input(tx_hash(0x0301), 1)],
            vec![plain(499, 0x03)],
            vec![],
        )],
    );
    chain.push(
        t(6),
        vec![tx(
            0x0601,
            vec![input(tx_hash(0x0401), 1)],
            vec![plain(499, 0x04)],
            vec![],
        )],
    );
    chain.blocks
}

/// `chain` stops neither sync path, the two paths write the same store at
/// every tip (a block a batch, the chain in one batch, every cut of the plan;
/// the parser ahead of the writer included), and every block rolls back byte
/// for byte (R1, and the shapes of R6): the forks are 0 to the block before
/// the tip, so block 1 is rolled back and replayed too (re-sync round E,
/// round 2, F2; the forks started at 1, so a two-block chain rolled back its
/// second block alone).
async fn assert_written_alike_everywhere(name: &str, chain: &[BlockResponseWithCycles]) {
    assert_written_alike_everywhere_on(NETWORK, name, chain).await;
}

/// [`assert_written_alike_everywhere`] on the stores of `network` (re-sync
/// round E: the testnet chains of rule 1).
async fn assert_written_alike_everywhere_on(
    network: &str,
    name: &str,
    chain: &[BlockResponseWithCycles],
) {
    let last = chain.len() - 1;
    for tip in 1..=last {
        let (bulk, per_block, one_batch) = three_ways_on(network, chain, tip)
            .await
            .unwrap_or_else(|stops| panic!("{name}, tip {tip}: {stops}"));
        assert_three_ways_write_one_store_at(
            &format!("{name}, tip {tip}: "),
            &bulk,
            &per_block,
            &one_batch,
        );
        for plan_cut in 2..=last {
            let live = open_stores_on(network);
            sync_prefix(&live, chain, &chunked_plan(chain.len(), plan_cut), 0, tip).await;
            compare_dumps(
                &rows_both_paths_write(&live.domain),
                &rows_both_paths_write(&bulk.domain),
                &format!("{name}, tip {tip}: live ({plan_cut} blocks a batch) vs the bulk sync"),
            )
            .unwrap_or_else(|report| panic!("{report}"));
        }
    }
    let forks: Vec<usize> = (0..last).collect();
    assert_rollback_properties_on(
        network,
        chain,
        &single_block_plan(chain.len()),
        last,
        &forks,
    )
    .await;
}

/// R1: an m-NFT token id the contract does not make unique has ONE row; a
/// creation over a live row rewrites it as a transfer does; a consumption of a
/// row that is not live changes nothing. Spending the second cell of the id
/// stopped both paths ("m-NFT token already consumed" in the bulk sync,
/// "mnft token already consumed" on the live path).
#[tokio::test]
async fn one_token_id_issued_twice_in_one_transaction_stops_neither_sync_path() {
    assert_written_alike_everywhere("route (a)", &one_token_id_twice_in_one_tx_chain()).await;
}

#[tokio::test]
async fn one_token_id_issued_by_two_class_cells_stops_neither_sync_path() {
    assert_written_alike_everywhere("route (b)", &one_token_id_from_two_class_cells_chain()).await;
}

// ---------------------------------------------------------------------------
// Round C, round 2, R3: SporeData read as the contract reads it
// ---------------------------------------------------------------------------

/// A `SporeData` table of FOUR fields whose third (the cluster id, a
/// `BytesOpt`) is empty and whose fourth holds `cluster` as a `Bytes`: 75
/// bytes, `4b000000 14000000 22000000 27000000 27000000 0a000000
/// 746578742f706c61696e 01000000 78 20000000 <cluster>`. Every Spore contract
/// version reads `SporeData` with `from_compatible_slice`: field 2 is empty,
/// `cluster_id().to_opt()` is none, no cluster is asked for. A Spore the
/// contract holds cluster-less.
fn four_field_spore_data(cluster: &[u8; 32]) -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(&75u32.to_le_bytes());
    for offset in [20u32, 34, 39, 39] {
        data.extend_from_slice(&offset.to_le_bytes());
    }
    data.extend_from_slice(&10u32.to_le_bytes());
    data.extend_from_slice(b"text/plain");
    data.extend_from_slice(&1u32.to_le_bytes());
    data.push(b'x');
    data.extend_from_slice(&32u32.to_le_bytes());
    data.extend_from_slice(cluster);
    assert_eq!(data.len(), 75);
    data
}

/// 1: a readable cluster 0x41…; 2: a Spore of [`four_field_spore_data`]
/// naming 0x41… in its fourth field; 3: the Spore spent.
fn four_field_spore_chain() -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..2).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    chain.push(
        t(1),
        vec![tx(
            0x0101,
            vec![funding(0)],
            vec![
                typed(
                    500,
                    0x01,
                    create_cluster_type_script(&[0x41; 32]),
                    &create_cluster_data("Forged into", "not a member"),
                ),
                plain(FUND - 501, 0x20),
            ],
            vec![],
        )],
    );
    chain.push(
        t(2),
        vec![tx(
            0x0201,
            vec![funding(1)],
            vec![
                typed(
                    500,
                    0x02,
                    create_spore_type_script(&[0x42; 32]),
                    &four_field_spore_data(&[0x41; 32]),
                ),
                plain(FUND - 501, 0x21),
            ],
            vec![],
        )],
    );
    chain.push(
        t(3),
        vec![tx(
            0x0301,
            vec![input(tx_hash(0x0201), 0)],
            vec![plain(499, 0x02)],
            vec![],
        )],
    );
    chain.blocks
}

/// R3: a four-field `SporeData` whose cluster id field is empty is a Spore of
/// no cluster, on both sync paths, whatever its fourth field holds: the read
/// took the bytes at field 3's offset up to the total size as the cluster id,
/// so the Spore was put in the cluster its minter named (its list, counts and
/// days). The two paths write the same store, and the Spore's row names the
/// Sole Spores collection.
#[tokio::test]
async fn a_four_field_spore_whose_cluster_field_is_empty_is_in_no_cluster_on_both_sync_paths() {
    let chain = four_field_spore_chain();
    for tip in 2..=3 {
        let (bulk, per_block, one_batch) = on_three_ways(&chain, tip)
            .await
            .unwrap_or_else(|stops| panic!("tip {tip}: {stops}"));
        for (path, store) in [
            ("bulk", &bulk.domain),
            ("live, a block per batch", &per_block.domain),
            ("live, one batch", &one_batch.domain),
        ] {
            let spore = store
                .get_spore(&[0x42; 32])
                .unwrap()
                .unwrap_or_else(|| panic!("tip {tip}, {path}: the Spore has its row"));
            assert_eq!(
                spore.collection_id.as_deref(),
                Some(ckbadger_store::types::SOLE_SPORES_SENTINEL_COLLECTION.as_slice()),
                "tip {tip}, {path}: the Spore is in no cluster"
            );
        }
        for (shape, live) in [
            ("a block per batch", &per_block),
            ("the chain in one batch", &one_batch),
        ] {
            compare_dumps(
                &rows_both_paths_write(&live.domain),
                &rows_both_paths_write(&bulk.domain),
                &format!("tip {tip}: live ({shape}) vs the bulk sync"),
            )
            .unwrap_or_else(|report| panic!("{report}"));
        }
    }
    assert_rollback_properties(&chain, &single_block_plan(chain.len()), 3, &[2, 1]).await;
}

// ---------------------------------------------------------------------------
// Round C, round 2, R6: the shapes the read found unheld
// ---------------------------------------------------------------------------

/// The cases whose unreadable cell can carry the readable item's own id: the
/// item's type script with data its read refuses (a `.cell` name's id is in
/// its data, the DAS root's is all zero, a three-byte cluster id is the
/// Spore case's data again).
const SAME_ID_CASES: [Unreadable; 6] = [
    Unreadable::Spore,
    Unreadable::Cluster,
    Unreadable::MnftIssuer,
    Unreadable::MnftClass,
    Unreadable::MnftToken,
    Unreadable::BitCell,
];

/// `case`'s item (`owner`'s) and a cell under the item's own type script
/// (so of its id) with the data the case's unreadable cell carries.
fn item_and_same_id_unreadable(
    case: Unreadable,
    owner: u8,
) -> ((CellOutput, String), (CellOutput, String)) {
    let UnreadableCase {
        item, unreadable, ..
    } = unreadable_case(case);
    let readable = item(owner);
    let same_id = (
        CellOutput {
            type_: readable.0.type_.clone(),
            ..unreadable.0
        },
        unreadable.1,
    );
    (readable, same_id)
}

/// `case`'s setup block (an m-NFT token's class) and the genesis: the chain
/// the R6 shapes start from, with `funds` funding cells.
fn shape_start(case: Unreadable, funds: u8) -> ChainBuilder {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let UnreadableCase { setup, .. } = unreadable_case(case);
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..funds).map(|i| plain(FUND, 0x20 + i)).collect(),
    );
    let setup_capacity: u64 = 500 * setup.len() as u64;
    let mut setup_outputs = setup;
    setup_outputs.push(plain(FUND - setup_capacity - 1, 0x21));
    chain.push(
        t(1),
        vec![tx(0x0101, vec![funding(0)], setup_outputs, vec![])],
    );
    chain
}

/// R6, created and spent in one block: block 2 holds the transaction that
/// creates the item and the unreadable cell beside it and the one that
/// spends both (the item moves, the cell's capacity goes to a plain cell).
fn created_and_spent_in_one_block_chain(case: Unreadable) -> Vec<BlockResponseWithCycles> {
    let UnreadableCase {
        item,
        unreadable,
        witnesses,
        ..
    } = unreadable_case(case);
    let mut chain = shape_start(case, 2);
    chain.push(
        T_EVENING + 20 * MINUTE,
        vec![
            tx(
                0x0201,
                vec![funding(1)],
                vec![item(0x01), unreadable, plain(FUND - 1_001, 0x20)],
                witnesses.clone(),
            ),
            tx(
                0x0202,
                vec![input(tx_hash(0x0201), 0), input(tx_hash(0x0201), 1)],
                vec![item(0x02), plain(499, 0x01)],
                witnesses,
            ),
        ],
    );
    chain.blocks
}

#[tokio::test]
async fn an_unreadable_cell_and_an_item_created_and_spent_in_one_block_are_written_alike() {
    for case in UNREADABLE_CASES {
        let chain = created_and_spent_in_one_block_chain(case);
        assert_written_alike_everywhere(&format!("{case:?}"), &chain).await;
        let (bulk, per_block, one_batch) = on_three_ways(&chain, 2).await.unwrap();
        for (path, store) in [
            ("bulk", &bulk.domain),
            ("live, a block per batch", &per_block.domain),
            ("live, one batch", &one_batch.domain),
        ] {
            assert_eq!(
                unindexed_markers(store),
                vec![unindexed_marker_key(tx_hash(0x0201), 1)],
                "{case:?}, {path}: the marker of the unreadable cell, kept after its spend"
            );
        }
    }
}

/// R6, an unreadable cell and a readable item of the SAME id in one
/// transaction: 2 creates both (the item output 0), 3 spends both (the item
/// moves to 0x02, the other cell's capacity to a plain cell), 4 burns the
/// item. The item's rows are those of the item alone at every tip; the other
/// cell carries the marker.
fn same_id_chain(case: Unreadable, with_unreadable: bool) -> Vec<BlockResponseWithCycles> {
    let UnreadableCase {
        item, witnesses, ..
    } = unreadable_case(case);
    let (_, same_id) = item_and_same_id_unreadable(case, 0x01);
    let beside = if with_unreadable {
        same_id
    } else {
        (
            CellOutput {
                type_: None,
                ..same_id.0
            },
            same_id.1,
        )
    };
    let mut chain = shape_start(case, 2);
    chain.push(
        T_EVENING + 20 * MINUTE,
        vec![tx(
            0x0201,
            vec![funding(1)],
            vec![item(0x01), beside, plain(FUND - 1_001, 0x20)],
            witnesses.clone(),
        )],
    );
    chain.push(
        T_EVENING + 30 * MINUTE,
        vec![tx(
            0x0301,
            vec![input(tx_hash(0x0201), 0), input(tx_hash(0x0201), 1)],
            vec![item(0x02), plain(499, 0x01)],
            witnesses,
        )],
    );
    chain.push(
        T_EVENING + 40 * MINUTE,
        vec![tx(
            0x0401,
            vec![input(tx_hash(0x0301), 0)],
            vec![plain(499, 0x02)],
            vec![],
        )],
    );
    chain.blocks
}

#[tokio::test]
async fn an_unreadable_cell_of_the_items_own_id_beside_it_is_written_alike_and_leaves_its_rows() {
    for case in SAME_ID_CASES {
        let chain = same_id_chain(case, true);
        assert_written_alike_everywhere(&format!("{case:?}"), &chain).await;
        let alone = same_id_chain(case, false);
        for tip in 2..chain.len() {
            let (bulk, per_block, one_batch) = on_three_ways(&chain, tip).await.unwrap();
            let (alone_bulk, ..) = on_three_ways(&alone, tip).await.unwrap();
            for (path, store) in [
                ("bulk", &bulk.domain),
                ("live, a block per batch", &per_block.domain),
                ("live, one batch", &one_batch.domain),
            ] {
                compare_dumps(
                    &item_rows(store),
                    &item_rows(&alone_bulk.domain),
                    &format!("{case:?}, tip {tip}, {path}: the item's rows vs the item alone"),
                )
                .unwrap_or_else(|report| panic!("{report}"));
                assert_eq!(
                    unindexed_markers(store),
                    vec![unindexed_marker_key(tx_hash(0x0201), 1)],
                    "{case:?}, tip {tip}, {path}"
                );
            }
        }
    }
}

/// R6, a readable item spent into an unreadable cell of its type script,
/// and the reverse: 2 creates the item (0x01); 3 spends it into a cell of its
/// type script its read refuses (0x02); 4 spends that cell into the item again
/// (0x03); 5 burns the item.
fn item_into_unreadable_and_back_chain(case: Unreadable) -> Vec<BlockResponseWithCycles> {
    let UnreadableCase {
        item, witnesses, ..
    } = unreadable_case(case);
    let (_, same_id) = item_and_same_id_unreadable(case, 0x02);
    let mut chain = shape_start(case, 2);
    chain.push(
        T_EVENING + 20 * MINUTE,
        vec![tx(
            0x0201,
            vec![funding(1)],
            vec![item(0x01), plain(FUND - 501, 0x20)],
            witnesses.clone(),
        )],
    );
    chain.push(
        T_EVENING + 30 * MINUTE,
        vec![tx(
            0x0301,
            vec![input(tx_hash(0x0201), 0)],
            vec![same_id],
            vec![],
        )],
    );
    chain.push(
        T_EVENING + 40 * MINUTE,
        vec![tx(
            0x0401,
            vec![input(tx_hash(0x0301), 0)],
            vec![item(0x03)],
            witnesses,
        )],
    );
    chain.push(
        T_EVENING + 50 * MINUTE,
        vec![tx(
            0x0501,
            vec![input(tx_hash(0x0401), 0)],
            vec![plain(499, 0x03)],
            vec![],
        )],
    );
    chain.blocks
}

#[tokio::test]
async fn an_item_spent_into_an_unreadable_cell_of_its_script_and_back_is_written_alike() {
    for case in SAME_ID_CASES {
        assert_written_alike_everywhere(
            &format!("{case:?}"),
            &item_into_unreadable_and_back_chain(case),
        )
        .await;
    }
}

/// R6, P3c on both paths: 1 a cluster cell its read cannot read (no row,
/// the marker); 2 a readable Spore naming it; 3 the Spore moves; 4 it burns.
/// The live path writes the Spore of a cluster with no row as the bulk sync
/// does, whole.
fn spore_of_a_rowless_cluster_chain() -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let cluster = [0x6a; 32];
    let spore_type = create_spore_type_script(&[0x6b; 32]);
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..2).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    chain.push(
        t(1),
        vec![tx(
            0x0101,
            vec![funding(0)],
            vec![
                typed(500, 0x01, create_cluster_type_script(&cluster), &[1, 2, 3]),
                plain(FUND - 501, 0x20),
            ],
            vec![],
        )],
    );
    let spore = |owner: u8| {
        typed(
            500,
            owner,
            spore_type.clone(),
            &create_spore_data("text/plain", b"of no row", Some(&cluster)),
        )
    };
    chain.push(
        t(2),
        vec![tx(
            0x0201,
            vec![funding(1)],
            vec![spore(0x01), plain(FUND - 501, 0x21)],
            vec![],
        )],
    );
    chain.push(
        t(3),
        vec![tx(
            0x0301,
            vec![input(tx_hash(0x0201), 0)],
            vec![spore(0x02)],
            vec![],
        )],
    );
    chain.push(
        t(4),
        vec![tx(
            0x0401,
            vec![input(tx_hash(0x0301), 0)],
            vec![plain(499, 0x02)],
            vec![],
        )],
    );
    chain.blocks
}

#[tokio::test]
async fn a_spore_of_a_cluster_with_no_row_is_written_alike_by_the_live_path_whole() {
    let chain = spore_of_a_rowless_cluster_chain();
    assert_written_alike_everywhere("P3c", &chain).await;
    let (bulk, per_block, _) = on_three_ways(&chain, 2).await.unwrap();
    for (path, store) in [("bulk", &bulk.domain), ("live", &per_block.domain)] {
        let spore = store
            .get_spore(&[0x6b; 32])
            .unwrap()
            .expect("the Spore's row");
        assert_eq!(
            spore.collection_id.as_deref(),
            Some([0x6a; 32].as_slice()),
            "{path}: the Spore names the cluster with no row"
        );
        assert!(store.get_spore(&[0x6a; 32]).unwrap().is_none(), "{path}");
    }
}

/// One event of the two class cells of ONE class id (R6): cell A under the
/// class's `type` reference, cell B under its binary by `data1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClassEvent {
    Create(char),
    /// The cell handed over to a new owner, its data updated.
    HandOver(char),
    Burn(char),
}

/// Every order of create, create, hand-over, burn, burn over the two cells
/// (each cell created before it is handed over or burned; the hand-over of
/// one of them, before its burn): 20 orders.
fn class_event_orders() -> Vec<Vec<ClassEvent>> {
    fn extend(
        so_far: &mut Vec<ClassEvent>,
        left: &mut Vec<ClassEvent>,
        out: &mut Vec<Vec<ClassEvent>>,
    ) {
        if left.is_empty() {
            out.push(so_far.clone());
            return;
        }
        for i in 0..left.len() {
            let event = left[i];
            let ready = match event {
                ClassEvent::Create(_) => true,
                ClassEvent::HandOver(c) => so_far.contains(&ClassEvent::Create(c)),
                ClassEvent::Burn(c) => {
                    so_far.contains(&ClassEvent::Create(c))
                        && !left.contains(&ClassEvent::HandOver(c))
                }
            };
            if ready {
                left.remove(i);
                so_far.push(event);
                extend(so_far, left, out);
                so_far.pop();
                left.insert(i, event);
            }
        }
    }
    let mut out = Vec::new();
    for handed in ['A', 'B'] {
        let mut left = vec![
            ClassEvent::Create('A'),
            ClassEvent::Create('B'),
            ClassEvent::HandOver(handed),
            ClassEvent::Burn('A'),
            ClassEvent::Burn('B'),
        ];
        extend(&mut Vec::new(), &mut left, &mut out);
    }
    out.sort_by_key(|order| format!("{order:?}"));
    out.dedup();
    out
}

/// The chain of one order: block n + 1 is event n, one transaction each
/// (tag 0x0n01), every created class cell its output 0.
fn class_order_chain(order: &[ClassEvent]) -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let issuer = [0x6c; 20];
    let class = |cell: char, owner: u8, issued: u32| {
        let script = if cell == 'A' {
            create_mnft_class_type_script(&issuer, 0)
        } else {
            mnft_class_by_binary(&issuer, 0)
        };
        typed(
            500,
            owner,
            script,
            &create_mnft_class_data(10, issued, 0, &format!("Class {cell}"), "one id"),
        )
    };
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..2).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    let mut live: std::collections::HashMap<char, [u8; 32]> = Default::default();
    let mut funds = 0u32;
    for (n, event) in order.iter().enumerate() {
        let tag = 0x0101 + 0x0100 * n as u16;
        let block = (n + 1) as u64;
        let transaction = match *event {
            ClassEvent::Create(cell) => {
                funds += 1;
                tx(
                    tag,
                    vec![funding(funds - 1)],
                    vec![class(cell, 0x01, 0), plain(FUND - 501, 0x20)],
                    vec![],
                )
            }
            ClassEvent::HandOver(cell) => tx(
                tag,
                vec![input(live[&cell], 0)],
                vec![class(cell, 0x02, 1)],
                vec![],
            ),
            ClassEvent::Burn(cell) => tx(
                tag,
                vec![input(live[&cell], 0)],
                vec![plain(499, 0x03)],
                vec![],
            ),
        };
        match *event {
            ClassEvent::Create(cell) | ClassEvent::HandOver(cell) => {
                live.insert(cell, tx_hash(tag));
            }
            ClassEvent::Burn(cell) => {
                live.remove(&cell);
            }
        }
        chain.push(t(block), vec![transaction]);
    }
    chain.blocks
}

/// R6: the two class cells of one class id in every order of create,
/// create, hand-over, burn, burn: the two paths write the same store at the
/// tip and the parser ahead of the writer changes nothing; every block of the
/// order rolls back byte for byte, from block 0 (re-sync round E, round 4,
/// J5: the forks started at 1).
#[tokio::test]
async fn two_class_cells_of_one_id_in_every_order_are_written_alike() {
    let orders = class_event_orders();
    assert_eq!(orders.len(), 20, "{orders:?}");
    for order in orders {
        let chain = class_order_chain(&order);
        let last = chain.len() - 1;
        let (bulk, per_block, one_batch) = on_three_ways(&chain, last)
            .await
            .unwrap_or_else(|stops| panic!("{order:?}: {stops}"));
        for (shape, live) in [
            ("a block per batch", &per_block),
            ("the chain in one batch", &one_batch),
        ] {
            compare_dumps(
                &rows_both_paths_write(&live.domain),
                &rows_both_paths_write(&bulk.domain),
                &format!("{order:?}: live ({shape}) vs the bulk sync"),
            )
            .unwrap_or_else(|report| panic!("{report}"));
        }
        let forks: Vec<usize> = (0..last).collect();
        assert_rollback_properties(&chain, &single_block_plan(chain.len()), last, &forks).await;
    }
}

/// R6, the foreign-issuer route: an "issuer" under anyone's own type script
/// whose hash starts with the class id's 20 bytes (the class contract's
/// `check_issuer_id` asks no more), an ordinary cell here. 1 the foreign
/// issuer; 2 it issues class cell A; 3 it issues class cell B of the same id;
/// 4 A issues token 0; 5 B issues token 0; 6, 7 the two token cells burn;
/// 8, 9 the two class cells burn.
fn foreign_issuer_chain() -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let foreign = Script {
        code_hash: format!("0x{}", hex::encode([0x6d; 32])),
        hash_type: "type".to_string(),
        args: "0x01".to_string(),
    };
    let hash = ckbadger_indexer::parser::ScriptParser::compute_script_hash(&foreign);
    let issuer: [u8; 20] = hash[..20].try_into().unwrap();
    let mut class_id = issuer.to_vec();
    class_id.extend_from_slice(&0u32.to_le_bytes());
    let foreign_cell = |count: u32| typed(500, 0x05, foreign.clone(), &count.to_be_bytes());
    let class = |owner: u8, issued: u32| {
        typed(
            500,
            owner,
            create_mnft_class_type_script(&issuer, 0),
            &create_mnft_class_data(10, issued, 0, "Foreign", "issued by no issuer cell"),
        )
    };
    let token = |owner: u8| {
        typed(
            500,
            owner,
            create_mnft_token_type_script(&class_id, 0),
            &create_mnft_token_data(&[0u8; 8], 0, 0),
        )
    };
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..6).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    chain.push(
        t(1),
        vec![tx(
            0x0101,
            vec![funding(0)],
            vec![foreign_cell(0), plain(FUND - 501, 0x20)],
            vec![],
        )],
    );
    chain.push(
        t(2),
        vec![tx(
            0x0201,
            vec![input(tx_hash(0x0101), 0), funding(1)],
            vec![foreign_cell(1), class(0x01, 0), plain(FUND - 501, 0x21)],
            vec![],
        )],
    );
    chain.push(
        t(3),
        vec![tx(
            0x0301,
            vec![input(tx_hash(0x0201), 0), funding(2)],
            vec![foreign_cell(1), class(0x02, 0), plain(FUND - 501, 0x22)],
            vec![],
        )],
    );
    for (block, tag, class_tag, owner, fund) in [
        (4u64, 0x0401u16, 0x0201u16, 0x03u8, 3u32),
        (5, 0x0501, 0x0301, 0x04, 4),
    ] {
        chain.push(
            t(block),
            vec![tx(
                tag,
                vec![input(tx_hash(class_tag), 1), funding(fund)],
                vec![class(owner - 2, 1), token(owner), plain(FUND - 501, 0x23)],
                vec![],
            )],
        );
    }
    for (block, tag, spent) in [
        (6u64, 0x0601u16, (0x0401u16, 1u32)),
        (7, 0x0701, (0x0501, 1)),
        (8, 0x0801, (0x0401, 0)),
        (9, 0x0901, (0x0501, 0)),
    ] {
        chain.push(
            t(block),
            vec![tx(
                tag,
                vec![input(tx_hash(spent.0), spent.1)],
                vec![plain(499, 0x06)],
                vec![],
            )],
        );
    }
    chain.blocks
}

#[tokio::test]
async fn the_foreign_issuer_route_is_written_alike_by_both_sync_paths() {
    let chain = foreign_issuer_chain();
    assert_written_alike_everywhere("foreign issuer", &chain).await;
    let (bulk, per_block, _) = on_three_ways(&chain, 5).await.unwrap();
    let hash = ckbadger_indexer::parser::ScriptParser::compute_script_hash(&Script {
        code_hash: format!("0x{}", hex::encode([0x6d; 32])),
        hash_type: "type".to_string(),
        args: "0x01".to_string(),
    });
    for (path, store) in [("bulk", &bulk.domain), ("live", &per_block.domain)] {
        assert!(
            store.get_mnft(&hash[..20]).unwrap().is_none(),
            "{path}: the foreign issuer is no m-NFT issuer row"
        );
        let mut class_id = hash[..20].to_vec();
        class_id.extend_from_slice(&0u32.to_le_bytes());
        assert!(
            store.get_mnft(&class_id).unwrap().is_some(),
            "{path}: the class row"
        );
    }
}

// ---------------------------------------------------------------------------
// Round C, rule 4: the `.cell` namespace is a fact of the network
// ---------------------------------------------------------------------------

/// A well-formed `.cell` name `label` under the TESTNET namespace on this
/// mainnet chain, beside the network's own names.
fn foreign_name(capacity_ckb: u64, label: &str, owner: [u8; 20]) -> (CellOutput, String) {
    dotcell_name_under(DOTCELL_NAMESPACE, capacity_ckb, label, owner)
}

/// `foreign_first`: 1 the foreign `alice`, 2 the network's `alice`;
/// otherwise the network's first. 3: the foreign cell spent; 4: the
/// network's `alice` moved to owner 0x0b. `with_foreign` false makes the
/// chain without the foreign name (the same cell under no type script).
fn foreign_namespace_chain(
    foreign_first: bool,
    with_foreign: bool,
) -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let foreign = {
        let (cell, bytes) = foreign_name(300, "alice", [0x0c; 20]);
        if with_foreign {
            (cell, bytes)
        } else {
            (
                CellOutput {
                    type_: None,
                    ..cell
                },
                bytes,
            )
        }
    };
    let real = dotcell_name_under(DOTCELL_NAMESPACE_MAINNET, 300, "alice", [0x0a; 20]);
    let (first, second) = if foreign_first {
        ((0x0101u16, foreign), (0x0201u16, real))
    } else {
        ((0x0101u16, real), (0x0201u16, foreign))
    };
    let foreign_tx = if foreign_first { 0x0101 } else { 0x0201 };
    let real_tx = if foreign_first { 0x0201 } else { 0x0101 };
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..2).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    for (n, (tag, cell)) in [(1u64, first), (2, second)] {
        chain.push(
            t(n),
            vec![tx(
                tag,
                vec![funding(n as u32 - 1)],
                vec![cell, plain(FUND - 301, 0x20 + n as u8)],
                vec![witness_with_records(&[0, 0]), "0x".to_string()],
            )],
        );
    }
    chain.push(
        t(3),
        vec![tx(
            0x0301,
            vec![input(tx_hash(foreign_tx), 0)],
            vec![plain(299, 0x0c)],
            vec![],
        )],
    );
    chain.push(
        t(4),
        vec![tx(
            0x0401,
            vec![input(tx_hash(real_tx), 0)],
            vec![dotcell_name_under(
                DOTCELL_NAMESPACE_MAINNET,
                299,
                "alice",
                [0x0b; 20],
            )],
            vec![witness_with_records(&[0, 0])],
        )],
    );
    chain.blocks
}

/// Rule 4 (K2): a Cells Account cell under type args that are not the
/// network's `.cell` namespace is no name: an ordinary cell with the marker.
/// Both sync paths took the first namespace they saw for THE namespace and
/// stopped at any other ("a second .cell namespace appeared"), and a foreign
/// cell seen first stopped the real ones. Either order: no path stops, both
/// write the same store, and the real name's rows are those of the chain
/// without the foreign cell.
#[tokio::test]
async fn a_dotcell_cell_under_another_namespace_is_an_ordinary_cell_on_both_sync_paths() {
    for foreign_first in [false, true] {
        let foreign_tx = if foreign_first { 0x0101 } else { 0x0201 };
        for tip in [2usize, 4] {
            let what = format!("foreign first: {foreign_first}, tip {tip}");
            let (bulk, per_block, one_batch) =
                on_three_ways(&foreign_namespace_chain(foreign_first, true), tip)
                    .await
                    .unwrap_or_else(|stops| panic!("{what}: {stops}"));
            let (alone_bulk, _, _) =
                on_three_ways(&foreign_namespace_chain(foreign_first, false), tip)
                    .await
                    .unwrap_or_else(|stops| panic!("{what}, without the foreign cell: {stops}"));
            for (shape, live) in [
                ("a block per batch", &per_block),
                ("the chain in one batch", &one_batch),
            ] {
                compare_dumps(
                    &rows_both_paths_write(&live.domain),
                    &rows_both_paths_write(&bulk.domain),
                    &format!("{what}: live ({shape}) vs the bulk sync"),
                )
                .unwrap_or_else(|report| panic!("{report}"));
            }
            compare_dumps(
                &item_rows(&bulk.domain),
                &item_rows(&alone_bulk.domain),
                &format!("{what}: the real name's rows beside the foreign cell vs without it"),
            )
            .unwrap_or_else(|report| panic!("{report}"));
            assert_eq!(
                unindexed_markers(&bulk.domain),
                vec![unindexed_marker_key(tx_hash(foreign_tx), 0)],
                "{what}: the foreign cell carries the marker"
            );
        }
        let chain = foreign_namespace_chain(foreign_first, true);
        assert_rollback_properties(&chain, &single_block_plan(chain.len()), 4, &[3, 2, 1]).await;
    }
}

// ---------------------------------------------------------------------------
// Re-sync round D: an identity row is keyed by its standard and its id
// ---------------------------------------------------------------------------

/// The label both items of one id carry: the `.bit` account `alice.bit` and
/// the `.cell` sub-name `alice` under the name `bit` (label `alice.bit`).
const SHARED_LABEL: &str = "alice.bit";

/// The id the two items share, by construction (`blake2b(label)[..20]` for
/// both standards).
fn shared_id() -> [u8; 20] {
    DotCellParser::derive_id(SHARED_LABEL)
}

/// The `identity_data` row of `standard`'s item `id`, decoded, or `None`.
fn identity_entry(
    store: &CkbadgerStore,
    standard: ckbadger_store::types::IdentityStandard,
    id: &[u8],
) -> Option<ckbadger_store::types::IdentityEntry> {
    store.get_identity(standard, id).unwrap()
}

/// Which of the two items of [`shared_id`] an event moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SharedItem {
    Dotbit,
    Dotcell,
}

impl SharedItem {
    fn standard(self) -> ckbadger_store::types::IdentityStandard {
        match self {
            Self::Dotbit => ckbadger_store::types::IdentityStandard::DotBit,
            Self::Dotcell => ckbadger_store::types::IdentityStandard::DotCell,
        }
    }

    fn other(self) -> Self {
        match self {
            Self::Dotbit => Self::Dotcell,
            Self::Dotcell => Self::Dotbit,
        }
    }
}

/// What a block of a shared-id chain does to one of the two items.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SharedEvent {
    /// Created (the first registration, or a later one of a burnt item).
    Create(SharedItem),
    /// Spent into its own cell under a new owner.
    Transfer(SharedItem),
    /// Spent into a plain cell.
    Burn(SharedItem),
}

impl SharedEvent {
    fn item(self) -> SharedItem {
        match self {
            Self::Create(item) | Self::Transfer(item) | Self::Burn(item) => item,
        }
    }
}

/// The events of [`shared_id_chain`], block 1 on. `first` is created first;
/// when `first_live` is false it is burnt before the other is created and
/// registered again after it. Every block moves one item.
fn shared_id_events(first: SharedItem, first_live: bool) -> Vec<SharedEvent> {
    let second = first.other();
    let mut events = vec![SharedEvent::Create(first)];
    if first_live {
        events.push(SharedEvent::Create(second));
    } else {
        events.push(SharedEvent::Burn(first));
        events.push(SharedEvent::Create(second));
        events.push(SharedEvent::Create(first));
    }
    events.extend([
        SharedEvent::Transfer(first),
        SharedEvent::Transfer(second),
        SharedEvent::Burn(first),
        SharedEvent::Burn(second),
    ]);
    events
}

/// The `.bit` account cell of [`shared_id`] under `owner`.
fn shared_dotbit_cell(capacity_ckb: u64, owner: u8) -> (CellOutput, String) {
    // It commits to its DAS witness's entity (round 3).
    typed(
        capacity_ckb,
        owner,
        dotbit_type(),
        &dotbit_data_of(
            shared_id(),
            &encode_dotbit_account_cell_witness(&shared_id(), SHARED_LABEL),
        ),
    )
}

/// The `.cell` name of [`SHARED_LABEL`] owned by `owner`.
fn shared_dotcell_cell(capacity_ckb: u64, owner: u8) -> (CellOutput, String) {
    dotcell_name(capacity_ckb, SHARED_LABEL, [owner; 20])
}

/// The owners of the two items, before and after their transfer.
const SHARED_DOTBIT_OWNERS: [u8; 2] = [0x41, 0x42];
const SHARED_DOTCELL_OWNERS: [u8; 2] = [0x51, 0x52];

/// A chain of [`shared_id_events`]: block n (n ≥ 1) does event n-1 in one
/// transaction (tag `0x0100 * n + 1`). A `.bit` creation carries the DAS
/// witness naming the account; every `.cell` output its records witness at
/// its own index.
fn shared_id_chain(first: SharedItem, first_live: bool) -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let events = shared_id_events(first, first_live);
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..4).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    let mut funding_index = 0u32;
    // Each item's live cell: (tx tag, capacity).
    let mut live: BTreeMap<&'static str, (u16, u64)> = BTreeMap::new();
    let key = |item: SharedItem| match item {
        SharedItem::Dotbit => "dotbit",
        SharedItem::Dotcell => "dotcell",
    };
    for (index, event) in events.iter().enumerate() {
        let n = index as u64 + 1;
        let tag = 0x0100 * n as u16 + 1;
        let (inputs, outputs, witnesses) = match *event {
            SharedEvent::Create(item) => {
                let funding_input = funding(funding_index);
                funding_index += 1;
                let (cell, witnesses) = match item {
                    SharedItem::Dotbit => (
                        shared_dotbit_cell(1_000, SHARED_DOTBIT_OWNERS[0]),
                        vec![encode_dotbit_account_cell_witness(
                            &shared_id(),
                            SHARED_LABEL,
                        )],
                    ),
                    SharedItem::Dotcell => (
                        shared_dotcell_cell(1_000, SHARED_DOTCELL_OWNERS[0]),
                        vec![witness_with_records(&[0, 0]), "0x".to_string()],
                    ),
                };
                live.insert(key(item), (tag, 1_000));
                (
                    vec![funding_input],
                    vec![cell, plain(FUND - 1_001, 0x30 + n as u8)],
                    witnesses,
                )
            }
            SharedEvent::Transfer(item) => {
                let (from, capacity) = live[key(item)];
                let (cell, witnesses) = match item {
                    SharedItem::Dotbit => (
                        shared_dotbit_cell(capacity - 1, SHARED_DOTBIT_OWNERS[1]),
                        vec![encode_dotbit_account_cell_witness(
                            &shared_id(),
                            SHARED_LABEL,
                        )],
                    ),
                    SharedItem::Dotcell => (
                        shared_dotcell_cell(capacity - 1, SHARED_DOTCELL_OWNERS[1]),
                        vec![witness_with_records(&[0, 0])],
                    ),
                };
                live.insert(key(item), (tag, capacity - 1));
                (vec![input(tx_hash(from), 0)], vec![cell], witnesses)
            }
            SharedEvent::Burn(item) => {
                let (from, capacity) = live.remove(key(item)).expect("a live item to burn");
                (
                    vec![input(tx_hash(from), 0)],
                    vec![plain(capacity - 1, 0x3f)],
                    vec![],
                )
            }
        };
        chain.push(t(n), vec![tx(tag, inputs, outputs, witnesses)]);
    }
    chain.blocks
}

/// The rows of `item`'s standard in a dump: its `identity_data` rows (the
/// standard's key byte), its out point rows (`.bit`: kind 0x04 in both
/// out-point CFs; `.cell`: kind 0x01 by out point, the only kind-0x01 item of
/// these chains, and its own kind 0x08 by id, re-sync round D, round 2, R5),
/// the `.cell` owner index, and every row keyed by its collection (the
/// sentinel, and for the `.cell` name its parent's padded id): aggregate,
/// members, owner counts, activity feed and days, hourly and daily
/// statistics.
fn shared_item_rows(dump: &Dump, item: SharedItem) -> Dump {
    let standard = item.standard();
    let sentinel = standard.sentinel_collection_id();
    let parent = keys::pad_id_32(&DotCellParser::derive_id("bit"));
    dump.iter()
        .filter(|((cf, key), _)| {
            if !ITEM_ROW_CFS.contains(cf) {
                return false;
            }
            if *cf == ckbadger_store::CF_IDENTITY_DATA {
                return key.first()
                    == Some(&ckbadger_store::types::identity_standard_key_byte(standard));
            }
            if *cf == ckbadger_store::CF_OBJECT_OUTPOINTS {
                return key.first()
                    == Some(match item {
                        SharedItem::Dotbit => &keys::object_outpoint_kind::DOTBIT_ACCOUNT,
                        SharedItem::Dotcell => &keys::object_outpoint_kind::SPORE_ITEM,
                    });
            }
            if *cf == ckbadger_store::CF_OBJECT_OUTPOINT_BY_ID {
                return key.first()
                    == Some(match item {
                        SharedItem::Dotbit => &keys::object_outpoint_kind::DOTBIT_ACCOUNT,
                        SharedItem::Dotcell => &keys::object_outpoint_kind::DOTCELL_NAME,
                    });
            }
            if *cf == ckbadger_store::CF_DOTCELL_NAME_BY_OWNER {
                return item == SharedItem::Dotcell;
            }
            key.windows(32).any(|window| {
                window == sentinel.as_slice()
                    || (item == SharedItem::Dotcell && window == parent.as_slice())
            })
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// What the store must say of `item` after `events` (the chain's blocks to
/// the tip): `None` before its creation, else whether it is live and its
/// owner's index (0 before its transfer, 1 after).
fn shared_item_state(events: &[SharedEvent], item: SharedItem) -> Option<(bool, usize)> {
    let mut state = None;
    for event in events.iter().filter(|event| event.item() == item) {
        state = Some(match event {
            SharedEvent::Create(_) => (true, 0),
            SharedEvent::Transfer(_) => (true, 1),
            SharedEvent::Burn(_) => (false, state.map_or(0, |(_, owner)| owner)),
        });
    }
    state
}

/// The rows a store holds for the two items at a tip, against what the events
/// to the tip say: each item's row under its own standard (live or not, its
/// name, its owner), no row under the two other standards, each collection's
/// counts.
fn assert_shared_id_rows(what: &str, store: &CkbadgerStore, events: &[SharedEvent]) {
    use ckbadger_store::types::{IdentityExtra, IdentityStandard};
    let id = shared_id();
    for standard in [IdentityStandard::DidCkb, IdentityStandard::BitCell] {
        assert!(
            identity_entry(store, standard, &id).is_none(),
            "{what}: no {standard:?} row of the id"
        );
    }
    let mut rows = 0;
    for item in [SharedItem::Dotbit, SharedItem::Dotcell] {
        let standard = item.standard();
        let entry = identity_entry(store, standard, &id);
        let agg = store
            .get_identity_collection_aggregate(standard.sentinel_collection_id())
            .unwrap();
        let Some((live, owner)) = shared_item_state(events, item) else {
            assert!(
                entry.is_none(),
                "{what}: no {item:?} row before its creation"
            );
            assert!(agg.is_none(), "{what}: no {item:?} collection before it");
            continue;
        };
        rows += 1;
        let entry = entry.unwrap_or_else(|| panic!("{what}: the {item:?} row of the id"));
        assert_eq!(entry.standard, standard, "{what}: {item:?}");
        assert_eq!(entry.is_live, live, "{what}: {item:?} live");
        let agg = agg.unwrap_or_else(|| panic!("{what}: the {item:?} collection"));
        assert_eq!(
            (agg.total_count, agg.live_count, agg.holders_count),
            (1, i64::from(live), i64::from(live)),
            "{what}: the {item:?} collection counts its one item"
        );
        match item {
            SharedItem::Dotbit => {
                assert_eq!(entry.name.as_deref(), Some(SHARED_LABEL), "{what}");
                assert!(
                    matches!(entry.extra, IdentityExtra::DotBit { .. }),
                    "{what}: {:?}",
                    entry.extra
                );
                let expected_owner = live.then(|| {
                    ckbadger_indexer::parser::ScriptParser::compute_script_hash(&lock(
                        SHARED_DOTBIT_OWNERS[owner],
                    ))
                    .to_vec()
                });
                assert_eq!(entry.owner_lock_hash, expected_owner, "{what}: .bit owner");
            }
            SharedItem::Dotcell => {
                assert_eq!(
                    entry.name.as_deref(),
                    Some("alice.bit.cell"),
                    "{what}: the .cell name"
                );
                let IdentityExtra::DotCell {
                    owner: stored_owner,
                    label,
                    parent_id,
                    ..
                } = &entry.extra
                else {
                    panic!("{what}: {:?}", entry.extra)
                };
                assert_eq!(label, SHARED_LABEL, "{what}");
                assert_eq!(
                    *parent_id,
                    Some(DotCellParser::derive_id("bit")),
                    "{what}: a sub-name of bit"
                );
                assert_eq!(
                    stored_owner.as_bytes(),
                    [SHARED_DOTCELL_OWNERS[owner]; 20],
                    "{what}: .cell owner"
                );
            }
        }
    }
    assert_eq!(
        store.list_identities(usize::MAX).unwrap().len(),
        rows,
        "{what}: one identity row an item"
    );
}

/// One shape of the shared id: neither sync path stops at any tip; the bulk
/// sync and the live path (a block a batch, the chain in one batch, every cut
/// of the plan, the parser ahead of the writer) write one store; each item's
/// row is under its own standard; at every block the rows of the item the
/// block does not move are byte for byte those of the block before, and the
/// rows of the one it moves change; every block rolls back byte for byte and
/// replays to the same store.
async fn assert_shared_id_shape(first: SharedItem, first_live: bool) {
    let name = format!(
        "{first:?} first, {}",
        if first_live {
            "live when the other is created"
        } else {
            "burnt before the other is created"
        }
    );
    let chain = shared_id_chain(first, first_live);
    let events = shared_id_events(first, first_live);
    let last = chain.len() - 1;
    let mut previous: Option<Dump> = None;
    for tip in 1..=last {
        let (bulk, per_block, one_batch) = on_three_ways(&chain, tip)
            .await
            .unwrap_or_else(|stops| panic!("{name}, tip {tip}: {stops}"));
        assert_three_ways_write_one_store_at(
            &format!("{name}, tip {tip}: "),
            &bulk,
            &per_block,
            &one_batch,
        );
        for plan_cut in 2..=last {
            let live = open_stores();
            sync_prefix(&live, &chain, &chunked_plan(chain.len(), plan_cut), 0, tip).await;
            compare_dumps(
                &rows_both_paths_write(&live.domain),
                &rows_both_paths_write(&bulk.domain),
                &format!("{name}, tip {tip}: live ({plan_cut} blocks a batch) vs the bulk sync"),
            )
            .unwrap_or_else(|report| panic!("{report}"));
        }
        for (path, store) in [
            ("bulk", &bulk.domain),
            ("live, a block a batch", &per_block.domain),
            ("live, one batch", &one_batch.domain),
        ] {
            assert_shared_id_rows(&format!("{name}, tip {tip}, {path}"), store, &events[..tip]);
        }
        let dump = dump_domain(&bulk.domain);
        let moved = events[tip - 1].item();
        if let Some(before) = &previous {
            assert_eq!(
                shared_item_rows(&dump, moved.other()),
                shared_item_rows(before, moved.other()),
                "{name}, tip {tip} ({:?}): the {:?} rows do not move",
                events[tip - 1],
                moved.other()
            );
            assert_ne!(
                shared_item_rows(&dump, moved),
                shared_item_rows(before, moved),
                "{name}, tip {tip} ({:?}): the {moved:?} rows move",
                events[tip - 1]
            );
        }
        previous = Some(dump);
    }
    let forks: Vec<usize> = (0..last).collect();
    assert_rollback_properties(&chain, &single_block_plan(chain.len()), last, &forks).await;
}

/// Rules 1 and 2: the `.bit` account `alice.bit`, then the `.cell` sub-name
/// `alice` under `bit` while the account is live. RED at 4535d291: both sync
/// paths stopped at the name ("identity id 0x631b…b044 already used by
/// standard dotbit — dotcell id collision").
#[tokio::test]
async fn a_dotbit_account_then_a_dotcell_name_of_its_id_are_two_items_on_both_sync_paths() {
    assert_shared_id_shape(SharedItem::Dotbit, true).await;
}

/// The `.cell` name first, live; then the `.bit` account. RED at 4535d291:
/// the bulk sync stopped at the account ("identity action missing prior
/// owner": it took the name's row for the account's), and so did the live
/// path.
#[tokio::test]
async fn a_dotcell_name_then_a_dotbit_account_of_its_id_are_two_items_on_both_sync_paths() {
    assert_shared_id_shape(SharedItem::Dotcell, true).await;
}

/// The `.bit` account burnt before the name is created, then registered
/// again. RED at 4535d291: the name stopped both paths ("dotcell id
/// collision").
#[tokio::test]
async fn a_burnt_dotbit_account_and_a_dotcell_name_of_its_id_are_two_items_on_both_sync_paths() {
    assert_shared_id_shape(SharedItem::Dotbit, false).await;
}

/// The `.cell` name burnt before the account is created, then registered
/// again. RED at 4535d291: the bulk sync stopped at the account (".bit
/// account id collides with non-dotbit identity entry"); the live path wrote
/// the account over the name's row and stopped at the name's registration
/// ("dotcell id collision").
#[tokio::test]
async fn a_burnt_dotcell_name_and_a_dotbit_account_of_its_id_are_two_items_on_both_sync_paths() {
    assert_shared_id_shape(SharedItem::Dotcell, false).await;
}

// ---------------------------------------------------------------------------
// Re-sync round D, rule 3: a `.bit` account keeps the fields a witness stated
// ---------------------------------------------------------------------------

/// The `.bit` account a witness names, `named.bit` (its DAS id,
/// `blake2b("named.bit")[..20]`; re-sync round D, round 2, R2 (a): it was
/// `[0x6a; 20]`, which `named.bit` does not hash to), and one no witness ever
/// names.
const NAMED_ACCOUNT: [u8; 20] = [
    0x91, 0x11, 0x62, 0x67, 0x87, 0x69, 0xea, 0x1d, 0x4e, 0x7d, 0x4b, 0xf6, 0x69, 0xa7, 0x9c, 0x76,
    0xc8, 0xd2, 0x35, 0xb4,
];
const NAMELESS_ACCOUNT: [u8; 20] = [0x6b; 20];
const NAMED_LABEL: &str = "named.bit";
/// What the first and the third block's witnesses state of `named.bit`.
const FIRST_REGISTERED_AT: u64 = 1_700_000_000;
const FIRST_STATUS: u8 = 1;
const LATER_REGISTERED_AT: u64 = 1_800_000_000;
const LATER_STATUS: u8 = 2;

/// 1: `named.bit` created with its AccountCellData witness (name,
///    `registered_at` 1,700,000,000, `status` 1; tx 0x0101, owner 0x61), and
///    an account no witness names (tx 0x0102, owner 0x62);
/// 2: `named.bit` re-created under a new owner (0x63) by a transaction that
///    carries no AccountCellData witness (0x0201); the nameless account moved
///    the same way (0x0202, owner 0x64);
/// 3: `named.bit` re-created with a witness stating `registered_at`
///    1,800,000,000 and `status` 2 (0x0301);
/// 4: `named.bit` re-created again without a witness (0x0401).
fn dotbit_witness_fields_chain() -> Vec<BlockResponseWithCycles> {
    use crate::object_protocol_state::encode_dotbit_account_cell_witness_at;
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let account = |capacity_ckb: u64, owner: u8, id: [u8; 20]| {
        typed(capacity_ckb, owner, dotbit_type(), &dotbit_data(id))
    };
    // A cell created with a witness commits to that witness's entity (round
    // 3); one re-created without a witness commits to none.
    let first = encode_dotbit_account_cell_witness_at(
        &NAMED_ACCOUNT,
        NAMED_LABEL,
        FIRST_REGISTERED_AT,
        FIRST_STATUS,
    );
    let later = encode_dotbit_account_cell_witness_at(
        &NAMED_ACCOUNT,
        NAMED_LABEL,
        LATER_REGISTERED_AT,
        LATER_STATUS,
    );
    let witnessed = |capacity_ckb: u64, owner: u8, witness: &str| {
        typed(
            capacity_ckb,
            owner,
            dotbit_type(),
            &dotbit_data_of(NAMED_ACCOUNT, witness),
        )
    };
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..2).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    chain.push(
        t(1),
        vec![
            tx(
                0x0101,
                vec![funding(0)],
                vec![witnessed(1_000, 0x61, &first), plain(FUND - 1_001, 0x20)],
                vec![first.clone()],
            ),
            tx(
                0x0102,
                vec![funding(1)],
                vec![
                    account(1_000, 0x62, NAMELESS_ACCOUNT),
                    plain(FUND - 1_001, 0x21),
                ],
                vec![],
            ),
        ],
    );
    chain.push(
        t(2),
        vec![
            tx(
                0x0201,
                vec![input(tx_hash(0x0101), 0)],
                vec![account(999, 0x63, NAMED_ACCOUNT)],
                vec![],
            ),
            tx(
                0x0202,
                vec![input(tx_hash(0x0102), 0)],
                vec![account(999, 0x64, NAMELESS_ACCOUNT)],
                vec![],
            ),
        ],
    );
    chain.push(
        t(3),
        vec![tx(
            0x0301,
            vec![input(tx_hash(0x0201), 0)],
            vec![witnessed(998, 0x63, &later)],
            vec![later.clone()],
        )],
    );
    chain.push(
        t(4),
        vec![tx(
            0x0401,
            vec![input(tx_hash(0x0301), 0)],
            vec![account(997, 0x63, NAMED_ACCOUNT)],
            vec![],
        )],
    );
    chain.blocks
}

/// A `.bit` account's witness-stated fields as its row holds them: name,
/// `registered_at`, `status`.
fn dotbit_witness_fields(
    store: &CkbadgerStore,
    id: &[u8; 20],
) -> (Option<String>, Option<u64>, Option<u8>) {
    let entry = identity_entry(store, ckbadger_store::types::IdentityStandard::DotBit, id)
        .unwrap_or_else(|| panic!("the .bit row of 0x{}", hex::encode(id)));
    let ckbadger_store::types::IdentityExtra::DotBit {
        registered_at,
        status,
        ..
    } = entry.extra
    else {
        panic!("a .bit row with another extra: {:?}", entry.extra)
    };
    (entry.name, registered_at, status)
}

/// Rule 3: a `.bit` account's name, `registered_at` and `status` are this
/// witness's value, else the row's, else none, by one function both sync
/// paths call. A re-creation whose transaction carries no AccountCellData
/// witness keeps what an earlier witness stated; a later witness that states
/// them wins; an account no witness names has no name (never its id in hex).
/// Neither path stops; the bulk sync and the live path (a block a batch, the
/// chain in one batch, every cut, the parser ahead of the writer) write one
/// store at every tip; every block rolls back byte for byte, and its replay
/// merges from the row the rollback restored to the same store.
///
/// RED at 4535d291 (both paths alike): at tip 1 the nameless account's name
/// was `Some("0x6b6b…6b")`; at tip 2 `named.bit`'s row (then of the id
/// `0x6a6a…6a`) was `(Some("0x6a6a…6a"),
/// None, None)`: the re-creation without a witness erased all three.
#[tokio::test]
async fn a_dotbit_account_keeps_the_fields_a_witness_stated_on_both_sync_paths() {
    let chain = dotbit_witness_fields_chain();
    let last = chain.len() - 1;
    let named = |registered_at, status| {
        (
            Some(NAMED_LABEL.to_string()),
            Some(registered_at),
            Some(status),
        )
    };
    let expected = [
        None,
        Some(named(FIRST_REGISTERED_AT, FIRST_STATUS)),
        Some(named(FIRST_REGISTERED_AT, FIRST_STATUS)),
        Some(named(LATER_REGISTERED_AT, LATER_STATUS)),
        Some(named(LATER_REGISTERED_AT, LATER_STATUS)),
    ];
    assert_eq!(expected.len(), chain.len(), "one expectation a block");
    let mut wrong = Vec::new();
    for (tip, expected) in expected.iter().enumerate().skip(1) {
        let (bulk, per_block, one_batch) = on_three_ways(&chain, tip)
            .await
            .unwrap_or_else(|stops| panic!("tip {tip}: {stops}"));
        assert_three_ways_write_one_store_at(
            &format!("tip {tip}: "),
            &bulk,
            &per_block,
            &one_batch,
        );
        for plan_cut in 2..=last {
            let live = open_stores();
            sync_prefix(&live, &chain, &chunked_plan(chain.len(), plan_cut), 0, tip).await;
            compare_dumps(
                &rows_both_paths_write(&live.domain),
                &rows_both_paths_write(&bulk.domain),
                &format!("tip {tip}: live ({plan_cut} blocks a batch) vs the bulk sync"),
            )
            .unwrap_or_else(|report| panic!("{report}"));
        }
        for (path, store) in [
            ("bulk", &bulk.domain),
            ("live, a block a batch", &per_block.domain),
            ("live, one batch", &one_batch.domain),
        ] {
            let named = Some(dotbit_witness_fields(store, &NAMED_ACCOUNT));
            if named != *expected {
                wrong.push(format!(
                    "tip {tip}, {path}: named.bit's witness-stated fields are {named:?}, not {:?}",
                    expected
                ));
            }
            let nameless = dotbit_witness_fields(store, &NAMELESS_ACCOUNT);
            if nameless != (None, None, None) {
                wrong.push(format!(
                    "tip {tip}, {path}: the account no witness names holds {nameless:?}, \
                     not (None, None, None)"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let forks: Vec<usize> = (0..last).collect();
    assert_rollback_properties(&chain, &single_block_plan(chain.len()), last, &forks).await;
}

/// The append-only store on round D's touched paths: the identity writes are
/// domain rows only. On the chains of the shared id and of the `.bit` witness
/// fields, every out point the chain creates carries one payload, a rollback
/// below the block that creates the second item of the id (or re-creates the
/// AccountCell without its witness) deletes and rewrites no payload, and the
/// replay appends nothing new.
#[tokio::test]
async fn the_identity_paths_append_cell_payloads_once_and_a_rollback_leaves_cf_cells_as_it_was() {
    for (name, chain, fork) in [
        (
            ".cell name first, burnt",
            shared_id_chain(SharedItem::Dotcell, false),
            2,
        ),
        (
            ".bit account first, live",
            shared_id_chain(SharedItem::Dotbit, true),
            1,
        ),
        (".bit witness fields", dotbit_witness_fields_chain(), 1),
    ] {
        let plan = single_block_plan(chain.len());
        let tip = chain.len() - 1;
        let stores = open_stores();
        sync_prefix(&stores, &chain, &plan, 0, tip).await;
        let cells = cell_payloads(&stores._append);
        let created: Vec<Vec<u8>> = chain
            .iter()
            .flat_map(|block| block.block.transactions.iter())
            .flat_map(|tx| {
                let hash: [u8; 32] = hex::decode(tx.hash.trim_start_matches("0x"))
                    .unwrap()
                    .try_into()
                    .unwrap();
                (0..tx.outputs.len())
                    .map(move |index| keys::encode_outpoint(&hash, index as i16).to_vec())
            })
            .collect();
        let mut expected = created.clone();
        expected.sort();
        assert_eq!(
            cells.keys().cloned().collect::<Vec<_>>(),
            expected,
            "{name}: one payload an out point the chain creates"
        );
        reorg_to(&stores.indexer, fork as i64).await.unwrap();
        assert_eq!(
            cell_payloads(&stores._append),
            cells,
            "{name}: a rollback to {fork} deletes and rewrites no payload"
        );
        sync_prefix(&stores, &chain, &plan, fork + 1, tip).await;
        assert_eq!(
            cell_payloads(&stores._append),
            cells,
            "{name}: the replay appends nothing new"
        );
    }
}

// ---------------------------------------------------------------------------
// Re-sync round D, round 2, R3: two outputs of one identity id in one
// transaction
// ---------------------------------------------------------------------------

/// The `.bit` account id DAS defines: the first 20 bytes of the blake2b
/// (CKB personalization) of the account name.
fn dotbit_account_id_of(account: &str) -> [u8; 20] {
    ckb_hash::blake2b_256(account.as_bytes())[..20]
        .try_into()
        .unwrap()
}

/// A script under a registered binary's data-hash pair (`data1`).
fn binary_pair(version_hash: &str, args: &[u8]) -> Script {
    Script {
        code_hash: version_hash.to_string(),
        hash_type: "data1".to_string(),
        args: format!("0x{}", hex::encode(args)),
    }
}

/// The mainnet `.bit Cell` binary (`docs/metadata/scripts/bit-cell.toml`
/// `version_hash`) and AccountCell binary (`bit-account.toml`). Neither
/// contract validates a cell under its binary by a data hash type (re-sync
/// round E, rule 2), so a cell under either is an ordinary cell.
const BIT_CELL_BINARY_MAINNET: &str =
    "0x45721f0b3b48458087f4316410c4118d4d58b20b9de408073f8f59c745e1d6cd";
const ACCOUNT_CELL_BINARY_MAINNET: &str =
    "0xef8f439fbb5838e9f935774b640781969929c47f6cc9fcc51be0a5f9e1b43166";
/// A current mainnet `.bit Cell` (`888899.bit`): its type args (the
/// identity id) and data.
const REAL_BIT_CELL_ARGS: &str = "006d5680998ef5d153b1f07f1c13f5f0d910ceaa28f8954906476551f61ff026";
const REAL_BIT_CELL_DATA: &str = "6400000010000000140000004000000000000000280000000001ffd4c1648c7831e9751abc387717ac92ccd8bb4bb268eb69000000003838383839392e62697420000000cff856f49d7a01d48c6a167b5f1bf974d31c375548eea3cf63145a233929f938";
const TWICE_LABEL: &str = "twice.bit";

/// 1: a `.bit Cell` (tx 0x0101, owner 0x01) and the `.bit` account
///    `twice.bit` (tx 0x0102, owner 0x02, its witness), each under its
///    `type` pair (`by_type`) or under its binary's data-hash pair;
/// 2: ONE transaction spends the `.bit Cell` and creates two `.bit Cell`
///    cells of its id (0x0201: owner 0x03, then the spent cell's own owner
///    0x01), another spends the account and creates two AccountCells of its
///    id (0x0202: owner 0x05, then 0x02, the spent cell's; the witness).
fn two_outputs_of_one_id_chain(by_type: bool) -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let bit_cell_args = hex::decode(REAL_BIT_CELL_ARGS).unwrap();
    let bit_cell_data = hex::decode(REAL_BIT_CELL_DATA).unwrap();
    let bit_cell_type = if by_type {
        bit_cell_by_type(&bit_cell_args)
    } else {
        binary_pair(BIT_CELL_BINARY_MAINNET, &bit_cell_args)
    };
    let account_type = if by_type {
        dotbit_type()
    } else {
        binary_pair(ACCOUNT_CELL_BINARY_MAINNET, &[])
    };
    let bit_cell =
        |owner: u8, capacity: u64| typed(capacity, owner, bit_cell_type.clone(), &bit_cell_data);
    let account_id = dotbit_account_id_of(TWICE_LABEL);
    let witness = encode_dotbit_account_cell_witness(&account_id, TWICE_LABEL);
    // Every AccountCell commits to the witness's entity (round 3).
    let data = dotbit_data_of(account_id, &witness);
    let account = |owner: u8, capacity: u64| typed(capacity, owner, account_type.clone(), &data);
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..2).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    chain.push(
        t(1),
        vec![
            tx(
                0x0101,
                vec![funding(0)],
                vec![bit_cell(0x01, 1_000), plain(FUND - 1_001, 0x20)],
                vec![],
            ),
            tx(
                0x0102,
                vec![funding(1)],
                vec![account(0x02, 1_000), plain(FUND - 1_001, 0x21)],
                vec![witness.clone()],
            ),
        ],
    );
    chain.push(
        t(2),
        vec![
            tx(
                0x0201,
                vec![input(tx_hash(0x0101), 0)],
                vec![bit_cell(0x03, 499), bit_cell(0x01, 499)],
                vec![],
            ),
            tx(
                0x0202,
                vec![input(tx_hash(0x0102), 0)],
                vec![account(0x05, 499), account(0x02, 499)],
                vec![witness],
            ),
        ],
    );
    chain.blocks
}

/// R3 (the read's finding 3): two outputs of one identity id in one
/// transaction that spends a cell of it are written alike by both sync
/// paths. The rule: each output's action is decided against the item as the
/// transaction found it (the state its consumed cell had), as the bulk sync
/// decided: here the first output is a transfer and the second, under the
/// spent cell's own owner, is not. The live path took that state at the
/// first output only (`remove`) and decided the second against the first
/// output's row (a transfer back). RED at 70551318: the second output's
/// `object_outpoint_by_id` value (its action byte) differed between the live
/// path and the bulk sync.
///
/// RE-PINNED (re-sync round E, rule 2): the cells are under the `type` pairs.
/// They were under the binaries' data-hash pairs, the one way a chain reached
/// the shape while those pairs were the protocols'; neither contract
/// validates such a cell, so those cells are ordinary now
/// ([`two_cells_of_one_id_under_the_binaries_are_ordinary_cells`]). By its
/// own pair neither contract admits two outputs of one id (account-cell-type
/// counts one AccountCell in and out, did-cell-type one `.bit Cell` an
/// account), so this holds the writers' rule on a shape no chain reaches.
#[tokio::test]
async fn two_outputs_of_one_identity_id_in_one_transaction_are_written_alike() {
    assert_written_alike_everywhere("two outputs of one id", &two_outputs_of_one_id_chain(true))
        .await;
}

/// Re-sync round E, rule 2: [`two_outputs_of_one_id_chain`] under the
/// binaries' data-hash pairs writes ordinary cells: no item row and no marker
/// at any tip, on every path; written alike everywhere.
#[tokio::test]
async fn two_cells_of_one_id_under_the_binaries_are_ordinary_cells() {
    let chain = two_outputs_of_one_id_chain(false);
    assert_written_alike_everywhere("two cells of one id under the binaries", &chain).await;
    for tip in 1..chain.len() {
        let (bulk, per_block, one_batch) = on_three_ways(&chain, tip).await.unwrap();
        for (path, store) in [
            ("bulk", &bulk.domain),
            ("live, a block a batch", &per_block.domain),
            ("live, one batch", &one_batch.domain),
        ] {
            let rows = item_rows_and_markers(store);
            assert!(rows.is_empty(), "tip {tip}, {path}: {rows:?}");
        }
    }
}

/// Re-sync round D, round 2, R5: a did:ckb item and a `.bit Cell` of ONE
/// 32-byte id (the `.bit Cell` under its `type` pair, `by_type`, or under its
/// binary's `data1` pair; args the did:ckb item's id): 1 the did:ckb item
/// (owner 0x01); 2 the `.bit Cell` (owner 0x02) in its own transaction; 3 ONE
/// transaction moves the did:ckb item (owner 0x03) and spends the `.bit
/// Cell` into a new one (owner 0x04); 4 both spent to plain cells (the
/// did:ckb item burnt, the `.bit Cell` recycled).
fn did_and_bit_cell_of_one_id_chain(by_type: bool) -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let id = hex::decode(REAL_BIT_CELL_ARGS).unwrap();
    let bit_cell_data = hex::decode(REAL_BIT_CELL_DATA).unwrap();
    let bit_cell_type = if by_type {
        bit_cell_by_type(&id)
    } else {
        binary_pair(BIT_CELL_BINARY_MAINNET, &id)
    };
    let bit_cell =
        |owner: u8, capacity: u64| typed(capacity, owner, bit_cell_type.clone(), &bit_cell_data);
    let did = |owner: u8, capacity: u64| typed(capacity, owner, did_type_of(&id), b"did");
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..2).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    chain.push(
        t(1),
        vec![tx(
            0x0101,
            vec![funding(0)],
            vec![did(0x01, 1_000), plain(FUND - 1_001, 0x20)],
            vec![],
        )],
    );
    chain.push(
        t(2),
        vec![tx(
            0x0201,
            vec![funding(1)],
            vec![bit_cell(0x02, 1_000), plain(FUND - 1_001, 0x21)],
            vec![],
        )],
    );
    chain.push(
        t(3),
        vec![tx(
            0x0301,
            vec![input(tx_hash(0x0101), 0), input(tx_hash(0x0201), 0)],
            vec![did(0x03, 999), bit_cell(0x04, 999)],
            vec![],
        )],
    );
    chain.push(
        t(4),
        vec![tx(
            0x0401,
            vec![input(tx_hash(0x0301), 0), input(tx_hash(0x0301), 1)],
            vec![plain(1_997, 0x05)],
            vec![],
        )],
    );
    chain.blocks
}

/// R5: both sync paths write the two items' by-id rows under their own kinds
/// (did:ckb `0x06`, `.bit Cell` `0x07`) alike, on every cut, with the parser
/// ahead and every block rolled back; and each list by id holds its own
/// item's cells only.
///
/// RE-PINNED (re-sync round E, rule 2): the `.bit Cell` is under its `type`
/// pair; under its binary's data-hash pair it is an ordinary cell now
/// ([`a_bit_cell_shaped_cell_under_the_binary_beside_a_did_ckb_item_is_an_ordinary_cell`]).
/// By the validated pairs both ids are Type IDs, equal only by a hash
/// collision: this holds the writers' rows on a shape no chain reaches.
#[tokio::test]
async fn a_did_ckb_item_and_a_bit_cell_of_one_id_are_written_alike() {
    let chain = did_and_bit_cell_of_one_id_chain(true);
    assert_written_alike_everywhere("did:ckb and .bit Cell of one id", &chain).await;
    let id = hex::decode(REAL_BIT_CELL_ARGS).unwrap();
    let (bulk, per_block, _) = on_three_ways(&chain, 3).await.unwrap();
    for store in [&bulk.domain, &per_block.domain] {
        let mut did = store
            .list_item_outpoints_by_id(ckbadger_store::ItemById::DidCkb, &id)
            .unwrap();
        did.sort();
        assert_eq!(
            did,
            vec![(tx_hash(0x0101).to_vec(), 0), (tx_hash(0x0301).to_vec(), 0)]
        );
        let mut bit_cell = store
            .list_item_outpoints_by_id(ckbadger_store::ItemById::BitCell, &id)
            .unwrap();
        bit_cell.sort();
        assert_eq!(
            bit_cell,
            vec![(tx_hash(0x0201).to_vec(), 0), (tx_hash(0x0301).to_vec(), 1)]
        );
    }
}

/// Re-sync round E, rule 2: [`did_and_bit_cell_of_one_id_chain`] with the
/// `.bit Cell` under its binary's `data1` pair: an ordinary cell. The did:ckb
/// item's by-id rows are its own, no `.bit Cell` row is written, both paths
/// alike everywhere.
#[tokio::test]
async fn a_bit_cell_shaped_cell_under_the_binary_beside_a_did_ckb_item_is_an_ordinary_cell() {
    let chain = did_and_bit_cell_of_one_id_chain(false);
    assert_written_alike_everywhere("a .bit Cell-shaped cell under the binary", &chain).await;
    let id = hex::decode(REAL_BIT_CELL_ARGS).unwrap();
    let (bulk, per_block, _) = on_three_ways(&chain, 3).await.unwrap();
    for store in [&bulk.domain, &per_block.domain] {
        let mut did = store
            .list_item_outpoints_by_id(ckbadger_store::ItemById::DidCkb, &id)
            .unwrap();
        did.sort();
        assert_eq!(
            did,
            vec![(tx_hash(0x0101).to_vec(), 0), (tx_hash(0x0301).to_vec(), 0)]
        );
        assert_eq!(
            store
                .list_item_outpoints_by_id(ckbadger_store::ItemById::BitCell, &id)
                .unwrap(),
            Vec::<(Vec<u8>, i16)>::new()
        );
        assert!(
            identity_entry(store, ckbadger_store::types::IdentityStandard::BitCell, &id).is_none()
        );
    }
}

// ---------------------------------------------------------------------------
// Re-sync round D, round 2, R2 (a): a name that does not hash to the id
// ---------------------------------------------------------------------------

/// `right.bit`'s id, created (1) by a transaction whose AccountCellData
/// witness names it `wrong.bit` (tx 0x0101, owner 0x01), then (2) moved by one
/// whose witness names it `right.bit` (0x0201, owner 0x02).
fn misnamed_account_chain() -> Vec<BlockResponseWithCycles> {
    use crate::object_protocol_state::encode_dotbit_account_cell_witness_at;
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let id = dotbit_account_id_of("right.bit");
    let wrong = encode_dotbit_account_cell_witness_at(&id, "wrong.bit", 1_700_000_000, 1);
    let right = encode_dotbit_account_cell_witness_at(&id, "right.bit", 1_800_000_000, 2);
    // Each cell commits to its own transaction's entity (round 3), so the
    // misnamed one is the entity the first cell commits to.
    let account = |capacity_ckb: u64, owner: u8, witness: &str| {
        typed(
            capacity_ckb,
            owner,
            dotbit_type(),
            &dotbit_data_of(id, witness),
        )
    };
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..2).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    chain.push(
        t(1),
        vec![tx(
            0x0101,
            vec![funding(0)],
            vec![account(1_000, 0x01, &wrong), plain(FUND - 1_001, 0x20)],
            vec![wrong.clone()],
        )],
    );
    chain.push(
        t(2),
        vec![tx(
            0x0201,
            vec![input(tx_hash(0x0101), 0)],
            vec![account(999, 0x02, &right)],
            vec![right.clone()],
        )],
    );
    chain.blocks
}

/// R2 (a): the AccountCellData entity whose name does not hash to its id is
/// not read on either path (the account has no name and no fields from it),
/// the next one that does is; both paths write one store on every cut, the
/// parser ahead, every block rolled back. RED at 8f719f77 (both paths
/// alike): at tip 1 the account's row held `(Some("wrong.bit"),
/// Some(1700000000), Some(1))`.
#[tokio::test]
async fn a_witness_whose_name_does_not_hash_to_the_id_names_no_account() {
    let chain = misnamed_account_chain();
    assert_written_alike_everywhere("misnamed account", &chain).await;
    let id = dotbit_account_id_of("right.bit");
    let mut wrong = Vec::new();
    for (tip, expected) in [
        (1, (None, None, None)),
        (
            2,
            (Some("right.bit".to_string()), Some(1_800_000_000), Some(2)),
        ),
    ] {
        let (bulk, per_block, one_batch) = on_three_ways(&chain, tip).await.unwrap();
        for (path, store) in [
            ("bulk", &bulk.domain),
            ("live, a block a batch", &per_block.domain),
            ("live, one batch", &one_batch.domain),
        ] {
            let fields = dotbit_witness_fields(store, &id);
            if fields != expected {
                wrong.push(format!("tip {tip}, {path}: {fields:?}, not {expected:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// ---------------------------------------------------------------------------
// Re-sync round D, round 2, R6: the shapes of the shared id round 1 did not
// hold
// ---------------------------------------------------------------------------

/// A shared-id chain of blocks of transactions of events: block n + 1 is
/// `blocks[n]`, each inner list one transaction (tag `0x0100 * (n + 1) + 1 +
/// k`), each of its events moving one of the two items. In a transaction the
/// `.cell` name's cell comes first (output 0, its records witness witness 0),
/// then the `.bit` account's (its DAS witness after); a creation spends a
/// funding cell and returns its change after the items' cells, a burn pays a
/// plain cell.
fn shared_id_chain_of(blocks: &[Vec<Vec<SharedEvent>>]) -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..4).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    let mut funding_index = 0u32;
    // Each item's live cell: (tx tag, output index, capacity).
    let mut live: BTreeMap<&'static str, (u16, u32, u64)> = BTreeMap::new();
    let key = |item: SharedItem| match item {
        SharedItem::Dotbit => "dotbit",
        SharedItem::Dotcell => "dotcell",
    };
    let cell = |item: SharedItem, capacity: u64, owner: usize| match item {
        SharedItem::Dotbit => shared_dotbit_cell(capacity, SHARED_DOTBIT_OWNERS[owner]),
        SharedItem::Dotcell => shared_dotcell_cell(capacity, SHARED_DOTCELL_OWNERS[owner]),
    };
    let witness = |item: SharedItem| match item {
        SharedItem::Dotbit => encode_dotbit_account_cell_witness(&shared_id(), SHARED_LABEL),
        SharedItem::Dotcell => witness_with_records(&[0, 0]),
    };
    for (b, txs) in blocks.iter().enumerate() {
        let n = b as u64 + 1;
        let mut block_txs = Vec::new();
        for (k, events) in txs.iter().enumerate() {
            let tag = 0x0100 * n as u16 + 1 + k as u16;
            let mut ordered = events.clone();
            ordered.sort_by_key(|event| event.item() != SharedItem::Dotcell);
            let (mut inputs, mut outputs, mut witnesses, mut tail) =
                (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            for event in ordered {
                let item = event.item();
                match event {
                    SharedEvent::Create(_) => {
                        inputs.push(funding(funding_index));
                        funding_index += 1;
                        live.insert(key(item), (tag, outputs.len() as u32, 1_000));
                        outputs.push(cell(item, 1_000, 0));
                        witnesses.push(witness(item));
                        tail.push(plain(FUND - 1_001, 0x30 + n as u8));
                    }
                    SharedEvent::Transfer(_) => {
                        let (from, at, capacity) = live[key(item)];
                        inputs.push(input(tx_hash(from), at));
                        live.insert(key(item), (tag, outputs.len() as u32, capacity - 1));
                        outputs.push(cell(item, capacity - 1, 1));
                        witnesses.push(witness(item));
                    }
                    SharedEvent::Burn(_) => {
                        let (from, at, capacity) =
                            live.remove(key(item)).expect("a live item to burn");
                        inputs.push(input(tx_hash(from), at));
                        tail.push(plain(capacity - 1, 0x3f));
                    }
                }
            }
            outputs.extend(tail);
            block_txs.push(tx(tag, inputs, outputs, witnesses));
        }
        chain.push(t(n), block_txs);
    }
    chain.blocks
}

/// The hand-over: the bulk sync builds `chain` to block `cut` and completes,
/// the live path takes the store over (the startup steps) and writes the rest
/// a block a batch; every cut from 0 (the bulk sync of the genesis block
/// alone, taken over at block 1; re-sync round E, round 4, J5). At every cut the store equals, whole (every row both
/// paths write, and `CF_CELLS`), the one the live path writes from genesis
/// and the one the bulk sync builds of the whole chain.
async fn assert_handed_over_at_every_block(name: &str, chain: &[BlockResponseWithCycles]) {
    let tip = chain.len() - 1;
    let all_live = open_stores();
    startup_label_import(&all_live.domain, NETWORK).unwrap();
    sync_prefix(&all_live, chain, &single_block_plan(chain.len()), 0, tip).await;
    let all_bulk = open_fixture_stores();
    startup_label_import(&all_bulk.domain, NETWORK).unwrap();
    ckbadger_indexer::sync::bulk_build_into_stores_on_network_for_test(
        &all_bulk.domain,
        &all_bulk._append,
        chain,
        network_named(NETWORK),
    )
    .unwrap_or_else(|e| panic!("{name}: bulk build of the whole chain: {e:#}"));
    let mut failures = Vec::new();
    for cut in 0..tip {
        let FixtureStores {
            domain,
            _append: append,
            _dirs,
        } = open_fixture_stores();
        startup_label_import(&domain, NETWORK).unwrap();
        ckbadger_indexer::sync::bulk_build_into_stores_on_network_for_test(
            &domain,
            &append,
            &chain[..=cut],
            network_named(NETWORK),
        )
        .unwrap_or_else(|e| panic!("{name}: bulk build to {cut}: {e:#}"));
        let indexer = restart(domain.clone(), append.clone(), NETWORK)
            .unwrap_or_else(|e| panic!("{name}: restart after the bulk build to {cut}: {e:#}"));
        let taken_over = Stores {
            domain,
            _append: append,
            indexer,
            _dirs,
        };
        sync_prefix(
            &taken_over,
            chain,
            &single_block_plan(chain.len()),
            cut + 1,
            tip,
        )
        .await;
        for (reference, store, cells) in [
            ("all live", &all_live.domain, &all_live._append),
            ("all bulk", &all_bulk.domain, &all_bulk._append),
        ] {
            if let Err(report) = compare_dumps(
                &rows_both_paths_write(&taken_over.domain),
                &rows_both_paths_write(store),
                &format!("{name}: bulk to {cut}, then live to {tip}, vs {reference}"),
            ) {
                failures.push(report);
            }
            if cell_payloads(&taken_over._append) != cell_payloads(cells) {
                failures.push(format!(
                    "{name}: CF_CELLS, bulk to {cut} then live, vs {reference}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// One shape of the shared id, given by its blocks: neither path stops at
/// any tip; the bulk sync and the live path (a block a batch, the chain in
/// one batch, every cut of the plan) write one store; each item's row is
/// under its own standard with what the events to the tip say; every block
/// rolls back byte for byte and replays, under a plan of one block a batch
/// and under every plan of multi-block batches (a rollback into a batch, the
/// parser ahead of multi-block batches); and the bulk sync handed over to the
/// live path at every block writes the same store.
async fn assert_shared_id_blocks(name: &str, blocks: &[Vec<Vec<SharedEvent>>]) {
    let chain = shared_id_chain_of(blocks);
    let last = chain.len() - 1;
    for tip in 1..=last {
        let (bulk, per_block, one_batch) = on_three_ways(&chain, tip)
            .await
            .unwrap_or_else(|stops| panic!("{name}, tip {tip}: {stops}"));
        assert_three_ways_write_one_store_at(
            &format!("{name}, tip {tip}: "),
            &bulk,
            &per_block,
            &one_batch,
        );
        for plan_cut in 2..=last {
            let live = open_stores();
            sync_prefix(&live, &chain, &chunked_plan(chain.len(), plan_cut), 0, tip).await;
            compare_dumps(
                &rows_both_paths_write(&live.domain),
                &rows_both_paths_write(&bulk.domain),
                &format!("{name}, tip {tip}: live ({plan_cut} blocks a batch) vs the bulk sync"),
            )
            .unwrap_or_else(|report| panic!("{report}"));
        }
        let events: Vec<SharedEvent> = blocks[..tip].iter().flatten().flatten().copied().collect();
        for (path, store) in [
            ("bulk", &bulk.domain),
            ("live, a block a batch", &per_block.domain),
            ("live, one batch", &one_batch.domain),
        ] {
            assert_shared_id_rows(&format!("{name}, tip {tip}, {path}"), store, &events);
        }
    }
    let forks: Vec<usize> = (0..last).collect();
    assert_rollback_properties(&chain, &single_block_plan(chain.len()), last, &forks).await;
    for size in 2..=last {
        assert_rollback_properties(&chain, &chunked_plan(chain.len(), size), last, &forks).await;
    }
    assert_handed_over_at_every_block(name, &chain).await;
}

/// R6: the two items of the shared id created in one block (two
/// transactions), transferred in one block, burnt in one block.
#[tokio::test]
async fn the_two_items_of_one_id_moved_in_one_block_are_written_alike() {
    use SharedEvent::{Burn, Create, Transfer};
    use SharedItem::{Dotbit, Dotcell};
    assert_shared_id_blocks(
        "one block",
        &[
            vec![vec![Create(Dotbit)], vec![Create(Dotcell)]],
            vec![vec![Transfer(Dotcell)], vec![Transfer(Dotbit)]],
            vec![vec![Burn(Dotbit)], vec![Burn(Dotcell)]],
        ],
    )
    .await;
}

/// R6: the two items of the shared id created by ONE transaction,
/// transferred by one, burnt by one.
#[tokio::test]
async fn the_two_items_of_one_id_moved_in_one_transaction_are_written_alike() {
    use SharedEvent::{Burn, Create, Transfer};
    use SharedItem::{Dotbit, Dotcell};
    assert_shared_id_blocks(
        "one transaction",
        &[
            vec![vec![Create(Dotbit), Create(Dotcell)]],
            vec![vec![Transfer(Dotbit), Transfer(Dotcell)]],
            vec![vec![Burn(Dotcell), Burn(Dotbit)]],
        ],
    )
    .await;
}

/// R6: the hand-over (the bulk sync, then live blocks) at every block of the
/// four orders of round 1: between the two creations, and between a creation
/// and a spend.
#[tokio::test]
async fn the_shared_id_handed_over_at_every_block_writes_the_store_of_either_path() {
    for (first, first_live) in [
        (SharedItem::Dotbit, true),
        (SharedItem::Dotcell, true),
        (SharedItem::Dotbit, false),
        (SharedItem::Dotcell, false),
    ] {
        let chain = shared_id_chain(first, first_live);
        assert_handed_over_at_every_block(&format!("{first:?} first, live {first_live}"), &chain)
            .await;
        let last = chain.len() - 1;
        let forks: Vec<usize> = (0..last).collect();
        for size in [2, 3] {
            assert_rollback_properties(&chain, &chunked_plan(chain.len(), size), last, &forks)
                .await;
        }
    }
}

// ---------------------------------------------------------------------------
// Re-sync round D, round 3: the read by the cell's own commitment
// ---------------------------------------------------------------------------

/// The AccountCellData entity a DAS witness built here holds as its `new`
/// DataEntity: the bytes an AccountCell commits to.
fn new_entity_of(witness: &str) -> Vec<u8> {
    let bytes = hex::decode(witness.trim_start_matches("0x")).unwrap();
    let table = |b: &[u8]| -> Vec<Vec<u8>> {
        let u32le = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize;
        let total = u32le(0);
        let count = (u32le(4) - 4) / 4;
        let mut offsets: Vec<usize> = (0..count).map(|i| u32le(4 + 4 * i)).collect();
        offsets.push(total);
        offsets.windows(2).map(|w| b[w[0]..w[1]].to_vec()).collect()
    };
    let data = table(&bytes[7..]);
    let entity = table(&data[2]);
    entity[2][4..].to_vec()
}

/// An AccountCell's data committing to `witness`'s `new` entity: the
/// account data hash (`blake2b_256` of the entity's bytes, the cell's first
/// 32 bytes, which the one read finds the cell's AccountCellData by), the
/// id, no next id, an expiry. [`dotbit_data`] commits to no entity.
fn dotbit_data_of(account_id: [u8; 20], witness: &str) -> Vec<u8> {
    let mut bytes = ckb_hash::blake2b_256(new_entity_of(witness)).to_vec();
    bytes.extend_from_slice(&dotbit_data(account_id)[32..]);
    bytes
}

/// `committed.bit`: 1, created by a transaction whose witnesses carry the
/// entity its cell commits to (registered_at 1,700,000,000, status 1) and,
/// placed last, a second entity of its id that the cell does not commit to
/// (registered_at 1,800,000,000, status 2); 2, moved by a transaction that
/// carries only that second entity, its new cell committing to the first.
fn committed_entity_chain() -> Vec<BlockResponseWithCycles> {
    use crate::object_protocol_state::encode_dotbit_account_cell_witness_at;
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let id = dotbit_account_id_of("committed.bit");
    let committed = encode_dotbit_account_cell_witness_at(&id, "committed.bit", 1_700_000_000, 1);
    let other = encode_dotbit_account_cell_witness_at(&id, "committed.bit", 1_800_000_000, 2);
    let data = dotbit_data_of(id, &committed);
    let account = |capacity_ckb: u64, owner: u8| typed(capacity_ckb, owner, dotbit_type(), &data);
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..2).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    chain.push(
        t(1),
        vec![tx(
            0x0101,
            vec![funding(0)],
            vec![account(1_000, 0x01), plain(FUND - 1_001, 0x20)],
            vec![committed, other.clone()],
        )],
    );
    chain.push(
        t(2),
        vec![tx(
            0x0201,
            vec![input(tx_hash(0x0101), 0)],
            vec![account(999, 0x02)],
            vec![other],
        )],
    );
    chain.blocks
}

/// Round 3: an account's row holds the fields of the entity its cell
/// commits to, on both paths (three ways, every cut, the parser ahead, each
/// block rolled back): a second entity of its id the cell does not commit
/// to, placed last, states nothing of it, at its creation or at a move that
/// carries only that entity. RED at ee098c34 (both paths alike): "tip 1,
/// bulk: (Some("committed.bit"), Some(1800000000), Some(2))", the lax read's
/// last entity.
#[tokio::test]
async fn an_accounts_row_holds_the_entity_its_cell_commits_to() {
    let chain = committed_entity_chain();
    assert_written_alike_everywhere("committed entity", &chain).await;
    let id = dotbit_account_id_of("committed.bit");
    let expected = (
        Some("committed.bit".to_string()),
        Some(1_700_000_000),
        Some(1),
    );
    let mut wrong = Vec::new();
    for tip in [1, 2] {
        let (bulk, per_block, one_batch) = on_three_ways(&chain, tip).await.unwrap();
        for (path, store) in [
            ("bulk", &bulk.domain),
            ("live, a block a batch", &per_block.domain),
            ("live, one batch", &one_batch.domain),
        ] {
            let fields = dotbit_witness_fields(store, &id);
            if fields != expected {
                wrong.push(format!("tip {tip}, {path}: {fields:?}, not {expected:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// ---------------------------------------------------------------------------
// Re-sync round E, rule 1: a lock under the other network's Type ID
// ---------------------------------------------------------------------------

/// How the cells of one lock reference are made on [`network_locks_chain`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LockShape {
    /// An xUDT-typed output under the lock (the RGB++ lock: a `receive`).
    TypedOutput,
    /// An RGB++ cell of block 1 spent into an output of its type under the
    /// lock (the BTC time lock: `btc_time_locked`).
    FromRgbpp,
    /// A plain output whose args name the funding owner as the intent's
    /// owner (the UTXOSwap intent lock: `add_liquidity_submitted`).
    Intent,
    /// A `.cell` name of block 1 handed to an offer cell under the lock
    /// (the `.cell` sale lock: `list`).
    Listing,
    /// A plain output under the lock with `args_len` bytes of args (a
    /// Stable++ vault: `open_vault`, its intent lock: `interaction`; a Fiber
    /// funding cell: `channel_open`; a standard lock: no lock call).
    Plain { args_len: usize },
}

/// A lock whose reference by `type` one network's deployment lists and the
/// other's does not, as `docs/metadata/scripts/*.toml` lists it, written out:
/// `own`, the store's network's reference of the same lock (none where that
/// network deploys none); `other`, each reference only the other network
/// lists. On this network no cell holds the other network's Type ID, so a
/// lock naming it runs no code here: anyone can create a cell under it (a
/// lock runs only when its cell is spent), and it can never be spent.
struct NetworkLock {
    what: &'static str,
    own: Option<&'static str>,
    other: &'static [&'static str],
    shape: LockShape,
    /// A standard lock (access control only): a transaction does not call
    /// one, so it is no `lock_calls` entry.
    standard: bool,
}

const RGBPP_MAINNET: &str = "0xbc6c568a1a0d0a09f6844dc9d74ddb4343c32143ff25f727c59edf4fb72d6936";
const RGBPP_SIGNET: &str = "0xd07598deec7ce7b5665310386b4abd06a6d48843e953c5cc2112ad0d5a220364";
const RGBPP_TESTNET3: &str = "0x61ca7a4796a4eb19ca4f0d065cb9b10ddcf002f10f7cbb810c706cb6bb5c3248";
const BTC_TIME_MAINNET: &str = "0x70d64497a075bd651e98ac030455ea200637ee325a12ad08aff03f1a117e5a62";
const BTC_TIME_SIGNET: &str = "0x80a09eca26d77cea1f5a69471c59481be7404febf40ee90f886c36a948385b55";
const BTC_TIME_TESTNET3: &str =
    "0x00cdf8fab0f8ac638758ebf5ea5e4052b1d71e8a77b9f43139718621f6849326";
const UTXOSWAP_INTENT_MAINNET: &str =
    "0x3547c9aa563804e47ba3ebd37e6012e447c91a238f7aa71b1a75319f11df060e";
const UTXOSWAP_INTENT_TESTNET: &str =
    "0x4e9c30c8d6ce275740fbe69eae49c3d8c213578c5bd066f4938fe3c7dec6e101";
const STABLEPP_INTENT_MAINNET: &str =
    "0x56fb632a13abdad7308d2e034baae1cb049e8e8ff23cc7c0b69449f617549733";
const STABLEPP_VAULT_MAINNET: &str =
    "0x4ed68fcb7eaa4ff78d46a2fad88a32ce9caffd4b96a0a4bba96ff4871f018675";
const DOTCELL_ACCOUNT_LOCK_TESTNET: &str =
    "0xede6a3d80717c3d7927eea678d095abbe68dbb08ca6fdbbbdd9de906455a4afd";
const DOTCELL_ACCOUNT_TYPE_TESTNET: &str =
    "0xe0706b176678181d982290d93dfcd82098e60cceaa4a87f10f32dcbcc91df1d9";
const DOTCELL_SALE_LOCK_MAINNET: &str =
    "0x086c8f4e9d4272e3dfbaca399792f730e6604591e87931ee6d67047a3c900879";
const DOTCELL_SALE_LOCK_TESTNET: &str =
    "0x498ab6b49b6b25b3c47fcea74bd8a4447bc4efda6417809152a846e058ad0ae4";
const ACP_MAINNET: &str = "0xd369597ff47f29fbc0d47d2e3775370d1250b85140c670e4718af712983a2354";
const ACP_TESTNET: &str = "0x3419a1c09eb2567f6552ee7a8ecffd64155cffe0f1796e6e61ec088d740c1356";
const ACP_TESTNET_DEPRECATED: &str =
    "0x86a1c6987a4acbe1a887cca4c9dd2ac9fcb07405bbeda51b861b18bbf7492c4b";
const MULTISIG_MAINNET: &str = "0xd1a9f877aed3f5e07cb9c52b61ab96d06f250ae6883cc7f0a2423db0976fc821";
const MULTISIG_TESTNET: &str = "0x765b3ed6ae264b335d07e73ac332bf2c0f38f8d3340ed521cb447b4c42dd5f09";
const OMNILOCK_MAINNET: &str = "0x9b819793a64463aed77c615d6cb226eea5487ccfc0783043a587254cda2b6f26";
const OMNILOCK_MAINNET_2: &str =
    "0xa4398768d87bd17aea1361edc3accd6a0117774dc4ebc813bfa173e8ac0d086d";
const OMNILOCK_TESTNET: &str = "0xf329effd1c475a2978453c8600e1eaf0bc2087ee093c3ee64cc96ec6847752cb";
const OMNILOCK_TESTNET_2: &str =
    "0x79f90bb5e892d80dd213439eeab551120eb417678824f282b4ffb5f21bad2e1e";
const PW_LOCK_MAINNET: &str = "0xbf43c3602455798c1a61a596e0d95278864c552fafe231c063b3fabf97a8febc";
const PW_LOCK_TESTNET: &str = "0x58c5f491aba6d61678b7cf7edf4910b1f5e00ec0cde2f42e0abb4fd9aff25a63";
const JOYID_MAINNET: &str = "0xd00c84f0ec8fd441c38bc3f87a371f547190f2fcff88e642bc5bf54b9e318323";
const JOYID_TESTNET: &str = "0xd23761b364210735c19c60561d213fb3beae2fd6172743719eff6920e020baac";

/// Every lock protocol and standard lock whose `type` reference one network
/// lists and the other does not, read on `network`.
fn network_locks(network: &str) -> Vec<NetworkLock> {
    let mainnet = network == "mainnet";
    let pick = |on_mainnet: &'static [&'static str], on_testnet: &'static [&'static str]| {
        if mainnet {
            (on_mainnet, on_testnet)
        } else {
            (on_testnet, on_mainnet)
        }
    };
    let lock = |what: &'static str,
                (own, other): (&'static [&'static str], &'static [&'static str]),
                shape: LockShape,
                standard: bool| NetworkLock {
        what,
        own: own.first().copied(),
        other,
        shape,
        standard,
    };
    vec![
        lock(
            "the RGB++ lock",
            pick(&[RGBPP_MAINNET], &[RGBPP_SIGNET, RGBPP_TESTNET3]),
            LockShape::TypedOutput,
            false,
        ),
        lock(
            "the BTC time lock",
            pick(&[BTC_TIME_MAINNET], &[BTC_TIME_SIGNET, BTC_TIME_TESTNET3]),
            LockShape::FromRgbpp,
            false,
        ),
        lock(
            "the UTXOSwap intent lock",
            pick(&[UTXOSWAP_INTENT_MAINNET], &[UTXOSWAP_INTENT_TESTNET]),
            LockShape::Intent,
            false,
        ),
        lock(
            "the Stable++ vault lock",
            pick(&[STABLEPP_VAULT_MAINNET], &[]),
            LockShape::Plain { args_len: 20 },
            false,
        ),
        lock(
            "the Stable++ intent lock",
            pick(&[STABLEPP_INTENT_MAINNET], &[]),
            LockShape::Plain { args_len: 20 },
            false,
        ),
        lock(
            "the .cell account lock",
            pick(
                &[DOTCELL_ACCOUNT_LOCK_MAINNET],
                &[DOTCELL_ACCOUNT_LOCK_TESTNET],
            ),
            LockShape::Plain { args_len: 0 },
            false,
        ),
        lock(
            "the .cell sale lock",
            pick(&[DOTCELL_SALE_LOCK_MAINNET], &[DOTCELL_SALE_LOCK_TESTNET]),
            LockShape::Listing,
            false,
        ),
        lock(
            "the Fiber funding lock",
            pick(&[FIBER_FUNDING_MAINNET], &[FIBER_FUNDING_TESTNET]),
            LockShape::Plain { args_len: 20 },
            false,
        ),
        lock(
            "the Fiber commitment lock",
            pick(&[FIBER_COMMITMENT_MAINNET], &[FIBER_COMMITMENT_TESTNET]),
            LockShape::Plain { args_len: 57 },
            false,
        ),
        lock(
            "anyone-can-pay",
            pick(&[ACP_MAINNET], &[ACP_TESTNET, ACP_TESTNET_DEPRECATED]),
            LockShape::Plain { args_len: 20 },
            true,
        ),
        lock(
            "the second multisig",
            pick(&[MULTISIG_MAINNET], &[MULTISIG_TESTNET]),
            LockShape::Plain { args_len: 20 },
            true,
        ),
        lock(
            "omni-lock",
            pick(
                &[OMNILOCK_MAINNET, OMNILOCK_MAINNET_2],
                &[OMNILOCK_TESTNET, OMNILOCK_TESTNET_2],
            ),
            LockShape::Plain { args_len: 22 },
            true,
        ),
        lock(
            "pw-lock",
            pick(&[PW_LOCK_MAINNET], &[PW_LOCK_TESTNET]),
            LockShape::Plain { args_len: 20 },
            true,
        ),
        lock(
            "JoyID",
            pick(&[JOYID_MAINNET], &[JOYID_TESTNET]),
            LockShape::Plain { args_len: 22 },
            true,
        ),
    ]
    .into_iter()
    .filter(|lock| !lock.other.is_empty())
    .collect()
}

/// A `.cell` name of `network` owned by `owner` and managed by `[0x21; 20]`:
/// the Cells Account type script and lock of that network, under its
/// namespace (the layout of [`dotcell_name_under`], which is mainnet's and
/// sets the manager to the owner).
fn dotcell_name_on(
    network: &str,
    capacity_ckb: u64,
    label: &str,
    owner: [u8; 20],
) -> (CellOutput, String) {
    let (lock_code, type_code, namespace) = if network == "mainnet" {
        (
            DOTCELL_ACCOUNT_LOCK_MAINNET,
            DOTCELL_ACCOUNT_TYPE_MAINNET,
            DOTCELL_NAMESPACE_MAINNET,
        )
    } else {
        (
            DOTCELL_ACCOUNT_LOCK_TESTNET,
            DOTCELL_ACCOUNT_TYPE_TESTNET,
            DOTCELL_NAMESPACE,
        )
    };
    let mut bytes = vec![3u8];
    bytes.extend_from_slice(&DotCellParser::records_hash(&[0, 0]));
    bytes.extend_from_slice(&[0u8; 20]);
    bytes.extend_from_slice(&4_102_444_800u64.to_le_bytes()[..5]);
    bytes.extend_from_slice(&owner);
    bytes.extend_from_slice(&[0x21; 20]);
    bytes.extend_from_slice(label.as_bytes());
    (
        output(
            capacity_ckb,
            by_type(lock_code, &[]),
            Some(Script {
                code_hash: type_code.to_string(),
                hash_type: "type".to_string(),
                args: namespace.to_string(),
            }),
        ),
        data(&bytes),
    )
}

/// A script under `code_hash` by `type`.
fn by_type(code_hash: &str, args: &[u8]) -> Script {
    Script {
        code_hash: code_hash.to_string(),
        hash_type: "type".to_string(),
        args: format!("0x{}", hex::encode(args)),
    }
}

/// An xUDT type script whose args `seed` sets (one type group a cell).
fn xudt_of(seed: u8) -> Script {
    Script {
        args: format!("0x{}", hex::encode([seed; 32])),
        ..xudt_type()
    }
}

/// 36 bytes of RGB++ lock args: output index 1, a BTC txid of `seed`.
fn rgbpp_args(seed: u8) -> Vec<u8> {
    let mut args = 1u32.to_le_bytes().to_vec();
    args.extend([seed; 32]);
    args
}

/// UTXOSwap AddLiquidity intent args (a mainnet vector) naming `owner`'s
/// lock as the intent's owner.
fn intent_args(owner: u8) -> Vec<u8> {
    let mut args = hex::decode("0001d85947f67df16556a1caef3b7f939a69fb2329273406698f36e9bdf46db404176859b0ba3a6b00000000000000000000000000000000013a219800000000000000000000000000805e9700000000000000000000000000506c0300000000000000000000000000ee670300000000000000000000000000").unwrap();
    let owner_hash = ckbadger_indexer::parser::ScriptParser::compute_script_hash(&lock(owner));
    args[..20].copy_from_slice(&owner_hash[..20]);
    args
}

/// The first 20 bytes of `script`'s hash (a `.cell` owner).
fn hash20(script: &Script) -> [u8; 20] {
    ckbadger_indexer::parser::ScriptParser::compute_script_hash(script)[..20]
        .try_into()
        .unwrap()
}

/// Every reference of `lock`, its own first: `(code hash, is the other
/// network's)`.
fn lock_references(lock: &NetworkLock) -> Vec<(&'static str, bool)> {
    lock.own
        .iter()
        .map(|&code| (code, false))
        .chain(lock.other.iter().map(|&code| (code, true)))
        .collect()
}

/// The tag of the block-2 transaction of the `n`th lock of
/// [`network_locks`].
fn network_lock_tag(n: usize) -> u16 {
    0x0210 + n as u16
}

/// Re-sync round E, rule 1, on `network`: block 1 makes RGB++ cells (one per
/// BTC time lock reference, tx 0x0101) and `.cell` names (one per sale lock
/// reference, tx 0x0102); block 2 has one transaction per lock of
/// [`network_locks`] ([`network_lock_tag`]), making a cell under each of its
/// references by its shape, the network's own beside the other network's
/// (a sale lock reference's cell is the offer cell of a name handed to it).
fn network_locks_chain(network: &str) -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let locks = network_locks(network);
    let rgbpp_own = if network == "mainnet" {
        RGBPP_MAINNET
    } else {
        RGBPP_TESTNET3
    };
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..24).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    let btc = locks
        .iter()
        .find(|lock| lock.shape == LockShape::FromRgbpp)
        .map(lock_references)
        .unwrap_or_default();
    let sales = locks
        .iter()
        .find(|lock| lock.shape == LockShape::Listing)
        .map(lock_references)
        .unwrap_or_default();
    // Block 1: the RGB++ cells the BTC time lock cells come from, the names
    // the offer cells take.
    let mut seeds: Vec<(CellOutput, String)> = (0..btc.len())
        .map(|k| {
            let (cell, bytes) = typed(1_000, 0, xudt_of(0x60 + k as u8), &amount(100));
            (
                CellOutput {
                    lock: by_type(rgbpp_own, &rgbpp_args(0x60 + k as u8)),
                    ..cell
                },
                bytes,
            )
        })
        .collect();
    seeds.push(plain(FUND - 1_000 * btc.len() as u64 - 1, 0x20));
    let mut names: Vec<(CellOutput, String)> = (0..sales.len())
        .map(|k| dotcell_name_on(network, 1_000, &format!("sale{k}"), [0x21; 20]))
        .collect();
    let mut name_witnesses = vec![witness_with_records(&[0, 0]); sales.len()];
    names.push(plain(FUND - 1_000 * sales.len() as u64 - 1, 0x21));
    name_witnesses.push("0x".to_string());
    chain.push(
        t(1),
        vec![
            tx(0x0101, vec![funding(0)], seeds, vec![]),
            tx(0x0102, vec![funding(1)], names, name_witnesses),
        ],
    );
    // Block 2: one transaction a lock.
    let mut txs = Vec::new();
    for (n, network_lock) in locks.iter().enumerate() {
        let funder = 2 + n as u32;
        let owner = 0x20 + funder as u8;
        let refs = lock_references(network_lock);
        let mut inputs = vec![funding(funder)];
        let mut outputs = Vec::new();
        let mut witnesses = Vec::new();
        for (k, &(code, _)) in refs.iter().enumerate() {
            let seed = 0x40 + k as u8;
            match network_lock.shape {
                LockShape::TypedOutput => {
                    let (cell, bytes) = typed(500, 0, xudt_of(seed), &amount(10));
                    outputs.push((
                        CellOutput {
                            lock: by_type(code, &rgbpp_args(seed)),
                            ..cell
                        },
                        bytes,
                    ));
                }
                LockShape::FromRgbpp => {
                    inputs.push(input(tx_hash(0x0101), k as u32));
                    let (cell, bytes) = typed(999, 0, xudt_of(0x60 + k as u8), &amount(100));
                    let mut args = vec![0x01; 4];
                    args.extend([seed; 32]);
                    outputs.push((
                        CellOutput {
                            lock: by_type(code, &args),
                            ..cell
                        },
                        bytes,
                    ));
                }
                LockShape::Intent => outputs.push((
                    output(500, by_type(code, &intent_args(owner)), None),
                    "0x".to_string(),
                )),
                LockShape::Listing => {
                    inputs.push(input(tx_hash(0x0102), k as u32));
                    let mut sale_args = [seed; 32].to_vec();
                    sale_args.extend(1_000_000_000_000u64.to_le_bytes());
                    let sale_lock = by_type(code, &sale_args);
                    witnesses.push(witness_with_records(&[0, 0]));
                    outputs.push(dotcell_name_on(
                        network,
                        1_000,
                        &format!("sale{k}"),
                        hash20(&sale_lock),
                    ));
                    witnesses.push("0x".to_string());
                    outputs.push((output(100, sale_lock, None), "0x".to_string()));
                }
                LockShape::Plain { args_len } => outputs.push((
                    output(500, by_type(code, &vec![seed; args_len]), None),
                    "0x".to_string(),
                )),
            }
        }
        let spent: u64 = outputs
            .iter()
            .map(|(cell, _)| {
                u64::from_str_radix(cell.capacity.trim_start_matches("0x"), 16).unwrap()
            })
            .sum::<u64>()
            / 100_000_000;
        let brought: u64 = match network_lock.shape {
            LockShape::FromRgbpp | LockShape::Listing => 1_000 * refs.len() as u64,
            _ => 0,
        };
        outputs.push(plain(FUND + brought - spent - 1, owner));
        if !witnesses.is_empty() {
            witnesses.push("0x".to_string());
            witnesses.resize(inputs.len().max(outputs.len()), "0x".to_string());
        }
        txs.push(tx(network_lock_tag(n), inputs, outputs, witnesses));
    }
    chain.push(t(2), txs);
    chain.blocks
}

/// What a store must hold of the `n`th lock's transaction of
/// [`network_locks_chain`]: its protocol actions as `(protocol, action)`,
/// sorted; the code hashes of its called locks, sorted. A cell under the
/// other network's reference is read as the cell of a lock nothing
/// registers: it makes no action of its own and is a called lock.
fn expected_network_lock_tx(
    network: &str,
    lock: &NetworkLock,
) -> (Vec<(String, String)>, Vec<String>) {
    let refs = lock_references(lock);
    let own = refs.iter().filter(|(_, other)| !other).count();
    let other = refs.len() - own;
    let actions: Vec<(&str, &str)> = match lock.shape {
        LockShape::TypedOutput => vec![("rgbpp", "receive"); own],
        // The other network's cell is no BTC time lock: the RGB++ cell left
        // for a lock RGB++ does not know.
        LockShape::FromRgbpp => std::iter::repeat_n(("rgbpp", "btc_time_locked"), own)
            .chain(std::iter::repeat_n(("rgbpp", "leap_to_ckb"), other))
            .collect(),
        LockShape::Intent => vec![("utxoswap", "add_liquidity_submitted"); own],
        // The other network's offer cell is no sale: the name is
        // transferred to a lock.
        LockShape::Listing => std::iter::repeat_n(("dotcell", "list"), own)
            .chain(std::iter::repeat_n(("dotcell", "transfer"), other))
            .collect(),
        LockShape::Plain { .. } => match lock.what {
            "the Stable++ vault lock" => vec![("stablepp", "open_vault"); own],
            "the Stable++ intent lock" => vec![("stablepp", "interaction"); own],
            "the Fiber funding lock" => vec![("fiber", "channel_open"); own],
            _ => vec![],
        },
    };
    let mut actions: Vec<(String, String)> = actions
        .into_iter()
        .map(|(protocol, action)| (protocol.to_string(), action.to_string()))
        .collect();
    actions.sort();
    let mut calls: Vec<String> = refs
        .iter()
        .filter(|(_, other)| *other || !lock.standard)
        .map(|(code, _)| code.to_string())
        .collect();
    if lock.shape == LockShape::Listing {
        // The names' own lock, the network's Cells Account lock (a protocol
        // lock, so a called one).
        calls.push(
            if network == "mainnet" {
                DOTCELL_ACCOUNT_LOCK_MAINNET
            } else {
                DOTCELL_ACCOUNT_LOCK_TESTNET
            }
            .to_string(),
        );
    }
    calls.sort();
    calls.dedup();
    (actions, calls)
}

/// What a store holds of transaction `tag`: its protocol actions as
/// `(protocol, action)`, sorted; the code hashes of its called locks,
/// sorted.
fn network_lock_tx_of(store: &CkbadgerStore, tag: u16) -> (Vec<(String, String)>, Vec<String>) {
    let hash = tx_hash(tag);
    let (block, tx_index) = store.get_tx_location(&hash).unwrap().unwrap();
    let actions = store
        .get_tx_actions(block, tx_index, &hash)
        .unwrap()
        .expect("the activity row");
    let mut protocol_actions: Vec<(String, String)> = actions
        .protocol_actions
        .iter()
        .map(|action| (action.protocol.clone(), action.action.clone()))
        .collect();
    protocol_actions.sort();
    let mut calls: Vec<String> = actions
        .lock_calls
        .iter()
        .map(|call| format!("0x{}", hex::encode(&call.lock_code_hash)))
        .collect();
    calls.sort();
    calls.dedup();
    (protocol_actions, calls)
}

/// Re-sync round E, rule 1 (the lead's): every reader of the registry asks
/// it for the store's network. For each lock protocol and standard lock one
/// network lists and the other does not, a cell under the other network's
/// `type` reference, made beside one under the network's own (on testnet,
/// the Stable++ locks, which only mainnet deploys, alone), is no action, no
/// protocol count and no standard lock on either network: a called lock like
/// any lock nothing registers. Both sync paths write one store on every cut
/// (the live path a block a batch, in one batch, in chunks, the parser
/// ahead), and every block rolls back byte-equal.
///
/// The union of both networks' references read each such cell as its lock's
/// (an RGB++ `receive`, a `btc_time_locked`, an intent `submitted` for ever,
/// a Stable++ `open_vault` on testnet, a `.cell` listing) and each standard
/// lock's as a lock no transaction calls.
#[tokio::test]
async fn a_lock_under_the_other_networks_type_id_is_an_ordinary_cell_on_both_sync_paths() {
    let mut wrong = Vec::new();
    for network in ["mainnet", "testnet"] {
        let chain = network_locks_chain(network);
        assert_written_alike_everywhere_on(network, &format!("{network} locks"), &chain).await;
        let (bulk, per_block, one_batch) = three_ways_on(network, &chain, 2)
            .await
            .unwrap_or_else(|stops| panic!("{network}: {stops}"));
        for (n, lock) in network_locks(network).iter().enumerate() {
            let expected = expected_network_lock_tx(network, lock);
            for (path, store) in [
                ("bulk", &bulk.domain),
                ("live, a block a batch", &per_block.domain),
                ("live, one batch", &one_batch.domain),
            ] {
                let held = network_lock_tx_of(store, network_lock_tag(n));
                if held != expected {
                    wrong.push(format!(
                        "{network}, {}, {path}: held {held:?}, not {expected:?}",
                        lock.what
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// ---------------------------------------------------------------------------
// Re-sync round E, rule 2: a binary's data-hash pair is the protocol's only
// where the protocol's contract validates the cell
// ---------------------------------------------------------------------------

/// The RGB++ lock and BTC time lock mainnet binaries
/// (`docs/metadata/scripts/rgb.toml`, `btc-time-lock.toml` `version_hash`).
const RGBPP_BINARY_MAINNET: &str =
    "0x1c629e18b5b072b44c8befe045ce78ea662bac8dafe614e89629e6b688601324";
const BTC_TIME_LOCK_BINARY_MAINNET: &str =
    "0xfac2c0484baf71419420c6abcbd4a54c4f6061eb34fe703e8f254dbeb0439699";

/// The `.bit Cell` type script by the mainnet Type ID with these args.
fn bit_cell_by_type(args: &[u8]) -> Script {
    Script {
        args: format!("0x{}", hex::encode(args)),
        ..crate::object_protocol_state::create_bit_cell_type_script()
    }
}

/// Re-sync round E, rule 2, on mainnet. Block 1: tx 0x0101 makes a real
/// `.bit Cell` (by its `type` pair, the id of [`REAL_BIT_CELL_ARGS`], owner
/// 0x01); tx 0x0102 the real `.bit` AccountCell `named.bit` (owner 0x02, its
/// witness). Block 2: tx 0x0201 moves the `.bit Cell` (owner 0x03), tx 0x0202
/// the account (owner 0x04). With `binary_cells`, each transaction also holds
/// cells under the binary's data-hash pair (`data1`), placed after the real
/// item's outputs: in 0x0101 a `.bit Cell` of the real item's id and two of
/// one other id; in 0x0102 an AccountCell of the real account's id and two of
/// one other id; in 0x0103 an xUDT cell under the RGB++ lock binary and one
/// under the BTC time lock binary; block 2 spends every one of them (0x0201,
/// 0x0202, 0x0203).
fn binary_pair_cells_chain(binary_cells: bool) -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let id = hex::decode(REAL_BIT_CELL_ARGS).unwrap();
    let other_id = [0x5e; 32];
    let bit_cell_data = hex::decode(REAL_BIT_CELL_DATA).unwrap();
    let witness = encode_dotbit_account_cell_witness(&NAMED_ACCOUNT, NAMED_LABEL);
    let account_data = dotbit_data_of(NAMED_ACCOUNT, &witness);
    let other_account = dotbit_data_of([0x6e; 20], &witness);
    let extra = |cells: Vec<(CellOutput, String)>| if binary_cells { cells } else { vec![] };
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..4).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    let mut bit_cells = vec![
        typed(1_000, 0x01, bit_cell_by_type(&id), &bit_cell_data),
        plain(FUND - 1_000 - 4 * 300 - 1, 0x20),
    ];
    bit_cells.extend(extra(vec![
        typed(
            300,
            0x11,
            binary_pair(BIT_CELL_BINARY_MAINNET, &id),
            &bit_cell_data,
        ),
        typed(
            300,
            0x12,
            binary_pair(BIT_CELL_BINARY_MAINNET, &other_id),
            &bit_cell_data,
        ),
        typed(
            300,
            0x13,
            binary_pair(BIT_CELL_BINARY_MAINNET, &other_id),
            &bit_cell_data,
        ),
    ]));
    let mut accounts = vec![
        typed(1_000, 0x02, dotbit_type(), &account_data),
        plain(FUND - 1_000 - 4 * 300 - 1, 0x21),
    ];
    accounts.extend(extra(vec![
        typed(
            300,
            0x14,
            binary_pair(ACCOUNT_CELL_BINARY_MAINNET, &[]),
            &account_data,
        ),
        typed(
            300,
            0x15,
            binary_pair(ACCOUNT_CELL_BINARY_MAINNET, &[]),
            &other_account,
        ),
        typed(
            300,
            0x16,
            binary_pair(ACCOUNT_CELL_BINARY_MAINNET, &[]),
            &other_account,
        ),
    ]));
    let mut locks = vec![plain(FUND - 2 * 300 - 1, 0x22)];
    locks.extend(extra(vec![
        locked_by(
            300,
            RGBPP_BINARY_MAINNET,
            "data1",
            &rgbpp_args(0x71),
            Some(xudt_of(0x71)),
            &amount(10),
        ),
        locked_by(
            300,
            BTC_TIME_LOCK_BINARY_MAINNET,
            "data1",
            &[0x72; 36],
            Some(xudt_of(0x72)),
            &amount(10),
        ),
    ]));
    let witnesses = |count: usize| vec!["0x".to_string(); count];
    let mut account_witnesses = vec![witness.clone()];
    account_witnesses.resize(accounts.len(), "0x".to_string());
    chain.push(
        t(1),
        vec![
            tx(0x0101, vec![funding(0)], bit_cells, witnesses(1)),
            tx(0x0102, vec![funding(1)], accounts, account_witnesses),
            tx(0x0103, vec![funding(2)], locks, witnesses(1)),
        ],
    );
    let spent = |tag: u16| -> Vec<CellInput> {
        if binary_cells {
            (0..3).map(|k| input(tx_hash(tag), 2 + k)).collect()
        } else {
            vec![]
        }
    };
    let mut block2 = vec![
        tx(
            0x0201,
            [vec![input(tx_hash(0x0101), 0)], spent(0x0101)].concat(),
            [
                vec![typed(999, 0x03, bit_cell_by_type(&id), &bit_cell_data)],
                extra(vec![plain(899, 0x31)]),
            ]
            .concat(),
            vec![],
        ),
        tx(
            0x0202,
            [vec![input(tx_hash(0x0102), 0)], spent(0x0102)].concat(),
            [
                vec![typed(999, 0x04, dotbit_type(), &account_data)],
                extra(vec![plain(899, 0x32)]),
            ]
            .concat(),
            vec![witness.clone()],
        ),
    ];
    if binary_cells {
        block2.push(tx(
            0x0203,
            vec![input(tx_hash(0x0103), 1), input(tx_hash(0x0103), 2)],
            vec![plain(599, 0x33)],
            vec![],
        ));
    }
    chain.push(t(2), block2);
    chain.blocks
}

/// The item rows of a store, the unindexed-protocol markers among them
/// ([`ITEM_ROW_CFS`], whole): a cell no protocol's pair names carries none.
fn item_rows_and_markers(store: &CkbadgerStore) -> Dump {
    dump_domain(store)
        .into_iter()
        .filter(|((cf, _), _)| ITEM_ROW_CFS.contains(cf))
        .collect()
}

/// Re-sync round E, rule 2 (the lead's): an item pair is one by which the
/// protocol's contract validates the cell. By the contracts' source, the
/// did-cell-type contract (`.bit Cell`) checks only the cells under its Type
/// ID by `type` (das-core `find_cells_by_type_id`), the account-cell-type
/// contract (`.bit` AccountCell) leaves an AccountCell's creation to types
/// that find AccountCells by the configured Type ID alone, and the RGB++ and
/// BTC time locks read their config from the transaction that holds the code
/// cell their own pair names, so under a data-hash pair the spender chooses
/// it: a cell under any of these binaries by a data hash type is checked as
/// no protocol cell is. Such cells are ordinary cells on both sync paths:
/// created and spent, of the real item's id beside the real item, two of one
/// id created and spent together, the real items' rows are those of the
/// chain without them, they carry no marker and make no action; neither path
/// stops; three ways, every cut, the parser ahead, every block rolled back.
///
/// The registry registered every version's binary by data, data1 and data2,
/// so these cells were the protocols': a forged `.bit Cell` identity, the
/// real one's row taken over, and the sync stopped at two of one id spent
/// ("`.bit Cell` identity already consumed").
///
/// The chain uses each binary by `data1`; by `data` and `data2`, and the
/// other network's binaries, these pairs are held by the pin of every
/// registered pair (`tests/layout_rows.rs`), which holds none of them
/// (re-sync round E, round 5, K5).
#[tokio::test]
async fn a_cell_under_a_binary_whose_contract_does_not_validate_it_is_an_ordinary_cell() {
    let chain = binary_pair_cells_chain(true);
    let alone = binary_pair_cells_chain(false);
    assert_written_alike_everywhere("binary-pair cells", &chain).await;
    let mut wrong = Vec::new();
    for tip in 1..chain.len() {
        let (bulk, per_block, one_batch) = on_three_ways(&chain, tip)
            .await
            .unwrap_or_else(|stops| panic!("tip {tip}: {stops}"));
        let (alone_bulk, ..) = on_three_ways(&alone, tip)
            .await
            .unwrap_or_else(|stops| panic!("tip {tip}, the items alone: {stops}"));
        let expected = item_rows_and_markers(&alone_bulk.domain);
        for (path, store) in [
            ("bulk", &bulk.domain),
            ("live, a block a batch", &per_block.domain),
            ("live, one batch", &one_batch.domain),
        ] {
            if let Err(report) = compare_dumps(
                &item_rows_and_markers(store),
                &expected,
                &format!("tip {tip}, {path}: the items' rows vs the items alone"),
            ) {
                wrong.push(report);
            }
            for tag in [0x0103, 0x0203] {
                if tip == 1 && tag == 0x0203 {
                    continue;
                }
                let (actions, _) = network_lock_tx_of(store, tag);
                if !actions.is_empty() {
                    wrong.push(format!("tip {tip}, {path}, tx {tag:#06x}: {actions:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The account an AccountCell with 20 non-zero bytes of type args names by
/// its data (re-sync round E, E-add 1).
const ARGS_CELL_DATA_ACCOUNT: [u8; 20] = [0x6c; 20];

/// The `.bit` AccountCell type script with `args`.
fn dotbit_type_with_args(args: &[u8]) -> Script {
    Script {
        args: format!("0x{}", hex::encode(args)),
        ..dotbit_type()
    }
}

/// E-add 1's chain:
/// 1: `named.bit` created with its witness (0x0101, owner 0x61); an
///    AccountCell whose type args are `named.bit`'s id and whose data names
///    [`ARGS_CELL_DATA_ACCOUNT`] (0x0102, owner 0x66);
/// 2: the args cell spent to a plain cell (0x0201).
fn account_cell_with_type_args_chain() -> Vec<BlockResponseWithCycles> {
    use crate::object_protocol_state::encode_dotbit_account_cell_witness_at;
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let first = encode_dotbit_account_cell_witness_at(
        &NAMED_ACCOUNT,
        NAMED_LABEL,
        FIRST_REGISTERED_AT,
        FIRST_STATUS,
    );
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..2).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    chain.push(
        t(1),
        vec![
            tx(
                0x0101,
                vec![funding(0)],
                vec![
                    typed(
                        1_000,
                        0x61,
                        dotbit_type(),
                        &dotbit_data_of(NAMED_ACCOUNT, &first),
                    ),
                    plain(FUND - 1_001, 0x20),
                ],
                vec![first.clone()],
            ),
            tx(
                0x0102,
                vec![funding(1)],
                vec![
                    typed(
                        1_000,
                        0x66,
                        dotbit_type_with_args(&NAMED_ACCOUNT),
                        &dotbit_data(ARGS_CELL_DATA_ACCOUNT),
                    ),
                    plain(FUND - 1_001, 0x21),
                ],
                vec![],
            ),
        ],
    );
    chain.push(
        t(2),
        vec![tx(
            0x0201,
            vec![input(tx_hash(0x0102), 0)],
            vec![plain(999, 0x66)],
            vec![],
        )],
    );
    chain.blocks
}

/// Re-sync round E, E-add 1: a `.bit` account's id is the bytes the DAS
/// contracts bind, `data[32..52]` (das-core `data_parser::account_cell::get_id`;
/// proposal-cell-type `is_account_correct` and `verify_witness_id` check the
/// account's hash and the witness's id against them), never the cell's type
/// args, which no DAS contract reads for an AccountCell: the cells they check
/// are found by code hash and hash type alone (das-core
/// `find_cells_by_type_id`, proposal-cell-type `verify_cell_type_id`). So an
/// AccountCell with 20 non-zero bytes of type args is the account its data
/// names: `named.bit`'s row is its own cell's at every tip, the args cell's
/// account has its own row, on both sync paths (three ways, every cut, the
/// parser ahead, every block rolled back).
///
/// The read took the id from the type args when they were 20 non-zero
/// bytes, so the args cell was filed under `named.bit`'s id: another
/// account's row rewritten by a cell its contract never bound to that id.
#[tokio::test]
async fn an_account_cell_is_the_account_its_data_names_whatever_its_type_args() {
    let chain = account_cell_with_type_args_chain();
    let owner = |byte: u8| {
        Some(ckbadger_indexer::parser::ScriptParser::compute_script_hash(&lock(byte)).to_vec())
    };
    let mut wrong = Vec::new();
    for tip in 1..chain.len() {
        let (bulk, per_block, one_batch) = on_three_ways(&chain, tip)
            .await
            .unwrap_or_else(|stops| panic!("tip {tip}: {stops}"));
        for (path, store) in [
            ("bulk", &bulk.domain),
            ("live, a block a batch", &per_block.domain),
            ("live, one batch", &one_batch.domain),
        ] {
            let named = identity_entry(
                store,
                ckbadger_store::types::IdentityStandard::DotBit,
                &NAMED_ACCOUNT,
            )
            .map(|entry| (entry.name, entry.owner_lock_hash, entry.is_live));
            let expected = Some((Some(NAMED_LABEL.to_string()), owner(0x61), true));
            if named != expected {
                wrong.push(format!(
                    "tip {tip}, {path}: named.bit's row is {named:?}, not {expected:?}"
                ));
            }
            let other = identity_entry(
                store,
                ckbadger_store::types::IdentityStandard::DotBit,
                &ARGS_CELL_DATA_ACCOUNT,
            )
            .map(|entry| entry.is_live);
            let expected = Some(tip == 1);
            if other != expected {
                wrong.push(format!(
                    "tip {tip}, {path}: the account the args cell's data names is live {other:?}, \
                     not {expected:?}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_written_alike_everywhere("an AccountCell under type args", &chain).await;
}

/// A `.cell` cell of mainnet's namespace with `next`: the ring root when
/// `label` is empty (owner zero), else a name owned and managed by `owner`.
fn dotcell_ring_cell(label: &str, next: [u8; 20], owner: [u8; 20]) -> (CellOutput, String) {
    dotcell_ring_cell_managed(label, next, owner, owner)
}

/// [`dotcell_ring_cell`] with a manager of its own (a name listed under a
/// Sale Lock keeps its manager).
fn dotcell_ring_cell_managed(
    label: &str,
    next: [u8; 20],
    owner: [u8; 20],
    manager: [u8; 20],
) -> (CellOutput, String) {
    let (cell, _) = dotcell_name(1_000, label, owner);
    let mut bytes = vec![3u8];
    bytes.extend_from_slice(&DotCellParser::records_hash(&[0, 0]));
    bytes.extend_from_slice(&next);
    bytes.extend_from_slice(&4_102_444_800u64.to_le_bytes()[..5]);
    bytes.extend_from_slice(&owner);
    bytes.extend_from_slice(&manager);
    bytes.extend_from_slice(label.as_bytes());
    (cell, data(&bytes))
}

/// F1's chain on the parity runner (no chain here drew a registration with
/// its root): block 1 creates the ring root; block 2 registers `ring.cell`
/// after it, re-creating the root beside the name (`[output 0: the root,
/// output 1: the name]`, as mainnet's registrations of blocks 20,516,387 to
/// 20,518,585); block 3 recycles the name, re-creating the root alone.
fn root_registration_chain() -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let records = witness_with_records(&[0, 0]);
    let name_id = ckbadger_store::types::derive_dotcell_id(ROOT_REGISTERED_LABEL);
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..2).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    chain.push(
        t(1),
        vec![tx(
            0x0101,
            vec![funding(0)],
            vec![
                dotcell_ring_cell("", [0; 20], [0; 20]),
                plain(FUND - 1_001, 0x20),
            ],
            vec![records.clone(), "0x".to_string()],
        )],
    );
    chain.push(
        t(2),
        vec![tx(
            0x0201,
            vec![input(tx_hash(0x0101), 0), funding(1)],
            vec![
                dotcell_ring_cell("", name_id, [0; 20]),
                dotcell_ring_cell(ROOT_REGISTERED_LABEL, [0; 20], [0x55; 20]),
                plain(FUND - 1_001, 0x21),
            ],
            vec![records.clone(), records.clone(), "0x".to_string()],
        )],
    );
    chain.push(
        t(3),
        vec![tx(
            0x0301,
            vec![input(tx_hash(0x0201), 0), input(tx_hash(0x0201), 1)],
            vec![dotcell_ring_cell("", [0; 20], [0; 20])],
            vec![records, "0x".to_string()],
        )],
    );
    chain.blocks
}

const ROOT_REGISTERED_LABEL: &str = "ring.cell";

/// Re-sync round E, round 2, F1, on the parity runner: a registration that
/// re-creates the ring root, and a recycle that re-creates it alone, write
/// the name's identity row and none for the root, on both sync paths (three
/// ways, every cut, the parser ahead, every block rolled back). The 500 F1
/// fixes was the API's (`routes/collection_context.rs`): this chain wrote one
/// store before the fix as after it.
#[tokio::test]
async fn a_registration_that_re_creates_the_ring_root_writes_the_name_alone() {
    let chain = root_registration_chain();
    let name_id = ckbadger_store::types::derive_dotcell_id(ROOT_REGISTERED_LABEL);
    let root_id = ckbadger_store::types::derive_dotcell_id("");
    let mut wrong = Vec::new();
    for tip in 1..chain.len() {
        let (bulk, per_block, one_batch) = on_three_ways(&chain, tip)
            .await
            .unwrap_or_else(|stops| panic!("tip {tip}: {stops}"));
        for (path, store) in [
            ("bulk", &bulk.domain),
            ("live, a block a batch", &per_block.domain),
            ("live, one batch", &one_batch.domain),
        ] {
            let standard = ckbadger_store::types::IdentityStandard::DotCell;
            let name = identity_entry(store, standard, &name_id).map(|entry| entry.is_live);
            let expected = (tip >= 2).then_some(tip == 2);
            if name != expected {
                wrong.push(format!(
                    "tip {tip}, {path}: the name's row is live {name:?}, not {expected:?}"
                ));
            }
            if let Some(root) = identity_entry(store, standard, &root_id) {
                wrong.push(format!(
                    "tip {tip}, {path}: the ring root has a row: {root:?}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_written_alike_everywhere("a registration beside the ring root", &chain).await;
}

/// Re-sync round E, round 2, G3: the hand-over (the bulk sync's store built to
/// a block and taken over by the live path) at every block of R1's two chains
/// of one m-NFT token id with two live cells, so the state R1 introduced (a
/// row not live while a cell of its id lives) is taken over from a
/// bulk-written store, whole, at every cut.
#[tokio::test]
async fn one_token_id_with_two_live_cells_is_handed_over_at_every_block() {
    assert_handed_over_at_every_block("route (a)", &one_token_id_twice_in_one_tx_chain()).await;
    assert_handed_over_at_every_block("route (b)", &one_token_id_from_two_class_cells_chain())
        .await;
}

/// Re-sync round E, round 2, G3: round C's R6 asked for the two class cells
/// of one class id "with a hand-over in the middle" (the bulk sync's store
/// taken over by the live path); its test took "hand-over" as the cell
/// changing owner. All 20 orders, handed over at every block.
#[tokio::test]
async fn two_class_cells_of_one_id_in_every_order_are_handed_over_at_every_block() {
    let orders = class_event_orders();
    assert_eq!(orders.len(), 20, "{orders:?}");
    for order in orders {
        assert_handed_over_at_every_block(&format!("{order:?}"), &class_order_chain(&order)).await;
    }
}

/// The mainnet `.cell` account deploy build (`dotcell-account.toml`, its
/// `unread` version) and the JoyID binary (`joyid.toml`, `unread`).
const DOTCELL_DEPLOY_BINARY_MAINNET: &str =
    "0x8b800e1c5bd79129745939a1b5a8f382d55fe83ef41a9202f64d29287585b150";
const JOYID_BINARY_MAINNET: &str =
    "0x7e1baf1e2c98959b3b2972b57942cd6977afce520551913a6ff4933037848d0a";

/// K1's chain: block 1, one transaction creates two name-shaped cells of
/// one id (`unread.cell`) under the `.cell` deploy build by `data1` with
/// mainnet's namespace as args, and a cell under the JoyID binary by `data1`
/// (0x0101); block 2 spends all three (0x0201).
fn unread_binary_cells_chain() -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let name = |owner: u8| {
        let (_, data) = dotcell_ring_cell("unread", [0; 20], [owner; 20]);
        (
            output(
                1_000,
                lock(owner),
                Some(binary_pair(
                    DOTCELL_DEPLOY_BINARY_MAINNET,
                    &hex::decode(&DOTCELL_NAMESPACE_MAINNET[2..]).unwrap(),
                )),
            ),
            data,
        )
    };
    let joyid = (
        output(1_000, binary_pair(JOYID_BINARY_MAINNET, &[0x4a; 22]), None),
        "0x".to_string(),
    );
    let records = witness_with_records(&[0, 0]);
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..2).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    chain.push(
        t(1),
        vec![tx(
            0x0101,
            vec![funding(0)],
            vec![name(0x51), name(0x52), joyid, plain(FUND - 3_001, 0x20)],
            vec![records.clone(), records, "0x".to_string(), "0x".to_string()],
        )],
    );
    chain.push(
        t(2),
        vec![tx(
            0x0201,
            vec![
                input(tx_hash(0x0101), 0),
                input(tx_hash(0x0101), 1),
                input(tx_hash(0x0101), 2),
            ],
            vec![plain(2_999, 0x53)],
            vec![],
        )],
    );
    chain.blocks
}

/// Re-sync round E, round 5, K1: a version's binary is a protocol's pair by
/// data, data1, data2 only where its `binary_pairs` is `validated`; an
/// `unread` version (no source shown to be that build) registers none. Two
/// name-shaped cells of one id under the `.cell` deploy build by `data1`
/// with mainnet's namespace, created in one transaction and spent: ordinary
/// cells, no item row, marker or action, no stop; a cell under the JoyID
/// binary by `data1`: a lock the creating transaction calls. Three ways,
/// every cut, the parser ahead, every block rolled back.
///
/// An `unread` version kept its binary's pairs, so the two names were the
/// `.cell` protocol's and their creation stopped both paths ("created
/// twice"), and the JoyID cell was a standard lock.
#[tokio::test]
async fn a_cell_under_an_unread_binary_is_an_ordinary_cell() {
    let chain = unread_binary_cells_chain();
    let mut wrong = Vec::new();
    for tip in 1..chain.len() {
        let (bulk, per_block, one_batch) = on_three_ways(&chain, tip)
            .await
            .unwrap_or_else(|stops| panic!("tip {tip}: {stops}"));
        for (path, store) in [
            ("bulk", &bulk.domain),
            ("live, a block a batch", &per_block.domain),
            ("live, one batch", &one_batch.domain),
        ] {
            let items = item_rows_and_markers(store);
            if !items.is_empty() {
                wrong.push(format!("tip {tip}, {path}: item rows {items:?}"));
            }
            // A transaction calls a non-standard lock it creates a cell
            // under (`lock_calls`, the senders' activity).
            let (actions, locks) = network_lock_tx_of(store, 0x0101);
            if !actions.is_empty() || !locks.contains(&JOYID_BINARY_MAINNET.to_string()) {
                wrong.push(format!(
                    "tip {tip}, {path}: the creation's actions {actions:?}, called locks {locks:?}"
                ));
            }
            if tip == 2 {
                let (actions, _) = network_lock_tx_of(store, 0x0201);
                if !actions.is_empty() {
                    wrong.push(format!("tip 2, {path}: the spend's actions {actions:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_written_alike_everywhere("cells under unread binaries", &chain).await;
}

// ---------------------------------------------------------------------------
// Registry 14, fix round S5: a declared retired Type ID on both sync paths
// ---------------------------------------------------------------------------

/// The Type ID args of the copy the operator's registry declares retired.
const DECLARED_ARGS: [u8; 32] = [0x6d; 32];
/// The block whose transaction consumes the copy's code cell with no successor: the declared
/// block.
const DECLARED_AT: usize = 5;
/// The two registered binaries the copy's code cell holds in turn (families `alpha`, `beta`).
const BINARY_X: &[u8] = b"\x7fELF the alpha binary";
const BINARY_Y: &[u8] = b"\x7fELF the beta binary";
const TYPE_ID: &str = "0x00000000000000000000000000000000000000000000000000545950455f4944";

fn ckb_hash(bytes: &[u8]) -> Vec<u8> {
    let mut hasher = ckb_hash::new_blake2b();
    hasher.update(bytes);
    let mut out = vec![0; 32];
    hasher.finalize(&mut out);
    out
}

/// The copy's reference: the hash of (the Type ID code hash, `type`, its args).
fn declared_reference() -> Vec<u8> {
    ckbadger_indexer::parser::ScriptParser::compute_script_hash_raw(
        &ckbadger_store::keys::TYPE_ID_CODE_HASH,
        1,
        &DECLARED_ARGS,
    )
}

fn declared_type_id() -> Script {
    Script {
        code_hash: TYPE_ID.to_string(),
        hash_type: "type".to_string(),
        args: format!("0x{}", hex::encode(DECLARED_ARGS)),
    }
}

/// A cell under the copy's reference (its type script runs the copy's code).
fn under_declared() -> Script {
    Script {
        code_hash: format!("0x{}", hex::encode(declared_reference())),
        hash_type: "type".to_string(),
        args: "0x".to_string(),
    }
}

/// The operator's metadata overlay (`<dir>/scripts/*.toml`): `alpha` and `beta`, each a binary
/// registered by a Type ID of its own (never deployed here), and `first-copy`, which declares
/// the copy retired at [`DECLARED_AT`].
fn declared_overlay() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let scripts = dir.path().join("scripts");
    std::fs::create_dir_all(&scripts).unwrap();
    for (slug, name, binary, anchor) in [
        ("alpha", "Alpha", BINARY_X, [0xa1; 32]),
        ("beta", "Beta", BINARY_Y, [0xb2; 32]),
    ] {
        std::fs::write(
            scripts.join(format!("{slug}.toml")),
            format!(
                "name = \"{name}\"\n\n[mainnet]\n[[mainnet.versions]]\ncanonical_ref_hash = \"0x{}\"\nversion_hash = \"0x{}\"\ncanonical_hash_type = \"type\"\nbinary_pairs = \"unread\"\n",
                hex::encode(anchor),
                hex::encode(ckb_hash(binary)),
            ),
        )
        .unwrap();
    }
    std::fs::write(
        scripts.join("first-copy.toml"),
        format!(
            "name = \"First copy\"\n\n[mainnet.retired]\ncode_hash = \"0x{}\"\nhash_type = \"type\"\nargs = \"0x{}\"\nretired_at = {DECLARED_AT}\n",
            hex::encode(declared_reference()),
            hex::encode(DECLARED_ARGS),
        ),
    )
    .unwrap();
    dir
}

/// The copy's chain: its code cell holds alpha's binary (block 1), cells are created under it
/// (2), its code cell is upgraded to beta's binary (3), one of its cells is consumed (4), its
/// code cell is consumed with no successor at [`DECLARED_AT`], and a block moves nothing of it
/// (6).
fn declared_chain() -> Vec<BlockResponseWithCycles> {
    let mut chain = ChainBuilder::new();
    chain.genesis(T0, (0..4).map(|owner| plain(100_000, owner)).collect());
    let genesis = tx_hash(0xc000);
    chain.push(
        T0 + MINUTE,
        vec![tx(
            0x0101,
            vec![input(genesis, 0)],
            vec![
                typed(1_000, 0x11, declared_type_id(), BINARY_X),
                plain(98_000, 0x01),
            ],
            vec![],
        )],
    );
    chain.push(
        T0 + 2 * MINUTE,
        vec![tx(
            0x0201,
            vec![input(genesis, 1)],
            vec![
                typed(200, 0x12, under_declared(), b"state one"),
                typed(200, 0x13, under_declared(), b"state two"),
                plain(99_000, 0x02),
            ],
            vec![],
        )],
    );
    chain.push(
        T0 + 3 * MINUTE,
        vec![tx(
            0x0301,
            vec![input(tx_hash(0x0101), 0)],
            vec![typed(1_000, 0x11, declared_type_id(), BINARY_Y)],
            vec![],
        )],
    );
    chain.push(
        T0 + 4 * MINUTE,
        vec![tx(
            0x0401,
            vec![input(tx_hash(0x0201), 0)],
            vec![plain(199, 0x12)],
            vec![],
        )],
    );
    assert_eq!(chain.next_number() as usize, DECLARED_AT);
    chain.push(
        T0 + 5 * MINUTE,
        vec![tx(
            0x0501,
            vec![input(tx_hash(0x0301), 0)],
            vec![plain(999, 0x11)],
            vec![],
        )],
    );
    chain.push(
        T0 + 6 * MINUTE,
        vec![tx(
            0x0601,
            vec![input(genesis, 2)],
            vec![plain(99_999, 0x03)],
            vec![],
        )],
    );
    chain.blocks
}

/// Live stores of mainnet with the overlay imported before the first block, as a start does.
fn declared_live_stores(overlay: &tempfile::TempDir) -> Stores {
    let stores = open_stores_on("mainnet");
    ckbadger_indexer::sync::live_test_support::startup_label_import_with(
        &stores.domain,
        "mainnet",
        overlay.path().to_str(),
    )
    .unwrap();
    stores
}

/// `chain[..=tip]` as the bulk sync builds it on a store with the overlay imported.
fn declared_bulk_to(overlay: &tempfile::TempDir, tip: usize) -> FixtureStores {
    let stores = open_fixture_stores();
    ckbadger_indexer::sync::live_test_support::startup_label_import_with(
        &stores.domain,
        "mainnet",
        overlay.path().to_str(),
    )
    .unwrap();
    ckbadger_indexer::sync::bulk_build_into_stores_on_network_for_test(
        &stores.domain,
        &stores._append,
        &declared_chain()[..=tip],
        ckbadger_indexer::parser::registry::Network::Mainnet,
    )
    .unwrap_or_else(|e| panic!("bulk build to {tip}: {e:#}"));
    stores
}

/// A family's (cells, live cells, owned capacity) as its row holds it.
fn family_counts(store: &CkbadgerStore, family: &str) -> (i64, i64, i128) {
    let row = store.get_script_family(family).unwrap().unwrap();
    (
        row.cells_count,
        row.live_cells_count,
        row.owned_capacity_sum,
    )
}

/// Fix round, S5 (read A, findings 6 and 7): a Type ID copy whose code cell holds registered
/// binaries of two other families, cells created under it, and its code cell consumed with no
/// successor at the block the operator's registry declares. Every way writes the same rows: the
/// bulk sync to the tip; the live path a block a batch, the chain in one batch (the declared
/// block in its middle), batches of 0..=3 and 4..=6 (in a batch's middle again), every batch
/// parsed before any is written; the bulk sync to below the block, then the live path across
/// it. Below the block the copy's cells are counted in the family of the binary it runs (beta);
/// from the block on in the declaring family, the binaries staying their families'; the
/// declaration stays in the row the rollup rewrites.
#[tokio::test]
async fn a_declared_retired_type_id_is_written_alike_by_every_way_across_its_block() {
    let overlay = declared_overlay();
    let chain = declared_chain();
    let tip = chain.len() - 1;
    let bulk = declared_bulk_to(&overlay, tip);
    let per_block = declared_live_stores(&overlay);
    sync_prefix(&per_block, &chain, &single_block_plan(chain.len()), 0, tip).await;
    let one_batch = declared_live_stores(&overlay);
    sync_prefix(&one_batch, &chain, std::slice::from_ref(&(0..=tip)), 0, tip).await;
    assert_three_ways_write_one_store_at("declared copy, tip 6: ", &bulk, &per_block, &one_batch);
    let split = declared_live_stores(&overlay);
    sync_prefix(&split, &chain, &[0..=3, 4..=tip], 0, tip).await;
    compare_dumps(
        &rows_both_paths_write(&split.domain),
        &rows_both_paths_write(&per_block.domain),
        "batches 0..=3, 4..=6 vs a block per batch",
    )
    .unwrap_or_else(|report| panic!("{report}"));
    let ahead = declared_live_stores(&overlay);
    write_live_batches_parsed_ahead(
        &ahead.indexer,
        plan_batches(&chain, &single_block_plan(chain.len()), 0, tip),
    )
    .await
    .unwrap();
    compare_dumps(
        &dump_domain(&ahead.domain),
        &dump_domain(&per_block.domain),
        "every batch parsed before any is written vs block by block",
    )
    .unwrap_or_else(|report| panic!("{report}"));

    for cut in [DECLARED_AT - 2, DECLARED_AT - 1] {
        let FixtureStores {
            domain,
            _append: append,
            _dirs,
        } = declared_bulk_to(&overlay, cut);
        let indexer = ckbadger_indexer::sync::live_test_support::restart_with(
            domain.clone(),
            append.clone(),
            "mainnet",
            overlay.path().to_str(),
        )
        .unwrap_or_else(|e| panic!("restart after the bulk build to {cut}: {e:#}"));
        let taken_over = Stores {
            domain,
            _append: append,
            indexer,
            _dirs,
        };
        sync_prefix(
            &taken_over,
            &chain,
            &single_block_plan(chain.len()),
            cut + 1,
            tip,
        )
        .await;
        compare_dumps(
            &rows_both_paths_write(&taken_over.domain),
            &rows_both_paths_write(&per_block.domain),
            &format!("bulk to {cut}, then live across the declared block, vs all live"),
        )
        .unwrap_or_else(|report| panic!("{report}"));
    }

    let declared = Some(ckbadger_store::types::RetiredTypeId {
        reference_hash: declared_reference(),
        retired_at_block: DECLARED_AT as i64,
    });
    for (way, store) in [("bulk", &bulk.domain), ("live", &per_block.domain)] {
        assert_eq!(
            family_counts(store, "first-copy"),
            (2, 1, 200_00000000),
            "{way}"
        );
        assert_eq!(
            family_counts(store, "beta").0,
            0,
            "{way}: the copy runs nothing"
        );
        assert_eq!(
            store
                .get_script_family("first-copy")
                .unwrap()
                .unwrap()
                .retired_type_id,
            declared,
            "{way}: the rollup carries the declaration"
        );
        for (binary, family) in [(BINARY_X, "alpha"), (BINARY_Y, "beta")] {
            assert_eq!(
                store
                    .get_script_version(&ckb_hash(binary))
                    .unwrap()
                    .unwrap()
                    .family_id
                    .as_deref(),
                Some(family),
                "{way}: the binary stays its family's"
            );
        }
    }
    let below = declared_bulk_to(&overlay, DECLARED_AT - 1);
    assert_eq!(
        family_counts(&below.domain, "beta"),
        (2, 1, 200_00000000),
        "below the block"
    );
    assert_eq!(
        family_counts(&below.domain, "first-copy").0,
        0,
        "below the block"
    );
}

/// Fix round, S5: a rollback across the declared block restores the rows of a store synced only
/// to the block before it, and the replay writes the rows at the tip again.
#[tokio::test]
async fn a_rollback_across_a_declared_block_and_its_redo_are_byte_equal() {
    let overlay = declared_overlay();
    let chain = declared_chain();
    let tip = chain.len() - 1;
    let plan = single_block_plan(chain.len());
    let rolled = declared_live_stores(&overlay);
    sync_prefix(&rolled, &chain, &plan, 0, tip).await;
    let at_tip = dump_domain(&rolled.domain);
    let fork = DECLARED_AT - 1;
    reorg_to(&rolled.indexer, fork as i64).await.unwrap();
    let reference = declared_live_stores(&overlay);
    sync_prefix(&reference, &chain, &plan, 0, fork).await;
    compare_dumps(
        &dump_domain(&rolled.domain),
        &dump_domain(&reference.domain),
        &format!("rollback {tip} -> {fork}"),
    )
    .unwrap_or_else(|report| panic!("{report}"));
    assert_eq!(family_counts(&rolled.domain, "beta"), (2, 1, 200_00000000));
    assert_eq!(family_counts(&rolled.domain, "first-copy").0, 0);
    sync_prefix(&rolled, &chain, &plan, fork + 1, tip).await;
    compare_dumps(
        &dump_domain(&rolled.domain),
        &at_tip,
        &format!("replay {} ..= {tip} after rollback to {fork}", fork + 1),
    )
    .unwrap_or_else(|report| panic!("{report}"));
    assert_eq!(
        family_counts(&rolled.domain, "first-copy"),
        (2, 1, 200_00000000)
    );
}

/// Last round, T1 (read A2, finding 3): a start (label import with the operator's overlay, S2's
/// preflight among it, then the store's preparation) on a store the indexer wrote PAST the
/// declared block, by the bulk sync and by the live path: S2 reads no binding there (the copy runs
/// nothing), the start succeeds, and every row is as it was.
#[tokio::test]
async fn a_restart_on_a_store_written_past_a_declared_block_succeeds_and_changes_no_row() {
    let overlay = declared_overlay();
    let chain = declared_chain();
    let tip = chain.len() - 1;
    let bulk = declared_bulk_to(&overlay, tip);
    let before = dump_domain(&bulk.domain);
    let _restarted = ckbadger_indexer::sync::live_test_support::restart_with(
        bulk.domain.clone(),
        bulk._append.clone(),
        "mainnet",
        overlay.path().to_str(),
    )
    .unwrap_or_else(|e| panic!("restart on the bulk-written store at {tip}: {e:#}"));
    compare_dumps(
        &dump_domain(&bulk.domain),
        &before,
        "restart on the bulk-written store past the declared block",
    )
    .unwrap_or_else(|report| panic!("{report}"));

    let mut live = declared_live_stores(&overlay);
    sync_prefix(&live, &chain, &single_block_plan(chain.len()), 0, tip).await;
    let before = dump_domain(&live.domain);
    live.indexer = ckbadger_indexer::sync::live_test_support::restart_with(
        live.domain.clone(),
        live._append.clone(),
        "mainnet",
        overlay.path().to_str(),
    )
    .unwrap_or_else(|e| panic!("restart on the live-written store at {tip}: {e:#}"));
    compare_dumps(
        &dump_domain(&live.domain),
        &before,
        "restart on the live-written store past the declared block",
    )
    .unwrap_or_else(|report| panic!("{report}"));
    assert_eq!(
        family_counts(&live.domain, "first-copy"),
        (2, 1, 200_00000000)
    );
}

/// Last round, T2 (read A2, finding 4): a bulk run that ends EXACTLY at the declared block writes
/// the rows the live path writes at that tip: the copy's cells in the declaring family. (The
/// chain test's bulk runs end at 3, 4 and 6, which an off-by-one in the block the engine stands
/// the script owner at would pass.)
#[tokio::test]
async fn a_bulk_run_ending_at_the_declared_block_writes_the_live_paths_rows() {
    let overlay = declared_overlay();
    let chain = declared_chain();
    let bulk = declared_bulk_to(&overlay, DECLARED_AT);
    let live = declared_live_stores(&overlay);
    sync_prefix(
        &live,
        &chain,
        &single_block_plan(chain.len()),
        0,
        DECLARED_AT,
    )
    .await;
    compare_dumps(
        &rows_both_paths_write(&bulk.domain),
        &rows_both_paths_write(&live.domain),
        "bulk to the declared block vs live to it",
    )
    .unwrap_or_else(|report| panic!("{report}"));
    assert_eq!(
        family_counts(&bulk.domain, "first-copy"),
        (2, 1, 200_00000000)
    );
    assert_eq!(family_counts(&bulk.domain, "beta").0, 0);
}

/// Closing commits, F1 (read A3, finding 2): a start on the stores T2 writes, standing exactly AT
/// the declared block (S2's preflight at `synced == retired_at` reads the reference's binding
/// there), by the bulk sync and by the live path: the start succeeds and the whole domain dump is
/// as it was. Leaving the binding when the live path consumes the code cell with no successor
/// turns the live half red (the preflight refuses). The bulk half has no such mutation: a bulk
/// run whose rows still bind the reference at its last block is refused at finalize (S5), so no
/// bulk store at the block holds a binding.
#[tokio::test]
async fn a_restart_on_a_store_written_at_the_declared_block_succeeds_and_changes_no_row() {
    let overlay = declared_overlay();
    let chain = declared_chain();
    let bulk = declared_bulk_to(&overlay, DECLARED_AT);
    let before = dump_domain(&bulk.domain);
    let _restarted = ckbadger_indexer::sync::live_test_support::restart_with(
        bulk.domain.clone(),
        bulk._append.clone(),
        "mainnet",
        overlay.path().to_str(),
    )
    .unwrap_or_else(|e| panic!("restart on the bulk-written store at {DECLARED_AT}: {e:#}"));
    compare_dumps(
        &dump_domain(&bulk.domain),
        &before,
        "restart on the bulk-written store at the declared block",
    )
    .unwrap_or_else(|report| panic!("{report}"));

    let mut live = declared_live_stores(&overlay);
    sync_prefix(
        &live,
        &chain,
        &single_block_plan(chain.len()),
        0,
        DECLARED_AT,
    )
    .await;
    let before = dump_domain(&live.domain);
    live.indexer = ckbadger_indexer::sync::live_test_support::restart_with(
        live.domain.clone(),
        live._append.clone(),
        "mainnet",
        overlay.path().to_str(),
    )
    .unwrap_or_else(|e| panic!("restart on the live-written store at {DECLARED_AT}: {e:#}"));
    compare_dumps(
        &dump_domain(&live.domain),
        &before,
        "restart on the live-written store at the declared block",
    )
    .unwrap_or_else(|report| panic!("{report}"));
}

// ---------------------------------------------------------------------------
// Re-sync round E, round 7, N1: the `.bit` collection activity index lists a
// transaction only when it touched an AccountCell the index holds
// ---------------------------------------------------------------------------

/// A DAS `ActionData` witness: `"das"` + type `0x00000000` + the molecule
/// table `{ action: Bytes, params: Bytes }` with empty params (the bytes of
/// the in-crate fixture `parser::dotbit::fixtures::das_action_witness`, which
/// an integration test cannot reach).
fn das_action_witness(action: &str) -> String {
    let bytes = |payload: &[u8]| {
        let mut out = (payload.len() as u32).to_le_bytes().to_vec();
        out.extend_from_slice(payload);
        out
    };
    let fields = [bytes(action.as_bytes()), bytes(&[])];
    let header = 4 + 4 * fields.len();
    let total = header + fields.iter().map(Vec::len).sum::<usize>();
    let mut table = (total as u32).to_le_bytes().to_vec();
    let mut offset = header as u32;
    for field in &fields {
        table.extend_from_slice(&offset.to_le_bytes());
        offset += field.len() as u32;
    }
    for field in &fields {
        table.extend_from_slice(field);
    }
    let mut witness = b"das".to_vec();
    witness.extend_from_slice(&[0, 0, 0, 0]);
    witness.extend_from_slice(&table);
    format!("0x{}", hex::encode(witness))
}

/// 1: `moves.bit` registered (an ordinary `.bit` transaction); 2: a
/// transaction carrying the DAS action `edit_account_sale` (a mapped action,
/// an Update) that consumes and creates no AccountCell (mainnet's 18,069:
/// only an AccountSaleCell), beside `moves.bit` moved to a new lock, and a
/// transaction carrying `transfer_account` (a mapped Transfer, which adds to
/// the collection's day) with no AccountCell either (mainnet has two, blocks
/// 4,862,793 and 4,862,884, under an AccountCell type the registry does not
/// hold; round 7, S1).
fn das_action_without_an_account_cell_chain() -> Vec<BlockResponseWithCycles> {
    let witness = encode_dotbit_account_cell_witness(&MOVES_ACCOUNT_ID, "moves.bit");
    let account = |capacity: u64, owner: u8| {
        typed(
            capacity,
            owner,
            dotbit_type(),
            &dotbit_data_of(MOVES_ACCOUNT_ID, &witness),
        )
    };
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..4).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    chain.push(
        T_EVENING,
        vec![tx(
            0x0101,
            vec![funding(0)],
            vec![account(1_000, 0x01), plain(FUND - 1_001, 0x20)],
            vec![witness.clone()],
        )],
    );
    chain.push(
        T_EVENING + 10 * MINUTE,
        vec![
            tx(
                0x0201,
                vec![funding(1)],
                vec![plain(FUND - 1, 0x21)],
                vec![das_action_witness("edit_account_sale")],
            ),
            tx(
                0x0202,
                vec![input(tx_hash(0x0101), 0)],
                vec![account(999, 0x02)],
                vec![witness.clone()],
            ),
            tx(
                0x0203,
                vec![funding(2)],
                vec![plain(FUND - 1, 0x22)],
                vec![das_action_witness("transfer_account")],
            ),
        ],
    );
    chain.blocks
}

/// Re-sync round E, round 7, N1: a transaction with a mapped DAS action and
/// no AccountCell among its inputs and outputs has no `.bit` collection
/// activity row, no daily count and no activity count, on either path: the
/// bulk sync wrote the row and the count for each, and the daily count for
/// the mapped Transfer (an Update adds nothing to a day); the live path none
/// (the bed: 18,076 of 653,283 rows of mainnet's `.bit` feed). The two paths write the same store at
/// every tip and every cut, and roll back byte for byte.
#[tokio::test]
async fn a_das_action_without_an_account_cell_has_no_dotbit_collection_row_on_either_path() {
    assert_written_alike_everywhere(
        "a DAS action without an AccountCell",
        &das_action_without_an_account_cell_chain(),
    )
    .await;
}

// ---------------------------------------------------------------------------
// Lane "the `.bit` collection row says what its items' cells did" (layout
// 14): an identity collection activity row's actions are its items' actions,
// on both sync paths (round 1: `.bit`; round 2: did:ckb, `.bit Cell`)
// ---------------------------------------------------------------------------

/// The accounts block 1 of [`identity_row_actions_chain`] registers, `(id
/// byte, owner)`, by registered output index.
const ROW_ACTION_ACCOUNTS: [(u8, u8); 8] = [
    (0x91, 0x01), // A: a sub-account action rewrites it under its own lock
    (0x92, 0x02), // B: `transfer_account` rewrites it under its own lock
    (0x93, 0x03), // C: `edit_manager` moves it to another lock
    (0x94, 0x04), // D: `confirm_proposal` rewrites it beside a new account
    (0x95, 0x05), // E: `confirm_proposal` rewrites it alone
    (0x96, 0x06), // F: `recycle_expired_account` removes it
    (0x97, 0x07), // H: … and rewrites F's neighbour
    (0x98, 0x08), // I: a DAS action no catalogue names rewrites it
];

/// An AccountCell of the account `[id; 20]` under `owner`'s lock.
fn row_action_account(capacity_ckb: u64, id: u8, owner: u8) -> (CellOutput, String) {
    typed(capacity_ckb, owner, dotbit_type(), &dotbit_data([id; 20]))
}

/// [`row_action_account`] renewed: its `expired_at` (data bytes 72..80) a
/// year later than [`dotbit_data`]'s.
fn row_action_account_renewed(capacity_ckb: u64, id: u8, owner: u8) -> (CellOutput, String) {
    let mut data = dotbit_data([id; 20]);
    data[72..80].copy_from_slice(&(4_102_444_800u64 + 31_536_000).to_le_bytes());
    typed(capacity_ckb, owner, dotbit_type(), &data)
}

/// The mainnet `.cell` Sale Lock instance of `seller` at a price: its args
/// the seller's 32 bytes `[seller; 32]` and the price (u64 LE).
fn row_action_sale_lock(seller: u8) -> Script {
    let mut args = [seller; 32].to_vec();
    args.extend(1_000_000_000_000u64.to_le_bytes());
    by_type(DOTCELL_SALE_LOCK_MAINNET, &args)
}

/// The did:ckb item of [`identity_row_actions_chain`] (type args `[0x5d;
/// 32]`) under `owner`'s lock.
fn row_action_did(capacity_ckb: u64, owner: u8) -> (CellOutput, String) {
    typed(capacity_ckb, owner, did_type(0x5d), b"did")
}

/// The `.bit Cell` of [`identity_row_actions_chain`] ([`BIT_CELL_DATA`],
/// "20240507.bit") under `owner`'s lock, expiring at 1,778,140,699 or, with
/// `renewed`, at 2,046,576,155 (the expiry's fourth byte 0x69 -> 0x79).
fn row_action_bit_cell(capacity_ckb: u64, owner: u8, renewed: bool) -> (CellOutput, String) {
    let data = if renewed {
        BIT_CELL_DATA.replace("1b46fc6900000000", "1b46fc7900000000")
    } else {
        BIT_CELL_DATA.to_string()
    };
    assert_ne!(renewed, data == BIT_CELL_DATA, "the expiry is in the data");
    (
        output(
            capacity_ckb,
            lock(owner),
            Some(create_bit_cell_type_script()),
        ),
        data,
    )
}

/// The cases of the lane, each a transaction: `.bit` (round 1, each carrying
/// its DAS action witness): block 1 registers the eight accounts of
/// [`ROW_ACTION_ACCOUNTS`] (`confirm_proposal`); block 2: case 1 (A,
/// `create_sub_account`, its own lock), case 2 (B, `transfer_account`, its
/// own lock), case 3 (C, `edit_manager`, another lock); block 3, on the next
/// UTC+8 day: case 4 (`confirm_proposal` registering G beside D, and
/// rewriting E alone), case 5 (`recycle_expired_account` removing F and
/// rewriting H), case 6 (I, under a DAS action no catalogue names).
/// did:ckb and `.bit Cell` (round 2), on the second day: block 4 mints one of
/// each (tx 1); block 5 creates each again under its lock (txs 1, 2); block
/// 6 moves the did:ckb item to another lock (tx 1) and renews the `.bit
/// Cell` under its lock (tx 2); block 7 burns the did:ckb item (tx 1) and
/// moves the `.bit Cell` (tx 2); block 8 burns the `.bit Cell` (tx 1).
/// `.cell` (round 2): block 4 creates the ring root (tx 2, no row); block 5
/// registers `alpha.cell` after it (tx 3); block 6 registers `beta.cell`
/// after `alpha.cell`, rewriting its `next` (tx 3); block 7 moves
/// `beta.cell` to another owner (tx 3). Round 3, U6, on the second day:
/// block 9 recycles `beta.cell`, rewriting its predecessor `alpha.cell`'s
/// `next` (tx 1), and renews `.bit` account A under its lock
/// (`renew_account`, tx 2); block 10 rewrites `alpha.cell`'s `next` alone,
/// with no registration or recycle (an unattributed `ring_relink`, tx 1);
/// block 11 lists `alpha.cell` under a Sale Lock instance (tx 1); block 12
/// buys it and lists it again under the buyer's instance in one
/// transaction (tx 1).
fn identity_row_actions_chain() -> Vec<BlockResponseWithCycles> {
    let alpha = ckbadger_store::types::derive_dotcell_id(ROW_ACTION_ALPHA);
    let beta = ckbadger_store::types::derive_dotcell_id(ROW_ACTION_BETA);
    let records = witness_with_records(&[0, 0]);
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..9).map(|i| plain(FUND, 0x20 + i as u8)).collect(),
    );
    let mut registered: Vec<_> = ROW_ACTION_ACCOUNTS
        .iter()
        .map(|&(id, owner)| row_action_account(1_000, id, owner))
        .collect();
    registered.push(plain(FUND - 8_001, 0x20));
    chain.push(
        T_EVENING,
        vec![tx(
            0x0101,
            vec![funding(0)],
            registered,
            vec![das_action_witness("confirm_proposal")],
        )],
    );
    let registered_cell = |index: u32| input(tx_hash(0x0101), index);
    chain.push(
        T_EVENING + 10 * MINUTE,
        vec![
            tx(
                0x0201,
                vec![registered_cell(0)],
                vec![row_action_account(999, 0x91, 0x01)],
                vec![das_action_witness("create_sub_account")],
            ),
            tx(
                0x0202,
                vec![registered_cell(1)],
                vec![row_action_account(999, 0x92, 0x02)],
                vec![das_action_witness("transfer_account")],
            ),
            tx(
                0x0203,
                vec![registered_cell(2)],
                vec![row_action_account(999, 0x93, 0x13)],
                vec![das_action_witness("edit_manager")],
            ),
        ],
    );
    chain.push(
        T_EVENING + 70 * MINUTE,
        vec![
            tx(
                0x0301,
                vec![registered_cell(3), funding(1)],
                vec![
                    row_action_account(999, 0x94, 0x04),
                    row_action_account(1_000, 0x99, 0x09),
                    plain(FUND - 1_000, 0x21),
                ],
                vec![das_action_witness("confirm_proposal")],
            ),
            tx(
                0x0302,
                vec![registered_cell(4)],
                vec![row_action_account(999, 0x95, 0x05)],
                vec![das_action_witness("confirm_proposal")],
            ),
            tx(
                0x0303,
                vec![registered_cell(5), registered_cell(6)],
                vec![row_action_account(999, 0x97, 0x07), plain(999, 0x06)],
                vec![das_action_witness("recycle_expired_account")],
            ),
            tx(
                0x0304,
                vec![registered_cell(7)],
                vec![row_action_account(999, 0x98, 0x08)],
                vec![das_action_witness("invented_future_action")],
            ),
        ],
    );
    chain.push(
        T_EVENING + 80 * MINUTE,
        vec![
            tx(
                0x0401,
                vec![funding(2)],
                vec![
                    row_action_did(500, 0x31),
                    row_action_bit_cell(1_000, 0x32, false),
                    plain(FUND - 1_501, 0x22),
                ],
                vec![],
            ),
            tx(
                0x0402,
                vec![funding(3)],
                vec![
                    dotcell_ring_cell("", [0; 20], [0; 20]),
                    plain(FUND - 1_001, 0x23),
                ],
                vec![records.clone(), "0x".to_string()],
            ),
        ],
    );
    chain.push(
        T_EVENING + 90 * MINUTE,
        vec![
            tx(
                0x0501,
                vec![input(tx_hash(0x0401), 0)],
                vec![row_action_did(499, 0x31)],
                vec![],
            ),
            tx(
                0x0502,
                vec![input(tx_hash(0x0401), 1)],
                vec![row_action_bit_cell(999, 0x32, false)],
                vec![],
            ),
            tx(
                0x0503,
                vec![input(tx_hash(0x0402), 0), funding(4)],
                vec![
                    dotcell_ring_cell("", alpha, [0; 20]),
                    dotcell_ring_cell(ROW_ACTION_ALPHA, [0; 20], [0x55; 20]),
                    plain(FUND - 1_001, 0x24),
                ],
                vec![records.clone(), records.clone(), "0x".to_string()],
            ),
        ],
    );
    chain.push(
        T_EVENING + 100 * MINUTE,
        vec![
            tx(
                0x0601,
                vec![input(tx_hash(0x0501), 0)],
                vec![row_action_did(498, 0x33)],
                vec![],
            ),
            tx(
                0x0602,
                vec![input(tx_hash(0x0502), 0)],
                vec![row_action_bit_cell(998, 0x32, true)],
                vec![],
            ),
            tx(
                0x0603,
                vec![input(tx_hash(0x0503), 1), funding(5)],
                vec![
                    dotcell_ring_cell(ROW_ACTION_ALPHA, beta, [0x55; 20]),
                    dotcell_ring_cell(ROW_ACTION_BETA, [0; 20], [0x56; 20]),
                    plain(FUND - 1_001, 0x25),
                ],
                vec![records.clone(), records.clone(), "0x".to_string()],
            ),
        ],
    );
    chain.push(
        T_EVENING + 110 * MINUTE,
        vec![
            tx(
                0x0701,
                vec![input(tx_hash(0x0601), 0)],
                vec![plain(497, 0x33)],
                vec![],
            ),
            tx(
                0x0702,
                vec![input(tx_hash(0x0602), 0)],
                vec![row_action_bit_cell(997, 0x34, true)],
                vec![],
            ),
            tx(
                0x0703,
                vec![input(tx_hash(0x0603), 1), funding(6)],
                vec![
                    dotcell_ring_cell(ROW_ACTION_BETA, [0; 20], [0x66; 20]),
                    plain(FUND - 1, 0x26),
                ],
                vec![records, "0x".to_string()],
            ),
        ],
    );
    chain.push(
        T_EVENING + 120 * MINUTE,
        vec![tx(
            0x0801,
            vec![input(tx_hash(0x0702), 0)],
            vec![plain(996, 0x34)],
            vec![],
        )],
    );
    let records = witness_with_records(&[0, 0]);
    let alpha_owner = [0x55; 20];
    let (sale_a, sale_b) = (row_action_sale_lock(0x55), row_action_sale_lock(0x57));
    chain.push(
        T_EVENING + 130 * MINUTE,
        vec![
            tx(
                0x0901,
                vec![input(tx_hash(0x0603), 0), input(tx_hash(0x0703), 0)],
                vec![dotcell_ring_cell(ROW_ACTION_ALPHA, [0; 20], alpha_owner)],
                vec![records.clone(), "0x".to_string()],
            ),
            tx(
                0x0902,
                vec![input(tx_hash(0x0201), 0)],
                vec![row_action_account_renewed(998, 0x91, 0x01)],
                vec![das_action_witness("renew_account")],
            ),
        ],
    );
    chain.push(
        T_EVENING + 140 * MINUTE,
        vec![tx(
            0x0a01,
            vec![input(tx_hash(0x0901), 0)],
            vec![dotcell_ring_cell(ROW_ACTION_ALPHA, [0x77; 20], alpha_owner)],
            vec![records.clone()],
        )],
    );
    chain.push(
        T_EVENING + 150 * MINUTE,
        vec![tx(
            0x0b01,
            vec![input(tx_hash(0x0a01), 0), funding(7)],
            vec![
                dotcell_ring_cell_managed(
                    ROW_ACTION_ALPHA,
                    [0x77; 20],
                    hash20(&sale_a),
                    alpha_owner,
                ),
                (output(100, sale_a, None), "0x".to_string()),
                plain(FUND - 101, 0x27),
            ],
            vec![records.clone(), "0x".to_string(), "0x".to_string()],
        )],
    );
    chain.push(
        T_EVENING + 160 * MINUTE,
        vec![tx(
            0x0c01,
            vec![
                input(tx_hash(0x0b01), 0),
                input(tx_hash(0x0b01), 1),
                funding(8),
            ],
            vec![
                dotcell_ring_cell_managed(
                    ROW_ACTION_ALPHA,
                    [0x77; 20],
                    hash20(&sale_b),
                    alpha_owner,
                ),
                (output(100, sale_b, None), "0x".to_string()),
                plain(FUND - 1, 0x28),
            ],
            vec![records, "0x".to_string(), "0x".to_string()],
        )],
    );
    chain.blocks
}

/// The `.cell` names [`identity_row_actions_chain`] registers.
const ROW_ACTION_ALPHA: &str = "alpha.cell";
const ROW_ACTION_BETA: &str = "beta.cell";

/// What `store` holds of one identity collection: its activity rows'
/// actions by `(block, tx index)`, its daily rows by day, its activity
/// count.
type IdentityCollectionView = (
    Vec<((i64, i32), Vec<ckbadger_store::AssetAction>)>,
    Vec<(u32, ckbadger_store::CollectionActivityDailyCounts)>,
    i64,
);

fn identity_collection_view(
    store: &CkbadgerStore,
    collection: &[u8; 32],
) -> IdentityCollectionView {
    let mut rows: Vec<_> = store
        .list_identity_collection_activities(collection, 100, None, None)
        .unwrap()
        .into_iter()
        .map(|(block, tx_index, entry)| ((block, tx_index), entry.actions))
        .collect();
    rows.sort_by_key(|(position, _)| *position);
    let days = store.list_collection_activity_daily(collection).unwrap();
    let count = store
        .get_identity_collection_aggregate(collection)
        .unwrap()
        .expect("the collection has its aggregate")
        .activities_count;
    (rows, days, count)
}

/// What [`identity_row_actions_chain`] leaves in each identity collection
/// at its tip: `(the collection's name, its id, its rows, days and count)`.
fn identity_row_actions_expected() -> [(&'static str, [u8; 32], IdentityCollectionView); 4] {
    use ckbadger_store::types::{
        BIT_CELL_SENTINEL_COLLECTION, DID_CKB_SENTINEL_COLLECTION, DOTBIT_SENTINEL_COLLECTION,
        DOTCELL_SENTINEL_COLLECTION,
    };
    use ckbadger_store::{AssetAction::*, CollectionActivityDailyCounts};
    let day = |chain_time: u64| keys::stats_day_yyyymmdd(chain_time as i64).unwrap();
    let counts = |mint, transfer, burn| CollectionActivityDailyCounts {
        mint_transactions: mint,
        transfer_transactions: transfer,
        burn_transactions: burn,
    };
    let second_day = day(T_EVENING + 70 * MINUTE);
    assert_ne!(
        day(T_EVENING),
        second_day,
        "block 3 is on the next UTC+8 day"
    );
    assert_eq!(
        day(T_EVENING + 160 * MINUTE),
        second_day,
        "blocks 3 to 12 are on one day"
    );
    [
        (
            ".bit",
            DOTBIT_SENTINEL_COLLECTION,
            (
                vec![
                    ((1, 1), vec![Mint]),
                    ((2, 1), vec![Update]),
                    ((2, 2), vec![Update]),
                    ((2, 3), vec![Transfer]),
                    ((3, 1), vec![Mint, Update]),
                    ((3, 2), vec![Update]),
                    ((3, 3), vec![Recycle, Update]),
                    ((3, 4), vec![Update]),
                    ((9, 2), vec![Renew]),
                ],
                vec![
                    (day(T_EVENING), counts(1, 1, 0)),
                    (second_day, counts(1, 0, 1)),
                ],
                9,
            ),
        ),
        (
            "did:ckb",
            DID_CKB_SENTINEL_COLLECTION,
            (
                vec![
                    ((4, 1), vec![Mint]),
                    ((5, 1), vec![Update]),
                    ((6, 1), vec![Transfer]),
                    ((7, 1), vec![Burn]),
                ],
                vec![(second_day, counts(1, 1, 1))],
                4,
            ),
        ),
        (
            ".bit Cell",
            BIT_CELL_SENTINEL_COLLECTION,
            (
                vec![
                    ((4, 1), vec![Mint]),
                    ((5, 2), vec![Update]),
                    ((6, 2), vec![Renew]),
                    ((7, 2), vec![Transfer]),
                    ((8, 1), vec![Burn]),
                ],
                vec![(second_day, counts(1, 1, 1))],
                5,
            ),
        ),
        (
            ".cell",
            DOTCELL_SENTINEL_COLLECTION,
            (
                vec![
                    ((5, 3), vec![Mint]),
                    ((6, 3), vec![Mint, Update]),
                    ((7, 3), vec![Transfer]),
                    ((9, 1), vec![Recycle, Update]),
                    ((10, 1), vec![Update]),
                    ((11, 1), vec![Update]),
                    ((12, 1), vec![Transfer]),
                ],
                vec![(second_day, counts(2, 2, 1))],
                7,
            ),
        ),
    ]
}

/// Lane "the `.bit` collection row says what its items' cells did": the
/// cases' rows hold the actions of the items their transactions created or
/// consumed, the actions recorded on the out points (no previous cell: mint;
/// the lock hash changed: transfer; a later expiry: renew; else update) and,
/// for an item removed, recycle (`.bit`) or burn (did:ckb, `.bit Cell`),
/// whatever a DAS action named; the daily rows count a recycle as a burn; on
/// the bulk sync and the live path alike (a block a batch, the chain in one
/// batch), and the two paths write one store at every tip and cut and roll
/// back byte for byte. Before round 1: `.bit` case 1 and 2 were transfers,
/// case 3 an update, case 4's registration a mint alone and its lone rewrite
/// no row, case 5 a recycle alone counting no burn, case 6 no row. Before
/// round 2: the did:ckb and `.bit Cell` rewrites under their lock (and the
/// renewal) were transfers, and the `.cell` registration that rewrote its
/// predecessor's `next` was a mint alone (a `.cell` row holds what the
/// transaction did to every name it touched, the relinked neighbour an
/// update). Renamed in round 2 (it was
/// `a_dotbit_collection_row_holds_its_account_cells_actions_on_both_sync_paths`).
#[tokio::test]
async fn an_identity_collection_row_holds_its_items_actions_on_both_sync_paths() {
    let chain = identity_row_actions_chain();
    let expected = identity_row_actions_expected();
    let tip = chain.len() - 1;
    let (bulk, per_block, one_batch) = on_three_ways(&chain, tip)
        .await
        .unwrap_or_else(|stops| panic!("{stops}"));
    let mut wrong = Vec::new();
    for (path, store) in [
        ("bulk", &bulk.domain),
        ("live, a block a batch", &per_block.domain),
        ("live, one batch", &one_batch.domain),
    ] {
        for (collection, id, expected) in &expected {
            let held = identity_collection_view(store, id);
            if held != *expected {
                wrong.push(format!(
                    "{path}, {collection}: holds {held:?}\n  expected {expected:?}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_written_alike_everywhere("an identity row of its items' actions", &chain).await;
}

/// Round 3, U2 (read A, F2): the rows only [`identity_row_actions_chain`]
/// holds (the did:ckb and `.bit Cell` rows of the round-2 builder; every
/// Update, Renew, `[Mint, Update]` and `[Recycle, Update]` row) taken over:
/// the bulk sync built to every block and the live path writing the rest,
/// whole store against the store either path writes alone.
#[tokio::test]
async fn an_identity_collection_row_is_handed_over_at_every_block() {
    assert_handed_over_at_every_block(
        "an identity row of its items' actions",
        &identity_row_actions_chain(),
    )
    .await;
}

/// Round 3, U2: the chain's rows rolled back into multi-block live batches,
/// byte for byte, and replayed (a fork at every block; the parser ahead of
/// the writer): three blocks a batch, and the first day in one batch with
/// the second day's blocks (every identity row but `.bit`'s first four, the
/// first day's) two a batch, so a fork lands inside a batch on either day.
/// `assert_written_alike_everywhere` rolls back under one block a batch
/// alone. Neither plan has a batch holding both UTC+8 days (blocks 2 and 3),
/// so the whole property holds for them.
///
/// Round 4, V1: and two blocks a batch from genesis, whose batch `[2, 3]`
/// holds both days, under [`assert_rollback_properties_across_days_inside_batches`]:
/// a live writer that journaled an identity row, a `collection_activity_daily`
/// row or an identity count in another block's scope when its batch crosses
/// a day fails it. Its fork at block 2 replays block 3 alone, and block 3's
/// journal differs from the two-day batch's BY DESIGN
/// (`docs/prompts/REORG_HANDLING.md`, "Numbered by key": a batch writes a
/// sealed day's DAO snapshot row, `stats_dao` `0x08 ‖ day`, in the sealer
/// block's scope only when it holds blocks of that day and of a later one;
/// "Tip summaries …": the open day's row is recomputed after every tip
/// change, a rollback included). Round 3 called this a finding for the
/// owner; it is the written design, held by
/// `protocol_chain_journal_is_one_byte_string_every_time_the_live_path_writes_it`
/// and `the_open_day_dao_snapshot_is_a_function_of_the_tip`.
#[tokio::test]
async fn an_identity_collection_row_rolls_back_into_a_multi_block_batch() {
    let chain = identity_row_actions_chain();
    let last = chain.len() - 1;
    let forks: Vec<usize> = (0..last).collect();
    let second_day_in_pairs: Vec<RangeInclusive<usize>> = std::iter::once(0..=2)
        .chain(
            (3..chain.len())
                .step_by(2)
                .map(|start| start..=(start + 1).min(last)),
        )
        .collect();
    for plan in [chunked_plan(chain.len(), 3), second_day_in_pairs] {
        assert!(
            plan.iter()
                .all(|batch| !(batch.contains(&2) && batch.contains(&3))),
            "no batch holds both days: {plan:?}"
        );
        assert_rollback_properties(&chain, &plan, last, &forks).await;
    }
    let two_a_batch = chunked_plan(chain.len(), 2);
    assert!(
        two_a_batch.contains(&(2..=3)) && block_day(&chain[2]) != block_day(&chain[3]),
        "two blocks a batch holds both days in [2, 3]: {two_a_batch:?}"
    );
    assert_eq!(
        sealer_of_the_cut_two_day_batch(&chain, &two_a_batch, 2),
        Some(3),
        "the fork at block 2 cuts the two-day batch; block 3 seals the first day"
    );
    // and no other fork of the plan gets the journal exemption (last round, T4): a chain extended
    // past another UTC+8 midnight would otherwise grant it silently
    for fork in forks.iter().copied().filter(|&fork| fork != 2) {
        assert_eq!(
            sealer_of_the_cut_two_day_batch(&chain, &two_a_batch, fork),
            None,
            "fork {fork} cuts no two-day batch: it is held to the whole dump"
        );
    }
    assert_rollback_properties_across_days_inside_batches(&chain, &two_a_batch, last, &forks).await;
}

/// Round 3, U2: the chain's identity rows of two UTC+8 days inside ONE bulk
/// batch (two blocks a batch, whose `[2, 3]` holds both days, and the whole
/// chain in one batch; three blocks a batch puts the day's turn on a batch
/// boundary, `[0..=2]` then `[3..=5]`, a day sealed at a batch's end; each
/// against one block a batch): every day row sealed once, every row counted
/// once, the whole store and `CF_CELLS` the one-block-a-batch bulk sync's. The case commit `1926d8cb` moved the collection days' seal for
/// (after the object reducer's identity rows join the batch); the parity
/// seam fed one block a batch, so no test fed it.
#[tokio::test]
async fn identity_rows_of_two_days_in_one_bulk_batch_are_sealed_and_counted_once() {
    let chain = identity_row_actions_chain();
    let day_of = |block: &BlockResponseWithCycles| {
        let time =
            u64::from_str_radix(block.block.header.timestamp.trim_start_matches("0x"), 16).unwrap();
        keys::stats_day_yyyymmdd(time as i64).unwrap()
    };
    let days: std::collections::BTreeSet<u32> = chain[1..].iter().map(day_of).collect();
    assert_eq!(days.len(), 2, "the chain's identity rows are on two days");
    let bulk_in = |batch_blocks: usize| {
        let stores = open_fixture_stores();
        startup_label_import(&stores.domain, NETWORK).unwrap();
        ckbadger_indexer::sync::bulk_build_into_stores_in_batches_on_network_for_test(
            &stores.domain,
            &stores._append,
            &chain,
            batch_blocks,
            network_named(NETWORK),
        )
        .unwrap_or_else(|e| panic!("bulk build {batch_blocks} blocks a batch: {e:#}"));
        stores
    };
    let one_a_batch = bulk_in(1);
    let expected = identity_row_actions_expected();
    let mut wrong = Vec::new();
    for batch_blocks in [2, 3, chain.len()] {
        let batched = bulk_in(batch_blocks);
        for (collection, id, expected) in &expected {
            let held = identity_collection_view(&batched.domain, id);
            if held != *expected {
                wrong.push(format!(
                    "{batch_blocks} blocks a batch, {collection}: holds {held:?}\n  expected {expected:?}"
                ));
            }
        }
        if let Err(report) = compare_dumps(
            &rows_both_paths_write(&batched.domain),
            &rows_both_paths_write(&one_a_batch.domain),
            &format!("the bulk sync {batch_blocks} blocks a batch vs one block a batch"),
        ) {
            wrong.push(report);
        }
        if cell_payloads(&batched._append) != cell_payloads(&one_a_batch._append) {
            wrong.push(format!(
                "CF_CELLS, {batch_blocks} blocks a batch vs one block a batch"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}
// ---------------------------------------------------------------------------
// Lane I6B, item 4: a rollback below a renaming start keeps what label import owns
// ---------------------------------------------------------------------------

/// The Type ID args of the code cell of the family the registry renames (`gamma`).
const GAMMA_ARGS: [u8; 32] = [0x7a; 32];
/// The binary the registry registers under that Type ID: the template every lineage version of
/// the family is born from.
const GAMMA_TEMPLATE: &[u8] = b"\x7fELF gamma, the registered binary";
/// Two binaries the chain deploys under the Type ID later (two upgrades): two lineage versions.
const GAMMA_FIRST_UPGRADE: &[u8] = b"\x7fELF gamma, the first upgrade";
const GAMMA_SECOND_UPGRADE: &[u8] = b"\x7fELF gamma, the second upgrade";
const GAMMA_FIRST_UPGRADE_AT: usize = 3;
const GAMMA_SECOND_UPGRADE_AT: usize = 4;
/// The family's name and words before and after the registry renames it.
const GAMMA_OLD: (&str, &str) = ("Gamma", "the old words");
const GAMMA_NEW: (&str, &str) = ("gamma, renamed", "the new words");

fn gamma_reference() -> Vec<u8> {
    ckbadger_indexer::parser::ScriptParser::compute_script_hash_raw(
        &ckbadger_store::keys::TYPE_ID_CODE_HASH,
        1,
        &GAMMA_ARGS,
    )
}

fn gamma_type_id() -> Script {
    Script {
        code_hash: TYPE_ID.to_string(),
        hash_type: "type".to_string(),
        args: format!("0x{}", hex::encode(GAMMA_ARGS)),
    }
}

/// A cell under the family's reference (its type script runs the Type ID's code).
fn under_gamma() -> Script {
    Script {
        code_hash: format!("0x{}", hex::encode(gamma_reference())),
        hash_type: "type".to_string(),
        args: "0x".to_string(),
    }
}

/// The operator's metadata overlay with `gamma`'s file under `(name, words)`: one version, its
/// binary registered by the family's Type ID reference.
fn gamma_overlay((name, words): (&str, &str)) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let scripts = dir.path().join("scripts");
    std::fs::create_dir_all(&scripts).unwrap();
    std::fs::write(
        scripts.join("gamma.toml"),
        format!(
            "name = \"{name}\"\ndescription = \"{words}\"\n\n[mainnet]\n[[mainnet.versions]]\ncanonical_ref_hash = \"0x{}\"\nversion_hash = \"0x{}\"\ncanonical_hash_type = \"type\"\nbinary_pairs = \"unread\"\n",
            hex::encode(gamma_reference()),
            hex::encode(ckb_hash(GAMMA_TEMPLATE)),
        ),
    )
    .unwrap();
    dir
}

/// The family's chain: its code cell holds the registered binary (block 1), two cells are created
/// under its reference (2), the code cell is upgraded at [`GAMMA_FIRST_UPGRADE_AT`] and again at
/// [`GAMMA_SECOND_UPGRADE_AT`], one of its cells is consumed (5), and a block moves nothing of it
/// (6).
fn gamma_chain() -> Vec<BlockResponseWithCycles> {
    let mut chain = ChainBuilder::new();
    chain.genesis(T0, (0..4).map(|owner| plain(100_000, owner)).collect());
    let genesis = tx_hash(0xc000);
    chain.push(
        T0 + MINUTE,
        vec![tx(
            0x0a01,
            vec![input(genesis, 0)],
            vec![
                typed(1_000, 0x21, gamma_type_id(), GAMMA_TEMPLATE),
                plain(98_000, 0x01),
            ],
            vec![],
        )],
    );
    chain.push(
        T0 + 2 * MINUTE,
        vec![tx(
            0x0a02,
            vec![input(genesis, 1)],
            vec![
                typed(200, 0x22, under_gamma(), b"one"),
                typed(200, 0x23, under_gamma(), b"two"),
                plain(99_000, 0x02),
            ],
            vec![],
        )],
    );
    assert_eq!(chain.next_number() as usize, GAMMA_FIRST_UPGRADE_AT);
    chain.push(
        T0 + 3 * MINUTE,
        vec![tx(
            0x0a03,
            vec![input(tx_hash(0x0a01), 0)],
            vec![typed(1_000, 0x21, gamma_type_id(), GAMMA_FIRST_UPGRADE)],
            vec![],
        )],
    );
    assert_eq!(chain.next_number() as usize, GAMMA_SECOND_UPGRADE_AT);
    chain.push(
        T0 + 4 * MINUTE,
        vec![tx(
            0x0a04,
            vec![input(tx_hash(0x0a03), 0)],
            vec![typed(1_000, 0x21, gamma_type_id(), GAMMA_SECOND_UPGRADE)],
            vec![],
        )],
    );
    chain.push(
        T0 + 5 * MINUTE,
        vec![tx(
            0x0a05,
            vec![input(tx_hash(0x0a02), 0)],
            vec![plain(199, 0x22)],
            vec![],
        )],
    );
    chain.push(
        T0 + 6 * MINUTE,
        vec![tx(
            0x0a06,
            vec![input(genesis, 2)],
            vec![plain(99_999, 0x03)],
            vec![],
        )],
    );
    chain.blocks
}

/// A start on these stores with `overlay`: the startup label import, then a new indexer, as the
/// owner's restart runs them.
fn started_with(
    domain: Arc<CkbadgerStore>,
    append: Arc<CkbadgerStore>,
    dirs: (tempfile::TempDir, tempfile::TempDir),
    overlay: &tempfile::TempDir,
) -> Stores {
    let indexer = ckbadger_indexer::sync::live_test_support::restart_with(
        domain.clone(),
        append.clone(),
        "mainnet",
        overlay.path().to_str(),
    )
    .unwrap_or_else(|e| panic!("a start with the overlay: {e:#}"));
    Stores {
        domain,
        _append: append,
        indexer,
        _dirs: dirs,
    }
}

fn restarted(stores: Stores, overlay: &tempfile::TempDir) -> Stores {
    let Stores {
        domain,
        _append: append,
        indexer,
        _dirs: dirs,
    } = stores;
    drop(indexer);
    started_with(domain, append, dirs, overlay)
}

/// Lane I6B, item 4: label import renames a family outside the journal (a start with the
/// registry renaming it); a reorg whose fork point is below that start's tip rolls back blocks
/// journaled before it, which wrote the family row (its counts). The rollback writes back the
/// counts the journal holds and keeps the name and words the import wrote: every family row is
/// the one of a store that synced to the fork point and then started with the new registry, and
/// the name index agrees. A version row is restored whole: the journal holds its value before a
/// block, not which of its fields the block wrote, and both writers write a version's family,
/// name and words (the block writer when Type ID lineage binds a binary), so its name and words
/// copies may come back old; the API never reads them (`utils::version_words` reads the
/// family). Every other field of every version row is the reference store's.
#[tokio::test]
async fn a_rollback_below_a_renaming_start_keeps_the_family_rows_registry_words() {
    let old = gamma_overlay(GAMMA_OLD);
    let new = gamma_overlay(GAMMA_NEW);
    let chain = gamma_chain();
    let tip = chain.len() - 1;
    let plan = single_block_plan(chain.len());
    let fork = GAMMA_FIRST_UPGRADE_AT - 1;

    let live = declared_live_stores(&old);
    sync_prefix(&live, &chain, &plan, 0, tip).await;
    let live = restarted(live, &new);
    reorg_to(&live.indexer, fork as i64).await.unwrap();

    let reference = declared_live_stores(&old);
    sync_prefix(&reference, &chain, &plan, 0, fork).await;
    let reference = restarted(reference, &new);

    let family = live.domain.get_script_family("gamma").unwrap().unwrap();
    assert_eq!(
        family.name, GAMMA_NEW.0,
        "the family row's name after the rollback"
    );
    assert_eq!(family.description.as_deref(), Some(GAMMA_NEW.1));
    assert_eq!(
        live.domain.list_script_families().unwrap(),
        reference.domain.list_script_families().unwrap(),
        "every family row: the counts of the fork point, the registry's words now"
    );
    assert_eq!(
        live.domain
            .get_script_family_id_by_name(GAMMA_NEW.0)
            .unwrap()
            .as_deref(),
        Some("gamma"),
        "the name index agrees with the row"
    );
    assert_eq!(
        live.domain
            .get_script_family_id_by_name(GAMMA_OLD.0)
            .unwrap(),
        None
    );
    let but_the_copies = |store: &CkbadgerStore| {
        store
            .list_script_versions()
            .unwrap()
            .into_iter()
            .map(|(hash, mut version)| {
                version.name = None;
                version.description = None;
                version.website = None;
                version.category = None;
                (hash, version)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        but_the_copies(&live.domain),
        but_the_copies(&reference.domain),
        "every version row, its four unread copies aside"
    );
}

// ---------------------------------------------------------------------------
// Lane I6B fix round, R7: item 4's property across the renaming start
// ---------------------------------------------------------------------------

/// A version row's four word copies (`name`, `description`, `website`, `category`), which the
/// API never reads (`utils::version_words` reads the family).
type Copies = (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

/// The copies label import writes into the registered version of `gamma`, and the block writer
/// into a lineage version born from it: the family's name and words (its file has no website and
/// no category).
fn gamma_copies((name, words): (&str, &str)) -> Copies {
    (Some(name.to_string()), Some(words.to_string()), None, None)
}

/// `dump` with every `script_versions` row's four copies blanked, and the copies by row key.
fn version_copies_apart(dump: &Dump) -> (Dump, BTreeMap<Vec<u8>, Copies>) {
    let mut copies = BTreeMap::new();
    let blanked = dump
        .iter()
        .map(|((cf, key), value)| {
            if *cf != ckbadger_store::CF_SCRIPT_VERSIONS {
                return ((*cf, key.clone()), value.clone());
            }
            let mut version: ckbadger_store::types::ScriptVersionInfo =
                bincode::deserialize(value).expect("decode a script version row");
            copies.insert(
                key.clone(),
                (
                    version.name.take(),
                    version.description.take(),
                    version.website.take(),
                    version.category.take(),
                ),
            );
            (
                (*cf, key.clone()),
                bincode::serialize(&version).expect("encode a script version row"),
            )
        })
        .collect();
    (blanked, copies)
}

/// The rows whose copies differ between `actual` and `expected`: (actual's, expected's).
fn differing_copies(
    actual: &BTreeMap<Vec<u8>, Copies>,
    expected: &BTreeMap<Vec<u8>, Copies>,
) -> BTreeMap<Vec<u8>, (Option<Copies>, Option<Copies>)> {
    actual
        .keys()
        .chain(expected.keys())
        .filter(|key| actual.get(*key) != expected.get(*key))
        .map(|key| {
            (
                key.clone(),
                (actual.get(key).cloned(), expected.get(key).cloned()),
            )
        })
        .collect()
}

/// The `script_versions_by_label` row of `hash` under `name`.
fn label_row(name: &str, hash: &[u8]) -> (&'static str, Vec<u8>) {
    (
        ckbadger_store::CF_SCRIPT_VERSIONS_BY_LABEL,
        keys::encode_script_version_by_label_key(name, hash),
    )
}

/// The journal rows that differ between `replayed` and `before`, taken out of both dumps and
/// named, in key order. The replay journals the rolled-back blocks again after the start, and
/// each entry holds a row as it was when its block was written, so three entries differ by
/// design, each holding what the rows hold: the family row's previous value at the block of the
/// first upgrade, indexed before the start in `before`, holds the OLD words there and the NEW
/// when replayed (a rollback keeps the registry's fields the row holds in any case); and the
/// label row and the previous value of the version born after the start carry its pinned OLD
/// name and copies. Any other difference is named "unexpected".
fn replayed_journal_differences(replayed: &mut Dump, before: &mut Dump) -> Vec<String> {
    let journal = ckbadger_store::CF_REORG_UNDO_LOG_BY_BLOCK;
    let differing: std::collections::BTreeSet<Vec<u8>> = replayed
        .keys()
        .chain(before.keys())
        .filter(|row| row.0 == journal && replayed.get(*row) != before.get(*row))
        .map(|(_, key)| key.clone())
        .collect();
    let born = ckb_hash(GAMMA_SECOND_UPGRADE);
    let copies_aside = |value: Option<&[u8]>| {
        let mut version: ckbadger_store::types::ScriptVersionInfo =
            bincode::deserialize(value.expect("a previous value")).expect("decode a version");
        let copies = (
            version.name.take(),
            version.description.take(),
            version.website.take(),
            version.category.take(),
        );
        (version, copies)
    };
    differing
        .into_iter()
        .map(|key| {
            let (block, _) = keys::decode_reorg_undo_log_key(&key);
            let (Some(ours), Some(theirs)) = (
                replayed.remove(&(journal, key.clone())),
                before.remove(&(journal, key.clone())),
            ) else {
                return format!("unexpected: block {block}: a journal row on one side only");
            };
            let ours = ckbadger_store::decode_journal_value(&ours).expect("decode a journal row");
            let theirs =
                ckbadger_store::decode_journal_value(&theirs).expect("decode a journal row");
            if ours.cf != theirs.cf {
                return format!("unexpected: block {block}: {} vs {}", ours.cf, theirs.cf);
            }
            if ours.cf == ckbadger_store::CF_SCRIPT_FAMILIES && ours.key == theirs.key {
                let decode = |value: Option<&[u8]>| -> ckbadger_store::types::ScriptFamilyInfo {
                    bincode::deserialize(value.expect("a previous value")).expect("decode")
                };
                let (now, then) = (decode(ours.previous), decode(theirs.previous));
                if then.clone().with_registry_fields_of(&now).unwrap() == now
                    && (now.name.as_str(), then.name.as_str()) == (GAMMA_NEW.0, GAMMA_OLD.0)
                {
                    return format!(
                        "block {block}: the family row's previous value holds the NEW words \
                         (before the rollback: the OLD)"
                    );
                }
                return format!("unexpected: block {block}: {now:?} vs {then:?}");
            }
            if ours.cf == ckbadger_store::CF_SCRIPT_VERSIONS_BY_LABEL
                && ours.key == label_row(GAMMA_OLD.0, &born).1.as_slice()
                && theirs.key == label_row(GAMMA_NEW.0, &born).1.as_slice()
                && ours.previous.is_none()
                && theirs.previous.is_none()
            {
                return format!(
                    "block {block}: the label row of the version born after the start stands \
                     under the OLD name (before the rollback: the NEW)"
                );
            }
            if ours.cf == ckbadger_store::CF_SCRIPT_VERSIONS
                && ours.key == born.as_slice()
                && theirs.key == born.as_slice()
            {
                let ((ours_row, ours_copies), (theirs_row, theirs_copies)) =
                    (copies_aside(ours.previous), copies_aside(theirs.previous));
                if ours_row == theirs_row
                    && ours_copies == gamma_copies(GAMMA_OLD)
                    && theirs_copies == gamma_copies(GAMMA_NEW)
                {
                    return format!(
                        "block {block}: the previous value of the version born after the start \
                         holds the OLD copies (before the rollback: the NEW)"
                    );
                }
            }
            format!(
                "unexpected: block {block}: {} key 0x{}",
                ours.cf,
                hex::encode(ours.key)
            )
        })
        .collect()
}

/// Lane I6B fix round, R7 (READ-I6B R7 a, b): the property item 4 is for, across the start. A
/// store syncs `chain[..=start]` under the old registry, starts with the renaming one (label
/// import renames the family row, its name index and the registered template version, outside
/// the journal), syncs on to the tip, and rolls back to `fork`, below `start`: the rolled-back
/// range holds blocks indexed before the start, whose journal entries hold the OLD words, and
/// blocks indexed after it, whose entries hold the NEW.
///
/// Rolled back, it equals a store that the same build synced to `fork` under the old registry
/// and then started with the renaming one: every family row, field by field (the chain's fields
/// of the fork point under the registry's words of now), the name index, and every other domain
/// row, the journal included, but for one difference, pinned: the template version row's four
/// copies come back OLD (a version row is written back whole, from the entry of the lowest
/// rolled-back block that wrote it, which was indexed before the start).
///
/// Replayed to the tip, it equals the store before the rollback: every family row and every other
/// domain row, but for what that restored template row causes, pinned as what it is. The lineage
/// version the chain deploys after the start is born again from the template's OLD copy (the
/// block writer copies a template's words into a lineage version at birth), so its four copies
/// are OLD and its `script_versions_by_label` row stands under the OLD name; and the template's
/// own copies stay OLD. Nothing reads a version row's copies or the label index, so no page shows
/// it. The replayed journal differs in the three entries that hold those rows as they were
/// ([`replayed_journal_differences`]): the version's label row and its previous value, and the
/// family row's previous value at the first upgrade, which the replay journals after the start
/// (the NEW words) where the store before the rollback journaled it before the start (the OLD).
///
/// INTERIM. These pins are the version rows' share of the two-owner layout
/// (`docs/prompts/REORG_HANDLING.md`, the one exception): a version row holds fields both writers
/// write, which a rollback cannot tell apart, so it is written back whole. They end when the
/// registry's words leave the version rows (one owner a row, a layout change at the next planned
/// re-sync); then each pin becomes an equality. Do not make the copies equal by any other means.
async fn assert_a_rollback_across_the_renaming_start(
    plan: &[RangeInclusive<usize>],
    start: usize,
    fork: usize,
) {
    let old = gamma_overlay(GAMMA_OLD);
    let new = gamma_overlay(GAMMA_NEW);
    let chain = gamma_chain();
    let tip = chain.len() - 1;
    assert!(
        fork < GAMMA_FIRST_UPGRADE_AT && GAMMA_FIRST_UPGRADE_AT <= start,
        "the first upgrade is rolled back, indexed before the start"
    );
    assert!(
        start < GAMMA_SECOND_UPGRADE_AT,
        "the second upgrade is rolled back, indexed after the start"
    );
    let context = format!("plan {plan:?}, a start after block {start}, a rollback to {fork}");
    let template = ckb_hash(GAMMA_TEMPLATE);
    let born_after_the_start = ckb_hash(GAMMA_SECOND_UPGRADE);
    let (old_copies, new_copies) = (gamma_copies(GAMMA_OLD), gamma_copies(GAMMA_NEW));

    let live = declared_live_stores(&old);
    sync_prefix(&live, &chain, plan, 0, start).await;
    let live = restarted(live, &new);
    sync_prefix(&live, &chain, plan, start + 1, tip).await;
    let families_at_tip = live.domain.list_script_families().unwrap();
    let at_tip = dump_domain(&live.domain);
    reorg_to(&live.indexer, fork as i64)
        .await
        .unwrap_or_else(|e| panic!("{context}: the rollback: {e:#}"));

    let reference = declared_live_stores(&old);
    sync_prefix(&reference, &chain, plan, 0, fork).await;
    let reference = restarted(reference, &new);

    // Rolled back: the store synced to the fork and started.
    let family = live.domain.get_script_family("gamma").unwrap().unwrap();
    assert_eq!(
        (family.name.as_str(), family.description.as_deref()),
        (GAMMA_NEW.0, Some(GAMMA_NEW.1)),
        "{context}: the family row keeps the registry's words of now"
    );
    assert_eq!(
        live.domain.list_script_families().unwrap(),
        reference.domain.list_script_families().unwrap(),
        "{context}: every family row, field by field"
    );
    let (rolled, rolled_copies) = version_copies_apart(&dump_domain(&live.domain));
    let (expected, expected_copies) = version_copies_apart(&dump_domain(&reference.domain));
    if let Err(report) = compare_dumps(
        &rolled,
        &expected,
        &format!("{context}: rolled back vs synced to the fork and started, version copies aside"),
    ) {
        panic!("{report}");
    }
    assert_eq!(
        differing_copies(&rolled_copies, &expected_copies),
        BTreeMap::from([(
            template.clone(),
            (Some(old_copies.clone()), Some(new_copies.clone()))
        )]),
        "{context}: pinned (interim): the template version row's copies come back OLD"
    );

    // Replayed: the store before the rollback.
    sync_prefix(&live, &chain, plan, fork + 1, tip).await;
    assert_eq!(
        live.domain.list_script_families().unwrap(),
        families_at_tip,
        "{context}: replayed, every family row is the one before the rollback"
    );
    let (mut replayed, replayed_copies) = version_copies_apart(&dump_domain(&live.domain));
    let (mut before, before_copies) = version_copies_apart(&at_tip);
    assert!(
        replayed
            .remove(&label_row(GAMMA_OLD.0, &born_after_the_start))
            .is_some()
            && !replayed.contains_key(&label_row(GAMMA_NEW.0, &born_after_the_start)),
        "{context}: pinned (interim): replayed, the version born after the start is labelled \
         under the OLD name"
    );
    assert!(
        before
            .remove(&label_row(GAMMA_NEW.0, &born_after_the_start))
            .is_some(),
        "{context}: before the rollback it was labelled under the NEW name"
    );
    assert_eq!(
        replayed_journal_differences(&mut replayed, &mut before),
        vec![
            format!(
                "block {GAMMA_FIRST_UPGRADE_AT}: the family row's previous value holds the NEW \
                 words (before the rollback: the OLD)"
            ),
            format!(
                "block {GAMMA_SECOND_UPGRADE_AT}: the label row of the version born after the \
                 start stands under the OLD name (before the rollback: the NEW)"
            ),
            format!(
                "block {}: the previous value of the version born after the start holds the OLD \
                 copies (before the rollback: the NEW)",
                GAMMA_SECOND_UPGRADE_AT + 1
            ),
        ],
        "{context}: pinned: the replayed journal entries that differ, each holding what the rows \
         above hold"
    );
    if let Err(report) = compare_dumps(
        &replayed,
        &before,
        &format!(
            "{context}: replayed vs before the rollback, version copies, that label and those \
             journal entries aside"
        ),
    ) {
        panic!("{report}");
    }
    assert_eq!(
        differing_copies(&replayed_copies, &before_copies),
        BTreeMap::from([
            (
                template,
                (Some(old_copies.clone()), Some(new_copies.clone()))
            ),
            (born_after_the_start, (Some(old_copies), Some(new_copies))),
        ]),
        "{context}: pinned (interim): replayed, the template and the version born after the \
         start hold the OLD copies"
    );
}

/// Lane I6B fix round, R7: a rollback over blocks indexed before and after a renaming start, one
/// block a live batch.
#[tokio::test]
async fn a_rollback_across_a_renaming_start_one_block_a_batch() {
    let plan = single_block_plan(gamma_chain().len());
    assert_a_rollback_across_the_renaming_start(
        &plan,
        GAMMA_FIRST_UPGRADE_AT,
        GAMMA_FIRST_UPGRADE_AT - 1,
    )
    .await;
}

/// Lane I6B fix round, R7: the same over live batches of several blocks, as the live writer cuts
/// them when it catches up: the fork falls inside the batch that ends at the start, and the blocks
/// after the start are one batch.
#[tokio::test]
async fn a_rollback_across_a_renaming_start_in_batches_of_several_blocks() {
    let tip = gamma_chain().len() - 1;
    let plan = vec![
        0..=0,
        1..=GAMMA_FIRST_UPGRADE_AT,
        GAMMA_FIRST_UPGRADE_AT + 1..=tip,
    ];
    assert_a_rollback_across_the_renaming_start(
        &plan,
        GAMMA_FIRST_UPGRADE_AT,
        GAMMA_FIRST_UPGRADE_AT - 1,
    )
    .await;
}

// ── Lane X7 fix round: Nervos DAO-typed cells of another data length ────────
//
// After the reader of lane X7 (READ-X7 §1.1, §3, §4, Y3, Y4), whose scratch
// tests these are, adopted with their printed findings made assertions. The
// indexer runs no script, so a synthetic chain may hold shapes no node here
// admits (non-zero bytes of another length, a cell at a completion's index, a
// spend of one).

/// The live-cell summary's four counters over `blocks`, counted here from the
/// blocks alone, by nothing of the indexer's: a cell is in the `dao` class when
/// its type script is the Nervos DAO's and its data is 8 bytes; every other
/// typed cell is `typed_non_dao`; an untyped cell is `plain`; `data_bearing` is
/// every live cell whose data is not empty.
pub(crate) fn live_cell_summary_counted_from_blocks(
    blocks: &[BlockResponseWithCycles],
) -> (u64, u64, u64, u64) {
    let mut live: BTreeMap<(String, u32), (u8, bool)> = BTreeMap::new();
    for block in blocks {
        for tx in &block.block.transactions {
            for input in &tx.inputs {
                let index =
                    u32::from_str_radix(input.previous_output.index.trim_start_matches("0x"), 16)
                        .unwrap();
                if index == u32::MAX {
                    continue;
                }
                let key = (input.previous_output.tx_hash.to_ascii_lowercase(), index);
                live.remove(&key)
                    .unwrap_or_else(|| panic!("the count: {key:?} is spent and was not live"));
            }
            for (i, output) in tx.outputs.iter().enumerate() {
                let data_len = (tx.outputs_data[i].len() - 2) / 2;
                let class = match &output.type_ {
                    None => 2u8,
                    Some(script)
                        if script.code_hash == DAO_CODE_HASH
                            && script.hash_type == "type"
                            && data_len == 8 =>
                    {
                        0
                    }
                    Some(_) => 1,
                };
                live.insert(
                    (tx.hash.to_ascii_lowercase(), i as u32),
                    (class, data_len > 0),
                );
            }
        }
    }
    let count = |class: u8| live.values().filter(|(c, _)| *c == class).count() as u64;
    (
        count(0),
        count(1),
        count(2),
        live.values().filter(|(_, data)| *data).count() as u64,
    )
}

/// The stored live-cell summary's four counters.
pub(crate) fn live_cell_summary_counters(store: &CkbadgerStore) -> (u64, u64, u64, u64) {
    let s = store
        .get_live_cell_summary()
        .unwrap()
        .expect("a live-cell summary");
    (s.dao, s.typed_non_dao, s.plain, s.data_bearing)
}

fn lock_hash_of(owner: u8) -> [u8; 32] {
    let lock = lock(owner);
    ckbadger_common::script_hash(
        &hex::decode(lock.code_hash.trim_start_matches("0x")).unwrap(),
        ckbadger_common::hash_type_from_label(&lock.hash_type).unwrap(),
        &[owner; 20],
    )
}

/// Shapes the recorded dev chain does not hold:
/// 0: the genesis cellbase funds six cells and holds a Nervos DAO-typed cell
///    of 7 zero bytes (a cellbase's).
/// 1: A (0x41) makes two deposits.
/// 2: A asks to withdraw deposit 0 (output 0); beside it, from B's own input,
///    a Nervos DAO-typed cell of 4 NON-ZERO bytes of B's (0x42), who has no
///    Nervos DAO action in the transaction.
/// 3: a transaction with no Nervos DAO input makes two such cells of C's
///    (0x43): 12 zero bytes, 9 non-zero bytes.
/// 4: plain.
/// 5: A completes the withdrawal (input 0); output 0, at the completion's own
///    index, is a Nervos DAO-typed cell of 0 bytes; output 1 the rest.
/// 6: plain.
/// 7 (`spend`): the 12-byte cell of block 3 is spent, which no chain does.
fn dao_other_length_chain(spend: bool) -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    let mut genesis: Vec<(CellOutput, String)> = (0..6).map(|_| plain(FUND, 0x30)).collect();
    genesis.push(typed(500, 0x30, dao_type(), &[0u8; 7]));
    chain.genesis(T_EVENING - 10 * MINUTE, genesis);
    chain.push(
        t(1),
        vec![tx(
            0x0101,
            vec![funding(0)],
            vec![
                typed(1_000, 0x41, dao_type(), &[0u8; 8]),
                typed(2_000, 0x41, dao_type(), &[0u8; 8]),
                plain(FUND - 3_001, 0x41),
            ],
            vec![],
        )],
    );
    chain.push(
        t(2),
        vec![tx(
            0x0201,
            vec![input(tx_hash(0x0101), 0), funding(1)],
            vec![
                typed(1_000, 0x41, dao_type(), &1u64.to_le_bytes()),
                typed(300, 0x42, dao_type(), &[0xde, 0xad, 0xbe, 0xef]),
                plain(FUND - 301, 0x42),
            ],
            vec![],
        )],
    );
    chain.push(
        t(3),
        vec![tx(
            0x0301,
            vec![funding(2)],
            vec![
                typed(400, 0x43, dao_type(), &[0u8; 12]),
                typed(400, 0x43, dao_type(), &[7u8; 9]),
                plain(FUND - 801, 0x43),
            ],
            vec![],
        )],
    );
    chain.push(
        t(4),
        vec![tx(
            0x0401,
            vec![funding(3)],
            vec![plain(FUND - 1, 0x44)],
            vec![],
        )],
    );
    chain.push(
        t(5),
        vec![tx(
            0x0501,
            vec![input(tx_hash(0x0201), 0)],
            vec![typed(200, 0x41, dao_type(), &[]), plain(800, 0x41)],
            vec![],
        )],
    );
    chain.push(
        t(6),
        vec![tx(
            0x0601,
            vec![funding(4)],
            vec![plain(FUND - 1, 0x45)],
            vec![],
        )],
    );
    if spend {
        chain.push(
            t(7),
            vec![tx(
                0x0701,
                vec![input(tx_hash(0x0301), 0)],
                vec![plain(399, 0x43)],
                vec![],
            )],
        );
    }
    chain.blocks
}

/// At every tip the bulk build, the live path a block a batch and the live
/// path in one batch write one store; the summary is the blocks' own count and
/// its `dao` class the status-0/1 records; no such cell has a lifecycle row and
/// each one's payload is in `CF_CELLS`; the stored actions: the request alone a
/// Nervos DAO action, the owners of such cells type calls and no DAO party.
#[tokio::test]
async fn dao_cells_of_another_length_in_shapes_the_recorded_chain_lacks_are_written_alike_three_ways(
) {
    let chain = dao_other_length_chain(false);
    let tip = chain.len() - 1;
    for cut in 1..=tip {
        let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &chain, cut)
            .await
            .unwrap_or_else(|stops| panic!("tip {cut}: {stops}"));
        assert_three_ways_write_one_store_at(
            &format!("tip {cut}: "),
            &bulk,
            &per_block,
            &one_batch,
        );
        let expected = live_cell_summary_counted_from_blocks(&chain[..=cut]);
        for (way, store) in [
            ("the bulk build", &bulk.domain),
            ("a block a batch", &per_block.domain),
            ("one batch", &one_batch.domain),
        ] {
            assert_eq!(
                live_cell_summary_counters(store),
                expected,
                "tip {cut}, {way}"
            );
            let records = store.count_dao_deposits_by_status(0).unwrap()
                + store.count_dao_deposits_by_status(1).unwrap();
            assert_eq!(records, expected.0, "tip {cut}, {way}: status-0/1 records");
        }
    }

    let stores = open_stores();
    sync_prefix(&stores, &chain, &single_block_plan(chain.len()), 0, tip).await;
    let store = &stores.domain;
    // deposit 1 live, deposit 0 withdrawn
    assert_eq!(
        (
            store.count_dao_deposits_by_status(0).unwrap(),
            store.count_dao_deposits_by_status(1).unwrap(),
            store.count_dao_deposits_by_status(2).unwrap()
        ),
        (1, 0, 1)
    );
    let payloads = cell_payloads(&stores._append);
    for (what, hash, index) in [
        ("the cellbase's 7-byte cell", tx_hash(0xc000), 6i16),
        ("B's 4 non-zero bytes", tx_hash(0x0201), 1),
        ("C's 12 zero bytes", tx_hash(0x0301), 0),
        ("C's 9 non-zero bytes", tx_hash(0x0301), 1),
        ("A's 0 bytes at the completion's index", tx_hash(0x0501), 0),
    ] {
        let key = keys::encode_outpoint(&hash, index);
        assert!(
            store
                .get_cf(store.cf_dao_deposits(), &key)
                .unwrap()
                .is_none(),
            "{what}: no deposit record"
        );
        assert!(
            store
                .get_cf(store.cf_dao_by_withdraw_tx(), &key)
                .unwrap()
                .is_none(),
            "{what}: no request row"
        );
        assert!(
            payloads.contains_key(key.as_slice()),
            "{what}: its payload in CF_CELLS"
        );
    }

    let actions_of = |block: i64, tag: u16| {
        store
            .get_tx_actions(block, 1, &tx_hash(tag))
            .unwrap()
            .unwrap_or_else(|| panic!("block {block}: no TxActions row"))
    };
    let dao_actions = |actions: &ckbadger_store::types::TxActions| -> Vec<String> {
        actions
            .protocol_actions
            .iter()
            .filter(|a| a.protocol == "dao")
            .map(|a| a.action.clone())
            .collect()
    };
    let tags_of = |actions: &ckbadger_store::types::TxActions, owner: u8| -> u16 {
        let id = ckbadger_store::types::ParticipantId::Lock(lock_hash_of(owner));
        actions
            .participants
            .iter()
            .find(|p| p.id == id)
            .unwrap_or_else(|| panic!("owner 0x{owner:02x} is no participant"))
            .tags
    };
    use ckbadger_store::types::{TAG_DAO, TAG_TYPE_CALL};
    let request = actions_of(2, 0x0201);
    assert_eq!(dao_actions(&request), ["withdraw_request"]);
    assert_ne!(tags_of(&request, 0x41) & TAG_DAO, 0, "A asked to withdraw");
    let b = tags_of(&request, 0x42);
    assert_eq!(b & TAG_DAO, 0, "B moved no Nervos DAO item");
    assert_ne!(
        b & TAG_TYPE_CALL,
        0,
        "B's cell ran a recognised type script"
    );
    let no_dao_input = actions_of(3, 0x0301);
    assert!(dao_actions(&no_dao_input).is_empty(), "{no_dao_input:#?}");
    let c = tags_of(&no_dao_input, 0x43);
    assert_eq!(c & TAG_DAO, 0);
    assert_ne!(c & TAG_TYPE_CALL, 0);
    assert_eq!(dao_actions(&actions_of(5, 0x0501)), ["withdraw_complete"]);
}

/// A rollback from the tip to each fork in 5 ..= 1, across every such cell,
/// restores the store before it; the replay gives back the store at the tip.
#[tokio::test]
async fn dao_cells_of_another_length_in_shapes_the_recorded_chain_lacks_roll_back_and_replay() {
    let chain = dao_other_length_chain(false);
    let tip = chain.len() - 1;
    assert_rollback_properties(
        &chain,
        &single_block_plan(chain.len()),
        tip,
        &[5, 4, 3, 2, 1],
    )
    .await;
}

/// A spend of such a cell (which no chain makes: the Nervos DAO script refuses
/// a DAO input whose data is not 8 bytes) stops the bulk build, the live path a
/// block a batch and the live path in one batch, each naming the cell. The bulk
/// build meets it first at its activity builder (`bulk_build/mod.rs`); its DAO
/// owner's and its fee's refusals are held by their unit tests.
#[tokio::test]
async fn a_spent_dao_cell_of_another_length_stops_every_path() {
    let chain = dao_other_length_chain(true);
    let tip = chain.len() - 1;
    let stops = match three_ways_on(NETWORK, &chain, tip).await {
        Ok(_) => panic!("no path stopped at the spend of a 12-byte Nervos DAO cell"),
        Err(stops) => stops,
    };
    let stopped: Vec<&str> = stops
        .lines()
        .filter(|line| line.contains("stopped"))
        .collect();
    assert_eq!(stopped.len(), 3, "{stops}");
    for line in stopped {
        assert!(line.contains("12 bytes of data is spent"), "{line}");
        assert!(line.contains(&hex::encode(tx_hash(0x0301))), "{line}");
    }
}

// ── Code review 2026-12-04, lane D (D1), option B: a withdrawing cell no deposit stands behind ──
//
// A Nervos DAO-typed output of 8 non-zero bytes is a withdrawing cell by RFC
// 0023's data and by the DAO script, which will spend it in phase 2 and pay it
// compensation from the block its data names. A transaction can make one where
// it spends no deposit at the output's index: `dao.c` v0.5.4 marks the outputs
// it checked with `1 << index` on a 32-bit int, so output 32 shares output 0's
// mark (lane X7 stage 1, case 08). Today's node refuses it
// (`DaoScriptSizeVerifier`: in the pool always, in blocks from rfc0044); a
// block the script alone checked (mainnet before epoch 8,651, testnet before
// 5,711) could hold one. Reading it exactly needs a re-sync (lane D's
// DESIGN.md, option A, the owner's to rule); until then both sync paths refuse
// it at the block that creates it, in the same words, naming it (option B, the
// lead's decision). On af28b081 the live path stopped at the lifecycle
// invariant (naming the block, blaming a writer) and the bulk build read the
// cell as a withdrawal request of no deposit.

/// A, who deposits and asks to withdraw; B, who holds the withdrawing cell no
/// deposit stands behind.
const D1_DEPOSITOR: u8 = 0x51;
const D1_HOLDER: u8 = 0x52;
const D1_DEPOSIT_TX: u16 = 0x2d01;
const D1_REQUEST_TX: u16 = 0x2d02;
const D1_PLAIN_TX: u16 = 0x2d03;
const D1_SPEND_TX: u16 = 0x2d04;
/// B's cell is output 32 of A's request: 32 places from the deposit A
/// withdraws at input and output 0. The transaction has two inputs, so no
/// deposit is spent at index 32.
const D1_UNPAIRED_INDEX: u32 = 32;

/// `WitnessArgs { lock: None, input_type: <header_dep_index as u64 LE>,
/// output_type: None }`: where a phase-2 Nervos DAO input names the header dep
/// of the block its data names.
fn dao_withdraw_witness(header_dep_index: u64) -> String {
    let input_type = header_dep_index.to_le_bytes();
    let total = 16 + 4 + input_type.len();
    let mut witness = Vec::with_capacity(total);
    witness.extend_from_slice(&(total as u32).to_le_bytes());
    witness.extend_from_slice(&16u32.to_le_bytes());
    witness.extend_from_slice(&16u32.to_le_bytes());
    witness.extend_from_slice(&(total as u32).to_le_bytes());
    witness.extend_from_slice(&(input_type.len() as u32).to_le_bytes());
    witness.extend_from_slice(&input_type);
    data(&witness)
}

/// 0: the genesis funds six cells of 0x30's.
/// 1: A deposits 1,000 CKB (output 0).
/// 2: A asks to withdraw it (input 0 → output 0, naming block 1, the deposit's
///    block as a header dep); outputs 1 to 31 are B's plain cells, and output
///    32, B's 200 CKB, holds 8 bytes naming block 1 too.
/// 3: plain.
/// 4 (`spend`): B spends output 32 as a phase-2 withdrawal (header deps: block
///    1, the block its data names, and block 2, its own; the witness names
///    header dep 0) into one 200 CKB cell, so the whole compensation the
///    Nervos DAO pays for it is the fee. The indexer checks no `since`, so the
///    synthetic chain leaves the 180-epoch lock out.
fn d1_chain(spend: bool) -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..6).map(|_| plain(FUND, 0x30)).collect(),
    );
    chain.push(
        t(1),
        vec![tx(
            D1_DEPOSIT_TX,
            vec![funding(0)],
            vec![
                typed(1_000, D1_DEPOSITOR, dao_type(), &[0u8; 8]),
                plain(FUND - 1_001, D1_DEPOSITOR),
            ],
            vec![],
        )],
    );
    let mut outputs = vec![typed(1_000, D1_DEPOSITOR, dao_type(), &1u64.to_le_bytes())];
    outputs.extend((1..D1_UNPAIRED_INDEX).map(|_| plain(100, D1_HOLDER)));
    outputs.push(typed(200, D1_HOLDER, dao_type(), &1u64.to_le_bytes()));
    outputs.push(plain(FUND - 3_100 - 200 - 1, D1_HOLDER));
    let mut request = tx(
        D1_REQUEST_TX,
        vec![input(tx_hash(D1_DEPOSIT_TX), 0), funding(1)],
        outputs,
        vec![],
    );
    request.header_deps = vec![hex32(block_hash(1))];
    chain.push(t(2), vec![request]);
    chain.push(
        t(3),
        vec![tx(
            D1_PLAIN_TX,
            vec![funding(2)],
            vec![plain(FUND - 1, 0x53)],
            vec![],
        )],
    );
    if spend {
        let mut spend_tx = tx(
            D1_SPEND_TX,
            vec![input(tx_hash(D1_REQUEST_TX), D1_UNPAIRED_INDEX)],
            vec![plain(200, D1_HOLDER)],
            vec![dao_withdraw_witness(0)],
        );
        spend_tx.header_deps = vec![hex32(block_hash(1)), hex32(block_hash(2))];
        chain.push(t(4), vec![spend_tx]);
    }
    chain.blocks
}

/// THE refusal of B's cell, word for word, as both paths must stop with it:
/// the cell's out point, the block that creates it, the block its data names,
/// and why.
fn d1_refusal() -> String {
    format!(
        "Nervos DAO cell 0x{}:32, created in block 2, holds 8 bytes naming block 1, the data of a withdrawing cell (RFC 0023), but its transaction spends no Nervos DAO deposit at input 32, so no deposit stands behind it. This indexer does not read such a cell yet. Nothing in the store is wrong: the chain holds a cell this build refuses, and this build cannot sync past block 2",
        hex::encode(tx_hash(D1_REQUEST_TX))
    )
}

/// The live path refuses B's cell at block 2, the block that creates it,
/// with [`d1_refusal`], and writes nothing of the refused batch: the domain
/// rows and the cell payloads are those of block 1. The chain in one batch
/// stops at the same cell in the same words.
///
/// Red on 4ba680ba: the live path stops at the pre-commit lifecycle invariant
/// ("DAO lifecycle disagrees with the live DAO cells at block 2 … a DAO
/// transition was lost or duplicated"), which names the block and no cell.
#[tokio::test]
async fn live_sync_refuses_a_withdrawing_cell_no_deposit_stands_behind_where_it_is_created_naming_it_and_writes_nothing(
) {
    let chain = d1_chain(false);
    let live = open_stores_on(NETWORK);
    sync_prefix(&live, &chain, &single_block_plan(chain.len()), 0, 1).await;
    let rows_before = dump_domain(&live.domain);
    let cells_before = cell_payloads(&live._append);
    let error = match write_live_batch(&live.indexer, vec![chain[2].clone()]).await {
        Ok(()) => panic!("the live path wrote block 2"),
        Err(error) => error,
    };
    assert_eq!(error.root_cause().to_string(), d1_refusal(), "{error:#}");
    compare_dumps(
        &dump_domain(&live.domain),
        &rows_before,
        "the store after the refused batch vs at block 1",
    )
    .unwrap_or_else(|report| panic!("{report}"));
    assert_eq!(
        cell_payloads(&live._append),
        cells_before,
        "CF_CELLS after the refused batch vs at block 1"
    );

    let one_batch = open_stores_on(NETWORK);
    let error = match write_live_batch(&one_batch.indexer, chain.clone()).await {
        Ok(()) => panic!("the live path wrote the chain in one batch"),
        Err(error) => error,
    };
    assert_eq!(error.root_cause().to_string(), d1_refusal(), "{error:#}");
}

/// The bulk build refuses B's cell at the same block in the same words as the
/// live path: the two paths' refusals are one text, [`d1_refusal`]. It stops
/// at block 2, though the chain goes on to the cell's spend, and no
/// `dao:withdraw_request` names B's lock.
///
/// Red on 4ba680ba: the bulk build passes block 2, recording B's cell as a
/// second `dao:withdraw_request`, and stops only at the spend (block 4), "missing
/// DAO compensation ARs while building bulk DAO activity input".
#[tokio::test]
async fn the_bulk_build_refuses_a_withdrawing_cell_no_deposit_stands_behind_at_the_same_block_in_the_same_words(
) {
    let chain = d1_chain(true);
    let bulk = open_fixture_stores();
    let bulk_error = match ckbadger_indexer::sync::bulk_build_into_stores_on_network_for_test(
        &bulk.domain,
        &bulk._append,
        &chain,
        ckbadger_indexer::parser::registry::Network::Mainnet,
    ) {
        Ok(()) => panic!("the bulk build completed over B's cell"),
        Err(error) => error,
    };
    let live = open_stores_on(NETWORK);
    let mut live_error = None;
    for block in &chain {
        if let Err(error) = write_live_batch(&live.indexer, vec![block.clone()]).await {
            live_error = Some(error);
            break;
        }
    }
    let live_error = live_error.expect("the live path refuses B's cell");
    assert_eq!(
        bulk_error.root_cause().to_string(),
        live_error.root_cause().to_string(),
        "the two paths' refusals: bulk {bulk_error:#}\nlive {live_error:#}"
    );
    assert_eq!(
        bulk_error.root_cause().to_string(),
        d1_refusal(),
        "{bulk_error:#}"
    );
    if let Some(actions) = bulk
        .domain
        .get_tx_actions(2, 1, &tx_hash(D1_REQUEST_TX))
        .unwrap()
    {
        let b_lock = hex::encode(lock_hash_of(D1_HOLDER));
        let b_requests: Vec<_> = actions
            .protocol_actions
            .iter()
            .filter(|a| a.protocol == "dao" && a.action == "withdraw_request")
            .filter(|a| a.metadata.to_value().unwrap()["lockHash"] == b_lock.as_str())
            .collect();
        assert!(
            b_requests.is_empty(),
            "the refused bulk build recorded B's cell as a withdrawal request: {b_requests:?}"
        );
    }
}

/// A store the bulk build wrote to block 1, the block before B's cell, taken
/// over by a restarted indexer: its first live batch refuses at the cell in
/// [`d1_refusal`]'s words (not at the lifecycle invariant) and writes nothing.
///
/// Red on 4ba680ba: the first live batch stops at the pre-commit lifecycle
/// invariant, naming block 2 and no cell.
#[tokio::test]
async fn the_first_live_batch_after_a_bulk_build_refuses_a_withdrawing_cell_no_deposit_stands_behind_at_the_cell(
) {
    let chain = d1_chain(false);
    let FixtureStores {
        domain,
        _append: append,
        _dirs,
    } = open_fixture_stores();
    startup_label_import(&domain, NETWORK).unwrap();
    ckbadger_indexer::sync::bulk_build_into_stores_on_network_for_test(
        &domain,
        &append,
        &chain[..=1],
        ckbadger_indexer::parser::registry::Network::Mainnet,
    )
    .unwrap_or_else(|e| panic!("bulk build to block 1: {e:#}"));
    let indexer = restart(domain.clone(), append.clone(), NETWORK)
        .unwrap_or_else(|e| panic!("restart after the bulk build to block 1: {e:#}"));
    let rows_before = dump_domain(&domain);
    let cells_before = cell_payloads(&append);
    let error = match write_live_batch(&indexer, vec![chain[2].clone()]).await {
        Ok(()) => panic!("the first live batch after the bulk build wrote block 2"),
        Err(error) => error,
    };
    assert_eq!(error.root_cause().to_string(), d1_refusal(), "{error:#}");
    compare_dumps(
        &dump_domain(&domain),
        &rows_before,
        "the store after the refused batch vs as the bulk build left it",
    )
    .unwrap_or_else(|report| panic!("{report}"));
    assert_eq!(cell_payloads(&append), cells_before);
}

/// A guard that stays green: a withdrawal request at its deposit's index (2),
/// beside a plain output and a new deposit at output 0 (8 zero bytes) in the
/// same transaction, is paired on both sync paths, which write one store: A's
/// deposit requested by output 2, C's new deposit live.
#[tokio::test]
async fn a_withdrawal_request_at_its_deposits_index_beside_other_outputs_is_paired_alike_by_both_sync_paths(
) {
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..4).map(|_| plain(FUND, 0x30)).collect(),
    );
    chain.push(
        t(1),
        vec![tx(
            0x2e01,
            vec![funding(0)],
            vec![
                plain(100, D1_DEPOSITOR),
                plain(100, D1_DEPOSITOR),
                typed(1_000, D1_DEPOSITOR, dao_type(), &[0u8; 8]),
                plain(FUND - 1_201, D1_DEPOSITOR),
            ],
            vec![],
        )],
    );
    let mut request = tx(
        0x2e02,
        vec![funding(1), funding(2), input(tx_hash(0x2e01), 2)],
        vec![
            typed(500, 0x54, dao_type(), &[0u8; 8]),
            plain(100, 0x54),
            typed(1_000, D1_DEPOSITOR, dao_type(), &1u64.to_le_bytes()),
            plain(2 * FUND - 601, 0x54),
        ],
        vec![],
    );
    request.header_deps = vec![hex32(block_hash(1))];
    chain.push(t(2), vec![request]);
    let tip = chain.blocks.len() - 1;
    let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &chain.blocks, tip)
        .await
        .unwrap_or_else(|stops| panic!("{stops}"));
    assert_three_ways_write_one_store_at("", &bulk, &per_block, &one_batch);
    for (way, store) in [
        ("the bulk build", &bulk.domain),
        ("a block a batch", &per_block.domain),
        ("one batch", &one_batch.domain),
    ] {
        let deposit = store
            .get_dao_deposit(&keys::encode_outpoint(&tx_hash(0x2e01), 2))
            .unwrap()
            .unwrap_or_else(|| panic!("{way}: A's deposit"));
        assert_eq!(
            (
                deposit.status,
                deposit.withdraw_request_tx.as_deref(),
                deposit.withdraw_request_output_index
            ),
            (1, Some(tx_hash(0x2e02).as_slice()), Some(2)),
            "{way}: A's deposit is requested by output 2"
        );
        let new_deposit = store
            .get_dao_deposit(&keys::encode_outpoint(&tx_hash(0x2e02), 0))
            .unwrap()
            .unwrap_or_else(|| panic!("{way}: the new deposit at output 0"));
        assert_eq!(new_deposit.status, 0, "{way}");
    }
}

/// A guard that stays green: one transaction withdraws 62 deposits, each
/// request at its own deposit's index, so outputs 32 to 61 share `dao.c`'s
/// marks with outputs 0 to 29 and every one of them is paired. Both sync paths
/// pair all 62 and write one store.
#[tokio::test]
async fn sixty_two_withdrawal_requests_in_one_transaction_are_each_paired_alike_by_both_sync_paths()
{
    const REQUESTS: u32 = 62;
    let t = |n: u64| T_EVENING + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        (0..2).map(|_| plain(FUND, 0x30)).collect(),
    );
    let mut deposits: Vec<_> = (0..REQUESTS)
        .map(|_| typed(200, D1_DEPOSITOR, dao_type(), &[0u8; 8]))
        .collect();
    deposits.push(plain(FUND - 200 * u64::from(REQUESTS) - 1, D1_DEPOSITOR));
    chain.push(t(1), vec![tx(0x2f01, vec![funding(0)], deposits, vec![])]);
    let mut inputs: Vec<_> = (0..REQUESTS).map(|i| input(tx_hash(0x2f01), i)).collect();
    inputs.push(funding(1));
    let mut outputs: Vec<_> = (0..REQUESTS)
        .map(|_| typed(200, D1_DEPOSITOR, dao_type(), &1u64.to_le_bytes()))
        .collect();
    outputs.push(plain(FUND - 1, D1_DEPOSITOR));
    let mut request = tx(0x2f02, inputs, outputs, vec![]);
    request.header_deps = vec![hex32(block_hash(1))];
    chain.push(t(2), vec![request]);
    let tip = chain.blocks.len() - 1;
    let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &chain.blocks, tip)
        .await
        .unwrap_or_else(|stops| panic!("{stops}"));
    assert_three_ways_write_one_store_at("", &bulk, &per_block, &one_batch);
    for (way, store) in [
        ("the bulk build", &bulk.domain),
        ("a block a batch", &per_block.domain),
        ("one batch", &one_batch.domain),
    ] {
        assert_eq!(
            (
                store.count_dao_deposits_by_status(0).unwrap(),
                store.count_dao_deposits_by_status(1).unwrap()
            ),
            (0, u64::from(REQUESTS)),
            "{way}: every deposit is requested"
        );
        for i in 0..REQUESTS {
            let deposit = store
                .get_dao_deposit(&keys::encode_outpoint(&tx_hash(0x2f01), i as i16))
                .unwrap()
                .unwrap_or_else(|| panic!("{way}: deposit {i}"));
            assert_eq!(
                deposit.withdraw_request_output_index,
                Some(i as i16),
                "{way}: deposit {i} is requested by output {i}"
            );
        }
    }
}

/// A cellbase spends no deposit, so a withdrawing cell of one has no deposit
/// behind it. A dev chain's genesis can issue one; mainnet's and testnet's
/// genesis hold no Nervos DAO cell. Both sync paths refuse it at block 0 in the
/// same words, through the live DAO writer's cellbase branch and the bulk
/// sequencer.
///
/// Red with the fix reverse-applied (the base 4ba680ba's source): the live
/// path stops at the lifecycle invariant at block 0, naming no cell; the bulk
/// build completes.
#[tokio::test]
async fn a_genesis_withdrawing_cell_is_refused_alike_by_both_sync_paths() {
    let mut chain = ChainBuilder::new();
    chain.genesis(
        T_EVENING - 10 * MINUTE,
        vec![
            plain(FUND, 0x30),
            plain(FUND, 0x30),
            typed(300, 0x55, dao_type(), &7u64.to_le_bytes()),
        ],
    );
    chain.push(T_EVENING, vec![]);
    let expected = format!(
        "Nervos DAO cell 0x{}:2, created in block 0, holds 8 bytes naming block 7, the data of a withdrawing cell (RFC 0023), but its transaction spends no Nervos DAO deposit at input 2, so no deposit stands behind it. This indexer does not read such a cell yet. Nothing in the store is wrong: the chain holds a cell this build refuses, and this build cannot sync past block 0",
        hex::encode(tx_hash(0xc000))
    );
    let bulk = open_fixture_stores();
    let bulk_error = match ckbadger_indexer::sync::bulk_build_into_stores_on_network_for_test(
        &bulk.domain,
        &bulk._append,
        &chain.blocks,
        ckbadger_indexer::parser::registry::Network::Mainnet,
    ) {
        Ok(()) => panic!("the bulk build completed over a genesis withdrawing cell"),
        Err(error) => error,
    };
    assert_eq!(
        bulk_error.root_cause().to_string(),
        expected,
        "{bulk_error:#}"
    );
    let live = open_stores_on(NETWORK);
    let live_error = match write_live_batch(&live.indexer, vec![chain.blocks[0].clone()]).await {
        Ok(()) => panic!("the live path wrote a genesis withdrawing cell"),
        Err(error) => error,
    };
    assert_eq!(
        live_error.root_cause().to_string(),
        expected,
        "{live_error:#}"
    );
}

// ---------------------------------------------------------------------------
// An item whose successor the read cannot read is not gone (store layout 15,
// lane "protocol drift", T)
// ---------------------------------------------------------------------------

/// The item protocols whose read can refuse the cell that succeeds an item
/// under the same type script. did:ckb is not one: its read looks at the
/// type args alone (`DidCkbParser::is_item_id`), so a did:ckb-typed cell it
/// refuses is under other args, another type script, than any item's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UnreadItem {
    Spore,
    Cluster,
    MnftIssuer,
    MnftClass,
    MnftToken,
    BitCell,
    DotbitAccount,
    DotCell,
}

const UNREAD_ITEMS: [UnreadItem; 8] = [
    UnreadItem::Spore,
    UnreadItem::Cluster,
    UnreadItem::MnftIssuer,
    UnreadItem::MnftClass,
    UnreadItem::MnftToken,
    UnreadItem::BitCell,
    UnreadItem::DotbitAccount,
    UnreadItem::DotCell,
];

/// The cells of one item protocol's case: the cells the first transaction
/// creates (the item last, at index `item_index`, any it needs before it),
/// the item's id, a cell under the item's own type script that its
/// protocol's read refuses, and the witnesses the creation needs.
struct UnreadShape {
    created: Vec<(CellOutput, String)>,
    item_index: u32,
    id: Vec<u8>,
    unreadable: (CellOutput, String),
    creation_witnesses: Vec<String>,
    successor_witnesses: Vec<String>,
}

fn unread_issuer_type() -> Script {
    create_mnft_issuer_type_script(&format!("0x{}", hex::encode([0x14u8; 32])))
}

fn unread_class_id() -> Vec<u8> {
    let mut class_id = [0x15u8; 20].to_vec();
    class_id.extend_from_slice(&0u32.to_le_bytes());
    class_id
}

/// The `.cell` name `unread` under mainnet's namespace, in layout 3, and the
/// same cell with its first byte changed: 0x05 is a first byte the read does
/// not know. Re-pointed (lane "protocol drift", V): the unreadable successor
/// was the first byte 4 while the read knew layout 3 alone; it knows layouts
/// 3 and 4 now (a first byte 4 over layout 3's bytes is a layout 4 cell too
/// short for its header, unreadable for another reason), so the successor
/// these tests need is 0x05's, and every assertion stands.
fn unread_dotcell(first_byte: u8) -> (CellOutput, String) {
    let (output, data_hex) =
        dotcell_name_under(DOTCELL_NAMESPACE_MAINNET, 1_000, "unread", [0x61; 20]);
    let mut bytes = hex::decode(data_hex.trim_start_matches("0x")).unwrap();
    bytes[0] = first_byte;
    (output, data(&bytes))
}

fn unread_shape(item: UnreadItem) -> UnreadShape {
    let owner = 0x61u8;
    let no_witness = || vec!["0x".to_string(); 2];
    match item {
        UnreadItem::Spore => {
            let id = [0x12u8; 32];
            let type_ = create_spore_type_script(&id);
            UnreadShape {
                created: vec![typed(
                    1_000,
                    owner,
                    type_.clone(),
                    &create_spore_data("text/plain", b"unread", None),
                )],
                item_index: 0,
                id: id.to_vec(),
                unreadable: typed(1_000, owner, type_, b"junk"),
                creation_witnesses: no_witness(),
                successor_witnesses: no_witness(),
            }
        }
        UnreadItem::Cluster => {
            let id = [0x11u8; 32];
            let type_ = create_cluster_type_script(&id);
            UnreadShape {
                created: vec![typed(
                    1_000,
                    owner,
                    type_.clone(),
                    &create_cluster_data("Unread", "{}"),
                )],
                item_index: 0,
                id: id.to_vec(),
                unreadable: typed(1_000, owner, type_, b"junk"),
                creation_witnesses: no_witness(),
                successor_witnesses: no_witness(),
            }
        }
        UnreadItem::MnftIssuer => {
            let type_ = unread_issuer_type();
            let hash = ckbadger_indexer::parser::ScriptParser::compute_script_hash(&type_);
            UnreadShape {
                created: vec![typed(
                    500,
                    owner,
                    type_.clone(),
                    &create_mnft_issuer_data(1, 0, None),
                )],
                item_index: 0,
                id: hash[..20].to_vec(),
                unreadable: typed(500, owner, type_, &[0u8; 8]),
                creation_witnesses: no_witness(),
                successor_witnesses: no_witness(),
            }
        }
        UnreadItem::MnftClass => {
            let type_ = create_mnft_class_type_script(&[0x15; 20], 0);
            UnreadShape {
                created: vec![typed(
                    500,
                    owner,
                    type_.clone(),
                    &create_mnft_class_data(100, 1, 0, "Class", "unread"),
                )],
                item_index: 0,
                id: unread_class_id(),
                unreadable: typed(500, owner, type_, &[0u8; 9]),
                creation_witnesses: no_witness(),
                successor_witnesses: no_witness(),
            }
        }
        UnreadItem::MnftToken => {
            let token_type = create_mnft_token_type_script(&unread_class_id(), 0);
            let mut token_id = unread_class_id();
            token_id.extend_from_slice(&0u32.to_le_bytes());
            UnreadShape {
                created: vec![
                    typed(
                        500,
                        owner,
                        create_mnft_class_type_script(&[0x15; 20], 0),
                        &create_mnft_class_data(100, 1, 0, "Class", "unread"),
                    ),
                    typed(
                        500,
                        owner,
                        token_type.clone(),
                        &create_mnft_token_data(&[0u8; 8], 0, 0),
                    ),
                ],
                item_index: 1,
                id: token_id,
                unreadable: typed(500, owner, token_type, &[0u8; 10]),
                creation_witnesses: vec!["0x".to_string(); 3],
                successor_witnesses: no_witness(),
            }
        }
        UnreadItem::BitCell => {
            let type_ = create_bit_cell_type_script();
            let data_bytes = hex::decode(BIT_CELL_DATA.trim_start_matches("0x")).unwrap();
            let id = ckbadger_indexer::parser::protocol_cell::read_bit_cell(&[], &data_bytes)
                .unwrap()
                .identity_id;
            UnreadShape {
                created: vec![(
                    output(1_000, lock(owner), Some(type_.clone())),
                    BIT_CELL_DATA.to_string(),
                )],
                item_index: 0,
                id: id.to_vec(),
                unreadable: typed(1_000, owner, type_, b"junk"),
                creation_witnesses: no_witness(),
                successor_witnesses: no_witness(),
            }
        }
        UnreadItem::DotbitAccount => {
            let account_id = dotbit_account_id_of("unread.bit");
            let witness = encode_dotbit_account_cell_witness(&account_id, "unread.bit");
            UnreadShape {
                created: vec![typed(
                    1_000,
                    owner,
                    dotbit_type(),
                    &dotbit_data_of(account_id, &witness),
                )],
                item_index: 0,
                id: account_id.to_vec(),
                // Data that names no account: the read refuses it, and it is
                // not the DAS root AccountCell (protocol infrastructure).
                unreadable: typed(1_000, owner, dotbit_type(), &[0x21u8; 10]),
                creation_witnesses: vec![witness],
                successor_witnesses: no_witness(),
            }
        }
        UnreadItem::DotCell => UnreadShape {
            created: vec![unread_dotcell(3)],
            item_index: 0,
            id: DotCellParser::derive_id("unread").to_vec(),
            unreadable: unread_dotcell(0x05),
            creation_witnesses: vec![witness_with_records(&[0, 0]), "0x".to_string()],
            successor_witnesses: vec![witness_with_records(&[0, 0]), "0x".to_string()],
        },
    }
}

/// How the second transaction ends the item's cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ItemEnd {
    /// Its successor under the same type script is a cell the read refuses.
    UnreadableSuccessor,
    /// Nothing succeeds it (a burn or recycle, as the base recorded it).
    NoSuccessor,
}

/// Block 1 creates the item (transaction 0x7101); block 2, the same UTC+8
/// day, consumes its cell in transaction 0x7201 and ends it as `end` says.
fn unread_chain(item: UnreadItem, end: ItemEnd) -> Vec<BlockResponseWithCycles> {
    let shape = unread_shape(item);
    let t = |n: u64| T0 + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    chain.genesis(t(0), (0..4).map(|i| plain(FUND, 0x20 + i as u8)).collect());
    let mut created = shape.created.clone();
    let spent: u64 = 1_000 * created.len() as u64 + 1;
    created.push(plain(FUND - spent, 0x20));
    chain.push(
        t(1),
        vec![tx(
            0x7101,
            vec![funding(0)],
            created,
            shape.creation_witnesses.clone(),
        )],
    );
    let mut outputs = Vec::new();
    if end == ItemEnd::UnreadableSuccessor {
        outputs.push(shape.unreadable.clone());
    }
    outputs.push(plain(FUND - 1_001, 0x21));
    chain.push(
        t(2),
        vec![tx(
            0x7201,
            vec![input(tx_hash(0x7101), shape.item_index), funding(1)],
            outputs,
            shape.successor_witnesses.clone(),
        )],
    );
    chain.blocks
}

/// The item's row: whether it is live, and its owner (a `.cell` name's
/// 20-byte owner prefix).
fn unread_item_row(store: &CkbadgerStore, item: UnreadItem, id: &[u8]) -> (bool, Vec<u8>) {
    use ckbadger_store::types::{IdentityExtra, IdentityStandard};
    let object = |entry: Option<ckbadger_store::types::ObjectEntry>| {
        let entry = entry.expect("the item's row");
        (entry.is_live, entry.owner_lock_hash.unwrap_or_default())
    };
    let identity = |standard: IdentityStandard| {
        let entry = store
            .get_identity(standard, id)
            .unwrap()
            .expect("the item's row");
        let owner = match &entry.extra {
            IdentityExtra::DotCell { owner, .. } => owner.as_bytes().to_vec(),
            _ => entry.owner_lock_hash.clone().unwrap_or_default(),
        };
        (entry.is_live, owner)
    };
    match item {
        UnreadItem::Spore | UnreadItem::Cluster => object(store.get_spore(id).unwrap()),
        UnreadItem::MnftIssuer | UnreadItem::MnftClass | UnreadItem::MnftToken => {
            object(store.get_mnft(id).unwrap())
        }
        UnreadItem::BitCell => identity(IdentityStandard::BitCell),
        UnreadItem::DotbitAccount => identity(IdentityStandard::DotBit),
        UnreadItem::DotCell => identity(IdentityStandard::DotCell),
    }
}

/// The item's row's unread mark (a ring root's: none here).
fn unread_mark_of(
    store: &CkbadgerStore,
    item: UnreadItem,
    id: &[u8],
) -> Option<ckbadger_store::UnreadMark> {
    use ckbadger_store::types::IdentityStandard;
    let identity = |standard| {
        store
            .get_identity(standard, id)
            .unwrap()
            .and_then(|entry| entry.unread)
    };
    match item {
        UnreadItem::Spore | UnreadItem::Cluster => {
            store.get_spore(id).unwrap().and_then(|entry| entry.unread)
        }
        UnreadItem::MnftIssuer | UnreadItem::MnftClass | UnreadItem::MnftToken => {
            store.get_mnft(id).unwrap().and_then(|entry| entry.unread)
        }
        UnreadItem::BitCell => identity(IdentityStandard::BitCell),
        UnreadItem::DotbitAccount => identity(IdentityStandard::DotBit),
        UnreadItem::DotCell => identity(IdentityStandard::DotCell),
    }
}

/// Every collection activity row's actions (object and identity
/// collections).
fn collection_actions(store: &CkbadgerStore) -> Vec<ckbadger_store::types::AssetAction> {
    [
        ckbadger_store::CF_OBJECT_COLLECTION_ACTIVITIES,
        ckbadger_store::CF_IDENTITY_COLLECTION_ACTIVITIES,
    ]
    .iter()
    .flat_map(|cf| {
        store
            .iterator_cf(store.cf(cf), rocksdb::IteratorMode::Start)
            .map(|row| {
                let (_, value) = row.unwrap();
                bincode::deserialize::<Vec<ckbadger_store::types::AssetAction>>(&value).unwrap()
            })
            .collect::<Vec<_>>()
    })
    .flatten()
    .collect()
}

/// The item dailies: every Spore, cluster and object collection day row.
fn item_daily_rows(store: &CkbadgerStore) -> Dump {
    use ckbadger_store::keys::stats_prefix;
    dump_domain(store)
        .into_iter()
        .filter(|((cf, key), _)| {
            (*cf == ckbadger_store::CF_STATS_SPORE
                && matches!(
                    key.first().copied(),
                    Some(stats_prefix::SPORE_DAILY | stats_prefix::CLUSTER_DAILY)
                ))
                || (*cf == ckbadger_store::CF_STATS_MNFT
                    && key.first() == Some(&stats_prefix::OBJECT_DAILY))
        })
        .collect()
}

/// The negative item deltas of the second transaction for the item.
fn departures_of(store: &CkbadgerStore, id: &[u8]) -> Vec<String> {
    let hash = tx_hash(0x7201);
    let (block, tx_index) = store.get_tx_location(&hash).unwrap().unwrap();
    let actions = store
        .get_tx_actions(block, tx_index, &hash)
        .unwrap()
        .expect("the activity row");
    actions
        .participants
        .iter()
        .flat_map(|participant| {
            participant
                .item_deltas
                .iter()
                .filter(|delta| delta.negative && delta.item_id == id)
                .map(move |delta| format!("{:?} {:?}", participant.id, delta.kind))
        })
        .collect()
}

/// The decision points of appendix B, on one store: no Burn / Recycle in a
/// collection row (A, B), the item's row live and its owner as before (C),
/// no departure of the item (D), the item dailies as before the
/// transaction (E).
fn assert_nothing_says_gone(
    what: &str,
    store: &CkbadgerStore,
    item: UnreadItem,
    before: &CkbadgerStore,
) {
    use ckbadger_store::types::AssetAction;
    let id = unread_shape(item).id;
    let actions = collection_actions(store);
    assert!(
        !actions.contains(&AssetAction::Burn) && !actions.contains(&AssetAction::Recycle),
        "{what}: a collection row says gone: {actions:?}"
    );
    assert_eq!(
        unread_item_row(store, item, &id),
        unread_item_row(before, item, &id),
        "{what}: the item's row (live, owner) changed"
    );
    assert!(unread_item_row(store, item, &id).0, "{what}: not live");
    let mark = unread_mark_of(store, item, &id);
    assert_eq!(
        mark.map(|mark| (mark.block_number, mark.tx_index)),
        Some((2, 1)),
        "{what}: the item's row carries the unread mark of the transaction"
    );
    let departures = departures_of(store, &id);
    assert!(departures.is_empty(), "{what}: departures {departures:?}");
    compare_dumps(
        &item_daily_rows(store),
        &item_daily_rows(before),
        &format!("{what}: the item dailies"),
    )
    .unwrap_or_else(|report| panic!("{report}"));
}

/// T-0, the property, every item protocol, both sync paths: an indexed item
/// whose cell a transaction consumes, creating under the same type script a
/// cell the read refuses and no cell the read reads as the item, is never
/// recorded as gone. Red on store layout 14: both paths wrote a Burn /
/// Recycle, the row not live and ownerless, a departure, the dailies
/// debited. did:ckb is not in it ([`UnreadItem`]).
#[tokio::test]
async fn an_indexed_item_whose_successor_is_unreadable_is_never_recorded_as_gone() {
    let mut failures = Vec::new();
    for item in UNREAD_ITEMS {
        let chain = unread_chain(item, ItemEnd::UnreadableSuccessor);
        let outcome = std::panic::AssertUnwindSafe(async {
            let (before, _, _) = three_ways_on(NETWORK, &chain, 1)
                .await
                .unwrap_or_else(|stops| panic!("{item:?} to block 1: {stops}"));
            let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &chain, 2)
                .await
                .unwrap_or_else(|stops| panic!("{item:?}: {stops}"));
            assert_nothing_says_gone(
                &format!("{item:?}, bulk"),
                &bulk.domain,
                item,
                &before.domain,
            );
            assert_nothing_says_gone(
                &format!("{item:?}, live (a block per batch)"),
                &per_block.domain,
                item,
                &before.domain,
            );
            assert_three_ways_write_one_store_at(
                &format!("{item:?}: "),
                &bulk,
                &per_block,
                &one_batch,
            );
        });
        if let Err(panic) = futures::FutureExt::catch_unwind(outcome).await {
            let message = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            failures.push(format!("{item:?}: {message}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// The block that freezes an item rolls back byte for byte, the unread mark
/// and the collection's unread count with it: rolled back to the block that
/// created the item, the store equals one that synced only to it; replayed,
/// it is the store before (every item protocol, a block per batch and the
/// two blocks in one batch).
#[tokio::test]
async fn the_block_that_freezes_an_item_rolls_back_byte_equal() {
    for item in UNREAD_ITEMS {
        let chain = unread_chain(item, ItemEnd::UnreadableSuccessor);
        let tip = chain.len() - 1;
        assert_rollback_properties(&chain, &single_block_plan(chain.len()), tip, &[1]).await;
        assert_rollback_properties(&chain, &[0..=0, 1..=tip], tip, &[1]).await;
    }
}

/// The base behaviour stays: an item consumed by a transaction that creates
/// no cell under its type script is gone (a Burn or Recycle, the row not
/// live), on both paths alike.
#[tokio::test]
async fn an_item_consumed_with_no_unreadable_successor_is_still_gone() {
    use ckbadger_store::types::AssetAction;
    for item in [
        UnreadItem::Spore,
        UnreadItem::MnftToken,
        UnreadItem::DotCell,
    ] {
        let chain = unread_chain(item, ItemEnd::NoSuccessor);
        let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &chain, 2)
            .await
            .unwrap_or_else(|stops| panic!("{item:?}: {stops}"));
        let id = unread_shape(item).id;
        for (path, store) in [("bulk", &bulk.domain), ("live", &per_block.domain)] {
            assert!(
                !unread_item_row(store, item, &id).0,
                "{item:?}, {path}: a consumed item with no successor is not live"
            );
            let actions = collection_actions(store);
            assert!(
                actions.contains(&AssetAction::Burn) || actions.contains(&AssetAction::Recycle),
                "{item:?}, {path}: {actions:?}"
            );
        }
        assert_three_ways_write_one_store_at(&format!("{item:?}: "), &bulk, &per_block, &one_batch);
    }
}

// ---------------------------------------------------------------------------
// The way back: a frozen item whose cell reads again is a late consume (store
// layout 15, lane "protocol drift", T, step 5)
// ---------------------------------------------------------------------------

/// The capacity of the unreadable successors below: not the item cell's, so
/// that a late consume that took the unreadable cell's capacity instead of
/// the one its mark keeps shows in the item dailies.
const UNREADABLE_SUCCESSOR_CKB: u64 = 1_234;

/// The item's readable cell held by `owner`: the cell its creation made, its
/// lock `owner`'s (a `.cell` name's owner is in its data, every other item's
/// is its cell's lock).
fn readable_item_cell(item: UnreadItem, owner: u8) -> (CellOutput, String) {
    if item == UnreadItem::DotCell {
        return dotcell_name_under(DOTCELL_NAMESPACE_MAINNET, 1_000, "unread", [owner; 20]);
    }
    let shape = unread_shape(item);
    let (mut cell, bytes) = shape.created[shape.item_index as usize].clone();
    cell.lock = lock(owner);
    (cell, bytes)
}

/// The cell under the item's type script that its protocol's read refuses
/// ([`unread_shape`]), held by `holder`, of [`UNREADABLE_SUCCESSOR_CKB`].
fn unreadable_successor(item: UnreadItem, holder: u8) -> (CellOutput, String) {
    let (mut cell, bytes) = unread_shape(item).unreadable;
    cell.capacity = format!("0x{:x}", UNREADABLE_SUCCESSOR_CKB * 100_000_000);
    if item != UnreadItem::DotCell {
        cell.lock = lock(holder);
    }
    (cell, bytes)
}

/// The witnesses of a transaction that creates the item's readable cell at
/// output 0: a `.cell` name's records, a `.bit` account's DAS witness.
fn reread_witnesses(item: UnreadItem) -> Vec<String> {
    let shape = unread_shape(item);
    match item {
        UnreadItem::DotCell => shape.successor_witnesses,
        UnreadItem::DotbitAccount => shape.creation_witnesses,
        _ => vec!["0x".to_string(); 2],
    }
}

/// Block 1 creates the item (0x7101, owner 0x61); block 2 consumes its cell
/// in 0x7201 and creates `successor` at output 0; block 3, the same UTC+8 day,
/// consumes that cell in 0x7301 and creates the item's readable cell held by
/// `owner` ([`readable_item_cell`]).
fn item_successor_readable_chain(
    item: UnreadItem,
    successor: (CellOutput, String),
    owner: u8,
) -> Vec<BlockResponseWithCycles> {
    let shape = unread_shape(item);
    let t = |n: u64| T0 + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    chain.genesis(t(0), (0..5).map(|i| plain(FUND, 0x20 + i as u8)).collect());
    let mut created = shape.created.clone();
    let spent: u64 = 1_000 * created.len() as u64 + 1;
    created.push(plain(FUND - spent, 0x20));
    chain.push(
        t(1),
        vec![tx(
            0x7101,
            vec![funding(0)],
            created,
            shape.creation_witnesses.clone(),
        )],
    );
    chain.push(
        t(2),
        vec![tx(
            0x7201,
            vec![input(tx_hash(0x7101), shape.item_index), funding(1)],
            vec![successor, plain(FUND - 1_500, 0x21)],
            shape.successor_witnesses.clone(),
        )],
    );
    chain.push(
        t(3),
        vec![tx(
            0x7301,
            vec![input(tx_hash(0x7201), 0), funding(2)],
            vec![readable_item_cell(item, owner), plain(FUND - 1_500, 0x22)],
            reread_witnesses(item),
        )],
    );
    chain.blocks
}

/// The item frozen at block 2 (its successor unreadable), read again at
/// block 3, held by `owner`.
fn reread_chain(item: UnreadItem, owner: u8) -> Vec<BlockResponseWithCycles> {
    item_successor_readable_chain(item, unreadable_successor(item, 0x61), owner)
}

/// [`reread_chain`] as if the read could read the successor and it were
/// unchanged from the frozen state: block 2 re-creates the item's cell as
/// block 1 made it.
fn as_if_readable_chain(item: UnreadItem, owner: u8) -> Vec<BlockResponseWithCycles> {
    item_successor_readable_chain(item, readable_item_cell(item, 0x61), owner)
}

/// Every aggregate row (Spore clusters, m-NFT collections, identity
/// collections), its activity count left out: a collection activity row is
/// written for a transaction that moves an item, so a chain that moved the
/// item once more counts one more (block 2 of [`as_if_readable_chain`]).
fn aggregates_but_activity_counts(store: &CkbadgerStore) -> Vec<String> {
    use ckbadger_store::types::{
        ClusterAggregate, IdentityCollectionAggregate, MnftCollectionAggregate,
    };
    let rows = |cf: &'static str| -> Vec<(Vec<u8>, Vec<u8>)> {
        store
            .iterator_cf(store.cf(cf), rocksdb::IteratorMode::Start)
            .map(|row| {
                let (key, value) = row.unwrap();
                (key.to_vec(), value.to_vec())
            })
            .collect()
    };
    let mut out = Vec::new();
    for (key, value) in rows(ckbadger_store::CF_CLUSTER_AGG) {
        let agg: ClusterAggregate = bincode::deserialize(&value).unwrap();
        out.push(format!("cluster 0x{}: {agg:?}", hex::encode(key)));
    }
    for (key, value) in rows(ckbadger_store::CF_MNFT_COLLECTION_AGG) {
        let mut agg: MnftCollectionAggregate = bincode::deserialize(&value).unwrap();
        agg.activities_count = 0;
        out.push(format!("m-NFT 0x{}: {agg:?}", hex::encode(key)));
    }
    for (key, value) in rows(ckbadger_store::CF_IDENTITY_AGG) {
        let mut agg: IdentityCollectionAggregate = bincode::deserialize(&value).unwrap();
        agg.activities_count = 0;
        out.push(format!("identity 0x{}: {agg:?}", hex::encode(key)));
    }
    out
}

/// The collection activity rows of `block` (object and identity
/// collections), key and value.
fn collection_rows_of_block(store: &CkbadgerStore, block: i64) -> Vec<(Vec<u8>, Vec<u8>)> {
    let block_key = keys::encode_desc_block_num(block);
    [
        ckbadger_store::CF_OBJECT_COLLECTION_ACTIVITIES,
        ckbadger_store::CF_IDENTITY_COLLECTION_ACTIVITIES,
    ]
    .iter()
    .flat_map(|cf| {
        store
            .iterator_cf(store.cf(cf), rocksdb::IteratorMode::Start)
            .map(|row| {
                let (key, value) = row.unwrap();
                (key.to_vec(), value.to_vec())
            })
            .filter(|(key, _)| key.get(32..40) == Some(block_key.as_slice()))
            .collect::<Vec<_>>()
    })
    .collect()
}

/// A transaction's activity: every participant's item deltas and roles, and
/// its protocol actions (its CKB positions left out).
fn item_activity_of(store: &CkbadgerStore, tag: u16) -> String {
    let hash = tx_hash(tag);
    let (block, tx_index) = store.get_tx_location(&hash).unwrap().unwrap();
    let actions = store
        .get_tx_actions(block, tx_index, &hash)
        .unwrap()
        .expect("the activity row");
    let participants: Vec<String> = actions
        .participants
        .iter()
        .map(|p| format!("{:?} {:?} roles={}", p.id, p.item_deltas, p.roles))
        .collect();
    format!(
        "participants {participants:#?}\nprotocol actions {:#?}",
        actions.protocol_actions
    )
}

/// The item's row, as stored.
fn item_row_of(store: &CkbadgerStore, item: UnreadItem, id: &[u8]) -> String {
    use ckbadger_store::types::IdentityStandard;
    let identity = |standard| format!("{:?}", store.get_identity(standard, id).unwrap());
    match item {
        UnreadItem::Spore | UnreadItem::Cluster => format!("{:?}", store.get_spore(id).unwrap()),
        UnreadItem::MnftIssuer | UnreadItem::MnftClass | UnreadItem::MnftToken => {
            format!("{:?}", store.get_mnft(id).unwrap())
        }
        UnreadItem::BitCell => identity(IdentityStandard::BitCell),
        UnreadItem::DotbitAccount => identity(IdentityStandard::DotBit),
        UnreadItem::DotCell => identity(IdentityStandard::DotCell),
    }
}

/// What the re-reading transaction (0x7301, block 3) leaves, which the chain
/// as if its successor were readable must leave alike: the item's row, the
/// aggregates (their activity counts aside), the item dailies, the owner
/// indexes, block 3's collection activity rows and the transaction's item
/// deltas and protocol actions.
fn reread_outcome(store: &CkbadgerStore, item: UnreadItem) -> String {
    let id = unread_shape(item).id;
    let owner_indexes: Dump = dump_domain(store)
        .into_iter()
        .filter(|((cf, _), _)| {
            [
                ckbadger_store::CF_DOTCELL_NAME_BY_OWNER,
                ckbadger_store::store::CF_IDENTITY_BY_COLLECTION,
                ckbadger_store::CF_SPORE_BY_CLUSTER,
                ckbadger_store::CF_MNFT_BY_COLLECTION,
                ckbadger_store::CF_BIT_CELL_BY_ACCOUNT,
            ]
            .contains(cf)
        })
        .collect();
    format!(
        "row {}\naggregates {:#?}\ndailies {:?}\nowner indexes {:?}\nblock 3 collection rows {:?}\nactivity {}",
        item_row_of(store, item, &id),
        aggregates_but_activity_counts(store),
        item_daily_rows(store),
        owner_indexes,
        collection_rows_of_block(store, 3),
        item_activity_of(store, 0x7301),
    )
}

/// The unread count of the item's collection aggregate, where one counts it
/// (a Spore's cluster, an m-NFT token's class, an identity's standard).
fn unread_count_of(store: &CkbadgerStore, item: UnreadItem) -> Option<i64> {
    use ckbadger_store::types::{IdentityStandard, SOLE_SPORES_SENTINEL_COLLECTION};
    let identity = |standard: IdentityStandard| {
        store
            .get_identity_collection_aggregate(standard.sentinel_collection_id())
            .unwrap()
            .map(|agg| agg.unread_count)
    };
    match item {
        UnreadItem::Spore => store
            .get_cluster_aggregate(&SOLE_SPORES_SENTINEL_COLLECTION)
            .unwrap()
            .map(|agg| agg.unread_count),
        UnreadItem::MnftToken => store
            .get_mnft_collection_aggregate(&unread_class_id())
            .unwrap()
            .map(|agg| agg.unread_count),
        UnreadItem::BitCell => identity(IdentityStandard::BitCell),
        UnreadItem::DotbitAccount => identity(IdentityStandard::DotBit),
        UnreadItem::DotCell => identity(IdentityStandard::DotCell),
        UnreadItem::Cluster | UnreadItem::MnftIssuer | UnreadItem::MnftClass => None,
    }
}

/// T, step 5, the property, every item protocol, the three ways: a frozen
/// item whose cell a transaction consumes, creating a readable cell of the
/// item again, is a late consume of the frozen state and then the ordinary
/// insert: what the same two cells would have made had the unreadable cell
/// been readable and unchanged from the frozen state (an update for the same
/// owner, a transfer for another; never a Mint / Register), the unread mark
/// cleared and the collection's unread count back.
#[tokio::test]
async fn a_reread_item_is_an_update_not_a_mint() {
    use ckbadger_store::types::AssetAction;
    let mut failures = Vec::new();
    for item in UNREAD_ITEMS {
        for owner in [0x61u8, 0x62] {
            let outcome = std::panic::AssertUnwindSafe(async {
                let what = format!("{item:?}, held by 0x{owner:02x}");
                let (bulk, per_block, one_batch) =
                    three_ways_on(NETWORK, &reread_chain(item, owner), 3)
                        .await
                        .unwrap_or_else(|stops| panic!("{what}: {stops}"));
                let (as_if, _, _) = three_ways_on(NETWORK, &as_if_readable_chain(item, owner), 3)
                    .await
                    .unwrap_or_else(|stops| panic!("{what}, as if readable: {stops}"));
                let id = unread_shape(item).id;
                for (path, store) in [
                    ("bulk", &bulk.domain),
                    ("live (a block per batch)", &per_block.domain),
                ] {
                    assert_eq!(
                        unread_mark_of(store, item, &id),
                        None,
                        "{what}, {path}: the unread mark is cleared"
                    );
                    assert_eq!(
                        unread_count_of(store, item),
                        unread_count_of(&as_if.domain, item),
                        "{what}, {path}: the collection's unread count is back"
                    );
                    let actions: Vec<AssetAction> = collection_rows_of_block(store, 3)
                        .into_iter()
                        .flat_map(|(_, value)| {
                            bincode::deserialize::<Vec<AssetAction>>(&value).unwrap()
                        })
                        .collect();
                    assert!(
                        !actions.contains(&AssetAction::Mint),
                        "{what}, {path}: the re-read is recorded as a mint: {actions:?}"
                    );
                    let outcome = reread_outcome(store, item);
                    let expected = reread_outcome(&as_if.domain, item);
                    assert!(
                        outcome == expected,
                        "{what}, {path}: the re-read is not what the same cells make read:\n--- re-read\n{outcome}\n--- as if readable\n{expected}"
                    );
                }
                assert_three_ways_write_one_store_at(
                    &format!("{what}: "),
                    &bulk,
                    &per_block,
                    &one_batch,
                );
            });
            if let Err(panic) = futures::FutureExt::catch_unwind(outcome).await {
                let message = panic
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default();
                failures.push(format!("{item:?}, 0x{owner:02x}: {message}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// The block that reads a frozen item again rolls back byte for byte: rolled
/// back to the freeze, the store equals one that synced only to it (the
/// unread mark and the unread count included); rolled back to the creation,
/// one that synced only to that; replayed, the store before (every item
/// protocol, a block per batch and blocks 1 to 3 in one batch).
#[tokio::test]
async fn the_block_that_rereads_an_item_rolls_back_byte_equal() {
    for item in UNREAD_ITEMS {
        let chain = reread_chain(item, 0x62);
        let tip = chain.len() - 1;
        assert_rollback_properties(&chain, &single_block_plan(chain.len()), tip, &[1, 2]).await;
        assert_rollback_properties(&chain, &[0..=0, 1..=tip], tip, &[1, 2]).await;
    }
}

/// The re-read takes the frozen holder from the item's row, never from the
/// unreadable cell it consumes: a Spore frozen while held by 0x61, whose
/// unreadable cell 0x63 holds and 0x7301 consumes, creating the Spore for
/// 0x62. The activity: 0x61 departs (a participant with no cell of the
/// transaction), 0x62 receives, 0x63 moves no item.
#[tokio::test]
async fn a_reread_takes_the_frozen_holder_from_the_row_not_the_unreadable_cell() {
    use ckbadger_store::types::ParticipantId;
    let item = UnreadItem::Spore;
    let chain = item_successor_readable_chain(item, unreadable_successor(item, 0x63), 0x62);
    let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &chain, 3)
        .await
        .unwrap_or_else(|stops| panic!("{stops}"));
    let id = unread_shape(item).id;
    for (path, store) in [("bulk", &bulk.domain), ("live", &per_block.domain)] {
        let hash = tx_hash(0x7301);
        let (block, tx_index) = store.get_tx_location(&hash).unwrap().unwrap();
        let actions = store
            .get_tx_actions(block, tx_index, &hash)
            .unwrap()
            .unwrap();
        let deltas = |owner: u8| -> Vec<bool> {
            actions
                .participants
                .iter()
                .find(|p| p.id == ParticipantId::Lock(lock_hash_of(owner)))
                .unwrap_or_else(|| panic!("{path}: 0x{owner:02x} is no participant"))
                .item_deltas
                .iter()
                .filter(|delta| delta.item_id == id)
                .map(|delta| delta.negative)
                .collect()
        };
        assert_eq!(
            deltas(0x61),
            vec![true],
            "{path}: the frozen holder departs"
        );
        assert_eq!(deltas(0x62), vec![false], "{path}: the new holder receives");
        assert!(
            deltas(0x63).is_empty(),
            "{path}: the unreadable cell's holder moves no item"
        );
    }
    assert_three_ways_write_one_store_at("", &bulk, &per_block, &one_batch);
}

/// A `.cell` name of mainnet's namespace in layout 3, with its first byte
/// `first_byte`: 3 reads, 0x05 is a first byte the read does not know.
/// Re-pointed (lane "protocol drift", V): the tests passed 4, a layout the
/// read did not know; they pass 0x05 now, and every assertion stands.
fn dotcell_in_layout(label: &str, owner: u8, first_byte: u8) -> (CellOutput, String) {
    let (cell, data_hex) = dotcell_name_under(DOTCELL_NAMESPACE_MAINNET, 1_000, label, [owner; 20]);
    let mut bytes = hex::decode(data_hex.trim_start_matches("0x")).unwrap();
    bytes[0] = first_byte;
    (cell, data(&bytes))
}

/// T, step 5, case 1: one transaction reads one frozen `.cell` name again
/// and freezes another (`.cell`'s id is in its data: both cells are under
/// the one namespace type script). Block 1 creates `unread` and `second`,
/// block 2 rewrites `unread` into a first byte the read does not know
/// (0x05), block 3 consumes both cells and creates `unread` in layout 3 and
/// `second` with that first byte.
#[tokio::test]
async fn a_reread_and_a_freeze_in_one_transaction() {
    use ckbadger_store::types::{IdentityStandard, DOTCELL_SENTINEL_COLLECTION};
    let t = |n: u64| T0 + n * 10 * MINUTE;
    let records = || witness_with_records(&[0, 0]);
    let mut chain = ChainBuilder::new();
    chain.genesis(t(0), (0..5).map(|i| plain(FUND, 0x20 + i as u8)).collect());
    chain.push(
        t(1),
        vec![tx(
            0x7101,
            vec![funding(0)],
            vec![
                dotcell_in_layout("unread", 0x61, 3),
                dotcell_in_layout("second", 0x61, 3),
                plain(FUND - 2_001, 0x20),
            ],
            vec![records(), records(), "0x".to_string()],
        )],
    );
    chain.push(
        t(2),
        vec![tx(
            0x7201,
            vec![input(tx_hash(0x7101), 0), funding(1)],
            vec![
                dotcell_in_layout("unread", 0x61, 0x05),
                plain(FUND - 1_001, 0x21),
            ],
            vec![records(), "0x".to_string()],
        )],
    );
    chain.push(
        t(3),
        vec![tx(
            0x7301,
            vec![
                input(tx_hash(0x7201), 0),
                input(tx_hash(0x7101), 1),
                funding(2),
            ],
            vec![
                dotcell_in_layout("unread", 0x61, 3),
                dotcell_in_layout("second", 0x61, 0x05),
                plain(FUND - 1_001, 0x22),
            ],
            vec![records(), records(), "0x".to_string()],
        )],
    );
    let chain = chain.blocks;
    let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &chain, 3)
        .await
        .unwrap_or_else(|stops| panic!("{stops}"));
    for (path, store) in [("bulk", &bulk.domain), ("live", &per_block.domain)] {
        let row = |label: &str| {
            store
                .get_identity(IdentityStandard::DotCell, &DotCellParser::derive_id(label))
                .unwrap()
                .expect("the name's row")
        };
        let unread = row("unread");
        assert!(
            unread.is_live && unread.unread.is_none(),
            "{path}: `unread` read again: {unread:?}"
        );
        let second = row("second");
        assert!(second.is_live, "{path}: `second` is held");
        assert_eq!(
            second.unread.map(|mark| (mark.block_number, mark.tx_index)),
            Some((3, 1)),
            "{path}: `second` is frozen by the transaction"
        );
        assert_eq!(
            store
                .get_identity_collection_aggregate(&DOTCELL_SENTINEL_COLLECTION)
                .unwrap()
                .unwrap()
                .unread_count,
            1,
            "{path}: one name unread"
        );
    }
    assert_three_ways_write_one_store_at("", &bulk, &per_block, &one_batch);
}

/// Two Spores of the sole-Spores collection in one chain: block 1 creates
/// them (0x12…, 0x13…), block 2 consumes both cells into unreadable cells
/// under their type scripts, then `then` follows.
fn two_spores_frozen_chain(then: Vec<Vec<TransactionView>>) -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T0 + n * 10 * MINUTE;
    let spore = |id: u8| {
        typed(
            1_000,
            0x61,
            create_spore_type_script(&[id; 32]),
            &create_spore_data("text/plain", b"unread", None),
        )
    };
    let unreadable = |id: u8| {
        typed(
            UNREADABLE_SUCCESSOR_CKB,
            0x61,
            create_spore_type_script(&[id; 32]),
            b"junk",
        )
    };
    let mut chain = ChainBuilder::new();
    chain.genesis(t(0), (0..6).map(|i| plain(FUND, 0x20 + i as u8)).collect());
    chain.push(
        t(1),
        vec![tx(
            0x7101,
            vec![funding(0)],
            vec![spore(0x12), spore(0x13), plain(FUND - 2_001, 0x20)],
            vec![],
        )],
    );
    chain.push(
        t(2),
        vec![tx(
            0x7201,
            vec![
                input(tx_hash(0x7101), 0),
                input(tx_hash(0x7101), 1),
                funding(1),
            ],
            vec![
                unreadable(0x12),
                unreadable(0x13),
                plain(FUND - 2_500, 0x21),
            ],
            vec![],
        )],
    );
    for (n, txs) in then.into_iter().enumerate() {
        chain.push(t(3 + n as u64), txs);
    }
    chain.blocks
}

fn spore_cell(id: u8, owner: u8) -> (CellOutput, String) {
    typed(
        1_000,
        owner,
        create_spore_type_script(&[id; 32]),
        &create_spore_data("text/plain", b"unread", None),
    )
}

/// The sole-Spores collection's unread count.
fn sole_spores_unread(store: &CkbadgerStore) -> i64 {
    store
        .get_cluster_aggregate(&ckbadger_store::types::SOLE_SPORES_SENTINEL_COLLECTION)
        .unwrap()
        .expect("the sole-Spores aggregate")
        .unread_count
}

/// T, step 5, case 2: one transaction reads two frozen Spores again.
#[tokio::test]
async fn two_rereads_in_one_transaction() {
    let chain = two_spores_frozen_chain(vec![vec![tx(
        0x7301,
        vec![
            input(tx_hash(0x7201), 0),
            input(tx_hash(0x7201), 1),
            funding(2),
        ],
        vec![
            spore_cell(0x12, 0x61),
            spore_cell(0x13, 0x62),
            plain(FUND - 2_500, 0x22),
        ],
        vec![],
    )]]);
    let (created, _, _) = three_ways_on(NETWORK, &chain, 1)
        .await
        .unwrap_or_else(|stops| panic!("to block 1: {stops}"));
    let (frozen, _, _) = three_ways_on(NETWORK, &chain, 2)
        .await
        .unwrap_or_else(|stops| panic!("to block 2: {stops}"));
    assert_eq!(
        sole_spores_unread(&frozen.domain),
        2,
        "both frozen at block 2"
    );
    let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &chain, 3)
        .await
        .unwrap_or_else(|stops| panic!("{stops}"));
    for (path, store) in [("bulk", &bulk.domain), ("live", &per_block.domain)] {
        for id in [0x12u8, 0x13] {
            let row = store
                .get_spore(&[id; 32])
                .unwrap()
                .expect("the Spore's row");
            assert!(
                row.is_live && row.unread.is_none(),
                "{path}: 0x{id:02x}… read again: {row:?}"
            );
        }
        assert_eq!(sole_spores_unread(store), 0, "{path}: none unread");
        assert_eq!(
            item_daily_rows(store),
            item_daily_rows(&created.domain),
            "{path}: the item dailies are the creation's (each late consume debits the frozen cell's capacity, each re-read credits its new cell)"
        );
    }
    assert_three_ways_write_one_store_at("", &bulk, &per_block, &one_batch);
}

/// T, step 5, case 3: a frozen Spore whose unreadable cell a transaction
/// consumes into another unreadable cell stays as it was (nothing happens:
/// the cell is an ordinary cell); a later readable cell reads it again.
#[tokio::test]
async fn a_frozen_item_refrozen_is_unchanged_until_it_reads_again() {
    let unreadable = typed(
        UNREADABLE_SUCCESSOR_CKB,
        0x61,
        create_spore_type_script(&[0x12; 32]),
        b"junk2",
    );
    let chain = two_spores_frozen_chain(vec![
        vec![tx(
            0x7301,
            vec![input(tx_hash(0x7201), 0), funding(2)],
            vec![unreadable, plain(FUND - 1_000, 0x22)],
            vec![],
        )],
        vec![tx(
            0x7401,
            vec![input(tx_hash(0x7301), 0), funding(3)],
            vec![spore_cell(0x12, 0x61), plain(FUND - 1_000, 0x23)],
            vec![],
        )],
    ]);
    let (frozen, _, _) = three_ways_on(NETWORK, &chain, 2)
        .await
        .unwrap_or_else(|stops| panic!("to block 2: {stops}"));
    let (refrozen, per_block, one_batch) = three_ways_on(NETWORK, &chain, 3)
        .await
        .unwrap_or_else(|stops| panic!("to block 3: {stops}"));
    for (path, store) in [("bulk", &refrozen.domain), ("live", &per_block.domain)] {
        assert_eq!(
            format!("{:?}", store.get_spore(&[0x12; 32]).unwrap()),
            format!("{:?}", frozen.domain.get_spore(&[0x12; 32]).unwrap()),
            "{path}: the frozen Spore's row is as the freeze left it"
        );
        assert_eq!(sole_spores_unread(store), 2, "{path}: still two unread");
        assert_eq!(
            collection_rows_of_block(store, 3),
            Vec::new(),
            "{path}: no collection activity"
        );
    }
    assert_three_ways_write_one_store_at("block 3: ", &refrozen, &per_block, &one_batch);
    let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &chain, 4)
        .await
        .unwrap_or_else(|stops| panic!("to block 4: {stops}"));
    for (path, store) in [("bulk", &bulk.domain), ("live", &per_block.domain)] {
        let row = store
            .get_spore(&[0x12; 32])
            .unwrap()
            .expect("the Spore's row");
        assert!(
            row.is_live && row.unread.is_none(),
            "{path}: read again: {row:?}"
        );
        assert_eq!(sole_spores_unread(store), 1, "{path}: one unread");
    }
    assert_three_ways_write_one_store_at("block 4: ", &bulk, &per_block, &one_batch);
}

/// T, step 5, the case with no unreadable input: an item frozen at block 2
/// whose unreadable cell block 3 consumes with no successor (nothing
/// happens), and of which block 4 creates a readable cell from a plain cell
/// alone (a `.cell` name registered anew; a Spore of the same id, which its
/// contract would refuse, but the read is our claim). Row level, the late
/// consume applies (the mark cleared, the unread count back, the dailies
/// debited by the frozen cell's capacity); the activity records what the
/// transaction's own cells show: the new holder's arrival, the creation in
/// the collection's feed, and no entry for the frozen holder, who is not in
/// the transaction.
#[tokio::test]
async fn a_reread_with_no_unreadable_input_ends_the_frozen_holding_at_row_level() {
    use ckbadger_store::types::{AssetAction, ParticipantId};
    for item in [UnreadItem::Spore, UnreadItem::DotCell] {
        let shape = unread_shape(item);
        let t = |n: u64| T0 + n * 10 * MINUTE;
        let mut chain = ChainBuilder::new();
        chain.genesis(t(0), (0..5).map(|i| plain(FUND, 0x20 + i as u8)).collect());
        let mut created = shape.created.clone();
        created.push(plain(FUND - 1_001, 0x20));
        chain.push(
            t(1),
            vec![tx(
                0x7101,
                vec![funding(0)],
                created,
                shape.creation_witnesses.clone(),
            )],
        );
        chain.push(
            t(2),
            vec![tx(
                0x7201,
                vec![input(tx_hash(0x7101), 0), funding(1)],
                vec![unreadable_successor(item, 0x61), plain(FUND - 1_500, 0x21)],
                shape.successor_witnesses.clone(),
            )],
        );
        chain.push(
            t(3),
            vec![tx(
                0x7301,
                vec![input(tx_hash(0x7201), 0), funding(2)],
                vec![plain(FUND, 0x22)],
                vec![],
            )],
        );
        chain.push(
            t(4),
            vec![tx(
                0x7401,
                vec![funding(3)],
                vec![readable_item_cell(item, 0x62), plain(FUND - 1_001, 0x23)],
                reread_witnesses(item),
            )],
        );
        let chain = chain.blocks;
        let (created_only, _, _) = three_ways_on(NETWORK, &chain, 1)
            .await
            .unwrap_or_else(|stops| panic!("{item:?} to block 1: {stops}"));
        let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &chain, 4)
            .await
            .unwrap_or_else(|stops| panic!("{item:?}: {stops}"));
        for (path, store) in [("bulk", &bulk.domain), ("live", &per_block.domain)] {
            let what = format!("{item:?}, {path}");
            assert_eq!(
                unread_mark_of(store, item, &shape.id),
                None,
                "{what}: the mark is cleared"
            );
            assert_eq!(unread_count_of(store, item), Some(0), "{what}: none unread");
            let (live, owner) = unread_item_row(store, item, &shape.id);
            let new_owner = match item {
                UnreadItem::DotCell => vec![0x62; 20],
                _ => lock_hash_of(0x62).to_vec(),
            };
            assert!(live && owner == new_owner, "{what}: held by its new holder");
            assert_eq!(
                item_daily_rows(store),
                item_daily_rows(&created_only.domain),
                "{what}: the late consume debits the frozen cell's capacity, the new cell credits its own"
            );
            let actions: Vec<AssetAction> = collection_rows_of_block(store, 4)
                .into_iter()
                .flat_map(|(_, value)| bincode::deserialize::<Vec<AssetAction>>(&value).unwrap())
                .collect();
            assert_eq!(
                actions,
                vec![AssetAction::Mint],
                "{what}: the feed shows the creation"
            );
            let hash = tx_hash(0x7401);
            let (block, tx_index) = store.get_tx_location(&hash).unwrap().unwrap();
            let tx_actions = store
                .get_tx_actions(block, tx_index, &hash)
                .unwrap()
                .unwrap();
            let frozen_holder = match item {
                UnreadItem::DotCell => ParticipantId::LockPrefix([0x61; 20]),
                _ => ParticipantId::Lock(lock_hash_of(0x61)),
            };
            assert!(
                tx_actions
                    .participants
                    .iter()
                    .all(|p| p.id != frozen_holder),
                "{what}: the frozen holder is not in the transaction: {:?}",
                tx_actions.participants
            );
        }
        assert_three_ways_write_one_store_at(&format!("{item:?}: "), &bulk, &per_block, &one_batch);
    }
}

/// The bulk sync's record of a freeze ends where its item is read again,
/// with or without an unreadable input (store layout 15, the way back), so
/// it exists exactly while the item's row is frozen. The chain: a `.cell`
/// name frozen (block 2), its unreadable cell spent with no successor
/// (block 3), the name registered from a plain cell alone, read again with
/// NO unreadable input (block 4: the row's late consume alone), recycled
/// while readable (block 5), then registered again by a transaction that
/// spends another name's unreadable cell and re-creates it unreadable
/// (block 6). The three ways write one store, row for row, and block 6 is
/// an ordinary registration of the name by its new holder: the name is not
/// frozen there, so it has no consumed side. Red on store layout 15 before
/// this rule: the bulk sync kept the record after block 4, took it at block
/// 6 for a read back with its consumed side, and stopped there, where the
/// live path registers the name (pinned until then as
/// `a_stale_freeze_record_stops_the_bulk_sync_by_name`, which this test
/// replaces).
#[tokio::test]
async fn a_freeze_record_ends_where_its_item_is_read_again_with_no_unreadable_input() {
    use ckbadger_store::types::{
        AssetAction, IdentityExtra, IdentityStandard, ParticipantId, DOTCELL_SENTINEL_COLLECTION,
    };
    let t = |n: u64| T0 + n * 10 * MINUTE;
    let records = || witness_with_records(&[0, 0]);
    let mut chain = ChainBuilder::new();
    chain.genesis(t(0), (0..8).map(|i| plain(FUND, 0x20 + i as u8)).collect());
    // `unread` in layout 3 and `other` with a first byte the read does not
    // know (unreadable from birth).
    chain.push(
        t(1),
        vec![tx(
            0x7101,
            vec![funding(0)],
            vec![
                dotcell_in_layout("unread", 0x61, 3),
                dotcell_in_layout("other", 0x61, 0x05),
                plain(FUND - 2_001, 0x20),
            ],
            vec![records(), records(), "0x".to_string()],
        )],
    );
    // Frozen: its cell rewritten with a first byte the read does not know.
    chain.push(
        t(2),
        vec![tx(
            0x7201,
            vec![input(tx_hash(0x7101), 0), funding(1)],
            vec![
                dotcell_in_layout("unread", 0x61, 0x05),
                plain(FUND - 1_001, 0x21),
            ],
            vec![records(), "0x".to_string()],
        )],
    );
    // Its unreadable cell spent with no successor: nothing happens.
    chain.push(
        t(3),
        vec![tx(
            0x7301,
            vec![input(tx_hash(0x7201), 0), funding(2)],
            vec![plain(FUND, 0x22)],
            vec![],
        )],
    );
    // Registered in layout 3 from a plain cell alone: read again with no
    // unreadable input.
    chain.push(
        t(4),
        vec![tx(
            0x7401,
            vec![funding(3)],
            vec![
                dotcell_in_layout("unread", 0x62, 3),
                plain(FUND - 1_001, 0x23),
            ],
            vec![records(), "0x".to_string()],
        )],
    );
    // Recycled while readable.
    chain.push(
        t(5),
        vec![tx(
            0x7501,
            vec![input(tx_hash(0x7401), 0), funding(4)],
            vec![plain(FUND, 0x24)],
            vec![],
        )],
    );
    // Registered again by a transaction that spends `other`'s unreadable
    // cell, recreating it unreadable.
    chain.push(
        t(6),
        vec![tx(
            0x7601,
            vec![input(tx_hash(0x7101), 1), funding(5)],
            vec![
                dotcell_in_layout("unread", 0x63, 3),
                dotcell_in_layout("other", 0x61, 0x05),
                plain(FUND - 2_001, 0x25),
            ],
            vec![records(), records(), "0x".to_string()],
        )],
    );
    let chain = chain.blocks;
    let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &chain, 6)
        .await
        .unwrap_or_else(|stops| panic!("{stops}"));
    let id = DotCellParser::derive_id("unread");
    for (path, store) in [
        ("bulk", &bulk.domain),
        ("live (a block per batch)", &per_block.domain),
        ("live (the chain in one batch)", &one_batch.domain),
    ] {
        let row = store
            .get_identity(IdentityStandard::DotCell, &id)
            .unwrap()
            .expect("the name's row");
        assert!(
            row.is_live && row.unread.is_none(),
            "{path}: the name is held and not frozen: {row:?}"
        );
        assert!(
            matches!(&row.extra, IdentityExtra::DotCell { owner, .. } if owner.as_bytes() == [0x63; 20]),
            "{path}: held by its new holder: {row:?}"
        );
        assert_eq!(
            store
                .get_identity_collection_aggregate(&DOTCELL_SENTINEL_COLLECTION)
                .unwrap()
                .expect("the .cell aggregate")
                .unread_count,
            0,
            "{path}: no name unread"
        );
        let (protocol_actions, _) = network_lock_tx_of(store, 0x7601);
        assert_eq!(
            protocol_actions,
            vec![("dotcell".to_string(), "register".to_string())],
            "{path}: block 6 registers the name"
        );
        let feed: Vec<AssetAction> = collection_rows_of_block(store, 6)
            .into_iter()
            .flat_map(|(_, value)| bincode::deserialize::<Vec<AssetAction>>(&value).unwrap())
            .collect();
        assert_eq!(
            feed,
            vec![AssetAction::Mint],
            "{path}: the feed shows the creation"
        );
        let hash = tx_hash(0x7601);
        let (block, tx_index) = store.get_tx_location(&hash).unwrap().unwrap();
        let deltas: Vec<(ParticipantId, bool)> = store
            .get_tx_actions(block, tx_index, &hash)
            .unwrap()
            .expect("the activity row")
            .participants
            .iter()
            .flat_map(|participant| {
                participant
                    .item_deltas
                    .iter()
                    .filter(|delta| delta.item_id == id)
                    .map(|delta| (participant.id, delta.negative))
                    .collect::<Vec<_>>()
            })
            .collect();
        assert_eq!(
            deltas,
            vec![(ParticipantId::LockPrefix([0x63; 20]), false)],
            "{path}: the new holder receives the name and nobody gives it up"
        );
    }
    assert_three_ways_write_one_store_at("", &bulk, &per_block, &one_batch);
}

// ---------------------------------------------------------------------------
// The way-back rule's second condition: a frozen item beside a readable cell
// of it (store layout 15, lane "protocol drift", T, third dispatch)
// ---------------------------------------------------------------------------

/// Two live cells of one item, one frozen and one read: block 1 creates the
/// item (cell A, held by 0x61), block 2 a second readable cell of it (cell
/// B, 0x62), block 3 spends A into a cell the read refuses (the item
/// frozen), block 4 spends B, and the unreadable cell when
/// `with_unreadable`, and creates the item readable for 0x63. Only a
/// protocol's contract forbids two live cells of one id (the m-NFT token's
/// allows them: re-sync round C, round 2, R1).
fn two_live_cells_chain(item: UnreadItem, with_unreadable: bool) -> Vec<BlockResponseWithCycles> {
    let shape = unread_shape(item);
    let t = |n: u64| T0 + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    chain.genesis(t(0), (0..8).map(|i| plain(FUND, 0x20 + i as u8)).collect());
    let mut created = shape.created.clone();
    created.push(plain(FUND - 2_001, 0x20));
    chain.push(
        t(1),
        vec![tx(
            0x7101,
            vec![funding(0)],
            created,
            shape.creation_witnesses.clone(),
        )],
    );
    chain.push(
        t(2),
        vec![tx(
            0x7102,
            vec![funding(1)],
            vec![readable_item_cell(item, 0x62), plain(FUND - 1_001, 0x21)],
            reread_witnesses(item),
        )],
    );
    chain.push(
        t(3),
        vec![tx(
            0x7301,
            vec![input(tx_hash(0x7101), shape.item_index), funding(2)],
            vec![unreadable_successor(item, 0x61), plain(FUND - 1_500, 0x22)],
            shape.successor_witnesses.clone(),
        )],
    );
    let mut inputs = vec![input(tx_hash(0x7102), 0)];
    if with_unreadable {
        inputs.push(input(tx_hash(0x7301), 0));
    }
    inputs.push(funding(3));
    chain.push(
        t(4),
        vec![tx(
            0x7401,
            inputs,
            vec![readable_item_cell(item, 0x63), plain(FUND - 1_500, 0x23)],
            reread_witnesses(item),
        )],
    );
    chain.blocks
}

/// The three ways' stop lines, in their order (bulk, live a block per
/// batch, live the chain in one batch).
const THREE_WAYS: [&str; 3] = [
    "the bulk sync stopped",
    "the live path (a block per batch) stopped",
    "the live path (the chain in one batch) stopped",
];

/// The way-back rule's second condition (`protocol_cell::
/// reads_back_with_consumed_side`), both paths: a transaction that consumes
/// a readable cell of a frozen item reads no consumed side back from the
/// frozen state, whether or not it also spends the item's unreadable cell
/// ([`two_live_cells_chain`]); the readable cell's consume is its consumed
/// side. The m-NFT issuer, class and token, the `.bit Cell` and the `.bit`
/// AccountCell, whose consumes take a row already consumed as a chain shape
/// (lane S: the class and token's precedent, the others since), write one
/// store on the three ways. Spore, Cluster and `.cell` stop on all three
/// where the insert's late consume meets the frozen row the readable cell's
/// consume left not live ("already consumed": kept by lane S, see
/// `two_live_cells_of_one_item_each_spent_are_written_alike_by_both_sync_paths`).
/// Red on
/// bb19d295: where the unreadable cell was spent too, the live path read the
/// row after the consume and stopped at its missing holder ("a frozen
/// item's row has no holder"); for the m-NFT token without it, its late
/// consume took back the record of the move its grouped input had deferred
/// to it (one hourly transfer fewer than the bulk sync).
#[tokio::test]
async fn a_frozen_item_spent_beside_a_readable_cell_of_it_reads_nothing_back_on_either_path() {
    let mut failures = Vec::new();
    for item in UNREAD_ITEMS {
        for with_unreadable in [true, false] {
            let what = format!("{item:?}, its unreadable cell spent too: {with_unreadable}");
            let chain = two_live_cells_chain(item, with_unreadable);
            // Lane S lifted the second consume where only a contract its
            // Type ID can replace forbids it (the m-NFT issuer, the `.bit
            // Cell`, the `.bit` AccountCell): their rows assert the parity
            // the m-NFT class and token's always did. Spore and Cluster keep
            // the stop (data-hash binaries whose source refuses two live
            // cells of one id), `.cell` keeps it (lane S's STOP: its live
            // input view is the row's, its bulk one the cell's own).
            let expected_stops = match item {
                UnreadItem::Spore | UnreadItem::Cluster | UnreadItem::DotCell => {
                    Some(["already consumed"; 3])
                }
                UnreadItem::MnftIssuer
                | UnreadItem::MnftClass
                | UnreadItem::MnftToken
                | UnreadItem::BitCell
                | UnreadItem::DotbitAccount => None,
            };
            let outcome = std::panic::AssertUnwindSafe(async {
                three_ways_on(NETWORK, &chain, 3)
                    .await
                    .unwrap_or_else(|stops| panic!("{what}, to block 3: {stops}"));
                match (three_ways_on(NETWORK, &chain, 4).await, expected_stops) {
                    (Ok((bulk, per_block, one_batch)), None) => {
                        assert_three_ways_write_one_store_at(
                            &format!("{what}: "),
                            &bulk,
                            &per_block,
                            &one_batch,
                        );
                    }
                    (Err(stops), Some(expected)) => {
                        let lines: Vec<&str> = stops.lines().collect();
                        assert_eq!(lines.len(), 3, "{what}: each path stops:\n{stops}");
                        for ((line, way), needle) in lines.iter().zip(THREE_WAYS).zip(expected) {
                            assert!(
                                line.starts_with(way) && line.contains(needle),
                                "{what}: expected {way} … {needle}, got:\n{stops}"
                            );
                        }
                    }
                    (Ok(_), Some(_)) => panic!("{what}: no path stops"),
                    (Err(stops), None) => panic!("{what}:\n{stops}"),
                }
            });
            if let Err(panic) = futures::FutureExt::catch_unwind(outcome).await {
                let message = panic
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default();
                failures.push(message);
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// Block 1 creates the item (0x61), block 2 spends its cell into a cell the
/// read refuses (the item frozen), block 3 spends that cell and creates two
/// readable cells of the item (0x62, 0x63).
fn frozen_item_created_twice_chain(item: UnreadItem) -> Vec<BlockResponseWithCycles> {
    let shape = unread_shape(item);
    let t = |n: u64| T0 + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    chain.genesis(t(0), (0..8).map(|i| plain(FUND, 0x20 + i as u8)).collect());
    let mut created = shape.created.clone();
    created.push(plain(FUND - 2_001, 0x20));
    chain.push(
        t(1),
        vec![tx(
            0x7101,
            vec![funding(0)],
            created,
            shape.creation_witnesses.clone(),
        )],
    );
    chain.push(
        t(2),
        vec![tx(
            0x7201,
            vec![input(tx_hash(0x7101), shape.item_index), funding(1)],
            vec![unreadable_successor(item, 0x61), plain(FUND - 1_500, 0x21)],
            shape.successor_witnesses.clone(),
        )],
    );
    let witnesses = match item {
        UnreadItem::DotCell => vec![
            witness_with_records(&[0, 0]),
            witness_with_records(&[0, 0]),
            "0x".to_string(),
        ],
        _ => vec!["0x".to_string(); 3],
    };
    chain.push(
        t(3),
        vec![tx(
            0x7301,
            vec![input(tx_hash(0x7201), 0), funding(2)],
            vec![
                readable_item_cell(item, 0x62),
                readable_item_cell(item, 0x63),
                plain(FUND - 2_500, 0x22),
            ],
            witnesses,
        )],
    );
    chain.blocks
}

/// One re-read of an item a transaction, on both paths: a transaction that
/// spends a frozen item's unreadable cell and creates two readable cells of
/// it ([`frozen_item_created_twice_chain`]) reads the frozen state back
/// once. Spore and m-NFT token: the three ways write one store, and the
/// frozen holder gives the item up once. `.cell`: every path stops where the
/// classifier finds the name created twice (Lane S's family), pinned. Red on
/// bb19d295: the live path read the frozen state back once per readable cell
/// (Spore and token: an activity row other than the bulk sync's; `.cell`: it
/// stopped at "consumed twice … (a cell and its frozen state)").
#[tokio::test]
async fn a_frozen_item_created_twice_by_one_transaction_is_read_back_once_on_both_sync_paths() {
    for item in [UnreadItem::Spore, UnreadItem::MnftToken] {
        let chain = frozen_item_created_twice_chain(item);
        let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &chain, 3)
            .await
            .unwrap_or_else(|stops| panic!("{item:?}: {stops}"));
        let id = unread_shape(item).id;
        for (path, store) in [("bulk", &bulk.domain), ("live", &per_block.domain)] {
            let hash = tx_hash(0x7301);
            let (block, tx_index) = store.get_tx_location(&hash).unwrap().unwrap();
            let departures: Vec<ckbadger_store::types::ParticipantId> = store
                .get_tx_actions(block, tx_index, &hash)
                .unwrap()
                .expect("the activity row")
                .participants
                .iter()
                .flat_map(|participant| {
                    participant
                        .item_deltas
                        .iter()
                        .filter(|delta| delta.negative && delta.item_id == id)
                        .map(|_| participant.id)
                        .collect::<Vec<_>>()
                })
                .collect();
            assert_eq!(
                departures,
                vec![ckbadger_store::types::ParticipantId::Lock(lock_hash_of(
                    0x61
                ))],
                "{item:?}, {path}: the frozen holder gives the item up once"
            );
        }
        assert_three_ways_write_one_store_at(&format!("{item:?}: "), &bulk, &per_block, &one_batch);
    }
    let stops = match three_ways_on(
        NETWORK,
        &frozen_item_created_twice_chain(UnreadItem::DotCell),
        3,
    )
    .await
    {
        Ok(_) => panic!(".cell: no path stops"),
        Err(stops) => stops,
    };
    let lines: Vec<&str> = stops.lines().collect();
    assert_eq!(lines.len(), 3, ".cell: each path stops:\n{stops}");
    for (line, way) in lines.iter().zip(THREE_WAYS) {
        assert!(
            line.starts_with(way) && line.contains("created twice"),
            ".cell: expected {way} … created twice, got:\n{stops}"
        );
    }
}

// ---------------------------------------------------------------------------
// Two live cells of one item, each spent (store layout 15, lane "protocol
// drift", S, the "same id consumed a second time" family)
// ---------------------------------------------------------------------------

/// The item protocols whose consume met a row already consumed: the eight
/// of [`UnreadItem`] and did:ckb (which never freezes, but whose second
/// consume stopped as theirs did).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SecondSpendItem {
    Item(UnreadItem),
    DidCkb,
}

const SECOND_SPEND_ITEMS: [SecondSpendItem; 9] = [
    SecondSpendItem::Item(UnreadItem::Spore),
    SecondSpendItem::Item(UnreadItem::Cluster),
    SecondSpendItem::Item(UnreadItem::MnftIssuer),
    SecondSpendItem::Item(UnreadItem::MnftClass),
    SecondSpendItem::Item(UnreadItem::MnftToken),
    SecondSpendItem::Item(UnreadItem::BitCell),
    SecondSpendItem::Item(UnreadItem::DotbitAccount),
    SecondSpendItem::Item(UnreadItem::DotCell),
    SecondSpendItem::DidCkb,
];

/// Block 1 creates the item (cell A, held by 0x61; an m-NFT token's class
/// cell beside it), block 2 a second readable cell of it (cell B, 0x62),
/// block 3 spends A and creates nothing under the item's type script, block
/// 4 spends B and, when `recreate`, creates the item again for 0x63. Only a
/// protocol's contract forbids two live cells of one id.
fn two_live_cells_spent_chain(
    item: SecondSpendItem,
    recreate: bool,
) -> Vec<BlockResponseWithCycles> {
    let no_witness = || vec!["0x".to_string(); 2];
    let (created, item_index, creation_witnesses, cell, witnesses) = match item {
        SecondSpendItem::Item(item) => {
            let shape = unread_shape(item);
            (
                shape.created.clone(),
                shape.item_index,
                shape.creation_witnesses.clone(),
                Box::new(move |owner: u8| readable_item_cell(item, owner))
                    as Box<dyn Fn(u8) -> (CellOutput, String)>,
                reread_witnesses(item),
            )
        }
        SecondSpendItem::DidCkb => (
            vec![typed(500, 0x61, did_type(0x31), b"did")],
            0,
            no_witness(),
            Box::new(|owner: u8| typed(500, owner, did_type(0x31), b"did"))
                as Box<dyn Fn(u8) -> (CellOutput, String)>,
            no_witness(),
        ),
    };
    let t = |n: u64| T0 + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    chain.genesis(t(0), (0..8).map(|i| plain(FUND, 0x20 + i as u8)).collect());
    let mut first = created;
    first.push(plain(FUND - 2_001, 0x20));
    chain.push(
        t(1),
        vec![tx(0x7101, vec![funding(0)], first, creation_witnesses)],
    );
    chain.push(
        t(2),
        vec![tx(
            0x7102,
            vec![funding(1)],
            vec![cell(0x62), plain(FUND - 1_001, 0x21)],
            witnesses.clone(),
        )],
    );
    chain.push(
        t(3),
        vec![tx(
            0x7301,
            vec![input(tx_hash(0x7101), item_index), funding(2)],
            vec![plain(FUND, 0x22)],
            no_witness(),
        )],
    );
    let outputs = if recreate {
        vec![cell(0x63), plain(FUND - 1_500, 0x23)]
    } else {
        vec![plain(FUND, 0x23)]
    };
    chain.push(
        t(4),
        vec![tx(
            0x7401,
            vec![input(tx_hash(0x7102), 0), funding(3)],
            outputs,
            if recreate { witnesses } else { no_witness() },
        )],
    );
    chain.blocks
}

/// The second consume of one id is no stop where only a contract replaced
/// by its Type ID forbade it (round C's rule 5, the protocol-drift plan's
/// section 0 rule 3): two live cells of an m-NFT issuer, a `.bit Cell`, a
/// `.bit` AccountCell or a did:ckb item, each spent, write one store on the
/// three ways, as the m-NFT class and token already did (their precedent,
/// `db/writer/mnft.rs`: the id keeps one row, and consuming it while it is
/// not live changes nothing of the row or of what the row's state counts;
/// what the spent cell is stays by the cell). Spore and Cluster keep their
/// stop: their binaries are referenced by data hash and cannot change, and
/// their source refuses the shape (one cell a group a side, an id the Type
/// ID of its creation), so only a store contradicting itself reaches it.
/// `.cell` keeps its stop (a STOP of lane S: its live input view is the
/// row's state, its bulk input view the cell's own, so two live cells of
/// one name part the paths before any second consume). Red on 35757668:
/// every path stopped at "already consumed" for the issuer, `.bit Cell`,
/// `.bit` AccountCell and did:ckb.
#[tokio::test]
async fn two_live_cells_of_one_item_each_spent_are_written_alike_by_both_sync_paths() {
    let mut failures = Vec::new();
    for item in SECOND_SPEND_ITEMS {
        let what = format!("{item:?}");
        let chain = two_live_cells_spent_chain(item, false);
        let expected_stops = match item {
            SecondSpendItem::Item(
                UnreadItem::Spore | UnreadItem::Cluster | UnreadItem::DotCell,
            ) => Some(["already consumed"; 3]),
            _ => None,
        };
        let outcome = std::panic::AssertUnwindSafe(async {
            three_ways_on(NETWORK, &chain, 3)
                .await
                .unwrap_or_else(|stops| panic!("{what}, to block 3: {stops}"));
            match (three_ways_on(NETWORK, &chain, 4).await, expected_stops) {
                (Ok((bulk, per_block, one_batch)), None) => {
                    assert_three_ways_write_one_store_at(
                        &format!("{what}: "),
                        &bulk,
                        &per_block,
                        &one_batch,
                    );
                }
                (Err(stops), Some(expected)) => {
                    let lines: Vec<&str> = stops.lines().collect();
                    assert_eq!(lines.len(), 3, "{what}: each path stops:\n{stops}");
                    for ((line, way), needle) in lines.iter().zip(THREE_WAYS).zip(expected) {
                        assert!(
                            line.starts_with(way) && line.contains(needle),
                            "{what}: expected {way} … {needle}, got:\n{stops}"
                        );
                    }
                }
                (Ok(_), Some(_)) => panic!("{what}: no path stops"),
                (Err(stops), None) => panic!("{what}:\n{stops}"),
            }
        });
        if let Err(panic) = futures::FutureExt::catch_unwind(outcome).await {
            let message = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            failures.push(message);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// The block that spends the second live cell of an item rolls back byte for
/// byte (the protocols whose second consume is no stop): rolled back to the
/// first spend, the store equals one that synced only to it; replayed, the
/// store before (a block per batch, and blocks 1 to 4 in one batch).
#[tokio::test]
async fn the_block_that_spends_an_items_second_live_cell_rolls_back_byte_equal() {
    for item in [
        SecondSpendItem::Item(UnreadItem::MnftIssuer),
        SecondSpendItem::Item(UnreadItem::MnftClass),
        SecondSpendItem::Item(UnreadItem::MnftToken),
        SecondSpendItem::Item(UnreadItem::BitCell),
        SecondSpendItem::Item(UnreadItem::DotbitAccount),
        SecondSpendItem::DidCkb,
    ] {
        let chain = two_live_cells_spent_chain(item, false);
        let tip = chain.len() - 1;
        assert_rollback_properties(&chain, &single_block_plan(chain.len()), tip, &[2, 3]).await;
        assert_rollback_properties(&chain, &[0..=0, 1..=tip], tip, &[2, 3]).await;
    }
}

// ---------------------------------------------------------------------------
// A Spore and a Cluster of one id (store layout 15, lane "protocol drift", S,
// family 2)
// ---------------------------------------------------------------------------

/// Block 1 creates a Cluster (or, when `spore_first`, a Spore) under the id
/// `0x11…11`; block 2 creates the other standard's cell under the same id.
fn spore_and_cluster_of_one_id_chain(spore_first: bool) -> Vec<BlockResponseWithCycles> {
    let id = [0x11u8; 32];
    let spore = typed(
        1_000,
        0x61,
        create_spore_type_script(&id),
        &create_spore_data("text/plain", b"one id", None),
    );
    let cluster = typed(
        1_000,
        0x62,
        create_cluster_type_script(&id),
        &create_cluster_data("One id", "{}"),
    );
    let (first, second) = if spore_first {
        (spore, cluster)
    } else {
        (cluster, spore)
    };
    let t = |n: u64| T0 + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    chain.genesis(t(0), (0..4).map(|i| plain(FUND, 0x20 + i as u8)).collect());
    for (n, cell) in [first, second].into_iter().enumerate() {
        let n = n as u64 + 1;
        chain.push(
            t(n),
            vec![tx(
                0x7001 + 0x100 * n as u16,
                vec![funding(n as u32 - 1)],
                vec![cell, plain(FUND - 1_001, 0x20 + n as u8)],
                vec!["0x".to_string(); 2],
            )],
        );
    }
    chain.blocks
}

/// A Spore id that is a Cluster id, and the reverse, stops every sync path
/// alike, naming the id and both standards: the Spore and Cluster binaries
/// are referenced by a data hash and each id is the Type ID of its own
/// creation (round C's rule 5 establishes the shape impossible), so only a
/// store contradicting itself reaches it. Red on 35757668: a Spore over a
/// Cluster's row stopped the bulk sync alone ("spore id collides with cluster
/// entry"; the live path wrote the Spore over the Cluster); a Cluster over a
/// Spore's row stopped no path.
#[tokio::test]
async fn a_spore_and_a_cluster_of_one_id_stop_every_sync_path_alike() {
    for spore_first in [false, true] {
        let what = if spore_first {
            "a Cluster over a Spore's row"
        } else {
            "a Spore over a Cluster's row"
        };
        let chain = spore_and_cluster_of_one_id_chain(spore_first);
        three_ways_on(NETWORK, &chain, 1)
            .await
            .unwrap_or_else(|stops| panic!("{what}, to block 1: {stops}"));
        let stops = match three_ways_on(NETWORK, &chain, 2).await {
            Ok(_) => panic!("{what}: no path stops"),
            Err(stops) => stops,
        };
        let lines: Vec<&str> = stops.lines().collect();
        assert_eq!(lines.len(), 3, "{what}: each path stops:\n{stops}");
        let needle = if spore_first {
            "a SporeCluster cell is created under id 0x1111111111111111111111111111111111111111111111111111111111111111 whose row is a Spore's"
        } else {
            "a Spore cell is created under id 0x1111111111111111111111111111111111111111111111111111111111111111 whose row is a SporeCluster's"
        };
        for (line, way) in lines.iter().zip(THREE_WAYS) {
            assert!(
                line.starts_with(way) && line.contains(needle),
                "{what}: expected {way} … {needle}, got:\n{stops}"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// `.cell`: an expiry that goes down (store layout 15, lane "protocol drift",
// S, family 4)
// ---------------------------------------------------------------------------

/// The `.cell` name `unread` (owner 0x61) registered at block 1 with the
/// expiry [`dotcell_name_under`] writes, and edited at block 2 into the same
/// name, owner and records with the expiry `to`.
fn dotcell_expiry_change_chain(to: u64) -> Vec<BlockResponseWithCycles> {
    let t = |n: u64| T0 + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    chain.genesis(t(0), (0..4).map(|i| plain(FUND, 0x20 + i as u8)).collect());
    let records = || vec![witness_with_records(&[0, 0]), "0x".to_string()];
    let (cell, data_hex) =
        dotcell_name_under(DOTCELL_NAMESPACE_MAINNET, 1_000, "unread", [0x61; 20]);
    chain.push(
        t(1),
        vec![tx(
            0x7101,
            vec![funding(0)],
            vec![(cell.clone(), data_hex.clone()), plain(FUND - 1_001, 0x20)],
            records(),
        )],
    );
    let mut bytes = hex::decode(data_hex.trim_start_matches("0x")).unwrap();
    bytes[53..58].copy_from_slice(&to.to_le_bytes()[..5]);
    chain.push(
        t(2),
        vec![tx(
            0x7201,
            vec![input(tx_hash(0x7101), 0), funding(1)],
            vec![(cell, data(&bytes)), plain(FUND - 1, 0x21)],
            records(),
        )],
    );
    chain.blocks
}

/// A `.cell` name whose expiry goes down while its owner stays is no stop
/// (the Cells account type is referenced by a Type ID whose binary is
/// replaced; its builds' rule that an expiry only grows is no invariant of
/// ours): both sync paths record one `dotcell:expiry_decrease` that says
/// the expiry changed, from what to what, and nothing else (no party gains or
/// loses the name, the collection row an Update), and write one store on the
/// three ways; a rollback of the block is byte-equal. Red on 35757668: every
/// path stopped at "dotcell expiry decreased".
#[tokio::test]
async fn a_dotcell_expiry_that_goes_down_is_recorded_as_what_changed_on_both_sync_paths() {
    use ckbadger_store::types::AssetAction;
    let chain = dotcell_expiry_change_chain(4_000_000_000);
    let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &chain, 2)
        .await
        .unwrap_or_else(|stops| panic!("{stops}"));
    for (path, store) in [("bulk", &bulk.domain), ("live", &per_block.domain)] {
        let hash = tx_hash(0x7201);
        let (block, tx_index) = store.get_tx_location(&hash).unwrap().unwrap();
        let row = store
            .get_tx_actions(block, tx_index, &hash)
            .unwrap()
            .expect("the activity row");
        let actions: Vec<(String, String)> = row
            .protocol_actions
            .iter()
            .map(|action| (action.protocol.clone(), action.action.clone()))
            .collect();
        assert_eq!(
            actions,
            vec![("dotcell".to_string(), "expiry_decrease".to_string())],
            "{path}"
        );
        let metadata = row.protocol_actions[0].metadata_value().unwrap();
        assert_eq!(metadata["changes"], serde_json::json!(["expiry"]), "{path}");
        assert_eq!(
            metadata["expiryFrom"],
            serde_json::json!(4_102_444_800u64),
            "{path}"
        );
        assert_eq!(
            metadata["expiryTo"],
            serde_json::json!(4_000_000_000u64),
            "{path}"
        );
        assert!(
            row.participants
                .iter()
                .all(|participant| participant.item_deltas.is_empty()),
            "{path}: nobody gains or loses the name: {:?}",
            row.participants
        );
        // The registration's row (a Mint) and the edit's (an Update).
        let actions = collection_actions(store);
        assert!(
            actions.len() == 2
                && actions.contains(&AssetAction::Mint)
                && actions.contains(&AssetAction::Update),
            "{path}: {actions:?}"
        );
    }
    assert_three_ways_write_one_store_at("", &bulk, &per_block, &one_batch);
    let tip = chain.len() - 1;
    assert_rollback_properties(&chain, &single_block_plan(chain.len()), tip, &[1]).await;
    assert_rollback_properties(&chain, &[0..=0, 1..=tip], tip, &[1]).await;
}

// ---------------------------------------------------------------------------
// Who gives a frozen item up when a second live cell of it stays (store
// layout 15, lane "protocol drift", S; lane T's third hand-back, "Found, not
// fixed", 1)
// ---------------------------------------------------------------------------

/// [`two_live_cells_chain`] whose block 4 spends only the item's unreadable
/// cell (cell B, 0x62's, stays live) and creates the item readable for 0x63.
fn frozen_item_beside_its_live_second_cell_chain(item: UnreadItem) -> Vec<BlockResponseWithCycles> {
    let mut chain = two_live_cells_chain(item, true);
    chain.truncate(4);
    let t = |n: u64| T0 + n * 10 * MINUTE;
    let mut builder = ChainBuilder::new();
    builder.blocks = chain;
    builder.push(
        t(4),
        vec![tx(
            0x7401,
            vec![input(tx_hash(0x7301), 0), funding(3)],
            vec![readable_item_cell(item, 0x63), plain(FUND - 1_500, 0x23)],
            reread_witnesses(item),
        )],
    );
    builder.blocks
}

/// The parties of transaction `tag` that gave the item `id` up.
fn departures_of_tx(
    store: &CkbadgerStore,
    tag: u16,
    id: &[u8],
) -> Vec<ckbadger_store::types::ParticipantId> {
    let hash = tx_hash(tag);
    let (block, tx_index) = store.get_tx_location(&hash).unwrap().unwrap();
    store
        .get_tx_actions(block, tx_index, &hash)
        .unwrap()
        .expect("the activity row")
        .participants
        .iter()
        .flat_map(|participant| {
            participant
                .item_deltas
                .iter()
                .filter(|delta| delta.negative && delta.item_id == id)
                .map(|_| participant.id)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The holder who gives a frozen item up at its re-read is the holder of
/// the cell that was frozen, as its unread mark keeps it, on both paths
/// (the lead's choice, lane T's option (a): every fact about the frozen item
/// comes from its frozen state): two live cells A (0x61) and B (0x62) of one
/// item, A frozen at block 3, then a transaction that spends only the
/// unreadable cell and creates the item for 0x63. 0x61 gives it up and the
/// three ways write one store, for every item protocol whose holder is its
/// cell's lock. `.cell` is pinned where it parts the paths (lane S's STOP: a
/// name's holder is in its data, and the live path's frozen name is the
/// row's, the bulk sync's the frozen cell's): the bulk sync names 0x61's
/// prefix, the live path 0x62's. Red on 35757668 (lane T's probe
/// `t3-probe3.rs`): the live path named the row's owner (B's holder, 0x62)
/// for Spore, Cluster, the m-NFT token, the `.bit Cell` and the `.bit`
/// AccountCell.
#[tokio::test]
async fn a_frozen_item_read_back_beside_its_live_second_cell_is_given_up_by_the_frozen_cells_holder(
) {
    use ckbadger_store::types::ParticipantId;
    let mut failures = Vec::new();
    for item in UNREAD_ITEMS {
        let chain = frozen_item_beside_its_live_second_cell_chain(item);
        let id = unread_shape(item).id;
        let outcome = std::panic::AssertUnwindSafe(async {
            let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &chain, 4)
                .await
                .unwrap_or_else(|stops| panic!("{item:?}: {stops}"));
            if item == UnreadItem::DotCell {
                assert_eq!(
                    departures_of_tx(&bulk.domain, 0x7401, &id),
                    vec![ParticipantId::LockPrefix([0x61; 20])],
                    "{item:?}, bulk"
                );
                assert_eq!(
                    departures_of_tx(&per_block.domain, 0x7401, &id),
                    vec![ParticipantId::LockPrefix([0x62; 20])],
                    "{item:?}, live"
                );
                return;
            }
            // The m-NFT issuer and class have no item deltas.
            let expected = match item {
                UnreadItem::MnftIssuer | UnreadItem::MnftClass => Vec::new(),
                _ => vec![ParticipantId::Lock(lock_hash_of(0x61))],
            };
            for (path, store) in [("bulk", &bulk.domain), ("live", &per_block.domain)] {
                assert_eq!(
                    departures_of_tx(store, 0x7401, &id),
                    expected,
                    "{item:?}, {path}: the frozen cell's holder gives the item up"
                );
            }
            assert_three_ways_write_one_store_at(
                &format!("{item:?}: "),
                &bulk,
                &per_block,
                &one_batch,
            );
        });
        if let Err(panic) = futures::FutureExt::catch_unwind(outcome).await {
            let message = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            failures.push(message);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

// ---------------------------------------------------------------------------
// An item frozen a second time while frozen (store layout 15, lane
// "protocol drift", S; lane T's third hand-back, "Also look")
// ---------------------------------------------------------------------------

/// Two live cells A (0x61) and B (0x62) of one item: block 3 spends A into a
/// cell the read refuses (the item frozen), block 4 spends B into another
/// (frozen again), block 5 spends the first unreadable cell and creates the
/// item readable for 0x63 (read again).
fn frozen_twice_chain(item: UnreadItem) -> Vec<BlockResponseWithCycles> {
    let mut chain = two_live_cells_chain(item, true);
    chain.truncate(4);
    let t = |n: u64| T0 + n * 10 * MINUTE;
    let mut builder = ChainBuilder::new();
    builder.blocks = chain;
    builder.push(
        t(4),
        vec![tx(
            0x7401,
            vec![input(tx_hash(0x7102), 0), funding(3)],
            vec![unreadable_successor(item, 0x62), plain(FUND - 1_500, 0x23)],
            unread_shape(item).successor_witnesses,
        )],
    );
    builder.push(
        t(5),
        vec![tx(
            0x7501,
            vec![input(tx_hash(0x7301), 0), funding(4)],
            vec![readable_item_cell(item, 0x63), plain(FUND - 1_500, 0x24)],
            reread_witnesses(item),
        )],
    );
    builder.blocks
}

/// An item frozen again while frozen (a second live cell of it spent into a
/// cell the read refuses) is one unread item: its collection's
/// `unread_count` counts it once (it equals the number of its rows that carry
/// the mark), its mark stays the first freeze's (block, position, holder) and
/// takes the second frozen cell's capacities beside the first's, so that the
/// late consume of its re-read debits both frozen cells from its day (a
/// freeze defers its cell's debit to the re-read) and none stays; read
/// again, the count is back to zero. Both paths, one store on the three ways,
/// a rollback of each block byte-equal. Red on 35757668: the second freeze
/// counted the item again on both paths (`unread_count` 2, then 1 with no
/// item frozen) and the mark kept the second cell's capacities alone.
#[tokio::test]
async fn an_item_frozen_again_while_frozen_is_one_unread_item_on_both_sync_paths() {
    let mut failures = Vec::new();
    for item in [
        UnreadItem::Spore,
        UnreadItem::MnftToken,
        UnreadItem::BitCell,
        UnreadItem::DotbitAccount,
    ] {
        let chain = frozen_twice_chain(item);
        let id = unread_shape(item).id;
        let outcome = std::panic::AssertUnwindSafe(async {
            let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &chain, 4)
                .await
                .unwrap_or_else(|stops| panic!("{item:?}, to block 4: {stops}"));
            let cell_capacity = readable_item_cell(item, 0x61).0.capacity.clone();
            let cell_capacity =
                u64::from_str_radix(cell_capacity.trim_start_matches("0x"), 16).unwrap();
            for (path, store) in [("bulk", &bulk.domain), ("live", &per_block.domain)] {
                assert_eq!(
                    unread_count_of(store, item),
                    Some(1),
                    "{item:?}, {path}: one frozen item, counted once"
                );
                let mark = unread_mark_of(store, item, &id).expect("the item is frozen");
                assert_eq!(
                    (mark.block_number, mark.tx_index, mark.capacity),
                    (3, 1, 2 * cell_capacity),
                    "{item:?}, {path}: the first freeze's mark, with both frozen cells' capacity"
                );
            }
            assert_three_ways_write_one_store_at(
                &format!("{item:?}, block 4: "),
                &bulk,
                &per_block,
                &one_batch,
            );
            let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &chain, 5)
                .await
                .unwrap_or_else(|stops| panic!("{item:?}, to block 5: {stops}"));
            for (path, store) in [("bulk", &bulk.domain), ("live", &per_block.domain)] {
                assert_eq!(
                    unread_count_of(store, item),
                    Some(0),
                    "{item:?}, {path}: read again, nothing is frozen"
                );
            }
            assert_three_ways_write_one_store_at(
                &format!("{item:?}, block 5: "),
                &bulk,
                &per_block,
                &one_batch,
            );
            let tip = chain.len() - 1;
            assert_rollback_properties(&chain, &single_block_plan(chain.len()), tip, &[2, 3, 4])
                .await;
            assert_rollback_properties(&chain, &[0..=0, 1..=tip], tip, &[2, 3, 4]).await;
        });
        if let Err(panic) = futures::FutureExt::catch_unwind(outcome).await {
            let message = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            failures.push(message);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

// ---------------------------------------------------------------------------
// `.cell` data layouts 3 and 4, mixed (store layout 15, lane "protocol
// drift", V)
// ---------------------------------------------------------------------------

/// A records payload with no record (`00 00`) and one with one record
/// (`k` = `v`, ttl 300): two records hashes a name can move between.
const NO_RECORDS: &[u8] = &[0, 0];
const ONE_RECORD: &[u8] = &[
    0x01, 0x00, 0x01, b'k', 0x00, 0x01, 0x00, b'v', 0x2c, 0x01, 0x00, 0x00,
];

/// A `.cell` name cell under the mainnet namespace whose data is laid out by
/// `first_byte`: the records hash of `records`, `next`, the expiry, `owner`
/// and `manager` at the width the caller gives (20 bytes for layout 3, 32 for
/// layout 4) and the label. The read decides by the first byte alone.
#[allow(clippy::too_many_arguments)]
fn dotcell_name_cell(
    first_byte: u8,
    label: &str,
    owner: &[u8],
    manager: &[u8],
    expiry: u64,
    next: [u8; 20],
    records: &[u8],
) -> (CellOutput, String) {
    let mut bytes = vec![first_byte];
    bytes.extend_from_slice(&DotCellParser::records_hash(records));
    bytes.extend_from_slice(&next);
    bytes.extend_from_slice(&expiry.to_le_bytes()[..5]);
    bytes.extend_from_slice(owner);
    bytes.extend_from_slice(manager);
    bytes.extend_from_slice(label.as_bytes());
    let (cell, _) = dotcell_name_under(DOTCELL_NAMESPACE_MAINNET, 500, label, [0; 20]);
    (cell, data(&bytes))
}

/// A Sale Lock (mainnet) cell offering a name: args `seller ‖ price u64 LE`;
/// its script hash is what the listed name's owner field holds.
fn dotcell_sale_cell(seller: [u8; 32], price: u64) -> ((CellOutput, String), [u8; 32]) {
    let mut args = seller.to_vec();
    args.extend_from_slice(&price.to_le_bytes());
    let lock = Script {
        code_hash: DOTCELL_SALE_LOCK_MAINNET.to_string(),
        hash_type: "type".to_string(),
        args: format!("0x{}", hex::encode(&args)),
    };
    let hash = ckbadger_common::script_hash(
        &hex::decode(DOTCELL_SALE_LOCK_MAINNET.trim_start_matches("0x")).unwrap(),
        1,
        &args,
    );
    ((output(200, lock, None), "0x".to_string()), hash)
}

/// The witnesses of a transaction whose outputs at `named` are name cells
/// carrying `records` (each at its own index), "0x" elsewhere.
fn name_witnesses(outputs: usize, named: &[(usize, &[u8])]) -> Vec<String> {
    (0..outputs)
        .map(|index| {
            named
                .iter()
                .find(|(at, _)| *at == index)
                .map(|(_, records)| witness_with_records(records))
                .unwrap_or_else(|| "0x".to_string())
        })
        .collect()
}

/// What each transaction of [`mixed_layout_chain`] is, as the classifier
/// must read it: its `dotcell` actions with their changes, in order.
type ExpectedDotcell = (u16, Vec<(&'static str, Vec<&'static str>)>);

/// Every first byte the read knows (0x03, 0x04, 0x83, 0x84) on each side of
/// every action the testnet chain showed under them (`V4-FACTS.md` section
/// 3: register, a relinked predecessor keeping or losing the first byte's
/// high bit, renew, edit_records by the owner and by the manager alone,
/// edit_manager, transfer, list, cancel, buy, a layout 3 → 4 rewrite by the
/// owner), plus what it did not show and the read decides by its structure
/// (a rewrite of the first byte alone, a recycle and a takeover under layout
/// 4). Owners: A (0x61), B (0x62), C (0x63, never a cell holder), D (0x64),
/// E (0x65), F (0x66); a name names each by its first 20 bytes under layout
/// 3 and whole under layout 4.
fn mixed_layout_chain() -> (Vec<BlockResponseWithCycles>, Vec<ExpectedDotcell>) {
    let t = |n: u64| T0 + n * 10 * MINUTE;
    let [a, b, c, d, e, f] = [0x61u8, 0x62, 0x63, 0x64, 0x65, 0x66].map(lock_hash_of);
    let zero = [0u8; 20];
    let id = |label: &str| DotCellParser::derive_id(label);
    const YEAR: u64 = 31_536_000;
    let expiry = 4_102_444_800u64;
    // Lapsed (its expiry plus the 30-day grace before the chain's time).
    let lapsed_expiry = T0 / 1000 - 40 * 86_400;
    let mut chain = ChainBuilder::new();
    chain.genesis(t(0), (0..24).map(|i| plain(FUND, 0x20 + i as u8)).collect());
    let mut expected: Vec<ExpectedDotcell> = Vec::new();
    let change = |n: u32| plain(FUND - 1_000, 0x20 + n as u8);

    // 1: `alpha` registered in layout 3 (A's prefix); `lapsed` registered in
    // layout 4 (A whole), its expiry long past.
    let alpha3 = dotcell_name_cell(0x03, "alpha", &a[..20], &a[..20], expiry, zero, NO_RECORDS);
    let lapsed = dotcell_name_cell(0x04, "lapsed", &a, &a, lapsed_expiry, zero, NO_RECORDS);
    chain.push(
        t(1),
        vec![
            tx(
                0x8101,
                vec![funding(0)],
                vec![alpha3, change(0)],
                name_witnesses(2, &[(0, NO_RECORDS)]),
            ),
            tx(
                0x8102,
                vec![funding(1)],
                vec![lapsed, change(1)],
                name_witnesses(2, &[(0, NO_RECORDS)]),
            ),
        ],
    );
    expected.push((0x8101, vec![("register", vec!["created"])]));
    expected.push((0x8102, vec![("register", vec!["created"])]));

    // 2: `beta` registered in layout 4 (B whole), relinking `alpha` (layout 3
    // both sides): a register naming its ring link.
    let alpha3_next = dotcell_name_cell(
        0x03,
        "alpha",
        &a[..20],
        &a[..20],
        expiry,
        id("beta"),
        NO_RECORDS,
    );
    let beta4 = dotcell_name_cell(0x04, "beta", &b, &b, expiry, zero, NO_RECORDS);
    chain.push(
        t(2),
        vec![tx(
            0x8201,
            vec![input(tx_hash(0x8101), 0), funding(2)],
            vec![alpha3_next, beta4, change(2)],
            name_witnesses(3, &[(0, NO_RECORDS), (1, NO_RECORDS)]),
        )],
    );
    expected.push((0x8201, vec![("register", vec!["created"])]));

    // 3: `alpha` rewritten from layout 3 into layout 4 by its owner, the
    // records changed (the incident's shape): an edit, the owner unchanged.
    let alpha4 = dotcell_name_cell(0x04, "alpha", &a, &a, expiry, id("beta"), ONE_RECORD);
    chain.push(
        t(3),
        vec![tx(
            0x8301,
            vec![input(tx_hash(0x8201), 0), funding(3)],
            vec![alpha4, plain(FUND - 1_000, 0x61)],
            name_witnesses(2, &[(0, ONE_RECORD)]),
        )],
    );
    expected.push((0x8301, vec![("edit_records", vec!["records", "layout"])]));

    // 4: `alpha` 0x04 → 0x84, the records changed again.
    let alpha84 = dotcell_name_cell(0x84, "alpha", &a, &a, expiry, id("beta"), NO_RECORDS);
    chain.push(
        t(4),
        vec![tx(
            0x8401,
            vec![input(tx_hash(0x8301), 0), funding(4)],
            vec![alpha84, change(4)],
            name_witnesses(2, &[(0, NO_RECORDS)]),
        )],
    );
    expected.push((0x8401, vec![("edit_records", vec!["records", "high_bit"])]));

    // 5: `alpha` renewed 0x84 → 0x04; `beta` renewed 0x04 → 0x04.
    let alpha4_renewed =
        dotcell_name_cell(0x04, "alpha", &a, &a, expiry + YEAR, id("beta"), NO_RECORDS);
    let beta4_renewed = dotcell_name_cell(0x04, "beta", &b, &b, expiry + YEAR, zero, NO_RECORDS);
    chain.push(
        t(5),
        vec![
            tx(
                0x8501,
                vec![input(tx_hash(0x8401), 0), funding(5)],
                vec![alpha4_renewed, change(5)],
                name_witnesses(2, &[(0, NO_RECORDS)]),
            ),
            tx(
                0x8502,
                vec![input(tx_hash(0x8201), 1), funding(6)],
                vec![beta4_renewed, change(6)],
                name_witnesses(2, &[(0, NO_RECORDS)]),
            ),
        ],
    );
    expected.push((0x8501, vec![("renew", vec!["expiry", "high_bit"])]));
    expected.push((0x8502, vec![("renew", vec!["expiry"])]));

    // 6: `beta` transferred 0x04 → 0x84 to C, who holds no cell here (a
    // layout 4 recipient named only by the name's data).
    let beta84_c = dotcell_name_cell(0x84, "beta", &c, &c, expiry + YEAR, zero, NO_RECORDS);
    chain.push(
        t(6),
        vec![tx(
            0x8601,
            vec![input(tx_hash(0x8502), 0), funding(7)],
            vec![beta84_c, change(7)],
            name_witnesses(2, &[(0, NO_RECORDS)]),
        )],
    );
    expected.push((
        0x8601,
        vec![("transfer", vec!["owner", "manager", "high_bit"])],
    ));

    // 7: `gamma` registered (D whole), relinking `beta` 0x84 → 0x04 (the
    // relinked predecessor that loses the high bit, `0x72333c5f…c7a8`).
    let beta4_next =
        dotcell_name_cell(0x04, "beta", &c, &c, expiry + YEAR, id("gamma"), NO_RECORDS);
    let gamma4 = dotcell_name_cell(0x04, "gamma", &d, &d, expiry, zero, NO_RECORDS);
    chain.push(
        t(7),
        vec![tx(
            0x8701,
            vec![input(tx_hash(0x8601), 0), funding(8)],
            vec![beta4_next, gamma4, change(8)],
            name_witnesses(3, &[(0, NO_RECORDS), (1, NO_RECORDS)]),
        )],
    );
    expected.push((0x8701, vec![("register", vec!["created"])]));

    // 8: `delta` registered in layout 3, owner E, manager F (prefixes).
    let delta3 = dotcell_name_cell(0x03, "delta", &e[..20], &f[..20], expiry, zero, NO_RECORDS);
    chain.push(
        t(8),
        vec![tx(
            0x8801,
            vec![funding(9)],
            vec![delta3, change(9)],
            name_witnesses(2, &[(0, NO_RECORDS)]),
        )],
    );
    expected.push((0x8801, vec![("register", vec!["created"])]));

    // 9: `delta`'s records edited by its manager alone, 0x03 → 0x83.
    let delta83 = dotcell_name_cell(0x83, "delta", &e[..20], &f[..20], expiry, zero, ONE_RECORD);
    chain.push(
        t(9),
        vec![tx(
            0x8901,
            vec![input(tx_hash(0x8801), 0), funding(10)],
            vec![delta83, plain(FUND - 1_000, 0x66)],
            name_witnesses(2, &[(0, ONE_RECORD)]),
        )],
    );
    expected.push((0x8901, vec![("edit_records", vec!["records", "high_bit"])]));

    // 10: `delta` renewed 0x83 → 0x03 (`v3-first-name`'s way back,
    // `0x6128f9db…9e4e`).
    let delta3_renewed = dotcell_name_cell(
        0x03,
        "delta",
        &e[..20],
        &f[..20],
        expiry + YEAR,
        zero,
        ONE_RECORD,
    );
    chain.push(
        t(10),
        vec![tx(
            0x8a01,
            vec![input(tx_hash(0x8901), 0), funding(11)],
            vec![delta3_renewed, change(11)],
            name_witnesses(2, &[(0, ONE_RECORD)]),
        )],
    );
    expected.push((0x8a01, vec![("renew", vec!["expiry", "high_bit"])]));

    // 11: `gamma` listed 0x04 → 0x84 by D: its owner and manager the Sale
    // Lock cell's whole script hash.
    let (sale1, sale1_hash) = dotcell_sale_cell(d, 70_000_000_000);
    let gamma_listed = dotcell_name_cell(
        0x84,
        "gamma",
        &sale1_hash,
        &sale1_hash,
        expiry,
        zero,
        NO_RECORDS,
    );
    chain.push(
        t(11),
        vec![tx(
            0x8b01,
            vec![input(tx_hash(0x8701), 1), funding(12)],
            vec![gamma_listed, sale1, plain(FUND - 1_200, 0x64)],
            name_witnesses(3, &[(0, NO_RECORDS)]),
        )],
    );
    expected.push((0x8b01, vec![("list", vec!["owner", "manager", "high_bit"])]));

    // 12: cancelled: back to D, 0x84 → 0x84.
    let gamma_d = dotcell_name_cell(0x84, "gamma", &d, &d, expiry, zero, NO_RECORDS);
    chain.push(
        t(12),
        vec![tx(
            0x8c01,
            vec![
                input(tx_hash(0x8b01), 0),
                input(tx_hash(0x8b01), 1),
                funding(13),
            ],
            vec![gamma_d, plain(FUND - 800, 0x64)],
            name_witnesses(2, &[(0, NO_RECORDS)]),
        )],
    );
    expected.push((0x8c01, vec![("cancel_sale", vec!["owner", "manager"])]));

    // 13: listed again; 14: bought by A.
    let (sale2, sale2_hash) = dotcell_sale_cell(d, 10_000_000_000);
    let gamma_relisted = dotcell_name_cell(
        0x84,
        "gamma",
        &sale2_hash,
        &sale2_hash,
        expiry,
        zero,
        NO_RECORDS,
    );
    chain.push(
        t(13),
        vec![tx(
            0x8d01,
            vec![input(tx_hash(0x8c01), 0), funding(14)],
            vec![gamma_relisted, sale2, change(14)],
            name_witnesses(3, &[(0, NO_RECORDS)]),
        )],
    );
    expected.push((0x8d01, vec![("list", vec!["owner", "manager"])]));
    let gamma_a = dotcell_name_cell(0x84, "gamma", &a, &a, expiry, zero, NO_RECORDS);
    chain.push(
        t(14),
        vec![tx(
            0x8e01,
            vec![
                input(tx_hash(0x8d01), 0),
                input(tx_hash(0x8d01), 1),
                funding(15),
            ],
            vec![gamma_a, plain(300, 0x64), plain(FUND - 1_000, 0x61)],
            name_witnesses(3, &[(0, NO_RECORDS)]),
        )],
    );
    expected.push((0x8e01, vec![("buy", vec!["owner", "manager"])]));

    // 15: `alpha` rewritten with only its first byte changed, 0x04 → 0x84
    // (not observed: the read records what changed and nothing else).
    let alpha84_only =
        dotcell_name_cell(0x84, "alpha", &a, &a, expiry + YEAR, id("beta"), NO_RECORDS);
    chain.push(
        t(15),
        vec![tx(
            0x8f01,
            vec![input(tx_hash(0x8501), 0), funding(16)],
            vec![alpha84_only, change(16)],
            name_witnesses(2, &[(0, NO_RECORDS)]),
        )],
    );
    expected.push((0x8f01, vec![("first_byte_change", vec!["high_bit"])]));

    // 16: `delta` listed out of layout 3 into layout 4 (0x03 → 0x84, the
    // listing `0xf184f31c…1fec`): from E's prefix to the sale's whole hash.
    let (sale3, sale3_hash) = dotcell_sale_cell(e, 10_000_000_000);
    let delta_listed = dotcell_name_cell(
        0x84,
        "delta",
        &sale3_hash,
        &sale3_hash,
        expiry + YEAR,
        zero,
        ONE_RECORD,
    );
    chain.push(
        t(16),
        vec![tx(
            0x9001,
            vec![input(tx_hash(0x8a01), 0), funding(17)],
            vec![delta_listed, sale3, plain(FUND - 1_200, 0x65)],
            name_witnesses(3, &[(0, ONE_RECORD)]),
        )],
    );
    expected.push((
        0x9001,
        vec![("list", vec!["owner", "manager", "layout", "high_bit"])],
    ));

    // 17: `gamma` recycled (layout 4; not observed): `beta`, its ring
    // predecessor, relinked past it.
    let beta4_past = dotcell_name_cell(0x04, "beta", &c, &c, expiry + YEAR, zero, NO_RECORDS);
    chain.push(
        t(17),
        vec![tx(
            0x9101,
            vec![
                input(tx_hash(0x8701), 0),
                input(tx_hash(0x8e01), 0),
                funding(18),
            ],
            vec![beta4_past, change(18)],
            name_witnesses(2, &[(0, NO_RECORDS)]),
        )],
    );
    expected.push((0x9101, vec![("recycle", vec!["removed"])]));

    // 18: `lapsed` taken over by C (layout 4; not observed).
    let lapsed_c = dotcell_name_cell(0x04, "lapsed", &c, &c, expiry, zero, NO_RECORDS);
    chain.push(
        t(18),
        vec![tx(
            0x9201,
            vec![input(tx_hash(0x8102), 0), funding(19)],
            vec![lapsed_c, change(19)],
            name_witnesses(2, &[(0, NO_RECORDS)]),
        )],
    );
    expected.push((
        0x9201,
        vec![("takeover", vec!["owner", "manager", "expiry"])],
    ));
    (chain.blocks, expected)
}

/// The `dotcell` actions of transaction `tag` and their changes.
fn dotcell_actions_of(store: &CkbadgerStore, tag: u16) -> Vec<(String, Vec<String>)> {
    let hash = tx_hash(tag);
    let (block, tx_index) = store
        .get_tx_location(&hash)
        .unwrap()
        .unwrap_or_else(|| panic!("tx 0x{tag:04x} is indexed"));
    store
        .get_tx_actions(block, tx_index, &hash)
        .unwrap()
        .expect("the activity row")
        .protocol_actions
        .iter()
        .filter(|action| action.protocol == "dotcell")
        .map(|action| {
            let changes = action.metadata_value().unwrap()["changes"]
                .as_array()
                .expect("changes")
                .iter()
                .map(|change| change.as_str().unwrap().to_string())
                .collect();
            (action.action.clone(), changes)
        })
        .collect()
}

/// Section 4 of lane V: a chain that mixes every first byte the read knows
/// and every action the testnet chain showed (and three it did not, decided
/// by the read's structure) is read alike by the bulk sync, the live path a
/// block per batch and the live path in one batch (the whole store, and each
/// transaction's actions and changes as listed), and a rollback of every
/// block is byte-equal to a store that never saw it.
#[tokio::test]
async fn a_chain_mixing_dotcell_layouts_3_and_4_is_read_alike_by_every_path_and_rolls_back() {
    let (chain, expected) = mixed_layout_chain();
    let tip = chain.len() - 1;
    let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &chain, tip)
        .await
        .unwrap_or_else(|stops| panic!("{stops}"));
    for (path, store) in [
        ("bulk", &bulk.domain),
        ("live", &per_block.domain),
        ("live, one batch", &one_batch.domain),
    ] {
        for (tag, actions) in &expected {
            let expected: Vec<(String, Vec<String>)> = actions
                .iter()
                .map(|(action, changes)| {
                    (
                        action.to_string(),
                        changes.iter().map(|c| c.to_string()).collect(),
                    )
                })
                .collect();
            assert_eq!(
                dotcell_actions_of(store, *tag),
                expected,
                "{path}: tx 0x{tag:04x}"
            );
        }
    }
    assert_three_ways_write_one_store_at("", &bulk, &per_block, &one_batch);
    let forks: Vec<usize> = (1..tip).collect();
    assert_rollback_properties(&chain, &single_block_plan(chain.len()), tip, &forks).await;
    assert_rollback_properties(&chain, &[0..=0, 1..=tip], tip, &[1, tip / 2, tip - 1]).await;
}

// ---------------------------------------------------------------------------
// An address's transaction count is its rows, for every party a transaction
// names (store layout 15, lane "protocol drift", V)
// ---------------------------------------------------------------------------

/// Every address of `owners` counts exactly the rows its transaction list
/// pages through (`addr_txs` and its prefix's `addr_txs_by_prefix`), on the
/// store of `path`.
fn assert_counts_equal_rows(what: &str, path: &str, store: &CkbadgerStore, owners: &[u8]) {
    for owner in owners {
        let lock_hash = lock_hash_of(*owner);
        let rows = store
            .list_addr_txs_recent(&lock_hash, 10_000, None)
            .unwrap()
            .len() as i64;
        assert!(rows > 0, "{what}, {path}: 0x{owner:02x} has rows");
        assert_eq!(
            store.address_tx_count(&lock_hash).unwrap(),
            rows,
            "{what}, {path}: 0x{owner:02x}'s count against the rows its list pages through"
        );
    }
}

/// An address's count equals its rows for every party a transaction names,
/// by the one counting path (`participant_rows::standalone_prefixes`), on the
/// three ways: a `.cell` recipient of layout 4 who holds no cell (C, 0x63,
/// in [`mixed_layout_chain`]: a transfer and a takeover name it whole), a
/// holder of layout 3 and 4 names named both ways (A, 0x61), a layout 3
/// prefix party (E, 0x65; F, 0x66), and lane T's frozen holder named by its
/// whole lock hash in the transaction that reads its Spore back while
/// holding no cell there (0x61 of [`item_successor_readable_chain`] whose
/// unreadable successor is 0x6a's). Red on a131c848: a party named by a whole
/// lock hash that held no cell got its `addr_txs` row and was counted by
/// neither `addr_balance.txs_count` nor `addr_prefix_stats`.
#[tokio::test]
async fn every_named_party_counts_the_rows_its_list_pages_through_on_every_path() {
    let (mixed, _) = mixed_layout_chain();
    let frozen = item_successor_readable_chain(
        UnreadItem::Spore,
        unreadable_successor(UnreadItem::Spore, 0x6a),
        0x63,
    );
    for (what, chain, owners) in [
        ("mixed .cell layouts", mixed, vec![0x61u8, 0x63, 0x65, 0x66]),
        (
            "a frozen holder read back",
            frozen,
            vec![0x61u8, 0x63, 0x6a],
        ),
    ] {
        let tip = chain.len() - 1;
        let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &chain, tip)
            .await
            .unwrap_or_else(|stops| panic!("{what}: {stops}"));
        for (path, store) in [
            ("bulk", &bulk.domain),
            ("live", &per_block.domain),
            ("live, one batch", &one_batch.domain),
        ] {
            assert_counts_equal_rows(what, path, store, &owners);
        }
    }
}

// ---------------------------------------------------------------------------
// An identity re-created by the transaction that spends its second live cell
// (lane "protocol drift", S, round 2, R7: the owner's ruling "merge to main,
// 都按照你的推荐做", the gate's recommendation, lane S's alternative (a))
// ---------------------------------------------------------------------------

/// The item action recorded on the out point `tag:0` of `item`'s id.
fn identity_action_at(
    store: &CkbadgerStore,
    item: SecondSpendItem,
    id: &[u8],
    tag: u16,
) -> ckbadger_store::types::AssetAction {
    match item {
        SecondSpendItem::Item(UnreadItem::DotbitAccount) => {
            store.get_dotbit_item_action(id, &tx_hash(tag), 0).unwrap()
        }
        SecondSpendItem::Item(UnreadItem::BitCell) => store
            .get_identity_item_action(keys::ItemById::BitCell, id, &tx_hash(tag), 0)
            .unwrap(),
        SecondSpendItem::DidCkb => store
            .get_identity_item_action(keys::ItemById::DidCkb, id, &tx_hash(tag), 0)
            .unwrap(),
        other => panic!("{other:?} records no identity action"),
    }
}

/// The actions of every collection activity row of block `block`.
fn collection_actions_of_block(
    store: &CkbadgerStore,
    block: i64,
) -> Vec<Vec<ckbadger_store::types::AssetAction>> {
    collection_rows_of_block(store, block)
        .into_iter()
        .map(|(_, value)| bincode::deserialize(&value).unwrap())
        .collect()
}

/// The identities whose consume of a row already consumed is no stop.
const RE_CREATED_IDENTITIES: [SecondSpendItem; 3] = [
    SecondSpendItem::Item(UnreadItem::BitCell),
    SecondSpendItem::Item(UnreadItem::DotbitAccount),
    SecondSpendItem::DidCkb,
];

/// An identity re-created by the transaction that spends its second live
/// cell after the first was consumed ([`two_live_cells_spent_chain`] with
/// the re-creation: 1 A, 2 B, 3 A spent, 4 B spent and the item created for
/// 0x63) is a Mint on all three ways, by the row view: a consume of a row
/// already consumed records no consumed state, so the re-creation finds the
/// row not live and no input of it (`IdentityActionState::for_output`: "a dead
/// historical entry with no matching input is a new mint"). The item's
/// action, block 4's collection row, the item's row and counts and the
/// activity are one store on the three ways, and the rollback of each block
/// is byte-equal. Red on 639d293a (as merged in main 47161f99): the bulk sync
/// and the live path stopped at "identity action missing prior owner" (the
/// consumed state recorded from a row already consumed has no owner).
#[tokio::test]
async fn an_identity_re_created_by_the_spend_of_its_second_live_cell_is_a_mint_on_both_sync_paths()
{
    use ckbadger_store::types::AssetAction;
    let mut failures = Vec::new();
    for item in RE_CREATED_IDENTITIES {
        let chain = two_live_cells_spent_chain(item, true);
        let id = match item {
            SecondSpendItem::Item(item) => unread_shape(item).id,
            SecondSpendItem::DidCkb => [0x31u8; 32].to_vec(),
        };
        let outcome = std::panic::AssertUnwindSafe(async {
            let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &chain, 4)
                .await
                .unwrap_or_else(|stops| panic!("{item:?}: {stops}"));
            for (path, store) in [
                ("bulk", &bulk.domain),
                ("live, a block a batch", &per_block.domain),
                ("live, one batch", &one_batch.domain),
            ] {
                assert_eq!(
                    identity_action_at(store, item, &id, 0x7401),
                    AssetAction::Mint,
                    "{item:?}, {path}: the re-creation's action"
                );
                assert_eq!(
                    collection_actions_of_block(store, 4),
                    vec![vec![AssetAction::Mint]],
                    "{item:?}, {path}: block 4's collection row"
                );
            }
            assert_three_ways_write_one_store_at(
                &format!("{item:?}: "),
                &bulk,
                &per_block,
                &one_batch,
            );
            let tip = chain.len() - 1;
            assert_rollback_properties(&chain, &single_block_plan(chain.len()), tip, &[2, 3]).await;
            assert_rollback_properties(&chain, &[0..=0, 1..=tip], tip, &[2, 3]).await;
        });
        if let Err(panic) = futures::FutureExt::catch_unwind(outcome).await {
            let message = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            failures.push(message);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// Lane U's chain (its third hand-back, STOP 4): a frozen identity whose
/// second live cell is spent alone, then the frozen cell spent into the item
/// (1 A for 0x61, 2 B for 0x62, 3 A spent into a cell the read refuses: frozen,
/// 4 B spent with nothing under the item's type script, 5 the unreadable cell
/// spent and the item created for 0x63). The way back reads the frozen state
/// with its consumed side (the frozen holder gives the frozen cell up), and
/// the re-creation is a Mint by the row view (B's consume left the row not
/// live; the late consume of a row already consumed records nothing): one
/// store on the three ways, the rollback of each block byte-equal. The
/// identities that freeze (`.bit Cell`, `.bit` AccountCell; did:ckb never
/// freezes). Red on 639d293a: the bulk sync stopped at block 5, "identity
/// action missing prior owner".
fn frozen_identity_second_cell_spent_alone_chain(item: UnreadItem) -> Vec<BlockResponseWithCycles> {
    let mut chain = two_live_cells_chain(item, false);
    chain.truncate(4);
    let t = |n: u64| T0 + n * 10 * MINUTE;
    let mut builder = ChainBuilder::new();
    builder.blocks = chain;
    builder.push(
        t(4),
        vec![tx(
            0x7401,
            vec![input(tx_hash(0x7102), 0), funding(3)],
            vec![plain(FUND, 0x23)],
            vec!["0x".to_string(); 2],
        )],
    );
    builder.push(
        t(5),
        vec![tx(
            0x7501,
            vec![input(tx_hash(0x7301), 0), funding(4)],
            vec![readable_item_cell(item, 0x63), plain(FUND - 1_500, 0x24)],
            reread_witnesses(item),
        )],
    );
    builder.blocks
}

#[tokio::test]
async fn a_frozen_identity_whose_second_cell_is_spent_alone_is_read_back_as_a_mint_on_both_sync_paths(
) {
    use ckbadger_store::types::AssetAction;
    let mut failures = Vec::new();
    for item in [UnreadItem::BitCell, UnreadItem::DotbitAccount] {
        let chain = frozen_identity_second_cell_spent_alone_chain(item);
        let id = unread_shape(item).id;
        let outcome = std::panic::AssertUnwindSafe(async {
            let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &chain, 5)
                .await
                .unwrap_or_else(|stops| panic!("{item:?}: {stops}"));
            for (path, store) in [
                ("bulk", &bulk.domain),
                ("live, a block a batch", &per_block.domain),
                ("live, one batch", &one_batch.domain),
            ] {
                assert_eq!(
                    identity_action_at(store, SecondSpendItem::Item(item), &id, 0x7501),
                    AssetAction::Mint,
                    "{item:?}, {path}: the re-creation's action"
                );
                assert_eq!(
                    unread_count_of(store, item),
                    Some(0),
                    "{item:?}, {path}: read again, nothing frozen"
                );
            }
            assert_three_ways_write_one_store_at(
                &format!("{item:?}: "),
                &bulk,
                &per_block,
                &one_batch,
            );
            let tip = chain.len() - 1;
            assert_rollback_properties(&chain, &single_block_plan(chain.len()), tip, &[3, 4]).await;
            assert_rollback_properties(&chain, &[0..=0, 1..=tip], tip, &[3, 4]).await;
        });
        if let Err(panic) = futures::FutureExt::catch_unwind(outcome).await {
            let message = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            failures.push(message);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

// ---------------------------------------------------------------------------
// An m-NFT token output before its class's output, in the transaction that
// creates the class (lane "protocol drift", S, round 2, R11)
// ---------------------------------------------------------------------------

/// How the token goes on after block 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TokenGoesOn {
    /// Block 2 moves it to 0x62, block 3 consumes it (nothing succeeds it).
    MovedThenConsumed,
    /// Block 2 spends it into a cell the read refuses (frozen), block 3
    /// spends that cell into the token for 0x63 (read again).
    FrozenThenReadAgain,
}

/// Block 1 creates the m-NFT class `0x15…15 ‖ 0` and its token 0 in one
/// transaction, the token at output 0 and the class at output 1 when
/// `token_first`, else the other way round; blocks 2 and 3 as `goes_on`.
fn token_and_class_in_one_transaction_chain(
    token_first: bool,
    goes_on: TokenGoesOn,
) -> Vec<BlockResponseWithCycles> {
    let shape = unread_shape(UnreadItem::MnftToken);
    let (class, token) = (shape.created[0].clone(), shape.created[1].clone());
    let token_index = u32::from(!token_first);
    let created = if token_first {
        vec![token, class]
    } else {
        vec![class, token]
    };
    let t = |n: u64| T0 + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    chain.genesis(t(0), (0..6).map(|i| plain(FUND, 0x20 + i as u8)).collect());
    let mut first = created;
    first.push(plain(FUND - 2_001, 0x20));
    chain.push(
        t(1),
        vec![tx(
            0x7101,
            vec![funding(0)],
            first,
            vec!["0x".to_string(); 3],
        )],
    );
    let no_witness = || vec!["0x".to_string(); 2];
    match goes_on {
        TokenGoesOn::MovedThenConsumed => {
            chain.push(
                t(2),
                vec![tx(
                    0x7201,
                    vec![input(tx_hash(0x7101), token_index), funding(1)],
                    vec![
                        readable_item_cell(UnreadItem::MnftToken, 0x62),
                        plain(FUND - 1_500, 0x21),
                    ],
                    no_witness(),
                )],
            );
            chain.push(
                t(3),
                vec![tx(
                    0x7301,
                    vec![input(tx_hash(0x7201), 0), funding(2)],
                    vec![plain(FUND, 0x22)],
                    no_witness(),
                )],
            );
        }
        TokenGoesOn::FrozenThenReadAgain => {
            chain.push(
                t(2),
                vec![tx(
                    0x7201,
                    vec![input(tx_hash(0x7101), token_index), funding(1)],
                    vec![
                        unreadable_successor(UnreadItem::MnftToken, 0x61),
                        plain(FUND - 1_500, 0x21),
                    ],
                    no_witness(),
                )],
            );
            chain.push(
                t(3),
                vec![tx(
                    0x7301,
                    vec![input(tx_hash(0x7201), 0), funding(2)],
                    vec![
                        readable_item_cell(UnreadItem::MnftToken, 0x63),
                        plain(FUND - 1_500, 0x22),
                    ],
                    no_witness(),
                )],
            );
        }
    }
    chain.blocks
}

/// The class's collection aggregate, as its rows hold it.
fn mnft_class_aggregate(store: &CkbadgerStore) -> String {
    format!(
        "{:?}",
        store
            .get_mnft_collection_aggregate(&unread_class_id())
            .unwrap()
    )
}

/// R11: an m-NFT token whose output comes before its class's in the
/// transaction that creates the class is counted under its class's tier,
/// as the token whose class comes first is, on both sync paths: after every
/// block the class's collection aggregate (live, tier and owner counts) is
/// the one the class-first chain writes, the three ways write one store,
/// and the rollback of each block is byte-equal; the token then moved and
/// consumed, or frozen and read again, stops nowhere. Red on 47161f99 (main):
/// see the commit message for what each path wrote.
#[tokio::test]
async fn a_token_before_its_class_in_the_class_creating_transaction_is_counted_under_its_class_on_both_sync_paths(
) {
    let mut failures = Vec::new();
    for goes_on in [
        TokenGoesOn::MovedThenConsumed,
        TokenGoesOn::FrozenThenReadAgain,
    ] {
        let outcome = std::panic::AssertUnwindSafe(async {
            let token_first = token_and_class_in_one_transaction_chain(true, goes_on);
            let class_first = token_and_class_in_one_transaction_chain(false, goes_on);
            for tip in 1..=3 {
                let what = format!("{goes_on:?}, to block {tip}");
                let (expected, _, _) = three_ways_on(NETWORK, &class_first, tip)
                    .await
                    .unwrap_or_else(|stops| panic!("{what}, class first: {stops}"));
                let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &token_first, tip)
                    .await
                    .unwrap_or_else(|stops| panic!("{what}, token first: {stops}"));
                let paths = [
                    ("bulk", &bulk.domain),
                    ("live, a block a batch", &per_block.domain),
                    ("live, one batch", &one_batch.domain),
                ];
                let got: Vec<(&str, String)> = paths
                    .iter()
                    .map(|(path, store)| (*path, mnft_class_aggregate(store)))
                    .collect();
                let want: Vec<(&str, String)> = paths
                    .iter()
                    .map(|(path, _)| (*path, mnft_class_aggregate(&expected.domain)))
                    .collect();
                assert_eq!(
                    got, want,
                    "{what}: the class's aggregate on each path, token first (left) vs class first"
                );
                assert_three_ways_write_one_store_at(
                    &format!("{what}: "),
                    &bulk,
                    &per_block,
                    &one_batch,
                );
            }
            let tip = token_first.len() - 1;
            assert_rollback_properties(
                &token_first,
                &single_block_plan(token_first.len()),
                tip,
                &[1, 2],
            )
            .await;
            assert_rollback_properties(&token_first, &[0..=0, 1..=tip], tip, &[1, 2]).await;
        });
        if let Err(panic) = futures::FutureExt::catch_unwind(outcome).await {
            let message = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            failures.push(message);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// Block 1 creates, in one transaction, the m-NFT class `0x15…15 ‖ 0` in a
/// cell its read refuses (`unread_class_readable` false) or reads, and its
/// token 0 after it; block 2 spends the class cell into a readable one (an
/// update); block 3 consumes the token.
fn token_beside_its_class_cell_chain(class_readable: bool) -> Vec<BlockResponseWithCycles> {
    let token_shape = unread_shape(UnreadItem::MnftToken);
    let class_shape = unread_shape(UnreadItem::MnftClass);
    let readable_class = token_shape.created[0].clone();
    let first_class = if class_readable {
        readable_class.clone()
    } else {
        class_shape.unreadable.clone()
    };
    let t = |n: u64| T0 + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    chain.genesis(t(0), (0..6).map(|i| plain(FUND, 0x20 + i as u8)).collect());
    chain.push(
        t(1),
        vec![tx(
            0x7101,
            vec![funding(0)],
            vec![
                first_class,
                token_shape.created[1].clone(),
                plain(FUND - 2_001, 0x20),
            ],
            vec!["0x".to_string(); 3],
        )],
    );
    chain.push(
        t(2),
        vec![tx(
            0x7201,
            vec![input(tx_hash(0x7101), 0), funding(1)],
            vec![readable_class, plain(FUND - 1_500, 0x21)],
            vec!["0x".to_string(); 2],
        )],
    );
    chain.push(
        t(3),
        vec![tx(
            0x7301,
            vec![input(tx_hash(0x7101), 1), funding(2)],
            vec![plain(FUND, 0x22)],
            vec!["0x".to_string(); 2],
        )],
    );
    chain.blocks
}

/// The plan's appendix D neighbour of R11, "a token minted while its class
/// cell is unreadable": the same root (a class row first written while a
/// token of its id is already counted under the tier a missing class gives).
/// Once the class reads (block 2), its aggregate is the one a chain whose
/// class read from the start writes, the token's consume (block 3) stops
/// nowhere, the three ways write one store. Red on 47161f99 (main): see the
/// commit message.
#[tokio::test]
async fn a_token_minted_while_its_class_cell_is_unreadable_is_counted_under_its_class_once_it_reads(
) {
    let unreadable_first = token_beside_its_class_cell_chain(false);
    let readable_first = token_beside_its_class_cell_chain(true);
    for tip in 2..=3 {
        let what = format!("to block {tip}");
        let (expected, _, _) = three_ways_on(NETWORK, &readable_first, tip)
            .await
            .unwrap_or_else(|stops| panic!("{what}, the class read from the start: {stops}"));
        let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &unreadable_first, tip)
            .await
            .unwrap_or_else(|stops| panic!("{what}, the class unreadable first: {stops}"));
        let paths = [
            ("bulk", &bulk.domain),
            ("live, a block a batch", &per_block.domain),
            ("live, one batch", &one_batch.domain),
        ];
        let got: Vec<(&str, String)> = paths
            .iter()
            .map(|(path, store)| (*path, mnft_class_aggregate(store)))
            .collect();
        let want: Vec<(&str, String)> = paths
            .iter()
            .map(|(path, _)| (*path, mnft_class_aggregate(&expected.domain)))
            .collect();
        assert_eq!(
            got, want,
            "{what}: the class's aggregate on each path, unreadable first (left) vs read from the start"
        );
        assert_three_ways_write_one_store_at(&format!("{what}: "), &bulk, &per_block, &one_batch);
    }
    let tip = unreadable_first.len() - 1;
    assert_rollback_properties(
        &unreadable_first,
        &single_block_plan(unreadable_first.len()),
        tip,
        &[1, 2],
    )
    .await;
}

// ---------------------------------------------------------------------------
// The live path's `.bit` one-batch skip never skips (lane "protocol drift",
// S, round 3: the owner's "2 按你的建议")
// ---------------------------------------------------------------------------

/// Where, relative to the transaction that creates a `.bit` account's cell
/// again, the account's live cell A is consumed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConsumeOrder {
    /// A consumed by an earlier transaction of the same block.
    BeforeInOneBlock,
    /// A consumed by the transaction that creates the account again.
    InTheTransaction,
    /// A consumed by a later transaction of the same block (the account
    /// created again first, a second live cell of it).
    AfterInOneBlock,
    /// A consumed in the block before the one that creates the account again.
    BeforeInTheBlockBefore,
    /// A consumed in the block after the one that creates the account again.
    AfterInTheBlockAfter,
}

const CONSUME_ORDERS: [ConsumeOrder; 5] = [
    ConsumeOrder::BeforeInOneBlock,
    ConsumeOrder::InTheTransaction,
    ConsumeOrder::AfterInOneBlock,
    ConsumeOrder::BeforeInTheBlockBefore,
    ConsumeOrder::AfterInTheBlockAfter,
];

/// Block 1 creates the `.bit` account's cell A (0x61, transaction 0x7101);
/// then A's consume (0x72a1 or 0x73a1, nothing created) and the account's
/// creation again for 0x62 (0x72b1 or 0x73b1) in `order`; in
/// [`ConsumeOrder::InTheTransaction`] one transaction, 0x7201, does both.
fn dotbit_consume_order_chain(order: ConsumeOrder) -> Vec<BlockResponseWithCycles> {
    let shape = unread_shape(UnreadItem::DotbitAccount);
    let t = |n: u64| T0 + n * 10 * MINUTE;
    let mut chain = ChainBuilder::new();
    chain.genesis(t(0), (0..6).map(|i| plain(FUND, 0x20 + i as u8)).collect());
    let mut first = shape.created.clone();
    first.push(plain(FUND - 2_001, 0x20));
    chain.push(
        t(1),
        vec![tx(
            0x7101,
            vec![funding(0)],
            first,
            shape.creation_witnesses.clone(),
        )],
    );
    let consume = |tag: u16, funding_index: u32| {
        tx(
            tag,
            vec![input(tx_hash(0x7101), 0), funding(funding_index)],
            vec![plain(FUND, 0x30 + funding_index as u8)],
            vec!["0x".to_string(); 2],
        )
    };
    let create_again = |tag: u16, funding_index: u32| {
        tx(
            tag,
            vec![funding(funding_index)],
            vec![
                readable_item_cell(UnreadItem::DotbitAccount, 0x62),
                plain(FUND - 1_001, 0x30 + funding_index as u8),
            ],
            reread_witnesses(UnreadItem::DotbitAccount),
        )
    };
    match order {
        ConsumeOrder::BeforeInOneBlock => {
            chain.push(t(2), vec![consume(0x72a1, 1), create_again(0x72b1, 2)]);
        }
        ConsumeOrder::InTheTransaction => {
            chain.push(
                t(2),
                vec![tx(
                    0x7201,
                    vec![input(tx_hash(0x7101), 0), funding(1)],
                    vec![
                        readable_item_cell(UnreadItem::DotbitAccount, 0x62),
                        plain(FUND - 1, 0x31),
                    ],
                    reread_witnesses(UnreadItem::DotbitAccount),
                )],
            );
        }
        ConsumeOrder::AfterInOneBlock => {
            chain.push(t(2), vec![create_again(0x72b1, 2), consume(0x72a1, 1)]);
        }
        ConsumeOrder::BeforeInTheBlockBefore => {
            chain.push(t(2), vec![consume(0x72a1, 1)]);
            chain.push(t(3), vec![create_again(0x73b1, 2)]);
        }
        ConsumeOrder::AfterInTheBlockAfter => {
            chain.push(t(2), vec![create_again(0x72b1, 2)]);
            chain.push(t(3), vec![consume(0x73a1, 1)]);
        }
    }
    chain.blocks
}

/// The live path's `should_consume_dotbit_account` (the one-batch skip of
/// a `.bit` consume when the batch creates the account again later) answers
/// "consume" for every order a batch can hold: A's consume before, in and
/// after the transaction that creates the account again, in one block and
/// in two blocks, the whole chain in one live batch. Proved by the rows: the
/// live path in one batch writes the store the bulk sync (which has no such
/// skip) and the live path a block a batch write, and where A's consume
/// comes before the account's creation again, that creation is a Mint over a
/// row A's consume left not live (a skipped consume would have left the row
/// live, and the creation a transfer). Its rollback byte-equal.
#[tokio::test]
async fn the_live_dotbit_consume_is_never_skipped_whatever_the_order_in_a_batch() {
    use ckbadger_store::types::AssetAction;
    let id = unread_shape(UnreadItem::DotbitAccount).id;
    let mut failures = Vec::new();
    for order in CONSUME_ORDERS {
        let chain = dotbit_consume_order_chain(order);
        let tip = chain.len() - 1;
        let outcome = std::panic::AssertUnwindSafe(async {
            let (bulk, per_block, one_batch) = three_ways_on(NETWORK, &chain, tip)
                .await
                .unwrap_or_else(|stops| panic!("{order:?}: {stops}"));
            // Where A's consume comes before the account's creation again,
            // a skipped consume would leave the row live and make that
            // creation a transfer; a consume makes it a Mint.
            let created_after_the_consume = match order {
                ConsumeOrder::BeforeInOneBlock => Some(0x72b1),
                ConsumeOrder::BeforeInTheBlockBefore => Some(0x73b1),
                _ => None,
            };
            if let Some(tag) = created_after_the_consume {
                for (path, store) in [
                    ("bulk", &bulk.domain),
                    ("live, a block a batch", &per_block.domain),
                    ("live, one batch", &one_batch.domain),
                ] {
                    assert_eq!(
                        store.get_dotbit_item_action(&id, &tx_hash(tag), 0).unwrap(),
                        AssetAction::Mint,
                        "{order:?}, {path}: the creation again after A's consume"
                    );
                }
            }
            assert_three_ways_write_one_store_at(
                &format!("{order:?}: "),
                &bulk,
                &per_block,
                &one_batch,
            );
            assert_rollback_properties(&chain, &[0..=0, 1..=tip], tip, &[1]).await;
        });
        if let Err(panic) = futures::FutureExt::catch_unwind(outcome).await {
            let message = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            failures.push(message);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}
