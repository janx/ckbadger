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

/// Every registered pair of the registry, by network and role, at the layout
/// [`EXPECTED_STORE_LAYOUT`] (re-sync round E, rule 4): `(network, code hash, hash
/// type byte, role)`, the role a protocol's slug, `standard lock {variant}` or
/// `unique cell`.
const EXPECTED_REGISTRY_PAIRS: &[(&str, &str, u8, &str)] = &[
    (
        "mainnet",
        "0x04a2dd40c570d9cbfb8ed71550830d92e2b39b713c1ad2e30d5ad4d1e2f8a72b",
        0,
        "utxoswap-intent-lock",
    ),
    (
        "mainnet",
        "0x04a2dd40c570d9cbfb8ed71550830d92e2b39b713c1ad2e30d5ad4d1e2f8a72b",
        2,
        "utxoswap-intent-lock",
    ),
    (
        "mainnet",
        "0x04a2dd40c570d9cbfb8ed71550830d92e2b39b713c1ad2e30d5ad4d1e2f8a72b",
        4,
        "utxoswap-intent-lock",
    ),
    (
        "mainnet",
        "0x079bb8c1dfb249f60d932f4b1a60fa5cb2a36af3653ac09464f262e2f3f682a9",
        0,
        "did-ckb",
    ),
    (
        "mainnet",
        "0x079bb8c1dfb249f60d932f4b1a60fa5cb2a36af3653ac09464f262e2f3f682a9",
        2,
        "did-ckb",
    ),
    (
        "mainnet",
        "0x079bb8c1dfb249f60d932f4b1a60fa5cb2a36af3653ac09464f262e2f3f682a9",
        4,
        "did-ckb",
    ),
    (
        "mainnet",
        "0x086c8f4e9d4272e3dfbaca399792f730e6604591e87931ee6d67047a3c900879",
        1,
        "dotcell-sale-lock",
    ),
    (
        "mainnet",
        "0x0bbe768b519d8ea7b96d58f1182eb7e6ef96c541fbd9526975077ee09f049058",
        0,
        "spore-cluster",
    ),
    (
        "mainnet",
        "0x0bbe768b519d8ea7b96d58f1182eb7e6ef96c541fbd9526975077ee09f049058",
        2,
        "spore-cluster",
    ),
    (
        "mainnet",
        "0x0bbe768b519d8ea7b96d58f1182eb7e6ef96c541fbd9526975077ee09f049058",
        4,
        "spore-cluster",
    ),
    (
        "mainnet",
        "0x0fb343953ee78c9986b091defb6252154e0bb51044fd2879fde5b27314506111",
        0,
        "standard lock AnyoneCanPay",
    ),
    (
        "mainnet",
        "0x0fb343953ee78c9986b091defb6252154e0bb51044fd2879fde5b27314506111",
        2,
        "standard lock AnyoneCanPay",
    ),
    (
        "mainnet",
        "0x0fb343953ee78c9986b091defb6252154e0bb51044fd2879fde5b27314506111",
        4,
        "standard lock AnyoneCanPay",
    ),
    (
        "mainnet",
        "0x17b1910fbcfdfc146ee2ed05587f0e862b799d33ca3c8e1c52d18f2f67716e47",
        0,
        "fiber-funding-lock",
    ),
    (
        "mainnet",
        "0x17b1910fbcfdfc146ee2ed05587f0e862b799d33ca3c8e1c52d18f2f67716e47",
        2,
        "fiber-funding-lock",
    ),
    (
        "mainnet",
        "0x17b1910fbcfdfc146ee2ed05587f0e862b799d33ca3c8e1c52d18f2f67716e47",
        4,
        "fiber-funding-lock",
    ),
    (
        "mainnet",
        "0x1bf147d1c95a5ad51016bd426c33f364257e685af54df26fc69ec40e3ae267d1",
        0,
        "standard lock Omnilock",
    ),
    (
        "mainnet",
        "0x1bf147d1c95a5ad51016bd426c33f364257e685af54df26fc69ec40e3ae267d1",
        2,
        "standard lock Omnilock",
    ),
    (
        "mainnet",
        "0x1bf147d1c95a5ad51016bd426c33f364257e685af54df26fc69ec40e3ae267d1",
        4,
        "standard lock Omnilock",
    ),
    (
        "mainnet",
        "0x238e74e1d2d5bf8f06f9f4b0bb352c2addd531351a45cfeddf3ff5f6f5662342",
        0,
        "dotcell-price",
    ),
    (
        "mainnet",
        "0x238e74e1d2d5bf8f06f9f4b0bb352c2addd531351a45cfeddf3ff5f6f5662342",
        2,
        "dotcell-price",
    ),
    (
        "mainnet",
        "0x238e74e1d2d5bf8f06f9f4b0bb352c2addd531351a45cfeddf3ff5f6f5662342",
        4,
        "dotcell-price",
    ),
    (
        "mainnet",
        "0x24b04faf80ded836efc05247778eec4ec02548dab6e2012c0107374aa3f68b81",
        1,
        "m-nft-issuer",
    ),
    (
        "mainnet",
        "0x26622198b66240e437e323e0fecf1c26ba3c8c28a45f03ed3ebb9f7f2bdc0055",
        1,
        "stable-pool",
    ),
    (
        "mainnet",
        "0x26a33e0815888a4a0614a0b7d09fa951e0993ff21e55905510104a0b1312032b",
        1,
        "stable-asset",
    ),
    (
        "mainnet",
        "0x2b24f0d644ccbdd77bbf86b27c8cca02efa0ad051e447c212636d9ee7acaaec9",
        1,
        "m-nft",
    ),
    (
        "mainnet",
        "0x2c8c11c985da60b0a330c61a85507416d6382c130ba67f0c47ab071e00aec628",
        0,
        "unique cell",
    ),
    (
        "mainnet",
        "0x2c8c11c985da60b0a330c61a85507416d6382c130ba67f0c47ab071e00aec628",
        2,
        "unique cell",
    ),
    (
        "mainnet",
        "0x2c8c11c985da60b0a330c61a85507416d6382c130ba67f0c47ab071e00aec628",
        4,
        "unique cell",
    ),
    (
        "mainnet",
        "0x2d45c4d3ed3e942f1945386ee82a5d1b7e4bb16d7fe1ab015421174ab747406c",
        1,
        "fiber-commitment-lock",
    ),
    (
        "mainnet",
        "0x31e6376287d223b8c0410d562fb422f04d1d617b2947596a14c3d2efb7218d3a",
        0,
        "ckbfs",
    ),
    (
        "mainnet",
        "0x31e6376287d223b8c0410d562fb422f04d1d617b2947596a14c3d2efb7218d3a",
        2,
        "ckbfs",
    ),
    (
        "mainnet",
        "0x31e6376287d223b8c0410d562fb422f04d1d617b2947596a14c3d2efb7218d3a",
        4,
        "ckbfs",
    ),
    (
        "mainnet",
        "0x3547c9aa563804e47ba3ebd37e6012e447c91a238f7aa71b1a75319f11df060e",
        1,
        "utxoswap-intent-lock",
    ),
    (
        "mainnet",
        "0x36c971b8d41fbd94aabca77dc75e826729ac98447b46f91e00796155dddb0d29",
        0,
        "standard lock DefaultMultisig",
    ),
    (
        "mainnet",
        "0x36c971b8d41fbd94aabca77dc75e826729ac98447b46f91e00796155dddb0d29",
        2,
        "standard lock DefaultMultisig",
    ),
    (
        "mainnet",
        "0x36c971b8d41fbd94aabca77dc75e826729ac98447b46f91e00796155dddb0d29",
        4,
        "standard lock DefaultMultisig",
    ),
    (
        "mainnet",
        "0x3af02bb0be50befa6bb0496442804c5418a1b0a10f415764b613b8c43ef87bbc",
        0,
        "m-nft-issuer",
    ),
    (
        "mainnet",
        "0x3af02bb0be50befa6bb0496442804c5418a1b0a10f415764b613b8c43ef87bbc",
        2,
        "m-nft-issuer",
    ),
    (
        "mainnet",
        "0x3af02bb0be50befa6bb0496442804c5418a1b0a10f415764b613b8c43ef87bbc",
        4,
        "m-nft-issuer",
    ),
    (
        "mainnet",
        "0x43400de165f0821abf63dcac299bbdf7fd73898675ee4ddb099b0a0d8db63bfb",
        0,
        "standard lock DefaultMultisig",
    ),
    (
        "mainnet",
        "0x43400de165f0821abf63dcac299bbdf7fd73898675ee4ddb099b0a0d8db63bfb",
        2,
        "standard lock DefaultMultisig",
    ),
    (
        "mainnet",
        "0x43400de165f0821abf63dcac299bbdf7fd73898675ee4ddb099b0a0d8db63bfb",
        4,
        "standard lock DefaultMultisig",
    ),
    (
        "mainnet",
        "0x48dbf59b4c7ee1547238021b4869bceedf4eea6b43772e5d66ef8865b6ae7212",
        0,
        "simple-udt",
    ),
    (
        "mainnet",
        "0x48dbf59b4c7ee1547238021b4869bceedf4eea6b43772e5d66ef8865b6ae7212",
        2,
        "simple-udt",
    ),
    (
        "mainnet",
        "0x48dbf59b4c7ee1547238021b4869bceedf4eea6b43772e5d66ef8865b6ae7212",
        4,
        "simple-udt",
    ),
    (
        "mainnet",
        "0x4a06164dc34dccade5afe3e847a97b6db743e79f5477fa3295acf02849c5984a",
        1,
        "did-ckb",
    ),
    (
        "mainnet",
        "0x4a4dce1df3dffff7f8b2cd7dff7303df3b6150c9788cb75dcf6747247132b9f5",
        0,
        "spore",
    ),
    (
        "mainnet",
        "0x4a4dce1df3dffff7f8b2cd7dff7303df3b6150c9788cb75dcf6747247132b9f5",
        2,
        "spore",
    ),
    (
        "mainnet",
        "0x4a4dce1df3dffff7f8b2cd7dff7303df3b6150c9788cb75dcf6747247132b9f5",
        4,
        "spore",
    ),
    (
        "mainnet",
        "0x4af7d832e7c328aa4ad6f2deb669743446aea7b9a2f0c25646897501ac4f1ebe",
        0,
        "standard lock JoyId",
    ),
    (
        "mainnet",
        "0x4af7d832e7c328aa4ad6f2deb669743446aea7b9a2f0c25646897501ac4f1ebe",
        2,
        "standard lock JoyId",
    ),
    (
        "mainnet",
        "0x4af7d832e7c328aa4ad6f2deb669743446aea7b9a2f0c25646897501ac4f1ebe",
        4,
        "standard lock JoyId",
    ),
    (
        "mainnet",
        "0x4ed68fcb7eaa4ff78d46a2fad88a32ce9caffd4b96a0a4bba96ff4871f018675",
        1,
        "stable-vault-lock",
    ),
    (
        "mainnet",
        "0x4f170a048198408f4f4d36bdbcddcebe7a0ae85244d3ab08fd40a80cbfc70918",
        1,
        "bit-account",
    ),
    (
        "mainnet",
        "0x50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95",
        0,
        "xudt",
    ),
    (
        "mainnet",
        "0x50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95",
        2,
        "xudt",
    ),
    (
        "mainnet",
        "0x50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95",
        4,
        "xudt",
    ),
    (
        "mainnet",
        "0x50c8623ef5112510ccdf2d8e480d02d0de7288eb9968f8b019817340c3991145",
        0,
        "standard lock DefaultMultisig",
    ),
    (
        "mainnet",
        "0x50c8623ef5112510ccdf2d8e480d02d0de7288eb9968f8b019817340c3991145",
        2,
        "standard lock DefaultMultisig",
    ),
    (
        "mainnet",
        "0x50c8623ef5112510ccdf2d8e480d02d0de7288eb9968f8b019817340c3991145",
        4,
        "standard lock DefaultMultisig",
    ),
    (
        "mainnet",
        "0x56fb632a13abdad7308d2e034baae1cb049e8e8ff23cc7c0b69449f617549733",
        1,
        "stable-intent-lock",
    ),
    (
        "mainnet",
        "0x598d793defef36e2eeba54a9b45130e4ca92822e1d193671f490950c3b856080",
        0,
        "spore-cluster",
    ),
    (
        "mainnet",
        "0x598d793defef36e2eeba54a9b45130e4ca92822e1d193671f490950c3b856080",
        2,
        "spore-cluster",
    ),
    (
        "mainnet",
        "0x598d793defef36e2eeba54a9b45130e4ca92822e1d193671f490950c3b856080",
        4,
        "spore-cluster",
    ),
    (
        "mainnet",
        "0x5c5069eb0857efc65e1bca0c07df34c31663b3622fd3876c876320fc9634e2a8",
        1,
        "standard lock DefaultMultisig",
    ),
    (
        "mainnet",
        "0x5e7a36a77e68eecc013dfa2fe6a23f3b6c344b04005808694ae6dd45eea4cfd5",
        1,
        "simple-udt",
    ),
    (
        "mainnet",
        "0x682a109037de36b54bbc4595c137a0ce644ea9efc2118b3b15e6bf24be12a9d3",
        0,
        "m-nft-class",
    ),
    (
        "mainnet",
        "0x682a109037de36b54bbc4595c137a0ce644ea9efc2118b3b15e6bf24be12a9d3",
        2,
        "m-nft-class",
    ),
    (
        "mainnet",
        "0x682a109037de36b54bbc4595c137a0ce644ea9efc2118b3b15e6bf24be12a9d3",
        4,
        "m-nft-class",
    ),
    (
        "mainnet",
        "0x685a60219309029d01310311dba953d67029170ca4848a4ff638e57002130a0d",
        0,
        "spore",
    ),
    (
        "mainnet",
        "0x685a60219309029d01310311dba953d67029170ca4848a4ff638e57002130a0d",
        2,
        "spore",
    ),
    (
        "mainnet",
        "0x685a60219309029d01310311dba953d67029170ca4848a4ff638e57002130a0d",
        4,
        "spore",
    ),
    (
        "mainnet",
        "0x6b29b6f10346b43c540e53806ba88ba0fe3a0c3a29d7448ef555840c8f8318fa",
        0,
        "standard lock Omnilock",
    ),
    (
        "mainnet",
        "0x6b29b6f10346b43c540e53806ba88ba0fe3a0c3a29d7448ef555840c8f8318fa",
        2,
        "standard lock Omnilock",
    ),
    (
        "mainnet",
        "0x6b29b6f10346b43c540e53806ba88ba0fe3a0c3a29d7448ef555840c8f8318fa",
        4,
        "standard lock Omnilock",
    ),
    (
        "mainnet",
        "0x6c063f012cfdca6beec895974c83bc2f5c89d580b263eb265ee7cdb436c7fb90",
        0,
        "dotcell-price",
    ),
    (
        "mainnet",
        "0x6c063f012cfdca6beec895974c83bc2f5c89d580b263eb265ee7cdb436c7fb90",
        2,
        "dotcell-price",
    ),
    (
        "mainnet",
        "0x6c063f012cfdca6beec895974c83bc2f5c89d580b263eb265ee7cdb436c7fb90",
        4,
        "dotcell-price",
    ),
    (
        "mainnet",
        "0x6fb9173d1dae0d686030ec24889c754d15f18c7e87c7d92c4a1431621054e7b9",
        0,
        "utxoswap-intent-lock",
    ),
    (
        "mainnet",
        "0x6fb9173d1dae0d686030ec24889c754d15f18c7e87c7d92c4a1431621054e7b9",
        2,
        "utxoswap-intent-lock",
    ),
    (
        "mainnet",
        "0x6fb9173d1dae0d686030ec24889c754d15f18c7e87c7d92c4a1431621054e7b9",
        4,
        "utxoswap-intent-lock",
    ),
    (
        "mainnet",
        "0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649",
        0,
        "standard lock DefaultLock",
    ),
    (
        "mainnet",
        "0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649",
        2,
        "standard lock DefaultLock",
    ),
    (
        "mainnet",
        "0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649",
        4,
        "standard lock DefaultLock",
    ),
    (
        "mainnet",
        "0x70d64497a075bd651e98ac030455ea200637ee325a12ad08aff03f1a117e5a62",
        1,
        "btc-time-lock",
    ),
    (
        "mainnet",
        "0x7366a61534fa7c7e6225ecc0d828ea3b5366adec2b58206f2ee84995fe030075",
        0,
        "spore-cluster",
    ),
    (
        "mainnet",
        "0x7366a61534fa7c7e6225ecc0d828ea3b5366adec2b58206f2ee84995fe030075",
        2,
        "spore-cluster",
    ),
    (
        "mainnet",
        "0x7366a61534fa7c7e6225ecc0d828ea3b5366adec2b58206f2ee84995fe030075",
        4,
        "spore-cluster",
    ),
    (
        "mainnet",
        "0x73ece3c1a910e35d06459c934f5d3f2d4e80ed248c6cc2a8ef581ddf714a0332",
        0,
        "stable-intent-lock",
    ),
    (
        "mainnet",
        "0x73ece3c1a910e35d06459c934f5d3f2d4e80ed248c6cc2a8ef581ddf714a0332",
        2,
        "stable-intent-lock",
    ),
    (
        "mainnet",
        "0x73ece3c1a910e35d06459c934f5d3f2d4e80ed248c6cc2a8ef581ddf714a0332",
        4,
        "stable-intent-lock",
    ),
    (
        "mainnet",
        "0x768f306681da232ceb0b94f436c5f813377179762a831c5ad8797bd4fd2d118d",
        0,
        "standard lock Omnilock",
    ),
    (
        "mainnet",
        "0x768f306681da232ceb0b94f436c5f813377179762a831c5ad8797bd4fd2d118d",
        2,
        "standard lock Omnilock",
    ),
    (
        "mainnet",
        "0x768f306681da232ceb0b94f436c5f813377179762a831c5ad8797bd4fd2d118d",
        4,
        "standard lock Omnilock",
    ),
    (
        "mainnet",
        "0x76ed462c0278e2d3f1413ae6ac254210fb72a8cb2f2c87a1d9d5f37d4e06cc27",
        0,
        "dotcell-account",
    ),
    (
        "mainnet",
        "0x76ed462c0278e2d3f1413ae6ac254210fb72a8cb2f2c87a1d9d5f37d4e06cc27",
        2,
        "dotcell-account",
    ),
    (
        "mainnet",
        "0x76ed462c0278e2d3f1413ae6ac254210fb72a8cb2f2c87a1d9d5f37d4e06cc27",
        4,
        "dotcell-account",
    ),
    (
        "mainnet",
        "0x7e1baf1e2c98959b3b2972b57942cd6977afce520551913a6ff4933037848d0a",
        0,
        "standard lock JoyId",
    ),
    (
        "mainnet",
        "0x7e1baf1e2c98959b3b2972b57942cd6977afce520551913a6ff4933037848d0a",
        2,
        "standard lock JoyId",
    ),
    (
        "mainnet",
        "0x7e1baf1e2c98959b3b2972b57942cd6977afce520551913a6ff4933037848d0a",
        4,
        "standard lock JoyId",
    ),
    (
        "mainnet",
        "0x7e35b1d77d1ec4967ff81829f3af9022572ad8ce3197f7b58ea062a09de666df",
        0,
        "fiber-commitment-lock",
    ),
    (
        "mainnet",
        "0x7e35b1d77d1ec4967ff81829f3af9022572ad8ce3197f7b58ea062a09de666df",
        2,
        "fiber-commitment-lock",
    ),
    (
        "mainnet",
        "0x7e35b1d77d1ec4967ff81829f3af9022572ad8ce3197f7b58ea062a09de666df",
        4,
        "fiber-commitment-lock",
    ),
    (
        "mainnet",
        "0x82d76d1b75fe2fd9a27dfbaa65a039221a380d76c926f378d3f81cf3e7e13f2e",
        1,
        "nervos-dao",
    ),
    (
        "mainnet",
        "0x8b800e1c5bd79129745939a1b5a8f382d55fe83ef41a9202f64d29287585b150",
        0,
        "dotcell-account",
    ),
    (
        "mainnet",
        "0x8b800e1c5bd79129745939a1b5a8f382d55fe83ef41a9202f64d29287585b150",
        2,
        "dotcell-account",
    ),
    (
        "mainnet",
        "0x8b800e1c5bd79129745939a1b5a8f382d55fe83ef41a9202f64d29287585b150",
        4,
        "dotcell-account",
    ),
    (
        "mainnet",
        "0x94a0675388999ac5eaa7d1b7497fd989f712d2c15a021e61c5848ec4f5e999cf",
        0,
        "stable-asset",
    ),
    (
        "mainnet",
        "0x94a0675388999ac5eaa7d1b7497fd989f712d2c15a021e61c5848ec4f5e999cf",
        2,
        "stable-asset",
    ),
    (
        "mainnet",
        "0x94a0675388999ac5eaa7d1b7497fd989f712d2c15a021e61c5848ec4f5e999cf",
        4,
        "stable-asset",
    ),
    (
        "mainnet",
        "0x97bf5f760cf72f918f13704d7184933b79d4ddc1fd85075762373e531152d4f9",
        1,
        "dotcell-price",
    ),
    (
        "mainnet",
        "0x9b819793a64463aed77c615d6cb226eea5487ccfc0783043a587254cda2b6f26",
        1,
        "standard lock Omnilock",
    ),
    (
        "mainnet",
        "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8",
        1,
        "standard lock DefaultLock",
    ),
    (
        "mainnet",
        "0x9cf12a6d0977e9e4aeec138ce2eb5b5ffa4ba0a659f119d773690a66d7d3665e",
        0,
        "stable-pool",
    ),
    (
        "mainnet",
        "0x9cf12a6d0977e9e4aeec138ce2eb5b5ffa4ba0a659f119d773690a66d7d3665e",
        2,
        "stable-pool",
    ),
    (
        "mainnet",
        "0x9cf12a6d0977e9e4aeec138ce2eb5b5ffa4ba0a659f119d773690a66d7d3665e",
        4,
        "stable-pool",
    ),
    (
        "mainnet",
        "0x9f0f0ba142b58cba2fe047546cfd8481d5b1769437cd3533e6458b21b61871ab",
        1,
        "dotcell-account-lock",
    ),
    (
        "mainnet",
        "0xa4398768d87bd17aea1361edc3accd6a0117774dc4ebc813bfa173e8ac0d086d",
        1,
        "standard lock Omnilock",
    ),
    (
        "mainnet",
        "0xa46c19f2262abc0d0db0de3952b7477792b36b392645e0f60e74637ae3e3f13b",
        0,
        "dotcell-account-lock",
    ),
    (
        "mainnet",
        "0xa46c19f2262abc0d0db0de3952b7477792b36b392645e0f60e74637ae3e3f13b",
        2,
        "dotcell-account-lock",
    ),
    (
        "mainnet",
        "0xa46c19f2262abc0d0db0de3952b7477792b36b392645e0f60e74637ae3e3f13b",
        4,
        "dotcell-account-lock",
    ),
    (
        "mainnet",
        "0xa8476c83a6752f9894871f780efcc9530d12e392973e9a3e468c4094c71de4d9",
        0,
        "dotcell-sale-lock",
    ),
    (
        "mainnet",
        "0xa8476c83a6752f9894871f780efcc9530d12e392973e9a3e468c4094c71de4d9",
        2,
        "dotcell-sale-lock",
    ),
    (
        "mainnet",
        "0xa8476c83a6752f9894871f780efcc9530d12e392973e9a3e468c4094c71de4d9",
        4,
        "dotcell-sale-lock",
    ),
    (
        "mainnet",
        "0xa862f491d2ebe8a13c0a3cd677c18223090fa534e3799e63698bda8815864da4",
        0,
        "stable-vault-lock",
    ),
    (
        "mainnet",
        "0xa862f491d2ebe8a13c0a3cd677c18223090fa534e3799e63698bda8815864da4",
        2,
        "stable-vault-lock",
    ),
    (
        "mainnet",
        "0xa862f491d2ebe8a13c0a3cd677c18223090fa534e3799e63698bda8815864da4",
        4,
        "stable-vault-lock",
    ),
    (
        "mainnet",
        "0xb274adecfb9c1cc07838359fabff1956bbe202239e77961b84aa617758ec7337",
        0,
        "m-nft-issuer",
    ),
    (
        "mainnet",
        "0xb274adecfb9c1cc07838359fabff1956bbe202239e77961b84aa617758ec7337",
        2,
        "m-nft-issuer",
    ),
    (
        "mainnet",
        "0xb274adecfb9c1cc07838359fabff1956bbe202239e77961b84aa617758ec7337",
        4,
        "m-nft-issuer",
    ),
    (
        "mainnet",
        "0xb5d13ffe0547c78021c01fe24dce2e959a1ed8edbca3cb93dd2e9f57fb56d695",
        0,
        "ckbfs",
    ),
    (
        "mainnet",
        "0xb5d13ffe0547c78021c01fe24dce2e959a1ed8edbca3cb93dd2e9f57fb56d695",
        2,
        "ckbfs",
    ),
    (
        "mainnet",
        "0xb5d13ffe0547c78021c01fe24dce2e959a1ed8edbca3cb93dd2e9f57fb56d695",
        4,
        "ckbfs",
    ),
    (
        "mainnet",
        "0xbbad126377d45f90a8ee120da988a2d7332c78ba8fd679aab478a19d6c133494",
        0,
        "spore",
    ),
    (
        "mainnet",
        "0xbbad126377d45f90a8ee120da988a2d7332c78ba8fd679aab478a19d6c133494",
        2,
        "spore",
    ),
    (
        "mainnet",
        "0xbbad126377d45f90a8ee120da988a2d7332c78ba8fd679aab478a19d6c133494",
        4,
        "spore",
    ),
    (
        "mainnet",
        "0xbc6c568a1a0d0a09f6844dc9d74ddb4343c32143ff25f727c59edf4fb72d6936",
        1,
        "rgb",
    ),
    (
        "mainnet",
        "0xbf43c3602455798c1a61a596e0d95278864c552fafe231c063b3fabf97a8febc",
        1,
        "standard lock PwLock",
    ),
    (
        "mainnet",
        "0xbfa35a9c38a676682b65ade8f02be164d48632281477e36f8dc2f41f79e56bfc",
        1,
        "xudt",
    ),
    (
        "mainnet",
        "0xc9aa394982bf0b7b1f8b19fbbbae42a5437516f8d908c84e87778eb19cd95125",
        0,
        "m-nft-class",
    ),
    (
        "mainnet",
        "0xc9aa394982bf0b7b1f8b19fbbbae42a5437516f8d908c84e87778eb19cd95125",
        2,
        "m-nft-class",
    ),
    (
        "mainnet",
        "0xc9aa394982bf0b7b1f8b19fbbbae42a5437516f8d908c84e87778eb19cd95125",
        4,
        "m-nft-class",
    ),
    (
        "mainnet",
        "0xcc2518c2c1384f2473c96f63c4e74074984296f358512ee7f54c848d4c135040",
        0,
        "unique cell",
    ),
    (
        "mainnet",
        "0xcc2518c2c1384f2473c96f63c4e74074984296f358512ee7f54c848d4c135040",
        2,
        "unique cell",
    ),
    (
        "mainnet",
        "0xcc2518c2c1384f2473c96f63c4e74074984296f358512ee7f54c848d4c135040",
        4,
        "unique cell",
    ),
    (
        "mainnet",
        "0xcd69ba816f7471e59110058aa37387c362ed9a240cd178f7bb1ecee386cb31e6",
        0,
        "standard lock AnyoneCanPay",
    ),
    (
        "mainnet",
        "0xcd69ba816f7471e59110058aa37387c362ed9a240cd178f7bb1ecee386cb31e6",
        2,
        "standard lock AnyoneCanPay",
    ),
    (
        "mainnet",
        "0xcd69ba816f7471e59110058aa37387c362ed9a240cd178f7bb1ecee386cb31e6",
        4,
        "standard lock AnyoneCanPay",
    ),
    (
        "mainnet",
        "0xcf4b06e9c835577803152da1974ee7e413a4b29518ea4bddec10a585b8f4cab3",
        0,
        "m-nft",
    ),
    (
        "mainnet",
        "0xcf4b06e9c835577803152da1974ee7e413a4b29518ea4bddec10a585b8f4cab3",
        2,
        "m-nft",
    ),
    (
        "mainnet",
        "0xcf4b06e9c835577803152da1974ee7e413a4b29518ea4bddec10a585b8f4cab3",
        4,
        "m-nft",
    ),
    (
        "mainnet",
        "0xcfba73b58b6f30e70caed8a999748781b164ef9a1e218424a6fb55ebf641cb33",
        1,
        "bit-cell",
    ),
    (
        "mainnet",
        "0xd00c84f0ec8fd441c38bc3f87a371f547190f2fcff88e642bc5bf54b9e318323",
        1,
        "standard lock JoyId",
    ),
    (
        "mainnet",
        "0xd1a9f877aed3f5e07cb9c52b61ab96d06f250ae6883cc7f0a2423db0976fc821",
        1,
        "standard lock DefaultMultisig",
    ),
    (
        "mainnet",
        "0xd2c0f2f621a337007e046f0ed65f8fe29112c32a00ea1e43c2f8059fd42ca6d7",
        0,
        "standard lock JoyId",
    ),
    (
        "mainnet",
        "0xd2c0f2f621a337007e046f0ed65f8fe29112c32a00ea1e43c2f8059fd42ca6d7",
        2,
        "standard lock JoyId",
    ),
    (
        "mainnet",
        "0xd2c0f2f621a337007e046f0ed65f8fe29112c32a00ea1e43c2f8059fd42ca6d7",
        4,
        "standard lock JoyId",
    ),
    (
        "mainnet",
        "0xd369597ff47f29fbc0d47d2e3775370d1250b85140c670e4718af712983a2354",
        1,
        "standard lock AnyoneCanPay",
    ),
    (
        "mainnet",
        "0xd51e6eaf48124c601f41abe173f1da550b4cbca9c6a166781906a287abbb3d9a",
        1,
        "m-nft-class",
    ),
    (
        "mainnet",
        "0xd6a5a0edb152e88e8bbc702e164441cb3890fae35da672b408d28ca9a1bde3ee",
        0,
        "standard lock PwLock",
    ),
    (
        "mainnet",
        "0xd6a5a0edb152e88e8bbc702e164441cb3890fae35da672b408d28ca9a1bde3ee",
        2,
        "standard lock PwLock",
    ),
    (
        "mainnet",
        "0xd6a5a0edb152e88e8bbc702e164441cb3890fae35da672b408d28ca9a1bde3ee",
        4,
        "standard lock PwLock",
    ),
    (
        "mainnet",
        "0xd96cee56727a2bb9a21408c154d278df5095fb4b4dcfd50516156424479bfe54",
        1,
        "dotcell-account",
    ),
    (
        "mainnet",
        "0xe1e354d6d643ad42724d40967e334984534e0367405c5ae42a9d7d63d77df419",
        0,
        "simple-udt",
    ),
    (
        "mainnet",
        "0xe1e354d6d643ad42724d40967e334984534e0367405c5ae42a9d7d63d77df419",
        2,
        "simple-udt",
    ),
    (
        "mainnet",
        "0xe1e354d6d643ad42724d40967e334984534e0367405c5ae42a9d7d63d77df419",
        4,
        "simple-udt",
    ),
    (
        "mainnet",
        "0xe45b1f8f21bff23137035a3ab751d75b36a981deec3e7820194b9c042967f4f1",
        1,
        "fiber-funding-lock",
    ),
    (
        "mainnet",
        "0xec32ad0c478ab011f9d089a900f3d06c91338a1954e45d9d8152c74859f99945",
        0,
        "stable-asset",
    ),
    (
        "mainnet",
        "0xec32ad0c478ab011f9d089a900f3d06c91338a1954e45d9d8152c74859f99945",
        2,
        "stable-asset",
    ),
    (
        "mainnet",
        "0xec32ad0c478ab011f9d089a900f3d06c91338a1954e45d9d8152c74859f99945",
        4,
        "stable-asset",
    ),
    (
        "mainnet",
        "0xeffe377419256d150d68368d7cb5731edad39d1805a8c2c73ce8e9615b9f9878",
        0,
        "standard lock PwLock",
    ),
    (
        "mainnet",
        "0xeffe377419256d150d68368d7cb5731edad39d1805a8c2c73ce8e9615b9f9878",
        2,
        "standard lock PwLock",
    ),
    (
        "mainnet",
        "0xeffe377419256d150d68368d7cb5731edad39d1805a8c2c73ce8e9615b9f9878",
        4,
        "standard lock PwLock",
    ),
    (
        "mainnet",
        "0xf1160f64a82e3509211b2903fc54f9f15cbdc4758d058f107608d30727072a93",
        0,
        "dotcell-sale-lock",
    ),
    (
        "mainnet",
        "0xf1160f64a82e3509211b2903fc54f9f15cbdc4758d058f107608d30727072a93",
        2,
        "dotcell-sale-lock",
    ),
    (
        "mainnet",
        "0xf1160f64a82e3509211b2903fc54f9f15cbdc4758d058f107608d30727072a93",
        4,
        "dotcell-sale-lock",
    ),
    (
        "mainnet",
        "0xf18e295b6a9286108639df659b822b1cc75216776df3d52ac9ed11a1dadadee5",
        0,
        "standard lock Omnilock",
    ),
    (
        "mainnet",
        "0xf18e295b6a9286108639df659b822b1cc75216776df3d52ac9ed11a1dadadee5",
        2,
        "standard lock Omnilock",
    ),
    (
        "mainnet",
        "0xf18e295b6a9286108639df659b822b1cc75216776df3d52ac9ed11a1dadadee5",
        4,
        "standard lock Omnilock",
    ),
    (
        "mainnet",
        "0xf677aac8b653741126c760f1c76a24bd9f49e01949cb68f67f998cf62ac350df",
        0,
        "m-nft",
    ),
    (
        "mainnet",
        "0xf677aac8b653741126c760f1c76a24bd9f49e01949cb68f67f998cf62ac350df",
        2,
        "m-nft",
    ),
    (
        "mainnet",
        "0xf677aac8b653741126c760f1c76a24bd9f49e01949cb68f67f998cf62ac350df",
        4,
        "m-nft",
    ),
    (
        "mainnet",
        "0xf86bdba9ff22b5018dcb90a22cdb3720cd5ea8868ab94959ac8146a6789aae30",
        0,
        "dotcell-account",
    ),
    (
        "mainnet",
        "0xf86bdba9ff22b5018dcb90a22cdb3720cd5ea8868ab94959ac8146a6789aae30",
        2,
        "dotcell-account",
    ),
    (
        "mainnet",
        "0xf86bdba9ff22b5018dcb90a22cdb3720cd5ea8868ab94959ac8146a6789aae30",
        4,
        "dotcell-account",
    ),
    (
        "testnet",
        "0x00cdf8fab0f8ac638758ebf5ea5e4052b1d71e8a77b9f43139718621f6849326",
        1,
        "btc-time-lock",
    ),
    (
        "testnet",
        "0x04a2dd40c570d9cbfb8ed71550830d92e2b39b713c1ad2e30d5ad4d1e2f8a72b",
        0,
        "utxoswap-intent-lock",
    ),
    (
        "testnet",
        "0x04a2dd40c570d9cbfb8ed71550830d92e2b39b713c1ad2e30d5ad4d1e2f8a72b",
        2,
        "utxoswap-intent-lock",
    ),
    (
        "testnet",
        "0x04a2dd40c570d9cbfb8ed71550830d92e2b39b713c1ad2e30d5ad4d1e2f8a72b",
        4,
        "utxoswap-intent-lock",
    ),
    (
        "testnet",
        "0x079bb8c1dfb249f60d932f4b1a60fa5cb2a36af3653ac09464f262e2f3f682a9",
        0,
        "did-ckb",
    ),
    (
        "testnet",
        "0x079bb8c1dfb249f60d932f4b1a60fa5cb2a36af3653ac09464f262e2f3f682a9",
        2,
        "did-ckb",
    ),
    (
        "testnet",
        "0x079bb8c1dfb249f60d932f4b1a60fa5cb2a36af3653ac09464f262e2f3f682a9",
        4,
        "did-ckb",
    ),
    (
        "testnet",
        "0x095b8c0b4e51a45f953acd1fcd1e39489f2675b4bc94e7af27bb38958790e3fc",
        1,
        "m-nft-class",
    ),
    (
        "testnet",
        "0x0b1f412fbae26853ff7d082d422c2bdd9e2ff94ee8aaec11240a5b34cc6e890f",
        1,
        "bit-cell",
    ),
    (
        "testnet",
        "0x0bbe768b519d8ea7b96d58f1182eb7e6ef96c541fbd9526975077ee09f049058",
        0,
        "spore-cluster",
    ),
    (
        "testnet",
        "0x0bbe768b519d8ea7b96d58f1182eb7e6ef96c541fbd9526975077ee09f049058",
        2,
        "spore-cluster",
    ),
    (
        "testnet",
        "0x0bbe768b519d8ea7b96d58f1182eb7e6ef96c541fbd9526975077ee09f049058",
        4,
        "spore-cluster",
    ),
    (
        "testnet",
        "0x0fb343953ee78c9986b091defb6252154e0bb51044fd2879fde5b27314506111",
        0,
        "standard lock AnyoneCanPay",
    ),
    (
        "testnet",
        "0x0fb343953ee78c9986b091defb6252154e0bb51044fd2879fde5b27314506111",
        2,
        "standard lock AnyoneCanPay",
    ),
    (
        "testnet",
        "0x0fb343953ee78c9986b091defb6252154e0bb51044fd2879fde5b27314506111",
        4,
        "standard lock AnyoneCanPay",
    ),
    (
        "testnet",
        "0x1106d9eaccde0995a7e07e80dd0ce7509f21752538dfdd1ee2526d24574846b1",
        1,
        "bit-account",
    ),
    (
        "testnet",
        "0x1142755a044bf2ee358cba9f2da187ce928c91cd4dc8692ded0337efa677d21a",
        1,
        "stable-asset",
    ),
    (
        "testnet",
        "0x17b1910fbcfdfc146ee2ed05587f0e862b799d33ca3c8e1c52d18f2f67716e47",
        0,
        "fiber-funding-lock",
    ),
    (
        "testnet",
        "0x17b1910fbcfdfc146ee2ed05587f0e862b799d33ca3c8e1c52d18f2f67716e47",
        2,
        "fiber-funding-lock",
    ),
    (
        "testnet",
        "0x17b1910fbcfdfc146ee2ed05587f0e862b799d33ca3c8e1c52d18f2f67716e47",
        4,
        "fiber-funding-lock",
    ),
    (
        "testnet",
        "0x1bf147d1c95a5ad51016bd426c33f364257e685af54df26fc69ec40e3ae267d1",
        0,
        "standard lock Omnilock",
    ),
    (
        "testnet",
        "0x1bf147d1c95a5ad51016bd426c33f364257e685af54df26fc69ec40e3ae267d1",
        2,
        "standard lock Omnilock",
    ),
    (
        "testnet",
        "0x1bf147d1c95a5ad51016bd426c33f364257e685af54df26fc69ec40e3ae267d1",
        4,
        "standard lock Omnilock",
    ),
    (
        "testnet",
        "0x238e74e1d2d5bf8f06f9f4b0bb352c2addd531351a45cfeddf3ff5f6f5662342",
        0,
        "dotcell-price",
    ),
    (
        "testnet",
        "0x238e74e1d2d5bf8f06f9f4b0bb352c2addd531351a45cfeddf3ff5f6f5662342",
        2,
        "dotcell-price",
    ),
    (
        "testnet",
        "0x238e74e1d2d5bf8f06f9f4b0bb352c2addd531351a45cfeddf3ff5f6f5662342",
        4,
        "dotcell-price",
    ),
    (
        "testnet",
        "0x25c29dc317811a6f6f3985a7a9ebc4838bd388d19d0feeecf0bcd60f6c0975bb",
        1,
        "xudt",
    ),
    (
        "testnet",
        "0x2c8c11c985da60b0a330c61a85507416d6382c130ba67f0c47ab071e00aec628",
        0,
        "unique cell",
    ),
    (
        "testnet",
        "0x2c8c11c985da60b0a330c61a85507416d6382c130ba67f0c47ab071e00aec628",
        2,
        "unique cell",
    ),
    (
        "testnet",
        "0x2c8c11c985da60b0a330c61a85507416d6382c130ba67f0c47ab071e00aec628",
        4,
        "unique cell",
    ),
    (
        "testnet",
        "0x31e6376287d223b8c0410d562fb422f04d1d617b2947596a14c3d2efb7218d3a",
        0,
        "ckbfs",
    ),
    (
        "testnet",
        "0x31e6376287d223b8c0410d562fb422f04d1d617b2947596a14c3d2efb7218d3a",
        2,
        "ckbfs",
    ),
    (
        "testnet",
        "0x31e6376287d223b8c0410d562fb422f04d1d617b2947596a14c3d2efb7218d3a",
        4,
        "ckbfs",
    ),
    (
        "testnet",
        "0x3419a1c09eb2567f6552ee7a8ecffd64155cffe0f1796e6e61ec088d740c1356",
        1,
        "standard lock AnyoneCanPay",
    ),
    (
        "testnet",
        "0x36c971b8d41fbd94aabca77dc75e826729ac98447b46f91e00796155dddb0d29",
        0,
        "standard lock DefaultMultisig",
    ),
    (
        "testnet",
        "0x36c971b8d41fbd94aabca77dc75e826729ac98447b46f91e00796155dddb0d29",
        2,
        "standard lock DefaultMultisig",
    ),
    (
        "testnet",
        "0x36c971b8d41fbd94aabca77dc75e826729ac98447b46f91e00796155dddb0d29",
        4,
        "standard lock DefaultMultisig",
    ),
    (
        "testnet",
        "0x3af02bb0be50befa6bb0496442804c5418a1b0a10f415764b613b8c43ef87bbc",
        0,
        "m-nft-issuer",
    ),
    (
        "testnet",
        "0x3af02bb0be50befa6bb0496442804c5418a1b0a10f415764b613b8c43ef87bbc",
        2,
        "m-nft-issuer",
    ),
    (
        "testnet",
        "0x3af02bb0be50befa6bb0496442804c5418a1b0a10f415764b613b8c43ef87bbc",
        4,
        "m-nft-issuer",
    ),
    (
        "testnet",
        "0x43400de165f0821abf63dcac299bbdf7fd73898675ee4ddb099b0a0d8db63bfb",
        0,
        "standard lock DefaultMultisig",
    ),
    (
        "testnet",
        "0x43400de165f0821abf63dcac299bbdf7fd73898675ee4ddb099b0a0d8db63bfb",
        2,
        "standard lock DefaultMultisig",
    ),
    (
        "testnet",
        "0x43400de165f0821abf63dcac299bbdf7fd73898675ee4ddb099b0a0d8db63bfb",
        4,
        "standard lock DefaultMultisig",
    ),
    (
        "testnet",
        "0x48dbf59b4c7ee1547238021b4869bceedf4eea6b43772e5d66ef8865b6ae7212",
        0,
        "simple-udt",
    ),
    (
        "testnet",
        "0x48dbf59b4c7ee1547238021b4869bceedf4eea6b43772e5d66ef8865b6ae7212",
        2,
        "simple-udt",
    ),
    (
        "testnet",
        "0x48dbf59b4c7ee1547238021b4869bceedf4eea6b43772e5d66ef8865b6ae7212",
        4,
        "simple-udt",
    ),
    (
        "testnet",
        "0x498ab6b49b6b25b3c47fcea74bd8a4447bc4efda6417809152a846e058ad0ae4",
        1,
        "dotcell-sale-lock",
    ),
    (
        "testnet",
        "0x4a4dce1df3dffff7f8b2cd7dff7303df3b6150c9788cb75dcf6747247132b9f5",
        0,
        "spore",
    ),
    (
        "testnet",
        "0x4a4dce1df3dffff7f8b2cd7dff7303df3b6150c9788cb75dcf6747247132b9f5",
        2,
        "spore",
    ),
    (
        "testnet",
        "0x4a4dce1df3dffff7f8b2cd7dff7303df3b6150c9788cb75dcf6747247132b9f5",
        4,
        "spore",
    ),
    (
        "testnet",
        "0x4af7d832e7c328aa4ad6f2deb669743446aea7b9a2f0c25646897501ac4f1ebe",
        0,
        "standard lock JoyId",
    ),
    (
        "testnet",
        "0x4af7d832e7c328aa4ad6f2deb669743446aea7b9a2f0c25646897501ac4f1ebe",
        2,
        "standard lock JoyId",
    ),
    (
        "testnet",
        "0x4af7d832e7c328aa4ad6f2deb669743446aea7b9a2f0c25646897501ac4f1ebe",
        4,
        "standard lock JoyId",
    ),
    (
        "testnet",
        "0x4e9c30c8d6ce275740fbe69eae49c3d8c213578c5bd066f4938fe3c7dec6e101",
        1,
        "utxoswap-intent-lock",
    ),
    (
        "testnet",
        "0x50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95",
        0,
        "xudt",
    ),
    (
        "testnet",
        "0x50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95",
        2,
        "xudt",
    ),
    (
        "testnet",
        "0x50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95",
        4,
        "xudt",
    ),
    (
        "testnet",
        "0x50c8623ef5112510ccdf2d8e480d02d0de7288eb9968f8b019817340c3991145",
        0,
        "standard lock DefaultMultisig",
    ),
    (
        "testnet",
        "0x50c8623ef5112510ccdf2d8e480d02d0de7288eb9968f8b019817340c3991145",
        2,
        "standard lock DefaultMultisig",
    ),
    (
        "testnet",
        "0x50c8623ef5112510ccdf2d8e480d02d0de7288eb9968f8b019817340c3991145",
        4,
        "standard lock DefaultMultisig",
    ),
    (
        "testnet",
        "0x510150477b10d6ab551a509b71265f3164e9fd4137fcb5a4322f49f03092c7c5",
        1,
        "did-ckb",
    ),
    (
        "testnet",
        "0x58c5f491aba6d61678b7cf7edf4910b1f5e00ec0cde2f42e0abb4fd9aff25a63",
        1,
        "standard lock PwLock",
    ),
    (
        "testnet",
        "0x598d793defef36e2eeba54a9b45130e4ca92822e1d193671f490950c3b856080",
        0,
        "spore-cluster",
    ),
    (
        "testnet",
        "0x598d793defef36e2eeba54a9b45130e4ca92822e1d193671f490950c3b856080",
        2,
        "spore-cluster",
    ),
    (
        "testnet",
        "0x598d793defef36e2eeba54a9b45130e4ca92822e1d193671f490950c3b856080",
        4,
        "spore-cluster",
    ),
    (
        "testnet",
        "0x5c5069eb0857efc65e1bca0c07df34c31663b3622fd3876c876320fc9634e2a8",
        1,
        "standard lock DefaultMultisig",
    ),
    (
        "testnet",
        "0x61ca7a4796a4eb19ca4f0d065cb9b10ddcf002f10f7cbb810c706cb6bb5c3248",
        1,
        "rgb",
    ),
    (
        "testnet",
        "0x682a109037de36b54bbc4595c137a0ce644ea9efc2118b3b15e6bf24be12a9d3",
        0,
        "m-nft-class",
    ),
    (
        "testnet",
        "0x682a109037de36b54bbc4595c137a0ce644ea9efc2118b3b15e6bf24be12a9d3",
        2,
        "m-nft-class",
    ),
    (
        "testnet",
        "0x682a109037de36b54bbc4595c137a0ce644ea9efc2118b3b15e6bf24be12a9d3",
        4,
        "m-nft-class",
    ),
    (
        "testnet",
        "0x685a60219309029d01310311dba953d67029170ca4848a4ff638e57002130a0d",
        0,
        "spore",
    ),
    (
        "testnet",
        "0x685a60219309029d01310311dba953d67029170ca4848a4ff638e57002130a0d",
        2,
        "spore",
    ),
    (
        "testnet",
        "0x685a60219309029d01310311dba953d67029170ca4848a4ff638e57002130a0d",
        4,
        "spore",
    ),
    (
        "testnet",
        "0x6b29b6f10346b43c540e53806ba88ba0fe3a0c3a29d7448ef555840c8f8318fa",
        0,
        "standard lock Omnilock",
    ),
    (
        "testnet",
        "0x6b29b6f10346b43c540e53806ba88ba0fe3a0c3a29d7448ef555840c8f8318fa",
        2,
        "standard lock Omnilock",
    ),
    (
        "testnet",
        "0x6b29b6f10346b43c540e53806ba88ba0fe3a0c3a29d7448ef555840c8f8318fa",
        4,
        "standard lock Omnilock",
    ),
    (
        "testnet",
        "0x6c063f012cfdca6beec895974c83bc2f5c89d580b263eb265ee7cdb436c7fb90",
        0,
        "dotcell-price",
    ),
    (
        "testnet",
        "0x6c063f012cfdca6beec895974c83bc2f5c89d580b263eb265ee7cdb436c7fb90",
        2,
        "dotcell-price",
    ),
    (
        "testnet",
        "0x6c063f012cfdca6beec895974c83bc2f5c89d580b263eb265ee7cdb436c7fb90",
        4,
        "dotcell-price",
    ),
    (
        "testnet",
        "0x6c67887fe201ee0c7853f1682c0b77c0e6214044c156c7558269390a8afa6d7c",
        1,
        "fiber-funding-lock",
    ),
    (
        "testnet",
        "0x6fb9173d1dae0d686030ec24889c754d15f18c7e87c7d92c4a1431621054e7b9",
        0,
        "utxoswap-intent-lock",
    ),
    (
        "testnet",
        "0x6fb9173d1dae0d686030ec24889c754d15f18c7e87c7d92c4a1431621054e7b9",
        2,
        "utxoswap-intent-lock",
    ),
    (
        "testnet",
        "0x6fb9173d1dae0d686030ec24889c754d15f18c7e87c7d92c4a1431621054e7b9",
        4,
        "utxoswap-intent-lock",
    ),
    (
        "testnet",
        "0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649",
        0,
        "standard lock DefaultLock",
    ),
    (
        "testnet",
        "0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649",
        2,
        "standard lock DefaultLock",
    ),
    (
        "testnet",
        "0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649",
        4,
        "standard lock DefaultLock",
    ),
    (
        "testnet",
        "0x7366a61534fa7c7e6225ecc0d828ea3b5366adec2b58206f2ee84995fe030075",
        0,
        "spore-cluster",
    ),
    (
        "testnet",
        "0x7366a61534fa7c7e6225ecc0d828ea3b5366adec2b58206f2ee84995fe030075",
        2,
        "spore-cluster",
    ),
    (
        "testnet",
        "0x7366a61534fa7c7e6225ecc0d828ea3b5366adec2b58206f2ee84995fe030075",
        4,
        "spore-cluster",
    ),
    (
        "testnet",
        "0x73ece3c1a910e35d06459c934f5d3f2d4e80ed248c6cc2a8ef581ddf714a0332",
        0,
        "stable-intent-lock",
    ),
    (
        "testnet",
        "0x73ece3c1a910e35d06459c934f5d3f2d4e80ed248c6cc2a8ef581ddf714a0332",
        2,
        "stable-intent-lock",
    ),
    (
        "testnet",
        "0x73ece3c1a910e35d06459c934f5d3f2d4e80ed248c6cc2a8ef581ddf714a0332",
        4,
        "stable-intent-lock",
    ),
    (
        "testnet",
        "0x740dee83f87c6f309824d8fd3fbdd3c8380ee6fc9acc90b1a748438afcdf81d8",
        1,
        "fiber-commitment-lock",
    ),
    (
        "testnet",
        "0x765b3ed6ae264b335d07e73ac332bf2c0f38f8d3340ed521cb447b4c42dd5f09",
        1,
        "standard lock DefaultMultisig",
    ),
    (
        "testnet",
        "0x768f306681da232ceb0b94f436c5f813377179762a831c5ad8797bd4fd2d118d",
        0,
        "standard lock Omnilock",
    ),
    (
        "testnet",
        "0x768f306681da232ceb0b94f436c5f813377179762a831c5ad8797bd4fd2d118d",
        2,
        "standard lock Omnilock",
    ),
    (
        "testnet",
        "0x768f306681da232ceb0b94f436c5f813377179762a831c5ad8797bd4fd2d118d",
        4,
        "standard lock Omnilock",
    ),
    (
        "testnet",
        "0x76ed462c0278e2d3f1413ae6ac254210fb72a8cb2f2c87a1d9d5f37d4e06cc27",
        0,
        "dotcell-account",
    ),
    (
        "testnet",
        "0x76ed462c0278e2d3f1413ae6ac254210fb72a8cb2f2c87a1d9d5f37d4e06cc27",
        2,
        "dotcell-account",
    ),
    (
        "testnet",
        "0x76ed462c0278e2d3f1413ae6ac254210fb72a8cb2f2c87a1d9d5f37d4e06cc27",
        4,
        "dotcell-account",
    ),
    (
        "testnet",
        "0x79f90bb5e892d80dd213439eeab551120eb417678824f282b4ffb5f21bad2e1e",
        1,
        "standard lock Omnilock",
    ),
    (
        "testnet",
        "0x7e1baf1e2c98959b3b2972b57942cd6977afce520551913a6ff4933037848d0a",
        0,
        "standard lock JoyId",
    ),
    (
        "testnet",
        "0x7e1baf1e2c98959b3b2972b57942cd6977afce520551913a6ff4933037848d0a",
        2,
        "standard lock JoyId",
    ),
    (
        "testnet",
        "0x7e1baf1e2c98959b3b2972b57942cd6977afce520551913a6ff4933037848d0a",
        4,
        "standard lock JoyId",
    ),
    (
        "testnet",
        "0x7e35b1d77d1ec4967ff81829f3af9022572ad8ce3197f7b58ea062a09de666df",
        0,
        "fiber-commitment-lock",
    ),
    (
        "testnet",
        "0x7e35b1d77d1ec4967ff81829f3af9022572ad8ce3197f7b58ea062a09de666df",
        2,
        "fiber-commitment-lock",
    ),
    (
        "testnet",
        "0x7e35b1d77d1ec4967ff81829f3af9022572ad8ce3197f7b58ea062a09de666df",
        4,
        "fiber-commitment-lock",
    ),
    (
        "testnet",
        "0x80a09eca26d77cea1f5a69471c59481be7404febf40ee90f886c36a948385b55",
        1,
        "btc-time-lock",
    ),
    (
        "testnet",
        "0x82d76d1b75fe2fd9a27dfbaa65a039221a380d76c926f378d3f81cf3e7e13f2e",
        1,
        "nervos-dao",
    ),
    (
        "testnet",
        "0x86a1c6987a4acbe1a887cca4c9dd2ac9fcb07405bbeda51b861b18bbf7492c4b",
        1,
        "standard lock AnyoneCanPay",
    ),
    (
        "testnet",
        "0x8b800e1c5bd79129745939a1b5a8f382d55fe83ef41a9202f64d29287585b150",
        0,
        "dotcell-account",
    ),
    (
        "testnet",
        "0x8b800e1c5bd79129745939a1b5a8f382d55fe83ef41a9202f64d29287585b150",
        2,
        "dotcell-account",
    ),
    (
        "testnet",
        "0x8b800e1c5bd79129745939a1b5a8f382d55fe83ef41a9202f64d29287585b150",
        4,
        "dotcell-account",
    ),
    (
        "testnet",
        "0x8e341bcfec6393dcd41e635733ff2dca00a6af546949f70c57a706c0f344df8b",
        1,
        "unique cell",
    ),
    (
        "testnet",
        "0x94a0675388999ac5eaa7d1b7497fd989f712d2c15a021e61c5848ec4f5e999cf",
        0,
        "stable-asset",
    ),
    (
        "testnet",
        "0x94a0675388999ac5eaa7d1b7497fd989f712d2c15a021e61c5848ec4f5e999cf",
        2,
        "stable-asset",
    ),
    (
        "testnet",
        "0x94a0675388999ac5eaa7d1b7497fd989f712d2c15a021e61c5848ec4f5e999cf",
        4,
        "stable-asset",
    ),
    (
        "testnet",
        "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8",
        1,
        "standard lock DefaultLock",
    ),
    (
        "testnet",
        "0x9cf12a6d0977e9e4aeec138ce2eb5b5ffa4ba0a659f119d773690a66d7d3665e",
        0,
        "stable-pool",
    ),
    (
        "testnet",
        "0x9cf12a6d0977e9e4aeec138ce2eb5b5ffa4ba0a659f119d773690a66d7d3665e",
        2,
        "stable-pool",
    ),
    (
        "testnet",
        "0x9cf12a6d0977e9e4aeec138ce2eb5b5ffa4ba0a659f119d773690a66d7d3665e",
        4,
        "stable-pool",
    ),
    (
        "testnet",
        "0xa46c19f2262abc0d0db0de3952b7477792b36b392645e0f60e74637ae3e3f13b",
        0,
        "dotcell-account-lock",
    ),
    (
        "testnet",
        "0xa46c19f2262abc0d0db0de3952b7477792b36b392645e0f60e74637ae3e3f13b",
        2,
        "dotcell-account-lock",
    ),
    (
        "testnet",
        "0xa46c19f2262abc0d0db0de3952b7477792b36b392645e0f60e74637ae3e3f13b",
        4,
        "dotcell-account-lock",
    ),
    (
        "testnet",
        "0xa8476c83a6752f9894871f780efcc9530d12e392973e9a3e468c4094c71de4d9",
        0,
        "dotcell-sale-lock",
    ),
    (
        "testnet",
        "0xa8476c83a6752f9894871f780efcc9530d12e392973e9a3e468c4094c71de4d9",
        2,
        "dotcell-sale-lock",
    ),
    (
        "testnet",
        "0xa8476c83a6752f9894871f780efcc9530d12e392973e9a3e468c4094c71de4d9",
        4,
        "dotcell-sale-lock",
    ),
    (
        "testnet",
        "0xa862f491d2ebe8a13c0a3cd677c18223090fa534e3799e63698bda8815864da4",
        0,
        "stable-vault-lock",
    ),
    (
        "testnet",
        "0xa862f491d2ebe8a13c0a3cd677c18223090fa534e3799e63698bda8815864da4",
        2,
        "stable-vault-lock",
    ),
    (
        "testnet",
        "0xa862f491d2ebe8a13c0a3cd677c18223090fa534e3799e63698bda8815864da4",
        4,
        "stable-vault-lock",
    ),
    (
        "testnet",
        "0xb1837b5ad01a88558731953062d1f5cb547adf89ece01e8934a9f0aeed2d959f",
        1,
        "m-nft",
    ),
    (
        "testnet",
        "0xb274adecfb9c1cc07838359fabff1956bbe202239e77961b84aa617758ec7337",
        0,
        "m-nft-issuer",
    ),
    (
        "testnet",
        "0xb274adecfb9c1cc07838359fabff1956bbe202239e77961b84aa617758ec7337",
        2,
        "m-nft-issuer",
    ),
    (
        "testnet",
        "0xb274adecfb9c1cc07838359fabff1956bbe202239e77961b84aa617758ec7337",
        4,
        "m-nft-issuer",
    ),
    (
        "testnet",
        "0xb59879b6ea6fff985223117fa499ce84f8cfb028c4ffdfdf5d3ec19e905a11ed",
        1,
        "m-nft-issuer",
    ),
    (
        "testnet",
        "0xb5d13ffe0547c78021c01fe24dce2e959a1ed8edbca3cb93dd2e9f57fb56d695",
        0,
        "ckbfs",
    ),
    (
        "testnet",
        "0xb5d13ffe0547c78021c01fe24dce2e959a1ed8edbca3cb93dd2e9f57fb56d695",
        2,
        "ckbfs",
    ),
    (
        "testnet",
        "0xb5d13ffe0547c78021c01fe24dce2e959a1ed8edbca3cb93dd2e9f57fb56d695",
        4,
        "ckbfs",
    ),
    (
        "testnet",
        "0xbbad126377d45f90a8ee120da988a2d7332c78ba8fd679aab478a19d6c133494",
        0,
        "spore",
    ),
    (
        "testnet",
        "0xbbad126377d45f90a8ee120da988a2d7332c78ba8fd679aab478a19d6c133494",
        2,
        "spore",
    ),
    (
        "testnet",
        "0xbbad126377d45f90a8ee120da988a2d7332c78ba8fd679aab478a19d6c133494",
        4,
        "spore",
    ),
    (
        "testnet",
        "0xc5e5dcf215925f7ef4dfaf5f4b4f105bc321c02776d6e7d52a1db3fcd9d011a4",
        1,
        "simple-udt",
    ),
    (
        "testnet",
        "0xc9aa394982bf0b7b1f8b19fbbbae42a5437516f8d908c84e87778eb19cd95125",
        0,
        "m-nft-class",
    ),
    (
        "testnet",
        "0xc9aa394982bf0b7b1f8b19fbbbae42a5437516f8d908c84e87778eb19cd95125",
        2,
        "m-nft-class",
    ),
    (
        "testnet",
        "0xc9aa394982bf0b7b1f8b19fbbbae42a5437516f8d908c84e87778eb19cd95125",
        4,
        "m-nft-class",
    ),
    (
        "testnet",
        "0xcc2518c2c1384f2473c96f63c4e74074984296f358512ee7f54c848d4c135040",
        0,
        "unique cell",
    ),
    (
        "testnet",
        "0xcc2518c2c1384f2473c96f63c4e74074984296f358512ee7f54c848d4c135040",
        2,
        "unique cell",
    ),
    (
        "testnet",
        "0xcc2518c2c1384f2473c96f63c4e74074984296f358512ee7f54c848d4c135040",
        4,
        "unique cell",
    ),
    (
        "testnet",
        "0xcd69ba816f7471e59110058aa37387c362ed9a240cd178f7bb1ecee386cb31e6",
        0,
        "standard lock AnyoneCanPay",
    ),
    (
        "testnet",
        "0xcd69ba816f7471e59110058aa37387c362ed9a240cd178f7bb1ecee386cb31e6",
        2,
        "standard lock AnyoneCanPay",
    ),
    (
        "testnet",
        "0xcd69ba816f7471e59110058aa37387c362ed9a240cd178f7bb1ecee386cb31e6",
        4,
        "standard lock AnyoneCanPay",
    ),
    (
        "testnet",
        "0xcf4b06e9c835577803152da1974ee7e413a4b29518ea4bddec10a585b8f4cab3",
        0,
        "m-nft",
    ),
    (
        "testnet",
        "0xcf4b06e9c835577803152da1974ee7e413a4b29518ea4bddec10a585b8f4cab3",
        2,
        "m-nft",
    ),
    (
        "testnet",
        "0xcf4b06e9c835577803152da1974ee7e413a4b29518ea4bddec10a585b8f4cab3",
        4,
        "m-nft",
    ),
    (
        "testnet",
        "0xd07598deec7ce7b5665310386b4abd06a6d48843e953c5cc2112ad0d5a220364",
        1,
        "rgb",
    ),
    (
        "testnet",
        "0xd23761b364210735c19c60561d213fb3beae2fd6172743719eff6920e020baac",
        1,
        "standard lock JoyId",
    ),
    (
        "testnet",
        "0xd2c0f2f621a337007e046f0ed65f8fe29112c32a00ea1e43c2f8059fd42ca6d7",
        0,
        "standard lock JoyId",
    ),
    (
        "testnet",
        "0xd2c0f2f621a337007e046f0ed65f8fe29112c32a00ea1e43c2f8059fd42ca6d7",
        2,
        "standard lock JoyId",
    ),
    (
        "testnet",
        "0xd2c0f2f621a337007e046f0ed65f8fe29112c32a00ea1e43c2f8059fd42ca6d7",
        4,
        "standard lock JoyId",
    ),
    (
        "testnet",
        "0xd6a5a0edb152e88e8bbc702e164441cb3890fae35da672b408d28ca9a1bde3ee",
        0,
        "standard lock PwLock",
    ),
    (
        "testnet",
        "0xd6a5a0edb152e88e8bbc702e164441cb3890fae35da672b408d28ca9a1bde3ee",
        2,
        "standard lock PwLock",
    ),
    (
        "testnet",
        "0xd6a5a0edb152e88e8bbc702e164441cb3890fae35da672b408d28ca9a1bde3ee",
        4,
        "standard lock PwLock",
    ),
    (
        "testnet",
        "0xe0706b176678181d982290d93dfcd82098e60cceaa4a87f10f32dcbcc91df1d9",
        1,
        "dotcell-account",
    ),
    (
        "testnet",
        "0xe1057caf161b3c720fcdb80190e89c6efc36b6b4256b3c99635fda63a9dd4294",
        1,
        "dotcell-price",
    ),
    (
        "testnet",
        "0xe1e354d6d643ad42724d40967e334984534e0367405c5ae42a9d7d63d77df419",
        0,
        "simple-udt",
    ),
    (
        "testnet",
        "0xe1e354d6d643ad42724d40967e334984534e0367405c5ae42a9d7d63d77df419",
        2,
        "simple-udt",
    ),
    (
        "testnet",
        "0xe1e354d6d643ad42724d40967e334984534e0367405c5ae42a9d7d63d77df419",
        4,
        "simple-udt",
    ),
    (
        "testnet",
        "0xec32ad0c478ab011f9d089a900f3d06c91338a1954e45d9d8152c74859f99945",
        0,
        "stable-asset",
    ),
    (
        "testnet",
        "0xec32ad0c478ab011f9d089a900f3d06c91338a1954e45d9d8152c74859f99945",
        2,
        "stable-asset",
    ),
    (
        "testnet",
        "0xec32ad0c478ab011f9d089a900f3d06c91338a1954e45d9d8152c74859f99945",
        4,
        "stable-asset",
    ),
    (
        "testnet",
        "0xede6a3d80717c3d7927eea678d095abbe68dbb08ca6fdbbbdd9de906455a4afd",
        1,
        "dotcell-account-lock",
    ),
    (
        "testnet",
        "0xeffe377419256d150d68368d7cb5731edad39d1805a8c2c73ce8e9615b9f9878",
        0,
        "standard lock PwLock",
    ),
    (
        "testnet",
        "0xeffe377419256d150d68368d7cb5731edad39d1805a8c2c73ce8e9615b9f9878",
        2,
        "standard lock PwLock",
    ),
    (
        "testnet",
        "0xeffe377419256d150d68368d7cb5731edad39d1805a8c2c73ce8e9615b9f9878",
        4,
        "standard lock PwLock",
    ),
    (
        "testnet",
        "0xf1160f64a82e3509211b2903fc54f9f15cbdc4758d058f107608d30727072a93",
        0,
        "dotcell-sale-lock",
    ),
    (
        "testnet",
        "0xf1160f64a82e3509211b2903fc54f9f15cbdc4758d058f107608d30727072a93",
        2,
        "dotcell-sale-lock",
    ),
    (
        "testnet",
        "0xf1160f64a82e3509211b2903fc54f9f15cbdc4758d058f107608d30727072a93",
        4,
        "dotcell-sale-lock",
    ),
    (
        "testnet",
        "0xf18e295b6a9286108639df659b822b1cc75216776df3d52ac9ed11a1dadadee5",
        0,
        "standard lock Omnilock",
    ),
    (
        "testnet",
        "0xf18e295b6a9286108639df659b822b1cc75216776df3d52ac9ed11a1dadadee5",
        2,
        "standard lock Omnilock",
    ),
    (
        "testnet",
        "0xf18e295b6a9286108639df659b822b1cc75216776df3d52ac9ed11a1dadadee5",
        4,
        "standard lock Omnilock",
    ),
    (
        "testnet",
        "0xf329effd1c475a2978453c8600e1eaf0bc2087ee093c3ee64cc96ec6847752cb",
        1,
        "standard lock Omnilock",
    ),
    (
        "testnet",
        "0xf677aac8b653741126c760f1c76a24bd9f49e01949cb68f67f998cf62ac350df",
        0,
        "m-nft",
    ),
    (
        "testnet",
        "0xf677aac8b653741126c760f1c76a24bd9f49e01949cb68f67f998cf62ac350df",
        2,
        "m-nft",
    ),
    (
        "testnet",
        "0xf677aac8b653741126c760f1c76a24bd9f49e01949cb68f67f998cf62ac350df",
        4,
        "m-nft",
    ),
    (
        "testnet",
        "0xf86bdba9ff22b5018dcb90a22cdb3720cd5ea8868ab94959ac8146a6789aae30",
        0,
        "dotcell-account",
    ),
    (
        "testnet",
        "0xf86bdba9ff22b5018dcb90a22cdb3720cd5ea8868ab94959ac8146a6789aae30",
        2,
        "dotcell-account",
    ),
    (
        "testnet",
        "0xf86bdba9ff22b5018dcb90a22cdb3720cd5ea8868ab94959ac8146a6789aae30",
        4,
        "dotcell-account",
    ),
];

/// Re-sync round E, rule 4: every pair the registry registers, by network and
/// role, is pinned beside the store layout. A change of the registry's data
/// that changes what a sync writes (a pair added or removed on a network, a
/// pair's role) is a new `STORE_LAYOUT`: the stores of the layout before hold
/// rows written under the other list. Round B's Fiber pin above is the Fiber
/// part of this list.
#[test]
fn every_registered_pair_by_network_and_role_is_the_layouts_own() {
    use ckbadger_indexer::parser::registry::{Network, RegisteredScript, PROTOCOL_REGISTRY};
    assert_eq!(
        ckbadger_store::STORE_LAYOUT,
        EXPECTED_STORE_LAYOUT,
        "the pairs below are layout {EXPECTED_STORE_LAYOUT}'s: a new layout re-reads them"
    );
    let mut actual = std::collections::BTreeSet::new();
    for (network, name) in [(Network::Mainnet, "mainnet"), (Network::Testnet, "testnet")] {
        for ((code_hash, hash_type), script) in PROTOCOL_REGISTRY.scripts_on(network) {
            let role = match script {
                RegisteredScript::Protocol(protocol) => protocol.slug().to_string(),
                RegisteredScript::StandardLock(lock) => format!("standard lock {lock:?}"),
                RegisteredScript::UniqueCell => "unique cell".to_string(),
            };
            actual.insert((
                name.to_string(),
                format!("0x{}", hex::encode(code_hash)),
                hash_type,
                role,
            ));
        }
    }
    let expected: std::collections::BTreeSet<_> = EXPECTED_REGISTRY_PAIRS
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
    let added: Vec<_> = actual.difference(&expected).collect();
    let removed: Vec<_> = expected.difference(&actual).collect();
    assert!(
        added.is_empty() && removed.is_empty(),
        "the registry's pairs changed: a new STORE_LAYOUT and a re-sync (cells created under the \
         old list would be read under the new one).\nregistered and not pinned: {added:#?}\n\
         pinned and not registered: {removed:#?}"
    );
}
