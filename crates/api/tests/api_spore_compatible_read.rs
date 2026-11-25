//! Re-sync round C, round 2, R3: the one read reads `SporeData` and
//! `ClusterData` as the Spore and Cluster contracts read them
//! (`from_compatible_slice`): field k is the bytes from offset k to offset
//! k + 1, the last to the total size, and a field beyond the schema is not
//! read. A Spore of four fields whose cluster id field (field 2) is empty is
//! in no cluster, whatever its fourth field holds; a cluster of four fields
//! (name, description, mutant id, one appended) is a cluster. Every route
//! that shows them answers 200, written by the live path block by block and
//! by the bulk sync.

use crate::api_layout_pins::{
    hex32, lock_hash, node_block, plain, typed, Chain, FUND, GENESIS_C, GENESIS_CELLBASE,
    SECONDARY_EPOCH_REWARD,
};
use crate::common::*;
use ckbadger_indexer::rpc::{BlockResponseWithCycles, Script};
use ckbadger_indexer::sync::live_test_support::{restart, write_live_batch};

const HOLDER: u8 = 0x0b;
const CLUSTER: [u8; 32] = [0xa1; 32];
/// Its fourth field names its own id.
const SPORE_NAMING_ITSELF: [u8; 32] = [0xa2; 32];
/// Its fourth field names [`CLUSTER`].
const SPORE_NAMING_THE_CLUSTER: [u8; 32] = [0xa3; 32];

fn spore_type(id: &[u8; 32]) -> Script {
    Script {
        code_hash: ckbadger_indexer::parser::spore::SPORE_CODE_HASH_MAINNET_V2.to_string(),
        hash_type: "data1".to_string(),
        args: hex32(*id),
    }
}

fn cluster_type(id: &[u8; 32]) -> Script {
    Script {
        code_hash: ckbadger_indexer::parser::spore::CLUSTER_CODE_HASH_MAINNET_V2.to_string(),
        hash_type: "data1".to_string(),
        args: hex32(*id),
    }
}

/// The read's 75 bytes (`READ-roundC-0cdf64c1.md`, section 1): `SporeData`
/// of four fields, content type `text/plain`, content `x`, the cluster id
/// field empty, a fourth field a 32-byte `Bytes` of `named`.
fn four_field_spore_data(named: &[u8; 32]) -> Vec<u8> {
    let mut data = hex::decode(
        "4b000000140000002200000027000000270000000a000000746578742f706c61696e010000007820000000",
    )
    .unwrap();
    data.extend_from_slice(named);
    assert_eq!(data.len(), 75);
    data
}

/// The read's 30 bytes: `ClusterData` of four fields, name `a`, an empty
/// description, no mutant id, a fourth field of one byte.
fn four_field_cluster_data() -> Vec<u8> {
    let data = hex::decode(
        [
            "1e000000", "14000000", "19000000", "1d000000", "1d000000", "01000000", "61",
            "00000000", "ff",
        ]
        .concat(),
    )
    .unwrap();
    assert_eq!(data.len(), 30);
    data
}

/// 1: the cluster; 2: the two Spores, in one transaction.
fn chain() -> (Chain, Vec<BlockResponseWithCycles>) {
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let f0 = c.input(GENESIS_CELLBASE, 0);
    let cluster = c.tx(
        0x0101,
        vec![f0],
        vec![
            typed(
                500,
                HOLDER,
                cluster_type(&CLUSTER),
                &four_field_cluster_data(),
            ),
            plain(FUND - 501, 0x20),
        ],
    );
    let b1 = c.block(1, 0, vec![cluster]);
    let f1 = c.input(GENESIS_CELLBASE, 1);
    let spores = c.tx(
        0x0201,
        vec![f1],
        vec![
            typed(
                500,
                HOLDER,
                spore_type(&SPORE_NAMING_ITSELF),
                &four_field_spore_data(&SPORE_NAMING_ITSELF),
            ),
            typed(
                500,
                HOLDER,
                spore_type(&SPORE_NAMING_THE_CLUSTER),
                &four_field_spore_data(&CLUSTER),
            ),
            plain(FUND - 1_001, 0x21),
        ],
    );
    let b2 = c.block(2, 0, vec![spores]);
    (c, vec![genesis, b1, b2])
}

fn stores() -> (
    Arc<CkbadgerStore>,
    Arc<CkbadgerStore>,
    (tempfile::TempDir, tempfile::TempDir),
) {
    let domain_dir = tempfile::tempdir().unwrap();
    let append_dir = tempfile::tempdir().unwrap();
    let domain = Arc::new(CkbadgerStore::open_domain(domain_dir.path()).unwrap());
    let append = Arc::new(CkbadgerStore::open_append_only(append_dir.path()).unwrap());
    domain
        .set_genesis_baseline(&ckbadger_store::GenesisBaseline {
            total_issuance: GENESIS_C as i128,
            burnt: 0,
            virtual_occupied: 0,
        })
        .unwrap();
    domain
        .set_secondary_epoch_reward(SECONDARY_EPOCH_REWARD)
        .unwrap();
    (domain, append, (domain_dir, append_dir))
}

fn names(fields: &serde_json::Value) -> Vec<String> {
    fields
        .as_array()
        .unwrap_or_else(|| panic!("fields: {fields}"))
        .iter()
        .map(|field| field["name"].as_str().unwrap().to_string())
        .collect()
}

/// Every route that shows the cluster or a Spore of the chain: 200, the
/// cluster named `a` with its four fields, each Spore in no cluster with its
/// four fields (the cluster id one empty), the cluster with no item.
async fn assert_answers(app: &axum::Router, chain: &Chain, path: &str) {
    let mut refused = Vec::new();
    let mut get = |status: StatusCode, json: &serde_json::Value, route: &str| {
        if status != StatusCode::OK {
            refused.push(format!("{route}: {status} {json}"));
        }
    };
    let cluster = hex32(CLUSTER);
    let route = format!("/spore/clusters/{cluster}/protocol");
    let (status, protocol) = get_json(app, &route).await;
    get(status, &protocol, &route);
    let route = format!("/assets/objects/{cluster}/items");
    let (status, items) = get_json(app, &route).await;
    get(status, &items, &route);
    let mut spores = Vec::new();
    for id in [SPORE_NAMING_ITSELF, SPORE_NAMING_THE_CLUSTER] {
        let item = format!("/spore/objects/{}", hex32(id));
        let (status, detail) = get_json(app, &item).await;
        get(status, &detail, &item);
        let route = format!("{item}/protocol");
        let (status, spore_protocol) = get_json(app, &route).await;
        get(status, &spore_protocol, &route);
        spores.push((id, detail, spore_protocol));
    }
    let tx = hex32(chain.tx_hash(0x0201));
    let route = format!("/transactions/{tx}/detail");
    let (status, detail) = get_json(app, &route).await;
    get(status, &detail, &route);
    for index in 0..2 {
        let route = format!("/cells/{tx}/{index}");
        let (status, cell) = get_json(app, &route).await;
        get(status, &cell, &route);
    }
    let route = format!("/cells/{}/0", hex32(chain.tx_hash(0x0101)));
    let (status, cluster_cell) = get_json(app, &route).await;
    get(status, &cluster_cell, &route);
    for route in [
        format!("/addresses/{}/cells?limit=100", lock_hash(HOLDER)),
        format!("/addresses/{}/holdings", lock_hash(HOLDER)),
    ] {
        let (status, json) = get_json(app, &route).await;
        get(status, &json, &route);
    }
    assert!(refused.is_empty(), "{path}:\n{}", refused.join("\n"));

    assert_eq!(
        protocol["current"]["decoded"]["name"], "a",
        "{path}: {protocol}"
    );
    assert_eq!(
        names(&protocol["current"]["fields"]),
        ["name", "description", "mutantId", "appendedField3"],
        "{path}: {protocol}"
    );
    assert_eq!(
        items["data"].as_array().map(Vec::len),
        Some(0),
        "{path}: no Spore is in the cluster: {items}"
    );
    for (id, detail, spore_protocol) in &spores {
        let id = hex32(*id);
        assert!(
            detail["clusterId"].is_null(),
            "{path}: Spore {id} is in no cluster: {detail}"
        );
        let fields = &spore_protocol["versions"][0]["fields"];
        assert_eq!(
            names(fields),
            ["contentType", "content", "clusterId", "appendedField3"],
            "{path}: {spore_protocol}"
        );
        assert_eq!(fields[2]["valueHex"], "0x", "{path}: {spore_protocol}");
    }
    for output in detail["outputs"].as_array().unwrap().iter().take(2) {
        assert!(
            output["display"]["collectionId"].is_null(),
            "{path}: {}",
            output["display"]
        );
    }
}

/// The live path writes the chain block by block, then the API answers; the
/// bulk sync builds it, then the API answers.
#[tokio::test]
async fn a_four_field_spore_and_cluster_answer_as_the_contracts_read_them() {
    let (chain, blocks) = chain();
    let node = seed_ckb_chain(&blocks.iter().map(node_block).collect::<Vec<_>>());

    let (domain, append, _dirs) = stores();
    let indexer = restart(domain.clone(), append.clone(), "mainnet").unwrap();
    for (number, block) in blocks.iter().enumerate() {
        write_live_batch(&indexer, vec![block.clone()])
            .await
            .unwrap_or_else(|e| panic!("live block {number}: {e:#}"));
    }
    drop(indexer);
    let app = create_router(test_config_with_ckb_db_path(
        domain,
        append,
        node.path.clone(),
        Some(node.cleanup.clone()),
    ))
    .await;
    assert_answers(&app, &chain, "the live path").await;

    let (domain, append, _bulk_dirs) = stores();
    ckbadger_indexer::sync::bulk_build_node_blocks_into_stores_for_test(&domain, &append, &blocks)
        .unwrap_or_else(|e| panic!("bulk build: {e:#}"));
    let app = create_router(test_config_with_ckb_db_path(
        domain,
        append,
        node.path.clone(),
        Some(node.cleanup.clone()),
    ))
    .await;
    assert_answers(&app, &chain, "the bulk sync").await;
}
