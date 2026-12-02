//! Lane X7 · a Nervos DAO-typed cell whose data is not 8 bytes, on a chain a
//! CKB node accepted.
//!
//! The chain is recorded from a CKB dev chain (`ckb 0.210.0 (2592ddf
//! 2026-09-17)`, `ckb init --chain dev`, genesis `0xc71912ef…6239`; the dev
//! chain's Nervos DAO is the binary mainnet runs, `dao.c` of
//! ckb-system-scripts v0.5.4, under the same type script): blocks 0 to 111
//! as the node served them, each with the cycles it reported
//! (`fixtures/x7_dev_chain_0_111.bin`, read by
//! [`ckbadger_indexer::sync::live_test_support::recorded_chain`]). Block 12
//! holds eight deposits. Blocks 49, 53, 57 and 61 each hold the withdrawal
//! request of one of them AND a Nervos DAO-typed output 32 places from that
//! request, of all-zero data of 0, 7, 9 and 16 bytes: the DAO script marks the
//! outputs it has checked with a 32-bit shift, so output `k` and `k ± 32`
//! share a mark and the second output is passed over, and the node's own rule
//! lets all-zero data of any length through. The node accepted and committed
//! all four; it refused the same output at index 31, non-zero data at 32, and
//! a spend of such a cell (`-4`, the script's refusal of data that is not 8
//! bytes). Block 111 holds a fifth request with an ordinary new deposit at
//! index 31.
//!
//! The chain is fed from its genesis through the indexer's real code: the live
//! path a block a batch (`live_test_support`), the bulk build, and the live
//! reorg entry point. It is read as `mainnet`: the indexer knows two networks
//! (`network_guard`), and the dev chain's Nervos DAO has mainnet's type script.
//! What only the RPC fetcher and the genesis guard would add is not covered.

use std::ops::RangeInclusive;
use std::sync::Arc;

use ckbadger_indexer::rpc::BlockResponseWithCycles;
use ckbadger_indexer::sync::live_test_support::{recorded_chain, reorg_to, write_live_batch};
use ckbadger_store::{keys, CkbadgerStore};

use crate::rollback_property::{
    cell_payloads, compare_dumps, dump_domain, live_cell_summary_counted_from_blocks,
    live_cell_summary_counters, open_fixture_stores_with, open_stores_on_with,
    rows_both_paths_write, sync_prefix, three_ways_on_with, Dump, GenesisConstants, Stores,
};

const RECORDED_CHAIN: &[u8] = include_bytes!("fixtures/x7_dev_chain_0_111.bin");
const NETWORK: &str = "mainnet";
/// The dev chain's consensus `secondary_epoch_reward` (its `get_consensus`).
const SECONDARY_EPOCH_REWARD: u64 = 61_369_863_013_698;

/// The deposit transaction of block 12: outputs 0..=7, 1,001 to 1,008 CKB.
const DEPOSITS_TX: &str = "adbf42fa114321d54f8d1aa0f428d1a0dcf44da22c7af84036fab928bc63474e";
/// Block 111's transaction: the request of deposit 4 at output 0 and an
/// ordinary new deposit (8 zero bytes) at output 31.
const CONTROL_TX: &str = "e15ca205bb3b74575ba2bac740da69de22f0856acd7b21fbe5a6fd6840e5068e";

/// A Nervos DAO-typed cell of all-zero data whose length is not 8.
#[derive(Debug, Clone, Copy)]
struct Odd {
    block: usize,
    tx: &'static str,
    /// The request it sits beside.
    request_index: i16,
    index: i16,
    data_len: usize,
}

const ODD: [Odd; 4] = [
    Odd {
        block: 49,
        tx: "1773fba52469ad580da1ce871577266a655c7ac836127854cf0db85e0ee67023",
        request_index: 0,
        index: 32,
        data_len: 0,
    },
    Odd {
        block: 53,
        tx: "6ea164e34fcce3ef5d993fcca8061a27d6ef3f23dc8d38e1646fdfa728397d11",
        request_index: 0,
        index: 32,
        data_len: 7,
    },
    Odd {
        block: 57,
        tx: "a72cc23562bbbc57e5b24dbd0d4cfaab8bc9278b9d7f95672579d081eac6acba",
        request_index: 0,
        index: 32,
        data_len: 9,
    },
    Odd {
        block: 61,
        tx: "79d2ff28d368f6dd7a440d99160cf09ede11537fbfd764d46070b717ed8011cd",
        request_index: 1,
        index: 33,
        data_len: 16,
    },
];

fn chain() -> Vec<BlockResponseWithCycles> {
    recorded_chain(RECORDED_CHAIN).expect("read the recorded dev chain")
}

/// The genesis constants an indexer persists from this chain's block 0 and
/// consensus before its first write (`entry.rs`, the one derivation).
fn genesis(chain: &[BlockResponseWithCycles]) -> GenesisConstants {
    GenesisConstants {
        baseline: ckbadger_indexer::genesis_baseline::derive_genesis_baseline(
            &chain[0].block,
            NETWORK,
        )
        .expect("derive the dev chain's genesis baseline"),
        secondary_epoch_reward: SECONDARY_EPOCH_REWARD,
    }
}

fn outpoint_key(tx: &str, index: i16) -> [u8; 34] {
    keys::encode_outpoint(&hex::decode(tx).unwrap(), index)
}

fn has_row(store: &CkbadgerStore, cf: &rocksdb::ColumnFamily, key: &[u8]) -> bool {
    store.get_cf(cf, key).unwrap().is_some()
}

/// The live path's batches here: block 0 with block 1, then a block a batch.
///
/// Not block 0 alone: this genesis header states epoch length 0 (as CKB writes
/// a genesis header), and the indexer refuses a store whose tip is block 0
/// alone ("invalid estimated APC inputs at tip block 0: epoch=0:0/0"), a
/// refusal of main's that has nothing to do with the Nervos DAO cells.
fn plan(len: usize) -> Vec<RangeInclusive<usize>> {
    std::iter::once(0..=1)
        .chain((2..len).map(|n| n..=n))
        .collect()
}

/// The chain to `tip` through the live path, batched by [`plan`].
async fn live_to(chain: &[BlockResponseWithCycles], tip: usize) -> Result<Stores, String> {
    let stores = open_stores_on_with(&genesis(chain), NETWORK);
    for range in plan(chain.len()) {
        if *range.start() > tip {
            break;
        }
        let end = (*range.end()).min(tip);
        write_live_batch(&stores.indexer, chain[*range.start()..=end].to_vec())
            .await
            .map_err(|e| format!("the live path stopped at block {}: {e:#}", range.start()))?;
    }
    Ok(stores)
}

/// The recording reads back as the chain the node served: 112 blocks, each
/// the child of the one before it, the case blocks under the hashes the node
/// gave them, each odd cell where it was made with the data it was given.
#[test]
fn the_recorded_dev_chain_reads_as_the_node_served_it() {
    let chain = chain();
    assert_eq!(chain.len(), 112);
    for (number, hash) in [
        (
            12,
            "0xedc1104ed14f931997f83a40adfb4af0db9e31dff27675f1a913083d72e6825f",
        ),
        (
            49,
            "0x36cf2868022e3bced1eecc62f6b46734fff475cd07d23933fc9b04b54cbd9436",
        ),
        (
            53,
            "0xdb75653bb6743b9caaae95c0163b7e2f710572b30bd7fa356975f9787eefeef9",
        ),
        (
            57,
            "0xd3e02911d0ee909796f905d9e2280dd721349ff90afd6b5eb8199df28504e549",
        ),
        (
            61,
            "0x00702b5f3b56f7ed3ebef0471d7f91c5b362cd40584e7b8d640d162e58595720",
        ),
        (
            111,
            "0x7adcd83ce28c9bbe9df8140a10f80d2b13be31519aea41b9482ab664203e29a2",
        ),
    ] {
        assert_eq!(chain[number].block.header.hash, hash, "block {number}");
    }
    for odd in ODD {
        let tx = chain[odd.block]
            .block
            .transactions
            .iter()
            .find(|tx| tx.hash == format!("0x{}", odd.tx))
            .unwrap_or_else(|| panic!("{odd:?} not in its block"));
        let output = &tx.outputs[odd.index as usize];
        let dao_type = output.type_.as_ref().expect("a typed output");
        assert_eq!(
            dao_type.code_hash,
            ckbadger_indexer::parser::dao::DAO_CODE_HASH
        );
        assert_eq!(
            tx.outputs_data[odd.index as usize],
            format!("0x{}", "00".repeat(odd.data_len)),
            "{odd:?}"
        );
        // The request it sits beside: 8 bytes naming the deposits' block.
        assert_eq!(
            tx.outputs_data[odd.request_index as usize],
            format!("0x{}", hex::encode(12u64.to_le_bytes()))
        );
        // The node reported the transaction's cycles with the block.
        assert_eq!(chain[odd.block].cycles.as_ref().map(Vec::len), Some(1));
    }
}

/// Live sync, a block a batch, from genesis past the four cells: no batch
/// stops, and the store says what each cell is. None is a deposit or a
/// withdrawing cell: it has no lifecycle record and no request row; the five
/// requests and four deposits beside them are recorded as they are on any
/// chain. The live-cell summary's `dao` class counts the cells in the DAO
/// lifecycle (four deposits, five withdrawing cells), which the pre-commit
/// invariant holds to the lifecycle at every block; the four cells are typed
/// cells outside it, beside the genesis's three Type ID code cells. Each
/// cell's payload is in `CF_CELLS`.
///
/// Main stops at block 49, the first such cell.
#[tokio::test]
async fn live_sync_a_block_a_batch_reads_each_unspendable_cell_and_keeps_the_dao_lifecycle_exact() {
    let chain = chain();
    let stores = live_to(&chain, 111)
        .await
        .unwrap_or_else(|stop| panic!("{stop}"));
    let store = &stores.domain;

    for odd in ODD {
        let key = outpoint_key(odd.tx, odd.index);
        assert!(
            !has_row(store, store.cf_dao_deposits(), &key),
            "{odd:?}: no deposit record"
        );
        assert!(
            !has_row(store, store.cf_dao_by_withdraw_tx(), &key),
            "{odd:?}: no request row"
        );
        // Its request beside it is recorded, for its deposit.
        assert!(has_row(
            store,
            store.cf_dao_by_withdraw_tx(),
            &outpoint_key(odd.tx, odd.request_index)
        ));
    }
    assert_eq!(store.count_dao_deposits_by_status(0).unwrap(), 4);
    assert_eq!(store.count_dao_deposits_by_status(1).unwrap(), 5);
    assert_eq!(store.count_dao_deposits_by_status(2).unwrap(), 0);
    for index in 5..8 {
        assert!(has_row(
            store,
            store.cf_dao_deposits(),
            &outpoint_key(DEPOSITS_TX, index)
        ));
    }
    assert!(has_row(
        store,
        store.cf_dao_deposits(),
        &outpoint_key(CONTROL_TX, 31)
    ));

    let summary = store.get_live_cell_summary().unwrap().expect("a summary");
    assert_eq!(summary.tip_block_number, 111);
    assert_eq!(
        summary.dao, 9,
        "the DAO lifecycle's live cells: 4 deposits + 5 withdrawing cells"
    );
    assert_eq!(
        summary.typed_non_dao, 7,
        "3 genesis Type ID code cells + the 4 Nervos DAO-typed cells outside the lifecycle"
    );

    let payloads = cell_payloads(&stores._append);
    for odd in ODD {
        assert!(
            payloads.contains_key(outpoint_key(odd.tx, odd.index).as_slice()),
            "{odd:?}: its payload in CF_CELLS"
        );
    }
}

/// The bulk build and the live path over the same recorded blocks, a block a
/// batch and the chain in one batch: none stops, and they write the same rows
/// (every row both paths write) and the same cell payloads (lane B7's
/// three-way harness).
///
/// Main's bulk build stops at its facts builder at block 49, and its live
/// path at the same block.
#[tokio::test]
async fn the_bulk_build_and_the_live_path_write_the_same_store_over_the_recorded_chain() {
    let chain = chain();
    let (bulk, per_block, one_batch) =
        three_ways_on_with(&genesis(&chain), NETWORK, &chain, 111, &plan(chain.len()))
            .await
            .unwrap_or_else(|stops| panic!("{stops}"));
    for (shape, live) in [
        ("a block per batch", &per_block),
        ("the chain in one batch", &one_batch),
    ] {
        compare_dumps(
            &rows_both_paths_write(&live.domain),
            &rows_both_paths_write(&bulk.domain),
            &format!("live ({shape}) vs the bulk build"),
        )
        .unwrap_or_else(|report| panic!("{report}"));
        assert_eq!(
            cell_payloads(&live._append),
            cell_payloads(&bulk._append),
            "CF_CELLS, live ({shape}) vs the bulk build"
        );
    }
    let summary = bulk
        .domain
        .get_live_cell_summary()
        .unwrap()
        .expect("the bulk build's summary");
    assert_eq!((summary.dao, summary.typed_non_dao), (9, 7));
}

/// A rollback of the block that made such a cell (block 49, the 0-byte cell)
/// restores exactly the store before it: every domain row equals a store that
/// synced only to block 48 (the live-cell summary's classes included), and
/// replaying block 49 gives back the store at 49. The cell's payload is
/// written once to `CF_CELLS` and never updated or deleted: the rollback
/// leaves it as it was (the append-only store has no rollback), and the replay
/// writes the same bytes under the same key (the store's append-only rule
/// admits only that).
#[tokio::test]
async fn a_rollback_of_the_block_that_made_an_unspendable_cell_restores_the_store_before_it() {
    let chain = chain();
    let odd = ODD[0];

    let rolled = live_to(&chain, odd.block)
        .await
        .unwrap_or_else(|stop| panic!("{stop}"));
    let at_tip = dump_domain(&rolled.domain);
    let payloads_at_tip = cell_payloads(&rolled._append);
    let key = outpoint_key(odd.tx, odd.index);
    let payload = payloads_at_tip
        .get(key.as_slice())
        .expect("the 0-byte cell's payload")
        .clone();
    let summary_at_tip = rolled.domain.get_live_cell_summary().unwrap().unwrap();
    assert_eq!(
        (summary_at_tip.dao, summary_at_tip.typed_non_dao),
        (8, 4),
        "at 49: 7 deposits + 1 withdrawing cell in the lifecycle; 3 code cells + the 0-byte cell"
    );

    reorg_to(&rolled.indexer, (odd.block - 1) as i64)
        .await
        .unwrap_or_else(|e| panic!("rollback 49 -> 48: {e:#}"));
    let reference = open_stores_on_with(&genesis(&chain), NETWORK);
    sync_prefix(&reference, &chain, &plan(chain.len()), 0, odd.block - 1).await;
    compare_dumps(
        &dump_domain(&rolled.domain),
        &dump_domain(&reference.domain),
        "rollback 49 -> 48 vs a store synced to 48",
    )
    .unwrap_or_else(|report| panic!("{report}"));
    let summary = rolled.domain.get_live_cell_summary().unwrap().unwrap();
    assert_eq!((summary.dao, summary.typed_non_dao), (8, 3));
    assert_eq!(
        cell_payloads(&rolled._append),
        payloads_at_tip,
        "the rollback deletes and changes no CF_CELLS payload"
    );

    write_live_batch(&rolled.indexer, vec![chain[odd.block].clone()])
        .await
        .unwrap_or_else(|e| panic!("replay of block 49: {e:#}"));
    compare_dumps(
        &dump_domain(&rolled.domain),
        &at_tip,
        "49 replayed on the rolled-back store vs the store at 49",
    )
    .unwrap_or_else(|report| panic!("{report}"));
    let after = cell_payloads(&rolled._append);
    assert_eq!(after.get(key.as_slice()), Some(&payload));
    assert_eq!(after, payloads_at_tip);
}

/// The store a block a batch writes past the four cells, then restarted as
/// production restarts (the startup steps), syncs on: the indexer takes such a
/// store over.
#[tokio::test]
async fn a_restart_over_a_store_holding_unspendable_cells_syncs_on() {
    let chain = chain();
    let stores = live_to(&chain, 61)
        .await
        .unwrap_or_else(|stop| panic!("{stop}"));
    let indexer = ckbadger_indexer::sync::live_test_support::restart(
        Arc::clone(&stores.domain),
        Arc::clone(&stores._append),
        NETWORK,
    )
    .expect("restart over the store");
    for block in &chain[62..=111] {
        write_live_batch(&indexer, vec![block.clone()])
            .await
            .unwrap_or_else(|e| panic!("after the restart: {e:#}"));
    }
    let summary = stores.domain.get_live_cell_summary().unwrap().unwrap();
    assert_eq!((summary.dao, summary.typed_non_dao), (9, 7));
}

// ── Lane X7 fix round ─────────────────────────────────────────────────────
//
// After the reader of lane X7 (READ-X7 §3, §9, Y4), whose scratch tests these
// are, adopted: the summary against a count of its own after every block, the
// bulk-to-live hand-over with such cells in the bulk range, a rollback across
// all four cells.

/// After every live batch of the recorded chain the summary's four counters
/// are the count made from the blocks alone
/// (`live_cell_summary_counted_from_blocks`), and the `dao` class is the number
/// of status-0/1 lifecycle records.
#[tokio::test]
async fn the_summary_is_the_blocks_own_count_after_every_block() {
    let chain = chain();
    let stores = open_stores_on_with(&genesis(&chain), NETWORK);
    for range in plan(chain.len()) {
        let end = *range.end();
        write_live_batch(&stores.indexer, chain[*range.start()..=end].to_vec())
            .await
            .unwrap_or_else(|e| panic!("the live path stopped at block {end}: {e:#}"));
        let summary = stores.domain.get_live_cell_summary().unwrap().unwrap();
        assert_eq!(summary.tip_block_number, end as i64);
        let expected = live_cell_summary_counted_from_blocks(&chain[..=end]);
        assert_eq!(
            live_cell_summary_counters(&stores.domain),
            expected,
            "after block {end}"
        );
        let records = stores.domain.count_dao_deposits_by_status(0).unwrap()
            + stores.domain.count_dao_deposits_by_status(1).unwrap();
        assert_eq!(records, expected.0, "after block {end}: status-0/1 records");
    }
    // the reader's values (READ-X7 §3), (dao, typed_non_dao, plain, data_bearing)
    assert_eq!(
        live_cell_summary_counted_from_blocks(&chain[..=49]),
        (8, 4, 75, 15)
    );
    assert_eq!(
        live_cell_summary_counted_from_blocks(&chain),
        (9, 7, 257, 19)
    );
}

/// A bulk build that ends below, at, among and above the four cells (a block a
/// batch, and 16 blocks a batch), taken over by the live path through the
/// startup steps and synced on to block 111: the bulk build's summary is the
/// blocks' own count at its tip, no live batch stops, and at 111 the summary,
/// every cell payload and every Nervos DAO column family equal those of the
/// chain synced live from genesis.
#[tokio::test]
async fn a_bulk_build_ending_among_the_cells_is_taken_over_by_the_live_path() {
    let chain = chain();
    let g = genesis(&chain);
    let all_live = live_to(&chain, 111)
        .await
        .unwrap_or_else(|stop| panic!("{stop}"));
    let expected_cells = cell_payloads(&all_live._append);
    let dao_only = |store: &CkbadgerStore| -> Dump {
        rows_both_paths_write(store)
            .into_iter()
            .filter(|((cf, _), _)| cf.contains("dao"))
            .collect()
    };
    let expected_dao = dao_only(&all_live.domain);
    assert!(!expected_dao.is_empty());
    for (handoff, batch_blocks) in [
        (48usize, 1usize),
        (49, 1),
        (50, 1),
        (53, 16),
        (61, 16),
        (80, 1),
    ] {
        let fixture = open_fixture_stores_with(&g);
        let (domain, append) = (fixture.domain.clone(), fixture._append.clone());
        ckbadger_indexer::sync::bulk_build_into_stores_in_batches_on_network_for_test(
            &domain,
            &append,
            &chain[..=handoff],
            batch_blocks,
            ckbadger_indexer::parser::registry::Network::Mainnet,
        )
        .unwrap_or_else(|e| panic!("bulk build to {handoff}: {e:#}"));
        assert_eq!(
            live_cell_summary_counters(&domain),
            live_cell_summary_counted_from_blocks(&chain[..=handoff]),
            "the bulk build's summary at {handoff} ({batch_blocks} blocks a batch)"
        );
        let indexer = ckbadger_indexer::sync::live_test_support::restart(
            domain.clone(),
            append.clone(),
            NETWORK,
        )
        .unwrap_or_else(|e| panic!("restart after the bulk build to {handoff}: {e:#}"));
        for block in &chain[handoff + 1..=111] {
            write_live_batch(&indexer, vec![block.clone()])
                .await
                .unwrap_or_else(|e| {
                    panic!(
                        "bulk to {handoff}, then the live path at block {}: {e:#}",
                        block.block.header.number
                    )
                });
        }
        assert_eq!(
            live_cell_summary_counters(&domain),
            live_cell_summary_counted_from_blocks(&chain),
            "bulk to {handoff}, live to 111: the summary"
        );
        assert_eq!(
            cell_payloads(&append),
            expected_cells,
            "bulk to {handoff}, live to 111: CF_CELLS"
        );
        compare_dumps(
            &dao_only(&domain),
            &expected_dao,
            &format!(
                "bulk to {handoff}, live to 111: the Nervos DAO column families vs live from genesis"
            ),
        )
        .unwrap_or_else(|report| panic!("{report}"));
    }
}

/// The hand-over once more, against the same blocks synced live with a
/// restart at the same block (the startup steps import label rows a store
/// never restarted does not hold): every row both paths write, whole, and
/// every cell payload.
#[tokio::test]
async fn a_taken_over_bulk_build_equals_a_live_store_restarted_at_the_same_block() {
    let chain = chain();
    let g = genesis(&chain);
    for (handoff, batch_blocks) in [(49usize, 1usize), (61, 16)] {
        let live = live_to(&chain, handoff)
            .await
            .unwrap_or_else(|stop| panic!("{stop}"));
        let live_indexer = ckbadger_indexer::sync::live_test_support::restart(
            Arc::clone(&live.domain),
            Arc::clone(&live._append),
            NETWORK,
        )
        .expect("restart over the live store");
        let fixture = open_fixture_stores_with(&g);
        let (domain, append) = (fixture.domain.clone(), fixture._append.clone());
        ckbadger_indexer::sync::bulk_build_into_stores_in_batches_on_network_for_test(
            &domain,
            &append,
            &chain[..=handoff],
            batch_blocks,
            ckbadger_indexer::parser::registry::Network::Mainnet,
        )
        .unwrap_or_else(|e| panic!("bulk build to {handoff}: {e:#}"));
        let indexer = ckbadger_indexer::sync::live_test_support::restart(
            domain.clone(),
            append.clone(),
            NETWORK,
        )
        .unwrap_or_else(|e| panic!("restart after the bulk build to {handoff}: {e:#}"));
        for block in &chain[handoff + 1..=111] {
            write_live_batch(&live_indexer, vec![block.clone()])
                .await
                .unwrap_or_else(|e| panic!("live, restarted at {handoff}: {e:#}"));
            write_live_batch(&indexer, vec![block.clone()])
                .await
                .unwrap_or_else(|e| panic!("bulk to {handoff}, then live: {e:#}"));
        }
        compare_dumps(
            &rows_both_paths_write(&domain),
            &rows_both_paths_write(&live.domain),
            &format!(
                "bulk to {handoff} ({batch_blocks} a batch) then live vs live restarted at {handoff}"
            ),
        )
        .unwrap_or_else(|report| panic!("{}", report.chars().take(6000).collect::<String>()));
        assert_eq!(cell_payloads(&append), cell_payloads(&live._append));
    }
}

/// A rollback from block 111 to block 48, across all four creating blocks at
/// once, equals a store synced to 48; the replay to 111 gives back the store
/// at 111; no cell payload is changed or deleted on the way.
#[tokio::test]
async fn a_rollback_across_all_four_cells_and_its_replay() {
    let chain = chain();
    let rolled = live_to(&chain, 111)
        .await
        .unwrap_or_else(|stop| panic!("{stop}"));
    let at_tip = dump_domain(&rolled.domain);
    let cells_at_tip = cell_payloads(&rolled._append);
    reorg_to(&rolled.indexer, 48)
        .await
        .unwrap_or_else(|e| panic!("rollback 111 -> 48: {e:#}"));
    let reference = live_to(&chain, 48)
        .await
        .unwrap_or_else(|stop| panic!("{stop}"));
    compare_dumps(
        &dump_domain(&rolled.domain),
        &dump_domain(&reference.domain),
        "rollback 111 -> 48 vs a store synced to 48",
    )
    .unwrap_or_else(|report| panic!("{report}"));
    assert_eq!(
        live_cell_summary_counters(&rolled.domain),
        live_cell_summary_counted_from_blocks(&chain[..=48])
    );
    assert_eq!(cell_payloads(&rolled._append), cells_at_tip);
    for block in &chain[49..=111] {
        write_live_batch(&rolled.indexer, vec![block.clone()])
            .await
            .unwrap_or_else(|e| panic!("replay: {e:#}"));
    }
    compare_dumps(
        &dump_domain(&rolled.domain),
        &at_tip,
        "49 ..= 111 replayed vs the store at 111",
    )
    .unwrap_or_else(|report| panic!("{report}"));
    assert_eq!(cell_payloads(&rolled._append), cells_at_tip);
}
