# Activity System Analysis

Complete technical reference for the ckbadger activity system — from blockchain data to pixels on screen.

## Table of Contents

- [Philosophy](#philosophy)
- [Architecture Overview](#architecture-overview)
- [Data Structures](#data-structures)
- [Activity Builder](#activity-builder)
- [Storage Layer](#storage-layer)
- [API Layer](#api-layer)
- [Frontend Layer](#frontend-layer)
- [Pipeline Integration](#pipeline-integration)
- [Reorg Handling](#reorg-handling)
- [Statistics Aggregation](#statistics-aggregation)
- [Protocol Grouping](#protocol-grouping)
- [File Reference](#file-reference)

---

## Philosophy

Activities are **interpretations layered on facts**. A CKB transaction is an atomic UTXO bundle that can involve multiple parties and asset types simultaneously. The activity system interprets each transaction through a three-layer model (see `docs/prompts/ACTIVITY_DESIGN.md`):

- **Layer 1 — CKB Position** (per-participant, always present): ckb_delta, used_delta
- **Layer 2 — Item Delta** (per-participant balance sheet): token/object/identity position changes
- **Layer 3 — Protocol Action** (TX level): cross-user behaviors and item actions (DAO, RGB++, Fiber, Stable++)

The storage model stores one `TxActions` record per transaction. TX-level data (protocol_actions, type_calls, lock_calls) is stored once. Per-participant data (ckb_delta, used_delta, item_deltas, tags) is stored per participant within the same record.

## Architecture Overview

```
Fetcher (RPC)  →  Parser (CPU)  →  Writer (DB)  →  API (read)  →  Frontend (display)
                                       │
                        ┌───────────────┼───────────────┐
                        ▼               ▼               ▼
                  CF_TX_ACTIONS   CF_ADDR_TXS    CF_STATS_CHAIN
                  (TxActions)    (address idx)  (daily/hourly)
```

**Write path**: The indexer pipeline builds `TxActions` per transaction, writes records to `CF_TX_ACTIONS`, thin index entries to `CF_ADDR_TXS`, and accumulates stats into `CF_STATS_CHAIN`.

**Read path**: The API reads the stored rows of `CF_TX_ACTIONS` by position, completes each page
into `TxActions` with one batched read (`tx_index` for the hash, time and cellbase flag,
`block_headers` for the block hash), extracts per-participant data for address feeds or expands all
participants for global feeds, and returns paginated JSON. Every row is canonical by construction
(its key is its position, and a rollback removes the rows of the blocks it removes), so there is no
canonicality filter. The frontend classifies and renders.

## Data Structures

### StoredTxActions / TxActions — stored form and read form

One `activities` row per canonical non-cellbase transaction, keyed by its position
`block_num_desc(8) + tx_idx_desc(4)` (12 B). The row stores only what the transaction did:

```rust
// crates/ckbadger-store/src/types.rs — the stored value (strict bincode, decode_stored_tx_actions)
pub struct StoredTxActions {
    pub protocol_actions: Vec<ProtocolAction>,  // Layer 3: TX-level (stored once)
    pub type_calls: Vec<TypeCallEntry>,         // Unrecognized type scripts (stored once)
    pub lock_calls: Vec<LockCallEntry>,         // Non-standard lock scripts (stored once)
    pub participants: Vec<ParticipantDelta>,    // All participants, sorted by ParticipantId
    pub recognized_type_codes: Vec<TypeCode>,   // Recognised type codes that ran (C7), each once
}
```

The writers build the full `TxActions` and store its `StoredTxActions` part (live:
`TxActions::encode_stored`; bulk: `TxActions::stored_ref`, serialized straight into the history
chunk — the same bytes). Readers get `TxActions` back, completed from the position: the hash, the
timestamp and the cellbase flag are the `tx_index` entry there, the block hash is `block_headers`
at the block (`docs/prompts/DATA_DESIGN.md` principle 3, pointer over hash). A page is completed
with one batched read per kind (`CkbadgerStore::tx_actions_of` for transactions the reader has
already resolved, the list helpers otherwise); a position without a `tx_index` row is an error.

```rust
// crates/ckbadger-store/src/types.rs — the read form
pub struct TxActions {
    pub tx_hash: Vec<u8>,                    // tx_index at the position
    pub block_hash: Vec<u8>,                 // block_headers at the block
    pub block_number: i64,                   // the key
    pub tx_index: i32,                       // the key
    pub timestamp: i64,                      // tx_index at the position (ms)
    pub is_cellbase: bool,                   // tx_index at the position
    pub protocol_actions: Vec<ProtocolAction>,  // Layer 3: TX-level (stored once)
    pub type_calls: Vec<TypeCallEntry>,         // Unrecognized type scripts (stored once)
    pub lock_calls: Vec<LockCallEntry>,         // Non-standard lock scripts (stored once)
    pub participants: Vec<ParticipantDelta>,    // All participants, sorted by ParticipantId
    pub recognized_type_codes: Vec<TypeCode>,   // Recognised type codes that ran (C7), each once
}
```

`recognized_type_codes` (resync/type-codes, C7) holds every type script code the classifier
recognises by its pair (sUDT, xUDT, the Nervos DAO, Spore, Cluster, m-NFT, `.bit`, `.bit Cell`,
did:ckb, `.cell`; the one registry a protocol's pair is read by, `ProtocolRegistry::protocol`, and
the bundled xUDT-compatible pairs) that ran on an input or an output cell of the transaction, each
`(code_hash, hash_type)` once, sorted. The activity builder fills it in the recognised arms of its classifier, the same pass
that fills `type_calls` in the unrecognised arm, so together they are every type script code that
ran. It is last in the stored row: a row of the layout before it does not decode. `TAG_TYPE_CALL`
is set on a party when a type script ran for it that moved none of its items: an unrecognised one,
or (C7) a recognised one with no item change and no DAO step (a wallet merging its own token cells,
an identity cell rewritten in place), so such a transaction is a script call, never a CKB transfer.

**Key design decisions:**

- **TX-level fields stored once**: `protocol_actions`, `type_calls`, and `lock_calls` are properties of the transaction, not individual participants. Storing them once eliminates redundancy.
- **`participants` sorted by `ParticipantId`**: Deterministic ordering enables consistent serialization and efficient lookup. The enum's variant order IS the sort order, so every cell participant sorts before every protocol-named one, and within a variant the bytes decide.

### ParticipantDelta — Per-Participant Position Change

```rust
// crates/ckbadger-store/src/types.rs

/// Who a participant is.
pub enum ParticipantId {
    /// Exact lock script hash of a cell the tx consumed or created.
    Lock([u8; 32]),
    /// A party a protocol NAMED in cell data or script args by the first 20
    /// bytes of its lock hash.
    LockPrefix([u8; 20]),
}

pub struct ParticipantDelta {
    pub id: ParticipantId,           // Participant identity (see above)
    pub ckb_delta: i128,             // Net CKB change (shannons) — i128 for overflow safety
    pub used_delta: i64,             // Net occupied capacity change (shannons)
    pub item_deltas: Vec<ItemDelta>, // Layer 2: position changes for tokens/objects/identities
    pub tags: u16,                   // Bitmask classification for fast filtering
    pub roles: u8,                   // participant_roles bitmask: owner_from / owner_to / manager_to
}
```

**Key design decisions:**

- **A participant is a party, not a cell owner**: a protocol that writes a party's identity into
  cell data or script args knows that party even when no cell of theirs appears in the
  transaction. Such a party is a full participant whose CKB position is exactly zero — the zero is
  what happened, not a missing value.
- **`ckb_delta` is i128**: CKB amounts are u64 shannons, but deltas can overflow i64 when a single participant has massive input/output imbalance across many cells.
- **`tags` bitmask**: Enables O(1) filter matching without inspecting item_deltas or protocol_actions. Set during the build phase.
- **`roles` is a bitmask, not a `Vec`**: at ~2 participants per transaction and 10^8 participants
  on mainnet alone, a `Vec<ParticipantRole>` would cost 8 more bytes per participant in
  `CF_TX_ACTIONS` for information that fits in one.
- **One matcher**: `ParticipantId::matches(&[u8; 32])` — a `Lock` compares the whole hash, a
  `LockPrefix` its first 20 bytes. Every "is this participant this address" question in the store,
  the API and the tx-pool mirror goes through it. Its companion between two parties,
  `ParticipantId::is_same_party`, says two whole hashes are one party when equal, two prefixes
  when equal, and a prefix and a whole hash when the prefix is the hash's first 20 bytes: the
  `.cell` classifier asks it whether a name's owner or manager changed, and the builder merges
  named parties by it (store layout 15).
- **No lock script components**: Unlike the old `OwnerActivityDelta`, `ParticipantDelta` does not carry lock_code_hash, lock_hash_type, lock_args, or peers. Lock script details are resolved from the address store at API response time; peers are all other participants in the same `TxActions` record.

### ItemDelta — Uniform Item Position Change

Replaces the old `AssetChange` tagged enum with a uniform structure for all item types.

```rust
// crates/ckbadger-store/src/types.rs
pub struct ItemDelta {
    pub item_id: Vec<u8>, // type_script_hash (token) or object/identity ID
    pub kind: ItemKind,   // Token, Object, Identity(IdentityStandard)
    pub magnitude: TokenBalance, // Absolute amount (256-bit); always >= 1 when persisted
    pub negative: bool,   // true means a negative delta
}
```

**Item kinds (`ItemKind`):**

| Variant                      | Meaning                                                                                        |
| ---------------------------- | ---------------------------------------------------------------------------------------------- |
| `Token`                      | Fungible token (sUDT, xUDT)                                                                    |
| `Object`                     | Non-fungible object (Spore, mNFT)                                                              |
| `Identity(IdentityStandard)` | Identity (.bit AccountCell, .bit Cell, did:ckb, `.cell` name), with the standard that names it |

**Key design decisions:**

- **Uniform structure**: All item types share the same struct; the `kind` field (`ItemKind`) discriminates, and an identity's kind carries its standard, because `.cell`, `.bit` and did:ckb ids can all be 20 bytes. This is extensible to future asset types without structural changes.
- **Exact signed-magnitude storage**: a token delta is a party's net of the token in the
  transaction, a SUM of cell amounts. A cell's own amount is a `u128`; a sum of them is wider,
  and a valid transaction reaches it (in owner mode the token scripts check no amount, so one
  lock's cells of one token can sum above `u128::MAX`). `magnitude` is therefore the wide type
  of every token sum, `TokenBalance` (256 bits; a chain's sums stay below 2^192), with
  `negative` beside it: nothing is narrowed, skipped or refused. In the stored row it is compact
  (a length byte and the value's significant bytes: `docs/STORE_SCHEMA.md` → `activities` value).
  Zero deltas are not persisted; object and identity deltas use magnitude `1`.
- **No action enum**: Mint/transfer/burn classification is derived from the pattern of deltas across participants (see `docs/prompts/ACTIVITY_DESIGN.md`), not stored explicitly.
- **No DAO variants**: DAO operations are captured at Layer 3 (protocol_actions), not Layer 2 (item_deltas). A DAO cell is CKB in a different state, not a separate portfolio item.

### Tags Bitmask — Per-Participant Classification

Tags enable fast filtering without deserializing and inspecting nested data.

```rust
// crates/ckbadger-store/src/types.rs
pub const TAG_TOKEN: u16     = 1 << 0;  // 0x01 — has token item_deltas
pub const TAG_OBJECT: u16    = 1 << 1;  // 0x02 — has object item_deltas
pub const TAG_IDENTITY: u16  = 1 << 2;  // 0x04 — has identity item_deltas
pub const TAG_DAO: u16       = 1 << 3;  // 0x08 — involved in DAO operation
pub const TAG_PROTOCOL: u16  = 1 << 4;  // 0x10 — TX has protocol_actions
pub const TAG_CELLBASE: u16  = 1 << 5;  // 0x20 — cellbase transaction
pub const TAG_TYPE_CALL: u16 = 1 << 6;  // 0x40 — a type script ran for this party that moved none of its items
pub const TAG_LOCK_CALL: u16 = 1 << 7;  // 0x80 — TX has non-standard lock scripts
pub const TAG_INPUT: u16     = 1 << 8;  // 0x100 — this party's lock is an input's lock: it sent
```

Tags are set during the build phase and stored on each `ParticipantDelta`. A single participant can have multiple tags set simultaneously (e.g., `TAG_TOKEN | TAG_PROTOCOL`).

`TAG_INPUT` (resync/int) records who sent: the participant's lock is the lock of at least one input of the transaction, decided by the input being there, whatever its capacity. The one activity builder (`build_tx_actions_for_block_with_io`) sets it for live sync and bulk build alike, from the same field that gives the addr_txs row its side (`ParticipantIo.has_inputs`). A cellbase and a party a protocol names but whose lock holds no cell never carry it. It is no kind: no filter and no classification reads it. It reaches `AddrTxValue.tags` with the other bits.

### TypeCallEntry — Unrecognized Type Script

```rust
// crates/ckbadger-store/src/types.rs
pub struct TypeCallEntry {
    pub type_code_hash: Vec<u8>,
    pub type_hash_type: i16,
    pub type_args: Vec<u8>,
}
```

### LockCallEntry — Non-Standard Lock Script

Lock calls capture interactions with non-standard lock scripts (anything other than the 16 well-known access-control locks like secp256k1, multisig, omni-lock, etc.).

```rust
// crates/ckbadger-store/src/types.rs
pub struct LockCallEntry {
    pub lock_code_hash: Vec<u8>,
    pub lock_hash_type: i16,
    pub lock_args: Vec<u8>,
}
```

### ProtocolAction — Layer 3 Protocol Detection

Protocol actions capture high-level protocol behaviors detected from cross-layer signals (e.g., lock script patterns, cell structure). Unlike item deltas which are derived from type scripts, protocol actions are detected by `ProtocolDetector` implementations that analyze the full transaction context.

```rust
// crates/ckbadger-store/src/types.rs
pub struct ProtocolAction {
    pub protocol: String,          // e.g., "rgbpp", "dao"
    pub action: String,            // e.g., "leap_to_ckb", "deposit", "withdraw_complete"
    pub metadata: ProtocolMetadata, // Canonical JSON text in storage
}
```

`ProtocolMetadata` stores canonical JSON text because `serde_json::Value` cannot be deserialized
through bincode's non-self-describing format. The API parses it back into JSON and fails the
request if persisted metadata is invalid.

**DAO is now a protocol action**: DAO deposit, withdraw request, and withdraw complete are all captured as `ProtocolAction { protocol: "dao", action: "deposit"|"withdraw_request"|"withdraw_complete", ... }` at Layer 3. They are NOT recorded as item deltas at Layer 2 (a DAO cell is CKB in a different state, not a portfolio item).

### DailyActivityStats — Aggregation Counters

```rust
// crates/ckbadger-store/src/types.rs
pub struct ActivityKindCounts {           // one count per GlobalBucket, key-prefix order
    pub dao: u32, pub token: u32, pub object: u32, pub identity: u32,
    pub protocol: u32, pub script: u32, pub ckb: u32,
}

pub struct DailyActivityStats {
    pub kind_counts: ActivityKindCounts,  // Non-cellbase txs, each in exactly one kind
    pub coinbase_count: u32,              // Cellbase txs (one a block), in no kind
    pub unique_address_count: u32,        // Distinct lock_hashes (Lock participants only)
    pub total_ckb_moved: u128,            // Sum of positive participant deltas, non-cellbase
    pub script_counts: BTreeMap<String, u32>,  // Per-code_hash counts
    pub protocol_action_counts: BTreeMap<String, u32>,  // "protocol:action" counts (actions)
}
```

The kinds are the global activity buckets (`classify_global_bucket`, the classification the
`/activities` and `/transactions` filters list by), so `kind_counts.total()` is the bucket's
non-cellbase transactions and `kind_counts.<kind>` is what that kind's filter lists. The DAO split by
action (deposit / withdraw request / withdraw complete) is `protocol_action_counts["dao:<action>"]`.

### ObjectCollectionActivityEntry — Pre-Computed Collection Feed (read form)

A collection feed row (`object_collection_activities` / `identity_collection_activities`) is keyed
`collection(32) + block_num_desc(8) + tx_idx_desc(4)` (44 B) and stores only the actions,
`Vec<AssetAction>` (strict bincode, `decode_stored_collection_activity`). Readers complete a page
into the read form with one `tx_index` read (hash, time) and one `block_headers` read (block hash):

```rust
// crates/ckbadger-store/src/types.rs — the read form
pub struct ObjectCollectionActivityEntry {
    pub tx_hash: Vec<u8>,                // tx_index at the position
    pub block_hash: Vec<u8>,             // block_headers at the block
    pub timestamp_ms: i64,               // tx_index at the position
    pub actions: Vec<AssetAction>,       // the stored value: aggregated actions within one tx
}
```

---

## Activity Builder

**File**: `crates/indexer/src/db/writer/activities.rs`

The builder is a **pure function**: given transaction data and protocol detectors, it emits one `TxActions` per transaction with no side effects. Participants within a record are sorted deterministically by `lock_hash`.

### Entry Points

```rust
// activities.rs
pub fn build_tx_actions_for_block(
    txs: &[TxView<'_>],
    detectors: &[Box<dyn ProtocolDetector>],
) -> Result<Vec<TxActions>>

pub fn build_tx_actions_for_block_no_detectors(
    txs: &[TxView<'_>],
) -> Result<Vec<TxActions>>

/// Same, keeping each participant's input/output presence beside it. The
/// addr_txs row emitters take this form.
pub fn build_tx_actions_for_block_with_io(
    txs: &[TxView<'_>],
    detectors: &[Box<dyn ProtocolDetector>],
) -> Result<Vec<BuiltTxActions>>  // { actions: TxActions, participant_io: Vec<ParticipantIo> }
```

**Parameters:**

- `txs`: All transactions in a block, with parsed cell data
- `detectors`: Protocol detectors (DAO, RGB++, Fiber, Stable++) for Layer 3 analysis

### Code Hash Classification

`CodeHashes` is an activity-specific lookup initialized via `OnceLock`. Its asset-bearing
`type_lookup` is derived from the shared `ProtocolRegistry`; it is not an independent protocol
hash source. The registry is built from bundled `docs/metadata/scripts/*.toml` entries and unions
mainnet plus testnet deployments, failing fast if one `code_hash` maps to two protocols.

- `type_lookup: HashMap<Vec<u8>, AssetKind>` — Maps type `code_hash` bytes to asset kind
- `standard_locks: HashSet<Vec<u8>>` — 16 well-known lock script code_hashes to exclude from lock call detection

```rust
enum AssetKind {
    Udt,          // sUDT, xUDT, and xudt_compatible scripts
    Dao,          // Nervos DAO
    SporeDid,     // Reserved legacy writer path; no bundled script maps here
    Spore,        // Spore/DOB item
    Cluster,      // Spore cluster
    MnftToken,    // mNFT token
    Dotbit,       // .bit AccountCell (20-byte account ID)
    BitCell,      // .bit Cell (independent 32-byte identity ID)
    DotCell,      // `.cell` name (20-byte name id, ownership in cell DATA)
}
```

The derived lookup maps registry identities for DAO, Spore/Cluster, mNFT token, .bit AccountCell,
and .bit Cell into `AssetKind`. sUDT/xUDT classification uses the shared `UdtParser` path, which
also consumes build-time bundled, non-deprecated script deployments whose metadata category is
`udt`. Protocol metadata remains the source; hardcoded parser constants exist only as regression
fixtures proving the registry still covers known deployments.

### Standard Lock Exclusion

The `standard_locks` set contains 16 code_hashes for well-known access-control lock scripts. These are excluded from lock call detection because they represent standard ownership (who can spend a cell), not protocol actions.

| Lock Script                 | Variants     |
| --------------------------- | ------------ |
| secp256k1-blake160          | default      |
| secp256k1-blake160-multisig | multisig     |
| anyone-can-pay              | ACP          |
| omni-lock                   | omni         |
| PW-lock                     | PW           |
| JoyID                       | COTA, Subkey |

Output cells whose lock code_hash appears in `standard_locks` are not recorded as lock calls.

### Per-Transaction Algorithm

The builder uses an `OwnerAccum` accumulator struct per lock_hash:

```
1. Process inputs:
   - Group by lock_script_hash → OwnerAccum
   - Record lock script components (code_hash, hash_type, args)
   - Sum input_capacity and input_occupied_capacity
   - classify_input() → UDT amounts, DAO flags, Object/Identity IDs, type calls

2. Process outputs:
   - Group by lock_script_hash → OwnerAccum (same map, may create new entries)
   - Record lock script components
   - Sum output_capacity
   - Compute occupied_capacity: (8 + lock_size + type_size + data_size) × 100_000_000
   - classify_output() → UDT amounts, DAO ops, Object/Identity IDs, type calls

3. Detect lock calls:
   - For each output cell, check lock code_hash against `standard_locks`
   - If NOT in standard_locks → record as lock call (TX-level, deduplicated)

4. Run protocol detectors:
   - Each ProtocolDetector analyzes the full transaction context
   - Emit ProtocolAction entries (TX-level, stored once)

4b. Collect NAMED participants and merge them:
   - `ProtocolDetector::name_participants(tx)` (default: none) returns the parties the protocol
     points at, with their item deltas and roles
   - Collapse repeats by id (one party may be named as both owner_to and manager_to)
   - A named `LockPrefix` and a named `Lock` whose first 20 bytes it is are one party, named by the
     whole hash: a `.cell` name of data layout 3 names a holder by the prefix, one of layout 4 by
     the whole lock hash, and one transaction can do both; the merged party's item deltas are
     summed per item (a name it gave up and received nets to nothing). A prefix that begins two
     named whole hashes is an error naming both (a 2^-160 event)
   - A named `LockPrefix` matching exactly ONE cell owner's first 20 bytes IS that owner: its item
     deltas and roles are attached there, not emitted as a second participant for one person
   - No match → a standalone participant with ckb_delta = used_delta = 0
   - Two or more matches → error with tx context. A 2^-160 event; if it ever fires it is a bug or
     an attack, and neither is something to guess about

5. Build per-participant deltas (sorted by ParticipantId):
   - ckb_delta = Σ output_capacity - Σ input_capacity
   - used_delta = Σ output_occupied - Σ input_occupied
   - Derive item_deltas from accumulated data:
     • UDT: compare output_amount and input_amount per type_script_hash, storing the exact
       absolute difference plus its sign (kind=TOKEN)
     • Object/Identity: set comparison (input IDs vs output IDs → magnitude 1 + sign)
       (kind=OBJECT/IDENTITY)
   - Compute tags bitmask from item_deltas, protocol_actions, type_calls, lock_calls

6. Wrap into single TxActions record with TX-level + per-participant data
```

### Classification Functions

**`classify_input()`**: Processes input cell type script.

- Matches code_hash against `CodeHashes` type_scripts lookup
- DAO: records deposit/withdraw flags for protocol detector consumption
- UDT: the consumed cell's amount by `consumed_udt_amount()` (see "UDT Amount Parsing" below)
- Spore: extract type args as the object ID
- DotBit: resolve the canonical 20-byte AccountCell ID
- BitCell: use the pre-parsed 32-byte identity ID retained with bulk/live-cell facts; legacy cells derive it from the full CKB-personalized account-name hash, while current cells use non-zero 32-byte type args
- DotCell: **nothing is collected per lock owner.** A `.cell` name's owner is a 20-byte lock-hash
  prefix in the cell's DATA, and every name cell carries the same Account Lock, so attributing the
  name to the lock of the cell would credit the protocol's own lock for every name that exists.
  `DotCellDetector` names the real parties instead (see "Named participants" below)
- Unrecognized: call `record_type_call()` → stored in `type_calls`

**`classify_output()`**: Processes output cell type script.

- DAO: data == `[0u8; 8]` → deposit; data decodes to non-zero deposit_block → withdraw request
- UDT: parse amount from output cell data
- Spore: extract type args as the object ID
- DotBit: parse the canonical 20-byte AccountCell ID
- BitCell: parse the versioned DidCellData/SporeData payload once and emit its independent 32-byte identity ID
- DotCell: nothing, for the same reason as the input side
- Unrecognized: call `record_type_call()`

**`emit_object_changes()`**: Set comparison for Object assets.

- ID in outputs only → `magnitude=1, negative=false`
- ID in both inputs and outputs → delta = 0 (not recorded)
- ID in inputs only → `magnitude=1, negative=true`

**`emit_identity_changes()`**: Same logic for Identity assets.

### `.cell` (DotCell) names

`.cell` is the one protocol whose ownership is not the lock of the cell that
holds it, so it is the one protocol whose Layer-2 deltas come from a detector
rather than from the per-owner cell scan.

`crates/indexer/src/db/writer/dotcell_detector.rs` diffs the name cells a
transaction consumes against the ones it creates, once, and that single
`Vec<DotCellTransition>` produces all four outputs — the Layer-3 action, the
named participants, the collection `AssetAction` and the per-item feed entry —
so the two sync paths cannot disagree about what a transaction meant.

| `dotcell:*` action  | Collection `AssetAction` | Named participants                                                                                                              | Metadata beyond `label`/`name`/`id`/`changes` |
| ------------------- | ------------------------ | ------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------- |
| `register`          | Mint                     | owner `+1` (`owner_to`), and the manager it assigns                                                                             | `to`, `manager`, `expiry`                     |
| `register_subname`  | Mint                     | same                                                                                                                            | `+ parentId`                                  |
| `transfer`          | Transfer                 | previous owner `-1`, new owner `+1`                                                                                             | `from`, `to`                                  |
| `list`              | Update                   | seller `-1`, the Sale Lock instance `+1`                                                                                        | `from`, `to`, `seller`, `price`               |
| `cancel_sale`       | Update                   | Sale Lock instance `-1`, seller `+1`                                                                                            | `from`, `to`, `seller`, `price`               |
| `buy`               | Transfer                 | Sale Lock instance `-1`, buyer `+1` (the seller is paid in a cell of their own, so it is a LOCK participant with no item delta) | `from`, `to`, `buyer`, `seller`, `price`      |
| `renew`             | Renew                    | none                                                                                                                            | `expiryFrom`, `expiryTo`                      |
| `edit_records`      | Update                   | none                                                                                                                            | —                                             |
| `edit_manager`      | Update                   | new manager, role `manager_to`, NO item delta                                                                                   | `managerFrom`, `managerTo`                    |
| `touch`             | Update                   | none                                                                                                                            | —                                             |
| `first_byte_change` | Update                   | none (only the data's first byte changed: its layout, its high bit or both; not observed)                                       | —                                             |
| `recycle`           | Recycle                  | owner `-1`                                                                                                                      | `from`                                        |
| `takeover`          | Mint                     | previous owner `-1`, new owner `+1`                                                                                             | `from`, `to`                                  |
| `ring_relink`       | Update (the neighbour)   | none                                                                                                                            | — (a neighbour nothing in the tx names)       |
| (ring root)         | — suppressed             | none                                                                                                                            | no action at all                              |
| (ring relink)       | Update (the neighbour)   | none                                                                                                                            | none: named in its relinker's `relinked`      |

Layer-2 deltas follow the name's owner field uniformly, with no special case
for the Sale Lock: while a name is listed the chain says a Sale Lock script
instance owns it, and that instance is a cell participant of the
list/buy/cancel transaction, so the general merge rule attaches the ±1 to it.

The owner and manager fields are as wide as the name's data layout stores them
(store layout 15, lane "protocol drift", V): the first 20 bytes of a lock hash
under layout 3 (first byte 0x03 or 0x83), the whole lock hash under layout 4
(0x04 or 0x84). Each party is named at that width (`LockPrefix`, `Lock`); a
listed layout 4 name's owner is the Sale Lock cell's whole script hash. Whether
the owner or the manager changed is `ParticipantId::is_same_party`, so a name
rewritten from layout 3 into layout 4 by its owner moves nobody. A
transition's `changes` lists the fields that changed (`owner`, `manager`,
`expiry`, `records`, `next`, in that order) and then the data's first byte:
`layout` when its layout changed, `high_bit` when its high bit did. The first
byte's changes never decide the action while a field changed (a renew from
0x84 to 0x04 is a renew, a relinked predecessor that loses the high bit is
still its registration's ring link); a rewrite of the first byte alone is
`first_byte_change`.

What the API answers of them (lane "protocol drift", V, second dispatch): a
party's metadata (`to`, `from`, `manager`, `seller`, `buyer`, `managerFrom`,
`managerTo`) is the stored id in hex, 40 digits under layout 3 and 64 under
layout 4; each row's participants answer a whole-hash party by that hash and its
lock's exact address, a prefix party by the one known lock it begins, and the
merged holder once. The API keeps no closed set of `dotcell` actions or change
words of its own: `first_byte_change`, `layout` and `high_bit` pass through the
transaction's activity, the name's and the collection's feeds and the tx-pool
mirror as the indexer recorded them (`api_dotcell_layouts`).

The collection feed entry is derived from the `dotcell:*` actions already
written to `CF_TX_ACTIONS`, by `build_dotcell_tx_activity_entry`, in both sync
paths — never from a create/consume pair, which would read a re-created name as
a Transfer. Its actions are what the transaction did to every name it touched
(`dotcell_name_changes`, the one reading the API's item and collection feeds
take: a name's own actions' coarse action, or an Update for a ring neighbour
the transaction rewrote, named by a registration or recycle or recorded as an
unattributed `ring_relink`), each once, in the enum's order (store layout 14).
A transaction whose only `dotcell` action is a `ring_relink` has a row of its
own, the neighbour's Update.

### UDT Amount Parsing

For outputs, amounts are parsed directly from the cell's data via `UdtParser::parse_amount()`
(first 16 bytes as little-endian u128; shorter data holds none).

An input reaches the builder without its data. It brings the amount recorded when the cell was
created (`InputCellView.udt_amount`: the live path reads it from the cell's payload in the
append-only store, the bulk path from the live-cell slot, the pool mirror from the node's copy of
the cell) and the cell's data length (`InputCellView.data_size`). The two are read together by one
function, `consumed_udt_amount()` (the rule itself is `UdtParser::recorded_amount()`):

- a recorded amount is the amount;
- none recorded and data of 0 to 15 bytes: the cell holds none (an owner-mode cell, for one) and
  moves nothing of its owner's token position;
- none recorded and any other data size: the indexer lost the amount. It is an error naming the
  block, the transaction, the input, its out point and the data size, of one type on every path
  (`LostUdtAmountAt`), and it is never skipped or read as zero. What it means is each path's:
  - the bulk sync read the amount from its own in-memory facts, so the loss is the running
    build's: the run ends with the error;
  - the live path read it from the cell's stored payload, so the store was written by another
    rule (an older build past its layout stamp, a UDT pair set that grew without a new store
    layout) or is corrupted, and no retry or restart repairs it. The live batch commits nothing
    and is not retried; the error is rebuild-required (`lost_stored_udt_amount`), the indexer
    exits 78 and the supervisor does not start it again. The live token writer runs before the
    builder and refuses the same cell first whenever the batch reads the cell from the store (it
    reads a cell under a UDT pair by the same rule, with its token's row there or not): it stops
    the same way and names the same place (its caller, the UDT stage, adds the transaction that
    spends the cell). The builder is the one that meets the cell when the process still holds its
    amount in memory. The token writer also refuses a consumed cell that carries an amount, zero
    included, and whose token has no row, or the row of another standard than the cell's pair: a
    token has its row from its first cell that carries an amount on both sync paths, so the row is
    lost, and the stop is the same (`LostTokenRowAt`). Where the process still holds such a cell's
    amount in memory the writer's reader is not asked; the writer itself then meets the same fact,
    a token that moves in a batch which neither finds its row nor creates a cell of it that carries
    an amount, and refuses the same way, naming the token and the transaction that moves it;
  - the pool mirror records the pending transaction as failed, with the error's words.

---

## Storage Layer

**Files**: `crates/ckbadger-store/src/activity_ops.rs`, `keys.rs`, `batch.rs`

All activity storage is in the **domain store** (mutable, supports delete on rollback). Nothing in append-only.

### Column Families

| CF                                  | Key Size | Value                          | Purpose                                                          |
| ----------------------------------- | -------- | ------------------------------ | ---------------------------------------------------------------- |
| `CF_TX_ACTIONS`                     | 12 bytes | `StoredTxActions` (bincode)    | Per-tx actions record                                            |
| `CF_ADDR_TXS`                       | 44 bytes | `AddrTxValue` (bincode)        | Address → tx thin index with capacity change, tx flags, and tags |
| `CF_ADDR_TXS_BY_PREFIX`             | 32 bytes | `AddrTxValue` (bincode)        | Same index for a party NAMED by its 20-byte lock-hash prefix     |
| `CF_ADDR_PREFIX_STATS`              | 20 bytes | `AddrPrefixStats` (bincode)    | Per-prefix count of named participations without a cell          |
| `CF_OBJECT_COLLECTION_ACTIVITIES`   | 44 bytes | `Vec<AssetAction>` (bincode)   | Spore/mNFT collection feeds                                      |
| `CF_IDENTITY_COLLECTION_ACTIVITIES` | 44 bytes | `Vec<AssetAction>` (bincode)   | .bit AccountCell/.bit Cell/did:ckb collection feeds              |
| `CF_STATS_CHAIN` (prefixed)         | variable | `DailyActivityStats` (bincode) | Hourly/daily aggregation                                         |

**Note**: `CF_TX_ACTIONS` uses the RocksDB string `"activities"` (same physical column family name as the old `CF_ACTIVITIES`). The Rust constant was renamed for clarity.

`CF_TX_ACTIONS` is registered in `MEGA_WRITE_CFS` for large batch optimization.

### Key Encoding — CF_TX_ACTIONS

```
block_num_desc(8B BE) + tx_idx_desc(4B BE) = 12 bytes

block_num_desc = i64::MAX - block_num
tx_idx_desc   = i32::MAX - tx_idx
```

The key is the transaction's position; the value is `StoredTxActions` — what the transaction did
(protocol actions, type / lock calls, participants). Its hash, timestamp and cellbase flag are
`tx_index` at the position and its block hash is `block_headers` at the block, so readers complete
a page into `TxActions` with one `multi_get` on each (`activity_ops.rs`, `tx_actions_from_stored`).
A value of the earlier layout (which stored all of these) does not decode: re-sync required.

**Descending order**: Forward RocksDB iteration yields newest transactions first. This enables efficient "latest N" queries and reorg cleanup (the rolled-back blocks' rows are one contiguous key range at the front, removed with one range delete).

```rust
// keys.rs
pub fn encode_tx_actions_key(block_num: i64, tx_idx: i32) -> [u8; 12];
pub fn decode_stored_tx_actions_key(key: &[u8]) -> anyhow::Result<(i64, i32)>;
pub fn encode_tx_actions_seek_after_key(block_num: i64, tx_idx: i32) -> Vec<u8>;
```

The seek-after key is the row key plus one `0x00` byte, so a forward seek passes the row itself.

### Key Encoding — CF_ADDR_TXS

```
lock_hash(32B) + block_num_desc(8B BE) + tx_idx_desc(4B BE) = 44 bytes
```

**Prefix scan property**: Prefix by `lock_hash` lists all transactions for an address in descending order.
The transaction is its position (one row per position); `list_addr_txs_recent` resolves a page's
hashes through `tx_index` with one `multi_get`.

```rust
// keys.rs
pub fn encode_addr_tx_key(lock_hash: &[u8], block_num: i64, tx_idx: i32) -> Vec<u8>;
pub fn decode_addr_tx_key(key: &[u8]) -> anyhow::Result<([u8; 32], i64, i32)>;
pub fn encode_addr_tx_seek_after_key(lock_hash: &[u8], block_num: i64, tx_idx: i32) -> Vec<u8>;
```

### Key Encoding — CF_ADDR_TXS_BY_PREFIX

```
lock_hash_prefix(20B) + block_num_desc(8B BE) + tx_idx_desc(4B BE) = 32 bytes
```

A separate fixed-width CF rather than a tag byte on `CF_ADDR_TXS`: `ADDR_TX_KEY_SIZE` and every
length assert on the full-hash index stay exact, and the descending position suffix is reused
verbatim from `encode_addr_tx_key`, so the two indexes can never drift in ordering.

### Row Derivation — one source

`crates/indexer/src/db/writer/participant_rows.rs::addr_tx_rows(&TxActions, &[ParticipantIo])` is
the ONLY derivation of `addr_txs` / `addr_txs_by_prefix` rows. Live sync, bulk build and the API's
tx-pool mirror all call it; there is no second cell-walking derivation left to disagree with it.
`ParticipantIo { has_inputs, has_outputs }` travels beside the participants and is never
persisted — it is what the emitter needs to pick `AddrTxValue`'s tx_type.

`AddrTxValue::new`'s `(has_inputs, has_outputs) == (false, false)` arm is `TX_TYPE_NAMED`
(`tx_type_str() == "named"`), reachable only by a party holding no cell.

`standalone_prefixes()` returns the prefixes of participants with no cell — exactly the
participations `addr_balance.txs_count` cannot see, and therefore exactly what
`CF_ADDR_PREFIX_STATS` counts.

### Key Encoding — Collection Activities

```
collection_id(32B padded) + block_num_desc(8B) + tx_idx_desc(4B) = 44 bytes
```

The value is the row's actions only; readers complete a page into `ObjectCollectionActivityEntry`
(tx hash and timestamp from `tx_index`, block hash from `block_headers`, one `multi_get` each).

### Value Encoding

All values use `bincode::serialize()` — compact binary, fast to serialize/deserialize.

### Query Operations

**`list_tx_actions_recent(limit, cursor)`**: Forward scan on `CF_TX_ACTIONS`, returns newest `TxActions` records first.

**`get_latest_activities(limit)`**: Scans `CF_TX_ACTIONS` and returns exactly the `limit` newest `TxActions` records (fewer only where the chain holds fewer), `limit` in `1..=LATEST_ACTIVITIES_MAX` (256); any other limit is an error. `activities` holds no cellbase row, so one found is an error. `GET /activities/latest` reads it (the home feed asks 256; the socket's push of the newest reads 8).

**`list_activities(lock_hash, limit, cursor, filter)`**: Scans the address index, multi-gets `TxActions` from `CF_TX_ACTIONS`, applies filter via `matches_activity_filter()`.

**`list_addr_txs_recent(lock_hash, limit, cursor)`**: A descending merge of two scans —
`CF_ADDR_TXS[lock_hash]` and `CF_ADDR_TXS_BY_PREFIX[lock_hash[..20]]`. The same `(block, tx_idx)`
cursor seeks both. A (party, tx) pair reaches exactly one of the two because the builder's merge
pass already unified same-tx appearances, so the same position in both is reported as the upstream
invariant violation it is, never deduped away.

**`address_tx_count(lock_hash)`**: `addr_balance.txs_count + addr_prefix_stats[lock_hash[..20]].txs_count`.
The ONE place the two are summed; every consumer calls it.

**`resolve_lock_hash_prefix(prefix20)`**: Prefix-seeks `CF_LOCK_SCRIPTS` (written once per lock
ever seen, never deleted). 0 hits → unresolved, 1 → the party, ≥2 → an error naming both hashes.

**`get_tx_actions(block_num, tx_idx, tx_hash)`**: Point lookup of a single `TxActions` record.

### Write Operations

```rust
// batch.rs
StoreBatch::put_tx_actions(&mut self, actions: &TxActions)
StoreBatch::put_addr_tx(
    &mut self,
    lock_hash: &[u8],
    block_num: i64,
    tx_idx: i32,
    tx_hash: &[u8],
    value: &AddrTxValue,
)
StoreBatch::put_addr_tx_by_prefix(
    &mut self,
    prefix: &[u8],        // exactly 20 bytes
    block_num: i64,
    tx_idx: i32,
    tx_hash: &[u8],
    value: &AddrTxValue,
)
StoreBatch::put_addr_prefix_stats(&mut self, prefix: &[u8], stats: &AddrPrefixStats)
```

`CF_ADDR_PREFIX_STATS` is written per block: `stage_addr_prefix_tx_counts` writes each prefix's
counter in the scope of every block that adds to it, with its value at the end of that block, so
the block journal restores it at any block of a multi-block live batch, like
`addr_balance.txs_count` (`docs/prompts/REORG_HANDLING.md` → Rollback Mechanisms).

### Activity Filter Matching

```rust
// activity_ops.rs
pub fn matches_activity_filter(
    actions: &TxActions,
    lock_hash: &[u8],
    filter: Option<&str>,
) -> bool
```

The address index first rejects non-matching rows from `AddrTxValue.tags`, avoiding unnecessary
`CF_TX_ACTIONS` reads. Surviving rows are validated against the matching participant's tags and,
for `protocol:<name>`, the transaction's protocol actions:

| Filter               | Condition                                                                     |
| -------------------- | ----------------------------------------------------------------------------- |
| `"ckb"`              | Tags has none of TOKEN, OBJECT, IDENTITY, DAO, PROTOCOL, TYPE_CALL, LOCK_CALL |
| `"token"`            | `tags & TAG_TOKEN != 0`                                                       |
| `"nft"` / `"object"` | `tags & TAG_OBJECT != 0`                                                      |
| `"identity"`         | `tags & TAG_IDENTITY != 0`                                                    |
| `"dao"`              | `tags & TAG_DAO != 0`                                                         |
| `"type_call"`        | `tags & TAG_TYPE_CALL != 0`                                                   |
| `"lock_call"`        | `tags & TAG_LOCK_CALL != 0`                                                   |
| `"protocol:*"`       | `tags & TAG_PROTOCOL != 0` AND protocol_actions matches protocol name         |
| `None` / `"all"`     | Always matches                                                                |

---

## API Layer

**File**: `crates/api/src/routes/activities.rs`

### Endpoints

**`GET /addresses/{addr}/activities`** — Per-address activity feed with pagination and filtering.

Query parameters:

- `limit` (default: 20)
- `cursor` — format: `"block_num:tx_idx"`, e.g., `"1234567:3"`
- `filter` — one of: `all`, `ckb`, `token`, `object`, `identity`, `dao`, `type_call`,
  `lock_call`, `protocol:<name>`

Response: `CursorPaginatedResponse<ActivityResponse>` with `data`, optional `total`, `limit`,
`nextCursor`, and `hasMore`.

**`GET /activities`** — Cursor-paginated global activity feed.

Query parameters:

- `limit` (default: 20, max: 100)
- `cursor` — format: `"block_num:tx_idx"`
- `filter` — one of: `all`, `ckb`, `token`, `object`, `identity`, `dao`, `script`, `protocol`

Response: `CursorPaginatedResponse<GlobalActivityResponse>`.

**`GET /activities/latest`** — Global latest-activities feed (homepage).

Query parameters:

- `limit` (default: 8, 1 to 256; any other limit is refused with 400, never clamped). The home
  feed reads 256 and folds them into at most eight rows (`LATEST_ACTIVITIES_MAX` in
  `crates/ckbadger-store/src/activity_ops.rs` states the measure behind the bound).

Response: `Vec<GlobalActivityResponse>` with per-participant data.

### Response Types

```rust
/// Per-address activity response — shows one participant's view of a transaction.
pub struct ActivityResponse {
    pub tx_hash: String,
    pub block_number: i64,
    pub tx_index: i32,
    pub timestamp: String,
    // This participant's Layer 1
    pub ckb_delta: String,          // String for i128 precision
    pub used_delta: String,
    pub is_cellbase: bool,
    // This participant's Layer 2
    pub item_deltas: Vec<ItemDeltaResponse>,
    // TX-level Layer 3
    pub type_calls: Vec<TypeCallResponse>,
    pub lock_calls: Vec<LockCallResponse>,
    pub protocol_actions: Vec<ProtocolActionResponse>,
    // Other participants (CKB addresses)
    pub participants: Vec<String>,
    pub tags: u16,
}

/// Global activity response — shows all participants in a transaction.
pub struct GlobalActivityResponse {
    pub tx_hash: String,
    pub block_number: i64,
    pub tx_index: i32,
    pub timestamp: String,
    pub is_cellbase: bool,
    // TX-level Layer 3
    pub protocol_actions: Vec<ProtocolActionResponse>,
    pub type_calls: Vec<TypeCallResponse>,
    pub lock_calls: Vec<LockCallResponse>,
    // All participants with their per-participant data
    pub participants: Vec<ParticipantResponse>,
}

/// A single participant within a global activity response.
pub struct ParticipantResponse {
    pub address: String,
    pub ckb_delta: String,
    pub used_delta: String,
    pub item_deltas: Vec<ItemDeltaResponse>,
    pub tags: u16,
}
```

**`ItemDeltaResponse`** is a tagged enum serialized with `#[serde(tag = "kind")]`:

- `"token"` — `typeScriptHash`, `delta`, `symbol`, `decimals`
- `"object"` — `objectId`, `delta` (+1/-1)
- `"identity"` — `identityId`, `delta` (+1/-1)

```rust
pub struct TypeCallResponse {
    pub type_code_hash: String,
    pub type_hash_type: String,
    pub type_args: String,
    pub script_hash: String,        // Computed from code_hash + hash_type + args
    pub script_name: Option<String>,    // Resolved from ScriptInfo DB
}

pub struct LockCallResponse {
    pub lock_code_hash: String,
    pub lock_hash_type: String,
    pub lock_args: String,
    pub script_hash: String,        // Computed from code_hash + hash_type + args
    pub script_name: Option<String>,    // Resolved from ScriptInfo DB
    pub decoded: Option<Value>,     // Decoded args (e.g., RGB++ btcTxid)
}

pub struct ProtocolActionResponse {
    pub protocol: String,           // e.g., "rgbpp", "dao"
    pub action: String,             // e.g., "leap_to_ckb", "deposit"
    pub metadata: Value,            // Protocol-specific details
}
```

### Lock Args Decoder Registry

Which lock's args decode how is scripts-registry data: a `docs/metadata/scripts/<slug>.toml` entry
declares `[lock_args]` (validated by `crates/indexer/build.rs`, served by code hash through
`ckbadger_indexer::parser::registry::SCRIPT_LAYOUTS`). The one `decode_lock_args` (activity lock
calls and the transaction detail's `lockArgsDecoded`) reads it; route code holds no code-hash table.
An entry declares exactly one of:

- `codec = "<name>"` — a layout implemented in `activities.rs` from its spec (flag-driven optional
  fields, variable tails).
- `fields = [{ name, bytes, equals? }, …]` — a fixed field layout; the decoded object is
  `{"lock": "<slug>", "<name>": "0x…", …}`; the args must be exactly the layout's total length.

The shape of on-chain lock args is not an indexer invariant: args that do not fit their layout (either
kind) leave the decoded value `null` and state why — `decodeError` on a lock call,
`lockArgsDecodeError` on a transaction detail input / output, e.g. `"JoyID: args are 23 bytes, layout
subType(2) + pubkeyHash(20) expects 22"`. The response is still a 200. A lock with no registry layout
has neither a value nor a reason.

| Lock Script         | Layout                                             | Decoder Output                                                     |
| ------------------- | -------------------------------------------------- | ------------------------------------------------------------------ |
| Default Lock        | codec `secp256k1_blake160`                         | `{"lock": "secp256k1_blake160", "pubkeyHash": "0x…"}`              |
| Default Multisig    | codec `multisig`                                   | `{"lock": "multisig", "multisigScriptHash": "0x…", "since"?}`      |
| Anyone-Can-Pay      | codec `anyone_can_pay`                             | `{"lock": "anyone_can_pay", "pubkeyHash", minimum exponents?}`     |
| Omnilock            | codec `omnilock`                                   | `{"lock": "omnilock", "authFlag", "authKind", …}`                  |
| RGB++ Lock          | codec `rgbpp`                                      | `{"protocol": "rgbpp", "btcTxid": "...", "outIndex": N}`           |
| BTC Time Lock       | codec `btc_time_lock`                              | `{"protocol": "rgbpp", "action": "btcTimeLock", "btcTxid": "..."}` |
| Fiber locks         | codecs `fiber_funding`, `fiber_commitment`         | `{"protocol": "fiber", "action": …}`                               |
| UTXOSwap Intent     | codec `utxoswap_intent`                            | `{"protocol": "utxoswap", …}`                                      |
| JoyID               | fields `subType(2) + pubkeyHash(20)`               | `{"lock": "joyid", "subType": "0x0001", "pubkeyHash": "0x…"}`      |
| Nervape Shadow Lock | fields `prefix(1) + hash(32)` (raw, uninterpreted) | `{"lock": "shadow-lock", "prefix": "0x07", "hash": "0x…"}`         |

**RGB++ decoder**: args[0..4] = out_index (u32 LE), args[4..36] = btc_txid (32 bytes LE, reversed for display). Minimum 36 bytes.

**BTC Time Lock decoder**: btc_txid is the last 32 bytes of args (matching `RgbppParser::extract_btc_txid_from_btc_time_lock_args` in the indexer). Minimum 36 bytes.

### Canonical by construction

Every activity row is keyed by its transaction's position, and the rollback removes the rows of
every block it removes in the same commit (`CF_TX_ACTIONS` by block range, the address and
collection rows through the block journal). A row the API reads is therefore canonical; there is no
per-entry canonicality check and nothing to drop. What the API does check fails loudly:

- the one batched completion of a page (`tx_index` for every position, `block_headers` for every
  block) errors on a position without a `tx_index` row or a block without a header;
- an address row (`addr_txs` / `addr_txs_by_prefix`) of a non-cellbase transaction without an
  `activities` row is an error;
- a transaction in which the address takes no part (a stale address row) is an error naming the
  address and the position (`CkbadgerStore::matches_activity_filter`), never a row to skip.

`list_canonical_activities_page()` scans the address's positions in chunks of at least 128, drops
the ones whose tag bitmap cannot match the filter before any read, completes the survivors with one
read of each kind per chunk, and continues until `limit` entries are found or the address runs
out.

### Script Info Resolution

Script names are the registry's labels of each script's pair (code hash, hash type), read from
`script_info` by the pair and cached per request:

```rust
fn cached_script_name(store, cache, code_hash, hash_type) -> anyhow::Result<Option<String>>
```

The cache avoids repeated DB lookups for the same pair within a single API request. Used for both
type call and lock call name resolution. A pair the registry does not name has no name, whatever
the code hash is named by another hash type.

---

## Frontend Layer

### Activity Classification

**File**: `frontend/lib/activity-classify.ts`

The frontend classifies each global activity for display purposes. Classification uses the tags bitmask from participants and inspects protocol_actions for DAO sub-types:

```typescript
type ActivityType =
  | 'daoDeposit'
  | 'daoWithdrawRequest'
  | 'daoWithdrawComplete'
  | 'token'
  | 'object'
  | 'identity'
  | 'protocolAction'
  | 'typeCall'
  | 'ckbTransfer';

interface ClassifiedActivity {
  displayType: ActivityType;
  activity: GlobalActivity;
  primaryProtocolAction: ActivityProtocolAction | null;
  primaryItemDelta: ItemDelta | null;
  primaryTypeCall: ActivityTypeCall | null;
  primaryLockCall: ActivityLockCall | null;
}
```

**Priority order** (highest to lowest):

1. DAO protocol actions (deposit, withdraw_request, withdraw_complete) — checked via `protocol_actions` with `protocol === 'dao'`
2. Other protocol actions (`protocol_actions` non-empty)
3. Token item deltas (`TAG_TOKEN` in combined tags)
4. Object item deltas (`TAG_OBJECT` in combined tags)
5. Identity item deltas (`TAG_IDENTITY` in combined tags)
6. Type calls (unrecognized type scripts)
7. CKB transfer (fallback)

The `primaryItemDelta` is the first item delta found across all participants. The `primaryTypeCall` is the first type call (if any). The `primaryLockCall` is always the first lock call (if any). These are used for the homepage stream display where only one badge per activity is shown.

### Frontend Types

```typescript
// frontend/lib/api.ts

type ItemDelta =
  | { kind: 'token'; typeScriptHash: string; delta: string; symbol?: string; decimals?: number }
  | { kind: 'object'; objectId: string; delta: number }
  | { kind: 'identity'; identityId: string; delta: number };

interface Activity {
  txHash: string;
  blockNumber: number;
  txIndex: number;
  timestamp: string;
  ckbDelta: string;
  usedDelta: string;
  isCellbase: boolean;
  itemDeltas: ItemDelta[];
  typeCalls: ActivityTypeCall[];
  lockCalls: ActivityLockCall[];
  protocolActions: ActivityProtocolAction[];
  participants: string[]; // CKB addresses of other participants
  tags: number; // Bitmask
}

interface ParticipantInfo {
  address: string;
  ckbDelta: string;
  usedDelta: string;
  itemDeltas: ItemDelta[];
  tags: number;
}

interface GlobalActivity {
  txHash: string;
  blockNumber: number;
  txIndex: number;
  timestamp: string;
  isCellbase: boolean;
  protocolActions: ActivityProtocolAction[];
  typeCalls: ActivityTypeCall[];
  lockCalls: ActivityLockCall[];
  participants: ParticipantInfo[];
}
```

### Homepage Rendering — Latest Activities

**File**: `frontend/components/latest-activities.tsx`

The `LatestActivities` component fetches via `api.getLatestActivities(32)` with 10s polling. Each activity is classified and rendered as a `StreamItem` component based on its type:

- `StreamItemCkbTransfer` — CKB amount delta with jade/red coloring + optional `LockCallBadge`
- `StreamItemDaoDeposit` / `StreamItemDaoWithdrawRequest` / `StreamItemDaoWithdrawComplete` — Gold-colored DAO badge
- `StreamItemToken` — Pink/magenta token transfer with symbol + optional `LockCallBadge`
- `StreamItemObject` — Lavender object badge with link to detail page
- `StreamItemIdentity` — Aqua identity badge with link to detail page
- `StreamItemTypeCall` — Amber type call with function-call syntax (`TypeCallExpr`)
- `StreamItemProtocolAction` — Violet protocol action with protocol name + lock call expression (`LockCallExpr`)

Each stream item shows: badge + label (left), timestamp (right), address link (left), value/delta (right).

New items animate in with a glow/bounce effect tracked via `newItemKeys` state. Max visible items: 20 (`MAX_STREAM_ITEMS`).

### Address Page Rendering — Activity Event Rows

**File**: `frontend/components/activity-event-row.tsx`

The `ActivityEventGroup` component renders all events for a single transaction as a group. Unlike the homepage (one badge per activity), the address page shows ALL item deltas, type calls, lock calls, and the CKB delta as separate sub-rows within one tx group.

**Layout:**

- **Narrow** (<md): Stacked card with tx hash, block number, time, and events
- **Wide** (>=md): Grid cells with 4 columns: tx info, badge, value, time

The CKB event is always the last sub-row. A single tx group may show: DAO Protocol Action + Token Transfer + Type Call + Lock Call + CKB Transfer — all as separate rows.

### Color Scheme

| Activity Type   | Color           | Icon |
| --------------- | --------------- | ---- |
| DAO             | `text-gold`     | ◆    |
| Token           | `text-pink`     | ◈    |
| Spore/Object    | `text-lavender` | ✦    |
| Identity        | `text-aqua`     | ✶    |
| Type call       | `text-amber`    | ⚙    |
| Lock call       | `text-violet`   | ⚡   |
| Protocol action | `text-violet`   | ⚡   |
| CKB transfer    | `text-jade`     | ↗    |
| Coinbase        | `text-gold`     | ★    |

### TypeCallExpr Component

Renders a type call in function-call syntax:

```
ScriptName(0xargs...)
```

Where `ScriptName` is a link to the script detail page (resolved from `scriptName` or formatted from hash_type + code_hash prefix). The args are truncated.

### LockCallExpr Component

Renders a lock call in function-call syntax, same visual pattern as `TypeCallExpr`:

```
LockName(0xargs...)
```

Where `LockName` is a link to the script detail page (resolved from `scriptName` or formatted from hash_type + code_hash prefix).

### LockCallBadge Component

Compact uppercase pill showing protocol name or lock script name. Used inline on `StreamItemCkbTransfer` and `StreamItemToken` to indicate lock script involvement without being the primary classification.

---

## Pipeline Integration

### Bulk Sync Path

**Files**: `crates/indexer/src/sync/bulk_build/mod.rs`,
`crates/indexer/src/sync/bulk_build/materialize.rs`

During fresh-store bulk build:

1. Resolve input facts from `LiveCellOwner` and construct `TxView` values.
2. Call the same `build_tx_actions_for_block()` function and protocol detectors as live sync.
3. Emit non-cellbase `TxActions`, collection activity rows, and thin `addr_tx` indexes as Class A
   history rows.
4. Accumulate activity buckets in transaction order and seal them only at the CKB
   median-time-past watermark.
5. Stream encoded rows through bounded domain batches; bulk mode does not create an undo journal.

### Live Sync Path

**File**: `crates/indexer/src/sync/batch.rs`

During live sync, activities are written through the activity pass's row writers, in each block's
scope of the live batch:

1. Same `build_tx_actions_for_block()` call with protocol detectors
2. Same stats accumulation
3. `put_tx_actions()` via `sync::undo::put_tx_actions()` — the `activities` row (`RangeByBlock`:
   a rollback range-deletes it, nothing is journaled) and its `tx_actions_by_bucket` row (journaled)
4. `put_addr_tx()` via `sync::undo::put_addr_tx()` — the `addr_txs` row (journaled)

The helpers in `sync/undo.rs` wrap `StoreBatch` writes in the caller's block scope
(`StoreBatch::at`), so the live batch's block journal records the rows they create.

---

## Reorg Handling

**File**: `crates/ckbadger-store/src/reorg_ops.rs` (`rollback_to_block`; see
`docs/prompts/REORG_HANDLING.md` → Rollback Mechanisms)

Activity rows are removed by the one rollback, the block journal — no ghost entries, no canonical
filtering needed, no scan.

### Rollback

- `CF_TX_ACTIONS` is `RangeByBlock`: its keys open with the block number descending, so the
  rolled-back blocks' rows are one contiguous range at the front of the CF, removed with one range
  delete.
- `CF_ADDR_TXS`, `CF_ADDR_TXS_BY_PREFIX`, `CF_TX_ACTIONS_BY_BUCKET`,
  `CF_OBJECT_COLLECTION_ACTIVITIES`, `CF_IDENTITY_COLLECTION_ACTIVITIES` and the counters beside
  them (`addr_prefix_stats`, `collection_activity_daily`, the collection aggregates' activity
  counts, the activity stats buckets) are `Journal`-class: each row was written in its block's
  scope, so its journal entry deletes a row the rolled-back block created and writes back the value
  a row had before it.

### Key Invariants

- Keys in descending block_num order make the rolled-back `CF_TX_ACTIONS` rows one range
- After rollback, the domain store contains only canonical entries — no secondary cleanup needed
- The API serves a pinned read view (`crates/ckbadger-store/src/read_view.rs`), so a page never
  mixes rows from before and after a rollback commit

---

## Statistics Aggregation

**File**: `crates/indexer/src/db/writer/statistics.rs`

Activity stats are accumulated per-transaction from `TxActions` and aggregated at two time granularities.

### Classification for Stats

```rust
// crates/ckbadger-store/src/types.rs (statistics.rs wraps it for the sync paths)
pub fn accumulate_from_tx_actions(&mut self, tx: ClassifiedTxActions<&TxActions>)
```

Each transaction is classified once, by `ClassifiedTxActions::classify` (`classify_global_bucket`),
where its sync path writes it: live sync per transaction of a block, bulk build in
`build_history_rows_for_block`. The same value writes its `CF_TX_ACTIONS_BY_BUCKET` row and is
accumulated here; the API's rolling 24 h window classifies each transaction it reads the same way.

1. **Cellbase** (no bucket) — `coinbase_count += 1`, and nothing else
2. **Every other transaction** — `kind_counts[bucket] += 1`, the one kind the global filter lists it
   under. Precedence (`docs/STORE_SCHEMA.md` → `tx_actions_by_bucket`): a `dao` action → DAO; a
   `dotbit` / `dotcell` action → Identity; any other protocol action → Protocol; then the
   participants' tags DAO, token, object, identity; then type / lock script calls → Script; else CKB.

The classifier is total, so there is no fallback kind: the kinds of a bucket sum to its
non-cellbase transactions. Beside the kinds, every non-cellbase transaction adds its
`total_ckb_moved`, one `script_counts` entry per type and lock call, and one
`protocol_action_counts` entry per protocol action.

The address feed's filter (below) is a different question and keeps its own rule: it asks what this
transaction did **for one participant** (that participant's tags), so one transaction can match
several of an address's filters, while the global kinds partition transactions.

### Additional Metrics

- **`total_ckb_moved`**: Sum of the positive participant `ckb_delta`s of non-cellbase transactions (u128)
- **`unique_address_count`**: Distinct lock_hashes per day/hour (computed from HashSet of `[u8; 32]`).
  **`Lock` participants only.** One address can appear in the same bucket under both identities,
  so counting the prefix form too would double-count it; and being named by a protocol is not that
  address's own activity. The write paths match the variant explicitly rather than filtering on a
  32-byte length.
- **`script_counts`**: Per-code_hash activity counts (hex string keys → u32 counts)
- **`protocol_action_counts`**: Per-action counts keyed as `protocol:action` (for example,
  `"rgbpp:leap_to_ckb" => 5`, `"dao:deposit" => 12`)

### Storage

- **Daily**: Key prefix `0x1D` + `YYYYMMDD` in `CF_STATS_CHAIN`
- **Hourly**: Key prefix `0x1E` + `YYYYMMDDHH` in `CF_STATS_CHAIN`
- **Value**: `DailyActivityStats::encode` — the layout tag `ACTIVITY_STATS_LAYOUT` (u32
  `0xAC710002`) then the row (bincode); `DailyActivityStats::decode` (strict) refuses any other
  layout with "written by an older layout, re-sync from genesis"
- **Unique addresses**: one empty row per address of a bucket (`0x26` daily / `0x27` hourly +
  bucket + lock hash), kept only while a block can still reach the bucket. Live sync writes the row
  of each address new to a bucket in its block's scope, raising the bucket's
  `unique_address_count` by one; live batches delete the rows of the buckets behind the rollback
  coverage floor, one bucket a batch, oldest first (journaled), and move the cursor
  `activity_addr_row_floor`, the first hour whose rows are kept. Bulk build keeps a bucket's set in
  memory until the bucket seals and
  writes rows only for the buckets still open at the handoff. The retired `0x23` / `0x24` blobs
  are not written (`docs/STORE_SCHEMA.md` → `stats_chain` activity address rows)

Live-sync stats are accumulated per block and merged into the block's day and hour buckets, on top
of the rows the previous block left, with `BatchWriter::update_activity_bucket_stats`, because a
day or hour can span multiple blocks and batches. Fresh-store bulk build instead seals completed
buckets at its running-maximum chain-time watermark and writes each sealed aggregate once.

### API Endpoints

- **`GET /stats/daily-activities`** — Each complete day's `activityCount` (its non-cellbase
  transactions, the sum of `kindCounts`), `kindCounts` (keys = the global filter's values),
  `coinbaseCount`, `uniqueAddressCount`, `totalCkbMoved`, `scriptCounts` and `protocolActionCounts`
- **`GET /stats/activity-summary-24h`** — The same counts over the exact rolling 24 h chain-time
  window, accumulated from the window's `activities` rows through the same classification. A
  cellbase has no `activities` row, so the window's `coinbaseCount` is its canonical blocks, one
  cellbase each, read at each block's `tx_index` position 0 (a block without that row, or whose
  position 0 is no cellbase, is an error); a block leaving the window takes its cellbase with it,
  and a reorg rebuilds the window

---

## Protocol Grouping

Protocol identification is handled by Layer 3 `ProtocolDetector` implementations in the indexer. Each detector recognizes protocol-specific script patterns and emits `ProtocolAction` entries.

Active detectors:

- **RgbppDetector** — RGB++ leap/transfer actions via lock script transitions
- **FiberDetector** — Fiber Network cells, statelessly: one action per Fiber-role input in input order (`force_close` / `channel_close` for a funding cell, `commitment_revocation` / `settlement` for a commitment cell; the first Fiber input owns the transaction's first commitment output) and one `channel_open` per funding output, each naming its cell's out point (`channelOutpoint`, `commitmentOutpoint`, `oldCommitmentOutpoint` / `newCommitmentOutpoint`); the API resolves the channel an action belongs to when it reads it (`fiberChannel`). The channel rows follow another rule, the first TRACKED Fiber input owns the output (`db::writer::fiber_tx`), and the channel row is the store's reading. Both rules are kept (re-sync round B, round 2, R1); they differ only when an untracked commitment-lock cell is spent ahead of a tracked Fiber input in a transaction with a commitment output: ahead of a funding cell, the row reads `commitment_revocation` (the untracked cell, no channel) and `channel_close` while the store holds that channel force closed into the output; ahead of a tracked commitment cell, the row reads `commitment_revocation` and `settlement` while the store rotates that channel to the output
- **StableppDetector** — Stable++ CDP vault lifecycle (open_vault/borrow/repay/close_vault/liquidation/redemption)
- **UtxoSwapDetector** — UTXOSwap intent lifecycle (`*_submitted` / `*_settled` for swap, add_liquidity, remove_liquidity) from Intent Lock cell transitions

**DAO protocol actions** (deposit, withdraw_request, withdraw_complete) are emitted directly by
the activity builder during the build phase, not by a separate `ProtocolDetector`
implementation. `AssetKind::Dao` is derived from the shared `ProtocolRegistry`.

### Action deduplication

A detector re-derives the same tx-level event once per participating owner, so
detector-derived actions are deduped by `(protocol, action, metadata_raw)`
(`dedup_protocol_actions()`).

Per-cell DAO actions bypass dedup entirely: they are emitted once per cell and
legitimately repeat within one transaction — one tx creating six equal-capacity
DAO deposits for the same lock must keep all six `dao:deposit` actions.

Protocol identification comes from the shared `ProtocolRegistry` built from
`docs/metadata/scripts/*.toml`; there is no separate runtime protocol-grouping file.

---

## File Reference

### Core Data Structures

| File                                 | Content                                                                                                                      |
| ------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------- |
| `crates/ckbadger-store/src/types.rs` | TxActions, ParticipantDelta, ItemDelta, TypeCallEntry, LockCallEntry, ProtocolAction, DailyActivityStats, tag/kind constants |

### Activity Builder

| File                                                | Content                                                                                                                              |
| --------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------ |
| `crates/indexer/src/db/writer/activities.rs`        | build_tx_actions_for_block(), registry-derived CodeHashes, classify_input/output, emit object/identity changes, DAO protocol actions |
| `crates/indexer/src/db/writer/rgbpp_detector.rs`    | RgbppDetector: ProtocolDetector impl (leap_to_ckb, leap_to_btc, transfer, btc_time_locked, receive)                                  |
| `crates/indexer/src/db/writer/fiber_detector.rs`    | FiberDetector: ProtocolDetector impl, one stateless action per Fiber cell (`fiber_tx::FiberTxShape`)                                 |
| `crates/indexer/src/db/writer/stablepp_detector.rs` | StableppDetector: ProtocolDetector impl (open_vault, borrow, repay, close_vault, adjust, liquidation, redemption)                    |
| `crates/indexer/src/db/writer/utxoswap_detector.rs` | UtxoSwapDetector: ProtocolDetector impl (swap/add_liquidity/remove_liquidity, each `_submitted` and `_settled`)                      |
| `crates/indexer/src/parser/registry.rs`             | Fail-fast ProtocolRegistry built from bundled mainnet/testnet script metadata                                                        |
| `crates/indexer/build.rs`                           | Bundles token/script metadata and additional non-deprecated UDT-category deployments                                                 |

### Storage

| File                                        | Content                                                               |
| ------------------------------------------- | --------------------------------------------------------------------- |
| `crates/ckbadger-store/src/activity_ops.rs` | list_activities(), get_latest_activities(), matches_activity_filter() |
| `crates/ckbadger-store/src/keys.rs`         | Key encoding/decoding for CF_TX_ACTIONS (12B), CF_ADDR_TXS (44B)      |
| `crates/ckbadger-store/src/batch.rs`        | put_tx_actions(), put_addr_tx()                                       |
| `crates/ckbadger-store/src/reorg_ops.rs`    | The rollback (range delete of `CF_TX_ACTIONS`, journal write-back)    |

### API

| File                                  | Content                                                                                         |
| ------------------------------------- | ----------------------------------------------------------------------------------------------- |
| `crates/api/src/routes/activities.rs` | Endpoints, response types, page completion, `decode_lock_args` (registry `[lock_args]` layouts) |

### Statistics

| File                                         | Content                                                       |
| -------------------------------------------- | ------------------------------------------------------------- |
| `crates/indexer/src/db/writer/statistics.rs` | accumulate_tx_actions_stats(), update_activity_bucket_stats() |

### Frontend

| File                                         | Content                                                                                                                |
| -------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------- |
| `frontend/lib/api.ts`                        | ItemDelta, ActivityTypeCall, ActivityLockCall, ActivityProtocolAction, Activity, GlobalActivity, ParticipantInfo types |
| `frontend/lib/activity-classify.ts`          | classifyActivity(), ClassifiedActivity, ActivityType                                                                   |
| `frontend/components/latest-activities.tsx`  | Homepage stream: StreamItem\* components                                                                               |
| `frontend/components/activity-event-row.tsx` | Address page: ActivityEventGroup, TypeCallExpr, LockCallExpr, LockCallBadge                                            |

### Pipeline Integration

| File                                  | Content                                                        |
| ------------------------------------- | -------------------------------------------------------------- |
| `crates/indexer/src/sync/bulk_build/` | Fresh-store activity construction, rows, and sealed aggregates |
| `crates/indexer/src/sync/batch.rs`    | Live-sync activity writing                                     |
| `crates/indexer/src/sync/undo.rs`     | put_tx_actions/put_addr_tx live-write wrappers                 |

### Documentation

| File                              | Content                                         |
| --------------------------------- | ----------------------------------------------- |
| `docs/prompts/ACTIVITY_DESIGN.md` | Three-layer design specification and principles |
| `docs/STORE_SCHEMA.md`            | Column family reference                         |
| `docs/metadata/scripts/*.toml`    | Canonical protocol/script detection metadata    |
