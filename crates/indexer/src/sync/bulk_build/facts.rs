use std::borrow::Cow;
use std::ops::Range;

use anyhow::{anyhow, Result};
use serde::Serialize;
use tracing::warn;

use crate::parser::bit_cell::BitCellParser;
use crate::parser::cell::ParsedCell;
use crate::parser::did_ckb::DidCkbParser;
use crate::parser::dotbit::{DotbitParser, DotbitWitnessBundle};
use crate::parser::dotcell::{DotCellNameData, DotCellParser, DotCellRecord};
use crate::parser::mnft::MnftParser;
use crate::parser::spore::SporeParser;
use crate::sync::types::InternId;

#[derive(Debug, Default)]
pub(crate) struct FactsArena {
    pub(crate) blocks: Vec<BlockFacts>,
    pub(crate) txs: Vec<TxFacts>,
    pub(crate) cells: Vec<CellFacts>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct BlockFacts {
    pub(crate) number: i64,
    pub(crate) hash: [u8; 32],
    pub(crate) timestamp_ms: i64,
    /// Running maximum of raw header timestamps, assigned in chain order
    /// before any parallel bulk reducers read this block.
    pub(crate) chain_time_ms: i64,
    pub(crate) epoch_number: i64,
    pub(crate) epoch_index: i32,
    pub(crate) epoch_length: i32,
    pub(crate) dao: [u8; 32],
    pub(crate) compact_target: u32,
    pub(crate) uncles_count: i32,
    pub(crate) proposals_count: i32,
    /// Miner lock script hash from the cellbase witness (`None` for genesis).
    pub(crate) miner_lock_hash: Option<[u8; 32]>,
    pub(crate) transactions_count: i32,
    pub(crate) tx_range: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SporeProtocolFacts {
    pub(crate) spore_id: [u8; 32],
    pub(crate) content_type: String,
    pub(crate) content: Vec<u8>,
    pub(crate) cluster_id: Option<[u8; 32]>,
}

/// did:ckb identity cell facts. The item id is the full type-script args,
/// which is NOT fixed-width on chain (live testnet holds both 32-byte and
/// 20-byte ids), so it cannot share `SporeProtocolFacts`' fixed 32-byte id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DidCkbProtocolFacts {
    pub(crate) did_id: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ClusterProtocolFacts {
    pub(crate) cluster_id: [u8; 32],
    pub(crate) name: Option<String>,
    pub(crate) description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct MnftIssuerProtocolFacts {
    pub(crate) issuer_id: [u8; 20],
    pub(crate) name: Option<String>,
    pub(crate) info: Option<Vec<u8>>,
    pub(crate) class_count: u32,
    pub(crate) set_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct MnftClassProtocolFacts {
    pub(crate) class_id: Vec<u8>,
    pub(crate) issuer_id: [u8; 20],
    pub(crate) name: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) renderer: Option<String>,
    pub(crate) total: u32,
    pub(crate) issued: u32,
    pub(crate) configure: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct MnftTokenProtocolFacts {
    pub(crate) token_id: Vec<u8>,
    pub(crate) class_id: Vec<u8>,
    pub(crate) token_index: u32,
    pub(crate) characteristic: Vec<u8>,
    pub(crate) configure: u8,
    pub(crate) state: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DotbitProtocolFacts {
    pub(crate) account_id: [u8; 20],
    pub(crate) account: Option<String>,
    pub(crate) next_account_id: Option<[u8; 20]>,
    pub(crate) expired_at: Option<u64>,
    pub(crate) registered_at: Option<u64>,
    pub(crate) status: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct BitCellProtocolFacts {
    pub(crate) identity_id: [u8; 32],
    pub(crate) account_id: [u8; 20],
    pub(crate) account: String,
    pub(crate) expired_at: u64,
}

/// A `.cell` name cell: the decoded header/label plus the records payload from
/// the `WitnessArgs.output_type` at this output's own index, whose blake2b is
/// `data[1..33]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DotCellProtocolFacts {
    pub(crate) name: DotCellNameData,
    pub(crate) namespace_args: [u8; 20],
    pub(crate) records: Vec<DotCellRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) enum CellProtocolFacts {
    Spore(SporeProtocolFacts),
    DidCkb(DidCkbProtocolFacts),
    Cluster(ClusterProtocolFacts),
    MnftIssuer(MnftIssuerProtocolFacts),
    MnftClass(MnftClassProtocolFacts),
    MnftToken(MnftTokenProtocolFacts),
    Dotbit(DotbitProtocolFacts),
    BitCell(BitCellProtocolFacts),
    DotCell(DotCellProtocolFacts),
    /// An xUDT output's extension-script args (flags 0x1: from its args;
    /// flags 0x2: from the witness its args hash), resolved at facts time
    /// where the witnesses are at hand. Only the output's own transaction reads
    /// them (the extension binding), so a consumed cell does not carry them.
    XudtExtensions(Vec<Vec<u8>>),
}

impl CellProtocolFacts {
    /// What a created cell's facts leave in the live set for the transaction
    /// that later consumes it.
    pub(crate) fn kept_while_live(facts: &Option<CellProtocolFacts>) -> Option<CellProtocolFacts> {
        match facts {
            Some(CellProtocolFacts::XudtExtensions(_)) | None => None,
            Some(other) => Some(other.clone()),
        }
    }
}

/// An xUDT output's extension-script args, by the live rule
/// (`token_helpers::extract_xudt_extension_scripts_with`). Callers pass xUDT
/// outputs only; `witnesses` is called only for flags 0x2.
pub(crate) fn xudt_extension_facts<W, I>(
    type_args: Option<&[u8]>,
    witnesses: impl FnOnce() -> I,
) -> Option<CellProtocolFacts>
where
    W: AsRef<[u8]>,
    I: IntoIterator<Item = W>,
{
    let scripts =
        crate::sync::token_helpers::extract_xudt_extension_scripts_with(type_args?, witnesses)?;
    Some(CellProtocolFacts::XudtExtensions(
        scripts.into_iter().map(|script| script.args).collect(),
    ))
}

#[derive(Debug, Clone, Default)]
pub(crate) struct TxFacts {
    pub(crate) hash: [u8; 32],
    pub(crate) block_number: i64,
    pub(crate) block_hash: [u8; 32],
    pub(crate) timestamp_ms: i64,
    pub(crate) chain_time_ms: i64,
    pub(crate) block_dao_ar: u64,
    pub(crate) tx_index: i32,
    pub(crate) is_cellbase: bool,
    pub(crate) inputs_count: i16,
    pub(crate) outputs_count: i16,
    pub(crate) tx_size: i32,
    pub(crate) cycles: Option<i64>,
    pub(crate) dotbit_action: Option<String>,
    pub(crate) input_outpoints: Vec<OutPointKey>,
    pub(crate) output_range: Range<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize)]
pub(crate) struct OutPointKey {
    pub(crate) tx_hash: [u8; 32],
    pub(crate) index: u32,
}

impl OutPointKey {
    pub(crate) const fn new(tx_hash: [u8; 32], index: u32) -> Self {
        Self { tx_hash, index }
    }
}

/// Which side of a resolved transaction a cell is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CellSide {
    Input,
    Output,
}

/// Names one input or output cell of a transaction in an error message:
/// `input outpoint=0x<tx_hash>:<index>` / `output outpoint=0x<tx_hash>:<index>`.
///
/// The bulk reducers take one per cell they inspect; it is two words, and the
/// hex is written only when an error message is formatted, so the success path
/// builds no string.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CellLocator<'a> {
    side: CellSide,
    outpoint: &'a OutPointKey,
}

impl<'a> CellLocator<'a> {
    pub(crate) const fn input(outpoint: &'a OutPointKey) -> Self {
        Self {
            side: CellSide::Input,
            outpoint,
        }
    }

    pub(crate) const fn output(outpoint: &'a OutPointKey) -> Self {
        Self {
            side: CellSide::Output,
            outpoint,
        }
    }
}

impl std::fmt::Display for CellLocator<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let side = match self.side {
            CellSide::Input => "input",
            CellSide::Output => "output",
        };
        write!(
            formatter,
            "{side} outpoint=0x{}:{}",
            hex::encode(self.outpoint.tx_hash),
            self.outpoint.index
        )
    }
}

/// A bulk reducer's error for a UDT-tagged cell whose amount is lost
/// (`UdtParser::recorded_amount`'s refusal, in its one typed form,
/// `LostUdtAmountAt`): who read it (`reader`), the block, the transaction,
/// the cell and its data size. It ends the bulk sync as it is: no path gives
/// it another class here (the live path, which reads a stored payload, does).
///
/// Why it is the build's own lost amount and never a correct chain's cell:
/// the facts builder sets a cell's tag and its amount together, from its type
/// pair and its data (`binary_facts`: the tag is the pair rule's standard,
/// the amount is `UdtParser::parse_amount` of the data for a tag with a
/// standard), so a cell with a UDT tag (`CellSemanticTag::udt_standard`) has
/// an amount exactly when its data is long enough to hold one. Of a consumed
/// cell, the live-cell slot lost it. Of a created cell, this batch's facts
/// builder read none from data that holds one: what layout 9's builder did
/// for every xUDT-compatible cell (the tag fell in its amount parser's `_`
/// arm), and every reader skipped the cell in silence to the end of the sync.
#[cold]
pub(crate) fn lost_udt_cell_amount(
    reader: &str,
    lost: crate::parser::udt::LostUdtAmount,
    data_size: i32,
    tx: &ResolvedTxFacts<'_>,
    location: CellLocator<'_>,
) -> anyhow::Error {
    anyhow::Error::new(lost.at(
        format!("{reader}: UDT cell"),
        (
            &location.outpoint.tx_hash[..],
            i64::from(location.outpoint.index),
        ),
        format!(
            "block={}, tx=0x{}, tx_index={}, {location}, data_size={data_size}",
            tx.block_number,
            hex::encode(tx.tx_hash),
            tx.tx_index
        ),
    ))
}

/// Declares [`CellSemanticTag`] and, for the tests, [`CellSemanticTag::ALL`]
/// from ONE list of tags (lane "compatible amount", round 2): a tag cannot be
/// declared without being in the list every per-tag test walks. A
/// hand-written list beside the enum, or an exhaustive `match` mapping each
/// tag to its place in one, still compiles when a new tag is given a place
/// the list does not have; this cannot.
macro_rules! declare_cell_semantic_tags {
    ($($(#[$attr:meta])* $tag:ident,)+) => {
        #[doc(hidden)]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
        pub enum CellSemanticTag {
            $($(#[$attr])* $tag,)+
        }

        #[cfg(test)]
        impl CellSemanticTag {
            /// Every tag, in declaration order, declared with the enum.
            pub(crate) const ALL: &'static [CellSemanticTag] =
                &[$(CellSemanticTag::$tag,)+];
        }
    };
}

declare_cell_semantic_tags! {
    Plain,
    Dao,
    Sudt,
    Xudt,
    /// A cell of a deployment of the registry's xUDT-compatible list (resync
    /// fix round 4, item 1): the xUDT layout, its own standard.
    XudtCompatible,
    Dotbit,
    BitCell,
    DidCkb,
    Mnft,
    Spore,
    Cluster,
    DotCell,
}

impl CellSemanticTag {
    /// The tag of a UDT cell of `standard`: the one mapping from a standard
    /// to a tag, live and bulk.
    pub fn of_udt(standard: crate::parser::UdtStandard) -> Self {
        use crate::parser::UdtStandard;
        match standard {
            UdtStandard::Sudt => Self::Sudt,
            UdtStandard::Xudt => Self::Xudt,
            UdtStandard::XudtCompatible => Self::XudtCompatible,
        }
    }

    /// The standard of a UDT cell's tag; `None` for any other tag: the one
    /// mapping back. Exhaustive on purpose (lane "compatible amount"): which
    /// tags are UDT cells decides holders, transfers and `TOKEN_DAILY`
    /// membership, so a new tag says here whether it is one.
    ///
    /// What no per-tag test can catch (round 3): a new tag whose data holds an
    /// amount, declared here with `None`. The exhaustive match only forces a
    /// decision, the per-tag tests read this match back, and the amount rule
    /// (`binary_facts::parse_binary_udt_amount`) follows it. The test that
    /// does catch it holds the production facts builder to the registry:
    /// `binary_facts::every_udt_category_pair_has_its_amount_through_the_production_builder`,
    /// for a family the registry lists with category `udt`.
    pub fn udt_standard(self) -> Option<crate::parser::UdtStandard> {
        use crate::parser::UdtStandard;
        match self {
            Self::Sudt => Some(UdtStandard::Sudt),
            Self::Xudt => Some(UdtStandard::Xudt),
            Self::XudtCompatible => Some(UdtStandard::XudtCompatible),
            Self::Plain
            | Self::Dao
            | Self::Dotbit
            | Self::BitCell
            | Self::DidCkb
            | Self::Mnft
            | Self::Spore
            | Self::Cluster
            | Self::DotCell => None,
        }
    }

    /// Where a created cell's protocol facts come from: the one rule of the
    /// bulk sync's facts builder (`binary_facts`, which the bulk test seams
    /// run too). The xUDT layout, canonical or compatible
    /// (`UdtStandard::is_xudt`: resync fix round 4, item 1, "the xUDT layout,
    /// its own standard"), names extension scripts in its args, as the live
    /// rule reads them (`token_helpers::extract_xudt_extension_scripts`); a
    /// second builder the seams once ran read them for the canonical tag only
    /// (lane "compatible amount"; removed by lane "bulk seams").
    /// Exhaustive on purpose: a new tag says here where its facts come from.
    pub(crate) fn protocol_facts_source(self) -> ProtocolFactsSource {
        match self {
            Self::Spore
            | Self::Cluster
            | Self::Mnft
            | Self::Dotbit
            | Self::BitCell
            | Self::DidCkb
            | Self::DotCell => ProtocolFactsSource::Protocol,
            Self::Xudt | Self::XudtCompatible => ProtocolFactsSource::XudtExtensions,
            Self::Plain | Self::Dao | Self::Sudt => ProtocolFactsSource::None,
        }
    }

    /// Convert to bitmask bit for `TxIndexEntry.semantic_tags`.
    pub fn to_bit(self) -> u16 {
        use ckbadger_store::types::semantic_tags;
        match self {
            Self::Plain => semantic_tags::PLAIN,
            Self::Dao => semantic_tags::DAO,
            Self::Sudt => semantic_tags::SUDT,
            // one bit for the xUDT layout in the transaction index, canonical
            // or compatible: what it was before the two were told apart
            Self::Xudt | Self::XudtCompatible => semantic_tags::XUDT,
            Self::Dotbit => semantic_tags::DOTBIT,
            Self::BitCell => semantic_tags::BIT_CELL,
            Self::DidCkb => semantic_tags::DID_CKB,
            Self::Mnft => semantic_tags::MNFT,
            Self::Spore => semantic_tags::SPORE,
            Self::Cluster => semantic_tags::CLUSTER,
            Self::DotCell => semantic_tags::DOTCELL,
        }
    }
}

/// [`CellSemanticTag::protocol_facts_source`]'s answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProtocolFactsSource {
    /// The cell's scalar facts are all there is.
    None,
    /// The xUDT layout: the extension scripts' args its type args name
    /// ([`xudt_extension_facts`]), read where the witnesses are at hand.
    XudtExtensions,
    /// A protocol cell: [`parse_protocol_facts`] over the parsed cell.
    Protocol,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) enum DaoCellState {
    Deposit,
    WithdrawRequest { deposit_block_number: i64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct DaoCompensationArs {
    pub(crate) deposit_ar: u64,
    pub(crate) withdraw_request_ar: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct CellFacts {
    pub(crate) outpoint: OutPointKey,
    pub(crate) created_at_block: i64,
    pub(crate) created_by_block_dao_ar: u64,
    pub(crate) capacity: i64,
    pub(crate) lock_script_hash_id: InternId,
    pub(crate) lock_code_hash_id: InternId,
    pub(crate) lock_hash_type: i16,
    pub(crate) lock_args_id: InternId,
    /// The type script's hash, code hash, hash type and args are set together
    /// from one packed script (`binary_facts`), so a typed cell always carries
    /// its hash type: a site reading a missing hash type as "not X" never
    /// meets a typed cell (resync fix round, logic NOTE N1).
    pub(crate) type_script_hash_id: Option<InternId>,
    pub(crate) type_code_hash_id: Option<InternId>,
    pub(crate) type_hash_type: Option<i16>,
    pub(crate) type_args_id: Option<InternId>,
    pub(crate) occupied_capacity: i64,
    pub(crate) data_size: i32,
    pub(crate) data: Vec<u8>,
    pub(crate) data_hash: Option<[u8; 32]>,
    pub(crate) udt_amount: Option<u128>,
    pub(crate) semantic_tag: CellSemanticTag,
    pub(crate) dao_state: Option<DaoCellState>,
    pub(crate) protocol_facts: Option<CellProtocolFacts>,
}

#[derive(Debug, Clone)]
pub(crate) struct ResolvedInputFacts {
    pub(crate) outpoint: OutPointKey,
    pub(crate) created_at_block: i64,
    pub(crate) created_by_block_dao_ar: u64,
    pub(crate) capacity: i64,
    pub(crate) occupied_capacity: i64,
    pub(crate) udt_amount: Option<u128>,
    pub(crate) lock_script_hash_id: InternId,
    pub(crate) lock_code_hash_id: InternId,
    pub(crate) lock_hash_type: i16,
    pub(crate) lock_args_id: InternId,
    pub(crate) type_script_hash_id: Option<InternId>,
    pub(crate) type_code_hash_id: Option<InternId>,
    pub(crate) type_hash_type: Option<i16>,
    pub(crate) type_args_id: Option<InternId>,
    pub(crate) data_size: i32,
    pub(crate) data_hash: Option<[u8; 32]>,
    pub(crate) semantic_tag: CellSemanticTag,
    pub(crate) dao_state: Option<DaoCellState>,
    pub(crate) dao_compensation_ars: Option<DaoCompensationArs>,
    pub(crate) protocol_facts: Option<CellProtocolFacts>,
}

#[derive(Debug, Clone)]
pub(crate) struct ResolvedTxFacts<'a> {
    pub(crate) tx_hash: [u8; 32],
    pub(crate) block_number: i64,
    pub(crate) block_hash: [u8; 32],
    pub(crate) timestamp_ms: i64,
    pub(crate) chain_time_ms: i64,
    pub(crate) block_dao_ar: u64,
    pub(crate) tx_index: i32,
    pub(crate) dotbit_action: Option<String>,
    pub(crate) resolved_inputs: Vec<ResolvedInputFacts>,
    pub(crate) cells: Cow<'a, [CellFacts]>,
}

impl ResolvedTxFacts<'_> {
    /// Whether this is its block's cellbase: tx position 0, the same rule the
    /// binary facts builder sets `TxFacts::is_cellbase` from.
    pub(crate) fn is_cellbase(&self) -> bool {
        self.tx_index == 0
    }
}

#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactsArenaSnapshot {
    pub tx_count: usize,
    pub cells: Vec<CellFactsSnapshot>,
}

#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellFactsSnapshot {
    pub occupied_capacity: i64,
    pub udt_amount: Option<u128>,
    pub semantic_tag: CellSemanticTag,
}

impl FactsArenaSnapshot {
    pub(crate) fn from_facts_arena(arena: &FactsArena) -> Self {
        Self {
            tx_count: arena.txs.len(),
            cells: arena
                .cells
                .iter()
                .map(|cell| CellFactsSnapshot {
                    occupied_capacity: cell.occupied_capacity,
                    udt_amount: cell.udt_amount,
                    semantic_tag: cell.semantic_tag,
                })
                .collect(),
        }
    }
}

// ---------------------------------------------------------------------------
// Shared protocol facts parsing (single calculation path for both
// pipeline.rs and binary_facts.rs)
// ---------------------------------------------------------------------------

pub(crate) fn parse_fixed_protocol_id<const N: usize>(
    bytes: &[u8],
    label: &str,
    tx_hash: &[u8; 32],
    output_index: i16,
) -> Result<[u8; N]> {
    bytes.try_into().map_err(|_| {
        anyhow!(
            "invalid {} length in protocol facts: tx=0x{}, output_index={}, expected={}, actual={}",
            label,
            hex::encode(tx_hash),
            output_index,
            N,
            bytes.len()
        )
    })
}

pub(crate) fn parse_optional_fixed_protocol_id<const N: usize>(
    bytes: Option<&Vec<u8>>,
    label: &str,
    tx_hash: &[u8; 32],
    output_index: i16,
) -> Result<Option<[u8; N]>> {
    bytes
        .map(|value| parse_fixed_protocol_id::<N>(value, label, tx_hash, output_index))
        .transpose()
}

/// Decode the protocol-level facts of one output cell.
///
/// `witness` is the raw `WitnessArgs` at **this output's own index** in the
/// transaction, or `None` when the transaction has no witness there. `.cell`
/// name cells keep their records payload in it (spec §1.3); every other
/// protocol ignores it. `witness_bundle` is the separate, tx-level `.bit`
/// (DAS) witness parse.
pub(crate) fn parse_protocol_facts(
    cell: &ParsedCell,
    semantic_tag: CellSemanticTag,
    witness_bundle: &DotbitWitnessBundle,
    witness: Option<&[u8]>,
    tx_hash: &[u8; 32],
    output_index: i16,
) -> Result<Option<CellProtocolFacts>> {
    match semantic_tag {
        CellSemanticTag::Plain
        | CellSemanticTag::Dao
        | CellSemanticTag::Sudt
        | CellSemanticTag::Xudt
        | CellSemanticTag::XudtCompatible => Ok(None),
        CellSemanticTag::DotCell => {
            let name = DotCellParser::parse_name_parsed_cell(cell)
                .map_err(|e| {
                    anyhow!(
                        "dotcell name cell parse failed: tx=0x{}, output_index={}: {e}",
                        hex::encode(tx_hash),
                        output_index
                    )
                })?
                .ok_or_else(|| {
                    anyhow!(
                        "semantic tag DotCell but cell is not a Cells Account cell: tx=0x{}, output_index={}",
                        hex::encode(tx_hash),
                        output_index
                    )
                })?;
            let witness = witness.ok_or_else(|| {
                anyhow!(
                    "dotcell name cell has no witness at its output index: tx=0x{}, output_index={}",
                    hex::encode(tx_hash),
                    output_index
                )
            })?;
            let records = DotCellParser::parse_witness_records_bytes(witness, &name.records_hash)
                .map_err(|e| {
                anyhow!(
                    "dotcell records: tx=0x{}, output_index={}: {e}",
                    hex::encode(tx_hash),
                    output_index
                )
            })?;
            let namespace_args = parse_fixed_protocol_id::<20>(
                cell.type_args.as_deref().unwrap_or(&[]),
                "dotcell namespace args",
                tx_hash,
                output_index,
            )?;
            Ok(Some(CellProtocolFacts::DotCell(DotCellProtocolFacts {
                name,
                namespace_args,
                records,
            })))
        }
        CellSemanticTag::BitCell => {
            let cell = BitCellParser::parse_parsed_cell(cell).ok_or_else(|| {
                anyhow!(
                    "failed to parse .bit Cell semantics in protocol facts: tx=0x{}, output_index={}, data_len={}",
                    hex::encode(tx_hash),
                    output_index,
                    cell.data.len()
                )
            })?;
            Ok(Some(CellProtocolFacts::BitCell(BitCellProtocolFacts {
                identity_id: parse_fixed_protocol_id::<32>(
                    &cell.identity_id,
                    ".bit Cell identity_id",
                    tx_hash,
                    output_index,
                )?,
                account_id: parse_fixed_protocol_id::<20>(
                    &cell.account_id,
                    ".bit Cell account_id",
                    tx_hash,
                    output_index,
                )?,
                account: cell.account,
                expired_at: cell.expired_at,
            })))
        }
        CellSemanticTag::Spore => {
            let spore = SporeParser::parse_spore_parsed_cell(cell).ok_or_else(|| {
                anyhow!(
                    "failed to parse Spore cell semantics in protocol facts: tx=0x{}, output_index={}",
                    hex::encode(tx_hash),
                    output_index
                )
            })?;
            Ok(Some(CellProtocolFacts::Spore(SporeProtocolFacts {
                spore_id: parse_fixed_protocol_id::<32>(
                    &spore.spore_id,
                    "spore_id",
                    tx_hash,
                    output_index,
                )?,
                content_type: spore.content_type,
                content: spore.content,
                cluster_id: parse_optional_fixed_protocol_id::<32>(
                    spore.cluster_id.as_ref(),
                    "spore cluster_id",
                    tx_hash,
                    output_index,
                )?,
            })))
        }
        CellSemanticTag::DidCkb => {
            // The tag is given to did:ckb ITEMS only (`cell_semantic_tag`,
            // by `DidCkbParser::is_item_id`), and the parse reads the same
            // rule: a tagged cell always parses, to an id of 20 to 32 bytes
            // (the type args verbatim). The error is for a caller that hands
            // in the tag for a cell the rule refuses; no chain data does
            // (a cell under the did:ckb type script whose type args are no
            // id is tagged `Plain` and never comes here: P2d).
            let did = DidCkbParser::parse_did_parsed_cell(cell).ok_or_else(|| {
                anyhow!(
                    "a cell tagged did:ckb is no did:ckb item (the tag and the item rule \
                     disagree): tx=0x{}, output_index={}, type_args_len={}",
                    hex::encode(tx_hash),
                    output_index,
                    cell.type_args.as_ref().map_or(0, Vec::len)
                )
            })?;
            Ok(Some(CellProtocolFacts::DidCkb(DidCkbProtocolFacts {
                did_id: did.did_id,
            })))
        }
        CellSemanticTag::Cluster => {
            let cluster = SporeParser::parse_cluster_parsed_cell(cell).ok_or_else(|| {
                anyhow!(
                    "failed to parse Cluster cell semantics in protocol facts: tx=0x{}, output_index={}",
                    hex::encode(tx_hash),
                    output_index
                )
            })?;
            Ok(Some(CellProtocolFacts::Cluster(ClusterProtocolFacts {
                cluster_id: parse_fixed_protocol_id::<32>(
                    &cluster.cluster_id,
                    "cluster_id",
                    tx_hash,
                    output_index,
                )?,
                name: cluster.name,
                description: cluster.description,
            })))
        }
        CellSemanticTag::Mnft => {
            if let Some(issuer) = MnftParser::parse_issuer_parsed_cell(cell) {
                return Ok(Some(CellProtocolFacts::MnftIssuer(
                    MnftIssuerProtocolFacts {
                        issuer_id: parse_fixed_protocol_id::<20>(
                            &issuer.issuer_id,
                            "mnft issuer_id",
                            tx_hash,
                            output_index,
                        )?,
                        name: issuer.name,
                        info: issuer.info,
                        class_count: issuer.class_count,
                        set_count: issuer.set_count,
                    },
                )));
            }

            if let Some(class) = MnftParser::parse_class_parsed_cell(cell) {
                return Ok(Some(CellProtocolFacts::MnftClass(MnftClassProtocolFacts {
                    class_id: class.class_id,
                    issuer_id: parse_fixed_protocol_id::<20>(
                        &class.issuer_id,
                        "mnft class issuer_id",
                        tx_hash,
                        output_index,
                    )?,
                    name: class.name,
                    description: class.description,
                    renderer: class.renderer,
                    total: class.total,
                    issued: class.issued,
                    configure: class.configure,
                })));
            }

            if let Some(token) = MnftParser::parse_token_parsed_cell(cell) {
                return Ok(Some(CellProtocolFacts::MnftToken(MnftTokenProtocolFacts {
                    token_id: token.token_id,
                    class_id: token.class_id,
                    token_index: token.token_index,
                    characteristic: token.characteristic,
                    configure: token.configure,
                    state: token.state,
                })));
            }

            Err(anyhow!(
                "failed to parse mNFT cell semantics in protocol facts: tx=0x{}, output_index={}",
                hex::encode(tx_hash),
                output_index
            ))
        }
        CellSemanticTag::Dotbit => {
            let Some(mut account) = DotbitParser::parse_account_parsed_cell(cell) else {
                crate::parser::dotbit::log_unindexed_account_cell(
                    &format!("0x{}", hex::encode(tx_hash)),
                    output_index,
                    &cell.data,
                );
                return Ok(None);
            };

            if let Some(data) = witness_bundle.accounts.get(account.account_id.as_slice()) {
                account.account = data.name.clone();
                account.registered_at = data.registered_at;
                account.status = data.status;
            }

            if account.account.is_none() {
                // Same rule as live `parse_account_outputs`: the data names the
                // account, so it is an identity; only its name is unknown.
                warn!(
                    tx = hex::encode(tx_hash),
                    output_index,
                    account_id = hex::encode(&account.account_id),
                    "indexing DotBit account without a name: name missing in DAS witness"
                );
            }

            Ok(Some(CellProtocolFacts::Dotbit(DotbitProtocolFacts {
                account_id: parse_fixed_protocol_id::<20>(
                    &account.account_id,
                    "dotbit account_id",
                    tx_hash,
                    output_index,
                )?,
                account: account.account,
                next_account_id: parse_optional_fixed_protocol_id::<20>(
                    account.next_account_id.as_ref(),
                    "dotbit next_account_id",
                    tx_hash,
                    output_index,
                )?,
                expired_at: account.expired_at,
                registered_at: account.registered_at,
                status: account.status,
            })))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every tag, for the rules that must answer for each:
    /// [`CellSemanticTag::ALL`], declared with the enum.
    const ALL_TAGS: &[CellSemanticTag] = CellSemanticTag::ALL;

    /// Round 2, B3: the list every per-tag test walks is the enum's
    /// declaration, in its order, each tag once (its discriminant is its
    /// place). That it is complete is the macro's: a tag is declared in it.
    ///
    /// What it guards (round 3): nothing the macro does not. The list's
    /// completeness, order and uniqueness are `declare_cell_semantic_tags!`'s
    /// by construction, so this test restates it; and its `DotCell` pin is
    /// no guard: it fails whenever a tag is appended, right or wrong, and is
    /// re-pinned then. It is kept as a statement of what `ALL` is.
    #[test]
    fn all_is_every_tag_once_in_declaration_order() {
        for (place, tag) in CellSemanticTag::ALL.iter().enumerate() {
            assert_eq!(*tag as usize, place, "{tag:?}");
        }
        assert_eq!(
            CellSemanticTag::ALL.last(),
            Some(&CellSemanticTag::DotCell),
            "the last declared tag"
        );
    }

    /// Lane "compatible amount": the one rule of where a cell's protocol
    /// facts come from reads the xUDT extension for exactly the tags of the
    /// xUDT layout, by THE predicate (`UdtStandard::is_xudt` through
    /// `udt_standard`), and parses protocol facts for no UDT tag.
    #[test]
    fn the_xudt_extension_is_read_for_exactly_the_xudt_layout() {
        for &tag in ALL_TAGS {
            let xudt_layout = tag
                .udt_standard()
                .is_some_and(|standard| standard.is_xudt());
            let source = tag.protocol_facts_source();
            assert_eq!(
                source == ProtocolFactsSource::XudtExtensions,
                xudt_layout,
                "{tag:?}: {source:?}"
            );
            if tag.udt_standard().is_some() {
                assert_ne!(source, ProtocolFactsSource::Protocol, "{tag:?}");
            }
        }
        assert_eq!(
            CellSemanticTag::XudtCompatible.protocol_facts_source(),
            ProtocolFactsSource::XudtExtensions
        );
    }

    /// Lane "compatible amount", the sweep: the tag of each UDT standard and
    /// the standard of each tag are one mapping each way, a standard for
    /// exactly the three UDT tags (the compatible one among them: the bulk
    /// token owner's holders, transfers and `TOKEN_DAILY` membership ask it).
    ///
    /// What it guards and what it does not (round 2, B4): its table restates
    /// `udt_standard`'s match, so it holds that table to a second, deliberate
    /// statement (a change to one fails here until the other says the same)
    /// and that `of_udt` inverts it. It does not say that the three UDT tags
    /// are given to the right cells: that the tag a pair classifies to has
    /// the standard the pair rule gives is
    /// `binary_facts::every_registered_pairs_tag_has_the_standard_its_pair_runs`.
    #[test]
    fn every_udt_tag_maps_to_its_standard_and_back() {
        use crate::parser::UdtStandard;
        for &tag in ALL_TAGS {
            let expected = match tag {
                CellSemanticTag::Sudt => Some(UdtStandard::Sudt),
                CellSemanticTag::Xudt => Some(UdtStandard::Xudt),
                CellSemanticTag::XudtCompatible => Some(UdtStandard::XudtCompatible),
                CellSemanticTag::Plain
                | CellSemanticTag::Dao
                | CellSemanticTag::Dotbit
                | CellSemanticTag::BitCell
                | CellSemanticTag::DidCkb
                | CellSemanticTag::Mnft
                | CellSemanticTag::Spore
                | CellSemanticTag::Cluster
                | CellSemanticTag::DotCell => None,
            };
            assert_eq!(tag.udt_standard(), expected, "{tag:?}");
            if let Some(standard) = expected {
                assert_eq!(CellSemanticTag::of_udt(standard), tag, "{tag:?}");
            }
        }
    }

    /// The sweep: a consumed cell of any tag but `.bit`'s, carrying no `.bit`
    /// facts, names no `.bit` account in its activity.
    #[test]
    fn no_tag_but_dotbits_names_a_dotbit_account() {
        let interner = crate::sync::bulk_build::interner::IdentityInterner::default();
        let id = interner.intern_bytes(vec![0x01]);
        for &tag in ALL_TAGS {
            if tag == CellSemanticTag::Dotbit {
                continue;
            }
            let input = ResolvedInputFacts {
                outpoint: OutPointKey::new([0x0b; 32], 0),
                created_at_block: 1,
                created_by_block_dao_ar: 0,
                capacity: 1,
                occupied_capacity: 1,
                udt_amount: None,
                lock_script_hash_id: id,
                lock_code_hash_id: id,
                lock_hash_type: 1,
                lock_args_id: id,
                type_script_hash_id: None,
                type_code_hash_id: None,
                type_hash_type: None,
                type_args_id: None,
                data_size: 0,
                data_hash: None,
                semantic_tag: tag,
                dao_state: None,
                dao_compensation_ars: None,
                protocol_facts: None,
            };
            assert_eq!(
                crate::sync::bulk_build::bulk_input_dotbit_account_id(&input).unwrap(),
                &[] as &[u8],
                "{tag:?}"
            );
        }
    }

    fn mainnet_account_cell(data_hex: &str) -> ParsedCell {
        let data = crate::rpc::parse_hex_to_bytes(data_hex);
        ParsedCell {
            capacity: 300_00000000,
            lock_code_hash: vec![0; 32],
            lock_hash_type: 1,
            lock_args: Vec::new(),
            lock_script_hash: vec![0x11; 32],
            type_code_hash: Some(crate::rpc::parse_hex_to_bytes(
                crate::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID,
            )),
            type_hash_type: Some(1),
            type_args: Some(Vec::new()),
            type_script_hash: Some(vec![0x22; 32]),
            data_hash: [0; 32],
            data_size: i32::try_from(data.len()).unwrap(),
            data,
        }
    }

    /// Bulk keeps the same identity rule as the activity builder: an
    /// AccountCell whose data names an account gets `.bit` facts (and so its
    /// id travels to its consumption) even when the DAS witness lacks its
    /// name; one whose data names none (the root AccountCell) gets none.
    #[test]
    fn dotbit_facts_follow_the_activity_identity_rule_not_the_witness_name() {
        use crate::parser::dotbit::fixtures::{
            MAINNET_ACCOUNT_CELL_DATA, MAINNET_ACCOUNT_CELL_ID, MAINNET_ROOT_ACCOUNT_CELL_DATA,
        };
        let nameless = mainnet_account_cell(MAINNET_ACCOUNT_CELL_DATA);
        let facts = parse_protocol_facts(
            &nameless,
            CellSemanticTag::Dotbit,
            &DotbitWitnessBundle::default(),
            None,
            &[0x7b; 32],
            0,
        )
        .unwrap();
        let expected_id = crate::rpc::parse_hex_to_bytes(MAINNET_ACCOUNT_CELL_ID);
        match facts {
            Some(CellProtocolFacts::Dotbit(dotbit)) => {
                assert_eq!(dotbit.account_id.to_vec(), expected_id);
                assert_eq!(dotbit.account, None, "the witness carried no name");
            }
            other => panic!("a nameless account is still an account: {other:?}"),
        }
        assert_eq!(
            DotbitParser::parse_account_id_from_data(
                nameless.type_code_hash.as_deref().unwrap(),
                1,
                nameless.type_args.as_deref(),
                &nameless.data,
            ),
            Some(expected_id)
        );

        let root = mainnet_account_cell(MAINNET_ROOT_ACCOUNT_CELL_DATA);
        assert!(parse_protocol_facts(
            &root,
            CellSemanticTag::Dotbit,
            &DotbitWitnessBundle::default(),
            None,
            &[0x7c; 32],
            0,
        )
        .unwrap()
        .is_none());
    }

    #[test]
    fn malformed_bit_cell_fails_protocol_fact_parsing_with_context() {
        let tx_hash = [0x7a; 32];
        let cell = ParsedCell {
            capacity: 100_00000000,
            lock_code_hash: vec![0; 32],
            lock_hash_type: 1,
            lock_args: Vec::new(),
            lock_script_hash: vec![0x11; 32],
            type_code_hash: Some(crate::rpc::parse_hex_to_bytes(
                crate::parser::bit_cell::BIT_CELL_CODE_HASH_TESTNET,
            )),
            type_hash_type: Some(1),
            type_args: Some(Vec::new()),
            type_script_hash: Some(vec![0x22; 32]),
            data_hash: [0; 32],
            data_size: 3,
            data: vec![1, 2, 3],
        };

        let err = parse_protocol_facts(
            &cell,
            CellSemanticTag::BitCell,
            &DotbitWitnessBundle::default(),
            None,
            &tx_hash,
            4,
        )
        .expect_err("recognized malformed .bit Cell must fail fast");

        let message = err.to_string();
        assert!(message.contains("failed to parse .bit Cell semantics"));
        assert!(message.contains(&format!("tx=0x{}", hex::encode(tx_hash))));
        assert!(message.contains("output_index=4"));
    }

    #[test]
    fn facts_arena_defaults_to_empty_indexes() {
        let arena = FactsArena::default();
        assert!(arena.blocks.is_empty());
        assert!(arena.txs.is_empty());
        assert!(arena.cells.is_empty());
    }
}
