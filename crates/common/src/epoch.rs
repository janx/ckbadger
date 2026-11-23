//! The one rule for the epoch a block header states.
//!
//! Every header after genesis passes CKB's header verifier, whose
//! `EpochNumberWithFraction::is_well_formed` asks index < length; the genesis
//! header carries the zero epoch (`build_genesis`:
//! `EpochNumberWithFraction::new_unchecked(0, 0, 0)`, CKB's `is_genesis`), the
//! one header with no length. So the zero epoch is block 0's alone; on a later
//! block it is a decode or write bug, as is any index at or past its length.
//! The API (`/statistics/network`) and the TUI (reading that endpoint) both
//! apply it through [`header_epoch`]; the frontend's `checkHeaderEpoch` is the
//! same rule in TypeScript.

/// Where block `block`'s header puts it in its epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderEpoch {
    /// The zero epoch, `0(0/0)`, CKB builds the genesis header with. It
    /// states no length, so no position.
    Genesis,
    /// Index `index` of epoch `number`, `0 <= index < length`.
    InEpoch {
        number: i64,
        index: i32,
        length: i32,
    },
}

/// A header epoch no CKB header can state, naming the block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum HeaderEpochError {
    /// The zero epoch on a block after genesis.
    #[error(
        "block {block}: epoch 0(0/0) is the genesis header's alone; every later header states \
         its epoch's length"
    )]
    ZeroEpochAfterGenesis { block: i64 },
    /// A negative field, a length of 0 outside the zero epoch, or an index at
    /// or past its length.
    #[error("invalid epoch progress on block {block}: epoch {number}({index}/{length})")]
    Malformed {
        block: i64,
        number: i64,
        index: i32,
        length: i32,
    },
}

/// The epoch block `block`'s header states as `number(index/length)`: the
/// genesis zero epoch (block 0 only) or the block's position in its epoch.
pub fn header_epoch(
    block: i64,
    number: i64,
    index: i32,
    length: i32,
) -> Result<HeaderEpoch, HeaderEpochError> {
    if (number, index, length) == (0, 0, 0) {
        return if block == 0 {
            Ok(HeaderEpoch::Genesis)
        } else {
            Err(HeaderEpochError::ZeroEpochAfterGenesis { block })
        };
    }
    if number < 0 || index < 0 || length <= 0 || index >= length {
        return Err(HeaderEpochError::Malformed {
            block,
            number,
            index,
            length,
        });
    }
    Ok(HeaderEpoch::InEpoch {
        number,
        index,
        length,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_index_inside_its_epoch_is_that_position() {
        assert_eq!(
            header_epoch(180_800, 100, 800, 1800),
            Ok(HeaderEpoch::InEpoch {
                number: 100,
                index: 800,
                length: 1800
            })
        );
        assert_eq!(
            header_epoch(1, 0, 1, 1000),
            Ok(HeaderEpoch::InEpoch {
                number: 0,
                index: 1,
                length: 1000
            })
        );
    }

    /// CKB builds the genesis header with the zero epoch (`build_genesis`:
    /// `EpochNumberWithFraction::new_unchecked(0, 0, 0)`): block 0's alone.
    #[test]
    fn the_zero_epoch_is_the_genesis_headers_alone() {
        assert_eq!(header_epoch(0, 0, 0, 0), Ok(HeaderEpoch::Genesis));
        let error = header_epoch(1, 0, 0, 0).unwrap_err();
        assert_eq!(error, HeaderEpochError::ZeroEpochAfterGenesis { block: 1 });
        assert_eq!(
            error.to_string(),
            "block 1: epoch 0(0/0) is the genesis header's alone; every later header states \
             its epoch's length"
        );
    }

    /// Every header after genesis passes CKB's `is_well_formed`: index < length.
    #[test]
    fn an_index_at_or_past_its_length_or_a_negative_field_is_refused() {
        for (block, number, index, length) in [
            (181_800, 100, 1800, 1800),
            (180_001, 100, 1, 0),
            (0, 0, 1, 0),
            (5, -1, 0, 1800),
            (5, 1, -1, 1800),
            (5, 1, 0, -1800),
        ] {
            let error = header_epoch(block, number, index, length).unwrap_err();
            assert_eq!(
                error,
                HeaderEpochError::Malformed {
                    block,
                    number,
                    index,
                    length
                }
            );
            assert_eq!(
                error.to_string(),
                format!(
                    "invalid epoch progress on block {block}: epoch {number}({index}/{length})"
                )
            );
        }
    }
}
