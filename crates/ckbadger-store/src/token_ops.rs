//! Token operations.

use std::collections::HashMap;

use ckbadger_common::TokenBalance;
use rocksdb::IteratorMode;

use crate::keys;
use crate::store::CkbadgerStore;
use crate::types::{
    AssetAction, TokenActivityEntry, TokenActivityTransfer, TokenDailyDelta, TokenInfo,
    TokenTransferRecord,
};

use crate::bytes_to_hex;

fn decode_token_holder_entry(
    type_hash: &[u8],
    key: &[u8],
    value: &[u8],
    operation: &str,
) -> anyhow::Result<(Vec<u8>, TokenBalance)> {
    if key.len() != 64 {
        anyhow::bail!(
            "token_holders key must be 64 bytes in {}: type_hash=0x{}, key=0x{}, key_len={}",
            operation,
            bytes_to_hex(type_hash),
            bytes_to_hex(key),
            key.len()
        );
    }
    let balance = TokenBalance::from_be_bytes(value).map_err(|err| {
        anyhow::anyhow!(
            "invalid token_holders balance in {}: type_hash=0x{}, lock_hash=0x{}, value_len={}, error={}",
            operation,
            bytes_to_hex(type_hash),
            bytes_to_hex(&key[32..64]),
            value.len(),
            err
        )
    })?;
    Ok((key[32..64].to_vec(), balance))
}

/// A token's live cell count from its daily rows (date order): the running
/// sum of `live_cells_delta`. The ONE count every reader uses (the token
/// detail and list rows). A running count below zero means a day consumed
/// cells the token never had — a write-path bug, reported with the token and
/// the day, never clamped.
pub fn token_live_cells_from_daily(
    type_hash: &[u8],
    deltas: &[(u32, TokenDailyDelta)],
) -> anyhow::Result<i64> {
    let mut live_cells = 0i64;
    for (date, delta) in deltas {
        live_cells = live_cells
            .checked_add(delta.live_cells_delta)
            .filter(|count| *count >= 0)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "token live cell count leaves 0..=i64::MAX: type_hash=0x{}, date={}, before={}, delta={}",
                    bytes_to_hex(type_hash),
                    date,
                    live_cells,
                    delta.live_cells_delta
                )
            })?;
    }
    Ok(live_cells)
}

#[derive(Debug, Clone)]
pub struct TokenDailyValidationError {
    pub type_hash: Vec<u8>,
    pub date_yyyymmdd: u32,
    pub owned_capacity: i128,
    pub owned_knowledge: i128,
    pub capacity_delta: i128,
    pub used_delta: i128,
    /// The row's transaction count; a row with none is invalid by itself.
    pub tx_count: u64,
    /// The token's supply after this row (`Σ minted - burned` through it);
    /// `None` when this row's burns exceed the supply before it.
    pub supply_after: Option<ckbadger_common::TokenBalance>,
    /// The token's live cell count after this row (`Σ live_cells_delta`);
    /// `None` when it overflows. A negative count is invalid.
    pub live_cells_after: Option<i64>,
}

impl CkbadgerStore {
    pub fn get_token(&self, type_hash: &[u8]) -> anyhow::Result<Option<TokenInfo>> {
        match self.get_cf(self.cf_tokens(), type_hash)? {
            Some(value) => Ok(Some(bincode::deserialize(&value)?)),
            None => Ok(None),
        }
    }

    /// Batch-fetch multiple tokens by type_script_hash in a single RocksDB multi_get.
    pub fn get_tokens_batch(
        &self,
        type_hashes: &[Vec<u8>],
    ) -> anyhow::Result<Vec<(Vec<u8>, Option<TokenInfo>)>> {
        if type_hashes.is_empty() {
            return Ok(Vec::new());
        }
        let cf = self.cf_tokens();
        let cf_keys: Vec<(&rocksdb::ColumnFamily, &[u8])> =
            type_hashes.iter().map(|h| (cf, h.as_slice())).collect();
        let values = self.multi_get_cf(cf_keys);
        let mut result = Vec::with_capacity(type_hashes.len());
        for (hash, value_result) in type_hashes.iter().zip(values) {
            let info = match value_result {
                Ok(Some(value)) => Some(bincode::deserialize::<TokenInfo>(&value).map_err(
                    |e| {
                        anyhow::anyhow!(
                            "failed to deserialize token info in get_tokens_batch: type_hash=0x{}, error={}",
                            bytes_to_hex(hash),
                            e
                        )
                    },
                )?),
                Ok(None) => None,
                Err(e) => {
                    return Err(anyhow::anyhow!(
                        "rocksdb multi_get failed in get_tokens_batch: type_hash=0x{}, error={}",
                        bytes_to_hex(hash),
                        e
                    ));
                }
            };
            result.push((hash.clone(), info));
        }
        Ok(result)
    }

    pub fn put_token_direct(&self, type_hash: &[u8], info: &TokenInfo) -> anyhow::Result<()> {
        let value = bincode::serialize(info)?;
        self.put_cf(self.cf_tokens(), type_hash, &value)
    }

    /// The curated label of the token `type_hash`, if label import stored one.
    pub fn get_token_label(
        &self,
        type_hash: &[u8],
    ) -> anyhow::Result<Option<crate::types::TokenLabel>> {
        match self.get_cf(self.cf_token_labels(), type_hash)? {
            Some(value) => Ok(Some(bincode::deserialize(&value).map_err(|e| {
                anyhow::anyhow!(
                    "corrupt token label row: type_hash=0x{}, error={}",
                    bytes_to_hex(type_hash),
                    e
                )
            })?)),
            None => Ok(None),
        }
    }

    /// The curated labels of `type_hashes`, in their order, in one
    /// `multi_get`.
    pub fn get_token_labels_batch(
        &self,
        type_hashes: &[Vec<u8>],
    ) -> anyhow::Result<Vec<Option<crate::types::TokenLabel>>> {
        if type_hashes.is_empty() {
            return Ok(Vec::new());
        }
        let cf = self.cf_token_labels();
        let cf_keys: Vec<(&rocksdb::ColumnFamily, &[u8])> =
            type_hashes.iter().map(|h| (cf, h.as_slice())).collect();
        let values = self.multi_get_cf(cf_keys);
        type_hashes
            .iter()
            .zip(values)
            .map(|(hash, value)| match value {
                Ok(Some(value)) => Ok(Some(bincode::deserialize(&value).map_err(|e| {
                    anyhow::anyhow!(
                        "corrupt token label row: type_hash=0x{}, error={}",
                        bytes_to_hex(hash),
                        e
                    )
                })?)),
                Ok(None) => Ok(None),
                Err(e) => Err(anyhow::anyhow!(
                    "rocksdb multi_get failed reading token labels: type_hash=0x{}, error={}",
                    bytes_to_hex(hash),
                    e
                )),
            })
            .collect()
    }

    /// Every stored token label by type script hash, in key order: one scan of
    /// the few curated labels (the API joins them to a list of token rows,
    /// resync fix round 2, B).
    pub fn list_token_labels(&self) -> anyhow::Result<Vec<(Vec<u8>, crate::types::TokenLabel)>> {
        self.iterator_cf(self.cf_token_labels(), rocksdb::IteratorMode::Start)
            .map(|item| {
                let (key, value) =
                    item.map_err(|e| anyhow::anyhow!("failed to iterate token labels: {e}"))?;
                let label = bincode::deserialize(&value).map_err(|e| {
                    anyhow::anyhow!(
                        "corrupt token label row: type_hash=0x{}, error={}",
                        bytes_to_hex(&key),
                        e
                    )
                })?;
                Ok((key.to_vec(), label))
            })
            .collect()
    }

    /// Every stored token label's type script hash (label import's preflight).
    pub fn list_token_label_hashes(&self) -> anyhow::Result<Vec<Vec<u8>>> {
        self.iterator_cf(self.cf_token_labels(), rocksdb::IteratorMode::Start)
            .map(|item| {
                item.map(|(key, _)| key.to_vec())
                    .map_err(|e| anyhow::anyhow!("failed to iterate token labels: {e}"))
            })
            .collect()
    }

    /// Label import's write of one token label (`CF_TOKEN_LABELS`, domain
    /// store, outside the journal: label import is its only writer).
    pub fn put_token_label_direct(
        &self,
        type_hash: &[u8],
        label: &crate::types::TokenLabel,
    ) -> anyhow::Result<()> {
        self.put_cf(
            self.cf_token_labels(),
            type_hash,
            &bincode::serialize(label)?,
        )
    }

    /// Label import's delete of a token label no metadata entry carries any
    /// more.
    pub fn delete_token_label_direct(&self, type_hash: &[u8]) -> anyhow::Result<()> {
        self.delete_cf(self.cf_token_labels(), type_hash)
    }

    /// List all tokens.
    pub fn list_tokens(&self) -> anyhow::Result<Vec<(Vec<u8>, TokenInfo)>> {
        let iter = self.iterator_cf(self.cf_tokens(), rocksdb::IteratorMode::Start);
        let mut results = Vec::new();

        for item in iter {
            let (key, value) = item
                .map_err(|e| anyhow::anyhow!("failed to iterate tokens in list_tokens: {}", e))?;
            let info: TokenInfo = bincode::deserialize(&value).map_err(|e| {
                anyhow::anyhow!(
                    "failed to deserialize token info in list_tokens: type_hash=0x{}, error={}",
                    bytes_to_hex(&key),
                    e
                )
            })?;
            results.push((key.to_vec(), info));
        }
        Ok(results)
    }

    /// Get token holder balance.
    pub fn get_token_holder_balance(
        &self,
        type_hash: &[u8],
        lock_hash: &[u8],
    ) -> anyhow::Result<Option<TokenBalance>> {
        let key = keys::encode_token_holder_key(type_hash, lock_hash);
        match self.get_cf(self.cf_token_holders(), &key)? {
            Some(value) => TokenBalance::from_be_bytes(&value)
                .map(Some)
                .map_err(|err| {
                    anyhow::anyhow!(
                        "invalid token_holders balance in get_token_holder_balance: type_hash=0x{}, lock_hash=0x{}, value_len={}, error={}",
                        bytes_to_hex(type_hash),
                        bytes_to_hex(lock_hash),
                        value.len(),
                        err
                    )
                }),
            None => Ok(None),
        }
    }

    /// Get total transfer count for a token from the stats CF.
    pub fn get_token_transfers_count(&self, type_hash: &[u8]) -> anyhow::Result<i64> {
        let key = keys::encode_token_transfers_key(type_hash);
        match self.get_cf(self.cf_stats_token(), &key)? {
            Some(value) if value.len() == 8 => {
                Ok(i64::from_le_bytes(value[..8].try_into().unwrap()))
            }
            Some(value) => anyhow::bail!(
                "stats_token: corrupt transfers_count value length {} (expected 8) for type_hash=0x{}",
                value.len(),
                bytes_to_hex(type_hash)
            ),
            None => Ok(0),
        }
    }

    /// Get 24h transfer count for a token by summing recent hourly buckets.
    pub fn get_token_24h_transfers(&self, type_hash: &[u8], now_ms: i64) -> anyhow::Result<i64> {
        let current_hour = now_ms / 3_600_000;
        let cutoff_hour = current_hour - 24;
        let prefix = keys::encode_token_hourly_prefix(type_hash);
        let iter = self.prefix_iterator_cf(self.cf_stats_token(), &prefix);
        let mut total: i64 = 0;

        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate stats_token in get_token_24h_transfers: {}",
                    e
                )
            })?;
            if !key.starts_with(&prefix) {
                break;
            }
            // Key: prefix(1B) + type_hash(32B) + hour_bucket(8B) = 41 bytes
            if key.len() == 41 && value.len() == 8 {
                let hour = i64::from_be_bytes(key[33..41].try_into().unwrap());
                if hour > cutoff_hour {
                    total += i64::from_le_bytes(value[..8].try_into().unwrap());
                }
            }
        }
        Ok(total)
    }

    pub fn get_token_daily_delta(
        &self,
        type_hash: &[u8],
        date_yyyymmdd: u32,
    ) -> anyhow::Result<Option<TokenDailyDelta>> {
        let key = keys::encode_token_daily_key(type_hash, date_yyyymmdd);
        match self.get_cf(self.cf_stats_token(), &key)? {
            Some(value) => Ok(Some(bincode::deserialize(&value)?)),
            None => Ok(None),
        }
    }

    pub fn put_token_daily_delta(
        &self,
        type_hash: &[u8],
        date_yyyymmdd: u32,
        delta: &TokenDailyDelta,
    ) -> anyhow::Result<()> {
        let key = keys::encode_token_daily_key(type_hash, date_yyyymmdd);
        let value = bincode::serialize(delta)?;
        self.put_cf(self.cf_stats_token(), &key, &value)
    }

    pub fn list_token_daily_deltas(
        &self,
        type_hash: &[u8],
    ) -> anyhow::Result<Vec<(u32, TokenDailyDelta)>> {
        self.list_token_daily_deltas_in_range(type_hash, None, None)
    }

    /// The token's live cell count: its persisted daily rows folded by
    /// [`token_live_cells_from_daily`]. Reads O(days) rows, never a cell.
    pub fn token_live_cells_count(&self, type_hash: &[u8]) -> anyhow::Result<i64> {
        token_live_cells_from_daily(type_hash, &self.list_token_daily_deltas(type_hash)?)
    }

    pub fn list_token_daily_deltas_in_range(
        &self,
        type_hash: &[u8],
        from_date_yyyymmdd: Option<u32>,
        to_date_yyyymmdd: Option<u32>,
    ) -> anyhow::Result<Vec<(u32, TokenDailyDelta)>> {
        let prefix = keys::encode_token_daily_prefix(type_hash);
        let start_key =
            keys::encode_token_daily_key(type_hash, from_date_yyyymmdd.unwrap_or(u32::MIN));
        let iter = self.iterator_cf(
            self.cf_stats_token(),
            rocksdb::IteratorMode::From(&start_key, rocksdb::Direction::Forward),
        );
        let mut results = Vec::new();

        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate stats_token in list_token_daily_deltas_in_range: {}",
                    e
                )
            })?;
            if !key.starts_with(&prefix) {
                break;
            }
            if key.len() != keys::TOKEN_DAILY_KEY_SIZE {
                continue;
            }
            let (_, date) = keys::decode_token_daily_key(&key);
            if let Some(to_date) = to_date_yyyymmdd {
                if date > to_date {
                    break;
                }
            }
            let delta: TokenDailyDelta = bincode::deserialize(&value).map_err(|e| {
                anyhow::anyhow!(
                    "failed to deserialize token daily delta in list_token_daily_deltas_in_range: type_hash=0x{}, date={}, error={}",
                    bytes_to_hex(type_hash),
                    date,
                    e
                )
            })?;
            results.push((date, delta));
        }

        Ok(results)
    }

    /// Return the first invalid token daily accumulation (if any).
    ///
    /// Validity checks are applied in per-token date order:
    /// - running live capacity must be >= 0
    /// - running live used capacity must be >= 0
    /// - running live used capacity must be <= running live capacity
    /// - every row counts at least one transaction (`tx_count >= 1`)
    pub fn find_first_invalid_token_daily_delta(
        &self,
    ) -> anyhow::Result<Option<TokenDailyValidationError>> {
        let start = [keys::STATS_PREFIX_TOKEN_DAILY];
        let iter = self.iterator_cf(
            self.cf_stats_token(),
            IteratorMode::From(&start, rocksdb::Direction::Forward),
        );

        let mut current_type_hash: Option<Vec<u8>> = None;
        let mut owned_capacity: i128 = 0;
        let mut owned_knowledge: i128 = 0;
        let mut supply = ckbadger_common::TokenBalance::zero();
        let mut live_cells: i64 = 0;

        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate stats_token in find_first_invalid_token_daily_delta: {}",
                    e
                )
            })?;
            if key.first().copied() != Some(keys::STATS_PREFIX_TOKEN_DAILY) {
                break;
            }
            if key.len() != keys::TOKEN_DAILY_KEY_SIZE {
                anyhow::bail!(
                    "invalid token daily key length while validating token daily deltas: key_len={}, key=0x{}",
                    key.len(),
                    bytes_to_hex(&key)
                );
            }

            let (type_hash, date_yyyymmdd) = keys::decode_token_daily_key(&key);
            let delta: TokenDailyDelta = bincode::deserialize(&value).map_err(|e| {
                anyhow::anyhow!(
                    "failed to deserialize token daily delta while validating: type_hash=0x{}, date={}, error={}",
                    bytes_to_hex(&type_hash),
                    date_yyyymmdd,
                    e
                )
            })?;

            if current_type_hash.as_ref() != Some(&type_hash) {
                current_type_hash = Some(type_hash.clone());
                owned_capacity = 0;
                owned_knowledge = 0;
                supply = ckbadger_common::TokenBalance::zero();
                live_cells = 0;
            }
            let live_cells_after = live_cells.checked_add(delta.live_cells_delta);

            owned_capacity = owned_capacity
                .checked_add(delta.owned_capacity_delta)
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "token daily validation overflow on capacity: type_hash=0x{}, date={}, current={}, delta={}",
                        bytes_to_hex(&type_hash),
                        date_yyyymmdd,
                        owned_capacity,
                        delta.owned_capacity_delta
                    )
                })?;
            owned_knowledge = owned_knowledge
                .checked_add(delta.owned_knowledge_delta)
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "token daily validation overflow on used capacity: type_hash=0x{}, date={}, current={}, delta={}",
                        bytes_to_hex(&type_hash),
                        date_yyyymmdd,
                        owned_knowledge,
                        delta.owned_knowledge_delta
                    )
                })?;

            let supply_after = delta.apply_supply(&supply).map_err(|e| {
                anyhow::anyhow!(
                    "token daily validation overflow on supply: type_hash=0x{}, date={}, {e}",
                    bytes_to_hex(&type_hash),
                    date_yyyymmdd,
                )
            })?;
            if delta.tx_count == 0
                || owned_capacity < 0
                || owned_knowledge < 0
                || owned_knowledge > owned_capacity
                || supply_after.is_none()
                || (delta.mint_count == 0) != delta.minted.is_zero()
                || (delta.burn_count == 0) != delta.burned.is_zero()
                || delta.transfer_tx_count > delta.tx_count
                || (delta.transfer_tx_count == 0 && (delta.mint_count > 0 || delta.burn_count > 0))
                || live_cells_after.is_none_or(|count| count < 0)
            {
                return Ok(Some(TokenDailyValidationError {
                    type_hash,
                    date_yyyymmdd,
                    owned_capacity,
                    owned_knowledge,
                    capacity_delta: delta.owned_capacity_delta,
                    used_delta: delta.owned_knowledge_delta,
                    tx_count: delta.tx_count,
                    supply_after,
                    live_cells_after,
                }));
            }
            supply = supply_after.expect("checked above");
            live_cells = live_cells_after.expect("checked above");
        }

        Ok(None)
    }

    /// Scan ALL hourly transfer entries in one pass and group by type_hash.
    /// Returns a map of type_hash → 24h transfer count.
    /// Much faster than calling `get_token_24h_transfers` per-token (N+1).
    pub fn scan_all_token_24h_transfers(
        &self,
        now_ms: i64,
    ) -> anyhow::Result<HashMap<Vec<u8>, i64>> {
        let current_hour = now_ms / 3_600_000;
        let cutoff_hour = current_hour - 24;

        // Scan all entries with the TOKEN_HOURLY prefix (0x0A)
        let prefix = [keys::STATS_PREFIX_TOKEN_HOURLY];
        let iter = self.prefix_iterator_cf(self.cf_stats_token(), &prefix);
        let mut result: HashMap<Vec<u8>, i64> = HashMap::new();

        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate stats_token in scan_all_token_24h_transfers: {}",
                    e
                )
            })?;
            if key.first() != Some(&keys::STATS_PREFIX_TOKEN_HOURLY) {
                break;
            }
            // Key: prefix(1B) + type_hash(32B) + hour_bucket(8B) = 41 bytes
            if key.len() == 41 && value.len() == 8 {
                let hour = i64::from_be_bytes(key[33..41].try_into().unwrap());
                if hour > cutoff_hour {
                    let type_hash = key[1..33].to_vec();
                    let count = i64::from_le_bytes(value[..8].try_into().unwrap());
                    *result.entry(type_hash).or_insert(0) += count;
                }
            }
        }

        Ok(result)
    }

    /// Scan ALL spore hourly transfer entries in one pass and group by cluster_id.
    /// Returns a map of cluster_id → 24h transfer count.
    pub fn scan_all_spore_24h_transfers(
        &self,
        now_ms: i64,
    ) -> anyhow::Result<HashMap<Vec<u8>, i64>> {
        let current_hour = now_ms / 3_600_000;
        let cutoff_hour = current_hour - 24;

        let prefix = [keys::STATS_PREFIX_SPORE_HOURLY];
        let iter = self.prefix_iterator_cf(self.cf_stats_spore(), &prefix);
        let mut result: HashMap<Vec<u8>, i64> = HashMap::new();

        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate stats_spore in scan_all_spore_24h_transfers: {}",
                    e
                )
            })?;
            if key.first() != Some(&keys::STATS_PREFIX_SPORE_HOURLY) {
                break;
            }
            if key.len() == 41 && value.len() == 8 {
                let hour = i64::from_be_bytes(key[33..41].try_into().unwrap());
                if hour > cutoff_hour {
                    let cluster_id = key[1..33].to_vec();
                    let count = i64::from_le_bytes(value[..8].try_into().unwrap());
                    *result.entry(cluster_id).or_insert(0) += count;
                }
            }
        }

        Ok(result)
    }

    /// Scan ALL object hourly transfer entries in one pass and group by collection_id.
    /// Returns a map of collection_id → 24h transfer count.
    pub fn scan_all_object_24h_transfers(
        &self,
        now_ms: i64,
    ) -> anyhow::Result<HashMap<Vec<u8>, i64>> {
        let current_hour = now_ms / 3_600_000;
        let cutoff_hour = current_hour - 24;

        let prefix = [keys::STATS_PREFIX_OBJECT_HOURLY];
        let iter = self.prefix_iterator_cf(self.cf_stats_mnft(), &prefix);
        let mut result: HashMap<Vec<u8>, i64> = HashMap::new();

        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate stats_mnft in scan_all_object_24h_transfers: {}",
                    e
                )
            })?;
            if key.first() != Some(&keys::STATS_PREFIX_OBJECT_HOURLY) {
                break;
            }
            if key.len() == 41 && value.len() == 8 {
                let hour = i64::from_be_bytes(key[33..41].try_into().unwrap());
                if hour > cutoff_hour {
                    let collection_id = key[1..33].to_vec();
                    let count = i64::from_le_bytes(value[..8].try_into().unwrap());
                    *result.entry(collection_id).or_insert(0) += count;
                }
            }
        }

        Ok(result)
    }

    /// List transfers for a token, newest first.
    ///
    /// Optionally start after the given `(block_num, tx_idx)` cursor.
    /// Returns `(block_num, tx_idx, record)` tuples for cursor construction.
    pub fn list_token_transfers(
        &self,
        type_hash: &[u8],
        limit: usize,
        cursor: Option<(i64, i32)>,
    ) -> anyhow::Result<Vec<(i64, i32, TokenTransferRecord)>> {
        if type_hash.len() != 32 {
            anyhow::bail!(
                "list_token_transfers expects 32-byte type_hash, got {} bytes",
                type_hash.len()
            );
        }
        if limit == 0 {
            return Ok(Vec::new());
        }

        let prefix = &type_hash[..32];

        // For cursor: seek to the cursor key and skip that exact row.
        // For no cursor: start from the type_hash prefix (newest first due to desc key).
        let start_key = match cursor {
            Some((block_num, tx_idx)) => {
                keys::encode_token_transfer_key(type_hash, block_num, tx_idx)
            }
            None => prefix.to_vec(),
        };

        let iter = self.iterator_cf(
            self.cf_token_transfers(),
            rocksdb::IteratorMode::From(&start_key, rocksdb::Direction::Forward),
        );

        let mut results = Vec::new();
        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate token_transfers in list_token_transfers: {}",
                    e
                )
            })?;
            if !key.starts_with(prefix) {
                break;
            }
            if key.len() == 44 {
                if cursor.is_some() && key.as_ref() == start_key.as_slice() {
                    continue;
                }
                let (block_num, tx_idx) = keys::decode_token_transfer_key(&key)?;
                let record = TokenTransferRecord::decode_stored(&key, &value)?;
                results.push((block_num, tx_idx, record));
                if results.len() >= limit {
                    break;
                }
            }
        }
        Ok(results)
    }

    /// List token activities grouped by transaction.
    ///
    /// Iterates `cf_token_transfers()` and groups consecutive records sharing the same
    /// `tx_hash` into a single `TokenActivityEntry`.  Returns `(block_num, entry_idx, entry)`
    /// where `entry_idx` is the *last* record's key index within the group — suitable as
    /// the cursor for the next page.
    pub fn list_token_activities(
        &self,
        type_hash: &[u8],
        limit: usize,
        cursor: Option<(i64, i32)>,
    ) -> anyhow::Result<Vec<(i64, i32, TokenActivityEntry)>> {
        if type_hash.len() != 32 {
            anyhow::bail!(
                "list_token_activities expects 32-byte type_hash, got {} bytes",
                type_hash.len()
            );
        }
        if limit == 0 {
            return Ok(Vec::new());
        }

        let prefix = &type_hash[..32];

        let start_key = match cursor {
            Some((block_num, tx_idx)) => {
                keys::encode_token_transfer_key(type_hash, block_num, tx_idx)
            }
            None => prefix.to_vec(),
        };

        let iter = self.iterator_cf(
            self.cf_token_transfers(),
            rocksdb::IteratorMode::From(&start_key, rocksdb::Direction::Forward),
        );

        let mut results: Vec<(i64, i32, TokenActivityEntry)> = Vec::new();

        // Current group state
        let mut current_tx_hash: Option<Vec<u8>> = None;
        let mut current_block_number: i64 = 0;
        let mut current_timestamp_ms: i64 = 0;
        let mut current_transfers: Vec<TokenActivityTransfer> = Vec::new();
        let mut current_last_idx: i32 = 0;

        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate token_transfers in list_token_activities: {}",
                    e
                )
            })?;
            if !key.starts_with(prefix) {
                break;
            }
            if key.len() != 44 {
                continue;
            }
            if cursor.is_some() && key.as_ref() == start_key.as_slice() {
                continue;
            }

            let (block_num, tx_idx) = keys::decode_token_transfer_key(&key)?;
            let record = TokenTransferRecord::decode_stored(&key, &value)?;

            if let Some(ref prev_tx_hash) = current_tx_hash {
                if record.tx_hash != *prev_tx_hash {
                    // Finalize the previous group
                    let entry = Self::finalize_activity_group(
                        current_tx_hash.take().unwrap(),
                        current_block_number,
                        current_timestamp_ms,
                        std::mem::take(&mut current_transfers),
                    );
                    results.push((current_block_number, current_last_idx, entry));

                    if results.len() >= limit {
                        // Don't start a new group; we have enough
                        return Ok(results);
                    }
                }
            }

            // Add to current group (or start new group)
            if current_tx_hash.is_none() {
                current_tx_hash = Some(record.tx_hash.clone());
                current_block_number = block_num;
                current_timestamp_ms = record.timestamp;
            }

            current_transfers.push(TokenActivityTransfer {
                from_lock_hash: record.from_lock_hash,
                to_lock_hash: record.to_lock_hash,
                amount: record.amount,
                is_mint: record.is_mint,
                is_burn: record.is_burn,
            });
            current_last_idx = tx_idx;
        }

        // Finalize the last group
        if let Some(tx_hash) = current_tx_hash.take() {
            let entry = Self::finalize_activity_group(
                tx_hash,
                current_block_number,
                current_timestamp_ms,
                std::mem::take(&mut current_transfers),
            );
            results.push((current_block_number, current_last_idx, entry));
        }

        Ok(results)
    }

    fn finalize_activity_group(
        tx_hash: Vec<u8>,
        block_number: i64,
        timestamp_ms: i64,
        transfers: Vec<TokenActivityTransfer>,
    ) -> TokenActivityEntry {
        let mut actions = Vec::new();
        let mut has_mint = false;
        let mut has_burn = false;
        let mut has_transfer = false;
        for t in &transfers {
            if t.is_mint && !has_mint {
                actions.push(AssetAction::Mint);
                has_mint = true;
            } else if t.is_burn && !has_burn {
                actions.push(AssetAction::Burn);
                has_burn = true;
            } else if !t.is_mint && !t.is_burn && !has_transfer {
                actions.push(AssetAction::Transfer);
                has_transfer = true;
            }
        }
        TokenActivityEntry {
            tx_hash,
            block_number,
            timestamp_ms,
            actions,
            transfers,
        }
    }

    /// Count holders through the canonical holder-aggregate calculation path.
    pub fn count_token_holders(&self, type_hash: &[u8]) -> anyhow::Result<i64> {
        Ok(self.aggregate_token_holder_stats(type_hash)?.0)
    }

    /// Aggregate live holder count and total live supply for a token from `token_holders`.
    ///
    /// This derives correctness-critical read data from the holder source of truth
    /// instead of trusting any cached aggregate embedded in `TokenInfo`.
    pub fn aggregate_token_holder_stats(
        &self,
        type_hash: &[u8],
    ) -> anyhow::Result<(i64, TokenBalance)> {
        let iter = self.prefix_iterator_cf(self.cf_token_holders(), type_hash);
        let mut holders_count: i64 = 0;
        let mut total_supply = TokenBalance::zero();

        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate token_holders in aggregate_token_holder_stats: {}",
                    e
                )
            })?;
            if !key.starts_with(type_hash) {
                break;
            }
            let (lock_hash, balance) =
                decode_token_holder_entry(type_hash, &key, &value, "aggregate_token_holder_stats")?;
            if balance.is_zero() {
                continue;
            }

            holders_count = holders_count.checked_add(1).ok_or_else(|| {
                anyhow::anyhow!(
                    "token holders_count overflow in aggregate_token_holder_stats: type_hash=0x{}",
                    bytes_to_hex(type_hash)
                )
            })?;
            total_supply = total_supply.checked_add(&balance).ok_or_else(|| {
                anyhow::anyhow!(
                    "token total_supply overflow in aggregate_token_holder_stats: type_hash=0x{}, lock_hash=0x{}, current_total={}, balance={}",
                    bytes_to_hex(type_hash),
                    bytes_to_hex(&lock_hash),
                    total_supply,
                    balance
                )
            })?;
        }

        Ok((holders_count, total_supply))
    }

    /// List holders for a token (prefix scan by type_hash).
    ///
    /// Returns `(lock_hash, balance)` pairs, limited to `limit` results.
    pub fn list_token_holders(
        &self,
        type_hash: &[u8],
        limit: usize,
    ) -> anyhow::Result<Vec<(Vec<u8>, TokenBalance)>> {
        let iter = self.prefix_iterator_cf(self.cf_token_holders(), type_hash);
        let mut results = Vec::new();

        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate token_holders in list_token_holders: {}",
                    e
                )
            })?;
            if !key.starts_with(type_hash) {
                break;
            }
            let (lock_hash, balance) =
                decode_token_holder_entry(type_hash, &key, &value, "list_token_holders")?;
            results.push((lock_hash, balance));
            if results.len() >= limit {
                break;
            }
        }
        Ok(results)
    }

    /// List holders for a token ordered by balance DESC, lock_hash ASC.
    ///
    /// Optionally start after the given `(balance, lock_hash)` cursor.
    pub fn list_token_holders_by_balance(
        &self,
        type_hash: &[u8],
        limit: usize,
        cursor: Option<(TokenBalance, Vec<u8>)>,
    ) -> anyhow::Result<Vec<(Vec<u8>, TokenBalance)>> {
        if type_hash.len() != 32 {
            anyhow::bail!(
                "list_token_holders_by_balance expects 32-byte type_hash, got {} bytes",
                type_hash.len()
            );
        }
        if let Some((_, ref lock_hash)) = cursor {
            if lock_hash.len() != 32 {
                anyhow::bail!(
                    "list_token_holders_by_balance cursor expects 32-byte lock_hash, got {} bytes",
                    lock_hash.len()
                );
            }
        }
        if limit == 0 {
            return Ok(Vec::new());
        }

        let start_key = match cursor {
            Some((balance, lock_hash)) => {
                keys::encode_token_holder_balance_seek_after_key(type_hash, &balance, &lock_hash)
            }
            None => type_hash.to_vec(),
        };

        let iter = self.iterator_cf(
            self.cf_token_holders_by_balance(),
            IteratorMode::From(&start_key, rocksdb::Direction::Forward),
        );
        let mut results = Vec::new();

        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate token_holders_by_balance in list_token_holders_by_balance: {}",
                    e
                )
            })?;
            if !key.starts_with(type_hash) {
                break;
            }
            if key.len() != keys::TOKEN_HOLDER_BALANCE_KEY_SIZE {
                anyhow::bail!(
                    "token_holders_by_balance key must be {} bytes: type_hash=0x{}, key=0x{}, key_len={}",
                    keys::TOKEN_HOLDER_BALANCE_KEY_SIZE,
                    bytes_to_hex(type_hash),
                    bytes_to_hex(&key),
                    key.len()
                );
            }
            if !value.is_empty() {
                anyhow::bail!(
                    "token_holders_by_balance value must be empty in list_token_holders_by_balance: type_hash=0x{}, value_len={}",
                    bytes_to_hex(type_hash),
                    value.len()
                );
            }
            let (_, balance, lock_hash) = keys::decode_token_holder_balance_key(&key);
            results.push((lock_hash, balance));
            if results.len() >= limit {
                break;
            }
        }
        Ok(results)
    }

    /// How many holders of `type_hash` sort at or before `(balance, lock_hash)` in
    /// `CF_TOKEN_HOLDERS_BY_BALANCE` (balance DESC, lock hash ASC): the rank of that holder where
    /// it is one, so the page after it starts at this count plus one (lane exactness, part A, A3). A range scan of
    /// the keys before the cursor's, in the store's read view.
    pub fn count_token_holders_through(
        &self,
        type_hash: &[u8],
        balance: &TokenBalance,
        lock_hash: &[u8],
    ) -> anyhow::Result<u64> {
        if type_hash.len() != 32 || lock_hash.len() != 32 {
            anyhow::bail!(
                "count_token_holders_through expects 32-byte hashes, got type_hash {} and lock_hash {} bytes",
                type_hash.len(),
                lock_hash.len()
            );
        }
        let end = keys::encode_token_holder_balance_seek_after_key(type_hash, balance, lock_hash);
        let iter = self.iterator_cf(
            self.cf_token_holders_by_balance(),
            IteratorMode::From(type_hash, rocksdb::Direction::Forward),
        );
        let mut count = 0u64;
        for item in iter {
            let (key, _) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate token_holders_by_balance in count_token_holders_through: {}",
                    e
                )
            })?;
            if !key.starts_with(type_hash) || key.as_ref() >= end.as_slice() {
                break;
            }
            count += 1;
        }
        Ok(count)
    }

    /// List tokens held by an address ordered by balance DESC, type_hash ASC.
    ///
    /// Optionally start after the given `(balance, type_hash)` cursor.
    pub fn list_address_tokens_by_balance(
        &self,
        lock_hash: &[u8],
        limit: usize,
        cursor: Option<(TokenBalance, Vec<u8>)>,
    ) -> anyhow::Result<Vec<(Vec<u8>, TokenBalance)>> {
        if lock_hash.len() != 32 {
            anyhow::bail!(
                "list_address_tokens_by_balance expects 32-byte lock_hash, got {} bytes",
                lock_hash.len()
            );
        }
        if let Some((_, ref type_hash)) = cursor {
            if type_hash.len() != 32 {
                anyhow::bail!(
                    "list_address_tokens_by_balance cursor expects 32-byte type_hash, got {} bytes",
                    type_hash.len()
                );
            }
        }
        if limit == 0 {
            return Ok(Vec::new());
        }

        let start_key = match cursor {
            Some((balance, type_hash)) => {
                keys::encode_addr_token_balance_seek_after_key(lock_hash, &balance, &type_hash)
            }
            None => lock_hash.to_vec(),
        };

        let iter = self.iterator_cf(
            self.cf_addr_tokens_by_balance(),
            IteratorMode::From(&start_key, rocksdb::Direction::Forward),
        );
        let mut results = Vec::new();

        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate addr_tokens_by_balance in list_address_tokens_by_balance: {}",
                    e
                )
            })?;
            if !key.starts_with(lock_hash) {
                break;
            }
            if key.len() != keys::ADDR_TOKEN_BALANCE_KEY_SIZE {
                anyhow::bail!(
                    "addr_tokens_by_balance key must be {} bytes: lock_hash=0x{}, key=0x{}, key_len={}",
                    keys::ADDR_TOKEN_BALANCE_KEY_SIZE,
                    bytes_to_hex(lock_hash),
                    bytes_to_hex(&key),
                    key.len()
                );
            }
            if !value.is_empty() {
                anyhow::bail!(
                    "addr_tokens_by_balance value must be empty in list_address_tokens_by_balance: lock_hash=0x{}, value_len={}",
                    bytes_to_hex(lock_hash),
                    value.len()
                );
            }
            let (_, balance, type_hash) = keys::decode_addr_token_balance_key(&key);
            results.push((type_hash, balance));
            if results.len() >= limit {
                break;
            }
        }
        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch::StoreBatch;
    use tempfile::TempDir;

    fn test_store() -> (TempDir, CkbadgerStore) {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();
        (dir, store)
    }

    /// Lane exactness, part A (A3): the holders at or before a cursor, in the by-balance order
    /// (balance DESC, lock ASC), of the cursor's token only: the rank of the cursor's holder.
    #[test]
    fn count_token_holders_through_ranks_a_cursor_within_its_token() {
        let (_dir, store) = test_store();
        let token = vec![0x50u8; 32];
        let mut batch = StoreBatch::new(&store);
        for (lock, balance) in [(0x01u8, 300u128), (0x02, 100), (0x03, 100), (0x04, 50)] {
            batch.put_token_holder_by_balance(&token, &[lock; 32], balance);
        }
        // the neighbouring tokens' holders sort before and after this token's: never counted
        batch.put_token_holder_by_balance(&[0x4f; 32], &[0x09; 32], 999u128);
        batch.put_token_holder_by_balance(&[0x51; 32], &[0x09; 32], 1u128);
        batch.commit().unwrap();
        let rank = |lock: u8, balance: u128| {
            store
                .count_token_holders_through(&token, &TokenBalance::from(balance), &[lock; 32])
                .unwrap()
        };
        assert_eq!(rank(0x01, 300), 1);
        assert_eq!(rank(0x02, 100), 2);
        assert_eq!(rank(0x03, 100), 3);
        assert_eq!(rank(0x04, 50), 4);
        // a cursor whose holder has left: the holders that sort before its place
        assert_eq!(rank(0x05, 200), 1);
    }

    /// Lane exactness, part A (A3): the cost of a deep rank, 10,000 keys read from an SST (the
    /// memtables flushed), printed for the hand-back (`-- --nocapture`); the count is pinned.
    #[test]
    fn count_token_holders_through_ranks_the_ten_thousandth_holder() {
        let (_dir, store) = test_store();
        let token = vec![0x60u8; 32];
        let lock = |i: u32| {
            let mut lock = [0u8; 32];
            lock[..4].copy_from_slice(&i.to_be_bytes());
            lock
        };
        let mut batch = StoreBatch::new(&store);
        for i in 0..12_000u32 {
            batch.put_token_holder_by_balance(&token, &lock(i), u128::from(12_000 - i));
        }
        batch.commit().unwrap();
        store.flush_all_memtables().unwrap();
        let started = std::time::Instant::now();
        let rank = store
            .count_token_holders_through(&token, &TokenBalance::from(2_001u128), &lock(9_999))
            .unwrap();
        let elapsed = started.elapsed();
        assert_eq!(rank, 10_000);
        eprintln!(
            "count_token_holders_through at rank 10,000 of 12,000 (from an SST): {elapsed:?}"
        );
    }

    #[test]
    fn test_get_token_transfers_count_default_zero() {
        let (_dir, store) = test_store();
        let type_hash = [0x01u8; 32];
        assert_eq!(store.get_token_transfers_count(&type_hash).unwrap(), 0);
    }

    #[test]
    fn holder_balance_round_trips_above_i128_max() {
        // sUDT amounts are u128; a valid amount > i128::MAX must survive storage read-back
        // (the bug widened here is the i128 interpretation of the 16 stored bytes).
        let (_dir, store) = test_store();
        let type_hash = vec![0xABu8; 32];
        let lock_hash = vec![0xCDu8; 32];
        let big: u128 = 222_044_604_925_031_325_468_940_491_728_862_838_784; // ~2.22e38, > i128::MAX

        let mut batch = StoreBatch::new(&store);
        batch.put_token_holder(&type_hash, &lock_hash, big);
        batch.commit().unwrap();

        assert_eq!(
            store
                .get_token_holder_balance(&type_hash, &lock_hash)
                .unwrap(),
            Some(TokenBalance::from(big))
        );
        let (count, supply) = store.aggregate_token_holder_stats(&type_hash).unwrap();
        assert_eq!(count, 1);
        assert_eq!(supply, big);
    }

    #[test]
    fn test_put_and_get_token_transfers_count() {
        let (_dir, store) = test_store();
        let type_hash = [0x01u8; 32];

        let mut batch = StoreBatch::new(&store);
        batch.put_token_transfers_count(&type_hash, 42);
        batch.commit().unwrap();

        assert_eq!(store.get_token_transfers_count(&type_hash).unwrap(), 42);
    }

    #[test]
    fn test_get_tokens_batch_fails_on_invalid_payload() {
        let (_dir, store) = test_store();
        let type_hash = vec![0xAA; 32];
        store
            .put_cf(store.cf_tokens(), &type_hash, b"invalid-token-payload")
            .unwrap();

        let err = store
            .get_tokens_batch(std::slice::from_ref(&type_hash))
            .unwrap_err();
        assert!(err
            .to_string()
            .contains("failed to deserialize token info in get_tokens_batch"));
    }

    #[test]
    fn test_list_tokens_fails_on_invalid_payload() {
        let (_dir, store) = test_store();
        let type_hash = vec![0xAB; 32];
        store
            .put_cf(store.cf_tokens(), &type_hash, b"invalid-token-payload")
            .unwrap();

        let err = store.list_tokens().unwrap_err();
        assert!(err
            .to_string()
            .contains("failed to deserialize token info in list_tokens"));
    }

    #[test]
    fn test_token_transfers_count_accumulates() {
        let (_dir, store) = test_store();
        let type_hash = [0x02u8; 32];

        let mut batch = StoreBatch::new(&store);
        batch.put_token_transfers_count(&type_hash, 10);
        batch.commit().unwrap();

        // Read-modify-write (as the indexer does)
        let current = store.get_token_transfers_count(&type_hash).unwrap();
        let mut batch = StoreBatch::new(&store);
        batch.put_token_transfers_count(&type_hash, current + 5);
        batch.commit().unwrap();

        assert_eq!(store.get_token_transfers_count(&type_hash).unwrap(), 15);
    }

    #[test]
    fn test_get_token_24h_transfers_empty() {
        let (_dir, store) = test_store();
        let type_hash = [0x03u8; 32];
        let now_ms = 1_700_000_000_000i64; // some timestamp
        assert_eq!(
            store.get_token_24h_transfers(&type_hash, now_ms).unwrap(),
            0
        );
    }

    #[test]
    fn test_get_token_24h_transfers_sums_recent_buckets() {
        let (_dir, store) = test_store();
        let type_hash = [0x04u8; 32];
        let now_ms = 1_700_000_000_000i64;
        let current_hour = now_ms / 3_600_000;

        // Write 3 hourly buckets: current hour, 12h ago, 23h ago
        let mut batch = StoreBatch::new(&store);
        batch.put_token_hourly_transfer(&type_hash, current_hour, 10);
        batch.put_token_hourly_transfer(&type_hash, current_hour - 12, 20);
        batch.put_token_hourly_transfer(&type_hash, current_hour - 23, 30);
        batch.commit().unwrap();

        // All 3 are within 24h (cutoff_hour = current_hour - 24)
        assert_eq!(
            store.get_token_24h_transfers(&type_hash, now_ms).unwrap(),
            60
        );
    }

    #[test]
    fn test_get_token_24h_transfers_excludes_old_buckets() {
        let (_dir, store) = test_store();
        let type_hash = [0x05u8; 32];
        let now_ms = 1_700_000_000_000i64;
        let current_hour = now_ms / 3_600_000;

        let mut batch = StoreBatch::new(&store);
        batch.put_token_hourly_transfer(&type_hash, current_hour, 10);
        // Exactly at cutoff (== cutoff_hour) — should be excluded (only > cutoff)
        batch.put_token_hourly_transfer(&type_hash, current_hour - 24, 20);
        // Older than 24h
        batch.put_token_hourly_transfer(&type_hash, current_hour - 48, 30);
        batch.commit().unwrap();

        assert_eq!(
            store.get_token_24h_transfers(&type_hash, now_ms).unwrap(),
            10
        );
    }

    #[test]
    fn test_token_daily_delta_roundtrip_and_list() {
        let (_dir, store) = test_store();
        let type_hash = [0x06u8; 32];

        store
            .put_token_daily_delta(
                &type_hash,
                20240115,
                &TokenDailyDelta {
                    owned_capacity_delta: 1_000_000_000_000,
                    owned_knowledge_delta: 610_000_000_000,
                    tx_count: 1,
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_token_daily_delta(
                &type_hash,
                20240116,
                &TokenDailyDelta {
                    owned_capacity_delta: -200_000_000_000,
                    owned_knowledge_delta: -150_000_000_000,
                    tx_count: 1,
                    ..Default::default()
                },
            )
            .unwrap();

        let day1 = store
            .get_token_daily_delta(&type_hash, 20240115)
            .unwrap()
            .unwrap();
        assert_eq!(day1.owned_capacity_delta, 1_000_000_000_000);
        assert_eq!(day1.owned_knowledge_delta, 610_000_000_000);

        let listed = store.list_token_daily_deltas(&type_hash).unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].0, 20240115);
        assert_eq!(listed[1].0, 20240116);

        let ranged = store
            .list_token_daily_deltas_in_range(&type_hash, Some(20240116), Some(20240116))
            .unwrap();
        assert_eq!(ranged.len(), 1);
        assert_eq!(ranged[0].0, 20240116);
    }

    #[test]
    fn test_list_token_daily_deltas_fails_on_invalid_payload() {
        let (_dir, store) = test_store();
        let type_hash = [0x06u8; 32];
        let key = keys::encode_token_daily_key(&type_hash, 20240115);
        store
            .put_cf(store.cf_stats_token(), &key, b"invalid-token-daily")
            .unwrap();

        let err = store.list_token_daily_deltas(&type_hash).unwrap_err();
        assert!(err.to_string().contains(
            "failed to deserialize token daily delta in list_token_daily_deltas_in_range"
        ));
    }

    /// A token day exists only because a transaction touched the token's
    /// cells, so a row that counts no transaction is a write-path bug even
    /// when its running capacity totals look sane.
    #[test]
    fn test_find_first_invalid_token_daily_delta_flags_a_day_without_transactions() {
        let (_dir, store) = test_store();
        let type_hash = [0x09u8; 32];
        store
            .put_token_daily_delta(
                &type_hash,
                20240115,
                &TokenDailyDelta {
                    owned_capacity_delta: 300,
                    owned_knowledge_delta: 100,
                    tx_count: 2,
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_token_daily_delta(
                &type_hash,
                20240116,
                &TokenDailyDelta {
                    owned_capacity_delta: 10,
                    owned_knowledge_delta: 5,
                    tx_count: 0,
                    ..Default::default()
                },
            )
            .unwrap();
        let invalid = store
            .find_first_invalid_token_daily_delta()
            .unwrap()
            .expect("a day with no transactions is invalid");
        assert_eq!(invalid.type_hash, type_hash.to_vec());
        assert_eq!(invalid.date_yyyymmdd, 20240116);
        assert_eq!(invalid.tx_count, 0);
        assert_eq!(
            (invalid.owned_capacity, invalid.owned_knowledge),
            (310, 105)
        );
    }

    fn supply_day(
        tx_count: u64,
        minted: u128,
        mint_count: u64,
        burned: u128,
        burn_count: u64,
    ) -> TokenDailyDelta {
        TokenDailyDelta {
            owned_capacity_delta: 0,
            owned_knowledge_delta: 0,
            tx_count,
            minted: minted.into(),
            burned: burned.into(),
            mint_count,
            burn_count,
            transfer_tx_count: tx_count,
            live_cells_delta: 0,
        }
    }

    /// IV-27: a token's live cell count is the running sum of its days'
    /// `live_cells_delta` — read from the daily rows, never from a cell — and
    /// a day that consumes cells the token never had is a write-path bug
    /// named with the token and the day, never a clamped zero.
    #[test]
    fn test_token_live_cells_count_folds_daily_rows_and_rejects_a_negative_day() {
        let (_dir, store) = test_store();
        let type_hash = [0x0cu8; 32];
        let day = |tx_count, live_cells_delta| TokenDailyDelta {
            tx_count,
            live_cells_delta,
            ..Default::default()
        };
        assert_eq!(store.token_live_cells_count(&type_hash).unwrap(), 0);
        for (date, row) in [
            (20261001, day(2, 3)),
            (20261002, day(1, -1)),
            (20261005, day(4, 7)),
        ] {
            store.put_token_daily_delta(&type_hash, date, &row).unwrap();
        }
        assert_eq!(store.token_live_cells_count(&type_hash).unwrap(), 9);
        assert!(store
            .find_first_invalid_token_daily_delta()
            .unwrap()
            .is_none());

        store
            .put_token_daily_delta(&type_hash, 20261003, &day(1, -3))
            .unwrap();
        let error = store
            .token_live_cells_count(&type_hash)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(&format!("type_hash=0x{}", hex::encode(type_hash)))
                && error.contains("date=20261003")
                && error.contains("before=2, delta=-3"),
            "{error}"
        );
        let invalid = store
            .find_first_invalid_token_daily_delta()
            .unwrap()
            .expect("a negative running live cell count is invalid");
        assert_eq!(
            (invalid.date_yyyymmdd, invalid.live_cells_after),
            (20261003, Some(-1))
        );
    }

    /// I4: a token's supply is the running sum of its days' `minted - burned`
    /// and can never go below zero; a day whose burns exceed the supply so far
    /// is a write-path bug, reported with the running supply.
    #[test]
    fn test_find_first_invalid_token_daily_delta_flags_burns_beyond_the_supply() {
        let (_dir, store) = test_store();
        let type_hash = [0x0bu8; 32];
        store
            .put_token_daily_delta(&type_hash, 20240115, &supply_day(1, 1_000, 1, 0, 0))
            .unwrap();
        store
            .put_token_daily_delta(&type_hash, 20240116, &supply_day(1, 0, 0, 400, 2))
            .unwrap();
        assert!(store
            .find_first_invalid_token_daily_delta()
            .unwrap()
            .is_none());
        store
            .put_token_daily_delta(&type_hash, 20240117, &supply_day(1, 0, 0, 601, 1))
            .unwrap();
        let invalid = store
            .find_first_invalid_token_daily_delta()
            .unwrap()
            .expect("burning more than the supply is invalid");
        assert_eq!(invalid.date_yyyymmdd, 20240117);
        assert_eq!(invalid.supply_after, None, "the running supply underflowed");
    }

    /// A mint count without a minted amount (or a minted amount without a
    /// count) cannot come from the transfer records it sums.
    #[test]
    fn test_find_first_invalid_token_daily_delta_flags_counts_without_amounts() {
        for (row, what) in [
            (supply_day(1, 5, 0, 0, 0), "minted without a mint"),
            (supply_day(1, 0, 1, 0, 0), "a mint without an amount"),
            (supply_day(1, 5, 1, 0, 1), "a burn without an amount"),
        ] {
            let (_dir, store) = test_store();
            store
                .put_token_daily_delta(&[0x0c; 32], 20240115, &row)
                .unwrap();
            let invalid = store
                .find_first_invalid_token_daily_delta()
                .unwrap()
                .unwrap_or_else(|| panic!("{what} is invalid"));
            assert_eq!(invalid.date_yyyymmdd, 20240115, "{what}");
        }
    }

    /// I5: transfer transactions are a subset of the day's transactions, and
    /// a mint or burn record always belongs to one.
    #[test]
    fn test_find_first_invalid_token_daily_delta_flags_transfer_transactions_out_of_range() {
        for (row, what) in [
            (
                TokenDailyDelta {
                    tx_count: 1,
                    transfer_tx_count: 2,
                    ..Default::default()
                },
                "more transfer transactions than transactions",
            ),
            (
                TokenDailyDelta {
                    tx_count: 1,
                    minted: 5u128.into(),
                    mint_count: 1,
                    ..Default::default()
                },
                "a mint outside any transfer transaction",
            ),
        ] {
            let (_dir, store) = test_store();
            store
                .put_token_daily_delta(&[0x0d; 32], 20240115, &row)
                .unwrap();
            assert!(
                store
                    .find_first_invalid_token_daily_delta()
                    .unwrap()
                    .is_some(),
                "{what} is invalid"
            );
        }
    }

    #[test]
    fn test_find_first_invalid_token_daily_delta_none_for_valid_data() {
        let (_dir, store) = test_store();
        let type_hash = [0x11u8; 32];

        store
            .put_token_daily_delta(
                &type_hash,
                20240101,
                &TokenDailyDelta {
                    owned_capacity_delta: 1_000,
                    owned_knowledge_delta: 600,
                    tx_count: 1,
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_token_daily_delta(
                &type_hash,
                20240102,
                &TokenDailyDelta {
                    owned_capacity_delta: -200,
                    owned_knowledge_delta: -100,
                    tx_count: 1,
                    ..Default::default()
                },
            )
            .unwrap();

        assert!(store
            .find_first_invalid_token_daily_delta()
            .unwrap()
            .is_none());
    }

    #[test]
    fn test_find_first_invalid_token_daily_delta_reports_first_violation() {
        let (_dir, store) = test_store();
        let type_good = [0x01u8; 32];
        let type_bad = [0x02u8; 32];

        store
            .put_token_daily_delta(
                &type_good,
                20240101,
                &TokenDailyDelta {
                    owned_capacity_delta: 500,
                    owned_knowledge_delta: 300,
                    tx_count: 1,
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_token_daily_delta(
                &type_bad,
                20240101,
                &TokenDailyDelta {
                    owned_capacity_delta: 100,
                    owned_knowledge_delta: 120,
                    tx_count: 1,
                    ..Default::default()
                },
            )
            .unwrap();

        let invalid = store
            .find_first_invalid_token_daily_delta()
            .unwrap()
            .expect("expected invalid token daily delta");
        assert_eq!(invalid.type_hash, type_bad.to_vec());
        assert_eq!(invalid.date_yyyymmdd, 20240101);
        assert_eq!(invalid.owned_capacity, 100);
        assert_eq!(invalid.owned_knowledge, 120);
        assert_eq!(invalid.capacity_delta, 100);
        assert_eq!(invalid.used_delta, 120);
    }

    #[test]
    fn test_scan_all_token_24h_transfers_empty() {
        let (_dir, store) = test_store();
        let now_ms = 1_700_000_000_000i64;
        let result = store.scan_all_token_24h_transfers(now_ms).unwrap();
        assert!(result.is_empty());
    }

    #[test]
    fn test_scan_all_token_24h_transfers_multiple_tokens() {
        let (_dir, store) = test_store();
        let hash_a = [0x0Au8; 32];
        let hash_b = [0x0Bu8; 32];
        let now_ms = 1_700_000_000_000i64;
        let current_hour = now_ms / 3_600_000;

        let mut batch = StoreBatch::new(&store);
        // Token A: 2 recent buckets
        batch.put_token_hourly_transfer(&hash_a, current_hour, 10);
        batch.put_token_hourly_transfer(&hash_a, current_hour - 5, 20);
        // Token B: 1 recent bucket
        batch.put_token_hourly_transfer(&hash_b, current_hour - 1, 15);
        batch.commit().unwrap();

        let result = store.scan_all_token_24h_transfers(now_ms).unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(*result.get(hash_a.as_slice()).unwrap(), 30);
        assert_eq!(*result.get(hash_b.as_slice()).unwrap(), 15);
    }

    #[test]
    fn test_scan_all_token_24h_transfers_excludes_old() {
        let (_dir, store) = test_store();
        let hash_a = [0x0Au8; 32];
        let now_ms = 1_700_000_000_000i64;
        let current_hour = now_ms / 3_600_000;

        let mut batch = StoreBatch::new(&store);
        batch.put_token_hourly_transfer(&hash_a, current_hour, 10);
        // Exactly at cutoff — excluded
        batch.put_token_hourly_transfer(&hash_a, current_hour - 24, 20);
        // Old — excluded
        batch.put_token_hourly_transfer(&hash_a, current_hour - 48, 30);
        batch.commit().unwrap();

        let result = store.scan_all_token_24h_transfers(now_ms).unwrap();
        assert_eq!(*result.get(hash_a.as_slice()).unwrap(), 10);
    }

    #[test]
    fn test_scan_all_matches_per_token() {
        let (_dir, store) = test_store();
        let hash_a = [0x0Au8; 32];
        let now_ms = 1_700_000_000_000i64;
        let current_hour = now_ms / 3_600_000;

        let mut batch = StoreBatch::new(&store);
        batch.put_token_hourly_transfer(&hash_a, current_hour, 10);
        batch.put_token_hourly_transfer(&hash_a, current_hour - 12, 20);
        batch.commit().unwrap();

        // Compare scan result with per-token result
        let scan_result = store.scan_all_token_24h_transfers(now_ms).unwrap();
        let per_token = store.get_token_24h_transfers(&hash_a, now_ms).unwrap();
        assert_eq!(*scan_result.get(hash_a.as_slice()).unwrap(), per_token);
    }

    #[test]
    fn test_different_tokens_independent() {
        let (_dir, store) = test_store();
        let hash_a = [0x0Au8; 32];
        let hash_b = [0x0Bu8; 32];

        let mut batch = StoreBatch::new(&store);
        batch.put_token_transfers_count(&hash_a, 100);
        batch.put_token_transfers_count(&hash_b, 200);
        batch.put_token_hourly_transfer(&hash_a, 1000, 5);
        batch.put_token_hourly_transfer(&hash_b, 1000, 15);
        batch.commit().unwrap();

        assert_eq!(store.get_token_transfers_count(&hash_a).unwrap(), 100);
        assert_eq!(store.get_token_transfers_count(&hash_b).unwrap(), 200);

        let now_ms = 1000 * 3_600_000;
        assert_eq!(store.get_token_24h_transfers(&hash_a, now_ms).unwrap(), 5);
        assert_eq!(store.get_token_24h_transfers(&hash_b, now_ms).unwrap(), 15);
    }

    // ---- Spore hourly transfers ----

    #[test]
    fn test_scan_all_spore_24h_transfers_empty() {
        let (_dir, store) = test_store();
        let now_ms = 1_700_000_000_000i64;
        let result = store.scan_all_spore_24h_transfers(now_ms).unwrap();
        assert!(result.is_empty());
    }

    #[test]
    fn test_scan_all_spore_24h_transfers_multiple_clusters() {
        let (_dir, store) = test_store();
        let cluster_a = [0x0Au8; 32];
        let cluster_b = [0x0Bu8; 32];
        let now_ms = 1_700_000_000_000i64;
        let current_hour = now_ms / 3_600_000;

        let mut batch = StoreBatch::new(&store);
        batch.put_spore_hourly_transfer(&cluster_a, current_hour, 10);
        batch.put_spore_hourly_transfer(&cluster_a, current_hour - 5, 20);
        batch.put_spore_hourly_transfer(&cluster_b, current_hour - 1, 15);
        batch.commit().unwrap();

        let result = store.scan_all_spore_24h_transfers(now_ms).unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(*result.get(cluster_a.as_slice()).unwrap(), 30);
        assert_eq!(*result.get(cluster_b.as_slice()).unwrap(), 15);
    }

    #[test]
    fn test_scan_all_spore_24h_transfers_excludes_old() {
        let (_dir, store) = test_store();
        let cluster_a = [0x0Au8; 32];
        let now_ms = 1_700_000_000_000i64;
        let current_hour = now_ms / 3_600_000;

        let mut batch = StoreBatch::new(&store);
        batch.put_spore_hourly_transfer(&cluster_a, current_hour, 10);
        batch.put_spore_hourly_transfer(&cluster_a, current_hour - 24, 20); // at cutoff, excluded
        batch.put_spore_hourly_transfer(&cluster_a, current_hour - 48, 30); // old, excluded
        batch.commit().unwrap();

        let result = store.scan_all_spore_24h_transfers(now_ms).unwrap();
        assert_eq!(*result.get(cluster_a.as_slice()).unwrap(), 10);
    }

    // ---- Object hourly transfers ----

    #[test]
    fn test_scan_all_object_24h_transfers_empty() {
        let (_dir, store) = test_store();
        let now_ms = 1_700_000_000_000i64;
        let result = store.scan_all_object_24h_transfers(now_ms).unwrap();
        assert!(result.is_empty());
    }

    #[test]
    fn test_scan_all_object_24h_transfers_multiple_collections() {
        let (_dir, store) = test_store();
        let coll_a = [0x0Au8; 32];
        let coll_b = [0x0Bu8; 32];
        let now_ms = 1_700_000_000_000i64;
        let current_hour = now_ms / 3_600_000;

        let mut batch = StoreBatch::new(&store);
        batch.put_mnft_hourly_transfer(&coll_a, current_hour, 10);
        batch.put_mnft_hourly_transfer(&coll_a, current_hour - 5, 20);
        batch.put_mnft_hourly_transfer(&coll_b, current_hour - 1, 15);
        batch.commit().unwrap();

        let result = store.scan_all_object_24h_transfers(now_ms).unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(*result.get(coll_a.as_slice()).unwrap(), 30);
        assert_eq!(*result.get(coll_b.as_slice()).unwrap(), 15);
    }

    #[test]
    fn test_scan_all_object_24h_transfers_excludes_old() {
        let (_dir, store) = test_store();
        let coll_a = [0x0Au8; 32];
        let now_ms = 1_700_000_000_000i64;
        let current_hour = now_ms / 3_600_000;

        let mut batch = StoreBatch::new(&store);
        batch.put_mnft_hourly_transfer(&coll_a, current_hour, 10);
        batch.put_mnft_hourly_transfer(&coll_a, current_hour - 24, 20); // at cutoff, excluded
        batch.put_mnft_hourly_transfer(&coll_a, current_hour - 48, 30); // old, excluded
        batch.commit().unwrap();

        let result = store.scan_all_object_24h_transfers(now_ms).unwrap();
        assert_eq!(*result.get(coll_a.as_slice()).unwrap(), 10);
    }

    // ---- count_token_holders ----

    #[test]
    fn test_count_token_holders_empty() {
        let (_dir, store) = test_store();
        let type_hash = [0x01u8; 32];
        assert_eq!(store.count_token_holders(&type_hash).unwrap(), 0);
    }

    #[test]
    fn test_count_token_holders_excludes_zero_balance() {
        let (_dir, store) = test_store();
        let type_hash = [0x01u8; 32];
        let lock_a = [0x0Au8; 32];
        let lock_b = [0x0Bu8; 32];
        let lock_c = [0x0Cu8; 32];

        let mut batch = StoreBatch::new(&store);
        batch.put_token_holder(&type_hash, &lock_a, 100);
        batch.put_token_holder(&type_hash, &lock_b, 0); // zero balance
        batch.put_token_holder(&type_hash, &lock_c, 50);
        batch.commit().unwrap();

        assert_eq!(store.count_token_holders(&type_hash).unwrap(), 2);
    }

    #[test]
    fn test_count_token_holders_different_tokens() {
        let (_dir, store) = test_store();
        let type_a = [0x01u8; 32];
        let type_b = [0x02u8; 32];
        let lock_a = [0x0Au8; 32];
        let lock_b = [0x0Bu8; 32];

        let mut batch = StoreBatch::new(&store);
        batch.put_token_holder(&type_a, &lock_a, 100);
        batch.put_token_holder(&type_a, &lock_b, 200);
        batch.put_token_holder(&type_b, &lock_a, 50);
        batch.commit().unwrap();

        assert_eq!(store.count_token_holders(&type_a).unwrap(), 2);
        assert_eq!(store.count_token_holders(&type_b).unwrap(), 1);
    }

    #[test]
    fn test_aggregate_token_holder_stats_sums_positive_balances() {
        let (_dir, store) = test_store();
        let type_hash = [0x21u8; 32];

        let mut batch = StoreBatch::new(&store);
        batch.put_token_holder(&type_hash, &[0x01; 32], 100);
        batch.put_token_holder(&type_hash, &[0x02; 32], 250);
        batch.put_token_holder(&type_hash, &[0x03; 32], 0);
        batch.commit().unwrap();

        let (holders_count, total_supply) = store.aggregate_token_holder_stats(&type_hash).unwrap();
        assert_eq!(holders_count, 2);
        assert_eq!(total_supply, 350);
    }

    #[test]
    fn aggregate_token_holder_stats_supports_supply_above_u128() {
        let (_dir, store) = test_store();
        let type_hash = [0x22u8; 32];
        // This is the exact per-cell amount from testnet transaction
        // 0x059db0c2b055ec18857126c6b0cd7ca5e28143e8113333c1bb9828d9bb520076.
        // Each amount is a valid sUDT u128, while their aggregate exceeds u128::MAX.
        let amount = 200u128 << 120;

        let mut batch = StoreBatch::new(&store);
        batch.put_token_holder(&type_hash, &[0x01; 32], amount);
        batch.put_token_holder(&type_hash, &[0x02; 32], amount);
        batch.commit().unwrap();

        let (holders_count, total_supply) = store.aggregate_token_holder_stats(&type_hash).unwrap();
        assert_eq!(holders_count, 2);
        assert_eq!(
            total_supply.to_string(),
            "531691198313966349161522824112137830400"
        );
    }

    #[test]
    fn holder_balance_round_trips_above_u128() {
        let (_dir, store) = test_store();
        let type_hash = [0x23u8; 32];
        let lock_hash = [0x24u8; 32];
        let amount = TokenBalance::from(200u128 << 120);
        let balance = amount.checked_add(&amount).unwrap();

        let mut batch = StoreBatch::new(&store);
        batch.put_token_holder(&type_hash, &lock_hash, &balance);
        batch.commit().unwrap();

        assert_eq!(
            store
                .get_token_holder_balance(&type_hash, &lock_hash)
                .unwrap(),
            Some(balance)
        );
    }

    #[test]
    fn ranked_token_balances_order_and_paginate_across_u128_boundary() {
        let (_dir, store) = test_store();
        let type_hash = [0x25u8; 32];
        let lock_high = [0x01u8; 32];
        let lock_u128 = [0x02u8; 32];
        let lock_low = [0x03u8; 32];
        let amount = TokenBalance::from(200u128 << 120);
        let above_u128 = amount.checked_add(&amount).unwrap();
        let at_u128_max = TokenBalance::from(u128::MAX);

        let mut batch = StoreBatch::new(&store);
        batch.put_token_holder_by_balance(&type_hash, &lock_high, &above_u128);
        batch.put_token_holder_by_balance(&type_hash, &lock_u128, &at_u128_max);
        batch.put_token_holder_by_balance(&type_hash, &lock_low, 1u128);
        batch.commit().unwrap();

        let first = store
            .list_token_holders_by_balance(&type_hash, 1, None)
            .unwrap();
        assert_eq!(first, vec![(lock_high.to_vec(), above_u128.clone())]);

        let rest = store
            .list_token_holders_by_balance(&type_hash, 10, Some((above_u128, lock_high.to_vec())))
            .unwrap();
        assert_eq!(
            rest,
            vec![
                (lock_u128.to_vec(), at_u128_max),
                (lock_low.to_vec(), TokenBalance::from(1)),
            ]
        );
    }

    #[test]
    fn aggregate_token_holder_stats_rejects_corrupt_balance_width() {
        let (_dir, store) = test_store();
        let type_hash = [0x26u8; 32];
        let lock_hash = [0x27u8; 32];
        let key = keys::encode_token_holder_key(&type_hash, &lock_hash);
        store
            .put_cf(store.cf_token_holders(), &key, &[0u8; 16])
            .unwrap();

        let error = store.aggregate_token_holder_stats(&type_hash).unwrap_err();
        assert!(error
            .to_string()
            .contains("token balance encoding must be exactly 32 bytes"));
    }

    #[test]
    fn ranked_token_holder_scan_rejects_corrupt_key_width() {
        let (_dir, store) = test_store();
        let type_hash = [0x28u8; 32];
        let mut corrupt_key = type_hash.to_vec();
        corrupt_key.push(0xFF);
        store
            .put_cf(store.cf_token_holders_by_balance(), &corrupt_key, &[])
            .unwrap();

        let error = store
            .list_token_holders_by_balance(&type_hash, 10, None)
            .unwrap_err();
        assert!(error.to_string().contains("key must be 96 bytes"));
    }

    #[test]
    fn test_list_token_holders_by_balance_keeps_equal_balances_with_cursor() {
        let (_dir, store) = test_store();
        let type_hash = [0x11u8; 32];

        let mut batch = StoreBatch::new(&store);
        batch.put_token_holder_by_balance(&type_hash, &[0x01; 32], 100);
        batch.put_token_holder_by_balance(&type_hash, &[0x02; 32], 100);
        batch.put_token_holder_by_balance(&type_hash, &[0x03; 32], 50);
        batch.commit().unwrap();

        let first = store
            .list_token_holders_by_balance(&type_hash, 1, None)
            .unwrap();
        assert_eq!(first, vec![(vec![0x01; 32], TokenBalance::from(100))]);

        let second = store
            .list_token_holders_by_balance(
                &type_hash,
                1,
                Some((TokenBalance::from(100), vec![0x01; 32])),
            )
            .unwrap();
        assert_eq!(second, vec![(vec![0x02; 32], TokenBalance::from(100))]);
    }

    #[test]
    fn test_list_address_tokens_by_balance_advances_cursor() {
        let (_dir, store) = test_store();
        let lock_hash = [0x22u8; 32];

        let mut batch = StoreBatch::new(&store);
        batch.put_addr_token_by_balance(&lock_hash, &[0x11; 32], 200);
        batch.put_addr_token_by_balance(&lock_hash, &[0x22; 32], 100);
        batch.commit().unwrap();

        let first = store
            .list_address_tokens_by_balance(&lock_hash, 1, None)
            .unwrap();
        assert_eq!(first, vec![(vec![0x11; 32], TokenBalance::from(200))]);

        let second = store
            .list_address_tokens_by_balance(
                &lock_hash,
                1,
                Some((TokenBalance::from(200), vec![0x11; 32])),
            )
            .unwrap();
        assert_eq!(second, vec![(vec![0x22; 32], TokenBalance::from(100))]);
    }

    // ---- list_token_activities ----

    fn make_transfer_record(
        tx_hash: &[u8],
        block_number: i64,
        from: Option<&[u8]>,
        to: &[u8],
        amount: u128,
        is_mint: bool,
        is_burn: bool,
    ) -> TokenTransferRecord {
        TokenTransferRecord {
            tx_hash: tx_hash.to_vec(),
            block_number,
            from_lock_hash: from.map(|f| f.to_vec()),
            to_lock_hash: to.to_vec(),
            amount: amount.into(),
            is_mint,
            is_burn,
            timestamp: 1_700_000_000_000,
        }
    }

    #[test]
    fn test_list_token_activities_empty() {
        let (_dir, store) = test_store();
        let type_hash = [0xA1u8; 32];
        let result = store.list_token_activities(&type_hash, 10, None).unwrap();
        assert!(result.is_empty());
    }

    #[test]
    fn test_list_token_activities_groups_by_tx_hash() {
        let (_dir, store) = test_store();
        let type_hash = [0xA2u8; 32];
        let tx_hash = [0x01u8; 32];
        let lock_a = [0x0Au8; 32];
        let lock_b = [0x0Bu8; 32];
        let lock_c = [0x0Cu8; 32];

        // 3 records in same block with same tx_hash → should group into 1 activity
        let mut batch = StoreBatch::new(&store);
        batch.put_token_transfer(
            &type_hash,
            100,
            0,
            &make_transfer_record(&tx_hash, 100, None, &lock_a, 1000, true, false),
        );
        batch.put_token_transfer(
            &type_hash,
            100,
            1,
            &make_transfer_record(&tx_hash, 100, Some(&lock_a), &lock_b, 500, false, false),
        );
        batch.put_token_transfer(
            &type_hash,
            100,
            2,
            &make_transfer_record(&tx_hash, 100, Some(&lock_a), &lock_c, 200, false, false),
        );
        batch.commit().unwrap();

        let result = store.list_token_activities(&type_hash, 10, None).unwrap();
        assert_eq!(result.len(), 1);

        let (block_num, last_idx, entry) = &result[0];
        assert_eq!(*block_num, 100);
        // With descending tx_idx encoding, within a block entries are iterated
        // from highest tx_idx to lowest, so last_idx (cursor) is the lowest.
        assert_eq!(*last_idx, 0);
        assert_eq!(entry.tx_hash, tx_hash.to_vec());
        assert_eq!(entry.transfers.len(), 3);
        // With descending tx_idx, iteration order is tx_idx=2, 1, 0.
        // tx_idx=0 was the mint, so it appears last in the transfers vec.
        assert!(!entry.transfers[0].is_mint);
        assert!(entry.transfers[2].is_mint);
    }

    #[test]
    fn test_list_token_activities_pagination() {
        let (_dir, store) = test_store();
        let type_hash = [0xA3u8; 32];
        let tx_1 = [0x01u8; 32];
        let tx_2 = [0x02u8; 32];
        let tx_3 = [0x03u8; 32];
        let lock_a = [0x0Au8; 32];

        // 3 separate transactions across blocks (keys sorted desc by block_num)
        let mut batch = StoreBatch::new(&store);
        batch.put_token_transfer(
            &type_hash,
            300,
            0,
            &make_transfer_record(&tx_1, 300, None, &lock_a, 100, true, false),
        );
        batch.put_token_transfer(
            &type_hash,
            200,
            0,
            &make_transfer_record(&tx_2, 200, None, &lock_a, 200, true, false),
        );
        batch.put_token_transfer(
            &type_hash,
            100,
            0,
            &make_transfer_record(&tx_3, 100, None, &lock_a, 300, true, false),
        );
        batch.commit().unwrap();

        // Page 1: limit=2
        let page1 = store.list_token_activities(&type_hash, 2, None).unwrap();
        assert_eq!(page1.len(), 2);
        assert_eq!(page1[0].2.tx_hash, tx_1.to_vec()); // block 300 first (desc)
        assert_eq!(page1[1].2.tx_hash, tx_2.to_vec()); // block 200

        // Page 2: use cursor from last entry
        let cursor = (page1[1].0, page1[1].1);
        let page2 = store
            .list_token_activities(&type_hash, 2, Some(cursor))
            .unwrap();
        assert_eq!(page2.len(), 1);
        assert_eq!(page2[0].2.tx_hash, tx_3.to_vec()); // block 100
    }

    /// Three `token_transfers` values that are not exactly one record, each
    /// with what the lenient decode made of it (`bincode::deserialize` lets
    /// bytes be left over):
    ///
    /// 1. a layout-10 row, its amount a fixed `u128` of 16,778,497 (little
    ///    endian `01 05 00 01 00 …`): the compact reader took `01` for a
    ///    length and `05` for the value, the next two bytes for the flags
    ///    and eight zero bytes for the time, and read amount 5, a burn, time
    ///    0, with 14 bytes left over and no error;
    /// 2. a row of this layout with one byte after it: read as the row;
    /// 3. a row cut inside its compact value (the length byte says four
    ///    bytes, two follow): refused, by words that did not say which row.
    fn transfer_rows_that_are_not_one_record() -> Vec<(&'static str, Vec<u8>)> {
        let record = make_transfer_record(
            &[0x01; 32],
            100,
            None,
            &[0x0A; 32],
            100_000_000,
            true,
            false,
        );
        let good = bincode::serialize(&record).unwrap();
        // tx hash (8-byte length, 32 bytes), block, no sender (1 byte),
        // receiver (8-byte length, 32 bytes): the amount starts at byte 89
        let amount_at = 8 + 32 + 8 + 1 + 8 + 32;
        assert_eq!(
            &good[amount_at..amount_at + 5],
            &[4, 0x05, 0xf5, 0xe1, 0x00]
        );
        let layout_10 = [
            &good[..amount_at],
            &16_778_497u128.to_le_bytes()[..],
            &[1u8, 0u8][..],
            &1_700_000_000_000i64.to_le_bytes()[..],
        ]
        .concat();
        vec![
            (
                "a layout-10 row (a fixed u128 amount of 16,778,497)",
                layout_10,
            ),
            (
                "a row with one byte left over",
                [good.clone(), vec![0u8]].concat(),
            ),
            (
                "a row cut inside its compact value",
                good[..amount_at + 3].to_vec(),
            ),
        ]
    }

    /// Round 6 (B): the row's one decode, directly. A record's own bytes
    /// decode to the record; each of the three values that are not exactly
    /// one record is refused, and the refusal says the column family, the
    /// key, the value's size, the decoder's reason, and that a re-sync is
    /// required.
    #[test]
    fn the_token_transfers_decode_takes_exactly_one_record_and_names_the_row() {
        let key = keys::encode_token_transfer_key(&[0xA7u8; 32], 100, 0);
        let record = make_transfer_record(
            &[0x01; 32],
            100,
            None,
            &[0x0A; 32],
            100_000_000,
            true,
            false,
        );
        let good = bincode::serialize(&record).unwrap();
        let decoded = TokenTransferRecord::decode_stored(&key, &good).unwrap();
        assert_eq!(format!("{decoded:?}"), format!("{record:?}"));

        let refused: Vec<(&str, usize, bool)> = transfer_rows_that_are_not_one_record()
            .into_iter()
            .map(|(name, value)| {
                let words = TokenTransferRecord::decode_stored(&key, &value)
                    .map(|record| format!("{record:?}"))
                    .expect_err(name)
                    .to_string();
                let named = words.starts_with(&format!(
                    "token_transfers row key=0x{} of {} bytes is not a stored TokenTransferRecord (",
                    bytes_to_hex(&key),
                    value.len()
                )) && words.ends_with("): written by another layout, re-sync required");
                assert!(named, "{name}: {words}");
                (name, value.len(), named)
            })
            .collect();
        assert_eq!(
            refused,
            vec![
                (
                    "a layout-10 row (a fixed u128 amount of 16,778,497)",
                    115,
                    true
                ),
                ("a row with one byte left over", 105, true),
                ("a row cut inside its compact value", 92, true),
            ]
        );
    }

    /// Round 6 (B): both readers of the store refuse a `token_transfers` row
    /// that is not exactly one record, and the refusal names the row: the
    /// column family, the key, and that a re-sync is required.
    #[test]
    fn a_token_transfers_row_that_is_not_exactly_one_record_is_refused_by_both_readers() {
        let type_hash = [0xA7u8; 32];
        let key = keys::encode_token_transfer_key(&type_hash, 100, 0);
        let mut failures = Vec::new();
        for (name, value) in transfer_rows_that_are_not_one_record() {
            let (_dir, store) = test_store();
            store
                .put_cf(store.cf_token_transfers(), &key, &value)
                .unwrap();
            let read = [
                (
                    "list_token_transfers",
                    store
                        .list_token_transfers(&type_hash, 10, None)
                        .map(|rows| format!("{rows:?}")),
                ),
                (
                    "list_token_activities",
                    store
                        .list_token_activities(&type_hash, 10, None)
                        .map(|rows| format!("{rows:?}")),
                ),
            ];
            for (reader, result) in read {
                match result {
                    Ok(rows) => failures.push(format!("{name}: {reader} read it as {rows}")),
                    Err(error) => {
                        let words = format!("{error:#}");
                        if !(words.contains("token_transfers row")
                            && words.contains(&bytes_to_hex(&key))
                            && words.contains("re-sync required"))
                        {
                            failures.push(format!(
                                "{name}: {reader} refused it without naming the row: {words}"
                            ));
                        }
                    }
                }
            }
        }
        assert!(failures.is_empty(), "\n{}", failures.join("\n"));
    }

    #[test]
    fn test_list_token_transfers_cursor_i32_max_does_not_overflow() {
        let (_dir, store) = test_store();
        let type_hash = [0xA6u8; 32];
        let tx_hash = [0x01u8; 32];
        let lock = [0x0Au8; 32];

        let mut batch = StoreBatch::new(&store);
        batch.put_token_transfer(
            &type_hash,
            100,
            0,
            &make_transfer_record(&tx_hash, 100, None, &lock, 100, true, false),
        );
        batch.commit().unwrap();

        // Verify i32::MAX as cursor tx_idx does not cause overflow.
        // With descending tx_idx encoding, i32::MAX lands at the start of
        // block 100's entries (before tx_idx=0), so the entry IS returned.
        let page = store
            .list_token_transfers(&type_hash, 10, Some((100, i32::MAX)))
            .unwrap();
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].0, 100); // block_num
        assert_eq!(page[0].1, 0); // tx_idx
    }

    #[test]
    fn test_list_token_activities_rejects_non_32_byte_type_hash() {
        let (_dir, store) = test_store();

        let err = store
            .list_token_activities(&[0x01; 31], 10, None)
            .unwrap_err();
        assert!(err
            .to_string()
            .contains("list_token_activities expects 32-byte type_hash"));
    }

    #[test]
    fn test_list_token_transfers_rejects_non_32_byte_type_hash() {
        let (_dir, store) = test_store();

        let err = store
            .list_token_transfers(&[0x01; 31], 10, None)
            .unwrap_err();
        assert!(err
            .to_string()
            .contains("list_token_transfers expects 32-byte type_hash"));
    }

    #[test]
    fn test_list_token_activities_mixed_actions() {
        let (_dir, store) = test_store();
        let type_hash = [0xA4u8; 32];
        let tx_hash = [0x01u8; 32];
        let lock_a = [0x0Au8; 32];
        let lock_b = [0x0Bu8; 32];

        // mint + transfer in same tx
        let mut batch = StoreBatch::new(&store);
        batch.put_token_transfer(
            &type_hash,
            100,
            0,
            &make_transfer_record(&tx_hash, 100, None, &lock_a, 1000, true, false),
        );
        batch.put_token_transfer(
            &type_hash,
            100,
            1,
            &make_transfer_record(&tx_hash, 100, Some(&lock_a), &lock_b, 500, false, false),
        );
        batch.commit().unwrap();

        let result = store.list_token_activities(&type_hash, 10, None).unwrap();
        assert_eq!(result.len(), 1);
        let actions = &result[0].2.actions;
        assert_eq!(actions.len(), 2);
        assert!(actions.iter().any(|a| matches!(a, AssetAction::Mint)));
        assert!(actions.iter().any(|a| matches!(a, AssetAction::Transfer)));
    }

    #[test]
    fn test_list_token_activities_dedup_actions() {
        let (_dir, store) = test_store();
        let type_hash = [0xA5u8; 32];
        let tx_hash = [0x01u8; 32];
        let lock_a = [0x0Au8; 32];
        let lock_b = [0x0Bu8; 32];
        let lock_c = [0x0Cu8; 32];

        // Multiple plain transfers → single Transfer action
        let mut batch = StoreBatch::new(&store);
        batch.put_token_transfer(
            &type_hash,
            100,
            0,
            &make_transfer_record(&tx_hash, 100, Some(&lock_a), &lock_b, 500, false, false),
        );
        batch.put_token_transfer(
            &type_hash,
            100,
            1,
            &make_transfer_record(&tx_hash, 100, Some(&lock_b), &lock_c, 300, false, false),
        );
        batch.commit().unwrap();

        let result = store.list_token_activities(&type_hash, 10, None).unwrap();
        assert_eq!(result.len(), 1);
        let actions = &result[0].2.actions;
        assert_eq!(actions.len(), 1);
        assert!(matches!(actions[0], AssetAction::Transfer));
    }
}
