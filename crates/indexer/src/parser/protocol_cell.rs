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
use super::dotcell::{DotCellNameData, DotCellParser, DotCellRecord};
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

/// A cell under an item protocol's type script that the protocol's read
/// cannot read: the protocol and why. The cell is an ordinary cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnreadableProtocolCell {
    /// One of this module's protocol names ([`SPORE`], …).
    pub protocol: &'static str,
    pub reason: String,
    /// The protocol's own infrastructure that is never an item (the DAS root
    /// AccountCell, re-created by every registration in its slot): logged at
    /// debug, not warn.
    pub infrastructure: bool,
}

fn unreadable(protocol: &'static str, reason: String) -> UnreadableProtocolCell {
    UnreadableProtocolCell {
        protocol,
        reason,
        infrastructure: false,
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
        .map(CellProtocolFacts::DotCell),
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
                other => Err(unreadable(
                    MNFT_TOKEN,
                    format!("the m-NFT tag's type script is {other:?}, not an m-NFT deployment"),
                )),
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
        unreadable(
            SPORE,
            format!("type args are {} bytes, a Spore id is 32", type_args.len()),
        )
    })?;
    let spore = SporeParser::parse_spore_data(data).ok_or_else(|| {
        unreadable(
            SPORE,
            format!("data ({} bytes) is not a SporeData table", data.len()),
        )
    })?;
    let cluster_id = spore
        .cluster_id
        .map(|id| {
            <[u8; 32]>::try_from(id.as_slice()).map_err(|_| {
                unreadable(
                    SPORE,
                    format!("cluster id is {} bytes, a Cluster id is 32", id.len()),
                )
            })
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
        unreadable(
            CLUSTER,
            format!(
                "type args are {} bytes, a Cluster id is 32",
                type_args.len()
            ),
        )
    })?;
    let cluster = SporeParser::parse_cluster_data(data).ok_or_else(|| {
        unreadable(
            CLUSTER,
            format!("data ({} bytes) is not a ClusterData table", data.len()),
        )
    })?;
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
            unreadable(
                MNFT_ISSUER,
                format!("type script hash is {} bytes", type_script_hash.len()),
            )
        })?;
    let issuer = MnftParser::parse_issuer_data(data).ok_or_else(|| {
        unreadable(
            MNFT_ISSUER,
            format!("data ({} bytes) is not m-NFT issuer data", data.len()),
        )
    })?;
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
        return Err(unreadable(
            MNFT_CLASS,
            format!(
                "type args are {} bytes, an m-NFT class id is 24",
                type_args.len()
            ),
        ));
    };
    let class = MnftParser::parse_class_data(data).ok_or_else(|| {
        unreadable(
            MNFT_CLASS,
            format!("data ({} bytes) is not m-NFT class data", data.len()),
        )
    })?;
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
        return Err(unreadable(
            MNFT_TOKEN,
            format!(
                "type args are {} bytes, an m-NFT token id is at least 28",
                type_args.len()
            ),
        ));
    };
    let token = MnftParser::parse_token_data(data).ok_or_else(|| {
        unreadable(
            MNFT_TOKEN,
            format!("data ({} bytes) is not m-NFT token data", data.len()),
        )
    })?;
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
        return Err(unreadable(
            DID_CKB,
            format!(
                "type args are {} bytes, a did:ckb item id is {} to {}",
                type_args.len(),
                DidCkbParser::ITEM_ID_BYTES.start(),
                DidCkbParser::ITEM_ID_BYTES.end()
            ),
        ));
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
    let parsed = BitCellParser::parse_data(data).ok_or_else(|| {
        unreadable(
            BIT_CELL,
            format!("data ({} bytes) names no .bit account", data.len()),
        )
    })?;
    let identity_id: [u8; 32] = BitCellParser::identity_id(type_args, &parsed.account_hash)
        .and_then(|id| id.try_into().ok())
        .ok_or_else(|| {
            unreadable(
                BIT_CELL,
                format!(
                    "type args ({} bytes) are neither empty nor a non-zero 32-byte id",
                    type_args.len()
                ),
            )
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
        return Err(if DotbitParser::is_das_root_account_cell(data) {
            UnreadableProtocolCell {
                protocol: DOTBIT_ACCOUNT,
                reason: "DAS root AccountCell, not an account".to_string(),
                infrastructure: true,
            }
        } else {
            unreadable(
                DOTBIT_ACCOUNT,
                format!(
                    "unparseable DotBit AccountCell: its data ({} bytes) names no account",
                    data.len()
                ),
            )
        });
    };
    let width = |id: &[u8]| {
        <[u8; 20]>::try_from(id).map_err(|_| {
            unreadable(
                DOTBIT_ACCOUNT,
                format!("account id is {} bytes, expected 20", id.len()),
            )
        })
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
        unreadable(
            DOTCELL_NAME,
            format!(
                "type args are {} bytes, a .cell namespace is 20",
                type_args.len()
            ),
        )
    })?;
    // The namespace is a fact of the network (re-sync round C, rule 4): a
    // Cells Account cell under any other args is no name, an ordinary cell.
    if namespace_args != *namespace {
        return Err(unreadable(
            DOTCELL_NAME,
            format!(
                "type args 0x{} are not this network's .cell namespace 0x{}",
                hex::encode(namespace_args),
                hex::encode(namespace)
            ),
        ));
    }
    let name = DotCellParser::parse_name_data(data)
        .map_err(|error| unreadable(DOTCELL_NAME, format!("{error:#}")))?;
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
    let witness = own_witness
        .ok_or_else(|| unreadable(DOTCELL_NAME, "no witness at its output index".to_string()))?;
    let records = DotCellParser::parse_witness_records_bytes(witness, &name.records_hash)
        .map_err(|error| unreadable(DOTCELL_NAME, format!("records: {error:#}")))?;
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

    #[test]
    fn spore_read_names_why_it_cannot_read() {
        let reason = |args: &[u8], data: &[u8]| read_spore(args, data).unwrap_err().reason;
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
                err.reason,
                format!("type args are {len} bytes, a did:ckb item id is 20 to 32")
            );
        }
    }

    #[test]
    fn mnft_reads_check_their_args_before_their_data() {
        assert_eq!(
            read_mnft_class(&[0; 23], &[0; 10]).unwrap_err().reason,
            "type args are 23 bytes, an m-NFT class id is 24"
        );
        assert_eq!(
            read_mnft_token(&[0; 27], &[0; 11]).unwrap_err().reason,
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
            read_mnft_token(&token_id, &[1; 10]).unwrap_err().reason,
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
                .reason,
            "no witness at its output index"
        );
        assert_eq!(
            read_dotcell(network, &namespace[..19], &data, Some(&witness))
                .unwrap_err()
                .reason,
            "type args are 19 bytes, a .cell namespace is 20"
        );
        assert!(
            read_dotcell(network, &namespace, &data[..10], Some(&witness))
                .unwrap_err()
                .reason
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
                cell.reason,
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
            reason: "data (3 bytes) is not a SporeData table".to_string(),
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
