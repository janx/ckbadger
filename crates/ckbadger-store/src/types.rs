//! Value types for all column families.
//!
//! All types use `bincode` serialization for compact binary storage.

use std::collections::BTreeMap;
use std::ops::Deref;

use bincode::Options;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

// ============================================
// Group A: Core cell data (ported from LiveCellStorage)
// ============================================

/// Canonical cell payload: the value of the append-only `cells` CF, keyed by
/// outpoint (layout v2, 2026-11-05).
///
/// Persisted only through [`Self::encode`] / [`Self::encode_into`] and read
/// only through [`Self::decode`]. The type deliberately implements neither
/// `Serialize` nor `Deserialize`, so no second codec (a plain
/// `bincode::serialize`, JSON, …) can write or read a payload.
///
/// The lock and type script hashes are not stored: [`Self::lock_script_hash`]
/// and [`Self::type_script_hash`] derive them from the script fields with the
/// workspace's one script-hash routine, [`ckbadger_common::script_hash`].
/// Neither is the occupied capacity: [`Self::occupied_capacity`] derives it
/// from the args and data lengths with the workspace's one occupied-capacity
/// routine, [`ckbadger_common::dao::occupied_capacity_shannons`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveCellInfo {
    pub capacity: i64,
    pub lock_code_hash: [u8; 32],
    pub lock_hash_type: i16,
    pub lock_args: Vec<u8>,
    /// The type script's code hash, hash type and args are all present or all
    /// absent: the payload's encode and decode refuse a partial type script
    /// ("type script is partial"), so a stored cell with a code hash always
    /// carries its hash type, and a site that reads a missing hash type as
    /// "not X" never meets a typed stored cell (resync fix round, logic NOTE
    /// N1).
    pub type_code_hash: Option<[u8; 32]>,
    pub type_hash_type: Option<i16>,
    pub type_args: Option<Vec<u8>>,
    pub data_size: i32,
    pub udt_amount: Option<u128>,
    pub data_hash: Option<[u8; 32]>,
}

/// Wire layout of [`LiveCellInfo`]: a serde remote definition, so the field
/// order here is the byte order and the compiler checks that it names every
/// field of the type. Encoded with [`cell_payload_codec`].
#[derive(Serialize, Deserialize)]
#[serde(remote = "LiveCellInfo")]
struct LiveCellInfoWire {
    capacity: i64,
    lock_code_hash: [u8; 32],
    lock_hash_type: i16,
    lock_args: Vec<u8>,
    type_code_hash: Option<[u8; 32]>,
    type_hash_type: Option<i16>,
    type_args: Option<Vec<u8>>,
    data_size: i32,
    udt_amount: Option<u128>,
    data_hash: Option<[u8; 32]>,
}

struct EncodeLiveCellInfo<'a>(&'a LiveCellInfo);

impl Serialize for EncodeLiveCellInfo<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        LiveCellInfoWire::serialize(self.0, serializer)
    }
}

struct DecodeLiveCellInfo(LiveCellInfo);

impl<'de> Deserialize<'de> for DecodeLiveCellInfo {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        LiveCellInfoWire::deserialize(deserializer).map(Self)
    }
}

/// The `cells` payload codec: bincode varint integers (a `Vec<u8>` length is
/// 1 byte below 251, an `i16` hash type 1 byte), little endian, trailing bytes
/// rejected; `[u8; 32]` carries no length prefix. Chosen over a hand-written
/// codec because it meets the size target (≤ 140 B average on real-shaped
/// cells, against 219 B for the v1 fixint layout) with no code of our own.
fn cell_payload_codec() -> impl bincode::Options + Copy {
    bincode::DefaultOptions::new()
}

impl LiveCellInfo {
    /// The `cells` value bytes of this payload. A payload [`Self::decode`]
    /// would refuse is refused here, by the same check, so it never reaches
    /// the append-only CF.
    pub fn encode(&self) -> anyhow::Result<Vec<u8>> {
        let mut bytes = Vec::with_capacity(self.encoded_len());
        self.encode_into(&mut bytes)?;
        Ok(bytes)
    }

    /// Appends the `cells` value bytes of this payload to `out`; refuses (and
    /// leaves `out` untouched) a payload [`Self::decode`] would refuse. The
    /// caller adds the outpoint.
    pub fn encode_into(&self, out: &mut Vec<u8>) -> anyhow::Result<()> {
        self.check_fields()
            .map_err(|e| anyhow::anyhow!("refusing to encode LiveCellInfo v2 payload: {e}"))?;
        cell_payload_codec()
            .serialize_into(out, &EncodeLiveCellInfo(self))
            .expect("encoding a LiveCellInfo into a Vec cannot fail");
        Ok(())
    }

    /// Length of [`Self::encode`]'s output, without encoding.
    pub fn encoded_len(&self) -> usize {
        let len = cell_payload_codec()
            .serialized_size(&EncodeLiveCellInfo(self))
            .expect("sizing a LiveCellInfo encoding cannot fail");
        usize::try_from(len).expect("a LiveCellInfo encoding fits in memory")
    }

    /// Decodes a `cells` value. A payload that is short, long, or not this
    /// layout (a v1 payload included) is an error, never a default; so is one
    /// whose derived values cannot be computed (a hash type outside `u8`, a
    /// type script with some but not all of its three fields, or a negative
    /// data size). The caller adds the outpoint.
    pub fn decode(bytes: &[u8]) -> anyhow::Result<Self> {
        let DecodeLiveCellInfo(cell) = cell_payload_codec()
            .deserialize::<DecodeLiveCellInfo>(bytes)
            .map_err(|e| {
                anyhow::anyhow!(
                    "failed to decode LiveCellInfo v2 payload of {} bytes: {e}",
                    bytes.len()
                )
            })?;
        cell.check_fields().map_err(|e| {
            anyhow::anyhow!(
                "invalid LiveCellInfo v2 payload of {} bytes: {e}",
                bytes.len()
            )
        })?;
        Ok(cell)
    }

    /// The one payload validation, run by both [`Self::encode_into`] and
    /// [`Self::decode`]: both hash types fit a byte, the type script is whole
    /// or absent, and the data size is not negative; so the derived script
    /// hashes and occupied capacity exist for every stored payload.
    fn check_fields(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.data_size >= 0,
            "data_size {} is negative",
            self.data_size
        );
        anyhow::ensure!(
            u8::try_from(self.lock_hash_type).is_ok(),
            "lock hash_type {} is not a byte",
            self.lock_hash_type
        );
        match (&self.type_code_hash, self.type_hash_type, &self.type_args) {
            (None, None, None) => Ok(()),
            (Some(_), Some(hash_type), Some(_)) => {
                anyhow::ensure!(
                    u8::try_from(hash_type).is_ok(),
                    "type hash_type {hash_type} is not a byte"
                );
                Ok(())
            }
            (code_hash, hash_type, args) => anyhow::bail!(
                "type script is partial: code_hash present={}, hash_type={hash_type:?}, args present={}",
                code_hash.is_some(),
                args.is_some()
            ),
        }
    }

    /// The cell's occupied capacity in shannons, as CKB computes it: 8 bytes of
    /// capacity, 33 + args bytes of lock, 33 + args bytes of type script when
    /// there is one, and the data bytes, times 10^8. A stored payload has a
    /// non-negative data size (`check_fields`), so this only panics for a
    /// value built in memory with a negative one.
    pub fn occupied_capacity(&self) -> i64 {
        let data_size = usize::try_from(self.data_size)
            .unwrap_or_else(|_| panic!("LiveCellInfo data_size {} is negative", self.data_size));
        ckbadger_common::dao::occupied_capacity_shannons(
            data_size,
            self.lock_args.len(),
            self.type_args.as_ref().map(Vec::len),
        )
        .unwrap_or_else(|e| panic!("LiveCellInfo occupied capacity: {e}"))
    }

    /// The lock script hash, as the indexer computes it for every index key
    /// that embeds it (`cell_by_lock`, `addr_*`, …).
    pub fn lock_script_hash(&self) -> [u8; 32] {
        ckbadger_common::script_hash(
            &self.lock_code_hash,
            script_hash_type_byte(self.lock_hash_type, "lock"),
            &self.lock_args,
        )
    }

    /// The type script's `(code_hash, hash_type, args)`, `None` for a cell
    /// without one. A stored payload holds all three fields or none
    /// (`check_fields`), so this only panics for a value built in memory with
    /// a partial type script.
    pub fn type_script(&self) -> Option<(&[u8; 32], i16, &[u8])> {
        match (&self.type_code_hash, self.type_hash_type, &self.type_args) {
            (None, None, None) => None,
            (Some(code_hash), Some(hash_type), Some(args)) => Some((code_hash, hash_type, args)),
            (code_hash, hash_type, args) => panic!(
                "LiveCellInfo type script is partial: code_hash present={}, hash_type={hash_type:?}, args present={}",
                code_hash.is_some(),
                args.is_some()
            ),
        }
    }

    /// The type script hash, `None` for a cell without a type script.
    pub fn type_script_hash(&self) -> Option<[u8; 32]> {
        self.type_script().map(|(code_hash, hash_type, args)| {
            ckbadger_common::script_hash(code_hash, script_hash_type_byte(hash_type, "type"), args)
        })
    }

    /// The data hash a script references for this cell's data, by CKB's
    /// convention (`CellOutput::calc_data_hash`): 32 zero bytes for empty
    /// data, else the stored blake2b of the data. The stored `data_hash` of an
    /// empty cell is the blake2b of zero bytes (the indexer hashes every
    /// output's data the same way, and the payload keeps it); every response
    /// that names a cell's data hash reads it here. `None` only for a payload
    /// with data and no stored hash.
    pub fn script_data_hash(&self) -> Option<[u8; 32]> {
        if self.data_size == 0 {
            Some([0; 32])
        } else {
            self.data_hash
        }
    }
}

/// Every stored payload passed `check_fields` when it was written and
/// again when it was read, so this only fails for a value built in memory with
/// an impossible hash type (which the store would refuse to write).
fn script_hash_type_byte(hash_type: i16, script: &str) -> u8 {
    u8::try_from(hash_type)
        .unwrap_or_else(|_| panic!("LiveCellInfo {script} hash_type {hash_type} is not a byte"))
}

/// The pre-2026-11-04 (v1) layouts of the `cells` payload and of the legacy
/// `consumed_cells` row, kept only so tests can build those bytes and prove
/// that today's decoders reject them.
#[cfg(test)]
pub(crate) mod v1_layout {
    use serde::Serialize;

    /// v1 `cells` payload: plain `bincode::serialize` (fixint), every hash a
    /// `Vec<u8>`, both script hashes stored.
    #[derive(Serialize)]
    pub(crate) struct LiveCellInfoV1 {
        capacity: i64,
        lock_script_hash: Vec<u8>,
        lock_code_hash: Vec<u8>,
        lock_hash_type: i16,
        lock_args: Vec<u8>,
        type_script_hash: Option<Vec<u8>>,
        type_code_hash: Option<Vec<u8>>,
        type_hash_type: Option<i16>,
        type_args: Option<Vec<u8>>,
        data_size: i32,
        occupied_capacity: i64,
        udt_amount: Option<u128>,
        data_hash: Option<Vec<u8>>,
    }

    impl LiveCellInfoV1 {
        pub(crate) fn from_v2(cell: &super::LiveCellInfo) -> Self {
            Self {
                capacity: cell.capacity,
                lock_script_hash: cell.lock_script_hash().to_vec(),
                lock_code_hash: cell.lock_code_hash.to_vec(),
                lock_hash_type: cell.lock_hash_type,
                lock_args: cell.lock_args.clone(),
                type_script_hash: cell.type_script_hash().map(|hash| hash.to_vec()),
                type_code_hash: cell.type_code_hash.map(|hash| hash.to_vec()),
                type_hash_type: cell.type_hash_type,
                type_args: cell.type_args.clone(),
                data_size: cell.data_size,
                occupied_capacity: cell.occupied_capacity(),
                udt_amount: cell.udt_amount,
                data_hash: cell.data_hash.map(|hash| hash.to_vec()),
            }
        }
    }

    /// The legacy `consumed_cells` row: the whole consumed cell (v1 payload
    /// plus consumption metadata) instead of `ConsumedCellMeta`.
    #[derive(Serialize)]
    pub(crate) struct ConsumedCellInfoV1 {
        pub(crate) cell: LiveCellInfoV1,
        pub(crate) consumed_at_block: i64,
        pub(crate) consumed_by_tx: Option<Vec<u8>>,
        pub(crate) created_at_block: i64,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PositionedCellInfo {
    pub cell: LiveCellInfo,
    pub created_at_block: i64,
}

impl PositionedCellInfo {
    pub fn new(cell: LiveCellInfo, created_at_block: i64) -> Self {
        Self {
            cell,
            created_at_block,
        }
    }
}

impl Deref for PositionedCellInfo {
    type Target = LiveCellInfo;

    fn deref(&self) -> &Self::Target {
        &self.cell
    }
}

/// A consumed cell as readers see it: the `cells` payload joined with its
/// `consumed_cells` metadata. Built in memory only, never persisted. The
/// consuming transaction is its canonical position; a reader that shows its
/// hash resolves the positions of a whole response at once with
/// [`crate::store::CkbadgerStore::consumer_tx_hashes`].
#[derive(Debug, Clone)]
pub struct ConsumedCellInfo {
    pub cell: LiveCellInfo,
    pub consumed_at_block: i64,
    pub consumed_tx_idx: i32,
    pub created_at_block: i64,
}

/// Persistent lock_hash -> script components mapping.
/// Written once per unique lock_hash, never deleted.
/// Survives cell consumption, enabling address resolution for spent locks.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LockScriptEntry {
    pub code_hash: Vec<u8>,
    pub hash_type: i16,
    pub args: Vec<u8>,
}

/// A `consumed_cells` value: the block that created the cell and the
/// canonical position `(consumed_at_block, consumed_tx_idx)` of the
/// transaction that consumed it. The consuming transaction's hash is not
/// stored (`docs/prompts/DATA_DESIGN.md` principle 3): it is `tx_index` at
/// that position. Bincode, fixed [`CONSUMED_CELL_META_SIZE`] bytes.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConsumedCellMeta {
    pub created_at_block: i64,
    pub consumed_at_block: i64,
    pub consumed_tx_idx: i32,
}

/// Bytes of an encoded [`ConsumedCellMeta`]: `i64 + i64 + i32`.
pub const CONSUMED_CELL_META_SIZE: usize = 20;

impl ConsumedCellMeta {
    /// The consuming transaction's canonical position.
    pub fn consumer_position(&self) -> (i64, i32) {
        (self.consumed_at_block, self.consumed_tx_idx)
    }
}

/// How an address took part in one transaction, as stored in
/// `AddrTxValue.flags`. The domain is closed: a byte outside it is corruption
/// and fails where the row is decoded, never renders as some default label.
/// On the wire it is the single `u8` it always was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(into = "u8", try_from = "u8")]
#[repr(u8)]
pub enum AddrTxType {
    Received = 0,
    Sent = 1,
    Internal = 2,
    Transfer = 3,
    /// A party the protocol named that holds no cell in this transaction.
    Named = 4,
}

impl AddrTxType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Received => "received",
            Self::Sent => "sent",
            Self::Internal => "internal",
            Self::Transfer => "transfer",
            Self::Named => "named",
        }
    }
}

impl From<AddrTxType> for u8 {
    fn from(tx_type: AddrTxType) -> Self {
        tx_type as u8
    }
}

impl TryFrom<u8> for AddrTxType {
    type Error = String;

    fn try_from(byte: u8) -> Result<Self, Self::Error> {
        match byte {
            0 => Ok(Self::Received),
            1 => Ok(Self::Sent),
            2 => Ok(Self::Internal),
            3 => Ok(Self::Transfer),
            4 => Ok(Self::Named),
            other => Err(format!(
                "unknown addr_tx type byte {other} (known: 0..=4) — the row is corrupt"
            )),
        }
    }
}

/// Pre-computed value stored in CF_ADDR_TXS.
/// Encodes capacity change, transaction type, and the participant tag bitmask
/// (mirrors `ParticipantDelta::tags` for the same `(lock_hash, block, tx_idx, tx_hash)`),
/// so filtered scans of the addr_tx index can reject non-matching entries without
/// reading `CF_TX_ACTIONS`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AddrTxValue {
    pub capacity_change: i64,
    pub flags: AddrTxType,
    pub tags: u16,
}

impl AddrTxValue {
    pub const TX_TYPE_RECEIVED: AddrTxType = AddrTxType::Received;
    pub const TX_TYPE_SENT: AddrTxType = AddrTxType::Sent;
    pub const TX_TYPE_INTERNAL: AddrTxType = AddrTxType::Internal;
    pub const TX_TYPE_TRANSFER: AddrTxType = AddrTxType::Transfer;
    /// A party the protocol named that holds no cell in this transaction.
    pub const TX_TYPE_NAMED: AddrTxType = AddrTxType::Named;

    pub fn new(capacity_change: i64, has_inputs: bool, has_outputs: bool, tags: u16) -> Self {
        let tx_type = match (has_inputs, has_outputs) {
            (true, true) => {
                if capacity_change > 0 {
                    Self::TX_TYPE_RECEIVED
                } else if capacity_change < 0 {
                    Self::TX_TYPE_SENT
                } else {
                    Self::TX_TYPE_INTERNAL
                }
            }
            (false, true) => Self::TX_TYPE_RECEIVED,
            (true, false) => Self::TX_TYPE_SENT,
            (false, false) => Self::TX_TYPE_NAMED,
        };
        Self {
            capacity_change,
            flags: tx_type,
            tags,
        }
    }

    pub fn tx_type_str(&self) -> &'static str {
        self.flags.as_str()
    }
}

/// Semantic tag bitmap constants for tagging transactions by protocol type.
pub mod semantic_tags {
    pub const PLAIN: u16 = 0;
    pub const DAO: u16 = 1 << 0;
    pub const SUDT: u16 = 1 << 1;
    pub const XUDT: u16 = 1 << 2;
    pub const DOTBIT: u16 = 1 << 3;
    pub const MNFT: u16 = 1 << 4;
    pub const SPORE: u16 = 1 << 5;
    pub const CLUSTER: u16 = 1 << 6;
    pub const BIT_CELL: u16 = 1 << 7;
    pub const DID_CKB: u16 = 1 << 8;
    pub const DOTCELL: u16 = 1 << 9;
}

/// Aggregated cell statistics for a token.
#[derive(Debug, Clone, Default)]
pub struct TokenCellStats {
    pub cells_count: i64,
    pub total_capacity: i128,
    pub total_used_capacity: i128,
}

impl ConsumedCellInfo {
    pub fn new(cell: &LiveCellInfo, meta: ConsumedCellMeta) -> Self {
        Self {
            cell: cell.clone(),
            consumed_at_block: meta.consumed_at_block,
            consumed_tx_idx: meta.consumed_tx_idx,
            created_at_block: meta.created_at_block,
        }
    }

    /// The consuming transaction's canonical position.
    pub fn consumer_position(&self) -> (i64, i32) {
        (self.consumed_at_block, self.consumed_tx_idx)
    }

    pub fn to_positioned_cell_info(&self) -> PositionedCellInfo {
        PositionedCellInfo::new(self.cell.clone(), self.created_at_block)
    }
}

/// Decode a `consumed_cells` value. Anything but the
/// [`CONSUMED_CELL_META_SIZE`]-byte layout — the earlier one stored the
/// consuming transaction's hash (17 or 57 bytes), the one before it the whole
/// cell — was written by an older layout: re-sync required. The writers store
/// a real position, consumed at or after creation; a negative position or a
/// consumption before the creation is a corrupt row.
pub fn decode_consumed_cell_meta(value: &[u8]) -> anyhow::Result<ConsumedCellMeta> {
    anyhow::ensure!(
        value.len() == CONSUMED_CELL_META_SIZE,
        "consumed_cells value has {} bytes, expected {} (created_at_block, consumed_at_block, \
         consumed_tx_idx): written by an older layout, re-sync required",
        value.len(),
        CONSUMED_CELL_META_SIZE
    );
    let meta = bincode::deserialize::<ConsumedCellMeta>(value)?;
    anyhow::ensure!(
        meta.created_at_block >= 0 && meta.consumed_tx_idx >= 0,
        "consumed_cells value holds a negative position (created_at_block={}, \
         consumed_tx_idx={}): a corrupt row",
        meta.created_at_block,
        meta.consumed_tx_idx
    );
    anyhow::ensure!(
        meta.consumed_at_block >= meta.created_at_block,
        "consumed_cells value is consumed at block {} before its creation at block {}: a \
         corrupt row",
        meta.consumed_at_block,
        meta.created_at_block
    );
    Ok(meta)
}

/// Decode created_at_block from the live cell marker value (8 bytes LE).
pub fn decode_live_cell_marker(value: &[u8]) -> Option<i64> {
    if value.len() == 8 {
        Some(i64::from_le_bytes(value.try_into().ok()?))
    } else {
        None
    }
}

/// Encode created_at_block for the live cell marker value.
pub fn encode_live_cell_marker(created_at_block: i64) -> [u8; 8] {
    created_at_block.to_le_bytes()
}

/// A `block_headers` row. The parent hash is not stored: it is the hash of
/// the row of the block below (`[0; 32]` for genesis), which the store holds
/// for every block it holds (`docs/prompts/DATA_DESIGN.md` principle 3).
/// Decoded strictly by [`decode_block_header`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedBlockHeader {
    pub hash: Vec<u8>,
    pub timestamp: i64,
    pub epoch_number: i64,
    pub epoch_index: i32,
    pub epoch_length: i32,
    pub dao: Vec<u8>,
    pub transactions_count: i32,
    /// Number of uncle blocks included in this block.
    /// Needed by reorg rollback to correctly decrement
    /// `DailyBlockStats.total_uncles` for rolled-back blocks.
    #[serde(default)]
    pub uncles_count: i32,
    /// Number of proposal short ids in this block.
    #[serde(default)]
    pub proposals_count: i32,
    /// PoW compact target of this block's header. Source of truth for
    /// per-block difficulty (`compact_to_difficulty`).
    #[serde(default)]
    pub compact_target: u32,
    /// Script hash of the block's own miner, from the cellbase witness lock
    /// (RFC-0022 `CellbaseWitness.lock`). `None` only for the genesis block.
    /// Source of truth for miner attribution (daily miner stats + reorg
    /// rollback deltas). NOT the cellbase output lock (that pays the reward
    /// of the block 11 confirmations back).
    #[serde(default)]
    pub miner_lock_hash: Option<Vec<u8>>,
    /// Total cycles consumed by all transactions in this block.
    /// Written only by lazy cycles evaluation, not during bulk/live sync.
    #[serde(default)]
    pub cycles: Option<i64>,
    /// Running maximum of canonical block timestamps through this header.
    /// Stats buckets use this monotonic clock; `timestamp` remains the raw
    /// consensus header value. This field is intentionally required: an old
    /// bincode header must trigger a full re-sync, not a partial fallback.
    pub chain_time_ms: i64,
}

/// Decode the `block_headers` row of `block_number`: exactly one
/// [`CachedBlockHeader`] (bincode, fixed-width integers, no trailing bytes).
/// An earlier layout — with the parent hash, or without `chain_time_ms` —
/// does not decode: re-sync from genesis.
pub fn decode_block_header(block_number: i64, value: &[u8]) -> anyhow::Result<CachedBlockHeader> {
    bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .reject_trailing_bytes()
        .deserialize::<CachedBlockHeader>(value)
        .map_err(|e| {
            anyhow::anyhow!(
                "cannot decode block header at block {block_number} ({} bytes: {e}): written by an \
                 older layout, re-sync from genesis",
                value.len()
            )
        })
}

// ============================================
// Group B: Transaction indexes
// ============================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TxIndexEntry {
    /// Canonical transaction identity for this (block number, transaction index).
    pub tx_hash: [u8; 32],
    pub is_cellbase: bool,
    pub timestamp: i64,
    pub inputs_count: i16,
    pub outputs_count: i16,
    pub fee: i64,
    pub tx_size: i32,
    pub cycles: Option<i64>,
    #[serde(default)]
    pub semantic_tags: u16,
}

// ============================================
// Group C: Address data
// ============================================

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AddressBalance {
    pub balance: i128,
    #[serde(default)]
    pub used_capacity: i128,
    pub live_cells_count: i32,
    pub total_cells_count: i64,
    /// Transactions with a `CF_ADDR_TXS` row for this lock (cell participations).
    pub txs_count: i64,
    /// Of `txs_count`, the cellbase transactions (tx position 0 of their block).
    /// A cellbase has no `CF_TX_ACTIONS` row, so it is the one cell
    /// participation that is not an activity: the address's activity count is
    /// `address_tx_count - cellbase_txs_count`
    /// (`CkbadgerStore::address_activity_count`). Incremented by both forward
    /// paths through [`AddressBalance::cellbase_tx_increment`] and reversed by
    /// rollback from the deleted `addr_txs` rows at tx position 0.
    pub cellbase_txs_count: i64,
    /// The first transaction touching the address, by its position
    /// `(first_seen_block, first_seen_tx_idx)`: its hash is `tx_index` there.
    pub first_seen_block: i64,
    pub first_seen_tx_idx: i32,
    /// The last transaction touching the address, by position.
    pub last_activity_block: i64,
    pub last_activity_tx_idx: i32,
}

/// Decode an `addr_balance` value: exactly one [`AddressBalance`] (bincode,
/// fixed-width integers, no trailing bytes). The layout that stored the first
/// and last transactions' hashes does not decode: re-sync required.
pub fn decode_address_balance(lock_hash: &[u8], value: &[u8]) -> anyhow::Result<AddressBalance> {
    bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .reject_trailing_bytes()
        .deserialize::<AddressBalance>(value)
        .map_err(|e| {
            anyhow::anyhow!(
                "addr_balance of 0x{} ({} bytes) does not decode ({e}): written by an older layout, \
                 re-sync required",
                hex::encode(lock_hash),
                value.len()
            )
        })
}

impl AddressBalance {
    /// What ONE transaction that writes an `addr_txs` row for a lock (one that
    /// `txs_count` counts) adds to that lock's `cellbase_txs_count`: 1 for its
    /// block's cellbase, else 0. The single rule the bulk address reducer, the
    /// live parser's address delta and the rollback's reversal all apply.
    pub const fn cellbase_tx_increment(is_cellbase: bool) -> i64 {
        if is_cellbase {
            1
        } else {
            0
        }
    }
}

// ============================================
// Group D: DAO
// ============================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DaoDepositCacheEntry {
    pub capacity: i64,
    /// Exact occupied capacity of the original deposit cell.
    ///
    /// DAO compensation accrues only on `capacity - occupied_capacity`; this
    /// varies with the lock script and must not be replaced by a fixed minimum.
    pub occupied_capacity: i64,
    pub deposit_block_number: i64,
    #[serde(default)]
    pub deposit_timestamp: i64,
    pub lock_script_hash: Vec<u8>,
    pub deposit_ar: i64,
    pub status: i16,
    pub withdraw_request_tx: Option<Vec<u8>>,
    #[serde(default)]
    pub withdraw_request_output_index: Option<i16>,
    pub withdraw_request_block: Option<i64>,
    pub withdraw_request_ar: Option<i64>,
    /// Exact occupied capacity of the phase-1 withdraw-request cell.
    ///
    /// RFC-0023 computes `counted_capacity` from the WITHDRAWING cell, not
    /// the original deposit cell. The DAO type script does not enforce lock
    /// preservation, so a withdraw request may carry a different lock than
    /// its deposit — and then the two occupied capacities differ. Set at
    /// phase-1; `None` while the deposit is still active (status 0).
    #[serde(default)]
    pub withdraw_request_occupied_capacity: Option<i64>,
    pub withdraw_block: Option<i64>,
    pub withdraw_tx: Option<Vec<u8>>,
    #[serde(default)]
    pub withdraw_to_output_index: Option<i16>,
    pub compensation: Option<i64>,
    /// Running-maximum canonical time at creation, assigned by the indexer.
    /// Required schema field: older stores must be re-synced from genesis.
    pub deposit_chain_time_ms: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DaoCompensationBreakdown {
    pub claimed: i128,
    pub unclaimed: i128,
    /// Compensation still accruing on status-0 deposits at the observation AR.
    ///
    /// Diagnostic only: this is the status-0 share of `unclaimed`, excluding
    /// interest already frozen on phase-1 withdraw-request cells. It must never
    /// be used to derive treasury — see [`dao_treasury_split`].
    pub active_unmade: i128,
}

impl DaoCompensationBreakdown {
    pub fn total(self) -> Option<i128> {
        self.claimed.checked_add(self.unclaimed)
    }

    /// Compensation frozen on phase-1 withdraw-request cells.
    ///
    /// This is the exact semantic overlap in CKB Explorer's legacy treasury
    /// partition: its treasury subtracts only [`Self::active_unmade`], while
    /// its DAO compensation includes all [`Self::unclaimed`].
    pub fn frozen_phase1(self) -> anyhow::Result<i128> {
        anyhow::ensure!(
            self.active_unmade >= 0,
            "negative active DAO compensation: active_unmade={}",
            self.active_unmade
        );
        anyhow::ensure!(
            self.unclaimed >= self.active_unmade,
            "active DAO compensation exceeds unclaimed: active_unmade={}, unclaimed={}",
            self.active_unmade,
            self.unclaimed
        );
        self.unclaimed
            .checked_sub(self.active_unmade)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "phase-1 DAO compensation subtraction overflow: unclaimed={}, active_unmade={}",
                    self.unclaimed,
                    self.active_unmade
                )
            })
    }

    /// Treasury portion of the protocol's secondary pool at this observation.
    pub fn treasury(self, secondary_pool: i128) -> anyhow::Result<i128> {
        dao_treasury_split(secondary_pool, self.unclaimed)
    }
}

/// Split the DAO secondary pool `S` into its treasury portion.
///
/// This is the single derivation of treasury; every write and read path routes
/// through it.
///
/// RFC-0023 keeps *all* unissued secondary issuance in `S`, and `S` shrinks only
/// when a phase-2 completion transaction subtracts `withdrawed_interests`. So at
/// any observation block `S` still holds the interest owed to both live
/// (status-0) deposits and phase-1 withdraw-request cells whose amount is
/// already frozen. Treasury is what remains after removing all of it:
/// `S - unclaimed`.
///
/// Subtracting only the status-0 share leaves phase-1 frozen interest inside
/// treasury while `cum_dao_compensation` (= claimed + unclaimed) already counts
/// it, double-counting those shannons across two buckets of one partition
/// (77,489,937.99 CKB on mainnet at the time this was found).
pub fn dao_treasury_split(secondary_pool: i128, unclaimed: i128) -> anyhow::Result<i128> {
    anyhow::ensure!(
        secondary_pool >= 0,
        "negative DAO secondary_pool: {secondary_pool}"
    );
    anyhow::ensure!(
        unclaimed >= 0,
        "negative unclaimed DAO compensation: {unclaimed}"
    );
    let treasury = secondary_pool.checked_sub(unclaimed).ok_or_else(|| {
        anyhow::anyhow!(
            "DAO treasury subtraction overflow: secondary_pool={secondary_pool}, unclaimed={unclaimed}"
        )
    })?;
    anyhow::ensure!(
        treasury >= 0,
        "unmade DAO interests exceed secondary_pool: secondary_pool={secondary_pool}, unclaimed={unclaimed}"
    );
    Ok(treasury)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaoDailySnapshot {
    pub date: String,
    pub total_deposited: i128,
    /// Current unique locks with phase-0 deposit cells, not cell count.
    pub depositors_count: i64,
    pub new_deposits: i64,
    pub withdrawals: i64,
    /// Cumulative DAO compensation claimed by completed phase-2 withdrawals.
    pub compensation: i128,
    /// Cumulative gross deposit amount (sum of all deposit capacities, never
    /// decreased by withdrawals). Used to compute daily gross deposits via
    /// deltas between consecutive snapshots.
    #[serde(default)]
    pub cumulative_deposit_amount: i128,
    /// C field from DAO header: total CKB issuance up to this date (shannons).
    #[serde(default)]
    pub total_issuance: i128,
    /// S field from DAO header: cumulative non-miner secondary issuance (shannons).
    #[serde(default)]
    pub secondary_pool: i128,
    /// U field from DAO header: total occupied capacity (shannons).
    #[serde(default)]
    pub occupied_capacity: i128,
    /// Cumulative secondary issuance to miners (shannons).
    #[serde(default)]
    pub cum_miner_secondary: i128,
    /// Cumulative secondary issuance to DAO depositors (shannons).
    #[serde(default)]
    pub cum_dao_compensation: i128,
    /// Cumulative secondary issuance to treasury (shannons).
    #[serde(default)]
    pub cum_treasury: i128,
    /// Unclaimed DAO compensation at end of day (shannons): interest accruing on
    /// live deposits plus interest already frozen on phase-1 withdraw-request
    /// cells. Treasury is derived from this via [`dao_treasury_split`].
    #[serde(default)]
    pub unclaimed_compensation: i128,
    /// Exact compensation frozen on phase-1 withdraw-request cells at end of
    /// day. Persisted so external legacy treasury partitions can be normalized
    /// without rescanning every DAO lifecycle entry at API read time.
    #[serde(default)]
    pub frozen_phase1_compensation: i128,
    /// Cumulative count of unique addresses that have ever deposited into DAO
    /// (only increments, never decremented on withdrawal).
    #[serde(default)]
    pub cumulative_depositors: i64,
    /// Number of unique addresses that made DAO deposits on this day
    /// (includes repeat depositors, not just first-timers).
    #[serde(default)]
    pub daily_depositor_addresses: i64,
    /// Protocol-level total deposited (includes status=1 cells still locked in DAO).
    #[serde(default)]
    pub protocol_deposited: Option<i128>,
}

/// Genesis economic baseline, derived once from block 0 and persisted.
/// All values are shannons. `virtual_occupied` = `burnt` × the network's
/// occupied ratio (CKB-Explorer accounting), NOT the genesis DAO U field.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct GenesisBaseline {
    pub total_issuance: i128,
    pub burnt: i128,
    pub virtual_occupied: i128,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaoLatestStatistics {
    pub tip_block_number: i64,
    /// Hash of the canonical block at `tip_block_number` when this row was
    /// computed (the sync-tip header the refresh reads). Readers prove the row
    /// still describes the canonical chain by comparing it with the header at
    /// that height; after a rollback, until the next refresh, it does not.
    pub tip_block_hash: [u8; 32],
    pub total_deposited: i128,
    pub total_depositors: i32,
    /// Legacy total live DAO cells (phase 0 plus phase 1).
    pub active_deposits: i32,
    pub deposit_cells_count: i32,
    pub withdrawal_request_cells_count: i32,
    pub total_compensation_paid: i128,
    pub unclaimed_compensation: i128,
    /// None when no DAO cell contributes a deposit duration.
    pub average_deposit_days: Option<String>,
    pub estimated_apc: String,
    pub mining_reward: i128,
    pub deposit_compensation: i128,
    pub burnt: i128,
    /// Capacity of status=1 cells (withdraw-request pending completion).
    #[serde(default)]
    pub pending_withdrawal_capacity: i128,
    /// Capacity of every live NervosDAO cell: phase-0 deposits and phase-1
    /// withdraw-request cells (`total_deposited + pending_withdrawal_capacity`).
    pub dao_capacity: i128,
    /// Free capacity of every live NervosDAO cell: `capacity − exact occupied
    /// capacity` of each phase-0 deposit cell and each phase-1 request cell.
    /// The occupied part is already inside the DAO header's `U`, so this is
    /// the DAO share of circulation that `U` does not count.
    pub dao_free_capacity: i128,
    /// Exact secondary-issuance weight for depositors at `tip_block_number`:
    /// phase-0 nominal free + (unclaimed compensation − frozen phase-1
    /// compensation). Equals `Σ_phase0 free_i × AR_tip / AR_dep_i`. Not the
    /// same as `dao_free_capacity` (which also counts phase-1 nominal free and
    /// omits accrued compensation).
    pub depositor_allocation_weight: i128,
    /// DAO header `C`, `S` and `U` of `tip_block_number`, so readers that
    /// combine them with the figures above need no header: a rollback deletes
    /// the headers above the fork point but keeps this row until the next
    /// refresh, and the row must stay self-consistent in that window.
    pub tip_total_issuance: i128,
    pub tip_secondary_pool: i128,
    pub tip_occupied_capacity: i128,
    /// Exact state change over `(tip chain time - 24h, tip chain time]`.
    /// None before the chain contains a complete 24h baseline.
    pub rolling_24h: Option<DaoRolling24h>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaoRolling24h {
    pub baseline_block_number: i64,
    pub cutoff_chain_time_ms: i64,
    pub deposited_change: i128,
    pub depositors_change: i32,
    pub claimed_compensation_change: i128,
    pub unclaimed_compensation_change: i128,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaoTopDepositorEntry {
    pub lock_script_hash: Vec<u8>,
    pub total_capacity: i128,
    pub deposit_count: i32,
    /// Exact sum of effective chain-time holding durations for this depositor.
    /// Divide by `deposit_count` only when presenting the average.
    pub total_deposit_ms: i128,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaoTopDepositors {
    pub tip_block_number: i64,
    pub depositors: Vec<DaoTopDepositorEntry>,
}

// ============================================
// Group F: Tokens & Objects
// ============================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenInfo {
    pub type_code_hash: Vec<u8>,
    pub hash_type: u8,
    pub type_args: Vec<u8>,
    pub standard: String,
    pub name: Option<String>,
    pub symbol: Option<String>,
    pub decimals: Option<i32>,
    #[serde(default)]
    pub max_supply: Option<u128>,
    pub first_seen_block: i64,
    pub icon_url: Option<String>,
    pub description: Option<String>,
    #[serde(default)]
    pub transfers_count: i64,
    /// Which source wrote the `name` / `symbol` / `decimals` (IV-26). `None`
    /// exactly when all three are `None`. Written only by
    /// [`TokenInfo::merge_chain_metadata`], the one rule of both sync modes
    /// (a stored row: `Chain`), and [`TokenInfo::apply_label`], when a label
    /// is joined to the row as it is read (`Label`; no stored row holds
    /// one), both in `token_metadata.rs`.
    pub metadata_source: Option<TokenMetadataSource>,
    /// The values of the token's one binding (the Unique Cell bound to it).
    /// In a stored row they are the row's `name` / `symbol` / `decimals`
    /// too; on a row a label is joined to they stay beside the label's
    /// fields (the RGB++_Jump case: label "RGB++_Jump", chain symbol
    /// "RGB++"). `None` until a binding of the token counts.
    pub chain_metadata: Option<ChainTokenMetadata>,
}

/// A curated token label (`docs/metadata/tokens/`), as label import stores it
/// in `CF_TOKEN_LABELS` by the token's type script hash. The API joins it to
/// the token's row when it reads the token ([`TokenInfo::attach_label`]);
/// no stored row holds it (resync fix round 2, B), and a label never makes a
/// token row by itself (resync fix round M1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenLabel {
    pub name: String,
    pub symbol: String,
    pub decimals: i32,
    pub icon_url: Option<String>,
    pub description: Option<String>,
    // No standard: a label never states a token's standard, a chain fact (what
    // the pair of the token's type script runs; resync fix round 3, item 4).
}

/// Which source wrote a token's stored `name` / `symbol` / `decimals`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TokenMetadataSource {
    /// A curated label shipped with CKBadger wrote at least one stored field.
    Label,
    /// Every stored field came from the token's own on-chain Unique Cell.
    Chain,
}

impl TokenMetadataSource {
    /// The wire value (`"label" | "chain"`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Label => "label",
            Self::Chain => "chain",
        }
    }
}

/// How a token's Unique Cell observation is bound to the token type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OnchainInfoBinding {
    /// The xUDT's extension script points at the Unique Cell — a cryptographic
    /// binding: its values are the token's on-chain metadata, whole, in the
    /// place of any earlier binding ([`TokenInfo::merge_chain_metadata`]).
    XudtExtension,
    /// The Unique Cell was co-created in the token's single-type issuance
    /// (mint) transaction — a heuristic binding, taken (whole) only by a
    /// token that has no binding yet.
    IssuanceCooccurrence,
}

/// A token's bound Unique Cell values (IV-26).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainTokenMetadata {
    /// `None` when the Unique Cell's name is empty (an empty string asserts
    /// nothing and is never stored).
    pub name: Option<String>,
    /// `None` when the Unique Cell's symbol is empty.
    pub symbol: Option<String>,
    pub decimals: u8,
    pub binding: OnchainInfoBinding,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenTransferRecord {
    pub tx_hash: Vec<u8>,
    pub block_number: i64,
    pub from_lock_hash: Option<Vec<u8>>,
    pub to_lock_hash: Vec<u8>,
    /// The transfer's netted amount: a SUM of cell amounts, so it is the
    /// wide type ([`ckbadger_common::TokenBalance`]) and can exceed
    /// `u128::MAX` (two cells of `u128::MAX` moved from one lock to another
    /// in owner mode). Stored compact
    /// ([`ckbadger_common::token::compact`]): a length byte and the
    /// significant bytes, 5 bytes for 100,000,000 where the fixed `u128`
    /// took 16.
    #[serde(with = "ckbadger_common::token::compact")]
    pub amount: ckbadger_common::TokenBalance,
    pub is_mint: bool,
    pub is_burn: bool,
    pub timestamp: i64,
}

impl TokenTransferRecord {
    /// Decode a `token_transfers` value, the row at `key`: THE decode of
    /// the row, which every reader of it uses. The bytes must be exactly one
    /// record. The row holds a variable-length field (the compact amount),
    /// so a value of another layout can decode as a wrong record with bytes
    /// left over: a layout-10 row whose fixed `u128` amount is 16,778,497
    /// (`01 05 00 01 00 …`) reads as amount 5, a burn, time 0, with 14 bytes
    /// unread. Bytes left over are therefore refused, as a value that ends
    /// early is, and the refusal names the row (the `activities` row's
    /// decode, [`decode_stored_tx_actions`], is strict the same way).
    pub fn decode_stored(key: &[u8], value: &[u8]) -> anyhow::Result<Self> {
        bincode::DefaultOptions::new()
            .with_fixint_encoding()
            .reject_trailing_bytes()
            .deserialize::<Self>(value)
            .map_err(|e| {
                anyhow::anyhow!(
                    "token_transfers row key=0x{} of {} bytes is not a stored TokenTransferRecord \
                     ({e}): written by another layout, re-sync required",
                    crate::bytes_to_hex(key),
                    value.len()
                )
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CompositionTier {
    /// Content stored natively on CKB (inline cell data, ckbfs://, data: URIs).
    PureCkb,
    /// Content depends on both Bitcoin (btcfs://) and CKB storage.
    /// Objects are always CKB cells, so btcfs:// content is never "fully on Bitcoin" alone.
    BtcCkb,
    DecentralizedMixture,
    CentralizedMixture,
    #[default]
    Unknown,
    /// Immutable DOB DNA awaits the lazy decoder; composition is not yet known.
    DecodePending,
}

impl CompositionTier {
    pub fn as_str(&self) -> &'static str {
        match self {
            CompositionTier::PureCkb => "pure_ckb",
            CompositionTier::BtcCkb => "btc_ckb",
            CompositionTier::DecentralizedMixture => "decentralized_mixture",
            CompositionTier::CentralizedMixture => "centralized_mixture",
            CompositionTier::Unknown => "unknown",
            CompositionTier::DecodePending => "decode_pending",
        }
    }

    /// Returns true if the tier represents any form of on-chain storage.
    pub fn is_onchain(&self) -> bool {
        matches!(self, CompositionTier::PureCkb | CompositionTier::BtcCkb)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SporeMediaSource {
    pub uri: String,
    pub scheme: String,
    pub source_location: String,
    #[serde(default)]
    pub dependency_tier: CompositionTier,
}

/// One decoder's output in a DOB decode chain.
///
/// The raw output is stored as a content-addressed blob in [`MediaBlobStore`].
/// Parsed metadata (traits, media type) is recorded alongside for quick access
/// without reading the blob.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DobDecodedStep {
    /// 0-indexed position in the decoder chain.
    pub step: u32,
    /// MIME type of the raw output (sniffed from bytes).
    pub media_type: String,
    /// Byte size of the raw output.
    pub size: u64,
    /// Blake2b content hash (hex-encoded), also the blob filename.
    pub hash: String,
    /// If the raw output is valid `DobTraitGroup[]` JSON, the parsed traits.
    /// Empty if the output is not JSON trait data (e.g. SVG, PNG).
    #[serde(default)]
    pub traits: Vec<DobDecodedTrait>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SporeMediaProfile {
    #[serde(default)]
    pub tier: CompositionTier,
    #[serde(default)]
    pub sources: Vec<SporeMediaSource>,
    #[serde(default)]
    pub issues: Vec<String>,
}

/// Cached DOB decode result from CKB-VM execution.
///
/// Each decoder in the chain produces one [`DobDecodedStep`]. The raw output
/// of each step is stored as-is in [`MediaBlobStore`]; parsed metadata is
/// recorded here for quick access.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DobDecodedEntry {
    /// Per-decoder step outputs, in chain order.
    pub steps: Vec<DobDecodedStep>,
    /// Media sources (URIs) extracted from decoded trait values.
    pub media_sources: Vec<SporeMediaSource>,
    /// Epoch timestamp when this was decoded.
    pub decoded_at: i64,
}

/// Persisted outcome of a DOB decode attempt for one spore.
///
/// Stored in `CF_DOB_DECODED`. A `Failed` value is written only for
/// deterministic failures (bad/dangling on-chain data or a decoder that
/// rejected immutable DNA); transient RPC/node errors are never persisted so
/// they keep retrying on the next worker run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DecodeOutcome {
    Decoded(DobDecodedEntry),
    Failed(DobDecodeFailure),
}

/// A recorded deterministic DOB decode failure.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DobDecodeFailure {
    pub category: DobDecodeFailureCategory,
    /// Human-readable detail (surfaced to the API `issues` list).
    pub message: String,
    /// Epoch seconds when the failure was recorded.
    pub failed_at: i64,
}

/// Stable taxonomy of deterministic decode failures.
///
/// Bincode-serialized: only append new variants at the END.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DobDecodeFailureCategory {
    /// Clusterless "Sole Spores" — collection_id is SOLE_SPORES_SENTINEL_COLLECTION,
    /// so there is no DOB cluster/decoder to decode against.
    Clusterless,
    /// A real (non-sentinel) cluster_id that is not present in the index.
    ClusterNotFound,
    /// Cluster exists but its metadata is unusable (no description, not JSON,
    /// missing `dob` field, or an invalid decoder reference).
    ClusterMetadataInvalid,
    /// Referenced decoder cell (code_hash or type_id) has no live cell.
    DecoderNotFound,
    /// The decoder binary ran and rejected the spore (non-zero exit, etc.).
    DecoderExecutionFailed,
    /// The spore's on-chain content could not yield valid DNA.
    DnaInvalid,
    /// Any other deterministic failure.
    Other,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DobDecodedTrait {
    pub name: String,
    pub value: String,
}

/// Object standard identifier.
///
/// Object is the unified asset type on CKB covering Spore/DOB and mNFT.
/// Each variant represents a specific standard or entity type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ObjectStandard {
    /// A Spore item (individual DOB).
    #[default]
    Spore,
    /// A Spore cluster (collection of Spores).
    SporeCluster,
    /// mNFT issuer (top-level entity that creates classes).
    MnftIssuer,
    /// mNFT class (a collection of mNFT tokens).
    MnftClass,
    /// mNFT token (individual NFT item).
    MnftToken,
}

impl ObjectStandard {
    /// Wire-level name for logging/debugging.
    pub fn as_str(&self) -> &'static str {
        match self {
            ObjectStandard::Spore => "spore",
            ObjectStandard::SporeCluster => "spore_cluster",
            ObjectStandard::MnftIssuer => "mnft_issuer",
            ObjectStandard::MnftClass => "mnft_class",
            ObjectStandard::MnftToken => "mnft",
        }
    }

    /// Asset-level standard name for API grouping (collapses cluster → "spore").
    pub fn asset_standard(&self) -> &'static str {
        match self {
            ObjectStandard::Spore | ObjectStandard::SporeCluster => "spore",
            ObjectStandard::MnftIssuer | ObjectStandard::MnftClass | ObjectStandard::MnftToken => {
                "m-nft"
            }
        }
    }

    /// Returns `true` for collection-level entries (clusters/classes/issuers), `false` for items.
    pub fn is_cluster(&self) -> bool {
        matches!(
            self,
            ObjectStandard::SporeCluster | ObjectStandard::MnftIssuer | ObjectStandard::MnftClass
        )
    }
}

/// Standard-specific data for Object entries, stored inline via bincode.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ObjectExtra {
    /// Spore item: MIME content type and content byte length.
    Spore {
        content_type: String,
        content_length: i64,
        #[serde(default)]
        media_profile: SporeMediaProfile,
    },
    /// Spore cluster: no extra fields (name/description live on `ObjectEntry`).
    SporeCluster,
    /// mNFT issuer metadata.
    MnftIssuer {
        class_count: u32,
        set_count: u32,
        /// Raw issuer info bytes from on-chain data.
        info: Option<Vec<u8>>,
    },
    /// mNFT class (collection) metadata.
    MnftClass {
        description: Option<String>,
        renderer: Option<String>,
        total: u32,
        issued: u32,
        configure: u8,
        #[serde(default)]
        composition_tier: CompositionTier,
    },
    /// mNFT token (individual item) metadata.
    MnftToken {
        token_index: u32,
        characteristic: Vec<u8>,
        configure: u8,
        state: u8,
    },
}

/// An Object entry stored in the `spore_data` or `object_data` column family.
///
/// Covers all Object standards: Spore (item/cluster), mNFT (issuer/class/token).
/// Standard-specific data lives in `extra`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObjectEntry {
    pub standard: ObjectStandard,
    /// Parent collection. Spore → cluster_id, mNFT tokens → class_id, mNFT classes → issuer_id.
    /// `None` = default collection for this standard.
    pub collection_id: Option<Vec<u8>>,
    pub token_id: Option<Vec<u8>>,
    pub owner_lock_hash: Option<Vec<u8>>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub is_live: bool,
    pub created_at_block: i64,
    pub created_at_tx: Vec<u8>,
    /// Standard-specific payload (bincode-serialized, no JSON).
    pub extra: ObjectExtra,
    /// Set while the item is unread (store layout 15): its last readable
    /// cell was consumed by a transaction that created, under the same type
    /// script, a cell the read refuses and none it reads as this item. The
    /// row's other fields are its last readable state, unchanged since
    /// ([`crate::unread::UnreadMark`]). Cleared when a cell of the item reads
    /// again.
    pub unread: Option<crate::unread::UnreadMark>,
}

/// Identity standard identifier.
///
/// Identity is a CKB asset type covering on-chain identities and domain names.
/// Each standard's item ids are its own id space: an `identity_data` row is
/// keyed by the standard and the id ([`identity_standard_key_byte`]).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default,
)]
pub enum IdentityStandard {
    /// .bit (DotBit) domain name account.
    #[default]
    DotBit,
    /// `.bit Cell`, the DID companion asset issued by the .bit protocol.
    BitCell,
    /// did:ckb decentralized identity.
    DidCkb,
    /// `.cell` (Cells) name.
    DotCell,
}

impl IdentityStandard {
    /// Wire-level name for logging/debugging.
    pub fn as_str(&self) -> &'static str {
        match self {
            IdentityStandard::DotBit => "dotbit",
            IdentityStandard::BitCell => "bit_cell",
            IdentityStandard::DidCkb => "did_ckb",
            IdentityStandard::DotCell => "dotcell",
        }
    }

    /// Asset-level standard name for API grouping.
    pub fn asset_standard(&self) -> &'static str {
        match self {
            IdentityStandard::DotBit => "dotbit",
            IdentityStandard::BitCell => "bit_cell",
            IdentityStandard::DidCkb => "did_ckb",
            IdentityStandard::DotCell => "dotcell",
        }
    }

    /// Sentinel collection key for this identity standard ([`identity_sentinel_for`]).
    pub fn sentinel_collection_id(&self) -> &'static [u8; 32] {
        identity_sentinel_for(*self)
    }
}

/// Sentinel collection key for the .bit identity collection (32 bytes).
pub const DOTBIT_SENTINEL_COLLECTION: [u8; 32] = *b"dotbit_collection_______________";
/// Sentinel collection key for the `.bit Cell` identity collection (32 bytes).
pub const BIT_CELL_SENTINEL_COLLECTION: [u8; 32] = *b"bit_cell_collection_____________";
/// Sentinel collection key for the did:ckb identity collection (32 bytes).
pub const DID_CKB_SENTINEL_COLLECTION: [u8; 32] = *b"did_ckb_collection______________";
/// Sentinel collection key for the `.cell` (DotCell) identity collection (32 bytes).
pub const DOTCELL_SENTINEL_COLLECTION: [u8; 32] = *b"dotcell_collection______________";
/// Sentinel collection key for clusterless Spore objects (32 bytes).
pub const SOLE_SPORES_SENTINEL_COLLECTION: [u8; 32] = *b"sole_spores_collection__________";

// ── The identity-standard table ─────────────────────────────────────────────
//
// Every place that turns a sentinel, a URL alias or a route back into an
// identity standard reads it from here. The table used to be retyped by hand at
// each read site, and `.cell` was left out of three copies (its activity feed
// read the object CF, its chart 400'd), so each per-standard property below is
// an exhaustive `match` — a new variant cannot compile until every column has
// its value — and the reverse lookups search [`IDENTITY_STANDARDS`].

/// Every identity standard, once. The reverse lookups below search this list.
pub const IDENTITY_STANDARDS: [IdentityStandard; 4] = [
    IdentityStandard::DotBit,
    IdentityStandard::BitCell,
    IdentityStandard::DidCkb,
    IdentityStandard::DotCell,
];

/// Position of a standard in [`IDENTITY_STANDARDS`]. The exhaustive match means
/// a new variant stops the build here until it is placed in the list, and the
/// const check below proves the list and the positions agree.
const fn identity_standard_position(standard: IdentityStandard) -> usize {
    match standard {
        IdentityStandard::DotBit => 0,
        IdentityStandard::BitCell => 1,
        IdentityStandard::DidCkb => 2,
        IdentityStandard::DotCell => 3,
    }
}

const _: () = {
    let mut index = 0;
    while index < IDENTITY_STANDARDS.len() {
        assert!(identity_standard_position(IDENTITY_STANDARDS[index]) == index);
        index += 1;
    }
};

/// The first byte of every `identity_data` key of a standard's items
/// ([`crate::keys::encode_identity_data_key`]): an explicit value per
/// standard, stable across releases, never the variant's position. Ids of
/// different standards are not one id space — the `.cell` sub-name `alice`
/// under `bit` has the label `alice.bit` and so, by construction, the id of
/// the `.bit` account `alice.bit` — so the standard is part of the row's key
/// (store layout 13, re-sync round D).
pub const fn identity_standard_key_byte(standard: IdentityStandard) -> u8 {
    match standard {
        IdentityStandard::DotBit => 0x01,
        IdentityStandard::BitCell => 0x02,
        IdentityStandard::DidCkb => 0x03,
        IdentityStandard::DotCell => 0x04,
    }
}

/// The standard whose `identity_data` key byte is `byte`, or `None` for a
/// byte no standard has: the inverse of [`identity_standard_key_byte`].
pub fn identity_standard_from_key_byte(byte: u8) -> Option<IdentityStandard> {
    IDENTITY_STANDARDS
        .into_iter()
        .find(|standard| identity_standard_key_byte(*standard) == byte)
}

const _: () = {
    let mut a = 0;
    while a < IDENTITY_STANDARDS.len() {
        let mut b = a + 1;
        while b < IDENTITY_STANDARDS.len() {
            assert!(
                identity_standard_key_byte(IDENTITY_STANDARDS[a])
                    != identity_standard_key_byte(IDENTITY_STANDARDS[b])
            );
            b += 1;
        }
        a += 1;
    }
};

/// The sentinel collection id an identity standard's collection rows are keyed by.
pub fn identity_sentinel_for(standard: IdentityStandard) -> &'static [u8; 32] {
    match standard {
        IdentityStandard::DotBit => &DOTBIT_SENTINEL_COLLECTION,
        IdentityStandard::BitCell => &BIT_CELL_SENTINEL_COLLECTION,
        IdentityStandard::DidCkb => &DID_CKB_SENTINEL_COLLECTION,
        IdentityStandard::DotCell => &DOTCELL_SENTINEL_COLLECTION,
    }
}

/// The identity standard a collection id is the sentinel of, or `None` for a
/// collection that is not an identity sentinel (an mNFT class, a cluster, …).
pub fn identity_sentinel_standard(collection_id: &[u8]) -> Option<IdentityStandard> {
    IDENTITY_STANDARDS
        .into_iter()
        .find(|standard| identity_sentinel_for(*standard).as_slice() == collection_id)
}

/// The URL aliases that name a standard's collection, lowercase. The route slug
/// and the wire value ([`IdentityStandard::asset_standard`]) are always among them.
pub fn identity_aliases(standard: IdentityStandard) -> &'static [&'static str] {
    match standard {
        IdentityStandard::DotBit => &["dotbit", ".bit"],
        IdentityStandard::BitCell => &["bit_cell", "bit-cell", ".bit-cell"],
        IdentityStandard::DidCkb => &["did:ckb", "did_ckb"],
        IdentityStandard::DotCell => &["dotcell", ".cell"],
    }
}

/// Resolve a URL alias (case-insensitive) to its identity standard.
pub fn identity_alias(raw: &str) -> Option<IdentityStandard> {
    let normalized = raw.to_ascii_lowercase();
    IDENTITY_STANDARDS
        .into_iter()
        .find(|standard| identity_aliases(*standard).contains(&normalized.as_str()))
}

/// The frontend route segment of a standard's collection page:
/// `/identities/{slug}`. A route segment, not the wire value — `bit_cell` on the
/// wire is `bit-cell` in a URL.
pub fn identity_route_slug(standard: IdentityStandard) -> &'static str {
    match standard {
        IdentityStandard::DotBit => "dotbit",
        IdentityStandard::BitCell => "bit-cell",
        IdentityStandard::DidCkb => "did:ckb",
        IdentityStandard::DotCell => "dotcell",
    }
}

/// The name a standard's collection is shown under when its aggregate carries
/// none.
pub fn identity_display_name(standard: IdentityStandard) -> &'static str {
    match standard {
        IdentityStandard::DotBit => ".bit",
        IdentityStandard::BitCell => ".bit Cell",
        IdentityStandard::DidCkb => "did:ckb",
        IdentityStandard::DotCell => ".cell",
    }
}

// ── `.cell` (DotCell) name cell types ───────────────────────────────────────
//
// The cell layouts these describe are data layout 3 (spec §1.2, verified
// byte-for-byte on both networks on 2026-09-23) and data layout 4 (read from
// 219 testnet outputs, 2026-12-05; no public source). The offset tables are
// the parser's (`ckbadger_indexer::parser::dotcell`). They live in the store
// crate because the identity entry (`IdentityExtra::DotCell`) is built from
// exactly these fields and both the indexer's parser and the API's read path
// must speak one vocabulary.

/// The data layout of a `.cell` name cell: its data's first byte with the high
/// bit cleared. THE one derivation of the layout from the first byte (the
/// parser's dispatch to an offset table and every reader of a stored name ask
/// it); [`dotcell_first_byte_high_bit`] is the rest of the byte.
pub fn dotcell_layout(first_byte: u8) -> u8 {
    first_byte & 0x7f
}

/// The high bit of a `.cell` name cell's first byte. THE one derivation. The
/// index keeps the byte as the chain has it and gives this bit no meaning: what
/// it means is not known (testnet's names have carried it since block
/// 23,213,534 on some writes and not on others; observed, no source).
pub fn dotcell_first_byte_high_bit(first_byte: u8) -> bool {
    first_byte & 0x80 != 0
}

/// One decoded record from a name cell's witness payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DotCellRecord {
    pub key: String,
    pub label: String,
    pub value: Vec<u8>,
    pub ttl: u32,
}

/// The decoded header + label of a `.cell` name cell.
///
/// `id` is derived, not stored on chain: `blake2b(label)[..20]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DotCellNameData {
    /// The data's first byte, as the chain has it: its layout is
    /// [`Self::layout`], its high bit [`Self::first_byte_high_bit`].
    pub first_byte: u8,
    pub records_hash: [u8; 32],
    pub next_id: [u8; 20],
    pub expired_at: u64,
    /// The owner, at the width the chain stores it: the first 20 bytes of
    /// the owner's lock script hash under layout 3
    /// ([`ParticipantId::LockPrefix`]), the whole lock script hash under
    /// layout 4 ([`ParticipantId::Lock`]). Never padded, never cut; the
    /// 20-byte prefix is derived ([`ParticipantId::prefix20`]).
    pub owner: ParticipantId,
    /// The manager, at the width the chain stores it (as [`Self::owner`]).
    pub manager: ParticipantId,
    pub label: String,
    pub id: [u8; 20],
}

/// The ONE definition of a `.cell` name id: `blake2b(label)[..20]` under CKB's
/// default personalization. Everything that needs a name id — the parser, the
/// sub-name parent link, API name lookups and the verify check — calls this.
pub fn derive_dotcell_id(label: &str) -> [u8; 20] {
    let mut hasher = ckb_hash::new_blake2b();
    hasher.update(label.as_bytes());
    let mut out = [0u8; 32];
    hasher.finalize(&mut out);
    let mut id = [0u8; 20];
    id.copy_from_slice(&out[..20]);
    id
}

impl DotCellNameData {
    /// The data layout ([`dotcell_layout`] of the first byte).
    pub fn layout(&self) -> u8 {
        dotcell_layout(self.first_byte)
    }

    /// The first byte's high bit ([`dotcell_first_byte_high_bit`]).
    pub fn first_byte_high_bit(&self) -> bool {
        dotcell_first_byte_high_bit(self.first_byte)
    }

    /// The ring root carries an empty label. It is protocol infrastructure,
    /// not an identity.
    pub fn is_root(&self) -> bool {
        self.label.is_empty()
    }

    /// `shop.alice` is a sub-name of `alice`; the grammar allows at most one
    /// dot, so the parent is everything after the first one.
    pub fn parent_label(&self) -> Option<&str> {
        self.label.split_once('.').map(|(_, parent)| parent)
    }

    pub fn parent_id(&self) -> Option<[u8; 20]> {
        self.parent_label().map(derive_dotcell_id)
    }
}

/// Standard-specific data for Identity entries, stored inline via bincode.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum IdentityExtra {
    /// .bit account metadata.
    DotBit {
        /// Account expiration timestamp (Unix epoch seconds).
        expired_at: Option<u64>,
        /// Account registration timestamp (Unix epoch seconds).
        #[serde(default)]
        registered_at: Option<u64>,
        /// Account status: 0=normal, 1=selling, 2=auction, 3=cross-chain, 4=approved-transfer.
        #[serde(default)]
        status: Option<u8>,
    },
    /// `.bit Cell` metadata. `account_id` links the companion DID asset to its
    /// canonical 20-byte .bit AccountCell identity without merging lifecycles.
    BitCell {
        account_id: Vec<u8>,
        expired_at: u64,
    },
    /// did:ckb identity: reserved for future fields.
    DidCkb,
    /// `.cell` name. Ownership is stored exactly as the chain stores it: the
    /// owner and the manager each a 20-byte lock-hash prefix under data layout
    /// 3, a whole lock hash under layout 4 ([`DotCellNameData::owner`]).
    DotCell {
        /// "alice" or "shop.alice"; `IdentityEntry.name` is this + ".cell".
        label: String,
        /// The deployment's type-script args.
        namespace_args: [u8; 20],
        /// The data's first byte, as the chain has it
        /// ([`DotCellNameData::first_byte`]).
        first_byte: u8,
        /// Unix seconds (u40 on chain).
        expired_at: u64,
        owner: ParticipantId,
        manager: ParticipantId,
        next_id: [u8; 20],
        records_hash: [u8; 32],
        /// Decoded from the creating transaction's witness, hash-verified.
        records: Vec<DotCellRecord>,
        /// `blake2b(label after the first '.')[..20]` for sub-names.
        parent_id: Option<[u8; 20]>,
    },
}

impl IdentityExtra {
    /// The identity standard whose extra this is (one exhaustive `match`): a
    /// row's extra must be its standard's ([`crate::identity_ops`]'s read
    /// refuses one that is not).
    pub fn standard(&self) -> IdentityStandard {
        match self {
            IdentityExtra::DotBit { .. } => IdentityStandard::DotBit,
            IdentityExtra::BitCell { .. } => IdentityStandard::BitCell,
            IdentityExtra::DidCkb => IdentityStandard::DidCkb,
            IdentityExtra::DotCell { .. } => IdentityStandard::DotCell,
        }
    }
}

/// An Identity entry stored in the `identity_data` column family, keyed by
/// its standard and its id ([`crate::keys::encode_identity_data_key`]): two
/// standards' items of one id are two rows.
///
/// Covers all identity standards: .bit AccountCell, `.bit Cell`, did:ckb and
/// the `.cell` name. Standard-specific data lives in `extra`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IdentityEntry {
    pub standard: IdentityStandard,
    pub owner_lock_hash: Option<Vec<u8>>,
    pub name: Option<String>,
    pub is_live: bool,
    pub created_at_block: i64,
    pub created_at_tx: Vec<u8>,
    /// Standard-specific payload (bincode-serialized, no JSON).
    pub extra: IdentityExtra,
    /// Set while the item is unread (store layout 15); see
    /// [`ObjectEntry::unread`].
    pub unread: Option<crate::unread::UnreadMark>,
}

/// The uniqueness-ring root of one `.cell` namespace (spec §1.4).
///
/// The root is protocol infrastructure — empty label, zero owner — so it is
/// never an identity; this row is what lets verify walk the ring from the root
/// without scanning every name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DotCellRingRoot {
    pub root_tx_hash: Vec<u8>,
    pub root_output_index: i16,
    /// The root cell's `next` — the first name in id order, or zero when the
    /// ring holds no names.
    pub first_id: [u8; 20],
    pub created_at_block: i64,
    /// Set while the root is unread (store layout 15): the last readable
    /// root's cell was consumed by a transaction that created, under the
    /// namespace's type script, a cell the read refuses and no readable
    /// root; the row keeps that last readable root ([`ObjectEntry::unread`]).
    pub unread: Option<crate::unread::UnreadMark>,
}

/// Pre-aggregated cluster (DOB collection) data, maintained inline by the indexer.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ClusterAggregate {
    pub name: Option<String>,
    pub description: Option<String>,
    pub total_count: i64,
    pub live_count: i64,
    pub owner_count: i64,
    #[serde(default)]
    pub btc_ckb_count: i64,
    #[serde(default)]
    pub pure_ckb_count: i64,
    #[serde(default)]
    pub decentralized_mixture_count: i64,
    #[serde(default)]
    pub centralized_mixture_count: i64,
    #[serde(default)]
    pub unknown_count: i64,
    /// Cumulative owned capacity (shannon) of all live spores in this cluster.
    #[serde(default)]
    pub owned_capacity: i128,
    /// Cumulative occupied capacity (shannon) of all live spores in this cluster.
    #[serde(default)]
    pub owned_knowledge: i128,
    /// The cluster's items that are unread ([`ObjectEntry::unread`]): moved
    /// at a freeze and at a re-read only (store layout 15).
    #[serde(default)]
    pub unread_count: i64,
}

/// Pre-aggregated mNFT collection data, maintained inline by the indexer.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MnftCollectionAggregate {
    pub name: Option<String>,
    pub standard: ObjectStandard,
    pub total_count: i64,
    pub live_count: i64,
    #[serde(default)]
    pub holders_count: i64,
    #[serde(default)]
    pub activities_count: i64,
    #[serde(default)]
    pub btc_ckb_count: i64,
    #[serde(default)]
    pub pure_ckb_count: i64,
    #[serde(default)]
    pub decentralized_mixture_count: i64,
    #[serde(default)]
    pub centralized_mixture_count: i64,
    #[serde(default)]
    pub unknown_count: i64,
    /// The collection's items that are unread ([`ObjectEntry::unread`]):
    /// moved at a freeze and at a re-read only (store layout 15).
    #[serde(default)]
    pub unread_count: i64,
}

/// Pre-aggregated Identity collection data, maintained inline by the indexer.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct IdentityCollectionAggregate {
    pub name: Option<String>,
    pub standard: IdentityStandard,
    pub total_count: i64,
    pub live_count: i64,
    pub holders_count: i64,
    pub activities_count: i64,
    /// The collection's items that are unread ([`ObjectEntry::unread`]):
    /// moved at a freeze and at a re-read only (store layout 15).
    #[serde(default)]
    pub unread_count: i64,
}

// ============================================
// Group G: Statistics
// ============================================

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DailyStats {
    pub blocks_count: i32,
    pub transactions_count: i32,
    pub cells_created: i32,
    pub cells_consumed: i32,
    pub capacity_transferred: i128,
    #[serde(default)]
    pub used_capacity_created: i128,
    #[serde(default)]
    pub used_capacity_consumed: i128,
    pub total_live_cells: i64,
    pub total_dead_cells: i64,
    pub total_all_cells: i64,
    pub total_data_size: i64,
    pub knowledge_size: Option<i128>,
    /// Sum of inter-block time deltas (ms) for blocks landing on this day.
    /// Combined with `block_time_count` this is the single source of truth for
    /// the day's average block time; `avg_block_time_ms()` derives it.
    #[serde(default)]
    pub block_time_sum_ms: i64,
    /// Number of inter-block time deltas accumulated into `block_time_sum_ms`.
    #[serde(default)]
    pub block_time_count: i32,
}

impl DailyStats {
    /// Derive the day's average block time (ms) from the stored sum and count.
    /// Returns `None` only when no deltas have been accumulated yet (a fresh
    /// day with at most one block — typically only the genesis day).
    pub fn avg_block_time_ms(&self) -> Option<i64> {
        if self.block_time_count > 0 {
            Some(self.block_time_sum_ms / self.block_time_count as i64)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HourlyStats {
    pub hour: i64,
    pub blocks_count: i32,
    pub transactions_count: i32,
    pub cells_created: i32,
    pub cells_consumed: i32,
    pub capacity_transferred: i128,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct EpochStats {
    pub epoch_number: i64,
    pub start_block: i64,
    pub end_block: Option<i64>,
    pub blocks_count: i32,
    pub length: i32,
    pub start_timestamp: DateTime<Utc>,
    pub end_timestamp: Option<DateTime<Utc>>,
    pub transactions_count: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MinerStats {
    pub miner_lock_hash: Vec<u8>,
    pub blocks_count: i32,
    pub last_block_number: i64,
}

/// Per-day block-level aggregates: difficulty, block count, uncle count.
///
/// Inter-block time lives on [`DailyStats`] only. This row deliberately does
/// not duplicate it: /charts/average-block-time and the /charts/hash-rate
/// divisor both read `DailyStats.block_time_sum_ms`, which every write path
/// (live, bulk, and reorg rollback repair) maintains.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DailyBlockStats {
    /// Sum of exact compact-target difficulty for every block in this day.
    pub difficulty_sum: u128,
    pub block_count: i32,
    pub total_uncles: i32,
}

/// A script's identity: its code hash and its hash type byte (data 0, type 1,
/// data1 2, data2 4).
pub type ScriptPair = (Vec<u8>, u8);

/// The scripts registry's label of ONE script, a `CF_SCRIPT_INFO` row keyed
/// by the script's pair (code hash, hash type) (`keys::encode_script_info_key`).
///
/// CKB identifies a script by the pair: the same code hash by `type` and by
/// `data` are two scripts (lane rd/api-lock-names). Label import is the only
/// writer, one row per registered deployment, the pseudo deployments (Zero
/// Lock, Type ID) included; the row carries no usage. A script's usage is its
/// `script_reference_info` row, keyed by the same pair.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptInfo {
    pub name: String,
    #[serde(default)]
    pub deprecated: bool,
    pub category: Option<String>,
    pub website: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScriptVersionInfo {
    pub version_hash: Vec<u8>,
    /// Complete imported metadata reference forms; only label import writes these.
    /// Kept sorted and unique, independently of observed chain deployments.
    pub registered_references: Vec<(Vec<u8>, u8)>,
    /// Exact code-bearing type-id observations (type hash, block), in chain order.
    /// Domain metadata; populated inline and undone with its deployment block.
    pub type_id_deployments: Vec<(Vec<u8>, i64)>,
    pub name: Option<String>,
    #[serde(default)]
    pub family_id: Option<String>,
    #[serde(default)]
    pub deprecated: bool,
    pub category: Option<String>,
    pub website: Option<String>,
    pub description: Option<String>,
    pub lock_cells_count: i64,
    pub lock_live_cells_count: i64,
    pub lock_capacity_sum: i128,
    pub lock_owned_capacity_sum: i128,
    #[serde(default)]
    pub lock_used_capacity_sum: i128,
    #[serde(default)]
    pub lock_owned_knowledge_sum: i128,
    pub type_cells_count: i64,
    pub type_live_cells_count: i64,
    pub type_capacity_sum: i128,
    pub type_owned_capacity_sum: i128,
    #[serde(default)]
    pub type_used_capacity_sum: i128,
    #[serde(default)]
    pub type_owned_knowledge_sum: i128,
    #[serde(default)]
    pub canonical_reference_hash: Option<Vec<u8>>,
    #[serde(default)]
    pub canonical_hash_type: Option<u8>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScriptFamilyInfo {
    pub family_id: String,
    pub name: String,
    pub description: Option<String>,
    pub website: Option<String>,
    pub category: Option<String>,
    #[serde(default)]
    pub deprecated: bool,
    pub versions_count: i64,
    pub live_cells_count: i64,
    pub cells_count: i64,
    pub lock_cells_count: i64,
    pub type_cells_count: i64,
    pub owned_capacity_sum: i128,
    pub owned_knowledge_sum: i128,
    /// The retired Type ID reference the registry declares as this script (registry 14,
    /// `[<network>.retired]`); `None` for every other family. Label import is its one writer;
    /// the rollup carries it as it found it. A row written without the field (a layout-14 store
    /// written before registry 14) lacks its byte and is refused when read: bincode reads every
    /// field in order, so nothing defaults it (`get_script_family` fails, naming the family).
    pub retired_type_id: Option<RetiredTypeId>,
}

impl ScriptFamilyInfo {
    /// The row a rollback writes back for a family row (lane I6B; READ-I6B R4): this row (a
    /// journaled previous value) with the registry's fields of `now`, the row as it stands
    /// before the rollback. Who writes each field:
    /// - `name`, `description`, `website`, `category`, `retired_type_id`: label import alone,
    ///   outside the block journal (`OUTSIDE_JOURNAL`); the rollup carries them as it found
    ///   them. Taken from `now`: a journaled previous value of them may be words the import has
    ///   since replaced, and no block would write them again.
    /// - `deprecated`, `versions_count` and the usage counts and sums: the block writer's
    ///   script rollup, journaled, which recomputes every family's at each block it runs (from
    ///   the version rows and the script references' usage); label import also writes
    ///   `versions_count`, outside the journal, at a start where version rows changed. Taken
    ///   from this row: the values at the end of the fork point, which the next block's rollup
    ///   recomputes in any case.
    /// - `family_id`: the key, equal on both sides.
    ///
    /// The struct is destructured below with no `..`: a field added to the row does not
    /// compile here until it is placed on one side.
    pub fn with_registry_fields_of(self, now: &ScriptFamilyInfo) -> anyhow::Result<Self> {
        let ScriptFamilyInfo {
            family_id,
            // label import's: taken from `now`
            name: _,
            description: _,
            website: _,
            category: _,
            retired_type_id: _,
            // the rollup's (`versions_count` label import's too): from the journaled row
            deprecated,
            versions_count,
            live_cells_count,
            cells_count,
            lock_cells_count,
            type_cells_count,
            owned_capacity_sum,
            owned_knowledge_sum,
        } = self;
        anyhow::ensure!(
            family_id == now.family_id,
            "script family row {family_id:?} restored over the row of family {:?}",
            now.family_id
        );
        Ok(ScriptFamilyInfo {
            family_id,
            name: now.name.clone(),
            description: now.description.clone(),
            website: now.website.clone(),
            category: now.category.clone(),
            retired_type_id: now.retired_type_id.clone(),
            deprecated,
            versions_count,
            live_cells_count,
            cells_count,
            lock_cells_count,
            type_cells_count,
            owned_capacity_sum,
            owned_knowledge_sum,
        })
    }
}

/// A Type ID reference the registry declares retired, as a script of its own (registry 14): its
/// code cell was consumed with no successor at `retired_at_block`, so from that block on it runs
/// nothing and has the declaring family ([`crate::ScriptFamilyMembershipIndex`]). It registers
/// none of the binaries its code cell held: a binary has the family the registry or a registered
/// Type ID's lineage gives it, or none.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RetiredTypeId {
    /// The Type ID reference (its type script's hash), 32 bytes.
    pub reference_hash: Vec<u8>,
    /// The block whose transaction consumed its code cell with no successor.
    pub retired_at_block: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScriptReferenceInfo {
    pub reference_hash: Vec<u8>,
    pub hash_type: u8,
    pub lock_cells_count: i64,
    pub lock_live_cells_count: i64,
    pub lock_capacity_sum: i128,
    pub lock_owned_capacity_sum: i128,
    #[serde(default)]
    pub lock_used_capacity_sum: i128,
    #[serde(default)]
    pub lock_owned_knowledge_sum: i128,
    pub type_cells_count: i64,
    pub type_live_cells_count: i64,
    pub type_capacity_sum: i128,
    pub type_owned_capacity_sum: i128,
    #[serde(default)]
    pub type_used_capacity_sum: i128,
    #[serde(default)]
    pub type_owned_knowledge_sum: i128,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ScriptDailyDelta {
    /// Net live capacity change in shannons for this script deployment + kind + day.
    pub owned_capacity_delta: i128,
    /// Net live used capacity change in shannons for this script deployment + kind + day.
    pub owned_knowledge_delta: i128,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct TokenDailyDelta {
    /// Net live capacity change in shannons for this token's cells on a day.
    pub owned_capacity_delta: i128,
    /// Net live used capacity change in shannons for this token's cells on a day.
    pub owned_knowledge_delta: i128,
    /// Canonical transactions that day that created or consumed at least one
    /// cell of this token (any sUDT/xUDT-typed cell, `token_daily_member`).
    /// Every row has at least one: a token day only exists because a
    /// transaction touched the token's cells.
    pub tx_count: u64,
    /// Exact sum of that day's mint amounts: the token transfer records with
    /// `is_mint` (`UdtParser::build_transfers_from_cells`, the facts the
    /// Transactions tab shows). The day's signed supply change is
    /// `minted - burned`; two unsigned sums keep it exact past `i128`.
    pub minted: ckbadger_common::TokenBalance,
    /// Exact sum of that day's burn amounts (`is_burn` transfer records).
    pub burned: ckbadger_common::TokenBalance,
    /// How many mint transfer records that day (`0` exactly when `minted`
    /// is zero: a mint record always moves a positive amount).
    pub mint_count: u64,
    /// How many burn transfer records that day (`0` exactly when `burned`
    /// is zero).
    pub burn_count: u64,
    /// Canonical transactions that day with at least one transfer record of
    /// this token (`token_transfers`): the token's Activities / Transactions
    /// tabs list exactly these, and their `total` is the sum of this field.
    /// A subset of `tx_count`, which also counts transactions that only
    /// rewrite cells without moving an amount between locks.
    pub transfer_tx_count: u64,
    /// Net live cells of this token that day: every member cell (the same
    /// set as the capacity deltas, `token_daily_member`) a transaction
    /// created adds one, every one it consumed subtracts one. The token's
    /// live cell count is the running sum through the tip
    /// ([`token_live_cells_from_daily`](crate::token_live_cells_from_daily)),
    /// the one source `/tokens` and `/tokens/{hash}` serve as `cellsCount`.
    pub live_cells_delta: i64,
}

/// One token transfer record's supply facts: `(is_mint, is_burn, amount)`.
pub type TokenTransferFact = (bool, bool, ckbadger_common::TokenBalance);

impl TokenDailyDelta {
    /// Fold one transaction's transfer records of this token
    /// (`UdtParser::build_transfers_from_cells`, the records `token_transfers`
    /// holds and the Transactions tab shows), given as `(is_mint, is_burn,
    /// amount)`: the transaction counts once in `transfer_tx_count`, and each
    /// mint / burn record adds to the day's supply sums and counts. Both sync
    /// paths call this once per (transaction, token).
    pub fn add_transfer_tx(&mut self, records: &[TokenTransferFact]) -> anyhow::Result<()> {
        anyhow::ensure!(
            !records.is_empty(),
            "a transfer transaction without transfer records"
        );
        self.transfer_tx_count = self
            .transfer_tx_count
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("token daily transfer_tx_count overflow"))?;
        for (is_mint, is_burn, amount) in records {
            let (sum, count) = match (*is_mint, *is_burn) {
                (true, false) => (&mut self.minted, &mut self.mint_count),
                (false, true) => (&mut self.burned, &mut self.burn_count),
                (false, false) => continue,
                (true, true) => {
                    anyhow::bail!("a token transfer record cannot be both a mint and a burn")
                }
            };
            *sum = sum.checked_add(amount).ok_or_else(|| {
                anyhow::anyhow!("token daily supply sum overflow: {sum} + {amount}")
            })?;
            *count = count
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("token daily supply record count overflow"))?;
        }
        Ok(())
    }

    /// Add another contribution of the same token day, every field checked.
    pub fn merge(&mut self, other: &Self) -> anyhow::Result<()> {
        let overflow = |field: &str| anyhow::anyhow!("token daily {field} overflow");
        self.owned_capacity_delta = self
            .owned_capacity_delta
            .checked_add(other.owned_capacity_delta)
            .ok_or_else(|| overflow("capacity delta"))?;
        self.owned_knowledge_delta = self
            .owned_knowledge_delta
            .checked_add(other.owned_knowledge_delta)
            .ok_or_else(|| overflow("knowledge delta"))?;
        self.tx_count = self
            .tx_count
            .checked_add(other.tx_count)
            .ok_or_else(|| overflow("tx_count"))?;
        self.minted = self
            .minted
            .checked_add(&other.minted)
            .ok_or_else(|| overflow("minted"))?;
        self.burned = self
            .burned
            .checked_add(&other.burned)
            .ok_or_else(|| overflow("burned"))?;
        self.mint_count = self
            .mint_count
            .checked_add(other.mint_count)
            .ok_or_else(|| overflow("mint_count"))?;
        self.burn_count = self
            .burn_count
            .checked_add(other.burn_count)
            .ok_or_else(|| overflow("burn_count"))?;
        self.transfer_tx_count = self
            .transfer_tx_count
            .checked_add(other.transfer_tx_count)
            .ok_or_else(|| overflow("transfer_tx_count"))?;
        self.live_cells_delta = self
            .live_cells_delta
            .checked_add(other.live_cells_delta)
            .ok_or_else(|| overflow("live_cells_delta"))?;
        Ok(())
    }

    /// The token's supply after this day, given its supply before it:
    /// `supply + minted - burned`, exact. `Ok(None)` when the day burns more
    /// than there is (a write-path bug the caller reports with its context);
    /// an error only if the sum leaves the 256-bit balance domain. The one
    /// supply step every reader (verify, the token history) uses.
    pub fn apply_supply(
        &self,
        supply: &ckbadger_common::TokenBalance,
    ) -> anyhow::Result<Option<ckbadger_common::TokenBalance>> {
        let raised = supply
            .checked_add(&self.minted)
            .ok_or_else(|| anyhow::anyhow!("supply {supply} + minted {} overflows", self.minted))?;
        Ok(raised.checked_sub(&self.burned))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ClusterDailyDelta {
    /// Net live capacity change in shannons for this cluster's spores on a day.
    pub owned_capacity_delta: i128,
    /// Net live used capacity change in shannons for this cluster's spores on a day.
    pub owned_knowledge_delta: i128,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SporeDailyDelta {
    /// Net live capacity change in shannons for this spore on a day.
    pub owned_capacity_delta: i128,
    /// Net live used capacity change in shannons for this spore on a day.
    pub owned_knowledge_delta: i128,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SporeTypeIndex {
    pub spore_id: Vec<u8>,
    pub cluster_id: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MnftDailyDelta {
    /// Net live capacity change in shannons for this mNFT collection on a day.
    pub owned_capacity_delta: i128,
    /// Net live used capacity change in shannons for this mNFT collection on a day.
    pub owned_knowledge_delta: i128,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MnftTypeIndex {
    pub collection_id: Vec<u8>,
}

// ============================================
// Group G2: HODL Wave
// ============================================

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DailyHodlWave {
    pub band_24h: i128,
    pub band_1d_1w: i128,
    pub band_1w_1m: i128,
    pub band_1m_3m: i128,
    pub band_3m_6m: i128,
    pub band_6m_1y: i128,
    pub band_1y_3y: i128,
    pub band_gt_3y: i128,
    pub holder_count: i64,
}

// ============================================
// Group G3: Cell Distribution & Address Cohort
// ============================================

/// Daily snapshot of live cell distribution by size bucket.
/// Materialized by the indexer at each day boundary.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DailyCellDistribution {
    /// Cell count and capacity by size bucket: <100, 100-1k, 1k-10k, 10k-100k, 100k-1m, >=1m CKB
    pub size_bucket_counts: [i64; 6],
    pub size_bucket_capacities: [i128; 6],
}

/// Daily snapshot of address cohort retention data.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DailyAddressCohort {
    pub cohorts: Vec<AddressCohortEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddressCohortEntry {
    pub cohort_month: String, // "YYYY-MM"
    pub used_capacity: i128,
    pub total_balance: i128,
}

/// The HODL wave tracker's scalars, one `sync_meta` row (`hodl_cursor`). With
/// the `hodl_capacity_by_date` rows it is the tracker's whole persisted state
/// at `last_processed_block`; both are written in the scope of every block
/// that moves them, so the block journal restores them on a rollback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HodlTrackerCursor {
    /// Addresses holding at least one live cell.
    pub holder_count: i64,
    /// UTC+8 day (`YYYYMMDD`) of `last_processed_block`: the open day, whose
    /// snapshot the first block of the next day seals.
    pub last_snapshot_date: String,
    pub last_processed_block: i64,
}

/// The cell-distribution tracker's scalars, one `sync_meta` row
/// (`cell_dist_cursor`); its cohort accumulator is the
/// `cell_dist_cohort_by_month` rows. See [`HodlTrackerCursor`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellDistTrackerCursor {
    /// Live cell count per size bucket.
    pub count_by_bucket: [i64; 6],
    /// Live occupied capacity (shannons) per size bucket.
    pub total_capacity_by_bucket: [i128; 6],
    /// UTC+8 day (`YYYYMMDD`) of `last_processed_block`.
    pub last_snapshot_date: String,
    pub last_processed_block: i64,
}

// ============================================
// Group H: System
// ============================================

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncStatus {
    pub tip_block_number: i64,
    pub tip_block_hash: Vec<u8>,
    pub total_transactions: i64,
    pub total_cells_created: i64,
    pub total_cells_consumed: i64,
    pub last_synced_at: i64,
    #[serde(default)]
    pub sync_started_at: Option<i64>,
    #[serde(default)]
    pub sync_started_block: i64,
    #[serde(default)]
    pub sync_ema_rate: Option<f64>,
    #[serde(default)]
    pub bulk_sync_completed_at: Option<i64>,
    #[serde(default)]
    pub bulk_sync_completed_block: Option<i64>,
    pub deep_fork_detected: bool,
    pub deep_fork_info: Option<DeepForkInfo>,
}

/// Exact block-end live-cell classification published by the indexer.
///
/// `live_cells` is deliberately not persisted: it is the checked sum of the
/// three mutually-exclusive classes, so a stored total can never drift from
/// its partition. Every field has a fixed-width binary representation.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct LiveCellSummary {
    pub tip_block_number: i64,
    pub tip_block_hash: [u8; 32],
    /// The live cells in the Nervos DAO lifecycle: deposits and withdrawing
    /// cells (a Nervos DAO-typed cell of 8 bytes of data, `DaoPhase::Deposit`
    /// / `Withdrawing`). The indexer holds it equal to its lifecycle's
    /// status-0/1 records before every live commit.
    pub dao: u64,
    /// Every other live cell with a type script: a Nervos DAO-typed cell
    /// whose data is not 8 bytes (`DaoPhase::Unspendable`, in no DAO
    /// lifecycle, lane X7) included. "Non-DAO" names the DAO lifecycle, not
    /// the type script.
    pub typed_non_dao: u64,
    /// The live cells without a type script.
    pub plain: u64,
    pub data_bearing: u64,
}

impl LiveCellSummary {
    pub fn live_cells(&self) -> anyhow::Result<u64> {
        self.dao
            .checked_add(self.typed_non_dao)
            .and_then(|value| value.checked_add(self.plain))
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "live-cell summary class total overflow: block={} dao={} typed_non_dao={} plain={}",
                    self.tip_block_number,
                    self.dao,
                    self.typed_non_dao,
                    self.plain,
                )
            })
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        if self.tip_block_number < 0 {
            anyhow::bail!(
                "live-cell summary has negative tip block: block={}",
                self.tip_block_number
            );
        }
        let live_cells = self.live_cells()?;
        if self.data_bearing > live_cells {
            anyhow::bail!(
                "live-cell summary data-bearing count exceeds live cells: block={} data_bearing={} live_cells={}",
                self.tip_block_number,
                self.data_bearing,
                live_cells,
            );
        }
        Ok(())
    }

    pub fn validate_against_sync_totals(
        &self,
        total_cells_created: i64,
        total_cells_consumed: i64,
    ) -> anyhow::Result<()> {
        self.validate()?;
        if total_cells_created < 0 || total_cells_consumed < 0 {
            anyhow::bail!(
                "live-cell summary cannot validate against negative sync totals: block={} created={} consumed={}",
                self.tip_block_number,
                total_cells_created,
                total_cells_consumed,
            );
        }
        let expected = total_cells_created
            .checked_sub(total_cells_consumed)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "live-cell summary sync total subtraction overflow: block={} created={} consumed={}",
                    self.tip_block_number,
                    total_cells_created,
                    total_cells_consumed,
                )
            })?;
        if expected < 0 {
            anyhow::bail!(
                "live-cell summary sync totals imply a negative live-cell count: block={} created={} consumed={}",
                self.tip_block_number,
                total_cells_created,
                total_cells_consumed,
            );
        }
        let actual = self.live_cells()?;
        let expected = u64::try_from(expected).map_err(|_| {
            anyhow::anyhow!(
                "live-cell summary expected count conversion failed: block={} expected={}",
                self.tip_block_number,
                expected,
            )
        })?;
        if actual != expected {
            anyhow::bail!(
                "live-cell summary disagrees with sync totals: block={} summary_live_cells={} created={} consumed={} expected_live_cells={}",
                self.tip_block_number,
                actual,
                total_cells_created,
                total_cells_consumed,
                expected,
            );
        }
        Ok(())
    }
}

/// The chain part of [`SyncStatus`]: the store's tip and its running totals,
/// journaled per block under `sync_meta` `sync_status`, so a rollback
/// restores it with the blocks.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncChainStatus {
    pub tip_block_number: i64,
    pub tip_block_hash: Vec<u8>,
    pub total_transactions: i64,
    pub total_cells_created: i64,
    pub total_cells_consumed: i64,
}

/// The runtime part of [`SyncStatus`]: the running process's telemetry, the
/// bulk-completion record and the deep-fork state, written outside the
/// journal under `sync_meta` `sync_runtime`. None of it is chain state, so a
/// rollback never restores it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncRuntimeStatus {
    pub last_synced_at: i64,
    pub sync_started_at: Option<i64>,
    pub sync_started_block: i64,
    pub sync_ema_rate: Option<f64>,
    pub bulk_sync_completed_at: Option<i64>,
    pub bulk_sync_completed_block: Option<i64>,
    pub deep_fork_detected: bool,
    pub deep_fork_info: Option<DeepForkInfo>,
}

impl SyncRuntimeStatus {
    pub fn init_sync_start(&mut self, start_block: i64, is_bulk_sync: bool) {
        if is_bulk_sync {
            let should_start_new_bulk_session = self.sync_started_at.is_none()
                || self.bulk_sync_completed_at.is_some()
                || start_block < self.sync_started_block;

            if should_start_new_bulk_session {
                self.sync_started_at = Some(chrono::Utc::now().timestamp());
                self.sync_started_block = start_block;
                self.bulk_sync_completed_at = None;
                self.bulk_sync_completed_block = None;
            }
        } else {
            if self.sync_started_at.is_none() || start_block < self.sync_started_block {
                self.sync_started_at = Some(chrono::Utc::now().timestamp());
            }
            self.sync_started_block = start_block;
        }
    }

    pub fn mark_bulk_sync_completed(&mut self, chain_tip: i64) {
        if self.bulk_sync_completed_at.is_none() {
            self.bulk_sync_completed_at = Some(chrono::Utc::now().timestamp());
            self.bulk_sync_completed_block = Some(chain_tip);
        }
    }
}

impl SyncStatus {
    /// The journaled chain part.
    pub fn chain(&self) -> SyncChainStatus {
        SyncChainStatus {
            tip_block_number: self.tip_block_number,
            tip_block_hash: self.tip_block_hash.clone(),
            total_transactions: self.total_transactions,
            total_cells_created: self.total_cells_created,
            total_cells_consumed: self.total_cells_consumed,
        }
    }

    /// The unjournaled runtime part.
    pub fn runtime(&self) -> SyncRuntimeStatus {
        SyncRuntimeStatus {
            last_synced_at: self.last_synced_at,
            sync_started_at: self.sync_started_at,
            sync_started_block: self.sync_started_block,
            sync_ema_rate: self.sync_ema_rate,
            bulk_sync_completed_at: self.bulk_sync_completed_at,
            bulk_sync_completed_block: self.bulk_sync_completed_block,
            deep_fork_detected: self.deep_fork_detected,
            deep_fork_info: self.deep_fork_info.clone(),
        }
    }

    pub fn from_parts(chain: SyncChainStatus, runtime: SyncRuntimeStatus) -> Self {
        Self {
            tip_block_number: chain.tip_block_number,
            tip_block_hash: chain.tip_block_hash,
            total_transactions: chain.total_transactions,
            total_cells_created: chain.total_cells_created,
            total_cells_consumed: chain.total_cells_consumed,
            last_synced_at: runtime.last_synced_at,
            sync_started_at: runtime.sync_started_at,
            sync_started_block: runtime.sync_started_block,
            sync_ema_rate: runtime.sync_ema_rate,
            bulk_sync_completed_at: runtime.bulk_sync_completed_at,
            bulk_sync_completed_block: runtime.bulk_sync_completed_block,
            deep_fork_detected: runtime.deep_fork_detected,
            deep_fork_info: runtime.deep_fork_info,
        }
    }

    /// [`SyncRuntimeStatus::init_sync_start`] on this status's runtime part
    /// (the one rule).
    pub fn init_sync_start(&mut self, start_block: i64, is_bulk_sync: bool) {
        let mut runtime = self.runtime();
        runtime.init_sync_start(start_block, is_bulk_sync);
        *self = Self::from_parts(self.chain(), runtime);
    }

    /// [`SyncRuntimeStatus::mark_bulk_sync_completed`] on this status's
    /// runtime part (the one rule).
    pub fn mark_bulk_sync_completed(&mut self, chain_tip: i64) {
        let mut runtime = self.runtime();
        runtime.mark_bulk_sync_completed(chain_tip);
        *self = Self::from_parts(self.chain(), runtime);
    }

    pub fn bulk_sync_total_seconds(&self) -> Option<i64> {
        let started = self.sync_started_at?;
        let completed = self.bulk_sync_completed_at?;
        Some(completed - started)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimeStatus {
    #[serde(default)]
    pub active_run_id: Option<String>,
    #[serde(default)]
    pub last_run_id: Option<String>,
    #[serde(default)]
    pub run_started_at: i64,
    #[serde(default)]
    pub last_heartbeat_at: i64,
    #[serde(default)]
    pub last_heartbeat_block: i64,
    #[serde(default)]
    pub last_heartbeat_target_block: i64,
    #[serde(default)]
    pub last_heartbeat_stage: Option<String>,
    #[serde(default)]
    pub last_heartbeat_oom_events: Option<u64>,
    #[serde(default)]
    pub last_heartbeat_oom_kill_events: Option<u64>,
    #[serde(default)]
    pub last_shutdown_reason: Option<String>,
    #[serde(default)]
    pub last_exit_code: Option<i32>,
    #[serde(default)]
    pub last_incident_id: Option<String>,
    #[serde(default)]
    pub last_incident_at: i64,
    #[serde(default)]
    pub last_incident_summary: Option<String>,
    #[serde(default)]
    pub last_shutdown_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BulkBuildSessionMarker {
    pub run_id: String,
    pub started_at: i64,
    pub start_block: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeepForkInfo {
    pub db_tip: i64,
    pub db_tip_hash: Vec<u8>,
    pub chain_tip: i64,
    pub chain_tip_hash: Vec<u8>,
    pub depth: i32,
    pub fork_point: i64,
}

/// How the indexer answered a detected fork.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum ReorgEventKind {
    /// Depth within the automatic limit: rolled back and re-synced in place.
    Automatic,
    /// Depth beyond the automatic limit: sync paused for operator intervention.
    Deep,
}

/// One persisted reorg observation.
///
/// Detection facts remain verbatim. The writer adds reversal links only when
/// later canonical replay proves an abandoned tip has been restored; readers
/// never infer a historical reversal from the current chain. `/forks` reports these
/// fields directly, so a field that is not recorded here cannot be reported.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReorgEvent {
    /// Unix seconds at detection.
    pub detected_at: i64,
    pub kind: ReorgEventKind,
    /// Last common ancestor: the block the DB was rolled back to.
    pub fork_point: i64,
    pub fork_point_hash: Vec<u8>,
    /// DB tip on the abandoned branch at detection time.
    pub old_tip: i64,
    pub old_tip_hash: Vec<u8>,
    /// The first block the switch dropped: height `fork_point + 1` on the
    /// abandoned branch, the second half of the event's D7 address
    /// `/forks/<fork_point>/<first 8 hex digits>`. Read from the indexer's own
    /// headers before the rollback deletes them, after proving the branch
    /// `fork_point_hash -> first orphan -> ... -> old_tip_hash` links. `None`
    /// exactly for a deep-fork detection, which rolls nothing back.
    pub first_orphan_hash: Option<[u8; 32]>,
    /// Chain tip on the winning branch at detection time.
    pub new_tip: i64,
    pub new_tip_hash: Vec<u8>,
    /// Canonical hash at `new_tip` during reconciliation when it superseded
    /// the tip observed at detection. None when the observation survived.
    pub superseded_by_tip_hash: Option<Vec<u8>>,
    /// A new fork event or cleanup below this observation's fork point began
    /// before reconciliation finished.
    /// Independent of supersession; always false for a paused deep fork.
    pub reconcile_interrupted: bool,
    pub depth: i32,
    /// Blocks actually removed by the rollback (0 for a paused deep fork,
    /// which rolls nothing back).
    pub orphaned_blocks: i64,
    /// Transactions actually removed by the rollback.
    pub orphaned_txs: i64,
    /// Later automatic switch that restored this event's abandoned tip.
    /// Full history key, never a guessed current-canonical flag.
    pub reverted_by_event: Option<String>,
    /// Prior observations reversed by this switch, proved after canonical replay.
    pub reverses_events: Vec<String>,
}

/// One history row: the persisted event plus the identity of its history key.
#[derive(Debug, Clone)]
pub struct ReorgEventRecord {
    /// Full `reorg:<ms>:<uuid>` history key; also the pagination cursor.
    pub key: String,
    /// Detection time in milliseconds, parsed from the key. This is the public
    /// event id: the uuid segment only breaks same-millisecond ties.
    pub detected_at_ms: i64,
    pub event: ReorgEvent,
}

/// What this store guarantees about rolling the chain view back.
///
/// `coverage_floor_block` is the lowest block a shallow reorg can still be
/// undone to: block journal rows at or below it have been pruned. A rollback
/// target below the floor is a hard error — there is no honest way to
/// reconstruct those rows, and fabricating one would be exactly the silent
/// repair this whole change removes.
///
/// The contract describes which journal rows exist, so it is written outside
/// the journal (`StoreBatch::put_entity_stats_undo_contract`): a rollback never
/// restores an older floor over rows the prune already deleted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntityStatsUndoContract {
    /// Format version of the entity-stats undo contract.
    pub version: u32,
    /// Lowest block still coverable by the block journal.
    pub coverage_floor_block: i64,
    /// Committed tip when the floor was last advanced.
    pub updated_at_block: i64,
}

/// Current contract version. Bump only alongside a format change that makes
/// existing entries unreadable; the startup check then rejects older stores.
pub const ENTITY_STATS_UNDO_CONTRACT_VERSION: u32 = 1;

/// Which per-entity hourly family a retention state row describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HourlyRetentionFamily {
    /// `TOKEN_HOURLY` in `CF_STATS_TOKEN`.
    Token,
    /// `OBJECT_HOURLY` in `CF_STATS_MNFT`.
    Mnft,
}

impl HourlyRetentionFamily {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Token => "token",
            Self::Mnft => "mnft",
        }
    }
}

/// What this store has actually deleted from one hourly family.
///
/// This is the evidence that a missing hourly bucket is legitimate retention
/// rather than corruption. A verifier that cannot see it must report
/// `unknown`, never "zero" — which is why the boundary is persisted rather
/// than recomputed from the reader's wall clock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HourlyRetentionState {
    pub policy_version: u32,
    pub family: HourlyRetentionFamily,
    /// Highest cutoff hour whose deletions are COMPLETE for this family, i.e.
    /// the boundary a reader may trust: every bucket below it is gone, every
    /// bucket above it is either present or was never written. Advanced only
    /// when a round reaches the end of the family, and monotonic — a clock that
    /// goes backwards does not un-delete anything.
    pub executed_cutoff_hour: i64,
    /// Cutoff the in-flight round is sweeping towards, `None` when no round is
    /// in flight. Deletions below it have happened only up to `cursor`, so this
    /// is diagnostic: never use it as the retention boundary.
    pub round_in_progress_cutoff_hour: Option<i64>,
    /// Where the current round stopped; `None` once the round is complete.
    pub cursor: Option<Vec<u8>>,
    pub round_started_at: i64,
    pub round_completed_at: Option<i64>,
}

pub const HOURLY_RETENTION_POLICY_VERSION: u32 = 1;

/// Memory/storage statistics for monitoring.
#[derive(Debug, Clone, Default)]
pub struct MemoryStats {
    /// Estimated number of live cells (from RocksDB estimate-num-keys on live_cells CF).
    pub live_cells_count: Option<u64>,
    /// Estimated number of consumed cells (from consumed_cells CF).
    pub consumed_cells_count: Option<u64>,
    /// Estimated bytes used by consumed_cells CF (live-data estimate plus memtable bytes).
    pub consumed_cells_bytes: Option<u64>,
    /// Source used to estimate consumed_cells_bytes: live+mem when available.
    pub consumed_cells_bytes_source: Option<&'static str>,
    /// Estimated number of cached block headers.
    pub block_headers_count: Option<u64>,
    /// Estimated number of address entries in addr_balance column family.
    pub addr_balance_count: Option<u64>,
    /// Estimated number of canonical cells in `cells` column family.
    pub cells_count: Option<u64>,
    pub memory_bytes: Option<u64>,
    pub memtable_bytes: Option<u64>,
    pub block_cache_bytes: usize,
    pub table_readers_bytes: Option<u64>,
    /// Estimated bytes pending compaction across all CFs
    pub compaction_pending_bytes: Option<u64>,
    /// Number of currently running compactions
    pub num_running_compactions: Option<u64>,
    /// Total SST file size on disk (all CFs)
    pub sst_files_size: Option<u64>,
    /// Total L0 files across all CFs (sum)
    pub l0_files_count: Option<u64>,
    /// Max L0 files in any single CF (the actual write stall trigger)
    pub l0_files_max: Option<u64>,
    /// Name of the CF with the most L0 files
    pub l0_worst_cf: Option<String>,
    /// Total immutable memtables across all CFs (waiting for flush)
    pub immutable_memtables: Option<u64>,
    /// Total SST files across every level of every CF. With `atomic_flush` one
    /// flush round creates one file per written CF, so this is the direct
    /// outcome of flush frequency (7,148 / 5,343 files on 2026-09-22).
    pub sst_files_total: Option<u64>,
    /// Size of the MANIFEST this DB is currently writing. A secondary replays
    /// it on open, so an unbounded MANIFEST is what made the API domain
    /// secondary take 596 s to open (51 MB MANIFEST).
    ///
    /// Flush ROUND counts are deliberately absent: RocksDB exposes no
    /// cumulative flush counter (`num-running-flushes` and
    /// `mem-table-flush-pending` are instantaneous gauges), so the
    /// authoritative number is the `flush_started` events in the RocksDB LOG.
    /// `sst_files_total` and `manifest_bytes` are the exact standing
    /// consequences of flush frequency, and are what P3.3 compares.
    pub manifest_bytes: Option<u64>,
    /// Top column families by estimated live data size: (name, bytes)
    pub top_cf_sizes: Option<Vec<(String, u64)>>,
    /// WriteBufferManager current usage in bytes
    pub wbm_usage_bytes: usize,
    /// WriteBufferManager budget (buffer_size) in bytes
    pub wbm_budget_bytes: usize,
}

// ============================================
// Group I: Activities
// ============================================

// Tag bit flags for TxActions / ParticipantDelta classification.
pub const TAG_TOKEN: u16 = 1 << 0;
pub const TAG_OBJECT: u16 = 1 << 1;
pub const TAG_IDENTITY: u16 = 1 << 2;
pub const TAG_DAO: u16 = 1 << 3;
pub const TAG_PROTOCOL: u16 = 1 << 4;
pub const TAG_CELLBASE: u16 = 1 << 5;
/// A type script ran for this party that moved none of its items: an unrecognised one (the
/// transaction's `type_calls`), or a recognised one with no item change and no DAO step (C7: a
/// wallet merging its own token cells). The transaction is then a script call.
pub const TAG_TYPE_CALL: u16 = 1 << 6;
pub const TAG_LOCK_CALL: u16 = 1 << 7;
/// The participant's lock is the lock of at least one input of the
/// transaction: a cell of its was consumed, so it sent (the owner's
/// "senders"). Decided by the inputs' locks alone, whatever their capacity;
/// a cellbase and a party a protocol names but whose lock holds no cell in
/// the transaction never carry it. Set once, by the activity builder that
/// serves live sync and bulk build; read through [`ParticipantDelta::sent`].
pub const TAG_INPUT: u16 = 1 << 8;

/// What kind of item an `ItemDelta` moves.
///
/// An identity delta carries the standard that names it: `.cell`, `.bit` and
/// did:ckb ids can all be 20 bytes, so an identity id alone cannot say which
/// item page it belongs to. The builder knows the standard at the moment it
/// emits the delta, and this is where it keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemKind {
    Token,
    Object,
    Identity(IdentityStandard),
}

impl ItemKind {
    /// The participant tag bit this kind of item sets.
    pub fn tag(self) -> u16 {
        match self {
            Self::Token => TAG_TOKEN,
            Self::Object => TAG_OBJECT,
            Self::Identity(_) => TAG_IDENTITY,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemDelta {
    pub item_id: Vec<u8>,
    pub kind: ItemKind,
    /// Absolute value of the delta. For a token item this is the party's net of the token
    /// in the transaction: a SUM of cell amounts, so it is the wide type
    /// ([`ckbadger_common::TokenBalance`]) and can exceed `u128::MAX`. For object/identity
    /// items it is a small count. Stored only for non-zero deltas, so a persisted
    /// `magnitude` is at least 1. Stored compact ([`ckbadger_common::token::compact`]): a
    /// length byte and the significant bytes (2 bytes for a count of 1, 5 for 100,000,000,
    /// where the fixed `u128` took 16).
    #[serde(with = "ckbadger_common::token::compact")]
    pub magnitude: ckbadger_common::TokenBalance,
    /// Sign of the delta (true = negative).
    pub negative: bool,
}

/// 交易影响到的一方。`Lock` 是完整的 lock hash：交易里某个 cell 的 lock，或协议在
/// 数据或 args 里以完整 lock hash 指名的一方（`.cell` 布局 4 的 owner / manager）；
/// `LockPrefix` 是协议以 lock hash 前 20 字节指名的一方（`.cell` 布局 3）。变体顺序即
/// 排序顺序。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ParticipantId {
    Lock([u8; 32]),
    LockPrefix([u8; 20]),
}

impl ParticipantId {
    pub fn lock(hash: &[u8]) -> anyhow::Result<Self> {
        let arr: [u8; 32] = hash.try_into().map_err(|_| {
            anyhow::anyhow!("ParticipantId::lock expects 32 bytes, got {}", hash.len())
        })?;
        Ok(Self::Lock(arr))
    }

    pub fn prefix(prefix: &[u8]) -> anyhow::Result<Self> {
        let arr: [u8; 20] = prefix.try_into().map_err(|_| {
            anyhow::anyhow!(
                "ParticipantId::prefix expects 20 bytes, got {}",
                prefix.len()
            )
        })?;
        Ok(Self::LockPrefix(arr))
    }

    /// 一个地址（完整 lock hash）是否就是这个参与方。
    pub fn matches(&self, lock_hash: &[u8; 32]) -> bool {
        match self {
            Self::Lock(h) => h == lock_hash,
            Self::LockPrefix(p) => p[..] == lock_hash[..20],
        }
    }

    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Lock(h) => &h[..],
            Self::LockPrefix(p) => &p[..],
        }
    }

    pub fn prefix20(&self) -> [u8; 20] {
        let mut out = [0u8; 20];
        out.copy_from_slice(&self.as_bytes()[..20]);
        out
    }

    /// Whether two parties are one: two whole lock hashes when they are
    /// equal, two prefixes when they are equal, and a prefix and a whole lock
    /// hash when the prefix is that hash's first 20 bytes (a protocol naming a
    /// party by the first 20 bytes of its lock hash names that lock's party).
    /// THE one answer: the `.cell` classifier asks it whether a name's owner or
    /// manager changed (and through it the expired-takeover test), and the
    /// activity builder merges the parties a transaction names by it.
    pub fn is_same_party(&self, other: &ParticipantId) -> bool {
        match (self, other) {
            (Self::Lock(a), Self::Lock(b)) => a == b,
            (Self::LockPrefix(a), Self::LockPrefix(b)) => a == b,
            (Self::Lock(hash), Self::LockPrefix(prefix))
            | (Self::LockPrefix(prefix), Self::Lock(hash)) => hash[..20] == prefix[..],
        }
    }
}

/// 协议赋予参与方的角色，bitmask，落盘 1 字节。
pub mod participant_roles {
    pub const OWNER_FROM: u8 = 1 << 0;
    pub const OWNER_TO: u8 = 1 << 1;
    pub const MANAGER_TO: u8 = 1 << 2;

    pub fn names(mask: u8) -> Vec<&'static str> {
        let mut out = Vec::new();
        if mask & OWNER_FROM != 0 {
            out.push("owner_from");
        }
        if mask & OWNER_TO != 0 {
            out.push("owner_to");
        }
        if mask & MANAGER_TO != 0 {
            out.push("manager_to");
        }
        out
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParticipantDelta {
    pub id: ParticipantId,
    pub ckb_delta: i128,
    pub used_delta: i64,
    pub item_deltas: Vec<ItemDelta>,
    pub tags: u16,
    pub roles: u8,
}

impl ParticipantDelta {
    /// Whether this party sent: its lock is the lock of at least one input of
    /// the transaction ([`TAG_INPUT`]). The one reader of the bit.
    pub fn sent(&self) -> bool {
        self.tags & TAG_INPUT != 0
    }
}

/// 按 20 字节前缀记录的参与统计（domain，`CF_ADDR_PREFIX_STATS`）。
///
/// 只统计"被协议指名、且在这笔交易里没有任何 cell"的参与（独立参与方：以前缀指名，
/// 或以完整 lock hash 指名，记在其前 20 字节下；store layout 15）；有 cell 的参与仍然
/// 由 `addr_balance.txs_count` 计数。两者相加的唯一求和点是
/// [`crate::store::CkbadgerStore::address_tx_count`]。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AddrPrefixStats {
    pub txs_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TxActions {
    pub tx_hash: Vec<u8>,
    pub block_hash: Vec<u8>,
    pub block_number: i64,
    pub tx_index: i32,
    pub timestamp: i64,
    pub is_cellbase: bool,
    pub protocol_actions: Vec<ProtocolAction>,
    pub type_calls: Vec<TypeCallEntry>,
    pub lock_calls: Vec<LockCallEntry>,
    pub participants: Vec<ParticipantDelta>,
    /// Every type script code the indexer RECOGNISES (an asset's or a protocol's: sUDT, xUDT,
    /// the Nervos DAO, Spore, Cluster, m-NFT, `.bit`, `.bit Cell`, did:ckb, `.cell`) that ran in
    /// this transaction, on an input cell or an output cell, each (code hash, hash type) once, in
    /// that order. The codes the indexer does not recognise are `type_calls` (with their args);
    /// together they are every type script code that ran. Set by the activity builder, the one
    /// for live sync and bulk build, from the cells themselves.
    pub recognized_type_codes: Vec<TypeCode>,
}

/// A type script by its code: the code hash and the hash type, never the args (a page names and
/// folds by the code, as ruled at Gate B).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TypeCode {
    pub code_hash: [u8; 32],
    pub hash_type: i16,
}

/// The stored part of an `activities` row: what the transaction did. The row's
/// key is its canonical position `(block_number, tx_index)`; the hash, the
/// timestamp and the cellbase flag are `tx_index` at that position and the
/// block hash is `block_headers` at that block, so none of them is stored
/// (`docs/prompts/DATA_DESIGN.md` principle 3). Bincode (fixed-width
/// integers), decoded strictly by [`decode_stored_tx_actions`].
#[derive(Debug, Clone, Deserialize)]
pub struct StoredTxActions {
    pub protocol_actions: Vec<ProtocolAction>,
    pub type_calls: Vec<TypeCallEntry>,
    pub lock_calls: Vec<LockCallEntry>,
    pub participants: Vec<ParticipantDelta>,
    /// [`TxActions::recognized_type_codes`]: last, so a row of the layout before it (which ended
    /// at the participants) does not decode.
    pub recognized_type_codes: Vec<TypeCode>,
}

/// [`StoredTxActions`] borrowed from a [`TxActions`] ([`TxActions::stored_ref`]),
/// for encoding without a copy: it serializes exactly as the owned form, so
/// the bulk build serializes it straight into its history chunk and the live
/// writer through [`TxActions::encode_stored`] — the same bytes.
#[derive(Serialize)]
pub struct StoredTxActionsRef<'a> {
    protocol_actions: &'a [ProtocolAction],
    type_calls: &'a [TypeCallEntry],
    lock_calls: &'a [LockCallEntry],
    participants: &'a [ParticipantDelta],
    recognized_type_codes: &'a [TypeCode],
}

/// Decode an `activities` value. The bytes must be exactly one
/// [`StoredTxActions`]: a value of an earlier layout (the one that also stored
/// the tx hash, block hash, block number, tx index, timestamp and cellbase
/// flag, or the one that ended at the participants, before the recognised type
/// codes) does not decode or leaves bytes over — re-sync required.
pub fn decode_stored_tx_actions(value: &[u8]) -> anyhow::Result<StoredTxActions> {
    bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .reject_trailing_bytes()
        .deserialize::<StoredTxActions>(value)
        .map_err(|e| {
            anyhow::anyhow!(
                "activities value of {} bytes is not a stored TxActions ({e}): written by an older \
                 layout, re-sync required",
                value.len()
            )
        })
}

impl TxActions {
    /// The stored part of this transaction, borrowed: what an `activities`
    /// value serializes ([`StoredTxActions`]).
    pub fn stored_ref(&self) -> StoredTxActionsRef<'_> {
        StoredTxActionsRef {
            protocol_actions: &self.protocol_actions,
            type_calls: &self.type_calls,
            lock_calls: &self.lock_calls,
            participants: &self.participants,
            recognized_type_codes: &self.recognized_type_codes,
        }
    }

    /// The `activities` value of this transaction ([`StoredTxActions`]).
    pub fn encode_stored(&self) -> Vec<u8> {
        bincode::serialize(&self.stored_ref()).expect("serialize stored TxActions")
    }

    /// A stored row completed from its position, its `tx_index` entry and its
    /// block's hash.
    pub fn from_stored(
        stored: StoredTxActions,
        block_number: i64,
        tx_index: i32,
        tx: &TxIndexEntry,
        block_hash: Vec<u8>,
    ) -> Self {
        Self {
            tx_hash: tx.tx_hash.to_vec(),
            block_hash,
            block_number,
            tx_index,
            timestamp: tx.timestamp,
            is_cellbase: tx.is_cellbase,
            protocol_actions: stored.protocol_actions,
            type_calls: stored.type_calls,
            lock_calls: stored.lock_calls,
            participants: stored.participants,
            recognized_type_codes: stored.recognized_type_codes,
        }
    }

    /// Capacity actually received by participants, in shannons. Sender outflow,
    /// self-change and fees are not counted a second time; issuance is excluded.
    /// Shared by transaction Value, activity aggregates and rollback.
    pub fn ckb_moved(&self) -> u128 {
        if self.is_cellbase {
            return 0;
        }
        self.participants
            .iter()
            .filter(|p| p.ckb_delta > 0)
            .fold(0u128, |total, p| {
                total.checked_add(p.ckb_delta as u128).unwrap_or_else(|| {
                    panic!(
                        "CKB moved overflow: block={} tx=0x{}",
                        self.block_number,
                        hex::encode(&self.tx_hash)
                    )
                })
            })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TypeCallEntry {
    pub type_code_hash: Vec<u8>,
    pub type_hash_type: i16,
    pub type_args: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LockCallEntry {
    pub lock_code_hash: Vec<u8>,
    pub lock_hash_type: i16,
    pub lock_args: Vec<u8>,
}

/// Stable storage form for protocol metadata.
///
/// `serde_json::Value` can be serialized by bincode but cannot be
/// deserialized back because its `Deserialize` impl requires
/// `deserialize_any`, which bincode does not support. Store canonical JSON
/// text instead, then parse it at the API/indexer boundary when needed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(transparent)]
pub struct ProtocolMetadata(String);

impl ProtocolMetadata {
    pub fn from_value(value: serde_json::Value) -> Self {
        Self(
            serde_json::to_string(&value)
                .expect("protocol metadata JSON serialization should never fail"),
        )
    }

    pub fn to_value(&self) -> serde_json::Result<serde_json::Value> {
        serde_json::from_str(&self.0)
    }

    pub fn raw(&self) -> &str {
        &self.0
    }
}

impl From<serde_json::Value> for ProtocolMetadata {
    fn from(value: serde_json::Value) -> Self {
        Self::from_value(value)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProtocolAction {
    /// Protocol identifier: "rgbpp", "utxoswap", "fiber", etc.
    pub protocol: String,
    /// Action name: "leap_to_ckb", "leap_to_btc", "transfer", etc.
    pub action: String,
    /// Protocol-specific decoded metadata.
    pub metadata: ProtocolMetadata,
}

impl ProtocolAction {
    pub fn new(
        protocol: impl Into<String>,
        action: impl Into<String>,
        metadata: serde_json::Value,
    ) -> Self {
        Self {
            protocol: protocol.into(),
            action: action.into(),
            metadata: ProtocolMetadata::from_value(metadata),
        }
    }

    pub fn metadata_value(&self) -> serde_json::Result<serde_json::Value> {
        self.metadata.to_value()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AssetAction {
    Mint,
    Transfer,
    Burn,
    /// An identity item removed by a recycle: a `.bit` AccountCell consumed
    /// and not created again (an expired account; did:ckb and `.bit Cell`
    /// remove with a Burn), a `.cell` name's `recycle`. Burned in a
    /// collection's daily counts.
    Recycle,
    /// An identity item's expiry extended under the same lock (`.bit`,
    /// `.bit Cell`, a `.cell` name's `renew`). Counts in no daily count.
    Renew,
    /// An identity item rewritten under the same lock with no later expiry
    /// (`.bit`, did:ckb, `.bit Cell`: records, marketplace state …; a lock
    /// hash that changed is a Transfer whatever the DAS action, and a `.bit`
    /// AccountCell's lock, the das-lock, holds its manager beside its owner,
    /// so an `edit_manager` that changes the manager is a Transfer), a
    /// `.cell` name's own edit (its manager included), listing, cancelled
    /// listing or touch, or a `.cell` ring neighbour rewritten (named by a
    /// registration or recycle, or an unattributed `ring_relink`). Counts in
    /// no daily count.
    Update,
}

impl AssetAction {
    /// Stable compact value used by existing identity outpoint-history rows.
    pub fn compact(self) -> u8 {
        match self {
            Self::Mint => 0,
            Self::Transfer => 1,
            Self::Burn => 2,
            Self::Recycle => 3,
            Self::Renew => 4,
            Self::Update => 5,
        }
    }
    pub fn from_compact(value: &[u8]) -> anyhow::Result<Self> {
        match value {
            [0] => Ok(Self::Mint),
            [1] => Ok(Self::Transfer),
            [2] => Ok(Self::Burn),
            [3] => Ok(Self::Recycle),
            [4] => Ok(Self::Renew),
            [5] => Ok(Self::Update),
            _ => anyhow::bail!(
                "invalid identity item action bytes: 0x{}",
                hex::encode(value)
            ),
        }
    }

    /// What this action is from its collection's side: the ONE mapping of an
    /// item's action to the collection vocabulary. A collection's feed names
    /// each item's change by it (the API's `collectionContext`) and its daily
    /// counts count a row's transactions by it
    /// ([`CollectionActivityDailyCounts::of_actions`]), so the calendar and the
    /// feed say the same of one row: a Recycle (an expired `.bit` account or
    /// `.cell` name removed) is burned in both. One exception, the feed's: a
    /// Spore's or an m-NFT's classified Transfer that no holder gained and no
    /// holder lost is the feed's `remadeSameLock`, which the calendar counts a
    /// transfer (the API's `collectionContext`; lane M, READ-M5 M5-4).
    pub fn collection_change(self) -> CollectionChange {
        match self {
            Self::Mint => CollectionChange::Minted,
            Self::Burn | Self::Recycle => CollectionChange::Burned,
            Self::Transfer => CollectionChange::Transferred,
            Self::Renew | Self::Update => CollectionChange::Updated,
        }
    }
}

/// An item's change from its collection's side ([`AssetAction::collection_change`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollectionChange {
    Minted,
    Burned,
    Transferred,
    Updated,
}

impl CollectionChange {
    /// The word a collection feed's item change carries.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Minted => "minted",
            Self::Burned => "burned",
            Self::Transferred => "transferred",
            Self::Updated => "updated",
        }
    }
}

// ============================================
// Group J2: Fiber Channel State
// ============================================

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum FiberChannelState {
    Open,
    CooperativelyClosed,
    ForceClosed,
    Settled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FiberChannel {
    pub funding_tx_hash: Vec<u8>,
    pub funding_output_index: u32,
    pub state: FiberChannelState,
    pub capacity: u64,
    pub udt_type_hash: Option<Vec<u8>>,
    pub udt_amount: Option<u128>,
    pub open_block: i64,
    pub open_timestamp: i64,
    pub close_tx_hash: Option<Vec<u8>>,
    pub close_block: Option<i64>,
    pub close_timestamp: Option<i64>,
    /// The channel's ONE tracked commitment cell (a commitment lock checks
    /// its successor at output 0 only): set by the force close, moved by each
    /// rotation. `ForceClosed` ⇔ it is set and the cell is live; a `Settled`
    /// row keeps the cell its settlement spent.
    pub commitment_tx_hash: Option<Vec<u8>>,
    pub commitment_output_index: Option<u32>,
    /// That cell's delay `since` value; `None` before a force close and for
    /// the testnet P2WSH layout, whose args carry no delay.
    pub delay_epoch: Option<u64>,
    pub settlement_tx_hash: Option<Vec<u8>>,
    pub settlement_block: Option<i64>,
    pub settlement_timestamp: Option<i64>,
    pub participants: Vec<Vec<u8>>,
    pub funding_lock_args: Vec<u8>,
}

// ============================================
// Group J: Daily Activity Stats
// ============================================

/// Non-cellbase transactions by activity kind: one count per global activity
/// bucket ([`crate::GlobalBucket`]), the kinds the activity and transaction
/// filters list. Every transaction is in exactly one kind — the bucket
/// `classify_global_bucket` gives it — so the counts of a bucket sum to its
/// non-cellbase transactions ([`Self::total`]). Field order is the buckets'
/// key-prefix order.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityKindCounts {
    pub dao: u32,
    pub token: u32,
    pub object: u32,
    pub identity: u32,
    pub protocol: u32,
    pub script: u32,
    pub ckb: u32,
}

impl ActivityKindCounts {
    /// The transactions counted in `kind`.
    pub fn get(&self, kind: crate::GlobalBucket) -> u32 {
        use crate::GlobalBucket as K;
        match kind {
            K::Dao => self.dao,
            K::Token => self.token,
            K::Object => self.object,
            K::Identity => self.identity,
            K::Protocol => self.protocol,
            K::Script => self.script,
            K::Ckb => self.ckb,
        }
    }

    fn slot(&mut self, kind: crate::GlobalBucket) -> &mut u32 {
        use crate::GlobalBucket as K;
        match kind {
            K::Dao => &mut self.dao,
            K::Token => &mut self.token,
            K::Object => &mut self.object,
            K::Identity => &mut self.identity,
            K::Protocol => &mut self.protocol,
            K::Script => &mut self.script,
            K::Ckb => &mut self.ckb,
        }
    }

    /// Every non-cellbase transaction counted: the sum of the kinds (seven
    /// `u32`s always fit a `u64`).
    pub fn total(&self) -> u64 {
        crate::GlobalBucket::ALL
            .into_iter()
            .map(|kind| u64::from(self.get(kind)))
            .sum()
    }

    /// The counts of `self` and `other` together, kind by kind; an overflow
    /// names its kind.
    pub fn checked_add(&self, other: &Self) -> anyhow::Result<Self> {
        self.combine(other, "+", u32::checked_add)
    }

    /// `self` without `other`, kind by kind (a rolling window dropping a block
    /// it counted); an underflow names its kind.
    pub fn checked_sub(&self, other: &Self) -> anyhow::Result<Self> {
        self.combine(other, "-", u32::checked_sub)
    }

    fn combine(
        &self,
        other: &Self,
        op: &str,
        f: fn(u32, u32) -> Option<u32>,
    ) -> anyhow::Result<Self> {
        let mut out = *self;
        for kind in crate::GlobalBucket::ALL {
            let (a, b) = (self.get(kind), other.get(kind));
            *out.slot(kind) = f(a, b).ok_or_else(|| {
                anyhow::anyhow!(
                    "activity kind count {} out of range: {a} {op} {b}",
                    kind.as_filter()
                )
            })?;
        }
        Ok(out)
    }
}

/// The first field of every stored activity bucket row (`ACTIVITY_DAILY` /
/// `ACTIVITY_HOURLY`, [`DailyActivityStats::encode`]): the layout that counts
/// each transaction in exactly one kind (2026-11-18, F-6). The layout before
/// it began with `transfer_count`, a day's or an hour's plain CKB transfers,
/// which never come near 2,893,086,722 (CKB carries well under 10^8
/// transactions a day), so a row written before is refused, never misread:
/// delete RocksDB and re-sync from genesis.
///
/// This is the rows' strict decode only. Whether a build may read a store at
/// all is the store layout stamp's to say ([`crate::STORE_LAYOUT`], checked
/// before the indexer's first write and when the API opens the store): a
/// store whose rows lack this prefix is refused there first.
pub const ACTIVITY_STATS_LAYOUT: u32 = 0xAC71_0002;

/// One UTC+8 day's or hour's activity: the value of an `ACTIVITY_DAILY` /
/// `ACTIVITY_HOURLY` row in `stats_chain`, and the API's rolling 24 h window.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyActivityStats {
    /// Non-cellbase transactions by kind, each in exactly one: the kind the
    /// global activity filter lists it under.
    pub kind_counts: ActivityKindCounts,
    /// Cellbase (miner reward) transactions, one a block: counted here and
    /// in nothing else.
    pub coinbase_count: u32,
    /// Number of unique addresses active this day
    pub unique_address_count: u32,
    /// Sum of positive participant CKB deltas in shannons, excluding cellbase
    pub total_ckb_moved: u128,
    /// Per-script activity counts, keyed by the script's pair:
    /// `"<hex code hash>:<hash type>"` (`script_count_key`) -> count. CKB names a
    /// script by the pair; the same code hash by another hash type is another
    /// script, counted apart (lane rd/api-lock-names; the key was the code hash
    /// alone).
    pub script_counts: BTreeMap<String, u32>,
    /// Per-protocol action counts: "rgbpp:leap_to_ckb" -> count. Actions, not
    /// transactions: the DAO split by action (`dao:deposit`,
    /// `dao:withdraw_request`, `dao:withdraw_complete`) is read here.
    pub protocol_action_counts: BTreeMap<String, u32>,
}

/// A [`DailyActivityStats::script_counts`] key: the script's pair,
/// `"<hex code hash>:<hash type>"` (e.g. `"9bd7…cce8:type"`). A hash type CKB
/// does not define is an error, named.
///
/// Built in one allocation of its exact size (the hex, `:`, the label): it
/// runs once per type call and lock call of every transaction, live and bulk
/// (resync fix round 4: `hex::encode` and `format!` cost more than the key
/// they built).
pub fn script_count_key(code_hash: &[u8], hash_type: i16) -> anyhow::Result<String> {
    let label = u8::try_from(hash_type)
        .ok()
        .and_then(ckbadger_common::hash_type_label)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "script 0x{} has hash type {hash_type}, not a CKB hash type",
                hex::encode(code_hash)
            )
        })?;
    let hex_len = 2 * code_hash.len();
    let mut key = vec![0u8; hex_len + 1 + label.len()];
    hex::encode_to_slice(code_hash, &mut key[..hex_len]).map_err(|e| {
        anyhow::anyhow!("script count key of {hash_type} ({label}): hex of the code hash: {e}")
    })?;
    key[hex_len] = b':';
    key[hex_len + 1..].copy_from_slice(label.as_bytes());
    String::from_utf8(key)
        .map_err(|e| anyhow::anyhow!("script count key of {hash_type} ({label}): not text: {e}"))
}

/// The pair a [`script_count_key`] names: the code hash and its hash type
/// byte. Any other key is a corrupt row, named.
pub fn decode_script_count_key(key: &str) -> anyhow::Result<(Vec<u8>, u8)> {
    // A bare `<code hash>` key is the layout before store layout 1, written
    // by an older build: the reader says the way out.
    let (code_hash, label) = key.split_once(':').ok_or_else(|| {
        anyhow::anyhow!(
            "script count key {key:?} is not <code hash>:<hash type>; a row of another store \
             layout: delete RocksDB and re-sync from genesis"
        )
    })?;
    let code_hash = hex::decode(code_hash)
        .ok()
        .filter(|bytes| bytes.len() == 32)
        .ok_or_else(|| anyhow::anyhow!("script count key {key:?}: not a 32-byte code hash"))?;
    let hash_type = ckbadger_common::hash_type_from_label(label)
        .ok_or_else(|| anyhow::anyhow!("script count key {key:?}: not a CKB hash type"))?;
    Ok((code_hash, hash_type))
}

impl DailyActivityStats {
    /// Accumulate one transaction, classified once by the caller
    /// ([`crate::ClassifiedTxActions`]): its bucket is its kind.
    ///
    /// The **single calculation path** for activity stats: live sync's block
    /// accumulation, bulk build's runs and the API's rolling 24 h window all
    /// fold transactions through it. (A rollback does not recompute: the
    /// block journal restores each bucket row a rolled-back block wrote.)
    ///
    /// A stored or chain fact it cannot count (a call's hash type outside
    /// 0/1/2/4, an overflow) is an error naming the block and transaction,
    /// never a panic: the API reads stored rows through it (L N3, lane
    /// rd/api-lock-names).
    pub fn accumulate_from_tx_actions(
        &mut self,
        tx: crate::ClassifiedTxActions<&TxActions>,
    ) -> anyhow::Result<()> {
        let tx_actions = tx.actions();
        let at = || {
            format!(
                "block={} tx=0x{}",
                tx_actions.block_number,
                hex::encode(&tx_actions.tx_hash)
            )
        };
        let Some(kind) = tx.bucket() else {
            // A cellbase is counted once, as a cellbase, and in nothing else.
            self.coinbase_count = self
                .coinbase_count
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("coinbase_count overflow: {}", at()))?;
            return Ok(());
        };

        let slot = self.kind_counts.slot(kind);
        *slot = slot.checked_add(1).ok_or_else(|| {
            anyhow::anyhow!(
                "activity kind {} count overflow: {}",
                kind.as_filter(),
                at()
            )
        })?;

        self.total_ckb_moved = self
            .total_ckb_moved
            .checked_add(tx_actions.ckb_moved())
            .ok_or_else(|| anyhow::anyhow!("total_ckb_moved overflow: {}", at()))?;

        // Count each involved script, by its pair, from type_calls and
        // lock_calls — excludes coinbase
        for tc in &tx_actions.type_calls {
            let key = script_count_key(&tc.type_code_hash, tc.type_hash_type)
                .map_err(|e| anyhow::anyhow!("type call of {}: {e}", at()))?;
            *self.script_counts.entry(key).or_insert(0) += 1;
        }
        for lc in &tx_actions.lock_calls {
            let key = script_count_key(&lc.lock_code_hash, lc.lock_hash_type)
                .map_err(|e| anyhow::anyhow!("lock call of {}: {e}", at()))?;
            *self.script_counts.entry(key).or_insert(0) += 1;
        }

        // Count each protocol action — excludes coinbase
        for pa in &tx_actions.protocol_actions {
            let key = format!("{}:{}", pa.protocol, pa.action);
            *self.protocol_action_counts.entry(key).or_insert(0) += 1;
        }
        Ok(())
    }

    /// The stored value of an activity bucket row: [`ACTIVITY_STATS_LAYOUT`],
    /// then the row (bincode).
    pub fn encode(&self) -> Vec<u8> {
        bincode::serialize(&(ACTIVITY_STATS_LAYOUT, self)).expect("serialize DailyActivityStats")
    }

    /// Decode the activity bucket row of `bucket` (a `YYYYMMDD` day or
    /// `YYYYMMDDHH` hour): [`ACTIVITY_STATS_LAYOUT`] and exactly one row
    /// (strict bincode). A row of any other layout — the one written before
    /// each transaction was counted in one kind among them — is refused:
    /// re-sync from genesis.
    pub fn decode(bucket: &str, value: &[u8]) -> anyhow::Result<Self> {
        let refused = |reason: String| {
            anyhow::anyhow!(
                "activity stats row of {bucket} ({} bytes) {reason}: written by another store \
                 layout, delete RocksDB and re-sync from genesis",
                value.len()
            )
        };
        let (layout, stats) = bincode::DefaultOptions::new()
            .with_fixint_encoding()
            .reject_trailing_bytes()
            .deserialize::<(u32, Self)>(value)
            .map_err(|e| refused(format!("does not decode ({e})")))?;
        if layout != ACTIVITY_STATS_LAYOUT {
            return Err(refused(format!(
                "starts with 0x{layout:08x}, not the layout 0x{ACTIVITY_STATS_LAYOUT:08x}"
            )));
        }
        Ok(stats)
    }

    /// Add another accumulation of the same bucket — the transactions it
    /// counted through [`Self::accumulate_from_tx_actions`] — every counter
    /// checked. `unique_address_count` is left alone: two accumulations can
    /// share addresses, so the caller sets it from the bucket's address set.
    ///
    /// The one forward merge rule: the live writer folds a batch's
    /// accumulation into the stored row with it, and bulk build folds a run
    /// of consecutive transactions into its open bucket. Summing per-tx
    /// accumulations in any grouping gives the same row.
    pub fn add_counts(&mut self, other: &Self) -> anyhow::Result<()> {
        fn add(field: &str, current: u32, delta: u32) -> anyhow::Result<u32> {
            current.checked_add(delta).ok_or_else(|| {
                anyhow::anyhow!("activity stats {field} overflow: {current} + {delta}")
            })
        }
        fn add_keyed(
            field: &str,
            counts: &mut BTreeMap<String, u32>,
            deltas: &BTreeMap<String, u32>,
        ) -> anyhow::Result<()> {
            for (key, delta) in deltas {
                match counts.get_mut(key) {
                    Some(count) => *count = add(&format!("{field}[{key}]"), *count, *delta)?,
                    None => {
                        counts.insert(key.clone(), *delta);
                    }
                }
            }
            Ok(())
        }
        self.kind_counts = self.kind_counts.checked_add(&other.kind_counts)?;
        self.coinbase_count = add("coinbase_count", self.coinbase_count, other.coinbase_count)?;
        self.total_ckb_moved = self
            .total_ckb_moved
            .checked_add(other.total_ckb_moved)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "activity stats total_ckb_moved overflow: {} + {}",
                    self.total_ckb_moved,
                    other.total_ckb_moved
                )
            })?;
        add_keyed(
            "script_counts",
            &mut self.script_counts,
            &other.script_counts,
        )?;
        add_keyed(
            "protocol_action_counts",
            &mut self.protocol_action_counts,
            &other.protocol_action_counts,
        )
    }
}

// ============================================
// Group I-b: Object Collection Activities (pre-computed)
// ============================================

/// One row of a collection's activity feed (`object_collection_activities` /
/// `identity_collection_activities`) as readers see it. Only `actions` is
/// stored (`encode_stored`): the key is the collection and the transaction's
/// position, so the tx hash and timestamp are `tx_index` there and the block
/// hash is `block_headers` at the block.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObjectCollectionActivityEntry {
    pub tx_hash: Vec<u8>,
    pub block_hash: Vec<u8>,
    pub timestamp_ms: i64,
    pub actions: Vec<AssetAction>,
}

impl ObjectCollectionActivityEntry {
    /// The stored part of this row, borrowed: its actions, which a collection
    /// activity value serializes (bincode `Vec<AssetAction>`).
    pub fn stored(&self) -> &Vec<AssetAction> {
        &self.actions
    }

    /// The stored value of this row ([`Self::stored`]).
    pub fn encode_stored(&self) -> Vec<u8> {
        bincode::serialize(self.stored()).expect("serialize collection activity actions")
    }

    /// A stored row completed from its position's `tx_index` entry and its
    /// block's hash.
    pub fn from_stored(actions: Vec<AssetAction>, tx: &TxIndexEntry, block_hash: Vec<u8>) -> Self {
        Self {
            tx_hash: tx.tx_hash.to_vec(),
            block_hash,
            timestamp_ms: tx.timestamp,
            actions,
        }
    }
}

/// Decode a collection activity value: exactly one `Vec<AssetAction>`
/// (strict bincode). The earlier layout (tx hash, block hash, timestamp,
/// actions) does not decode or leaves bytes over: re-sync required.
pub fn decode_stored_collection_activity(value: &[u8]) -> anyhow::Result<Vec<AssetAction>> {
    bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .reject_trailing_bytes()
        .deserialize::<Vec<AssetAction>>(value)
        .map_err(|e| {
            anyhow::anyhow!(
                "collection activity value of {} bytes is not a list of actions ({e}): written by \
                 an older layout, re-sync required",
                value.len()
            )
        })
}

/// One collection's mint / transfer / burn transactions on one UTC+8 stats
/// day — the value of a `collection_activity_daily` row. The collection's
/// completed-week calendar folds these rows instead of walking its activity
/// rows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionActivityDailyCounts {
    pub mint_transactions: u64,
    pub transfer_transactions: u64,
    pub burn_transactions: u64,
}

impl CollectionActivityDailyCounts {
    /// What ONE collection activity row contributes, by the collection
    /// vocabulary ([`AssetAction::collection_change`], the words its feed
    /// shows): 1 to each of minted / transferred / burned its `actions` carry
    /// (a row can add to several; a Burn and a Recycle in one row are one
    /// burn transaction); an updated item (a Renew, an Update) adds nothing.
    /// The only rule — both sync paths, rollback and verify fold rows
    /// through it.
    pub fn of_actions(actions: &[AssetAction]) -> Self {
        let has = |change: CollectionChange| {
            u64::from(
                actions
                    .iter()
                    .any(|action| action.collection_change() == change),
            )
        };
        Self {
            mint_transactions: has(CollectionChange::Minted),
            transfer_transactions: has(CollectionChange::Transferred),
            burn_transactions: has(CollectionChange::Burned),
        }
    }

    pub fn is_zero(&self) -> bool {
        *self == Self::default()
    }

    pub fn checked_add(&self, other: &Self) -> Option<Self> {
        Some(Self {
            mint_transactions: self
                .mint_transactions
                .checked_add(other.mint_transactions)?,
            transfer_transactions: self
                .transfer_transactions
                .checked_add(other.transfer_transactions)?,
            burn_transactions: self
                .burn_transactions
                .checked_add(other.burn_transactions)?,
        })
    }

    /// `None` when any counter would go below zero.
    pub fn checked_sub(&self, other: &Self) -> Option<Self> {
        Some(Self {
            mint_transactions: self
                .mint_transactions
                .checked_sub(other.mint_transactions)?,
            transfer_transactions: self
                .transfer_transactions
                .checked_sub(other.transfer_transactions)?,
            burn_transactions: self
                .burn_transactions
                .checked_sub(other.burn_transactions)?,
        })
    }
}

/// Collection activity rows folded per `(collection id (32-byte padded),
/// UTC+8 day YYYYMMDD)` through [`CollectionActivityDailyCounts::of_actions`]:
/// a live batch's contributions, a bulk block's, the rows a rollback deletes,
/// or the rows verify reads. A row that contributes nothing adds no key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CollectionActivityDailyDeltas {
    days: BTreeMap<([u8; 32], u32), CollectionActivityDailyCounts>,
}

impl CollectionActivityDailyDeltas {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fold one collection activity row of `collection_id` on `day`.
    pub fn add_row(
        &mut self,
        collection_id: &[u8],
        day: u32,
        actions: &[AssetAction],
    ) -> anyhow::Result<()> {
        self.add(
            crate::keys::pad_id_32(collection_id),
            day,
            &CollectionActivityDailyCounts::of_actions(actions),
        )
    }

    fn add(
        &mut self,
        collection_id: [u8; 32],
        day: u32,
        counts: &CollectionActivityDailyCounts,
    ) -> anyhow::Result<()> {
        if counts.is_zero() {
            return Ok(());
        }
        let entry = self.days.entry((collection_id, day)).or_default();
        *entry = entry.checked_add(counts).ok_or_else(|| {
            anyhow::anyhow!(
                "collection activity daily count overflow: collection=0x{} day={day}",
                crate::bytes_to_hex(&collection_id)
            )
        })?;
        Ok(())
    }

    /// Add every `(collection, day)` of `other`.
    pub fn merge(&mut self, other: &Self) -> anyhow::Result<()> {
        for ((collection_id, day), counts) in &other.days {
            self.add(*collection_id, *day, counts)?;
        }
        Ok(())
    }

    /// Remove and return the days before `first_open_day` (YYYYMMDD), in key
    /// order: the rows a bulk build seals once their day is complete.
    pub fn split_before(
        &mut self,
        first_open_day: u32,
    ) -> Vec<(([u8; 32], u32), CollectionActivityDailyCounts)> {
        let sealed: Vec<_> = self
            .days
            .iter()
            .filter(|((_, day), _)| *day < first_open_day)
            .map(|(key, counts)| (*key, *counts))
            .collect();
        for (key, _) in &sealed {
            self.days.remove(key);
        }
        sealed
    }

    pub fn iter(&self) -> impl Iterator<Item = (&([u8; 32], u32), &CollectionActivityDailyCounts)> {
        self.days.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.days.is_empty()
    }

    pub fn len(&self) -> usize {
        self.days.len()
    }
}

/// A live batch's [`CollectionActivityDailyDeltas`], kept per block (blocks
/// ascending), so each block's contributions land in that block's scope of
/// the batch's block journal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CollectionActivityDailyBlockDeltas {
    by_block: BTreeMap<i64, CollectionActivityDailyDeltas>,
}

impl CollectionActivityDailyBlockDeltas {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fold one collection activity row of `collection_id`, written by
    /// `block`, into `day` (the UTC+8 day of that block).
    pub fn add_row(
        &mut self,
        block: i64,
        collection_id: &[u8],
        day: u32,
        actions: &[AssetAction],
    ) -> anyhow::Result<()> {
        self.by_block
            .entry(block)
            .or_default()
            .add_row(collection_id, day, actions)
            .map_err(|e| e.context(format!("collection activity row of block {block}")))
    }

    /// Each block's contributions, blocks ascending. A block whose rows all
    /// contribute nothing yields an empty map.
    pub fn iter(&self) -> impl Iterator<Item = (i64, &CollectionActivityDailyDeltas)> {
        self.by_block.iter().map(|(block, deltas)| (*block, deltas))
    }

    pub fn is_empty(&self) -> bool {
        self.by_block
            .values()
            .all(CollectionActivityDailyDeltas::is_empty)
    }
}

// ============================================
// Group I-c: Token Activities (derived at read time from token_transfers CF)
// ============================================

/// A single token activity: one transaction with aggregated actions and individual transfers.
/// Derived at read time by grouping token_transfers records by tx_hash — not persisted.
#[derive(Debug, Clone)]
pub struct TokenActivityEntry {
    pub tx_hash: Vec<u8>,
    pub block_number: i64,
    pub timestamp_ms: i64,
    pub actions: Vec<AssetAction>,
    pub transfers: Vec<TokenActivityTransfer>,
}

#[derive(Debug, Clone)]
pub struct TokenActivityTransfer {
    pub from_lock_hash: Option<Vec<u8>>,
    pub to_lock_hash: Vec<u8>,
    /// A transfer's netted amount, as [`TokenTransferRecord::amount`].
    pub amount: ckbadger_common::TokenBalance,
    pub is_mint: bool,
    pub is_burn: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The secp256k1/blake160 code hash: every hex digit class, `0`-`9` and
    /// `a`-`f`, is in it.
    const SECP_CODE_HASH: &str = "9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8";

    /// Lane "the `.bit` collection row says what its items' cells did"
    /// (layout 14): a collection's feed calls a Recycle "burned"
    /// (`collectionContext`), so its daily counts count one burn transaction
    /// for a row that carries one. The row of a `recycle_expired_account`
    /// that removes one account and rewrites its neighbour counted none: the
    /// `.bit` collection's calendar showed no burn at all (252,391 mainnet
    /// rows carry a Recycle).
    #[test]
    fn a_row_with_a_recycle_counts_one_burn_transaction_as_its_feed_calls_it_burned() {
        assert_eq!(
            CollectionActivityDailyCounts::of_actions(&[AssetAction::Recycle, AssetAction::Update]),
            CollectionActivityDailyCounts {
                mint_transactions: 0,
                transfer_transactions: 0,
                burn_transactions: 1,
            }
        );
    }

    /// The one collection vocabulary: every item action's change and its
    /// word, and the daily counts count a row's actions by that change and
    /// by nothing else (an updated item adds nothing; a Burn and a Recycle in
    /// one row are one burn transaction).
    #[test]
    fn every_item_action_has_one_collection_change_and_the_daily_counts_count_by_it() {
        use AssetAction::*;
        for (action, change, word) in [
            (Mint, CollectionChange::Minted, "minted"),
            (Transfer, CollectionChange::Transferred, "transferred"),
            (Burn, CollectionChange::Burned, "burned"),
            (Recycle, CollectionChange::Burned, "burned"),
            (Renew, CollectionChange::Updated, "updated"),
            (Update, CollectionChange::Updated, "updated"),
        ] {
            assert_eq!(action.collection_change(), change, "{action:?}");
            assert_eq!(change.as_str(), word, "{action:?}");
            let counts = CollectionActivityDailyCounts::of_actions(&[action]);
            assert_eq!(
                (
                    counts.mint_transactions,
                    counts.transfer_transactions,
                    counts.burn_transactions
                ),
                (
                    u64::from(change == CollectionChange::Minted),
                    u64::from(change == CollectionChange::Transferred),
                    u64::from(change == CollectionChange::Burned),
                ),
                "{action:?}"
            );
        }
        assert_eq!(
            CollectionActivityDailyCounts::of_actions(&[Burn, Recycle]).burn_transactions,
            1
        );
    }

    /// resync fix round 4 (the lead's one-allocation key), pinned before the
    /// change: a day's script count key is the pair, byte for byte as the
    /// head (87c260cb) builds it, `<hex code hash>:<hash type label>` for each
    /// hash type CKB defines; every other hash type is refused, named, with
    /// the head's words.
    #[test]
    fn a_script_count_key_is_its_pair_byte_for_byte() {
        let secp = hex::decode(SECP_CODE_HASH).unwrap();
        for (hash_type, key) in [
            (
                0,
                "9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8:data",
            ),
            (
                1,
                "9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8:type",
            ),
            (
                2,
                "9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8:data1",
            ),
            (
                4,
                "9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8:data2",
            ),
        ] {
            assert_eq!(
                script_count_key(&secp, hash_type).unwrap(),
                key,
                "hash type {hash_type}"
            );
        }
        assert_eq!(
            script_count_key(&secp, 3).unwrap_err().to_string(),
            "script 0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8 has hash \
             type 3, not a CKB hash type"
        );
        assert_eq!(
            script_count_key(&secp, -1).unwrap_err().to_string(),
            "script 0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8 has hash \
             type -1, not a CKB hash type"
        );
        for hash_type in [5, 8, 255, 256, i16::MAX, i16::MIN] {
            assert_eq!(
                script_count_key(&secp, hash_type).unwrap_err().to_string(),
                format!("script 0x{SECP_CODE_HASH} has hash type {hash_type}, not a CKB hash type"),
            );
        }
    }

    /// resync fix round 4 (the lead's one-allocation key): the key is built to
    /// its exact size, the code hash's hex, `:` and the label, with no slack
    /// (a `format!` grows its buffer by doubling: 128 bytes for a 69-byte key).
    #[test]
    fn a_script_count_key_is_built_to_its_exact_size() {
        let secp = hex::decode(SECP_CODE_HASH).unwrap();
        for hash_type in [0, 1, 2, 4] {
            let label = ckbadger_common::hash_type_label(hash_type as u8).unwrap();
            let key = script_count_key(&secp, hash_type).unwrap();
            assert_eq!(key.len(), 64 + 1 + label.len(), "{key}");
            assert_eq!(
                key.capacity(),
                key.len(),
                "{key}: built to {} bytes for {}",
                key.capacity(),
                key.len()
            );
        }
    }

    fn activity_tx(
        index: i32,
        is_cellbase: bool,
        protocol: Option<(&str, &str)>,
        code_hash: u8,
        tags: u16,
    ) -> TxActions {
        TxActions {
            recognized_type_codes: vec![],
            tx_hash: vec![index as u8; 32],
            block_hash: vec![0x22; 32],
            block_number: 7,
            tx_index: index,
            timestamp: 0,
            is_cellbase,
            protocol_actions: protocol
                .map(|(protocol, action)| {
                    vec![ProtocolAction::new(protocol, action, serde_json::json!({}))]
                })
                .unwrap_or_default(),
            type_calls: vec![TypeCallEntry {
                type_code_hash: vec![code_hash; 32],
                type_hash_type: 1,
                type_args: vec![],
            }],
            lock_calls: vec![LockCallEntry {
                lock_code_hash: vec![0x9b; 32],
                lock_hash_type: 1,
                lock_args: vec![0x01; 20],
            }],
            participants: vec![ParticipantDelta {
                id: ParticipantId::Lock([index as u8; 32]),
                ckb_delta: 100 + i128::from(index),
                used_delta: 0,
                item_deltas: vec![],
                tags,
                roles: 0,
            }],
        }
    }

    /// `add_counts` is the forward merge of per-tx accumulations: summing two
    /// groups of transactions gives byte-for-byte the row one accumulation
    /// over all of them gives (`unique_address_count` stays the caller's).
    #[test]
    fn activity_stats_add_counts_matches_one_accumulation_over_all_transactions() {
        let txs = [
            activity_tx(0, true, None, 0x01, TAG_CELLBASE),
            activity_tx(1, false, Some(("dao", "deposit")), 0x82, TAG_DAO),
            activity_tx(
                2,
                false,
                Some(("dotbit", "transfer_account")),
                0x03,
                TAG_IDENTITY,
            ),
            activity_tx(
                3,
                false,
                Some(("dotbit", "transfer_account")),
                0x03,
                TAG_TOKEN,
            ),
            activity_tx(4, false, None, 0x04, TAG_TYPE_CALL),
        ];
        let mut all = DailyActivityStats::default();
        for tx in &txs {
            all.accumulate_from_tx_actions(tx.into()).unwrap();
        }
        let mut first = DailyActivityStats::default();
        let mut second = DailyActivityStats::default();
        for tx in &txs[..2] {
            first.accumulate_from_tx_actions(tx.into()).unwrap();
        }
        for tx in &txs[2..] {
            second.accumulate_from_tx_actions(tx.into()).unwrap();
        }
        first.unique_address_count = 7;
        second.unique_address_count = 9;
        first.add_counts(&second).unwrap();
        assert_eq!(
            first.unique_address_count, 7,
            "the caller sets the address count"
        );
        first.unique_address_count = all.unique_address_count;
        assert_eq!(
            bincode::serialize(&first).unwrap(),
            bincode::serialize(&all).unwrap()
        );
        assert_eq!(all.protocol_action_counts["dotbit:transfer_account"], 2);
        assert_eq!(all.coinbase_count, 1);
    }

    #[test]
    fn activity_stats_add_counts_fails_on_overflow_naming_the_field() {
        let mut stats = DailyActivityStats {
            kind_counts: ActivityKindCounts {
                identity: u32::MAX,
                ..Default::default()
            },
            ..Default::default()
        };
        let one = DailyActivityStats {
            kind_counts: ActivityKindCounts {
                identity: 1,
                ..Default::default()
            },
            ..Default::default()
        };
        let err = stats.add_counts(&one).unwrap_err().to_string();
        assert!(err.contains("activity kind count identity"), "{err}");
        let mut coinbase = DailyActivityStats {
            coinbase_count: u32::MAX,
            ..Default::default()
        };
        let err = coinbase
            .add_counts(&DailyActivityStats {
                coinbase_count: 1,
                ..Default::default()
            })
            .unwrap_err()
            .to_string();
        assert!(err.contains("coinbase_count"), "{err}");

        let mut keyed = DailyActivityStats::default();
        keyed
            .protocol_action_counts
            .insert("dotbit:renew_account".to_string(), u32::MAX);
        let mut delta = DailyActivityStats::default();
        delta
            .protocol_action_counts
            .insert("dotbit:renew_account".to_string(), 1);
        let err = keyed.add_counts(&delta).unwrap_err().to_string();
        assert!(
            err.contains("protocol_action_counts[dotbit:renew_account]"),
            "{err}"
        );
    }

    /// A stored activity row is the layout tag and one row; the row written
    /// before each transaction counted in one kind (transfer, three DAO
    /// action counts, token, object, identity, script call and unknown
    /// counters first) is refused with "re-sync from genesis", whatever its
    /// counts, never read as the new shape.
    #[test]
    fn activity_stats_rows_decode_only_in_the_one_kind_layout() {
        let mut row = DailyActivityStats {
            kind_counts: ActivityKindCounts {
                dao: 1,
                token: 2,
                object: 3,
                identity: 4,
                protocol: 5,
                script: 6,
                ckb: 7,
            },
            coinbase_count: 8,
            unique_address_count: 9,
            total_ckb_moved: 10,
            ..Default::default()
        };
        row.script_counts.insert("ab".repeat(32), 11);
        row.protocol_action_counts
            .insert("fiber:channel_open".to_string(), 12);
        let encoded = row.encode();
        assert_eq!(&encoded[..4], &ACTIVITY_STATS_LAYOUT.to_le_bytes());
        assert_eq!(
            DailyActivityStats::decode("20261117", &encoded).unwrap(),
            row
        );
        assert_eq!(row.kind_counts.total(), 28);

        #[derive(Serialize, Default)]
        struct PreOneKindLayout {
            transfer_count: u32,
            dao_deposit_count: u32,
            dao_withdraw_request_count: u32,
            dao_withdraw_complete_count: u32,
            token_count: u32,
            object_count: u32,
            identity_count: u32,
            script_call_count: u32,
            unknown_count: u32,
            coinbase_count: u32,
            unique_address_count: u32,
            total_ckb_moved: u128,
            script_counts: BTreeMap<String, u32>,
            protocol_action_counts: BTreeMap<String, u32>,
        }
        let mut busy = PreOneKindLayout {
            transfer_count: 4_102,
            dao_deposit_count: 31,
            token_count: 2_210,
            coinbase_count: 9_004,
            unique_address_count: 6_120,
            total_ckb_moved: 12_345_678_900_000_000,
            ..Default::default()
        };
        busy.script_counts.insert("cd".repeat(32), 77);
        busy.protocol_action_counts
            .insert("dao:deposit".to_string(), 31);
        for old in [PreOneKindLayout::default(), busy] {
            let err = DailyActivityStats::decode("20261117", &bincode::serialize(&old).unwrap())
                .unwrap_err()
                .to_string();
            assert!(
                err.contains("activity stats row of 20261117")
                    && err.contains(
                        "written by another store layout, delete RocksDB and re-sync from genesis"
                    ),
                "{err}"
            );
        }
        let mut trailing = encoded.clone();
        trailing.push(0);
        assert!(DailyActivityStats::decode("2026111708", &trailing)
            .unwrap_err()
            .to_string()
            .contains("re-sync from genesis"));
        let mut wrong_tag = encoded;
        wrong_tag[0] ^= 1;
        let err = DailyActivityStats::decode("2026111708", &wrong_tag)
            .unwrap_err()
            .to_string();
        assert!(err.contains("not the layout 0xac710002"), "{err}");
    }

    // ── F-6: every non-cellbase transaction is counted in exactly one kind ──

    /// The activity kinds (the global filter's names) one transaction's
    /// accumulation put it in, once per count.
    fn counted_kinds(stats: &DailyActivityStats) -> Vec<&'static str> {
        let mut kinds = Vec::new();
        for kind in crate::GlobalBucket::ALL {
            kinds.extend(std::iter::repeat_n(
                kind.as_filter(),
                stats.kind_counts.get(kind) as usize,
            ));
        }
        kinds
    }

    /// One transaction from its signals: `tags` spread over two participants
    /// (bit by bit, so a signal on either party counts), protocol actions as
    /// `protocol:action`, and one unrecognized type / lock call when asked.
    fn signal_tx(
        tags: u16,
        protocols: &[&str],
        type_call: bool,
        lock_call: bool,
        is_cellbase: bool,
    ) -> TxActions {
        let first = tags & 0b0101_0101_0101_0101;
        let second = tags & !first;
        TxActions {
            recognized_type_codes: vec![],
            tx_hash: vec![0x61; 32],
            block_hash: vec![0x62; 32],
            block_number: 9,
            tx_index: if is_cellbase { 0 } else { 1 },
            timestamp: 0,
            is_cellbase,
            protocol_actions: protocols
                .iter()
                .map(|key| {
                    let (protocol, action) = key.split_once(':').expect("protocol:action");
                    ProtocolAction::new(protocol, action, serde_json::json!({}))
                })
                .collect(),
            type_calls: if type_call {
                vec![TypeCallEntry {
                    type_code_hash: vec![0x63; 32],
                    type_hash_type: 1,
                    type_args: vec![],
                }]
            } else {
                vec![]
            },
            lock_calls: if lock_call {
                vec![LockCallEntry {
                    lock_code_hash: vec![0x64; 32],
                    lock_hash_type: 1,
                    lock_args: vec![],
                }]
            } else {
                vec![]
            },
            participants: [first, second]
                .into_iter()
                .enumerate()
                .map(|(i, tags)| ParticipantDelta {
                    id: ParticipantId::Lock([0x70 + i as u8; 32]),
                    ckb_delta: if i == 0 { -100 } else { 99 },
                    used_delta: 0,
                    item_deltas: vec![],
                    tags,
                    roles: 0,
                })
                .collect(),
        }
    }

    /// F-6 (mainnet, 2026-11-16 and 17: 56 and 6 transactions): a CKB-only
    /// Fiber channel open — a protocol action, no item delta, no
    /// unrecognized type script — was counted in no kind, and not in
    /// `unknown` either, so "All 7,847" stood beside kinds summing to 7,841.
    /// The global filter lists it under Protocol; its day counts it there.
    #[test]
    fn a_fiber_channel_open_alone_is_counted_in_the_protocol_kind() {
        let tx = signal_tx(TAG_PROTOCOL, &["fiber:channel_open"], false, false, false);
        assert_eq!(
            crate::global_bucket::classify_global_bucket(&tx).map(|b| b.as_filter()),
            Some("protocol")
        );
        let mut stats = DailyActivityStats::default();
        stats.accumulate_from_tx_actions((&tx).into()).unwrap();
        assert_eq!(counted_kinds(&stats), vec!["protocol"]);
    }

    /// The invariant over every combination of signals: a non-cellbase
    /// transaction raises exactly one kind, the bucket the global filter
    /// lists it under (`classify_global_bucket`); a cellbase raises only the
    /// coinbase counter.
    #[test]
    fn every_transaction_is_counted_in_exactly_the_kind_its_filter_lists() {
        const TAG_BITS: [u16; 7] = [
            TAG_TOKEN,
            TAG_OBJECT,
            TAG_IDENTITY,
            TAG_DAO,
            TAG_TYPE_CALL,
            TAG_LOCK_CALL,
            TAG_PROTOCOL,
        ];
        let protocol_sets: [&[&str]; 9] = [
            &[],
            &["dao:deposit"],
            &["dao:withdraw_request", "dao:withdraw_complete"],
            &["fiber:channel_close"],
            &["rgbpp:leap_to_ckb"],
            &["dotbit:renew_account"],
            &["dotcell:update"],
            &["utxoswap:swap_exact_input_settled", "dao:deposit"],
            &["stablepp:mint", "dotbit:edit_records"],
        ];
        let mut failures = Vec::new();
        let mut cases = 0;
        for mask in 0u16..(1 << TAG_BITS.len()) {
            let tags = TAG_BITS
                .iter()
                .enumerate()
                .filter(|(bit, _)| mask & (1 << bit) != 0)
                .fold(0u16, |acc, (_, tag)| acc | tag);
            for protocols in protocol_sets {
                for (type_call, lock_call) in
                    [(false, false), (true, false), (false, true), (true, true)]
                {
                    for is_cellbase in [false, true] {
                        cases += 1;
                        let tx = signal_tx(tags, protocols, type_call, lock_call, is_cellbase);
                        let mut stats = DailyActivityStats::default();
                        stats.accumulate_from_tx_actions((&tx).into()).unwrap();
                        let got = counted_kinds(&stats);
                        let ok = match crate::global_bucket::classify_global_bucket(&tx) {
                            None => got.is_empty() && stats.coinbase_count == 1,
                            Some(bucket) => {
                                got == vec![bucket.as_filter()] && stats.coinbase_count == 0
                            }
                        };
                        if !ok {
                            failures.push(format!(
                                "tags=0b{tags:08b} protocols={protocols:?} type_call={type_call} \
                                 lock_call={lock_call} cellbase={is_cellbase}: filter lists it \
                                 under {:?}, counted in {got:?} (coinbase {})",
                                crate::global_bucket::classify_global_bucket(&tx)
                                    .map(|b| b.as_filter()),
                                stats.coinbase_count
                            ));
                        }
                    }
                }
            }
        }
        assert!(
            failures.is_empty(),
            "{} of {cases} transactions not counted in exactly their filter's kind; first: {:#?}",
            failures.len(),
            &failures[..failures.len().min(5)]
        );
    }

    /// Every semantic tag owns one bit of `TxIndexEntry.semantic_tags`. A
    /// duplicated bit would make one protocol's cells report as another's on
    /// every transaction row.
    #[test]
    fn semantic_tag_bits_are_distinct_and_dotcell_is_bit_nine() {
        use semantic_tags as st;
        assert_eq!(st::DOTCELL, 1 << 9);
        let bits = [
            ("DAO", st::DAO),
            ("SUDT", st::SUDT),
            ("XUDT", st::XUDT),
            ("DOTBIT", st::DOTBIT),
            ("MNFT", st::MNFT),
            ("SPORE", st::SPORE),
            ("CLUSTER", st::CLUSTER),
            ("BIT_CELL", st::BIT_CELL),
            ("DID_CKB", st::DID_CKB),
            ("DOTCELL", st::DOTCELL),
        ];
        let mut seen: u16 = st::PLAIN;
        for (name, bit) in bits {
            assert_eq!(bit.count_ones(), 1, "{name} must be a single bit");
            assert_eq!(seen & bit, 0, "{name} reuses an already-assigned bit");
            seen |= bit;
        }
    }

    /// The `.cell` name id is `blake2b(label)[..20]` — vectors read off chain
    /// (the ring root's empty label, a mainnet name, a testnet sub-name).
    #[test]
    fn dotcell_id_derivation_matches_chain_vectors() {
        for (label, expected) in [
            ("", "44f4c69744d5f8c55d642062949dcae49bc4e7ef"),
            ("support", "62d71147ac82b83c8531126cacb0d2f072bfd94a"),
            (
                "shop.v3-first-name",
                "bb008a3e9045554d5b1b609c072b59b404320f9f",
            ),
        ] {
            assert_eq!(hex::encode(derive_dotcell_id(label)), expected, "{label:?}");
        }
    }

    #[test]
    fn dotcell_name_data_reports_root_and_sub_name_parent() {
        let mut name = DotCellNameData {
            first_byte: 3,
            records_hash: [0u8; 32],
            next_id: [0u8; 20],
            expired_at: 0,
            owner: ParticipantId::LockPrefix([0u8; 20]),
            manager: ParticipantId::LockPrefix([0u8; 20]),
            label: String::new(),
            id: derive_dotcell_id(""),
        };
        assert!(name.is_root());
        assert_eq!(name.parent_id(), None);

        name.label = "shop.v3-first-name".to_string();
        name.id = derive_dotcell_id(&name.label);
        assert!(!name.is_root());
        assert_eq!(name.parent_label(), Some("v3-first-name"));
        assert_eq!(
            hex::encode(name.parent_id().unwrap()),
            "4144e782dfaadeeb07625e11e4b6de717893aacb"
        );

        name.label = "v3-first-name".to_string();
        name.id = derive_dotcell_id(&name.label);
        assert_eq!(name.parent_id(), None, "a top-level name has no parent");
    }

    fn sample_live_cell_info() -> LiveCellInfo {
        LiveCellInfo {
            capacity: 1_000_000_000,
            lock_code_hash: [0x22; 32],
            lock_hash_type: 1,
            lock_args: vec![0x33; 20],
            type_code_hash: Some([0x55; 32]),
            type_hash_type: Some(1),
            type_args: Some(vec![0x66; 8]),
            data_size: 16,
            udt_amount: Some(42),
            data_hash: None,
        }
    }

    #[test]
    fn test_addr_tx_value_stores_tags_from_new() {
        let value = AddrTxValue::new(1_000_000_000, true, true, TAG_TOKEN | TAG_DAO);
        assert_eq!(value.tags, TAG_TOKEN | TAG_DAO);
        assert_eq!(value.capacity_change, 1_000_000_000);
        assert_eq!(value.flags, AddrTxValue::TX_TYPE_RECEIVED);
    }

    #[test]
    fn test_addr_tx_value_roundtrip_preserves_tags() {
        let value = AddrTxValue::new(-500, true, false, TAG_TOKEN | TAG_PROTOCOL);
        let bytes = bincode::serialize(&value).unwrap();
        let decoded: AddrTxValue = bincode::deserialize(&bytes).unwrap();
        assert_eq!(decoded.tags, TAG_TOKEN | TAG_PROTOCOL);
        assert_eq!(decoded.capacity_change, -500);
        assert_eq!(decoded.flags, AddrTxValue::TX_TYPE_SENT);
    }

    #[test]
    fn test_decode_outcome_bincode_roundtrip() {
        let decoded = DecodeOutcome::Decoded(DobDecodedEntry {
            steps: vec![],
            media_sources: vec![],
            decoded_at: 1_700_000_000,
        });
        let bytes = bincode::serialize(&decoded).unwrap();
        match bincode::deserialize::<DecodeOutcome>(&bytes).unwrap() {
            DecodeOutcome::Decoded(e) => assert_eq!(e.decoded_at, 1_700_000_000),
            DecodeOutcome::Failed(_) => panic!("expected Decoded"),
        }

        let failed = DecodeOutcome::Failed(DobDecodeFailure {
            category: DobDecodeFailureCategory::DecoderExecutionFailed,
            message: "decoder exited with non-zero code: 7".to_string(),
            failed_at: 1_700_000_001,
        });
        let bytes = bincode::serialize(&failed).unwrap();
        match bincode::deserialize::<DecodeOutcome>(&bytes).unwrap() {
            DecodeOutcome::Failed(f) => {
                assert_eq!(f.category, DobDecodeFailureCategory::DecoderExecutionFailed);
                assert_eq!(f.message, "decoder exited with non-zero code: 7");
                assert_eq!(f.failed_at, 1_700_000_001);
            }
            DecodeOutcome::Decoded(_) => panic!("expected Failed"),
        }
    }

    #[test]
    fn consumed_cell_meta_is_20_bytes_and_round_trips() {
        let meta = ConsumedCellMeta {
            created_at_block: 123,
            consumed_at_block: 999,
            consumed_tx_idx: 7,
        };
        let bytes = bincode::serialize(&meta).unwrap();
        assert_eq!(bytes.len(), CONSUMED_CELL_META_SIZE);
        assert_eq!(
            hex::encode(&bytes),
            "7b00000000000000e70300000000000007000000"
        );
        let decoded = decode_consumed_cell_meta(&bytes).unwrap();
        assert_eq!(decoded, meta);
        assert_eq!(decoded.consumer_position(), (999, 7));
    }

    #[test]
    fn decode_consumed_cell_meta_refuses_the_hash_layout() {
        /// The layout before the consumer became a position.
        #[derive(Serialize)]
        struct HashLayout {
            created_at_block: i64,
            consumed_at_block: i64,
            consumed_by_tx: Option<Vec<u8>>,
        }
        for consumed_by_tx in [Some(vec![0xAA; 32]), None] {
            let bytes = bincode::serialize(&HashLayout {
                created_at_block: 123,
                consumed_at_block: 999,
                consumed_by_tx,
            })
            .unwrap();
            let err = decode_consumed_cell_meta(&bytes).unwrap_err().to_string();
            assert!(err.contains("re-sync required"), "{err}");
            assert!(err.contains(&format!("{} bytes", bytes.len())), "{err}");
        }
    }

    #[test]
    fn test_decode_live_cell_marker_current_schema() {
        let bytes = encode_live_cell_marker(123);
        let decoded = decode_live_cell_marker(&bytes).unwrap();
        assert_eq!(decoded, 123);
    }

    /// Review 21: a negative consumer index or a consumption before the
    /// creation is a corrupt row, refused at decode (it would otherwise be
    /// reported as a missing transaction, or not at all).
    #[test]
    fn decode_consumed_cell_meta_refuses_impossible_positions() {
        let encode = |created_at_block, consumed_at_block, consumed_tx_idx| {
            bincode::serialize(&ConsumedCellMeta {
                created_at_block,
                consumed_at_block,
                consumed_tx_idx,
            })
            .unwrap()
        };
        let negative = decode_consumed_cell_meta(&encode(5, 9, -1))
            .unwrap_err()
            .to_string();
        assert!(negative.contains("negative position"), "{negative}");
        let backwards = decode_consumed_cell_meta(&encode(9, 5, 0))
            .unwrap_err()
            .to_string();
        assert!(
            backwards.contains("consumed at block 5 before its creation at block 9"),
            "{backwards}"
        );
        let same_block = decode_consumed_cell_meta(&encode(9, 9, 0)).unwrap();
        assert_eq!(same_block.consumer_position(), (9, 0));
    }

    #[test]
    fn test_decode_consumed_cell_meta_rejects_legacy_info_schema() {
        let info = sample_live_cell_info();
        let legacy = v1_layout::ConsumedCellInfoV1 {
            cell: v1_layout::LiveCellInfoV1::from_v2(&info),
            consumed_at_block: 888,
            consumed_by_tx: None,
            created_at_block: 123,
        };
        let bytes = bincode::serialize(&legacy).unwrap();
        assert!(decode_consumed_cell_meta(&bytes).is_err());
    }

    #[test]
    fn test_decode_consumed_cell_meta_rejects_live_cell_schema() {
        let info = sample_live_cell_info();
        let bytes = info.encode().unwrap();
        assert!(decode_consumed_cell_meta(&bytes).is_err());
    }

    // ---- collection activity value ----

    #[test]
    fn collection_activity_stores_only_its_actions_and_refuses_the_old_value() {
        let entry = ObjectCollectionActivityEntry {
            tx_hash: vec![0xAA; 32],
            block_hash: vec![0xBB; 32],
            timestamp_ms: 1_700_000_000_000,
            actions: vec![AssetAction::Mint, AssetAction::Transfer],
        };
        let stored = entry.encode_stored();
        assert_eq!(stored, bincode::serialize(&entry.actions).unwrap());
        let actions = decode_stored_collection_activity(&stored).unwrap();
        let tx = TxIndexEntry {
            tx_hash: [0xAA; 32],
            is_cellbase: false,
            timestamp: 1_700_000_000_000,
            inputs_count: 1,
            outputs_count: 1,
            fee: 0,
            tx_size: 0,
            cycles: None,
            semantic_tags: 0,
        };
        let completed = ObjectCollectionActivityEntry::from_stored(actions, &tx, vec![0xBB; 32]);
        assert_eq!(
            bincode::serialize(&completed).unwrap(),
            bincode::serialize(&entry).unwrap()
        );
        let old = bincode::serialize(&entry).unwrap();
        let err = decode_stored_collection_activity(&old)
            .unwrap_err()
            .to_string();
        assert!(err.contains("re-sync required"), "{err}");
    }

    // ---- activities value: StoredTxActions ----

    fn tx_actions_for_layout() -> TxActions {
        TxActions {
            tx_hash: vec![0xAA; 32],
            block_hash: vec![0xBB; 32],
            block_number: 7,
            tx_index: 2,
            timestamp: 1_700_000_000_000,
            is_cellbase: false,
            protocol_actions: vec![ProtocolAction::new(
                "dao",
                "deposit",
                serde_json::json!({"k": 1}),
            )],
            type_calls: vec![],
            lock_calls: vec![],
            recognized_type_codes: vec![],
            participants: vec![ParticipantDelta {
                id: ParticipantId::lock(&[0x11; 32]).unwrap(),
                ckb_delta: -5,
                used_delta: 0,
                item_deltas: vec![],
                tags: TAG_DAO,
                roles: 0,
            }],
        }
    }

    #[test]
    fn stored_tx_actions_hold_only_what_the_transaction_did_and_round_trip() {
        let actions = tx_actions_for_layout();
        let bytes = actions.encode_stored();
        // The full value of the earlier layout carried 32 + 32 + 8 + 4 + 8 + 1
        // bytes of position, hashes and time, plus two 8-byte length prefixes.
        let full = bincode::serialize(&actions).unwrap();
        assert_eq!(full.len() - bytes.len(), 32 + 32 + 8 + 4 + 8 + 1 + 16);
        let stored = decode_stored_tx_actions(&bytes).unwrap();
        let tx = TxIndexEntry {
            tx_hash: [0xAA; 32],
            is_cellbase: false,
            timestamp: 1_700_000_000_000,
            inputs_count: 1,
            outputs_count: 1,
            fee: 0,
            tx_size: 0,
            cycles: None,
            semantic_tags: 0,
        };
        let completed = TxActions::from_stored(stored, 7, 2, &tx, vec![0xBB; 32]);
        assert_eq!(
            bincode::serialize(&completed).unwrap(),
            full,
            "completion restores every field"
        );
    }

    /// C7 (resync/type-codes): a stored row keeps the recognised type codes that ran in its
    /// transaction, each (code hash, hash type) once, after the participants; a row of the layout
    /// before them (it ended at the participants) is refused, never read as a row in which no
    /// recognised type script ran.
    #[test]
    fn stored_tx_actions_keep_the_recognized_type_codes_and_refuse_a_row_without_them() {
        let mut actions = tx_actions_for_layout();
        actions.recognized_type_codes = vec![
            TypeCode {
                code_hash: [0x50; 32],
                hash_type: 2,
            },
            TypeCode {
                code_hash: [0x82; 32],
                hash_type: 1,
            },
        ];
        let stored = decode_stored_tx_actions(&actions.encode_stored()).unwrap();
        assert_eq!(stored.recognized_type_codes, actions.recognized_type_codes);

        #[derive(Serialize)]
        struct BeforeTypeCodes<'a> {
            protocol_actions: &'a [ProtocolAction],
            type_calls: &'a [TypeCallEntry],
            lock_calls: &'a [LockCallEntry],
            participants: &'a [ParticipantDelta],
        }
        let before = bincode::serialize(&BeforeTypeCodes {
            protocol_actions: &actions.protocol_actions,
            type_calls: &actions.type_calls,
            lock_calls: &actions.lock_calls,
            participants: &actions.participants,
        })
        .unwrap();
        let err = decode_stored_tx_actions(&before).unwrap_err().to_string();
        assert!(err.contains("re-sync required"), "{err}");
    }

    #[test]
    fn decode_stored_tx_actions_refuses_the_full_layout() {
        let full = bincode::serialize(&tx_actions_for_layout()).unwrap();
        let err = decode_stored_tx_actions(&full).unwrap_err().to_string();
        assert!(err.contains("re-sync required"), "{err}");
        let mut padded = tx_actions_for_layout().encode_stored();
        padded.push(0);
        assert!(decode_stored_tx_actions(&padded).is_err());
    }

    // ---- TxActions / ItemDelta / ParticipantDelta ----

    // re-pinned on purpose (lane "token row and delta order", round 5): the
    // magnitude is the wide type; the value asked is the same, `u128::MAX`
    #[test]
    fn item_delta_preserves_full_u128_signed_magnitude() {
        let item = ItemDelta {
            item_id: vec![],
            kind: ItemKind::Token,
            magnitude: u128::MAX.into(),
            negative: true,
        };
        let bytes = bincode::serialize(&item).unwrap();
        let decoded: ItemDelta = bincode::deserialize(&bytes).unwrap();
        assert_eq!(decoded.magnitude, u128::MAX);
        assert!(decoded.negative);
    }

    /// Round 5: the encoding of the two rows whose amounts are sums. A
    /// token delta of a `tx_actions` row and a `token_transfers` row hold
    /// their amount compact (a length byte and the significant bytes): the
    /// ordinary value's bytes and size, the widest value a chain can reach
    /// and the widest the type holds, and a round trip of each.
    #[test]
    fn a_token_delta_and_a_transfer_row_hold_their_sum_compact_and_exact() {
        use ckbadger_common::TokenBalance;
        let thrice_max = {
            let mut sum = TokenBalance::zero();
            for _ in 0..3 {
                sum.add_cell_amount(u128::MAX);
            }
            sum
        };
        let widest = TokenBalance::from_be_bytes(&[0xFF; 32]).unwrap();
        // (value, the bytes of its compact form)
        let cases: Vec<(TokenBalance, Vec<u8>)> = vec![
            // one token of 8 decimals: 5 bytes (a fixed u128 took 16)
            (
                TokenBalance::from(100_000_000),
                vec![4, 0x05, 0xf5, 0xe1, 0x00],
            ),
            // a count of 1 (an object or identity delta): 2 bytes
            (TokenBalance::from(1), vec![1, 1]),
            // a cell's largest amount: 17 bytes
            (
                TokenBalance::from(u128::MAX),
                [vec![16u8], vec![0xFF; 16]].concat(),
            ),
            // three cells of u128::MAX: 18 bytes
            (
                thrice_max,
                [vec![17u8, 0x02], vec![0xFF; 15], vec![0xFD]].concat(),
            ),
            (widest, [vec![32u8], vec![0xFF; 32]].concat()),
        ];
        for (value, compact) in &cases {
            // tx_actions: an item delta is its id (8-byte length, bytes), its
            // kind (4 bytes), the magnitude, the sign (1 byte)
            let delta = ItemDelta {
                item_id: vec![0xBB; 32],
                kind: ItemKind::Token,
                magnitude: value.clone(),
                negative: true,
            };
            let bytes = bincode::serialize(&delta).unwrap();
            assert_eq!(
                bytes,
                [
                    &32u64.to_le_bytes()[..],
                    &[0xBB; 32],
                    &0u32.to_le_bytes(),
                    compact,
                    &[1u8]
                ]
                .concat(),
                "the token delta of {value}"
            );
            assert_eq!(bincode::deserialize::<ItemDelta>(&bytes).unwrap(), delta);

            // token_transfers: … the receiver's lock hash, the amount, the
            // two flags, the timestamp
            let record = TokenTransferRecord {
                tx_hash: vec![0x11; 32],
                block_number: 7,
                from_lock_hash: None,
                to_lock_hash: vec![0x22; 32],
                amount: value.clone(),
                is_mint: true,
                is_burn: false,
                timestamp: 9,
            };
            let bytes = bincode::serialize(&record).unwrap();
            assert_eq!(
                bytes,
                [
                    &32u64.to_le_bytes()[..],
                    &[0x11; 32],
                    &7i64.to_le_bytes(),
                    &[0u8],
                    &32u64.to_le_bytes(),
                    &[0x22; 32],
                    compact,
                    &[1u8, 0u8],
                    &9i64.to_le_bytes()
                ]
                .concat(),
                "the transfer row of {value}"
            );
            let decoded: TokenTransferRecord = bincode::deserialize(&bytes).unwrap();
            assert_eq!(
                (
                    &decoded.amount,
                    decoded.is_mint,
                    decoded.is_burn,
                    decoded.timestamp
                ),
                (value, true, false, 9)
            );
        }
        // the ordinary row is SMALLER than with a fixed u128 (16 bytes): a
        // token delta of 100,000,000 is 50 bytes where it was 61
        let ordinary = bincode::serialize(&ItemDelta {
            item_id: vec![0xBB; 32],
            kind: ItemKind::Token,
            magnitude: TokenBalance::from(100_000_000),
            negative: false,
        })
        .unwrap();
        assert_eq!(ordinary.len(), 8 + 32 + 4 + 5 + 1);
    }

    #[test]
    fn ckb_moved_counts_received_capacity_once_and_excludes_cellbase() {
        let mut actions = TxActions {
            tx_hash: vec![0x11; 32],
            block_hash: vec![0x22; 32],
            block_number: 19,
            tx_index: 1,
            timestamp: 0,
            is_cellbase: false,
            protocol_actions: vec![],
            type_calls: vec![],
            lock_calls: vec![],
            recognized_type_codes: vec![],
            participants: [-110, 80, 20, 0]
                .into_iter()
                .enumerate()
                .map(|(i, delta)| ParticipantDelta {
                    id: ParticipantId::Lock([i as u8; 32]),
                    ckb_delta: delta,
                    used_delta: 0,
                    item_deltas: vec![],
                    tags: 0,
                    roles: 0,
                })
                .collect(),
        };
        let mut stats = DailyActivityStats::default();
        stats.accumulate_from_tx_actions((&actions).into()).unwrap();
        assert_eq!(stats.total_ckb_moved, 100, "exclude sender, change and fee");
        assert_eq!(actions.ckb_moved(), 100);
        actions.is_cellbase = true;
        stats.accumulate_from_tx_actions((&actions).into()).unwrap();
        assert_eq!(stats.total_ckb_moved, 100, "issuance is not movement");
    }

    #[test]
    fn test_tx_actions_roundtrip() {
        let actions = TxActions {
            recognized_type_codes: vec![],
            tx_hash: vec![0x01; 32],
            block_hash: vec![0xF1; 32],
            block_number: 12345,
            tx_index: 3,
            timestamp: 1_700_000_000,
            is_cellbase: false,
            protocol_actions: vec![ProtocolAction::new(
                "stablepp",
                "deposit",
                serde_json::json!({"vaultCount": 2}),
            )],
            type_calls: vec![TypeCallEntry {
                type_code_hash: vec![0xDD; 32],
                type_hash_type: 1,
                type_args: vec![0xEE; 20],
            }],
            lock_calls: vec![LockCallEntry {
                lock_code_hash: vec![0xFF; 32],
                lock_hash_type: 0,
                lock_args: vec![0x11; 20],
            }],
            participants: vec![ParticipantDelta {
                id: ParticipantId::Lock([0xAA; 32]),
                ckb_delta: -500_00000000,
                used_delta: 0,
                item_deltas: vec![ItemDelta {
                    item_id: vec![0xBB; 32],
                    kind: ItemKind::Token,
                    magnitude: 42.into(),
                    negative: false,
                }],
                tags: TAG_TOKEN | TAG_PROTOCOL,
                roles: 0,
            }],
        };
        let bytes = bincode::serialize(&actions).unwrap();
        let decoded: TxActions = bincode::deserialize(&bytes).unwrap();
        assert_eq!(decoded.tx_hash, vec![0x01; 32]);
        assert_eq!(decoded.block_hash, vec![0xF1; 32]);
        assert_eq!(decoded.block_number, 12345);
        assert_eq!(decoded.tx_index, 3);
        assert!(!decoded.is_cellbase);
        assert_eq!(decoded.protocol_actions.len(), 1);
        assert_eq!(decoded.type_calls.len(), 1);
        assert_eq!(decoded.lock_calls.len(), 1);
        assert_eq!(decoded.participants.len(), 1);
        assert_eq!(decoded.participants[0].ckb_delta, -500_00000000);
        assert_eq!(decoded.participants[0].item_deltas.len(), 1);
        assert_eq!(decoded.participants[0].tags, TAG_TOKEN | TAG_PROTOCOL);
    }

    #[test]
    fn test_tx_actions_with_protocol_metadata_roundtrip() {
        let actions = TxActions {
            tx_hash: vec![0x21; 32],
            block_hash: vec![0x31; 32],
            block_number: 101,
            tx_index: 4,
            timestamp: 1_700_000_001_000,
            is_cellbase: false,
            protocol_actions: vec![ProtocolAction::new(
                "stablepp",
                "deposit",
                serde_json::json!({
                    "hasIntent": true,
                    "vaultCount": 2,
                }),
            )],
            type_calls: vec![],
            lock_calls: vec![],
            recognized_type_codes: vec![],
            participants: vec![ParticipantDelta {
                id: ParticipantId::Lock([0xAB; 32]),
                ckb_delta: 7,
                used_delta: 0,
                item_deltas: vec![],
                tags: TAG_PROTOCOL,
                roles: 0,
            }],
        };

        let bytes = bincode::serialize(&actions).unwrap();
        let decoded: TxActions = bincode::deserialize(&bytes).unwrap();
        let metadata = decoded.protocol_actions[0].metadata_value().unwrap();
        assert_eq!(metadata["hasIntent"], true);
        assert_eq!(metadata["vaultCount"], 2);
    }

    /// The senders bit (`TAG_INPUT`, bit 8): `sent()` reads it and nothing
    /// else, whatever other tags a party carries.
    #[test]
    fn participant_sent_reads_the_input_bit_alone() {
        let party = |tags: u16| ParticipantDelta {
            id: ParticipantId::Lock([0x5e; 32]),
            ckb_delta: 0,
            used_delta: 0,
            item_deltas: vec![],
            tags,
            roles: 0,
        };
        assert_eq!(TAG_INPUT, 0x0100);
        assert!(party(TAG_INPUT).sent());
        assert!(party(TAG_INPUT | TAG_TOKEN | TAG_LOCK_CALL).sent());
        assert!(!party(0).sent());
        assert!(!party(0x00ff).sent(), "bits 0-7 are the other tags");
    }

    #[test]
    fn test_tag_constants_are_distinct_bits() {
        let all_tags = [
            TAG_TOKEN,
            TAG_OBJECT,
            TAG_IDENTITY,
            TAG_DAO,
            TAG_PROTOCOL,
            TAG_CELLBASE,
            TAG_TYPE_CALL,
            TAG_LOCK_CALL,
            TAG_INPUT,
        ];
        // Each tag should be a single bit (power of 2)
        for tag in &all_tags {
            assert!(tag.is_power_of_two(), "tag {tag} is not a power of 2");
        }
        // All tags combined should have no overlap
        let combined: u16 = all_tags.iter().sum();
        let ored: u16 = all_tags.iter().fold(0, |acc, t| acc | t);
        assert_eq!(combined, ored, "tags have overlapping bits");
    }

    /// Replaces the old `u8` discriminator test: every kind (and every
    /// identity standard) must round-trip, encode distinctly and map to its tag.
    #[test]
    fn test_item_kinds_are_distinct_and_identity_keeps_its_standard() {
        let kinds = [
            ItemKind::Token,
            ItemKind::Object,
            ItemKind::Identity(IdentityStandard::DotBit),
            ItemKind::Identity(IdentityStandard::BitCell),
            ItemKind::Identity(IdentityStandard::DidCkb),
            ItemKind::Identity(IdentityStandard::DotCell),
        ];
        let encoded: Vec<Vec<u8>> = kinds
            .iter()
            .map(|kind| bincode::serialize(kind).unwrap())
            .collect();
        for (i, kind) in kinds.iter().enumerate() {
            let decoded: ItemKind = bincode::deserialize(&encoded[i]).unwrap();
            assert_eq!(decoded, *kind);
            for (j, other) in encoded.iter().enumerate() {
                if i != j {
                    assert_ne!(&encoded[i], other, "{kind:?} encodes like {:?}", kinds[j]);
                }
            }
        }
        assert_eq!(ItemKind::Token.tag(), TAG_TOKEN);
        assert_eq!(ItemKind::Object.tag(), TAG_OBJECT);
        for standard in [
            IdentityStandard::DotBit,
            IdentityStandard::BitCell,
            IdentityStandard::DidCkb,
            IdentityStandard::DotCell,
        ] {
            assert_eq!(ItemKind::Identity(standard).tag(), TAG_IDENTITY);
        }
    }

    // ---- ObjectStandard ----

    #[test]
    fn test_object_standard_as_str() {
        assert_eq!(ObjectStandard::Spore.as_str(), "spore");
        assert_eq!(ObjectStandard::SporeCluster.as_str(), "spore_cluster");
        assert_eq!(ObjectStandard::MnftIssuer.as_str(), "mnft_issuer");
        assert_eq!(ObjectStandard::MnftClass.as_str(), "mnft_class");
        assert_eq!(ObjectStandard::MnftToken.as_str(), "mnft");
    }

    #[test]
    fn test_object_standard_asset_standard() {
        assert_eq!(ObjectStandard::Spore.asset_standard(), "spore");
        assert_eq!(ObjectStandard::SporeCluster.asset_standard(), "spore");
        assert_eq!(ObjectStandard::MnftIssuer.asset_standard(), "m-nft");
        assert_eq!(ObjectStandard::MnftClass.asset_standard(), "m-nft");
        assert_eq!(ObjectStandard::MnftToken.asset_standard(), "m-nft");
    }

    #[test]
    fn test_object_standard_is_cluster() {
        assert!(!ObjectStandard::Spore.is_cluster());
        assert!(ObjectStandard::SporeCluster.is_cluster());
        assert!(ObjectStandard::MnftIssuer.is_cluster());
        assert!(ObjectStandard::MnftClass.is_cluster());
        assert!(!ObjectStandard::MnftToken.is_cluster());
    }

    // ---- IdentityStandard ----

    #[test]
    fn test_identity_standard_as_str() {
        assert_eq!(IdentityStandard::DotBit.as_str(), "dotbit");
        assert_eq!(IdentityStandard::BitCell.as_str(), "bit_cell");
        assert_eq!(IdentityStandard::DidCkb.as_str(), "did_ckb");
    }

    /// Every standard has a sentinel, an alias set and a route slug, and every
    /// reverse lookup lands back on the standard it started from. `.cell` was
    /// once missing from three hand-typed copies of this table.
    #[test]
    fn every_identity_standard_has_sentinel_alias_and_slug() {
        let mut sentinels = std::collections::HashSet::new();
        for standard in IDENTITY_STANDARDS {
            let sentinel = identity_sentinel_for(standard);
            assert!(sentinels.insert(*sentinel), "{standard:?}: sentinel reused");
            assert_eq!(
                identity_sentinel_standard(sentinel),
                Some(standard),
                "{standard:?}: sentinel does not map back"
            );
            assert_eq!(standard.sentinel_collection_id(), sentinel);

            assert!(!identity_aliases(standard).is_empty(), "{standard:?}");
            for alias in identity_aliases(standard) {
                assert_eq!(identity_alias(alias), Some(standard), "alias {alias}");
                assert_eq!(
                    identity_alias(&alias.to_ascii_uppercase()),
                    Some(standard),
                    "alias {alias} is case-insensitive"
                );
            }
            assert_eq!(
                identity_alias(identity_route_slug(standard)),
                Some(standard),
                "{standard:?}: the route slug is an alias"
            );
            assert_eq!(
                identity_alias(standard.asset_standard()),
                Some(standard),
                "{standard:?}: the wire value is an alias"
            );
            assert!(!identity_display_name(standard).is_empty());
        }
        assert_eq!(identity_sentinel_standard(&[0x11; 32]), None);
        assert_eq!(
            identity_sentinel_standard(&SOLE_SPORES_SENTINEL_COLLECTION),
            None,
            "the Sole Spores sentinel is an object collection"
        );
        assert_eq!(identity_alias("m-nft"), None);
        assert_eq!(identity_route_slug(IdentityStandard::BitCell), "bit-cell");
        assert_eq!(identity_route_slug(IdentityStandard::DidCkb), "did:ckb");
        assert_eq!(identity_alias(".cell"), Some(IdentityStandard::DotCell));
    }

    #[test]
    fn test_identity_standard_asset_standard() {
        assert_eq!(IdentityStandard::DotBit.asset_standard(), "dotbit");
        assert_eq!(IdentityStandard::BitCell.asset_standard(), "bit_cell");
        assert_eq!(IdentityStandard::DidCkb.asset_standard(), "did_ckb");
        assert_eq!(
            IdentityStandard::BitCell.sentinel_collection_id(),
            &BIT_CELL_SENTINEL_COLLECTION
        );
    }

    // ---- Bincode roundtrip: ObjectEntry variants ----

    #[test]
    fn test_object_entry_spore_roundtrip() {
        let entry = ObjectEntry {
            unread: None,
            standard: ObjectStandard::Spore,
            collection_id: Some(vec![0xAA; 32]),
            token_id: None,
            owner_lock_hash: Some(vec![0xBB; 32]),
            name: None,
            description: None,
            is_live: true,
            created_at_block: 500,
            created_at_tx: vec![0xCC; 32],
            extra: ObjectExtra::Spore {
                content_type: "image/png".to_string(),
                content_length: 4096,
                media_profile: SporeMediaProfile::default(),
            },
        };
        let bytes = bincode::serialize(&entry).unwrap();
        let decoded: ObjectEntry = bincode::deserialize(&bytes).unwrap();
        assert_eq!(decoded.standard, ObjectStandard::Spore);
        match decoded.extra {
            ObjectExtra::Spore {
                content_type,
                content_length,
                media_profile,
            } => {
                assert_eq!(content_type, "image/png");
                assert_eq!(content_length, 4096);
                assert_eq!(media_profile.tier, CompositionTier::Unknown);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn test_object_entry_cluster_roundtrip() {
        let entry = ObjectEntry {
            unread: None,
            standard: ObjectStandard::SporeCluster,
            collection_id: None,
            token_id: None,
            owner_lock_hash: Some(vec![0xDD; 32]),
            name: Some("My Cluster".to_string()),
            description: Some("A test cluster".to_string()),
            is_live: true,
            created_at_block: 600,
            created_at_tx: vec![0xEE; 32],
            extra: ObjectExtra::SporeCluster,
        };
        let bytes = bincode::serialize(&entry).unwrap();
        let decoded: ObjectEntry = bincode::deserialize(&bytes).unwrap();
        assert_eq!(decoded.standard, ObjectStandard::SporeCluster);
        assert_eq!(decoded.name.as_deref(), Some("My Cluster"));
        assert_eq!(decoded.description.as_deref(), Some("A test cluster"));
        assert!(matches!(decoded.extra, ObjectExtra::SporeCluster));
    }

    #[test]
    fn test_object_entry_mnft_issuer_roundtrip() {
        let entry = ObjectEntry {
            unread: None,
            standard: ObjectStandard::MnftIssuer,
            collection_id: None,
            token_id: None,
            owner_lock_hash: Some(vec![0xAA; 32]),
            name: Some("Test Issuer".to_string()),
            description: None,
            is_live: true,
            created_at_block: 100,
            created_at_tx: vec![0xBB; 32],
            extra: ObjectExtra::MnftIssuer {
                class_count: 5,
                set_count: 2,
                info: Some(vec![0x01, 0x02]),
            },
        };
        let bytes = bincode::serialize(&entry).unwrap();
        let decoded: ObjectEntry = bincode::deserialize(&bytes).unwrap();
        assert_eq!(decoded.standard, ObjectStandard::MnftIssuer);
        assert_eq!(decoded.name.as_deref(), Some("Test Issuer"));
        match decoded.extra {
            ObjectExtra::MnftIssuer {
                class_count,
                set_count,
                info,
            } => {
                assert_eq!(class_count, 5);
                assert_eq!(set_count, 2);
                assert_eq!(info, Some(vec![0x01, 0x02]));
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn test_object_entry_mnft_class_roundtrip() {
        let entry = ObjectEntry {
            unread: None,
            standard: ObjectStandard::MnftClass,
            collection_id: Some(vec![0xBB; 32]),
            token_id: None,
            owner_lock_hash: Some(vec![0xCC; 32]),
            name: Some("Test Class".to_string()),
            description: None,
            is_live: true,
            created_at_block: 200,
            created_at_tx: vec![0xDD; 32],
            extra: ObjectExtra::MnftClass {
                description: Some("desc".to_string()),
                renderer: None,
                total: 100,
                issued: 42,
                configure: 0xFF,
                composition_tier: CompositionTier::PureCkb,
            },
        };
        let bytes = bincode::serialize(&entry).unwrap();
        let decoded: ObjectEntry = bincode::deserialize(&bytes).unwrap();
        assert_eq!(decoded.standard, ObjectStandard::MnftClass);
        match decoded.extra {
            ObjectExtra::MnftClass {
                total,
                issued,
                configure,
                ..
            } => {
                assert_eq!(total, 100);
                assert_eq!(issued, 42);
                assert_eq!(configure, 0xFF);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn test_object_entry_mnft_token_roundtrip() {
        let entry = ObjectEntry {
            unread: None,
            standard: ObjectStandard::MnftToken,
            collection_id: Some(vec![0x11; 32]),
            token_id: Some(vec![0x22; 32]),
            owner_lock_hash: Some(vec![0x33; 32]),
            name: None,
            description: None,
            is_live: true,
            created_at_block: 300,
            created_at_tx: vec![0x44; 32],
            extra: ObjectExtra::MnftToken {
                token_index: 7,
                characteristic: vec![0xDE, 0xAD],
                configure: 0x01,
                state: 0x02,
            },
        };
        let bytes = bincode::serialize(&entry).unwrap();
        let decoded: ObjectEntry = bincode::deserialize(&bytes).unwrap();
        assert_eq!(decoded.standard, ObjectStandard::MnftToken);
        match decoded.extra {
            ObjectExtra::MnftToken {
                token_index,
                characteristic,
                configure,
                state,
            } => {
                assert_eq!(token_index, 7);
                assert_eq!(characteristic, vec![0xDE, 0xAD]);
                assert_eq!(configure, 0x01);
                assert_eq!(state, 0x02);
            }
            _ => panic!("wrong variant"),
        }
    }

    // ---- Bincode roundtrip: IdentityEntry variants ----

    #[test]
    fn test_identity_entry_dotbit_roundtrip() {
        let entry = IdentityEntry {
            unread: None,
            standard: IdentityStandard::DotBit,
            owner_lock_hash: Some(vec![0x55; 32]),
            name: Some("test.bit".to_string()),
            is_live: true,
            created_at_block: 400,
            created_at_tx: vec![0x66; 32],
            extra: IdentityExtra::DotBit {
                expired_at: Some(1_700_000_000),
                registered_at: Some(1_600_000_000),
                status: Some(1),
            },
        };
        let bytes = bincode::serialize(&entry).unwrap();
        let decoded: IdentityEntry = bincode::deserialize(&bytes).unwrap();
        assert_eq!(decoded.standard, IdentityStandard::DotBit);
        assert_eq!(decoded.name.as_deref(), Some("test.bit"));
        match decoded.extra {
            IdentityExtra::DotBit {
                expired_at,
                registered_at,
                status,
            } => {
                assert_eq!(expired_at, Some(1_700_000_000));
                assert_eq!(registered_at, Some(1_600_000_000));
                assert_eq!(status, Some(1));
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn test_identity_entry_did_ckb_roundtrip() {
        let entry = IdentityEntry {
            unread: None,
            standard: IdentityStandard::DidCkb,
            owner_lock_hash: Some(vec![0xFF; 32]),
            name: Some("did:ckb:test".to_string()),
            is_live: true,
            created_at_block: 700,
            created_at_tx: vec![0x11; 32],
            extra: IdentityExtra::DidCkb,
        };
        let bytes = bincode::serialize(&entry).unwrap();
        let decoded: IdentityEntry = bincode::deserialize(&bytes).unwrap();
        assert_eq!(decoded.standard, IdentityStandard::DidCkb);
        assert_eq!(decoded.name.as_deref(), Some("did:ckb:test"));
        assert!(matches!(decoded.extra, IdentityExtra::DidCkb));
    }

    #[test]
    fn test_identity_entry_bit_cell_roundtrip() {
        let entry = IdentityEntry {
            unread: None,
            standard: IdentityStandard::BitCell,
            owner_lock_hash: Some(vec![0x77; 32]),
            name: Some("20240507.bit".to_string()),
            is_live: true,
            created_at_block: 13_184_726,
            created_at_tx: vec![0x88; 32],
            extra: IdentityExtra::BitCell {
                account_id: vec![0x99; 20],
                expired_at: 1_778_140_699,
            },
        };
        let bytes = bincode::serialize(&entry).unwrap();
        let decoded: IdentityEntry = bincode::deserialize(&bytes).unwrap();
        assert_eq!(decoded.standard, IdentityStandard::BitCell);
        assert_eq!(decoded.name.as_deref(), Some("20240507.bit"));
        assert!(matches!(
            decoded.extra,
            IdentityExtra::BitCell {
                account_id,
                expired_at: 1_778_140_699
            } if account_id == vec![0x99; 20]
        ));
    }

    // ---- AddressBalance ----

    #[test]
    fn test_address_balance_roundtrip() {
        let entry = AddressBalance {
            balance: 100_000_000_000,
            used_capacity: 610_000_000_000,
            live_cells_count: 3,
            total_cells_count: 10,
            txs_count: 7,
            cellbase_txs_count: 4,
            first_seen_block: 100,
            first_seen_tx_idx: 1,
            last_activity_block: 500,
            last_activity_tx_idx: 2,
        };
        let bytes = bincode::serialize(&entry).unwrap();
        // 16 + 16 + 4 + 8 + 8 + 8 + 8 + 4 + 8 + 4: the two transactions are
        // positions (4 B each), not hashes (8 + 32 B each).
        assert_eq!(bytes.len(), 84);
        let decoded = decode_address_balance(&[0xAA; 32], &bytes).unwrap();
        assert_eq!(decoded.balance, 100_000_000_000);
        assert_eq!(decoded.used_capacity, 610_000_000_000);
        assert_eq!(decoded.live_cells_count, 3);
        assert_eq!(decoded.total_cells_count, 10);
        assert_eq!(decoded.txs_count, 7);
        assert_eq!(decoded.cellbase_txs_count, 4);
        assert_eq!(decoded.first_seen_block, 100);
        assert_eq!(decoded.first_seen_tx_idx, 1);
        assert_eq!(decoded.last_activity_block, 500);
        assert_eq!(decoded.last_activity_tx_idx, 2);
    }

    #[test]
    fn decode_address_balance_refuses_the_hash_layout() {
        #[derive(Serialize)]
        struct HashLayout {
            balance: i128,
            used_capacity: i128,
            live_cells_count: i32,
            total_cells_count: i64,
            txs_count: i64,
            cellbase_txs_count: i64,
            first_seen_block: i64,
            first_seen_tx: Vec<u8>,
            last_activity_block: i64,
            last_activity_tx: Vec<u8>,
        }
        let old = bincode::serialize(&HashLayout {
            balance: 1,
            used_capacity: 1,
            live_cells_count: 1,
            total_cells_count: 1,
            txs_count: 1,
            cellbase_txs_count: 0,
            first_seen_block: 100,
            first_seen_tx: vec![0x01; 32],
            last_activity_block: 500,
            last_activity_tx: vec![0x02; 32],
        })
        .unwrap();
        let err = decode_address_balance(&[0xAA; 32], &old)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("re-sync required") && err.contains("aaaa"),
            "{err}"
        );
    }

    #[test]
    fn live_cell_summary_is_fixed_width_and_derives_total_from_partition() {
        let summary = LiveCellSummary {
            tip_block_number: 12_345_678,
            tip_block_hash: [0x42; 32],
            dao: 182_341,
            typed_non_dao: 2_639_044,
            plain: 5_600_552,
            data_bearing: 2_810_388,
        };

        summary.validate().unwrap();
        assert_eq!(summary.live_cells().unwrap(), 8_421_937);
        assert_eq!(std::mem::size_of::<LiveCellSummary>(), 72);
        assert_eq!(bincode::serialize(&summary).unwrap().len(), 72);
    }

    #[test]
    fn live_cell_summary_rejects_partition_and_sync_total_invariants() {
        let summary = LiveCellSummary {
            tip_block_number: 10,
            tip_block_hash: [0x10; 32],
            dao: 1,
            typed_non_dao: 2,
            plain: 3,
            data_bearing: 7,
        };
        assert!(summary
            .validate()
            .unwrap_err()
            .to_string()
            .contains("data-bearing count exceeds"));

        let summary = LiveCellSummary {
            data_bearing: 4,
            ..summary
        };
        assert!(summary
            .validate_against_sync_totals(8, 1)
            .unwrap_err()
            .to_string()
            .contains("disagrees with sync totals"));
        summary.validate_against_sync_totals(8, 2).unwrap();
    }

    #[test]
    fn test_sync_status_init_sync_start_sets_started_at_for_non_bulk() {
        let mut status = SyncStatus::default();
        status.init_sync_start(128, false);

        assert_eq!(status.sync_started_block, 128);
        assert!(status.sync_started_at.is_some());
    }

    /// `HourlyRetentionState` is persisted with bincode, which is positional:
    /// every field is always on the wire, so a serde field default can never
    /// apply to it. The layout is pinned field by field, and a row written
    /// without `round_in_progress_cutoff_hour` fails to decode instead of
    /// reading the field as absent.
    #[test]
    fn hourly_retention_state_bincode_layout_is_positional() {
        for in_progress in [None, Some(7i64)] {
            let state = HourlyRetentionState {
                policy_version: HOURLY_RETENTION_POLICY_VERSION,
                family: HourlyRetentionFamily::Mnft,
                executed_cutoff_hour: 42,
                round_in_progress_cutoff_hour: in_progress,
                cursor: Some(vec![9, 9]),
                round_started_at: 100,
                round_completed_at: None,
            };
            let mut expected = Vec::new();
            expected.extend(bincode::serialize(&state.policy_version).unwrap());
            expected.extend(bincode::serialize(&state.family).unwrap());
            expected.extend(bincode::serialize(&state.executed_cutoff_hour).unwrap());
            expected.extend(bincode::serialize(&state.round_in_progress_cutoff_hour).unwrap());
            expected.extend(bincode::serialize(&state.cursor).unwrap());
            expected.extend(bincode::serialize(&state.round_started_at).unwrap());
            expected.extend(bincode::serialize(&state.round_completed_at).unwrap());

            let bytes = bincode::serialize(&state).unwrap();
            assert_eq!(bytes, expected);
            assert_eq!(
                bincode::deserialize::<HourlyRetentionState>(&bytes).unwrap(),
                state
            );
        }

        let without_field = (
            HOURLY_RETENTION_POLICY_VERSION,
            HourlyRetentionFamily::Mnft,
            42i64,
            Some(vec![9u8, 9]),
            100i64,
            None::<i64>,
        );
        assert!(bincode::deserialize::<HourlyRetentionState>(
            &bincode::serialize(&without_field).unwrap()
        )
        .is_err());
    }

    // ---- LiveCellInfo v2: the `cells` payload codec ----

    const SECP256K1_BLAKE160_CODE_HASH: [u8; 32] = [
        0x9b, 0xd7, 0xe0, 0x6f, 0x3e, 0xcf, 0x4b, 0xe0, 0xf2, 0xfc, 0xd2, 0x18, 0x8b, 0x23, 0xf1,
        0xb9, 0xfc, 0xc8, 0x8e, 0x5d, 0x4b, 0x65, 0xa8, 0x63, 0x7b, 0x17, 0x72, 0x3b, 0xbd, 0xa3,
        0xcc, 0xe8,
    ];

    fn v2_cell(with_type: bool, with_udt: bool, with_data_hash: bool) -> LiveCellInfo {
        LiveCellInfo {
            capacity: 142_00000000,
            lock_code_hash: SECP256K1_BLAKE160_CODE_HASH,
            lock_hash_type: 1,
            lock_args: vec![0x0c; 20],
            type_code_hash: with_type.then_some([0x5e; 32]),
            type_hash_type: with_type.then_some(0),
            type_args: with_type.then(|| vec![0x3c; 32]),
            data_size: if with_udt { 16 } else { 0 },
            udt_amount: with_udt.then_some(1_000_000_000_000_000_000_000_000u128),
            data_hash: with_data_hash.then_some([0x44; 32]),
        }
    }

    /// 4(b): a cell's data hash as scripts reference it: zero for empty
    /// data, whatever the payload stores for it; the stored hash otherwise.
    #[test]
    fn script_data_hash_is_zero_for_empty_data_and_the_stored_hash_otherwise() {
        let mut empty = v2_cell(false, false, true);
        empty.data_size = 0;
        empty.data_hash = Some(ckb_hash::blake2b_256([]));
        assert_eq!(empty.script_data_hash(), Some([0; 32]));
        let mut code = v2_cell(false, false, true);
        code.data_size = 4;
        code.data_hash = Some([0x44; 32]);
        assert_eq!(code.script_data_hash(), Some([0x44; 32]));
        code.data_hash = None;
        assert_eq!(code.script_data_hash(), None);
    }

    #[test]
    fn live_cell_info_round_trips_with_and_without_type_udt_and_data_hash() {
        for with_type in [false, true] {
            for with_udt in [false, true] {
                for with_data_hash in [false, true] {
                    let cell = v2_cell(with_type, with_udt, with_data_hash);
                    let bytes = cell.encode().unwrap();
                    assert_eq!(
                        LiveCellInfo::decode(&bytes).unwrap(),
                        cell,
                        "type={with_type} udt={with_udt} data_hash={with_data_hash}"
                    );
                    assert_eq!(cell.encoded_len(), bytes.len());
                    let mut appended = vec![0xEE];
                    cell.encode_into(&mut appended).unwrap();
                    assert_eq!(&appended[1..], bytes.as_slice());
                }
            }
        }
    }

    #[test]
    fn decode_rejects_v1_truncated_and_padded_payloads_instead_of_defaulting() {
        let cell = v2_cell(true, true, true);
        let v1 = bincode::serialize(&v1_layout::LiveCellInfoV1::from_v2(&cell)).unwrap();
        let v2 = cell.encode().unwrap();
        // An old-layout payload missing its trailing field: v2 without `data_hash`.
        let truncated = &v2[..v2.len() - 33];
        let mut padded = v2.clone();
        padded.push(0);
        for (what, bytes) in [
            ("v1 payload", v1.as_slice()),
            ("payload missing its trailing field", truncated),
            ("payload with a trailing byte", padded.as_slice()),
        ] {
            let error = LiveCellInfo::decode(bytes).expect_err(what).to_string();
            assert!(
                error.contains(&format!("{} bytes", bytes.len())),
                "{what}: error names the byte length: {error}"
            );
        }
    }

    /// The one accessor every reader of the type script goes through: the
    /// whole script or none, never a partial one.
    #[test]
    fn type_script_is_the_whole_script_or_none() {
        let typed = v2_cell(true, false, true);
        let (code_hash, hash_type, args) = typed.type_script().unwrap();
        assert_eq!(code_hash, &[0x5e; 32]);
        assert_eq!(hash_type, 0);
        assert_eq!(args, [0x3c; 32].as_slice());
        assert_eq!(v2_cell(false, false, true).type_script(), None);
    }

    #[test]
    #[should_panic(expected = "LiveCellInfo type script is partial")]
    fn type_script_panics_on_a_partial_script_built_in_memory() {
        let mut partial = v2_cell(true, false, true);
        partial.type_args = None;
        let _ = partial.type_script();
    }

    /// The candA2 (`899f756e`) layout, which still stored the occupied
    /// capacity between `data_size` and `udt_amount`.
    #[derive(serde::Serialize)]
    struct LiveCellInfoWithStoredOccupied<'a> {
        capacity: i64,
        lock_code_hash: [u8; 32],
        lock_hash_type: i16,
        lock_args: &'a Vec<u8>,
        type_code_hash: Option<[u8; 32]>,
        type_hash_type: Option<i16>,
        type_args: &'a Option<Vec<u8>>,
        data_size: i32,
        occupied_capacity: i64,
        udt_amount: Option<u128>,
        data_hash: Option<[u8; 32]>,
    }

    /// A store written before the occupied capacity left the payload is not
    /// read as this layout: every shape fails to decode, naming its length.
    #[test]
    fn decode_rejects_payloads_that_still_store_the_occupied_capacity() {
        for with_type in [false, true] {
            for with_udt in [false, true] {
                let cell = v2_cell(with_type, with_udt, true);
                let bytes = cell_payload_codec()
                    .serialize(&LiveCellInfoWithStoredOccupied {
                        capacity: cell.capacity,
                        lock_code_hash: cell.lock_code_hash,
                        lock_hash_type: cell.lock_hash_type,
                        lock_args: &cell.lock_args,
                        type_code_hash: cell.type_code_hash,
                        type_hash_type: cell.type_hash_type,
                        type_args: &cell.type_args,
                        data_size: cell.data_size,
                        occupied_capacity: cell.occupied_capacity(),
                        udt_amount: cell.udt_amount,
                        data_hash: cell.data_hash,
                    })
                    .unwrap();
                assert_eq!(bytes.len(), cell.encode().unwrap().len() + 9);
                let error = LiveCellInfo::decode(&bytes)
                    .expect_err("a payload with a stored occupied capacity")
                    .to_string();
                assert!(
                    error.contains(&format!("{} bytes", bytes.len())),
                    "type={with_type} udt={with_udt}: {error}"
                );
            }
        }
    }

    /// The codec without the validation, to build the invalid bytes that only
    /// a corrupt store (or another writer) could hold.
    fn encode_unchecked(cell: &LiveCellInfo) -> Vec<u8> {
        cell_payload_codec()
            .serialize(&EncodeLiveCellInfo(cell))
            .unwrap()
    }

    /// Payloads the store must never hold: a type script with some but not
    /// all of its fields, a hash type that is not a byte, and a negative data
    /// size (the occupied capacity is derived from it).
    fn invalid_cells() -> Vec<(&'static str, LiveCellInfo)> {
        let mut no_args = v2_cell(true, false, true);
        no_args.type_args = None;
        let mut no_hash_type = v2_cell(true, false, true);
        no_hash_type.type_hash_type = None;
        let mut args_only = v2_cell(false, false, true);
        args_only.type_args = Some(vec![0x01]);
        let mut lock_257 = v2_cell(false, false, true);
        lock_257.lock_hash_type = 257;
        let mut type_257 = v2_cell(true, false, true);
        type_257.type_hash_type = Some(257);
        let mut negative_data = v2_cell(false, false, true);
        negative_data.data_size = -1;
        vec![
            ("type script is partial", no_args),
            ("type script is partial", no_hash_type),
            ("type script is partial", args_only),
            ("lock hash_type 257 is not a byte", lock_257),
            ("type hash_type 257 is not a byte", type_257),
            ("data_size -1 is negative", negative_data),
        ]
    }

    #[test]
    fn encode_refuses_every_payload_decode_refuses() {
        for (reason, cell) in invalid_cells() {
            let mut out = vec![0xEE];
            let error = cell.encode_into(&mut out).expect_err(reason).to_string();
            assert!(error.contains(reason), "{error}");
            assert_eq!(out, vec![0xEE], "{reason}: nothing appended");
            assert!(cell.encode().is_err(), "{reason}");
        }
    }

    #[test]
    fn decode_rejects_partial_type_scripts_and_non_byte_hash_types() {
        for (reason, cell) in invalid_cells() {
            let bytes = encode_unchecked(&cell);
            let error = LiveCellInfo::decode(&bytes).expect_err(reason).to_string();
            assert!(error.contains(reason), "{error}");
            assert!(error.contains(&format!("{} bytes", bytes.len())), "{error}");
        }
    }

    /// The derived hashes are the CKB script hashes of the stored fields:
    /// the secp256k1/blake160 lock with these args is mainnet lock hash
    /// 0xfc72c0f5… (also pinned by the API address tests), and a cell with
    /// no type script has no type script hash.
    #[test]
    fn script_hashes_are_derived_from_the_script_fields() {
        let mut cell = v2_cell(false, false, true);
        cell.lock_args = hex::decode("0ce4053321ee9cda31640bf38b32768b3fc4f2b3").unwrap();
        assert_eq!(
            hex::encode(cell.lock_script_hash()),
            "fc72c0f5d59f3191db00b946e0c28e398d954288f54e80f1460ea38a55e269d1"
        );
        assert_eq!(cell.type_script_hash(), None);
        let typed = v2_cell(true, true, true);
        assert_eq!(
            typed.type_script_hash(),
            Some(ckbadger_common::script_hash(&[0x5e; 32], 0, &[0x3c; 32]))
        );
    }
}

#[cfg(test)]
mod participant_model_tests {
    use super::*;

    /// One party: two whole lock hashes when equal, two prefixes when equal,
    /// a prefix and a whole lock hash when the prefix is its first 20 bytes;
    /// either order.
    #[test]
    fn is_same_party_matches_widths_by_their_common_prefix() {
        let h = [0xABu8; 32];
        let mut tail = h;
        tail[31] = 0x00; // the same first 20 bytes, another lock
        let mut p = [0u8; 20];
        p.copy_from_slice(&h[..20]);
        let mut q = p;
        q[19] ^= 1;
        let lock = ParticipantId::Lock;
        let prefix = ParticipantId::LockPrefix;
        assert!(lock(h).is_same_party(&lock(h)));
        assert!(
            !lock(h).is_same_party(&lock(tail)),
            "two whole hashes compare whole"
        );
        assert!(prefix(p).is_same_party(&prefix(p)));
        assert!(!prefix(p).is_same_party(&prefix(q)));
        assert!(prefix(p).is_same_party(&lock(h)));
        assert!(lock(h).is_same_party(&prefix(p)));
        assert!(
            prefix(p).is_same_party(&lock(tail)),
            "a prefix names any lock it begins"
        );
        assert!(!prefix(q).is_same_party(&lock(h)));
        assert!(!lock(h).is_same_party(&prefix(q)));
    }

    /// The first byte of a `.cell` name cell: the layout is the byte with its
    /// high bit cleared, and the high bit is the rest; nothing else.
    #[test]
    fn a_dotcell_first_byte_is_its_layout_and_its_high_bit() {
        for (byte, layout, high_bit) in [
            (0x03u8, 3u8, false),
            (0x04, 4, false),
            (0x83, 3, true),
            (0x84, 4, true),
            (0x05, 5, false),
            (0x80, 0, true),
            (0xff, 0x7f, true),
            (0x00, 0, false),
        ] {
            assert_eq!(dotcell_layout(byte), layout, "0x{byte:02x}");
            assert_eq!(dotcell_first_byte_high_bit(byte), high_bit, "0x{byte:02x}");
        }
    }

    #[test]
    fn participant_id_matches_full_hash_and_prefix() {
        let h = [0xABu8; 32];
        let mut other = h;
        other[31] = 0x00;
        assert!(ParticipantId::Lock(h).matches(&h));
        assert!(!ParticipantId::Lock(h).matches(&other));
        let mut p = [0u8; 20];
        p.copy_from_slice(&h[..20]);
        assert!(ParticipantId::LockPrefix(p).matches(&h));
        assert!(ParticipantId::LockPrefix(p).matches(&other)); // 只比前 20 字节
        let mut q = p;
        q[0] ^= 1;
        assert!(!ParticipantId::LockPrefix(q).matches(&h));
    }

    #[test]
    fn participant_id_sorts_lock_before_prefix_then_bytes() {
        let a = ParticipantId::Lock([0xFF; 32]);
        let b = ParticipantId::LockPrefix([0x00; 20]);
        let c = ParticipantId::Lock([0x01; 32]);
        let mut v = vec![b, a, c];
        v.sort();
        assert_eq!(v, vec![c, a, b]);
    }

    #[test]
    fn participant_delta_bincode_roundtrip_and_size() {
        let lock = ParticipantDelta {
            id: ParticipantId::Lock([0x11; 32]),
            ckb_delta: -5,
            used_delta: 0,
            item_deltas: vec![],
            tags: TAG_IDENTITY,
            roles: participant_roles::OWNER_FROM,
        };
        let bytes = bincode::serialize(&lock).unwrap();
        // 4 (variant u32) + 32 + 16 (i128) + 8 (i64) + 8 (空 Vec 长度) + 2 (u16) + 1 (u8) = 71
        assert_eq!(
            bytes.len(),
            71,
            "Lock 参与方序列化大小必须比旧 40 字节 Vec 版小"
        );
        let back: ParticipantDelta = bincode::deserialize(&bytes).unwrap();
        assert_eq!(back.id, lock.id);
        assert_eq!(back.roles, lock.roles);
        let prefix = ParticipantDelta {
            id: ParticipantId::LockPrefix([0x22; 20]),
            ..lock.clone()
        };
        let back: ParticipantDelta =
            bincode::deserialize(&bincode::serialize(&prefix).unwrap()).unwrap();
        assert_eq!(back.id, ParticipantId::LockPrefix([0x22; 20]));
    }

    /// The tx-type byte of an `AddrTxValue` has a closed domain. A byte outside
    /// it is corruption and must fail where the row is read — it used to decode
    /// fine and render as "transfer". The wire layout stays the plain
    /// `(capacity_change: i64, flags: u8, tags: u16)` tuple, so this changes no
    /// stored byte.
    #[test]
    fn addr_tx_value_tx_type_domain_is_closed() {
        let labels = [
            (0u8, "received"),
            (1, "sent"),
            (2, "internal"),
            (3, "transfer"),
            (4, "named"),
        ];
        for (byte, label) in labels {
            let raw = bincode::serialize(&(-5i64, byte, 0x0102u16)).unwrap();
            let value: AddrTxValue = bincode::deserialize(&raw)
                .unwrap_or_else(|e| panic!("tx type {byte} must decode: {e}"));
            assert_eq!(value.tx_type_str(), label);
            assert_eq!(value.capacity_change, -5);
            assert_eq!(value.tags, 0x0102);
            assert_eq!(bincode::serialize(&value).unwrap(), raw, "{label}");
        }
        for byte in [5u8, 9, 0xFF] {
            let raw = bincode::serialize(&(0i64, byte, 0u16)).unwrap();
            let err = bincode::deserialize::<AddrTxValue>(&raw)
                .expect_err("an out-of-domain tx type must not decode");
            assert!(err.to_string().contains(&byte.to_string()), "{err}");
        }
    }

    #[test]
    fn addr_tx_value_named_party_has_its_own_tx_type() {
        let v = AddrTxValue::new(0, false, false, TAG_IDENTITY);
        assert_eq!(v.flags, AddrTxValue::TX_TYPE_NAMED);
        assert_eq!(v.tx_type_str(), "named");
        // 既有三种不受影响
        assert_eq!(
            AddrTxValue::new(1, false, true, 0).tx_type_str(),
            "received"
        );
        assert_eq!(AddrTxValue::new(-1, true, false, 0).tx_type_str(), "sent");
        assert_eq!(AddrTxValue::new(0, true, true, 0).tx_type_str(), "internal");
    }
}
