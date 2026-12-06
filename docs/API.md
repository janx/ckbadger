# ckbadger HTTP API Reference (skeleton)

This is an auto-generated skeleton of every endpoint exposed by `ckbadger-api`,
derived from the `routes()` functions in `crates/api/src/routes/*.rs` and the
nesting in `crates/api/src/lib.rs:453` (`.nest("/api/v1", routes::api_routes())`).

**Source of truth.** The Rust code is authoritative. Each handler's `Query<T>`,
`Path<T>`, and `Json<T>` types — together with the `Serialize` response struct
— define the exact request and response shape. Look there for field-level
details that aren't reproduced here.

## Conventions

- **Canonical backend path.** All inventory paths below are nested under `/api/v1` on a direct
  per-network API port, for example `http://127.0.0.1:8101/api/v1`.
- **Shared-frontend path.** In orchestrator mode, use
  `/api/{network}/v1` on the shared frontend origin, for example
  `http://127.0.0.1:8100/api/testnet/v1`. The proxy removes `{network}` before forwarding to the
  selected backend. WebSockets similarly use direct `/ws` or shared `/ws/{network}`.
- **Path syntax.** Axum 0.8: path params use `{id}` form.
- **Casing.** Response structs use `#[serde(rename_all = "camelCase")]`. Query
  params decode from snake_case (`lock_script_hash`, `type_script_hash`, etc.).
- **Error envelope.** Handlers return `ApiResult<T>` — the `ApiError` constructors (`not_found`,
  `bad_request`, `internal`, `initializing`, `warmup_pending`, `service_unavailable`, …) map to
  appropriate HTTP statuses. `service_unavailable` (`503`) means the answer depends on a state
  that passes and the request can be retried (see `/transactions/{hash}/detail`).
- **Pagination.** Listing endpoints return
  `CursorPaginatedResponse<T> = { data: Vec<T>, total?, limit, hasMore, nextCursor }`.
  The cursor is opaque; pass the previous response's `nextCursor` back as
  `?cursor=`. Address-cell cursors encode `script_hash + block_num + tx_hash +
output_index`; activity cursors encode `block_num:tx_idx`; spore/cluster list cursors
  encode `block_num:0x<32-byte-id>` over a `(block DESC, id ASC)` order.
- **Address inputs.** Any `lock_script_hash` parameter accepts either a CKB
  address (auto-decoded) or a 0x-prefixed lock hash. `type_script_hash` accepts
  only the 0x-prefixed 32-byte hash.
- **Non-JSON responses.** A few spore endpoints return raw binary or SVG; they
  are flagged in the inventory below.
- **WebSocket.** Real-time subscriptions live under `crates/api/src/ws/` and are not part of this
  REST inventory.
- **Read consistency.** A request's store reads share one pinned read view, and no request holds a
  view while the CKB node answers (round 3 after the gate, A3): every node call goes through
  `crate::ask_node`, which lets the request's pin go before the call and pins a fresh view after
  the answer. So a route that asks the node reads the store before it asks, or says what holds
  the reads on either side of the answer together:
  - every route that reads the consensus parameters asks for them before its first store read
    (their first load is the node's `get_consensus`) and keeps the outcome: the parameters, or
    the error, are used only where the answer uses them, so an answer that needs none (a block or
    a transaction the store lacks, the detail of a transaction that is no cellbase, an empty
    block list, a cached chart) answers the same with the node down;
  - a block's detail and the block list read each row's store and node-DB data first, then ask
    each row's reward (`get_block_economic_state`); the paying cellbase is read after the answer
    by the finalizing block's hash the node named, which fixes its ancestors;
  - `/statistics/network` reads every store row before it asks the node's tip;
  - after `get_transaction`, the graph and a transaction's lifecycle read nothing of the store;
    `/search`'s results after it are each read whole in one view (independent matches for the
    query); a transaction's detail of a transaction the store lacks reads the genesis baseline
    (fixed once derived) after it, then lets the request's view go for the rest of its answer, as
    before (its parents and the cells it spends are the node's and the pool's);
  - `/hardforks` and `/hardforks/events` ask the node before they read the store;
  - `/mempool/info`, `/mempool/transactions` and `/mempool/blocks` read no store row;
  - `/pipeline`: its section below.
- **Page-level routes.** `/llms.txt`, `/llms-full.txt`, `/capabilities`, and
  network-scoped `.md`/`.raw` page suffixes are served by the frontend layer (see
  `frontend/public/llms.txt`), not by either API base path.

## Modules

`api_routes()` (`crates/api/src/routes/mod.rs`) merges 20 modules.
Four files in `routes/` are helpers rather than mounted modules: `tx_lookup.rs`
(imported by `transactions.rs`), `proposal_window.rs` (the shared
proposal-window scan used by `blocks.rs` and `graph.rs`), `address_presence.rs` (the one
"does this address exist" rule, chain view plus tx pool, used by `search.rs`) and
`address_pool.rs` (an address's tx-pool segment: the page-one pool rows and `pool` summary of the
activity and transaction lists, and the address detail's `pendingSummary`).

---

### activities (crates/api/src/routes/activities.rs)

| Method | Path                                  | Handler                  | Purpose                                                                                  |
| ------ | ------------------------------------- | ------------------------ | ---------------------------------------------------------------------------------------- |
| GET    | `/api/v1/addresses/{addr}/activities` | `get_address_activities` | List a single address's transaction activities (cursor-paginated, optional `filter`)     |
| GET    | `/api/v1/activities`                  | `get_global_activities`  | List global recent activities across all addresses (cursor-paginated, optional `filter`) |
| GET    | `/api/v1/activities/latest`           | `get_latest_activities`  | Return the latest N activities (no cursor; N in 1-256, any other N refused with 400)     |

**Params**

- `Path(addr): Path<String>` — CKB address or hex lock_hash
- `ActivityParams` — `limit`, `cursor`, `filter` (used by `get_address_activities` and `get_global_activities`)
- `LatestActivityParams` — `limit` only

**Responses**

- `CursorPaginatedResponse<ActivityResponse>` — per-address activity (tx + Layer1/2/3 deltas of
  this address, and every party by its short id: see **The parties a row draws**);
  each of its `itemDeltas` carries `movement`, the item's movement in the whole transaction
  (`mint` where its net over every party rose, `burn` where it fell, `transfer` where it only
  changed hands), which the row's own delta cannot tell
- `CursorPaginatedResponse<GlobalActivityResponse>` — tx-level global activity: a row
  (every `GlobalActivityResponse`, wherever it is answered, carries `value`: the CKB the
  transaction moved, the sum of every party's positive CKB change, `"0"` for a cellbase, the same
  `TxActions::ckb_moved` the transaction list's `value` reads; a feed's row states it so its
  magnitude can stand in a column, since the parties a row draws are not every party)
- `Vec<GlobalActivityResponse>` — plain vector for latest: rows
- `GET /transactions/{hash}/activity` (in `transactions.rs`'s family, built here) answers the same
  `GlobalActivityResponse` with EVERY party drawn, a cellbase's too; `404` for a hash the store has
  not indexed. `/transactions/{hash}/detail?activity=true` carries exactly this answer, computed
  by the same function (`committed_transaction_activity`); the transaction's page reads it there

**The parties a row draws** (lane feed, ruling 14 of gate P: `/activities?filter=token` answered
8.25 MB for one page of 50, every field of each of a Godwoken row's 600 to 770 parties)

Every response that carries an activity states its parties the same way, from one builder
(`activity_parties`, `drawn_parties`): the global feed, the latest feed and its WebSocket push, a
block's feed, the asset feeds, a transaction list's `activity`, the tx pool's rows, an address's
feed and a transaction's own activity.

- `participantCount` — how many parties the transaction has, exactly.
- `partyIds: [["0x<40 hex>", tags]]` — EVERY party, in the transaction's order: its short id, the
  first 20 bytes of its lock hash (the 20 bytes a protocol names a lock by, `lockHashPrefix`;
  for a protocol-named party, that prefix), and its participant `tags`. 47 to 51 bytes a party
  (a 770-party row's list is about 37 KB). Two parties of one transaction under one short id are
  a `500`. A page counts distinct parties across rows from it (a feed's fold); the senders bit
  rides in `tags` after the re-sync.
- `feePayer: "0x<lock hash>" | null` — the party whose only movement is the fee, read from every
  party: not a cellbase, no Nervos DAO withdrawal completed (its compensation enters), no item
  moved, and exactly one party's CKB changed and went down. Nothing is summed to find it.
- `items` — every item of the transaction, once, in the order it first appears among the parties,
  computed from every party (part 4: on Godwoken rows hundreds of parties' items move, and a row
  drew them all; the token page measured 2,342,234 bytes with them):
  `{ kind, …what the item's deltas name it by, movement, parties[, amount] }`. A token:
  `typeScriptHash`, `symbol`, `decimals`, `amount`; an object: `objectId`, `collection`, `class`,
  `composition`, `role` and an m-NFT token's `tokenIndex`; an identity: `identityId`, `standard`, `name`. Each party's change of the item is
  netted first (a party that gave 5 from one cell and took 3 back in another changed by −2);
  `parties` counts the parties whose holdings of it changed; `movement` is `mint` where they
  gained more than they gave, `burn` where they gave more, `transfer` where the two are equal;
  a token's `amount` is the larger of the two, an exact decimal string of raw units: for a
  transfer the amount that changed hands, for a mint what holders gained, for a burn what they
  gave. Every token amount that is a SUM (a party's `delta`, an item's `amount`, a transfer's
  `amount`, a holder's `balance`, `totalSupply`, a history point's `supply`) is an exact decimal
  string that can be wider than a `u128`'s 39 digits: one cell's amount fits `u128`, a sum of
  cells need not (a token's owner can mint two cells of `u128::MAX` to one lock). The type that
  holds a sum is 256 bits, at most 78 digits, and a sum a chain can reach is far below that
  (under 2^192, 58 digits); a client parses it as a big integer.
  A page reads a row's facts of its items here (its headline, a fold's tokens, an asset
  feed's amount moved), never from the parties a row draws.
- `participants` (a `GlobalActivityResponse`; an address's row has none) — the parties DRAWN, in
  full, in the transaction's order, each once, each with its own item deltas. A feed's or a
  list's row draws every party of a row of at most six; beyond six, the five first by one rank
  and the fee payer: at most six, five where a fee payer is (it is then the largest). The rank:
  the largest CKB changes (by size, the earlier party first where two are equal). On an asset's
  own feed (`/tokens/{hash}/activity-feed`, a collection's and an item's `…/activity-feed`) the
  same rank takes the page's entity as its argument (polish lane S, closing P1-3: on dCKB's page
  a Godwoken row drew five parties who moved no dCKB): first the parties whose holding of it
  changed, the largest change of it first (each of a party's items netted, the sizes summed: a
  token's amount, a count of items), then the largest CKB changes. The entity: a token's feed,
  the token; an item's feed, the item; a collection's feed, the items of it the row touched
  (its `collectionContext.items`). Every other feed and list ranks by the CKB change alone. A
  page reads a count from `participantCount`, the fee from `feePayer` and the items from
  `items`, never from `participants`. The transaction's own activity draws every party.
- An address's row draws the address alone (its own changes are the row's fields) and sends no
  other party in full: it reads no other party's lock.

**The scripts an activity names** (both shapes; the feeds fold consecutive rows by what was done
and these codes, never their args)

- `recognizedTypes: [{ typeCodeHash, typeHashType, scriptName, scriptNameBy }]` — every type
  script code the indexer recognises that ran in the transaction (sUDT, xUDT, the Nervos DAO,
  Spore, Cluster, m-NFT, `.bit`, `.bit Cell`, did:ckb, `.cell`), on an input or an output cell,
  each code (code hash and hash type) once, in code-hash order; `scriptName` is the name of the
  code the pair runs and `scriptNameBy` its hash type where the pair is not the registry's
  reference for that code (below: the same rule as every name). Read from the row
  (`recognized_type_codes`, which the indexer writes from the transaction's own cells, C7), on a
  committed row and a pool row alike; nothing is read per item. It holds the codes of the items
  that changed hands and also those of recognised scripts that ran and moved nothing (a wallet
  merging its own token cells). It replaced `itemTypes` (the items' codes, resolved per
  request from token rows, recorded cells and creating transactions) and `itemTypesUnread` (why a
  row's items could not be placed), which are gone with that resolver.
- `typeCalls` — the type scripts the indexer does not recognise, with their args. With
  `recognizedTypes` they are every type script code that ran.
- `lockCalls` — the non-standard locks attached to the transaction's OUTPUTS, with their args;
  each lock's name is `lockScriptName`, with `lockScriptNameBy` (as on a party; it was
  `scriptName` and `scriptNameBy`).
  An output's lock does not run: these are not the locks the transaction called. The locks that
  ran, its inputs', are the parties that sent (`sent`, below).

**Participants**

A participant is any party the transaction affects, not only a holder of one of its cells. A
drawn party (`GlobalActivityResponse.participants`) is described this way, beside its
`ckbDelta`, `usedDelta`, `itemDeltas` (each with its `movement`, as on an address's row) and
`tags`:

```json
{
  "address": "ckb1q...",
  "lockHash": "0x...",
  "lockHashPrefix": null,
  "roles": [],
  "sent": true
}
```

- A party that held a cell carries `address` + `lockHash`, and `lockHashPrefix` is `null`.
  `address` is `null` only when no lock script is known for `lockHash` (a tx-pool row resolves
  the lock from the pool transaction's own cells first) — never a hex string posing as an
  address. A stored lock script that cannot be encoded is a `500` naming the lock hash.
- A party a protocol NAMED by the first 20 bytes of its lock hash always carries
  `lockHashPrefix`. `address` and `lockHash` are filled in when exactly one known lock script
  starts with that prefix, and are `null` when none does — an unresolved party is reported as its
  prefix, never as a fabricated address. Two matching lock scripts is a `500`, not a guess.
- A party a protocol NAMED by its whole lock hash (a `.cell` name of data layout 4, lane
  "protocol drift", V) carries that `lockHash` and its lock's exact `address` (no prefix resolve;
  `null` only when no lock script is known for it), and `lockHashPrefix` is `null`. A holder named
  by 20 bytes and by its whole hash in one transaction is one party (the indexer merges them). The
  action's metadata (`dotcell` `from`, `to`, `manager`, `seller`, `buyer`, `managerFrom`,
  `managerTo`) names a layout 3 party by `0x` and 40 hex digits, a layout 4 party by 64.
- `roles` lists what the protocol said the party did (`owner_from`, `owner_to`, `manager_to`);
  empty for a plain cell participant.
- A named party that held no cell has `ckbDelta` and `usedDelta` of exactly `"0"` — that zero is
  what happened, not a missing value — and its `addr_txs` row reports `txType: "named"`.
- `sent` is `true` exactly when the party's lock is the lock of at least one input of the
  transaction (one of its cells was consumed): the indexer's per-participant input flag
  (`TAG_INPUT`, bit 8 of `tags`), set as the activity is built, the same on live sync and bulk
  build; an input of zero capacity counts. A cellbase has no sender; a party a protocol only named
  never sent. Every party a global activity draws states it, and an address activity states it of
  its own participant; every party's tags in `partyIds` carry the same bit (`& 256`), so the folded
  feed row counts its "senders" from the id pairs, drawn or not.
- `ActivityResponse.roles` are this participant's own roles and `ActivityResponse.sent` whether
  this participant sent; the other parties are in its `partyIds` alone (see **The parties a row
  draws**).

**Item deltas**

Each item a transaction moves is one `ItemDeltaResponse`, tagged by `kind`:

```json
[
  { "kind": "token", "typeScriptHash": "0x...", "delta": "-1000", "symbol": "...", "decimals": 8 },
  { "kind": "object", "objectId": "0x...", "delta": 1 },
  {
    "kind": "identity",
    "identityId": "0x...",
    "delta": 1,
    "standard": "dotcell",
    "name": "alice.cell"
  }
]
```

- `name` on an identity delta (polish lane O: an identity's change in a row named it by its id
  alone) is the name its page is titled by: a `.bit` account's, a `.bit Cell`'s and a `.cell`
  name's as its identity row (`identity_data`) holds it, one point read per identity per response,
  in the request's pinned view; a did:ckb identity's DID, from its id (`did:ckb:` and the base32 of
  its first 20 bytes). `null` only where no name is held: a `.bit` account whose cells' witnesses
  stated none (its page is titled by its id), or a pool row's `.bit` account or `.bit Cell` the
  store does not hold yet. A pool row's `.cell` name the store does not hold yet (a pending
  registration) carries the name its transaction's own `dotcell` action states (`metadata.name`
  beside `metadata.id`; READ-O O6). A committed row's identity with no identity row, and a pool
  row's `.cell` delta no action of its transaction names, are a `500` naming the identity (and
  the transaction).

- `standard` is required on every identity delta and is the standard's wire value:
  `dotbit | bit_cell | did_ckb | dotcell`. It is what the indexer recorded when it emitted the
  delta (`ItemKind::Identity(standard)`), not a store lookup, so a pending registration of a name
  the store does not hold yet carries it too. `.cell`, `.bit` and short did:ckb ids are all 20
  bytes, so the id alone cannot say which item page it belongs to.

- `tokenIndex` on an object delta of an m-NFT token (`role: "mnft_token"`) is its index in its
  class, as the indexer read it from the token's type args (the m-NFT row's `token_index`, read
  with the row the delta's `collection` comes from: no further read). Its own page, its class's
  item list and its class's feed name it `<class name> #<index>` (polish lane S: the class's feed
  named it by its id). Absent on every other object delta.

---

### assets (crates/api/src/routes/assets.rs)

| Method | Path                                                             | Handler                                | Purpose                                                                               |
| ------ | ---------------------------------------------------------------- | -------------------------------------- | ------------------------------------------------------------------------------------- |
| GET    | `/api/v1/assets`                                                 | `list_assets`                          | List all assets (tokens + objects + identities), cache-backed with search/sort/cursor |
| GET    | `/api/v1/assets/summary`                                         | `asset_summary::get`                   | Exact catalog counts and composition in one pinned canonical view                     |
| GET    | `/api/v1/assets/objects/items/{object_id}`                       | `get_object_item_detail`               | Get mNFT token item detail (class, issuer, lifecycle, composition)                    |
| GET    | `/api/v1/assets/objects/items/{object_id}/activities`            | `list_mnft_item_activities`            | List per-item mNFT activities (cursor-paginated, optional `action`)                   |
| GET    | `/api/v1/assets/objects/{collection_id}`                         | `get_object_collection`                | Get object/Spore collection detail (counts, composition, owned capacity)              |
| GET    | `/api/v1/assets/objects/{collection_id}/items`                   | `list_object_collection_items`         | List items in an object collection (search/status/cursor)                             |
| GET    | `/api/v1/assets/objects/{collection_id}/holders`                 | `list_object_collection_holders`       | List ranked holders of an object collection (cursor)                                  |
| GET    | `/api/v1/assets/objects/{collection_id}/activities`              | `list_object_collection_activities`    | List collection-level activities (cursor, optional `action`)                          |
| GET    | `/api/v1/assets/objects/{collection_id}/charts/capacity-history` | `get_object_collection_capacity_chart` | Stacked-area capacity history chart (date range)                                      |

`/assets` answers from the in-memory snapshot the warmup rebuilds when the tip moves, not from the store view of the request, and says so: beside the page it returns `anchor: {blockNumber,blockHash} | null`, the block that snapshot was built at. A row's counts (`holdersCount`, `totalSupply`, `liveCount`, …) are that block's; an asset's own endpoints read the store and can already answer a block later, so a row is comparable with its detail only when the detail was read at `anchor`. `anchor` is `null` when the tip moved while the snapshot was built (its rows then span more than one block), when the token and object snapshots of an unfiltered page stand at different blocks, and on a store with no block.

`/assets/summary` returns `source: "canonical_asset_indexes"`, `anchor: {blockNumber,blockHash} | null`, `counts: {token,object,identity}`, `objectStandards: [{standard,collectionsCount,liveCount}]`, `objectComposition: [{tier,collectionsCount,liveCount}]`, `fullyOnchainObjectsCount`, and `pendingItemsCount`. Composition rows classify whole collections; their `liveCount` counts members of those collections, not individual-item tiers. `pendingItemsCount` independently counts every live pending Spore, including members of mixed collections and the existing Sole Spores sentinel collection. A fully pending collection has tier `decode_pending`; mixed collections retain their normal aggregate classification. The same owning catalog supplies warmup membership/classification and the summary; no page sampling is used.

The summary's request pins its canonical view. `/assets` remains a warmup snapshot, so separate list and summary requests do not claim a shared anchor. Summary reads token metadata, checks only enough canonical holder rows to establish positive membership for unlabelled tokens (a token is listed only once the chain holds it: label import writes no token row for a token the chain has not held, store layout 8, so a curated label alone lists nothing), scans collection aggregates and live Spore pending evidence; it does not run all token capacity/history/holder-sum scans. `composition_tier` additionally accepts `decode_pending`; filtering precedes pagination and `total` covers the entire matching snapshot.

Collection detail's `activitiesCount` counts canonical collection transactions, not individual item actions or transferred items. Spore detail and Inventory reuse the existing canonical-history counter (five-minute in-memory TTL); mNFT and identity collections use their owning persisted counters. Separate responses and the independently refreshed Inventory snapshot do not promise the same tip. A known Spore cluster with no indexed members, including the virtual Sole Spores collection, has a valid empty detail/items/holders/history/feed surface even before its first member is minted. A member index with a missing aggregate is an invariant error, not an empty collection; an unknown ID remains 404.

Every item row of a collection's items (`/assets/objects/{collection_id}/items`, `/assets/identities/{collection_id}/items`) and every identity item detail carries `createdBlockTimestamp`, the header timestamp of its `createdAtBlock` in ms as a decimal string (the form a cell version's `timestamp` takes; not a cell's `createdTimestamp`, which is RFC 3339), read in one batched header read for the page in the request's pinned view; a creating block with no header is a 500 naming the item and the block. A cluster (`/spore/clusters/{cluster_id}` and each served row of `/spore/clusters`) carries `createdBlockTimestamp` the same way, `null` exactly when its `createdAtBlock` is.

An identity item's live cell, as its detail and its collection's item row state it (`txHash`, `outputIndex`, for a row that reads live), is of the id's live cells the one created last (block, then transaction, then output; round 2 after the gate, N1, the rule the m-NFT token's detail already follows): a did:ckb item, a `.bit Cell` and a `.bit` account can have two live cells and keep one row, its last event's, whose `ownerLockHash` is that cell's holder; a row not live states no cell, whatever cell of the id still lives; a `.cell` name has one live cell an id, and a second is a 500 naming both.

Every version `…/cell-versions` serves (spore objects, object items, identity items) carries `createdBy`: what the transaction that created it was for the item, as the indexer recorded it, read in the request's pinned view. It is the item feed's `itemContext` for that transaction without its cells (`itemId`, `action`, `protocolActions`, `ringRelink`, `actedOn`, `versionDiff`), from the one join the feed uses (`asset_history::item_tx_context`), and `neighbourActions`: on a `.bit` version a neighbour's transaction made, that transaction's distinct `.bit` actions in order, `[]` on every other version (the names the feed reads from the transaction's activity). A version no recorded lifecycle transaction created is a 500 naming the item and the version. The versions of an id that can have two live cells, an m-NFT token's and (since the protocol drift round's lane S) a did:ckb item's, a `.bit Cell`'s and a `.bit` account's, may hold two live versions, and the item's row is held to them as the token's always was (a live row's owner holds one of them; a row not live, or frozen, may stand beside one); every other item's versions hold at most one live version (a second is a 500 naming the item).

Where `action` comes from differs by standard (second fix round of the object lane, READ-M2 M2-1). For `.bit`, `.bit Cell` and did:ckb it is the action the indexer recorded on the created out point; for `.cell` the indexer records the name's own `dotcell` actions (`protocolActions`) and the route reads them. For a Spore and an m-NFT the store records no action: the route classifies the transaction from the item's cells in it, a cell created and none consumed `mint`, one consumed and one created `transfer`, one consumed only `burn`; it never says `update` for them. A classified `transfer` therefore says only that the cell was spent and made again: whether anyone received it is `versionDiff.ownerChanged` (the lock compared), and the page calls it a transfer only where that is `true`.

Two reads the versions route now makes (READ-M2 M2-7): each version's recorded action, so an identity out point with no action byte is a 500 naming the item and the transaction; and, for a did:ckb version whose data changed (`versionDiff.handleChanged`), both documents out of the local CKB store reader (the CKB node database the configuration names), so a version whose transactions that store does not hold, or an API running without the reader, is a 500 naming the store, where the route answered before the field was added. A version that no lifecycle transaction created is a 500 too; the versions and the lifecycle are read from the same out-point rows, so it guards the route's own invariant and no store the indexer writes reaches it.

A cluster's gallery (`/spore/clusters/{cluster_id}/gallery`) lists every Spore of the cluster that is live as the read last read it, a frozen one too (its row's `unread` mark): a row's `txHash`, `outputIndex`, `ownerAddress` and lock fields are those of the Spore's live cell, or, for a frozen Spore, of the last cell the read read, which the transaction its mark names spent (protocol drift round, lane U). Each row of a cluster's gallery carries `createdBlockTimestamp` too: its minting block's own header time in ms as a decimal string, from the header the route already reads for the row's `chainTime` (the running-maximum chain time the cluster's calendar files it under, kept beside it).

A DOB object's `number` (each gallery row, and `/spore/objects/{spore_id}/genetics`) is the `id` its content states beside its DNA, where the content is JSON and that `id` is a JSON integer of 64 bits (`u64` or `i64`), as an exact decimal string: the DOB protocols define no number, and the page titles the object "collection name #number" by it. An `id` that is a JSON string is no number: the genetics answer states it as it stands in `idText` (`null` otherwise; it was sent in `number`, so `"2730"` and `2730` read alike), and the page quotes it in the DNA heading, never after a "#". Any other `id` is neither: a float, an integer past 64 bits, `null`, a bool, an array, an object; so is a content that is not JSON or states no `id`, and every object that is not a DOB.

**Params**

- `ListParams` — `limit`, `type` (token|object|identity), `standard`, `cursor`, `search`, `sort_key`, `sort_direction`, `composition_tier`.
  `sort_key` is one of `name`, `type`, `supply`, `transfers_24h`, `holders`, `transfers`, `used`,
  `capacity` (the default), `onchain_ratio`, `h_multiplier`; `sort_direction` is `asc` or `desc`
  (the default). Any other word is a 400.
- `ObjectItemsParams` — `limit`, `cursor`, `search`, `status`
- `MnftItemActivitiesParams` — `limit`, `cursor`, `action`
- `CollectionHoldersParams` — `limit`, `cursor`
- `CollectionActivitiesParams` — `limit`, `cursor`, `action`
- `ChartRangeParams` — `from`, `to`
- `Path<String>` for `object_id`, `collection_id`. `collection_id` is a hex id or, for an
  identity collection, one of the identity aliases listed under identities below — so the
  `.cell` collection page's chart is `/assets/objects/dotcell/charts/capacity-history`

**Responses**

- `CursorPaginatedResponse<AssetResponse>` — id, type, standard, name, holders/transfers counts, owned capacity
- `MnftItemDetailResponse` — nft_id, class, issuer, lifecycle, composition
- `CursorPaginatedResponse<MnftItemActivityResponse>` — per-item activity entries
- `NftCollectionDetailResponse` — counts, composition, class/issuer summary
- `CursorPaginatedResponse<CollectionItemResponse>` — items
- `CollectionHoldersPage<CollectionHolderResponse>` — holders with item counts, a cursor page with
  `firstRank` and `liveItems` (the live items the whole ranking holds: a holder's share is of it);
  each holder with its `address`, `null` only when the lock is not known (its script is not
  indexed, or a `.cell` prefix resolves to no known lock): every known lock has an address,
  whatever the length of its args (RFC 0021 sets no length limit). The same for token and cluster
  holders, an item's owner, a token's supply events, issuer and transfers, DAO depositors, `.cell`
  parties and activity participants (and `null` where the row names no lock: an item with no
  owner lock hash, a transfer with no `fromLockHash`). Each holder with its lock's
  `lockKind`, `lockKindBy` and `lockHashType`: the lock is named by the code its pair (code hash,
  hash type) runs, never by its code hash alone (lane rd/api-lock-names; the same on identity,
  token and cluster holders, an item's owner lock, a token's supply events and issuer). The one
  naming rule (`utils::ScriptNamer`): a pseudo deployment (Zero Lock, Type ID: no code cell) is
  named by the registry's label of its own pair; every other pair is named by the family of the
  code it runs (by `type`: the binary its Type ID is bound to, or the binaries its live code cells
  hold when they are all one family's, an `ambiguous` generic reference named by that family and
  sent to its page; by `data*`: the binary whose data hash it is). A pair that runs none is named
  only as a retired registered Type ID reference (by the family of its observed lineage) or a
  retired Type ID reference the registry declares (by its declaring family, from its declared
  block on; registry 14); a retired unregistered Type ID reference, and any other pair that runs
  none, has no name. Where the named pair
  is not the registry's reference for that code (another data hash type; a Type ID where the
  registry registers the data hash, or the reverse), `lockKindBy` is the pair's hash type, which a
  page writes beside the name ("xUDT · by data2"); `null` otherwise. A name is not a role: a
  pair named by its binary may run no protocol (re-sync round E: where a contract does not
  validate a cell under its binary by a data hash type, as for the `.bit Cell`, `.bit`
  AccountCell, RGB++ lock and BTC time lock binaries, or where a lock names the other network's
  Type ID), and a cell under it is named so with no protocol slug (`protocolScript`), no
  `display` and no action. Every route that names a
  script carries the same pair of fields: `lockKind`/`lockKindBy` (holders, owners, issuer, supply
  events, gallery rows, activity participants), `scriptName`/`scriptNameBy` (activity type calls
  and `recognizedTypes`), `lockScriptName`/`lockScriptNameBy` and `typeScriptName`/`typeScriptNameBy`
  (cells, Fiber parties, identity and `.cell` parties, activity lock calls), `lockName`/`lockNameBy` and `typeName`/`typeNameBy` (cell versions),
  `name`/`nameBy` (the lookup, an address's `lockScriptInfo`, a code cell's `codeCellOf`, the
  daily `scriptCounts`); a resolved dependency's `scriptNames` writes "Name · by data1" itself
- `CursorPaginatedResponse<CollectionActivityResponse>` — collection activities
- `StackedAreaChartResponse` — `data` + `series` (defined in `statistics.rs`). Each day's `values` carry `occupiedCapacity`, `freeCapacity` and `capacity`, the whole its cells hold, all three stated by the route (`held_point` in `asset_calendar.rs`, the free part by the one helper `utils::assets::free_part`, which refuses an occupied part under zero or above the whole, the day failing with its date and its operands), so a page sums nothing; the series are `occupiedCapacity` ("Occupied") and `freeCapacity` ("Free"), from one helper (`held_series`). They were `used` and `unused` (part B, the third read's S4: one name for a held point's parts on every route, as the token history and the cell versions name them).

---

### identities (crates/api/src/routes/identities.rs)

| Method | Path                                                                | Handler                               | Purpose                                                                                  |
| ------ | ------------------------------------------------------------------- | ------------------------------------- | ---------------------------------------------------------------------------------------- |
| GET    | `/api/v1/assets/identities/dotbit/items/{identity_id}`              | `get_dotbit_item_detail`              | Get .bit AccountCell item detail                                                         |
| GET    | `/api/v1/assets/identities/dotbit/items/{identity_id}/activities`   | `list_dotbit_item_activities`         | List .bit AccountCell activities                                                         |
| GET    | `/api/v1/assets/identities/did/items/{identity_id}`                 | `get_did_ckb_item_detail`             | Get did:ckb item detail                                                                  |
| GET    | `/api/v1/assets/identities/did/items/{identity_id}/activities`      | `list_did_ckb_item_activities`        | List did:ckb item activities                                                             |
| GET    | `/api/v1/assets/identities/bit-cell/items/{identity_id}`            | `get_bit_cell_item_detail`            | Get independent .bit Cell identity detail                                                |
| GET    | `/api/v1/assets/identities/bit-cell/items/{identity_id}/activities` | `list_bit_cell_item_activities`       | List .bit Cell identity activities                                                       |
| GET    | `/api/v1/assets/identities/dotcell/ring`                            | `get_dotcell_ring`                    | Get the `.cell` uniqueness ring root (namespace, root outpoint, first id, live count)    |
| GET    | `/api/v1/assets/identities/dotcell/items/{id_or_name}`              | `get_dotcell_item_detail`             | Get a `.cell` name by 20-byte id, `alice` or `alice.cell`                                |
| GET    | `/api/v1/assets/identities/dotcell/items/{id_or_name}/activities`   | `list_dotcell_item_activities`        | List a `.cell` name's activities                                                         |
| GET    | `/api/v1/assets/identities/dotcell/items/{id_or_name}/children`     | `list_dotcell_item_children`          | List a `.cell` name's live sub-names after the detail's first page (cursor-paginated)    |
| GET    | `/api/v1/assets/identities/{collection_id}`                         | `get_identity_collection`             | Get .bit AccountCell, .bit Cell, did:ckb or `.cell` collection aggregate (aliases below) |
| GET    | `/api/v1/assets/identities/{collection_id}/holders`                 | `list_identity_collection_holders`    | List ranked holders of an identity collection                                            |
| GET    | `/api/v1/assets/identities/{collection_id}/activities`              | `list_identity_collection_activities` | List identity collection activities (cursor, optional `action`)                          |
| GET    | `/api/v1/assets/identities/{collection_id}/items`                   | `list_identity_collection_items`      | List identity items in a collection (search/status/cursor)                               |

**Params**

- `Path<String>` for `identity_id` / `collection_id`. A `collection_id` is a hex sentinel id or
  one of the aliases in the store's one identity table (`ckbadger_store::types::identity_aliases`,
  case-insensitive): `dotbit` / `.bit`, `bit_cell` / `bit-cell` / `.bit-cell`, `did:ckb` /
  `did_ckb`, `dotcell` / `.cell`. There is no bare `cell` alias.
- `id_or_name` for a `.cell` name: the 20-byte id (`0x` + 40 hex) or the label, case-insensitive,
  with or without `.cell` (`alice`, `ALICE.cell`)
- `DotCellChildrenParams` — `limit` (default 50, max 200), `cursor` (the last child's 20-byte
  name id, as returned in `nextCursor` / `childrenNextCursor`)
- `IdentityCollectionHoldersParams` — `limit`, `cursor`
- `MnftItemActivitiesParams` (re-used from assets.rs) — `limit`, `cursor`, `action`
- `CollectionActivitiesParams` (from assets.rs) — `limit`, `cursor`, `action` (`mint`,
  `transfer`, `burn`, `recycle`, `renew` or `update`): the rows whose stored actions hold that
  action, by its stored name. `burn` lists the rows holding a Burn and `recycle` those holding a
  Recycle, while the collection's calendar (its daily counts) counts both as burned: a `.bit`
  or `.cell` collection's burns are its `recycle` rows, a did:ckb or `.bit Cell` collection's
  its `burn` rows
- `ObjectItemsParams` (from assets.rs) — `limit`, `cursor`, `search`, `status`

**Responses**

- `IdentityCollectionDetailResponse` — collection_id, standard, name, counts, owned capacity/knowledge
- `CollectionHoldersPage<CollectionHolderResponse>` (from assets.rs) — a cursor page with `firstRank`
  and `liveItems`
- `CollectionActivityResponse` (from assets.rs) — `actions` are the row's stored actions
  (`mint` / `transfer` / `burn` / `recycle` / `renew` / `update`), the actions of the items its
  transaction touched, in every identity collection (store layout 14). A `.bit`, did:ckb or
  `.bit Cell` row's: for each item cell its transaction created, the action recorded on its out
  point (`mint`: no previous cell; `transfer`: the lock hash changed; `renew`: the expiry later;
  else `update`), and for each item consumed and not created again `recycle` (`.bit`) or `burn`
  (did:ckb, `.bit Cell`); a `.cell` row's: what the transaction did to every name it touched (a
  name's own `dotcell` actions' coarse action, by the precedence `mint` > `recycle` > `burn` >
  `transfer` > `renew` > `update`: `register`, `register_subname` and `takeover` are `mint`,
  `transfer` and `buy` `transfer`, `renew` `renew`, `recycle` `recycle`, `list`, `cancel_sale`,
  `edit_records`, `edit_manager`, `touch`, `unread` (a transaction made the name's cell one the
  read refuses) and `expiry_decrease` (the expiry went down while the owner stayed) `update`; or
  `update` for a ring neighbour the
  transaction rewrote, named by a registration or recycle or recorded as an unattributed
  `ring_relink`, which is a row of its own when it is the transaction's only `dotcell` action);
  each once, in the order `mint`, `transfer`, `burn`, `recycle`, `renew`, `update` (the enum's).
  A `.bit` transaction's DAS action name decides neither the row nor its actions. Mapped
  through the one collection vocabulary (`AssetAction::collection_change`: `recycle` is burned,
  `renew` updated) they are the changes the same transaction's `collectionContext` counts on
  `…/activity-feed`, and what the collection's daily counts count
- `collectionContext` (on each row of a collection's `…/activity-feed` and `…/transactions`) —
  what the row's transaction did to the items of THIS collection: `minted`, `transferred`,
  `remadeSameLock`, `burned` and `updated` (each a count of items, each item once), `items` (each
  item and its `change`, one of those five names) and `action`, the one non-zero kind (`mint`,
  `transfer`, `remake`, `burn`, `update`) or `mixed`. For a Spore cluster and an m-NFT class, whose
  item actions the store does not record and the route classifies (a cell consumed and created
  again is a transfer), a transfer some holder gained (an item delta's arrival) is `transferred`,
  and one no holder gained and no holder lost, a cell remade under its holder's lock (the indexer
  writes no delta for an id on both sides of one lock), is `remadeSameLock`; for an m-NFT id of
  several cells the deltas are by presence, so a token remade into several cells under its lock is
  `remadeSameLock`, one handed on to a holder it was not with, or one a holder lost while another
  spent and re-created its own cell of it (a departure, no arrival), `transferred`; one split
  between its holder and another (the holder on both sides, the other arriving, no departure)
  reads as `minted`, a wrong word: the route reads the holders' deltas alone for it, and the row's
  stored actions, which hold a transfer, are not read for the meaning; the indexer's record of
  these standards' actions settles it. An identity collection's
  `remadeSameLock` is always 0 (its transfer is the recorded action). The collection's daily
  counts (its head's and its weekly chart's transfers) count the classification, a remade cell
  included, until the indexer records these standards' actions
- `CollectionItemResponse` (from assets.rs) — used for item detail and item list
- `CursorPaginatedResponse<MnftItemActivityResponse>` — per-item activities
- `DotCellRingResponse` — `namespaceArgs`, `rootOutPoint`, `firstId`, `liveCount`; `404` on a
  network with no `.cell` ring root indexed
- `DotCellItemResponse` — the name, its owner/manager/sale/records, `parent`, and the **first
  page** of its live sub-names: `children` (at most 50), `childrenHasMore`, `childrenNextCursor`.
  `sale` is set when the owner prefix is a Sale Lock instance's (the indexer's rule: a lock with
  the Sale Lock's code whose args are `seller32 ‖ price`), null otherwise; a lock with that code
  and args that are no sale is not a listing, and `owner` is that lock as it is.
  `layoutVersion` is the name's data layout (3 or 4) and `firstByte` the name cell's first byte as
  the chain has it (`0x03`, `0x04`, `0x83`, `0x84`): its low seven bits are the layout, its high
  bit is kept as the chain has it, what it means not known (lane "protocol drift", V; additive:
  every other field answers a layout 3 name as before)
- `PartyRef` (a `.cell` name's owner, manager and sale seller) — `hashPrefix`, `lockHash`,
  `address`, and `lockScriptName`, the registry's name for the party's lock code hash, the one
  name every route gives a lock's registry name (it was `scriptName`, the word a type call and a
  code cell keep). A party is answered at the width the name's data stores it: under data layout
  3 the first 20 bytes of its lock hash (`hashPrefix`), with `lockHash` and `address` the one
  known lock they begin (`null` when none is); under layout 4 the whole lock hash (`lockHash`),
  `address` its lock's exact address (`null` only when no lock script is known for it) and
  `hashPrefix` its first 20 bytes, the owner index's key under both layouts. The same holds for
  the names list's `ownerLockHash` / `ownerAddress` / `ownerHashPrefix`. A holder row of
  `…/holders` is keyed by the 20 bytes under both layouts and resolves them to the one known
  lock they begin
- `…/protocol` of a `.cell` name: each version's `fields` are the parser's table of that
  version's layout (`DotCellLayout::table`): `firstByte` [0,1) (it was `layoutVersion` while the
  read knew layout 3 alone), `recordsHash`, `nextId`, `expiredAt`, `owner` and `manager`
  ([58,78) and [78,98) under layout 3, [58,90) and [90,122) under layout 4), `label`; `decoded`
  carries `layoutVersion`, `firstByte` and `owner` / `manager` as `PartyRef`s; `recordEdits`'
  `last.editor` is the manager of the version the newest edit consumed, at that version's width,
  and `editorRun` counts a layout 3 manager and the layout 4 manager its 20 bytes begin as one
  party
- `CursorPaginatedResponse<DotCellNameRef>` — `…/children`: `identityId`, `label`, `name`

**`.cell` sub-names**

The parent→child index lists every sub-name ever registered under a parent, recycled ones
included; liveness is decided on read, so `children` and `…/children` serve live sub-names only,
in id order. The detail carries the first 50; `…/children?cursor=<childrenNextCursor>` pages
through the rest with the same `nextCursor` contract as every list. A child row that is missing
is a `500` naming the parent and the child.

**One id, two standards**

Each route reads the item of its own standard: `identity_data` is keyed by the standard and the
id (re-sync round D), and the four standards' ids are not one id space (the `.cell` sub-name
`alice` under `bit` has the label `alice.bit` and so the id of the `.bit` account `alice.bit`).
Both items are served, each by its own routes, its cells' `display` and its collection's list; an
id that only another standard holds is a `404` "… not found" under this one (item, activities,
children, `cell-versions`, `protocol`). A `.bit` item's `name` is what the AccountCellData entity
its latest cell commits to stated (the entity whose bytes hash to the cell's first 32 bytes,
wherever its transaction's DAS witnesses carry it), else what an earlier cell's stated, `null`
while none has named the account (never its id in hex); `registeredAt` and `status` likewise, and
absent while none has stated them. Its `protocol` evidence decodes the same entity.

---

### blocks (crates/api/src/routes/blocks.rs)

| Method | Path                                 | Handler                   | Purpose                                                              |
| ------ | ------------------------------------ | ------------------------- | -------------------------------------------------------------------- |
| GET    | `/api/v1/blocks`                     | `list_blocks`             | List blocks (cursor-paginated, DESC)                                 |
| GET    | `/api/v1/blocks/{id}`                | `get_block`               | Get block by number or 0x-prefixed hash (with miner/reward/hardfork) |
| GET    | `/api/v1/blocks/{id}/fee-stats`      | `get_block_fee_stats`     | Per-block fee-rate stats (avg/min/max) and cycles                    |
| GET    | `/api/v1/blocks/{id}/proposals`      | `get_block_proposals`     | List block proposals with linkage to committed transactions          |
| GET    | `/api/v1/blocks/{id}/proposal-fees`  | `get_block_proposal_fees` | The fees the block's proposal reward is paid from                    |
| GET    | `/api/v1/blocks/{id}/uncles/{index}` | `get_block_uncle`         | Full header of the uncle at `index` in canonical block `{id}`        |

**Params**

- `ListParams` — `limit`, `cursor` (i64 block-number cursor)
- `Path(id): Path<String>` — block number string or hex hash
- `Path((id, index))` — the including canonical block (as above) and the uncle's position in its
  uncle list

**Responses**

- `CursorPaginatedResponse<BlockResponse>` — block metadata + miner/hardfork activation
- `BlockResponse` — single block. `size` is the whole serialized block (`block.data()`), which
  `overheadSize` and `userTransactionsSize` split; `sizeWithoutUncleProposals` is the size consensus
  limits (`maxBlockBytes`): ckb's `serialized_size_without_uncle_proposals`, the bytes
  `BlockBytesVerifier` compares, the block less every uncle's proposal ids (10 bytes each), equal to
  `size` when its uncles propose nothing. A share of the byte limit is a share of it. Genesis is not
  limited by size (`GenesisVerifier`). Every list row carries both, as the detail does.
- `BlockFeeStatsResponse` — total_size, total_cycles, fee-rate stats, `cycles_pending`
- `UncleDetailResponse` — the uncle's header as the including block embeds it (`number`, `hash`,
  `parentHash`, `timestamp`, `timestampMs`, `epoch`/`epochNumber`/`epochIndex`/`epochLength`,
  `compactTarget`, `difficulty`, `nonce`, `version`, `transactionsRoot`, `proposalsHash`,
  `extraHash`, `dao: {raw, c, ar, s, u, arIsRate}`, `proposalIds`) plus
  `includedBy: {number, hash, index}` and `canonicalAtHeight: {number, hash}` (the canonical
  block that won the uncle's height).
  Consensus checks neither an uncle's version, nor its timestamp, nor its DAO field, nor its
  epoch's index and length (only its epoch number), so each is stated as the header has them:
  `dao`'s four words as held, `arIsRate` false for an AR of 0 (no accumulated rate); `epoch`
  (`index/length`) `null` when the fraction is no position (index not below length, or length 0),
  with `epochIndex` and `epochLength` as held; `version` is its u32; `timestampMs` is the exact
  value (milliseconds, a decimal string) and `timestamp` is its RFC 3339 date, with a four-digit
  year (0000 to 9999), `null`
  when the value is no such date (one millisecond past 9999-12-31T23:59:59.999Z is none); a block
  detail's `uncles[]` carry the same two time fields. `msAfterSibling` is `null` when
  `sameParentAs` is, or when the uncle's time is no date. Uncles are not canonical blocks, so
  `/blocks/{uncle hash}` stays 404; an unknown index or a non-canonical including block is 404
- `BlockProposalsResponse` — breaking since lane Q (polish batch 4, 2026-11-28): the route
  answered a bare array of `{proposalIndex, proposalId, uncle, committedTxHash,
  committedBlockNumber}`; it answers an object, and `committedTxHash` / `committedBlockNumber` are
  gone (one id may name several transactions: `commitments`). Likewise the proposals graph's node
  `data.txHash`, `data.commitBlock` and `data.distance` gave way to `data.commitments`, and
  `/pipeline`'s proposal `committedBlock` to `commitments`. The answer is
  `{number, window: {from, to, closed}, proposals}`: the window is the
  block's commitment window (`number + closest ..= number + farthest`), `closed` once the store holds
  its last block, read in the same view as the rows, so a row with no commitment is "not committed"
  or "not committed yet" from this one answer. `proposals` is the block's whole proposal zone (its
  own, then its uncles'), each `BlockProposal`: `proposalIndex`,
  `proposalId`, `uncle` (`{number, hash}` of the uncle that carried it, `null` for its own), and
  `commitments`: every canonical transaction the short id names, in chain order (RFC 0020: "when
  multiple transactions share the same txpids, all of them are considered proposed"), read from the
  store's canonical transactions by the id's prefix (a cellbase or a genesis transaction sharing the
  ten bytes is never proposed and is not one of them). Each is `{txHash, blockNumber, inWindow,
committedOn}`: `inWindow` whether a block inside this proposal's window (`number + closest ..=
number + farthest`, `+2..=+10` on mainnet) committed it, else it was committed before the window
  opened (on an earlier proposal, of which this one is a copy, as an uncle's often is) or after it
  closed (on a later one); `committedOn` (`{blockNumber, uncle}`) the proposal it was committed on —
  the earliest in the committing block's proposal range, the one CKB pays the proposal reward for —
  when that is another block's (always when `inWindow` is false), `null` when it is this one. An
  empty list: no indexed block has committed a transaction under the id (its window may still be
  open: the answer's `window.closed` says). Every route that says what a proposal committed reads this
  one resolver (`proposal_window::resolve_block_proposals`: `/proposal-fees`, `/graph/proposals`,
  `/pipeline`). A committed transaction with no proposal
  in its range, or an index row not under its id, is a `500` naming it.
- `ProposalFeesResponse` (`/blocks/{id}/proposal-fees`) — `{number, hash, commitWindow: {from, to},
complete, fees, transactionsCount, committedIn, transactions}`: the fees the block's proposal
  reward is paid from, from the same resolver. Per id of the block's zone it counts the one
  commitment CKB pays for (ckb `RewardCalculator::proposal_reward` walks the window from its last
  block back and takes the id out at the first transaction it meets, block order inside a block):
  the commitment inside the window in the latest block, the first by index there, when this
  block's proposal is the earliest in its range (`committedOn` `null`). Two transactions under one
  id, both committed in the window, count once. Block 1 is paid only for a commitment in
  `1 + farthest`: ckb's walk clamps each commit block's competing range to start at block 1, so
  block 1's own zone counts as an earlier proposer for every other commit block of its window. `complete` once the store holds the window's last
  block (the proposals answer's `window.closed`, one fact). Once the store holds the block that
  finalizes this block's reward (`number + farthest + 1`) and it is the block the node names as
  `finalized_at`, the sum of each counted fee's proposer share (`proposer_reward_ratio`, 4/10,
  rounded down per fee as ckb rounds) is checked against the node's `get_block_economic_state`
  `miner_reward.proposal`: a difference is a `500` naming both figures.

---

### transactions (crates/api/src/routes/transactions.rs)

| Method | Path                                           | Handler                      | Purpose                                                                 |
| ------ | ---------------------------------------------- | ---------------------------- | ----------------------------------------------------------------------- |
| GET    | `/api/v1/transactions`                         | `list_transactions`          | List transactions (latest first, or filtered by `block_number`)         |
| GET    | `/api/v1/transactions/{hash}`                  | `get_transaction`            | Get transaction summary by hash                                         |
| GET    | `/api/v1/transactions/{hash}/detail`           | `get_transaction_detail`     | Get full transaction (inputs/outputs/witnesses with scripts)            |
| GET    | `/api/v1/transactions/{hash}/cell-deps`        | `get_cell_deps`              | List the transaction's cell_deps (read from CKB RocksDB)                |
| GET    | `/api/v1/transactions/{hash}/cycles`           | `get_cycles_status`          | Get cycles calculation status (Done/Calculating/Queued/Failed/NotFound) |
| GET    | `/api/v1/transactions/{hash}/lifecycle`        | `get_transaction_lifecycle`  | Tx lifecycle (Pending\|Committed) + proposal block + commitment window  |
| POST   | `/api/v1/transactions/{hash}/calculate-cycles` | `trigger_cycles_calculation` | Enqueue and (briefly) wait for cycles calculation                       |

**Params**

- `ListParams` — `limit`, `block_number`, `cursor`, `activity_type`: one of `user`, `ckb`,
  `script`, `cellbase`, `dao`, `token`, `object`, `identity`, `protocol` (none or `all`: every
  transaction; any other value is `400`). Each kind but `user` and `cellbase` is one global activity
  bucket, the classification the daily `kindCounts` count, so a kind lists what its count counts;
  `user` is every committed transaction but the cellbase (the kinds together), newest first, read
  from the `activities` rows (which hold no cellbase) with their `tx_index` entries; the
  Transactions page opens on it. A filtered list states no `total`. `/transactions/pool` takes the
  same values; there `user` names every pool transaction (none is a cellbase), a partly read one
  too.
- `Path(hash): Path<String>` — tx hash (with or without `0x`)
- `DetailParams` — `activity` (`/transactions/{hash}/detail` only): `true` adds the
  transaction's activity, see below

**Responses**

- `CursorPaginatedResponse<TransactionResponse>` / `TransactionResponse` — hash, block_number, fee, cycles
- `TransactionDetailResponse` — full detail with `inputs`, `outputs`, witnesses, fee rate, confirmations.
  Every lock has an address: RFC 0021 sets no length limit, so a lock with any length of args
  encodes (an address of 1,000 characters and more is an address like any other). `outputs[].address`
  and `feePaidBy[].address` are always a string; `inputs[].address` is `null` only for the
  cellbase's null input, which spends no cell (and then `lock` and `capacity` are `null` too). A
  lock that is no CKB script (an unknown hash type, a code hash that is not 32 bytes) is a `500`
  naming the cell and its lock hash. The same for a pending transaction's inputs and outputs.
- `outputs[].isChange` (lanes E7, E7b) — change is plain CKB the transaction gives back to a
  spender that comes out of it with less CKB than it put in: `true` for an output with no type
  script whose lock is a lock of the transaction's inputs and whose outputs (typed ones too) hold
  less capacity than its inputs, which is exactly an output with no type script under a lock of
  `feePaidBy`. It claims nothing where a lock received CKB in the transaction: none
  of that lock's cells is marked, because the chain does not say which of its cells holds what it
  received.
- `inputs[].daoPhase` / `outputs[].daoPhase` (lane J6) — a Nervos DAO cell's phase as its own data
  states it by the DAO's rule (RFC 0023, `docs/DAO_CALCULATIONS.md`): `{"phase":"deposit"}` for 8
  zero bytes; `{"phase":"withdrawing","depositBlock":"<n>"}` for 8 other bytes, the block number
  of the deposit it withdraws (a withdrawal request's cell, phase 1);
  `{"phase":"unspendable","dataLength":<n>}` for data of any other length, whatever its bytes
  (lane X7): a Nervos DAO-typed cell that is neither a deposit nor a withdrawing cell. Absent from
  every cell whose type is not the Nervos DAO (its class is `cellType`, which stays `nervos-dao` in
  every phase), and from the cellbase's null input. One function answers it (`dao_phase`): from the
  cell's data where the route holds it (a committed transaction's outputs, a pool transaction's
  cells), by the indexer's one rule (`DaoParser::phase`, by the data's length alone, which the bulk
  build, the live DAO writer, the activity builder, the daily DAO deltas, the live-cell summary,
  verify, the cell page, the holdings route and the tx-pool mirror read). An `unspendable` cell
  is in no DAO lifecycle: it has no deposit or withdrawal record and no DAO action, and no total
  built from those records counts it (`/dao/statistics`, deposits, withdrawals, compensation,
  depositors); the two counts that go by the type script do (the Nervos DAO script family's
  `cellsCount` in `/scripts`, and the knowledge composition's `dao` row, its occupied bytes). It
  can never be spent, since the Nervos DAO script refuses a DAO input whose data is not 8 bytes
  (`dao.c` returns `-4`). The chain accepts one because the deployed DAO script marks the outputs
  it has checked with a 32-bit shift, so output `k` and output `k ± 32` share a mark and a DAO
  output 32 places from a deposit being withdrawn is passed over; the CKB node's own output-data
  rule (`DaoScriptSizeVerifier`, in the pool and in every block once rfc0044 is active: mainnet
  epoch 8,651, testnet 5,711) lets all-zero data of any length through. Executed on a CKB dev
  chain (`ckb 0.210.0`, lane X7): the node accepted and committed such cells of 0, 1, 7, 9 and
  16 zero bytes 32 places from a request, and refused the same cell 31 places from it (the script
  checked it) and non-zero data 32 places from it (the node's rule); a non-zero datum of another
  length is valid only in a block the script alone checked (before rfc0044), read, not executed.
  A count of every Nervos DAO-typed cell on mainnet found none outside the lifecycle, to block
  21,155,237. Such a cell can never be consumed, so a consumed cell's phase always comes from a
  record. For a
  committed transaction's consumed cell the phase comes from the indexer's own record of it
  (`dao_deposits` by a deposit's out point, `dao_by_withdraw_tx` by a request's, then its
  deposit's record for the block: two or three point reads of the domain store), which the
  indexer decided with the same rule and checked against the request's data; the cell page and the
  holdings route read the same records through the same resolver (`resolve_dao_cell_record`, a
  request back-checked against its deposit's recorded request). A bulk build writes these records
  when it finalizes (`FinalSnapshot`; `docs/prompts/BULK_SYNC.md` Class B) while it indexes the
  transactions batch by batch: while its session marker is set (`bulk_build_session_in_progress` in
  `sync_meta`, set when the build starts, cleared once it has finalized), the detail of a committed
  transaction that spends a Nervos DAO cell is a `503` `initializing` ("The indexer's bulk sync has
  not written its Nervos DAO records yet …"; the page retries behind its waiting-to-sync banner);
  a transaction that spends none is served as ever. After it, a consumed Nervos DAO cell with no
  record, or with both, is a `500` naming its out point. No Nervos DAO cell costs
  a read of its creating transaction from the node store (that read cost about 150 ms a cell: a
  62-input request took 13 s). The page pairs a withdrawing output with the deposit input at its
  index by it (the DAO's own pairing).
- `?activity=true` (the detail's one parameter) adds `activity`: exactly what
  `/transactions/{hash}/activity` answers for the hash (a cellbase's too), read in the same
  request's view, so a committed transaction and its activity never disagree; `null` exactly
  where that route answers `404`: no committed activity exists yet (a transaction in the pool, or
  committed and awaiting its index). Without the parameter there is no `activity` key and the
  answer is unchanged, so a reader that does not draw the activity pays nothing for it (building
  one costs about as much as the detail of an ordinary transaction). Its one value is `true`; any
  other value (`false` too) is a `400`. The transaction's page asks with it: one read for its head,
  and the poll that first sees a pool transaction committed brings its activity in the same answer.
- `Vec<CellDepResponse>` — out_point + dep_type. Fail-fast: `500` when the CKB RocksDB reader is
  unavailable (the endpoint's only data source), `400` for a pending/proposed mempool tx, `404`
  when the tx exists nowhere — never a silent `200 []` for those states
- `CyclesStatusResponse` (from `crate::cycles`) — status, cycles, error
- `TransactionLifecycleResponse` — phase, proposal_id, `proposed_in`/`committed_in`, commitment_distance, `commitment_window: CommitmentWindow`

**`/transactions/{hash}/detail` for a transaction the store has not indexed**

- A transaction the node holds in its pool (`status` `pending` / `proposed`) or has committed
  before this process's store indexed it (`status` `committed`, `poolStatus`
  `committed_awaiting_index`) is served provisionally from the node: `poolStatus` and
  `interpretation` are set, `timestamp` / `confirmations` / `index` are absent, and a committed one
  always carries `blockNumber` and `blockHash`.
- Each input resolves through one order: an output of a transaction the tx-pool mirror's snapshot
  holds, otherwise `outputs[index]` of the parent from the node's `get_transaction`. A spent input
  of a committed transaction resolves the same way as a chained pool spend.
- `fee` has one source: Σ inputs + Σ exact Nervos DAO compensation of any withdraw-request inputs
  − Σ outputs, over fully resolved inputs. The node's pool fee is not read.
- An input whose parent transaction the node does not know yet is a `503`
  `service_unavailable` naming the outpoints ("retry") — never a response with a partial fee or
  unresolved inputs.

---

### cells (crates/api/src/routes/cells.rs)

| Method | Path                                             | Handler                      | Purpose                                                                                                                                                                                                                                                                                                                          |
| ------ | ------------------------------------------------ | ---------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| GET    | `/api/v1/cells/live-summary`                     | `get_live_cell_summary`      | Exact O(1) live-cell class/data counts at a verifiable canonical tip                                                                                                                                                                                                                                                             |
| GET    | `/api/v1/cells/live`                             | `list_live_cells`            | List live cells with optional lock/type/type_code_hash filters (cursor)                                                                                                                                                                                                                                                          |
| GET    | `/api/v1/cells/by-script`                        | `list_cells_by_script`       | List cells matching a script reference (`code_hash`, `hash_type`, `script_kind=lock\|type\|both`)                                                                                                                                                                                                                                |
| GET    | `/api/v1/cells/{tx_hash}/{output_index}`         | `get_cell`                   | Get cell detail (live or consumed) including data/dep_group/code_cell_of/DAO info                                                                                                                                                                                                                                                |
| GET    | `/api/v1/addresses/top`                          | `get_top_addresses`          | Top addresses by balance (warmup cache)                                                                                                                                                                                                                                                                                          |
| GET    | `/api/v1/addresses/active`                       | `get_active_addresses`       | Most-active addresses in last N `days` (warmup cache)                                                                                                                                                                                                                                                                            |
| GET    | `/api/v1/addresses/{addr}`                       | `get_address`                | Address summary (balance, used_capacity, live_cells_count, lock_script info)                                                                                                                                                                                                                                                     |
| GET    | `/api/v1/addresses/{addr}/transactions`          | `get_address_transactions`   | List recent transactions for an address (cursor)                                                                                                                                                                                                                                                                                 |
| GET    | `/api/v1/addresses/prefix/{prefix}/transactions` | `get_prefix_transactions`    | List the transactions a protocol NAMED a 20-byte lock-hash prefix in without it holding a cell (cursor) — the `addr_txs_by_prefix` half of an address's history, read as itself                                                                                                                                                  |
| GET    | `/api/v1/addresses/{addr}/tokens`                | `get_address_tokens`         | List token balances for an address (cursor)                                                                                                                                                                                                                                                                                      |
| GET    | `/api/v1/addresses/{addr}/holdings`              | `address_holdings::holdings` | Exact current physical holdings and six-class live-cell capacity totals                                                                                                                                                                                                                                                          |
| GET    | `/api/v1/addresses/{addr}/cells`                 | `address_holdings::cells`    | Current physical cells, optionally filtered by class before cursor pagination                                                                                                                                                                                                                                                    |
| GET    | `/api/v1/addresses/{addr}/dotcell-names`         | `get_address_dotcell_names`  | List the `.cell` names this address owns (cursor): a seek of the owner index by its lock hash's first 20 bytes, keeping a layout 4 name only when its whole owner is that lock hash. Each row carries `unread`, the name's unread mark in the row form every list row carries (`{blockNumber, txIndex}`), `null` for a read name |

**Params**

- `ListCellsParams` — `limit`, `lock_script_hash`, `type_script_hash`, `type_code_hash`, `cursor`
- `ListCellsByScriptParams` — `limit`, `code_hash`, `hash_type`, `script_kind` (default `both`), `cursor`
- `TopAddressesParams` — `limit` (default 100)
- `Path(prefix)` for `/addresses/prefix/{prefix}/transactions` — 40 hex characters, optional `0x`
  (the first 20 bytes of a lock hash); `AddressTxParams` — `limit` (default 50, max 100), `cursor`
  (`block_num:tx_idx`, from `nextCursor`)

**`transactionsCount` / `total`**

`transactionsCount` on `/addresses/{addr}` and `total` on `/addresses/{addr}/transactions` are the
same number: the address's cell participations (`addr_balance.txs_count`) plus the transactions a
protocol named it in without it holding a cell (`addr_prefix_stats`). They are added in one store
helper (`address_tx_count`) that every consumer calls, so the count can never disagree with the
merged transaction list beneath it. Pool rows stay out of both and are reported in `pool`.

`/addresses/{addr}` memoizes its chain view (balance, counts, lock script) per tip block: the
memo's key carries the tip's number and hash, as read in the request's pinned view, so the detail
never answers a block behind the address's transaction and live-cell totals, and a reorg to
another block at the same height is a miss. (Until 2026-11-15 the key named only the address and
the entry lived 30 s, so after a new block the detail's `transactionsCount` and `liveCellsCount`
could trail `total` on `/transactions` and `/cells/live` by that block.)

**`/cells/live-summary` response and consistency**

```json
{
  "tip": { "block": 12345678, "hash": "0x..." },
  "liveCells": 8421937,
  "classes": {
    "dao": 182341,
    "typedNonDao": 2639044,
    "plain": 5600552
  },
  "dataBearing": 2810388
}
```

- `dao`, `typedNonDao`, and `plain` are mutually exclusive and their checked sum is
  `liveCells`. `dataBearing` is orthogonal and counts cells whose data is non-empty.
- `dao` counts the live cells in the Nervos DAO lifecycle: deposits and withdrawing cells (a
  Nervos DAO-typed cell of 8 bytes of data, `DaoPhase::Deposit` / `Withdrawing`), the count the
  indexer holds equal to its DAO lifecycle records before every live commit. `typedNonDao` counts
  every other live cell with a type script, a Nervos DAO-typed cell whose data is not 8 bytes
  included (`daoPhase` `unspendable`, lane X7: in no DAO lifecycle). The two keys name the DAO
  lifecycle, not the type script. `plain` counts the cells without a type script.
- The indexer updates the fixed-size record from birth/spend transitions. Normal sync publishes it
  in the same domain-store batch as the canonical block header and sync status; bulk sync publishes
  it only after canonical history is finalized, atomically with the final sync status. The request
  performs only a constant number of point reads; it never scans live cells.
- During initial bulk sync and while a reorg/deep-fork reconciliation has withdrawn the current
  record, the endpoint returns `503` with `error: "initializing"`. Corrupt/inconsistent records
  fail with `500`; no zero/default result is synthesized.
- Consumers such as cknerv should verify `tip.hash` against the local CKB node's
  `get_block_hash(tip.block)` before accepting the counts.

**`/cells/by-script` behavior**

- Rows are the live cells of exactly one script reference form `(code_hash, hash_type)`, read
  directly from that form's contiguous range in `cell_by_lock_code` / `cell_by_type_code`.
- `cursor` is opaque and form-scoped. For `script_kind=lock|type` it is the hex-encoded 75-byte
  cell-by-code index key of the last returned row; for `script_kind=both` it is phase-composite —
  `lock:<hex>` or `type:<hex>`. Replaying a cursor against a different `code_hash`/`hash_type` form,
  or a bare key in `both` mode, is a `400`.
- `script_kind=both` enumerates the deduplicated union across pages: the lock form is exhausted
  first, then type-form rows whose lock script is not already the same form. Each cell appears
  exactly once.
- `total` is the per-form reference counter for `script_kind=lock|type`. For `script_kind=both` it
  is **omitted**: the deduplicated union count is not available from the per-form counters, and
  `lock + type` would double-count cells matching on both sides.
- Each row carries `matchedScriptKind` (`lock` | `type`) — which index enumerated it, and the phase
  a client would use when building a `both` cursor from that row.
- `ActiveAddressesParams` — `limit` (default 100), `days` (default 7)
- `AddressTxParams` — `limit`, `cursor`
- `AddressTokensParams` — `limit`, `cursor`
- `Path<String>` (`addr`) and `Path<(String, i32)>` (`tx_hash`, `output_index`)

**Responses**

- `CursorPaginatedResponse<CellResponse>` — cell summary
- `CellDetailResponse` — full cell detail with `lock`/`type_script` (`ScriptResponse`), `data`, `data_analysis`, `dep_group_items`, `code_cell_of: Vec<CodeCellScript>`, `dao_info: Option<DaoInfo>`, `used_capacity_breakdown: OccupiedCapacityBreakdown`, and the cell's class as the transaction detail serves it:
  - `address: string` — always the owner's address: every lock has one, whatever the length of
    its args (RFC 0021 sets no length limit).
  - `unreadable` — set when the cell is under an item protocol's type script and the protocol's
    one read refused it (its `display` is then `null`: an ordinary cell): `protocolCode`,
    `protocol`, `reasonCode`, `detail`, `reason` (the words of the stored codes,
    `ckbadger_store::unread::reason_words`) and `infrastructure` (the DAS root AccountCell), from
    the read the route runs and held to the store's record of it (a disagreement is a 500 naming
    the cell); `null` otherwise. An address's cell rows (`/addresses/{addr}/cells`) answer the
    same. An item whose successor is such a cell is frozen at its last readable state: its
    answers carry `unread` (`blockNumber`, `txIndex`; on an item's detail also `txHash` and
    `cells`, that transaction's outputs the read refused with their reasons), its collection's
    detail `unreadCount`, and its feed reads that transaction as `unread`, never a burn or a
    recycle (protocol drift round, lane U). A transaction that creates a readable cell of the
    item while it is frozen reads as the indexer recorded it, by the indexer's way-back rule
    (`protocol_cell::reads_back_with_consumed_side`) over the cells the read refused that the
    transaction consumed (any under the created cell's type script, not only the freeze's): with
    the frozen state as its consumed side (a transfer of a Spore or an m-NFT token, given up by
    the frozen cell's holder) when it consumes such a cell and no readable cell of the item, else
    as its own cells show. A second freeze of a frozen item reads `unread` too, the item's mark
    staying the first freeze's. A pending transaction of the tx-pool mirror that reads a frozen
    item back reads the same way, from the item's row.
  - `typeCellType: string` — always present: the cell's class by its type script
    (`transaction_structure::cell_type`),
    `plain | sudt | xudt | xudt_compatible | <registry slug> | typed` — the
    same string the transaction detail serves as this cell's `cellType`, as an output and as an
    input (save the genesis Satoshi output, whose `cellType` there is the burn marker). `cellType`
    on this endpoint stays the genesis burn marker: `genesis_special_burn` on that output, absent
    on every other cell.
  - `display: TransactionCellDisplay | null` — the token / object / identity / collection / file
    display the transaction detail serves for this cell (`transaction_cells::from_parts`): a
    `collection` is a readable Spore cluster or m-NFT class cell (`standard` `spore` / `m-nft`,
    its id, and the name its own data gives). Whether a cell under an item protocol's type
    script (Spore, Spore cluster, m-NFT class / token, did:ckb, `.bit` AccountCell, `.bit Cell`,
    `.cell` name) is that protocol's item is the indexer's one read of the cell
    (`protocol_cell::read_classified_cell`, re-sync round C): `null` when its type script has
    none, and for a cell the read does not read as an item, an ordinary cell on this endpoint,
    on the transaction detail and among an address's cells (where its `class` is `script`),
    never an error: a cell under the did:ckb type script whose type args are no id (an id is 20
    to 32 bytes); a `.bit` AccountCell whose data names no account (the DAS root AccountCell); a
    `.cell` name whose records witness is missing or does not hash to its records hash, or that
    is under another network's namespace; any cell whose data the protocol does not read. Its
    `typeCellType` / `cellType` stays the slug of the script it is under. A CKBFS-typed cell
    whose data names no file has no display either. `dataAnalysis.deterministic` decodes such a
    cell by no protocol (the `.bit` AccountCell's byte map excepted, which says the cell names
    no account).
  - A `.cell` name cell the read reads: `dataAnalysis.deterministic.kind` is `dotcell_name`
    (`dotcell_ring_root` for the ring root), its segments the parser's table of the cell's layout
    (`DotCellLayout::table`, lane "protocol drift", V): `first_byte` [0,1), whose value says the
    byte, its layout and its high bit as they are (`0x84: layout 4, high bit 1`; it was
    `layout_version`, `3`), `records_hash`, `next_id`, `expired_at`, then under layout 3
    `owner_hash20` [58,78) and `manager_hash20` [78,98), under layout 4 `owner_lock_hash` [58,90)
    and `manager_lock_hash` [90,122), then `label`. A cell under the Cells Account type script
    whose first byte the read does not know is an ordinary cell with its `unreadable` answer.
  - A Nervos DAO cell: `dataAnalysis.deterministic.kind` is `dao_deposit_cell` (8 zero bytes),
    `dao_withdraw_request_cell` (8 bytes naming its deposit's block) or `dao_unspendable_cell`
    (any other length, lane X7: one `data` segment over its bytes, none when it holds none), the
    reading of the indexer's one rule (`DaoParser::phase`), the transaction detail's `daoPhase`.
    `daoInfo` (the cell's DAO lifecycle: status, blocks, compensation) is the cell's record, so it
    is absent from a `dao_unspendable_cell`, which is in no DAO lifecycle.
  - `codeCellOf: CodeCellScript[] | null` — the scripts that run this cell's code: `null` unless
    its data is code (`keys::is_code_cell`, the ELF magic). Otherwise the pairs that resolve to
    THIS cell: its type script hash by `type` (a Type ID deployment), and its data hash by `data`,
    `data1` and `data2`, each listed where the chain has used it or the registry registers it (in
    that order). Each carries `name` (the one naming rule; "Unknown" where it names none),
    `nameBy` (the pair's hash type where it is not the registry's reference for this code),
    `codeHash`, `hashType`, `deploymentTypeHash` (omitted for a cell with no type script) and
    `deploymentDataHash`.
  - `codeCell.typeIdVersions[]` — the Type ID lineage of the code cell's binary: each code cell of
    each Type ID the binary was deployed under, with its version, block and `registered`, whether
    the registry lists that version for the Type ID's family (a registered Type ID's family is its
    registration's, an unregistered one's the version's own; listed AND a version of that family:
    `utils::is_registered_for_reference`, the one decision since the protocol drift round's lane
    X; `false` for a binary the chain delivered under the Type ID that the registry does not list,
    and for another family's binary), and `otherFamily`: `{familyId, familyName}`, the binary's
    family by the family rule (the registry's, or the first registered Type ID's to deploy it),
    where the Type ID is a registered one of another family than the binary's (lane X's rule,
    `utils::other_family`), `null` otherwise (`familyName` is never null as built). It says whose
    the binary is; it does not say whether the registry lists that binary. So USDI Asset's testnet code cell (its Type ID ran the
    xUDT binary `0x50bd8d66…1b95` from block 15,069,956, then its own) has, for the xUDT binary,
    `"registered":false,"otherFamily":{"familyId":"xudt","familyName":"xUDT"}`, and for its own
    binary `"registered":true,"otherFamily":null`.
- `AddressResponse` — lock_script_hash, balance, used_capacity, lock_script (`ScriptResponse`) + `lock_script_info: LockScriptInfo`, the name of the code the lock's pair (code hash, hash type) runs, with its `nameBy`: a lock whose pair runs no code the registry names has none, whatever another hash type of its code hash is named (`deprecated` reflects the pair's label, e.g. an address on a superseded ACP deployment reports `true`).
  `address` is always the canonical lowercase RFC-0021 encoding of the lock script on the serving
  network — never the raw input echoed back. Every address route and the search take an address
  of any length (RFC 0021 sets no length limit; the checksum is BIP-350's without the `bech32`
  crate's 1,023-character code length); a full address under the legacy Bech32 checksum is a `400`
  naming the checksum, whatever its length. `pendingSummary` is described below
- `CursorPaginatedResponse<PrefixTransactionResponse>` — `txHash`, `blockNumber`, `txIndex`,
  `capacityChange`, `txType` (`named`), `tags` (participant tag bitmask)

**`pendingSummary` on `/addresses/{addr}`**

```json
{ "pendingSummary": { "txCount": 2, "capacityDelta": "-10000000000" } }
```

- Always present. `capacityDelta` is the address's signed net capacity change in shannons, as a
  decimal string, over its page-one tx-pool segment: the pool transactions involving it that are
  not indexed yet, at most 200.
- Independent of any list filter, and computed per request — never served from the detail's
  per-block memo.
- `null` when the tx-pool mirror is disabled or unhealthy: there is no pool view to summarise,
  and "0 pending" would be a guess. A healthy mirror with nothing pending gives
  `{ "txCount": 0, "capacityDelta": "0" }`.

**Address inputs (`{addr}`, all address endpoints)**

- One shared parser (`parse_address_to_script`): RFC-0021 full format (`0x00`) only, Bech32m
  checksum enforced (the legacy Bech32 checksum is a `400` naming the reason), `hash_type` must be
  `0x00|0x01|0x02|0x04`.
- Case follows the bech32 spec: all-lowercase and ALL-UPPERCASE both accepted, mixed case rejected.
- A 64-hex-char lock script hash (optional `0x`) is accepted everywhere an address is.
- `Vec<TopAddressResponse>` / `Vec<ActiveAddressResponse>`
- `CursorPaginatedResponse<AddressTransactionResponse>` — tx_type, capacity_change, script_labels
- `CursorPaginatedResponse<AddressTokenResponse>` — per-address token balance

**Current address holdings (Address v3)**

`GET /addresses/{addr}/holdings` streams the complete existing owner live-cell
index in one pinned read view. It returns:

- `lockScriptHash`, `balance`, `occupiedCapacity` (every live cell's),
  `daoCellsCapacity`, `otherCellsOccupiedCapacity`, `otherCellsFreeCapacity`,
  `liveCellsCount`.
- `classes`: fixed keys `dao`, `token`, `object`, `identity`, `script`, `plain`;
  each contains `cellCount`, `capacity`, `occupiedCapacity`.
- `classes.dao` and `daoCellsCapacity` are the address's live Nervos DAO lifecycle cells:
  deposits and withdrawing cells. A Nervos DAO-typed cell whose data is not 8 bytes
  (`daoPhase` `unspendable`, lane X7) is in no DAO lifecycle: it is a `script` cell, its capacity
  counted in `classes.script` and in the other cells' parts.
- `holdings`: `dao` counts live DAO cells (deposits and withdrawing cells), `token` counts distinct
  types with a positive balance, `object` and `identity` count current items,
  each id once: an address can hold one m-NFT token id in two cells (rule M, re-sync
  round E, round 4, J1), counted once here and twice in `classes.object.cellCount`, and
  its collection group's `itemCount` counts it once.
  A cell under a protocol's type script that the indexer records as no item (the
  `.cell` ring root; a cell its protocol's one read could not read, by the
  indexer's unindexed-protocol marker: the DAS root AccountCell, an unreadable
  Spore, `.bit Cell` or `.cell` name, …) is a `script` cell with no display; a
  cell under an item protocol's type script with neither its item's out-point row
  nor that marker fails the request, named (the index lost a row).
  A zero-amount token cell contributes capacity and a token cell count, but no
  positive-balance token holding; this agrees with `/addresses/{addr}/tokens`.
  So does a cell under a token's type script whose data is too short to hold an
  amount (0 to 15 bytes; the chain admits it): it is a live cell of the address
  in the `token` class, with its capacity, and no holding of a token, whether
  or not the token has a row (a token has its row from its first cell that
  carries an amount, the amount zero included, on both sync paths; a cell too
  short for an amount gives it none).
  A token cell with 16 bytes of data or more and no recorded amount is neither:
  the amount written when it was created is lost, and the request fails, named
  by the address and the cell's out point (`UdtParser::recorded_amount`, the
  one rule both routes read a token cell's amount by).
- `depositCellsCount`, `withdrawalRequestCellsCount`, `daoUnclaimedCompensation`,
  `estimatedApc` (string, or null without current DAO cells).
- `objectComposition`: fixed counters `pureCkb`, `btcCkb`,
  `decentralizedMixture`, `centralizedMixture`, `unknown`, `decodePending`, of the
  objects held, each id once: they sum to `holdings.object` (an m-NFT token id held in
  two cells counts once; re-sync round E, round 6, L1).
- `objectCollections`: `{id: string|null, standard: string, name: string|null,
itemCount: number, compositionCounts: <the same six counters>}`. These are
  whole-owner totals, independent of the currently displayed item page.

All capacities/compensation are exact decimal **shannon strings**. The balance
is stated in three disjoint parts, each true by its name, which make it by their
definition (the balance is the classes' capacity summed):
`balance = daoCellsCapacity + otherCellsOccupiedCapacity + otherCellsFreeCapacity`.
The check the route makes is of each live cell, in its scan: a cell whose
capacity is below its occupied bytes fails the request, named by its out point
(part B, the third read's N1).
`daoCellsCapacity` is the whole capacity of the address's Nervos DAO cells
(deposits and withdrawal requests, the `dao` class); `otherCellsOccupiedCapacity`
is what pays for the bytes of its other cells; `otherCellsFreeCapacity` is the
rest of its other cells, the CKB they hold beyond what their bytes occupy. No
part is "spendable": a lock, a `since` or a cellbase's maturity decides that,
and the route reads none of them. (`freeCapacity` and `daoFreeCapacity`, the
other cells' free part and the DAO cells' free part, are gone.) DAO holdings follow the current cell
lock, including a withdrawal request received from another depositor. The older
`/dao/deposits/{lock_hash}` and `/dao/summary/{lock_hash}` describe the original
depositor's lifecycle history and must not stand in for current holdings.

`GET /addresses/{addr}/cells` accepts `class=dao|token|object|identity|script|plain`
(omit for all), `limit` (default 50, range 1–100), and an opaque `cursor`. Cursors
are bound to the owner and class; changing either requires starting a new page.
The response is `CursorPaginatedResponse<AddressCell>`, with an exact `total` of
all matching current cells. Each row has these required keys:

```typescript
interface AddressCell {
  txHash: string;
  outputIndex: number;
  capacity: string;
  occupiedCapacity: string;
  lockScriptHash: string;
  typeScriptHash: string | null;
  typeCodeHash: string | null;
  typeHashType: string | null; // exact data/type/data1/data2, never inferred
  dataSize: number;
  createdAtBlock: number;
  class: 'dao' | 'token' | 'object' | 'identity' | 'script' | 'plain';
  typeCellType: string; // plain | sudt | xudt | xudt_compatible | <registry slug> | typed: the transaction detail's cellType
  display: TransactionCellDisplay | null;
  expiresAt: number | null; // identity Unix seconds, where the protocol has expiry
  heldSinceBlock: number | null; // identity continuous physical ownership
  dao: DaoDepositResponse | null; // original deposit evidence for this current cell
}
```

`class` groups the page's filters and totals; `typeCellType` is the cell's class
by its type script (`transaction_structure::cell_type`), the same value the cell
detail serves as `typeCellType` and the transaction detail as `cellType`.
`display` reuses the transaction-cell descriptor: a token cell too short for an
amount has `amount: null` and the `noAmountReason` its cell detail gives, and
`name`, `symbol` and `decimals` of the token's row where it has one. Current
mNFT holdings may use
the current class name/composition, while historical transaction tiles retain
their immutable-evidence rules. `createdAtBlock` is the current outpoint creation
height; identity `heldSinceBlock` additionally follows canonical same-owner
consume/recreate links. Transfers and disconnected burn/remint lifecycles reset
that interval. A cell made by a transaction that consumed several cells of its id
(did:ckb, `.bit Cell`, `.bit`: ids that can have several cells) is held since the
earliest start among the consumed cells of its own holder, each by the same rule;
another holder's consumed cells do not enter (the owner's ruling, 2026-12-06). For a DAO request, the row outpoint/lock is the current cell and
`dao.txHash`/`dao.lockScriptHash` identify the original deposit/depositor.

Both endpoints use O(owner live cells) reads with streaming aggregation and no
scan ceiling. The page retains at most `limit + 1` cells. The summary retains
distinct item/token identities and collection counters, not every cell payload,
and reads no raw node transactions. Only returned cell descriptors requiring
raw bytes read the configured node RocksDB; absence is an explicit error, with
no RPC fallback. Identity page rows also read that item's existing reverse
outpoint history. Broken index targets, inconsistent balance aggregates, or
contradictory item evidence are errors, not partial totals. No store is written.

These physical counts deliberately exclude protocol-named `.cell` rights held
through the owner/manager a name's data names (the first 20 bytes of a lock hash
under data layout 3, the whole lock hash under layout 4). Keep `/addresses/{addr}/dotcell-names`
as a separate named-rights view; do not add its cells/capacity to this partition.

Address transaction rows expose required `cycles: number|null` and
`cyclesStatus: 'complete'|'pending'|'failed'`. Committed cellbase/genesis rows
have zero complete execution; pending/failed persisted sentinels are never
exposed as measured cycles. Pool rows use the node's exact cycles and complete
status.

---

### statistics (crates/api/src/routes/statistics.rs)

| Method | Path                                          | Handler                                  | Purpose                                                                                                       |
| ------ | --------------------------------------------- | ---------------------------------------- | ------------------------------------------------------------------------------------------------------------- |
| GET    | `/api/v1/statistics/network`                  | `get_network_stats`                      | Network stats (tip, hash rate, difficulty, TPS, DAO totals, sync/deep-fork status)                            |
| GET    | `/api/v1/statistics/tx-stats`                 | `get_tx_stats`                           | Hourly + daily transaction-count timeseries (24h + 14d)                                                       |
| GET    | `/api/v1/statistics/recent-blocks`            | `get_recent_blocks`                      | Recent 24h blocks (timestamp + tx count)                                                                      |
| GET    | `/api/v1/charts/transaction-count`            | `get_transaction_count_chart`            | Daily transaction count chart                                                                                 |
| GET    | `/api/v1/charts/cell-count`                   | `get_cell_count_chart`                   | Cell count chart (all/live/dead stacked area)                                                                 |
| GET    | `/api/v1/charts/knowledge-size`               | `get_knowledge_size_chart`               | Common-knowledge-size chart with utilization%                                                                 |
| GET    | `/api/v1/charts/common-knowledge-composition` | `get_common_knowledge_composition_chart` | Stacked area: transfer / DAO / UDT / NFT-Spore / other contracts                                              |
| GET    | `/api/v1/charts/capacity-turnover-ratio`      | `get_capacity_turnover_ratio_chart`      | Daily + weekly capacity turnover chart                                                                        |
| GET    | `/api/v1/charts/cell-size-distribution`       | `get_cell_size_distribution_chart`       | Cell-size histogram chart                                                                                     |
| GET    | `/api/v1/charts/address-cohort-retention`     | `get_address_cohort_retention_chart`     | Address cohort retention chart                                                                                |
| GET    | `/api/v1/charts/most-utilized-scripts`        | `get_most_utilized_scripts_chart`        | Top scripts share charts (used + capacity)                                                                    |
| GET    | `/api/v1/charts/most-utilized-assets`         | `get_most_utilized_assets_chart`         | Top assets share charts (used + capacity)                                                                     |
| GET    | `/api/v1/charts/block-time-distribution`      | `get_block_time_distribution_chart`      | Block time distribution histogram (last 42 epochs or fewer) + its window                                      |
| GET    | `/api/v1/charts/epoch-time-distribution`      | `get_epoch_time_distribution_chart`      | Epoch duration histogram                                                                                      |
| GET    | `/api/v1/charts/epoch-time-length`            | `get_epoch_time_length_chart`            | Per-epoch length (whole ms) + blocks                                                                          |
| GET    | `/api/v1/charts/average-block-time`           | `get_average_block_time_chart`           | Daily average block time (whole ms)                                                                           |
| GET    | `/api/v1/charts/hash-rate`                    | `get_hash_rate_chart`                    | Daily hash-rate chart                                                                                         |
| GET    | `/api/v1/charts/difficulty`                   | `get_difficulty_chart`                   | Daily difficulty chart                                                                                        |
| GET    | `/api/v1/charts/uncle-rate`                   | `get_uncle_rate_chart`                   | Daily uncle-rate chart                                                                                        |
| GET    | `/api/v1/charts/miner-address-distribution`   | `get_miner_address_distribution_chart`   | Miner distribution for the last 7 complete UTC+8 days                                                         |
| GET    | `/api/v1/charts/total-supply`                 | `get_total_supply_chart`                 | Total supply (circulating / DAO-locked / burnt) stacked area                                                  |
| GET    | `/api/v1/charts/nominal-apc`                  | `get_nominal_apc_chart`                  | Synthesized nominal APC curve (no DB read)                                                                    |
| GET    | `/api/v1/charts/secondary-issuance`           | `get_secondary_issuance_chart`           | Secondary issuance breakdown plus exact protocol-total and frozen phase-1 shannon metadata                    |
| GET    | `/api/v1/charts/inflation-rate`               | `get_inflation_rate_chart`               | Exact trailing-365-day nominal & real inflation from DAO snapshots                                            |
| GET    | `/api/v1/charts/hodl-wave`                    | `get_hodl_wave_chart`                    | HODL-wave bands (under 1 day … 3 years or more) + holder_count                                                |
| GET    | `/api/v1/stats/daily-activities`              | `get_daily_activity_stats`               | Per-day activity: transactions by kind (one kind each), protocol actions, scripts (param: `days`, default 30) |
| GET    | `/api/v1/stats/activity-summary-24h`          | `get_activity_summary_24h`               | The same counts over the exact rolling 24h chain-time window                                                  |
| GET    | `/api/v1/statistics/asset-ecosystem`          | `get_asset_ecosystem`                    | Top tokens + capacity-category breakdown (tokens/objects/DAO/other, shares of total live capacity `C - S`)    |

`/statistics/tx-stats` labels an hourly bucket `HH:00` (UTC) and a daily one `MM-DD` (UTC+8), a day without its year keeping the date's separator.

`/statistics/network` names its tip block whole: beside `latestBlock` it serves `latestBlockHash`
(`0x` + 64 lowercase hex) and `latestBlockTransactionsCount` (a number, the cellbase included), the
values `/blocks/{latestBlock}` serves as `hash` and `transactionsCount`, from the one tip header the
handler reads. Both are always present (the route answers 503 until the store has a tip).

`/statistics/network` also states `storeLayout: number | null`: the layout the domain store was built
with (`sync_meta` `store_layout`, stamped by the indexer; `null` on a store not stamped yet). The
API opens only a store of its own build's layout (`ckbadger_store::STORE_LAYOUT`, 14 at this
writing), so a running API answers its own layout; the verify check `store_layout_matches_build`
holds the field to the verifier's build, so a skipped re-sync or a mismatched API build is seen.

`/statistics/network`'s `syncStatus` (and the `syncStatus` of every WebSocket `new_block` push,
built by the same `crate::sync_status::build_sync_status`) states two facts, never mixed: how far
behind the node the store is, `blocksBehind` (`tipBlock - syncedBlock`, below 0 while the node is
behind the store), and whether its indexer writes, `indexer`, read from the runtime status the
indexer keeps (`ckbadger_store::IndexerActivity`, the bound 60 s): `{"state": "running",
"heartbeatAt": s}` (an active run, its last heartbeat at most 60 s old), `{"state": "silent",
"heartbeatAt": s}` (an active run whose heartbeat is older and no shutdown recorded: nothing written
since `heartbeatAt`), `{"state": "stopped", "stoppedAt": s, "reason": "run_completed", "exitCode":
0}` (the recorded shutdown), `{"state": "none"}` (no run recorded); times in Unix seconds.
`syncMode` is the verdict: `bulk` (writing, more than 1,000 behind), `normal` (writing, more than
100), `synced` (writing, at most 100), `stalled` (not writing, at any lag). `isSyncing` is `bulk` or
`normal`; `estimatedTime` and the four speeds are null unless `isSyncing`; `elapsedTime` runs to now
only while the indexer writes (a completed bulk sync keeps its span); `chartDataMayBeIncomplete` is
the lag alone (more than 1,000 behind). A fresh store (no header, no run) still answers 503
`initializing`.

**Params**

- `DailyActivityStatsParams` — `days` (only used by `get_daily_activity_stats`)
- Most other handlers take only `State<Arc<AppState>>` (no query)

**Responses**

- `NetworkStats` — tip block, hash rate, difficulty, epoch, TPS, sync_status, deep_fork_status, hero DAO metrics
- `TxStatsResponse` — current_hour/day + `hourly_data`/`daily_data: Vec<TxStatsDataPoint>`
- `RecentBlocksResponse` — `blocks: Vec<RecentBlockItem>`
- `ChartResponse` — `data: Vec<ChartDataPoint>`, `title`, axis labels (from `crate::response`)
- `StackedAreaChartResponse` — `data: Vec<StackedAreaDataPoint>`, `series: Vec<StackedAreaSeries>`, `title`
- `MostUtilizedScriptsChartResponse` / `MostUtilizedAssetsChartResponse` — pair of stacked-area share charts
- `MinerDistributionResponse` — `data: Vec<MinerDistributionDataPoint>`, explicit
  `windowDays`/`fromDate`/`toDate`; each row exposes the canonical
  `minerLockHash` and an optional resolvable CKB `address`
- `Vec<DailyActivityStatsResponse>` / `ActivitySummary24hResponse` — per complete UTC+8 day (`date`) or
  the 24h window (`hoursCovered`): `activityCount` (non-cellbase transactions, the sum of the kinds),
  `kindCounts` `{dao, token, object, identity, protocol, script, ckb}` (each transaction in exactly
  one kind, the one `/activities?filter=<kind>` lists it under, so each count is what that filter
  lists), `coinbaseCount` (the cellbases: on a day, those the activity rows counted; in the 24h
  window, one per canonical block it holds, read at the block's `tx_index` position 0),
  `uniqueAddressCount`, `totalCkbMoved`, `scriptCounts: Vec<ScriptCountEntry>` (one entry per
  script pair: `{codeHash, hashType, name, nameBy, count}`; `name` is the code the pair runs, by
  the one naming rule, `null` when it runs no registered family's code; `nameBy` is the pair's hash
  type where the pair is not the registry's reference for that code) and `protocolActionCounts`
  (`protocol:action` → count of actions; the DAO split is `dao:deposit` / `dao:withdraw_request` /
  `dao:withdraw_complete`). The per-layer fields `transferCount`, `daoDepositCount`,
  `daoWithdrawRequestCount`, `daoWithdrawCompleteCount`, `tokenCount`, `objectCount`,
  `identityCount`, `scriptCallCount` and `unknownCount` are gone (2026-11-18, F-6)
- `CellSizeDistributionChartResponse` — the cell-size histogram (`ChartResponse`, flattened) and its two wholes
- `BlockTimeDistributionChartResponse` — the block-interval histogram (`ChartResponse`, flattened), its window (`epochs`, `intervals`, `beyondRange`) and each bucket's count (`bucketCounts`)
- `AssetEcosystemResponse` — `top_tokens: Vec<TopTokenEntry>` + `capacity_breakdown: Vec<CapacityCategory>`

**What a chart page states (lane D1)**

A chart page draws at most five bands of a stack and states every share of a
whole the route sends; it never sums the bands itself. These fields carry the
bands it draws and the wholes it divides by, read-only on the store:

- `GET /charts/hodl-wave` — `bands: [{ key, label, members }]`, the five bands a
  page draws, oldest first: `gt3y`, `1y3y`, `6m1y`, `1m6m` (members `3m6m`,
  `1m3m`) and `lt1m` (members `1w1m`, `1d1w`, `24h`). Each point's `values`
  carries the merged `1m6m` and `lt1m` beside the eight bands, each computed
  from the bands' exact capacities. Every percentage of this route, the eight
  and the two merged, is cut at two decimals, never rounded
  (`format_ratio_cut`): two of three CKB is `"66.66"`. The eight `series` are
  named in the bands' words: `3 years or more`, `1 to 3 years`,
  `6 to 12 months`, `3 to 6 months`, `1 to 3 months`, `1 week to 1 month`,
  `1 day to 1 week`, `under 1 day` (they were `> 3y` … `24h`).
- `GET /charts/most-utilized-scripts` and `/charts/most-utilized-assets` — each
  of `usedShare` and `capacityShare` has `bands`: the five largest ranks, then
  `rest` (label `Others`, members every rank after the fifth and `others`) when
  there are more than five. Each point's `values.rest` (shannons, present with
  that band) is the day's total less the five drawn; `values.drawnTotal`
  (shannons) is the ranks drawn as their own bands summed, the five largest or
  every named rank where there are fewer (what "the five largest hold" states;
  `values.others` is then the rest); `values.total` (shannons) is the day's
  total, every rank and `others`, the whole the page's shares divide by. The
  series come in the route's order, largest first, a tie broken by the other
  metric and then the key; the page keeps it.
- `GET /charts/common-knowledge-composition` — each point's
  `values.knowledgeSize` (CKB): the day's knowledge size, which the five kinds
  partition.
- `GET /charts/total-supply` — five bands that make C, each point's
  `values.totalIssuance` (CKB), the total issuance in the day's DAO field:
  `outsideDao` ("Outside the Nervos DAO": the protocol circulation less every
  live DAO cell, `circulating − protocol_deposited`), `daoDeposited`
  ("Deposited in the Nervos DAO": the status-0 deposits, the amount the DAO page
  calls deposited), `daoWithdrawing` ("Withdrawing from the Nervos DAO": the
  principal of the withdrawal requests, `protocol_deposited − total_deposited`),
  `unclaimedCompensation` (DAO compensation accrued and not yet claimed, inside
  S) and `burnt` (genesis burnt and the treasury part of S). They sum to C to
  the shannon and none is negative; the route checks both per row and fails
  with the date and every operand where either does not hold, and refuses a day
  whose snapshot has no `protocol_deposited` ("delete RocksDB and re-sync from
  genesis"). `values.circulating` is the protocol circulation,
  `C − genesis burnt − S` (`outsideDao + daoDeposited + daoWithdrawing`), the
  amount the site calls circulating everywhere; it is not a band. (Part A2's
  four bands keyed the first `circulatingNotDeposited`, the withdrawal requests
  in it; lane D1's keyed it `outsideDao` with the same meaning.)
  `daoDeposited + daoWithdrawing` is `protocol_deposited`, the capacity of
  every live DAO cell (deposits and withdrawal requests) at the day's end: the
  amount `/statistics/ckbytes-allocation`'s `daoCapacity` states at its block
  (the indexer sums the same live DAO entries' capacity for both), the two
  figures one amount at two moments (part B5); the allocation's
  `daoWithdrawing` is `daoWithdrawing`'s amount at its block, the
  withdrawal-request cells' capacity (the home page's "… in withdrawing
  cells"), and the route fails where the deposit cells and the request cells
  do not make `daoCapacity` (polish lane V), so `daoCapacity − daoWithdrawing`
  is the deposit cells' capacity at its block (the home page's "… in deposit
  cells", lane A6).
- `GET /charts/secondary-issuance` — one whole, each point's
  `protocolTotalShannons`: the secondary issuance since genesis,
  `miner + S + claimed`, in shannons. Its three destinations make it: `compensation` (DAO
  compensation accrued, claimed or not), `mining` and `burnt` (the treasury).
  The route checks the partition per day and fails with the date and the
  operands where it does not hold. `phase1CompensationShannons` is the frozen
  phase-1 compensation, a part of the unclaimed compensation, for developers.
  (`componentsTotalShannons` is gone: by the DAO partition it was the same
  figure.)
- `GET /charts/cell-size-distribution` — `liveCells` (the cells of every
  bucket) and `occupiedCapacity` (the CKB they occupy), counted from the same
  snapshot as the buckets.
- `GET /charts/epoch-time-distribution` — a bucket is one minute, its `date`
  the minute in hours at two decimals, cut (181 minutes is `"3.01"`); no two
  minutes share a label. `GET /charts/block-time-distribution` — each bucket's
  `date` is its exact 0.1 s edge and its `value`, the share of blocks, is cut
  at three decimals. A share is of every interval of the window: `intervals`
  counts them all, `beyondRange` the ones more than 50 s after their parent,
  counted in `intervals` and drawn in no bucket, and `epochs` is the complete
  epochs the window holds (42, or fewer on a younger chain).
- `GET /charts/epoch-time-length` — each epoch's `value` is its duration in
  whole ms (an epoch of 14,418,000 ms read `"4.01"` h when it was hours rounded
  at two decimals); `target.hours` is cut. `GET /charts/average-block-time` —
  each day's `value` is the day's average in whole ms, as the store keeps it
  (`DailyStats::avg_block_time_ms`). The page cuts both for display and counts
  "over the target" in integers.
- `GET /charts/uncle-rate` (a fraction, six decimals), `/charts/capacity-turnover-ratio`
  (a percentage, six decimals), `/charts/address-cohort-retention` (a
  percentage, six decimals) and `/dao/charts/circulation-ratio` (a percentage,
  four decimals) cut their shares at their precision, never round. An API older
  than this cut sent the same shapes rounded half up, so a page cannot tell one
  from the other and draws it (part B8: accepted, the frontend and the API ship
  together).
- `GET /stats/daily-activities` — each day's `activityCount`: its non-cellbase
  transactions, the sum of its `kindCounts`. Each transaction is in exactly one kind (the one the
  activity filter lists it under), so the kinds partition the day's activities: Activity by type
  stacks them to `activityCount`, and `activityCount` is the figure the Transactions page's lede
  and "all" chip, the Activities page's lede and the home's daily bars state (it is every
  committed transaction of the day less its cellbases; verify S39 checks it against the day's
  `DailyStats` transactions). The DAO kind counts DAO transactions; the DAO split by action is
  `protocolActionCounts`. (`kindOccurrences`, `daoCount` and `userTransactionCount` are gone: the
  first two carried the kinds' overlap, which F-6 removed, and the third is `activityCount`.)
- `GET /stats/activity-summary-24h` — the rolling window's `activityCount` and `kindCounts`,
  counted as the daily rows count them; the home page's activity shares are shares of
  `activityCount`. `scriptCounts` is ranked by calls, ties by code hash; `scriptCalls` is every
  call it counts (a transaction calling two scripts counts twice, so it is not the Script kind's
  count), and `scriptRest` (`{ scripts, calls } | null`) the scripts after the five largest: the
  home card's script shares and its "others" row, summed nowhere in the page.

**What a page states outside the chart pages (lane exactness, part A)**

A count, a rank or a whole that a page states is the route's figure, read in
the same view as its rows; the page sums nothing. Read-only on the stores (the
network store too), no re-sync:

- `GET /charts/miner-address-distribution` — `restBlocks`: the window's blocks
  found by every miner after the five largest, the ranking card's "Others".
- `GET /charts/uncle-rate` — `counts: [{ date, uncles, blocks }]`, one per
  point of `data` in its order: each day's exact operands, so "over the target"
  is counted as uncles × `orphanRateTarget.denominator` > blocks ×
  `orphanRateTarget.numerator`; `value` stays the share, cut.
- `GET /tokens/{type_hash}/holders`, `/assets/objects/{collection_id}/holders`,
  `/assets/identities/{collection_id}/holders` and
  `/spore/clusters/{cluster_id}/holders` — `firstRank`: the 1-based rank of the
  page's first row in the request's read view (a token's: the holders that
  sort before the cursor in `CF_TOKEN_HOLDERS_BY_BALANCE`, counted, plus one; a
  collection's: the rows before the cursor's place in the ranking plus one, the
  ranking cached by the view's tip block). A cursor is a place in the order
  (count or balance descending, lock ascending), not a row: a page starts at the
  first row after it, whether or not its holder still stands there (a holder
  that moved or left no longer makes the next page a 400). The holders pages
  rank each row by it (the page's `firstRank` plus the row's place) and count
  the pager's rows from it (part B5); they refuse a response without it, as an
  API older than the page.
- `/assets/objects/{collection_id}/holders`, `/assets/identities/{collection_id}/holders` and
  `/spore/clusters/{cluster_id}/holders` — `liveItems` (polish lane K, 4.3): the live items every
  holder of the ranking holds, the sum of the ranking's counts read in the page's view, on every
  page: the whole a holder's share is of, so a page states "2,881 of 5,040" (57.16%) from one
  response. A holder of no live item, or a sum that overflows, is a `500` naming the collection.
- `GET /transactions/pool` — `totals: { pending, proposed, awaitingIndex }`,
  each count apart. The pool tab states them apart and sums none of them; the
  `totals.waiting` of lane exactness (A4), which no page read, is removed
  (the readability plan's Phase E).
- `GET /forks/overview` — `canonicalBlocksInWindow`: the window's canonical
  blocks, what its uncle rate (`unclesInWindow` of them) divides by.
- `GET /forks/overview` — `nodeRecord.switchesCountedFrom` (RFC 3339) and
  `nodeRecord.switchesCountedFromBlock`: the instant this node's branch switches
  are counted from, its store's bulk → live handoff (reorg detection runs only in
  live sync, which begins there; bulk sync runs once, on a fresh store), and the
  chain tip recorded at it; `null` while the store has not handed off: a bulk
  sync running, or a store that went live without a bulk build (a fresh store
  already inside `bulk_sync_threshold`), for which the store records no instant
  its live sync began (`sync_started_at` is reset by a live restart at a lower
  block), so the route states none. It was `observedSince` /
  `observedSinceBlock` (polish lane O; lane J's G11).
- `GET /scripts` — `roleCounts: { all, locks, types, both, neither }`: the
  script families by role, a family's role its use or, with no cell yet, the
  registry's declaration; `locks` and `types` each count a family that is both
  (`both`), `neither` the families with no role, so the four make the whole
  (`locks + types - both + neither = all`, checked in the route; the list's
  first sentence says each).
- `GET /scripts` — the list holds every family with a version or a declared retired Type ID
  reference (registry 14: `[<network>.retired]` in the registry, a script whose Type ID code cell is
  gone, such as `.bit Account (first deployment)`): a declaring family has no version
  (`versionsCount` 0) and, from its declared block on, its reference's code class is `retired`;
  below the block the row has no code class and no cells (there the reference ran no code, or a
  binary of no family, or another family's binary, by the block). The site's search (`GET /search`)
  finds it by its name and, from the declared block on, by its reference's hash while no cell uses
  those 32 bytes under a data hash type (a `script_versions` row filed under the hash itself
  resolves first, and the search answers that script: a bare 32-byte hash names two scripts);
  `/scripts?search=0x…` finds it by that hash from the declared block on (fix round, P3 and S3). The
  pseudo deployments' families (Type ID, Zero Lock), which have no version and no cell, stay out of
  it. Its `GET /scripts/{name}` answers no version and, in `references`, its declared reference
  (hash type `type`, `currentVersionHash` null, custody class `retired`), from the declared block
  on; a cell under that reference is named by the family, with no `…By` beside the name.
- `GET /dao/statistics` — `depositCellsCount` (deposits),
  `withdrawalRequestCellsCount` (withdrawal requests) and `liveCellsCount`
  (their total, the live DAO cells); `secondaryIssuance` (shannons): the
  miners' share, the depositors' compensation and the burnt share, which make
  it. The legacy `activeDeposits`, the same live-cell total under an untrue
  name (a withdrawal request is no active deposit), is no longer sent (part B5);
  the route still refuses a stored row whose legacy count is not the deposits and
  the requests. The home page's "Active deposits" reads `depositCellsCount`.
- `GET /charts/block-time-distribution` — `bucketCounts`: each bucket's
  intervals, one per point of `data`, so a tie or the most common interval is
  read from counts, not from the cut shares.
- `GET /tokens/{type_hash}/charts/capacity-history` — each point states
  `capacity` beside `occupiedCapacity` and `freeCapacity`, as the other "CKB held"
  histories do.
- `GET /network/map` — a located node whose GeoIP record has no country is
  `Unknown`, as the distributions name it (it was `""`).
- Cut at the places the pages show, never rounded half up (part A2, S5), the
  shapes unchanged: `/inventory`'s `hMultiplier` (two places),
  `/statistics/network`'s `avgBlockTime` (two) and `tps`,
  `transactionsPerMinute`, `transactionsPerDay` (two, one, none),
  `/statistics/asset-ecosystem`'s category `percentage` (two), `/dao/calculator`'s
  realized APC (two) and `/dao/evidence`'s percentages (two and four). The
  inventory writes `hMultiplier` as it is, its whole part grouped, and refuses a
  value not at two places (part B5: it cut the route's figure a second time).
- `/statistics/network`'s `hashRate` and `difficulty` (part B, the third read's
  S3): in the unit the exact value reaches (no lowered threshold), cut at two
  places; the difficulty chart's day is the day's average cut to the integer.
  `estimatedEpochTime` stays the nearest second of an estimate (the remaining
  blocks at the window's average interval), which the page writes after "≈".
- Fee rates (part B4): every rate the routes serve at two places is cut there,
  never rounded half up — `/mempool/transactions`' `feeRate`,
  `/mempool/blocks`' `feeRateRange` and `medianFeeRate`, the pending
  proposals' `feeRate`, `/blocks/{id}/fee-stats`' `avgFeeRate`, `minFeeRate`
  and `maxFeeRate` (one function, `utils::exact_fee`); the whole-number rates
  (`tx_fee_rate`, shannons per KB) were already floored.
- `GET …/cell-versions` (spore objects, object items, identity items) — each
  version's `freeCapacity`, `capacity − occupiedCapacity`, stated so a page
  subtracts nothing (part B5). The token history's days, the "CKB held"
  histories and the cell versions take their free part from one helper
  (`utils::assets::free_part`), which refuses an occupied part under zero or
  above the whole.
- Activities' Nervos DAO actions (part B6) — each `protocolActions[]` entry of
  protocol `dao` carries, written by the indexer with the action (the route
  passes the metadata through; its type, free JSON, guarantees no key):
  `capacity` (shannons, an exact decimal string) and `lockHash`, the lock hash
  (hex, no `0x`) of the cell that took the step (a deposit's output deposit
  cell, a withdrawal request's output request cell, a completed withdrawal's
  input request cell); a `withdraw_request` also `depositBlock`, a
  `withdraw_complete` also `compensation` (shannons). A page says whose step
  each is from `lockHash`, matching a participant's `lockHash`, and refuses an
  action whose owner is missing, malformed or no participant.
- `GET /network/distributions` — `hosting` (`organisations`, `rest`,
  `restOrganisations`): the verified nodes by hosting organisation (an
  organisation's several ASNs as one, `Unknown` without an ASN), the five
  largest by nodes (ties by name) and the rest's nodes and organisations; they
  sum to `verifiedRetained`, checked. `releases: [{ release, count, builds }]`:
  the client versions by release (the label before its build), each release's
  nodes and builds, largest first.

---

### graph (crates/api/src/routes/graph.rs)

| Method | Path                                          | Handler              | Purpose                                                                        |
| ------ | --------------------------------------------- | -------------------- | ------------------------------------------------------------------------------ |
| GET    | `/api/v1/graph/cell/{tx_hash}/{output_index}` | `get_cell_graph`     | Build cell-centric graph (creating tx, inputs at depth>1, consumer)            |
| GET    | `/api/v1/graph/transaction/{hash}`            | `get_tx_graph`       | Build tx-centric graph (inputs, outputs with live/dead status)                 |
| GET    | `/api/v1/graph/proposals/{block_number}`      | `get_proposal_graph` | Build proposal-commitment graph for a block (window from the node's consensus) |

**Params**

- `GraphParams` — `depth` (default 2, clamped 1-5; cell graph only)
- `Path<(String, i32)>` for cell, `Path<String>` for tx hash, `Path<i64>` for block_number

**Responses**

- `GraphResponse` — `nodes: Vec<GraphNode>`, `links: Vec<GraphLink>` (each with id, node_type/link_type, JSON `data`)
- `ProposalGraphResponse` — same + `metadata: ProposalGraphMetadata` (source_block, total_proposals, committed_count, commitment_window).
  The proposals and what they committed are the one resolver's (`proposal_window::resolve_block_proposals`,
  as `/blocks/{id}/proposals`, `/proposal-fees` and `/pipeline`): a proposal node for each id that names
  a committed transaction, its `data.commitments` every such transaction (`txHash`, `commitBlock`,
  `distance`, `inWindow`, `committedOn`); a `commits` link and `committed_count` only for commitments
  inside the window (the block page's tally and the pipeline's chip state count a proposal whose id
  names any committed transaction). Without the node reader the route answers the error naming the
  missing configuration, as the three other proposal routes do.

---

### hardforks (crates/api/src/routes/hardforks.rs)

| Method | Path                       | Handler                | Purpose                                                                          |
| ------ | -------------------------- | ---------------------- | -------------------------------------------------------------------------------- |
| GET    | `/api/v1/hardforks`        | `list_hardforks`       | List CKB hardforks for a network with activation status, and the hash-type lanes |
| GET    | `/api/v1/hardforks/events` | `list_hardfork_events` | The hardfork events alone (chart pages, an activation block's page)              |

**Params**

- `HardforksQuery` — `network` (defaults to `state.ckb_network`), both routes

**Responses**

- `HardforkEventsResponse` (`/hardforks/events`) — `network`, `tipEpoch`, `tipBlock`,
  `events: Vec<HardforkEventResponse>` (with `resources: Vec<HardforkResourceResponse>`),
  `consensusFeatures` (the node's `get_consensus` activation of RFC 0032 and 0049, checked against
  each edition's epoch). One computation (`hardfork_events`), also the head of `/hardforks`; none of
  the lanes' reads or refusals, so a page that only marks the editions neither pays for them nor
  fails with them (polish lane H3, fix round 2).
- `HardforkTimelineResponse` (`/hardforks`) — the events' answer's fields, then
  `genesisTimestampMs` and `tipTimestampMs` (the header times of block 0 and of `tipBlock`, the
  timeline's ends; null while no header is indexed), `scriptDeployments`, `hashTypeLanes`,
  `liveUse`, `referencedEver`
- `scriptDeployments[]` — one per known script version (the registry's, with a family) with a
  code cell: its first code cell (`codeCellTxHash`, `codeCellOutputIndex`, `txIndex`,
  `blockNumber`, `timestampMs`, `epochNumber`); `hashTypes`, the hash types the registry declares
  its reference forms under, lane order; and `typeIdBindings`, every block where a Type ID STARTS
  running the version, each with its Type ID, block, header time, epoch and the code cell that
  made it (`typeIdHash`, `blockNumber`, `timestampMs`, `epochNumber`, `txHash`, `txIndex`,
  `outputIndex`) and `registeredForFamily` (whether the registry names that Type ID for the
  version's family: anyone may bind a copy of a known binary to a Type ID of their own), in chain
  order. Read from the store's `type_id_deployments` (an entry a version, Type ID and block
  whenever the block created a code cell holding the version under the Type ID, written by the
  indexer and undone with its block): per Type ID, all its entries of every version row, and
  every code cell each entry stands for (a block can create the same code under the Type ID more
  than once), in chain order (block, transaction index, output); a cell is a binding where it is
  the Type ID's first, where the cell before it holds another version (a change, or a return to
  an earlier one), or where the cell before it, of the same version, was consumed by another
  transaction than this cell's (the Type ID held no code in between). The same code re-created by
  the transaction that consumed it (to change the cell's lock or capacity) is no binding. The
  reading of an entry's cells is the one a script's history uses (`utils::type_id_entries`, where
  every such cell is a deployment with its own consumption): among the version's code cells of
  that block (the code index), each read for its type script, every one whose type script hashes
  to the Type ID, in chain order. An entry with no such cell, or a code index row whose cell the
  append-only store does not hold, is an error naming the version, the Type ID or out point, and
  the block (polish lane H3).
- `hashTypeLanes[]` — `{ hashType, knownVersions, liveReferences }`, one a hash type in lane
  order `type`, `data1`, `data2`, `data`. `knownVersions`: on `type` the known versions with a Type
  ID binding (each drawn at each binding); on a data hash type the known versions the registry
  pins with it, deployed or not (the page draws a dot only for one whose code was first deployed
  after the hash type's edition: a version never deployed, or deployed before, is counted and has
  no dot). `liveReferences`: the live references to those versions' forms, an exact decimal: the
  locks and types of live cells that name one of the forms, each counted (a cell whose lock and
  type both name forms of the set counts twice, one form or two: a count of references, not of
  cells). On `type` the forms are the Type IDs the versions were bound to, whatever code each holds
  at the tip, if any (a Type ID whose code cell was spent with no successor holds none, and the
  live references naming it still count); on a data hash type the registry's forms of it. A data
  lane's two numbers are what the registry pins, not what cells have done: `referencedEver` counts
  that.
- `liveUse[]` — `{ hashType, knownVersions, severalReferences }`, one a hash type in lane order,
  today's use at `tipBlock`: `knownVersions` the known versions some live cell runs with that hash
  type (every observed reference form with a live cell resolved by the one resolver the scripts
  routes use: a data form its own hash, a type form its Type ID's binding or its live code cells'
  binary), `severalReferences` the forms with a live cell whose live code cells hold several
  binaries, a known one among them (they run no one version, and none is counted for them). The
  page says it as one sentence beside the lanes, never as dots on them (polish lane H3; lane O's
  `liveHashTypes`, per version, put it on the lanes and was reverted).
- `referencedEver[]` — `{ hashType, knownVersions }`, one a data hash type in lane order
  (`data1`, `data2`, `data`): the known versions some cell, live or spent, has ever referenced
  with it. A data form names its own binary, so it is the form's cumulative cell counter
  (`script_reference_info`, cells ever created with it as lock or type; consumption leaves it, a
  rolled-back block takes its cells back). History, exact; no block of first use (the store keeps
  none).

---

### search (crates/api/src/routes/search.rs)

| Method | Path             | Handler  | Purpose                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| ------ | ---------------- | -------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| GET    | `/api/v1/search` | `search` | Universal search across blocks/tx/address/cell/script/token/spore/cluster/asset (supports `scope:term` prefixes). A `.cell` name (`alice` or `alice.cell`) hashes straight to its id and returns an exact `identity` hit; so does a `.bit` name (`21523.bit`, by `parser::dotbit::dotbit_account_id`, the name as typed). A `spore` hit carries no `label`: its `spore` object states its collection's name and the number its content states (`collectionName`, `number`, each null where there is none; the number read by the genetics route's own function, one content read for a DOB), and the page names it by its one writer of a Spore's name |

**Params**

- `SearchParams` — `q: String`

**Responses**

- `SearchResponse` — `results: Vec<SearchResult>`, `query`, `normalized_query`, `ambiguous`
- `SearchResult` — `result_type`, `id`, `label`, `block_number`, `url`, `match_kind`, `fact`. The
  label carries no number: a block's number and a committed transaction's block are
  `block_number` (`Block`, `Transaction in Block`), and `fact` is the row's one number, tagged by
  `kind`: `holders` (a token, a cluster, a collection), `liveCells` (a script family),
  `transactions` (an address: its page's figure), `pendingTransactions` (an address only the
  pool holds), `capacity` (a cell, `shannons` as a decimal string); `null` where the route has
  none at hand (an exact hash's token, cluster or spore, a spore by name, an identity) and for an
  address neither the chain nor the pool knows, whose label says so:
  `Address (no on-chain activity)`. The client writes the numbers (`frontend/lib/search-result.ts`).
- A script found by its name is one row a family the scripts list shows (`is_listed_family`),
  its `id` the family id and its `url` the family's page, the first six by name, the families of
  one name by their live cells; tokens, clusters and collections found by name are the first six
  by holders; a script found by a hash is its own arm (`id` the hash). A 64-hex query that
  resolves no binary reads the script registry only when it is a declared retired Type ID
  reference (registry 14's last round, Q1 and C1).

---

### tokens (crates/api/src/routes/tokens.rs)

| Method | Path                                                 | Handler                        | Purpose                                                                          |
| ------ | ---------------------------------------------------- | ------------------------------ | -------------------------------------------------------------------------------- |
| GET    | `/api/v1/tokens`                                     | `list_tokens`                  | List tokens from warmup cache (search/standard/cursor)                           |
| GET    | `/api/v1/tokens/{type_hash}`                         | `get_token`                    | Get token detail + holders/transfers/24h aggregates + owned capacity             |
| GET    | `/api/v1/tokens/{type_hash}/holders`                 | `get_token_holders`            | List ranked token holders (cursor)                                               |
| GET    | `/api/v1/tokens/{type_hash}/transfers`               | `get_token_transfers`          | List token transfers (cursor)                                                    |
| GET    | `/api/v1/tokens/{type_hash}/activities`              | `get_token_activities`         | List token activities (cursor)                                                   |
| GET    | `/api/v1/tokens/{type_hash}/charts/capacity-history` | `get_token_capacity_chart`     | Stacked-area capacity history chart (date range)                                 |
| GET    | `/api/v1/tokens/{type_hash}/history`                 | `token_history::history`       | Complete-day supply/capacity, complete-week transfer counts, every supply change |
| GET    | `/api/v1/tokens/{type_hash}/distribution`            | `token_history::distribution`  | Whole positive-holder distribution and top-one/next-nine/rest amounts            |
| GET    | `/api/v1/tokens/{type_hash}/activity-feed`           | `token_history::activity_feed` | Full cross-user activities, one row per canonical transaction                    |
| GET    | `/api/v1/tokens/{type_hash}/transactions`            | `token_history::transactions`  | The same deduplicated scope as canonical transaction rows                        |

**Params**

- `ListParams` — `limit`, `standard`, `cursor`, `search`
- `HolderParams` — `limit`, `cursor`
- `TransferParams` — `limit`, `cursor`
- `ActivityParams` — `limit`, `cursor`
- `ChartRangeParams` — `from`, `to`
- `Path(type_hash): Path<String>`

**Responses**

- `CursorPaginatedResponse<TokenResponse>` / `TokenResponse` — token info + standard, supply, holders/transfers
- A token's name, symbol, decimals, icon, description and standard, its `metadata` (`source`, `chain`, `conflict`) and its `sameSymbolTokens` are its stored row (what the chain says) with its curated label joined when the route reads it (`crates/api/src/token_identity.rs`, resync fix round 2, B): the label wins where it states a field, the chain's values stay in `metadata.chain`, `metadata.source` says `label`. Every route that names a token (the token page and list, assets and their summary, search, activities, cells, transactions, holdings, Fiber, verify's export) reads it through that module, so a label added or removed changes the answer at once and no stored row. A label for a token the chain does not hold names nothing.
- `TokenHoldersResponse` — flat cursor page plus `totalSupply`, nullable `anchor` and `firstRank`
- `CursorPaginatedResponse<TokenTransferResponse>` — tx_hash, from/to, amount, is_mint/is_burn
- `CursorPaginatedResponse<TokenActivityResponse>` — tx + actions + `transfers: Vec<TokenTransferDetail>`
- `StackedAreaChartResponse` — occupied and free capacity series (`occupiedCapacity`, `freeCapacity`)

**D4 exact read contracts**

- Detail and list `cellsCount` is the exact physical live type-index count, including zero-amount cells. Detail includes `sameSymbolTokens: [{typeScriptHash, holdersCount}]`; matching a symbol is never identity. Detail `issuer: {lockHash, address, lockCodeHash, lockHashType, lockKind, lockKindBy} | null` is emitted only when standard sUDT/plain xUDT arguments prove owner-lock authority. Arbitrary compatible scripts and xUDT owner-mode/extension flags do not prove this. `maximumSupplyStatus` remains `unknown` for unproven constraints. Stored metadata provenance is not recorded and must not be inferred from equality with a bundled label.
- Holder pages retain `data/total/limit/hasMore/nextCursor`, adding `totalSupply` and `anchor: {blockNumber,blockHash} | null` from the same request view. Each holder adds nullable `lockKind`, `lockKindBy` and its lock's `lockHashType` (the name of the code the lock's pair runs, never of its code hash alone: the one naming rule above); percentages use this page's denominator, never another request's cached total.
- History returns `source: "indexed_chain_time"`, `completeThrough` (last complete UTC+8 date), canonical `anchor`, `daily: [{date,supply,capacity,occupiedCapacity,freeCapacity}]` (`freeCapacity` is `capacity - occupiedCapacity`, stated so a page subtracts nothing; a day whose occupied part exceeds its capacity is refused), `weekly: [{weekStart,transfersCount}]`, `supplyEvents`, `mintCount`, `burnCount`, and `transfersCount`. Supply/amount/capacity are exact decimal strings; capacity units are shannons. Daily rows include quiet dates with unchanged state. Weeks start Monday and only finished weeks are returned. Counters count indexed transfer records (including mint/burn legs); they are not unique-transaction counts. All supply events through the anchor are returned, oldest first, with `txHash, blockNumber, txIndex, transferSequence, timestamp` (milliseconds), `kind: mint|burn, amount, supplyAfter, lockHash, address, lockCodeHash, lockHashType, lockKind, lockKindBy`. The lock is the mint recipient or burn sender. The final supply must equal current holder balances; inconsistent or missing evidence fails contextually.
- Distribution returns `holdersCount,totalSupply,largestHolderBalance,nextNineBalance,remainingBalance,decimals,unit,buckets`. Bucket boundaries are raw integer strings, lower inclusive/upper exclusive; the last upper bound is null. Known decimals produce token-unit ranges below 1, 1–10, 10–100, 100–1,000, 1,000–10,000, 10,000–100,000, and at least 100,000. Unknown decimals explicitly use raw units. Counts and balances cover every positive holder, including values above u128.
- New feeds accept `limit` (1–100) and `cursor=block:realTxIndex`, return exact deduplicated `total`, and share the existing `GlobalActivityResponse` / `TransactionResponse` projections. Every party is counted and named (`participantCount`, `partyIds`); the parties a row draws are in full, and its items are stated once (activities, **The parties a row draws**). A token's amount moved is the row's `items` entry's `amount`; transaction `value` continues to mean CKB moved. Old `/activities` remains the transfer-pair grouping API with its independent transfer-sequence cursor.
- Read complexity: history and feeds scan that token's transfer prefix, distribution scans its holder prefix, live count scans its physical type-cell prefix. History joins relevant headers only and trusts their indexed chain time; it never scans the full chain's headers or substitutes RPC. No new persistent writes.

Owner authority follows [RFC 0025](https://github.com/nervosnetwork/rfcs/blob/master/rfcs/0025-simple-udt/0025-simple-udt.md) and [RFC 0052](https://github.com/nervosnetwork/rfcs/blob/master/rfcs/0052-extensible-udt/0052-extensible-udt.md), rather than arbitrary compatible-script argument guesses.

---

### dao (crates/api/src/routes/dao.rs)

| Method | Path                                   | Handler                       | Purpose                                                                                       |
| ------ | -------------------------------------- | ----------------------------- | --------------------------------------------------------------------------------------------- |
| GET    | `/api/v1/dao/deposits`                 | `list_deposits`               | List all DAO deposits (cursor, optional `status` 0/1/2)                                       |
| GET    | `/api/v1/dao/deposits/{lock_hash}`     | `get_deposits_by_address`     | List DAO deposits for a lock_hash (cursor)                                                    |
| GET    | `/api/v1/dao/summary/{lock_hash}`      | `get_address_dao_summary`     | Per-address DAO summary (locked, unclaimed compensation, APC)                                 |
| GET    | `/api/v1/dao/statistics`               | `get_statistics`              | Global DAO statistics (totals, depositors, compensation, 24h deltas)                          |
| GET    | `/api/v1/dao/top-depositors`           | `get_top_depositors`          | Top DAO depositors leaderboard                                                                |
| GET    | `/api/v1/dao/calculator`               | `calculate_compensation`      | Compute expected DAO compensation for `capacity` between `deposit_block` and `withdraw_block` |
| GET    | `/api/v1/dao/charts/total-deposit`     | `get_total_deposit_chart`     | Cumulative total deposit chart with depositors series                                         |
| GET    | `/api/v1/dao/charts/daily-deposit`     | `get_daily_deposit_chart`     | Daily deposit chart                                                                           |
| GET    | `/api/v1/dao/charts/daily-depositors`  | `get_daily_depositors_chart`  | Daily depositor-address count chart                                                           |
| GET    | `/api/v1/dao/charts/circulation-ratio` | `get_circulation_ratio_chart` | DAO-deposit/circulating-supply ratio chart                                                    |

**Params**

- `ListParams` — `limit`, `status` (i16), `cursor`
- `CalculatorParams` — `capacity` (String), `deposit_block` (i64), `withdraw_block` (Option<i64>)
- `Path(lock_hash): Path<String>`

**Responses**

- `CursorPaginatedResponse<DaoDepositResponse>`
- `AddressDaoSummaryResponse` — counts + locked/compensation totals + APC
- `DaoStatisticsResponse` — global totals + 24h deltas + treasury breakdown
- `DaoTopDepositorsResponse` — `depositors: Vec<DaoTopDepositorResponse>`
- `CalculatorResponse` — capacity, estimated compensation, APC string
- `ChartResponse` — chart data points

---

### fiber (crates/api/src/routes/fiber.rs)

| Method | Path                                      | Handler                | Purpose                                                        |
| ------ | ----------------------------------------- | ---------------------- | -------------------------------------------------------------- |
| GET    | `/api/v1/fiber/channels`                  | `list_channels`        | List Fiber channels (cursor, optional `state` filter)          |
| GET    | `/api/v1/fiber/channels/{channel_id}`     | `get_channel`          | Get a Fiber channel + lifecycle timeline                       |
| GET    | `/api/v1/addresses/{addr}/fiber/channels` | `get_address_channels` | List Fiber channels for a CKB address                          |
| GET    | `/api/v1/fiber/stats`                     | `get_stats`            | Total/open channel counts and locked capacity (iterates store) |

**Params**

- `ListChannelsParams` — `limit`, `cursor`, `state` (`open` / `closed` / `cooperativelyClosed` / `force_closed` / `forceClosed` / `settled`)
- `AddressChannelsParams` — `limit`
- `Path<String>` for `channel_id` / `addr`

**Responses**

- `CursorPaginatedResponse<FiberChannelResponse>` — channel_id, state, capacity, UDT info, participants, funding/closing tx info
- `FiberChannelDetailResponse` — channel + `timeline: Vec<FiberTimelineEvent>` +
  `closeCommitmentChannelId`: the channel, other than this one, that tracked a commitment cell this
  channel's close transaction made (its funding cell was spent inside that channel's force close or
  rotation); `null` for every other channel. Read by one prefix seek of
  `fiber_channel_by_commitment` by the close transaction's hash. The page says who acted only for
  a channel with two observed parties and this field `null`.
- `Vec<FiberChannelResponse>` for address listing
- `FiberStatsResponse` — totals

**Field semantics**

- `capacity` — the funding cell's CKB capacity in shannons, for every channel. `totalCapacityLocked`
  in `FiberStatsResponse` sums this over open channels and is therefore always a CKB figure, never
  a UDT amount.
- `udtTypeHash` / `udtAmount` — set together when the funding cell carries a type script: the type
  script hash identifying the token, and the token amount held by the funding cell (decimal string,
  `u128`). Both are `null` for plain-CKB channels. A UDT-funded channel still reports its CKB
  `capacity` alongside these.
- `participants` — the locks of the opening transaction's cells with no Fiber role (the indexer's
  one role function, `parser::fiber::fiber_cell_role`). The funding and commitment cells that
  implement the channel are never listed, and a channel can have none (an opening whose every
  cell has a Fiber role, such as a splice's new channel): the list is then empty.
- `commitmentTxHash` — the transaction that created the channel's ONE tracked commitment cell
  (its output index is the evidence's `currentCommitment.outputIndex`): set by the force close,
  moved by each rotation, kept by the settlement (the cell it spent). `null` while a channel is
  open or cooperatively closed.
- `delayEpoch` — that commitment cell's delay, the eight bytes `args[20..28]` read as a CKB `since`
  value, an exact u64 decimal string; `null` with no commitment cell, and for the 2024 testnet
  P2WSH commitment (20-byte args, the hash of the witness script that holds its delay and keys).
  The lock accepts any eight bytes, so the API decodes them by a total decoder
  (`routes/fiber/delay.rs`, CKB's own `since` layout): exactly one of the next two is set whenever
  `delayEpoch` is.
- `delayEpochDecoded: { epochs, index, length } | null` — `delayEpoch` when it is a valid
  RELATIVE epoch `since` (`0/0` normalized to `0/1`): `epochs + index/length` epochs after the
  commitment cell's block.
- `delaySince: { raw, relative, metric, value, valid } | null` — `delayEpoch` when it is any other
  value: `raw` the exact decimal, `relative` bit 63, `metric` `blockNumber` / `epoch` /
  `timestamp` (bits 61–62; `null` for `11`, which names none), `value` bits 0–55 under the metric
  (a block count or number, or seconds, as an exact decimal; an epoch as `number+index/length`;
  `null` without a metric), `valid` whether CKB's since rules accept it (reserved bits clear, a
  metric, a well-formed epoch fraction, a timestamp whose milliseconds fit a u64).
- The evidence (`/fiber/channels/{channel_id}/evidence`) `currentCommitment`: `pubkeyHash`,
  `delayEpoch`, `delayEpochDecoded`, `delaySince` and `version` as above (`null` for the P2WSH
  layout), `witnessScriptHash` (the P2WSH layout's args; `null` otherwise), `lockFormat`
  (`legacy36` / `legacy56` / `full57` / `full58` / `p2wsh20`) and `epochLock`, the delay rule:
  `firstSettlementDelay` (a first settlement whose delay is a relative epoch: `readyEpoch` and
  `epochLockMetAtTip` are set), `firstSettlementDelayNotRelativeEpoch` (any other delay),
  `subsequentSettlementNoReappliedDelay`, `legacyFormatRuleUnverified` (the daric 36 / 56-byte
  layouts) or `witnessScriptDelay` (P2WSH); only the first sets `readyEpoch` and
  `epochLockMetAtTip`. A stage's `fee` is its transaction's one fee: the fee the indexer stored
  for it, which the transaction's own page states (Σ inputs + the exact compensation of any
  Nervos DAO withdrawal it completes − Σ outputs; so a stage that completes a withdrawal has
  outputs larger than its inputs and a fee all the same). A cellbase's is `0`, and its
  `feeSource` is `cellbase` (a miner's reward under a funding lock opens a channel: the stage
  spends no cell). A stage's `partyFlows` are the capacities of the party's cells, not a fee: a
  withdrawal's compensation is in no input cell, so a party that completes one in the stage
  shows it in its `outputCapacity` and `netReceived`.
- An activity's Fiber action (`protocolActions[]` of protocol `fiber`) is ONE Fiber cell of the
  transaction (one per Fiber-role input, then one `channel_open` per funding output; a cellbase
  carries none: a cellbase has no stored actions and its activity is built with no detector, so a
  reward taken under a funding lock opens a channel, on both sync paths, whose opening activity
  names no `channel_open`), its metadata
  naming the cell's out point (`channelOutpoint`, `commitmentOutpoint`, `oldCommitmentOutpoint` /
  `newCommitmentOutpoint`: `0x` + the 36-byte key, transaction hash then index little-endian).
  It carries `fiberChannel: { channelId, noChannel, cell: { txHash, index } }`, resolved when the
  API reads it: `cell` is the action's cell; `channelId` the channel it belongs to (a funding
  cell's out point is its channel; a spent commitment cell's channel is the one that tracked it),
  named only when that channel's row exists in the request's view; `noChannel` is `true` only for
  a committed transaction's commitment-lock cell no channel tracked (an ordinary cell, part of no
  channel). A tx-pool row resolves against the committed store and never says `noChannel`: a
  pending open's funding cell has no channel row until the block, and a pending spend of a
  commitment cell the store does not track (its force close pending too) names no channel; both
  are `channelId: null, noChannel: false`. Absent on every other protocol's action.

---

### spore (crates/api/src/routes/spore.rs)

| Method | Path                                                          | Handler                      | Purpose                                                                                        |
| ------ | ------------------------------------------------------------- | ---------------------------- | ---------------------------------------------------------------------------------------------- |
| GET    | `/api/v1/spore/clusters`                                      | `list_clusters`              | List Spore clusters from warmup cache (cursor `block:0x<id>`)                                  |
| GET    | `/api/v1/spore/clusters/{cluster_id}`                         | `get_cluster`                | Get cluster detail (supports `sole-spores` alias)                                              |
| GET    | `/api/v1/spore/clusters/{cluster_id}/charts/capacity-history` | `get_cluster_capacity_chart` | Cluster capacity history (stacked area, date range)                                            |
| GET    | `/api/v1/spore/clusters/{cluster_id}/holders`                 | `get_cluster_holders`        | List ranked cluster holders (cursor)                                                           |
| GET    | `/api/v1/spore/clusters/{cluster_id}/activities`              | `get_cluster_activities`     | List cluster activities (cursor, optional `action` mint/transfer/burn)                         |
| GET    | `/api/v1/spore/clusters/{cluster_id}/spores`                  | `get_spores_by_cluster`      | List spores in a cluster (cursor `block:0x<id>`, from in-memory cache)                         |
| GET    | `/api/v1/spore/objects`                                       | `list_spores`                | List all live spores (cursor `block:0x<id>`, from in-memory cache)                             |
| GET    | `/api/v1/spore/objects/{spore_id}`                            | `get_spore`                  | Get spore detail (with cumulative owned capacity from daily deltas)                            |
| GET    | `/api/v1/spore/objects/{spore_id}/activities`                 | `list_spore_item_activities` | Per-spore activities (cursor, optional `action`)                                               |
| GET    | `/api/v1/spore/objects/{spore_id}/decode`                     | `decode_spore`               | DOB-decoded traits + media (with on-the-fly SVG render URL when applicable)                    |
| GET    | `/api/v1/spore/objects/{spore_id}/media/{hash}`               | `serve_media`                | **Binary** content-addressed media blob (raw bytes, CSP/no-sniff headers)                      |
| GET    | `/api/v1/spore/objects/{spore_id}/render`                     | `render_spore_svg`           | **Raw SVG** rendered on-the-fly from decoded traits or cluster DOB1 patterns (`image/svg+xml`) |
| GET    | `/api/v1/spore/objects/{spore_id}/charts/capacity-history`    | `get_spore_capacity_chart`   | Single-spore capacity history (stacked area, date range)                                       |
| GET    | `/api/v1/spore/owner/{lock_hash}`                             | `get_spores_by_owner`        | List spores owned by a lock_hash (cursor `block:0x<id>`)                                       |

**Params**

- `ListParams` — `limit`, `cursor` (i64 block-number cursor)
- `ChartRangeParams` — `from`, `to`
- `ClusterHoldersParams` — `limit`, `cursor`
- `ClusterActivitiesParams` — `limit`, `cursor`, `action`
- `MnftItemActivitiesParams` (from assets.rs) — per-spore item activities
- `Path<String>` for `cluster_id` / `spore_id` / `lock_hash`; `Path<(String, String)>` for `serve_media` `(spore_id, hash)`

**Responses**

- `CursorPaginatedResponse<ClusterResponse>` / `ClusterResponse` — cluster_id, name, counts, composition (`ClusterCompositionResponse`)
- `CursorPaginatedResponse<SporeResponse>` / `SporeResponse` — spore_id, content_type/size, owner, owned capacity, `media_profile`
- `CollectionHoldersPage<ClusterHolderResponse>` (a cursor page with `firstRank` and `liveItems`) / `CursorPaginatedResponse<ClusterActivityResponse>`
- `CursorPaginatedResponse<MnftItemActivityResponse>` for per-spore activities
- `SporeDobDecodeResponse` — `status` (`decoded` \| `failed` \| `pending`), traits, `media: Vec<DecodedMediaResponse>`, `issues` (carries the failure reason when `failed`)
- `axum::Response` for `serve_media` (any media MIME) and `render_spore_svg` (`image/svg+xml`) — not JSON
- `StackedAreaChartResponse` for capacity history charts. Each day's `values` carry `occupiedCapacity`, `freeCapacity` and `capacity`, the whole its cells hold, all three stated by the route (`held_point` in `asset_calendar.rs`, the free part by the one helper `utils::assets::free_part`, which refuses an occupied part under zero or above the whole, the day failing with its date and its operands), so a page sums nothing; the series are `occupiedCapacity` ("Occupied") and `freeCapacity` ("Free"), from one helper (`held_series`). They were `used` and `unused` (part B, the third read's S4: one name for a held point's parts on every route, as the token history and the cell versions name them).

---

### mempool (crates/api/src/routes/mempool.rs)

| Method | Path                                | Handler                    | Purpose                                                                        |
| ------ | ----------------------------------- | -------------------------- | ------------------------------------------------------------------------------ |
| GET    | `/api/v1/mempool/info`              | `get_mempool_info`         | Mempool size/cycles/min-fee-rate (proxies CKB `tx_pool_info`)                  |
| GET    | `/api/v1/mempool/transactions`      | `get_mempool_transactions` | List up to 500 mempool txs sorted by fee_rate desc (proxies `get_raw_tx_pool`) |
| GET    | `/api/v1/mempool/blocks`            | `get_mempool_blocks`       | Predicted pending blocks packed from mempool by fee_rate (size/cycles limits)  |
| GET    | `/api/v1/mempool/pending-proposals` | `get_pending_proposals`    | List unexpired pending proposals tracked locally                               |

**Params**

- All handlers take only `State<Arc<AppState>>` (no query/path params)

**Responses**

- `MempoolInfo` — pending/proposed/orphan counts, totals, tip info
- `MempoolTransactionsResponse` — `transactions: Vec<MempoolTransaction>`, `total`
- `MempoolBlocksResponse` — `pending_blocks: Vec<MempoolBlock>` + totals (with `fee_rate_range: FeeRateRange`)
- `ckbadger_common::PendingProposalsResponse` — `proposals: Vec<PendingProposal>`, `tip_block_number`, `total_count`

---

### pipeline (crates/api/src/routes/pipeline.rs)

| Method | Path               | Handler        | Purpose                                                                                             |
| ------ | ------------------ | -------------- | --------------------------------------------------------------------------------------------------- |
| GET    | `/api/v1/pipeline` | `get_pipeline` | One snapshot of the transaction pipeline: the last 24 blocks as CKB structures them, the pool, NEXT |

**Responses**

- `PipelineSnapshot` — `{status, consensus, tip, poolTip, blocks, pool, next}`: `tip` is the
  store's sync tip, `poolTip` the node's tip as `tx_pool_info` reports it. The node has a block a
  moment before the indexer writes it, so the request waits, at most 3 s (polling every 250 ms),
  for the two tips to agree (number and hash): `status` `ok` is a pool read at the snapshot's own
  tip (its stages derived from the chain the snapshot shows; `pool` and `next` set), and
  `poolTipMismatch` a pool at another tip once the wait ran out (`pool` and `next` `null`). A pool
  read the store moved past while the node answered is never served as one at the snapshot's tip.
- Read consistency (round 2 after the gate, N3): the chain section (store and node DB) is read
  under one pinned view, the one whose tip ended the wait, and no view is pinned while the node
  answers (`tx_pool_info`, the verbose pool, each shown block's reward target
  `get_block_economic_state`): catch-up is exclusive with pinned views, so a node that accepts a
  call and does not answer would hold back every secondary's catch-up for as long as the client
  waits. The node's answers are checked only against what that view read (a reward's
  `finalized_at` against the paying block's hash, C4).

---

### network (crates/api/src/routes/network.rs)

These endpoints read the optional, non-chain network store written solely by
`ckbadger-crawler`; all handlers remain secondary/read-only. Participation evidence,
configured-node session direction, and crawler dial results are orthogonal. The API does not
claim global network completeness or infer NAT, firewall, “home node”, offline, or other remote
causes.

| Method | Path                              | Handler         | Purpose                                                              |
| ------ | --------------------------------- | --------------- | -------------------------------------------------------------------- |
| GET    | `/api/v1/network/summary`         | `summary`       | Checked completed evidence projections plus separate active progress |
| GET    | `/api/v1/network/distributions`   | `distributions` | Histograms scoped explicitly to retained verified peer records       |
| GET    | `/api/v1/network/history`         | `history`       | Verified/reachable counts and distribution shares by hour/day        |
| GET    | `/api/v1/network/peers`           | `peers`         | Unified observed-peer list with optional crawler-verified metadata   |
| GET    | `/api/v1/network/peers/{peer_id}` | `peer_by_id`    | Advertisements, sessions, dial probes, and verification evidence     |

**Params**

- `HistoryQuery` — required `metric` (`verifiedPeers`, `reachablePeers`, `versionShare`,
  `countryShare`) and `granularity` (`hour`, `day`), plus optional inclusive Unix-second `from`
  and `to`
- `PeersQuery` — optional `cursor`, `limit` (default 50, valid range 1–500), exact `state`
  (`reachable`, `verifiedUnavailable`, `advertisedUnverified`, `foreignNetwork`, or
  `noCompletedObservation`), typed address `observation` (`dialRequestFailed`,
  `noAuthenticatedSessionBeforeDeadline`,
  `authenticatedSessionWithoutIdentifyBeforeDeadline`, `malformedIdentify`, `foreignNetwork`, or
  `sameNetworkIdentified`), `country`, and exact `version`

`state` filters `crawlerDialState` only. It does not filter or reinterpret the independent
`participation` or `sessionInitiators` facts.

Unknown `state` or `observation` values return `400` before any network-store read. History bucket
timestamps use checked multiplication; an unrepresentable persisted bucket is an explicit `500`
store invariant failure rather than a wrapped timestamp.

- `Path(peer_id): Path<String>` — raw peer ID encoded as hexadecimal

**Responses**

- `NetworkSummary` — `enabled`, `hasData`, optional completed `lastRound`, and optional separate
  `activeRound`. The completed summary includes nullable `localObserver` longitudinal evidence
  (`peerId`, first/latest observation time and round, count, latest client/active/address/protocol/
  connection metadata) and exact current-round `directSessionObservations` split into
  `observerInitiated` and `peerInitiated`. `lastRound` also exposes checked `candidatePeers`,
  `verifiedRetainedPeers`, `reachablePeers`, `verifiedUnavailablePeers`, `exhaustedCandidates`,
  `foreignPeers`, `addressAttempts`, and `nonSuccessfulAddressAttempts`, plus the persisted peer outcome matrix,
  address-result histogram, Discovery counters, malformed-address count, and newly verified count.
  `activeRound` reports exact checkpoint progress without replacing completed evidence.
- `NetworkDistributions` — `verifiedRetained`, `sameNetworkReachable`,
  `verifiedUnavailable`, and sorted version/country/ASN/protocol buckets over verified records only
- `NetworkHistory` — requested metric/granularity and ascending points; daily data excludes the
  incomplete current day
- `NetworkPeersPage` — unified observed-peer `items` and optional `nextCursor`, sorted by
  `latestPositiveObservedAt` descending. That timestamp is the checked maximum of retained alias
  advertisement time, target-centric advertisement evidence, direct-session evidence, and
  crawler-identified `lastSeen`. Each item keeps `crawlerDialState` separate from the three exact
  `participation` booleans (`discoveryAdvertised`, `directSessionObserved`,
  `crawlerIdentified`) and the distinct `sessionInitiators` values. It also exposes nullable
  `primaryAddr`, `lastAdvertisedAt`, and `lastDialObservedAt`; a direct-only peer does not fabricate
  those fields from its session connection. Candidate-only version/country/ASN/RTT fields are
  `null` as well.
- `PeerDetailResponse` —
  `observationVantage="configuredLocalCkbRpcObserverAndThisCrawler"`, the same orthogonal
  `crawlerDialState`/`participation`/`sessionInitiators`, nullable `firstDiscoveredAt` and
  `lastAdvertisedAt`, exact `latestPositiveObservedAt`, retained aliases (including nullable
  per-alias `lastVerifiedAt`), immutable `lastCompleted` typed dial evidence, optional separately
  labeled `active` evidence, and optional retained `verified` crawler record.
- `PeerDetailResponse.directSessions[]` — target-centric positive session evidence with
  `observerPeerId`, `initiator`, first/latest observation time and round, exact
  `observationCount`, latest `clientVersion`, `sessionAddresses`, `connectedDurationMs`, nullable
  `lastPingDurationMs`, and `{id, version}` protocol rows. `sessionAddresses` are never dial
  aliases.
- `PeerDetailResponse.advertisers[]` — durable target-centric advertiser references. Each entry
  exposes `advertiserPeerId`, `alias`, `firstObservedAt`, `lastObservedAt`,
  `firstObservedRound`, `lastObservedRound`, and exact `observationCount`; it is not reconstructed
  by inverting verified peers' latest `knownPeers`.

`DiscoveryEvidenceResponse` exposes `validNodesMessages`, `validResponseMessages`,
`validAnnounceMessages`, `malformedMessages`, `unexpectedMessages`,
`normalizedAdvertisedAddresses`, and `rejectedAdvertisedAddresses`. Checked persisted evidence
requires response plus announce counts to equal the valid-Nodes total. Valid response and announce
addresses are a positive union, not last-message-wins state.

The old `/network/nodes` routes and ambiguous fields such as `totalKnown` and
`unreachablePeers` are intentionally removed. `advertisedUnverified` means all retained dial
aliases were exhausted without a retained same-network crawler verification; it is not a global
liveness claim and does not negate direct-session participation evidence. Session direction is
named from the configured local CKB observer's vantage: `observerInitiated` corresponds to RPC
`is_outbound=true`, while `peerInitiated` corresponds to `is_outbound=false`. RPC session
addresses are connection facts only and are never crawler dial aliases.

The crawler accepts local-node session observations only after `get_block_hash(0)` matches the
configured network's exact genesis hash. A mismatched RPC node is an error, not foreign-network
peer evidence.

When the crawler/store is disabled, summary and aggregate/list endpoints return an honest
disabled or empty state. A point lookup still returns not found.

---

### scripts (crates/api/src/routes/scripts.rs)

| Method | Path                                             | Handler                                          | Purpose                                                                                              |
| ------ | ------------------------------------------------ | ------------------------------------------------ | ---------------------------------------------------------------------------------------------------- |
| GET    | `/api/v1/scripts`                                | `list_scripts`                                   | List script families from warmup cache (search/sort/cursor)                                          |
| POST   | `/api/v1/scripts/lookup`                         | `lookup_scripts`                                 | Bulk-resolve up to 100 scripts by their pairs (optional `tx_hash` per-tx resolution)                 |
| GET    | `/api/v1/scripts/code-cell`                      | `get_code_cell`                                  | Resolve a code-cell outpoint for a `code_hash`                                                       |
| GET    | `/api/v1/scripts/code-cells`                     | `get_code_cells`                                 | List all code cells (live+consumed) for a `code_hash`, with ambiguity info                           |
| GET    | `/api/v1/scripts/charts/capacity-history`        | `get_script_capacity_history_chart_by_code_hash` | Capacity history chart for a script identified by `code_hash` (window + `script_kind`)               |
| GET    | `/api/v1/scripts/{name}`                         | `get_script`                                     | Get script family detail with all versions                                                           |
| GET    | `/api/v1/scripts/{name}/usage`                   | `get_script_usage`                               | Aggregate cell/capacity usage for a script family, broken down by deployment                         |
| GET    | `/api/v1/scripts/{name}/charts/capacity-history` | `get_script_capacity_history_chart`              | Capacity history chart for a script by `{name}` (optional `code_hash` filter, window, `script_kind`) |

**Params**

- `ListParams` — `limit`, `cursor`, `network`, `decoder_type` (unused), `search`, `sort_key`, `sort_direction`
- `LookupScriptsRequest` (POST body via `Json<>`, unknown fields refused) — `scripts: [{codeHash, hashType}]`
  (a script is its pair; a code hash alone is no script). Every fault of the request is a 400 with
  the route's JSON error naming it, before anything is read: a body that is not this request (the
  old `codeHashes`, a pair without `hashType`, an unknown field, no JSON content type), a
  `hashType` that is not `data` \| `type` \| `data1` \| `data2`, more than 100 pairs, a pair asked
  twice (the answer holds one entry per pair). Optional `tx_hash` (its `cell_deps` resolve only the
  pairs of the form they serve)
- `CodeCellQuery` — `code_hash`, optional `hash_type` (`data` \| `type` \| `data1` \| `data2`). With
  `hash_type` the lookup resolves the exact observed reference form (a data-family form only
  resolves when a code cell with that data hash exists on chain); without it the whole deployment
  family is resolved. An unrecognized `hash_type` is a 400.
- `ScriptCapacityHistoryQuery` — `code_hash` (Option), `script_kind`, and the window: `days`, or `from`/`to` (used with `{name}` path)
- `ScriptCapacityHistoryByCodeHashQuery` — required `code_hash`, plus `script_kind` and the window: `days`, or `from`/`to`
- The capacity history's window (both routes, lane L7). Every answer is complete chain days only and
  ends at ONE last complete day: the day before the sync tip's chain day (UTC+8, by the tip's chain
  time, `latest_complete_script_chart_date`), the tip's own day never (it is not complete). The
  window is asked one way of two, never both:
  - `days=N` (a whole number from 1 to 50000): the last `N` complete days, ending at the last
    complete day. A page asks for a span this way and computes no date (the script pages' 30 d,
    90 d and 1 y are `days=30|90|365`);
  - `from` / `to` (`YYYY-MM-DD` or `YYYYMMDD`, each optional): no `from` is the history's first
    day, no `to` the last complete day; none of the three is the whole history.

  Refused with a 400 (`bad_request`, its message says why), never clamped or repaired: a `to`
  after the last complete day (the tip's own day included: a day not complete has no daily value,
  a day not begun has none at all), a `from` alone after it, a `from` after `to`, a malformed
  date, a `days` that is not a whole number from 1 to 50000, a `days` beside `from` or `to`. With
  no block indexed, the whole history is empty and a window is a 503 `initializing`.

  A window that opens before the history's first day answers from that first day: there is
  nothing to say of days before it existed, so no rows of zero stand before it (they made a 1 y
  sentence say "rose from 0 CKB on" the window's first day of a family that began nine months
  later); a window wholly before it answers no day. Every day a window answers
  is the whole history's same day, exactly: the holding on the window's first day is the sum of
  every day before it.

- `Path(name): Path<String>`

**Responses**

- `CursorPaginatedResponse<ScriptFamilyListItemResponse>` — script family listing (from `crate::response`)
- `HashMap<String, ScriptLookupInfo>` — keyed `"<code hash>:<hash type>"` (lower-case hex), one entry
  per pair asked that the registry names or the chain has used (a pair with neither is absent);
  `hashType` is the pair's. Each entry has `resolutionState` (`resolved`: one binary; `ambiguous`:
  several live binaries; `unresolved`: no binary resolves the pair, its name and usage stand) and
  optional `ambiguity: ScriptResolutionAmbiguityResponse`. `name` is the pair's name by the one
  naming rule (stated at the holders' `lockKind` above), "Unknown" where that rule names none —
  never the name of the code hash by another hash type, and no other pair is tried; `nameBy` is
  the pair's hash type where the pair is not the registry's reference for that code, `null`
  otherwise. `familyId` is the family the pair has, resolved or not (the
  family of the code it runs; of a retired registered Type ID reference, its observed lineage's;
  of a retired Type ID reference the registry declares, the declaring family), whose page
  the reference page `/script/{codeHash}?hashType=…` goes to; `null` for a pseudo deployment (Type
  ID, Zero Lock: named, no family page) and an unnamed pair, which stay on the reference page
  (registry 14, fix round P1).
  Every deployment-scoped field describes **the queried pair**, never a sibling deployment
  that happens to share the same bytecode, nor the code hash by another hash type:
  `registered` is whether the registry lists the binary the pair resolves to (`codeHash`) for
  the pair's family (`familyId`, above), by the one decision of the family detail's versions,
  below; `null` where the pair resolves to no one binary. `otherFamily` is that binary's family,
  by the family rule (the registry's, or the first registered Type ID's to deploy it), where it
  is another family's than the pair's (a registered Type ID running another family's binary:
  `{familyId, familyName}`), `null` otherwise and where the pair resolves to no one binary. It
  says whose the binary is; it does not say whether the registry lists that binary.
  `cellsCount`/`liveCellsCount`/`ownedCapacitySum`/`ownedKnowledgeSum` (cells ever and live whose
  lock or type script is exactly the pair, as lock plus as type) and `scriptKind` come from the
  pair's own `script_reference_info` row (zero when the pair has no indexed usage), and `codeCellTxHash`/`codeCellOutputIndex`/`codeCellsLiveCount`/`codeCellsTotal`
  cover only the code cells deployed under that reference. `codeHash` remains the resolved bytecode
  version hash, which two deployments of one binary legitimately share. `deprecated` is reported for
  ambiguous references too, from the reference's own record.
- `CodeCellResponse` — `tx_hash`, `output_index` (option of either)
- `CodeCellsResponse` — `code_cells: Vec<CodeCellEntry>`, counts, optional `resolved_version_hash`, optional ambiguity
- `ScriptFamilyDetailResponse` — family + `versions` (from `crate::response`). Each version's
  `registered` is whether the registry lists it for this family: it is registered under a hash
  type (the list `/hardforks` states as a marker's `hashTypes`) AND it is a version of this
  family (`utils::is_registered_for_reference`, the one decision since the protocol drift round's
  lane X; for a family's own versions the second half always holds). `false` for a binary the
  chain delivered under the family's Type ID that the registry does not list, a version of the
  family by its Type ID lineage (`apply_type_id_lineage`: its family, its code cell, its block, no
  registered reference), observed on chain and not in the registry. `versions` lists the family's
  own binaries only. `binariesOfOtherFamilies` lists the binaries the family's registered Type IDs
  ran that are another family's versions (or of no family), in chain order per binary, each
  `{versionHash, familyId, familyName, typeScriptHash, blockNumber}`: the binary, its own family
  (the registry's, or the first registered Type ID's to deploy it; `null` for none), the Type ID
  of this family that ran it and the block whose code cell under that Type ID held it; such a
  binary is no version of this family, and the Type ID is counted and named in this family
  whatever it runs (lane X). Empty for most families; on testnet USDI Asset's answers
  `[{"versionHash":"0x50bd8d66…1b95","familyId":"xudt","familyName":"xUDT","typeScriptHash":"0xcc9dc33e…7037","blockNumber":15069956}]`.
  Each version also carries `deployedUnderOtherFamilies`: the registered Type IDs of other
  families that deployed this binary, in chain order, each `{typeScriptHash, familyId,
familyName, blockNumber}` (the Type ID; its family, the registration's, and that family's name;
  the block whose code cell under it held the binary); the binary stays this family's version (on testnet xUDT's
  binary answers `[{"typeScriptHash":"0xcc9dc33e…7037","familyId":"usdi-asset","familyName":"USDI
Asset","blockNumber":15069956}]`), `[]` for a binary no other family's registered Type ID
  deployed. `category` is the
  family's category as the store holds it: the label label import wrote, from the bundled registry
  (`docs/metadata/scripts/`) with the operator's overlay over it
  (`<work_dir>/metadata/scripts/*.toml`); always sent, `null` for a family that has none. The
  bundled registry labels its token families `udt` (`simple-udt`, `xudt`, `stable-asset`,
  `ccbtc-asset`, `wckb-asset`, `usdi-asset`), and for those the label agrees with the API's token
  rule, which is built from the bundled registry alone; under an overlay the two can differ, and
  the field is the label the operator wrote. A page reads a family's label from it and compares
  no deployment's name. An overlay file's `binary_pairs` is checked for its spelling and read by
  nothing: the registry (which pairs are a protocol's) is compiled from the bundled files, so an
  overlay's `validated` registers no pair.
- `ScriptCustodyResponse` (`custody`, on each observed reference, each deployment
  and each history event) — who can change a code cell: `class` (`fixed`,
  `unspendable`, `one_key`, `multisig`, `unsupported`, `retired`, `mixed` or
  `ambiguous`), the custodian lock (`lockCodeHash`, `lockHashType`, `lockArgs`),
  a multisig's `threshold`, `keyCount`, `requireFirstN` and `keyHashes` where
  its config is read, `witnessState` (`never_signed`, `verified`,
  `unavailable`, `not_applicable`), and `owners`, every distinct current
  custodian of a type reference with its code cells. A multisig config read
  from a spending transaction's witness names that transaction,
  `verifiedByTx`, and the code cell it spent, `verifiedCodeCell`
  (`0x<tx hash>:<output index>`): both or neither, so a page opens the
  transaction at the cell it spent (lane exactness, part B, the third read's
  N3). A type reference's custody is read from its live code cells only
  (`live_code_cells_by_type`, one bounded read, never the type's whole live
  set: resync fix round S3), or its one live cell for a Type ID reference.
  Two answers changed with that read (resync fix round 2, D): a generic type
  reference whose code cell sits beside a token or state cell under the same
  type script names the code cell's owner (it was `ambiguous`, two data hashes
  among the live cells), and one with no live code cell is `retired` (several
  data hashes among its non-code cells made it `ambiguous`).
- `ScriptUsageResponse` — totals + `by_deployment: Vec<DeploymentUsage>`
- `ScriptCapacityHistoryChartResponse` for the two capacity history routes: the `StackedAreaChartResponse` below, `historyPeak` and `firstDay`, both the history's, whatever day the window opens (`null` for an answer of no day). `historyPeak` is the first day of the history holding the greatest CKB (`capacity`), exact, read over every day from the history's first day through the answer's last day: a window that ends at the last complete day (`days`, or no `to`) states the unranged answer's peak, and a window that ends before it the history's peak through its last day (no later day is read). It was `totalPeak`, the window's own first greatest day, which a script page stated as the script's peak (code review 2026-12-04, S1). `firstDay` is the answer's first day where the window opens at or before it, and an earlier day where the window opens inside the history, so a reader knows whether the answer's first day is the history's beginning or only the window's edge.
- `StackedAreaChartResponse` (from statistics) for capacity history charts. Each day's `values` carry `occupiedCapacity`, `freeCapacity` and `capacity`, the whole its cells hold, all three stated by the route (`held_point` in `asset_calendar.rs`, the free part by the one helper `utils::assets::free_part`, which refuses an occupied part under zero or above the whole, the day failing with its date and its operands), so a page sums nothing; the series are `occupiedCapacity` ("Occupied") and `freeCapacity` ("Free"), from one helper (`held_series`). They were `used` and `unused` (part B, the third read's S4: one name for a held point's parts on every route, as the token history and the cell versions name them).

---

### protocol_reads (crates/api/src/routes/protocol_reads.rs)

| Method | Path                     | Handler              | Purpose                                                                                                   |
| ------ | ------------------------ | -------------------- | --------------------------------------------------------------------------------------------------------- |
| GET    | `/api/v1/protocol-reads` | `get_protocol_reads` | The protocols this explorer reads as items on this network, and the binary each registered reference runs |

**Responses**

- `ProtocolReadsResponse` — `network` (this API's, `mainnet` or `testnet`) and `protocols`, one
  per item protocol the registry deploys on the network, by `familyId` (its registry file stem,
  the family label import writes). The set is the indexer's own: the registry's protocol pairs of
  the network (`PROTOCOL_REGISTRY.protocol_pairs_on`) whose cells the indexer's classifier
  (`sync::classify_type_script_semantic_tag`) tags with an item protocol
  (`CellSemanticTag::is_item_protocol`): Spore, Cluster, m-NFT issuer / class / token, did:ckb,
  `.bit Cell`, `.bit` AccountCell, `.cell` name. Each protocol's `references` are the pairs the
  registry registers for it there (`codeHash`, `hashType`; `type` first, then by hash type in VM
  order and by code hash), each with the `binary` it runs:
  - by `type`: the binary the indexer binds the Type ID to (`script_reference_to_version`, written
    only from Type ID lineage), with `registered` (whether the registry lists the binary for the
    protocol's family: listed AND a version of that family, `utils::is_registered_for_reference`,
    the one decision the family detail's versions read; `false` for a binary the registry lists
    nowhere and for another family's binary), its `familyId` (its version row's: the protocol's
    for a binary the registry lists nowhere, another family's for that family's binary), its
    `otherFamily` (the binary's family in the shape every answer stating a binary's `registered`
    gives it: `{familyId, familyName}` of another family's binary, by the family rule, the
    registry's or the first registered Type ID's to deploy it, `null` otherwise and for a
    data-hash reference; it does not say whether the registry lists that binary) and its
    `codeCell`
    (`txHash`, `outputIndex`: the live code cell under the Type ID that holds it; `blockNumber`: the
    block that created that cell, the version's last `type_id_deployments` entry under the
    reference). `binary` is `null` where the Type ID is bound to nothing (no live code cell under it
    on this network: never deployed here, or retired). A binding whose live code cell is missing or
    holds another binary, and a bound version with no row or no deployment under the reference, are
    the store contradicting itself: a 500 naming the reference;
  - by a data hash type: the reference itself, a binary the registry lists by definition
    (`registered: true`, `codeCell: null`). A binary pair runs alike on either network, so a
    protocol's data-hash references include the binaries the registry validates for the other
    network's deployment; a store of this network holds no version row for those (`familyId:
null`).

  A Type ID reference running a binary the registry does not list is one the chain upgraded after
  the registry was written, and one running another family's binary runs code the protocol's
  registry entry does not name: either way this explorer's reading of the protocol's cells was
  written against the registered binaries and has not been checked against it (`ckbadger verify`
  F11 `protocol_binaries_registered`, whose finding says which of the two). Read only, from existing rows; the request's read view is
  pinned as every store route's.

  Each protocol also answers (protocol drift round, lane U) `unreadableCells`, the cells under its
  type scripts its read refused, from the unreadable-protocol markers (`object_outpoints` kind
  0x05; the DAS root AccountCell is infrastructure, not one): `total` (ever), `live` (no
  `consumed_cells` row), `first` and `last` by position (`blockNumber`, `txIndex`, `txHash`,
  `outputIndex` and the reason), `byReason` (one entry per reason code and detail: the reason by
  `protocolCode`, `protocol`, `reasonCode`, `detail` and its words `reason`
  (`ckbadger_store::unread::reason_words`), `total`, `live`, `firstLive`); and `unreadItems`, its
  items at their last readable state (a transaction made their cell one the read refuses: the
  unread mark), the sum of the collection aggregates' `unread_count` that count its items (Spores:
  every cluster aggregate, the clusterless Spores' included; m-NFT tokens: every class aggregate;
  each identity standard its own), `null` for Cluster, m-NFT issuer and m-NFT class, which no
  aggregate counts. The markers are walked in pages of 1,000 (one position read and one spend read
  a page); the cost is linear in the markers (`ckbadger verify` F12 `protocol_cells_readable`,
  `ckbadger status` and the TUI read this answer).

---

### forks (crates/api/src/routes/forks.rs)

| Method | Path                   | Handler            | Purpose                                                                             |
| ------ | ---------------------- | ------------------ | ----------------------------------------------------------------------------------- |
| GET    | `/api/v1/forks`        | `list_forks`       | List reorg/deep-fork events (currently derived from sync status; returns at most 1) |
| GET    | `/api/v1/forks/recent` | `get_recent_reorg` | Combined recent reorg + deep-fork status                                            |
| GET    | `/api/v1/forks/{id}`   | `get_fork_detail`  | Reorg detail by id (only id=1 returns a deep-fork event; orphaned lists are empty)  |

**Params**

- `ListForksParams` — optional `limit`
- `Path(id): Path<i32>`

**Responses**

- `CursorPaginatedResponse<ReorgEventResponse>` — id, fork point, old/new tip, depth, event_type
- `ReorgDetailResponse` — `event` + `orphaned_blocks: Vec<OrphanedBlockResponse>` + `orphaned_transactions: Vec<OrphanedTransactionResponse>`
- `RecentReorgResponse` — `has_recent_reorg`, `reorg` (option), `deep_fork: DeepForkStatusResponse`

---

### verify (crates/api/src/routes/verify.rs)

| Method | Path                               | Handler                    | Purpose                                                                                                           |
| ------ | ---------------------------------- | -------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| POST   | `/api/v1/verify/entity-statistics` | `export_entity_statistics` | Bounded, read-only export of raw entity daily deltas for the verifier                                             |
| GET    | `/api/v1/verify/live-code-cells`   | `export_live_code_cells`   | Raw `live_code_cells_by_type` rows under `type_hash`, or from a `from` key on (`limit` ≤ 64, `complete`), for S43 |

A verification-only endpoint, not part of the public explorer surface. Every
read happens inside the request's single read-view pin, so the anchor and the
rows it labels come from one view; it reads no warmup cache, calls no RPC, and
writes nothing.

**Params**

- `EntityStatisticsRequest` (JSON body) — `entities: [{kind, id}]` (≤ 16, `kind`
  must be `token` in this delivery), optional
  `expectedAnchor: {blockNumber, blockHash}`, optional `maxDailyRows`
  (≤ 8192, default 8192)

**Responses**

- `EntityStatisticsResponse`
  - `anchor` — `{blockNumber, blockHash}` of the store's sync tip
  - `state` — `{bulkSessionInProgress, liveCellSummaryInitialized, deepForkDetected, entityStatsUndoContract, hourlyRetention}`,
    all read under the same pin as the rows they qualify.
    - `entityStatsUndoContract` — `{version, coverageFloorBlock, updatedAtBlock}`,
      or `null` when the write path has published no contract.
      `coverageFloorBlock` is the lowest block the block journal can still roll
      back to; `updatedAtBlock` is the committed tip when that floor was last
      advanced, so a stale floor is distinguishable from a current one.
    - `hourlyRetention` — one answer **per hourly family**, keyed by family
      name: `{"token": …, "mnft": …}`. There is deliberately no cross-family
      verdict; one family being settled says nothing about the other. Each
      value is either `"unknown"` (the store holds no retention row for that
      family — absence of evidence, never a zero boundary) or
      `{authoritative, policyVersion, executedCutoffHour, roundInProgressCutoffHour, cursor, roundStartedAt, roundCompletedAt}`.
      `authoritative` is `true` only when the last recorded round ran to the
      end of that family (`cursor` cleared _and_ `roundCompletedAt` set);
      `executedCutoffHour` is a retention boundary a reader may trust only
      then, because an interrupted round has deleted just the keys before
      `cursor`. `roundInProgressCutoffHour` is diagnostic — never a boundary —
      and `cursor` is the hex-encoded resume key of an in-flight round.
      Values are published as stored: a family whose first round never finished
      reports the sentinel the store holds, with `authoritative: false` saying
      not to read it as an hour.
  - `complete` — false whenever a write-path phase is in flight or any entity
    could not be exported in full
  - `anchorMismatch` — present only when `expectedAnchor` did not match:
    `{expected, actual}`, with nothing exported
  - `entities[]` — `{kind, id, present, rowCount, typeScript, complete, currentCapacity, currentKnowledge, currentError, daily}`,
    where `typeScript` is `{codeHash, hashType, args}` read from the same pin
    (so the verifier can build a chain query without asking an endpoint that
    computes aggregates), and `daily[]` is
    `{date, capacityDelta, knowledgeDelta}` with every value an exact decimal
    string in shannons. `present`/`rowCount`/`current*` are `null` when the
    state withheld the numbers. `currentCapacity`/`currentKnowledge` accumulate
    _every_ stored row, not just the returned page; a token has no separately
    stored current value, so these are the same checked accumulation the public
    token endpoint performs. `currentError` carries why that accumulation
    failed (a corrupt row series), with the daily rows still exported so the
    offending day can be named.

**Errors**

- `400` — empty selection, more than 16 entities, `maxDailyRows` outside
  `1..=8192`, an unsupported `kind`, or a malformed id
- `503 initializing` — the indexer has not published a sync tip yet

An `expectedAnchor` the store has moved past is not an error: the chain moved,
so the response is `200` with `complete: false`, nothing exported, and
`anchorMismatch` carrying both anchors so a client can re-pin.

A request over a hard cap is refused rather than silently narrowed; a legal
request that cannot be exported in full returns `complete: false` instead of a
truncated list.

---

**Total endpoints: 135** across 19 modules. Confirm against
`crates/api/src/routes/*.rs` for any field-level question; this skeleton is
intentionally name-and-purpose only.
