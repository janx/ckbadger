//! The values of the two code-cell indexes (STORE_LAYOUT 9, lane "scripts
//! list"): the facts a code cell carries for its whole life, fixed when it is
//! created, so the script list, a family's custody class and a version's
//! first deployment are read from these rows alone.
//!
//! - `cell_by_data_hash` (one row per code cell, live or consumed):
//!   [`CodeCellPlace`], the creating transaction's index in its block and the
//!   block's timestamp. The key holds the binary, the block and the out point.
//! - `live_code_cells_by_type` (one row per live code cell with a type
//!   script, Type ID included): [`LiveCodeCellValue`], the binary, whether the
//!   type script is the consensus Type ID script, and the cell's lock.
//!
//! Each value has ONE codec here; any other shape is refused, naming the key
//! and the lengths. There is no "empty value means an older row" branch: a
//! store of another layout is refused by its stamp before any read.

use crate::bytes_to_hex;

/// Width of a [`CodeCellPlace`] value: the transaction index (u32 BE) and the
/// block timestamp in ms (u64 BE).
pub const CODE_CELL_PLACE_SIZE: usize = 4 + 8;

/// Where and when a code cell was created: the `cell_by_data_hash` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeCellPlace {
    /// The creating transaction's index in its block.
    pub tx_index: u32,
    /// The creating block's timestamp (ms, the header's).
    pub timestamp_ms: u64,
}

impl CodeCellPlace {
    /// The place of a code cell created by the transaction at `tx_index` of a
    /// block stamped `timestamp_ms`, as the sync paths hold them (signed); a
    /// negative one is no chain's, refused naming both.
    pub fn new(tx_index: i32, timestamp_ms: i64) -> anyhow::Result<Self> {
        match (u32::try_from(tx_index), u64::try_from(timestamp_ms)) {
            (Ok(tx_index), Ok(timestamp_ms)) => Ok(Self {
                tx_index,
                timestamp_ms,
            }),
            _ => anyhow::bail!(
                "a code cell's place is a transaction index and a block timestamp of no \
                 chain: tx_index={tx_index}, timestamp_ms={timestamp_ms}"
            ),
        }
    }

    pub fn encode(&self) -> [u8; CODE_CELL_PLACE_SIZE] {
        let mut value = [0u8; CODE_CELL_PLACE_SIZE];
        value[..4].copy_from_slice(&self.tx_index.to_be_bytes());
        value[4..].copy_from_slice(&self.timestamp_ms.to_be_bytes());
        value
    }

    /// The value of the `cell_by_data_hash` row `key`; any other width is
    /// refused, naming the key and both lengths.
    pub fn decode(key: &[u8], value: &[u8]) -> anyhow::Result<Self> {
        let value: [u8; CODE_CELL_PLACE_SIZE] = value.try_into().map_err(|_| {
            anyhow::anyhow!(
                "cell_by_data_hash value of {} bytes, expected {CODE_CELL_PLACE_SIZE} (the \
                 creating transaction's index and the block's timestamp): key=0x{}",
                value.len(),
                bytes_to_hex(key)
            )
        })?;
        Ok(Self {
            tx_index: u32::from_be_bytes(value[..4].try_into().expect("4 bytes")),
            timestamp_ms: u64::from_be_bytes(value[4..].try_into().expect("8 bytes")),
        })
    }
}

/// A live code cell's lock script, as its `live_code_cells_by_type` row holds
/// it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CodeCellLock {
    pub code_hash: [u8; 32],
    /// One of CKB's hash types (0, 1, 2, 4).
    pub hash_type: u8,
    pub args: Vec<u8>,
}

impl CodeCellLock {
    /// The lock `(code_hash, hash_type, args)` as a cell holds it; a hash type
    /// CKB does not define is refused.
    pub fn new(code_hash: [u8; 32], hash_type: i16, args: Vec<u8>) -> anyhow::Result<Self> {
        let hash_type = u8::try_from(hash_type)
            .ok()
            .filter(|byte| ckbadger_common::hash_type_label(*byte).is_some())
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "code cell lock 0x{} has hash type {hash_type}, not a CKB hash type",
                    bytes_to_hex(&code_hash)
                )
            })?;
        Ok(Self {
            code_hash,
            hash_type,
            args,
        })
    }

    /// The lock script's hash (the custodian's address key).
    pub fn script_hash(&self) -> [u8; 32] {
        ckbadger_common::script_hash(&self.code_hash, self.hash_type, &self.args)
    }
}

/// The fixed part of a [`LiveCodeCellValue`]: binary (32), Type ID flag (1),
/// lock code hash (32), lock hash type (1); the lock args follow.
pub const LIVE_CODE_CELL_VALUE_FIXED_SIZE: usize = 32 + 1 + 32 + 1;

/// What a live code cell under a type script is: the `live_code_cells_by_type`
/// value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveCodeCellValue {
    /// The cell's data hash: the binary it holds.
    pub binary: [u8; 32],
    /// The type script is the consensus Type ID script
    /// (`keys::is_type_id_script`). Every cell under one type hash carries
    /// the one script, so every row under one type hash says the same.
    pub native_type_id: bool,
    pub lock: CodeCellLock,
}

impl LiveCodeCellValue {
    pub fn encode(&self) -> Vec<u8> {
        let mut value = Vec::with_capacity(LIVE_CODE_CELL_VALUE_FIXED_SIZE + self.lock.args.len());
        value.extend_from_slice(&self.binary);
        value.push(u8::from(self.native_type_id));
        value.extend_from_slice(&self.lock.code_hash);
        value.push(self.lock.hash_type);
        value.extend_from_slice(&self.lock.args);
        value
    }

    /// The value of the `live_code_cells_by_type` row `key`; a shorter value,
    /// a flag other than 0 or 1, or a lock hash type CKB does not define is
    /// refused, naming the key.
    pub fn decode(key: &[u8], value: &[u8]) -> anyhow::Result<Self> {
        anyhow::ensure!(
            value.len() >= LIVE_CODE_CELL_VALUE_FIXED_SIZE,
            "live_code_cells_by_type value of {} bytes, expected at least \
             {LIVE_CODE_CELL_VALUE_FIXED_SIZE} (binary, Type ID flag, lock code hash, lock hash \
             type, lock args): key=0x{}",
            value.len(),
            bytes_to_hex(key)
        );
        let native_type_id = match value[32] {
            0 => false,
            1 => true,
            other => anyhow::bail!(
                "live_code_cells_by_type value with Type ID flag {other}, expected 0 or 1: \
                 key=0x{}",
                bytes_to_hex(key)
            ),
        };
        let hash_type = value[65];
        anyhow::ensure!(
            ckbadger_common::hash_type_label(hash_type).is_some(),
            "live_code_cells_by_type value with lock hash type {hash_type}, not a CKB hash type: \
             key=0x{}",
            bytes_to_hex(key)
        );
        Ok(Self {
            binary: value[..32].try_into().expect("32 bytes"),
            native_type_id,
            lock: CodeCellLock {
                code_hash: value[33..65].try_into().expect("32 bytes"),
                hash_type,
                args: value[LIVE_CODE_CELL_VALUE_FIXED_SIZE..].to_vec(),
            },
        })
    }
}

/// A version's first code cell, read from the code index alone: its block,
/// out point and place ([`crate::CkbadgerStore::first_code_cell_of_version`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstCodeCell {
    pub block_number: i64,
    pub tx_hash: Vec<u8>,
    pub output_index: i16,
    pub place: CodeCellPlace,
}

/// One `cell_by_data_hash` row read back whole: its key's binary, block and
/// out point, its value's place, and which markers the domain store holds at
/// its out point (the verify export's row; lane "scripts list", round 4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeIndexRow {
    pub binary: [u8; 32],
    pub block_number: i64,
    pub tx_hash: Vec<u8>,
    pub output_index: i16,
    pub place: CodeCellPlace,
    /// `live_cells` holds the out point.
    pub live_marker: bool,
    /// `consumed_cells` holds the out point.
    pub consumed_marker: bool,
}

/// One `live_code_cells_by_type` row read back under its type hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveCodeCellRow {
    pub tx_hash: Vec<u8>,
    pub output_index: i16,
    pub value: LiveCodeCellValue,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lock() -> CodeCellLock {
        CodeCellLock::new([0x9b; 32], 1, vec![0x45; 20]).unwrap()
    }

    /// Lane "scripts list": the code index's value is the creating
    /// transaction's index and the block's timestamp, 12 bytes, read back as
    /// written; any other width is refused, naming the key and the lengths.
    #[test]
    fn a_code_cell_place_round_trips_and_any_other_width_is_refused() {
        let place = CodeCellPlace::new(3, 1_573_852_190_812).unwrap();
        let bytes = place.encode();
        assert_eq!(
            bytes.to_vec(),
            [
                vec![0, 0, 0, 3],
                1_573_852_190_812u64.to_be_bytes().to_vec()
            ]
            .concat()
        );
        assert_eq!(CodeCellPlace::decode(b"key", &bytes).unwrap(), place);
        for width in [0, 11, 13] {
            let refused = CodeCellPlace::decode(&[0xab; 74], &vec![0; width])
                .unwrap_err()
                .to_string();
            assert!(
                refused.contains(&format!("value of {width} bytes, expected 12"))
                    && refused.contains(&format!("key=0x{}", "ab".repeat(74))),
                "{refused}"
            );
        }
        for (tx_index, timestamp_ms) in [(-1, 0), (0, -1)] {
            assert!(CodeCellPlace::new(tx_index, timestamp_ms).is_err());
        }
    }

    /// Lane "scripts list": a live code cell's value (binary, Type ID flag,
    /// lock) round-trips with lock args of any length; a short value, a flag
    /// other than 0 or 1 and a lock hash type CKB does not define are refused,
    /// naming the key.
    #[test]
    fn a_live_code_cell_value_round_trips_and_every_other_shape_is_refused() {
        for (native_type_id, args) in [(true, vec![]), (false, vec![0x45; 20]), (false, vec![7])] {
            let value = LiveCodeCellValue {
                binary: [0xb1; 32],
                native_type_id,
                lock: CodeCellLock { args, ..lock() },
            };
            let bytes = value.encode();
            assert_eq!(bytes.len(), 66 + value.lock.args.len());
            assert_eq!(&bytes[..32], &[0xb1; 32]);
            assert_eq!(bytes[32], u8::from(native_type_id));
            assert_eq!(&bytes[33..65], &[0x9b; 32]);
            assert_eq!(bytes[65], 1);
            assert_eq!(LiveCodeCellValue::decode(b"key", &bytes).unwrap(), value);
        }
        let good = LiveCodeCellValue {
            binary: [0xb1; 32],
            native_type_id: false,
            lock: lock(),
        }
        .encode();
        let key = [0xcd; 66];
        for (bytes, fault) in [
            (
                good[..32].to_vec(),
                "value of 32 bytes, expected at least 66",
            ),
            (
                good[..65].to_vec(),
                "value of 65 bytes, expected at least 66",
            ),
            (
                [&good[..32], &[2], &good[33..]].concat(),
                "Type ID flag 2, expected 0 or 1",
            ),
            (
                [&good[..65], &[3], &good[66..]].concat(),
                "lock hash type 3, not a CKB hash type",
            ),
        ] {
            let refused = LiveCodeCellValue::decode(&key, &bytes)
                .unwrap_err()
                .to_string();
            assert!(
                refused.contains(fault) && refused.contains(&format!("key=0x{}", "cd".repeat(66))),
                "{fault}: {refused}"
            );
        }
        assert!(CodeCellLock::new([0; 32], 3, vec![]).is_err());
        assert!(CodeCellLock::new([0; 32], -1, vec![]).is_err());
        assert_eq!(
            lock().script_hash(),
            ckbadger_common::script_hash(&[0x9b; 32], 1, &[0x45; 20])
        );
    }
}
