//! Lane J6, second fix round: the transaction detail states each Nervos DAO cell's phase as its own
//! data states it (RFC 0023, `docs/DAO_CALCULATIONS.md`): 8 zero bytes a deposit, 8 other bytes a
//! withdrawing cell naming its deposit's block. The page pairs a withdrawing output with the deposit
//! input at its index by it (the DAO's own pairing): with the class alone (`cellType:
//! "nervos-dao"`), a deposit becoming a request reads like a withdrawing cell completed beside a new
//! deposit of the same capacity at the same index. Both stand in one transaction here.
use crate::common::*;
use ckb_types::{
    bytes::Bytes,
    core::{BlockBuilder, EpochNumberWithFraction, TransactionBuilder},
    packed,
    prelude::*,
};
use ckbadger_indexer::parser::registry::{ProtocolScript, PROTOCOL_REGISTRY};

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

/// A block of three transactions: `deposits` creates a deposit cell, a withdrawing cell (of the
/// deposit made at block 5) and a plain cell; `mixed` spends them: the deposit becomes a request
/// at output 0 (its deposit's block, 7, in the data), the withdrawing cell is completed beside a
/// NEW deposit of the same capacity at output 1, the plain cell pays; `bad` creates a cell under
/// the Nervos DAO type whose data is 4 bytes.
async fn dao_phase_fixture() -> (axum::Router, [u8; 32], [u8; 32], [u8; 32]) {
    let store = test_store();
    seed_genesis_baseline(&store);
    let deposit_data = vec![0u8; 8];
    let withdrawing_data = 5u64.to_le_bytes().to_vec();
    let deposits = TransactionBuilder::default()
        .outputs(vec![
            output(true, CAPACITY),
            output(true, CAPACITY),
            output(false, 10_000_000_000),
        ])
        .outputs_data(vec![
            Bytes::from(deposit_data.clone()).pack(),
            Bytes::from(withdrawing_data.clone()).pack(),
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
            Bytes::from(7u64.to_le_bytes().to_vec()).pack(),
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
    let block = BlockBuilder::default()
        .number(7u64.pack())
        .epoch(EpochNumberWithFraction::new(1, 0, 1800).pack())
        .transaction(deposits)
        .transaction(mixed)
        .transaction(bad)
        .build();
    let block_hash: [u8; 32] = block.hash().unpack();
    let chain = seed_ckb_chain(&[block]);
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(
        7,
        &CachedBlockHeader {
            hash: block_hash.to_vec(),
            timestamp: 1_700_000_000_000,
            epoch_number: 1,
            epoch_index: 0,
            epoch_length: 1800,
            dao: vec![0; 32],
            transactions_count: 3,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0x1e083126,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1_700_000_000_000,
        },
    );
    for (index, (hash, inputs, outputs)) in
        [(deposits_hash, 0, 3), (mixed_hash, 3, 3), (bad_hash, 0, 1)]
            .into_iter()
            .enumerate()
    {
        batch.put_tx_hash_map(&hash, 7, index as i32);
        batch.put_tx_index(
            7,
            index as i32,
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
    // `deposits`' cells are consumed by `mixed` at (7, 1); `mixed`'s by a transaction at (8, 0)
    for (i, (dao, capacity)) in [(true, CAPACITY), (true, CAPACITY), (false, 10_000_000_000)]
        .into_iter()
        .enumerate()
    {
        let size = if dao { 8 } else { 0 };
        batch.put_consumed_cell(
            &deposits_hash,
            i as i16,
            &cell(dao, capacity, size),
            7,
            7,
            1,
        );
        batch.put_consumed_cell(&mixed_hash, i as i16, &cell(dao, capacity, size), 7, 8, 0);
    }
    batch.put_consumed_cell(&bad_hash, 0, &cell(true, CAPACITY, 4), 7, 8, 0);
    seed_tx_at(&mut batch, &[0x99; 32], 8, 0);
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

#[tokio::test]
async fn transaction_detail_states_each_nervos_dao_cells_phase_from_its_data() {
    let (app, deposits, mixed, _) = dao_phase_fixture().await;
    let deposit = serde_json::json!({ "phase": "deposit" });
    let withdrawing =
        |block: &str| serde_json::json!({ "phase": "withdrawing", "depositBlock": block });

    // a deposit and a withdrawing cell created; a plain cell has no phase (absent, not null)
    let (status, body) = get_json(&app, &detail(&deposits)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["outputs"][0]["daoPhase"], deposit, "{body}");
    assert_eq!(body["outputs"][1]["daoPhase"], withdrawing("5"));
    assert!(body["outputs"][2].get("daoPhase").is_none(), "{body}");

    // a request beside a completed withdrawal and a new deposit of the same capacity at a paired
    // index: the inputs read from the cells' own data, the outputs from the transaction's
    let (status, body) = get_json(&app, &detail(&mixed)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["inputs"][0]["daoPhase"], deposit, "{body}");
    assert_eq!(body["inputs"][1]["daoPhase"], withdrawing("5"));
    assert!(body["inputs"][2].get("daoPhase").is_none(), "{body}");
    assert_eq!(body["outputs"][0]["daoPhase"], withdrawing("7"));
    assert_eq!(body["outputs"][1]["daoPhase"], deposit);
    assert!(body["outputs"][2].get("daoPhase").is_none(), "{body}");
    // the class is unchanged: every Nervos DAO cell is "nervos-dao" whatever its phase
    for side in ["inputs", "outputs"] {
        for i in 0..2 {
            assert_eq!(body[side][i]["cellType"], "nervos-dao", "{body}");
        }
    }
}

#[tokio::test]
async fn transaction_detail_refuses_a_nervos_dao_cell_whose_data_is_not_8_bytes() {
    let (app, _, _, bad) = dao_phase_fixture().await;
    let (status, body) = get_json(&app, &detail(&bad)).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    let message = body["message"].as_str().unwrap();
    assert!(
        message.contains(&format!("0x{}:0", hex::encode(bad))) && message.contains("4 bytes"),
        "{message}"
    );
}
