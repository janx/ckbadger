use crate::parser::registry::Network;
use std::borrow::Cow;
use std::ops::Range;

use anyhow::Result;
use serde::Serialize;

use crate::parser::cell::ParsedCell;
#[cfg(test)]
use crate::parser::dotbit::DotbitParser;
use crate::parser::dotbit::DotbitWitnessBundle;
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

// The protocol facts are the one read's (`parser::protocol_cell`), shared by
// the bulk sync, the live path and the API (re-sync round C, rule 1).
pub(crate) use crate::parser::protocol_cell::{
    BitCellProtocolFacts, CellProtocolFacts, ClusterProtocolFacts, DidCkbProtocolFacts,
    DotCellProtocolFacts, DotbitProtocolFacts, MnftClassProtocolFacts, MnftIssuerProtocolFacts,
    MnftTokenProtocolFacts, SporeProtocolFacts,
};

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
    /// The outputs under an item protocol's type script that the read could
    /// not read, set by the facts builder where it branches on the read's
    /// verdict ([`parse_protocol_facts`]); `None` for a transaction with none
    /// (one branch for every other transaction).
    pub(crate) unread: Option<Box<TxUnread>>,
}

/// What a transaction holds of cells an item protocol's read could not read
/// (store layout 15, lane "protocol drift", T). Allocated only for a
/// transaction that has one.
#[derive(Debug, Clone, Default)]
pub(crate) struct TxUnread {
    /// Each output the read refused, by its position in the transaction,
    /// with the read's verdict (the protocol and why), in output order.
    pub(crate) outputs: Vec<(u32, crate::parser::protocol_cell::UnreadableProtocolCell)>,
    /// The inputs whose items the transaction froze ([`freeze_inputs`]), set
    /// by the sequencer: each input's facts moved here, so its cell is an
    /// ordinary consumed cell to every reducer.
    pub(crate) frozen: Vec<FrozenInput>,
    /// The frozen items the transaction reads back with their consumed side
    /// (`protocol_cell::reads_back_with_consumed_side`), set by the
    /// sequencer from the freeze it recorded: the object reducer and the
    /// history take each one's frozen state as the transaction's consumed
    /// side (store layout 15, the way back). A frozen item read back without
    /// one is the object reducer's alone, at the row it reads; the sequencer
    /// drops its freeze record there.
    pub(crate) rereads: Vec<Reread>,
}

/// A frozen item a transaction reads back with its consumed side: the
/// item's facts as the freeze kept them (the frozen state), the unread mark
/// its row carries, and the frozen holder: the lock hash of the cell the
/// freeze consumed. Every fact about the frozen item comes from here, never
/// from the unreadable cell the transaction consumes.
#[derive(Debug, Clone)]
pub(crate) struct Reread {
    pub(crate) facts: CellProtocolFacts,
    pub(crate) mark: ckbadger_store::UnreadMark,
    pub(crate) owner_lock_hash: [u8; 32],
}

/// An input whose item its transaction froze: its position among the
/// transaction's inputs, the item's facts (the cell's, as its creation read
/// them), the unread mark its row gets and the frozen holder (the cell's
/// lock hash, which a re-read takes as the holder that departs).
#[derive(Debug, Clone)]
pub(crate) struct FrozenInput {
    pub(crate) input_index: usize,
    pub(crate) facts: CellProtocolFacts,
    pub(crate) mark: ckbadger_store::UnreadMark,
    pub(crate) owner_lock_hash: [u8; 32],
}

impl TxUnread {
    /// The interned type scripts of the outputs the read refused, protocol
    /// infrastructure excluded: the set the freeze rule reads.
    pub(crate) fn unread_type_script_ids(
        &self,
        cells: &[CellFacts],
        tx_hash: &[u8; 32],
    ) -> Result<Vec<InternId>> {
        let mut scripts = Vec::with_capacity(self.outputs.len());
        for (index, cell) in &self.outputs {
            if cell.infrastructure {
                continue;
            }
            let output = usize::try_from(*index)
                .ok()
                .and_then(|index| cells.get(index))
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "an unreadable output lies outside its transaction: tx=0x{} output_index={index}",
                        hex::encode(tx_hash)
                    )
                })?;
            scripts.push(output.type_script_hash_id.ok_or_else(|| {
                anyhow::anyhow!(
                    "an unreadable protocol output has no type script: tx=0x{} output_index={index}",
                    hex::encode(tx_hash)
                )
            })?);
        }
        Ok(scripts)
    }

    /// The consumed `.cell` name the frozen input at `input_index` carried,
    /// for the classifier's consumed side.
    pub(crate) fn frozen_dotcell(
        &self,
        input_index: usize,
    ) -> Option<&crate::parser::DotCellNameData> {
        self.frozen
            .iter()
            .find(|frozen| frozen.input_index == input_index)
            .and_then(|frozen| match &frozen.facts {
                CellProtocolFacts::DotCell(dotcell) => Some(&dotcell.name),
                _ => None,
            })
    }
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

    /// Whether this tag's protocol gives its cells item rows: the tags the
    /// one read (`parser::protocol_cell::read_protocol_cell`) reads, exactly
    /// those whose facts come from it ([`Self::protocol_facts_source`]). A
    /// cell of such a tag with no facts is a cell its protocol's read could
    /// not read: the bulk reducer's one test on a factless output.
    pub const fn is_item_protocol(self) -> bool {
        matches!(
            self,
            Self::Spore
                | Self::Cluster
                | Self::Mnft
                | Self::Dotbit
                | Self::BitCell
                | Self::DidCkb
                | Self::DotCell
        )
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
    WithdrawRequest {
        deposit_block_number: i64,
    },
    /// A Nervos DAO-typed cell whose data is not 8 bytes
    /// (`DaoPhase::Unspendable`, lane X7): in no DAO lifecycle, and the chain
    /// can never spend it.
    Unspendable {
        data_len: usize,
    },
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
    /// The transaction's [`TxUnread`], as its facts carry it.
    pub(crate) unread: Option<Box<TxUnread>>,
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

/// The inputs of a transaction whose items it leaves unread (the freeze
/// rule, `protocol_cell::freezes`, over the transaction's unreadable outputs'
/// interned type scripts and its readable outputs' items): each such input's
/// facts move from the input to `unread.frozen`, so every reducer and the
/// activity builder see an ordinary consumed cell, and the object reducer
/// marks the item's row. Runs only for a transaction whose facts carry
/// unreadable outputs. `view` resolves the frozen cell's lock (the frozen
/// holder, kept as bytes: its interned id may be reused once no live cell
/// holds it); a caller without the interner's view (`BulkSequencer::resolve`,
/// test materializers of chains with no unreadable cell) reaches a freeze
/// only with a chain it was not built for: an error naming the transaction.
pub(crate) fn freeze_inputs(
    unread: &mut TxUnread,
    resolved_inputs: &mut [ResolvedInputFacts],
    outputs: &[CellFacts],
    block_number: i64,
    tx_index: i32,
    tx_hash: &[u8; 32],
    view: Option<&super::interner::FrozenIdentityView>,
) -> Result<()> {
    use crate::parser::protocol_cell::freezes;
    use anyhow::anyhow;
    let scripts = unread.unread_type_script_ids(outputs, tx_hash)?;
    if scripts.is_empty() {
        return Ok(());
    }
    let tx_index = u32::try_from(tx_index).map_err(|_| {
        anyhow!(
            "negative transaction index {tx_index}: tx=0x{}",
            hex::encode(tx_hash)
        )
    })?;
    for (input_index, input) in resolved_inputs.iter_mut().enumerate() {
        let (Some(facts), Some(script)) =
            (input.protocol_facts.as_ref(), input.type_script_hash_id)
        else {
            continue;
        };
        let Some(item) = facts.item_key() else {
            continue;
        };
        let readable = outputs
            .iter()
            .filter_map(|cell| cell.protocol_facts.as_ref()?.item_key());
        if !freezes(&scripts, &script, item, readable) {
            continue;
        }
        let view = view.ok_or_else(|| {
            anyhow!(
                "a freeze needs the interner's view for the frozen holder: tx=0x{}",
                hex::encode(tx_hash)
            )
        })?;
        let owner_lock_hash: [u8; 32] = view
            .resolve_bytes(input.lock_script_hash_id)
            .try_into()
            .map_err(|_| {
                anyhow!(
                    "a frozen cell's lock hash is not 32 bytes: tx=0x{}",
                    hex::encode(tx_hash)
                )
            })?;
        let mark = ckbadger_store::UnreadMark {
            block_number,
            tx_index,
            lock_hash: owner_lock_hash,
            capacity: u64::try_from(input.capacity).map_err(|_| {
                anyhow!(
                    "negative capacity of a frozen input: tx=0x{}",
                    hex::encode(tx_hash)
                )
            })?,
            occupied_capacity: u64::try_from(input.occupied_capacity).map_err(|_| {
                anyhow!(
                    "negative occupied capacity of a frozen input: tx=0x{}",
                    hex::encode(tx_hash)
                )
            })?,
        };
        if let Some(facts) = input.protocol_facts.take() {
            unread.frozen.push(FrozenInput {
                input_index,
                facts,
                mark,
                owner_lock_hash,
            });
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Protocol facts: the one read (`parser::protocol_cell`)
// ---------------------------------------------------------------------------

/// The protocol facts of one output cell: the one read
/// (`parser::protocol_cell::read_protocol_cell`), logged where the cell is
/// created ([`log_protocol_cell_read`], the line the live path logs too).
/// Never an error: a cell under an item protocol's type script that the read
/// cannot read has no facts and is an ordinary cell (re-sync round C, rule 2);
/// the caller keeps the verdict on the transaction ([`TxUnread`]) and the
/// reducer records its marker.
///
/// `witness` is the raw `WitnessArgs` at **this output's own index** in the
/// transaction, or `None` when the transaction has no witness there. `.cell`
/// name cells keep their records payload in it (spec §1.3); every other
/// protocol ignores it. `witness_bundle` is the separate, tx-level `.bit`
/// (DAS) witness parse. `network` names the network's `.cell` namespace.
#[allow(clippy::too_many_arguments)]
pub(crate) fn parse_protocol_facts(
    cell: &ParsedCell,
    semantic_tag: CellSemanticTag,
    network: Network,
    witness_bundle: &DotbitWitnessBundle,
    witness: Option<&[u8]>,
    tx_hash: &[u8; 32],
    output_index: usize,
    block_number: i64,
) -> crate::parser::protocol_cell::ProtocolCellRead {
    use crate::parser::protocol_cell::{
        log_protocol_cell_read, read_protocol_cell, ProtocolCellBytes, ProtocolCellRead,
    };
    if !semantic_tag.is_item_protocol() {
        return ProtocolCellRead::NoItemProtocol;
    }
    let Some(bytes) = ProtocolCellBytes::of_parsed(cell) else {
        return ProtocolCellRead::NoItemProtocol;
    };
    let read = read_protocol_cell(bytes, semantic_tag, network, witness_bundle, witness);
    log_protocol_cell_read(network, block_number, tx_hash, output_index, &read);
    read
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
        let network = crate::parser::registry::Network::Mainnet;
        use crate::parser::dotbit::fixtures::{
            MAINNET_ACCOUNT_CELL_DATA, MAINNET_ACCOUNT_CELL_ID, MAINNET_ROOT_ACCOUNT_CELL_DATA,
        };
        let nameless = mainnet_account_cell(MAINNET_ACCOUNT_CELL_DATA);
        let facts = parse_protocol_facts(
            &nameless,
            CellSemanticTag::Dotbit,
            Network::Mainnet,
            &DotbitWitnessBundle::default(),
            None,
            &[0x7b; 32],
            0,
            1,
        )
        .into_item();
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
                network,
                nameless.type_code_hash.as_deref().unwrap(),
                1,
                &nameless.data,
            ),
            Some(expected_id)
        );

        let root = mainnet_account_cell(MAINNET_ROOT_ACCOUNT_CELL_DATA);
        assert!(parse_protocol_facts(
            &root,
            CellSemanticTag::Dotbit,
            Network::Mainnet,
            &DotbitWitnessBundle::default(),
            None,
            &[0x7c; 32],
            0,
            1,
        )
        .into_item()
        .is_none());
    }

    /// Re-pinned in re-sync round C (rule 2: a cell its protocol's read
    /// cannot read is an ordinary cell on both paths, never a stop; it was
    /// `malformed_bit_cell_fails_protocol_fact_parsing_with_context`, which
    /// pinned the bulk sync's stop "failed to parse .bit Cell semantics" with
    /// the tx and the output index): the facts builder gives the cell no
    /// facts and names it once in the log, with the same locator.
    #[test]
    fn malformed_bit_cell_is_an_ordinary_cell_logged_with_context() {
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

        let (facts, logs) = crate::label_import::test_log_capture::capture_warnings(|| {
            parse_protocol_facts(
                &cell,
                CellSemanticTag::BitCell,
                Network::Mainnet,
                &DotbitWitnessBundle::default(),
                None,
                &tx_hash,
                4,
                9,
            )
            .into_item()
        });
        assert_eq!(facts, None, "an unreadable .bit Cell has no facts");
        for expected in [
            "protocol cell indexed as an ordinary cell".to_string(),
            "protocol=\".bit Cell\"".to_string(),
            format!("tx=0x{}", hex::encode(tx_hash)),
            "output_index=4".to_string(),
            "block=9".to_string(),
            "reason=data (3 bytes) names no .bit account".to_string(),
        ] {
            assert!(logs.contains(&expected), "`{expected}` missing in: {logs}");
        }
    }

    #[test]
    fn facts_arena_defaults_to_empty_indexes() {
        let arena = FactsArena::default();
        assert!(arena.blocks.is_empty());
        assert!(arena.txs.is_empty());
        assert!(arena.cells.is_empty());
    }
}
