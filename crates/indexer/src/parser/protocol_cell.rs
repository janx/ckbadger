//! The one read of a cell under an item protocol's type script.
//!
//! Two questions decide what the indexer makes of a cell under the type
//! script of a protocol it gives item rows to (Spore, Cluster, m-NFT issuer /
//! class / token, did:ckb, `.bit Cell`, `.bit` AccountCell, `.cell` name):
//!
//! 1. **Is it this protocol's cell?** The classification by the type
//!    script's pair (`registry.rs`, the semantic tag; for did:ckb also the
//!    width of its type args, `DidCkbParser::is_item_id`, which a spend sees
//!    too).
//! 2. **Can it be read as the protocol's item, and which?** ONE read per
//!    protocol, here, from the cell's own bytes (its type args, its data, and
//!    for a `.cell` name the witness at its own output index): the bulk
//!    sync's facts builder, the live path (creation, spend, precompute), the
//!    activity builder (through the cell views it is handed) and the API all
//!    take this verdict and never parse the protocol's data again.
//!
//! A cell the read cannot read is an ORDINARY cell: indexed as any cell is
//! (payload, live / consumed markers, its activity), with no item,
//! collection, identity, daily or type-index row. What goes by the type
//! script's pair alone still names its protocol: the transaction's semantic
//! tags (`tx_index`) and the recognised type codes that ran
//! (`recognized_type_codes` on the activity), which say that the
//! transaction ran the protocol's script, not that the cell is an item. Each
//! sync path names it once in its log
//! ([`log_protocol_cell_read`], the same line from both) and records its out
//! point with the unindexed-protocol marker
//! (`keys::object_outpoint_kind::UNINDEXED_PROTOCOL_OUTPUT`), so that a later
//! spend can tell "never an item" from a row the index lost. A spend never
//! removes the marker (it stays with the out point, as the cell's payload
//! does); only the rollback of the block that created the cell deletes it.
//! It is never an
//! error: a type script validates its cells, but our parser accepting
//! everything the script accepts is a claim, and whoever finds one cell the
//! script admits and the read refuses could otherwise stop every instance.
//! An item the read DOES read whose row is missing at its spend is the store
//! contradicting itself, and stays an error.
//!
//! The reads take classified cells: each assumes the caller's classification
//! put the cell under its protocol, and reads only the args, the data and
//! (for `.cell`) the own-index witness.

use crate::parser::registry::Network;
use serde::Serialize;
use tracing::{debug, warn};

use super::bit_cell::BitCellParser;
use super::cell::ParsedCell;
use super::did_ckb::DidCkbParser;
use super::dotbit::{DotbitParser, DotbitWitnessBundle};
use super::dotcell::{
    DotCellNameData, DotCellNameError, DotCellParser, DotCellRecord, DotCellRecordsError,
};
use super::mnft::MnftParser;
use super::registry::{ProtocolScript, PROTOCOL_REGISTRY};
use super::spore::SporeParser;
use crate::sync::CellSemanticTag;

/// The protocol names the log line and [`UnreadableProtocolCell`] use.
pub const SPORE: &str = "Spore";
pub const CLUSTER: &str = "Cluster";
pub const MNFT_ISSUER: &str = "m-NFT issuer";
pub const MNFT_CLASS: &str = "m-NFT class";
pub const MNFT_TOKEN: &str = "m-NFT token";
pub const DID_CKB: &str = "did:ckb";
pub const BIT_CELL: &str = ".bit Cell";
pub const DOTBIT_ACCOUNT: &str = ".bit AccountCell";
pub const DOTCELL_NAME: &str = ".cell name";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SporeProtocolFacts {
    pub spore_id: [u8; 32],
    pub content_type: String,
    pub content: Vec<u8>,
    pub cluster_id: Option<[u8; 32]>,
}

/// did:ckb identity cell facts. The item id is the full type-script args,
/// which is NOT fixed-width on chain (live testnet holds both 32-byte and
/// 20-byte ids), so it cannot share `SporeProtocolFacts`' fixed 32-byte id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DidCkbProtocolFacts {
    pub did_id: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClusterProtocolFacts {
    pub cluster_id: [u8; 32],
    pub name: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MnftIssuerProtocolFacts {
    pub issuer_id: [u8; 20],
    pub name: Option<String>,
    pub info: Option<Vec<u8>>,
    pub class_count: u32,
    pub set_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MnftClassProtocolFacts {
    pub class_id: Vec<u8>,
    pub issuer_id: [u8; 20],
    pub name: Option<String>,
    pub description: Option<String>,
    pub renderer: Option<String>,
    pub total: u32,
    pub issued: u32,
    pub configure: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MnftTokenProtocolFacts {
    pub token_id: Vec<u8>,
    pub class_id: Vec<u8>,
    pub token_index: u32,
    pub characteristic: Vec<u8>,
    pub configure: u8,
    pub state: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DotbitProtocolFacts {
    pub account_id: [u8; 20],
    pub account: Option<String>,
    pub next_account_id: Option<[u8; 20]>,
    pub expired_at: Option<u64>,
    pub registered_at: Option<u64>,
    pub status: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BitCellProtocolFacts {
    pub identity_id: [u8; 32],
    pub account_id: [u8; 20],
    pub account: String,
    pub expired_at: u64,
}

/// A `.cell` name cell: the decoded header/label plus the records payload from
/// the `WitnessArgs.output_type` at this output's own index, whose blake2b is
/// `data[1..33]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DotCellProtocolFacts {
    pub name: DotCellNameData,
    pub namespace_args: [u8; 20],
    pub records: Vec<DotCellRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum CellProtocolFacts {
    Spore(SporeProtocolFacts),
    DidCkb(DidCkbProtocolFacts),
    Cluster(ClusterProtocolFacts),
    MnftIssuer(MnftIssuerProtocolFacts),
    MnftClass(MnftClassProtocolFacts),
    MnftToken(MnftTokenProtocolFacts),
    Dotbit(DotbitProtocolFacts),
    BitCell(BitCellProtocolFacts),
    /// Boxed: a name's data is the largest of the facts (its owner and manager
    /// up to 32 bytes each under data layout 4), and the enum is held inline
    /// in every cell's facts of the bulk sync, so an unboxed name would widen
    /// every cell's for the few that are names (lane "protocol drift", V).
    DotCell(Box<DotCellProtocolFacts>),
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

    /// The id the item's rows are keyed by (a `.cell` name's is its 20-byte
    /// label hash); `None` for xUDT extension facts, which are no item.
    pub fn item_id(&self) -> Option<&[u8]> {
        match self {
            Self::Spore(spore) => Some(&spore.spore_id),
            Self::DidCkb(did) => Some(&did.did_id),
            Self::Cluster(cluster) => Some(&cluster.cluster_id),
            Self::MnftIssuer(issuer) => Some(&issuer.issuer_id),
            Self::MnftClass(class) => Some(&class.class_id),
            Self::MnftToken(token) => Some(&token.token_id),
            Self::Dotbit(account) => Some(&account.account_id),
            Self::BitCell(bit_cell) => Some(&bit_cell.identity_id),
            Self::DotCell(dotcell) => Some(&dotcell.name.id),
            Self::XudtExtensions(_) => None,
        }
    }
}

/// Why a protocol's read refused a cell: one variant per reason the nine
/// reads give, each with its stable code (`code`, written to disk in the
/// unreadable-protocol marker: `ckbadger_store::unread::reason_code`) and the
/// number a reader needs where there is one (`detail`). Its `Display` is the
/// read's reason, word for word (the log line,
/// [`log_unreadable_protocol_cell`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnreadableReason {
    SporeIdWidth {
        len: usize,
    },
    SporeData {
        len: usize,
    },
    SporeClusterIdWidth {
        len: usize,
    },
    ClusterIdWidth {
        len: usize,
    },
    ClusterData {
        len: usize,
    },
    MnftIssuerTypeScriptHashWidth {
        len: usize,
    },
    MnftIssuerData {
        len: usize,
    },
    MnftClassIdWidth {
        len: usize,
    },
    MnftClassData {
        len: usize,
    },
    MnftTokenIdWidth {
        len: usize,
    },
    MnftTokenData {
        len: usize,
    },
    /// The m-NFT tag's pair resolves to no m-NFT deployment.
    MnftNotADeployment {
        script: Option<ProtocolScript>,
    },
    DidCkbIdWidth {
        len: usize,
    },
    BitCellData {
        len: usize,
    },
    BitCellIdArgs {
        len: usize,
    },
    /// The DAS root AccountCell: protocol infrastructure, never an item.
    DasRootAccountCell,
    DotbitAccountData {
        len: usize,
    },
    DotbitAccountIdWidth {
        len: usize,
    },
    DotCellNamespaceWidth {
        len: usize,
    },
    DotCellForeignNamespace {
        args: [u8; 20],
        namespace: [u8; 20],
    },
    /// The name data's own reason (too short, a layout the read does not
    /// know, a label that is not UTF-8).
    DotCellName(DotCellNameError),
    DotCellNoOwnWitness,
    /// The records' own reason (a payload that does not hash to the cell's
    /// records hash, or a witness or payload that does not decode).
    DotCellRecords(DotCellRecordsError),
}

impl UnreadableReason {
    /// The protocol whose read gives this reason: one of this module's
    /// protocol names ([`SPORE`], …).
    pub fn protocol(&self) -> &'static str {
        use UnreadableReason::*;
        match self {
            SporeIdWidth { .. } | SporeData { .. } | SporeClusterIdWidth { .. } => SPORE,
            ClusterIdWidth { .. } | ClusterData { .. } => CLUSTER,
            MnftIssuerTypeScriptHashWidth { .. } | MnftIssuerData { .. } => MNFT_ISSUER,
            MnftClassIdWidth { .. } | MnftClassData { .. } => MNFT_CLASS,
            MnftTokenIdWidth { .. } | MnftTokenData { .. } | MnftNotADeployment { .. } => {
                MNFT_TOKEN
            }
            DidCkbIdWidth { .. } => DID_CKB,
            BitCellData { .. } | BitCellIdArgs { .. } => BIT_CELL,
            DasRootAccountCell | DotbitAccountData { .. } | DotbitAccountIdWidth { .. } => {
                DOTBIT_ACCOUNT
            }
            DotCellNamespaceWidth { .. }
            | DotCellForeignNamespace { .. }
            | DotCellName(_)
            | DotCellNoOwnWitness
            | DotCellRecords(_) => DOTCELL_NAME,
        }
    }

    /// The reason's stable code (`ckbadger_store::unread::reason_code`).
    pub fn code(&self) -> u8 {
        use ckbadger_store::unread::reason_code as code;
        use UnreadableReason::*;
        match self {
            SporeIdWidth { .. } => code::SPORE_ID_WIDTH,
            SporeData { .. } => code::SPORE_DATA,
            SporeClusterIdWidth { .. } => code::SPORE_CLUSTER_ID_WIDTH,
            ClusterIdWidth { .. } => code::CLUSTER_ID_WIDTH,
            ClusterData { .. } => code::CLUSTER_DATA,
            MnftIssuerTypeScriptHashWidth { .. } => code::MNFT_ISSUER_TYPE_SCRIPT_HASH_WIDTH,
            MnftIssuerData { .. } => code::MNFT_ISSUER_DATA,
            MnftClassIdWidth { .. } => code::MNFT_CLASS_ID_WIDTH,
            MnftClassData { .. } => code::MNFT_CLASS_DATA,
            MnftTokenIdWidth { .. } => code::MNFT_TOKEN_ID_WIDTH,
            MnftTokenData { .. } => code::MNFT_TOKEN_DATA,
            MnftNotADeployment { .. } => code::MNFT_NOT_A_DEPLOYMENT,
            DidCkbIdWidth { .. } => code::DID_CKB_ID_WIDTH,
            BitCellData { .. } => code::BIT_CELL_DATA,
            BitCellIdArgs { .. } => code::BIT_CELL_ID_ARGS,
            DasRootAccountCell => code::DAS_ROOT_ACCOUNT_CELL,
            DotbitAccountData { .. } => code::DOTBIT_ACCOUNT_DATA,
            DotbitAccountIdWidth { .. } => code::DOTBIT_ACCOUNT_ID_WIDTH,
            DotCellNamespaceWidth { .. } => code::DOTCELL_NAMESPACE_WIDTH,
            DotCellForeignNamespace { .. } => code::DOTCELL_FOREIGN_NAMESPACE,
            DotCellName(DotCellNameError::TooShort { .. }) => code::DOTCELL_DATA_TOO_SHORT,
            DotCellName(DotCellNameError::UnsupportedLayout { .. }) => {
                code::DOTCELL_UNSUPPORTED_LAYOUT
            }
            DotCellName(DotCellNameError::LabelNotUtf8(_)) => code::DOTCELL_LABEL_NOT_UTF8,
            DotCellNoOwnWitness => code::DOTCELL_NO_OWN_WITNESS,
            DotCellRecords(DotCellRecordsError::Mismatch { .. }) => code::DOTCELL_RECORDS_MISMATCH,
            DotCellRecords(DotCellRecordsError::Unreadable { .. }) => {
                code::DOTCELL_RECORDS_UNREADABLE
            }
        }
    }

    /// The number the reason names (a width in bytes; a `.cell` name's
    /// first byte, as the chain has it; the length of a label's valid UTF-8
    /// prefix), 0 for a reason that names none.
    pub fn detail(&self) -> u64 {
        use UnreadableReason::*;
        // A width is a `usize` of a byte string the chain carried: it fits
        // a u64 on every platform the indexer builds for (64-bit).
        let width = |len: &usize| *len as u64;
        match self {
            SporeIdWidth { len }
            | SporeData { len }
            | SporeClusterIdWidth { len }
            | ClusterIdWidth { len }
            | ClusterData { len }
            | MnftIssuerTypeScriptHashWidth { len }
            | MnftIssuerData { len }
            | MnftClassIdWidth { len }
            | MnftClassData { len }
            | MnftTokenIdWidth { len }
            | MnftTokenData { len }
            | DidCkbIdWidth { len }
            | BitCellData { len }
            | BitCellIdArgs { len }
            | DotbitAccountData { len }
            | DotbitAccountIdWidth { len }
            | DotCellNamespaceWidth { len }
            | DotCellName(DotCellNameError::TooShort { len, .. }) => width(len),
            DotCellName(DotCellNameError::UnsupportedLayout { first_byte }) => {
                u64::from(*first_byte)
            }
            DotCellName(DotCellNameError::LabelNotUtf8(error)) => width(&error.valid_up_to()),
            MnftNotADeployment { .. }
            | DasRootAccountCell
            | DotCellForeignNamespace { .. }
            | DotCellNoOwnWitness
            | DotCellRecords(_) => 0,
        }
    }
}

impl std::fmt::Display for UnreadableReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use UnreadableReason::*;
        match self {
            SporeIdWidth { len } => write!(f, "type args are {len} bytes, a Spore id is 32"),
            SporeData { len } => write!(f, "data ({len} bytes) is not a SporeData table"),
            SporeClusterIdWidth { len } => {
                write!(f, "cluster id is {len} bytes, a Cluster id is 32")
            }
            ClusterIdWidth { len } => write!(f, "type args are {len} bytes, a Cluster id is 32"),
            ClusterData { len } => write!(f, "data ({len} bytes) is not a ClusterData table"),
            MnftIssuerTypeScriptHashWidth { len } => write!(f, "type script hash is {len} bytes"),
            MnftIssuerData { len } => write!(f, "data ({len} bytes) is not m-NFT issuer data"),
            MnftClassIdWidth { len } => {
                write!(f, "type args are {len} bytes, an m-NFT class id is 24")
            }
            MnftClassData { len } => write!(f, "data ({len} bytes) is not m-NFT class data"),
            MnftTokenIdWidth { len } => write!(
                f,
                "type args are {len} bytes, an m-NFT token id is at least 28"
            ),
            MnftTokenData { len } => write!(f, "data ({len} bytes) is not m-NFT token data"),
            MnftNotADeployment { script } => write!(
                f,
                "the m-NFT tag's type script is {script:?}, not an m-NFT deployment"
            ),
            DidCkbIdWidth { len } => write!(
                f,
                "type args are {len} bytes, a did:ckb item id is {} to {}",
                DidCkbParser::ITEM_ID_BYTES.start(),
                DidCkbParser::ITEM_ID_BYTES.end()
            ),
            BitCellData { len } => write!(f, "data ({len} bytes) names no .bit account"),
            BitCellIdArgs { len } => write!(
                f,
                "type args ({len} bytes) are neither empty nor a non-zero 32-byte id"
            ),
            DasRootAccountCell => write!(f, "DAS root AccountCell, not an account"),
            DotbitAccountData { len } => write!(
                f,
                "unparseable DotBit AccountCell: its data ({len} bytes) names no account"
            ),
            DotbitAccountIdWidth { len } => write!(f, "account id is {len} bytes, expected 20"),
            DotCellNamespaceWidth { len } => {
                write!(f, "type args are {len} bytes, a .cell namespace is 20")
            }
            DotCellForeignNamespace { args, namespace } => write!(
                f,
                "type args 0x{} are not this network's .cell namespace 0x{}",
                hex::encode(args),
                hex::encode(namespace)
            ),
            DotCellName(error) => write!(f, "{error}"),
            DotCellNoOwnWitness => write!(f, "no witness at its output index"),
            DotCellRecords(error) => write!(f, "records: {error}"),
        }
    }
}

/// The standard of an item, beside its id: two standards' items of one id
/// are two items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ItemStandard {
    Spore,
    Cluster,
    MnftIssuer,
    MnftClass,
    MnftToken,
    DidCkb,
    BitCell,
    DotbitAccount,
    DotCellName,
}

/// One item: its standard and its id.
pub type ItemKey<'a> = (ItemStandard, &'a [u8]);

impl CellProtocolFacts {
    /// The item these facts read the cell as; `None` for xUDT extension
    /// facts, which are no item.
    pub fn item_key(&self) -> Option<ItemKey<'_>> {
        let standard = match self {
            Self::Spore(_) => ItemStandard::Spore,
            Self::DidCkb(_) => ItemStandard::DidCkb,
            Self::Cluster(_) => ItemStandard::Cluster,
            Self::MnftIssuer(_) => ItemStandard::MnftIssuer,
            Self::MnftClass(_) => ItemStandard::MnftClass,
            Self::MnftToken(_) => ItemStandard::MnftToken,
            Self::Dotbit(_) => ItemStandard::DotbitAccount,
            Self::BitCell(_) => ItemStandard::BitCell,
            Self::DotCell(_) => ItemStandard::DotCellName,
            Self::XudtExtensions(_) => return None,
        };
        Some((standard, self.item_id()?))
    }
}

/// THE freeze rule (store layout 15, lane "protocol drift", T): whether a
/// transaction that consumes the cell of the indexed item `consumed` (under
/// the type script `consumed_type_script`) leaves that item FROZEN rather
/// than consumed.
///
/// `unread_type_scripts` are the type scripts of the transaction's outputs
/// that are under an item protocol's type script and that the read refused
/// (protocol infrastructure excluded); `readable_outputs` are the items its
/// readable outputs are. The item is frozen when its type script is among
/// the first and no readable output is the same item: the chain did not say
/// the item is gone, and the index cannot read what the transaction made of
/// it. For a protocol whose id is in the type args (Spore, Cluster, m-NFT, a
/// `.bit Cell` with args) the same type script IS the same item, so the test
/// is exact; for one whose id is in the data (`.cell`, the `.bit`
/// AccountCell, the legacy `.bit Cell`) it says only that the transaction has
/// an unreadable cell of the protocol, and every consumed item of it without
/// a readable successor is frozen: an honest "unknown", never a false
/// "gone". did:ckb never freezes: its read looks at the type args alone, so a
/// did:ckb-typed cell it refuses is under other args than any item's.
///
/// Both sync paths and the `.cell` classifier decide by this one function
/// over the same facts (the bulk sync's interned script ids, the live path's
/// script hashes): nothing else says "frozen".
pub fn freezes<'a, S: PartialEq>(
    unread_type_scripts: &[S],
    consumed_type_script: &S,
    consumed: ItemKey<'_>,
    mut readable_outputs: impl Iterator<Item = ItemKey<'a>>,
) -> bool {
    unread_type_scripts.contains(consumed_type_script)
        && !readable_outputs.any(|output| output == consumed)
}

/// THE way-back rule (store layout 15, lane "protocol drift", T, step 5):
/// whether a transaction that creates a readable cell of a FROZEN item
/// `output` (its row carries the unread mark), under `output_type_script`,
/// reads it back with its consumed side: whether it consumes a cell under
/// the same type script that the read refused (`unread_input_type_scripts`,
/// the type scripts of its consumed cells that carry the
/// unreadable-protocol marker; protocol infrastructure is not one), and
/// consumes no readable cell of the same item (`consumed_readable_items`:
/// the items its consumed cells are read as, those it freezes aside). A
/// consumed readable cell of the item is the transaction's consumed side
/// of it already; the frozen state is no second one. (That shape needs two
/// live cells of one item, one frozen and one read, which only the
/// protocol's contract forbids.)
///
/// Every re-read is a late consume of the frozen state at the row (the
/// item's row, its counts, owner indexes and dailies, its mark cleared, its
/// collection's unread count back), then the ordinary insert. When this rule
/// holds, the frozen state is also the transaction's consumed side wherever
/// a consume shows (its activity, the collection feeds, the item's action):
/// what the same two cells would have made had the unreadable one been
/// readable and unchanged from the frozen state. When it does not (the
/// transaction consumes no unreadable cell of the item's type script), the
/// activity records what the transaction's own cells show.
///
/// For a protocol whose id is in the type args the same type script is the
/// same item; for one whose id is in the data (`.cell`, the `.bit`
/// AccountCell, the legacy `.bit Cell`) it says only that the transaction
/// consumed an unreadable cell of the protocol, as [`freezes`] does. Both
/// sync paths decide by this one function, each over the facts its consume
/// pass read (the bulk sync's resolved inputs, the live path's consumed
/// items of the transaction), never over the item's row after the
/// transaction's consumes.
pub fn reads_back_with_consumed_side<'a, S: PartialEq>(
    unread_input_type_scripts: &[S],
    output_type_script: &S,
    output: ItemKey<'_>,
    mut consumed_readable_items: impl Iterator<Item = ItemKey<'a>>,
) -> bool {
    unread_input_type_scripts.contains(output_type_script)
        && !consumed_readable_items.any(|consumed| consumed == output)
}

/// A cell under an item protocol's type script that the protocol's read
/// cannot read: the protocol and why. The cell is an ordinary cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnreadableProtocolCell {
    /// One of this module's protocol names ([`SPORE`], …): the reason's
    /// protocol.
    pub protocol: &'static str,
    pub reason: UnreadableReason,
    /// The protocol's own infrastructure that is never an item (the DAS root
    /// AccountCell, re-created by every registration in its slot): logged at
    /// debug, not warn, and recorded by its own kind, never by an
    /// unreadable-protocol marker.
    pub infrastructure: bool,
}

impl UnreadableProtocolCell {
    /// What both sync paths record for the cell's out point: the
    /// unreadable-protocol marker (protocol ‖ reason ‖ detail), or `None`
    /// for protocol infrastructure, which has its own kind.
    pub fn marker(&self) -> anyhow::Result<Option<ckbadger_store::UnreadableProtocolMarker>> {
        if self.infrastructure {
            return Ok(None);
        }
        ckbadger_store::UnreadableProtocolMarker::new(
            protocol_code(self.protocol)?,
            self.reason.code(),
            self.reason.detail(),
        )
        .map(Some)
    }
}

/// A protocol name's stable code (`ckbadger_store::unread::protocol_code`).
pub fn protocol_code(protocol: &str) -> anyhow::Result<u8> {
    use ckbadger_store::unread::protocol_code as code;
    Ok(match protocol {
        SPORE => code::SPORE,
        CLUSTER => code::CLUSTER,
        MNFT_ISSUER => code::MNFT_ISSUER,
        MNFT_CLASS => code::MNFT_CLASS,
        MNFT_TOKEN => code::MNFT_TOKEN,
        DID_CKB => code::DID_CKB,
        BIT_CELL => code::BIT_CELL,
        DOTBIT_ACCOUNT => code::DOTBIT_ACCOUNT,
        DOTCELL_NAME => code::DOTCELL_NAME,
        other => anyhow::bail!("{other:?} is no item protocol's name"),
    })
}

fn unreadable(reason: UnreadableReason) -> UnreadableProtocolCell {
    UnreadableProtocolCell {
        protocol: reason.protocol(),
        infrastructure: reason == UnreadableReason::DasRootAccountCell,
        reason,
    }
}

/// What the read makes of one cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolCellRead {
    /// Not a cell of a protocol that gets item rows (plain, Nervos DAO, UDT,
    /// a did:ckb-typed cell whose type args are no id).
    NoItemProtocol,
    /// The protocol's item.
    Item(CellProtocolFacts),
    /// Under the protocol's type script but not readable: an ordinary cell.
    Unreadable(UnreadableProtocolCell),
}

impl ProtocolCellRead {
    /// The item's facts, or `None` (no item protocol, or unreadable).
    pub fn into_item(self) -> Option<CellProtocolFacts> {
        match self {
            Self::Item(facts) => Some(facts),
            Self::NoItemProtocol | Self::Unreadable(_) => None,
        }
    }
}

/// The bytes of a typed cell the read looks at.
#[derive(Debug, Clone, Copy)]
pub struct ProtocolCellBytes<'a> {
    pub type_code_hash: &'a [u8],
    pub type_hash_type: i16,
    pub type_args: &'a [u8],
    pub type_script_hash: &'a [u8],
    pub data: &'a [u8],
}

impl<'a> ProtocolCellBytes<'a> {
    /// A parsed cell's bytes; `None` for a cell without a type script.
    pub fn of_parsed(cell: &'a ParsedCell) -> Option<Self> {
        Some(Self {
            type_code_hash: cell.type_code_hash.as_deref()?,
            type_hash_type: cell.type_hash_type?,
            type_args: cell.type_args.as_deref().unwrap_or_default(),
            type_script_hash: cell.type_script_hash.as_deref().unwrap_or_default(),
            data: &cell.data,
        })
    }
}

/// The canonical name of the network an indexer of `network` serves, for
/// the log line.
fn network_name(network: Network) -> &'static str {
    match network {
        Network::Mainnet => ckbadger_common::NETWORK_MAINNET,
        Network::Testnet => ckbadger_common::NETWORK_TESTNET,
    }
}

/// Read one cell already classified as `tag` (its semantic tag).
///
/// `network` is the network the indexer serves (`Config::network`, the
/// configured `network`; the bulk sync is handed the same fact): it names the
/// `.cell` namespace a name must be under. `witness_bundle` is the
/// transaction's `.bit` (DAS) witness parse, read for AccountCell names only;
/// `own_witness` is the raw `WitnessArgs` at the cell's own output index
/// (`None`: the transaction has no witness there), read for `.cell` name
/// records only.
pub(crate) fn read_protocol_cell(
    cell: ProtocolCellBytes<'_>,
    tag: CellSemanticTag,
    network: Network,
    witness_bundle: &DotbitWitnessBundle,
    own_witness: Option<&[u8]>,
) -> ProtocolCellRead {
    let args = cell.type_args;
    let data = cell.data;
    let read = match tag {
        CellSemanticTag::Plain
        | CellSemanticTag::Dao
        | CellSemanticTag::Sudt
        | CellSemanticTag::Xudt
        | CellSemanticTag::XudtCompatible => return ProtocolCellRead::NoItemProtocol,
        CellSemanticTag::Spore => read_spore(args, data).map(CellProtocolFacts::Spore),
        CellSemanticTag::Cluster => read_cluster(args, data).map(CellProtocolFacts::Cluster),
        CellSemanticTag::DidCkb => read_did_ckb(args).map(CellProtocolFacts::DidCkb),
        CellSemanticTag::BitCell => read_bit_cell(args, data).map(CellProtocolFacts::BitCell),
        CellSemanticTag::Dotbit => {
            read_dotbit_account(data, witness_bundle).map(CellProtocolFacts::Dotbit)
        }
        CellSemanticTag::DotCell => read_dotcell(
            crate::parser::dotcell::dotcell_namespace(network),
            args,
            data,
            own_witness,
        )
        .map(|facts| CellProtocolFacts::DotCell(Box::new(facts))),
        // One tag for three type scripts: the pair names which one.
        CellSemanticTag::Mnft => {
            match PROTOCOL_REGISTRY.protocol_on(network, cell.type_code_hash, cell.type_hash_type) {
                Some(ProtocolScript::MnftIssuer) => {
                    read_mnft_issuer(cell.type_script_hash, data).map(CellProtocolFacts::MnftIssuer)
                }
                Some(ProtocolScript::MnftClass) => {
                    read_mnft_class(args, data).map(CellProtocolFacts::MnftClass)
                }
                Some(ProtocolScript::MnftToken) => {
                    read_mnft_token(args, data).map(CellProtocolFacts::MnftToken)
                }
                other => Err(unreadable(UnreadableReason::MnftNotADeployment {
                    script: other,
                })),
            }
        }
    };
    match read {
        Ok(facts) => ProtocolCellRead::Item(facts),
        Err(cell) => ProtocolCellRead::Unreadable(cell),
    }
}

/// The read for a caller outside the sync paths (the API's display and its
/// tx-pool mirror): classify the cell by the one classification
/// (`classify_type_script_semantic_tag`), then read it. `own_witness` is the
/// raw `WitnessArgs` at the cell's own output index in its creating
/// transaction. No DAS witness is read, so a `.bit` account's name is unknown
/// here; whether the cell is an account, and which, is decided by its data
/// alone, as on both sync paths.
pub fn read_classified_cell(
    cell: ProtocolCellBytes<'_>,
    network: Network,
    own_witness: Option<&[u8]>,
) -> ProtocolCellRead {
    let tag = crate::sync::classify_type_script_semantic_tag(
        network,
        Some(cell.type_code_hash),
        Some(cell.type_hash_type),
        Some(cell.type_args),
    );
    read_protocol_cell(
        cell,
        tag,
        network,
        &DotbitWitnessBundle::default(),
        own_witness,
    )
}

/// A Spore: a 32-byte id in the type args, a `SporeData` table, and a cluster
/// id that, when present, is a 32-byte Cluster id.
pub fn read_spore(
    type_args: &[u8],
    data: &[u8],
) -> Result<SporeProtocolFacts, UnreadableProtocolCell> {
    let spore_id: [u8; 32] = type_args.try_into().map_err(|_| {
        unreadable(UnreadableReason::SporeIdWidth {
            len: type_args.len(),
        })
    })?;
    let spore = SporeParser::parse_spore_data(data)
        .ok_or_else(|| unreadable(UnreadableReason::SporeData { len: data.len() }))?;
    let cluster_id = spore
        .cluster_id
        .map(|id| {
            <[u8; 32]>::try_from(id.as_slice())
                .map_err(|_| unreadable(UnreadableReason::SporeClusterIdWidth { len: id.len() }))
        })
        .transpose()?;
    Ok(SporeProtocolFacts {
        spore_id,
        content_type: spore.content_type,
        content: spore.content,
        cluster_id,
    })
}

/// A Cluster: a 32-byte id in the type args and a `ClusterData` table.
pub fn read_cluster(
    type_args: &[u8],
    data: &[u8],
) -> Result<ClusterProtocolFacts, UnreadableProtocolCell> {
    let cluster_id: [u8; 32] = type_args.try_into().map_err(|_| {
        unreadable(UnreadableReason::ClusterIdWidth {
            len: type_args.len(),
        })
    })?;
    let cluster = SporeParser::parse_cluster_data(data)
        .ok_or_else(|| unreadable(UnreadableReason::ClusterData { len: data.len() }))?;
    Ok(ClusterProtocolFacts {
        cluster_id,
        name: cluster.name,
        description: cluster.description,
    })
}

/// An m-NFT issuer: its id is the first 20 bytes of its type script hash.
pub fn read_mnft_issuer(
    type_script_hash: &[u8],
    data: &[u8],
) -> Result<MnftIssuerProtocolFacts, UnreadableProtocolCell> {
    let issuer_id: [u8; 20] = type_script_hash
        .get(..20)
        .and_then(|prefix| prefix.try_into().ok())
        .ok_or_else(|| {
            unreadable(UnreadableReason::MnftIssuerTypeScriptHashWidth {
                len: type_script_hash.len(),
            })
        })?;
    let issuer = MnftParser::parse_issuer_data(data)
        .ok_or_else(|| unreadable(UnreadableReason::MnftIssuerData { len: data.len() }))?;
    Ok(MnftIssuerProtocolFacts {
        issuer_id,
        name: issuer.name,
        info: issuer.info,
        class_count: issuer.class_count,
        set_count: issuer.set_count,
    })
}

/// An m-NFT class: `issuer_id(20) ‖ class_index(4)` in the type args (extra
/// bytes are not part of the class id).
pub fn read_mnft_class(
    type_args: &[u8],
    data: &[u8],
) -> Result<MnftClassProtocolFacts, UnreadableProtocolCell> {
    let (Some(class_id), Some(issuer_id)) = (
        type_args.get(..24),
        type_args
            .get(..20)
            .and_then(|prefix| <[u8; 20]>::try_from(prefix).ok()),
    ) else {
        return Err(unreadable(UnreadableReason::MnftClassIdWidth {
            len: type_args.len(),
        }));
    };
    let class = MnftParser::parse_class_data(data)
        .ok_or_else(|| unreadable(UnreadableReason::MnftClassData { len: data.len() }))?;
    Ok(MnftClassProtocolFacts {
        class_id: class_id.to_vec(),
        issuer_id,
        name: class.name,
        description: class.description,
        renderer: class.renderer,
        total: class.total,
        issued: class.issued,
        configure: class.configure,
    })
}

/// An m-NFT token: `class_id(24) ‖ token_index(4, big-endian)` in the type
/// args (the official contract's `parse_type_args_id`); the token id is the
/// whole args.
pub fn read_mnft_token(
    type_args: &[u8],
    data: &[u8],
) -> Result<MnftTokenProtocolFacts, UnreadableProtocolCell> {
    let (Some(class_id), Some(token_index)) = (
        type_args.get(..24),
        type_args
            .get(24..28)
            .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
            .map(u32::from_be_bytes),
    ) else {
        return Err(unreadable(UnreadableReason::MnftTokenIdWidth {
            len: type_args.len(),
        }));
    };
    let token = MnftParser::parse_token_data(data)
        .ok_or_else(|| unreadable(UnreadableReason::MnftTokenData { len: data.len() }))?;
    Ok(MnftTokenProtocolFacts {
        token_id: type_args.to_vec(),
        class_id: class_id.to_vec(),
        token_index,
        characteristic: token.characteristic,
        configure: token.configure,
        state: token.state,
    })
}

/// A did:ckb identity: its item id is the type args verbatim, an id of the
/// widths `DidCkbParser::is_item_id` admits (the one decision, which the
/// classification already asked: a did:ckb-typed cell whose args are no id
/// is tagged no protocol and never reaches this read). The data (a DID
/// document) is not read.
pub fn read_did_ckb(type_args: &[u8]) -> Result<DidCkbProtocolFacts, UnreadableProtocolCell> {
    if !DidCkbParser::is_item_id(type_args) {
        return Err(unreadable(UnreadableReason::DidCkbIdWidth {
            len: type_args.len(),
        }));
    }
    Ok(DidCkbProtocolFacts {
        did_id: type_args.to_vec(),
    })
}

/// A `.bit Cell`: data naming a `.bit` account in either layout, and type
/// args that are empty (the legacy layout: the id is the account hash) or a
/// non-zero 32-byte id.
pub fn read_bit_cell(
    type_args: &[u8],
    data: &[u8],
) -> Result<BitCellProtocolFacts, UnreadableProtocolCell> {
    let parsed = BitCellParser::parse_data(data)
        .ok_or_else(|| unreadable(UnreadableReason::BitCellData { len: data.len() }))?;
    let identity_id: [u8; 32] = BitCellParser::identity_id(type_args, &parsed.account_hash)
        .and_then(|id| id.try_into().ok())
        .ok_or_else(|| {
            unreadable(UnreadableReason::BitCellIdArgs {
                len: type_args.len(),
            })
        })?;
    let mut account_id = [0u8; 20];
    account_id.copy_from_slice(&parsed.account_hash[..20]);
    Ok(BitCellProtocolFacts {
        identity_id,
        account_id,
        account: parsed.account,
        expired_at: parsed.expired_at,
    })
}

/// A `.bit` AccountCell: data naming a non-zero account id at `data[32..52]`,
/// whatever its type args (re-sync round E, E-add 1:
/// [`DotbitParser::parse_legacy_account_cell_data`]). The entity of the transaction's DAS witnesses that the
/// cell commits to (the one read, `DotbitWitnessBundle::account_cell_data`)
/// only supplies the account's name and its witness-stated fields.
pub(crate) fn read_dotbit_account(
    data: &[u8],
    witness_bundle: &DotbitWitnessBundle,
) -> Result<DotbitProtocolFacts, UnreadableProtocolCell> {
    let Some(account) = DotbitParser::parse_legacy_account_cell_data(data) else {
        return Err(unreadable(
            if DotbitParser::is_das_root_account_cell(data) {
                UnreadableReason::DasRootAccountCell
            } else {
                UnreadableReason::DotbitAccountData { len: data.len() }
            },
        ));
    };
    let width = |id: &[u8]| {
        <[u8; 20]>::try_from(id)
            .map_err(|_| unreadable(UnreadableReason::DotbitAccountIdWidth { len: id.len() }))
    };
    let account_id = width(&account.account_id)?;
    let next_account_id = account.next_account_id.as_deref().map(width).transpose()?;
    let witness = witness_bundle.account_cell_data(&account.account_id, data);
    Ok(DotbitProtocolFacts {
        account_id,
        account: witness.as_ref().map(|data| data.name.clone()),
        next_account_id,
        expired_at: account.expired_at,
        registered_at: witness.as_ref().and_then(|data| data.registered_at),
        status: witness.as_ref().and_then(|data| data.status),
    })
}

/// The part of a `.cell` name read that the cell's own bytes decide: its
/// namespace (the type args, which must be `namespace`, the network's:
/// `dotcell::dotcell_namespace`) and its name data (spec §1.2). Under any
/// other args the cell is no name: an ordinary cell. [`read_dotcell`] adds
/// the records.
pub fn read_dotcell_name(
    namespace: &[u8; 20],
    type_args: &[u8],
    data: &[u8],
) -> Result<(DotCellNameData, [u8; 20]), UnreadableProtocolCell> {
    let namespace_args: [u8; 20] = type_args.try_into().map_err(|_| {
        unreadable(UnreadableReason::DotCellNamespaceWidth {
            len: type_args.len(),
        })
    })?;
    // The namespace is a fact of the network (re-sync round C, rule 4): a
    // Cells Account cell under any other args is no name, an ordinary cell.
    if namespace_args != *namespace {
        return Err(unreadable(UnreadableReason::DotCellForeignNamespace {
            args: namespace_args,
            namespace: *namespace,
        }));
    }
    let name = DotCellParser::parse_name_data(data)
        .map_err(|error| unreadable(UnreadableReason::DotCellName(error)))?;
    Ok((name, namespace_args))
}

/// A `.cell` name: [`read_dotcell_name`] plus the records payload of the
/// witness at the cell's own output index, whose blake2b the data carries
/// (spec §1.3).
pub fn read_dotcell(
    namespace: &[u8; 20],
    type_args: &[u8],
    data: &[u8],
    own_witness: Option<&[u8]>,
) -> Result<DotCellProtocolFacts, UnreadableProtocolCell> {
    let (name, namespace_args) = read_dotcell_name(namespace, type_args, data)?;
    let witness = own_witness.ok_or_else(|| unreadable(UnreadableReason::DotCellNoOwnWitness))?;
    let records = DotCellParser::parse_witness_records_bytes(witness, &name.records_hash)
        .map_err(|error| unreadable(UnreadableReason::DotCellRecords(error)))?;
    Ok(DotCellProtocolFacts {
        name,
        namespace_args,
        records,
    })
}

/// What the writing paths log for one read, the same text from both: one
/// warning per cell its protocol's read cannot read (a debug line for
/// protocol infrastructure), and the `.bit` AccountCell whose committed
/// AccountCellData entity the one read does not take (none carried, or one
/// whose name does not read and hash to its id).
/// Readable cells of other protocols log nothing.
pub(crate) fn log_protocol_cell_read(
    network: Network,
    block_number: i64,
    tx_hash: &[u8; 32],
    output_index: usize,
    read: &ProtocolCellRead,
) {
    match read {
        ProtocolCellRead::Unreadable(cell) => {
            log_unreadable_protocol_cell(network, block_number, tx_hash, output_index, cell)
        }
        ProtocolCellRead::Item(CellProtocolFacts::Dotbit(account)) if account.account.is_none() => {
            // No entity of the transaction's DAS witnesses is the one this
            // cell commits to, or the read refuses it (its name does not read
            // and hash to the id: re-sync round E, round 2, F5); the data names the
            // account, so it is a `.bit` identity like any other, indexed
            // under its id, and the writer's merge keeps the name its row
            // holds, if any (re-sync round D, rule 3). The one line both
            // paths log: both call this function (the live
            // `live_protocol_outputs`, the bulk `parse_protocol_facts`).
            warn!(
                network = network_name(network),
                block = block_number,
                tx = %format_args!("0x{}", hex::encode(tx_hash)),
                output_index,
                account_id = %format_args!("0x{}", hex::encode(account.account_id)),
                "DotBit AccountCell whose transaction's DAS witnesses carry no AccountCellData entity it commits to that the read takes (none, or one whose name does not read and hash to its id): indexed under its id, keeping the name its row holds, if any"
            );
        }
        ProtocolCellRead::Item(_) | ProtocolCellRead::NoItemProtocol => {}
    }
}

/// The one line for a protocol cell indexed as an ordinary cell.
pub(crate) fn log_unreadable_protocol_cell(
    network: Network,
    block_number: i64,
    tx_hash: &[u8; 32],
    output_index: usize,
    cell: &UnreadableProtocolCell,
) {
    if cell.infrastructure {
        debug!(
            network = network_name(network),
            block = block_number,
            tx = %format_args!("0x{}", hex::encode(tx_hash)),
            output_index,
            protocol = cell.protocol,
            reason = %cell.reason,
            "protocol infrastructure cell, not an item"
        );
    } else {
        warn!(
            network = network_name(network),
            block = block_number,
            tx = %format_args!("0x{}", hex::encode(tx_hash)),
            output_index,
            protocol = cell.protocol,
            reason = %cell.reason,
            "protocol cell indexed as an ordinary cell: its protocol's read cannot read it"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::label_import::test_log_capture::{capture_logs, capture_warnings};
    use Network;

    #[test]
    fn every_item_protocol_tag_and_no_other_is_read() {
        for &tag in CellSemanticTag::ALL {
            let cell = ProtocolCellBytes {
                type_code_hash: &[0; 32],
                type_hash_type: 1,
                type_args: &[],
                type_script_hash: &[0; 32],
                data: &[],
            };
            let read = read_protocol_cell(
                cell,
                tag,
                Network::Mainnet,
                &DotbitWitnessBundle::default(),
                None,
            );
            assert_eq!(
                read == ProtocolCellRead::NoItemProtocol,
                !tag.is_item_protocol(),
                "{tag:?}: {read:?}"
            );
        }
    }

    /// Lane "protocol drift", T, step 1: one variant per reason, each with
    /// its code (written to disk: never changes meaning), its protocol, the
    /// number it carries and the text the log line always wrote. The marker
    /// both sync paths record is protocol ‖ reason ‖ detail, and none for
    /// the DAS root AccountCell (infrastructure: its own kind).
    #[test]
    fn every_reason_has_its_stable_code_its_protocol_and_its_text() {
        let cases = every_reason();
        assert_eq!(
            cases.len(),
            ckbadger_store::unread::REASON_PROTOCOLS.len(),
            "one case a reason code"
        );
        for (reason, protocol, code, detail, text) in cases {
            let cell = unreadable(reason.clone());
            assert_eq!(
                protocol_code(cell.protocol).unwrap(),
                protocol,
                "{reason:?}"
            );
            assert_eq!(reason.code(), code, "{reason:?}");
            assert_eq!(reason.detail(), detail, "{reason:?}");
            assert_eq!(reason.to_string(), text, "{reason:?}");
            let marker = cell.marker().unwrap();
            if reason == UnreadableReason::DasRootAccountCell {
                assert!(cell.infrastructure);
                assert_eq!(marker, None, "infrastructure has its own kind");
            } else {
                assert!(!cell.infrastructure, "{reason:?}");
                assert_eq!(
                    marker,
                    Some(ckbadger_store::UnreadableProtocolMarker {
                        protocol,
                        reason: code,
                        detail,
                    })
                );
            }
        }
    }

    /// Lane "protocol drift", U, step 1: the words the API, verify, the CLI
    /// and the TUI give a stored reason (`ckbadger_store::unread::
    /// reason_words`, from its code and detail alone) ARE the read's own text
    /// wherever that text needs nothing else; the five reasons whose text
    /// names what the store does not keep are named here with their general
    /// words. The protocol's name from its stored code is the read's name.
    #[test]
    fn the_words_of_a_stored_reason_are_the_reads_own_text() {
        use ckbadger_store::unread::{protocol_name, reason_code as r, reason_words};
        let general: Vec<(u8, &str)> = vec![
            (
                r::MNFT_NOT_A_DEPLOYMENT,
                "the m-NFT tag's type script is not an m-NFT deployment",
            ),
            (
                r::DOTCELL_FOREIGN_NAMESPACE,
                "type args are not this network's .cell namespace",
            ),
            // The header length a too-short name needed is its first byte's
            // layout's (98 or 122, or 1 for no data: lane "protocol drift",
            // V), which the store does not keep.
            (
                r::DOTCELL_DATA_TOO_SHORT,
                "dotcell name data too short: len=10",
            ),
            (
                r::DOTCELL_LABEL_NOT_UTF8,
                "dotcell label is not UTF-8 from index 2",
            ),
            (
                r::DOTCELL_RECORDS_MISMATCH,
                "records: dotcell records hash mismatch",
            ),
            (
                r::DOTCELL_RECORDS_UNREADABLE,
                "records: the witness or its records payload does not decode",
            ),
        ];
        for (reason, protocol, code, detail, text) in every_reason() {
            assert_eq!(
                protocol_name(protocol).unwrap(),
                reason.protocol(),
                "{reason:?}"
            );
            let words = reason_words(code, detail).unwrap();
            match general
                .iter()
                .find(|(general_code, _)| *general_code == code)
            {
                None => assert_eq!(words, text, "{reason:?}: the read's own text"),
                Some((_, general_words)) => {
                    assert_eq!(words, *general_words, "{reason:?}");
                    assert_ne!(
                        words, text,
                        "{reason:?}: its text names what the store does not keep"
                    );
                }
            }
        }
    }

    /// Every reason the reads give, one a code: (reason, protocol code,
    /// reason code, detail, the read's text).
    fn every_reason() -> Vec<(UnreadableReason, u8, u8, u64, String)> {
        use ckbadger_store::unread::{protocol_code as p, reason_code as r};
        let mut not_utf8 = b"ab".to_vec();
        not_utf8.push(0xff);
        let utf8 = std::str::from_utf8(&not_utf8).unwrap_err();
        vec![
            (UnreadableReason::SporeIdWidth { len: 31 }, p::SPORE, r::SPORE_ID_WIDTH, 31, "type args are 31 bytes, a Spore id is 32".into()),
            (UnreadableReason::SporeData { len: 3 }, p::SPORE, r::SPORE_DATA, 3, "data (3 bytes) is not a SporeData table".into()),
            (UnreadableReason::SporeClusterIdWidth { len: 5 }, p::SPORE, r::SPORE_CLUSTER_ID_WIDTH, 5, "cluster id is 5 bytes, a Cluster id is 32".into()),
            (UnreadableReason::ClusterIdWidth { len: 2 }, p::CLUSTER, r::CLUSTER_ID_WIDTH, 2, "type args are 2 bytes, a Cluster id is 32".into()),
            (UnreadableReason::ClusterData { len: 7 }, p::CLUSTER, r::CLUSTER_DATA, 7, "data (7 bytes) is not a ClusterData table".into()),
            (UnreadableReason::MnftIssuerTypeScriptHashWidth { len: 0 }, p::MNFT_ISSUER, r::MNFT_ISSUER_TYPE_SCRIPT_HASH_WIDTH, 0, "type script hash is 0 bytes".into()),
            (UnreadableReason::MnftIssuerData { len: 4 }, p::MNFT_ISSUER, r::MNFT_ISSUER_DATA, 4, "data (4 bytes) is not m-NFT issuer data".into()),
            (UnreadableReason::MnftClassIdWidth { len: 23 }, p::MNFT_CLASS, r::MNFT_CLASS_ID_WIDTH, 23, "type args are 23 bytes, an m-NFT class id is 24".into()),
            (UnreadableReason::MnftClassData { len: 9 }, p::MNFT_CLASS, r::MNFT_CLASS_DATA, 9, "data (9 bytes) is not m-NFT class data".into()),
            (UnreadableReason::MnftTokenIdWidth { len: 27 }, p::MNFT_TOKEN, r::MNFT_TOKEN_ID_WIDTH, 27, "type args are 27 bytes, an m-NFT token id is at least 28".into()),
            (UnreadableReason::MnftTokenData { len: 10 }, p::MNFT_TOKEN, r::MNFT_TOKEN_DATA, 10, "data (10 bytes) is not m-NFT token data".into()),
            (UnreadableReason::MnftNotADeployment { script: None }, p::MNFT_TOKEN, r::MNFT_NOT_A_DEPLOYMENT, 0, "the m-NFT tag's type script is None, not an m-NFT deployment".into()),
            (UnreadableReason::DidCkbIdWidth { len: 33 }, p::DID_CKB, r::DID_CKB_ID_WIDTH, 33, "type args are 33 bytes, a did:ckb item id is 20 to 32".into()),
            (UnreadableReason::BitCellData { len: 1 }, p::BIT_CELL, r::BIT_CELL_DATA, 1, "data (1 bytes) names no .bit account".into()),
            (UnreadableReason::BitCellIdArgs { len: 31 }, p::BIT_CELL, r::BIT_CELL_ID_ARGS, 31, "type args (31 bytes) are neither empty nor a non-zero 32-byte id".into()),
            (UnreadableReason::DasRootAccountCell, p::DOTBIT_ACCOUNT, r::DAS_ROOT_ACCOUNT_CELL, 0, "DAS root AccountCell, not an account".into()),
            (UnreadableReason::DotbitAccountData { len: 12 }, p::DOTBIT_ACCOUNT, r::DOTBIT_ACCOUNT_DATA, 12, "unparseable DotBit AccountCell: its data (12 bytes) names no account".into()),
            (UnreadableReason::DotbitAccountIdWidth { len: 19 }, p::DOTBIT_ACCOUNT, r::DOTBIT_ACCOUNT_ID_WIDTH, 19, "account id is 19 bytes, expected 20".into()),
            (UnreadableReason::DotCellNamespaceWidth { len: 19 }, p::DOTCELL_NAME, r::DOTCELL_NAMESPACE_WIDTH, 19, "type args are 19 bytes, a .cell namespace is 20".into()),
            (UnreadableReason::DotCellForeignNamespace { args: [0x86; 20], namespace: [0x25; 20] }, p::DOTCELL_NAME, r::DOTCELL_FOREIGN_NAMESPACE, 0, format!("type args 0x{} are not this network's .cell namespace 0x{}", "86".repeat(20), "25".repeat(20))),
            (UnreadableReason::DotCellName(DotCellNameError::TooShort { len: 10, need: 98 }), p::DOTCELL_NAME, r::DOTCELL_DATA_TOO_SHORT, 10, "dotcell name data too short: len=10 need>=98".into()),
            // Re-pinned (lane "protocol drift", V): the read knows layouts 3
            // and 4 with and without the first byte's high bit, so a first
            // byte it does not know is pinned here (0x85: layout 5 with the
            // high bit), its detail the raw byte.
            (UnreadableReason::DotCellName(DotCellNameError::UnsupportedLayout { first_byte: 0x85 }), p::DOTCELL_NAME, r::DOTCELL_UNSUPPORTED_LAYOUT, 0x85, "dotcell first byte 0x85 unsupported (the read knows 0x03, 0x04, 0x83, 0x84)".into()),
            (UnreadableReason::DotCellName(DotCellNameError::LabelNotUtf8(utf8)), p::DOTCELL_NAME, r::DOTCELL_LABEL_NOT_UTF8, 2, format!("dotcell label is not UTF-8: {utf8}")),
            (UnreadableReason::DotCellNoOwnWitness, p::DOTCELL_NAME, r::DOTCELL_NO_OWN_WITNESS, 0, "no witness at its output index".into()),
            (UnreadableReason::DotCellRecords(DotCellRecordsError::Mismatch { cell: [1; 32], payload: [2; 32] }), p::DOTCELL_NAME, r::DOTCELL_RECORDS_MISMATCH, 0, format!("records: dotcell records hash mismatch: cell says 0x{}, witness payload hashes to 0x{}", "01".repeat(32), "02".repeat(32))),
            (UnreadableReason::DotCellRecords(DotCellRecordsError::Unreadable { message: "WitnessArgs too short: 3 bytes".into() }), p::DOTCELL_NAME, r::DOTCELL_RECORDS_UNREADABLE, 0, "records: WitnessArgs too short: 3 bytes".into()),
        ]
    }

    /// The freeze rule: the consumed item's type script among the
    /// unreadable outputs' and no readable output of the same item.
    #[test]
    fn an_item_freezes_exactly_when_its_type_script_is_unread_and_no_readable_cell_is_it() {
        let id = [7u8; 32];
        let other = [8u8; 32];
        let item = (ItemStandard::Spore, id.as_slice());
        let none = std::iter::empty::<ItemKey<'_>>;
        assert!(freezes(&[1u8, 2], &2, item, none()));
        assert!(!freezes(&[1u8], &2, item, none()), "another script");
        assert!(!freezes::<u8>(&[], &2, item, none()), "nothing unread");
        assert!(
            !freezes(&[2u8], &2, item, [item].into_iter()),
            "a readable successor of the same item"
        );
        assert!(
            freezes(
                &[2u8],
                &2,
                item,
                [
                    (ItemStandard::Spore, other.as_slice()),
                    (ItemStandard::Cluster, id.as_slice())
                ]
                .into_iter()
            ),
            "another item, or another standard's item of the same id"
        );
    }

    /// The way-back rule: a frozen item's readable cell carries its consumed
    /// side exactly when the transaction consumes an unreadable cell under
    /// the same type script (and no readable cell of the item).
    #[test]
    fn a_reread_carries_its_consumed_side_exactly_when_an_unreadable_cell_of_its_script_is_spent() {
        let id = [0x12u8; 32];
        let item = (ItemStandard::Spore, id.as_slice());
        let none = || std::iter::empty::<ItemKey<'_>>();
        assert!(reads_back_with_consumed_side(&[1u8, 2], &2, item, none()));
        assert!(
            !reads_back_with_consumed_side(&[1u8], &2, item, none()),
            "another script"
        );
        assert!(
            !reads_back_with_consumed_side::<u8>(&[], &2, item, none()),
            "no unreadable cell spent"
        );
    }

    /// The way-back rule's second condition: a transaction that also
    /// consumes a readable cell of the same item does not read the frozen
    /// state back as its consumed side (that cell's consume is it); a
    /// readable cell of another item, or of another standard's item of the
    /// same id, does not change the answer.
    #[test]
    fn a_reread_has_no_consumed_side_where_the_transaction_also_consumes_a_readable_cell_of_the_item(
    ) {
        let id = [0x12u8; 32];
        let other = [0x13u8; 32];
        let item = (ItemStandard::Spore, id.as_slice());
        assert!(
            !reads_back_with_consumed_side(&[2u8], &2, item, [item].into_iter()),
            "a readable cell of the item spent beside the unreadable one"
        );
        assert!(
            !reads_back_with_consumed_side(
                &[2u8],
                &2,
                item,
                [(ItemStandard::Spore, other.as_slice()), item].into_iter()
            ),
            "among others"
        );
        assert!(
            reads_back_with_consumed_side(
                &[2u8],
                &2,
                item,
                [
                    (ItemStandard::Spore, other.as_slice()),
                    (ItemStandard::Cluster, id.as_slice())
                ]
                .into_iter()
            ),
            "another item, or another standard's item of the same id"
        );
    }

    #[test]
    fn spore_read_names_why_it_cannot_read() {
        let reason =
            |args: &[u8], data: &[u8]| read_spore(args, data).unwrap_err().reason.to_string();
        assert_eq!(
            reason(&[1; 31], &[]),
            "type args are 31 bytes, a Spore id is 32"
        );
        assert_eq!(
            reason(&[1; 32], &[1, 2, 3]),
            "data (3 bytes) is not a SporeData table"
        );
    }

    #[test]
    fn did_ckb_reads_the_ids_of_the_one_decision() {
        for len in [20, 32] {
            assert_eq!(read_did_ckb(&vec![7; len]).unwrap().did_id, vec![7; len]);
        }
        for len in [0, 19, 33] {
            let err = read_did_ckb(&vec![7; len]).unwrap_err();
            assert_eq!(err.protocol, DID_CKB);
            assert_eq!(
                err.reason.to_string(),
                format!("type args are {len} bytes, a did:ckb item id is 20 to 32")
            );
        }
    }

    #[test]
    fn mnft_reads_check_their_args_before_their_data() {
        assert_eq!(
            read_mnft_class(&[0; 23], &[0; 10])
                .unwrap_err()
                .reason
                .to_string(),
            "type args are 23 bytes, an m-NFT class id is 24"
        );
        assert_eq!(
            read_mnft_token(&[0; 27], &[0; 11])
                .unwrap_err()
                .reason
                .to_string(),
            "type args are 27 bytes, an m-NFT token id is at least 28"
        );
        let mut token_id = vec![0x44; 24];
        token_id.extend_from_slice(&9u32.to_be_bytes());
        token_id.push(0xee);
        let token = read_mnft_token(&token_id, &[1; 11]).unwrap();
        assert_eq!(token.token_id, token_id, "the token id is the whole args");
        assert_eq!(token.class_id, vec![0x44; 24]);
        assert_eq!(token.token_index, 9);
        assert_eq!(
            read_mnft_token(&token_id, &[1; 10])
                .unwrap_err()
                .reason
                .to_string(),
            "data (10 bytes) is not m-NFT token data"
        );
    }

    #[test]
    fn dotcell_read_needs_its_name_and_own_witness() {
        let fixture = &crate::parser::test_helpers::real_dotcell::T2_REGISTER_JOAOM;
        let data = crate::rpc::parse_hex_to_bytes(fixture.outputs[0].data);
        let namespace = crate::rpc::parse_hex_to_bytes(
            crate::parser::test_helpers::real_dotcell::NAMESPACE_ARGS_TESTNET,
        );
        let witness = crate::rpc::parse_hex_to_bytes(fixture.witnesses[0]);
        let network = crate::parser::dotcell::dotcell_namespace(Network::Testnet);
        let facts = read_dotcell(network, &namespace, &data, Some(&witness)).unwrap();
        assert_eq!(facts.namespace_args.to_vec(), namespace);
        assert_eq!(
            read_dotcell(network, &namespace, &data, None)
                .unwrap_err()
                .reason
                .to_string(),
            "no witness at its output index"
        );
        assert_eq!(
            read_dotcell(network, &namespace[..19], &data, Some(&witness))
                .unwrap_err()
                .reason
                .to_string(),
            "type args are 19 bytes, a .cell namespace is 20"
        );
        assert!(
            read_dotcell(network, &namespace, &data[..10], Some(&witness))
                .unwrap_err()
                .reason
                .to_string()
                .contains("dotcell name data too short")
        );
    }

    /// Rule 4 (K2): a network's `.cell` namespace is a fact of the network.
    /// A Cells Account-typed cell whose type args are another 20 bytes (the
    /// other network's namespace, or any) is an ordinary cell to the read,
    /// with a reason naming its args and the network's namespace, however
    /// well formed its name data and records are.
    #[test]
    fn a_dotcell_cell_under_another_namespace_is_an_ordinary_cell() {
        use crate::parser::test_helpers::real_dotcell as fixture;
        use crate::rpc::parse_hex_to_bytes;
        let tx = &fixture::T2_REGISTER_JOAOM;
        let data = parse_hex_to_bytes(tx.outputs[0].data);
        let witness = parse_hex_to_bytes(tx.witnesses[0]);
        let mainnet = parse_hex_to_bytes(fixture::NAMESPACE_ARGS_MAINNET);
        let testnet = parse_hex_to_bytes(fixture::NAMESPACE_ARGS_TESTNET);
        let read = |network: Network, args: &[u8]| {
            let code_hash = parse_hex_to_bytes(match network {
                Network::Mainnet => fixture::ACCOUNT_TYPE_CODE_HASH_MAINNET,
                Network::Testnet => fixture::ACCOUNT_TYPE_CODE_HASH_TESTNET,
            });
            read_classified_cell(
                ProtocolCellBytes {
                    type_code_hash: &code_hash,
                    type_hash_type: 1,
                    type_args: args,
                    type_script_hash: &[0x5c; 32],
                    data: &data,
                },
                network,
                Some(&witness),
            )
        };
        for (network, own) in [(Network::Mainnet, &mainnet), (Network::Testnet, &testnet)] {
            assert!(
                matches!(
                    read(network, own),
                    ProtocolCellRead::Item(CellProtocolFacts::DotCell(ref facts))
                        if facts.namespace_args.as_slice() == own.as_slice()
                ),
                "{network:?} reads a name under its own namespace"
            );
        }
        for (network, own, args) in [
            (Network::Mainnet, &mainnet, testnet.as_slice()),
            (Network::Testnet, &testnet, mainnet.as_slice()),
            (Network::Mainnet, &mainnet, [0x86u8; 20].as_slice()),
        ] {
            let ProtocolCellRead::Unreadable(cell) = read(network, args) else {
                panic!(
                    "{network:?} read a .cell name under 0x{}",
                    hex::encode(args)
                );
            };
            assert_eq!(cell.protocol, DOTCELL_NAME);
            assert!(!cell.infrastructure);
            assert_eq!(
                cell.reason.to_string(),
                format!(
                    "type args 0x{} are not this network's .cell namespace 0x{}",
                    hex::encode(args),
                    hex::encode(own)
                )
            );
        }
    }

    /// The namespace constants are the network's facts, and the captured
    /// fixtures (their own constants, never read by the code) agree with
    /// them: every Cells Account cell of the captured transactions of each
    /// network is under its network's constant.
    #[test]
    fn the_namespace_constants_are_the_captured_cells_args() {
        let network = crate::parser::registry::Network::Mainnet;
        use crate::parser::dotcell::{dotcell_namespace, DotCellParser};
        use crate::parser::test_helpers::real_dotcell as fixture;
        use crate::rpc::parse_hex_to_bytes;
        assert_eq!(
            dotcell_namespace(Network::Mainnet).to_vec(),
            parse_hex_to_bytes(fixture::NAMESPACE_ARGS_MAINNET)
        );
        assert_eq!(
            dotcell_namespace(Network::Testnet).to_vec(),
            parse_hex_to_bytes(fixture::NAMESPACE_ARGS_TESTNET)
        );
        let mut checked = 0;
        for tx in [
            &fixture::M1_RING_ROOT,
            &fixture::M2_REGISTER_SUPPORT,
            &fixture::M3_TRANSFER_ABUSE,
            &fixture::M4_TRANSFER_APT,
            &fixture::M5_LIST_SATOSHI,
            &fixture::T1_RING_ROOT,
            &fixture::T2_REGISTER_JOAOM,
            &fixture::T3_REGISTER_SUBNAME,
            &fixture::T4_EDIT_MANAGER,
            &fixture::T5_RENEW,
            &fixture::T6_LIST_CARTAOPROVA,
            &fixture::T7_BUY_CARTAOPROVA,
            &fixture::T8_CANCEL_CARTAOPROVA,
            &fixture::T9_TOUCH_REF43EUEW,
        ] {
            for output in tx.outputs.iter().chain(tx.inputs) {
                let (Some(code_hash), Some(args)) = (output.type_code_hash, output.type_args)
                else {
                    continue;
                };
                let code_hash = parse_hex_to_bytes(code_hash);
                if !DotCellParser::is_account_type_script(network, &code_hash, 1) {
                    continue;
                }
                let network =
                    if code_hash == parse_hex_to_bytes(fixture::ACCOUNT_TYPE_CODE_HASH_MAINNET) {
                        Network::Mainnet
                    } else {
                        Network::Testnet
                    };
                assert_eq!(
                    parse_hex_to_bytes(args),
                    dotcell_namespace(network).to_vec(),
                    "tx {}",
                    tx.tx_hash
                );
                checked += 1;
            }
        }
        assert!(checked > 0, "the fixtures hold Cells Account cells");
    }

    /// The one line: network, block, tx, output index, protocol and reason,
    /// at warn; the DAS root AccountCell at debug only.
    #[test]
    fn the_log_line_names_the_cell_and_infrastructure_is_debug() {
        let cell = UnreadableProtocolCell {
            protocol: SPORE,
            reason: UnreadableReason::SporeData { len: 3 },
            infrastructure: false,
        };
        let ((), logs) = capture_warnings(|| {
            log_unreadable_protocol_cell(Network::Testnet, 42, &[0xab; 32], 3, &cell)
        });
        for expected in [
            "WARN",
            "protocol cell indexed as an ordinary cell",
            "network=\"testnet\"",
            "block=42",
            &format!("tx=0x{}", "ab".repeat(32)),
            "output_index=3",
            "protocol=\"Spore\"",
            "reason=data (3 bytes) is not a SporeData table",
        ] {
            assert!(logs.contains(expected), "`{expected}` missing in: {logs}");
        }

        let root = read_dotbit_account(
            &crate::rpc::parse_hex_to_bytes(
                crate::parser::dotbit::fixtures::MAINNET_ROOT_ACCOUNT_CELL_DATA,
            ),
            &DotbitWitnessBundle::default(),
        )
        .unwrap_err();
        assert!(root.infrastructure);
        let ((), warnings) = capture_warnings(|| {
            log_unreadable_protocol_cell(Network::Mainnet, 1, &[0; 32], 0, &root)
        });
        assert!(warnings.is_empty(), "{warnings}");
        let ((), debug) = capture_logs(tracing::Level::DEBUG, || {
            log_unreadable_protocol_cell(Network::Mainnet, 1, &[0; 32], 0, &root)
        });
        assert!(
            debug.contains("protocol infrastructure cell, not an item"),
            "{debug}"
        );
    }
}
