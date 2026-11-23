use std::fmt;
use std::str::FromStr;

use ckb_types::U256;

/// Exact aggregate balance for fungible tokens: THE type of every token
/// amount that is a SUM (a party's side of a transaction and its net, a
/// transfer's netted amount, a holder's balance, a supply, a day's minted or
/// burnt sum).
///
/// A single sUDT / xUDT cell stores a `u128` amount, and a cell's own amount
/// stays a `u128`. A sum of cells is wider, and a valid chain reaches it: in
/// owner mode the token scripts check no amount, so one lock's cells of one
/// token in one transaction can sum above `u128::MAX`. The width here is 256
/// bits. What a chain can reach is far below it: a sum of `n` cell amounts is
/// below `n × 2^128`, and no chain holds 2^64 cells, so every sum is below
/// 2^192 ([`Self::add_cell_amount`]).
///
/// The fixed-width representation also keeps RocksDB ranked keys
/// lexicographically sortable.
#[derive(Clone, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TokenBalance(U256);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TokenBalanceError {
    #[error("token balance encoding must be exactly {expected} bytes, got {actual}")]
    InvalidEncodedLength { expected: usize, actual: usize },
    #[error("invalid token balance encoding: {0}")]
    InvalidEncoding(String),
    #[error("invalid token balance decimal `{value}`: {reason}")]
    InvalidDecimal { value: String, reason: String },
}

impl TokenBalance {
    pub const ENCODED_LEN: usize = 32;

    pub fn zero() -> Self {
        Self(U256::zero())
    }

    pub fn is_zero(&self) -> bool {
        self.0.is_zero()
    }

    pub fn checked_add(&self, rhs: &Self) -> Option<Self> {
        self.0.checked_add(&rhs.0).map(Self)
    }

    pub fn checked_sub(&self, rhs: &Self) -> Option<Self> {
        self.0.checked_sub(&rhs.0).map(Self)
    }

    /// Add one cell's own amount to a sum of cell amounts.
    ///
    /// It cannot overflow, so it returns nothing to check: the sum of `n`
    /// `u128` amounts is below `n × 2^128`, and 256 bits hold it until `n`
    /// reaches 2^128, which no slice of cells (at most `usize::MAX` < 2^64
    /// of them), no block and no chain has. The panic states that
    /// arithmetic; it is not a refusal a chain can meet.
    pub fn add_cell_amount(&mut self, amount: u128) {
        self.0 = self
            .0
            .checked_add(&U256::from(amount))
            .expect("a sum of fewer than 2^128 u128 cell amounts fits 256 bits");
    }

    /// The value at the on-chain cell width, or `None` when the sum has grown
    /// past a single cell's `u128`.
    ///
    /// No sync, pool or API path narrows a sum: a sum stays in this type from
    /// where it is made to where it is stored and served. What calls this
    /// are tests, to state a value that fits a cell or to say that a sum has
    /// left the cell's width.
    pub fn to_u128(&self) -> Option<u128> {
        let bytes = self.to_be_bytes();
        let (high, low) = bytes.split_at(Self::ENCODED_LEN - 16);
        if high.iter().any(|byte| *byte != 0) {
            return None;
        }
        Some(u128::from_be_bytes(
            low.try_into().expect("low half is exactly 16 bytes"),
        ))
    }

    /// Stable RocksDB representation: fixed-width unsigned big-endian.
    pub fn to_be_bytes(&self) -> [u8; Self::ENCODED_LEN] {
        let mut bytes = [0u8; Self::ENCODED_LEN];
        self.0
            .into_big_endian(&mut bytes)
            .expect("TokenBalance output has the fixed U256 width");
        bytes
    }

    pub fn from_be_bytes(bytes: &[u8]) -> Result<Self, TokenBalanceError> {
        if bytes.len() != Self::ENCODED_LEN {
            return Err(TokenBalanceError::InvalidEncodedLength {
                expected: Self::ENCODED_LEN,
                actual: bytes.len(),
            });
        }
        U256::from_big_endian(bytes)
            .map(Self)
            .map_err(|err| TokenBalanceError::InvalidEncoding(err.to_string()))
    }
}

/// Serialized as its fixed 32-byte big-endian form (the RocksDB key form), so
/// a bincode row holding a balance has a fixed width.
impl serde::Serialize for TokenBalance {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_be_bytes().serialize(serializer)
    }
}

impl<'de> serde::Deserialize<'de> for TokenBalance {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let bytes = <[u8; Self::ENCODED_LEN]>::deserialize(deserializer)?;
        Self::from_be_bytes(&bytes).map_err(serde::de::Error::custom)
    }
}

/// The stored form of a sum in a row that is written for every token
/// movement (a `tx_actions` token delta, a `token_transfers` row), where the
/// usual value is small: one length byte `n` (0 to 32) and the value's `n`
/// big-endian bytes without a leading zero byte. One encoding for every
/// value: 100,000,000 (one token of 8 decimals) is `04 05 f5 e1 00`, 5 bytes
/// where a fixed `u128` took 16; `u128::MAX` is 17 bytes, the widest value
/// 33. A serde `with`
/// module (`#[serde(with = "ckbadger_common::token::compact")]`), written
/// for bincode's fixed-width form, where a tuple has no length prefix and a
/// `u8` is one byte.
///
/// Decoding the field is strict: a length above 32, or a leading zero byte
/// (a value has ONE encoding), is an error. That alone does not make a ROW
/// strict: with a variable-length field inside, the bytes of another layout
/// can decode as a wrong value and leave bytes over. Each row that holds
/// this form is therefore decoded as exactly one record, bytes left over
/// refused (the store's `decode_stored_tx_actions` and
/// `TokenTransferRecord::decode_stored`).
pub mod compact {
    use super::TokenBalance;
    use serde::de::{Error as _, SeqAccess, Visitor};
    use serde::ser::SerializeTuple;

    /// Writes the length byte and the value's big-endian bytes without
    /// leading zero bytes (none for 0), from the value's 32 bytes on the
    /// stack: no heap allocation. A row is serialized twice for every write
    /// (a size pass and a write pass), for every item delta and transfer row
    /// of a sync.
    pub fn serialize<S: serde::Serializer>(
        value: &TokenBalance,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let bytes = value.to_be_bytes();
        let first = bytes
            .iter()
            .position(|byte| *byte != 0)
            .unwrap_or(bytes.len());
        let significant = &bytes[first..];
        let mut tuple = serializer.serialize_tuple(1 + significant.len())?;
        tuple.serialize_element(&(significant.len() as u8))?;
        for byte in significant {
            tuple.serialize_element(byte)?;
        }
        tuple.end()
    }

    /// Reads the form back into 32 bytes on the stack: no heap allocation
    /// for a value that decodes (a refusal formats its words).
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<TokenBalance, D::Error> {
        struct Compact;
        impl<'de> Visitor<'de> for Compact {
            type Value = TokenBalance;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a length byte and that many big-endian bytes of a token sum")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<TokenBalance, A::Error> {
                let len: u8 = seq
                    .next_element()?
                    .ok_or_else(|| A::Error::custom("compact token sum: no length byte"))?;
                let len = usize::from(len);
                if len > TokenBalance::ENCODED_LEN {
                    return Err(A::Error::custom(format!(
                        "compact token sum of {len} bytes (at most {})",
                        TokenBalance::ENCODED_LEN
                    )));
                }
                let mut bytes = [0u8; TokenBalance::ENCODED_LEN];
                let start = TokenBalance::ENCODED_LEN - len;
                for slot in &mut bytes[start..] {
                    *slot = seq.next_element()?.ok_or_else(|| {
                        A::Error::custom(format!("compact token sum: fewer than {len} bytes"))
                    })?;
                }
                if len > 0 && bytes[start] == 0 {
                    return Err(A::Error::custom(
                        "compact token sum with a leading zero byte (a value has one encoding)",
                    ));
                }
                TokenBalance::from_be_bytes(&bytes).map_err(A::Error::custom)
            }
        }
        deserializer.deserialize_tuple(1 + TokenBalance::ENCODED_LEN, Compact)
    }
}

impl From<u128> for TokenBalance {
    fn from(value: u128) -> Self {
        Self(U256::from(value))
    }
}

impl From<&TokenBalance> for TokenBalance {
    fn from(value: &TokenBalance) -> Self {
        value.clone()
    }
}

impl PartialEq<u128> for TokenBalance {
    fn eq(&self, other: &u128) -> bool {
        self == &Self::from(*other)
    }
}

impl fmt::Debug for TokenBalance {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, formatter)
    }
}

impl fmt::Display for TokenBalance {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, formatter)
    }
}

impl FromStr for TokenBalance {
    type Err = TokenBalanceError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        U256::from_dec_str(value)
            .map(Self)
            .map_err(|err| TokenBalanceError::InvalidDecimal {
                value: value.to_owned(),
                reason: err.to_string(),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregate_above_u128_round_trips_exactly() {
        let amount = TokenBalance::from(200u128 << 120);
        let total = amount.checked_add(&amount).unwrap();

        assert_eq!(total.to_string(), "531691198313966349161522824112137830400");
        let max_u128 = TokenBalance::from(u128::MAX);
        assert!(total > max_u128);
        assert_eq!(
            TokenBalance::from_be_bytes(&total.to_be_bytes()).unwrap(),
            total
        );
        assert_eq!(total.to_string().parse::<TokenBalance>().unwrap(), total);
    }

    #[test]
    fn fixed_width_decode_rejects_wrong_length() {
        let error = TokenBalance::from_be_bytes(&[0u8; 16]).unwrap_err();
        assert_eq!(
            error,
            TokenBalanceError::InvalidEncodedLength {
                expected: 32,
                actual: 16
            }
        );
    }

    #[test]
    fn to_u128_narrows_only_within_the_cell_width() {
        assert_eq!(TokenBalance::zero().to_u128(), Some(0));
        assert_eq!(TokenBalance::from(u128::MAX).to_u128(), Some(u128::MAX));

        let above = TokenBalance::from(u128::MAX)
            .checked_add(&TokenBalance::from(1))
            .unwrap();
        assert_eq!(above.to_u128(), None);
    }

    #[test]
    fn bincode_form_is_the_fixed_32_byte_big_endian_form() {
        let above = TokenBalance::from(u128::MAX)
            .checked_add(&TokenBalance::from(7))
            .unwrap();
        let encoded = bincode::serialize(&above).unwrap();
        assert_eq!(encoded, above.to_be_bytes());
        assert_eq!(
            bincode::deserialize::<TokenBalance>(&encoded).unwrap(),
            above
        );
    }

    /// The compact stored form (`compact`): its bytes for the usual value,
    /// for zero, for `u128::MAX` and for the widest value; a round trip of
    /// each; and the strict decode.
    #[test]
    fn the_compact_form_is_a_length_byte_and_the_significant_bytes() {
        #[derive(serde::Serialize, serde::Deserialize, Debug, PartialEq)]
        struct Row(#[serde(with = "compact")] TokenBalance, u8);
        let widest = TokenBalance::from_be_bytes(&[0xFF; 32]).unwrap();
        let twice_max = TokenBalance::from(u128::MAX)
            .checked_add(&TokenBalance::from(u128::MAX))
            .unwrap();
        for (value, bytes) in [
            (TokenBalance::zero(), vec![0u8]),
            (TokenBalance::from(1), vec![1, 1]),
            (
                TokenBalance::from(100_000_000),
                vec![4, 0x05, 0xf5, 0xe1, 0x00],
            ),
            (
                TokenBalance::from(u128::MAX),
                [vec![16u8], vec![0xFF; 16]].concat(),
            ),
            (
                twice_max,
                [vec![17u8, 0x01], vec![0xFF; 15], vec![0xFE]].concat(),
            ),
            (widest, [vec![32u8], vec![0xFF; 32]].concat()),
        ] {
            // the field after it shows where the value ends
            let row = Row(value, 0xAB);
            let encoded = bincode::serialize(&row).unwrap();
            assert_eq!(encoded, [bytes.clone(), vec![0xAB]].concat(), "{}", row.0);
            assert_eq!(bincode::deserialize::<Row>(&encoded).unwrap(), row);
        }
        for (bad, why) in [
            (vec![33u8], "at most 32"),
            (vec![2u8, 0x00, 0x01, 0xAB], "leading zero byte"),
        ] {
            let error = bincode::deserialize::<Row>(&bad).unwrap_err().to_string();
            assert!(error.contains(why), "{error}");
        }
    }

    /// Counts the heap allocations of the CURRENT thread in this test
    /// binary (tests run in parallel: a thread's own count keeps another
    /// test's allocations out of a measurement).
    struct CountingAllocator;

    thread_local! {
        static ALLOCATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    // SAFETY: every call is handed to the system allocator unchanged; the
    // count touches a thread-local `Cell` only and allocates nothing.
    unsafe impl std::alloc::GlobalAlloc for CountingAllocator {
        unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
            let _ = ALLOCATIONS.try_with(|count| count.set(count.get() + 1));
            std::alloc::System.alloc(layout)
        }

        unsafe fn dealloc(&self, pointer: *mut u8, layout: std::alloc::Layout) {
            std::alloc::System.dealloc(pointer, layout)
        }
    }

    #[global_allocator]
    static COUNTING: CountingAllocator = CountingAllocator;

    fn allocations_of_this_thread() -> usize {
        ALLOCATIONS.with(|count| count.get())
    }

    /// Round 6 (A): the compact form costs no heap allocation. A row that
    /// holds one is serialized twice for every write (a size pass and a
    /// write pass) and is written for every token, object and identity delta
    /// and every transfer row of a sync, where the fixed `u128` it replaced
    /// allocated nothing. Both passes into a buffer on the stack, and the
    /// decode, for the usual value, for zero, for a count of 1, for
    /// `u128::MAX`, for a sum above it and for the widest value: none
    /// allocates.
    #[test]
    fn the_compact_form_is_written_and_read_without_a_heap_allocation() {
        #[derive(serde::Serialize, serde::Deserialize, Debug, PartialEq)]
        struct Row(#[serde(with = "compact")] TokenBalance, u8);
        let mut twice_max = TokenBalance::from(u128::MAX);
        twice_max.add_cell_amount(u128::MAX);
        let rows = [
            Row(TokenBalance::zero(), 0xAB),
            Row(TokenBalance::from(1), 0xAB),
            Row(TokenBalance::from(100_000_000), 0xAB),
            Row(TokenBalance::from(u128::MAX), 0xAB),
            Row(twice_max, 0xAB),
            Row(TokenBalance::from_be_bytes(&[0xFF; 32]).unwrap(), 0xAB),
        ];
        let mut made = Vec::new();
        for row in &rows {
            let mut buffer = [0u8; 34];
            let before = allocations_of_this_thread();
            let size = bincode::serialized_size(row).unwrap() as usize;
            bincode::serialize_into(&mut buffer[..size], row).unwrap();
            let after_writing = allocations_of_this_thread();
            let decoded: Row = bincode::deserialize(&buffer[..size]).unwrap();
            let after_reading = allocations_of_this_thread();
            assert_eq!(&decoded, row);
            made.push((
                row.0.to_string(),
                after_writing - before,
                after_reading - after_writing,
            ));
        }
        let none: Vec<(String, usize, usize)> =
            rows.iter().map(|row| (row.0.to_string(), 0, 0)).collect();
        assert_eq!(
            made, none,
            "(value, allocations of the size pass and the write pass, allocations of the decode)"
        );
    }

    #[test]
    fn add_cell_amount_sums_past_u128_exactly() {
        let mut sum = TokenBalance::zero();
        for _ in 0..3 {
            sum.add_cell_amount(u128::MAX);
        }
        assert_eq!(sum.to_string(), "1020847100762815390390123822295304634365");
        assert_eq!(sum.to_u128(), None);
    }

    #[test]
    fn checked_sub_rejects_underflow() {
        assert!(TokenBalance::zero()
            .checked_sub(&TokenBalance::from(1))
            .is_none());
    }
}
