//! Store refactor lane C (pointer keys): the exact bytes of one row of every
//! domain column family whose key or value layout the lane changes, written
//! through the real live path from the rollback property's protocol chain.
//! A layout change shows up here as a changed expected row, so the diff of a
//! layout commit carries the before → after bytes.

use std::collections::BTreeMap;

use ckbadger_store::keys;

use crate::rollback_property::{open_stores, protocol_chain, single_block_plan, sync_prefix};

/// How a row is chosen in its column family.
enum Pick {
    /// The first row in key order.
    First,
    /// The row at this key.
    Key(Vec<u8>),
}

fn picks() -> Vec<(&'static str, Pick)> {
    vec![
        (ckbadger_store::CF_CONSUMED_CELLS, Pick::First),
        (ckbadger_store::CF_ADDR_TXS, Pick::First),
        (ckbadger_store::CF_ADDR_TXS_BY_PREFIX, Pick::First),
        (ckbadger_store::CF_TX_ACTIONS, Pick::First),
        (ckbadger_store::CF_OBJECT_COLLECTION_ACTIVITIES, Pick::First),
        (
            ckbadger_store::CF_IDENTITY_COLLECTION_ACTIVITIES,
            Pick::First,
        ),
        (
            ckbadger_store::CF_BLOCK_HEADERS,
            Pick::Key(keys::encode_block_num(1).to_vec()),
        ),
        (ckbadger_store::CF_ADDR_BALANCE, Pick::First),
        (
            ckbadger_store::CF_TX_INDEX,
            Pick::Key(keys::encode_tx_slot_key(1, 1)),
        ),
    ]
}

/// The store layout the rows below are pinned at. A row-format change re-pins
/// a row here and raises `ckbadger_store::STORE_LAYOUT` in the same commit
/// (a store re-synced by the old format must be refused): change both
/// together (resync fix round, tests report NOTE-7). Layout 9 (lane "scripts
/// list") changes the values of `cell_by_data_hash` and
/// `live_code_cells_by_type`, neither pinned here (their bytes are pinned by
/// the codecs' own tests, `ckbadger_store::code_cells`, and the bulk / live
/// parity tests); the rows below are unchanged. Layout 10 (lane "compatible
/// amount") changes what a bulk sync writes for an xUDT-compatible token, not
/// a row format; re-pinned on purpose from 9, the rows below unchanged. Layout
/// 11 (lane "token row and delta order") changes which block the LIVE path
/// gives a token its row in, what reaches a stored row, and the order of a
/// party's token deltas inside a `tx_actions` row; and, since the lane's
/// round 5, the format of an item delta's amount in a `tx_actions` row and
/// of a `token_transfers` row's amount (compact). Re-pinned on purpose from
/// 10. The rows below are unchanged: the `tx_actions` row picked here holds
/// no item delta, and `token_transfers` is not among the picks (the two
/// formats are pinned byte for byte by the store's
/// `a_token_delta_and_a_transfer_row_hold_their_sum_compact_and_exact`).
/// Layout 12 (lane "token metadata one rule") changes what a `tokens` row
/// says of its token's on-chain metadata (one binding, whole, from the
/// token's first block), not a row format; re-pinned on purpose from 11, the
/// rows below unchanged (no `tokens` row is among the picks). Layout 13
/// (re-sync round B, Fiber by cell) changes the key of
/// `fiber_channel_by_commitment` (the commitment out point, 36 bytes, pinned
/// by the store's `test_fiber_channel_by_commitment_lookup`) and what Fiber
/// rows and Fiber actions say; re-pinned on purpose from 12, the rows below
/// unchanged (the protocol chain's Fiber channel tracks no commitment cell,
/// and no Fiber row or action is among the picks). Layout 13 (re-sync round
/// C) also changes which cells have item rows and the unindexed-protocol
/// marker (a cell its protocol's one read cannot read), not a row format;
/// the rows below unchanged by it. Layout 13 (re-sync round D) also keys
/// `identity_data` by the standard and the id (one byte longer: `.bit` 01,
/// `.bit Cell` 02, did:ckb 03, `.cell` 04), keys each identity standard's
/// `object_outpoint_by_id` rows under its own kind (did:ckb 0x06, `.bit Cell`
/// 0x07, `.cell` 0x08; round 2), and changes what a `.bit` account's row
/// says of its witness-stated fields; the codecs are pinned by the store's
/// `keys` tests, the rows below unchanged by it (no identity row or by-id
/// row is among the picks).
const EXPECTED_STORE_LAYOUT: u32 = 13;

/// `(cf, key hex, value hex)` of every pick, as the store holds them now.
const EXPECTED: &[(&str, &str, &str)] = &[
    (
        "activities",
        "7fffffffffffffef7ffffffe",
        // re-pinned on purpose (resync/int, step 2): the one participant spent an input, so its
        // tags carry TAG_INPUT (0x0100, little-endian 00 01); it was 00 00
        // re-pinned on purpose (resync/type-codes, C7): the row ends with its recognised type
        // codes, none in this plain transfer: an empty list's 8-byte length, 00 × 8
        "000000000000000000000000000000000000000000000000010000000000000000000000fbc7a8d1837a80f2eaa9a3ccf371c5e84322df75f15d9f26f5c150090f0cc2b1001f0afaffffffffffffffffffffffff00aade7cffffffff00000000000000000001000000000000000000",
    ),
    (
        "addr_balance",
        "1e2d62803000d30926bfba76bd85e87cd422e837a7778e89ddc2d28df59eef3d",
        "00d70500010900000000000000000000009d966b010000000000000000000000010000000200000000000000020000000000000001000000000000000000000000000000000000000a0000000000000001000000",
    ),
    (
        "addr_txs",
        "1e2d62803000d30926bfba76bd85e87cd422e837a7778e89ddc2d28df59eef3d7ffffffffffffff57ffffffe",
        // re-pinned on purpose (resync/int, step 2): this lock sent, so the row's tags gain
        // TAG_INPUT: 0x0190 (TAG_PROTOCOL | TAG_LOCK_CALL | TAG_INPUT), it was 0x0090
        "003793b1e8ffffff019001",
    ),
    (
        "addr_txs_by_prefix",
        "0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a7ffffffffffffff77ffffffe",
        "0000000000000000041400",
    ),
    (
        "block_headers",
        "0000000000000001",
        "200000000000000001000000000000005b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b40a9aac9a0010000000000000000000001000000080700002000000000000000000050ad321ea12e00ca5babf286230000e40b540200000000407a10f35a00000200000000000000000000007ea9081a0120000000000000002a6dfcd6c13bbd4f8d224f185994a28c4e0b7429e5183983194766b4c8d3242a0040a9aac9a0010000",
    ),
    (
        "consumed_cells",
        "02017a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a0000",
        "0200000000000000060000000000000001000000",
    ),
    (
        "identity_collection_activities",
        "6269745f63656c6c5f636f6c6c656374696f6e5f5f5f5f5f5f5f5f5f5f5f5f5f7ffffffffffffff27ffffffd",
        "010000000000000002000000",
    ),
    (
        "object_collection_activities",
        "11111111111111111111111111111111111111111111111111111111111111117ffffffffffffff47ffffffe",
        "010000000000000002000000",
    ),
    (
        "tx_index",
        "000000000000000100000001",
        "01017a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a0040a9aac9a00100000100020000e1f50500000000d8010000004000",
    ),
];

#[tokio::test]
async fn one_row_of_every_pointer_layout_cf_has_its_pinned_bytes() {
    assert_eq!(
        ckbadger_store::STORE_LAYOUT,
        EXPECTED_STORE_LAYOUT,
        "the pinned rows are layout {EXPECTED_STORE_LAYOUT}'s: a new layout re-reads them (and a \
         re-pinned row raises the layout)"
    );
    let chain = protocol_chain(0);
    let stores = open_stores();
    let plan = single_block_plan(chain.len());
    sync_prefix(&stores, &chain, &plan, 0, chain.len() - 1).await;
    let store = &stores.domain;

    let mut actual = BTreeMap::new();
    for (cf, pick) in picks() {
        let (key, value) = match pick {
            Pick::First => {
                let mut iter = store.iterator_cf(store.cf(cf), rocksdb::IteratorMode::Start);
                let (key, value) = iter
                    .next()
                    .unwrap_or_else(|| panic!("{cf} has no row"))
                    .expect("read row");
                (key.to_vec(), value.to_vec())
            }
            Pick::Key(key) => {
                let value = store
                    .get_cf(store.cf(cf), &key)
                    .expect("read row")
                    .unwrap_or_else(|| panic!("{cf} has no row 0x{}", hex::encode(&key)));
                (key, value)
            }
        };
        actual.insert(cf, (hex::encode(key), hex::encode(value)));
    }

    let expected: BTreeMap<&str, (String, String)> = EXPECTED
        .iter()
        .map(|(cf, key, value)| (*cf, (key.to_string(), value.to_string())))
        .collect();
    if actual != expected {
        let rendered: Vec<String> = actual
            .iter()
            .map(|(cf, (key, value))| {
                format!(
                    "    (\n        \"{cf}\",\n        \"{key}\",\n        \"{value}\",\n    ),"
                )
            })
            .collect();
        panic!(
            "pinned rows differ; the store holds:\n{}",
            rendered.join("\n")
        );
    }
}

/// Fiber's registered pairs on each network, `(code hash, hash type byte,
/// role)`, as the store layout above holds them (re-sync round B, round 2,
/// R2). A Fiber cell's role is decided from its lock pair by the registry of
/// the build that reads it, at the cell's creation and again at its spend; the
/// store's Fiber rows are written under this list. A change to this list is a
/// new `STORE_LAYOUT`: a cell created under the old list would be spent under
/// the new one (a funding cell the old build called ordinary, spent as one
/// that opened a channel), which is the one state the kept errors of the
/// Fiber state machine cannot survive. Change both together, and re-sync.
const EXPECTED_FIBER_PAIRS: &[(&str, &str, u8, &str)] = &[
    // the deployments' Type IDs, each its own network's
    (
        "mainnet",
        "0x2d45c4d3ed3e942f1945386ee82a5d1b7e4bb16d7fe1ab015421174ab747406c",
        1,
        "commitment",
    ),
    (
        "mainnet",
        "0xe45b1f8f21bff23137035a3ab751d75b36a981deec3e7820194b9c042967f4f1",
        1,
        "funding",
    ),
    (
        "testnet",
        "0x6c67887fe201ee0c7853f1682c0b77c0e6214044c156c7558269390a8afa6d7c",
        1,
        "funding",
    ),
    (
        "testnet",
        "0x740dee83f87c6f309824d8fd3fbdd3c8380ee6fc9acc90b1a748438afcdf81d8",
        1,
        "commitment",
    ),
    // the registered binaries, by data, data1 and data2, on both networks
    (
        "mainnet",
        "0x17b1910fbcfdfc146ee2ed05587f0e862b799d33ca3c8e1c52d18f2f67716e47",
        0,
        "funding",
    ),
    (
        "mainnet",
        "0x17b1910fbcfdfc146ee2ed05587f0e862b799d33ca3c8e1c52d18f2f67716e47",
        2,
        "funding",
    ),
    (
        "mainnet",
        "0x17b1910fbcfdfc146ee2ed05587f0e862b799d33ca3c8e1c52d18f2f67716e47",
        4,
        "funding",
    ),
    (
        "mainnet",
        "0x7e35b1d77d1ec4967ff81829f3af9022572ad8ce3197f7b58ea062a09de666df",
        0,
        "commitment",
    ),
    (
        "mainnet",
        "0x7e35b1d77d1ec4967ff81829f3af9022572ad8ce3197f7b58ea062a09de666df",
        2,
        "commitment",
    ),
    (
        "mainnet",
        "0x7e35b1d77d1ec4967ff81829f3af9022572ad8ce3197f7b58ea062a09de666df",
        4,
        "commitment",
    ),
    (
        "testnet",
        "0x17b1910fbcfdfc146ee2ed05587f0e862b799d33ca3c8e1c52d18f2f67716e47",
        0,
        "funding",
    ),
    (
        "testnet",
        "0x17b1910fbcfdfc146ee2ed05587f0e862b799d33ca3c8e1c52d18f2f67716e47",
        2,
        "funding",
    ),
    (
        "testnet",
        "0x17b1910fbcfdfc146ee2ed05587f0e862b799d33ca3c8e1c52d18f2f67716e47",
        4,
        "funding",
    ),
    (
        "testnet",
        "0x7e35b1d77d1ec4967ff81829f3af9022572ad8ce3197f7b58ea062a09de666df",
        0,
        "commitment",
    ),
    (
        "testnet",
        "0x7e35b1d77d1ec4967ff81829f3af9022572ad8ce3197f7b58ea062a09de666df",
        2,
        "commitment",
    ),
    (
        "testnet",
        "0x7e35b1d77d1ec4967ff81829f3af9022572ad8ce3197f7b58ea062a09de666df",
        4,
        "commitment",
    ),
];

#[test]
fn fibers_registered_pairs_are_the_layouts_own() {
    use ckbadger_indexer::parser::registry::{Network, ProtocolScript, PROTOCOL_REGISTRY};
    assert_eq!(
        ckbadger_store::STORE_LAYOUT,
        EXPECTED_STORE_LAYOUT,
        "Fiber's pairs below are layout {EXPECTED_STORE_LAYOUT}'s: a new layout re-reads them"
    );
    let mut actual = std::collections::BTreeSet::new();
    for ((code_hash, hash_type), protocol) in PROTOCOL_REGISTRY
        .protocol_pairs_on(Network::Mainnet)
        .chain(PROTOCOL_REGISTRY.protocol_pairs_on(Network::Testnet))
    {
        let role = match protocol {
            ProtocolScript::FiberFunding => "funding",
            ProtocolScript::FiberCommitment => "commitment",
            _ => continue,
        };
        for (network, name) in [(Network::Mainnet, "mainnet"), (Network::Testnet, "testnet")] {
            if PROTOCOL_REGISTRY.protocol_on(network, code_hash, i16::from(hash_type))
                == Some(protocol)
            {
                actual.insert((
                    name.to_string(),
                    format!("0x{}", hex::encode(code_hash)),
                    hash_type,
                    role.to_string(),
                ));
            }
        }
    }
    let expected: std::collections::BTreeSet<_> = EXPECTED_FIBER_PAIRS
        .iter()
        .map(|(network, code_hash, hash_type, role)| {
            (
                network.to_string(),
                code_hash.to_string(),
                *hash_type,
                role.to_string(),
            )
        })
        .collect();
    assert_eq!(
        actual, expected,
        "Fiber's registered pairs changed: a new STORE_LAYOUT (cells created under the old list \
         would be spent under the new one) and a re-sync"
    );
}
