use std::collections::BTreeMap;

use ckbadger_common::TokenBalance;

use crate::rpc::{parse_hex_to_bytes, CellOutput, TransactionView};

use super::script::ScriptParser;

pub const SUDT_CODE_HASH: &str =
    "0x5e7a36a77e68eecc013dfa2fe6a23f3b6c344b04005808694ae6dd45eea4cfd5";

pub const XUDT_CODE_HASH_DATA1: &str =
    "0x50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95";

/// The xUDT's reference by `type` on mainnet (`docs/metadata/scripts/xudt.toml`).
pub const XUDT_CODE_HASH_TYPE_MAINNET: &str =
    "0xbfa35a9c38a676682b65ade8f02be164d48632281477e36f8dc2f41f79e56bfc";

/// The xUDT's reference by `type` on testnet: on mainnet no cell holds this
/// Type ID, so it runs no xUDT there (re-sync round E, rule 1).
pub const XUDT_CODE_HASH_TYPE_TESTNET: &str =
    "0x25c29dc317811a6f6f3985a7a9ebc4838bd388d19d0feeecf0bcd60f6c0975bb";

#[derive(Debug, Clone, PartialEq, Eq)]
/// A token's standard: which registered deployment its type script's pair
/// runs, by the registry (resync fix round 4, item 1, the lead's ruling): the
/// canonical xUDT, a deployment of the registry's xUDT-compatible list, or
/// sUDT. A chain fact; a label never states it.
pub enum UdtStandard {
    Sudt,
    Xudt,
    XudtCompatible,
}

impl UdtStandard {
    pub fn as_str(&self) -> &'static str {
        match self {
            UdtStandard::Sudt => "sudt",
            UdtStandard::Xudt => "xudt",
            UdtStandard::XudtCompatible => "xudt_compatible",
        }
    }

    /// THE predicate of the xUDT layout (its amount, its args and extension,
    /// its holders and transfers): the canonical xUDT and a compatible
    /// deployment alike. Everything that treats the two alike asks this, never
    /// the standard's string.
    pub fn is_xudt(&self) -> bool {
        matches!(self, UdtStandard::Xudt | UdtStandard::XudtCompatible)
    }

    pub fn from_standard_hint(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "sudt" => Some(UdtStandard::Sudt),
            "xudt" => Some(UdtStandard::Xudt),
            "xudt_compatible" => Some(UdtStandard::XudtCompatible),
            _ => None,
        }
    }

    pub fn parse(s: &str) -> Self {
        match Self::from_standard_hint(s) {
            Some(standard) => standard,
            None => panic!("unknown UDT standard '{}'", s),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ParsedUdtCell {
    pub type_script_hash: Vec<u8>,
    pub type_code_hash: Vec<u8>,
    pub type_hash_type: i16,
    pub type_args: Vec<u8>,
    pub lock_script_hash: Vec<u8>,
    pub amount: u128,
    pub standard: UdtStandard,
}

#[derive(Debug, Clone)]
pub struct ParsedUdtTransfer {
    pub type_script_hash: Vec<u8>,
    pub type_code_hash: Vec<u8>,
    pub type_hash_type: i16,
    pub type_args: Vec<u8>,
    pub from_lock_hash: Option<Vec<u8>>,
    pub to_lock_hash: Vec<u8>,
    /// The netted amount this transfer moves: a SUM of cell amounts, in the
    /// wide type. (A cell's own amount, [`ParsedUdtCell::amount`], is the
    /// chain's `u128`.)
    pub amount: TokenBalance,
    pub standard: UdtStandard,
    pub is_mint: bool,
    pub is_burn: bool,
}

pub struct UdtParser;

/// [`UdtParser::recorded_amount`]'s refusal: a cell of a UDT pair has no
/// amount recorded and its data size is not that of a cell that holds none.
/// It says why; where (the block, the transaction, the cell, the data size)
/// is each reader's to add ([`LostUdtAmount::at`]), so it is no
/// `std::error::Error` and cannot be passed on with `?` unplaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LostUdtAmount;

impl LostUdtAmount {
    /// The refusal with its place: who read the cell (`reader`), the cell's
    /// out point (the transaction that created it and its output index), and
    /// the reader's words for where it met the cell (`place`: the block, the
    /// transaction, the out point, the data size).
    pub fn at(
        self,
        reader: impl Into<String>,
        out_point: (&[u8], i64),
        place: impl Into<String>,
    ) -> LostUdtAmountAt {
        LostUdtAmountAt {
            reader: reader.into(),
            tx_hash: out_point.0.to_vec(),
            output_index: out_point.1,
            place: place.into(),
        }
    }
}

/// [`LostUdtAmount`] with its place: the ONE error the indexer's readers of a
/// recorded amount raise (the activity builder and through it the Stable++
/// detector, the live token writer, the bulk token reducers), as
/// `{reader}: {the rule's words}: {place}`.
///
/// It is a type so that the path a reader runs on, and not the reader, says
/// what a lost amount means there. The activity builder is one function on
/// three paths:
///
/// - the live path reads a consumed cell's amount from its stored payload, so
///   a lost amount is a store another rule wrote (an older build past its
///   layout stamp, a UDT pair set that grew without a new store layout,
///   corruption). No retry and no restart repairs it: the live batch turns
///   this error into the rebuild-required stop
///   (`db::writer::lost_stored_udt_amount`);
/// - the bulk sync reads it from its own in-memory facts, so a lost amount is
///   the running build's own defect: the error ends the run as it is;
/// - the API's pool mirror records the pending transaction as failed, with
///   these words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LostUdtAmountAt {
    reader: String,
    tx_hash: Vec<u8>,
    output_index: i64,
    place: String,
}

impl LostUdtAmountAt {
    /// The cell whose amount is lost: the hash of the transaction that
    /// created it and its output index.
    pub fn out_point(&self) -> (&[u8], i64) {
        (&self.tx_hash, self.output_index)
    }

    /// The same refusal with more of its place, put first: for a caller that
    /// knows what its reader does not (the live token writer reads cells by
    /// their out points; its caller knows the transaction that spends each).
    pub fn with_place_before(mut self, more: &str) -> Self {
        self.place = format!("{more}, {}", self.place);
        self
    }
}

impl std::fmt::Display for LostUdtAmountAt {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{}: {}: {}",
            self.reader, LostUdtAmount, self.place
        )
    }
}

impl std::error::Error for LostUdtAmountAt {}

impl std::fmt::Display for LostUdtAmount {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "no amount is recorded for the cell, and its data size is not that of a cell \
             that holds none (0 to {} bytes): the amount written when the cell was created \
             is lost",
            UdtParser::AMOUNT_BYTES - 1
        )
    }
}

impl UdtParser {
    pub fn is_udt_type_script(
        network: crate::parser::registry::Network,
        code_hash_hex: &str,
        hash_type: &str,
    ) -> Option<UdtStandard> {
        Self::is_udt_code_hash_bytes(
            network,
            &crate::rpc::parse_hex_to_bytes(code_hash_hex),
            crate::parser::script::ScriptParser::hash_type_to_i16(hash_type),
        )
    }

    /// The token standard a type script `(code_hash, hash_type)` runs on
    /// `network`, by the registry's pairs of that network.
    pub fn is_udt_code_hash_bytes(
        network: crate::parser::registry::Network,
        code_hash: &[u8],
        hash_type: i16,
    ) -> Option<UdtStandard> {
        use crate::parser::registry::{ProtocolScript, PROTOCOL_REGISTRY};
        match PROTOCOL_REGISTRY.protocol_on(network, code_hash, hash_type) {
            Some(ProtocolScript::Sudt) => Some(UdtStandard::Sudt),
            Some(ProtocolScript::Xudt) => Some(UdtStandard::Xudt),
            _ if crate::parser::registry::is_xudt_compatible(network, code_hash, hash_type) => {
                Some(UdtStandard::XudtCompatible)
            }
            _ => None,
        }
    }

    /// The length of a UDT cell's amount: the first 16 bytes of its data, a
    /// little-endian `u128` (sUDT and the xUDT layout alike). Data shorter
    /// than this holds no amount ([`Self::parse_amount`], which the test
    /// `parse_amount_reads_an_amount_from_exactly_amount_bytes_or_more` holds
    /// to this length). For a reader that has a cell's data length and not
    /// its data: [`Self::recorded_amount`].
    pub const AMOUNT_BYTES: usize = 16;

    pub fn parse_amount(data: &[u8]) -> Option<u128> {
        let bytes: [u8; Self::AMOUNT_BYTES] = data.get(..Self::AMOUNT_BYTES)?.try_into().ok()?;
        Some(u128::from_le_bytes(bytes))
    }

    /// THE reading of a UDT cell's amount by a reader that has no data: what
    /// it has is the amount recorded when the cell was created (`udt_amount`)
    /// and the cell's data length (`data_size`). A consumed cell reaches every
    /// reader so (the live path from the cell's stored payload, the bulk path
    /// from its live-cell slot, the API's pool mirror from the node's copy of
    /// the cell); the bulk reducers read a created cell's facts the same way.
    ///
    /// Only for a cell of a UDT pair ([`Self::is_udt_code_hash_bytes`]): for
    /// such a cell the amount rule ([`Self::parse_amount`], on the live path
    /// `token_helpers::parse_parsed_cell_udt_amount`, on the bulk path
    /// `binary_facts::parse_binary_udt_amount`, in the pool mirror
    /// `ResolvedCell::new`) records an amount exactly when the data is
    /// [`Self::AMOUNT_BYTES`] long or longer. So:
    ///
    /// - a recorded amount is the amount (the data size is not asked: the
    ///   amount is the rule's own reading of the data);
    /// - none recorded and a data size of 0 to 15 bytes: the cell holds none
    ///   (an owner-mode cell, for one). That is the cell's own state: `None`;
    /// - none recorded and any other data size (one that holds an amount, or
    ///   no size at all: a negative number): the indexer lost the amount, or
    ///   the size. [`LostUdtAmount`], which the caller turns into an error
    ///   naming its place (the block, the transaction, the cell). Skipped or
    ///   read as zero, it is how the bulk sync of the re-sync set, which
    ///   recorded no amount for an xUDT-compatible cell, wrote a wrong store
    ///   to its end (2026-11-21: no token row, a transfer read as a mint, a
    ///   Stable++ repay as a borrow).
    ///
    /// The test `what_the_amount_rule_records_is_never_read_as_lost` holds the
    /// two rules together: whatever [`Self::parse_amount`] records of a
    /// cell's data, read back beside that data's length, is that amount or
    /// none, never lost.
    #[inline]
    pub fn recorded_amount(
        udt_amount: Option<u128>,
        data_size: i32,
    ) -> Result<Option<u128>, LostUdtAmount> {
        if let Some(amount) = udt_amount {
            return Ok(Some(amount));
        }
        if usize::try_from(data_size).is_ok_and(|len| len < Self::AMOUNT_BYTES) {
            return Ok(None);
        }
        Err(LostUdtAmount)
    }

    pub fn parse_udt_cells(
        network: crate::parser::registry::Network,
        tx: &TransactionView,
    ) -> Vec<ParsedUdtCell> {
        super::validate_outputs_data_len(&tx.outputs, &tx.outputs_data, &tx.hash);
        tx.outputs
            .iter()
            .zip(tx.outputs_data.iter())
            .filter_map(|(output, data_hex)| Self::parse_udt_cell(network, output, data_hex))
            .collect()
    }

    /// The output as a UDT cell, when its type pair is a UDT (THE pair rule);
    /// no other source makes it one (resync fix round 2, B).
    pub fn parse_udt_cell(
        network: crate::parser::registry::Network,
        output: &CellOutput,
        data_hex: &str,
    ) -> Option<ParsedUdtCell> {
        let type_script = output.type_.as_ref()?;
        let standard =
            Self::is_udt_type_script(network, &type_script.code_hash, &type_script.hash_type)?;

        let data = parse_hex_to_bytes(data_hex);
        let amount = Self::parse_amount(&data)?;

        let type_script_hash = ScriptParser::compute_script_hash(type_script);
        let lock_script_hash = ScriptParser::compute_script_hash(&output.lock);

        Some(ParsedUdtCell {
            type_script_hash,
            type_code_hash: parse_hex_to_bytes(&type_script.code_hash),
            type_hash_type: ScriptParser::hash_type_to_i16(&type_script.hash_type),
            type_args: parse_hex_to_bytes(&type_script.args),
            lock_script_hash,
            amount,
            standard,
        })
    }

    /// Net per-lock UDT movement for a transaction, one token at a time.
    ///
    /// Per-lock flow sums are accumulated in [`TokenBalance`] (U256), not `u128`:
    /// a single cell amount is a valid `u128`, but a transaction may hold several
    /// cells of the same `(type_script_hash, lock_script_hash)` whose sum exceeds
    /// `u128::MAX`. No chain instance of such a sum is on record. (What is on
    /// record is one sUDT amount above `i128::MAX`, 2.22e38, which the first
    /// fix for it, commit 78aa7d1f, says was "seen on testnet block 4743232";
    /// this comment called it a live mainnet example of such a sum, and it is
    /// neither.) The workspace release
    /// profile sets no `overflow-checks`, so the previous bare `u128 +=` wrapped
    /// silently and fed garbage into the netting below.
    ///
    /// `ParsedUdtTransfer::amount` is the wide type too (round 5): a netted
    /// amount is a sum of cell amounts, and a valid transaction takes it
    /// above `u128::MAX` (the owner moves two cells of `u128::MAX` from one
    /// lock to another). Every transfer is emitted with its exact amount.
    /// (The amount was narrowed to `u128` here, and a token whose netted
    /// amount did not fit lost all its transfers of the transaction, with a
    /// warning: the live path, whose holders came from transfers, then held
    /// other balances than the bulk sync, whose holders come from cells.)
    /// A per-lock sum cannot overflow the wide type
    /// ([`TokenBalance::add_cell_amount`]), so nothing here refuses or skips.
    pub fn build_transfers_from_cells(
        input_udts: &[ParsedUdtCell],
        output_udts: &[ParsedUdtCell],
    ) -> Vec<ParsedUdtTransfer> {
        #[derive(Default)]
        struct TokenFlow {
            type_code_hash: Vec<u8>,
            type_hash_type: i16,
            type_args: Vec<u8>,
            standard: Option<UdtStandard>,
            inputs_by_lock: BTreeMap<Vec<u8>, TokenBalance>,
            outputs_by_lock: BTreeMap<Vec<u8>, TokenBalance>,
        }

        impl TokenFlow {
            fn set_meta_from(&mut self, cell: &ParsedUdtCell) {
                if self.standard.is_none() {
                    self.type_code_hash = cell.type_code_hash.clone();
                    self.type_hash_type = cell.type_hash_type;
                    self.type_args = cell.type_args.clone();
                    self.standard = Some(cell.standard.clone());
                }
            }

            fn accumulate(&mut self, side: FlowSide, cell: &ParsedUdtCell) {
                let by_lock = match side {
                    FlowSide::Input => &mut self.inputs_by_lock,
                    FlowSide::Output => &mut self.outputs_by_lock,
                };
                by_lock
                    .entry(cell.lock_script_hash.clone())
                    .or_insert_with(TokenBalance::zero)
                    .add_cell_amount(cell.amount);
            }
        }

        #[derive(Clone, Copy)]
        enum FlowSide {
            Input,
            Output,
        }

        /// A matched movement of one token.
        struct PendingTransfer {
            from_lock_hash: Option<Vec<u8>>,
            to_lock_hash: Vec<u8>,
            amount: TokenBalance,
            is_mint: bool,
            is_burn: bool,
        }

        let mut flows: BTreeMap<Vec<u8>, TokenFlow> = BTreeMap::new();

        for input in input_udts {
            let flow = flows.entry(input.type_script_hash.clone()).or_default();
            flow.set_meta_from(input);
            flow.accumulate(FlowSide::Input, input);
        }

        for output in output_udts {
            let flow = flows.entry(output.type_script_hash.clone()).or_default();
            flow.set_meta_from(output);
            flow.accumulate(FlowSide::Output, output);
        }

        let mut transfers = Vec::new();

        for (type_script_hash, flow) in flows {
            let Some(standard) = flow.standard.clone() else {
                continue;
            };

            let zero = TokenBalance::zero();

            // Net difference per lock. `checked_sub` yields None when the lock
            // received more than it sent, which is exactly the receiver case.
            let mut senders: Vec<(Vec<u8>, TokenBalance)> = flow
                .inputs_by_lock
                .iter()
                .filter_map(|(lock, in_amt)| {
                    let out_amt = flow.outputs_by_lock.get(lock).unwrap_or(&zero);
                    in_amt
                        .checked_sub(out_amt)
                        .filter(|delta| !delta.is_zero())
                        .map(|delta| (lock.clone(), delta))
                })
                .collect();

            let mut receivers: Vec<(Vec<u8>, TokenBalance)> = flow
                .outputs_by_lock
                .iter()
                .filter_map(|(lock, out_amt)| {
                    let in_amt = flow.inputs_by_lock.get(lock).unwrap_or(&zero);
                    out_amt
                        .checked_sub(in_amt)
                        .filter(|delta| !delta.is_zero())
                        .map(|delta| (lock.clone(), delta))
                })
                .collect();

            let mut pending: Vec<PendingTransfer> = Vec::new();
            let mut sender_idx = 0usize;
            let mut receiver_idx = 0usize;
            while sender_idx < senders.len() && receiver_idx < receivers.len() {
                let amount = senders[sender_idx]
                    .1
                    .clone()
                    .min(receivers[receiver_idx].1.clone());
                if !amount.is_zero() {
                    pending.push(PendingTransfer {
                        from_lock_hash: Some(senders[sender_idx].0.clone()),
                        to_lock_hash: receivers[receiver_idx].0.clone(),
                        amount: amount.clone(),
                        is_mint: false,
                        is_burn: false,
                    });
                }

                // `amount` is the minimum of both sides, so neither subtraction
                // can underflow.
                senders[sender_idx].1 = senders[sender_idx]
                    .1
                    .checked_sub(&amount)
                    .expect("matched amount never exceeds the sender's remaining balance");
                receivers[receiver_idx].1 = receivers[receiver_idx]
                    .1
                    .checked_sub(&amount)
                    .expect("matched amount never exceeds the receiver's remaining balance");

                if senders[sender_idx].1.is_zero() {
                    sender_idx += 1;
                }
                if receivers[receiver_idx].1.is_zero() {
                    receiver_idx += 1;
                }
            }

            for (lock, amount) in receivers.into_iter().skip(receiver_idx) {
                if amount.is_zero() {
                    continue;
                }
                pending.push(PendingTransfer {
                    from_lock_hash: None,
                    to_lock_hash: lock,
                    amount,
                    is_mint: true,
                    is_burn: false,
                });
            }

            for (lock, amount) in senders.into_iter().skip(sender_idx) {
                if amount.is_zero() {
                    continue;
                }
                pending.push(PendingTransfer {
                    from_lock_hash: Some(lock),
                    to_lock_hash: Vec::new(),
                    amount,
                    is_mint: false,
                    is_burn: true,
                });
            }

            // Every movement is a transfer, with its exact amount.
            transfers.extend(pending.into_iter().map(|movement| ParsedUdtTransfer {
                type_script_hash: type_script_hash.clone(),
                type_code_hash: flow.type_code_hash.clone(),
                type_hash_type: flow.type_hash_type,
                type_args: flow.type_args.clone(),
                from_lock_hash: movement.from_lock_hash,
                to_lock_hash: movement.to_lock_hash,
                amount: movement.amount,
                standard: standard.clone(),
                is_mint: movement.is_mint,
                is_burn: movement.is_burn,
            }));
        }

        transfers
    }

    pub fn parse_transfers(
        network: crate::parser::registry::Network,
        tx: &TransactionView,
        input_cells: &[(CellOutput, String)],
    ) -> Vec<ParsedUdtTransfer> {
        let output_udts = Self::parse_udt_cells(network, tx);

        let input_udts: Vec<ParsedUdtCell> = input_cells
            .iter()
            .filter_map(|(output, data_hex)| Self::parse_udt_cell(network, output, data_hex))
            .collect();

        Self::build_transfers_from_cells(&input_udts, &output_udts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::test_helpers::create_lock_script;
    use crate::rpc::{CellOutput, Script};

    fn create_sudt_type_script() -> Script {
        Script {
            code_hash: SUDT_CODE_HASH.to_string(),
            hash_type: "type".to_string(),
            args: "0x927f3e74dceb87c81ba65a19da4f098b4de75a0d".to_string(),
        }
    }

    fn create_xudt_type_script() -> Script {
        Script {
            code_hash: XUDT_CODE_HASH_TYPE_MAINNET.to_string(),
            hash_type: "type".to_string(),
            args: "0x927f3e74dceb87c81ba65a19da4f098b4de75a0d".to_string(),
        }
    }

    #[test]
    fn test_is_udt_type_script_sudt() {
        let network = crate::parser::registry::Network::Mainnet;
        let result = UdtParser::is_udt_type_script(network, SUDT_CODE_HASH, "type");
        assert!(result.is_some());
        assert!(matches!(result.unwrap(), UdtStandard::Sudt));
    }

    #[test]
    fn test_is_udt_type_script_xudt_type() {
        let network = crate::parser::registry::Network::Mainnet;
        let result = UdtParser::is_udt_type_script(network, XUDT_CODE_HASH_TYPE_MAINNET, "type");
        assert!(result.is_some());
        assert!(matches!(result.unwrap(), UdtStandard::Xudt));
    }

    #[test]
    fn test_is_udt_type_script_xudt_data1() {
        let network = crate::parser::registry::Network::Mainnet;
        let result = UdtParser::is_udt_type_script(network, XUDT_CODE_HASH_DATA1, "data1");
        assert!(result.is_some());
        assert!(matches!(result.unwrap(), UdtStandard::Xudt));
    }

    #[test]
    fn test_is_udt_type_script_reads_the_pair() {
        let network = crate::parser::registry::Network::Mainnet;
        // resync/protocol-pairs: a UDT is the pair its deployment registers
        // (the registry's one lookup). sUDT's mainnet reference is by `type`;
        // the xUDT binary 0x50bd… runs by the data hash types. The same code
        // hashes by another hash type are no UDT (for a type script the pair
        // is exact by construction: such a cell's type never ran).
        assert!(matches!(
            UdtParser::is_udt_type_script(network, SUDT_CODE_HASH, "type"),
            Some(UdtStandard::Sudt)
        ));
        assert_eq!(
            UdtParser::is_udt_type_script(network, SUDT_CODE_HASH, "data"),
            None
        );
        assert!(matches!(
            UdtParser::is_udt_type_script(network, XUDT_CODE_HASH_DATA1, "data1"),
            Some(UdtStandard::Xudt)
        ));
        assert_eq!(
            UdtParser::is_udt_type_script(network, XUDT_CODE_HASH_DATA1, "type"),
            None
        );
    }

    #[test]
    fn test_is_udt_type_script_unknown() {
        let network = crate::parser::registry::Network::Mainnet;
        let result = UdtParser::is_udt_type_script(
            network,
            "0x0000000000000000000000000000000000000000000000000000000000000000",
            "type",
        );
        assert!(result.is_none());
    }

    // NOTE: the former `test_is_udt_type_script_case_insensitive` was removed.
    // After the registry migration `is_udt_type_script` converts the hex to
    // bytes via `parse_hex_to_bytes`, which assumes canonical lowercase,
    // `0x`-prefixed hex (exactly what CKB JSON-RPC always returns). The old
    // `.to_lowercase()` defensiveness — and thus tolerance of an uppercase
    // `0X` prefix — is intentionally gone. Canonical-lowercase detection stays
    // covered by `test_is_udt_type_script_sudt`.

    #[test]
    fn test_is_udt_code_hash_bytes_sudt() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = parse_hex_to_bytes(SUDT_CODE_HASH);
        let result = UdtParser::is_udt_code_hash_bytes(network, &code_hash, 1);
        assert!(result.is_some());
        assert!(matches!(result.unwrap(), UdtStandard::Sudt));
    }

    #[test]
    fn detects_testnet_sudt() {
        let network = crate::parser::registry::Network::Testnet;
        let t = crate::rpc::parse_hex_to_bytes(
            "0xc5e5dcf215925f7ef4dfaf5f4b4f105bc321c02776d6e7d52a1db3fcd9d011a4",
        );
        assert_eq!(
            UdtParser::is_udt_code_hash_bytes(network, &t, 1),
            Some(UdtStandard::Sudt)
        );
    }

    /// Regression: early testnet sUDTs use the deployed binary's data hash.
    /// Bundled token labels already identify this family as sUDT, so parser
    /// detection must derive the same identity from the script registry.
    #[test]
    fn detects_legacy_testnet_sudt_data_hash() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = crate::rpc::parse_hex_to_bytes(
            "0x48dbf59b4c7ee1547238021b4869bceedf4eea6b43772e5d66ef8865b6ae7212",
        );
        assert_eq!(
            UdtParser::is_udt_code_hash_bytes(network, &code_hash, 0),
            Some(UdtStandard::Sudt)
        );
    }

    #[test]
    fn test_is_udt_code_hash_bytes_xudt() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = parse_hex_to_bytes(XUDT_CODE_HASH_TYPE_MAINNET);
        let result = UdtParser::is_udt_code_hash_bytes(network, &code_hash, 1);
        assert!(result.is_some());
        assert!(matches!(result.unwrap(), UdtStandard::Xudt));

        let code_hash = parse_hex_to_bytes(XUDT_CODE_HASH_DATA1);
        let result = UdtParser::is_udt_code_hash_bytes(network, &code_hash, 2);
        assert!(result.is_some());
    }

    #[test]
    fn test_is_udt_code_hash_bytes_bundled_xudt_compatible() {
        // Both are testnet references (USDI, Stable++), so testnet's.
        let network = crate::parser::registry::Network::Testnet;
        for code_hash in [
            "0xcc9dc33ef234e14bc788c43a4848556a5fb16401a04662fc55db9bb201987037",
            "0x1142755a044bf2ee358cba9f2da187ce928c91cd4dc8692ded0337efa677d21a",
        ] {
            let code_hash = parse_hex_to_bytes(code_hash);
            // re-pinned on purpose (resync fix round 4, item 1): a compatible deployment's standard is its own
            assert_eq!(
                UdtParser::is_udt_code_hash_bytes(network, &code_hash, 1),
                Some(UdtStandard::XudtCompatible)
            );
        }
    }

    /// resync fix round, logic NOTE N3: an xUDT-compatible deployment runs at
    /// the pairs THE pair rule registers for every registry entry (the
    /// protocol registry's): its reference by its hash type, and its version's
    /// binary by every data hash type only where `binary_pairs` is
    /// `validated`.
    ///
    /// RE-PINNED (re-sync round E, round 5, K1): the Stable++ Asset (mainnet)
    /// version is `unread` (no public source), so its binary by data, data1,
    /// data2 is no token code here (it pinned the binary as xUDT-compatible);
    /// the deployment's `type` reference still is; the binary by `type` runs
    /// no registered code.
    /// RENAMED (round 6, M6): it was
    /// `test_an_xudt_compatible_binary_is_a_udt_by_the_one_pair_rule`, which
    /// it no longer holds.
    #[test]
    fn test_an_unread_xudt_compatible_binary_is_no_udt_and_its_reference_is() {
        let network = crate::parser::registry::Network::Mainnet;
        let binary = parse_hex_to_bytes(
            "0xec32ad0c478ab011f9d089a900f3d06c91338a1954e45d9d8152c74859f99945",
        );
        for data_type in [0i16, 2, 4] {
            assert_eq!(
                UdtParser::is_udt_code_hash_bytes(network, &binary, data_type),
                None,
                "the Stable++ Asset binary by hash type {data_type}"
            );
        }
        assert_eq!(UdtParser::is_udt_code_hash_bytes(network, &binary, 1), None);
        let reference = parse_hex_to_bytes(
            "0x26a33e0815888a4a0614a0b7d09fa951e0993ff21e55905510104a0b1312032b",
        );
        assert_eq!(
            UdtParser::is_udt_code_hash_bytes(network, &reference, 1),
            Some(UdtStandard::XudtCompatible),
            "the Stable++ Asset reference by type"
        );
    }

    /// Tests report NOTE-6 (N3's own question): a compatible deployment's
    /// Type ID REFERENCE is a UDT by `type` only; by a data hash type it names
    /// no code (the reference is no binary's data hash).
    #[test]
    fn test_an_xudt_compatible_type_id_reference_is_a_udt_by_type_only() {
        let network = crate::parser::registry::Network::Mainnet;
        let reference = parse_hex_to_bytes(
            "0x26a33e0815888a4a0614a0b7d09fa951e0993ff21e55905510104a0b1312032b",
        );
        assert_eq!(
            UdtParser::is_udt_code_hash_bytes(network, &reference, 1),
            // re-pinned on purpose (resync fix round 4, item 1): a compatible deployment's standard is its own
            Some(UdtStandard::XudtCompatible),
            "the Stable++ Asset reference by type"
        );
        for data_type in [0i16, 2, 4] {
            assert_eq!(
                UdtParser::is_udt_code_hash_bytes(network, &reference, data_type),
                None,
                "the Stable++ Asset reference by hash type {data_type}"
            );
        }
    }

    #[test]
    fn parse_amount_reads_an_amount_from_exactly_amount_bytes_or_more() {
        let data = [0x01u8; UdtParser::AMOUNT_BYTES + 1];
        assert_eq!(
            UdtParser::parse_amount(&data[..UdtParser::AMOUNT_BYTES - 1]),
            None
        );
        let amount = u128::from_le_bytes([0x01; 16]);
        assert_eq!(
            UdtParser::parse_amount(&data[..UdtParser::AMOUNT_BYTES]),
            Some(amount)
        );
        assert_eq!(UdtParser::parse_amount(&data), Some(amount));
    }

    /// The one reading of a UDT cell's amount without its data, case by case:
    /// what a reader is handed (the recorded amount, the data size) and what
    /// it reads. A size that is no size (negative) is not "shorter than an
    /// amount": nothing says such a cell holds none.
    #[test]
    fn a_udt_cells_amount_by_its_recorded_amount_and_data_size() {
        // A recorded amount is the amount, whatever the size beside it.
        for data_size in [0, 15, 16, 48, i32::MAX, -1, i32::MIN] {
            for amount in [0, 7, u128::MAX] {
                assert_eq!(
                    UdtParser::recorded_amount(Some(amount), data_size),
                    Ok(Some(amount)),
                    "data size {data_size}"
                );
            }
        }
        // None recorded, data shorter than an amount: the cell holds none.
        for data_size in 0..UdtParser::AMOUNT_BYTES as i32 {
            assert_eq!(
                UdtParser::recorded_amount(None, data_size),
                Ok(None),
                "data size {data_size}"
            );
        }
        // None recorded and any other size: lost.
        for data_size in [16, 17, 48, i32::MAX, -1, -16, i32::MIN] {
            assert_eq!(
                UdtParser::recorded_amount(None, data_size),
                Err(LostUdtAmount),
                "data size {data_size}"
            );
        }
        // The refusal says why, and leaves where to its reader.
        let why = LostUdtAmount.to_string();
        for part in [
            "no amount is recorded",
            "(0 to 15 bytes)",
            "the amount written when the cell was created is lost",
        ] {
            assert!(why.contains(part), "{why}");
        }
    }

    /// Why the refusal is never a correct store's: whatever the amount rule
    /// records of a UDT cell's data ([`UdtParser::parse_amount`], the one
    /// reading of the data on the live path, the bulk path and in the pool
    /// mirror), read back beside that data's length, is that amount or none.
    /// Every length around the amount's, and the amount bytes themselves at
    /// both ends of the range.
    #[test]
    fn what_the_amount_rule_records_is_never_read_as_lost() {
        for fill in [0x00u8, 0x01, 0xFF] {
            let data = [fill; UdtParser::AMOUNT_BYTES * 3 + 1];
            for len in 0..=data.len() {
                let recorded = UdtParser::parse_amount(&data[..len]);
                assert_eq!(
                    recorded.is_some(),
                    len >= UdtParser::AMOUNT_BYTES,
                    "{len} bytes"
                );
                assert_eq!(
                    UdtParser::recorded_amount(recorded, i32::try_from(len).unwrap()),
                    Ok(recorded),
                    "{len} bytes of 0x{fill:02x}"
                );
            }
        }
    }

    #[test]
    fn test_parse_amount_valid() {
        let data = 1000u128.to_le_bytes();
        let result = UdtParser::parse_amount(&data);
        assert_eq!(result, Some(1000));
    }

    #[test]
    fn test_parse_amount_large_value() {
        let max = u128::MAX;
        let data = max.to_le_bytes();
        let result = UdtParser::parse_amount(&data);
        assert_eq!(result, Some(u128::MAX));
    }

    #[test]
    fn test_parse_amount_too_short() {
        let data = [0u8; 8];
        let result = UdtParser::parse_amount(&data);
        assert!(result.is_none());
    }

    #[test]
    fn test_parse_amount_with_extra_data() {
        let mut data = vec![0u8; 32];
        data[..16].copy_from_slice(&500u128.to_le_bytes());
        let result = UdtParser::parse_amount(&data);
        assert_eq!(result, Some(500));
    }

    #[test]
    fn test_parse_udt_cell_sudt() {
        let network = crate::parser::registry::Network::Mainnet;
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_sudt_type_script()),
        };
        let amount = 1_000_000u128;
        let data = amount.to_le_bytes().to_vec();
        let data_hex = format!("0x{}", hex::encode(&data));

        let result = UdtParser::parse_udt_cell(network, &output, &data_hex);
        assert!(result.is_some());

        let parsed = result.unwrap();
        assert_eq!(parsed.amount, amount);
        assert!(matches!(parsed.standard, UdtStandard::Sudt));
        assert_eq!(parsed.type_script_hash.len(), 32);
        assert_eq!(parsed.lock_script_hash.len(), 32);
    }

    #[test]
    fn test_parse_udt_cell_xudt() {
        let network = crate::parser::registry::Network::Mainnet;
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_xudt_type_script()),
        };
        let amount = 5_000_000u128;
        let data = amount.to_le_bytes().to_vec();
        let data_hex = format!("0x{}", hex::encode(&data));

        let result = UdtParser::parse_udt_cell(network, &output, &data_hex);
        assert!(result.is_some());
        assert!(matches!(result.unwrap().standard, UdtStandard::Xudt));
    }

    #[test]
    fn test_parse_udt_cell_no_type_script() {
        let network = crate::parser::registry::Network::Mainnet;
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: None,
        };

        let result = UdtParser::parse_udt_cell(network, &output, "0x");
        assert!(result.is_none());
    }

    #[test]
    fn test_parse_udt_cell_non_udt_type() {
        let network = crate::parser::registry::Network::Mainnet;
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(Script {
                code_hash: "0x0000000000000000000000000000000000000000000000000000000000000000"
                    .to_string(),
                hash_type: "type".to_string(),
                args: "0x".to_string(),
            }),
        };

        let result = UdtParser::parse_udt_cell(network, &output, "0x");
        assert!(result.is_none());
    }

    #[test]
    fn test_parse_udt_cell_invalid_data() {
        let network = crate::parser::registry::Network::Mainnet;
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_sudt_type_script()),
        };

        let result = UdtParser::parse_udt_cell(network, &output, "0x1234");
        assert!(result.is_none());
    }

    #[test]
    fn test_udt_standard_as_str() {
        assert_eq!(UdtStandard::Sudt.as_str(), "sudt");
        assert_eq!(UdtStandard::Xudt.as_str(), "xudt");
    }

    #[test]
    fn test_udt_standard_parse() {
        assert!(matches!(UdtStandard::parse("sudt"), UdtStandard::Sudt));
        assert!(matches!(UdtStandard::parse("xudt"), UdtStandard::Xudt));
        // re-pinned on purpose (resync fix round 4, item 1): a compatible deployment's standard is its own
        assert!(matches!(
            UdtStandard::parse("xudt_compatible"),
            UdtStandard::XudtCompatible
        ));
        assert!(UdtStandard::XudtCompatible.is_xudt() && UdtStandard::Xudt.is_xudt());
        assert!(!UdtStandard::Sudt.is_xudt());
    }

    #[test]
    #[should_panic(expected = "unknown UDT standard")]
    fn test_udt_standard_parse_unknown_panics() {
        let _ = UdtStandard::parse("unknown");
    }

    #[test]
    #[should_panic(expected = "unknown UDT standard")]
    fn test_udt_standard_parse_empty_panics() {
        let _ = UdtStandard::parse("");
    }

    #[test]
    fn test_udt_standard_from_standard_hint() {
        assert!(matches!(
            UdtStandard::from_standard_hint("sudt"),
            Some(UdtStandard::Sudt)
        ));
        assert!(matches!(
            UdtStandard::from_standard_hint("xudt"),
            Some(UdtStandard::Xudt)
        ));
        // re-pinned on purpose (resync fix round 4, item 1): a compatible deployment's standard is its own
        assert!(matches!(
            UdtStandard::from_standard_hint("xudt_compatible"),
            Some(UdtStandard::XudtCompatible)
        ));
        assert!(UdtStandard::from_standard_hint("omiga_inscription").is_none());
    }

    /// A type script whose code hash the registry does not know is no UDT,
    /// whatever its args. (The two tests that parsed it with an
    /// `xudt_compatible` or an `sudt` hint, re-pinned in resync fix round 2,
    /// B, when the hint went, tested this one thing; merged in round 3, tests
    /// NOTE-11, both cells kept.)
    #[test]
    fn test_parse_udt_cell_of_an_unknown_code_hash_is_none() {
        let network = crate::parser::registry::Network::Mainnet;
        for code in ["42", "43"] {
            let output = CellOutput {
                capacity: "0x174876e800".to_string(),
                lock: create_lock_script(),
                type_: Some(Script {
                    code_hash: format!("0x{}", code.repeat(32)),
                    hash_type: "type".to_string(),
                    args: "0xd591ebdc69626647e056e13345fd830c8b876bb06aa07ba610479eb77153ea9f"
                        .to_string(),
                }),
            };
            assert!(
                UdtParser::parse_udt_cell(network, &output, "0x01000000000000000000000000000000")
                    .is_none(),
                "0x{code}…"
            );
        }
    }

    #[test]
    #[should_panic(expected = "outputs/outputs_data length mismatch")]
    fn test_parse_udt_cells_panics_on_outputs_data_length_mismatch() {
        let network = crate::parser::registry::Network::Mainnet;
        use crate::rpc::TransactionView;

        let tx = TransactionView {
            hash: "0x9999".to_string(),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![],
            outputs: vec![CellOutput {
                capacity: "0x174876e800".to_string(),
                lock: create_lock_script(),
                type_: Some(create_sudt_type_script()),
            }],
            outputs_data: vec![],
            witnesses: vec![],
        };

        let _ = UdtParser::parse_udt_cells(network, &tx);
    }

    #[test]
    fn test_parse_transfers_burn_no_output() {
        let network = crate::parser::registry::Network::Mainnet;
        use crate::rpc::TransactionView;

        let tx = TransactionView {
            hash: "0x1234".to_string(),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![],
            outputs: vec![CellOutput {
                capacity: "0x174876e800".to_string(),
                lock: create_lock_script(),
                type_: None,
            }],
            outputs_data: vec!["0x".to_string()],
            witnesses: vec![],
        };

        let input_amount = 1_000_000u128;
        let input_data = input_amount.to_le_bytes().to_vec();
        let input_data_hex = format!("0x{}", hex::encode(&input_data));

        let input_cells = vec![(
            CellOutput {
                capacity: "0x174876e800".to_string(),
                lock: create_lock_script(),
                type_: Some(create_sudt_type_script()),
            },
            input_data_hex,
        )];

        let transfers = UdtParser::parse_transfers(network, &tx, &input_cells);

        assert_eq!(transfers.len(), 1);
        let burn = &transfers[0];
        assert!(burn.is_burn);
        assert!(!burn.is_mint);
        assert_eq!(burn.amount, input_amount);
        assert!(burn.from_lock_hash.is_some());
        assert!(burn.to_lock_hash.is_empty());
    }

    #[test]
    fn test_parse_transfers_to_different_address() {
        let network = crate::parser::registry::Network::Mainnet;
        use crate::rpc::TransactionView;

        let sender_lock = create_lock_script();
        let receiver_lock = Script {
            code_hash: "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8"
                .to_string(),
            hash_type: "type".to_string(),
            args: "0xdeadbeefdeadbeefdeadbeefdeadbeefdeadbeef".to_string(),
        };

        let amount = 5_000_000u128;
        let data = amount.to_le_bytes().to_vec();
        let data_hex = format!("0x{}", hex::encode(&data));

        let tx = TransactionView {
            hash: "0x5678".to_string(),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![],
            outputs: vec![CellOutput {
                capacity: "0x174876e800".to_string(),
                lock: receiver_lock,
                type_: Some(create_sudt_type_script()),
            }],
            outputs_data: vec![data_hex.clone()],
            witnesses: vec![],
        };

        let input_cells = vec![(
            CellOutput {
                capacity: "0x174876e800".to_string(),
                lock: sender_lock,
                type_: Some(create_sudt_type_script()),
            },
            data_hex,
        )];

        let transfers = UdtParser::parse_transfers(network, &tx, &input_cells);

        assert_eq!(transfers.len(), 1);
        let transfer = &transfers[0];
        assert!(!transfer.is_burn);
        assert!(!transfer.is_mint);
        assert_eq!(transfer.amount, amount);
        assert!(transfer.from_lock_hash.is_some());
        assert!(!transfer.to_lock_hash.is_empty());
    }

    #[test]
    fn test_build_transfers_from_cells_multi_input_keeps_exact_deltas() {
        let type_script_hash = vec![0x11; 32];
        let type_code_hash = vec![0x22; 32];
        let type_args = vec![0x33; 20];
        let lock_a = vec![0xA1; 32];
        let lock_b = vec![0xB2; 32];
        let lock_c = vec![0xC3; 32];

        let mk_cell = |lock: &[u8], amount: u128| ParsedUdtCell {
            type_script_hash: type_script_hash.clone(),
            type_code_hash: type_code_hash.clone(),
            type_hash_type: 1,
            type_args: type_args.clone(),
            lock_script_hash: lock.to_vec(),
            amount,
            standard: UdtStandard::Sudt,
        };

        // in: A=100, B=50; out: C=120 => A=-100, B=-50, C=+120, burn=30
        let inputs = vec![mk_cell(&lock_a, 100), mk_cell(&lock_b, 50)];
        let outputs = vec![mk_cell(&lock_c, 120)];

        let transfers = UdtParser::build_transfers_from_cells(&inputs, &outputs);

        let mut balance_delta: BTreeMap<Vec<u8>, i128> = BTreeMap::new();
        let mut supply_delta: i128 = 0;
        for transfer in transfers {
            let amount = i128::try_from(transfer.amount.to_u128().unwrap()).unwrap();
            if let Some(from) = transfer.from_lock_hash {
                *balance_delta.entry(from).or_default() -= amount;
            }
            if !transfer.to_lock_hash.is_empty() {
                *balance_delta.entry(transfer.to_lock_hash).or_default() += amount;
            }
            if transfer.is_mint {
                supply_delta += amount;
            }
            if transfer.is_burn {
                supply_delta -= amount;
            }
        }

        assert_eq!(balance_delta.get(&lock_a), Some(&-100));
        assert_eq!(balance_delta.get(&lock_b), Some(&-50));
        assert_eq!(balance_delta.get(&lock_c), Some(&120));
        assert_eq!(supply_delta, -30);
    }

    /// The one large amount on record, 2.22e38, above `i128::MAX`: the first
    /// fix for it (commit 78aa7d1f) says it was "seen on testnet block
    /// 4743232". (This comment said "live mainnet datum"; no record says
    /// so.) A single cell is a valid `u128`, but two of them in one tx sum
    /// past `u128::MAX`, so per-lock flow aggregation must be wider than u128.
    const BIG_AMOUNT: u128 = 222_044_604_925_031_325_468_940_491_728_862_838_784;

    fn mk_flow_cell(type_script_hash: &[u8], lock: &[u8], amount: u128) -> ParsedUdtCell {
        ParsedUdtCell {
            type_script_hash: type_script_hash.to_vec(),
            type_code_hash: vec![0x22; 32],
            type_hash_type: 1,
            type_args: vec![0x33; 20],
            lock_script_hash: lock.to_vec(),
            amount,
            standard: UdtStandard::Sudt,
        }
    }

    #[test]
    fn build_transfers_input_aggregation_above_u128_stays_exact() {
        // Two same-(type, lock) inputs whose sum exceeds u128::MAX. The bare
        // `u128 +=` aggregation wrapped this to 103806842929124187474506376025957466112
        // in release builds (workspace [profile.release] sets no overflow-checks).
        let type_script_hash = vec![0x11; 32];
        let lock_a = vec![0xA1; 32];
        let lock_b = vec![0xB2; 32];
        let lock_c = vec![0xC3; 32];

        let inputs = vec![
            mk_flow_cell(&type_script_hash, &lock_a, BIG_AMOUNT),
            mk_flow_cell(&type_script_hash, &lock_a, BIG_AMOUNT),
        ];
        let outputs = vec![
            mk_flow_cell(&type_script_hash, &lock_b, BIG_AMOUNT),
            mk_flow_cell(&type_script_hash, &lock_c, BIG_AMOUNT),
        ];

        let transfers = UdtParser::build_transfers_from_cells(&inputs, &outputs);

        // A sent 2 * BIG_AMOUNT, split across B and C. Each individual transfer
        // still fits u128, so both must be emitted at full precision.
        assert_eq!(transfers.len(), 2);
        for transfer in &transfers {
            assert_eq!(transfer.from_lock_hash, Some(lock_a.clone()));
            assert_eq!(transfer.amount, BIG_AMOUNT);
            assert!(!transfer.is_mint);
            assert!(!transfer.is_burn);
        }
        let recipients: Vec<&Vec<u8>> = transfers.iter().map(|t| &t.to_lock_hash).collect();
        assert!(recipients.contains(&&lock_b));
        assert!(recipients.contains(&&lock_c));
    }

    #[test]
    fn build_transfers_output_aggregation_above_u128_stays_exact() {
        let type_script_hash = vec![0x11; 32];
        let lock_a = vec![0xA1; 32];
        let lock_b = vec![0xB2; 32];
        let lock_c = vec![0xC3; 32];

        let inputs = vec![
            mk_flow_cell(&type_script_hash, &lock_b, BIG_AMOUNT),
            mk_flow_cell(&type_script_hash, &lock_c, BIG_AMOUNT),
        ];
        let outputs = vec![
            mk_flow_cell(&type_script_hash, &lock_a, BIG_AMOUNT),
            mk_flow_cell(&type_script_hash, &lock_a, BIG_AMOUNT),
        ];

        let transfers = UdtParser::build_transfers_from_cells(&inputs, &outputs);

        assert_eq!(transfers.len(), 2);
        for transfer in &transfers {
            assert_eq!(transfer.to_lock_hash, lock_a);
            assert_eq!(transfer.amount, BIG_AMOUNT);
            assert!(!transfer.is_mint);
            assert!(!transfer.is_burn);
        }
        let senders: Vec<Vec<u8>> = transfers
            .iter()
            .map(|t| t.from_lock_hash.clone().expect("sender present"))
            .collect();
        assert!(senders.contains(&lock_b));
        assert!(senders.contains(&lock_c));
    }

    #[test]
    fn build_transfers_net_zero_above_u128_does_not_overflow_intermediates() {
        // Net difference invariant: the same lock holds 2 * BIG_AMOUNT before and
        // after, so it neither sends nor receives. The intermediate per-lock sums
        // exceed u128::MAX on both sides even though the net is exactly zero.
        let type_script_hash = vec![0x11; 32];
        let lock_a = vec![0xA1; 32];

        let inputs = vec![
            mk_flow_cell(&type_script_hash, &lock_a, BIG_AMOUNT),
            mk_flow_cell(&type_script_hash, &lock_a, BIG_AMOUNT),
        ];
        let outputs = vec![
            mk_flow_cell(&type_script_hash, &lock_a, BIG_AMOUNT),
            mk_flow_cell(&type_script_hash, &lock_a, BIG_AMOUNT),
        ];

        let transfers = UdtParser::build_transfers_from_cells(&inputs, &outputs);

        assert!(transfers.is_empty());
    }

    // Re-pinned on purpose (lane "token row and delta order", round 5). This
    // test was `build_transfers_skips_only_the_token_whose_net_exceeds_u128`
    // and pinned the SKIP: a burn of 2 * BIG_AMOUNT did not fit the `u128`
    // of a transfer's amount, so the token lost its transfers of the
    // transaction (with a warning) and only the unrelated token's was
    // emitted. A transfer's amount is the wide type now: the burn is emitted
    // with its exact amount, beside the unrelated token's transfer, which
    // is asserted as it was.
    #[test]
    fn build_transfers_emits_a_token_whose_net_exceeds_u128_with_its_exact_amount() {
        let wide_type = vec![0x11; 32];
        let normal_type = vec![0x99; 32];
        let lock_a = vec![0xA1; 32];
        let lock_b = vec![0xB2; 32];

        let inputs = vec![
            mk_flow_cell(&wide_type, &lock_a, BIG_AMOUNT),
            mk_flow_cell(&wide_type, &lock_a, BIG_AMOUNT),
            mk_flow_cell(&normal_type, &lock_a, 700),
        ];
        let outputs = vec![mk_flow_cell(&normal_type, &lock_b, 700)];

        let transfers = UdtParser::build_transfers_from_cells(&inputs, &outputs);

        assert_eq!(transfers.len(), 2);
        // tokens in the order of their type script hashes
        assert_eq!(transfers[0].type_script_hash, wide_type);
        assert_eq!(transfers[0].from_lock_hash, Some(lock_a.clone()));
        assert!(transfers[0].to_lock_hash.is_empty());
        assert!(transfers[0].is_burn && !transfers[0].is_mint);
        assert_eq!(
            transfers[0].amount.to_string(),
            "444089209850062650937880983457725677568",
            "the burn's exact amount, 2 * BIG_AMOUNT, above u128::MAX"
        );
        assert_eq!(transfers[0].amount.to_u128(), None);
        assert_eq!(transfers[1].type_script_hash, normal_type);
        assert_eq!(transfers[1].from_lock_hash, Some(lock_a));
        assert_eq!(transfers[1].to_lock_hash, lock_b);
        assert_eq!(transfers[1].amount, 700);
    }

    #[test]
    fn test_build_transfers_from_cells_partial_retention_does_not_underflow() {
        let type_script_hash = vec![0x44; 32];
        let type_code_hash = vec![0x55; 32];
        let type_args = vec![0x66; 20];
        let lock_a = vec![0xA1; 32];
        let lock_b = vec![0xB2; 32];

        let mk_cell = |lock: &[u8], amount: u128| ParsedUdtCell {
            type_script_hash: type_script_hash.clone(),
            type_code_hash: type_code_hash.clone(),
            type_hash_type: 1,
            type_args: type_args.clone(),
            lock_script_hash: lock.to_vec(),
            amount,
            standard: UdtStandard::Sudt,
        };

        let inputs = vec![mk_cell(&lock_a, 200)];
        let outputs = vec![mk_cell(&lock_a, 100), mk_cell(&lock_b, 100)];

        let transfers = UdtParser::build_transfers_from_cells(&inputs, &outputs);

        assert_eq!(transfers.len(), 1);
        let transfer = &transfers[0];
        assert_eq!(transfer.from_lock_hash, Some(lock_a));
        assert_eq!(transfer.to_lock_hash, lock_b);
        assert_eq!(transfer.amount, 100);
        assert!(!transfer.is_mint);
        assert!(!transfer.is_burn);
    }
}
