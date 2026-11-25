//! A Fiber commitment's delay: the eight bytes `args[20..28]` a commitment
//! lock reads as a CKB `since` value (RFC 0017). They are chain-controlled —
//! the lock accepts any value when the cell is created, and the indexer tracks
//! the channel whatever they are — so they are decoded by a TOTAL function:
//! every u64 has a description, none is an error.
//!
//! The bit layout is CKB's own, not a reading of the RFC from memory:
//! `ckb-verification` 1.2.1 `src/transaction_verifier.rs` (`Since`, `:584–638`;
//! `SinceVerifier::verify`, `:783–805`) and `ckb-types` 0.119.0
//! `src/core/extras.rs` (`EpochNumberWithFraction`, `:387–403`, `normalize`
//! `:483`, `is_well_formed_increment` `:531`):
//!
//! - bit 63: relative (set) or absolute;
//! - bits 61–62, the metric: `00` block number, `01` epoch with fraction,
//!   `10` timestamp (seconds), `11` none (`flags_is_valid` rejects it);
//! - bits 56–60: reserved, must be zero (`flags_is_valid`);
//! - bits 0–55, the value; an epoch is number (bits 0–23), index (24–39) and
//!   length (40–55), well formed when `length > index` or both are zero
//!   (`0/0` normalizes to `0/1`); a timestamp is valid only while its
//!   milliseconds fit a u64 (`extract_metric`: `value.checked_mul(1000)`).
//!
//! A valid relative epoch — the delay every deployed lock's first settlement
//! compares with the spend's `since` — is [`FiberEpochDelay`]
//! (`delayEpochDecoded`); every other value is [`FiberDelaySince`]
//! (`delaySince`), which describes it and claims nothing about readiness.
use serde::{Deserialize, Serialize};

const RELATIVE_FLAG: u64 = 1 << 63;
const METRIC_MASK: u64 = 0x6000_0000_0000_0000;
const METRIC_BLOCK_NUMBER: u64 = 0x0000_0000_0000_0000;
const METRIC_EPOCH: u64 = 0x2000_0000_0000_0000;
const METRIC_TIMESTAMP: u64 = 0x4000_0000_0000_0000;
const REMAIN_FLAGS: u64 = 0x1f00_0000_0000_0000;
const VALUE_MASK: u64 = 0x00ff_ffff_ffff_ffff;

/// A delay that is a valid relative epoch `since`: `epochs + index/length`
/// epochs after the commitment cell's block (`delayEpochDecoded`). Relative by
/// its shape: any other `since` is a [`FiberDelaySince`], which carries bit 63.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FiberEpochDelay {
    pub epochs: u64,
    pub index: u64,
    /// The encoded `0/0` is normalized to `0/1`, as CKB does.
    pub length: u64,
}

/// What bits 61–62 of a `since` name its value as.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SinceMetric {
    BlockNumber,
    Epoch,
    Timestamp,
}

/// A delay that is not a valid relative epoch `since`, described as the
/// `since` it is (`delaySince`): absolute, another metric, or a value CKB's
/// own rules reject.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FiberDelaySince {
    /// The eight bytes as an exact u64 decimal string (above 2^53 whenever
    /// bit 63 is set, where a JSON number would be rounded).
    pub raw: String,
    /// Bit 63.
    pub relative: bool,
    /// Bits 61–62; `None` for `11`, which names no metric.
    pub metric: Option<SinceMetric>,
    /// Bits 0–55 read under the metric: a block count or block number, or
    /// seconds, as an exact decimal string; an epoch as `number+index/length`
    /// (`0/0` normalized to `0/1`, any other fraction as encoded). `None`
    /// when the metric is `None`.
    pub value: Option<String>,
    /// Whether CKB's since rules accept this value: reserved bits zero, a
    /// metric, an epoch fraction well formed, a timestamp whose milliseconds
    /// fit a u64.
    pub valid: bool,
}

/// A commitment delay, decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FiberDelay {
    RelativeEpoch(FiberEpochDelay),
    Since(FiberDelaySince),
}

/// THE decoder of a commitment delay: total over u64.
pub fn decode_delay(raw: u64) -> FiberDelay {
    let relative = raw & RELATIVE_FLAG != 0;
    let reserved_clear = raw & REMAIN_FLAGS == 0;
    let value = raw & VALUE_MASK;
    let (metric, shown, metric_valid) = match raw & METRIC_MASK {
        METRIC_BLOCK_NUMBER => (
            Some(SinceMetric::BlockNumber),
            Some(value.to_string()),
            true,
        ),
        METRIC_EPOCH => {
            let number = value & 0xff_ffff;
            let index = (value >> 24) & 0xffff;
            let length = (value >> 40) & 0xffff;
            let zero_fraction = length == 0 && index == 0;
            let well_formed = length > index || zero_fraction;
            let length = if zero_fraction { 1 } else { length };
            if relative && reserved_clear && well_formed {
                return FiberDelay::RelativeEpoch(FiberEpochDelay {
                    epochs: number,
                    index,
                    length,
                });
            }
            (
                Some(SinceMetric::Epoch),
                Some(format!("{number}+{index}/{length}")),
                well_formed,
            )
        }
        METRIC_TIMESTAMP => (
            Some(SinceMetric::Timestamp),
            Some(value.to_string()),
            value.checked_mul(1000).is_some(),
        ),
        _ => (None, None, false),
    };
    FiberDelay::Since(FiberDelaySince {
        raw: raw.to_string(),
        relative,
        metric,
        value: shown,
        valid: reserved_clear && metric_valid,
    })
}

/// The response fields of an optional delay (`delayEpochDecoded`,
/// `delaySince`): exactly one is set when there is a delay, neither when there
/// is none (before a force close, and for the testnet P2WSH commitment, whose
/// delay is in its witness script).
pub fn delay_fields(raw: Option<u64>) -> (Option<FiberEpochDelay>, Option<FiberDelaySince>) {
    match raw.map(decode_delay) {
        None => (None, None),
        Some(FiberDelay::RelativeEpoch(epoch)) => (Some(epoch), None),
        Some(FiberDelay::Since(since)) => (None, Some(since)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn since(
        raw: u64,
        relative: bool,
        metric: Option<SinceMetric>,
        value: Option<&str>,
        valid: bool,
    ) -> FiberDelay {
        FiberDelay::Since(FiberDelaySince {
            raw: raw.to_string(),
            relative,
            metric,
            value: value.map(str::to_string),
            valid,
        })
    }

    fn epoch(epochs: u64, index: u64, length: u64) -> FiberDelay {
        FiberDelay::RelativeEpoch(FiberEpochDelay {
            epochs,
            index,
            length,
        })
    }

    /// Every case CKB's since rules distinguish, each decoded to its shape.
    #[test]
    fn every_since_value_decodes_to_its_shape() {
        use SinceMetric::*;
        let cases: Vec<(u64, FiberDelay)> = vec![
            // Relative epochs: the real commitments' 6 + 0/256, 6 epochs, and
            // the encoded 0/0 normalized to 0/1 (`normalize`).
            (0xa001_0000_0000_0006, epoch(6, 0, 256)),
            (0xa000_0000_0000_0006, epoch(6, 0, 1)),
            (0xa000_0300_0200_0001, epoch(1, 2, 3)),
            // A relative epoch whose fraction is not well formed.
            (
                0xa000_0200_0200_0001,
                since(
                    0xa000_0200_0200_0001,
                    true,
                    Some(Epoch),
                    Some("1+2/2"),
                    false,
                ),
            ),
            (
                0xa000_0000_0100_0001,
                since(
                    0xa000_0000_0100_0001,
                    true,
                    Some(Epoch),
                    Some("1+1/0"),
                    false,
                ),
            ),
            // Reserved bits set: not a valid since, whatever the rest says.
            (
                0xa100_0000_0000_0006,
                since(
                    0xa100_0000_0000_0006,
                    true,
                    Some(Epoch),
                    Some("6+0/1"),
                    false,
                ),
            ),
            (
                0x0800_0000_0000_002a,
                since(
                    0x0800_0000_0000_002a,
                    false,
                    Some(BlockNumber),
                    Some("42"),
                    false,
                ),
            ),
            // Metric 11 names nothing.
            (
                0xe000_0000_0000_0006,
                since(0xe000_0000_0000_0006, true, None, None, false),
            ),
            (
                0x6000_0000_0000_0000,
                since(0x6000_0000_0000_0000, false, None, None, false),
            ),
            // Valid since values that are not a relative epoch.
            (0, since(0, false, Some(BlockNumber), Some("0"), true)),
            (42, since(42, false, Some(BlockNumber), Some("42"), true)),
            (
                0x8000_0000_0000_0064,
                since(
                    0x8000_0000_0000_0064,
                    true,
                    Some(BlockNumber),
                    Some("100"),
                    true,
                ),
            ),
            (
                0x2000_0a00_0300_00b4,
                since(
                    0x2000_0a00_0300_00b4,
                    false,
                    Some(Epoch),
                    Some("180+3/10"),
                    true,
                ),
            ),
            (
                0x4000_0000_6553_f100,
                since(
                    0x4000_0000_6553_f100,
                    false,
                    Some(Timestamp),
                    Some("1700000000"),
                    true,
                ),
            ),
            (
                0xc000_0000_0000_0e10,
                since(
                    0xc000_0000_0000_0e10,
                    true,
                    Some(Timestamp),
                    Some("3600"),
                    true,
                ),
            ),
            // A timestamp whose milliseconds overflow u64 (`checked_mul(1000)`).
            (
                0x4000_0000_0000_0000 | (u64::MAX / 1000 + 1),
                since(
                    0x4000_0000_0000_0000 | (u64::MAX / 1000 + 1),
                    false,
                    Some(Timestamp),
                    Some(&(u64::MAX / 1000 + 1).to_string()),
                    false,
                ),
            ),
            (
                0x4000_0000_0000_0000 | (u64::MAX / 1000),
                since(
                    0x4000_0000_0000_0000 | (u64::MAX / 1000),
                    false,
                    Some(Timestamp),
                    Some(&(u64::MAX / 1000).to_string()),
                    true,
                ),
            ),
            // The extremes.
            (u64::MAX, since(u64::MAX, true, None, None, false)),
        ];
        for (raw, expected) in cases {
            assert_eq!(decode_delay(raw), expected, "{raw:#x}");
        }
    }

    /// Total: no u64 is an error, and exactly one response field is set.
    #[test]
    fn every_delay_sets_exactly_one_response_field() {
        let mut raw: u64 = 0x9e37_79b9_7f4a_7c15;
        for _ in 0..100_000 {
            raw = raw.rotate_left(7) ^ raw.wrapping_mul(0x2545_f491_4f6c_dd1d);
            let (epoch, since) = delay_fields(Some(raw));
            assert!(epoch.is_some() != since.is_some(), "{raw:#x}");
            if let Some(epoch) = epoch {
                assert!(epoch.length > epoch.index, "{raw:#x}");
            }
        }
        assert_eq!(delay_fields(None), (None, None));
    }
}
