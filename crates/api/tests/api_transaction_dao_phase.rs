//! Lane J6: the transaction detail states each Nervos DAO cell's phase (RFC 0023,
//! `docs/DAO_CALCULATIONS.md`): a deposit, or a withdrawing cell naming its deposit's block. The page
//! pairs a withdrawing output with the deposit input at its index by it (the DAO's own pairing):
//! with the class alone (`cellType: "nervos-dao"`), a deposit becoming a request reads like a
//! withdrawing cell completed beside a new deposit of the same capacity at the same index. Both stand
//! in one transaction here.
//!
//! An output's phase is its own data's; a consumed cell's is the indexer's record of it (fourth
//! round: reading each consumed cell's creating transaction from the node store cost about 150 ms a
//! cell, 13 s on a 62-holder request), so no Nervos DAO input reads its creating transaction.
use crate::common::*;
use ckb_types::{
    bytes::Bytes,
    core::{BlockBuilder, BlockView, EpochNumberWithFraction, TransactionBuilder},
    packed,
    prelude::*,
};
use ckbadger_indexer::parser::registry::{ProtocolScript, PROTOCOL_REGISTRY};
use ckbadger_store::keys::encode_outpoint;

const CAPACITY: u64 = 20_000_000_000;

/// The Nervos DAO type script as mainnet registers it (by type).
fn dao_type() -> packed::Script {
    let network = ckbadger_indexer::parser::registry::Network::Mainnet;
    let ((code_hash, hash_type), _) = PROTOCOL_REGISTRY
        .protocol_pairs_on(network)
        .filter(|(_, p)| *p == ProtocolScript::Dao)
        .min_by_key(|((hash, hash_type), _)| (*hash_type != 1, *hash, *hash_type))
        .unwrap();
    packed::Script::new_builder()
        .code_hash(packed::Byte32::from_slice(code_hash).unwrap())
        .hash_type(hash_type.into())
        .build()
}

fn lock() -> packed::Script {
    packed::Script::new_builder()
        .code_hash(packed::Byte32::from_slice(&[0x11; 32]).unwrap())
        .hash_type(1u8.into())
        .args(Bytes::copy_from_slice(&[0x22; 20]).pack())
        .build()
}

fn output(dao: bool, capacity: u64) -> packed::CellOutput {
    packed::CellOutput::new_builder()
        .capacity(capacity.pack())
        .lock(lock())
        .type_((dao.then(dao_type)).pack())
        .build()
}

fn block(number: u64, transactions: Vec<ckb_types::core::TransactionView>) -> BlockView {
    BlockBuilder::default()
        .number(number.pack())
        .epoch(EpochNumberWithFraction::new(1, number, 1800).pack())
        .transactions(transactions)
        .build()
}

/// What the fixture leaves out, so a test can show what the route does without it.
#[derive(Clone, Copy, PartialEq)]
enum Fixture {
    Whole,
    /// The node store holds no creating transaction of `mixed`'s consumed cells.
    NoCreatingTransactions,
    /// The domain store holds no DAO record of the deposit `mixed` consumes.
    NoDepositRecord,
}

/// Block 6: `deposits` creates a deposit cell, a withdrawing cell (of the deposit made at block 5)
/// and a plain cell. Block 7: `mixed` spends them: the deposit becomes a request at output 0 (its
/// data the deposit's block, 6), the withdrawing cell is completed beside a NEW deposit of the same
/// capacity at output 1, the plain cell pays; `bad` creates a cell under the Nervos DAO type whose
/// data is 4 bytes. The domain store holds the indexer's DAO records of every one of these cells.
async fn dao_phase_fixture(fixture: Fixture) -> (axum::Router, [u8; 32], [u8; 32], [u8; 32]) {
    let store = test_store();
    seed_genesis_baseline(&store);
    let deposit_data = vec![0u8; 8];
    let deposits = TransactionBuilder::default()
        .outputs(vec![
            output(true, CAPACITY),
            output(true, CAPACITY),
            output(false, 10_000_000_000),
        ])
        .outputs_data(vec![
            Bytes::from(deposit_data.clone()).pack(),
            Bytes::from(5u64.to_le_bytes().to_vec()).pack(),
            Bytes::new().pack(),
        ])
        .build();
    let deposits_hash: [u8; 32] = deposits.hash().unpack();
    let input = |i: u32| {
        packed::CellInput::new_builder()
            .previous_output(
                packed::OutPoint::new_builder()
                    .tx_hash(deposits.hash())
                    .index(i.pack())
                    .build(),
            )
            .build()
    };
    let mixed = TransactionBuilder::default()
        .inputs(vec![input(0), input(1), input(2)])
        .outputs(vec![
            output(true, CAPACITY),
            output(true, CAPACITY),
            output(false, 10_000_000_000),
        ])
        .outputs_data(vec![
            Bytes::from(6u64.to_le_bytes().to_vec()).pack(),
            Bytes::from(deposit_data.clone()).pack(),
            Bytes::new().pack(),
        ])
        .build();
    let mixed_hash: [u8; 32] = mixed.hash().unpack();
    let bad = TransactionBuilder::default()
        .outputs(vec![output(true, CAPACITY)])
        .outputs_data(vec![Bytes::from(vec![1u8, 2, 3, 4]).pack()])
        .build();
    let bad_hash: [u8; 32] = bad.hash().unpack();
    let block6 = block(6, vec![deposits]);
    let block7 = block(7, vec![mixed, bad]);
    let hashes: Vec<[u8; 32]> = [&block6, &block7]
        .iter()
        .map(|b| b.hash().unpack())
        .collect();
    let chain = if fixture == Fixture::NoCreatingTransactions {
        seed_ckb_chain(&[block7])
    } else {
        seed_ckb_chain(&[block6, block7])
    };
    let mut batch = StoreBatch::new(store.as_ref());
    for (number, hash, count) in [(6, hashes[0], 1), (7, hashes[1], 2)] {
        batch.put_block_header(
            number,
            &CachedBlockHeader {
                hash: hash.to_vec(),
                timestamp: 1_700_000_000_000,
                epoch_number: 1,
                epoch_index: number as i32,
                epoch_length: 1800,
                dao: vec![0; 32],
                transactions_count: count,
                uncles_count: 0,
                proposals_count: 0,
                compact_target: 0x1e083126,
                miner_lock_hash: None,
                cycles: None,
                chain_time_ms: 1_700_000_000_000,
            },
        );
    }
    for (block, index, hash, inputs, outputs) in [
        (6, 0, deposits_hash, 0, 3),
        (7, 0, mixed_hash, 3, 3),
        (7, 1, bad_hash, 0, 1),
    ] {
        batch.put_tx_hash_map(&hash, block, index);
        batch.put_tx_index(
            block,
            index,
            &TxIndexEntry {
                tx_hash: hash,
                is_cellbase: false,
                timestamp: 1_700_000_000_000,
                inputs_count: inputs,
                outputs_count: outputs,
                fee: 0,
                tx_size: 1000,
                cycles: None,
                semantic_tags: 0,
            },
        );
    }
    let dao_code: [u8; 32] = dao_type().code_hash().unpack();
    let cell = |dao: bool, capacity: u64, data_size: i32| LiveCellInfo {
        capacity: capacity as i64,
        lock_code_hash: [0x11; 32],
        lock_hash_type: 1,
        lock_args: vec![0x22; 20],
        type_code_hash: dao.then_some(dao_code),
        type_hash_type: dao.then_some(1),
        type_args: dao.then(Vec::new),
        data_size,
        udt_amount: None,
        data_hash: None,
    };
    // `deposits`' cells are consumed by `mixed` at (7, 0); `mixed`'s and `bad`'s at (8, 0)
    for (i, (dao, capacity)) in [(true, CAPACITY), (true, CAPACITY), (false, 10_000_000_000)]
        .into_iter()
        .enumerate()
    {
        let c = cell(dao, capacity, if dao { 8 } else { 0 });
        batch.put_consumed_cell(&deposits_hash, i as i16, &c, 6, 7, 0);
        batch.put_consumed_cell(&mixed_hash, i as i16, &c, 7, 8, 0);
    }
    batch.put_consumed_cell(&bad_hash, 0, &cell(true, CAPACITY, 4), 7, 8, 0);
    seed_tx_at(&mut batch, &[0x99; 32], 8, 0);
    // the indexer's DAO records: a deposit by its out point, a request by its own
    let record = |block: i64, status: i16| DaoDepositCacheEntry {
        capacity: CAPACITY as i64,
        occupied_capacity: 10_200_000_000,
        deposit_block_number: block,
        deposit_timestamp: 1_700_000_000_000,
        lock_script_hash: vec![0x33; 32],
        deposit_ar: 10_000_000_000_000_000,
        status,
        withdraw_request_tx: None,
        withdraw_request_output_index: None,
        withdraw_request_block: None,
        withdraw_request_ar: None,
        withdraw_request_occupied_capacity: None,
        withdraw_block: None,
        withdraw_tx: None,
        withdraw_to_output_index: None,
        compensation: None,
        deposit_chain_time_ms: 1_700_000_000_000,
    };
    // deposits:1 is the request of a deposit made at block 5, completed by `mixed`
    let earlier = encode_outpoint(&[0xd5; 32], 0);
    batch.put_dao_deposit(&earlier, &record(5, 2));
    batch.put_dao_by_withdraw_tx(&deposits_hash, 1, &earlier);
    // deposits:0, made at block 6, asked to withdraw by `mixed` at output 0
    if fixture != Fixture::NoDepositRecord {
        let deposit = encode_outpoint(&deposits_hash, 0);
        batch.put_dao_deposit(&deposit, &record(6, 1));
        batch.put_dao_by_withdraw_tx(&mixed_hash, 0, &deposit);
    }
    // mixed:1, the new deposit
    batch.put_dao_deposit(&encode_outpoint(&mixed_hash, 1), &record(7, 0));
    batch.commit().unwrap();
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    ))
    .await;
    (app, deposits_hash, mixed_hash, bad_hash)
}

fn detail(hash: &[u8; 32]) -> String {
    format!("/transactions/0x{}/detail", hex::encode(hash))
}

fn withdrawing(block: &str) -> serde_json::Value {
    serde_json::json!({ "phase": "withdrawing", "depositBlock": block })
}

/// `mixed`'s cells: inputs from the indexer's records, outputs from the transaction's data.
fn assert_mixed_phases(body: &serde_json::Value) {
    let deposit = serde_json::json!({ "phase": "deposit" });
    assert_eq!(body["inputs"][0]["daoPhase"], deposit, "{body}");
    assert_eq!(body["inputs"][1]["daoPhase"], withdrawing("5"), "{body}");
    assert!(body["inputs"][2].get("daoPhase").is_none(), "{body}");
    assert_eq!(body["outputs"][0]["daoPhase"], withdrawing("6"), "{body}");
    assert_eq!(body["outputs"][1]["daoPhase"], deposit, "{body}");
    assert!(body["outputs"][2].get("daoPhase").is_none(), "{body}");
    // the class is unchanged: every Nervos DAO cell is "nervos-dao" whatever its phase
    for side in ["inputs", "outputs"] {
        for i in 0..2 {
            assert_eq!(body[side][i]["cellType"], "nervos-dao", "{body}");
        }
    }
}

#[tokio::test]
async fn transaction_detail_states_each_nervos_dao_cells_phase() {
    let (app, deposits, mixed, _) = dao_phase_fixture(Fixture::Whole).await;

    // a deposit and a withdrawing cell created; a plain cell has no phase (absent, not null)
    let (status, body) = get_json(&app, &detail(&deposits)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["outputs"][0]["daoPhase"],
        serde_json::json!({ "phase": "deposit" })
    );
    assert_eq!(body["outputs"][1]["daoPhase"], withdrawing("5"));
    assert!(body["outputs"][2].get("daoPhase").is_none(), "{body}");

    // a request beside a completed withdrawal and a new deposit of the same capacity at a paired
    // index
    let (status, body) = get_json(&app, &detail(&mixed)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_mixed_phases(&body);
}

/// The cost (fourth round): a consumed Nervos DAO cell's phase reads no creating transaction from
/// the node store. The node store here holds none of `mixed`'s consumed cells' creating
/// transactions, so a read of one fails the route ("missing CKB RocksDB input transaction"); the
/// detail answers every phase from the indexer's records.
#[tokio::test]
async fn a_consumed_nervos_dao_cells_phase_reads_no_creating_transaction() {
    let (app, _, mixed, _) = dao_phase_fixture(Fixture::NoCreatingTransactions).await;
    let (status, body) = get_json(&app, &detail(&mixed)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_mixed_phases(&body);
}

#[tokio::test]
async fn a_consumed_nervos_dao_cell_the_store_does_not_record_is_refused() {
    let (app, deposits, mixed, _) = dao_phase_fixture(Fixture::NoDepositRecord).await;
    let (status, body) = get_json(&app, &detail(&mixed)).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    let message = body["message"].as_str().unwrap();
    assert!(
        message.contains(&format!("0x{}:0", hex::encode(deposits)))
            && message.contains("neither as a deposit nor as a withdrawal request"),
        "{message}"
    );
}

#[tokio::test]
async fn transaction_detail_refuses_a_nervos_dao_cell_whose_data_is_not_8_bytes() {
    let (app, _, _, bad) = dao_phase_fixture(Fixture::Whole).await;
    let (status, body) = get_json(&app, &detail(&bad)).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    let message = body["message"].as_str().unwrap();
    assert!(
        message.contains(&format!("0x{}:0", hex::encode(bad))) && message.contains("4 bytes"),
        "{message}"
    );
}
