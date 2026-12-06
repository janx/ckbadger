# ckbadger-store Column Families (80 total: 76 domain + 1 append-only + 3 network)

ckbadger runs three logical RocksDB store classes (all backed by `ckbadger-store`):

- **Domain store** (`[store].domain_data_path`, 76 CFs) — canonical chain view, all mutable state including activities, addr_txs, live/consumed cell markers, indexes, stats, and aggregates. May perform create/update/delete as required by chain progression and reorg handling.
- **Append-only store** (`[store].append_only_data_path`, 1 CF: `cells`) — immutable cell payloads, content-addressed by outpoint. Write-once, never updated or deleted.
- **Network store** (`[store].network_data_path`, 3 CFs: `net_nodes`, `net_stats`, `net_crawl`) —
  crawler p2p probes, configured-local-node session observations, and durable in-progress crawl
  state: non-chain, non-deterministic, TTL-retained. Written solely by the opt-in
  `ckbadger-crawler` service; it is the **only store class EXEMPT from rebuild-from-genesis**. See
  the [Network Store](#network-store) section below.

The indexer opens the two chain stores (domain + append-only) read-write and the API opens them secondary (read-only). The network store follows the same sole-writer + secondary-reader model: the crawler opens it read-write (sole writer), read consumers (API) open it secondary (read-only). Cell reads are cross-store: live/consumed markers in domain, cell payloads in append-only.

`block_headers` rows in the domain store require `CachedBlockHeader.chain_time_ms`, the running maximum of raw header timestamps from genesis through that block. The raw `timestamp` remains available for chain payloads and display. All indexed day/hour buckets, completed-bucket reads, and chain-time searches use `chain_time_ms`. Old serialized headers have no compatible default and must be rebuilt from genesis; mixing old headers with new statistics is invalid. Daily block statistics persist exact `difficulty_sum: u128` rather than a rounded floating-point average. Re-sync rebuilds these domain rows and aggregates; it does not mutate `cells` in the append-only store or the crawler's network store.

`dao_deposits` also requires `DaoDepositCacheEntry.deposit_chain_time_ms`, the deposit
block's canonical running-maximum time. Live and bulk indexer writers persist it at creation;
DAO refresh reads this field rather than reloading every deposit header. The raw
`deposit_timestamp` remains available for display. This domain-store serialization change
requires re-sync from genesis; there is no default, migration, or append-only payload mutation.

`cells` values are the `LiveCellInfo` v2 layout (2026-11-05), in this field order:
`capacity` i64, `lock_code_hash` `[u8; 32]`, `lock_hash_type` i16, `lock_args` bytes,
`type_code_hash` `Option<[u8; 32]>`, `type_hash_type` `Option<i16>`, `type_args` `Option<bytes>`,
`data_size` i32, `udt_amount` `Option<u128>`, `data_hash` `Option<[u8; 32]>` (the blake2b of the
data, the blake2b of zero bytes for an empty cell; a response that names a cell's data hash reads
`LiveCellInfo::script_data_hash()`, CKB's convention, which is 32 zero bytes for empty data; a
plain secp256k1 cell encodes in 101 bytes). They are written only by `LiveCellInfo::encode` and read only by
`LiveCellInfo::decode` (bincode `DefaultOptions`: varint integers, little endian, trailing bytes
rejected; the type implements no serde traits, so no second codec exists). Nothing derivable from
these fields is stored: `lock_script_hash()` / `type_script_hash()` derive the script hashes with
`ckbadger_common::script_hash`, and `occupied_capacity()` derives the occupied capacity from the
args and data lengths with `ckbadger_common::dao::occupied_capacity_shannons`, the routine the
DAO parser, the live writer and bulk facts also call. Index keys that embed a script hash are unchanged: the live
writer takes them from the parser, which uses that same routine; bulk takes them from ckb-types
`calc_script_hash()` over the raw script bytes (`binary_facts.rs`), which bulk requires to be the
canonical Molecule encoding of those fields (anything else fails with its block, tx index and
output index), so both give the same bytes. A type script is stored whole or not at all and the
data size is never negative: `encode` refuses anything else, and `decode` rejects it, as well as a
short, padded or v1 payload and one that still stores the occupied capacity, with an error
carrying its byte length. The CF is lz4-compressed (universal compaction). Changing this layout
requires re-sync from genesis; there is no migration.

## Column Families

| Column Family                      | Key                                                                          | Value                                                                                                                                                                                                                                  | Purpose                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| ---------------------------------- | ---------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `cells` **(append-only store)**    | tx_hash (32B) + output_index (2B BE) = 34B                                   | LiveCellInfo v2 (see `cells` payload above)                                                                                                                                                                                            | Immutable cell payload store (write-once, content-addressed)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| `live_cells`                       | tx_hash (32B) + output_index (2B BE) = 34B                                   | empty                                                                                                                                                                                                                                  | Live UTXO pointer set                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| `consumed_cells`                   | tx_hash (32B) + output_index (2B BE) = 34B                                   | ConsumedCellMeta (20B: created_at_block, consumed_at_block, consumed_tx_idx)                                                                                                                                                           | Consumed marker; the consuming transaction is a pointer, `tx_index` at `(consumed_at_block, consumed_tx_idx)` (see [Pointers instead of hashes](#pointers-instead-of-hashes))                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| `reorg_undo_log_by_block`          | block (8B BE) + seq (8B BE) = 16B                                            | journal entry: cf name, key, previous value                                                                                                                                                                                            | The block journal: each live block's previous values of the `Journal`-class keys it wrote (see [below](#reorg_undo_log_by_block-the-block-journal))                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `block_headers`                    | block_number (8B)                                                            | CachedBlockHeader (no parent hash)                                                                                                                                                                                                     | Block header + DAO field cache; the parent of block n is the row of block n-1 (`[0; 32]` for genesis)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| `block_hash_index`                 | block_hash (32B)                                                             | block_number (8B)                                                                                                                                                                                                                      | Reverse lookup: hash -> number                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| `cell_by_lock`                     | lock_script_hash (32B) + block (8B BE) + outpoint (34B) = 74B                | empty                                                                                                                                                                                                                                  | Cell index by lock script                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| `cell_by_type`                     | type_script_hash (32B) + block (8B BE) + outpoint (34B) = 74B                | empty                                                                                                                                                                                                                                  | Cell index by type script                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| `cell_by_lock_code`                | lock_code_hash (32B) + hash_type (1B) + block (8B BE) + outpoint (34B) = 75B | empty                                                                                                                                                                                                                                  | Cell index by lock script reference form `(code_hash, hash_type)`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| `cell_by_type_code`                | type_code_hash (32B) + hash_type (1B) + block (8B BE) + outpoint (34B) = 75B | empty                                                                                                                                                                                                                                  | Cell index by type script reference form `(code_hash, hash_type)`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| `cell_by_data_hash`                | blake2b(cell_data) (32B) + block (8B BE) + outpoint (34B) = 74B              | the code cell's place and time: creating tx index in its block (u32 BE) ‖ block timestamp ms (u64 BE) = 12B (`CodeCellPlace`, layout 9; one codec, any other width refused, key named)                                                 | Code cells only (`keys::is_code_cell`: non-empty data starting with the ELF magic `7f 45 4c 46`; a Type ID cell holding state is not code), kept when the cell is consumed. A version's first deployment (the script list, a family page, the `/hardforks` marker) is its earliest row by block, tx index and output index, read over its first block's rows alone, no payload, transaction or header read (lane "scripts list"; verify S44 holds the values to the node): the code a script's data-hash reference names (script resolution, the code-cells endpoint, the DOB decoder)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| `tx_index`                         | block_number (8B BE) + tx_index (4B BE) = 12B                                | TxIndexEntry { tx_hash: [u8; 32], fee, size, counts, cycles, tags, timestamp }                                                                                                                                                         | Domain transaction order and canonical hash pointer; written by the indexer in live and bulk paths                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| `tx_hash_map`                      | tx_hash (32B)                                                                | block_number + tx_index                                                                                                                                                                                                                | Reverse lookup: tx_hash -> position                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `addr_balance`                     | lock_script_hash (32B)                                                       | AddressBalance                                                                                                                                                                                                                         | Address balance, cell counts, `txs_count` and `cellbase_txs_count` (the cellbase txs among them; activity total = `address_tx_count - cellbase_txs_count`); first / last transaction as positions `(block, tx_idx)`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `addr_txs`                         | lock_hash(32) + block_num_desc(8) + tx_idx_desc(4) = 44B                     | AddrTxValue                                                                                                                                                                                                                            | Address transaction thin index with capacity change, tx flags, and participant activity tags; the transaction is its position (hash: `tx_index`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| `addr_txs_by_prefix`               | lock_hash_prefix(20) + block_num_desc(8) + tx_idx_desc(4) = 32B              | AddrTxValue                                                                                                                                                                                                                            | Same thin index for a party a protocol NAMED by its 20-byte lock-hash prefix and that holds no cell in the transaction                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| `addr_prefix_stats`                | lock_hash_prefix(20)                                                         | AddrPrefixStats                                                                                                                                                                                                                        | How many transactions named this prefix without it holding a cell; added to `addr_balance.txs_count` by `address_tx_count`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| `dao_deposits`                     | tx_hash (32B) + output_index (2B BE) = 34B                                   | DaoDepositCacheEntry                                                                                                                                                                                                                   | DAO lifecycle plus original capacity, exact occupied capacity, deposit/request ARs, and claimed compensation                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| `dao_by_withdraw_tx`               | withdraw_outpoint (34B)                                                      | deposit outpoint                                                                                                                                                                                                                       | Reverse lookup: withdraw outpoint -> deposit                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| `dao_by_block`                     | block_desc (8B BE) + outpoint (34B) = 42B                                    | empty                                                                                                                                                                                                                                  | DAO index ordered by deposit block DESC                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| `dao_by_lock_block`                | lock_hash (32B) + block_desc (8B BE) + outpoint (34B) = 74B                  | empty                                                                                                                                                                                                                                  | DAO index by lock + deposit block DESC                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| `dao_by_status_block`              | status (2B BE) + block_desc (8B BE) + outpoint (34B) = 44B                   | empty                                                                                                                                                                                                                                  | DAO index by status + deposit block DESC                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| `tokens`                           | type_script_hash (32B)                                                       | TokenInfo                                                                                                                                                                                                                              | UDT metadata only, a row only for a token the chain holds (its first block is its first cell's; label import writes none; it holds what the chain says, and the API joins the token's `token_labels` label when it reads it); total supply and holder count derive from `token_holders`; [max supply](#tokens-max-supply-the-first-claim-in-chain-order-at-or-after-the-tokens-first-block): an Omnilock claim counts only from the token's owner lock. Not read: an info cell held under another lock than its Omnilock (RFC 0042 allows it) makes no claim, so that token has no max supply                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| `token_holders`                    | type_hash (32B) + lock_hash (32B)                                            | TokenBalance (32B unsigned BE)                                                                                                                                                                                                         | Exact aggregate holder balances; values may exceed a single cell's u128 amount                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| `token_holders_by_balance`         | type_hash (32B) + complemented balance BE (32B) + lock_hash (32B) = 96B      | empty                                                                                                                                                                                                                                  | 96B key; token holders ranked by balance DESC, lock hash ASC                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| `addr_tokens_by_balance`           | lock_hash (32B) + complemented balance BE (32B) + type_hash (32B) = 96B      | empty                                                                                                                                                                                                                                  | 96B key; address token balances ranked by balance DESC, type hash ASC                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| `token_transfers`                  | type_hash(32) + block_num_desc(8) + tx_idx_desc(4) = 44B                     | TokenTransferRecord                                                                                                                                                                                                                    | Token transfer records                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| `spore_data`                       | spore_id (32B)                                                               | SporeData                                                                                                                                                                                                                              | Spore NFT metadata. An `unread` mark (`UnreadMark`: the freezing transaction's block and position, the frozen cell's lock hash, capacity and occupied capacity) is set while the item is unread: its last readable cell was consumed by a transaction that created, under the same type script, a cell the read refuses and none it reads as the item (store layout 15; see "Protocol items the read cannot read").                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `spore_by_cluster`                 | cluster_id + spore_id                                                        | empty                                                                                                                                                                                                                                  | Spore index by cluster                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| `mnft_data`                        | object_id                                                                    | ObjectEntry                                                                                                                                                                                                                            | mNFT metadata (issuer/class/token). An `unread` mark (`UnreadMark`: the freezing transaction's block and position, the frozen cell's lock hash, capacity and occupied capacity) is set while the item is unread: its last readable cell was consumed by a transaction that created, under the same type script, a cell the read refuses and none it reads as the item (store layout 15; see "Protocol items the read cannot read").                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `mnft_by_collection`               | collection_id + object_id                                                    | empty                                                                                                                                                                                                                                  | mNFT index by collection                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| `identity_data`                    | standard (1B) + identity_id (20B .bit/`.cell`; 32B .bit Cell/20-32B did:ckb) | IdentityEntry                                                                                                                                                                                                                          | Identity metadata with separate standards and lifecycles for .bit AccountCell, .bit Cell, did:ckb and `.cell` names. Keyed by the standard (.bit 01, .bit Cell 02, did:ckb 03, `.cell` 04) and the id (layout 13, re-sync round D): the four standards' ids are not one id space (the `.cell` sub-name `alice` under `bit` has the label `alice.bit` and so the id of the `.bit` account `alice.bit`), and two standards' items of one id are two rows, each read under its own standard. A `.cell` name keeps its first byte and its owner and manager at their stored width (below). A `.bit` account's name, `registered_at` and `status` are what the AccountCellData entity its cell commits to stated, else what its row had, else none: a later AccountCell whose transaction carries no entity it commits to keeps them, and an account no witness has named has no name. An `unread` mark (`UnreadMark`: the freezing transaction's block and position, the frozen cell's lock hash, capacity and occupied capacity) is set while the item is unread: its last readable cell was consumed by a transaction that created, under the same type script, a cell the read refuses and none it reads as the item (store layout 15; see "Protocol items the read cannot read").                                                                                                                                                                                                                                                       |
| `mnft_collection_agg`              | collection_id                                                                | MnftCollectionAggregate                                                                                                                                                                                                                | mNFT collection aggregate stats. `unread_count`: the collection's items that are unread, moved at a freeze and at a re-read only (store layout 15).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `object_collection_activities`     | collection_id(32) + block_num_desc(8) + tx_idx_desc(4) = 44B                 | actions (`Vec<AssetAction>`)                                                                                                                                                                                                           | Pre-computed object collection activity feed; tx hash / time from `tx_index`, block hash from `block_headers`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| `identity_by_collection`           | collection_id + identity_id                                                  | empty                                                                                                                                                                                                                                  | Identity index by collection. A `.cell` sub-name is indexed twice: once under the `.cell` sentinel, once under its parent's padded 20-byte id, which is what lists a name's children (see [below](#identity_by_collection-cell-parentchild-rows))                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| `identity_agg`                     | collection_id (sentinel 32B)                                                 | IdentityCollectionAgg                                                                                                                                                                                                                  | Per-standard identity aggregates; .bit AccountCell and .bit Cell use different sentinels. `unread_count`: the collection's items that are unread, moved at a freeze and at a re-read only (store layout 15).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| `identity_collection_activities`   | collection_id(32) + block_num_desc(8) + tx_idx_desc(4) = 44B                 | actions (`Vec<AssetAction>`)                                                                                                                                                                                                           | Pre-computed identity collection activity feed (domain); completed like `object_collection_activities`. Every identity collection's row holds its items' actions, on both sync paths (layout 14). A `.bit`, did:ckb or `.bit Cell` row exists exactly for a transaction that consumed or created an item cell of its standard the index holds (`build_identity_tx_activity_entry`; re-sync round E, round 7, N1), and its actions are those items' (`IdentityTxItems`): for each item cell created, the action recorded on its out point by the same call (`classify_identity_output_action`: mint, transfer, renew or update), and for each item consumed and not created again recycle (`.bit`) or burn (did:ckb, `.bit Cell`), each once, in the enum's order. A `.cell` row holds what its transaction did to every name its `dotcell` actions touch, the ring neighbour a registration or recycle rewrote included (an update), by the reading the API's feeds take (`dotcell_name_changes`), each once, in the enum's order. A `.bit` transaction's DAS action name decides nothing (an unknown one is logged). Before layout 14 a `.bit` row was the name's action, the generic "same id on both sides is a transfer" for a sub-account action or none, and no row for an unknown name; a did:ckb or `.bit Cell` row "created and consumed is a transfer" whatever the lock; a `.cell` row the distinct actions of the transaction's own `dotcell` actions, without the relinked neighbour                                       |
| `collection_activity_daily`        | collection_id (32B padded) + day YYYYMMDD (4B BE) = 36B                      | CollectionActivityDailyCounts                                                                                                                                                                                                          | A collection's mint / transfer / burn transactions per UTC+8 day: the insights weekly calendar folds these rows; see the note below                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `stats_identity`                   | collection_id + owner segment (32B)                                          | i64 (owner count)                                                                                                                                                                                                                      | Per-owner identity counts by collection. The owner segment is a lock hash for every standard but `.cell`, whose holders are keyed by the owner's 20-byte prefix (the whole owner under data layout 3, the first 20 bytes of the whole lock hash under layout 4) written as an explicit `owner20 ‖ 0^12` and decoded back by collection — never served as a lock hash                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| `dotcell_name_by_owner`            | owner prefix (20B) + name_id (20B) = 40B                                     | empty                                                                                                                                                                                                                                  | The `.cell` names a 20-byte owner prefix holds (an owner's first 20 bytes under either data layout, so one holder's names of both layouts are one holder's): address pages, holder counts, and the sale-state join                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| `dotcell_ring`                     | namespace_args (20B)                                                         | DotCellRingRoot                                                                                                                                                                                                                        | One row per `.cell` namespace: the uniqueness ring's root cell, so verify can walk the ring without scanning. A network runs exactly one namespace, a fact of the network (`parser::dotcell::dotcell_namespace`, mainnet `0xb4f4…808c`, testnet `0x2510…1353`); a cell under the Cells Account type script with other args is an ordinary cell (re-sync round C). An `unread` mark (store layout 15) is set while the root is unread: the last readable root's cell was consumed by a transaction that created no readable root and, under the namespace's type script, a cell the read refuses; the row keeps the last readable root.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| `activities`                       | block_num_desc(8) + tx_idx_desc(4) = 12B                                     | StoredTxActions                                                                                                                                                                                                                        | One canonical per-tx activity record; TX-level protocol/type/lock actions stored once plus sorted participant deltas, then the recognised type codes that ran (C7); tx hash / time / cellbase from `tx_index`, block hash from `block_headers`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| `tx_actions_by_bucket`             | bucket(1) + block_num_desc(8) + tx_idx_desc(4) = 13B                         | empty                                                                                                                                                                                                                                  | Global activity bucket index: one row per non-cellbase `activities` row, keyed by `classify_global_bucket` (`Dao=1 … Ckb=7`). Serves filtered `/activities` and `/transactions` pages without scanning; see the note below                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| `pending_proposals`                | proposal_id (10B hex string)                                                 | CachedProposal (JSON)                                                                                                                                                                                                                  | Ephemeral pending proposal cache (live sync only); rollback class `Never`: written out of band from mempool snapshots, a proposal of an orphaned block stays until committed or expired                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| `fiber_channels`                   | channel_id (32B blake2b of funding outpoint)                                 | FiberChannel                                                                                                                                                                                                                           | Fiber Network channel registry: one channel per funding-role output (the role is `parser::fiber::fiber_cell_role`'s, by the registry's pair on the store's network), keyed by its funding out point; funding lock args are descriptive and are not unique. One state machine on both sync paths (`db::writer::fiber_tx`): a funding-role input closes its channel (force when it is the transaction's first tracked Fiber input and the transaction has a commitment-role output); the row names the channel's ONE tracked commitment cell (`ForceClosed` ⇔ it is set and live; `Settled` keeps the cell its settlement spent); participants are the transaction's cells with no Fiber role, possibly none                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| `fiber_channel_by_commitment`      | commitment out point: tx_hash (32B) + index (u32 LE) = 36B                   | channel_id (32B)                                                                                                                                                                                                                       | Every commitment cell a channel tracked: the first commitment-role output of a transaction whose first tracked Fiber input is the channel's (its funding cell, or its tracked commitment: a rotation). Written once when the cell is created, never deleted by its spend (only a rollback removes a row); a commitment-role cell with no row is an ordinary cell (untracked). The API resolves a Fiber activity action's channel through it, and a channel's detail reads the commitment cell another channel tracked in its close transaction by one prefix seek of the transaction's hash (`fiber_commitments_tracked_in_tx`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| `addr_fiber_channels`              | lock_hash (32B) + channel_id (32B) = 64B                                     | empty                                                                                                                                                                                                                                  | Address-to-Fiber-channels index                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| `cluster_agg`                      | cluster_id                                                                   | ClusterAgg                                                                                                                                                                                                                             | Spore cluster aggregate stats. `unread_count`: the collection's items that are unread, moved at a freeze and at a re-read only (store layout 15).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| `script_info`                      | code_hash (32B) ‖ hash_type (1B) = 33B                                       | ScriptInfo                                                                                                                                                                                                                             | The registry's label of one pseudo deployment (Zero Lock, Type ID), by its pair (name, deprecated, category, website, description); every other script is named by the code its pair runs; written only by `label_import`, outside the journal. Usage is not here: it is `script_reference_info`'s                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| `stats_chain`                      | prefixed keys                                                                | chain chart snapshots                                                                                                                                                                                                                  | Daily/hourly/epoch/miner/block stats (activity rows: [one kind per transaction](#stats_chain-activity-rows-one-kind-per-transaction)); the activity address rows of a bucket behind the coverage floor may linger until the one-bucket-a-batch prune drains its backlog, so two stores of one chain can differ there for a while (nothing reads them; see [activity address rows](#stats_chain-activity-address-rows))                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| `stats_dao`                        | prefixed keys                                                                | DAO snapshots                                                                                                                                                                                                                          | DAO daily snapshots (including exact unclaimed and frozen phase-1 compensation), plus latest/top summaries; sealed aggregates in bulk build                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| `stats_hodl`                       | prefixed keys                                                                | HODL/chart snapshots                                                                                                                                                                                                                   | HODL waves, cell distribution, address cohorts                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| `hodl_capacity_by_date`            | creation day `YYYYMMDD` (8B ASCII, UTC+8)                                    | i128 LE (16B), > 0                                                                                                                                                                                                                     | HODL wave tracker: live capacity per cell creation day (a day with no live capacity has no row); scalars in `sync_meta` `hodl_cursor`. Written per block that moves it (B-4)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| `cell_dist_cohort_by_month`        | cohort month `YYYY-MM` (7B ASCII)                                            | (used, balance): 2 × i128 LE (32B), >= 0                                                                                                                                                                                               | Cell-distribution tracker: address cohort accumulator by first-seen month; bucket totals in `sync_meta` `cell_dist_cursor`. Written per block that moves it (B-4)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| `stats_script`                     | prefixed keys                                                                | ScriptDailyDelta                                                                                                                                                                                                                       | Script daily deltas (per `code_hash` + `hash_type` + lock/type + day; sealed in bulk build)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| `stats_token`                      | prefixed keys                                                                | token rollups + deltas                                                                                                                                                                                                                 | Token transfer totals, hourly buckets, and daily deltas (sealed in bulk build)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| `stats_spore`                      | prefixed keys                                                                | spore rollups/indexes                                                                                                                                                                                                                  | Spore/cluster daily + hourly + owner stats and the spore type index (the outpoint indexes moved to `object_outpoints` / `object_outpoint_by_id`, C-4b)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| `stats_mnft`                       | prefixed keys                                                                | mNFT rollups/indexes                                                                                                                                                                                                                   | mNFT daily + hourly + owner stats and the object type index (statistics only: the outpoint indexes and the unindexed `.bit` marker moved to `object_outpoints` / `object_outpoint_by_id`, C-4b)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| `script_versions`                  | version_hash                                                                 | ScriptVersionInfo                                                                                                                                                                                                                      | Canonical script code version rows keyed by `H(script_code)`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| `script_versions_by_label`         | label_len + label_key + version_hash                                         | empty                                                                                                                                                                                                                                  | A version row's copied name and the version (written with the copy by label import and the block writer). No reader: it goes with the copies at the next layout change                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| `script_families`                  | family_id (string)                                                           | ScriptFamilyInfo                                                                                                                                                                                                                       | Script family metadata (groups related script versions), its usage (the rollup's) and, for a family the registry declares as a retired Type ID reference (registry 14, `[<network>.retired]`), `retired_type_id` (`RetiredTypeId { reference_hash, retired_at_block }`), written only by `label_import` (outside the journal) and carried by the rollup as it found it; `None` for every other family                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| `script_versions_by_family`        | family_id + version_hash                                                     | empty                                                                                                                                                                                                                                  | Script versions indexed by family                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| `script_reference_info`            | hash_type (1B) ‖ reference_hash (32B) = 33B                                  | ScriptReferenceInfo                                                                                                                                                                                                                    | One script's own usage, by its pair: cells ever and live, capacity and occupied capacity, as lock and as type. The only usage counters of a script; written by the indexer (bulk final snapshot, live journal)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| `script_reference_to_version`      | hash_type (1B) ‖ reference_hash (32B) = 33B                                  | version_hash                                                                                                                                                                                                                           | Script reference to version mapping                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `script_family_by_name`            | family_name (string)                                                         | family_id                                                                                                                                                                                                                              | Reverse lookup: family name -> family ID                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| `sync_meta`                        | fixed keys                                                                   | Typed records / JSON monitoring bytes                                                                                                                                                                                                  | Fixed keys only: tip/status/runtime/progress/memory, the pending fork reconciliation, deep-fork state, bulk session marker, background tasks, network identity, and genesis economic baseline                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| `dob_decoded`                      | spore_id (32B)                                                               | DecodeOutcome (Decoded(DobDecodedEntry) \| Failed(DobDecodeFailure))                                                                                                                                                                   | Cached CKB-VM DOB decode outcome (bulk-disabled, populated after sync catches up to tip). Failed is written only for deterministic failures; transient RPC failures are not persisted. Rollback class `Journal`: the DOB decode worker only queues outcomes; the live writer applies each one, together with the spore's media profile (`spore_data`) and its cluster's tier counts (`cluster_agg`), in a live batch's last block's scope, so a rollback of that block undoes all three. The worker makes one pass per indexer process: a decode a rollback undid is decoded again at the next indexer start, and outcomes still queued at a shutdown (the queue is in memory) are dropped, their spores decoded again at the next start. An outcome names the decoded instance by its creating transaction; against an object the id no longer names (a reorg recreated it) it writes nothing. All pending outcomes are applied by the next live batch in one block's scope, with no cap: measured on mainnet 2026-11-05, the post-bulk pass over 32,789 spores journaled about 66k entries / 10.8 MB in its two live batches (8.59 MB in one block); at that rate the 30 MB per 1,000 blocks journal budget is reached at roughly 75,000 pending outcomes.                                                                                                                                                                                                                                                                            |
| `lock_scripts`                     | lock_hash (32B)                                                              | LockScriptEntry                                                                                                                                                                                                                        | Lock script components by hash (survives cell consumption for address resolution)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| `dao_live_agg`                     | kind(1B) + kind-specific key (see [Derived Aggregates](#derived-aggregates)) | signed components, 16B LE each                                                                                                                                                                                                         | **Derived** (bulk-disabled): live NervosDAO cells by depositor lock, deposit epoch and (deposit, request) epoch, plus one global row                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| `object_collection_activity_count` | collection_id (32B, padded)                                                  | `[count]` (16B LE)                                                                                                                                                                                                                     | **Derived** (bulk-disabled): `object_collection_activities` rows per collection — the Spore cluster `activitiesCount`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| `bit_cell_by_account`              | account_id (20B) + `.bit Cell` identity id (32B)                             | `[1]` (16B LE)                                                                                                                                                                                                                         | **Derived** (bulk-disabled): live `.bit Cell` items naming each `.bit` account                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| `tx_group_cycles`                  | block_number (8B BE) + tx_index (4B BE) = 12B, the canonical slot            | TxGroupCyclesRecord (Complete(TransactionCycles) \| Failed)                                                                                                                                                                            | Lazy script-group cycles of one transaction, written by the on-demand cycles worker after the block committed (bulk-disabled); `RangeByBlock`: removed with its block on rollback                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| `object_outpoints`                 | kind (1B) + outpoint (34B) = 35B                                             | the object id, verbatim                                                                                                                                                                                                                | Object outpoint index (C-4b, from `stats_spore` 0x13 / `stats_mnft` 0x17, 0x18, 0x19, 0x25): which object an output carries. Kind (`keys::object_outpoint_kind`): `0x01` Spore / did:ckb / `.bit Cell` / `.cell` name item (a reader by out point knows the standard from the cell's type script), `0x02` mNFT class, `0x03` mNFT token, `0x04` `.bit` account, `0x05` unreadable-protocol marker (value: protocol code (1B) ‖ reason code (1B) ‖ detail (u64 BE), 10 bytes, `ckbadger_store::unread::UnreadableProtocolMarker`; layout 15, it was empty), `0x09` protocol infrastructure (the DAS root AccountCell; empty value; layout 15, it was a `0x05` row). Written once per object output (live: in its block's scope; bulk: final snapshot); rollback class `Journal`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| `object_outpoint_by_id`            | kind (1B) + id (1–32B, verbatim) + outpoint (34B)                            | empty (spore, `.cell` name), or one `AssetAction` byte (did:ckb, `.bit Cell`, `.bit` account)                                                                                                                                          | Every outpoint of one object (C-4b, from `stats_spore` 0x1A / `stats_mnft` 0x1F), and an identity's output action. Kind (`keys::ItemById`, one an item; a reader by id names it): `0x01` Spore, `0x04` `.bit` account, `0x06` did:ckb item, `0x07` `.bit Cell`, `0x08` `.cell` name (re-sync round D, round 2: the did:ckb, `.bit Cell` and `.cell` rows were under `0x01`). Ids are variable-width: a reader bounds the scan by kind + id and keeps only keys of its exact length. Rollback class `Journal`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| `reorg_events`                     | `reorg:<13-digit ms>:<32 hex uuid>` (52B ASCII, chronological)               | ReorgEvent                                                                                                                                                                                                                             | The reorg-event history (C-4b, from `sync_meta`): each automatic fork switch and deep-fork detection, with its reconciliation links. Written by reorg handling only, outside any journal; rollback class `Never` (a rollback is recorded here, never undone); bulk-disabled                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| `token_labels`                     | type_script_hash (32B)                                                       | TokenLabel                                                                                                                                                                                                                             | The curated token labels (`docs/metadata/tokens/`) label import read for the network (name, symbol, decimals, icon, description, standard), by the token's type script hash. Written only by `label_import`, outside the journal (it deletes the labels no entry carries any more); never journaled. A label never makes a `tokens` row and never enters one: no writer reads it; the API joins it to the token's row when it reads the token (`token_identity`, by `TokenInfo::attach_label`; resync fix rounds M1 and 2, B)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| `live_code_cells_by_type`          | type_script_hash (32B) ‖ outpoint (34B) = 66B                                | binary (32B data hash) ‖ Type ID flag (1B, 0/1) ‖ lock code hash (32B) ‖ lock hash type (1B) ‖ lock args (`LiveCodeCellValue`, layout 9; one codec, a short value, another flag or a hash type CKB does not define refused, key named) | One row per live code cell (data starting with the ELF magic, `keys::is_code_cell`) with a type script, Type ID included (lane "scripts list"; resync fix round S3 indexed the generic ones only): what a generic type reference runs is the distinct binaries of its generic rows, and a reference's custody class is its rows' locks'. A cell's data, type script and lock never change while it lives, so a row is written when the code cell is created and deleted when it is consumed, by the live rollup step in that block's journal scope (a generic one by `GenericTypeCodeChange`, with the output's lock; a Type ID one by `TypeIdCodeCellChange`: a consumed Type ID input is the code cell exactly when its data hash is the reference's binding, the condition lineage retires the binding on), and by the bulk snapshot at finalize from the loop that settles generic references (per code cell: the live slot's type, Type ID test and lock; nothing per transaction or cell). Read by one prefix seek per reference (the live rollup reads the generic rows only and refuses a Type ID row under a reference it reads as generic; the API's `resolve_live_type_reference` reads them all, no cell), never a read of the type's whole live set (resync fix round S3). One Type ID script has at most one live cell by consensus; a store holding two live code cells under one (no consensus-validated chain has one) is refused by the live rollup, which reads that reference as generic and meets its Type ID rows |
| `net_nodes` **(network store)**    | peer_id (raw bytes)                                                          | NodeRecord                                                                                                                                                                                                                             | TTL-retained same-network crawler-Identify records, latest dialability, and exact Discovery evidence                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| `net_stats` **(network store)**    | `0x00` singleton, or metric(1B)+gran(1B)+bucket(8B BE)                       | LatestStatus / HistoryPoint                                                                                                                                                                                                            | Checked completed dial/session/Discovery aggregates plus time-bucketed verified/reachable/share history                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| `net_crawl` **(network store)**    | `0x00` singleton, or `0x01` + peer_id                                        | ActiveCrawl / CrawlCandidate                                                                                                                                                                                                           | Durable logical-round state: dial aliases, target-centric advertisements, direct sessions, active probes, and stable completed evidence                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |

### Cell-by-Code Index Note

`cell_by_lock_code` / `cell_by_type_code` keys carry the script's `hash_type` byte directly after
the 32-byte code hash (75-byte keys: `code_hash(32) + hash_type(1) + block(8 BE) + outpoint(34)`).
Runtime script reference identity is `(reference_hash, hash_type)`, not bare `code_hash`, so each
reference form occupies its own contiguous key range. A reader seeking one form
(`encode_cell_code_index_prefix`) reads exactly that form's rows — a sparse form under a dense code
hash costs its own row count, never the whole code-hash prefix, and pagination inside a form is
exact with no cross-form filtering.

The other cell indexes (`cell_by_lock`, `cell_by_type`, `cell_by_data_hash`) are keyed by a full
script hash or data hash, which already encodes `hash_type`, so they keep the 74-byte
`hash(32) + block(8 BE) + outpoint(34)` shape.

### `identity_data`: a `.cell` name's first byte and its parties' width

A `.cell` name's extra (`IdentityExtra::DotCell`) keeps its data's first byte as the chain has it
(`first_byte`): its data layout is that byte with the high bit cleared (3 or 4; the read knows
first bytes 0x03, 0x04, 0x83 and 0x84), and its high bit is kept and given no meaning. Its owner
and manager are kept at the width that layout stores them (`ParticipantId`): the first 20 bytes
of the lock hash under layout 3 (`LockPrefix`), the whole lock hash under layout 4 (`Lock`),
never padded or cut. A live layout 4 name's `owner_lock_hash` is its whole owner; a layout 3
name's is none, and a consumed name's is none (its extra keeps the last owner). The owner index
(`dotcell_name_by_owner`) and the holder counts (`stats_identity`) key a name by its owner's first
20 bytes under either layout (store layout 15, lane "protocol drift", V).

### `identity_by_collection`: `.cell` parent→child rows

Beside the `(sentinel, identity_id)` row every identity has, a `.cell` sub-name gets a second row
keyed `pad_id_32(parent_id) ‖ child_id` — the parent's 20-byte name id zero-padded to the
32-byte collection slot, then the child's 20-byte id; the value is empty.

- The index lists **every** sub-name ever registered under the parent, recycled
  (`is_live = false`) ones included — the same "ever registered" semantics as the sentinel rows.
  Liveness is decided on read: the API's children listing filters `is_live` and pages by child
  id.
- The forward writers file the row when the sub-name is first inserted (live
  `db/writer/dotcell.rs`, bulk `sync/bulk_build/owners/object.rs`). The live writer writes it in
  its block's scope, so the block journal removes it again when that block is rolled back.

### `activities` value: item deltas

`TxActions` carries one `ItemDelta { item_id, kind, magnitude, negative }` per item a transaction
moves. `magnitude` is `TokenBalance`, the wide (256-bit) type of every token amount that is a sum:
a party's net of a token is a sum of cell amounts, and a valid transaction takes it above
`u128::MAX` (in owner mode the token scripts check no amount: two cells of `u128::MAX` minted to
one lock). A cell's own amount stays the chain's `u128`. In the row the magnitude is stored
COMPACT (`ckbadger_common::token::compact`): one length byte `n` (0 to 32) and the value's `n`
big-endian bytes without a leading zero byte, strict on decode. A token delta of 100,000,000 takes
5 bytes (a fixed `u128` took 16), an object or identity delta (a count of 1) takes 2,
`u128::MAX` 17, the widest value 33. A `token_transfers` row holds its `amount` the same way.
The field's strict decode does not make a row strict (with a variable-length field inside, a row
of another layout can decode as a wrong value and leave bytes over), so each of the two rows is
decoded as exactly one record, bytes left over refused, by its one decoder, which every reader of
the row uses: `decode_stored_tx_actions` for an `activities` value and
`TokenTransferRecord::decode_stored` for a `token_transfers` value (its refusal names the row's
key). `kind` is `ItemKind::{Token, Object, Identity(IdentityStandard)}`: an identity delta keeps
the standard the builder emitted it for, because `.cell`, `.bit` and short did:ckb ids are all 20
bytes and the id alone cannot say which standard it belongs to. `ItemKind::tag()` is the one
kind → participant-tag mapping. The value is bincode, so this is a layout change covered by a
re-sync, not migrated.

`TxActions.protocol_actions` carries one `dotbit` action per `.bit` account a DAS transaction's
`ActionData` is about (`db/writer/dotbit_detector.rs`): `{ protocol: "dotbit", action: <ActionData
action verbatim>, metadata: { accountId: "0x<20-byte id>" } }`. Subjects are the accounts only created
or only consumed (registration, recycle) or, when every account is on both sides, all of them (renew,
edit, transfer, …); ring neighbours whose `next` was rewritten are not subjects.

`TxActions.protocol_actions` carries one `fiber` action per Fiber-role cell of the transaction
(`db/writer/fiber_detector.rs`, from the transaction's shape alone, layout 13): one per Fiber-role
input in input order (`force_close` / `channel_close` for a funding cell, `commitment_revocation` /
`settlement` for a commitment cell; the FIRST Fiber input owns the transaction's first commitment
output) and one `channel_open` per funding output, each naming its cell's out point (`channelOutpoint`,
`commitmentOutpoint`, `oldCommitmentOutpoint` / `newCommitmentOutpoint`, `0x` + the 36-byte key).
The channel rows give the commitment output to the first TRACKED Fiber input instead; the two
differ only when an untracked commitment-lock cell is spent ahead of a tracked one in a transaction
with a commitment output, and the channel row is the store's reading (`docs/ACTIVITY_SYSTEM.md`,
FiberDetector). The activity statistics count each action of a non-cellbase transaction
(`protocol_action_counts`, one per protocol action), so a transaction with several Fiber cells
adds one `fiber:<action>` count for each: two funding outputs in one transaction are two
`fiber:channel_open`.

### `tx_actions_by_bucket`: the global activity filter index

`ckbadger_store::classify_global_bucket(&TxActions)` is the one classification behind every
global activity filter (`dao`, `token`, `object`, `identity`, `protocol`, `script`, `ckb`); its
enum discriminant is the key's first byte. Precedence: item-action protocols claim their
class (`dao` actions → Dao, `dotbit` and `dotcell` actions → Identity), then any other protocol action →
Protocol, then the participants' aggregate tags (DAO, token, object, identity), then type/lock
script calls → Script, else Ckb. Cellbase has no row (it has no `activities` row either). The same
classification is the kind the daily and hourly activity rows count a transaction in
([`stats_chain` activity rows](#stats_chain-activity-rows-one-kind-per-transaction)). The address
feed's filter (`matches_activity_filter`) is a different question — what a transaction did for one
participant, from that participant's tags, so one transaction can match several of an address's
filters — and keeps its own rule.

- **Write.** `StoreBatch::put_tx_actions` puts the bucket row in the same batch as the
  `activities` row (live sync), and bulk build pushes it beside the `activities` row in
  `build_history_rows_for_block` (Class A). Both classify each transaction once
  (`ClassifiedTxActions::classify`) and derive the key from that classification
  (`ClassifiedTxActions::bucket_key`).
- **Read.** `list_tx_actions_page_by_bucket` seeks the bucket from the cursor and loads the page's
  `activities` rows by their 12-byte keys with one `multi_get`, completed with one `tx_index` and
  one `block_headers` read. A row without `TxActions`, or one whose `TxActions` classifies
  elsewhere, is an error naming the position. Rows are canonical by construction, so the read does
  no per-row canonicity lookups.
- **Rollback.** The row is written in its block's scope, so the block journal records its
  creation and a rollback deletes it (`Journal` class: unlike `activities`, its key opens with the
  bucket, not the block number). Pinned by the rollback property suite
  (`crates/indexer/tests/rollback_property.rs`).
- **Verify.** `global_activity_bucket_index_consistency` (S32, `docs/TESTING.md`).

### `collection_activity_daily`: a collection's activity per day

One row per (collection, UTC+8 stats day of the block's chain time) on which the collection's
activity rows (`object_collection_activities` / `identity_collection_activities`, the same
32-byte padded collection id) carry a mint, transfer or burn. Value: `CollectionActivityDailyCounts
{ mint_transactions, transfer_transactions, burn_transactions }` (bincode, 24 B). Spore clusters
(and the sole-Spores sentinel), m-NFT classes and the four identity sentinels alike.

- **Rule.** `CollectionActivityDailyCounts::of_actions`: each activity row adds 1 to each of
  minted / transferred / burned its `actions` carry, by the one collection vocabulary
  (`AssetAction::collection_change`, the mapping the API's `collectionContext` names each item's
  change by, but for a Spore's or an m-NFT's classified Transfer that no holder gained and no holder
  lost, which the feed calls `remadeSameLock` and this counts a transfer): Mint is minted, Transfer transferred, Burn and Recycle burned (a row with both is one
  burn transaction), Renew and Update updated, which adds nothing. A row can add to more than one,
  and a day whose rows add nothing has no row. Before layout 14 a Recycle added nothing, so the
  `.bit` collection's calendar showed no burn (252,391 mainnet rows carry one) and a `.cell`
  recycle (`dotcell:recycle`, the one other writer of a Recycle) none either. The `action` filter
  of an identity collection's list (`/assets/identities/{id}/activities`) matches the stored
  action by its name, not this vocabulary: `burn` lists the rows holding a Burn, `recycle` those
  holding a Recycle, while the calendar's burns count both (a `.bit` or `.cell` collection's
  burns are its `recycle` rows, a did:ckb or `.bit Cell` collection's its `burn` rows). The
  object collections' and Spore clusters' lists take `mint`, `transfer` and `burn` alone
  (`normalize_activity_action_filter` and the clusters' `normalize_cluster_activity_action_filter`;
  `recycle` there is refused), whose rows hold no Recycle.
  `CollectionActivityDailyDeltas::add_row` folds a row into its `(collection, day)`; both sync paths
  and the API test fixtures call it.
- **Write.** Live: every site that writes a collection activity row folds it in the same place
  (`ObjectCollectionActivityAccumulator::flush` for the object collections,
  `resolve_identity_tx_activity` for `.bit`, did:ckb and `.bit Cell`, the `.cell` row in the
  activity loop), per block (`CollectionActivityDailyBlockDeltas`);
  `stage_collection_activity_daily` then reads each touched `(collection, day)` once through the
  batch (`StoreBatch::get_current_many`, one `multi_get`) and writes it in the scope of every block
  that adds to it, with its value at the end of that block, into the batch's atomic domain commit.
  Bulk: `build_history_rows_for_block` folds each row it pushes into the block's day (the object
  collections' and `.cell`'s), and `HistoryBuildResult::add_identity_collection_rows` each row the
  object reducer built where it reduced the items (`.bit`, did:ckb, `.bit Cell`), after the
  batch's reducers; `ActivityStatsAccumulator` keeps the open days and writes a day once, when the
  chain-time watermark passes its UTC+8 end (`seal_collection_daily`, after both; Class C, like
  `ACTIVITY_DAILY`), the rest at finalize.
- **Rollback.** The block journal writes each row back to its value at the end of the target
  block. Pinned by the rollback property suite (`crates/indexer/tests/rollback_property.rs`).
- **Read.** The insights `weeklyActivity` (`completed_week_calendar`) folds the collection's rows
  into Monday weeks: O(days), no activity, transaction or header read. `/assets/objects/{id}/activities`
  rows carry `chainTime`, the clock their day is taken from.
- **Verify.** `collection_daily_activity_consistency` (S35, `docs/TESTING.md`).

### `addr_txs` value: a closed transaction type

`AddrTxValue { capacity_change, flags, tags }` (both `addr_txs` and `addr_txs_by_prefix`) stores
`flags` as `AddrTxType`, a `#[repr(u8)]` enum on the same single byte as before: `0` received,
`1` sent, `2` internal, `3` transfer, `4` named (a party a protocol named that holds no cell). A
byte outside `0..=4` fails when the row is decoded, naming the byte, and every reader propagates
that error with its lock/block/tx context — a corrupt byte is never rendered as some default
label. The stored bytes of every valid row are unchanged.

**The senders bit** (resync/int): `ParticipantDelta.tags` bit 8 (`TAG_INPUT`, `0x100`) says the
participant's lock is the lock of at least one input of the transaction. It lives in the
`tx_actions` row and, through `AddrTxValue.tags`, in the `addr_txs` / `addr_txs_by_prefix` rows:
domain store only, `CF_CELLS` untouched, and no value changes size (`tags` was already a `u16`).
A rollback deletes the rows of the blocks it removes, and the bit with them. A store built before
the bit holds rows without it, which would read as "nobody sent": the store layout stamp
(`STORE_LAYOUT` 2 and later) refuses such a store before any read or write; delete RocksDB and re-sync
from genesis.

**`addr_balance.cellbase_txs_count`** (W5) counts the cellbase transactions among `txs_count`.
Both forward paths increment it through `AddressBalance::cellbase_tx_increment` — bulk inside the
address reducer's existing row update, live in the parser's `fold_tx_address_deltas` — and a
rollback restores it with the rest of the row from the block journal. Cellbase rows are the only
`addr_txs` rows without a `CF_TX_ACTIONS` row, so `CkbadgerStore::address_activity_count`
(`address_tx_count - cellbase_txs_count`) is the one definition of an address's activity count,
served as `total` on the unfiltered `/addresses/{addr}/activities`. The `AddressBalance` bincode
layout changed and requires a genesis re-sync.

### Script Modeling Note

Script version metadata lives in `script_versions`, a version's words (name, description, website,
category) in its family's `script_families` row, written by `label_import` (a version row's own
copies of the words are not read: below). Script resolution (reference -> version) is performed at API query time
from the indexer's script rows and the two code-cell indexes (`cell_by_data_hash`: "a code cell
carries this binary" is one prefix seek; `live_code_cells_by_type`: a type reference's live code
cells with their binary, lock and Type ID flag), reading no cell (lane "scripts list"); a
version's code cell instances are listed from `cell_by_data_hash` with their cells.

The DAS config's type-id table (did-contracts `TypeIdTable`: `balance_cell` third, `income_cell`
fourth, as mainnet's ConfigCellMain witness holds them: the type-104 witness the transaction
`0x70a94fe9…` (block 13,858,291) carries; the live ConfigCellMain cell, since block 15,198,998,
holds its entity in its data in another layout, which was not read as a table) names
`0xebafc1eb…` the BalanceCell type (".bit Balance Cell", `bit-balance-cell`) and `0x6c1d69a3…` the
IncomeCell type (".bit Income Cell", `bit-income-cell`), each a label only (no protocol, no item)
with its current code cell's binary (re-sync round E, round 7, S6). A store written before named
the balance type ".bit Income Cell" and counted its cells under that family, and held no family of
the income type.

A script is its pair `(code_hash, hash_type)`: the same 32 bytes by `type` and by `data` are two
scripts (by `type` the hash of a type script, a Type ID; by `data` / `data1` / `data2` the hash of
the code's data, run in three VMs). Both script rows are keyed by the pair, and neither is read by
the code hash alone:

- `script_info` is the registry's label of a pseudo deployment's pair, keyed `code_hash ‖
hash_type`: Zero Lock is `(0x00…00, data)`, Type ID is `(0x…545950455f4944, type)`. A pseudo
  deployment has no code cell, so no code names it; every other script is named by the code its
  pair runs (below), which needs no row here. `label_import` is its only writer (outside the
  journal, `OutsideWriter::LabelImport`): it writes the active pseudo deployments' rows and deletes
  every other row of the CF, so a removed, disabled or corrected entry leaves no stale label (the
  precedent: ebf06909 corrected a reference hash, and the old pair's row stayed named). The delete
  cannot remove a row an active entry names: the rows it keeps are exactly the active pseudo
  pairs it writes. It holds no usage.
- **The registry's three shapes.** A script's file (`docs/metadata/scripts/<slug>.toml`) states, for
  each network, exactly one of: its `versions` (`[[<network>.versions]]`: a binary and the reference
  it is registered by), a `pseudo` deployment (Zero Lock, Type ID: a pair with no code cell, named
  by its `script_info` row above), or (registry 14) a `retired` Type ID reference declared as a
  script of its own (`[<network>.retired]`: `code_hash`, `hash_type = "type"`, `args`, the Type ID's
  args, and `retired_at`, the block whose transaction consumed its Type ID code cell with no
  successor). Declare only a Type ID whose cell was consumed with no successor: what label import
  and the family rule prove is that the reference runs no code at the store's tip, not that no cell
  under it lives on. A Type ID whose cell was replaced by one holding data that is not code runs no
  code too, and passes; its holder can put code in that cell again, and from that block the family
  rule refuses every live batch (a deployment under a declared reference at or past its block).
  `build.rs` and `label_import` refuse a file with none or two, a `retired` pair that is not by
  `type`, and a `retired_at` of 0; `label_import` refuses a `code_hash` that is not the hash of the
  Type ID script with those `args` (`build.rs` has no hashing dependency; a test holds every bundled
  file). A declaration registers no pair (no protocol, lock or layout reads it), no label row and no
  version: label import writes it into its family's `script_families` row (`retired_type_id`) and
  clears it from a row whose file no longer declares it on the store's network. It registers none of
  the binaries its code cell held, and none of them is a registered version: a binary has the family
  the registry or a registered Type ID's lineage gives it, or none (of the first `.bit` account
  deployment's three, `63fa1a6a` has no family, and `e683b041` and `1c288436` have theirs by the
  lineage of `.bit Lock`'s and `.bit Account`'s registered Type IDs). Label import refuses, before
  any write, a declared reference that a version registers or a pseudo deployment names, one two
  families declare, one under which a code cell is observed deployed at or past its `retired_at`,
  and, on a store synced at or past its `retired_at`, one whose Type ID is still bound to a binary
  (it still runs code at the synced block; below the block nothing is known yet, and the live
  rollup's forced step at the block refuses then); of these, the family membership index
  (`ScriptFamilyMembershipIndex::new`) refuses, in the rows it is built from, a declared reference
  that a version registers, one two families declare, and a deployment under one at or past its
  declared block; it never sees a pseudo deployment's pair or a declaration's `args`, which label
  import alone checks. Built at a block (the synced block, in the API), it refuses a declared
  reference that runs code at or past its declared block whenever it resolves one of its forms, on
  every rollup step, at bulk finalize and on every API read that names it; label import's preflight
  reads the same contradiction once, at start, before any write. What is checked of `retired_at`
  (the lead's ruling D2): the block a binding retired at is not a stored fact, so no exact check is
  made at the retirement event. Two checks are the rule: at a tip at or past the block the reference
  runs nothing, and no deployment under it is at or past the block. A block declared too late leaves
  the old rule in force between the true block and the declared one and no wrong row at or past it.
- **The one naming rule** (`crates/api/src/utils/script_naming.rs`, `ScriptRegistry::name`): a
  pseudo pair is named by its row; every other pair is named by the family of what it runs
  (`ckbadger_store::ReferenceCode`, decided by `ScriptFamilyMembershipIndex::family_of_form`, the
  one function the indexer's family counts and every API name read, so counting and naming agree):
  - by `data*`: the binary whose data hash it is;
  - a registered native Type ID reference: its registration's family, whatever binary it runs or
    ran, from its first observed deployment (lane X); an unregistered one: the binary its Type ID
    is bound to (the indexer's `script_reference_to_version` binding, written only from Type ID
    lineage), and, retired, none; a retired one the registry declares as a script of its own
    (registry 14) has, from its declared block on, the declaring family, and nothing beside its
    name (it is the registry's own reference for that script);
  - a generic (non Type ID) type reference: the binaries its live code cells hold (only code is a
    binary). One binary: its family. Several: the family they are ALL versions of, and none where
    they belong to two families or any is outside the registry (anyone who can create a cell under
    a permissive type script can stand a second binary beside a registered one; the lookup says
    `ambiguous` either way). None: no family (the indexer binds no generic type reference). The
    indexer counts it the same way: bulk build settles it once at finalize, tracking nothing per
    transaction (each `cell_by_data_hash` row, every code cell of the run, looked up in the run's
    live set: live and under a type script that is not Type ID, its binary is what that reference
    runs), and writes those cells to `live_code_cells_by_type`; the live rollup reads a generic
    reference's live code cells from that index (one prefix seek per reference, its code cells
    only, never the type's other live cells), and moves the index and the answer with the batch's
    code cells, block by block, in each block's journal scope (resync fix round S3). A code cell is
    a cell whose data starts with the ELF magic (`keys::is_code_cell`); its data and its type
    script are fixed for its life, so a reference's answer changes only when a code cell under its
    type is created or consumed. The API reads the same index (`resolve_live_type_reference`) and
    nothing else: a Type ID reference's live code cell is a row too, flagged (lane "scripts list";
    it read the type's first live cell, with its payload, to learn whether the type is Type ID).

  A pair that resolves to no deployment has no name (the API answers "Unknown" or `null`), but a
  retired registered Type ID reference, named by the family of its observed lineage (a retired
  unregistered one has none), and a retired Type ID reference the registry declares, named by its
  declaring family from its declared block on (both above); and a pair never borrows the name of
  the code hash by another hash type. Where the named pair is not
  the registry's registered reference for that version (`ScriptVersionInfo.registered_references`),
  the response carries the pair's hash type beside the name (`nameBy`, `lockKindBy`, …). A pair
  with a label row that also resolves to code is an inconsistency, refused with its pair named.

- `script_reference_info` is a pair's own usage, keyed `hash_type ‖ reference_hash`, the only usage
  counters of a script (bulk build's script owner reduces it per pair; live sync applies it per
  pair under the block journal). `DailyActivityStats.script_counts` is keyed by the pair too
  (`"<code hash hex>:<hash type label>"`, `ckbadger_store::script_count_key`).

Until lane rd/api-lock-names, `script_info` was keyed by the code hash alone and also carried usage
counters lumped over every hash type of the code hash (and four deployment fields nothing wrote):
a lock by `(X, data)` was named and counted as `(X, type)`. The new key, the dropped counters and
the pseudo-only rows take effect by a genesis re-sync (`STORE_LAYOUT` 2, the re-sync set's
stamp, and later refuse an older store); there is no migration.

**Protocols by their pair (resync/protocol-pairs).** The indexer recognises a protocol, and a
standard lock, by the pair its script runs: one registry (`parser::registry::PROTOCOL_REGISTRY`,
built from `docs/metadata/scripts/*.toml`) keyed by `(code hash, hash type)`, read for ONE network,
the store's (`ProtocolRegistry::script_on` and the lookups beside it, the xUDT-compatible pairs,
`SCRIPT_LAYOUTS`; layout 13, re-sync rounds B and E), by every detector, lock and type alike, the
bulk path's semantic tags, the API's cell protocol slug, hints and lock-args decode, and Fiber's
role. There is no lookup of both networks' pairs together. A registered script runs at each
deployment's registered reference on that deployment's network (`canonical_ref_hash` by
`canonical_hash_type`, or a pseudo deployment's pair; by `type` on the network whose deployment
lists it, by a data hash type on both) and at each registered version's binary by every data hash
type on either network (`version_hash` by data, data1 and data2) ONLY where the version's
`binary_pairs` is `validated`: its contract's source shows it validates a cell of its own script
under them as under its reference (re-sync round E, rule 2; round 5, K1: `not_validated` and
`unread` register none). A deployment's own reference (by `type`, or a canonical data-hash
reference such as xUDT's or the Shadow Lock's) is not a version's binary pair and stays. A lock runs only when its cell is spent, so anyone can create
a cell whose lock names the OTHER network's Type ID: it runs no code here and can never be spent,
and it is a cell under a lock nothing registers (no action, count or label; a standard lock of
the other network is a lock the transaction calls). For a type script the network changes no
answer (a type runs when its cell is created, and the other network's Type ID cell cannot be made
here). Among the protocols the item protocols (Spore, Cluster, m-NFT issuer / class / token,
did:ckb, `.bit` AccountCell, `.bit Cell`, `.cell` name): the pair classifies a cell as the
protocol's (its semantic tag), and whether it is the protocol's item, and which, is the protocol's
ONE read of the cell's own bytes (`parser::protocol_cell`, layout 13, re-sync round C; see
"Protocol history" below), which reads a `.cell` name's namespace by the store's network. Nothing
else is that protocol: a cell locked by a protocol lock's code hash under another hash type
(anyone can create one; it runs a binary whose data hash is that code hash, which no deployment
holds) writes no channel, action, listing or claim and is a lock the transaction calls
(`lock_calls`). For a type script the pair is exact by construction (a type runs when its cell is
created). The upgrade catch: a `type` reference runs whatever its Type ID cell holds now, so the
pair stays the protocol's across upgrades; a binary pair names one version's code, so a new
version's binary is the protocol's only once that version is registered in the metadata, and a
cell under the new binary's data hash before then is no protocol's (registering it later needs a
re-sync to reclassify history). The rows this decides (protocol actions, Fiber channels, `.cell`
listings, max-supply claims, semantic tags, `lock_calls`) are `STORE_LAYOUT` 6's; the network and
`binary_pairs` are layout 13's, and every registered pair by network and role is pinned beside the
layout (`crates/indexer/tests/layout_rows.rs`).

Whether a binary's data-hash pairs are a protocol's, from the contract's source (re-sync round E;
each version's evidence is the comment beside its `binary_pairs`):

| Script                                                                                                                                                        | Value         | Why                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Spore, Cluster (and the cluster agent / proxy)                                                                                                                | validated     | spore-contract 0.1.0, 0.2.2-beta.1/2: each checks its own group (`GroupInput`, `GroupOutput`)                                                                                                                                                                                                                                                                                                                                                                                          |
| m-NFT issuer, class, token, mainnet                                                                                                                           | validated     | ckb-nft-scripts b5af002e (the Lina deployment): each checks its own script's code hash and hash type                                                                                                                                                                                                                                                                                                                                                                                   |
| m-NFT issuer, class, token, testnet                                                                                                                           | unread        | the source read (develop 88caddde) is not shown to be the deployed testnet build                                                                                                                                                                                                                                                                                                                                                                                                       |
| did:ckb                                                                                                                                                       | validated     | did-ckb f37c14af: `check_type_id(0, 20)` on its own group                                                                                                                                                                                                                                                                                                                                                                                                                              |
| `.bit Cell`                                                                                                                                                   | not validated | did-contracts 5186304b: did-cell-type checks only the cells under its Type ID by `type` (`find_cells_by_type_id`)                                                                                                                                                                                                                                                                                                                                                                      |
| `.bit` AccountCell                                                                                                                                            | not validated | did-contracts 5186304b: account-cell-type leaves an AccountCell's creation and sale to types that find AccountCells by the configured Type ID alone                                                                                                                                                                                                                                                                                                                                    |
| `.cell` name f86bdba9 (blocks 20,515,964 to 20,583,637), sale lock f1160f64 (20,515,892 to 20,583,641), account lock a46c19f2, price 238e74e1                 | validated     | cells-contracts ac4780e, whose CI builds these four hashes (`.github/workflows/test.yml` 57-60): each finds its cells by its own script hash, a ring starts only by its namespace's genesis token                                                                                                                                                                                                                                                                                      |
| `.cell` name 99ea60a4 (blocks 20,583,638 to 20,943,807) and e44bd566 (from 20,943,808)                                                                        | validated     | cells-contracts 31e5a89 (the CI of 92bc69d builds it, `test.yml` 60) and 6d29dab2 (`README.md` 36, `test.yml` 61): each finds its cells by its own script hash, a ring starts only by its namespace's genesis token                                                                                                                                                                                                                                                                    |
| `.cell` sale lock 57cdfaa4 (blocks 20,583,642 to 20,943,807) and 00744b0f (from 20,943,808)                                                                   | not validated | cells-contracts 31e5a89 (`test.yml` 62 at 92bc69d) and 6d29dab2 (`README.md` 38, `test.yml` 63): the sale lock sells only by `type` (`NotByTypeId`; by a data hash type it opens for its seller alone), and account-cell-type counts an offer under the type pair alone                                                                                                                                                                                                                |
| `.cell` builds: the name's mainnet deploy build 8b800e1c and testnet build 76ed462c, the testnet sale lock a8476c83, the earlier testnet price build 6c063f01 | unread        | no public commit is that build                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| `.cell` testnet builds f863847f, 1b703764, ae2f3f10 (from blocks 23,201,198, 23,206,642, 23,213,534)                                                          | unread        | no source is public: data layout 4 and the first byte's high bit are read from the chain's cells (219 name outputs), not from source                                                                                                                                                                                                                                                                                                                                                   |
| sUDT, xUDT                                                                                                                                                    | validated     | ckb-production-scripts 26b0b4f1: each sums its own group                                                                                                                                                                                                                                                                                                                                                                                                                               |
| the xUDT-compatible UDTs (Stable++, ccBTC, USDI, wCKB)                                                                                                        | unread        | no public source found                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| Unique Cell                                                                                                                                                   | validated     | unique-cell beabe978: checks its own script                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| CKBFS                                                                                                                                                         | validated     | ckbfs 4ee6689b: finds its cells by its own script hash                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| Nervos DAO                                                                                                                                                    | not validated | the consensus pays compensation for its reference by `type` alone                                                                                                                                                                                                                                                                                                                                                                                                                      |
| RGB++ lock, BTC time lock                                                                                                                                     | not validated | utxostack/rgbpp 31dcb746 (the builds fac2c048 from block 12,583,398 and 1c629e18 from 12,583,455, each to 21,102,255) and RGBPlusPlus/rgbpp 590a2caf (6bc1ed25 and acf26018, from 21,102,256), each build's `checksums.txt`: the config (the BTC light client) is read from the transaction of the code cell its own pair names, so under a data hash type the spender chooses it                                                                                                      |
| Fiber funding, commitment locks                                                                                                                               | validated     | fiber-scripts a71e0997, 1afdf80d, ea844108 and 6bfcebfb, the commitment lock's builds (ff746c65 from block 15,514,335, f5e5879b from 15,903,909, 7e35b1d7 from 18,372,567, af248aab from 20,965,430; the funding lock's 148d9176 from 15,514,335 and afbdaace from 15,903,909, the builds of a71e0997 and 1afdf80d, and 17b1910f from 18,372,567, the build of ea844108 and 6bfcebfb), each build's `checksums.txt` and mainnet migration: each checks its own group by its own script |
| UTXOSwap intent lock, Stable++ locks and pool                                                                                                                 | unread        | no public source found                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| default lock, multisig, anyone-can-pay, omni-lock, pw-lock                                                                                                    | validated     | each checks its own group's witnesses                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| PW Lock testnet effe3774, the RGB++ lock and BTC time lock testnet builds                                                                                     | unread        | no public source read is shown to be that build, and no testnet node here holds the code cells' bytes to compare with a checksum (registry 14's fix round, D3)                                                                                                                                                                                                                                                                                                                         |
| JoyID, the Shadow Lock                                                                                                                                        | unread        | no public source found                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |

What each value does: `validated` registers the version's binary by data, data1 and data2 as the
script's; `not_validated` (the source shows the contract does not validate the cell there) and
`unread` (no source is shown to be that build) register none, one arm, the value saying why (round
5, K1); a deployment's own reference is registered whatever its version says (the Shadow Lock's
canonical reference is its binary by data1, so that pair stays and data, data2 do not; a
data-hash reference is a binary pair, so it is both networks'). The census of every binary whose
pairs are not registered (31 at round 6: every `not_validated` and `unread` version; registry 14
adds four `not_validated` builds, the RGB++ lock's and BTC time lock's of block 21,102,256 and the
`.cell` sale lock's 57cdfaa4 and 00744b0f, which the local node at tip 21,107,598 finds under none
of their data-hash pairs, as a lock or a type; its fix round adds PW Lock's testnet build
effe3774, now `unread`: no public source is shown to be its build, the mainnet node at tip
21,110,817 finds nothing under its data-hash pairs, and there is no testnet node here; and makes
the testnet RGB++ lock and BTC time lock builds `unread` rather than `not_validated` for the same
want of a source, which registers no pair either way), by data, data1 and data2,
as a lock and as a type, for a transaction ever and its live cells (round 6, M1): mainnet (the
local node, tip 21,104,089): none but the Shadow Lock's own data1 reference (2,439 live lock cells,
1,074,080 CKB); testnet (a public node, tip 23,176,817): two, the Nervos DAO binary `0x32064a14…` by
data as a type (1 live cell, 1,000 CKB, its first transaction at block 2,891,126: `not_validated`,
an ordinary cell) and the Shadow Lock's binary by data1 as a lock (440 live cells, 168,960 CKB, since
block 15,002,682), the Shadow Lock's testnet deployment, which its metadata lists since round 6
(M1): a testnet store imports, names and counts it as mainnet's. Its args layout was scanned on
mainnet (33 bytes, prefixes 0x00, 0x01, 0x07); on testnet three live cells hold 65-byte args, whose
calls answer a stated error naming the layout, as before M1 (round 7, Q5). The pairs K1 drops change
no row of either network's history.

The pair is not yet a version: `type` references are current-state dependent and may resolve
differently across upgrades, and exact version attribution for historical execution must come from
the transaction's actual `cell_deps`.

See [docs/SCRIPTS_CODE_CELLS_AND_REFS.md](./SCRIPTS_CODE_CELLS_AND_REFS.md) for the terminology and
model that future script schema refactors should follow.

### `tx_group_cycles`: lazy VM results

Key = the transaction's canonical slot, `block_number (8B BE) ‖ tx_index (4B BE)` — the
`tx_index` key. The value is `TxGroupCyclesRecord::Complete(TransactionCycles { block_hash,
cycles, groups })` or `Failed { block_hash, failure: ReplayFailure }`. Failure evidence is
fixed-size: dependency resolution, invalid chain data, lock/type group plus script hash, no groups,
or cycles overflow. Raw diagnostics are logged, never persisted or exposed by the public API. RPC
transport/body errors, RPC errors, uncommitted transactions and commit-block mismatches are
retryable: they leave both the group record and scalar cycles untouched. Open transaction pages
retry every two seconds while the node is unavailable and recover when it returns.

Only the indexer's on-demand cycles worker writes these records, atomically with
`tx_index.cycles`, after checking canonical identity; bulk emits no such row. Cellbase/genesis
transactions reject group records; a Complete record cannot regress to Failed. Failed may become
Failed or Complete. Readers resolve the transaction's canonical slot through `tx_hash_map` /
`tx_index` and read that key, then validate group sum and uniqueness. The CF is `RangeByBlock`: a
rollback range-deletes the rolled-back blocks' slots with `tx_index`, so a transaction re-included
by the winning branch has no record until the worker computes it again (until B-5c the record
lived in `sync_meta` under `tx_group_cycles:<tx_hash>`, which the journal rollback left behind).

### DAO Secondary Index Notes

- `dao_by_block`: key = `i64::MAX - deposit_block` (big-endian) + deposit outpoint, supports global DAO deposit pagination in newest-first order.
- `dao_by_lock_block`: key = `lock_script_hash(32B)` + block_desc + outpoint, supports per-address DAO deposit pagination.
- `dao_by_status_block`: key = `status(i16 BE)` + block_desc + outpoint, supports status-filtered DAO queries (`deposited/withdrawing/withdrawn`).

### `reorg_undo_log_by_block`: the block journal

Every row is one block journal entry (`docs/prompts/REORG_HANDLING.md` → Rollback Mechanisms): the
value of a `Journal`-class key (`CfSpec::rollback_class`, `CF_SPECS`) at the end of the block before
the one that first wrote it in a live batch.

- **Key** = `block_number(8B BE i64) + seq(8B BE u64)`, with `seq = (0x0006 << 48) | local`:
  `UndoSeqScope::Journal` (`crates/ckbadger-store/src/keys.rs`, the only scope; a row with other
  scope bits is an error on every read) in the high 16 bits, and `local` counting the block's
  entries from 0 in the order of (cf name, key): `BlockOverlay::finish` sorts what it emits, so
  the numbers do not depend on the order a batch's writers wrote in (several walk a hash map).
  Which entries a block has still depends on more than the chain (where the batches are cut, the
  retention timer, when a DOB outcome or a derived aggregate lands, label import:
  `docs/prompts/REORG_HANDLING.md` → Write side), so two syncs of one chain do not store the same
  journal. A rollback needs an order only between two rows of one key, which is by block; rows of
  different keys restore independently.
- **Value** = `[cf name length u8][cf name][key length u16 BE][key][tag u8]`, the tag 0 (absent)
  or 1 (present), followed when present by `[previous value length u32 BE][previous value]`.
  One encode (`encode_journal_value`, used by `BlockOverlay::finish`) and one decode
  (`decode_journal_value`, used by the rollback), both in
  `crates/ckbadger-store/src/block_overlay.rs`; a CF name over 255 bytes, a key over 65,535 or a
  value over `u32` is refused on encode, and a short row, trailing bytes, an unknown tag or a CF
  name that is not UTF-8 is an error on decode, naming the offset. An absent previous value means
  the key did not exist, and a rollback deletes it.

One entry per `(block, key)`, written by the batch's `BlockOverlay` in the same atomic commit as
the block; a block that leaves a key unchanged journals nothing for it. `rollback_to_block`
(`reorg_ops.rs`) range-deletes the rolled-back blocks' `RangeByBlock` rows (this CF among them) and
writes their entries back from the top block down, each block's in reverse sequence order. Every
`Journal`-class row is restored this way, counters and aggregates included (`addr_balance` with its
`txs_count` / `cellbase_txs_count`, `addr_prefix_stats`, `collection_activity_daily`, the eight
per-entity daily / hourly stats families, entity rows with their owner-index and outpoint
reverse-index rows, token and DAO lifecycle rows): nothing is reversed from the rows a rollback
deletes or rebuilt from the rows that survive. The DAO tip summary (`stats_dao` latest / top rows
and the still-open UTC+8 day's `DAO_DAILY_SNAPSHOT` row) is written outside the journal and
recomputed after every tip change; a sealed day's snapshot is journaled at its sealer block.

**Bounded window.** Every live commit advances the coverage floor to
`committed_tip - ENTITY_STATS_UNDO_RETAIN_BLOCKS` (1000 blocks, `crates/indexer/src/sync/batch.rs`)
and deletes every journal row of the blocks it leaves behind with one range delete, staged into the
same batch as the blocks, so the floor and the deletions it describes are never separately durable.
`committed_tip` is the durable tip the batch builds on (the block before its first block), because
the prune can only see committed rows; a batch longer than the window leaves its own below-floor
rows to the next batch, whose tip has moved past them. The floor is monotonic. Bulk build records
no journal at all.

**Size.** Each live batch logs `Live batch journal staged` at `debug` with `journal_entries`,
`journal_bytes` and `journal_keys_written`. Most entries are creations of insert-only index rows
(no previous value); an aggregate row journals its previous value once per block that changes it.
On the test fixture chains an entry averages ~110 bytes, 4.8–8.0 KB per block.

### Protocol history and Type ID lineage

A cell under an item protocol's type script (Spore, Cluster, m-NFT issuer / class / token,
did:ckb, `.bit` AccountCell, `.bit Cell`, `.cell` name) is that protocol's item exactly when the
protocol's ONE read reads it (`parser::protocol_cell`, re-sync round C): the bulk sync's facts,
the live path's creation, spend and precompute, the activity builder and the API all take that
read's verdict. A cell the read cannot read — the DAS root AccountCell (all-zero account id; it
is re-created on mainnet), a `.bit` AccountCell whose data is too short to name an account, a
Spore whose data is no `SporeData` or names a cluster id that is not 32 bytes, a Cluster or m-NFT
cell whose data its protocol does not read, a `.bit Cell` whose data names no `.bit` account, a
`.cell` name whose own-index records witness is missing or does not hash to its records hash, or
that is under another network's namespace — is an ordinary cell on both sync paths: no item,
outpoint, type-index, daily or collection row, and one log line naming it (WARN; the DAS root
AccountCell, the protocol's own infrastructure, at DEBUG). Its creation writes a marker row
instead (`object_outpoints`, kind `0x05` + outpoint, `UNINDEXED_PROTOCOL_OUTPUT`; the `.bit`
AccountCell's alone until layout 13, and `stats_mnft` `0x25` before C-4b) whose value says which
protocol's read refused the cell and why: protocol code ‖ reason code ‖ detail, 10 bytes, one codec
(`ckbadger_store::unread`; the reason codes and the number each carries, a width or the `.cell`
name's first byte, are tabled there and pinned by `the_code_tables_are_pinned`; the value was empty
before layout 15). The DAS root AccountCell, never an item, has its own kind instead (`0x09`,
`PROTOCOL_INFRASTRUCTURE_OUTPUT`, empty value; a `0x05` row before layout 15), so the `0x05` prefix
holds exactly the cells a read refused (`list_unreadable_protocol_outpoints` walks it). A consumed
cell of an item protocol has either its item's row or one of the two, never both and never neither
(the writers emit one per output, `UnreadableProtocolCell::marker` deciding the kind on both
paths), written by live sync in its block's scope (journaled) and by bulk build from the verdict
the facts builder keeps on the transaction (`TxUnread`). A Spore, an m-NFT token, a `.bit Cell`,
a `.bit` AccountCell and a `.cell` name find their item by their out-point row; a Cluster, an
m-NFT issuer and an m-NFT class have no out-point row, and their spend reads the marker at the out
point first, then the row of the id the cell's own script gives (a cluster's 32 bytes of type args,
an issuer's first 20 bytes of its type script hash, a class's first 24 bytes of its type args).
Consuming such a cell that has neither is a lost index row and stops the live batch, naming the
out point; consuming one with the marker moves no item on either sync path, exactly as its
creation moved none. A spend never removes a marker: it stays with the out point, as the cell's
payload in `CF_CELLS` does, and only the rollback of the block that created the cell deletes it. A did:ckb-typed cell whose type args are no
id takes no marker: its verdict is in the type script a spend sees (below). An account whose cell
commits to no entity of its transaction's DAS witnesses is still an account (indexed under its
id), because the activity builder counts identities from the data alone.

**Protocol items the read cannot read** (store layout 15). A transaction that consumes the cell of
an indexed item and creates, under the same type script, a cell the read refuses and no cell the
read reads as the same item (same standard, same id) leaves the item FROZEN, not consumed: the one
rule `protocol_cell::freezes`, over the type scripts of the transaction's unreadable outputs
(protocol infrastructure excluded) and the items of its readable outputs, which the live path
computes from its parser's verdicts (`LiveFreezeFacts`) and the bulk sync from the facts builder's
(`TxUnread`, the sequencer moving the frozen input's facts to it, `facts::freeze_inputs`). For a
protocol whose id is in the type args the same type script is the same item; for `.cell`, the
`.bit` AccountCell and the legacy `.bit Cell` it means "this transaction has an unreadable cell of
the protocol", and every consumed item of it without a readable successor is frozen (an honest
unknown, never a false "gone"). did:ckb never freezes: its read looks at the type args alone. A
frozen item's row keeps its last readable state and gets the `unread` mark; its collection
aggregate, where one exists for it, counts it in `unread_count`; nothing else about it changes (not
`is_live`, not its owner, no owner index, holder count, collection count or tier, no collection
Consume, no `-1` in the activity row, no item daily debit). The cell itself is an ordinary consumed
cell. A frozen `.cell` name's transaction records `dotcell:unread` (collection action Update); a
frozen ring root keeps its row with the mark. Both paths write these rows in the freezing block's
scope (the live path through the journal, so a rollback restores them).

**The way back** (store layout 15). A transaction that creates a readable cell of a frozen item
reads it again (a store whose `.cell` names froze under a read that knew data layout 3 alone is not
read back by a later read: store layout 15 is a re-sync from genesis, and a store synced with the
read of lane "protocol drift", V never froze them): first the late consume of the frozen state, then the ordinary insert. The late
consume is what consuming the frozen cell would have done, done by this transaction, from the item's
row and its mark alone (never from the unreadable cell it may consume): the ordinary consume of the
row (its owner index, holder and collection counts, tiers), the item dailies debited by the capacity
and occupied capacity the mark keeps, the collection's `unread_count` back by one; the insert then
writes the new state with no mark. A frozen ring root read again has no item state to consume: its
day is debited by its mark, and the insert replaces its row. Whether the transaction also takes the
frozen state as its CONSUMED SIDE is one rule, `protocol_cell::reads_back_with_consumed_side`: it
does when it consumes a cell the read refused under the item's type script (the unreadable-protocol
marker's cell) and no readable cell of the same item (that cell's consume is then its consumed side;
the shape needs two live cells of one item, one frozen and one read, which only the protocol's
contract forbids; the late consume of a row that readable cell's consume left not live consumes
nothing again, as for any second consume of the m-NFT class, token and issuer, `.bit Cell` and
`.bit` AccountCell, while Spore, Cluster and `.cell` stop there, "already consumed"). Both
paths ask it over the facts their consume pass read, never over the item's row after the
transaction's consumes. Then the frozen state is a consumed item of the transaction wherever a
consume shows: the frozen holder (the lock hash of the item's last readable cell; a `.cell` name's
holders are its frozen name's) gives the item up in the activity row (where they also receive it, an
update; a holder with no cell in the transaction is a participant with no CKB position), the `.cell`
classifier's consumed name is the frozen one, the collection feeds record a consume, and the item's
action starts from the frozen state: what the same two cells would have made had the unreadable one
been readable and unchanged from the frozen state, never a Mint or Register. Without such a cell
(the name recycled while unread and registered again, say) the late consume is the row's alone and
the transaction's activity, feeds and action record what its own cells show. The live path finds a
frozen row where it reads the row (its consume pass and its inserts; the item dailies' pass reads
the store and the batch's freezes), and runs none of this for a batch on a chain that holds no
unreadable cell (one seek of the `0x05` prefix a batch). The bulk sync reads the late consume where
its object reducer's insert already reads the row, and the consumed side from the frozen state its
sequencer recorded at the freeze. The sequencer ends that record at the item's next readable
creation, where the reducer's insert clears the mark: it is the transaction's re-read where the rule
above holds, and is dropped where it does not. So the record exists exactly while the item's row is
frozen, and a name read again with no unreadable input, recycled, then registered beside another
name's unreadable cell is a registration on both paths
(`a_freeze_record_ends_where_its_item_is_read_again_with_no_unreadable_input`). The sequencer asks
for a record only while it holds one: one lookup per created item then, nothing on a chain with no
frozen item.

A `.bit` account's name, `registered_at` and `status` come from ONE read of its AccountCell's
AccountCellData (`parser/dotbit.rs` `DotbitWitnessBundle::account_cell_data`), which the bulk sync,
the live path and the API's protocol evidence (`read_dotbit_account_cell_data`) all take (re-sync
round D, rounds 2 and 3): of the AccountCellData entities the transaction's DAS witnesses carry
(`dep`, `old` or `new`, whatever output each names) that state the cell's account id, the one whose
bytes hash to the cell's commitment, its first 32 bytes (`blake2b_256(entity) == data[..32]`, the
binding the DAS contracts check: their witness parser verifies it for a cell's entity). Its place
and index add nothing, and entities of one hash are one entity however often they are carried
(mainnet's `force_recover_account_status` transactions carry theirs twice). Then its name must
read and hash to the id (`blake2b(name)[..20]`, the DAS definition; an entity whose account
characters are empty or do not decode has no such name and gives no field, re-sync round E, round
2, F5) and the fields are read by its version's layout: `status` a Uint8 at field 4 in
AccountCellData v1 and field 6 from v2, `registered_at` 0 stored as none. When no entity of the
transaction is the one the cell commits to, or the read refuses it, the witnesses state nothing of
that cell, even when another entity states its id; the protocol evidence says why (for an entity
with no name: its account characters are empty, or do not decode). The fields merge as the row
above says: this entity's value, else the row's, else none. On mainnet the read was sampled
beside the earlier "last entity stating the id" reading on 10,259 AccountCells (5,859 live, 400
of their predecessors, the 2,000 earliest on chain and 200 from each of ten block ranges up to
block 20,500,000): the two give the same name, `registered_at` and `status` for 10,251 of them;
the other 8 are DAS root AccountCells, which neither reading reads (they name no account). The
stricter read of round E (an entity's name must read and hash, F5) was checked after it on 7,690
account cells of the 400 newest and 400 oldest AccountCell transactions, asked of the node by an
independent reader (7,284 commit to a v2 entity, 406 to a v4): none changes. The index and the
protocol evidence take one entity by one read, and could still differ at two seams (re-sync round
E, round 6, M2). (1) Widths and a record's field count: an entity whose name reads and hashes while
another field has the wrong width, or a record table of more than five fields, which the evidence
refuses (`parser/dotbit.rs`, ".bit Record field count invalid") while the index reads the entity.
dotbitHQ/did-contracts 5186304b closes it for the contracts of that commit, though not by the entity's
first decode: `util::parse_account_cell_witness` (libs/das-core/src/util.rs 988-1043: v1 refused,
1006-1009) checks the entity's hash and decodes it with `from_compatible_slice`
(libs/witness-parser/src/parsers/v1/witness_parser.rs 368-389), the compatible mode, which admits
more fields than the layout (a record of six fields, an entity of twelve). What closes it, on the
paths the source shows, is `verify_account_witness_consistent`
(libs/das-core/src/verifiers/account_cell.rs 304-454), which most callers reach through the wrapper
`verify_account_cell_consistent_with_exception` (643-665) (account-cell-type 130, 140, 313, 551,
740, 907, 1081, 1092, 1130, 1141, 1174, 1192, 1251, 1276, 1300, 1325, proposal-cell-type 689,
offer-cell-type 294, account-sale-cell-type 426, 436, sub-account-cell-type 106): an updated
AccountCell's output must be version 4 and is re-read by `try_into_latest()`, which is
`AccountCellDataReader::from_slice`, the STRICT verify (libs/das-types/rust/src/mixer.rs 337: every
field at its width, each record five fields); a new AccountCell of a confirmation is re-read the
same way (proposal-cell-type 735-743). The one path the source does not show closed: an output
AccountCell of `confirm_proposal` beyond the proposal's slices' items (proposal-cell-type 578-865
compares no count; account-cell-type 286-292 only requires the ProposalCell). (2) A record's
`type`, `key` or `label` that is not UTF-8: `verify_records_keys` binds type and key to the key
namespace at `edit_records` and at pre-registration only, while `bid_expired_account_dutch_auction`
(account-cell-type `entry.rs` 907-930) and the upgrade branch of `transfer_account` (1079-1089) let
records change with no key check, and no line of `contracts/` or `libs/das-core` reads a label: the
protocol evidence then answers 200 with `witnessUnreadable` saying why, for an entity the index
reads (`routes/asset_protocol.rs`, the record's `from_utf8`). No measurement of ours is cited for
either seam beyond the census below. Not established: the cells earlier
deployments of the account type validated (v1 entities among them); the source read covers
did-contracts 5186304b alone. A census of mainnet at block 21,102,944 (round 6, M2; said exactly in round 7, S5: every version
of every `.bit` account the store holds, its protocol evidence asked): the evidence of every one
reads whole (250,043 accounts, 991,312 versions; v2 212,545, v3 555,545, v4 223,222, no v1;
`witnessUnreadable` none), so the seam between the index's lenient read and the evidence's whole
read has no instance there. It tallied whether each version reads whole and compared no value with
the index. It is a census of one network at one block, not a guarantee of the contracts, and says
nothing of the testnet. Measured on mainnet to block 21,099,256 (a store
synced by 4535d291): 250,043 `.bit` accounts, 5,859 live; none named by its id in hex, none whose
name does not end in `.bit`, none without `registered_at` or `status` (status values seen: 0, 1,
3, 153). So at that tip the merge's "else the row's" and "else none" shapes have no instance; the
tests hold them.

An m-NFT class id and an m-NFT token id can each have two live cells: from v0.2.0 the class
contract and the token contract count a creation's outputs by their own code hash and hash type,
so the `type` reference and the binary by a data hash type can each create the id in one
transaction (on mainnet both are registered, the token binary `validated`; on testnet the m-NFT
builds are `unread`, round 5, K1, so there route (a) makes the token under the `type` pair beside
an ordinary cell under the binary); and in every version a class can be issued from a cell under
anyone's own type script whose hash starts with the class id's 20 bytes, so two class cells of one
id can each issue token `n`. The id keeps ONE `mnft_data` row, on both sync paths: a creation over
a live row rewrites it as a transfer does (the new cell's owner, data and fields; the first
`created_at` kept); a consumption makes it not live with no owner; a consumption of a row that is
not live changes nothing of the row or of what its state counts (owner counts, the class
aggregate's live and tier counts). So while a second cell of the id lives, the row says what its
last event did: live with the last creation's owner, or not live after a spend of either cell. Each
cell keeps its own out-point row and its own capacity in the class's day and its transaction in the
class's activity, created and spent. The API reads such an id by ONE rule (rule M, re-sync round
E, round 4, J1), for an m-NFT token id and an m-NFT class id alike: wherever an answer names one
cell of the id out of several (live now, created by one transaction, consumed by one transaction),
it names the one created last (block, transaction index, output index) (the token's detail, its
row in the class's item list, its feeds' created and consumed cell, the lifecycle's created output,
the class cell a token's mint row names); of the cells live now, or created by one transaction,
that is the cell the row was last written from;
`get_live_mnft_token_outpoints_by_token_ids` reads the token
out-point rows to their end and the creating transaction's location only for an id with more than
one live cell); a count of cells counts every cell and a count of items counts the id once (an
address holding both cells holds one item in two cells); and a transaction's effect on the id is
read from its item deltas, which are by presence, not by count: a holder with a cell of the id
among the transaction's outputs and none among its inputs has an arrival (a delta a cell), one with
a cell among its inputs and none among its outputs a departure, and one on both sides none,
whatever the counts (a holder who spends one cell of the id and receives two has no arrival); the
id arrived if any holder has an arrival and departed if any has a departure, each once. No answer
refuses a second arrival, departure, created output or version of these two kinds; every other
kind keeps its refusals, which only a store contradicting itself reaches. `cell-versions` lists
every cell, both live ones as live versions. No
identity standard's id has two live cells by a chain whose contract's source was read: under its
validated pair each id is a Type ID (did:ckb, `.bit Cell`) or a place in its ring (`.bit` account,
`.cell` name), and the binary pairs of the `.bit Cell` and `.bit` AccountCell are no item pairs
(re-sync round E). The `.cell` builds whose source is not public (the mainnet deploy build, the
testnet builds) register no binary pairs either (round 5, K1). Under the `type` pair, which runs
what its code cell holds, mainnet's account type ran, by the node and cells-contracts'
`docs/SECURITY.md` (round 6, M7): the deploy build `8b800e1c…` from block 20,515,861 (no public
commit is its source: unread); `f86bdba9…` from 20,515,964 (source ac4780e, whose CI builds it,
`.github/workflows/test.yml` 57-60); `99ea60a4…` from 20,583,638 (source 31e5a89, the CI of
92bc69d builds it); `e44bd566…` from 20,943,808, its code cell still live at block 21,107,598
when the node was read (source 6d29dab2, `README.md` 36-39, `test.yml` 61); the sale lock likewise
`f1160f64…` from 20,515,892, `57cdfaa4…` from 20,583,642, `00744b0f…` from 20,943,808; the
account lock and the price type unchanged. The metadata lists every one of these builds (registry
14): the name's deploy build `8b800e1c…` (`unread`), `f86bdba9…`, `99ea60a4…` and `e44bd566…`
(`validated`); the sale lock's `f1160f64…` (`validated`), `57cdfaa4…` and `00744b0f…`
(`not_validated`: from 31e5a89 the sale lock sells only by `type`, and account-cell-type counts
an offer under the type pair alone). Each `.cell` stop rests on a guarantee read in the source of
the three commits alike (`contracts/account-cell-type/src/main.rs`, lines at ac4780e / 31e5a89 / 6d29dab2;
the account type is referenced by a Type ID whose binary has been replaced since, on testnet three
times in 28 hours in November 2026, so what those builds guarantee is no invariant of the next, and
these stops stand only as lane S's STOP of the protocol-drift round, 2026-12-06):
"created twice", "consumed twice" and "identity already consumed" (one live cell a name id) on
the ring's uniqueness: a new id only strictly inside its predecessor's range (`between`, 271 /
272 / 272), removed only as covered (`covers`, 873 / 892 / 899), and the ring begun once, by
consuming the namespace's one genesis token (`validate_genesis`, 207-209 / 208-210 / 208-210;
`require_genesis_token`, 1064 / 1145 / 1152), which rests on that token being a Type ID cell (the
node: input 0 of the genesis `0x219d1540…`, block 20,515,882, is under the Type ID script, so it
exists once). An expiry that goes down (those builds' renew requires it to grow, 786 / 805 / 812,
and every other one-in-one-out action keeps it) stops nothing since lane S: it is the action
`dotcell:expiry_decrease` with the two expiries, collection action Update, no party gaining or
losing the name. The one relink a transaction rests on the counts of the
cells under its own script hash (`collect` by `load_script_hash`, 72-74 / 73-75 / 73-75): a
registration one in and two out (239 / 240 / 240), a recycle two in and one out (835 / 854 / 861),
every other action one in and one out (`one_in_one_out`, 675-775 / 694-794 / 701-801). Under the
deploy build these are observed, not read: it validated one transaction, the namespace's genesis
at block 20,515,882 (an output only, the ring root), and none of the stops was reached under it.
The testnet builds are not read either; what they admitted is observed.

Identity output history rows are the identity's `object_outpoint_by_id` rows, each standard under
its own kind (`0x06` did:ckb, `0x07` .bit Cell, `0x08` .cell name, `0x04` .bit AccountCell; re-sync
round D, round 2, R5): two standards' items of one id are two key ranges, as they are two
`identity_data` rows, and every reader by id names the standard it reads. A `.cell` name's rows are
empty; the others' value is one `AssetAction` byte: mint 0, transfer 1,
burn 2, recycle 3, renew 4, update 5. Bulk and live use the same prior-owner/expiry classifier;
transaction-wide .bit actions cannot turn a recreated neighbour into a mint or transfer.

A did:ckb item is a cell under the did:ckb type script whose type args are an id this index holds:
20 to 32 bytes, the args verbatim (`DidCkbParser::is_item_id`, the ONE decision the bulk sync's
and the live path's classification, the collection statistics, the activity builder and the API's
cell display all read). A cell under that type script with any other type args is NO item: an
ordinary cell on both sync paths, where it is created and where it is spent (both see the type
script, so no marker row tells a spend), with no `identity_data` row, no outpoint row
(`object_outpoints`, `object_outpoint_by_id`), no type-index or daily row of the did:ckb
collection, no did:ckb bit of its own in its transactions' `semantic_tags` (a transaction that
also holds a did:ckb item carries the bit, from the item), and on its `activities` rows a type
call with its args (not a recognised type code, no identity item); each sync path names it in
its log at the block that creates it, each time it writes that block (a retried batch, or a
replay after a rollback, names it again). What the contract admits is known from a saved copy
of its source (did-ckb-ts, `entry.rs`: `entry()` first calls `check_type_id(0, 20)`), read with
that function as `ckb-std` 1.1.0 has it (it loads `args[0..20]`, fails when the args are
shorter, and reads nothing after byte 20): by that reading anyone can mint a cell whose type
args are longer than 32 bytes, and none whose args are shorter than 20 bytes can be created or
spent. That the deployed binary is built from that source, and against which `ckb-std`, is not
established, and the script is referenced by `type`, so its code cell can be replaced; the rule
holds every width outside 20 to 32 the same way, whatever the contract admits. The writers keep
a guard for an id outside the rule (`ensure_did_ckb_item_id`), which no chain data reaches.

Domain `ScriptVersionInfo.registered_references` preserves all `(reference_hash, hash_type)`
forms explicitly imported for a binary, including multiple Type ID references. Chain observations
never add registrations or replace the imported preferred canonical reference. The first metadata
entry for that binary is the preferred display reference; the complete registration set is sorted
and deduplicated independently of that preference.
`ScriptVersionInfo.type_id_deployments` separately stores exact `(type_script_hash, block_number)`
observations of ELF code, in chain order (block, transaction, output: the order both sync paths
apply them in). Only registered Type ID lineage propagates permanent family membership
to newly observed binaries. **The family rule** (protocol drift round, lane X; store layout 15):
a version row's `family_id` is what the registry says of that binary (a version entry by its data
hash); for a binary the registry does not list, the family of the registered Type ID reference
first observed deploying it; else none. A later deployment under another family's registered
Type ID never changes it (no path re-labels a version row; before lane X lineage re-labelled the
binary as the Type ID's family and cleared its registrations, and the rollup then stopped on the
binary's own family's Type ID). A registered Type ID reference's family is its registration's,
whatever binary it runs or ran (`ScriptFamilyMembershipIndex`, the one rule the rollup, label
import and the API read). So a registered Type ID of family F holding a binary of family G is a
fact both rows state: the binary's row records the deployment and stays G's; the reference is
counted and named in F; the version's usage is the sum over the references that run it now (F's
reference among them while it runs it), a family's usage the sum over its reference forms, each
form in one family. The testnet USDI Asset Type ID ran the xUDT binary from block 15,069,956 to
15,880,637 (`docs/POSTMORTEM.md`, PROTO-015). A binary observed under a registered Type ID with
no family is a row no writer leaves (lineage gives it one), refused by the index and label import. An unregistered Type ID may deploy binaries from different families;
its active binary determines its current family without creating a permanent registration, and
retired it has none, except a retired Type ID reference the registry declares as a script of its
own (registry 14, `ScriptFamilyInfo.retired_type_id`): at or past its declared block it has the
declaring family and runs nothing (one that runs code there is the registry contradicting the
chain, refused with the reference, the block and the binary); below the block the old rule
stands. The membership index reads this at one block: the live rollup's block (each block the
batch holds whose number a declaration names is a step of the rollup, so the declared family takes
the reference's cells in that block's scope and a rollback restores them), bulk finalize's last
block, and the API's synced block. Label import checks the declarations it writes against the
active registry and the observed deployments before any write.
Bulk excludes non-executable state cells; live changes to version metadata, family/label indexes
and reference mapping are journaled per block. Retirement clears the executable mapping while
preserving deployment history and the registered family's reference usage.

Startup label import owns imported registrations, not chain deployment history. A binary listed
only in another network's metadata can still have been deployed on this network. Excluded-network
cleanup preserves an existing binary family, label, indexes and chain-derived display reference
when this store has Type ID deployment observations for that binary; it removes revoked imported
anchors without inventing replacement registrations or family attribution. This also applies
after the final imported anchor is revoked. Unobserved foreign-only labels are still removed.
Retaining a known binary's family does not grant an unregistered Type ID permanent membership.
Active registrations and persisted observations are validated before import writes; contradictory
family attribution fails with reference, binary and block context instead of being repaired.
A registry edit that lists a binary under a family other than the one the store holds it under is
a family move and is refused (`binary registered in conflicting families … correct metadata and
rebuild`), also when the store's family is the one Type ID lineage gave the binary while the
registry listed it nowhere (round 2, lane X2: label import yielded to that family with a WARN,
keeping a family a rebuilt store would not hold). An edit that lists such a binary under the
family lineage gave it is no move: label import writes the version row's registrations (and the
registry's words and canonical reference, which lineage copied from the same family) as a store
rebuilt with the edited registry holds them, and changes no other row.

A version row's `name`, `description`, `website` and `category` are copies of its family's, and
nothing reads them (lane I6B). The registry gives a version no words of its own (a version entry
has no `name`); label import copies its family's into a registered version, and the block writer
copies its registered template's into a Type ID lineage version when it first binds a binary of
no family (`apply_type_id_lineage`, both sync paths; a binary that has a family keeps its words). A rename in the registry reaches the family row, its
`script_family_by_name` row and the registered versions, never a lineage copy. Every reader takes a
version's words from its family row (`ckbadger_api::utils::version_words`, one rule; a version with
no family has none, and one that holds a name all the same is refused). The four copies, and
`script_versions_by_label` keyed by the copied name (no reader either), go at the next layout
change.

### `tokens` max supply: the first claim in chain order at or after the token's first block

A token's `max_supply` is a claim the chain makes about it: an Omnilock supply-info cell (lock in
supply mode, its own type script named in the lock args, data naming the token's type hash), or a
Unique Cell an xUDT output's extension names in the same transaction. The extension's cell is bound
by its script, not by its 20 bytes of args (resync fix round S1, `token_helpers::bound_unique_cell`,
both paths): of the transaction's outputs with those args and token-info data, the LAST whose type
script is the Unique Cell by its registered pair on the store's network
(`ProtocolRegistry::is_unique_cell_on`; the mainnet binary by data1, data or data2, the testnet
reference by type or its binary by a data hash type)
gives both the token's bound metadata and, where it carries a total supply, the claim; a cell with
those args under any other type script binds and claims nothing. The issuance co-occurrence binding
recognises the Unique Cell by the same pair. The rule, the same for live
sync and bulk build (`token_helpers::token_max_supply_claim`, with the token's row), is: the first
claim in chain order (block, transaction, output) at or after the token's first BLOCK (the block of
its first cell that carries an amount, the amount zero included: the block its row says, on both
paths; the live path writes the row in that block's scope, the bulk sync at the end of its run),
however the live path cut its batches. The rule is by block, so that it cannot
depend on batch cuts or on the order of transactions inside a block: a claim in a block before the
token's first block is not the token's (it names an id nothing carries yet), and a claim earlier in
the token's own first block, in a transaction before the one that creates its first cell, counts (a
counted Omnilock claim comes only from the token's owner lock, so only the owner's own claim can be
that early). A token whose only claims precede its first block has no max supply; that is the rule,
not a gap.

The first block is the chain's on both paths (resync fix round M1): a `tokens` row exists only once
the chain holds the token. A row holds what the chain says (fix round 2, B): label import keeps the
curated labels in `token_labels` and writes no token row, no writer reads a label, and the API
joins a token's label when it reads the token (`token_identity`, by `TokenInfo::attach_label`). So
no claim is ever kept on, or written in a block's scope for, a token the chain does not hold, and a
label added, changed or removed changes no stored row. (Layout 7 and earlier wrote a label row with
first block 0 for every labelled token, from which live admitted a claim made before the token
existed while bulk refused it.)

Whose claim it is: anyone can write a supply-info cell naming any token. RFC 0042 makes a max supply
true of a token only through its owner: the token's owner lock is a supply-mode Omnilock (the token
is minted only with that lock in the inputs), whose args name the info cell's type script, whose
data names the token. So an Omnilock claim counts for a token only when the token's owner lock hash
(the first 32 bytes of its type args, sUDT and xUDT alike) is the hash of the Omnilock that holds
the info cell: one comparison. A claim that fails it is ignored, like a claim before the token's
first block, and the next one counts; a token whose type args are shorter than 32 bytes names no
owner and takes no Omnilock claim. An xUDT extension's claim is bound by construction: the token's
own output names the Unique Cell, and only the Unique Cell by its registered pair claims.

Not read (a limit, not built): RFC 0042 allows the info cell to sit under another lock than its
Omnilock (the Omnilock names it by its type script). Such an info cell makes no claim here, so that
token has no max supply.

The two sources against it: an xUDT extension's claim is carried by an output of the token itself,
so it is never older than the token. An Omnilock supply-info cell must exist before the first mint
(Omnilock's supply mode spends and recreates it in every mint, updating the current supply), so its
first appearance precedes the token, and the issuance carries it again: the issuance's own claim is
the first that counts. A later conflicting claim keeps the first (`udt::apply_observed_max_supply`).
Domain store, written in the claim's block's journal scope (a rollback below that block undoes it).

### `sync_meta` Fixed Keys

`sync_meta` belongs to the **domain store** and is written only by the indexer. Its fixed-key
namespace includes:

- canonical progress/state: `sync_status` (bincode `SyncChainStatus`: tip number / hash and the
  running transaction / cell totals, journaled per block) and `sync_runtime` (bincode
  `SyncRuntimeStatus`: last sync time, rate, run start, bulk completion, deep-fork state, written
  outside the journal); both decode exactly, and `get_sync_status` composes them into `SyncStatus`.
  Telemetry: `runtime_status`, `sync_progress`, `memory_stats`, and `background_tasks`
- every `sync_meta` key written outside the block journal is listed, with its owner and reason,
  in `OUTSIDE_JOURNAL` (`crates/ckbadger-store/src/store.rs`; `docs/prompts/REORG_HANDLING.md` →
  Outside the journal)
- rollback state: the pending reconciliation marker (`reorg_reconcile_pending`, below); the
  deep-fork state is in `sync_runtime`; the reorg event records are not here but in
  [`reorg_events`](#column-families) (C-4b: `sync_meta` holds fixed keys only)
- bulk-build state: the session-in-progress marker
- materialization tracker cursors: `hodl_cursor` (bincode `HodlTrackerCursor`: holder count,
  open snapshot day, last processed block) and `cell_dist_cursor` (bincode
  `CellDistTrackerCursor`: per-size-bucket live cell counts and occupied capacities, open snapshot
  day, last processed block). With the `hodl_capacity_by_date` and `cell_dist_cohort_by_month`
  rows they are the trackers' whole persisted state; the live writer writes, in each block's
  scope, the rows the block moved plus both cursors, so the block journal restores them, and bulk
  finalize writes them all once. A block's day (a consumed cell's creation day, an address's
  first-seen month) is `stats_day` of its stored header's `chain_time_ms`; no block→day map is
  persisted. (The legacy whole-state blobs `hodl_tracker` / `cell_dist_tracker` and their
  one-time conversion are gone: every store is re-synced from genesis.)
- chain identity: `network_identity`, persisted at first sync and validated on later starts
- store layout: `store_layout` (LE u32, `ckbadger_store::STORE_LAYOUT`), the layout the domain
  store was built with. The indexer owns it (`ckbadger_indexer::store_layout`): every process
  that writes the chain stores (the indexer, `ckbadger label-import`) checks it before its
  first write, stamps a store with no row in any domain CF, and refuses any other store with
  no stamp or another layout (`RebuildRequiredError`, both layouts named, nothing written). The
  indexer stamps a fresh store before it creates the append-only store, so a fresh start is
  never read as an old store: the API reads the same check at open (`check_store_layout`) and
  serves this build's layout, waits (503 "initializing") while the stores are not created or the
  domain store holds no row and no stamp yet, and refuses any other store as rebuild-required
  (exit 78), which the supervisor blocks, as the indexer's refusal, naming the service;
  `ckbadger status` and the TUI read the check after opening and show a store of another layout
  as the refusal, never its tip. A store is also refused when its column families are not this
  build's (an earlier build's store lacks the ones a later layout added): THE rule
  (`layout_ops::layout_of`) reads the stamp, the column families and whether a row exists, and a
  store of this build's column families with no row and no stamp is the only fresh one (this
  build's open creates every column family before any write). No opener changes a store it
  refuses: the indexer's startup and `label-import`, whose open would create the column families
  a store lacks, and `ckbadger verify` first read it with `inspect_domain_store` (a secondary of
  the column families it holds, its own options, writing only RocksDB's info log in
  `<domain>-inspect-secondary`); the API, `status`, the TUI and the sequencer's probe open a
  secondary of the column families the store holds and read the check before anything else. Each
  says the one refusal. `/statistics/network` states the stamp (`storeLayout`) for the verify
  check `store_layout_matches_build`. A layout change that needs a re-sync raises `STORE_LAYOUT`. Layout
  2 is the re-sync set's one number (resync/all): pair-keyed script labels (pseudo deployments
  only), usage counters of generic type references by their live code, one-kind activity rows,
  the senders bit; 1 was the script changes alone, never re-synced, and is refused. Layout
  3 reads token max-supply claims in every live batch, as bulk build does; layout 4 gives both
  sync paths one max-supply rule (below, `tokens`); layout 5 counts an Omnilock claim only from
  the token's owner lock; layout 6 (resync/protocol-pairs) adds protocols recognised by their
  pair; layout 7 (resync/final) adds the recognised type codes that ran to every activity row
  (`tx_actions` `recognized_type_codes`, below) and marks a party a script call when a recognised
  type it ran moved none of its items; layout 8 (resync fix round M1) writes a `tokens` row only for
  a token the chain holds and holding only what the chain says, its curated label kept in
  `token_labels` and joined by the API when it reads the token, binds an xUDT extension's claim and
  metadata to the Unique Cell by its pair, and
  indexes the live code cells by their type script (`live_code_cells_by_type`), from which a
  generic type reference is settled; layout 9 (lane "scripts list") gives each code index row its
  place and time (the creating transaction's index, the block's timestamp) and indexes every live
  code cell with a type script, Type ID included, with its lock and Type ID flag, so the script
  list reads those two indexes and no cell; layout 10 (lane "compatible amount") gives a cell of an
  xUDT-compatible deployment (every family of the registry's `udt` category but sUDT and xUDT, on
  every network: a testnet store is affected too) its amount on both sync paths. Layout 9's bulk
  sync read none, and wrote that into both stores: in the append-only store each such cell's
  `cells` payload lacks its `udt_amount` (written once at creation, never updated, so only a
  re-sync repairs it, and the live path reads no amount from it for a consumed input after the
  take-over); in the domain store the token has no `tokens` row, holder, transfer, transfer count
  or `TOKEN_HOURLY` row, its `TOKEN_DAILY` rows carry no mint, burn or transfer facts, and its
  activity rows read the consumed cells as no amount; layout 11 (lane "token row and delta
  order") gives a token its `tokens` row and its `stats_token` transfer counter from its first cell
  that carries an amount, the amount zero included, on the live path as on the bulk path (layout
  10's live path made the row from a transfer only: a token whose first cells held zero had no
  row, and then a row dated from a later block, with its claim window), lets what a Unique Cell
  says of a token with a stored row reach the row in every batch the live UDT stage enters,
  whether or not the token itself moves in it (the batches the stage did not enter are layout
  12's), stores a party's
  token deltas in the chain's order (the arrived as its created cells first show them, then the
  departed as its consumed cells do; layout 10 stored them in a hash order of the build), and
  numbers a block's journal rows in the order of (cf, key) (layout 10 numbered them as written,
  for a dozen writers a hash order; a rollback reads both alike), and holds every token amount
  that is a SUM exact above `u128::MAX` in the wide type (`TokenBalance`): an item delta's amount
  in an `activities` row and a `token_transfers` row's amount, the two row formats layout 11
  changes (both held a fixed `u128`, both hold the amount compact now; a layout-10 build stopped
  on both sync paths at a valid transaction whose cells of one token sum above `u128::MAX` for one
  lock); layout 12 (lane "token metadata one rule") makes a token's on-chain metadata a function
  of the chain, by one rule on both sync paths, stated under `tokens` below (a layout-11 row the
  live path wrote was merged field by field by where its batches were cut and missed a binding
  made in a batch with no token amount and no claim; one the bulk sync wrote took a binding made
  before its token's first block; on both paths a token minted beside another token's named
  Unique Cell took that cell's name, and one minted beside a named and an unnamed Unique Cell
  had no metadata where it now has the unnamed cell's): no row format changes. Layout 12's
  re-sync set carries two more changes with no number of their own (lane "rvom harvest, re-sync
  set"). K1: the live path counts the hourly transfer of a Spore, an m-NFT token or a `.bit`
  account moved by one transaction, as the bulk sync does (stated under `stats_spore` and
  `stats_mnft` below); a layout-11 build's live path counted none, so a layout-11 store holds the
  hourly transfer rows of the blocks its bulk sync built and none of the blocks its live path
  wrote (each such collection's 24-hour count fell to zero within a day of the hand-over). P2d: a
  cell under the did:ckb type script whose type args are no id is an ordinary cell (stated under
  "Protocol history" above). An older build stops at such a cell on both sync paths when its type
  args are wider than 32 bytes or empty, so no older store holds one of those; one of 1 to 19
  bytes it indexed as a did:ckb item on both paths (an identity row, outpoint rows, the
  collection's statistics), which this build reads as an ordinary cell. By the contract's saved
  source no cell can carry 1 to 19 bytes of type args, so no store of a real chain should hold
  one; that rests on the source, not on the deployed binary. Layout 13 is the re-sync set of
  rounds B, C, D and E (lane "rvom harvest, re-sync set"). Round B tracks Fiber channels by cell:
  every Fiber cell's role is decided by one function from its own bytes and the store's network,
  the commitment index is keyed by the commitment cell's out point (layout 12: by `blake2b(args)`,
  its row deleted by a rotation and left by a settlement), every funding output opens a channel, a
  channel tracks one commitment cell, the live path applies the state machine to the cellbase as the bulk sync does,
  the testnet's 20-byte P2WSH commitment is a commitment cell, the other network's Fiber Type ID
  is an ordinary cell, and the activity holds one Fiber action per Fiber cell (but a cellbase's:
  a cellbase stores no actions, so a reward under a funding lock opens a channel whose opening
  activity names no `channel_open`), naming its out
  point (stated under `fiber_channels`, `fiber_channel_by_commitment` and the note on Fiber
  actions in `TxActions.protocol_actions`, after the `activities` row). A
  layout-12 build stopped both sync paths at a spent Fiber-lock cell it did not track, at two
  channels force-closed into equal commitment args and at a second commitment cell of a settled
  channel's args, shapes anyone can write. Round C reads a cell of an item protocol by the
  protocol's one read on both sync paths and makes a cell the
  read cannot read an ordinary cell with the unindexed-protocol marker (stated under "Protocol
  history" above): a layout-12 build stopped at such a cell (the bulk sync at a Spore, Cluster,
  m-NFT, `.bit Cell` or `.cell` name cell, the live path at a `.bit Cell` or `.cell` name),
  dropped it silently on the live path (Cluster, m-NFT issuer and class) or wrote the type index,
  daily and cluster rows of a Spore or m-NFT token it wrote no item row for; its live precompute
  counted the DAS root AccountCell in the `.bit` collection's day and charged a consumed Spore
  cell to the cluster its transaction's new cell named (`stats_spore` `0x11`, below); its live
  path kept a burned Cluster, m-NFT issuer or class live with its owner; and both paths took the
  first `.cell` namespace they saw for the network's and stopped at another. Its second round:
  both paths stopped at the second spend of an m-NFT token id two live cells held (stated under
  "Protocol history" above); both read a Spore's cluster id as whatever lay at that field's offset
  up to the table's total size, so a Spore whose `SporeData` has a fourth field was put in the
  cluster that field named (the read now takes the fields as the Spore contracts'
  `from_compatible_slice` does); and the live path decided a consumed Spore's cluster day in the
  parser stage from a row a batch not yet committed writes, the Spore type index row (an object
  collection's consumed side by the pair, with no store read; now the writer, from the item's
  row, `stats_spore` below). Round C changes no row format and no column
  family. Round D keys `identity_data` by the standard and the id (stated under the row above): a
  layout-12 store keyed every identity by its bare id, so the `.cell` sub-name `alice` under `bit`
  and the `.bit` account `alice.bit` were one row and the second of the two stopped both sync
  paths (or the live path wrote the account over a burnt name's row, and the API answered 500 for
  the name's cell); and a `.bit` account no witness named held its id in hex as its name, and an
  AccountCell re-created without its AccountCellData witness erased the name, `registered_at` and
  `status` an earlier witness stated. Its second round keys each identity standard's
  `object_outpoint_by_id` rows under its own kind (did:ckb `0x06`, `.bit Cell` `0x07`, `.cell`
  `0x08`; all were `0x01`, a Spore's, which stays), so a read by id names the standard it reads
  (two standards' items of one id were one key range, and the API answered 500 or took the
  other's cell). Round D changes the `identity_data` key (one byte longer) and those by-id keys'
  kind byte, and no other row's form; the block journal's rows hold the new keys as bytes, and
  the `bit_cell_by_account` rebuild's cursor is the `identity_data` row key. Round E reads the
  registry for the store's network alone and registers a binary's data-hash pairs as a protocol's
  only where its contract validates the cell (stated under "Protocols by their pair" above): a
  layout-12 store read a lock under the other network's Type ID as its protocol's (an RGB++,
  UTXOSwap, Stable++ or `.cell` action, a standard lock with no `lock_calls` entry) and a cell
  under the `.bit Cell`, `.bit` AccountCell, RGB++ or BTC time lock binary by a data hash type as
  the protocol's, so a forged `.bit Cell` took a real one's row and two of one id spent stopped
  both sync paths; and it took a `.bit` account's id from 20 non-zero bytes of type args, which no
  DAS contract reads (the id is `data[32..52]`). Round E changes no row format and no column
  family. The stamp names the whole re-sync set, not a round: the set is merged as one change, so
  no store of an intermediate build of it exists outside its development, and a store written by
  such a build would carry 13 too. Layout 14 (lane "the `.bit` collection row says what its items'
  cells did") makes every identity collection activity row's actions its items' on both sync
  paths (stated under `identity_collection_activities` above) and counts a recycle as a burn in a
  collection's daily counts (stated under `collection_activity_daily` above): a layout-13 store
  holds `.bit` rows of the transactions' DAS action names (12,134 of 635,208 mainnet rows said
  transfer where the feed said update or the other way round) and no row for a transaction under
  an unknown DAS name, did:ckb and `.bit Cell` rows of "created and consumed is a transfer" (1 of
  115 and 351 of 5,981 rows on the owner's store said transfer where the feed said updated),
  `.cell` rows without the relinked ring neighbour's update (91 of 216 said mint where the feed
  said minted and updated), and days that count no recycle (the `.bit` collection's and the
  `.cell` collection's). Registry 14 adds a field to every `script_families` row
  (`retired_type_id`, the declared retired Type ID reference, `None` for every family but the
  one that declares it), so every row's bytes change: a row written before it lacks the field and
  is refused when read (`failed to deserialize script family`), so a layout-14 store written
  before registry 14 is rebuilt from genesis. Layout 14 changes no other row format and no column
  family. Layout 15 (lane "protocol drift", T) freezes an item whose successor the read cannot
  read instead of recording it as gone, and reads a frozen item back as a late consume (both
  stated under "Protocol items the read cannot read" above): `ObjectEntry`, `IdentityEntry` and `DotCellRingRoot` gain a last field, `unread`, and
  the three collection aggregates `unread_count`, so every such row's bytes change; the
  unreadable-protocol marker (`object_outpoints` `0x05`) holds protocol ‖ reason ‖ detail instead
  of nothing, and the DAS root AccountCell moves to its own kind (`0x09`). Lane X (same layout,
  no row format change): a version row's family is the family rule's (above) on both paths, never
  re-labelled by a deployment under another family's registered Type ID, and the bulk path applies
  Type ID deployments in chain order, so a layout-15 store of a chain with that shape holds rows a
  store written before lane X does not (testnet: no such store finished a sync). A layout-14 store
  recorded the testnet `.cell` name `up1127consent`, rewritten into data layout 4 at block
  23,206,788, as recycled. In the same layout (lane "protocol drift", V) the read knows `.cell`
  data layouts 3 and 4 (first bytes 0x03, 0x04, 0x83, 0x84), and a `.cell` row keeps its first
  byte (`first_byte`, where `layout_version` was) and its owner and manager as a `ParticipantId`
  at the stored width (where `owner_hash20` and `manager_hash20` were), so every `.cell` row's
  bytes change. No column family changes. A store stamped 2, 3, 4, 5, 6, 7, 8, 9, 10,
  11, 12, 13 or 14 is refused.
- exact economics: `genesis_baseline` (`GenesisBaseline { total_issuance, burnt,
virtual_occupied }`), derived from block 0 and used by supply, APC, and knowledge-size paths
- exact live-cell inventory: `live_cell_summary:initialized` (presence marker) and
  `live_cell_summary:current`, a fixed-width 72-byte `LiveCellSummary` (`tip block/hash` + four
  `u64` counters: `dao`, the live cells in the Nervos DAO lifecycle, deposits and withdrawing
  cells; `typed_non_dao`, every other typed live cell, a Nervos DAO-typed cell whose data is not
  8 bytes included; `plain`; `data_bearing`). The live writer writes `current` at every block of a batch, in that block's
  scope, so the block journal restores the target block's summary on rollback; no per-block
  history is kept.
- entity-stats rollback coverage: `entity_stats_undo_contract`
- hourly retention evidence: `hourly_retention_state:<family>`
- activity address-row retention: `activity_addr_row_floor`, the first UTC+8 hour whose
  `ACTIVITY_*_ADDR_ROW` rows are kept (every earlier hour has none, and every day before the day
  of the hour before it; see [`stats_chain` activity address rows](#stats_chain-activity-address-rows)),
  journaled; bulk finalize writes the handoff hour
- derived aggregate state: `derive:<aggregate>` (bincode `DeriveMeta`, see
  [Derived Aggregates](#derived-aggregates))
- lazy VM results are not in `sync_meta`: see [`tx_group_cycles`](#tx_group_cycles-lazy-vm-results).
- fork reconciliation: `reorg_reconcile_pending` names the automatic event waiting for
  canonical replay. Once the winning tip is replayed, the indexer verifies abandoned-tip
  ancestry and atomically adds full event-key `reverted_by_event` / `reverses_events` links.
  Historical detection fields remain unchanged, and these observation links are not undo state.
  Before reorg, startup cleanup or partial-batch cleanup rolls any block back, the indexer
  atomically sets the pending event's `reconcile_interrupted` flag and deletes the marker in
  domain `CF_SYNC_META`. A surviving marker proves no subsequent rollback began, so the retained
  fork-point check remains a strict invariant. Interruption and `superseded_by_tip_hash` may
  coexist; deep events always have interruption false. A crash after rollback but before the
  new event is written can still lose that new observation; this change does not journal it.
  Every event that rolled blocks back records `first_orphan_hash` (`Option<[u8; 32]>`): the first
  block the switch dropped (height `fork_point + 1`), read by `execute_reorg` from the domain
  store's own headers before the rollback, after proving the stored branch (the header at the
  fork point is `fork_point_hash`, every height up to the old tip has a header, the old tip's is
  `old_tip_hash`; the parent of block n is the header of block n-1); `None` exactly for a deep
  detection. It is the event's D7 address, so the API
  resolves every fork row without the node store. Reconcile and interruption rewrites carry it
  unchanged. The `ReorgEvent` bincode layout changed (again, W5) and requires a genesis re-sync.

#### `entity_stats_undo_contract`

Value is `EntityStatsUndoContract { version, coverage_floor_block, updated_at_block }`.
`coverage_floor_block` is the lowest block a shallow reorg can still be undone to — block journal
rows at or below it have been pruned; `updated_at_block` is the committed tip when that floor was
last advanced, so a stale floor is distinguishable from a current one. The contract describes
which journal rows exist, so it is written outside the journal
(`StoreBatch::put_entity_stats_undo_contract` stages it straight into the commit; the block overlay
refuses the key and the rollback refuses a journal row that names it): rolling back the block that
advanced the floor leaves the floor where the prune put it.

Who writes it, and when:

- **Bulk completion** writes it once, with `coverage_floor_block` = the **handoff tip**, the last
  block bulk actually wrote — never the chain tip bulk was racing. The two differ by up to
  `bulk_sync_threshold`, and a floor above what the store holds would claim coverage over blocks
  that were never written. See `docs/prompts/BULK_SYNC.md` rule 12.
- **Live sync** rewrites it in any commit that advances the floor, in the same batch as the
  blocks. A fresh store that never ran bulk gets its first contract at its first live commit.

All three rollback entry points — live reorg, startup cleanup, and partial-batch cleanup — refuse
a target below `coverage_floor_block` with a rebuild-required error rather than rolling back
rows they cannot restore. A store with a tip but no contract is refused at startup: it was
written by a build that deleted these buckets instead of undoing them, so there is no honest
migration.

#### `hourly_retention_state:<family>`

One row per hourly family that has a retention policy — `hourly_retention_state:token` and
`hourly_retention_state:mnft` — holding
`HourlyRetentionState { policy_version, family, executed_cutoff_hour, round_in_progress_cutoff_hour, cursor, round_started_at, round_completed_at }`.

- `executed_cutoff_hour` is the **only** trustworthy boundary: every bucket below it is gone,
  every bucket above it is either present or was never written. It advances only when a round
  reaches the end of its family, and is monotonic — a clock that goes backwards un-deletes
  nothing.
- `round_in_progress_cutoff_hour` and `cursor` describe an in-flight round: below that cutoff,
  deletions have happened just up to `cursor`. Readers must not treat them as a boundary.
- Deletions and the state row are staged into the same block batch by the writer, so the
  persisted boundary always matches what was actually deleted.
- A round's cutoff is the lower of two bounds: the read contract (`now − 48 h`) and the rollback
  contract (the hour of the header at `committed_tip − ENTITY_STATS_UNDO_RETAIN_BLOCKS`, so no
  hourly key a retained journal entry could restore is deleted), and never below
  `executed_cutoff_hour`. `committed_tip` is the block before the live batch's first block — the
  store's durable sync tip, checked equal to it — never the batch's own uncommitted last block:
  a batch longer than the undo window would otherwise read a header it has not committed yet and
  report store corruption (POSTMORTEM IDX-012).
- The periodic retention request is cleared only after the batch that served it commits; a
  failed batch leaves it armed for the retry.
- A round pins its cutoff when it starts: the first step writes `round_in_progress_cutoff_hour`,
  later steps read it back instead of recomputing from a clock that has moved, and completion
  advances `executed_cutoff_hour` to exactly that pinned value. A chain shorter than the undo
  window has no block old enough to bound the rollback contract, so the step is skipped (with its
  reason logged) rather than persisting an `i64::MIN` cutoff as authoritative.

This row is the evidence that a missing hourly bucket is legitimate retention rather than
corruption. A reader that cannot see it must report `unknown`, never "zero".
`SPORE_HOURLY` has **no retention policy and no row** — its buckets are never expired. Identity
(`.bit` sentinel) rows under `OBJECT_HOURLY` are excluded for the same reason; only mNFT classes
expire, resolved through `cf_mnft_collection_agg` via the padded 32-byte collection id.

The live-cell summary is mutable canonical state, so it belongs to the domain store. Normal sync
updates it at every block, in the same atomic batch as block headers and `sync_status`, and the
block journal records it per block; bulk-build keeps only the four global counters and the last
block-end summary in memory, then publishes it with the final status. A rollback writes the target
block's summary back from the journal. Neither API reads nor recovery scan `live_cells`/`cells`, and
`CF_CELLS` is never written by this feature.

Missing or conflicting identity/baseline state is an invariant failure. API readers must not
invent a replacement value or write this CF.

### Bulk-Build Sealed Aggregate Note

During fresh-db bulk sync, the indexer writes `stats_dao`, `stats_script`, and `stats_token`
inline as Class C sealed aggregates:

- `stats_dao` stores DAO daily snapshots keyed by date, then refreshes the latest/top summary rows
  after sync tip metadata is finalized. The latest row (`DaoLatestStatistics`) records the block it
  was computed at by number and hash (`tip_block_number`, `tip_block_hash`, both from the sync-tip
  header its single writer `refresh_latest_dao_statistics` reads, on bulk and live alike);
  `/dao/statistics` serves them as `anchor` and fails when that hash is no longer the canonical
  header at that height. The bincode layout changed (W5) and requires a genesis re-sync.
- `stats_script` stores `ScriptDailyDelta` rows keyed by
  `code_hash + hash_type + kind(lock/type) + YYYYMMDD` — the hash_type byte keeps
  references that share code_hash bytes but differ in hash_type (data/type/data1/data2)
  on independent daily timelines.
- `tokens` rows (`TokenInfo`) carry metadata provenance (IV-26). A stored row is the chain's
  (resync fix round 2, B): its `name` / `symbol` / `decimals` are what the token's bound Unique Cell
  says, `metadata_source` is `Chain` (`None` exactly when all three are `None`), and
  `chain_metadata` (a `ChainTokenMetadata` with `name`, `symbol`, `decimals` and `binding`,
  `XudtExtension` or `IssuanceCooccurrence`) keeps the bound Unique Cell's own values. A token's
  on-chain metadata is a function of the chain, by ONE rule on both sync paths (layout 12, lane
  "token metadata one rule"), in four sentences:
  1. **One binding, whole.** The metadata is the values of ONE binding of the token: the last
     extension binding in chain order among those that count (sentence 2), and where none counts
     the first co-occurrence that counts. `name`, `symbol`, `decimals` and `chain_metadata` are
     that binding's; a name or symbol its Unique Cell leaves empty is empty in the row. No field of
     one binding fills what another left empty. `TokenInfo::merge_chain_metadata` is that as a
     fold over the chain's bindings (an extension binding takes the place of whatever the row
     held; a co-occurrence is taken only by a row that has no binding yet), so the row is the same
     however the live path cuts the chain into batches. It leans on a stored row holding the
     chain's values and nothing else (no writer reads a label): a row with any of the three fields
     has `chain_metadata`, and the fields are that binding's.
  2. **From the token's first block.** A binding counts when its block is at or after the token's
     first block (the block its row says: the block of its first cell that carries an amount, zero
     included). It is the max-supply claim's rule (`token_max_supply_claim`, above), by block and
     never by the order of transactions inside a block: a binding in an earlier block names an id
     nothing carries yet and is not the token's; one earlier in the token's own first block
     counts. A co-occurrence always counts (it mints an amount of the token); an extension
     binding can be earlier (a cell of the token too short for an amount beside the Unique Cell).
  3. **The live path looks wherever a binding can be.** Every binding needs an output under the
     Unique Cell's pair, so the live UDT stage is entered for a batch that creates one
     (`token_helpers::creates_a_unique_cell`), as it is for a batch that moves a token cell with
     an amount or holds a max-supply claim: a binding made in a batch with nothing else of a token
     reaches the token's stored row. The bulk sync reads every transaction.
  4. **A named Unique Cell is not read by the inference.** In one transaction, a Unique Cell
     output that an xUDT output's extension names (the cell `bound_unique_cell` gives that
     extension) is bound to that token by its extension, as it is to every token whose extension
     names it (two tokens whose extensions name one cell are both bound to it); what it is shut
     out of is the co-occurrence inference (`token_helpers::issuance_cooccurrence`, the one
     function of both paths), which reads only the transaction's Unique Cell outputs that no
     extension of the transaction names: at least one of them parses as token info, the parseable
     ones agree on one info, and the transaction mints exactly one xUDT type (an xUDT output with
     an amount whose type is on no input). A token that is only among a transaction's INPUTS
     names nothing: an extension is read from outputs, so a Unique Cell created beside a token
     that is consumed whole is named by no extension and is read by the inference.

  Where the rule lives: the live path keeps every binding a batch makes of a token, in chain
  order with its block (`OnchainTokenInfoTimeline`), and picks with the token's row
  (`winner_through`: the row's first block); the token writer writes a token's row once a batch
  with all the batch says of the token (a transfer, its first cell that carries an amount, a
  claim, a binding: one loop, `process_udt_transfers_batch_with_state`, called for a batch that
  says any of the four), in the scope of each block that changes it, so a rollback restores the
  binding of any block. The bulk sync keeps a token's one binding with its block (the last
  extension binding; a co-occurrence where the slot is empty or holds a binding from before the
  token's first block) and its snapshot row takes it if it counts. Both merge through
  `udt::apply_onchain_token_info`, on the same bytes on both paths whatever labels exist. (Layout
  11 and earlier: the live path merged field by field, batch by batch, had no place for a binding
  made before the token's row and did not look at a batch with no token amount and no claim; the
  bulk sync kept a binding made before the token's first block; on both paths a token minted
  beside another token's named Unique Cell took that cell's name as a co-occurrence; and on both
  paths a token minted beside a named Unique Cell and an unnamed one that says other values had
  no metadata, the two read together being ambiguous, where it now has the unnamed cell's.) The
  API joins the token's curated label when it reads the token
  (`crates/api/src/token_identity.rs`, by `TokenInfo::attach_label`: the label wins where it states
  a field, the chain's values stay in `chain_metadata`, `metadata_source` becomes `Label`), every
  route through that one module, and reads `checked_metadata_source`, `chain_metadata_conflict` and
  `claimed_symbols` on what it gives.

- `stats_token` stores total transfer counters, hourly transfer buckets, and `TokenDailyDelta`
  rows keyed by token `type_script_hash`. A token's daily capacity/knowledge history counts every
  cell whose type script is that sUDT/xUDT instance, whatever its data holds (an owner-mode cell
  too short for a u128 amount included); the amount facets — holders, supply, transfer counts,
  `TOKEN_HOURLY` and the token row — need an amount. Bulk (via `CellSemanticTag::{Sudt, Xudt}`)
  and live (`pipeline::token_daily_member`) apply the same rule (POSTMORTEM STATS-011).
  `TokenDailyDelta` (`owned_capacity_delta`, `owned_knowledge_delta`, `tx_count`, `minted`,
  `burned`, `mint_count`, `burn_count`, `transfer_tx_count`, `live_cells_delta`; 136 bytes): `tx_count` is the number of transactions that day that
  created or consumed at least one such cell, one per transaction however many of its cells moved
  (live: `pipeline::add_token_daily_tx` → `TokenDailyChanges::add_tx`; bulk: `TokenOwner::apply_tx`).
  `transfer_tx_count` is the number of those transactions with at least one `token_transfers`
  record of the token (the token tabs' scope; their `total` is its sum), and `minted` / `burned`
  (`TokenBalance`, 32-byte big-endian each, exact past `i128`) and `mint_count` / `burn_count` sum
  that day's mint / burn transfer records (`UdtParser::build_transfers_from_cells`, the records the
  Transactions tab shows). Both are folded once per (transaction, token) by
  `TokenDailyDelta::add_transfer_tx` on both paths (live: the writer folds the records it persists
  into the parser's contributions before `update_token_daily_deltas_batch`; bulk:
  `TokenOwner::apply_tx`'s transfer loop); the day's signed supply change is `minted - burned`
  (`TokenDailyDelta::apply_supply`). `live_cells_delta` is the day's net live cells of the token
  (every member cell created `+1`, consumed `-1`, the same membership as the capacity deltas): live
  `pipeline::add_token_daily_tx` folds it from the parser's per-cell members
  (`token_daily_created` / `token_daily_consumed`), bulk `TokenOwner::record_daily_delta` on the
  day entry it already updates for capacity. Its running sum (`token_live_cells_from_daily`) is the
  token's live cell count, the one `cellsCount` `/tokens` and `/tokens/{hash}` serve — neither
  reads the token's cells; `ckbadger verify` (`token_live_cells_consistency`) compares it with the
  live cells behind `cell_by_type`. A running count below zero is an error naming the token and
  the day. A day with a transaction keeps its row even when its capacity
  nets to zero, and `find_first_invalid_token_daily_delta` rejects a row with `tx_count == 0`, a
  running supply that a day's burns would take below zero, a record count without its amount (or the
  reverse), and a `transfer_tx_count` above `tx_count` or zero beside mint / burn records. A rollback restores the whole row from the block journal. The script,
  cluster, spore and object daily rows keep the 32-byte pair codec (`apply_daily_pair`); each codec
  rejects the other's width. A cluster's daily row (`stats_spore` `0x11`) takes a consumed Spore
  cell from its item's own row (the cluster its `spore_data` row names, which the Spore read wrote
  from the cell's data at its creation), on both sync paths: the bulk sync in
  `record_spore_daily_delta` from the facts of the cell's creation, the live path in its writer
  (`batch::consumed_item_dailies`, which reads the row after the batch before it is committed; the
  parser stage, which runs ahead of the writer, reads no store row for it). The consumed side of
  the object collections' days (`stats_mnft` `0x15`) is decided there too: an m-NFT token's class
  from its row, an identity's collection sentinel. Layout 12's live path read the Spore type index
  row by type script hash in the parser stage, after the transaction's outputs wrote it, and so
  charged a Spore whose data changes inside one transaction to the cluster of the cell the
  transaction creates again (the Spore contract's source refuses that shape, which both paths must
  still write alike) and did not charge a Spore created by a batch the writer had not committed.
  A cell the Spore read cannot read is in no daily row; the `.bit` collection's daily rows (`stats_mnft` `0x15`) count only AccountCells the
  read reads as accounts (layout 12's live path counted the DAS root AccountCell by its pair).
  The `.cell` ring root's cell, created and consumed, is in the `.cell` collection's days on both
  paths (a cell of the protocol: both sides go by the cell's own facts or tag), though it is no
  item of the collection (re-sync round E, round 2, F1; left as it is, round 4, J5).
- `stats_spore` and `stats_mnft` hold the hourly transfer buckets of a Spore cluster (`0x0D`, by
  the cluster id or the sole-Spores sentinel) and of an m-NFT class or the `.bit` collection
  (`0x0E`): an i64 count per UTC hour. An item counts one transfer when one transaction consumes
  its cell and creates it again (a `.bit` account only when the consumed AccountCell's lock is not
  the new owner's), on both sync paths by one expression: the bulk sync in
  `ObjectOwner::insert_spore`, `insert_mnft_token` and `insert_dotbit`, the live path in
  `insert_spore_cell`, `insert_mnft_token_with_state` and `insert_dotbit_account_with_action`,
  which read "consumed by this transaction" from the batch state its consume step fills (the live
  path consumes a transaction's inputs before it inserts its outputs, so the item's row is never
  live at the insert). Their readers are the asset catalog's 24-hour window
  (`scan_all_spore_24h_transfers`, `scan_all_object_24h_transfers`, read by the API's warmup
  alone) and the hourly retention sweep, which deletes the expired rows of m-NFT classes.

### Derived Aggregates

Persisted aggregates the **indexer derives from rows it has already written**, after bulk sync
hands off to live sync, and then maintains on the live path only (round 3, lane L). They cost bulk
sync nothing: the three CFs are `BulkDisabled` (the bulk materializer refuses them), the rebuild
runs on the live pipeline's writer task, and live maintenance runs inside `write_parsed_batch`
only for non-bulk batches. They need no re-sync: an existing store derives them on first start.

One definition per aggregate lives in `crates/ckbadger-store/src/derive_ops.rs`
(`DerivedAggregateId { name, cf_name, version }`, key layouts, value codec); the indexer computes
the rows (`crates/indexer/src/derive/`), the API reads them.

**Signed sums.** Every aggregate is a sum over source rows: each row contributes a fixed vector of
`i128` components to one or more keys; a key's value is the sum (16 bytes little-endian per
component); an all-zero sum has no row. The rebuild folds the source rows of one RocksDB
**snapshot** taken at the sync tip `H` when the derivation starts; every live block above `H`
adds `f(new) − f(old)` for each source row it changes. Intermediate values may be negative (a row
present at `H` and changed above it is subtracted before the rebuild reaches it); each
aggregate's row invariant is checked when the rebuild completes and on every later live write.

**State** — `sync_meta` `derive:<aggregate>` → `DeriveMeta { version, state, run, started_at_ms,
finished_at_ms }`, with `state` one of:

| State                                                       | Meaning                                                                                                                                                                                                                                                               |
| ----------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `NotStarted`                                                | rows absent or garbage; not maintained, not served                                                                                                                                                                                                                    |
| `Running { derived_from_tip: H, phase, cursor, rows_done }` | rebuild in flight over the snapshot at `H`; live deltas above `H` applied. `phase` `Folding`: source rows being folded (rows may be negative); `Validating`: source exhausted, rows exact, being checked in chunks and live writes checked; `cursor` is progress only |
| `Complete { derived_from_tip: H, completed_at_tip: C, … }`  | rows equal a from-scratch derivation at the sync tip; exact since block `C` (the tip when the last chunk committed)                                                                                                                                                   |
| `Failed { error }`                                          | written only by an indexer that is stopping on an invariant violation of this aggregate (rebuild or live write), so the TUI / API can say why; reset at the next start                                                                                                |

Transitions: on indexer start (before the first live batch) a missing meta, a `version` other
than the current one, `Running` (its snapshot died with the process) or `Failed` → rows cleared,
`NotStarted`; `Complete` is kept (and must have `C` ≤ the sync tip). Once sync is within
`bulk_sync_threshold` of the tip, the scheduler starts the first not-complete aggregate in
registry order: rows cleared + `Running{H, Folding}` in one write, then the snapshot. Each chunk
folds at most 20,000 source rows / 4,096 distinct keys / ~150 ms. When the source is exhausted
the phase becomes `Validating`: the rows are checked against the aggregate's invariant in chunks
of the same size (live writes are checked from then on, since every row is exact), and after the
last row the state becomes `Complete{H, C}`. A rollback resets
(`NotStarted` + clear + deletion of its journal entries above the target, committed **before** the
journal rollback) a `Running` derivation whenever it removes a block, and a `Complete` one when its
target is below `C`; otherwise the block journal restores the rows exactly. Aggregates that are
not maintained have their journal entries above the target dropped the same way. **Fail fast:** a live delta that cannot be computed or a row that
breaks its invariant fails the live batch as a pre-commit invariant (nothing of the batch is
committed) and a rebuild-chunk or validation error propagates out of the scheduler — either way
the indexer stops, after writing the aggregate's `Failed` marker. There is no degraded
continuation. Bumping an aggregate's `version` in `derive_ops.rs` re-derives it on the next
start.

**`dao_live_agg`** (L1, J1). Source rows: the `dao_deposits` lifecycle entries with status 0 (a
live deposit cell) and 1 (a live withdraw-request cell), walked through `dao_by_status_block`. The
epochs come from the canonical headers of the deposit and request blocks.

| Key                                                | Value                                                            | Contributed by                |
| -------------------------------------------------- | ---------------------------------------------------------------- | ----------------------------- |
| `0x00`                                             | `[phase0 capacity, phase0 cells, phase1 capacity, phase1 cells]` | every status-0 / status-1 row |
| `0x01` + lock_hash (32B)                           | `[phase0 capacity, phase0 cells]` of that depositor              | status-0 rows of that lock    |
| `0x02` + deposit epoch (16B)                       | `[phase0 capacity, phase0 cells]`                                | status-0 rows deposited there |
| `0x03` + deposit epoch (16B) + request epoch (16B) | `[phase1 capacity, phase1 cells]`                                | status-1 rows                 |

An epoch is `number (u64 BE) + index (u32 BE) + length (u32 BE)`. Capacities are exact shannons.
`/dao/evidence` buckets the `0x02` rows into its 30 nominal days and splits the `0x03` rows into
ready / waiting against the tip epoch; `/dao/depositors` ranks the `0x01` rows. The rebuild
re-checks each stored row against its headers (lifecycle markers, deposit/request AR, deposit
time); live sync folds `LiveDaoBatch`'s transitions (creation, phase 1, phase 2) per block.

**`object_collection_activity_count`** (L2, J5). Key = collection_id (32B, padded as in
`object_collection_activities`) → `[rows]`: the number of `object_collection_activities` rows
with that prefix (Spore clusters, the Sole Spores collection, and m-NFT classes alike; the API
reads it for Spore collections, whose `cluster_agg` row is bulk-written and stays byte-identical).
The rebuild counts the CF; live sync adds one per row `ObjectCollectionActivityAccumulator::flush`
writes; a rollback restores the rows and the count from the block journal.

**`bit_cell_by_account`** (L3, J3). Key = account_id (20B) + `.bit Cell` identity id (32B) →
`[1]` for every live `.bit Cell` whose data names that `.bit` account; a prefix scan on the
account lists them. Source rows: `identity_data` entries of standard `.bit Cell`. Live sync folds
the entry transitions `insert_bit_cell` and the identity branch of `consume_spore` report: a mint
adds the row, a consume removes it, and a `.bit Cell` re-created with data naming another account
moves between accounts (`f(new) − f(old)`); the completion check requires every value to be
exactly `[1]`.

**Writers.** The indexer only: the scheduler (rebuild chunks, meta), `apply_live_batch` (live
deltas, each row written per block in the live batch and journaled with it), the block journal
(rollback). The API reads the
meta and the rows in the request's pinned view and serves an aggregate only when its meta is
`Complete` at the version it reads (`crates/api/src/derived.rs`). Until then `/dao/evidence` and
`/dao/depositors` — whose whole response is the aggregate — answer `503 derive_pending`, and every
other field an aggregate feeds (a cluster's `activitiesCount`, a feed's `total`, a `.bit`
account's `bitCells`) is `null` (unknown) in an otherwise normal response.
Progress is mirrored to `background_tasks` as `derive:<aggregate>` (TUI, `/pipeline`).

### `stats_chain` activity rows: one kind per transaction

`ACTIVITY_DAILY` (`0x1D` + `%Y%m%d` UTC+8) / `ACTIVITY_HOURLY` (`0x1E` + `%Y%m%d%H` UTC+8) rows
hold one bucket's `DailyActivityStats`. Value: `DailyActivityStats::encode`, the layout tag
`ACTIVITY_STATS_LAYOUT` (u32 LE `0xAC710002`) and then, bincode:

| Field                    | Type                                | Meaning                                                                                                                |
| ------------------------ | ----------------------------------- | ---------------------------------------------------------------------------------------------------------------------- |
| `kind_counts`            | 7 × u32                             | non-cellbase transactions per global bucket (dao, token, object, identity, protocol, script, ckb), each in exactly one |
| `coinbase_count`         | u32                                 | cellbase transactions, in no kind                                                                                      |
| `unique_address_count`   | u32                                 | the bucket's `Lock` participants (the address rows below)                                                              |
| `total_ckb_moved`        | u128                                | positive participant CKB deltas of non-cellbase transactions                                                           |
| `script_counts`          | map `code hash hex:hash type` → u32 | one per type / lock call, by the script's pair (`script_count_key`)                                                    |
| `protocol_action_counts` | map `protocol:action` → u32         | one per protocol action (the DAO split by action)                                                                      |

The kind is the transaction's global bucket, the one classification behind the activity and
transaction filters ([`tx_actions_by_bucket`](#tx_actions_by_bucket-the-global-activity-filter-index)):
each sync path classifies a transaction once (`ClassifiedTxActions`) and writes its bucket row and
its kind count from that value, so a kind's count is what its filter lists and the kinds sum to the
bucket's non-cellbase transactions (verify `daily_activity_kinds_partition_transactions`, S39).
Whether a build may read the store at all is the store layout stamp's to say (`STORE_LAYOUT`,
[`sync_meta`](#sync_meta-fixed-keys)): it refuses a store without these rows before any read or write.
`DailyActivityStats::decode` is the rows' strict decode beside it and refuses a row of any other
layout — the one before 2026-11-18 began with eleven overlapping per-layer counters
(`transfer_count`, three DAO action counts, …, `unknown_count`) — with "written by another store
layout, delete RocksDB and re-sync from genesis": a new binary never misreads an old store. Domain store; live sync merges each block into its day and hour
(`update_activity_bucket_stats`, journaled), bulk build writes each sealed bucket once.

### `stats_chain` activity address rows

`ACTIVITY_DAILY` (`0x1D`) / `ACTIVITY_HOURLY` (`0x1E`) rows carry `unique_address_count` and are
kept forever. The addresses behind the count (`Lock` participants only) are the bucket's dedup
memory, kept only while a block can still reach the bucket (C-3):

| Prefix | Constant                   | Key suffix                           | Value | Written by                                                                                                               |
| ------ | -------------------------- | ------------------------------------ | ----- | ------------------------------------------------------------------------------------------------------------------------ |
| `0x26` | `ACTIVITY_DAILY_ADDR_ROW`  | `%Y%m%d` (UTC+8) + lock hash (32B)   | empty | live sync: one row per address new to the bucket, in the block's scope (journaled); bulk: the bucket open at the handoff |
| `0x27` | `ACTIVITY_HOURLY_ADDR_ROW` | `%Y%m%d%H` (UTC+8) + lock hash (32B) | empty | likewise, per UTC+8 hour                                                                                                 |

(`0x23` / `0x24`, the retired `ACTIVITY_*_ADDR_SET` blobs that bulk build wrote for every bucket —
459 + 614 MB on mainnet — are not reused.)

- **Live** (`BatchWriter::update_activity_bucket_stats`, per block): an address is new to a bucket
  iff it has no row; each new one gets its row and raises the bucket's `unique_address_count` by
  one, so a live block journals one small entry per new address and its bucket row. A row of a
  bucket without its stats row is an error, and so is a block in a bucket before
  `activity_addr_row_floor` (its rows are gone, so every address would count again):
  rebuild-required.
- **Retention** (`BatchWriter::stage_activity_addr_retention`, every live batch, in its first
  block's scope): every block above the rollback coverage floor has a chain time at or after the
  floor block's, and no rollback goes below the floor, so every bucket before the floor block's
  UTC+8 hour (and day) is final. Each batch deletes the rows of one such bucket, the oldest
  (journaled), and moves the cursor `sync_meta` → `activity_addr_row_floor` one bucket on
  (journaled too; the next batch seeks only from there). The cursor is the first hour whose rows
  are kept: deleting an hour moves it to the next hour, across a midnight too, and a day goes as
  its own step, the batch after its last hour with rows (the day of the hour before the cursor is
  the only earlier day that can still hold rows). So a UTC+8 midnight journals one day's rows in one block, and a
  store that was offline catches up over many batches. Until the backlog drains (about one bucket a
  block at the tip), the rows of buckets behind the floor depend on how many batches the store ran:
  two stores of one chain can differ there, and no reader reads those rows. A rollback of a pruning
  block restores the rows and the older cursor; the next batch prunes them again. The floor sits
  `ENTITY_STATS_UNDO_RETAIN_BLOCKS` (1000 blocks, about 2.7 hours) below the committed tip, so
  steady state is the current UTC+8 day's rows (plus the previous day's for the first ~3 hours
  after midnight) and the last ~4 hours' rows.
- **Bulk** keeps each bucket's set in memory and drops it when the bucket seals (its end at or
  below the chain-time watermark: no later block reaches it, and bulk records no journal), writing
  only the count row. At finalize it writes the rows of the buckets still open — the handoff tip's
  day and hour — which live sync continues, and `activity_addr_row_floor` = the handoff hour; live
  retention starts there and deletes them once the floor passes.

`CkbadgerStore::get_activity_bucket_addrs` lists one bucket's rows (tests and diagnostics).

### stats_hodl Key Prefixes

The `stats_hodl` CF uses single-byte prefixes to multiplex different snapshot types. Key format: `prefix(1B) + date_string`.

| Prefix | Constant                         | Value Type            | Description                                         |
| ------ | -------------------------------- | --------------------- | --------------------------------------------------- |
| `0x0B` | `STATS_PREFIX_HODL_WAVE`         | HODL wave snapshot    | Daily HODL wave age-band distribution               |
| `0x21` | `STATS_PREFIX_CELL_DISTRIBUTION` | DailyCellDistribution | Daily cell distribution (age bands + size buckets)  |
| `0x22` | `STATS_PREFIX_ADDR_COHORT`       | DailyAddressCohort    | Daily address cohort retention (new/returning/lost) |

Cell distribution and address cohort snapshots are materialized by the indexer during sync (one snapshot per day boundary). The API reads these directly instead of scanning live cells.

## Network Store

The **network store** (`[store].network_data_path`, default `data/network`, CFs `net_nodes` + `net_stats` + `net_crawl`) is a distinct third RocksDB store class holding whole-network CKB L1 crawler observations, configured-local-node session observations, and resumable crawl state. This remains exactly 3 network CFs and 80 CFs overall; the richer evidence model adds no CF. Unlike the two chain stores it is:

- **Non-chain / non-deterministic** — contents are derived from live peer-to-peer observation
  (crawler Identify/Discovery probes and configured-node `local_node_info`/`get_peers` sessions),
  not from deterministic block replay.
- **TTL-retained** — node records and history rollups are pruned on a rolling retention window; it is not a permanent append log.
- **The only store class EXEMPT from rebuild-from-genesis** — it cannot be reconstructed by replaying the chain, so deleting/rebuilding chain data does not touch it.
- **Single-writer** — written exclusively by the opt-in `ckbadger-crawler` service (`ckbadger crawl`; enabled via `[crawler].enabled`, default `false`). The indexer never writes it. Read consumers (API) open it secondary (read-only), the same access model as the chain stores.

### `net_nodes`

Key = raw `peer_id` bytes → `NodeRecord`. A record exists only after an outbound crawler probe's
authenticated peer returns a valid Identify for the configured CKB network. Fields are
`own_addrs`, `client_version`, `flags`,
`protocols`, `first_seen`, `last_seen`, `last_reachable_at`, latest completed-round `reachable`,
optional `geo`/`asn`/`last_rtt_ms`, exact `DiscoveryEvidence`, and `known_peers` resolved from the
last Discovery observation. `known_peers` is source-centric address-book gossip, not a live edge;
the durable source for a detail response's advertisers is the target candidate described below.
GeoIP latitude and longitude are independently optional; absent MMDB coordinates are not `(0, 0)`.
An ASN record without a valid number is absent, not `AS0`. GeoIP database decode/read failures
abort that crawler round before `net_nodes` publication; ordinary IP misses remain absent.
`NodeRecord` uses bincode, so the optional-coordinate schema requires deleting the existing
network store and re-crawling after this change. Domain and append-only chain stores are unaffected.
`DiscoveryEvidence` separately counts all valid `Nodes` messages, regular responses, announces,
malformed/unexpected messages, normalized advertised addresses, and rejected addresses; checked
validation requires responses plus announces to equal total valid `Nodes` messages.

### `net_stats` key layout

- `0x00` (single reserved byte) → `LatestStatus` singleton — latest completed round id/times;
  `CompletedPeerOutcomes`; `AddressObservationHistogram`; aggregate `DiscoveryEvidence`;
  `malformed_addresses`; `new_verified_peers`; the longitudinal `local_observer`; and the current
  completed round's exact `direct_session_observations` split into `observer_initiated` and
  `peer_initiated`. Candidate, retained, reachable, unavailable, exhausted, foreign, and
  address-attempt totals are checked projections from the two dial matrices, not separately
  persisted counters.
- `metric(1B) + granularity(1B) + ts_bucket(8B big-endian)` → `HistoryPoint` — time-bucketed
  rollups. Metric ids are `VerifiedPeers=1`, `ReachablePeers=2`, `VersionShare=3`, and
  `CountryShare=4`; granularities are hour/day. Big-endian buckets preserve chronological key
  order. The numeric ids for the first two metrics are unchanged, but the serialized network
  schema and public names are intentionally breaking.

### `net_crawl` key layout

- `0x00` → `ActiveCrawl` singleton — current logical round id, start/checkpoint times, exact active
  address-observation histogram, independent `alias_freshness_cutoff` and
  `direct_session_freshness_cutoff`, staged `local_observer_observation`, sorted
  `direct_session_targets`, scheduling sequence, malformed-address count, and actionable blocked
  reason. Presence of the observer observation is the durable marker that the round sampled RPC
  exactly once.
- `0x01 + peer_id` → `CrawlCandidate` — retained `CrawlAddress` dial aliases, target-centric
  `AdvertisementEvidence`, current-round `staged_direct_sessions`, completed longitudinal
  `direct_sessions`, fairness sequence, optional resumable `ActiveCandidateProbe`, and optional
  immutable `CompletedCandidateEvidence` for the last completed round. Each address observation
  includes address, round/time, exact elapsed milliseconds, and typed `AddressProbeResult`.

`AdvertisementEvidence` is keyed canonically within the target candidate by
`(advertiser_peer_id, alias)`. It preserves exact first/latest positive-observation times,
first/latest completed rounds, and count. A later randomized Discovery payload's omission is not
negative evidence and does not erase the prior fact. Alias TTL expiry removes evidence referring
to that alias. This target-centric layout answers “who advertised this peer?” with one candidate
lookup and no new CF.

`DirectSessionEvidence` is target-centric and keyed canonically by
`(observer_peer_id, initiator)`. It preserves exact first/latest positive-observation times and
rounds, observation count, and latest client version, session addresses, connected/ping durations,
and protocol rows. `get_peers.is_outbound` is interpreted from the configured local CKB observer's
vantage: `true` means the observer initiated the session; `false` means the remote peer initiated
it. A session may have no reusable address and remains valid evidence. Addresses reported for an
RPC session describe that connection only (an inbound source port may be ephemeral), so they are
stored only as session evidence and are never promoted to `CrawlAddress` dial aliases.
Missing a peer from a later `get_peers` snapshot is not negative evidence. Only the independent
direct-session time cutoff expires a completed fact; neither advertisement time nor successful
crawler dialing refreshes it.

`LocalObserverEvidence` similarly preserves exact first/latest observation times and rounds,
observation count, and the latest `local_node_info` client version, active flag, advertised
addresses, supported protocols, and connection count. It describes the configured CKB observer,
not a crawler probe result.

A slice checkpoint atomically updates `ActiveCrawl` and changed candidates in `net_crawl`; new
advertisements and direct sessions remain staged, and the checkpoint does not erase durable prior
evidence or `last_completed`. Partial slices never modify the published `net_nodes` snapshot or
`net_stats` status. Once every schedulable dial candidate is terminal, the crawler moves active
probe evidence to `last_completed`, merges staged positive advertisement/direct-session
observations into the target candidates, and one RocksDB batch publishes candidate
updates/deletes, verified-node changes, checked status/history, and deletion of the active
singleton. Addressless direct-only candidates never acquire dial-probe state.

Before building that batch, `commit_crawl_round` validates the candidate evidence through the same
checked classification helpers used by the crawler. It rejects unknown/duplicate aliases,
outcome/result disagreement, duplicate peer deltas, new records without same-network evidence,
per-peer reachability drift, matrix/snapshot drift, Discovery drift, and overflow. Every current-
round candidate publication must also be the exact terminal `active` → `last_completed` transition
from its persisted checkpoint; the persisted active histogram, rebuilt candidate histogram, and
status histogram must agree. A store-owned checked alias index is the single path used by both the
crawler and commit validator to resolve staged Discovery addresses into sorted/deduplicated
`known_peers`, while separate target-centric validators reconstruct staged advertisements and
direct sessions and their canonical merges. Staged success uniquely fixes every published node
field except Geo/ASN; retained exhausted/foreign nodes may change only `reachable` to false.
Observation times must lie inside the
durable round clock and the successful address timestamp must equal the staged-success timestamp.
An inactive candidate keeps its previously published evidence through every partial checkpoint.
At the following completed-round commit, the crawler applies the exact alias/advertisement and
direct-session TTL transitions, then retains the candidate only while a verified node or positive
evidence remains; otherwise that same atomic commit deletes it. This keeps the previous completed
view inspectable until a replacement completed view is ready.
Participation, session-initiation direction, and crawler dialability remain orthogonal facts; the
store does not derive NAT/firewall status, “home node”, or global reachability from them. Before
accepting `local_node_info`/`get_peers`, the crawler verifies `get_block_hash(0)` against the exact
configured-network genesis hash and publishes nothing from a mismatched RPC node.

Readers therefore observe either the previous completed round or the next internally coherent
completed round. The crawler is the only writer of all three network CFs; the API remains a
read-only secondary. If the API starts before the store exists, it keeps an empty read-only slot and
retries the secondary open; crawler creation becomes visible without an API restart.

This serialized schema is not backward compatible. Recreate only the network primary and its API
secondary (default mainnet paths `work/mainnet/data/network` and
`work/mainnet/data/network-api-secondary`) and crawl again. Do not delete or re-sync the domain or
append-only chain stores.

## Pointers instead of hashes

A domain row that names a transaction stores the transaction's canonical position
`(block_number, tx_idx)`, never its hash (`docs/prompts/DATA_DESIGN.md` principle 3); the hash is
`tx_index` at that position. Readers resolve the positions of a whole page or response at once
through `crates/ckbadger-store/src/pointer_ops.rs` — one `multi_get` on `tx_index` per call, never a
point read per row — and a position with no `tx_index` row is an error naming the row kind, the
position and the `tx_index` key (an inconsistent pointer, never a skipped row). The layouts below
are bincode / key changes: a store written before them is refused with "re-sync required", there
is no migration.

| CF                                                                | Pointer                                                                                                                                                                                                                                                                                                                                                                          | Resolved by                                                                                                                                                                                                                       |
| ----------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `consumed_cells`                                                  | value `ConsumedCellMeta { created_at_block: i64, consumed_at_block: i64, consumed_tx_idx: i32 }`, 20 B (was 57 B with the consumer's hash); `decode_consumed_cell_meta` refuses any other width                                                                                                                                                                                  | `CkbadgerStore::consumer_tx_hashes(positions)`                                                                                                                                                                                    |
| `addr_txs` / `addr_txs_by_prefix`                                 | key `party + block_num_desc + tx_idx_desc`, 44 B / 32 B (were 76 B / 64 B with the tx hash); `decode_addr_tx_key` / `decode_addr_tx_by_prefix_key` refuse any other width                                                                                                                                                                                                        | `list_addr_txs_recent` / `list_addr_txs_by_prefix_recent` (one `tx_hashes_at` per page); `list_addr_tx_positions_recent` for readers that need no hash                                                                            |
| `activities`                                                      | key `block_num_desc + tx_idx_desc`, 12 B (was 44 B with the tx hash); value `StoredTxActions` (protocol actions, type / lock calls, participants), without the tx hash, block hash, block number, tx index, timestamp and cellbase flag (−117 B a row); `decode_stored_tx_actions_key` refuses any other key width and `decode_stored_tx_actions` (strict bincode) the old value | `activity_ops.rs` `tx_actions_from_stored`: hash / timestamp / cellbase from `tx_index`, block hash from `block_headers`, one `multi_get` each per page                                                                           |
| `object_collection_activities` / `identity_collection_activities` | key `collection(32) + block_num_desc + tx_idx_desc`, 44 B (was 108 B with the block and tx hashes); value the actions only (was `ObjectCollectionActivityEntry` with tx hash, block hash and timestamp); `decode_object_collection_activity_key` / `decode_stored_collection_activity` refuse the old shapes                                                                     | `object_ops.rs` `list_collection_activities` → `complete_collection_activities`: tx hash and timestamp from `tx_index`, block hash from `block_headers`, one `multi_get` each per page                                            |
| `block_headers`                                                   | value `CachedBlockHeader` without `parent_hash` (−40 B a row); the parent of block n is the row of block n-1. `decode_block_header` (strict bincode) refuses the earlier layouts                                                                                                                                                                                                 | readers that show a parent take it from the node's header of that block (`/blocks/{n}`, `/pipeline`) or read row n-1 (uncle sibling check); `execute_reorg`'s branch proof reads rows `fork_point..=old_tip` with one `multi_get` |
| `addr_balance`                                                    | value `AddressBalance { …, first_seen_block, first_seen_tx_idx: i32, last_activity_block, last_activity_tx_idx: i32 }`, 84 B (was 156 B with two 32-byte tx hashes); `decode_address_balance` (strict bincode) refuses the old value                                                                                                                                             | no reader shows the hashes; a reader that needs one resolves the position through `tx_hashes_at`                                                                                                                                  |

## Key Design

- `addr_txs` is keyed `lock_hash(32) + block_num_desc(8) + tx_idx_desc(4)` = 44B and
  `addr_txs_by_prefix` `lock_hash_prefix(20) + block_num_desc(8) + tx_idx_desc(4)` = 32B: the
  transaction is its position, so a party has one row per position by construction. Two fixed-width
  CFs rather than one tagged key: every length assert on the full-hash index stays exact, and
  `list_addr_tx_positions_recent` is a plain descending merge of the two scans. A given (party, tx)
  pair reaches exactly one of them — the activity builder merges a named prefix into the cell owner
  it matches — so the merge has nothing to dedupe and treats a collision as the upstream bug it is.
  `list_addr_txs_recent` resolves a page's hashes with one `tx_index` read.
- `CkbadgerStore::open_domain(path)` / `open_append_only(path)` — primary read-write mode for indexer and maintenance commands (split domain + append-only)
- `CkbadgerStore::open_domain_secondary(primary_path, secondary_path)` / `open_append_only_secondary(primary_path, secondary_path)` — read-only mode for API/TUI (split secondary stores)
- All store operations are synchronous (RocksDB reads are fast)

## Read Consistency (secondary readers)

A secondary cannot take snapshots (`GetSnapshot` fails with "snapshot not supported in secondary
mode"), and its view advances _only_ when `try_catch_up_with_primary()` runs. Without a read view,
any read that resolves an index row and then loads the row it points at spans two views when a
catch-up lands in between: the iterator, pinned at creation, still yields the pre-catch-up index
row while the point lookup already sees the post-catch-up entry.

`crates/ckbadger-store/src/read_view.rs` makes catch-up — the single mutation point of a reader's
view — exclusive with pinned read scopes, restoring per process the guarantee `snapshot()` gives on
a primary, which every multi-CF read path already assumes:

- `CkbadgerStore::refresh` runs inside a `CatchUpWindow`; `catch_up_in_window()` takes that window
  by reference, so "all secondaries advance together" is checked at compile time.
- The window keeps readers out, not the writers: the indexer keeps committing while a round runs,
  and each catch-up takes its primary as of its own moment, so the order of the catch-ups decides
  which store can come out ahead. The API's round (`store_readiness::ProcessSecondaries`) advances
  domain first, then append-only and the CKB node reader, the reverse of the order the rows are
  written in (the node commits a block before the indexer reads it; the indexer commits a batch's
  cell payloads, synced, before the domain batch that points at them). Every row the domain view
  holds then has its payload and its block in the views caught up after it; an append-only view
  ahead of domain is harmless (payloads are write-once and read only through a domain row).
  Append-only first served, until the next round, domain rows whose payloads were missing whenever
  a batch committed between the two catch-ups (mainnet 2026-11-11: `GET /transactions` answered 500
  `missing canonical output payload`).
- The API pins one read view per HTTP request (innermost middleware), so a response can never mix
  two views.
- Deliberately **not** pinned: handlers that wait for the indexer to write new data (the cycles
  long-poll releases its pin before waiting — its contract is to observe the _next_ view;
  `/pipeline` releases it before waiting, at most 3 s, for the store to reach the node's pool tip;
  each attempt reads the sync tip under a short pin, asks the node with none, then pins the view
  it would build the snapshot in and reads the tip again, and the snapshot's store and node-DB
  reads happen under the view of the attempt that ended the wait, released before the node is
  asked for the shown blocks' rewards: no view is pinned while the node answers), plus
  background full-store scans (cache warmup), which interleave external I/O with minutes-long
  scans and accept drift rather than freeze catch-up.
- No handler holds its pin while the node answers: catch-up is exclusive with pinned scopes, so a
  node that accepts a call and does not answer would hold back every secondary's catch-up for as
  long as the client waits (2026-12-06: a test binary hung 46 minutes on `/pipeline`'s). Every
  node call goes through `crate::ask_node`: a request that still pins its view lets the pin go
  before the call and pins a fresh view after it; one that released its view stays released. Each
  handler reads the store before it asks the node, or states what holds the reads on either side
  of the answer together (`docs/API.md`, Conventions, Read consistency).
- WebSocket block broadcasts pin only the bounded synchronous local payload build
  after the RPC tip request. The pin keeps block headers and canonical tx-index
  hashes in one catch-up view and is released before the next ticker/RPC await.
- Both sides are bounded: a read scope arriving after a catch-up queues yields to it for 100ms and
  then pins anyway, and a catch-up held up by a read scope logs the stall every 5s.
- Never hold a read view across `CkbadgerStore::refresh` on the same thread — that self-deadlocks.
  Catch-up runs on its own thread (`spawn_blocking` in the API), never inside a pinned scope.

### Serving only caught-up views (`crates/api/src/store_readiness.rs`)

A freshly opened secondary builds each column family's view at that CF's own latest complete
point, so before its first catch-up two CFs the indexer commits together can disagree (round 2:
`/tokens` answered 500 for three minutes after a restart because `CF_STATS_MNFT` lagged the
collection aggregate CF and a correct warmup invariant fired on healthy data). The API's store
refresh loop is therefore also its readiness authority, recorded in one `StoreReadiness` on
`AppState` and enforced by one route layer over every route that reads a secondary:

- **Startup rule.** The loop's first round runs as soon as the router is built and repeats every
  second until one round has caught up every secondary the process reads (append-only, domain,
  the CKB node DB reader, and the network store when present). Until then those routes answer
  `503 store_catching_up` naming the attempt and the failing store's error, the cache warmup and
  every other background reader (chart warmup, cache loops, WebSocket broadcasters, tx-pool
  mirror) wait, and each failed attempt logs at `error!`.
- **3-strike rule.** After that, three consecutive failed catch-ups of any one secondary turn those
  routes into the same 503 with that secondary's last error. Failures one and two log at `warn!`
  and keep serving the previous (coherent, stale) view; the third and every further one log at
  `error!`; that secondary's next success clears it and logs at `info!`.
- A network-store secondary attached after startup is caught up once before it is published to
  readers, so it never serves its freshly opened view either.
- Not gated: routes that read only the node's RPC (`/mempool/info`, `/mempool/transactions`,
  `/mempool/blocks`) and the `/ws` upgrade (its broadcasters start after the first catch-up).
- Warmup failures are unchanged: a named invariant still fails the warmup (`500` with the
  invariant text) and the loop retries it.

## Memory Considerations

Memory sizing is per network rather than a fixed host-wide peak:

- `[store].memory_budget_gb`, when set, is an explicit per-network RocksDB budget and is never
  divided again.
- Without an override, ckbadger divides detected host RAM by the governing orchestrator's
  co-resident network count. A standalone single-network work directory has count 1.
- The domain and append-only RocksDB instances inside one process share one block cache and one
  WriteBufferManager. Store-local memtables/table readers are summed, while shared resources are
  counted once.
- `[indexer].bulk_memory_budget_gb` optionally caps whole-process `VmRSS + VmSwap` on Linux or
  process physical footprint on macOS during bulk build; otherwise the per-network RAM share is
  used.

### Live Write Buffers and Flush Frequency

`atomic_flush = 1` means any single CF hitting its write buffer switches memtables for the
**whole** database, so the smallest per-CF buffer decides how often all 76 CFs flush together.

- Per-CF write buffers come from the memory profile, in three tiers: `write_buffer_mega_bytes`
  (base 256 MB, clamped 64 MB-1 GB), `write_buffer_high_bytes` (base 128 MB, clamped 32-512 MB)
  and `write_buffer_low_bytes` (base 32 MB, clamped 8-128 MB), each scaled by
  `wbm_normal_bytes / 8 GB`. `live_cf_write_buffer(name, profile)` is the one function used by both
  the open-time CF options and the live profile restored by `apply_normal_compaction_options`, so
  a CF cannot be opened at one size and live-tuned to another. Live sync no longer pins the tiers
  to fixed 8/4/2 MB — that is what produced the 2026-09-22 flush storm (POSTMORTEM `IDX-007`).
- `max_write_buffer_number` is unchanged: 4 for the mega and high tiers, 2 for the low tier.
- The live WriteBufferManager cap is unchanged at **384 MB** (`LIVE_WBM_CAP_BYTES`, applied as
  `min(wbm_normal_bytes, 384 MB)`). Total memtable memory stays governed by that cap rather than by
  per-CF minimums, so raising the per-CF tiers does not raise the ceiling.
- `max_manifest_file_size` is 64 MB (`configured_options`). The MANIFEST is an append-only log of
  every version edit and RocksDB only rolls it once it exceeds this size; the 1 GB default never
  rolled. The option matters to the **primary only** — a secondary never writes a MANIFEST, it
  replays the primary's — so a secondary opens faster because the primary's MANIFEST is bounded,
  not because the option takes effect on the secondary.

### Append-Only Commit Probe

A non-bulk commit to the append-only store probes every put key for an existing value to enforce
replay idempotency. That probe is one `multi_get_cf` per 4,096-key chunk
(`APPEND_PROBE_CHUNK_KEYS` in `batch.rs`), not one `get_cf` per key — during the 2026-09-22
catch-up it was 14,000-17,000 point reads per batch, inside the commit window.

The append-only invariants are unchanged: duplicate keys within one batch fail before the probe
runs; an existing key with the same value is skipped; an existing key with a different value fails
the batch; deletes still go through `validate_append_delete_by_cf_name`. The chunking exists so
peak memory is bounded by the chunk rather than by the batch, because the probe materializes the
existing value of every key it asks for. Bulk sync is constrained to fresh-DB rebuilds and skips
the probe entirely.

### Flush and MANIFEST Diagnostics

`memory_stats()` reports two exact standing consequences of flush behaviour:

| Field             | Meaning                                                                                                                                                                                                                                                                        |
| ----------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `sst_files_total` | SST files summed over L0-L6 of every CF. Recomputed at most every 30 s (`SST_FILE_COUNT_MAX_AGE`): the sweep is ~420 property reads per store under the DB mutex, and `memory_stats()` is sampled every 3 s during bulk sync.                                                  |
| `manifest_bytes`  | Size of the MANIFEST named by this store's `CURRENT` file; 0 when it cannot be read (a just-created directory, or a rotation between the two reads). `MemoryStatsData` additionally carries `domain_manifest_bytes`, since the domain MANIFEST is the one a secondary replays. |

Flush **round** counts are deliberately not exposed. RocksDB has no cumulative flush property
(`num-running-flushes` and `mem-table-flush-pending` are instantaneous values), so a sampled gauge
cannot see a millisecond-scale flush. Flush rounds are counted from `flush_started` in the RocksDB
LOG.

## Config Keys

| Parameter                         | Default            | Description                                                                    |
| --------------------------------- | ------------------ | ------------------------------------------------------------------------------ |
| `[store].domain_data_path`        | `data/domain`      | Domain RocksDB data directory                                                  |
| `[store].append_only_data_path`   | `data/append-only` | Append-only RocksDB data directory                                             |
| `[store].network_data_path`       | `data/network`     | Network-crawler RocksDB data directory (opt-in; written by `ckbadger-crawler`) |
| `[store].memory_budget_gb`        | auto               | Explicit per-network RocksDB RAM budget; otherwise divide detected host RAM    |
| `[indexer].bulk_memory_budget_gb` | auto               | Optional whole-indexer bulk-sync memory cap                                    |

```toml
[store]
domain_data_path = "/ssd/ckbadger-store"
append_only_data_path = "/ssd/ckbadger-store-append-only"
network_data_path = "/ssd/ckbadger-store-network"
# memory_budget_gb = 32

[indexer]
# bulk_memory_budget_gb = 32
```
