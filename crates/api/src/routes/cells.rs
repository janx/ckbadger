#![allow(clippy::type_complexity)]
#![allow(clippy::manual_is_multiple_of)]

#[path = "cell_anatomy.rs"]
mod cell_anatomy;
#[path = "cell_elf.rs"]
mod cell_elf;

use axum::{
    extract::{Query, State},
    routing::get,
    Router,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

use ckb_types::prelude::Entity;
use ckbadger_common::TokenBalance;

use crate::cache::{CacheKeys, CacheTtl};
use crate::response::{
    default_limit, encode_cursor, hash_type_to_str, ok, ApiError, ApiResult, ApiRouteError,
    CursorPaginatedResponse, ScriptResponse,
};
use crate::utils::address::compute_script_hash;
use crate::utils::script_resolution::{list_version_code_cells, CurrentScriptVersionResolution};
use crate::utils::{
    address_to_lock_script_hash, is_ckb_address, parse_address_to_script, parse_hash32,
    parse_optional_block_tx_cursor, parse_output_index, resolve_script_form_by_hash,
    script_to_address, shannon_to_ckb_u128,
};
use crate::warmup::{CachedAddressEntry, CACHE_KEY_ADDRESSES_ACTIVE, CACHE_KEY_ADDRESSES_TOP};
use crate::AppState;
use ckbadger_indexer::parser::protocol_cell::{CellProtocolFacts, ProtocolCellRead};
use ckbadger_indexer::parser::registry::{ProtocolScript, PROTOCOL_REGISTRY};
use ckbadger_store::{keys, CkbadgerStore};

// All protocol detection (DAO / sUDT / xUDT / .bit-account / mNFT issuer·class·token /
// Spore NFT / Spore Cluster) is delegated to the shared
// `ckbadger_indexer::parser::registry::PROTOCOL_REGISTRY`, read for the API's network
// (`AppState::network`; re-sync round E: it read the mainnet + testnet union).
// The string consts below survive only as TEST fixtures that construct cells whose
// type_code_hash matches a known protocol; they are compiled under `cfg(test)` so the
// library build carries no dead detection constants.
#[cfg(test)]
const DAO_CODE_HASH: &str = "0x82d76d1b75fe2fd9a27dfbaa65a039221a380d76c926f378d3f81cf3e7e13f2e";
#[cfg(test)]
const SUDT_CODE_HASH: &str = "0x5e7a36a77e68eecc013dfa2fe6a23f3b6c344b04005808694ae6dd45eea4cfd5";
#[cfg(test)]
const DOTBIT_ACCOUNT_CELL_TYPE_ID: &str =
    "0x4f170a048198408f4f4d36bdbcddcebe7a0ae85244d3ab08fd40a80cbfc70918";
#[cfg(test)]
const MNFT_ISSUER_CODE_HASH: &str =
    "0x24b04faf80ded836efc05247778eec4ec02548dab6e2012c0107374aa3f68b81";
#[cfg(test)]
const MNFT_CLASS_CODE_HASH: &str =
    "0xd51e6eaf48124c601f41abe173f1da550b4cbca9c6a166781906a287abbb3d9a";
#[cfg(test)]
const MNFT_TOKEN_CODE_HASH: &str =
    "0x2b24f0d644ccbdd77bbf86b27c8cca02efa0ad051e447c212636d9ee7acaaec9";
#[cfg(test)]
const SPORE_CODE_HASHES: [&str; 3] = [
    "0x4a4dce1df3dffff7f8b2cd7dff7303df3b6150c9788cb75dcf6747247132b9f5",
    "0x685a60219309029d01310311dba953d67029170ca4848a4ff638e57002130a0d",
    "0xbbad126377d45f90a8ee120da988a2d7332c78ba8fd679aab478a19d6c133494",
];
#[cfg(test)]
const CLUSTER_CODE_HASHES: [&str; 3] = [
    "0x7366a61534fa7c7e6225ecc0d828ea3b5366adec2b58206f2ee84995fe030075",
    "0x0bbe768b519d8ea7b96d58f1182eb7e6ef96c541fbd9526975077ee09f049058",
    "0x598d793defef36e2eeba54a9b45130e4ca92822e1d193671f490950c3b856080",
];

/// Convert a `semantic_tags` bitmap into human-readable script label strings.
/// Returns an empty vec when no bits are set (including legacy `0` values).
fn script_labels_from_semantic_tags(semantic_tags: u16) -> Vec<String> {
    use ckbadger_store::types::semantic_tags as st;
    let mut labels = Vec::new();
    if semantic_tags & st::DAO != 0 {
        labels.push("NervosDAO".to_string());
    }
    if semantic_tags & st::SUDT != 0 {
        labels.push("sUDT".to_string());
    }
    if semantic_tags & st::XUDT != 0 {
        labels.push("xUDT".to_string());
    }
    if semantic_tags & st::DOTBIT != 0 {
        labels.push(".bit".to_string());
    }
    if semantic_tags & st::MNFT != 0 {
        labels.push("mNFT".to_string());
    }
    if semantic_tags & st::SPORE != 0 {
        labels.push("Spore".to_string());
    }
    if semantic_tags & st::CLUSTER != 0 {
        labels.push("Spore Cluster".to_string());
    }
    if semantic_tags & st::DID_CKB != 0 {
        labels.push("did:ckb".to_string());
    }
    if semantic_tags & st::DOTCELL != 0 {
        labels.push(".cell".to_string());
    }
    labels
}

pub(crate) struct DepGroupParseResult {
    pub(crate) is_dep_group: bool,
    pub(crate) items: Option<Vec<DepGroupItem>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellDataSegment {
    pub label: String,
    pub start: i32,
    pub end: i32,
    pub meaning: String,
    pub human_value: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellDeterministicDecode {
    pub kind: String,
    pub summary: String,
    pub segments: Vec<CellDataSegment>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellDataGuess {
    pub kind: String,
    pub confidence: String,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub human_value: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellDataAnalysis {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<CellTokenDecode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deterministic: Option<CellDeterministicDecode>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub heuristic_guesses: Vec<CellDataGuess>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellTokenDecode {
    pub name: Option<String>,
    pub symbol: Option<String>,
    pub decimals: Option<u8>,
    /// Exact base units; `None` exactly when `no_amount_reason` is set.
    pub raw_amount: Option<String>,
    pub formatted_amount: Option<String>,
    /// Why a cell of this token type holds no readable amount
    /// ([`super::transaction_cells::read_udt_amount`]); `None` for an amount.
    pub no_amount_reason: Option<String>,
}

fn enrich_token_decode(
    analysis: &mut CellDataAnalysis,
    token: &ckbadger_store::TokenInfo,
) -> anyhow::Result<()> {
    // Called for a token cell whose data holds an amount, which the UDT
    // decode always reads (same `UdtParser::parse_amount` rule).
    let decode = analysis
        .deterministic
        .as_mut()
        .filter(|d| d.kind == "udt_amount")
        .ok_or_else(|| anyhow::anyhow!("token cell with an amount lacks its udt_amount decode"))?;
    let amount = decode
        .segments
        .iter_mut()
        .find(|segment| segment.label == "amount")
        .ok_or_else(|| anyhow::anyhow!("UDT decode is missing amount segment"))?;
    let raw = amount.human_value.clone();
    anyhow::ensure!(
        raw.chars().all(|c| c.is_ascii_digit()),
        "invalid raw UDT amount {raw}"
    );
    let decimals = token
        .decimals
        .map(u8::try_from)
        .transpose()
        .map_err(|_| anyhow::anyhow!("invalid token decimals {:?}", token.decimals))?;
    let formatted = decimals.map(|decimals| {
        let decimals = usize::from(decimals);
        if decimals == 0 {
            return raw.clone();
        }
        let padded = format!("{:0>width$}", raw, width = decimals + 1);
        let at = padded.len() - decimals;
        format!("{}.{}", &padded[..at], &padded[at..])
    });
    if let Some(formatted) = &formatted {
        amount.human_value = match &token.symbol {
            Some(symbol) => format!("{formatted} {symbol}"),
            None => formatted.clone(),
        };
    }
    analysis.token = Some(CellTokenDecode {
        name: token.name.clone(),
        symbol: token.symbol.clone(),
        decimals,
        raw_amount: Some(raw),
        formatted_amount: formatted,
        no_amount_reason: None,
    });
    Ok(())
}

/// The token reading of a token-typed cell whose data holds no amount: its
/// token's names when the token is indexed (a token has its row from its
/// first cell that carries an amount, zero included, so a type under which
/// no such cell was ever created has none), no amount, and why.
fn no_amount_token_decode(
    token: Option<&ckbadger_store::TokenInfo>,
    reason: String,
) -> anyhow::Result<CellTokenDecode> {
    Ok(CellTokenDecode {
        name: token.and_then(|token| token.name.clone()),
        symbol: token.and_then(|token| token.symbol.clone()),
        decimals: token
            .and_then(|token| token.decimals)
            .map(u8::try_from)
            .transpose()
            .map_err(|_| {
                anyhow::anyhow!("invalid token decimals {:?}", token.map(|t| t.decimals))
            })?,
        raw_amount: None,
        formatted_amount: None,
        no_amount_reason: Some(reason),
    })
}

/// The registry protocol each of a cell's scripts belongs to, as the
/// registry's own slug (`dotcell-account`, `did-ckb`, …). Consumers identify
/// protocols by these names and never compare code hashes themselves. `null`
/// on a side is a definite answer: that script is not a registered protocol.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellProtocolScript {
    pub lock: Option<String>,
    #[serde(rename = "type")]
    pub type_script: Option<String>,
}

fn cell_protocol_script(
    network: ckbadger_indexer::parser::registry::Network,
    info: &ckbadger_store::LiveCellInfo,
) -> CellProtocolScript {
    // The registry's protocol of each script's pair: a code hash by a hash
    // type no deployment registers is no protocol's (resync/protocol-pairs).
    let slug_of = |code_hash: &[u8], hash_type: i16| {
        PROTOCOL_REGISTRY
            .protocol_on(network, code_hash, hash_type)
            .map(|protocol| protocol.slug().to_string())
    };
    CellProtocolScript {
        lock: slug_of(&info.lock_code_hash, info.lock_hash_type),
        type_script: info
            .type_code_hash
            .as_ref()
            .zip(info.type_hash_type)
            .and_then(|(hash, hash_type)| slug_of(hash, hash_type)),
    }
}

/// The most members a cell may hold and still be shown as a dep group on the
/// cell page. A display rule, not consensus: a cell page asks of arbitrary
/// data (no `dep_type` exists for a cell on its own) whether it looks like a
/// dep group, and a structurally valid `OutPointVec` with thousands of members
/// is far more likely some other payload than a deployment's dep group.
const DEP_GROUP_DISPLAY_MAX_MEMBERS: usize = 256;

/// Whether a cell's data reads as a dep group on the cell page: its structure
/// decodes by the consensus dep group rule
/// ([`crate::utils::script_resolution::dep_group_members`]) and it has at most
/// [`DEP_GROUP_DISPLAY_MAX_MEMBERS`] members. `data` is the cell's whole data.
pub(crate) fn parse_dep_group(data: &[u8]) -> DepGroupParseResult {
    let not_a_dep_group = DepGroupParseResult {
        is_dep_group: false,
        items: None,
    };
    let Ok(members) = crate::utils::script_resolution::dep_group_members(data) else {
        return not_a_dep_group;
    };
    if members.len() > DEP_GROUP_DISPLAY_MAX_MEMBERS {
        return not_a_dep_group;
    }
    use ckb_types::prelude::Unpack;
    let items = members
        .into_iter()
        .map(|out_point| DepGroupItem {
            tx_hash: format!("0x{}", hex::encode(out_point.tx_hash().as_slice())),
            output_index: out_point.index().unpack(),
        })
        .collect();
    DepGroupParseResult {
        is_dep_group: true,
        items: Some(items),
    }
}

fn is_spore_type_code_hash(
    network: ckbadger_indexer::parser::registry::Network,
    code_hash: &[u8],
    hash_type: i16,
) -> bool {
    PROTOCOL_REGISTRY.is_on(network, code_hash, hash_type, ProtocolScript::SporeNft)
}

fn is_cluster_type_code_hash(
    network: ckbadger_indexer::parser::registry::Network,
    code_hash: &[u8],
    hash_type: i16,
) -> bool {
    PROTOCOL_REGISTRY.is_on(network, code_hash, hash_type, ProtocolScript::Cluster)
}

fn is_dotbit_account_type_code_hash(
    network: ckbadger_indexer::parser::registry::Network,
    code_hash: &[u8],
    hash_type: i16,
) -> bool {
    PROTOCOL_REGISTRY.is_on(network, code_hash, hash_type, ProtocolScript::DotbitAccount)
}

/// The DAO by its consensus pair: the one function
/// (`DaoParser::is_dao_code_hash`, resync fix round, logic NOTE N2).
fn is_dao_type_code_hash(
    network: ckbadger_indexer::parser::registry::Network,
    code_hash: &[u8],
    hash_type: i16,
) -> bool {
    ckbadger_indexer::parser::dao::DaoParser::is_dao_code_hash(network, code_hash, hash_type)
}

fn is_mnft_issuer_type_code_hash(
    network: ckbadger_indexer::parser::registry::Network,
    code_hash: &[u8],
    hash_type: i16,
) -> bool {
    PROTOCOL_REGISTRY.is_on(network, code_hash, hash_type, ProtocolScript::MnftIssuer)
}

fn is_mnft_class_type_code_hash(
    network: ckbadger_indexer::parser::registry::Network,
    code_hash: &[u8],
    hash_type: i16,
) -> bool {
    PROTOCOL_REGISTRY.is_on(network, code_hash, hash_type, ProtocolScript::MnftClass)
}

fn is_mnft_token_type_code_hash(
    network: ckbadger_indexer::parser::registry::Network,
    code_hash: &[u8],
    hash_type: i16,
) -> bool {
    PROTOCOL_REGISTRY.is_on(network, code_hash, hash_type, ProtocolScript::MnftToken)
}

/// Layer-0 decode of a Spore: the segments of the `SporeData` table where
/// the Spore read reads it (`SporeParser::spore_data_layout`, the bytes of
/// `parse_spore_data`), for a cell the one read reads as a Spore (re-sync
/// round C, rule 7: the API, the bulk sync and the live path read a Spore's
/// bytes one way; round 2, R3: the way the Spore contracts read it,
/// `from_compatible_slice`). Its caller asks the read first, so a layout the
/// read did not find is a code bug, not a cell.
fn spore_decode(data: &[u8]) -> anyhow::Result<CellDeterministicDecode> {
    use ckbadger_indexer::parser::spore::SporeParser;
    let layout = SporeParser::spore_data_layout(data).ok_or_else(|| {
        anyhow::anyhow!(
            "the Spore read read this cell's {} bytes as a Spore and its layout finds no table",
            data.len()
        )
    })?;
    let mut segments = table_header_segments(
        layout.total_size,
        &layout.fields,
        &[
            "Offset to content_type bytes field",
            "Offset to content bytes field",
            "Offset to optional cluster_id bytes field",
        ],
        &["offset_content_type", "offset_content", "offset_cluster_id"],
    );
    let content_type_bytes = &data[layout.content_type.value.clone()];
    segments.push(data_segment(
        "content_type_length",
        layout.content_type.start..layout.content_type.value.start,
        "Molecule Bytes length word (u32 LE)",
        content_type_bytes.len().to_string(),
    ));
    let content_type = String::from_utf8_lossy(content_type_bytes).replace('\0', "");
    segments.push(data_segment(
        "content_type",
        layout.content_type.value.clone(),
        "Spore content MIME type",
        content_type.clone(),
    ));
    let content_bytes = &data[layout.content.value.clone()];
    segments.push(data_segment(
        "content_length",
        layout.content.start..layout.content.value.start,
        "Molecule Bytes length word (u32 LE)",
        content_bytes.len().to_string(),
    ));
    segments.push(data_segment(
        "content",
        layout.content.value.clone(),
        "Spore binary payload",
        summarize_spore_content_human_value(&content_type, content_bytes),
    ));
    // An empty cluster id field is no cluster: it has no bytes to mark.
    if let Some(field) = &layout.cluster_id {
        let cluster = &data[field.value.clone()];
        segments.push(data_segment(
            "cluster_id_length",
            field.start..field.value.start,
            "Molecule optional Bytes length word (u32 LE)",
            cluster.len().to_string(),
        ));
        segments.push(data_segment(
            "cluster_id",
            field.value.clone(),
            "Cluster id bytes",
            format!("0x{}", hex::encode(cluster)),
        ));
    }
    segments.extend(appended_field_segments(&layout.fields, 3));
    Ok(CellDeterministicDecode {
        kind: "spore_cell".to_string(),
        summary: format!(
            "Spore molecule layout detected (content_type={}, content_bytes={})",
            content_type,
            content_bytes.len()
        ),
        segments,
    })
}

fn data_segment(
    label: &str,
    range: std::ops::Range<usize>,
    meaning: &str,
    value: String,
) -> CellDataSegment {
    CellDataSegment {
        label: label.to_string(),
        start: range.start as i32,
        end: range.end as i32,
        meaning: meaning.to_string(),
        human_value: value,
    }
}

/// A molecule table's header as segments: its total size, then one offset
/// per field (`labels` / `meanings` for the fields its schema names, a
/// general label for a field a compatible table appends).
fn table_header_segments(
    total_size: usize,
    fields: &[std::ops::Range<usize>],
    meanings: &[&str],
    labels: &[&str],
) -> Vec<CellDataSegment> {
    let mut segments = vec![data_segment(
        "total_size",
        0..4,
        "Molecule table total size (u32 LE)",
        total_size.to_string(),
    )];
    for (index, field) in fields.iter().enumerate() {
        let at = 4 + 4 * index;
        let (label, meaning) = match (labels.get(index), meanings.get(index)) {
            (Some(label), Some(meaning)) => (label.to_string(), meaning.to_string()),
            _ => (
                format!("offset_field_{index}"),
                format!("Offset to field {index}, appended to the table"),
            ),
        };
        segments.push(data_segment(
            &label,
            at..at + 4,
            &meaning,
            field.start.to_string(),
        ));
    }
    segments
}

/// The fields from `first` on of a compatible table: appended to the schema,
/// read by no contract version. An empty one has no bytes to mark.
fn appended_field_segments(
    fields: &[std::ops::Range<usize>],
    first: usize,
) -> Vec<CellDataSegment> {
    fields
        .iter()
        .enumerate()
        .skip(first)
        .filter(|(_, field)| !field.is_empty())
        .map(|(index, field)| {
            data_segment(
                &format!("field_{index}"),
                field.clone(),
                "A field appended to the table; the contracts do not read it",
                format!("{} bytes", field.len()),
            )
        })
        .collect()
}

fn summarize_spore_content_human_value(content_type: &str, content: &[u8]) -> String {
    let normalized = content_type.trim().to_ascii_lowercase();
    let text_like = normalized.starts_with("text/")
        || normalized.contains("json")
        || normalized.contains("xml")
        || normalized.contains("javascript")
        || normalized.contains("dob/");

    if text_like {
        if let Some(text) = parse_readable_utf8(content) {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return format!(
                    "{} ({} bytes)",
                    truncate_for_preview(trimmed, 120),
                    content.len()
                );
            }
        }
    }

    format!("{} bytes", content.len())
}

fn maybe_parse_cluster_decode(
    network: ckbadger_indexer::parser::registry::Network,
    info: &ckbadger_store::PositionedCellInfo,
    data: &[u8],
) -> Option<CellDeterministicDecode> {
    use ckbadger_indexer::parser::spore::SporeParser;
    let type_code_hash = info.type_code_hash.as_ref()?;
    let type_hash_type = info.type_hash_type?;
    if !is_cluster_type_code_hash(network, type_code_hash, type_hash_type) {
        return None;
    }
    // The fields where the one read reads a `ClusterData` (re-sync round C,
    // round 2, R3: as the Cluster contracts read it).
    let layout = SporeParser::cluster_data_layout(data)?;
    let mut segments = table_header_segments(
        layout.total_size,
        &layout.fields,
        &[
            "Offset to cluster name bytes",
            "Offset to cluster description bytes",
            "Offset to optional mutant id bytes",
        ],
        &["offset_name", "offset_description", "offset_mutant_id"],
    );
    segments.push(data_segment(
        "name",
        layout.name.value.clone(),
        "Cluster name",
        String::from_utf8_lossy(&data[layout.name.value.clone()]).replace('\0', ""),
    ));
    segments.push(data_segment(
        "description",
        layout.description.value.clone(),
        "Cluster description",
        String::from_utf8_lossy(&data[layout.description.value.clone()]).replace('\0', ""),
    ));
    if let Some(mutant) = &layout.mutant_id {
        segments.push(data_segment(
            "mutant_id",
            mutant.value.clone(),
            "Mutant id bytes",
            format!("0x{}", hex::encode(&data[mutant.value.clone()])),
        ));
    }
    segments.extend(appended_field_segments(&layout.fields, 3));
    Some(CellDeterministicDecode {
        kind: "spore_cluster_cell".to_string(),
        summary: "Spore cluster molecule layout detected".to_string(),
        segments,
    })
}

fn read_u16_text_field(data: &[u8], offset: usize) -> Option<(usize, usize, String, usize)> {
    if offset + 2 > data.len() {
        return None;
    }
    let len = u16::from_be_bytes(data[offset..offset + 2].try_into().ok()?) as usize;
    let value_start = offset + 2;
    let value_end = value_start.checked_add(len)?;
    if len == 0 || value_end > data.len() {
        return None;
    }
    let value = String::from_utf8_lossy(&data[value_start..value_end]).replace('\0', "");
    Some((value_start, value_end, value, value_end))
}

fn maybe_parse_mnft_decode(
    network: ckbadger_indexer::parser::registry::Network,
    info: &ckbadger_store::PositionedCellInfo,
    data: &[u8],
) -> Option<CellDeterministicDecode> {
    let type_code_hash = info.type_code_hash.as_ref()?;
    let type_hash_type = info.type_hash_type?;

    if is_mnft_issuer_type_code_hash(network, type_code_hash, type_hash_type) {
        if data.len() < 9 {
            return None;
        }
        let version = data[0];
        let class_count = u32::from_be_bytes(data[1..5].try_into().ok()?);
        let set_count = u32::from_be_bytes(data[5..9].try_into().ok()?);

        let mut segments = vec![
            CellDataSegment {
                label: "version".to_string(),
                start: 0,
                end: 1,
                meaning: "mNFT issuer schema version".to_string(),
                human_value: version.to_string(),
            },
            CellDataSegment {
                label: "class_count".to_string(),
                start: 1,
                end: 5,
                meaning: "Number of classes under this issuer (u32 BE)".to_string(),
                human_value: class_count.to_string(),
            },
            CellDataSegment {
                label: "set_count".to_string(),
                start: 5,
                end: 9,
                meaning: "Number of sets under this issuer (u32 BE)".to_string(),
                human_value: set_count.to_string(),
            },
        ];

        if data.len() >= 11 {
            let info_size = u16::from_be_bytes(data[9..11].try_into().ok()?) as usize;
            segments.push(CellDataSegment {
                label: "info_size".to_string(),
                start: 9,
                end: 11,
                meaning: "Length of issuer metadata blob (u16 BE)".to_string(),
                human_value: info_size.to_string(),
            });
            let info_start = 11usize;
            let info_end = info_start.checked_add(info_size)?;
            if info_size > 0 && info_end <= data.len() {
                let info_value =
                    String::from_utf8_lossy(&data[info_start..info_end]).replace('\0', "");
                segments.push(CellDataSegment {
                    label: "info_blob".to_string(),
                    start: info_start as i32,
                    end: info_end as i32,
                    meaning: "Issuer metadata payload".to_string(),
                    human_value: info_value.chars().take(120).collect(),
                });
            }
        }

        if let Some(last_end) = segments.last().map(|s| s.end as usize) {
            if data.len() > last_end {
                segments.push(CellDataSegment {
                    label: "trailing_payload".to_string(),
                    start: last_end as i32,
                    end: data.len() as i32,
                    meaning: "Trailing bytes after parsed issuer fields".to_string(),
                    human_value: format!("{} bytes", data.len() - last_end),
                });
            }
        }

        return Some(CellDeterministicDecode {
            kind: "mnft_issuer_cell".to_string(),
            summary: "mNFT issuer layout detected".to_string(),
            segments,
        });
    }

    if is_mnft_class_type_code_hash(network, type_code_hash, type_hash_type) {
        if data.len() < 10 {
            return None;
        }
        let version = data[0];
        let total = u32::from_be_bytes(data[1..5].try_into().ok()?);
        let issued = u32::from_be_bytes(data[5..9].try_into().ok()?);
        let configure = data[9];

        let mut segments = vec![
            CellDataSegment {
                label: "version".to_string(),
                start: 0,
                end: 1,
                meaning: "mNFT class schema version".to_string(),
                human_value: version.to_string(),
            },
            CellDataSegment {
                label: "total".to_string(),
                start: 1,
                end: 5,
                meaning: "Class max supply (u32 BE)".to_string(),
                human_value: total.to_string(),
            },
            CellDataSegment {
                label: "issued".to_string(),
                start: 5,
                end: 9,
                meaning: "Class issued count (u32 BE)".to_string(),
                human_value: issued.to_string(),
            },
            CellDataSegment {
                label: "configure".to_string(),
                start: 9,
                end: 10,
                meaning: "Class configure flags".to_string(),
                human_value: format!("0x{:02x}", configure),
            },
        ];

        let mut offset = 10usize;
        if let Some((start, end, value, next)) = read_u16_text_field(data, offset) {
            segments.push(CellDataSegment {
                label: "name".to_string(),
                start: start as i32,
                end: end as i32,
                meaning: "Class name".to_string(),
                human_value: value,
            });
            offset = next;
        } else {
            return Some(CellDeterministicDecode {
                kind: "mnft_class_cell".to_string(),
                summary: "mNFT class header parsed; text fields unavailable".to_string(),
                segments,
            });
        }

        if let Some((start, end, value, next)) = read_u16_text_field(data, offset) {
            segments.push(CellDataSegment {
                label: "description".to_string(),
                start: start as i32,
                end: end as i32,
                meaning: "Class description".to_string(),
                human_value: value,
            });
            offset = next;
        } else {
            return Some(CellDeterministicDecode {
                kind: "mnft_class_cell".to_string(),
                summary: "mNFT class parsed up to name/description boundary".to_string(),
                segments,
            });
        }

        if let Some((start, end, value, next)) = read_u16_text_field(data, offset) {
            segments.push(CellDataSegment {
                label: "renderer".to_string(),
                start: start as i32,
                end: end as i32,
                meaning: "Class renderer descriptor".to_string(),
                human_value: value,
            });
            offset = next;
        }

        if data.len() > offset {
            segments.push(CellDataSegment {
                label: "trailing_payload".to_string(),
                start: offset as i32,
                end: data.len() as i32,
                meaning: "Trailing bytes after parsed class fields".to_string(),
                human_value: format!("{} bytes", data.len() - offset),
            });
        }

        return Some(CellDeterministicDecode {
            kind: "mnft_class_cell".to_string(),
            summary: "mNFT class layout detected".to_string(),
            segments,
        });
    }

    if is_mnft_token_type_code_hash(network, type_code_hash, type_hash_type) {
        if data.len() < 11 {
            return None;
        }
        let version = data[0];
        let characteristic = &data[1..9];
        let configure = data[9];
        let state = data[10];

        let mut segments = vec![
            CellDataSegment {
                label: "version".to_string(),
                start: 0,
                end: 1,
                meaning: "mNFT token schema version".to_string(),
                human_value: version.to_string(),
            },
            CellDataSegment {
                label: "characteristic".to_string(),
                start: 1,
                end: 9,
                meaning: "8-byte token characteristic field".to_string(),
                human_value: format!("0x{}", hex::encode(characteristic)),
            },
            CellDataSegment {
                label: "configure".to_string(),
                start: 9,
                end: 10,
                meaning: "Token configure flags".to_string(),
                human_value: format!("0x{:02x}", configure),
            },
            CellDataSegment {
                label: "state".to_string(),
                start: 10,
                end: 11,
                meaning: "Token state flags".to_string(),
                human_value: format!("0x{:02x}", state),
            },
        ];

        if data.len() > 11 {
            segments.push(CellDataSegment {
                label: "trailing_payload".to_string(),
                start: 11,
                end: data.len() as i32,
                meaning: "Trailing bytes after parsed token fields".to_string(),
                human_value: format!("{} bytes", data.len() - 11),
            });
        }

        return Some(CellDeterministicDecode {
            kind: "mnft_token_cell".to_string(),
            summary: "mNFT token layout detected".to_string(),
            segments,
        });
    }

    None
}

/// The data decode of a Nervos DAO cell; `None` for a cell of another type.
/// The indexer's one rule (`DaoParser::phase`) decides it: a deposit, a
/// withdraw request, or a cell in no DAO lifecycle (`dao_unspendable_cell`,
/// data of any other length, lane X7).
fn maybe_parse_dao_decode(
    network: ckbadger_indexer::parser::registry::Network,
    info: &ckbadger_store::PositionedCellInfo,
    data: &[u8],
) -> anyhow::Result<Option<CellDeterministicDecode>> {
    let (Some(type_code_hash), Some(type_hash_type)) =
        (info.type_code_hash.as_ref(), info.type_hash_type)
    else {
        return Ok(None);
    };
    if !is_dao_type_code_hash(network, type_code_hash, type_hash_type) {
        return Ok(None);
    }
    // A deposit's and a withdraw request's data is ONE field, so it is one
    // segment: the deposit block number, which a deposit cell holds as 0.
    use ckbadger_indexer::parser::dao::{DaoParser, DaoPhase};
    let deposit_block_number = |meaning: &str, human_value: String| CellDataSegment {
        label: "deposit_block_number".to_string(),
        start: 0,
        end: 8,
        meaning: meaning.to_string(),
        human_value,
    };
    Ok(Some(match DaoParser::phase(data) {
        DaoPhase::Deposit => CellDeterministicDecode {
            kind: "dao_deposit_cell".to_string(),
            summary: "DAO deposit cell detected (8-byte zero data)".to_string(),
            segments: vec![deposit_block_number(
                "The block of the deposit a withdraw request withdraws (u64 LE); a deposit cell holds 0",
                "0 = still deposited".to_string(),
            )],
        },
        DaoPhase::Withdrawing {
            deposit_block: block,
        } => CellDeterministicDecode {
            kind: "dao_withdraw_request_cell".to_string(),
            summary: format!("DAO withdraw-request cell detected (deposit_block_number={block})"),
            segments: vec![deposit_block_number(
                "The block of the deposit this request withdraws (u64 LE)",
                block.to_string(),
            )],
        },
        DaoPhase::Unspendable { data_len } => CellDeterministicDecode {
            kind: "dao_unspendable_cell".to_string(),
            summary: format!(
                "Nervos DAO type, neither a deposit nor a withdrawal request: {data_len} {} of \
                 data, where a deposit and a withdrawing cell hold 8 (RFC 0023); the Nervos DAO \
                 script will not spend it",
                bytes_word(data_len)
            ),
            segments: if data_len == 0 {
                Vec::new()
            } else {
                let end = i32::try_from(data_len).map_err(|_| {
                    anyhow::anyhow!(
                        "Nervos DAO cell on {network}, created in block {}: {data_len} bytes of \
                         data exceed a segment's range",
                        info.created_at_block
                    )
                })?;
                vec![CellDataSegment {
                    label: "data".to_string(),
                    start: 0,
                    end,
                    meaning: "Not the 8 bytes of a deposit or a withdrawing cell: the cell is in \
                              no Nervos DAO lifecycle"
                        .to_string(),
                    human_value: if data.iter().all(|byte| *byte == 0) {
                        format!("{data_len} zero {}", bytes_word(data_len))
                    } else {
                        format!("{data_len} {}", bytes_word(data_len))
                    },
                }]
            },
        },
    }))
}

/// "byte" for one, "bytes" for any other count (0 included): the noun of a
/// Nervos DAO-typed cell's data length in its decode (code review
/// 2026-12-04, U1: a one-byte cell read "1 zero bytes").
fn bytes_word(count: usize) -> &'static str {
    if count == 1 {
        "byte"
    } else {
        "bytes"
    }
}

fn detect_udt_standard_from_code_hash(
    network: ckbadger_indexer::parser::registry::Network,
    code_hash: &[u8],
    hash_type: i16,
) -> Option<&'static str> {
    ckbadger_indexer::parser::udt::UdtParser::is_udt_code_hash_bytes(network, code_hash, hash_type)
        .map(|standard| standard.as_str())
}

fn maybe_parse_udt_decode(
    network: ckbadger_indexer::parser::registry::Network,
    info: &ckbadger_store::PositionedCellInfo,
    data: &[u8],
) -> Option<CellDeterministicDecode> {
    let type_code_hash = info.type_code_hash.as_ref()?;
    let type_hash_type = info.type_hash_type?;
    let standard = detect_udt_standard_from_code_hash(network, type_code_hash, type_hash_type)?;
    // The one amount rule; data too short for it has no decode here and is
    // described as `dataAnalysis.token.noAmountReason` (lane B, B3).
    let amount = ckbadger_indexer::parser::udt::UdtParser::parse_amount(data)?;
    let mut segments = vec![CellDataSegment {
        label: "amount".to_string(),
        start: 0,
        end: 16,
        meaning: format!("{} amount in little-endian u128", standard.to_uppercase()),
        human_value: amount.to_string(),
    }];

    if data.len() > 16 {
        segments.push(CellDataSegment {
            label: "extension_data".to_string(),
            start: 16,
            end: data.len() as i32,
            meaning: "Additional payload bytes beyond canonical UDT amount".to_string(),
            human_value: format!("{} bytes", data.len() - 16),
        });
    }

    Some(CellDeterministicDecode {
        kind: "udt_amount".to_string(),
        summary: format!(
            "{} cell data starts with amount={} (u128 LE)",
            standard.to_uppercase(),
            amount
        ),
        segments,
    })
}

/// Layer-0 decode of a `.bit` AccountCell:
/// `account_hash(32) ‖ account_id(20) ‖ next_account_id(20) ‖ expired_at(u64 LE) ‖ account`,
/// where on an account's cell the tail is its name (`casinox.bit`).
///
/// Whether the cell names an account is the indexer's one rule
/// (`DotbitParser::parse_account_id_from_data`), which reads the fields
/// before the tail and never the tail: an account's name comes from the DAS
/// witness. So the tail is read as a name only on a cell that names an
/// account and only when it is UTF-8. Otherwise no segment covers it (the
/// byte map shows it as bytes no decode labels) and the summary says why:
/// the cell names no account (the DAS root AccountCell), or the bytes are
/// not UTF-8. Neither is an error: the indexer keeps both cells, the first
/// as no account, the second as the account its id names.
fn maybe_parse_dotbit_decode(
    network: ckbadger_indexer::parser::registry::Network,
    info: &ckbadger_store::PositionedCellInfo,
    data: &[u8],
) -> Option<CellDeterministicDecode> {
    let type_code_hash = info.type_code_hash.as_ref()?;
    let type_hash_type = info.type_hash_type?;
    if !is_dotbit_account_type_code_hash(network, type_code_hash, type_hash_type) {
        return None;
    }
    if data.len() < 52 {
        return None;
    }
    let names_account = ckbadger_indexer::parser::dotbit::DotbitParser::parse_account_id_from_data(
        network,
        type_code_hash,
        type_hash_type,
        data,
    )
    .is_some();

    let mut segments = Vec::new();
    segments.push(CellDataSegment {
        label: "account_hash".to_string(),
        start: 0,
        end: 32,
        meaning: "DAS account hash prefix".to_string(),
        human_value: format!("0x{}", hex::encode(&data[0..32])),
    });
    segments.push(CellDataSegment {
        label: "account_id".to_string(),
        start: 32,
        end: 52,
        meaning: "Unique 20-byte DAS account id".to_string(),
        human_value: format!("0x{}", hex::encode(&data[32..52])),
    });

    if data.len() >= 72 {
        let next_id = &data[52..72];
        let is_zero = next_id.iter().all(|b| *b == 0);
        segments.push(CellDataSegment {
            label: "next_account_id".to_string(),
            start: 52,
            end: 72,
            meaning: "Linked-list pointer to next account".to_string(),
            human_value: if is_zero {
                "none".to_string()
            } else {
                format!("0x{}", hex::encode(next_id))
            },
        });
    }

    if data.len() >= 80 {
        let expired_at = u64::from_le_bytes(
            data[72..80]
                .try_into()
                .expect("data length already checked as at least 80 bytes"),
        );
        let expired_at_str = if let Ok(expired_i64) = i64::try_from(expired_at) {
            chrono::DateTime::from_timestamp(expired_i64, 0)
                .map(|dt| dt.to_rfc3339())
                .unwrap_or_else(|| format!("unix:{}", expired_at))
        } else {
            format!("unix:{}", expired_at)
        };
        segments.push(CellDataSegment {
            label: "expired_at".to_string(),
            start: 72,
            end: 80,
            meaning: "Account expiration timestamp (seconds)".to_string(),
            human_value: expired_at_str,
        });
    }

    let mut summary = "DAS account cell layout detected from type script".to_string();
    let tail = data.get(80..).filter(|tail| !tail.is_empty());
    let tail_bytes = |tail: &[u8]| match tail.len() {
        1 => "its 1 byte after expired_at is".to_string(),
        n => format!("its {n} bytes after expired_at are"),
    };
    if !names_account {
        // At least 52 bytes and no account: the rule found the id all zero.
        summary.push_str("; its account id is all zero, so it names no account");
        if let Some(tail) = tail {
            summary.push_str(&format!(
                ", and {} not read as an account name",
                tail_bytes(tail)
            ));
        }
    } else if let Some(tail) = tail {
        match std::str::from_utf8(tail) {
            Ok(account) => segments.push(CellDataSegment {
                label: "account".to_string(),
                start: 80,
                end: data.len() as i32,
                meaning: "DAS account name (UTF-8, includes .bit suffix)".to_string(),
                human_value: account.to_string(),
            }),
            Err(_) => summary.push_str(&format!(
                "; {} not UTF-8 and not read as an account name",
                tail_bytes(tail)
            )),
        }
    }

    Some(CellDeterministicDecode {
        kind: "dotbit_account".to_string(),
        summary,
        segments,
    })
}

/// Layer-0 decode of a `.cell` name cell or the ring root the protocol's one
/// read reads (re-sync round C): the values are the read's name and the
/// segment offsets the parser's own field ranges — no second offset table
/// here. A Cells Account cell the read cannot read is an ordinary cell and
/// gets no `.cell` decode (its caller asks the read).
fn dotcell_decode(
    info: &ckbadger_store::PositionedCellInfo,
    data: &[u8],
    name: &ckbadger_store::types::DotCellNameData,
) -> anyhow::Result<Option<CellDeterministicDecode>> {
    use ckbadger_indexer::parser::dotcell::{
        DotCellLayout, DOTCELL_FIRST_BYTE_RANGE, DOTCELL_ZERO_ID,
    };

    // The parser's ONE table of the name's layout (store layout 15, lane
    // "protocol drift", V): every first byte the read reads (0x03, 0x04,
    // 0x83, 0x84) has its byte map; the owner and manager segments span the
    // width the layout stores.
    let layout = DotCellLayout::of_first_byte(name.first_byte).ok_or_else(|| {
        anyhow::anyhow!(
            ".cell name read with first byte 0x{:02x}, no layout the read knows",
            name.first_byte
        )
    })?;
    let table = layout.table();

    let hex = |bytes: &[u8]| format!("0x{}", hex::encode(bytes));
    let segment = |label: &str,
                   range: std::ops::Range<usize>,
                   meaning: &str,
                   human_value: String| CellDataSegment {
        label: label.to_string(),
        start: range.start as i32,
        end: range.end as i32,
        meaning: meaning.to_string(),
        human_value,
    };

    // A u40 always fits in i64 and in chrono's range; either failing means
    // the parser handed back something that is not a u40.
    let expired_at = i64::try_from(name.expired_at)
        .ok()
        .and_then(|secs| chrono::DateTime::from_timestamp(secs, 0))
        .ok_or_else(|| {
            anyhow::anyhow!(
                "dotcell expiry {} is not a representable u40 timestamp",
                name.expired_at
            )
        })?
        .to_rfc3339();
    let next_id = if name.next_id == DOTCELL_ZERO_ID {
        "end of ring".to_string()
    } else {
        hex(&name.next_id)
    };
    let owner = hex(name.owner.as_bytes());
    // The owner and manager segments by the width the layout stores them.
    let (owner_label, owner_meaning, manager_label, manager_meaning) = match layout {
        DotCellLayout::Three => (
            "owner_hash20",
            "Owner: first 20 bytes of the owner's lock script hash",
            "manager_hash20",
            "Manager: first 20 bytes of the manager's lock script hash",
        ),
        DotCellLayout::Four => (
            "owner_lock_hash",
            "Owner: the owner's lock script hash",
            "manager_lock_hash",
            "Manager: the manager's lock script hash",
        ),
    };
    let manager = if name.manager == name.owner {
        format!("{} (same as owner)", hex(name.manager.as_bytes()))
    } else {
        format!("{} (delegated)", hex(name.manager.as_bytes()))
    };
    let label = if name.is_root() {
        "(empty)".to_string()
    } else {
        let mut value = format!("{}.cell · id {}", name.label, hex(&name.id));
        if let Some(parent) = name.parent_label() {
            value.push_str(&format!(" · sub-name of {parent}.cell"));
        }
        value
    };

    let segments = vec![
        segment(
            "first_byte",
            DOTCELL_FIRST_BYTE_RANGE,
            "First byte: its low seven bits are the data layout; its high bit is kept as the \
             chain has it",
            format!(
                "0x{:02x}: layout {}, high bit {}",
                name.first_byte,
                name.layout(),
                u8::from(name.first_byte_high_bit())
            ),
        ),
        segment(
            "records_hash",
            table.records_hash.clone(),
            "blake2b of the records payload, carried in WitnessArgs.output_type of the \
             creating transaction's witness at this output index",
            hex(&name.records_hash),
        ),
        segment(
            "next_id",
            table.next_id.clone(),
            "Next name id in the ordered uniqueness ring (zero = end of ring)",
            next_id.clone(),
        ),
        segment(
            "expired_at",
            table.expiry.clone(),
            "Expiry, unix seconds (u40 little-endian)",
            format!("{expired_at} (unix {})", name.expired_at),
        ),
        segment(
            owner_label,
            table.owner.clone(),
            owner_meaning,
            owner.clone(),
        ),
        segment(
            manager_label,
            table.manager.clone(),
            manager_meaning,
            manager,
        ),
        segment(
            "label",
            table.header_len..data.len(),
            "Name label, UTF-8 (empty only on the ring root); id = blake2b(label)[..20]",
            label,
        ),
    ];

    if name.is_root() {
        let namespace = info.type_args.as_deref().ok_or_else(|| {
            anyhow::anyhow!("dotcell ring root has a type code_hash but no stored type args")
        })?;
        return Ok(Some(CellDeterministicDecode {
            kind: "dotcell_ring_root".to_string(),
            summary: format!(
                ".cell ring root of namespace {}; first name id: {next_id}",
                hex(namespace)
            ),
            segments,
        }));
    }
    Ok(Some(CellDeterministicDecode {
        kind: "dotcell_name".to_string(),
        summary: format!(
            "{}.cell name cell (layout v{}); owner {owner}; expires {expired_at}; records are in \
             the creating transaction's witness at this output index",
            name.label,
            name.layout()
        ),
        segments,
    }))
}

fn maybe_parse_dep_group_decode(data: &[u8]) -> Option<CellDeterministicDecode> {
    let items = parse_dep_group(data).items?;

    // The byte map of the decoded `OutPointVec`: a 4-byte count, then 36
    // bytes per member (32-byte tx hash, 4-byte index).
    let count = items.len();
    let mut segments = Vec::new();
    segments.push(CellDataSegment {
        label: "count".to_string(),
        start: 0,
        end: 4,
        meaning: "Number of outpoints in dep group".to_string(),
        human_value: count.to_string(),
    });

    for (idx, item) in items.iter().enumerate() {
        let base = 4 + idx * 36;
        segments.push(CellDataSegment {
            label: format!("outpoint[{}].tx_hash", idx),
            start: base as i32,
            end: (base + 32) as i32,
            meaning: "Referenced transaction hash".to_string(),
            human_value: item.tx_hash.clone(),
        });
        segments.push(CellDataSegment {
            label: format!("outpoint[{}].output_index", idx),
            start: (base + 32) as i32,
            end: (base + 36) as i32,
            meaning: "Referenced output index (u32 LE)".to_string(),
            human_value: item.output_index.to_string(),
        });
    }

    Some(CellDeterministicDecode {
        kind: "dep_group_out_point_vec".to_string(),
        summary: format!(
            "Dep group OutPointVec with {} item(s); decoded {} item(s) from available bytes",
            count, count
        ),
        segments,
    })
}

fn parse_printable_utf8(data: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(data).ok()?;
    if text
        .chars()
        .all(|c| c.is_ascii_graphic() || c.is_ascii_whitespace())
    {
        return Some(text.to_string());
    }
    None
}

fn parse_readable_utf8(data: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(data).ok()?;
    if text
        .chars()
        .all(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
    {
        return Some(text.to_string());
    }
    None
}

fn truncate_for_preview(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }

    let mut out: String = text.chars().take(max_chars).collect();
    out.push_str("...");
    out
}

fn parse_molecule_table_shape(data: &[u8]) -> Option<(usize, usize)> {
    if data.len() < 8 {
        return None;
    }

    let total_size = u32::from_le_bytes(data[0..4].try_into().ok()?) as usize;
    if total_size != data.len() {
        return None;
    }

    let first_offset = u32::from_le_bytes(data[4..8].try_into().ok()?) as usize;
    if !(8..=total_size).contains(&first_offset) || first_offset % 4 != 0 {
        return None;
    }

    let field_count = first_offset / 4;
    if !(2..=256).contains(&field_count) {
        return None;
    }

    if data.len() < field_count * 4 {
        return None;
    }

    let mut prev = first_offset;
    for i in 2..field_count {
        let offset = u32::from_le_bytes(data[i * 4..i * 4 + 4].try_into().ok()?) as usize;
        if offset < prev || offset > total_size || offset % 4 != 0 {
            return None;
        }
        prev = offset;
    }

    Some((field_count, total_size))
}

fn build_heuristic_guesses(data: &[u8]) -> Vec<CellDataGuess> {
    if data.is_empty() {
        return Vec::new();
    }

    let mut guesses = Vec::new();

    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        guesses.push(CellDataGuess {
            kind: "magic_number".to_string(),
            confidence: "high".to_string(),
            reason: "PNG signature matched (89 50 4E 47 0D 0A 1A 0A)".to_string(),
            mime_type: Some("image/png".to_string()),
            human_value: None,
        });
    } else if data.len() >= 3 && data[0] == 0xFF && data[1] == 0xD8 && data[2] == 0xFF {
        guesses.push(CellDataGuess {
            kind: "magic_number".to_string(),
            confidence: "high".to_string(),
            reason: "JPEG SOI marker matched (FF D8 FF)".to_string(),
            mime_type: Some("image/jpeg".to_string()),
            human_value: None,
        });
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        guesses.push(CellDataGuess {
            kind: "magic_number".to_string(),
            confidence: "high".to_string(),
            reason: "GIF header matched".to_string(),
            mime_type: Some("image/gif".to_string()),
            human_value: None,
        });
    } else if data.starts_with(b"%PDF-") {
        guesses.push(CellDataGuess {
            kind: "magic_number".to_string(),
            confidence: "high".to_string(),
            reason: "PDF header matched".to_string(),
            mime_type: Some("application/pdf".to_string()),
            human_value: None,
        });
    } else if ckbadger_store::keys::is_code_cell(data) {
        guesses.push(CellDataGuess {
            kind: "magic_number".to_string(),
            confidence: "high".to_string(),
            reason: "ELF binary header matched".to_string(),
            mime_type: Some("application/x-elf".to_string()),
            human_value: None,
        });
    } else if data.starts_with(b"\0asm") {
        guesses.push(CellDataGuess {
            kind: "magic_number".to_string(),
            confidence: "high".to_string(),
            reason: "WebAssembly binary header matched (00 61 73 6D)".to_string(),
            mime_type: Some("application/wasm".to_string()),
            human_value: None,
        });
    } else if data.len() >= 4
        && data[0] == 0x50
        && data[1] == 0x4B
        && data[2] == 0x03
        && data[3] == 0x04
    {
        guesses.push(CellDataGuess {
            kind: "magic_number".to_string(),
            confidence: "high".to_string(),
            reason: "ZIP local file header matched (PK\\x03\\x04)".to_string(),
            mime_type: Some("application/zip".to_string()),
            human_value: None,
        });
    } else if data.len() >= 2 && data[0] == 0x1F && data[1] == 0x8B {
        guesses.push(CellDataGuess {
            kind: "magic_number".to_string(),
            confidence: "high".to_string(),
            reason: "GZIP header matched (1F 8B)".to_string(),
            mime_type: Some("application/gzip".to_string()),
            human_value: None,
        });
    }

    if data.iter().all(|b| *b == 0) {
        guesses.push(CellDataGuess {
            kind: "zero_pattern".to_string(),
            confidence: "high".to_string(),
            reason: "Payload is entirely zero bytes".to_string(),
            mime_type: None,
            human_value: Some(format!("{} zero bytes", data.len())),
        });
    }

    if let Some((field_count, total_size)) = parse_molecule_table_shape(data) {
        guesses.push(CellDataGuess {
            kind: "structure_pattern".to_string(),
            confidence: "medium".to_string(),
            reason: "Looks like Molecule table layout (LE total size + monotonic offsets)"
                .to_string(),
            mime_type: Some("application/x-molecule-table".to_string()),
            human_value: Some(format!(
                "total_size={} bytes, fields={}",
                total_size, field_count
            )),
        });
    }

    if data.len() == 4 {
        let value = u32::from_le_bytes(
            data.try_into()
                .expect("data length already checked as exactly 4 bytes"),
        );
        guesses.push(CellDataGuess {
            kind: "numeric_pattern".to_string(),
            confidence: "medium".to_string(),
            reason: "Payload length is exactly 4 bytes (common u32 LE encoding)".to_string(),
            mime_type: None,
            human_value: Some(value.to_string()),
        });
    }

    if data.len() == 8 {
        let value = u64::from_le_bytes(
            data.try_into()
                .expect("data length already checked as exactly 8 bytes"),
        );
        guesses.push(CellDataGuess {
            kind: "numeric_pattern".to_string(),
            confidence: "medium".to_string(),
            reason: "Payload length is exactly 8 bytes (common u64 LE encoding)".to_string(),
            mime_type: None,
            human_value: Some(value.to_string()),
        });
    }

    if data.len() == 16 {
        let value = u128::from_le_bytes(
            data.try_into()
                .expect("data length already checked as exactly 16 bytes"),
        );
        guesses.push(CellDataGuess {
            kind: "numeric_pattern".to_string(),
            confidence: "medium".to_string(),
            reason: "Payload length is exactly 16 bytes (common u128 LE encoding)".to_string(),
            mime_type: None,
            human_value: Some(value.to_string()),
        });
    }

    if let Some(text) = parse_printable_utf8(data) {
        let trimmed = text.trim();
        if (trimmed.starts_with('{') || trimmed.starts_with('['))
            && serde_json::from_str::<serde_json::Value>(trimmed).is_ok()
        {
            guesses.push(CellDataGuess {
                kind: "text_pattern".to_string(),
                confidence: "high".to_string(),
                reason: "UTF-8 payload parses as JSON".to_string(),
                mime_type: Some("application/json".to_string()),
                human_value: Some(trimmed.chars().take(120).collect()),
            });
        } else {
            let lower = trimmed.to_ascii_lowercase();
            if lower.starts_with("<svg") || (lower.starts_with("<?xml") && lower.contains("<svg")) {
                guesses.push(CellDataGuess {
                    kind: "text_pattern".to_string(),
                    confidence: "high".to_string(),
                    reason: "UTF-8 payload looks like SVG/XML markup".to_string(),
                    mime_type: Some("image/svg+xml".to_string()),
                    human_value: Some(truncate_for_preview(trimmed, 120)),
                });
            }

            if lower.starts_with("ipfs://")
                || lower.starts_with("https://")
                || lower.starts_with("http://")
                || lower.starts_with("did:ckb:")
                || lower.starts_with("ckb://")
            {
                guesses.push(CellDataGuess {
                    kind: "text_pattern".to_string(),
                    confidence: "medium".to_string(),
                    reason: "UTF-8 payload looks like a URI".to_string(),
                    mime_type: Some("text/uri-list".to_string()),
                    human_value: Some(truncate_for_preview(trimmed, 120)),
                });
            }

            guesses.push(CellDataGuess {
                kind: "text_pattern".to_string(),
                confidence: "medium".to_string(),
                reason: "Payload is printable UTF-8 text".to_string(),
                mime_type: Some("text/plain".to_string()),
                human_value: Some(truncate_for_preview(trimmed, 120)),
            });
        }
    }

    if guesses.is_empty() {
        guesses.push(CellDataGuess {
            kind: "binary_fallback".to_string(),
            confidence: "low".to_string(),
            reason: "No known signature matched; treated as opaque binary".to_string(),
            mime_type: Some("application/octet-stream".to_string()),
            human_value: Some(format!("{} bytes", data.len())),
        });
    }

    guesses
}

fn build_script_hint_guess(
    network: ckbadger_indexer::parser::registry::Network,
    info: &ckbadger_store::PositionedCellInfo,
    data: &[u8],
) -> Option<CellDataGuess> {
    let (Some(type_code_hash), Some(type_hash_type)) =
        (info.type_code_hash.as_ref(), info.type_hash_type)
    else {
        return build_lock_script_hint_guess(network, info, data);
    };

    // No Nervos DAO hint: a Nervos DAO cell always has its decode, or the
    // decode refuses its data (`maybe_parse_dao_decode`, the one rule), so
    // this is never reached for one (lane B7).
    let (label, expectation, confidence) = if is_spore_type_code_hash(
        network,
        type_code_hash,
        type_hash_type,
    ) {
        (
            "Spore",
            "expected Molecule table layout: [total_size, offsets, content_type, content, optional cluster_id]",
            "high",
        )
    } else if is_cluster_type_code_hash(network, type_code_hash, type_hash_type) {
        (
            "Spore Cluster",
            "expected Molecule table layout: [total_size, offsets, name, description, mutant_id]",
            "high",
        )
    } else if is_mnft_issuer_type_code_hash(network, type_code_hash, type_hash_type) {
        (
            "mNFT Issuer",
            "expected binary layout: version(1) + class_count(4) + set_count(4) + optional info blob",
            "medium",
        )
    } else if is_mnft_class_type_code_hash(network, type_code_hash, type_hash_type) {
        (
            "mNFT Class",
            "expected binary layout: version(1) + total(4) + issued(4) + configure(1) + vartext fields",
            "medium",
        )
    } else if is_mnft_token_type_code_hash(network, type_code_hash, type_hash_type) {
        (
            "mNFT Token",
            "expected binary layout: version(1) + characteristic(8) + configure(1) + state(1)",
            "medium",
        )
    } else if let Some(standard) =
        detect_udt_standard_from_code_hash(network, type_code_hash, type_hash_type)
    {
        let upper = standard.to_uppercase();
        return Some(CellDataGuess {
            kind: "script_hint".to_string(),
            confidence: if data.len() < 16 {
                "high".to_string()
            } else {
                "medium".to_string()
            },
            reason: format!(
                "Type script indicates {} but payload does not decode as canonical {} amount",
                upper, upper
            ),
            mime_type: None,
            human_value: Some(format!(
                "{}; observed length={} bytes",
                "expected first 16 bytes as little-endian u128 amount",
                data.len()
            )),
        });
    } else if is_dotbit_account_type_code_hash(network, type_code_hash, type_hash_type) {
        (
            "dotbit account",
            "expected at least 52 bytes: account_hash(32) + account_id(20)",
            "high",
        )
    } else if PROTOCOL_REGISTRY.is_on(
        network,
        type_code_hash,
        type_hash_type,
        ProtocolScript::DotCellAccount,
    ) {
        // Unreachable in practice: an undecodable Account cell is an error in
        // `maybe_parse_dotcell_decode`, never a hint. Kept so the family is
        // described completely.
        (
            "Cells Account (.cell name)",
            "expected 98-byte header (version, records hash, next id, u40 expiry, owner, manager) + UTF-8 label",
            "high",
        )
    } else if PROTOCOL_REGISTRY.is_on(
        network,
        type_code_hash,
        type_hash_type,
        ProtocolScript::DotCellPrice,
    ) {
        // A price cell is not decoded on this page; say what it is without
        // claiming its bytes are wrong.
        return Some(CellDataGuess {
            kind: "script_hint".to_string(),
            confidence: "medium".to_string(),
            reason: "Type script indicates Cells Price (.cell price cell); its payload is not decoded here"
                .to_string(),
            mime_type: None,
            human_value: Some(format!(
                "layout: version(u8) + factor_bps(u16 LE) + reserved(u16); observed length={} bytes",
                data.len()
            )),
        });
    } else {
        return build_lock_script_hint_guess(network, info, data);
    };

    Some(CellDataGuess {
        kind: "script_hint".to_string(),
        confidence: confidence.to_string(),
        reason: format!(
            "Type script indicates {} but payload does not match expected layout",
            label
        ),
        mime_type: None,
        human_value: Some(format!(
            "{}; observed length={} bytes",
            expectation,
            data.len()
        )),
    })
}

/// A hint from the LOCK script, for `.cell` cells whose type script does not
/// explain them: a Sale Lock offer cell, or an Account Lock cell that does
/// not carry the Account type.
fn build_lock_script_hint_guess(
    network: ckbadger_indexer::parser::registry::Network,
    info: &ckbadger_store::PositionedCellInfo,
    data: &[u8],
) -> Option<CellDataGuess> {
    let (reason, expectation) = match PROTOCOL_REGISTRY.protocol_on(network, &info.lock_code_hash, info.lock_hash_type) {
        Some(ProtocolScript::DotCellSaleLock) => (
            "Lock script indicates Cells Sale Lock (.cell offer cell); its payload is not decoded here",
            "lock args = seller_lock_hash(32) + price_shannons(u64 LE); data = molecule Script of the seller's payout lock",
        ),
        Some(ProtocolScript::DotCellAccountLock) => (
            "Lock script indicates Cells Account Lock but the type script is not Cells Account",
            "a Cells Account Lock cell is expected to carry the Cells Account type and a .cell name payload",
        ),
        _ => return None,
    };
    Some(CellDataGuess {
        kind: "script_hint".to_string(),
        confidence: "medium".to_string(),
        reason: reason.to_string(),
        mime_type: None,
        human_value: Some(format!(
            "{expectation}; observed length={} bytes",
            data.len()
        )),
    })
}

/// Layer-0 analysis of a cell's data. `read` is the protocol's one read of
/// the cell (`transaction_cells::read_cell`): a cell under an item
/// protocol's type script gets that protocol's decode exactly when the read
/// reads it as the item, and none when the read cannot (an ordinary cell, as
/// both sync paths index it: never an error, re-sync round C). The `.bit`
/// AccountCell decode is the exception: it states the bytes of an
/// AccountCell that names no account too, and says so (5332a1fc).
fn analyze_cell_data(
    network: ckbadger_indexer::parser::registry::Network,
    info: &ckbadger_store::PositionedCellInfo,
    data: &[u8],
    read: &ProtocolCellRead,
) -> anyhow::Result<CellDataAnalysis> {
    let deterministic = match read {
        ProtocolCellRead::Item(CellProtocolFacts::DotCell(facts)) => {
            dotcell_decode(info, data, &facts.name)?
        }
        ProtocolCellRead::Item(CellProtocolFacts::Spore(_)) => Some(spore_decode(data)?),
        ProtocolCellRead::Item(CellProtocolFacts::Cluster(_)) => {
            maybe_parse_cluster_decode(network, info, data)
        }
        ProtocolCellRead::Item(
            CellProtocolFacts::MnftIssuer(_)
            | CellProtocolFacts::MnftClass(_)
            | CellProtocolFacts::MnftToken(_),
        ) => maybe_parse_mnft_decode(network, info, data),
        // The rest: no item protocol's decode but the `.bit` AccountCell's;
        // a cell the read cannot read gets none of them.
        _ => match maybe_parse_dotbit_decode(network, info, data) {
            Some(decode) => Some(decode),
            // A Nervos DAO cell's decode (`?`: a datum past a segment's range).
            None => maybe_parse_dao_decode(network, info, data)?
                .or_else(|| maybe_parse_udt_decode(network, info, data))
                .or_else(|| {
                    if info.type_code_hash.is_none() {
                        maybe_parse_dep_group_decode(data)
                    } else {
                        None
                    }
                }),
        },
    };

    let mut heuristic_guesses = if deterministic.is_none() {
        build_heuristic_guesses(data)
    } else {
        Vec::new()
    };
    if deterministic.is_none() {
        if let Some(script_hint) = build_script_hint_guess(network, info, data) {
            heuristic_guesses.insert(0, script_hint);
        }
    }

    Ok(CellDataAnalysis {
        token: None,
        deterministic,
        heuristic_guesses,
    })
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/cells/live-summary", get(get_live_cell_summary))
        .route("/cells/live", get(list_live_cells))
        .route("/cells/by-script", get(list_cells_by_script))
        .route("/cells/{tx_hash}/{output_index}", get(get_cell))
        .route("/addresses/top", get(get_top_addresses))
        .route("/addresses/active", get(get_active_addresses))
        .route("/addresses/{addr}", get(get_address))
        .route(
            "/addresses/{addr}/transactions",
            get(get_address_transactions),
        )
        .route(
            "/addresses/prefix/{prefix}/transactions",
            get(get_prefix_transactions),
        )
        .route(
            "/addresses/{addr}/dotcell-names",
            get(get_address_dotcell_names),
        )
        .route("/addresses/{addr}/tokens", get(get_address_tokens))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveCellSummaryTipResponse {
    pub block: i64,
    pub hash: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveCellSummaryClassesResponse {
    /// The live cells in the Nervos DAO lifecycle: deposits and withdrawing
    /// cells.
    pub dao: u64,
    /// Every other live cell with a type script, a Nervos DAO-typed cell whose
    /// data is not 8 bytes (in no DAO lifecycle, lane X7) included.
    pub typed_non_dao: u64,
    /// The live cells without a type script.
    pub plain: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveCellSummaryResponse {
    pub tip: LiveCellSummaryTipResponse,
    pub live_cells: u64,
    pub classes: LiveCellSummaryClassesResponse,
    pub data_bearing: u64,
}

async fn get_live_cell_summary(
    State(state): State<Arc<AppState>>,
) -> ApiResult<LiveCellSummaryResponse> {
    let summary = state.store.get_live_cell_summary().map_err(|error| {
        ApiError::internal(format!("failed to read live-cell summary: {error}"))
    })?;
    let summary = match summary {
        Some(summary) => summary,
        None => {
            let initializing = || {
                ApiError::initializing(
                    "live-cell summary is unavailable while the indexer initializes or reconciles a reorg",
                )
            };
            let initialized = state
                .store
                .is_live_cell_summary_initialized()
                .map_err(|error| {
                    ApiError::internal(format!(
                        "failed to read live-cell summary initialization state: {error}"
                    ))
                })?;
            if !initialized {
                return Err(initializing());
            }
            let status = state.store.get_sync_status().map_err(|error| {
                ApiError::internal(format!(
                    "failed to read sync status for live-cell summary: {error}"
                ))
            })?;
            if status.deep_fork_detected || status.tip_block_hash.is_empty() {
                return Err(initializing());
            }
            return Err(ApiError::internal(format!(
                "initialized live-cell summary is missing outside reconciliation: tip_block={} tip_hash=0x{}",
                status.tip_block_number,
                hex::encode(status.tip_block_hash),
            )));
        }
    };
    let live_cells = summary.live_cells().map_err(|error| {
        ApiError::internal(format!("invalid persisted live-cell summary: {error}"))
    })?;

    ok(LiveCellSummaryResponse {
        tip: LiveCellSummaryTipResponse {
            block: summary.tip_block_number,
            hash: format!("0x{}", hex::encode(summary.tip_block_hash)),
        },
        live_cells,
        classes: LiveCellSummaryClassesResponse {
            dao: summary.dao,
            typed_non_dao: summary.typed_non_dao,
            plain: summary.plain,
        },
        data_bearing: summary.data_bearing,
    })
}

#[derive(Debug, Deserialize)]
pub struct ListCellsParams {
    #[serde(default = "default_limit")]
    limit: i64,
    lock_script_hash: Option<String>,
    type_script_hash: Option<String>,
    type_code_hash: Option<String>,
    cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ListCellsByScriptParams {
    #[serde(default = "default_limit")]
    limit: i64,
    code_hash: String,
    hash_type: String,
    #[serde(default = "default_script_kind")]
    script_kind: String,
    cursor: Option<String>,
    /// `asc` (default: oldest block first, the index's key order) or `desc`
    /// (newest block first: the same rows read backwards). Anything else is a
    /// 400, never silently read as the default.
    order: Option<String>,
}

fn default_script_kind() -> String {
    "both".to_string()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellResponse {
    pub tx_hash: String,
    pub output_index: i32,
    pub capacity: String,
    #[serde(rename = "commonKnowledgeSize")]
    pub occupied_capacity: String,
    pub common_knowledge_size_breakdown: OccupiedCapacityBreakdown,
    pub lock_script_hash: String,
    pub address: String,
    pub type_script_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub type_code_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub type_hash_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub type_protocol_name: Option<String>,
    /// The name of the code the lock's pair runs (`utils::ScriptNamer`),
    /// `null` when it runs no registered family's code. Set only on list rows
    /// ([`named_cell_response`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock_script_name: Option<Option<String>>,
    /// The lock's hash type where its named pair is not the registry's
    /// reference for its code, written beside the name; `null` otherwise.
    /// Set only on list rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock_script_name_by: Option<Option<String>>,
    /// The name of the code the type's pair runs, `null` when the cell has no
    /// type or it runs no registered family's code.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub type_script_name: Option<Option<String>>,
    /// The type's hash type where its named pair is not the registry's
    /// reference for its code; `null` otherwise. Set only on list rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub type_script_name_by: Option<Option<String>>,
    pub data_size: i32,
    pub created_at_block: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell_type: Option<String>,
    #[serde(
        rename = "virtualCommonKnowledgeSize",
        skip_serializing_if = "Option::is_none"
    )]
    pub virtual_used_capacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub udt_amount: Option<String>,
    /// `cells/by-script` only: which index enumerated this row (`lock` or
    /// `type`). In `script_kind=both` this is the phase of the composite
    /// cursor a client would build from this row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_script_kind: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DepGroupItem {
    pub tx_hash: String,
    pub output_index: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeCellScript {
    pub name: String,
    /// The pair's hash type where its named pair is not the registry's
    /// reference for this code, written beside the name; `None` otherwise.
    pub name_by: Option<String>,
    pub code_hash: String,
    pub hash_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deployment_type_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deployment_data_hash: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeCellReference {
    pub reference_hash: String,
    pub hash_type: String,
    pub lock_live_cells_count: i64,
    pub type_live_cells_count: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeCellEvidence {
    /// Identity of these exact bytes, independent of the publishing outpoint.
    pub version_hash: String,
    pub current_references: Vec<CodeCellReference>,
    pub upgrade_cohort: Vec<CodeCellUpgrade>,
    pub type_id_versions: Vec<CodeCellTypeIdVersion>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeCellTypeIdVersion {
    pub type_script_hash: String,
    pub ordinal: usize,
    pub version_hash: String,
    pub code_cell_tx_hash: String,
    pub code_cell_output_index: i32,
    pub observed_at_block: i64,
    pub reactivation: bool,
    pub this_binary: bool,
    /// Whether the registry lists this version for the Type ID's family (a
    /// registered Type ID's family is its registration's, an unregistered
    /// one's the version's own): listed AND a version of that family
    /// (`utils::is_registered_for_reference`, the one decision since lane X).
    /// `false` for a binary the chain delivered under the Type ID that the
    /// registry does not list, and for another family's binary
    /// (`otherFamily` says whose).
    pub registered: bool,
    /// The binary's family where it is another family's than the Type ID's
    /// (a registered Type ID running another family's binary: lane X's rule,
    /// `utils::other_family`), `null` otherwise: with it a `registered:
    /// false` entry tells another family's binary from one the registry
    /// lists nowhere.
    pub other_family: Option<crate::response::OtherFamilyResponse>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeCellUpgrade {
    pub previous_tx_hash: String,
    pub previous_output_index: u32,
    pub current_tx_hash: String,
    pub current_output_index: u32,
    pub type_script_hash: String,
    pub previous_version_hash: Option<String>,
    pub current_version_hash: String,
    pub binary_changed: Option<bool>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellSpendRequirement {
    pub kind: String,
    pub reference_hash: String,
    pub hash_type: String,
    /// Current chain candidate; never evidence of this cell's historical execution.
    pub resolution: String,
    pub version_hashes: Vec<String>,
    pub candidate_cells: Vec<CellSpendCandidate>,
    /// Consumed instances of the same version, separate from usable deps.
    pub historical_cells: Vec<CellSpendCandidate>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellSpendCandidate {
    pub tx_hash: String,
    pub output_index: i16,
    pub version_hash: String,
    pub live: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DaoInfo {
    pub is_dao_cell: bool,
    pub dao_status: String,
    pub deposit_block_number: i64,
    pub deposit_timestamp: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub withdraw_request_block: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub withdraw_request_timestamp: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub withdraw_block: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub withdraw_timestamp: Option<String>,
    /// The deposit's exact compensation in shannons, read as
    /// `compensation_state` says at `compensation_at_block`.
    pub compensation: String,
    pub compensation_ckb: String,
    pub compensation_state: DaoCompensationState,
    pub compensation_at_block: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub estimated_apc: Option<String>,
}

/// What a DAO cell's compensation figure is, one state per lifecycle status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DaoCompensationState {
    /// Deposited: unclaimed and still accruing, read at the tip.
    Accruing,
    /// Withdraw requested: unclaimed, fixed at the request block's AR.
    Frozen,
    /// Withdrawn: claimed by the completion, at its block.
    Claimed,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellDetailResponse {
    pub tx_hash: String,
    pub output_index: i32,
    pub capacity: String,
    #[serde(rename = "commonKnowledgeSize")]
    pub used_capacity: String,
    #[serde(rename = "commonKnowledgeSizeBreakdown")]
    pub used_capacity_breakdown: OccupiedCapacityBreakdown,
    #[serde(
        rename = "virtualCommonKnowledgeSize",
        skip_serializing_if = "Option::is_none"
    )]
    pub virtual_used_capacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell_type: Option<String>,
    /// The cell's protocol identity by its type script, from
    /// [`super::transaction_structure::cell_type`]: `plain`, `sudt`, `xudt`,
    /// `xudt_compatible`, a registry slug (`nervos-dao`, `spore`,
    /// `bit-account`, …) or `typed`.
    /// The `cellType` the transaction detail serves for this cell, as an
    /// output and as an input — save the genesis Satoshi output, whose
    /// `cellType` there is the burn marker served here as `cell_type`.
    /// Always present.
    pub type_cell_type: String,
    /// The token / object / identity / collection / file display of this
    /// cell, built by
    /// [`super::transaction_cells::from_parts`] as the transaction detail
    /// builds it for this cell; `null` when its type script has none.
    pub display: Option<super::transaction_cells::CellDisplay>,
    /// Set when the cell is under an item protocol's type script and the
    /// protocol's one read refused it (its `display` is then `null`: an
    /// ordinary cell, ruling A): the protocol and why, by code and in words,
    /// from the read the route runs, held to the store's record of it
    /// (`utils::unread::unreadable_cell`). `null` otherwise.
    pub unreadable: Option<crate::utils::unread::UnreadableCellResponse>,
    pub lock_script_hash: String,
    /// The cell's owner address: every lock has one.
    pub address: String,
    pub type_script_hash: Option<String>,
    pub data_size: i32,
    pub created_at_block: i64,
    pub created_timestamp: String,
    /// Epoch of the creating block, from its indexed header.
    pub created_epoch: CellEpochResponse,
    /// The data hash a script references for this cell's data (CKB's
    /// `CellOutput::calc_data_hash`: 32 zero bytes for empty data), from
    /// `LiveCellInfo::script_data_hash`; `None` only for a payload with data
    /// and no stored hash.
    pub data_hash: Option<String>,
    pub status: String,
    pub consumed_at_block: Option<i64>,
    pub consumed_by_tx: Option<String>,
    pub spent_timestamp: Option<String>,
    pub consuming_input_index: Option<u32>,
    pub lifetime_ms: Option<i64>,
    /// Age at the indexed chain tip, using monotonic chain time.
    pub live_age_ms: Option<i64>,
    pub live_age_at_block: Option<i64>,
    pub lock: ScriptResponse,
    #[serde(rename = "type")]
    pub type_script: Option<ScriptResponse>,
    /// Registry protocol slugs of `lock` / `type`; always present.
    pub protocol_script: CellProtocolScript,
    pub data: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_analysis: Option<CellDataAnalysis>,
    pub is_dep_group: bool,
    pub dep_group_items: Option<Vec<DepGroupItem>>,
    pub code_cell_of: Option<Vec<CodeCellScript>>,
    /// Canonical serialized CellOutput, with a nonoverlapping field map.
    pub cell_output_molecule: cell_anatomy::MoleculeCellOutput,
    /// The data read as an ELF file (absent when it has no ELF magic):
    /// `{status: "parsed", …layout}` or `{status: "unparsed", reason}`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elf: Option<cell_elf::CellElf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code_cell: Option<CodeCellEvidence>,
    pub current_spend_requirements: Vec<CellSpendRequirement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dao_info: Option<DaoInfo>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellEpochResponse {
    pub number: i64,
    pub index: i32,
    pub length: i32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OccupiedCapacityBreakdown {
    pub capacity_field_bytes: i64,
    pub lock_script_bytes: i64,
    pub type_script_bytes: i64,
    pub data_bytes: i64,
    pub total_bytes: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LockScriptInfo {
    pub code_hash: String,
    pub name: String,
    /// The lock's hash type where its named pair is not the registry's
    /// reference for its code, written beside the name; `None` otherwise.
    pub name_by: Option<String>,
    pub script_kind: Option<String>,
    pub deprecated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddressResponse {
    pub lock_script_hash: String,
    pub address: Option<String>,
    pub balance: String,
    #[serde(rename = "commonKnowledgeSize")]
    pub used_capacity: String,
    pub live_cells_count: i64,
    pub transactions_count: i64,
    pub recent_activities_count: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock_script: Option<ScriptResponse>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock_script_info: Option<LockScriptInfo>,
    /// What the address has pending in the node's tx pool, whatever a list
    /// filters; `null` when the mirror is disabled or unhealthy. Always
    /// computed per request — never served from the response cache.
    pub pending_summary: Option<crate::routes::address_pool::PendingSummaryResponse>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TopAddressResponse {
    pub lock_script_hash: String,
    pub balance: String,
    pub live_cells_count: i32,
    pub transactions_count: i64,
}

#[derive(Debug, Deserialize)]
pub struct TopAddressesParams {
    #[serde(default = "default_top_limit")]
    limit: i64,
}

fn default_top_limit() -> i64 {
    100
}

#[derive(Debug, Deserialize)]
pub struct ActiveAddressesParams {
    #[serde(default = "default_top_limit")]
    limit: i64,
    #[serde(default = "default_days")]
    days: i64,
}

fn default_days() -> i64 {
    7
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveAddressResponse {
    pub lock_script_hash: String,
    pub balance: String,
    pub live_cells_count: i32,
    pub transactions_count: i64,
    pub last_activity_block: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddressTransactionResponse {
    pub tx_hash: String,
    /// Null for a transaction still in the node's tx pool: it has no block yet.
    pub block_number: Option<i64>,
    pub tx_type: String,
    pub capacity_change: String,
    /// Block time. Null for a tx-pool row, which reports `timeAddedToPool`
    /// instead — when the node accepted it, not when a block confirmed it.
    pub timestamp: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pool_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_added_to_pool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interpretation: Option<crate::pool::InterpretationResponse>,
    pub inputs_count: i16,
    pub outputs_count: i16,
    pub fee: String,
    pub is_cellbase: bool,
    pub tx_size: Option<i32>,
    pub cycles: Option<i64>,
    pub cycles_status: String,
    pub script_labels: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct AddressTxParams {
    #[serde(default = "default_limit")]
    limit: i64,
    cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct AddressTokensParams {
    #[serde(default = "default_limit")]
    limit: i64,
    cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddressTokenResponse {
    pub type_script_hash: String,
    pub standard: String,
    pub name: Option<String>,
    pub symbol: Option<String>,
    /// None when unknown (no TOML label and no on-chain info cell) — never a
    /// fabricated 0, which would be indistinguishable from true 0 decimals.
    pub decimals: Option<i16>,
    pub icon_url: Option<String>,
    pub balance: String,
}

fn parse_address_token_cursor(
    cursor: &str,
) -> Result<(TokenBalance, Vec<u8>), (axum::http::StatusCode, axum::Json<ApiError>)> {
    let (balance, type_hash_hex) = cursor
        .split_once(':')
        .ok_or_else(|| ApiError::bad_request("Invalid address token cursor"))?;
    let balance = balance
        .parse::<TokenBalance>()
        .map_err(|_| ApiError::bad_request("Invalid address token cursor"))?;
    let type_hash = hex::decode(type_hash_hex.strip_prefix("0x").unwrap_or(type_hash_hex))
        .map_err(|_| ApiError::bad_request("Invalid address token cursor"))?;
    if type_hash.len() != 32 {
        return Err(ApiError::bad_request("Invalid address token cursor"));
    }
    Ok((balance, type_hash))
}

/// Helper to convert a LiveCellInfo into a CellResponse.
///
/// `network` selects the per-network genesis burn policy and `virtual_occupied`
/// is the derived `baseline.virtual_occupied` (shannons) reported for genesis
/// burn cells; both are read once per request in the handler and threaded in.
fn cell_info_to_response(
    tx_hash: &[u8],
    output_index: i16,
    info: &ckbadger_store::PositionedCellInfo,
    network: &str,
    virtual_occupied: i128,
) -> Result<CellResponse, ApiRouteError> {
    let registry_network = crate::registry_network(network);
    let is_special_burn = info.created_at_block == 0
        && ckbadger_common::burn_policy::burn_policy(network)
            .is_some_and(|p| info.lock_args.as_slice() == p.lock_args);
    let breakdown = estimated_occupied_capacity_breakdown(info);
    let address = script_to_address(
        &info.lock_code_hash,
        info.lock_hash_type,
        &info.lock_args,
        network,
    )
    .map_err(|error| {
        ApiError::internal(format!(
            "cell {}:{} owner address: {error}",
            hex::encode(tx_hash),
            output_index
        ))
    })?;
    let type_hash_type = match (&info.type_code_hash, info.type_hash_type) {
        (None, None) => None,
        (Some(_), Some(kind)) => Some(
            hash_type_to_str(kind)
                .ok_or_else(|| {
                    ApiError::internal(format!(
                        "cell {}:{} invalid type hash_type {kind}",
                        hex::encode(tx_hash),
                        output_index
                    ))
                })?
                .to_string(),
        ),
        _ => {
            return Err(ApiError::internal(format!(
                "cell {}:{} incomplete type script",
                hex::encode(tx_hash),
                output_index
            )))
        }
    };
    Ok(CellResponse {
        tx_hash: format!("0x{}", hex::encode(tx_hash)),
        output_index: output_index as i32,
        capacity: info.capacity.to_string(),
        occupied_capacity: info.occupied_capacity().to_string(),
        common_knowledge_size_breakdown: breakdown,
        lock_script_hash: format!("0x{}", hex::encode(info.lock_script_hash())),
        address,
        type_script_hash: info
            .type_script_hash()
            .as_ref()
            .map(|h| format!("0x{}", hex::encode(h))),
        type_code_hash: info
            .type_code_hash
            .as_ref()
            .map(|h| format!("0x{}", hex::encode(h))),
        type_hash_type,
        type_protocol_name: info
            .type_code_hash
            .as_ref()
            .zip(info.type_hash_type)
            .and_then(|(hash, hash_type)| {
                PROTOCOL_REGISTRY.protocol_on(registry_network, hash, hash_type)
            })
            .map(|protocol| protocol.slug().to_string()),
        data_size: info.data_size,
        created_at_block: info.created_at_block,
        cell_type: if is_special_burn {
            Some("genesis_special_burn".to_string())
        } else {
            None
        },
        virtual_used_capacity: if is_special_burn {
            Some(virtual_occupied.to_string())
        } else {
            None
        },
        udt_amount: info.udt_amount.map(|amount| amount.to_string()),
        matched_script_kind: None,
        lock_script_name: None,
        lock_script_name_by: None,
        type_script_name: None,
        type_script_name_by: None,
    })
}

/// A cell list row: [`cell_info_to_response`] plus the script registry's
/// names of its lock and type references (SC-S7), the names the Scripts page
/// shows.
fn named_cell_response(
    names: &mut crate::utils::ScriptNamer<'_>,
    tx_hash: &[u8],
    output_index: i16,
    info: &ckbadger_store::PositionedCellInfo,
    network: &str,
    virtual_occupied: i128,
) -> Result<CellResponse, ApiRouteError> {
    let mut cell = cell_info_to_response(tx_hash, output_index, info, network, virtual_occupied)?;
    // Each script by its pair (code hash, hash type): the same code hash by
    // another hash type is another script (lane rd/api-lock-names).
    let mut name = |code_hash: &[u8], hash_type: i16| {
        names.name_stored(code_hash, hash_type).map_err(|e| {
            ApiError::internal(format!(
                "cell {}:{output_index} script name of 0x{} by hash type {hash_type}: {e:#}",
                hex::encode(tx_hash),
                hex::encode(code_hash)
            ))
        })
    };
    let lock_name = name(&info.lock_code_hash, info.lock_hash_type)?;
    cell.lock_script_name_by = Some(lock_name.as_ref().and_then(|name| name.by()));
    cell.lock_script_name = Some(lock_name.map(|name| name.name));
    let type_name = match (&info.type_code_hash, info.type_hash_type) {
        (Some(code_hash), Some(hash_type)) => name(code_hash, hash_type)?,
        (None, None) => None,
        (code_hash, hash_type) => {
            return Err(ApiError::internal(format!(
                "cell {}:{output_index} type script is partial: code_hash={:?}, hash_type={:?}",
                hex::encode(tx_hash),
                code_hash.as_ref().map(hex::encode),
                hash_type
            )))
        }
    };
    cell.type_script_name_by = Some(type_name.as_ref().and_then(|name| name.by()));
    cell.type_script_name = Some(type_name.map(|name| name.name));
    Ok(cell)
}

pub(crate) fn estimated_occupied_capacity_breakdown(
    info: &ckbadger_store::PositionedCellInfo,
) -> OccupiedCapacityBreakdown {
    let capacity_field_bytes = 8;
    let lock_script_bytes = 32 + 1 + info.lock_args.len() as i64;
    let type_script_bytes = if info.type_code_hash.is_some() {
        32 + 1 + info.type_args.as_ref().map_or(0, |args| args.len() as i64)
    } else {
        0
    };
    let data_bytes = info.data_size as i64;
    let total_bytes = capacity_field_bytes + lock_script_bytes + type_script_bytes + data_bytes;

    OccupiedCapacityBreakdown {
        capacity_field_bytes,
        lock_script_bytes,
        type_script_bytes,
        data_bytes,
        total_bytes,
    }
}

fn current_spend_requirements(
    state: &AppState,
    info: &ckbadger_store::PositionedCellInfo,
    outpoint: &str,
) -> Result<Vec<CellSpendRequirement>, ApiRouteError> {
    let mut forms = vec![("lock", info.lock_code_hash.as_slice(), info.lock_hash_type)];
    if let Some(type_hash) = info.type_code_hash.as_ref() {
        let hash_type = info.type_hash_type.ok_or_else(|| {
            ApiError::internal(format!(
                "cell {outpoint} type reference is missing hash_type"
            ))
        })?;
        forms.push(("type", type_hash.as_slice(), hash_type));
    }
    forms
        .into_iter()
        .map(|(kind, hash, hash_type)| {
            let hash_type_name = hash_type_to_str(hash_type).ok_or_else(|| {
                ApiError::internal(format!(
                    "cell {outpoint} {kind} reference has invalid hash_type {hash_type}"
                ))
            })?;
            // The consensus Type ID script runs built in: the one rule,
            // `keys::is_type_id_script`.
            let built_in_type_id =
                kind == "type" && ckbadger_store::keys::is_type_id_script(hash, hash_type);
            let (resolution, hashes) = if built_in_type_id {
                ("builtin", Vec::new())
            } else {
                let resolved = resolve_script_form_by_hash(&state.store, hash_type as u8, hash)
                    .map_err(|error| {
                        ApiError::internal(format!(
                            "cell {outpoint} current {kind} reference resolution: {error:#}"
                        ))
                    })?;
                match resolved {
                    CurrentScriptVersionResolution::NotFound => ("not_found", Vec::new()),
                    CurrentScriptVersionResolution::Resolved(version) => {
                        ("resolved", vec![version.version_hash])
                    }
                    CurrentScriptVersionResolution::Ambiguous(versions) => {
                        ("ambiguous", versions.version_hashes)
                    }
                }
            };
            let mut candidate_cells = Vec::new();
            let mut historical_cells = Vec::new();
            for version in &hashes {
                let entries =
                    list_version_code_cells(&state.store, &state.append_only_store, version)
                        .map_err(|error| {
                            ApiError::internal(format!(
                                "cell {outpoint} current {kind} candidate cells: {error:#}"
                            ))
                        })?;
                let (live, spent) = eligible_reference_cells(hash_type, hash, version, entries);
                candidate_cells.extend(live);
                historical_cells.extend(spent);
            }
            let resolution = available_reference_resolution(resolution, &hashes, &candidate_cells);
            Ok(CellSpendRequirement {
                kind: kind.into(),
                reference_hash: format!("0x{}", hex::encode(hash)),
                hash_type: hash_type_name.into(),
                resolution: resolution.into(),
                version_hashes: hashes
                    .into_iter()
                    .map(|hash| format!("0x{}", hex::encode(hash)))
                    .collect(),
                candidate_cells,
                historical_cells,
            })
        })
        .collect()
}

fn eligible_reference_cells(
    hash_type: i16,
    reference_hash: &[u8],
    version_hash: &[u8],
    entries: Vec<crate::utils::script_resolution::VersionCodeCell>,
) -> (Vec<CellSpendCandidate>, Vec<CellSpendCandidate>) {
    let mut live = Vec::new();
    let mut historical = Vec::new();
    for (tx_hash, output_index, cell, is_live, _) in entries {
        if hash_type == 1
            && !cell
                .type_script_hash()
                .is_some_and(|hash| hash.as_slice() == reference_hash)
        {
            continue;
        }
        let entry = CellSpendCandidate {
            tx_hash: format!("0x{}", hex::encode(tx_hash)),
            output_index,
            version_hash: format!("0x{}", hex::encode(version_hash)),
            live: is_live,
        };
        if is_live {
            live.push(entry);
        } else {
            historical.push(entry);
        }
    }
    (live, historical)
}

fn available_reference_resolution<'a>(
    resolution: &'a str,
    hashes: &[Vec<u8>],
    candidates: &[CellSpendCandidate],
) -> &'a str {
    if resolution != "builtin" && !hashes.is_empty() && candidates.is_empty() {
        "unavailable"
    } else {
        resolution
    }
}

/// Same-transaction Type ID ELF successors. Type ID's unique input/output
/// continuation proves a predecessor; a generic type script can appear on
/// multiple inputs and does not prove a one-to-one upgrade.
fn code_cell_upgrade_cohort(
    state: &AppState,
    tx: &ckb_types::core::TransactionView,
    tx_hash: &[u8],
    outpoint: &str,
) -> Result<Vec<CodeCellUpgrade>, ApiRouteError> {
    use ckb_types::prelude::Unpack;
    if tx.is_cellbase() {
        return Ok(Vec::new());
    }
    // Every input must have been consumed by this transaction: its canonical
    // position is what each input's consumed marker points at.
    let position = state
        .store
        .get_tx_location(tx_hash)
        .map_err(|error| {
            ApiError::internal(format!(
                "cell {outpoint} upgrade cohort transaction: {error}"
            ))
        })?
        .ok_or_else(|| {
            ApiError::internal(format!(
                "cell {outpoint} upgrade cohort transaction 0x{} is not indexed",
                hex::encode(tx_hash)
            ))
        })?;
    let mut inputs = Vec::new();
    for input in tx.inputs() {
        let previous = input.previous_output();
        let previous_hash = previous.tx_hash().as_slice().to_vec();
        let index: u32 = previous.index().unpack();
        if previous_hash == [0u8; 32] && index == u32::MAX {
            return Err(ApiError::internal(format!(
                "cell {outpoint} non-cellbase transaction contains null outpoint"
            )));
        }
        let index_i16 = i16::try_from(index).map_err(|_| {
            ApiError::internal(format!(
                "cell {outpoint} upgrade cohort input output index {index} exceeds store range"
            ))
        })?;
        let consumed = state
            .store
            .get_consumed_cell_info(&previous_hash, index_i16, &state.append_only_store)
            .map_err(|error| {
                ApiError::internal(format!("cell {outpoint} upgrade cohort input: {error}"))
            })?
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "cell {outpoint} upgrade cohort input 0x{}:{index} missing consumed marker",
                    hex::encode(&previous_hash)
                ))
            })?;
        if consumed.consumer_position() != position {
            return Err(ApiError::internal(format!(
                "cell {outpoint} upgrade cohort input 0x{}:{index} has wrong consumer",
                hex::encode(&previous_hash)
            )));
        }
        if let Some(type_hash) = consumed.cell.type_script_hash() {
            inputs.push((previous_hash, index, type_hash, consumed.cell.clone()));
        }
    }
    let mut upgrades = Vec::new();
    for (index, (output, data)) in tx.outputs().into_iter().zip(tx.outputs_data()).enumerate() {
        let Some(type_script) = output.type_().to_opt() else {
            continue;
        };
        if !is_type_id_type_script(&type_script) {
            continue;
        }
        // Code by the one rule the cell page uses: the ELF magic. Whether the
        // binary parses is what its own cell page describes, not a condition
        // of being an upgrade.
        if !cell_elf::has_elf_magic(&data.raw_data()) {
            continue;
        }
        let type_hash = type_script.calc_script_hash();
        let matches: Vec<_> = inputs
            .iter()
            .filter(|(_, _, hash, _)| hash.as_slice() == type_hash.as_slice())
            .collect();
        if matches.is_empty() {
            continue;
        }
        if matches.len() != 1 {
            return Err(ApiError::internal(format!(
                "cell {outpoint} Type ID upgrade cohort output {index} has {} matching inputs",
                matches.len()
            )));
        }
        let (previous_hash, previous_index, _, previous_cell) = matches[0];
        let (previous_version_hash, current_version_hash, binary_changed) =
            upgrade_versions(previous_cell, &data.raw_data());
        upgrades.push(CodeCellUpgrade {
            previous_tx_hash: format!("0x{}", hex::encode(previous_hash)),
            previous_output_index: *previous_index,
            current_tx_hash: format!("0x{}", hex::encode(tx_hash)),
            current_output_index: u32::try_from(index).map_err(|_| {
                ApiError::internal(format!("cell {outpoint} upgrade output index overflow"))
            })?,
            type_script_hash: format!("0x{}", hex::encode(type_hash.as_slice())),
            previous_version_hash,
            current_version_hash,
            binary_changed,
        });
    }
    Ok(upgrades)
}

/// Whether a node-format script is the consensus Type ID script, by the one
/// rule (`keys::is_type_id_script`).
fn is_type_id_type_script(script: &ckb_types::packed::Script) -> bool {
    let hash_type: u8 = script.hash_type().into();
    ckbadger_store::keys::is_type_id_script(script.code_hash().as_slice(), i16::from(hash_type))
}

/// The version hashes of a Type ID upgrade: the previous cell's data hash as
/// a script references it (`LiveCellInfo::script_data_hash`, the one
/// data-hash read path: 32 zero bytes for empty data) and the hash of the
/// current output's data; `binary_changed` compares the two.
fn upgrade_versions(
    previous: &ckbadger_store::LiveCellInfo,
    current_data: &[u8],
) -> (Option<String>, String, Option<bool>) {
    let mut hasher = ckb_hash::new_blake2b();
    hasher.update(current_data);
    let mut version = [0u8; 32];
    hasher.finalize(&mut version);
    let previous_version = previous.script_data_hash();
    (
        previous_version.map(|hash| format!("0x{}", hex::encode(hash))),
        format!("0x{}", hex::encode(version)),
        previous_version.map(|hash| hash != version),
    )
}

fn code_cell_type_id_versions(
    state: &Arc<AppState>,
    binary_hash: &[u8],
    cell_type_hash: Option<&[u8]>,
    outpoint: &str,
) -> Result<Vec<CodeCellTypeIdVersion>, ApiRouteError> {
    let version = state
        .store
        .get_script_version(binary_hash)
        .map_err(|error| {
            ApiError::internal(format!("cell {outpoint} Type ID version read: {error}"))
        })?;
    let mut references: Vec<Vec<u8>> = version
        .as_ref()
        .map(|version| {
            version
                .type_id_deployments
                .iter()
                .map(|(hash, _)| hash.clone())
                .collect()
        })
        .unwrap_or_default();
    if let Some(hash) = cell_type_hash {
        references.push(hash.to_vec());
    }
    references.sort();
    references.dedup();
    let mut result = Vec::new();
    let this_hash = format!("0x{}", hex::encode(binary_hash));
    // Each Type ID's family by the family rule (lane X), for "registered".
    let versions = state.store.list_script_versions().map_err(|error| {
        ApiError::internal(format!("cell {outpoint} script versions read: {error}"))
    })?;
    let families: HashMap<String, ckbadger_store::types::ScriptFamilyInfo> = state
        .store
        .list_script_families()
        .map_err(|error| {
            ApiError::internal(format!("cell {outpoint} script families read: {error}"))
        })?
        .into_iter()
        .collect();
    let membership = crate::utils::script_membership(&state.store, &versions, families.values())
        .map_err(|error| ApiError::internal(format!("cell {outpoint}: {error:#}")))?;
    for reference in references {
        let history = super::scripts::script_type_id_history(state, &reference)?;
        let mut first_appearance = HashMap::<String, usize>::new();
        for marker in history.iter().filter(|marker| marker.event == "deployed") {
            let marker_version = marker.version_hash.as_ref().ok_or_else(|| {
                ApiError::internal(format!(
                    "cell {outpoint} Type ID deployment 0x{} lacks binary version",
                    hex::encode(&reference)
                ))
            })?;
            let (ordinal, reactivation) = version_ordinal(&mut first_appearance, marker_version);
            let (registered, other_family) = type_id_version_reading(
                state,
                marker_version,
                &reference,
                &membership,
                &families,
                outpoint,
            )?;
            result.push(CodeCellTypeIdVersion {
                type_script_hash: format!("0x{}", hex::encode(&reference)),
                ordinal,
                version_hash: marker_version.clone(),
                code_cell_tx_hash: marker.code_cell_tx_hash.clone(),
                code_cell_output_index: marker.code_cell_output_index,
                observed_at_block: marker.block_number,
                reactivation,
                this_binary: *marker_version == this_hash,
                registered,
                other_family,
            });
        }
    }
    Ok(result)
}

/// Whether the registry names the version `version_hex` (`0x` + its hash) a
/// Type ID history marker names for the Type ID's family
/// ([`crate::utils::is_registered_for_reference`], lane X): a registered Type
/// ID's is its registration's (`registered_type_id_family`), an unregistered
/// one's the family of what it ran, the version's own; and the version's
/// family where it is another family's than the Type ID's
/// ([`crate::utils::other_family`]). The history is read from the version
/// rows, so a marker's version has one; a marker naming a version with no row
/// is the store contradicting itself.
fn type_id_version_reading(
    state: &AppState,
    version_hex: &str,
    reference: &[u8],
    membership: &ckbadger_store::ScriptFamilyMembershipIndex,
    families: &HashMap<String, ckbadger_store::types::ScriptFamilyInfo>,
    outpoint: &str,
) -> Result<(bool, Option<crate::response::OtherFamilyResponse>), ApiRouteError> {
    let version_hash = hex::decode(version_hex.trim_start_matches("0x")).map_err(|error| {
        ApiError::internal(format!(
            "cell {outpoint} Type ID version {version_hex} is not hex: {error}"
        ))
    })?;
    let info = state
        .store
        .get_script_version(&version_hash)
        .map_err(|error| {
            ApiError::internal(format!(
                "cell {outpoint} Type ID version {version_hex} read: {error}"
            ))
        })?
        .ok_or_else(|| {
            ApiError::internal(format!(
                "cell {outpoint} Type ID history names version {version_hex}, which has no \
                 script_versions row"
            ))
        })?;
    let family = membership
        .registered_type_id_family(reference)
        .or(info.family_id.as_deref());
    let registered = crate::utils::is_registered_for_reference(&version_hash, &info, family)
        .map_err(|error| ApiError::internal(format!("cell {outpoint}: {error:#}")))?;
    let other_family =
        crate::utils::other_family(&version_hash, &info, reference, membership, families)
            .map_err(|error| ApiError::internal(format!("cell {outpoint}: {error:#}")))?;
    Ok((registered, other_family))
}

fn version_ordinal(first_appearance: &mut HashMap<String, usize>, version: &str) -> (usize, bool) {
    if let Some(ordinal) = first_appearance.get(version) {
        (*ordinal, true)
    } else {
        let ordinal = first_appearance.len() + 1;
        first_appearance.insert(version.to_string(), ordinal);
        (ordinal, false)
    }
}

/// A cell index key: script_hash(32B) + block_num(8B BE) + outpoint(34B).
/// Mirrors what `keys::encode_cell_index_key` builds.
const CELL_INDEX_KEY_LEN: usize = 32 + 8 + keys::OUTPOINT_KEY_SIZE;

/// Decode a cell cursor (hex-encoded full cell index key) for a scan over
/// `expected_prefix`.
///
/// Validated rather than best-effort, on the model of `parse_by_script_cursor`.
/// The unchecked version returned `Option` and was consumed with `.and_then`,
/// which produced two silent wrong answers: non-hex became "no cursor" so the
/// client got page 1 again and paginated forever, and a well-formed but
/// wrong-length or foreign-prefix cursor was handed to RocksDB verbatim as a
/// seek key, landing outside the scanned range so the `starts_with` break
/// returned an empty page that reads as "end of results".
fn parse_cell_cursor(cursor: &str, expected_prefix: &[u8]) -> Result<Vec<u8>, ApiRouteError> {
    let key = hex::decode(cursor.strip_prefix("0x").unwrap_or(cursor))
        .map_err(|_| ApiError::bad_request("Invalid cursor: not a hex-encoded cell index key"))?;
    if key.len() != CELL_INDEX_KEY_LEN {
        return Err(ApiError::bad_request(format!(
            "Invalid cursor: expected a {CELL_INDEX_KEY_LEN}-byte cell index key, got {} bytes",
            key.len()
        )));
    }
    if !key.starts_with(expected_prefix) {
        return Err(ApiError::bad_request(
            "Invalid cursor: key belongs to a different script than the one being listed",
        ));
    }
    Ok(key)
}

/// Encode a cell cursor from the last result's components.
fn encode_cell_cursor(
    script_hash: &[u8],
    block_num: i64,
    tx_hash: &[u8],
    output_index: i16,
) -> String {
    let key = keys::encode_cell_index_key(script_hash, block_num, tx_hash, output_index);
    hex::encode(key)
}

/// Which prefix-scannable index `list_live_cells` enumerates.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LiveCellIndex {
    Lock,
    Type,
}

/// One `list_live_cells` page request against a prefix-scannable index.
struct LiveCellScan<'a> {
    index: LiveCellIndex,
    index_hash: &'a [u8],
    needed: usize,
    after_key: Option<Vec<u8>>,
    /// Whether `keep` can reject rows. Drives read sizing only.
    post_filtered: bool,
}

/// Enumerate one live-cell index, keeping only rows that satisfy `keep`.
///
/// This is the single scan path for `list_live_cells`. It previously existed as
/// three near-copies of the same continuation loop selected by a
/// `match (&lock_hash, &type_hash)`, and only one of them consulted
/// `type_code_hash` — so a validated filter was silently dropped on the other
/// branches and the caller got rows that did not match what it asked for.
/// With the predicate passed in, a new filter cannot be honoured on one branch
/// and forgotten on another.
///
/// The loop exists because post-filtering can discard most of a batch; it reads
/// further batches until the page is full or the index is exhausted, rather
/// than over-reading by a fixed multiplier and silently truncating the page.
fn scan_live_cells(
    store: &ckbadger_store::CkbadgerStore,
    append_only_store: &ckbadger_store::CkbadgerStore,
    scan: LiveCellScan<'_>,
    keep: impl Fn(&ckbadger_store::PositionedCellInfo) -> bool,
) -> anyhow::Result<Vec<(Vec<u8>, i16, ckbadger_store::PositionedCellInfo)>> {
    let LiveCellScan {
        index,
        index_hash,
        needed,
        after_key,
        post_filtered,
    } = scan;

    // With no post-filter every row counts, so one exact-size read suffices.
    let batch_size = if post_filtered {
        needed * 2 + 1
    } else {
        needed
    };
    const MAX_ITERATIONS: usize = 50;

    let mut results = Vec::with_capacity(needed);
    let mut current_after_key = after_key;

    for _ in 0..MAX_ITERATIONS {
        let batch = match index {
            LiveCellIndex::Lock => store.list_cells_by_lock(
                index_hash,
                batch_size,
                current_after_key.as_deref(),
                append_only_store,
            )?,
            LiveCellIndex::Type => store.list_cells_by_type(
                index_hash,
                batch_size,
                current_after_key.as_deref(),
                append_only_store,
            )?,
        };
        let scan_exhausted = batch.len() < batch_size;

        for (tx_hash, output_index, info) in batch {
            current_after_key = Some(keys::encode_cell_index_key(
                index_hash,
                info.created_at_block,
                &tx_hash,
                output_index,
            ));
            if keep(&info) {
                results.push((tx_hash, output_index, info));
                if results.len() >= needed {
                    break;
                }
            }
        }

        if results.len() >= needed || scan_exhausted {
            break;
        }
    }

    Ok(results)
}

async fn list_live_cells(
    State(state): State<Arc<AppState>>,
    Query(params): Query<ListCellsParams>,
) -> ApiResult<CursorPaginatedResponse<CellResponse>> {
    let limit = params.limit.clamp(1, 100) as usize;

    let lock_hash_bytes = if let Some(ref lock_hash) = params.lock_script_hash {
        Some(if is_ckb_address(lock_hash) {
            address_to_lock_script_hash(lock_hash)
                .map_err(|e| ApiError::bad_request(format!("Invalid CKB address: {}", e)))?
        } else {
            parse_hash32(lock_hash, "lock_script_hash")?
        })
    } else {
        None
    };

    let type_hash_bytes = if let Some(ref type_hash) = params.type_script_hash {
        Some(parse_hash32(type_hash, "type_script_hash")?)
    } else {
        None
    };

    let type_code_hash_bytes = if let Some(ref code_hash) = params.type_code_hash {
        Some(parse_hash32(code_hash, "type_code_hash")?)
    } else {
        None
    };

    // Only the lock and type *script hash* indexes are prefix-scannable here, so
    // one of them has to anchor the scan. Everything else narrows it afterwards.
    let (index, index_hash) = match (&lock_hash_bytes, &type_hash_bytes) {
        (Some(lock_bytes), _) => (LiveCellIndex::Lock, lock_bytes.as_slice()),
        (None, Some(type_bytes)) => (LiveCellIndex::Type, type_bytes.as_slice()),
        (None, None) => {
            // Answering this would mean a full scan of the live-cell CF. Saying
            // so is required: the previous code returned an empty page, which a
            // client cannot distinguish from "no such cells exist".
            let detail = if type_code_hash_bytes.is_some() {
                "type_code_hash alone is not a scannable index; add lock_script_hash or \
                 type_script_hash, or use /cells/by-script?code_hash=..&hash_type=.. which \
                 reads the cell-by-code index directly"
            } else {
                "provide lock_script_hash or type_script_hash"
            };
            return Err(ApiError::bad_request(format!(
                "Listing live cells requires a filter that selects an index: {detail}"
            )));
        }
    };

    // Filters the scanned index does not already enforce.
    let post_type_hash = match index {
        LiveCellIndex::Lock => type_hash_bytes.as_deref(),
        LiveCellIndex::Type => None,
    };
    let post_type_code_hash = type_code_hash_bytes.as_deref();
    let post_filtered = post_type_hash.is_some() || post_type_code_hash.is_some();

    let after_key = match params.cursor.as_deref() {
        None | Some("") => None,
        Some(cursor) => Some(parse_cell_cursor(cursor, index_hash)?),
    };

    let raw_cells = scan_live_cells(
        &state.store,
        &state.append_only_store,
        LiveCellScan {
            index,
            index_hash,
            needed: limit + 1,
            after_key,
            post_filtered,
        },
        |info| {
            post_type_hash.is_none_or(|want| {
                info.type_script_hash()
                    .is_some_and(|hash| hash.as_slice() == want)
            }) && post_type_code_hash.is_none_or(|want| {
                info.type_code_hash.as_ref().map(|hash| hash.as_slice()) == Some(want)
            })
        },
    )
    .map_err(|e| ApiError::internal(e.to_string()))?;

    let has_more = raw_cells.len() > limit;
    let raw_cells: Vec<_> = raw_cells.into_iter().take(limit).collect();

    // The cursor resumes the index that was actually scanned, so it is prefixed
    // with the same hash `parse_cell_cursor` will check on the next request.
    let next_cursor = if has_more {
        raw_cells.last().map(|(tx_hash, output_index, info)| {
            encode_cell_cursor(index_hash, info.created_at_block, tx_hash, *output_index)
        })
    } else {
        None
    };

    let virtual_occupied = state.genesis_baseline()?.virtual_occupied;
    let mut names = crate::utils::ScriptNamer::new(&state.store);
    let cells: Vec<CellResponse> = raw_cells
        .iter()
        .map(|(tx_hash, output_index, info)| {
            named_cell_response(
                &mut names,
                tx_hash,
                *output_index,
                info,
                &state.ckb_network,
                virtual_occupied,
            )
        })
        .collect::<Result<_, _>>()?;

    // Return pre-computed total when filtering by lock_script_hash only.
    let total = match (&lock_hash_bytes, &type_hash_bytes, &type_code_hash_bytes) {
        (Some(lock_bytes), None, None) => state
            .store
            .get_addr_balance(lock_bytes)
            .map_err(|error| {
                ApiError::internal(format!(
                    "address balance 0x{} read: {error}",
                    hex::encode(lock_bytes)
                ))
            })?
            .map(|ab| ab.live_cells_count as i64),
        _ => None,
    };

    match total {
        Some(t) => ok(CursorPaginatedResponse::new(
            cells,
            t,
            limit as i64,
            next_cursor,
        )),
        None => ok(CursorPaginatedResponse::without_total(
            cells,
            limit as i64,
            next_cursor,
        )),
    }
}

fn parse_hash_type(hash_type: &str) -> Option<u8> {
    ckbadger_common::hash_type_from_label(hash_type)
}

/// Which cell-by-code index a by-script row was enumerated from. In
/// `script_kind=both` the lock index is exhausted before the type index
/// starts, so the phase plus the row's raw index key resumes pagination
/// exactly.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ByScriptPhase {
    Lock,
    Type,
}

impl ByScriptPhase {
    fn as_str(self) -> &'static str {
        match self {
            ByScriptPhase::Lock => "lock",
            ByScriptPhase::Type => "type",
        }
    }
}

/// One by-script result row: enumeration phase + outpoint + cell payload.
type ByScriptRow = (
    ByScriptPhase,
    Vec<u8>,
    i16,
    ckbadger_store::PositionedCellInfo,
);

/// Parse a `cells/by-script` cursor.
///
/// For `script_kind=lock|type` the cursor is the hex-encoded 75-byte
/// cell-by-code index key of the last returned row. For `script_kind=both` it
/// is phase-composite: `lock:<hex>` or `type:<hex>`. The key must belong to
/// the requested `(code_hash, hash_type)` form — anything else is a client
/// error, not a silent empty page.
fn parse_by_script_cursor(
    cursor: &str,
    script_kind: &str,
    expected_prefix: &[u8],
) -> Result<(ByScriptPhase, Vec<u8>), ApiRouteError> {
    let (phase, key_hex) = match script_kind {
        "lock" => (ByScriptPhase::Lock, cursor),
        "type" => (ByScriptPhase::Type, cursor),
        _ => match cursor.split_once(':') {
            Some(("lock", rest)) => (ByScriptPhase::Lock, rest),
            Some(("type", rest)) => (ByScriptPhase::Type, rest),
            _ => return Err(ApiError::bad_request(
                "Invalid cursor for script_kind=both: expected \"lock:<hex>\" or \"type:<hex>\"",
            )),
        },
    };
    let key = hex::decode(key_hex.strip_prefix("0x").unwrap_or(key_hex))
        .map_err(|_| ApiError::bad_request("Invalid cursor: not a hex-encoded cell index key"))?;
    if key.len() != keys::CELL_CODE_INDEX_KEY_SIZE || !key.starts_with(expected_prefix) {
        return Err(ApiError::bad_request(
            "Invalid cursor: key does not match the requested code_hash/hash_type form",
        ));
    }
    Ok((phase, key))
}

/// Collect up to `fetch_limit` live cells of the reference form
/// `(code_hash, hash_type)` for one `script_kind`, resuming from `cursor`.
///
/// Each form is a contiguous key range in the cell-by-code indexes, so this
/// reads rows directly — no cross-form scanning or post-filtering. In `both`
/// mode the lock index is enumerated to exhaustion first, then the type index;
/// type-phase rows whose lock script also uses this exact form are skipped
/// because the lock phase already emitted them.
#[allow(clippy::too_many_arguments)]
fn collect_by_script_rows(
    store: &ckbadger_store::CkbadgerStore,
    append_only_store: &ckbadger_store::CkbadgerStore,
    script_kind: &str,
    order: ByScriptOrder,
    code_hash: &[u8],
    hash_type: u8,
    fetch_limit: usize,
    cursor: Option<(ByScriptPhase, Vec<u8>)>,
) -> anyhow::Result<Vec<ByScriptRow>> {
    let mut rows: Vec<ByScriptRow> = Vec::new();
    let after = cursor.as_ref().map(|(_, key)| key.as_slice());
    match (script_kind, order) {
        ("lock", _) => {
            let page = match order {
                ByScriptOrder::Asc => store.list_cells_by_lock_code_hash(
                    code_hash,
                    hash_type,
                    fetch_limit,
                    after,
                    append_only_store,
                )?,
                ByScriptOrder::Desc => store.list_cells_by_lock_code_hash_desc(
                    code_hash,
                    hash_type,
                    fetch_limit,
                    after,
                    append_only_store,
                )?,
            };
            for (tx_hash, output_index, info) in page {
                rows.push((ByScriptPhase::Lock, tx_hash, output_index, info));
            }
        }
        ("type", _) => {
            let page = match order {
                ByScriptOrder::Asc => store.list_cells_by_type_code_hash(
                    code_hash,
                    hash_type,
                    fetch_limit,
                    after,
                    append_only_store,
                )?,
                ByScriptOrder::Desc => store.list_cells_by_type_code_hash_desc(
                    code_hash,
                    hash_type,
                    fetch_limit,
                    after,
                    append_only_store,
                )?,
            };
            for (tx_hash, output_index, info) in page {
                rows.push((ByScriptPhase::Type, tx_hash, output_index, info));
            }
        }
        ("both", ByScriptOrder::Desc) => {
            anyhow::bail!("collect_by_script_rows: script_kind=both has no block order to reverse")
        }
        ("both", ByScriptOrder::Asc) => {
            let (start_phase, after_key) = match cursor {
                Some((phase, key)) => (phase, Some(key)),
                None => (ByScriptPhase::Lock, None),
            };
            if start_phase == ByScriptPhase::Lock {
                for (tx_hash, output_index, info) in store.list_cells_by_lock_code_hash(
                    code_hash,
                    hash_type,
                    fetch_limit,
                    after_key.as_deref(),
                    append_only_store,
                )? {
                    rows.push((ByScriptPhase::Lock, tx_hash, output_index, info));
                }
            }
            if rows.len() < fetch_limit {
                // Lock phase exhausted (or resuming inside the type phase).
                let mut type_after: Option<Vec<u8>> = match start_phase {
                    ByScriptPhase::Type => after_key,
                    ByScriptPhase::Lock => None,
                };
                loop {
                    let need = fetch_limit - rows.len();
                    let page = store.list_cells_by_type_code_hash(
                        code_hash,
                        hash_type,
                        need,
                        type_after.as_deref(),
                        append_only_store,
                    )?;
                    let page_len = page.len();
                    for (tx_hash, output_index, info) in page {
                        type_after = Some(keys::encode_cell_code_index_key(
                            code_hash,
                            hash_type,
                            info.created_at_block,
                            &tx_hash,
                            output_index,
                        ));
                        // A cell whose lock script also uses this exact form
                        // was already emitted by the exhausted lock phase.
                        let lock_also_matches = info.cell.lock_code_hash.as_slice() == code_hash
                            && info.cell.lock_hash_type == i16::from(hash_type);
                        if lock_also_matches {
                            continue;
                        }
                        rows.push((ByScriptPhase::Type, tx_hash, output_index, info));
                    }
                    if rows.len() >= fetch_limit || page_len < need {
                        break;
                    }
                }
            }
        }
        (other, _) => anyhow::bail!("unsupported script_kind in collect_by_script_rows: {other}"),
    }
    Ok(rows)
}

/// The key order a `cells/by-script` page is read in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ByScriptOrder {
    /// Oldest block first (the index's key order; the default).
    Asc,
    /// Newest block first: the same rows read backwards. Inside one block the
    /// rows come in descending tx hash / output index (key) order, not in the
    /// block's transaction order.
    Desc,
}

/// Parse `order` for `cells/by-script`. Unknown values are a client error, and
/// `desc` needs one index: `script_kind=both` reads the lock index to
/// exhaustion and then the type index, so its rows have no block order.
fn parse_by_script_order(
    order: Option<&str>,
    script_kind: &str,
) -> Result<ByScriptOrder, ApiRouteError> {
    match order {
        None | Some("asc") => Ok(ByScriptOrder::Asc),
        Some("desc") if script_kind == "both" => Err(ApiError::bad_request(
            "order=desc needs script_kind=lock or type: script_kind=both lists the lock index, \
             then the type index, so its rows are not in block order",
        )),
        Some("desc") => Ok(ByScriptOrder::Desc),
        Some(other) => Err(ApiError::bad_request(format!(
            "invalid order '{other}'; expected asc or desc"
        ))),
    }
}

async fn list_cells_by_script(
    State(state): State<Arc<AppState>>,
    Query(params): Query<ListCellsByScriptParams>,
) -> ApiResult<CursorPaginatedResponse<CellResponse>> {
    let limit = params.limit.clamp(1, 100) as usize;

    let code_hash_bytes = parse_hash32(&params.code_hash, "code_hash")?;

    let hash_type_num = parse_hash_type(&params.hash_type).ok_or_else(|| {
        ApiError::bad_request("Invalid hash_type. Must be one of: data, type, data1, data2")
    })?;

    let script_kind = params.script_kind.as_str();
    if !matches!(script_kind, "lock" | "type" | "both") {
        return Err(ApiError::bad_request(
            "Invalid script_kind. Must be one of: lock, type, both",
        ));
    }
    let is_both = script_kind == "both";
    let order = parse_by_script_order(params.order.as_deref(), script_kind)?;
    // The caller selected an exact reference form. A binary can have several
    // Type ID anchors; metadata aliases cannot change the index prefix.
    let resolved_code_hash = code_hash_bytes;

    let expected_prefix = keys::encode_cell_code_index_prefix(&resolved_code_hash, hash_type_num);
    let cursor = params
        .cursor
        .as_deref()
        .map(|cursor| parse_by_script_cursor(cursor, script_kind, &expected_prefix))
        .transpose()?;
    let is_first_page = cursor.is_none();

    // Fetch limit+1 to detect has_more
    let fetch_limit = limit + 1;

    // Store reads run on the blocking pool: the prefix scans and per-row
    // payload loads are synchronous RocksDB I/O.
    let store = state.store.clone();
    let append_only_store = state.append_only_store.clone();
    let script_kind_owned = script_kind.to_string();
    let resolved_code_hash_blocking = resolved_code_hash.clone();
    let (rows, total) = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        // Total comes from the per-form reference counters — the same universe
        // as the rows (live cells whose lock/type script is exactly
        // {resolved_code_hash, hash_type}). For `both` the deduplicated union
        // has no cheap exact counter, so total is omitted rather than wrong.
        let total: Option<i64> = if script_kind_owned == "both" {
            None
        } else {
            let reference_info =
                store.get_script_reference_info(hash_type_num, &resolved_code_hash_blocking)?;
            Some(
                match (script_kind_owned.as_str(), reference_info.as_ref()) {
                    ("lock", Some(info)) => info.lock_live_cells_count,
                    ("type", Some(info)) => info.type_live_cells_count,
                    _ => 0,
                },
            )
        };
        let rows = collect_by_script_rows(
            &store,
            &append_only_store,
            &script_kind_owned,
            order,
            &resolved_code_hash_blocking,
            hash_type_num,
            fetch_limit,
            cursor,
        )?;
        Ok((rows, total))
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?;

    // Rows and total share one universe (live cells of exactly this reference
    // form). A first page larger than the per-form counter means the counter
    // is missing or wrong — fail fast instead of reporting a bogus total.
    if let Some(total) = total {
        if is_first_page && rows.len() as i64 > total {
            return Err(ApiError::internal(format!(
                "cells/by-script rows exceed the per-form reference counter: code_hash=0x{}, hash_type={}, script_kind={}, rows={}, total={}",
                hex::encode(&resolved_code_hash),
                hash_type_num,
                script_kind,
                rows.len(),
                total
            )));
        }
    }

    let has_more = rows.len() > limit;
    let rows: Vec<ByScriptRow> = rows.into_iter().take(limit).collect();

    let next_cursor = if has_more {
        rows.last().map(|(phase, tx_hash, output_index, info)| {
            let key = keys::encode_cell_code_index_key(
                &resolved_code_hash,
                hash_type_num,
                info.created_at_block,
                tx_hash,
                *output_index,
            );
            if is_both {
                format!("{}:{}", phase.as_str(), hex::encode(key))
            } else {
                hex::encode(key)
            }
        })
    } else {
        None
    };

    let virtual_occupied = state.genesis_baseline()?.virtual_occupied;
    let mut names = crate::utils::ScriptNamer::new(&state.store);
    let cells: Vec<CellResponse> = rows
        .iter()
        .map(|(phase, tx_hash, output_index, info)| {
            let mut cell = named_cell_response(
                &mut names,
                tx_hash,
                *output_index,
                info,
                &state.ckb_network,
                virtual_occupied,
            )?;
            cell.matched_script_kind = Some(phase.as_str().to_string());
            Ok(cell)
        })
        .collect::<Result<_, ApiRouteError>>()?;

    match total {
        Some(total) => ok(CursorPaginatedResponse::new(
            cells,
            total,
            limit as i64,
            next_cursor,
        )),
        None => ok(CursorPaginatedResponse::without_total(
            cells,
            limit as i64,
            next_cursor,
        )),
    }
}

async fn get_address(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(addr): axum::extract::Path<String>,
) -> ApiResult<AddressResponse> {
    // Check cache first. The cache holds the chain view only; the pending
    // summary is the pool's, and is attached fresh on every request.
    //
    // A chain view is keyed by the block it is a view of: the tip of this
    // request's pinned read view. Keyed by the address alone, an entry outlived
    // its block and the detail answered one block behind the transaction and
    // live-cell totals of the same address, which read the store.
    let tip = state
        .store
        .get_sync_tip_block()
        .map_err(|error| ApiError::internal(error.to_string()))?;
    let cache_key = CacheKeys::address_balance_at(
        &addr,
        tip.as_ref()
            .map(|(number, header)| (*number, header.hash.as_slice())),
    );
    if let Some(mut cached) = state.cache.get::<AddressResponse>(&cache_key).await {
        let lock_hash = parse_hash32(&cached.lock_script_hash, "cached address lock hash")?;
        cached.pending_summary = address_pending_summary(&state, &lock_hash).await?;
        return ok(cached);
    }

    let (lock_hash, canonical_input_address) = if is_ckb_address(&addr) {
        let script = parse_address_to_script(&addr)
            .map_err(|e| ApiError::bad_request(format!("Invalid CKB address: {}", e)))?;
        let hash = compute_script_hash(&script.code_hash, script.hash_type, &script.args);
        // The response `address` is always the canonical encoding of the lock
        // script on the serving network — computed through the same
        // `script_to_address` path as every other handler, never the raw input
        // echoed back (uppercase input canonicalizes to lowercase, a
        // foreign-HRP input to this network's HRP).
        let canonical = script_to_address(
            &script.code_hash,
            script.hash_type as i16,
            &script.args,
            &state.ckb_network,
        )
        .map_err(|e| ApiError::bad_request(format!("Invalid CKB address: {}", e)))?;
        (hash, Some(canonical))
    } else {
        let hash = parse_hash32(&addr, "address/lock script hash")?;
        (hash, None)
    };

    // Get balance from the store
    let store = state.store.clone();
    let lock_hash_c = lock_hash.clone();
    let lock32: [u8; 32] = lock_hash.as_slice().try_into().map_err(|_| {
        ApiError::internal(format!(
            "address lookup expects a 32-byte lock hash, got {} bytes",
            lock_hash.len()
        ))
    })?;
    let (addr_balance, transactions_count) = tokio::task::spawn_blocking(move || {
        // `address_tx_count` is the ONE place cell participations and
        // protocol-named participations are added together.
        Ok::<_, anyhow::Error>((
            store.get_addr_balance(&lock_hash_c)?,
            store.address_tx_count(&lock32)?,
        ))
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?;

    let (balance, used_capacity, live_cells_count) = match &addr_balance {
        Some(ab) => (
            ab.balance.to_string(),
            ab.used_capacity.to_string(),
            ab.live_cells_count as i64,
        ),
        None => ("0".to_string(), "0".to_string(), 0),
    };

    // Resolve the lock script through the single canonical path: `CF_LOCK_SCRIPTS`
    // (written once per lock at cell creation, never deleted). Deriving it from a
    // live cell instead would lose the script the moment an address is fully spent
    // (completed DAO withdrawers, emptied wallets), which is exactly the state the
    // rest of the response still describes.
    let store = state.store.clone();
    let lock_hash_c = lock_hash.clone();
    let lock_script_entry =
        tokio::task::spawn_blocking(move || store.get_lock_script(&lock_hash_c))
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .map_err(|e| ApiError::internal(e.to_string()))?;

    let (lock_script, lock_script_info, address) = if let Some(entry) = lock_script_entry {
        // The stored per-lock hash_type is authoritative (never a script_info
        // canonical default). Only 0/1/2/4 are valid on chain, so anything else is
        // upstream store corruption and must be reported, not rendered as a guess.
        let hash_type_str = hash_type_to_str(entry.hash_type).ok_or_else(|| {
            ApiError::internal(format!(
                "invalid stored lock hash_type: lock_hash=0x{}, hash_type={}",
                hex::encode(&lock_hash),
                entry.hash_type
            ))
        })?;
        // The name of the code the lock's pair runs, the one rule
        // (`utils::ScriptNamer`): a lock on a registered code hash by another
        // hash type runs that code only where its data hash is the binary's.
        let store = state.store.clone();
        let code_hash_c = entry.code_hash.clone();
        let hash_type_c = entry.hash_type;
        let script_info = tokio::task::spawn_blocking(move || {
            crate::utils::ScriptNamer::new(&store).name_stored(&code_hash_c, hash_type_c)
        })
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(format!("{e:#}")))?;

        let script = ScriptResponse {
            code_hash: format!("0x{}", hex::encode(&entry.code_hash)),
            hash_type: hash_type_str.to_string(),
            args: format!("0x{}", hex::encode(&entry.args)),
        };

        // Canonical encoding from the stored lock script (identical to the
        // input-derived script when the query was an address: equal lock
        // hashes imply equal scripts).
        let addr = Some(
            script_to_address(
                &entry.code_hash,
                entry.hash_type,
                &entry.args,
                &state.ckb_network,
            )
            .map_err(|e| {
                ApiError::internal(format!(
                    "failed to encode address: lock_hash=0x{}, error={}",
                    hex::encode(&lock_hash),
                    e
                ))
            })?,
        );

        let script_info_response = script_info.map(|si| LockScriptInfo {
            code_hash: format!("0x{}", hex::encode(&entry.code_hash)),
            name_by: si.by(),
            name: si.name,
            script_kind: Some("lock".to_string()),
            deprecated: si.deprecated,
        });

        (Some(script), script_info_response, addr)
    } else {
        // No cell with this lock has ever been indexed, so the store knows no
        // script components: report no guessed `lockScript`. When the query
        // itself was an address, its decoded lock script still yields the
        // canonical encoding (same `script_to_address` path as above).
        (None, None, canonical_input_address)
    };

    let recent_activities_count = transactions_count;

    let response = AddressResponse {
        lock_script_hash: format!("0x{}", hex::encode(&lock_hash)),
        address,
        balance,
        used_capacity,
        live_cells_count,
        transactions_count,
        recent_activities_count,
        lock_script,
        lock_script_info,
        pending_summary: None,
    };

    // Cache this block's chain view; the key retires it when the tip moves,
    // the TTL only bounds how long a retired entry stays in memory.
    state
        .cache
        .set(&cache_key, &response, CacheTtl::ADDRESS_BALANCE)
        .await;

    let mut response = response;
    response.pending_summary = address_pending_summary(&state, &lock_hash).await?;
    ok(response)
}

/// The address's pending summary from the current pool snapshot, through the
/// shared page-one segment.
async fn address_pending_summary(
    state: &Arc<AppState>,
    lock_hash: &[u8],
) -> Result<
    Option<crate::routes::address_pool::PendingSummaryResponse>,
    (axum::http::StatusCode, axum::Json<ApiError>),
> {
    let lock32: [u8; 32] = lock_hash.try_into().map_err(|_| {
        ApiError::internal(format!(
            "address pending summary expects a 32-byte lock hash, got {} bytes",
            lock_hash.len()
        ))
    })?;
    let snapshot = state.pool_mirror.load();
    let store = state.store.clone();
    tokio::task::spawn_blocking(move || {
        crate::routes::address_pool::pending_summary(store.as_ref(), snapshot.as_ref(), &lock32)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))
}

/// The scripts a code cell serves: the pairs that resolve to THIS cell (lane
/// rd/api-lock-names, the fix round's ruling): its type script hash by `type`
/// (when it has a type script) and its data hash by `data`, `data1` and
/// `data2`, each listed where the registry registers it or the chain has used
/// it (its `script_reference_info` row). Each is named by the one rule
/// (`utils::ScriptNamer`: the family of the code it runs, "Unknown" where it
/// runs none), its hash type in `nameBy` where it is not the registry's
/// reference for this code; each pair is itself, never merged into another's
/// entry. `None` when the cell serves no such pair.
fn lookup_code_cell_scripts(
    state: &Arc<AppState>,
    data_hash: &[u8],
    type_script_hash: Option<&Vec<u8>>,
) -> Result<Option<Vec<CodeCellScript>>, (axum::http::StatusCode, axum::Json<ApiError>)> {
    let mut pairs: Vec<(&[u8], u8)> = Vec::new();
    if let Some(type_hash) = type_script_hash {
        pairs.push((type_hash.as_slice(), 1));
    }
    for data_hash_type in [0u8, 2, 4] {
        pairs.push((data_hash, data_hash_type));
    }

    let registry = crate::utils::ScriptRegistry::load(&state.store)
        .map_err(|e| ApiError::internal(format!("code cell script registry: {e:#}")))?;
    let mut scripts: Vec<CodeCellScript> = Vec::new();
    for (reference_hash, hash_type) in pairs {
        let context = || {
            format!(
                "code cell script 0x{} by hash type {hash_type}",
                hex::encode(reference_hash)
            )
        };
        let used = state
            .store
            .get_script_reference_info(hash_type, reference_hash)
            .map_err(|e| ApiError::internal(format!("{}: {e:#}", context())))?
            .is_some();
        if !used && !registry.is_registered(reference_hash, hash_type) {
            continue;
        }
        let name = registry
            .name(&state.store, reference_hash, hash_type)
            .map_err(|e| ApiError::internal(format!("{}: {e:#}", context())))?;
        let hash_type_label = hash_type_to_str(i16::from(hash_type))
            .ok_or_else(|| ApiError::internal(format!("{}: not a CKB hash type", context())))?;
        scripts.push(CodeCellScript {
            name_by: name.as_ref().and_then(|name| name.by()),
            name: match name {
                Some(name) => name.name,
                None => "Unknown".to_string(),
            },
            code_hash: format!("0x{}", hex::encode(reference_hash)),
            hash_type: hash_type_label.to_string(),
            deployment_type_hash: type_script_hash.map(|hash| format!("0x{}", hex::encode(hash))),
            deployment_data_hash: Some(format!("0x{}", hex::encode(data_hash))),
        });
    }

    if scripts.is_empty() {
        Ok(None)
    } else {
        Ok(Some(scripts))
    }
}

/// The cell's DAO lifecycle (`daoInfo`), from its record. A cell in no DAO
/// lifecycle has none: a cell of another type, and a Nervos DAO-typed cell
/// whose data is not 8 bytes (`DaoPhase::Unspendable`, lane X7), which no
/// writer records; its data decode (`dao_unspendable_cell`) says what it is.
fn lookup_dao_info(
    state: &AppState,
    tx_hash: &[u8],
    output_index: i16,
) -> anyhow::Result<Option<DaoInfo>> {
    let store = &state.store;
    let context = format!("DAO cell 0x{}:{output_index}", hex::encode(tx_hash));

    // the one reading of which DAO record a cell is (`resolve_dao_cell_record`: a deposit by its
    // out point, a request through its withdrawal index, back-checked; lane J6, READ-J6 L3)
    let entry = store
        .resolve_dao_cell_record(tx_hash, output_index)?
        .map(|record| match record {
            ckbadger_store::DaoCellRecord::Deposit { entry, .. }
            | ckbadger_store::DaoCellRecord::Request { entry, .. } => entry,
        });
    let Some(entry) = entry else {
        return Ok(None);
    };

    let (dao_status, compensation_state) = match entry.status {
        0 => ("deposited", DaoCompensationState::Accruing),
        1 => ("withdrawing", DaoCompensationState::Frozen),
        2 => ("withdrawn", DaoCompensationState::Claimed),
        _ => anyhow::bail!("{context} has invalid DAO status {}", entry.status),
    };

    // Get block header for deposit timestamp
    let timestamp_for_block = |bn: i64| -> anyhow::Result<String> {
        let header = store
            .get_block_header(bn)
            .map_err(|error| anyhow::anyhow!("{context} block {bn} header read: {error}"))?
            .ok_or_else(|| anyhow::anyhow!("{context} missing block {bn} header"))?;
        let timestamp =
            chrono::DateTime::from_timestamp_millis(header.timestamp).ok_or_else(|| {
                anyhow::anyhow!(
                    "{context} block {bn} invalid timestamp {}",
                    header.timestamp
                )
            })?;
        Ok(timestamp.to_rfc3339())
    };
    let deposit_timestamp = timestamp_for_block(entry.deposit_block_number)?;
    let withdraw_request_timestamp = entry
        .withdraw_request_block
        .map(timestamp_for_block)
        .transpose()?;
    let withdraw_timestamp = entry.withdraw_block.map(timestamp_for_block).transpose()?;

    // The one lifecycle computation the address and DAO routes make:
    // `dao_compensation_for_entry_at` at the tip of this request's read view.
    // Every block the row names has a header in that view (its timestamp was
    // read above), so none is past the tip: a deposit accrues up to the tip, a
    // request is fixed at its own AR, a completion answers its stored claim
    // (which the function checks against that AR).
    let (tip_block, tip_ar, _, _) =
        super::dao::resolve_latest_block_and_ar(state, "cell compensation")
            .map_err(|(_, error)| anyhow::anyhow!("{context}: {}", error.0.message))?;
    let breakdown = ckbadger_store::dao_compensation_for_entry_at(&entry, tip_block, tip_ar)
        .map_err(|error| anyhow::anyhow!("{context} compensation: {error:#}"))?;
    let (compensation, compensation_at_block) = match compensation_state {
        DaoCompensationState::Accruing => (breakdown.unclaimed, Some(tip_block)),
        DaoCompensationState::Frozen => (breakdown.unclaimed, entry.withdraw_request_block),
        DaoCompensationState::Claimed => (breakdown.claimed, entry.withdraw_block),
    };
    let compensation_at_block = compensation_at_block.ok_or_else(|| {
        anyhow::anyhow!(
            "{context} status {} names no block for its compensation",
            entry.status
        )
    })?;
    let compensation = u128::try_from(compensation)
        .map_err(|_| anyhow::anyhow!("{context} negative compensation {compensation}"))?;

    Ok(Some(DaoInfo {
        is_dao_cell: true,
        dao_status: dao_status.to_string(),
        deposit_block_number: entry.deposit_block_number,
        deposit_timestamp,
        withdraw_request_block: entry.withdraw_request_block,
        withdraw_request_timestamp,
        withdraw_block: entry.withdraw_block,
        withdraw_timestamp,
        compensation: compensation.to_string(),
        compensation_ckb: shannon_to_ckb_u128(compensation),
        compensation_state,
        compensation_at_block,
        estimated_apc: None,
    }))
}

async fn get_cell(
    State(state): State<Arc<AppState>>,
    axum::extract::Path((tx_hash, output_index)): axum::extract::Path<(String, i32)>,
) -> ApiResult<CellDetailResponse> {
    let network = state.network();
    let hash_bytes = parse_hash32(&tx_hash, "tx_hash")?;

    // The old `as i16` wrapped: output 65536 became output 0 and this handler
    // served output 0's body as the requested outpoint.
    let output_idx = parse_output_index(output_index, "output index")?;

    // Absence is a 404; any present marker is then validated by the shared
    // canonical proof below (including the illegal double-marker case).
    let has_live = state
        .store
        .get_cell(&hash_bytes, output_idx, &state.append_only_store)
        .map_err(|error| ApiError::internal(format!("cell marker read: {error}")))?
        .is_some();
    let has_consumed = state
        .store
        .get_consumed_cell_info(&hash_bytes, output_idx, &state.append_only_store)
        .map_err(|error| ApiError::internal(format!("consumed cell marker read: {error}")))?
        .is_some();
    if !has_live && !has_consumed {
        return Err(ApiError::not_found("Cell not found"));
    }

    // Share the NFT history proof boundary: both markers, canonical transaction
    // locations, output bounds and consumer ordering have one validation path.
    let canonical =
        super::asset_history::canonical_version_at(&state, &hash_bytes, &hash_bytes, output_idx)
            .map_err(|error| {
                ApiError::internal(format!(
                    "cell 0x{}:{}: {error:#}",
                    hex::encode(&hash_bytes),
                    output_idx
                ))
            })?;
    let status_str = if canonical.response.is_live {
        "live"
    } else {
        "dead"
    };
    let consumed_at_block = canonical.response.consumed_at_block;
    let consumed_by_tx = canonical.response.consumed_by_tx.clone();
    let owner_address = canonical.response.owner_address.clone();
    let info =
        ckbadger_store::PositionedCellInfo::new(canonical.cell, canonical.response.block_number);

    // Use the cell's own stored hash_type (not from script_info, which is a canonical
    // default and may differ from the actual per-cell hash_type). Only 0/1/2/4 are
    // valid on chain, so anything else is upstream store corruption and must be
    // reported, not rendered as a guess — the same rule `get_address` applies, via
    // the same `hash_type_to_str` so this module keeps one conversion path.
    let outpoint = format!("0x{}:{}", hex::encode(&hash_bytes), output_idx);
    let lock_hash_type_num: i16 = info.lock_hash_type;
    let lock_hash_type_str = hash_type_to_str(lock_hash_type_num).ok_or_else(|| {
        ApiError::internal(format!(
            "invalid stored lock hash_type: outpoint={}, hash_type={}",
            outpoint, lock_hash_type_num
        ))
    })?;

    let type_script = if let Some(code_hash) = info.type_code_hash.as_ref() {
        // Use the cell's own stored type_hash_type (not script_info canonical
        // default). A cell that has a type code_hash always had a hash_type on
        // chain, so a missing one is an incomplete indexer write, not a default.
        let type_hash_type_num: i16 = info.type_hash_type.ok_or_else(|| {
            ApiError::internal(format!(
                "cell has a type script code_hash but no stored type hash_type: outpoint={}",
                outpoint
            ))
        })?;
        let type_hash_type_str = hash_type_to_str(type_hash_type_num).ok_or_else(|| {
            ApiError::internal(format!(
                "invalid stored type hash_type: outpoint={}, hash_type={}",
                outpoint, type_hash_type_num
            ))
        })?;
        Some(ScriptResponse {
            code_hash: format!("0x{}", hex::encode(code_hash)),
            hash_type: type_hash_type_str.to_string(),
            args: format!(
                "0x{}",
                info.type_args
                    .as_ref()
                    .map_or_else(String::new, hex::encode)
            ),
        })
    } else {
        None
    };

    // Every cell has a lock, so it always has an address: the one
    // `canonical_version_at` encoded (and failed on, naming the outpoint).
    let address = owner_address;

    let node_tx = if let Some(reader) = state.ckb_store.as_ref() {
        let hash: [u8; 32] = hash_bytes.as_slice().try_into().expect("validated hash");
        Some(
            reader
                .get_transaction(&hash)
                .map_err(ApiError::node_store)?
                .ok_or_else(|| {
                    ApiError::internal(format!(
                        "cell transaction for {outpoint} missing from CKB RocksDB"
                    ))
                })?,
        )
    } else {
        None
    };
    if info.data_size > 0 && node_tx.is_none() {
        return Err(ApiError::internal(format!(
            "cell data for {outpoint} requires CKB RocksDB reader"
        )));
    }
    let raw_output_bytes = node_tx
        .as_ref()
        .map(|tx| {
            tx.outputs()
                .get(output_index as usize)
                .map(|output| output.as_slice().to_vec())
                .ok_or_else(|| {
                    ApiError::internal(format!(
                        "cell output for {outpoint} missing from CKB RocksDB"
                    ))
                })
        })
        .transpose()?;
    let cell_data = Some(if let Some(tx) = node_tx.as_ref() {
        let data = tx
            .outputs_data()
            .get(output_index as usize)
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "cell data output for {outpoint} missing from CKB RocksDB"
                ))
            })?
            .raw_data()
            .to_vec();
        if data.len() != info.data_size as usize {
            return Err(ApiError::internal(format!(
                "cell data size mismatch for {outpoint}: payload={} node={}",
                info.data_size,
                data.len()
            )));
        }
        data
    } else {
        Vec::new()
    });

    let dep_group_result =
        cell_data
            .as_ref()
            .map(|d| parse_dep_group(d))
            .unwrap_or(DepGroupParseResult {
                is_dep_group: false,
                items: None,
            });

    // Compute data_hash from cell data for code_cell lookup
    let data_hash = cell_data.as_ref().map(|d| {
        use ckb_hash::new_blake2b;
        let mut hasher = new_blake2b();
        hasher.update(d);
        let mut hash = vec![0u8; 32];
        hasher.finalize(&mut hash);
        hash
    });

    // Only code resolves a script to a cell: a cell whose data is not code
    // (`keys::is_code_cell`) serves none.
    let code_cell_of = match (cell_data.as_deref(), data_hash.as_ref()) {
        (Some(data), Some(dh)) if ckbadger_store::keys::is_code_cell(data) => {
            lookup_code_cell_scripts(
                &state,
                dh,
                info.type_script_hash().map(|hash| hash.to_vec()).as_ref(),
            )?
        }
        _ => None,
    };
    // A binary that does not parse is chain data: described in `elf`, the
    // cell still served (lane B, B1).
    let elf = cell_data.as_deref().and_then(cell_elf::read);
    let code_cell = if elf.is_some() {
        let hash = data_hash.as_ref().expect("ELF bytes were hashed");
        let mut current_references = Vec::new();
        for (reference_hash, hash_type_num, hash_type_name) in [
            (hash.as_slice(), 0u8, "data"),
            (hash.as_slice(), 2u8, "data1"),
            (hash.as_slice(), 4u8, "data2"),
        ]
        .into_iter()
        .chain(
            info.type_script_hash()
                .as_ref()
                .map(|type_hash| (type_hash.as_slice(), 1u8, "type")),
        ) {
            if hash_type_num == 1 {
                let current = state
                    .store
                    .get_script_reference_version_hash(1, reference_hash)
                    .map_err(|error| {
                        ApiError::internal(format!(
                            "code cell type resolution read: {outpoint}: {error}"
                        ))
                    })?;
                if current.as_deref() != Some(hash.as_slice()) {
                    continue;
                }
            }
            if let Some(reference) = state
                .store
                .get_script_reference_info(hash_type_num, reference_hash)
                .map_err(|error| {
                    ApiError::internal(format!("code cell reference read: {outpoint}: {error}"))
                })?
            {
                current_references.push(CodeCellReference {
                    reference_hash: format!("0x{}", hex::encode(reference_hash)),
                    hash_type: hash_type_name.into(),
                    lock_live_cells_count: reference.lock_live_cells_count,
                    type_live_cells_count: reference.type_live_cells_count,
                });
            }
        }
        Some(CodeCellEvidence {
            version_hash: format!("0x{}", hex::encode(hash)),
            current_references,
            upgrade_cohort: code_cell_upgrade_cohort(
                &state,
                node_tx
                    .as_ref()
                    .expect("ELF data requires original transaction"),
                &hash_bytes,
                &outpoint,
            )?,
            type_id_versions: code_cell_type_id_versions(
                &state,
                hash,
                info.type_script_hash().as_ref().map(|hash| hash.as_slice()),
                &outpoint,
            )?,
        })
    } else {
        None
    };

    // The protocol's one read of this cell (re-sync round C), made once for
    // the data decode and the display; the witness at the cell's own output
    // index in its creating transaction holds a `.cell` name's records.
    let own_witness = node_tx
        .as_ref()
        .and_then(|tx| tx.witnesses().get(output_index as usize))
        .map(|witness| witness.raw_data());
    let protocol_read = match (type_script.as_ref(), cell_data.as_ref()) {
        (Some(script), Some(data)) => super::transaction_cells::read_cell(
            script,
            data,
            state.network(),
            own_witness.as_deref(),
        )
        .map_err(|e| ApiError::internal(format!("cell {outpoint} protocol read: {e:#}")))?,
        _ => ProtocolCellRead::NoItemProtocol,
    };

    let mut data_analysis = cell_data
        .as_ref()
        .map(|d| analyze_cell_data(network, &info, d, &protocol_read))
        .transpose()
        .map_err(|e| {
            ApiError::internal(format!(
                "cell data analysis failed: outpoint={outpoint}: {e:#}"
            ))
        })?;

    let udt_standard = info
        .type_code_hash
        .as_ref()
        .zip(info.type_hash_type)
        .and_then(|(code_hash, hash_type)| {
            ckbadger_indexer::parser::udt::UdtParser::is_udt_code_hash_bytes(
                network, code_hash, hash_type,
            )
        });
    if let (Some(analysis), Some(type_hash), Some(standard), Some(data)) = (
        &mut data_analysis,
        &info.type_script_hash(),
        udt_standard,
        cell_data.as_deref(),
    ) {
        let token = crate::token_identity::get_token(&state.store, type_hash)
            .map_err(|e| ApiError::internal(e.to_string()))?;
        match super::transaction_cells::read_udt_amount(&standard, data) {
            super::transaction_cells::UdtAmountReading::Amount(_) => {
                let token = token.ok_or_else(|| {
                    ApiError::internal(format!(
                        "recognized token cell {outpoint} lacks indexed TokenInfo"
                    ))
                })?;
                enrich_token_decode(analysis, &token)
                    .map_err(|e| ApiError::internal(e.to_string()))?;
            }
            super::transaction_cells::UdtAmountReading::NoAmount { reason } => {
                analysis.token = Some(
                    no_amount_token_decode(token.as_ref(), reason)
                        .map_err(|e| ApiError::internal(format!("cell {outpoint}: {e:#}")))?,
                );
            }
        }
    }

    let occupied_capacity_breakdown = estimated_occupied_capacity_breakdown(&info);
    let occupied_capacity = info.occupied_capacity();

    let is_satoshi = info.created_at_block == 0
        && ckbadger_common::burn_policy::burn_policy(&state.ckb_network)
            .is_some_and(|p| info.lock_args.as_slice() == p.lock_args);
    let (cell_type, virtual_occupied_capacity) = if is_satoshi {
        let virtual_occupied = state.genesis_baseline()?.virtual_occupied;
        (
            Some("genesis_special_burn".to_string()),
            Some(virtual_occupied.to_string()),
        )
    } else {
        (None, None)
    };

    let timestamp_at = |block: i64| -> Result<(i64, String, CellEpochResponse), ApiRouteError> {
        let header = state
            .store
            .get_block_header(block)
            .map_err(|error| {
                ApiError::internal(format!(
                    "cell {outpoint} block {block} header read: {error}"
                ))
            })?
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "cell {outpoint} missing indexed block {block} header"
                ))
            })?;
        let date = chrono::DateTime::from_timestamp_millis(header.timestamp).ok_or_else(|| {
            ApiError::internal(format!(
                "cell {outpoint} block {block} invalid timestamp {}",
                header.timestamp
            ))
        })?;
        let epoch = CellEpochResponse {
            number: header.epoch_number,
            index: header.epoch_index,
            length: header.epoch_length,
        };
        Ok((header.chain_time_ms, date.to_rfc3339(), epoch))
    };
    let (created_ms, created_timestamp, created_epoch) = timestamp_at(info.created_at_block)?;
    let (spent_timestamp, lifetime_ms) = if let Some(block) = consumed_at_block {
        let (spent_ms, timestamp, _) = timestamp_at(block)?;
        let lifetime = spent_ms.checked_sub(created_ms).ok_or_else(|| {
            ApiError::internal(format!(
                "cell {outpoint} lifetime overflow: created={created_ms} spent={spent_ms}"
            ))
        })?;
        if lifetime < 0 {
            return Err(ApiError::internal(format!(
                "cell {outpoint} spent before creation: created={created_ms} spent={spent_ms}"
            )));
        }
        (Some(timestamp), Some(lifetime))
    } else {
        (None, None)
    };
    let (live_age_ms, live_age_at_block) = if consumed_at_block.is_none() {
        if let Some((tip_block, tip_header)) =
            state.store.get_sync_tip_block().map_err(|error| {
                ApiError::internal(format!("cell {outpoint} sync tip read: {error}"))
            })?
        {
            if tip_block < info.created_at_block {
                return Err(ApiError::internal(format!(
                    "cell {outpoint} created at block {} beyond indexed tip {tip_block}",
                    info.created_at_block
                )));
            }
            (
                Some(
                    tip_header
                        .chain_time_ms
                        .checked_sub(created_ms)
                        .ok_or_else(|| {
                            ApiError::internal(format!(
                                "cell {outpoint} live age overflow at tip {tip_block}"
                            ))
                        })?,
                ),
                Some(tip_block),
            )
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };
    let consuming_input_index = if let Some(tx_hash) = consumed_by_tx.as_ref() {
        use ckb_types::prelude::Unpack;
        let reader = state.ckb_store.as_ref().ok_or_else(|| {
            ApiError::internal(format!(
                "spending transaction for cell {outpoint} requires CKB RocksDB reader"
            ))
        })?;
        let spent_hash: [u8; 32] = hex::decode(tx_hash.trim_start_matches("0x"))
            .expect("indexed spending transaction hash is hex")
            .try_into()
            .map_err(|_| {
                ApiError::internal(format!(
                    "cell {outpoint} has invalid consuming tx hash {tx_hash}"
                ))
            })?;
        let tx = reader
            .get_transaction(&spent_hash)
            .map_err(ApiError::node_store)?
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "spending transaction {tx_hash} for cell {outpoint} missing from CKB RocksDB"
                ))
            })?;
        let matches: Vec<usize> = tx
            .inputs()
            .into_iter()
            .enumerate()
            .filter_map(|(index, input)| {
                let prev = input.previous_output();
                let prev_index: u32 = prev.index().unpack();
                (prev.tx_hash().as_slice() == hash_bytes.as_slice()
                    && prev_index == u32::from(output_idx as u16))
                .then_some(index)
            })
            .collect();
        if matches.len() != 1 {
            return Err(ApiError::internal(format!("spending transaction {tx_hash} references cell {outpoint} {} times (expected exactly once)", matches.len())));
        }
        Some(
            u32::try_from(matches[0])
                .map_err(|_| ApiError::internal(format!("cell {outpoint} input index overflow")))?,
        )
    } else {
        None
    };

    let dao_info = lookup_dao_info(&state, &hash_bytes, output_idx)
        .map_err(|error| ApiError::internal(error.to_string()))?;

    let cell_output_molecule = cell_anatomy::cell_output(&info).map_err(|error| {
        ApiError::internal(format!(
            "CellOutput serialization failed: outpoint={outpoint}: {error:#}"
        ))
    })?;
    if let Some(raw) = raw_output_bytes {
        let serialized = hex::decode(cell_output_molecule.bytes.trim_start_matches("0x"))
            .expect("Molecule encoder returned hex");
        if raw != serialized {
            return Err(ApiError::internal(format!(
                "cell {outpoint} indexed output differs from original CKB transaction CellOutput"
            )));
        }
    }
    match (info.data_hash.as_ref(), data_hash.as_ref()) {
        (Some(indexed), Some(actual)) if indexed.as_slice() != actual.as_slice() => {
            return Err(ApiError::internal(format!(
                "cell {outpoint} data hash mismatch: indexed=0x{} actual=0x{}",
                hex::encode(indexed),
                hex::encode(actual)
            )));
        }
        (None, Some(_)) if info.data_size > 0 => {
            return Err(ApiError::internal(format!(
                "cell {outpoint} indexed data hash missing for {} bytes",
                info.data_size
            )))
        }
        (Some(_), None) => {
            return Err(ApiError::internal(format!(
                "cell {outpoint} indexed data hash exists but original bytes are unavailable"
            )))
        }
        _ => {}
    }

    let lock = ScriptResponse {
        code_hash: format!("0x{}", hex::encode(info.lock_code_hash)),
        hash_type: lock_hash_type_str.to_string(),
        args: format!("0x{}", hex::encode(&info.lock_args)),
    };
    // The cell's class, from the transaction detail's own two functions over
    // the cell's verified bytes (the data matched its indexed hash above):
    // the `cellType` and `display` that endpoint serves for this cell.
    let type_cell_type = super::transaction_structure::cell_type(network, type_script.as_ref())
        .map_err(|(_, error)| {
            ApiError::internal(format!(
                "cell {outpoint} type cell type: {}",
                error.0.message
            ))
        })?;
    let display = super::transaction_cells::from_parts(
        &state.store,
        state.network(),
        type_script.as_ref(),
        cell_data.as_deref().expect("cell data is read above"),
        super::transaction_cells::ProtocolRead::Item(match &protocol_read {
            ProtocolCellRead::Item(facts) => Some(facts),
            ProtocolCellRead::NoItemProtocol | ProtocolCellRead::Unreadable(_) => None,
        }),
        true,
    )
    .map_err(|error| ApiError::internal(format!("cell {outpoint} display: {error:#}")))?;
    let unreadable = match &protocol_read {
        ProtocolCellRead::Unreadable(cell) => Some(
            crate::utils::unread::unreadable_cell(&state.store, &hash_bytes, output_idx, cell)
                .map_err(|error| {
                    ApiError::internal(format!("cell {outpoint} unreadable: {error:#}"))
                })?,
        ),
        ProtocolCellRead::NoItemProtocol | ProtocolCellRead::Item(_) => None,
    };

    let current_spend_requirements = current_spend_requirements(&state, &info, &outpoint)?;

    ok(CellDetailResponse {
        tx_hash: format!("0x{}", hex::encode(&hash_bytes)),
        output_index: output_idx as i32,
        capacity: info.capacity.to_string(),
        used_capacity: occupied_capacity.to_string(),
        used_capacity_breakdown: occupied_capacity_breakdown,
        virtual_used_capacity: virtual_occupied_capacity,
        cell_type,
        type_cell_type,
        display,
        unreadable,
        lock_script_hash: format!("0x{}", hex::encode(info.lock_script_hash())),
        address,
        type_script_hash: info
            .type_script_hash()
            .as_ref()
            .map(|h| format!("0x{}", hex::encode(h))),
        data_size: info.data_size,
        created_at_block: info.created_at_block,
        created_timestamp,
        created_epoch,
        // The bytes were checked against the indexed hash above.
        data_hash: info
            .script_data_hash()
            .map(|hash| format!("0x{}", hex::encode(hash))),
        status: status_str.to_string(),
        consumed_at_block,
        consumed_by_tx,
        spent_timestamp,
        consuming_input_index,
        lifetime_ms,
        live_age_ms,
        live_age_at_block,
        lock,
        type_script,
        protocol_script: cell_protocol_script(network, &info),
        data: cell_data.map(|d| format!("0x{}", hex::encode(d))),
        data_analysis,
        is_dep_group: dep_group_result.is_dep_group,
        dep_group_items: dep_group_result.items,
        code_cell_of,
        cell_output_molecule,
        elf,
        code_cell,
        current_spend_requirements,
        dao_info,
    })
}

async fn get_top_addresses(
    State(state): State<Arc<AppState>>,
    Query(params): Query<TopAddressesParams>,
) -> ApiResult<Vec<TopAddressResponse>> {
    let limit = params.limit.clamp(1, 500) as usize;

    if let Some(cached) = state
        .mem_cache
        .get::<Vec<CachedAddressEntry>>(CACHE_KEY_ADDRESSES_TOP)
    {
        return ok(top_addresses_from_cache(cached, limit));
    }
    Err(ApiError::warmup_pending(
        "top addresses cache unavailable; warmup in progress",
    ))
}

async fn get_active_addresses(
    State(state): State<Arc<AppState>>,
    Query(params): Query<ActiveAddressesParams>,
) -> ApiResult<Vec<ActiveAddressResponse>> {
    let store = state.store.clone();
    let sync_status = tokio::task::spawn_blocking(move || store.get_sync_status())
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let limit = params.limit.clamp(1, 500) as usize;
    let days = params.days.clamp(1, 365);

    let store = state.store.clone();
    let min_block = tokio::task::spawn_blocking(move || {
        active_addresses_min_block(&store, sync_status.tip_block_number, days)
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))?
    .map_err(|error| ApiError::internal(error.to_string()))?;

    if let Some(cached) = state
        .mem_cache
        .get::<Vec<CachedAddressEntry>>(CACHE_KEY_ADDRESSES_ACTIVE)
    {
        return ok(active_addresses_from_cache(cached, min_block, limit));
    }
    Err(ApiError::warmup_pending(
        "active addresses cache unavailable; warmup in progress",
    ))
}

fn active_addresses_min_block(
    store: &ckbadger_store::CkbadgerStore,
    tip_block: i64,
    days: i64,
) -> anyhow::Result<i64> {
    let tip = store.get_block_header(tip_block)?.ok_or_else(|| {
        anyhow::anyhow!("missing canonical tip header for active addresses: block={tip_block}")
    })?;
    let window_ms = days
        .checked_mul(86_400_000)
        .ok_or_else(|| anyhow::anyhow!("active-address window overflow: days={days}"))?;
    let boundary_ms = tip.chain_time_ms.checked_sub(window_ms).ok_or_else(|| {
        anyhow::anyhow!(
            "active-address boundary overflow: tip={tip_block} chain_time_ms={} days={days}",
            tip.chain_time_ms
        )
    })?;
    Ok(store
        .find_last_block_at_or_before_chain_time_ms(boundary_ms)?
        .map_or(0, |block| block + 1))
}

fn top_addresses_from_cache(
    cached: Vec<CachedAddressEntry>,
    limit: usize,
) -> Vec<TopAddressResponse> {
    cached
        .into_iter()
        .take(limit)
        .map(|entry| TopAddressResponse {
            lock_script_hash: entry.lock_script_hash,
            balance: entry.balance,
            live_cells_count: entry.live_cells_count,
            transactions_count: entry.transactions_count,
        })
        .collect()
}

fn active_addresses_from_cache(
    cached: Vec<CachedAddressEntry>,
    min_block: i64,
    limit: usize,
) -> Vec<ActiveAddressResponse> {
    cached
        .into_iter()
        .filter(|entry| entry.last_activity_block >= min_block)
        .take(limit)
        .map(|entry| ActiveAddressResponse {
            lock_script_hash: entry.lock_script_hash,
            balance: entry.balance,
            live_cells_count: entry.live_cells_count,
            transactions_count: entry.transactions_count,
            last_activity_block: entry.last_activity_block,
        })
        .collect()
}

/// One `addr_txs_by_prefix` row.
///
/// The prefix index is the half of an address's history that a protocol named
/// rather than a cell recorded, so it has its own read path: verification and
/// debugging need to see it as itself, not merged into an address that may not
/// even be resolvable.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrefixTransactionResponse {
    pub tx_hash: String,
    pub block_number: i64,
    pub tx_index: i32,
    pub capacity_change: String,
    pub tx_type: String,
    pub tags: u16,
}

/// `GET /addresses/prefix/{prefix}/transactions` — the transactions a protocol
/// named this 20-byte lock-hash prefix in.
async fn get_prefix_transactions(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(prefix): axum::extract::Path<String>,
    Query(params): Query<AddressTxParams>,
) -> ApiResult<CursorPaginatedResponse<PrefixTransactionResponse>> {
    let bytes = crate::utils::hash::parse_lock_hash_prefix20(&prefix, "lock hash prefix")?;
    let limit = params.limit.clamp(1, 100) as usize;
    let cursor = parse_optional_block_tx_cursor(params.cursor.as_deref(), "cursor")?;

    let store = state.store.clone();
    let rows = tokio::task::spawn_blocking(move || {
        store.list_addr_txs_by_prefix_recent(&bytes, limit + 1, cursor)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?;

    let has_more = rows.len() > limit;
    let page = &rows[..rows.len().min(limit)];
    let next_cursor = if has_more {
        page.last()
            .map(|(block_num, tx_idx, _, _)| format!("{}:{}", block_num, tx_idx))
    } else {
        None
    };

    let txs = page
        .iter()
        .map(
            |(block_number, tx_index, tx_hash, value)| PrefixTransactionResponse {
                tx_hash: format!("0x{}", hex::encode(tx_hash)),
                block_number: *block_number,
                tx_index: *tx_index,
                capacity_change: value.capacity_change.to_string(),
                tx_type: value.tx_type_str().to_string(),
                tags: value.tags,
            },
        )
        .collect();

    ok(CursorPaginatedResponse::without_total(
        txs,
        limit as i64,
        next_cursor,
    ))
}

/// One `.cell` name an address holds.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddressDotCellNameResponse {
    pub identity_id: String,
    pub label: String,
    pub name: String,
    pub expired_at: u64,
    /// The name's unread mark as its row holds it (`utils::unread::row_mark`,
    /// the row form every list row carries: `{blockNumber, txIndex}`): a
    /// transaction made its cell one this explorer's read refuses, and the
    /// row is the last state it read; `null` otherwise.
    pub unread: Option<crate::utils::unread::UnreadMarkResponse>,
}

/// `GET /addresses/{addr}/dotcell-names` — the `.cell` names this address owns.
///
/// A name's owner is the first 20 bytes of its owner's lock script hash, so
/// the lookup is a prefix seek on the address's own lock hash — no scan, and
/// no guess about which full hash a prefix belongs to.
async fn get_address_dotcell_names(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(addr): axum::extract::Path<String>,
    Query(params): Query<AddressTxParams>,
) -> ApiResult<CursorPaginatedResponse<AddressDotCellNameResponse>> {
    let lock_hash = if is_ckb_address(&addr) {
        address_to_lock_script_hash(&addr)
            .map_err(|e| ApiError::bad_request(format!("Invalid CKB address: {}", e)))?
    } else {
        parse_hash32(&addr, "address/lock script hash")?
    };
    // Both give the 32 bytes of a lock script hash (a blake2b-256 output, a
    // parsed 32-byte hash): a layout 4 name's owner is compared whole.
    let lock_hash: [u8; 32] = lock_hash
        .as_slice()
        .try_into()
        .expect("a lock script hash is 32 bytes");
    let owner20: [u8; 20] = lock_hash[..20].try_into().expect("20 bytes");
    let limit = params.limit.clamp(1, 100) as usize;
    let cursor: Option<[u8; 20]> = match params.cursor.as_deref() {
        Some(raw) => {
            let bytes = crate::utils::hash::parse_lock_hash_prefix20(raw, ".cell name cursor")?;
            Some(
                bytes
                    .as_slice()
                    .try_into()
                    .map_err(|_| ApiError::bad_request(".cell name cursor must be 20 bytes"))?,
            )
        }
        None => None,
    };

    let store = state.store.clone();
    let ids = tokio::task::spawn_blocking(move || {
        store.list_dotcell_names_by_owner20(&owner20, cursor, limit + 1)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?;

    let has_more = ids.len() > limit;
    let page = &ids[..ids.len().min(limit)];
    let next_cursor = if has_more {
        page.last().map(|id| format!("0x{}", hex::encode(id)))
    } else {
        None
    };

    let mut rows = Vec::with_capacity(page.len());
    for id in page {
        let entry = state
            .store
            .get_identity(ckbadger_store::types::IdentityStandard::DotCell, id)
            .map_err(|e| ApiError::internal(e.to_string()))?
            .ok_or_else(|| {
                ApiError::internal(format!(
                    ".cell owner index points at a missing identity: identity_id=0x{}",
                    hex::encode(id)
                ))
            })?;
        let (label, expired_at, owner) = match &entry.extra {
            ckbadger_store::types::IdentityExtra::DotCell {
                label,
                expired_at,
                owner,
                ..
            } => (label.clone(), *expired_at, *owner),
            _ => {
                return Err(ApiError::internal(format!(
                    ".cell identity has wrong extra variant: identity_id=0x{}",
                    hex::encode(id)
                )))
            }
        };
        // The owner index keys a name by its owner's first 20 bytes; a name
        // is this address's when its owner IS the address's lock as the
        // name's data stores it (`ParticipantId::matches`): by those 20 bytes
        // under layout 3, by the whole lock hash under layout 4 (store layout
        // 15, lane "protocol drift", V).
        if !owner.matches(&lock_hash) {
            continue;
        }
        rows.push(AddressDotCellNameResponse {
            identity_id: format!("0x{}", hex::encode(id)),
            name: format!("{label}.cell"),
            label,
            expired_at,
            unread: crate::utils::unread::row_mark(entry.unread.as_ref()),
        });
    }

    ok(CursorPaginatedResponse::without_total(
        rows,
        limit as i64,
        next_cursor,
    ))
}

async fn get_address_transactions(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(addr): axum::extract::Path<String>,
    Query(params): Query<AddressTxParams>,
) -> ApiResult<CursorPaginatedResponse<AddressTransactionResponse>> {
    let lock_hash = if is_ckb_address(&addr) {
        address_to_lock_script_hash(&addr)
            .map_err(|e| ApiError::bad_request(format!("Invalid CKB address: {}", e)))?
    } else {
        parse_hash32(&addr, "address/lock script hash")?
    };

    let limit = params.limit.clamp(1, 100) as usize;

    let cursor = parse_optional_block_tx_cursor(params.cursor.as_deref(), "cursor")?;

    // Tx-pool rows are a page-one-only segment, above every committed row: a
    // pool transaction can only land in a future block. They never enter a
    // cursor, so pagination stays stable while the pool churns.
    let pool_rows = if cursor.is_none() {
        let snapshot = state.pool_mirror.load();
        let store = state.store.clone();
        let lock32: [u8; 32] = lock_hash.as_slice().try_into().map_err(|_| {
            ApiError::internal(format!(
                "address transactions expect a 32-byte lock hash, got {} bytes",
                lock_hash.len()
            ))
        })?;
        let (rows, summary) = tokio::task::spawn_blocking(move || {
            build_pool_transaction_rows(store.as_ref(), snapshot.as_ref(), &lock32)
        })
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?;
        Some((rows, summary))
    } else {
        None
    };

    // The address's recent transactions (newest first), each with its
    // AddrTxValue (capacity_change, tx_type) and its `tx_index` entry. Every
    // row is canonical: its key is the transaction's position, which
    // `tx_index` resolves (a position with no transaction is an error, never
    // a row to skip). The page reads two iterators, one `tx_index` multi_get
    // and one `block_headers` multi_get — nothing per row.
    let store = state.store.clone();
    let lock_hash_c = lock_hash.clone();
    let (addr_txs, headers) = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        let rows = store.list_addr_tx_entries_recent(&lock_hash_c, limit + 1, cursor)?;
        let mut blocks: Vec<i64> = rows.iter().take(limit).map(|(bn, _, _, _)| *bn).collect();
        blocks.sort_unstable();
        blocks.dedup();
        let headers = store.get_block_headers_batch(&blocks).map_err(|e| {
            anyhow::anyhow!("failed to read block headers (address transactions): {e:#}")
        })?;
        Ok((rows, headers))
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?;

    let has_more = addr_txs.len() > limit;
    let addr_txs: Vec<_> = addr_txs.into_iter().take(limit).collect();

    let next_cursor = if has_more {
        addr_txs
            .last()
            .map(|(block_num, tx_idx, _, _)| encode_cursor(*block_num, *tx_idx))
    } else {
        None
    };

    // Every row here is canonical, so its block header exists; a missing
    // header or an unrenderable timestamp is store corruption, reported with
    // the block rather than served as an empty timestamp.
    let mut block_timestamps: HashMap<i64, String> = HashMap::with_capacity(headers.len());
    for block_num in addr_txs.iter().map(|(block_num, ..)| *block_num) {
        if block_timestamps.contains_key(&block_num) {
            continue;
        }
        let header = headers.get(&block_num).ok_or_else(|| {
            ApiError::internal(format!(
                "missing block header for block {block_num}, which holds a canonical address transaction"
            ))
        })?;
        let ts = chrono::DateTime::from_timestamp_millis(header.timestamp)
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "block {block_num} header timestamp {} ms is out of range",
                    header.timestamp
                ))
            })?
            .to_rfc3339();
        block_timestamps.insert(block_num, ts);
    }

    let committed_txs: Vec<AddressTransactionResponse> = addr_txs
        .into_iter()
        .map(
            |(block_number, _tx_idx, tx_entry, addr_val)| -> Result<
                AddressTransactionResponse,
                (axum::http::StatusCode, axum::Json<ApiError>),
            > {
                let timestamp = block_timestamps.get(&block_number).cloned().ok_or_else(|| {
                    ApiError::internal(format!(
                        "address transaction at block {block_number} has no resolved block timestamp"
                    ))
                })?;
                let tx_hash = tx_entry.tx_hash;

                // capacity_change and tx_type come from materialized AddrTxValue — no cell reads needed.
                let capacity_change = addr_val.capacity_change;
                let tx_type = addr_val.tx_type_str();

                // fee is already DAO-corrected at index time — no compensation lookups needed.
                let fee = tx_entry.fee;

                let inputs_count = tx_entry.inputs_count;
                let outputs_count = tx_entry.outputs_count;
                let is_cellbase = tx_entry.is_cellbase;
                let tx_size = Some(crate::routes::transactions::tx_serialized_size_in_block(
                    tx_entry.tx_size,
                ));
                let (cycles, cycles_status) = crate::routes::transactions::display_cycles(
                    tx_entry.cycles, is_cellbase || block_number == 0, &tx_hash,
                )?;

                // Script labels from semantic_tags bitmap (single calculation path).
                // semantic_tags == 0 means "plain CKB transfer" → empty labels is correct.
                let script_labels = script_labels_from_semantic_tags(tx_entry.semantic_tags);

                Ok(AddressTransactionResponse {
                    tx_hash: format!("0x{}", hex::encode(tx_hash)),
                    block_number: Some(block_number),
                    tx_type: tx_type.to_string(),
                    capacity_change: (capacity_change as i128).to_string(),
                    timestamp: Some(timestamp),
                    pool_status: None,
                    time_added_to_pool: None,
                    interpretation: None,
                    inputs_count,
                    outputs_count,
                    fee: fee.to_string(),
                    is_cellbase,
                    tx_size,
                    cycles,
                    cycles_status,
                    script_labels,
                })
            },
        )
        .collect::<Result<Vec<_>, _>>()?;

    // `total` stays the COMMITTED transaction count — cell participations plus
    // protocol-named ones, through the one summing helper. Pool rows are
    // reported beside it in `pool`, never added to it.
    let total_lock: [u8; 32] = lock_hash.as_slice().try_into().map_err(|_| {
        ApiError::internal(format!(
            "address transactions expect a 32-byte lock hash, got {} bytes",
            lock_hash.len()
        ))
    })?;
    let total = state
        .store
        .address_tx_count(&total_lock)
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let (mut txs, pool) = match pool_rows {
        Some((rows, summary)) => (rows, Some(summary)),
        None => (Vec::new(), None),
    };
    txs.extend(committed_txs);

    let response = CursorPaginatedResponse::new(txs, total, limit as i64, next_cursor);
    ok(match pool {
        Some(pool) => response.with_pool(pool),
        None => response,
    })
}

/// This lock's tx-pool rows for page one, and the summary describing them:
/// the shared page-one segment, every row of it (this list takes no filter).
///
/// Every value is either the node's own exact pool-entry figure (fee, size,
/// cycles) or comes from the same derivation the indexer uses for committed
/// rows — `AddrTxValue::new` for capacity change and tx type, the semantic-tag
/// bitmap for script labels — so a row cannot change meaning when it commits.
///
/// Blocking: reads the store for the committed-wins dedup.
fn build_pool_transaction_rows(
    store: &CkbadgerStore,
    snapshot: &crate::pool::PoolSnapshot,
    lock_hash: &[u8; 32],
) -> anyhow::Result<(
    Vec<AddressTransactionResponse>,
    crate::pool::PoolSummaryResponse,
)> {
    let segment = crate::routes::address_pool::page_one_segment(store, snapshot, lock_hash)?;

    let mut rows = Vec::with_capacity(segment.rows.len());
    for row in &segment.rows {
        let record = &row.record;
        let addr_tx = &row.participant.addr_tx;
        rows.push(AddressTransactionResponse {
            tx_hash: format!("0x{}", hex::encode(record.tx_hash)),
            block_number: None,
            tx_type: addr_tx.tx_type_str().to_string(),
            capacity_change: (addr_tx.capacity_change as i128).to_string(),
            timestamp: None,
            pool_status: Some(record.pool_status.as_str().to_string()),
            time_added_to_pool: Some(
                crate::pool::pool_timestamp_rfc3339(i64::try_from(
                    record.entry.time_added_to_pool_ms,
                )?)
                .map_err(|e| anyhow::anyhow!("{e}"))?,
            ),
            interpretation: Some(crate::pool::InterpretationResponse::from(
                &record.interpretation,
            )),
            inputs_count: record.inputs_count,
            outputs_count: record.outputs_count,
            fee: record.entry.fee.to_string(),
            is_cellbase: record.is_cellbase,
            tx_size: Some(i32::try_from(record.entry.size)?),
            cycles: Some(i64::try_from(record.entry.cycles)?),
            cycles_status: "complete".into(),
            script_labels: script_labels_from_semantic_tags(record.semantic_tags),
        });
    }

    let summary =
        crate::routes::address_pool::pool_summary(snapshot, &segment.rows, segment.truncated)?;
    Ok((rows, summary))
}

async fn get_address_tokens(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(addr): axum::extract::Path<String>,
    Query(params): Query<AddressTokensParams>,
) -> ApiResult<CursorPaginatedResponse<AddressTokenResponse>> {
    let lock_hash = if is_ckb_address(&addr) {
        address_to_lock_script_hash(&addr)
            .map_err(|e| ApiError::bad_request(format!("Invalid CKB address: {}", e)))?
    } else {
        parse_hash32(&addr, "address/lock script hash")?
    };

    let limit = params.limit.clamp(1, 100) as usize;
    let cursor = params
        .cursor
        .as_deref()
        .map(parse_address_token_cursor)
        .transpose()?;

    let mut token_balances = state
        .store
        .list_address_tokens_by_balance(&lock_hash, limit + 1, cursor)
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let has_more = token_balances.len() > limit;
    if has_more {
        token_balances.truncate(limit);
    }

    let token_type_hashes: Vec<Vec<u8>> = token_balances
        .iter()
        .map(|(type_hash, _)| type_hash.clone())
        .collect();
    let store = state.store.clone();
    let token_infos = tokio::task::spawn_blocking(move || {
        crate::token_identity::get_tokens_batch(&store, &token_type_hashes)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?;
    let token_info_by_hash: HashMap<Vec<u8>, ckbadger_store::TokenInfo> = token_infos
        .into_iter()
        .map(|(type_hash, info)| match info {
            Some(info) => Ok((type_hash, info)),
            None => Err(ApiError::internal(format!(
                "missing token metadata for addr token index: lock_hash=0x{}, type_hash=0x{}",
                hex::encode(&lock_hash),
                hex::encode(&type_hash)
            ))),
        })
        .collect::<Result<_, _>>()?;

    let next_cursor: Option<String> = if has_more {
        token_balances
            .last()
            .map(|(type_hash, balance)| format!("{}:{}", balance, hex::encode(type_hash)))
    } else {
        None
    };

    let tokens: Vec<AddressTokenResponse> = token_balances
        .into_iter()
        .map(|(type_hash, balance)| {
            let token_info = token_info_by_hash.get(&type_hash).ok_or_else(|| {
                ApiError::internal(format!(
                    "missing batch token metadata after lookup: lock_hash=0x{}, type_hash=0x{}",
                    hex::encode(&lock_hash),
                    hex::encode(&type_hash)
                ))
            })?;
            Ok(AddressTokenResponse {
                type_script_hash: format!("0x{}", hex::encode(&type_hash)),
                standard: token_info.standard.clone(),
                name: token_info.name.clone(),
                symbol: token_info.symbol.clone(),
                decimals: token_info.decimals.map(|d| d as i16),
                icon_url: token_info.icon_url.clone(),
                balance: balance.to_string(),
            })
        })
        .collect::<Result<_, _>>()?;

    ok(CursorPaginatedResponse::without_total(
        tokens,
        limit as i64,
        next_cursor,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ckbadger_store::batch::StoreBatch;
    use ckbadger_store::LiveCellInfo;
    use ckbadger_store::TxIndexEntry;

    /// `analyze_cell_data` with the one read the cell page makes for it
    /// (`get_cell`): mainnet, `own_witness` the witness at the cell's own
    /// output index in its creating transaction.
    fn analyze_with(
        info: &ckbadger_store::PositionedCellInfo,
        data: &[u8],
        own_witness: Option<&[u8]>,
    ) -> anyhow::Result<CellDataAnalysis> {
        analyze_on_with(
            ckbadger_indexer::parser::registry::Network::Mainnet,
            info,
            data,
            own_witness,
        )
    }

    /// [`analyze_with`] on `network`'s pairs (re-sync round E, rule 1: a
    /// testnet capture is read as testnet's).
    fn analyze_on_with(
        network: ckbadger_indexer::parser::registry::Network,
        info: &ckbadger_store::PositionedCellInfo,
        data: &[u8],
        own_witness: Option<&[u8]>,
    ) -> anyhow::Result<CellDataAnalysis> {
        let read = match (info.type_code_hash.as_ref(), info.type_hash_type) {
            (Some(code_hash), Some(hash_type)) => super::super::transaction_cells::read_cell(
                &ScriptResponse {
                    code_hash: format!("0x{}", hex::encode(code_hash)),
                    hash_type: hash_type_to_str(hash_type).unwrap().to_string(),
                    args: format!(
                        "0x{}",
                        hex::encode(info.type_args.as_deref().unwrap_or_default())
                    ),
                },
                data,
                network,
                own_witness,
            )?,
            _ => ProtocolCellRead::NoItemProtocol,
        };
        analyze_cell_data(network, info, data, &read)
    }

    fn analyze_testnet(
        info: &ckbadger_store::PositionedCellInfo,
        data: &[u8],
    ) -> anyhow::Result<CellDataAnalysis> {
        analyze_on_with(
            ckbadger_indexer::parser::registry::Network::Testnet,
            info,
            data,
            None,
        )
    }

    fn analyze(
        info: &ckbadger_store::PositionedCellInfo,
        data: &[u8],
    ) -> anyhow::Result<CellDataAnalysis> {
        analyze_with(info, data, None)
    }

    fn encode_molecule_bytes(input: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(4 + input.len());
        out.extend_from_slice(&(input.len() as u32).to_le_bytes());
        out.extend_from_slice(input);
        out
    }

    fn make_spore_data(content_type: &str, content: &[u8], cluster_id: Option<&[u8]>) -> Vec<u8> {
        let content_type_bytes = encode_molecule_bytes(content_type.as_bytes());
        let content_bytes = encode_molecule_bytes(content);
        let cluster_bytes = cluster_id.map(encode_molecule_bytes);

        let offset_content_type = 16u32;
        let offset_content = offset_content_type + content_type_bytes.len() as u32;
        let offset_cluster = offset_content + content_bytes.len() as u32;
        let total_size = offset_cluster + cluster_bytes.as_ref().map_or(0u32, |b| b.len() as u32);

        let mut out = Vec::new();
        out.extend_from_slice(&total_size.to_le_bytes());
        out.extend_from_slice(&offset_content_type.to_le_bytes());
        out.extend_from_slice(&offset_content.to_le_bytes());
        out.extend_from_slice(&offset_cluster.to_le_bytes());
        out.extend_from_slice(&content_type_bytes);
        out.extend_from_slice(&content_bytes);
        if let Some(bytes) = cluster_bytes {
            out.extend_from_slice(&bytes);
        }
        out
    }

    fn make_cluster_data(name: &str, description: &str) -> Vec<u8> {
        let name_bytes = encode_molecule_bytes(name.as_bytes());
        let desc_bytes = encode_molecule_bytes(description.as_bytes());
        let offset_name = 16u32;
        let offset_desc = offset_name + name_bytes.len() as u32;
        let offset_end = offset_desc + desc_bytes.len() as u32;

        let mut out = Vec::new();
        out.extend_from_slice(&offset_end.to_le_bytes());
        out.extend_from_slice(&offset_name.to_le_bytes());
        out.extend_from_slice(&offset_desc.to_le_bytes());
        out.extend_from_slice(&offset_end.to_le_bytes());
        out.extend_from_slice(&name_bytes);
        out.extend_from_slice(&desc_bytes);
        out
    }

    fn make_mnft_vartext(value: &str) -> Vec<u8> {
        let bytes = value.as_bytes();
        let mut out = Vec::with_capacity(2 + bytes.len());
        out.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
        out.extend_from_slice(bytes);
        out
    }

    /// The mainnet-derived `baseline.virtual_occupied` (shannons): the genesis
    /// burnt capacity (8.4B CKB) times the 6/10 occupied ratio == 504e15.
    const VIRTUAL_OCCUPIED_MAINNET: i128 = 504_000_000_000_000_000;

    fn make_payload() -> LiveCellInfo {
        LiveCellInfo {
            capacity: 10000000000,
            lock_code_hash: [1u8; 32],
            lock_hash_type: 1,
            lock_args: vec![2u8; 20],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        }
    }

    /// Review P1-4: a Type ID upgrade whose previous cell had empty data
    /// reports CKB's zero data hash as the previous version (the hash a
    /// script references, as the cell page serves it), not the blake2b of
    /// zero bytes the payload stores.
    #[test]
    fn upgrade_versions_serve_the_zero_hash_of_an_empty_previous_cell() {
        let stored_empty_hash: [u8; 32] = ckb_hash::blake2b_256([]);
        let previous = LiveCellInfo {
            data_size: 0,
            data_hash: Some(stored_empty_hash),
            ..make_payload()
        };
        let current = b"\x7fELF\x02\x01\x01code";
        let (previous_hash, current_hash, changed) = upgrade_versions(&previous, current);
        assert_eq!(previous_hash, Some(format!("0x{}", "00".repeat(32))));
        assert_eq!(
            current_hash,
            format!("0x{}", hex::encode(ckb_hash::blake2b_256(current)))
        );
        assert_eq!(changed, Some(true));

        // A non-empty previous binary keeps its stored hash.
        let same = LiveCellInfo {
            data_size: i32::try_from(current.len()).unwrap(),
            data_hash: Some(ckb_hash::blake2b_256(current)),
            ..make_payload()
        };
        let (previous_hash, _, changed) = upgrade_versions(&same, current);
        assert_eq!(previous_hash, Some(current_hash));
        assert_eq!(changed, Some(false));
    }

    fn make_info() -> ckbadger_store::PositionedCellInfo {
        ckbadger_store::PositionedCellInfo::new(make_payload(), 100)
    }

    /// A fixture's typed cell is under its code hash's registered pair (the
    /// registry's first pair with that code hash; `type` for an unknown one)
    /// unless it sets a hash type: a type script is a pair
    /// (resync/protocol-pairs).
    fn positioned(mut cell: LiveCellInfo) -> ckbadger_store::PositionedCellInfo {
        let network = ckbadger_indexer::parser::registry::Network::Mainnet;
        if let (Some(code_hash), None) = (cell.type_code_hash, cell.type_hash_type) {
            cell.type_hash_type = Some(
                PROTOCOL_REGISTRY
                    .protocol_pairs_on(network)
                    .filter(|((hash, _), _)| *hash == code_hash.as_slice())
                    .map(|((_, hash_type), _)| i16::from(hash_type))
                    .min()
                    .unwrap_or(1),
            );
        }
        ckbadger_store::PositionedCellInfo::new(cell, 100)
    }

    /// D-4b: the Type ID upgrade cohort follows only the consensus Type ID
    /// script (`keys::is_type_id_script`): the Type ID code hash referenced by
    /// `type`; the same code hash referenced by `data` or `data1`, or another
    /// code hash by `type`, is not one.
    #[test]
    fn upgrade_cohort_recognises_only_the_consensus_type_id_script() {
        use ckb_types::{core::ScriptHashType, packed, prelude::*};
        let script = |code_hash: [u8; 32], hash_type: ScriptHashType| {
            packed::Script::new_builder()
                .code_hash(packed::Byte32::new(code_hash))
                .hash_type(hash_type.into())
                .args(ckb_types::bytes::Bytes::from(vec![0x4b; 32]).pack())
                .build()
        };
        let type_id = ckbadger_store::keys::TYPE_ID_CODE_HASH;
        assert!(is_type_id_type_script(&script(
            type_id,
            ScriptHashType::Type
        )));
        assert!(!is_type_id_type_script(&script(
            type_id,
            ScriptHashType::Data
        )));
        assert!(!is_type_id_type_script(&script(
            type_id,
            ScriptHashType::Data1
        )));
        let mut other = type_id;
        other[0] = 1;
        assert!(!is_type_id_type_script(&script(
            other,
            ScriptHashType::Type
        )));
    }

    #[test]
    fn test_parse_dep_group_valid() {
        // 2 outpoints: count(4) + 2 * 36 = 76 bytes
        let mut data = Vec::new();
        data.extend_from_slice(&2u32.to_le_bytes());
        // OutPoint 1: 32 bytes tx_hash + 4 bytes index
        data.extend_from_slice(&[1u8; 32]);
        data.extend_from_slice(&0u32.to_le_bytes());
        // OutPoint 2
        data.extend_from_slice(&[2u8; 32]);
        data.extend_from_slice(&1u32.to_le_bytes());

        let result = parse_dep_group(&data);
        assert!(result.is_dep_group);
        assert!(result.items.is_some());
        let items = result.items.unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].output_index, 0);
        assert_eq!(items[1].output_index, 1);
    }

    #[test]
    fn test_parse_dep_group_invalid_size() {
        let data = vec![0u8; 10];
        let result = parse_dep_group(&data);
        assert!(!result.is_dep_group);
    }

    /// The cell page's dep group display rule: a structurally valid dep group
    /// is shown as one up to `DEP_GROUP_DISPLAY_MAX_MEMBERS` members.
    #[test]
    fn dep_group_display_rule_caps_the_member_count() {
        let group = |members: usize| {
            let mut data = (members as u32).to_le_bytes().to_vec();
            for member in 0..members {
                data.extend_from_slice(&[(member % 251) as u8; 32]);
                data.extend_from_slice(&(member as u32).to_le_bytes());
            }
            data
        };
        let at_cap = group(DEP_GROUP_DISPLAY_MAX_MEMBERS);
        let parsed = parse_dep_group(&at_cap);
        assert!(parsed.is_dep_group);
        assert_eq!(parsed.items.unwrap().len(), DEP_GROUP_DISPLAY_MAX_MEMBERS);
        let over_cap = group(DEP_GROUP_DISPLAY_MAX_MEMBERS + 1);
        let parsed = parse_dep_group(&over_cap);
        assert!(!parsed.is_dep_group);
        assert!(parsed.items.is_none());
    }

    #[test]
    fn test_parse_dep_group_zero_count() {
        let mut data = Vec::new();
        data.extend_from_slice(&0u32.to_le_bytes());
        let result = parse_dep_group(&data);
        assert!(!result.is_dep_group);
    }

    #[test]
    fn test_parse_hash_type() {
        assert_eq!(parse_hash_type("data"), Some(0));
        assert_eq!(parse_hash_type("type"), Some(1));
        assert_eq!(parse_hash_type("data1"), Some(2));
        assert_eq!(parse_hash_type("data2"), Some(4));
        assert_eq!(parse_hash_type("invalid"), None);
    }

    #[test]
    fn test_cell_info_to_response_normal() {
        let info = make_info();
        let tx_hash = vec![3u8; 32];
        let resp =
            cell_info_to_response(&tx_hash, 0, &info, "mainnet", VIRTUAL_OCCUPIED_MAINNET).unwrap();
        assert_eq!(resp.output_index, 0);
        assert_eq!(resp.capacity, "10000000000");
        assert!(resp.cell_type.is_none());
        assert!(resp.virtual_used_capacity.is_none());
        assert!(resp.udt_amount.is_none());
    }

    #[test]
    fn type_reference_candidates_exclude_other_anchors_and_consumed_copies() {
        // The type args tell the anchors apart; `wanted` is the derived
        // type script hash of the wanted anchor's cells.
        let wanted_args = vec![0x11; 32];
        let other_args = vec![0x22; 32];
        let version = vec![0x33; 32];
        let typed = |args: Vec<u8>| {
            let mut payload = make_payload();
            payload.type_code_hash = Some([0x44; 32]);
            payload.type_hash_type = Some(1);
            payload.type_args = Some(args);
            positioned(payload)
        };
        let wanted = typed(wanted_args.clone())
            .type_script_hash()
            .unwrap()
            .to_vec();
        let place = ckbadger_store::CodeCellPlace {
            tx_index: 0,
            timestamp_ms: 0,
        };
        let entries = vec![
            (vec![1; 32], 0, typed(other_args), true, place),
            (vec![2; 32], 0, typed(wanted_args.clone()), false, place),
            (vec![3; 32], 0, typed(wanted_args), true, place),
        ];
        let (live, historical) = eligible_reference_cells(1, &wanted, &version, entries);
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].tx_hash, format!("0x{}", hex::encode([3; 32])));
        assert_eq!(historical.len(), 1);
        assert_eq!(historical[0].tx_hash, format!("0x{}", hex::encode([2; 32])));
        assert_eq!(
            available_reference_resolution("resolved", std::slice::from_ref(&version), &live),
            "resolved"
        );
        assert_eq!(
            available_reference_resolution("resolved", &[version], &[]),
            "unavailable"
        );
    }

    #[test]
    fn type_id_reactivation_keeps_original_binary_version_ordinal() {
        let mut seen = HashMap::new();
        let sequence = ["binary-a", "binary-b", "binary-a", "binary-c"];
        let result: Vec<_> = sequence
            .iter()
            .map(|binary| version_ordinal(&mut seen, binary))
            .collect();
        assert_eq!(result, vec![(1, false), (2, false), (1, true), (3, false)]);
    }

    #[test]
    fn test_cell_info_to_response_preserves_udt_amount() {
        let info = LiveCellInfo {
            udt_amount: Some(12_345),
            ..make_payload()
        };
        let info = positioned(info);
        let tx_hash = vec![4u8; 32];
        let resp =
            cell_info_to_response(&tx_hash, 1, &info, "mainnet", VIRTUAL_OCCUPIED_MAINNET).unwrap();
        assert_eq!(resp.udt_amount.as_deref(), Some("12345"));
    }

    /// A genesis (block 0) output whose lock args equal the Satoshi dead-address
    /// pubkey hash is tagged `genesis_special_burn` and reports the network's
    /// derived `baseline.virtual_occupied` as `virtualUsedCapacity`.
    #[test]
    fn test_cell_info_to_response_genesis_satoshi_burn_tagged() {
        use ckbadger_common::dao::SATOSHI_PUBKEY_HASH;
        let payload = LiveCellInfo {
            lock_args: SATOSHI_PUBKEY_HASH.to_vec(),
            ..make_payload()
        };
        // created_at_block == 0 -> genesis output
        let info = ckbadger_store::PositionedCellInfo::new(payload, 0);
        let tx_hash = vec![5u8; 32];
        let resp =
            cell_info_to_response(&tx_hash, 0, &info, "mainnet", VIRTUAL_OCCUPIED_MAINNET).unwrap();
        assert_eq!(resp.cell_type.as_deref(), Some("genesis_special_burn"));
        assert_eq!(
            resp.virtual_used_capacity.as_deref(),
            Some("504000000000000000")
        );
    }

    /// A Satoshi-args output that is NOT at genesis (block > 0) is not tagged;
    /// nor is a genesis output with non-Satoshi lock args.
    #[test]
    fn test_cell_info_to_response_non_genesis_or_non_satoshi_not_tagged() {
        use ckbadger_common::dao::SATOSHI_PUBKEY_HASH;
        // Satoshi args but block 100 -> not a genesis burn cell.
        let satoshi_non_genesis = ckbadger_store::PositionedCellInfo::new(
            LiveCellInfo {
                lock_args: SATOSHI_PUBKEY_HASH.to_vec(),
                ..make_payload()
            },
            100,
        );
        let tx_hash = vec![6u8; 32];
        let resp = cell_info_to_response(
            &tx_hash,
            0,
            &satoshi_non_genesis,
            "mainnet",
            VIRTUAL_OCCUPIED_MAINNET,
        )
        .unwrap();
        assert!(resp.cell_type.is_none());
        assert!(resp.virtual_used_capacity.is_none());

        // Genesis (block 0) but non-Satoshi args -> not tagged.
        let genesis_non_satoshi = ckbadger_store::PositionedCellInfo::new(make_payload(), 0);
        let resp = cell_info_to_response(
            &tx_hash,
            0,
            &genesis_non_satoshi,
            "mainnet",
            VIRTUAL_OCCUPIED_MAINNET,
        )
        .unwrap();
        assert!(resp.cell_type.is_none());
        assert!(resp.virtual_used_capacity.is_none());
    }

    #[test]
    fn test_estimated_occupied_capacity_breakdown_without_type_script() {
        let info = LiveCellInfo {
            data_size: 16,
            ..make_payload()
        };
        let info = positioned(info);

        let breakdown = estimated_occupied_capacity_breakdown(&info);
        assert_eq!(breakdown.capacity_field_bytes, 8);
        assert_eq!(breakdown.lock_script_bytes, 53);
        assert_eq!(breakdown.type_script_bytes, 0);
        assert_eq!(breakdown.data_bytes, 16);
        assert_eq!(breakdown.total_bytes, 77);
    }

    #[test]
    fn test_estimated_occupied_capacity_breakdown_with_type_script() {
        let info = LiveCellInfo {
            type_code_hash: Some([4u8; 32]),
            type_args: Some(vec![5u8; 24]),
            data_size: 16,
            ..make_payload()
        };
        let info = positioned(info);

        let breakdown = estimated_occupied_capacity_breakdown(&info);
        assert_eq!(breakdown.capacity_field_bytes, 8);
        assert_eq!(breakdown.lock_script_bytes, 53);
        assert_eq!(breakdown.type_script_bytes, 57);
        assert_eq!(breakdown.data_bytes, 16);
        assert_eq!(breakdown.total_bytes, 134);
    }

    #[test]
    fn token_decode_formats_decimals_without_rounding_or_guessing() {
        let mut analysis = CellDataAnalysis {
            token: None,
            heuristic_guesses: vec![],
            deterministic: Some(CellDeterministicDecode {
                kind: "udt_amount".into(),
                summary: String::new(),
                segments: vec![CellDataSegment {
                    label: "amount".into(),
                    start: 0,
                    end: 16,
                    meaning: String::new(),
                    human_value: "123456789012345678901234567890".into(),
                }],
            }),
        };
        let token = ckbadger_store::TokenInfo {
            type_code_hash: vec![0; 32],
            hash_type: 1,
            type_args: vec![],
            standard: "xudt".into(),
            name: Some("USDI".into()),
            symbol: Some("USDI".into()),
            decimals: Some(6),
            max_supply: None,
            first_seen_block: 1,
            icon_url: None,
            description: None,
            transfers_count: 0,
            metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
            chain_metadata: None,
        };
        enrich_token_decode(&mut analysis, &token).unwrap();
        assert_eq!(
            analysis.token.as_ref().unwrap().formatted_amount.as_deref(),
            Some("123456789012345678901234.567890")
        );
        assert_eq!(
            analysis.deterministic.unwrap().segments[0].human_value,
            "123456789012345678901234.567890 USDI"
        );
    }

    #[test]
    fn redesign_usdi_uses_indexer_token_classification_without_heuristics() {
        let info = positioned(LiveCellInfo {
            type_code_hash: Some(
                hex::decode("cc9dc33ef234e14bc788c43a4848556a5fb16401a04662fc55db9bb201987037")
                    .unwrap()
                    .try_into()
                    .unwrap(),
            ),
            data_size: 16,
            ..make_payload()
        });
        let analysis = analyze_testnet(&info, &300_000_000u128.to_le_bytes()).unwrap();
        assert_eq!(analysis.deterministic.unwrap().kind, "udt_amount");
        assert!(analysis.heuristic_guesses.is_empty());
    }

    #[test]
    fn test_analyze_cell_data_detects_udt_amount_segments() {
        let info = LiveCellInfo {
            type_code_hash: Some(
                hex::decode(SUDT_CODE_HASH.trim_start_matches("0x"))
                    .unwrap()
                    .try_into()
                    .unwrap(),
            ),
            data_size: 16,
            ..make_payload()
        };
        let info = positioned(info);
        let mut data = vec![0u8; 16];
        data[0] = 0x2a;

        let analysis = analyze(&info, &data).expect("cell data analysis");
        let deterministic = analysis.deterministic.expect("deterministic decode");
        assert_eq!(deterministic.kind, "udt_amount");
        assert_eq!(deterministic.segments.len(), 1);
        assert_eq!(deterministic.segments[0].label, "amount");
        assert_eq!(deterministic.segments[0].start, 0);
        assert_eq!(deterministic.segments[0].end, 16);
        assert_eq!(deterministic.segments[0].human_value, "42");
    }

    // Testnet sUDT type-script code_hash. Distinct from the mainnet SUDT_CODE_HASH,
    // it is only classifiable because detection now flows through the shared
    // PROTOCOL_REGISTRY (testnet's pairs on a testnet store) instead of mainnet-only
    // local consts.
    const TESTNET_SUDT_CODE_HASH: &str =
        "0xc5e5dcf215925f7ef4dfaf5f4b4f105bc321c02776d6e7d52a1db3fcd9d011a4";

    #[test]
    fn test_analyze_cell_data_detects_testnet_udt_amount_segments() {
        let info = LiveCellInfo {
            type_code_hash: Some(
                hex::decode(TESTNET_SUDT_CODE_HASH.trim_start_matches("0x"))
                    .unwrap()
                    .try_into()
                    .unwrap(),
            ),
            data_size: 16,
            ..make_payload()
        };
        let info = positioned(info);
        let mut data = vec![0u8; 16];
        data[0] = 0x2a;

        let analysis = analyze_testnet(&info, &data).expect("cell data analysis");
        let deterministic = analysis
            .deterministic
            .expect("testnet sUDT must classify as UDT via the registry");
        assert_eq!(deterministic.kind, "udt_amount");
        assert_eq!(deterministic.segments.len(), 1);
        assert_eq!(deterministic.segments[0].label, "amount");
        assert_eq!(deterministic.segments[0].start, 0);
        assert_eq!(deterministic.segments[0].end, 16);
        assert_eq!(deterministic.segments[0].human_value, "42");
    }

    #[test]
    fn test_analyze_cell_data_detects_spore_segments() {
        let info = LiveCellInfo {
            type_code_hash: Some(
                hex::decode(SPORE_CODE_HASHES[0].trim_start_matches("0x"))
                    .unwrap()
                    .try_into()
                    .unwrap(),
            ),
            // The type args an item of the protocol has (re-sync round C:
            // the one read decides whether the cell is one).
            type_args: Some(vec![0x5a; 32]),
            ..make_payload()
        };
        let info = positioned(info);
        let cluster_id = vec![0xAA; 32];
        let data = make_spore_data("image/png", &[1, 2, 3, 4], Some(cluster_id.as_slice()));

        let analysis = analyze(&info, &data).expect("cell data analysis");
        let deterministic = analysis.deterministic.expect("spore decode");
        assert_eq!(deterministic.kind, "spore_cell");
        assert!(deterministic
            .segments
            .iter()
            .any(|s| s.label == "content_type" && s.human_value == "image/png"));
        assert!(deterministic
            .segments
            .iter()
            .any(|s| s.label == "content" && s.human_value == "4 bytes"));
        assert!(deterministic.segments.iter().any(|s| {
            s.label == "cluster_id" && s.human_value == format!("0x{}", hex::encode(&cluster_id))
        }));
        let mut end = 0;
        for segment in &deterministic.segments {
            assert_eq!(
                segment.start, end,
                "Spore bytes must be completely partitioned"
            );
            end = segment.end;
        }
        assert_eq!(end as usize, data.len());
        for label in ["content_type_length", "content_length", "cluster_id_length"] {
            assert!(deterministic
                .segments
                .iter()
                .any(|segment| segment.label == label));
        }
    }

    /// Re-sync round C, round 2, R3: the decode places a Spore's and a
    /// cluster's segments where the one read reads them, as the contracts
    /// read the tables (`from_compatible_slice`): the read's 75-byte Spore
    /// (four fields, the cluster id field empty) has no cluster id segment
    /// and its fourth field is an appended field; the read's 30-byte cluster
    /// is named `a`, its fourth field appended.
    #[test]
    fn test_analyze_cell_data_places_four_field_spore_and_cluster_as_the_contracts_read_them() {
        let typed = |code_hash: &str| {
            positioned(LiveCellInfo {
                type_code_hash: Some(
                    hex::decode(code_hash.trim_start_matches("0x"))
                        .unwrap()
                        .try_into()
                        .unwrap(),
                ),
                type_args: Some(vec![0x5a; 32]),
                ..make_payload()
            })
        };
        let mut spore = hex::decode(
            "4b000000140000002200000027000000270000000a000000746578742f706c61696e010000007820000000",
        )
        .unwrap();
        spore.extend_from_slice(&[0x59; 32]);
        assert_eq!(spore.len(), 75);
        let decode = analyze(&typed(SPORE_CODE_HASHES[0]), &spore)
            .expect("cell data analysis")
            .deterministic
            .expect("spore decode");
        assert!(
            decode
                .segments
                .iter()
                .all(|s| !s.label.starts_with("cluster_id")),
            "{:?}",
            decode.segments
        );
        let mut end = 0;
        for segment in &decode.segments {
            assert_eq!(
                segment.start, end,
                "Spore bytes must be completely partitioned"
            );
            end = segment.end;
        }
        assert_eq!(end as usize, spore.len());
        let appended = decode
            .segments
            .iter()
            .find(|s| s.label == "field_3")
            .expect("the fourth field");
        assert_eq!((appended.start, appended.end), (39, 75));
        assert!(decode.segments.iter().any(|s| s.label == "offset_field_3"));

        let cluster = hex::decode(
            [
                "1e000000", "14000000", "19000000", "1d000000", "1d000000", "01000000", "61",
                "00000000", "ff",
            ]
            .concat(),
        )
        .unwrap();
        let decode = analyze(&typed(CLUSTER_CODE_HASHES[0]), &cluster)
            .expect("cell data analysis")
            .deterministic
            .expect("spore cluster decode");
        assert!(decode
            .segments
            .iter()
            .any(|s| s.label == "name" && s.human_value == "a"));
        assert!(decode.segments.iter().all(|s| s.label != "mutant_id"));
        let appended = decode
            .segments
            .iter()
            .find(|s| s.label == "field_3")
            .expect("the fourth field");
        assert_eq!((appended.start, appended.end), (29, 30));
    }

    #[test]
    fn test_bit_cell_is_not_classified_as_spore() {
        let network = ckbadger_indexer::parser::registry::Network::Mainnet;
        for code_hash in [
            "0xcfba73b58b6f30e70caed8a999748781b164ef9a1e218424a6fb55ebf641cb33",
            "0x0b1f412fbae26853ff7d082d422c2bdd9e2ff94ee8aaec11240a5b34cc6e890f",
        ] {
            let bytes = hex::decode(code_hash.trim_start_matches("0x")).unwrap();
            assert!(!is_spore_type_code_hash(network, &bytes, 1));
        }
    }

    #[test]
    fn test_analyze_cell_data_detects_spore_cluster_segments() {
        let info = LiveCellInfo {
            type_code_hash: Some(
                hex::decode(CLUSTER_CODE_HASHES[0].trim_start_matches("0x"))
                    .unwrap()
                    .try_into()
                    .unwrap(),
            ),
            // The type args an item of the protocol has (re-sync round C:
            // the one read decides whether the cell is one).
            type_args: Some(vec![0x5a; 32]),
            ..make_payload()
        };
        let info = positioned(info);
        let data = make_cluster_data("Genesis Collection", "Primary cluster");

        let analysis = analyze(&info, &data).expect("cell data analysis");
        let deterministic = analysis.deterministic.expect("spore cluster decode");
        assert_eq!(deterministic.kind, "spore_cluster_cell");
        assert!(deterministic
            .segments
            .iter()
            .any(|s| s.label == "name" && s.human_value == "Genesis Collection"));
        assert!(deterministic
            .segments
            .iter()
            .any(|s| s.label == "description" && s.human_value == "Primary cluster"));
    }

    #[test]
    fn test_analyze_cell_data_detects_mnft_issuer_segments() {
        let info = LiveCellInfo {
            type_code_hash: Some(
                hex::decode(MNFT_ISSUER_CODE_HASH.trim_start_matches("0x"))
                    .unwrap()
                    .try_into()
                    .unwrap(),
            ),
            ..make_payload()
        };
        let info = positioned(info);

        let info_blob = br#"{"name":"Issuer-01","info":"demo"}"#;
        let mut data = Vec::new();
        data.push(1); // version
        data.extend_from_slice(&12u32.to_be_bytes()); // class_count
        data.extend_from_slice(&3u32.to_be_bytes()); // set_count
        data.extend_from_slice(&(info_blob.len() as u16).to_be_bytes());
        data.extend_from_slice(info_blob);

        let analysis = analyze(&info, &data).expect("cell data analysis");
        let deterministic = analysis.deterministic.expect("mnft issuer decode");
        assert_eq!(deterministic.kind, "mnft_issuer_cell");
        assert!(deterministic
            .segments
            .iter()
            .any(|s| s.label == "class_count" && s.human_value == "12"));
        assert!(deterministic
            .segments
            .iter()
            .any(|s| s.label == "set_count" && s.human_value == "3"));
        assert!(deterministic
            .segments
            .iter()
            .any(|s| s.label == "info_blob" && s.human_value.contains("Issuer-01")));
    }

    #[test]
    fn test_analyze_cell_data_detects_mnft_class_segments() {
        let info = LiveCellInfo {
            type_code_hash: Some(
                hex::decode(MNFT_CLASS_CODE_HASH.trim_start_matches("0x"))
                    .unwrap()
                    .try_into()
                    .unwrap(),
            ),
            // The type args an item of the protocol has (re-sync round C:
            // the one read decides whether the cell is one).
            type_args: Some(vec![0x5a; 24]),
            ..make_payload()
        };
        let info = positioned(info);
        let mut data = Vec::new();
        data.push(1); // version
        data.extend_from_slice(&100u32.to_be_bytes()); // total
        data.extend_from_slice(&7u32.to_be_bytes()); // issued
        data.push(0x0f); // configure
        data.extend_from_slice(&make_mnft_vartext("Class-A"));
        data.extend_from_slice(&make_mnft_vartext("Main collection"));
        data.extend_from_slice(&make_mnft_vartext("renderer:v1"));

        let analysis = analyze(&info, &data).expect("cell data analysis");
        let deterministic = analysis.deterministic.expect("mnft class decode");
        assert_eq!(deterministic.kind, "mnft_class_cell");
        assert!(deterministic
            .segments
            .iter()
            .any(|s| s.label == "total" && s.human_value == "100"));
        assert!(deterministic
            .segments
            .iter()
            .any(|s| s.label == "name" && s.human_value == "Class-A"));
        assert!(deterministic
            .segments
            .iter()
            .any(|s| s.label == "renderer" && s.human_value == "renderer:v1"));
    }

    #[test]
    fn test_analyze_cell_data_detects_mnft_class_segments_big_endian_layout() {
        let info = LiveCellInfo {
            type_code_hash: Some(
                hex::decode(MNFT_CLASS_CODE_HASH.trim_start_matches("0x"))
                    .unwrap()
                    .try_into()
                    .unwrap(),
            ),
            // The type args an item of the protocol has (re-sync round C:
            // the one read decides whether the cell is one).
            type_args: Some(vec![0x5a; 24]),
            ..make_payload()
        };
        let info = positioned(info);

        // version(1) + total(4 BE) + issued(4 BE) + configure(1)
        // + name_len(2 BE) + name + desc_len(2 BE) + desc + renderer_len(2 BE)
        let data = hex::decode("000000001400000014c0000a466972737420537465700004646573630000")
            .expect("valid hex");

        let analysis = analyze(&info, &data).expect("cell data analysis");
        let deterministic = analysis.deterministic.expect("mnft class decode");
        assert_eq!(deterministic.kind, "mnft_class_cell");
        assert!(deterministic
            .segments
            .iter()
            .any(|s| s.label == "total" && s.human_value == "20"));
        assert!(deterministic
            .segments
            .iter()
            .any(|s| s.label == "issued" && s.human_value == "20"));
        assert!(deterministic
            .segments
            .iter()
            .any(|s| s.label == "name" && s.human_value == "First Step"));
    }

    #[test]
    fn test_analyze_cell_data_detects_mnft_token_segments() {
        let info = LiveCellInfo {
            type_code_hash: Some(
                hex::decode(MNFT_TOKEN_CODE_HASH.trim_start_matches("0x"))
                    .unwrap()
                    .try_into()
                    .unwrap(),
            ),
            // The type args an item of the protocol has (re-sync round C:
            // the one read decides whether the cell is one).
            type_args: Some(vec![0x5a; 28]),
            ..make_payload()
        };
        let info = positioned(info);
        let mut data = Vec::new();
        data.push(2); // version
        data.extend_from_slice(&[0x11, 0x22, 0x33, 0x44, 0xaa, 0xbb, 0xcc, 0xdd]); // characteristic
        data.push(0x81); // configure
        data.push(0x04); // state

        let analysis = analyze(&info, &data).expect("cell data analysis");
        let deterministic = analysis.deterministic.expect("mnft token decode");
        assert_eq!(deterministic.kind, "mnft_token_cell");
        assert!(deterministic
            .segments
            .iter()
            .any(|s| s.label == "characteristic" && s.human_value == "0x11223344aabbccdd"));
        assert!(deterministic
            .segments
            .iter()
            .any(|s| s.label == "configure" && s.human_value == "0x81"));
        assert!(deterministic
            .segments
            .iter()
            .any(|s| s.label == "state" && s.human_value == "0x04"));
    }

    // Testnet mNFT token code_hash (m-nft.toml `[testnet]`). Proves the registry-backed
    // `is_mnft_token_type_code_hash` classifies testnet cells — the mainnet-only local
    // const could not, which is exactly the testnet gap this migration closes.
    const TESTNET_MNFT_TOKEN_CODE_HASH: &str =
        "0xb1837b5ad01a88558731953062d1f5cb547adf89ece01e8934a9f0aeed2d959f";

    #[test]
    fn test_analyze_cell_data_detects_testnet_mnft_token_segments() {
        let info = LiveCellInfo {
            type_code_hash: Some(
                hex::decode(TESTNET_MNFT_TOKEN_CODE_HASH.trim_start_matches("0x"))
                    .unwrap()
                    .try_into()
                    .unwrap(),
            ),
            // The type args an item of the protocol has (re-sync round C:
            // the one read decides whether the cell is one).
            type_args: Some(vec![0x5a; 28]),
            ..make_payload()
        };
        let info = positioned(info);
        let mut data = Vec::new();
        data.push(3); // version
        data.extend_from_slice(&[0xde, 0xad, 0xbe, 0xef, 0x00, 0x11, 0x22, 0x33]); // characteristic
        data.push(0x00); // configure
        data.push(0x00); // state

        let analysis = analyze_testnet(&info, &data).expect("cell data analysis");
        let deterministic = analysis
            .deterministic
            .expect("testnet mNFT token must classify via the registry");
        assert_eq!(deterministic.kind, "mnft_token_cell");
        assert!(deterministic
            .segments
            .iter()
            .any(|s| s.label == "characteristic" && s.human_value == "0xdeadbeef00112233"));
    }

    #[test]
    fn test_analyze_cell_data_detects_dao_deposit_segments() {
        let info = LiveCellInfo {
            type_code_hash: Some(
                hex::decode(DAO_CODE_HASH.trim_start_matches("0x"))
                    .unwrap()
                    .try_into()
                    .unwrap(),
            ),
            ..make_payload()
        };
        let info = positioned(info);
        let data = vec![0u8; 8];

        let analysis = analyze(&info, &data).expect("cell data analysis");
        let deterministic = analysis.deterministic.expect("dao deposit decode");
        assert_eq!(deterministic.kind, "dao_deposit_cell");
        // The DAO data is one 8-byte field — the deposit block number a
        // withdraw request writes — and a deposit carries 0 there. One segment,
        // so every byte belongs to exactly one field (the cell microscope's rule).
        assert_eq!(
            deterministic.segments.len(),
            1,
            "{:?}",
            deterministic.segments
        );
        let field = &deterministic.segments[0];
        assert_eq!(field.label, "deposit_block_number");
        assert_eq!((field.start, field.end), (0, 8));
        assert_eq!(field.human_value, "0 = still deposited");
        assert!(field.meaning.contains("u64 LE"), "{}", field.meaning);
    }

    #[test]
    fn test_analyze_cell_data_detects_dao_withdraw_request_segments() {
        let info = LiveCellInfo {
            type_code_hash: Some(
                hex::decode(DAO_CODE_HASH.trim_start_matches("0x"))
                    .unwrap()
                    .try_into()
                    .unwrap(),
            ),
            ..make_payload()
        };
        let info = positioned(info);
        let block_number = 987654u64;
        let data = block_number.to_le_bytes().to_vec();

        let analysis = analyze(&info, &data).expect("cell data analysis");
        let deterministic = analysis.deterministic.expect("dao withdraw decode");
        assert_eq!(deterministic.kind, "dao_withdraw_request_cell");
        // Regression (mainnet 0xc0aee100…3f83ee:0): `dao_state` [0..8) and
        // `deposit_block_number` [0..8) described the same 8 bytes twice, and
        // the cell microscope rejected the overlap. One field, one segment.
        assert_eq!(
            deterministic.segments.len(),
            1,
            "{:?}",
            deterministic.segments
        );
        let field = &deterministic.segments[0];
        assert_eq!(field.label, "deposit_block_number");
        assert_eq!((field.start, field.end), (0, 8));
        assert_eq!(field.human_value, block_number.to_string());
        assert_eq!(
            field.meaning,
            "The block of the deposit this request withdraws (u64 LE)"
        );
    }

    /// The live cell of the report: mainnet 0xc0aee100…3f83ee:0 carries
    /// `39bd3e0100000000`, the request for the deposit at #20,888,889.
    #[test]
    fn test_dao_withdraw_request_mainnet_bytes_are_one_field() {
        let info = positioned(LiveCellInfo {
            type_code_hash: Some(
                hex::decode(DAO_CODE_HASH.trim_start_matches("0x"))
                    .unwrap()
                    .try_into()
                    .unwrap(),
            ),
            ..make_payload()
        });
        let data = hex::decode("39bd3e0100000000").unwrap();
        let decode = analyze(&info, &data)
            .expect("cell data analysis")
            .deterministic
            .expect("dao withdraw decode");
        let labels: Vec<_> = decode
            .segments
            .iter()
            .map(|s| (s.label.as_str(), s.start, s.end, s.human_value.as_str()))
            .collect();
        assert_eq!(labels, [("deposit_block_number", 0, 8, "20888889")]);
    }

    /// Lane X7 (after lane B7's one rule): the cell page's data decode reads a
    /// Nervos DAO cell's phase by the indexer's one rule (`DaoParser::phase`);
    /// data of a length other than 8 under the DAO's type (0, 7, 9, 16 zero
    /// bytes, the lengths a dev chain committed, and 7 non-zero bytes) is a
    /// cell in no DAO lifecycle, `dao_unspendable_cell`: one `data` segment
    /// over its bytes, none for 0 bytes. Lane B7 refused it as a broken store.
    /// One byte (the dev chain's case 12, one zero byte at output 32) is
    /// "1 byte", in the summary and the segment alike (code review
    /// 2026-12-04, U1: its page read "data · 1 zero bytes").
    #[test]
    fn test_analyze_cell_data_reads_a_dao_cell_of_another_length_as_unspendable() {
        let info = positioned(LiveCellInfo {
            type_code_hash: Some(
                hex::decode(DAO_CODE_HASH.trim_start_matches("0x"))
                    .unwrap()
                    .try_into()
                    .unwrap(),
            ),
            ..make_payload()
        });
        for (data, count, words) in [
            (vec![0u8; 0], "0 bytes of data", None),
            (vec![0u8; 1], "1 byte of data", Some("1 zero byte")),
            (vec![0x11u8; 1], "1 byte of data", Some("1 byte")),
            (vec![0u8; 7], "7 bytes of data", Some("7 zero bytes")),
            (vec![0u8; 9], "9 bytes of data", Some("9 zero bytes")),
            (vec![0u8; 16], "16 bytes of data", Some("16 zero bytes")),
            (vec![0x11u8; 7], "7 bytes of data", Some("7 bytes")),
        ] {
            let analysis = analyze(&info, &data).expect("cell data analysis");
            let decode = analysis.deterministic.expect("a Nervos DAO cell's decode");
            assert_eq!(decode.kind, "dao_unspendable_cell", "{} bytes", data.len());
            assert!(
                decode.summary.starts_with(&format!(
                    "Nervos DAO type, neither a deposit nor a withdrawal request: {count}, "
                )),
                "{}",
                decode.summary
            );
            assert!(analysis.heuristic_guesses.is_empty());
            match words {
                None => assert!(decode.segments.is_empty()),
                Some(words) => {
                    let segments: Vec<_> = decode
                        .segments
                        .iter()
                        .map(|s| (s.label.as_str(), s.start, s.end, s.human_value.as_str()))
                        .collect();
                    assert_eq!(
                        segments,
                        [("data", 0, i32::try_from(data.len()).unwrap(), words)]
                    );
                }
            }
        }
    }

    #[test]
    fn test_analyze_cell_data_detects_dep_group_segments() {
        let info = make_info();
        let mut data = Vec::new();
        data.extend_from_slice(&1u32.to_le_bytes());
        data.extend_from_slice(&[0xAB; 32]);
        data.extend_from_slice(&3u32.to_le_bytes());

        let analysis = analyze(&info, &data).expect("cell data analysis");
        let deterministic = analysis.deterministic.expect("dep group decode");
        assert_eq!(deterministic.kind, "dep_group_out_point_vec");
        assert_eq!(deterministic.segments[0].label, "count");
        assert_eq!(deterministic.segments[0].human_value, "1");
        assert!(deterministic
            .segments
            .iter()
            .any(|s| s.label == "outpoint[0].tx_hash"));
        assert!(deterministic
            .segments
            .iter()
            .any(|s| s.label == "outpoint[0].output_index"));
    }

    #[test]
    fn test_analyze_cell_data_builds_heuristic_png_guess() {
        let info = make_info();
        let data = b"\x89PNG\r\n\x1a\nhello".to_vec();

        let analysis = analyze(&info, &data).expect("cell data analysis");
        assert!(analysis.deterministic.is_none());
        assert!(analysis
            .heuristic_guesses
            .iter()
            .any(|g| g.mime_type.as_deref() == Some("image/png")));
    }

    #[test]
    fn test_analyze_cell_data_builds_heuristic_wasm_guess() {
        let info = make_info();
        let data = b"\0asm\x01\0\0\0".to_vec();

        let analysis = analyze(&info, &data).expect("cell data analysis");
        assert!(analysis
            .heuristic_guesses
            .iter()
            .any(|g| g.mime_type.as_deref() == Some("application/wasm")));
    }

    #[test]
    fn test_analyze_cell_data_builds_heuristic_zip_guess() {
        let info = make_info();
        let data = vec![0x50, 0x4B, 0x03, 0x04, 0x14, 0x00];

        let analysis = analyze(&info, &data).expect("cell data analysis");
        assert!(analysis
            .heuristic_guesses
            .iter()
            .any(|g| g.mime_type.as_deref() == Some("application/zip")));
    }

    #[test]
    fn test_analyze_cell_data_builds_heuristic_gzip_guess() {
        let info = make_info();
        let data = vec![0x1F, 0x8B, 0x08, 0x00];

        let analysis = analyze(&info, &data).expect("cell data analysis");
        assert!(analysis
            .heuristic_guesses
            .iter()
            .any(|g| g.mime_type.as_deref() == Some("application/gzip")));
    }

    #[test]
    fn test_analyze_cell_data_spore_text_content_exposes_preview() {
        let info = LiveCellInfo {
            type_code_hash: Some(
                hex::decode(SPORE_CODE_HASHES[0].trim_start_matches("0x"))
                    .unwrap()
                    .try_into()
                    .unwrap(),
            ),
            // The type args an item of the protocol has (re-sync round C:
            // the one read decides whether the cell is one).
            type_args: Some(vec![0x5a; 32]),
            ..make_payload()
        };
        let info = positioned(info);
        let data = make_spore_data("text/plain", b"hello spore text", None);

        let analysis = analyze(&info, &data).expect("cell data analysis");
        let deterministic = analysis.deterministic.expect("spore decode");
        let content_segment = deterministic
            .segments
            .iter()
            .find(|s| s.label == "content")
            .expect("content segment");
        assert!(content_segment.human_value.contains("hello spore text"));
        assert!(content_segment.human_value.contains("16 bytes"));
    }

    #[test]
    fn test_analyze_cell_data_builds_heuristic_molecule_table_guess() {
        let info = make_info();
        let mut data = Vec::new();
        data.extend_from_slice(&16u32.to_le_bytes());
        data.extend_from_slice(&8u32.to_le_bytes());
        data.extend_from_slice(&[0x11, 0x22, 0x33, 0x44]);
        data.extend_from_slice(&[0x55, 0x66, 0x77, 0x88]);

        let analysis = analyze(&info, &data).expect("cell data analysis");
        assert!(analysis.heuristic_guesses.iter().any(|g| {
            g.mime_type.as_deref() == Some("application/x-molecule-table")
                && g.human_value
                    .as_deref()
                    .is_some_and(|v| v.contains("fields=2"))
        }));
    }

    #[test]
    fn test_analyze_cell_data_builds_heuristic_svg_guess() {
        let info = make_info();
        let data = br#"<svg xmlns="http://www.w3.org/2000/svg"></svg>"#.to_vec();

        let analysis = analyze(&info, &data).expect("cell data analysis");
        assert!(analysis
            .heuristic_guesses
            .iter()
            .any(|g| g.mime_type.as_deref() == Some("image/svg+xml")));
    }

    #[test]
    fn test_analyze_cell_data_builds_heuristic_uri_guess() {
        let info = make_info();
        let data = b"ipfs://bafybeigdyrztm".to_vec();

        let analysis = analyze(&info, &data).expect("cell data analysis");
        assert!(analysis
            .heuristic_guesses
            .iter()
            .any(|g| g.mime_type.as_deref() == Some("text/uri-list")));
    }

    #[test]
    fn test_analyze_cell_data_builds_heuristic_u32_u64_zero_guesses() {
        let info = make_info();

        let u32_data = 12345u32.to_le_bytes().to_vec();
        let u32_analysis = analyze(&info, &u32_data).expect("cell data analysis");
        assert!(u32_analysis
            .heuristic_guesses
            .iter()
            .any(|g| g.kind == "numeric_pattern" && g.human_value.as_deref() == Some("12345")));

        let u64_data = 0u64.to_le_bytes().to_vec();
        let u64_analysis = analyze(&info, &u64_data).expect("cell data analysis");
        assert!(u64_analysis
            .heuristic_guesses
            .iter()
            .any(|g| g.kind == "zero_pattern"));
        assert!(u64_analysis
            .heuristic_guesses
            .iter()
            .any(|g| g.kind == "numeric_pattern" && g.human_value.as_deref() == Some("0")));
    }

    /// Lane X7: a short payload under the Nervos DAO's type is the one rule's
    /// third reading (`dao_unspendable_cell`), not a "script_hint" guess
    /// ("observed length=4 bytes", before lane B7) and not a refusal (lane B7).
    #[test]
    fn test_analyze_cell_data_reads_a_short_dao_payload_as_unspendable() {
        let info = LiveCellInfo {
            type_code_hash: Some(
                hex::decode(DAO_CODE_HASH.trim_start_matches("0x"))
                    .unwrap()
                    .try_into()
                    .unwrap(),
            ),
            ..make_payload()
        };
        let info = positioned(info);
        let analysis = analyze(&info, &[0u8; 4]).expect("cell data analysis");
        assert_eq!(
            analysis.deterministic.expect("a decode").kind,
            "dao_unspendable_cell"
        );
        assert!(analysis.heuristic_guesses.is_empty());
    }

    #[test]
    fn test_analyze_cell_data_builds_script_hint_for_short_dotbit_payload() {
        let info = LiveCellInfo {
            type_code_hash: Some(
                hex::decode(DOTBIT_ACCOUNT_CELL_TYPE_ID.trim_start_matches("0x"))
                    .unwrap()
                    .try_into()
                    .unwrap(),
            ),
            ..make_payload()
        };
        let info = positioned(info);
        let data = vec![0u8; 20];

        let analysis = analyze(&info, &data).expect("cell data analysis");
        assert!(analysis.deterministic.is_none());
        assert!(analysis.heuristic_guesses.iter().any(|g| {
            g.kind == "script_hint"
                && g.reason.contains("dotbit")
                && g.human_value
                    .as_deref()
                    .is_some_and(|v| v.contains("at least 52 bytes"))
        }));
    }

    /// A `.bit` AccountCell shaped like mainnet `0xc51411d9…a33c:0`:
    /// account_hash(32) + account_id(20) + next_account_id(20) +
    /// expired_at(u64 LE) + the account name itself.
    fn dotbit_account_cell(tail: &[u8]) -> (ckbadger_store::PositionedCellInfo, Vec<u8>) {
        let info = positioned(LiveCellInfo {
            type_code_hash: Some(
                hex::decode(DOTBIT_ACCOUNT_CELL_TYPE_ID.trim_start_matches("0x"))
                    .unwrap()
                    .try_into()
                    .unwrap(),
            ),
            type_hash_type: Some(1),
            type_args: Some(vec![]),
            ..make_payload()
        });
        let mut data = Vec::new();
        data.extend_from_slice(&[0x11; 32]);
        data.extend_from_slice(&[0x22; 20]);
        data.extend_from_slice(&[0x33; 20]);
        data.extend_from_slice(&1_800_000_000u64.to_le_bytes());
        data.extend_from_slice(tail);
        (info, data)
    }

    #[test]
    fn test_analyze_cell_data_dotbit_emits_account_segment() {
        let (info, data) = dotbit_account_cell(b"casinox.bit");
        assert_eq!(data.len(), 91);

        let analysis = analyze(&info, &data).expect("cell data analysis");
        let decode = analysis.deterministic.expect("dotbit decode");
        assert_eq!(decode.kind, "dotbit_account");
        let account = decode
            .segments
            .iter()
            .find(|s| s.label == "account")
            .unwrap_or_else(|| panic!("account segment missing: {decode:?}"));
        assert_eq!((account.start, account.end), (80, 91));
        assert_eq!(account.human_value, "casinox.bit");
        assert!(
            decode
                .segments
                .iter()
                .all(|s| s.label != "trailing_payload"),
            "the tail is the account name, not an opaque payload: {decode:?}"
        );
    }

    /// The fixed fields of [`dotbit_account_cell`]'s data, as the decode
    /// states them.
    fn dotbit_fixed_segments(account_id: &str) -> Vec<(String, i32, i32, String)> {
        vec![
            (
                "account_hash".into(),
                0,
                32,
                format!("0x{}", "11".repeat(32)),
            ),
            ("account_id".into(), 32, 52, account_id.into()),
            (
                "next_account_id".into(),
                52,
                72,
                format!("0x{}", "33".repeat(20)),
            ),
            (
                "expired_at".into(),
                72,
                80,
                "2027-01-15T08:00:00+00:00".into(),
            ),
        ]
    }

    fn segments_of(decode: &CellDeterministicDecode) -> Vec<(String, i32, i32, String)> {
        decode
            .segments
            .iter()
            .map(|s| (s.label.clone(), s.start, s.end, s.human_value.clone()))
            .collect()
    }

    /// Re-pinned (lane "rvom harvest, no re-sync", round 4): it was
    /// `test_analyze_cell_data_dotbit_non_utf8_tail_is_an_error` and expected
    /// "dotbit account name is not UTF-8". The indexer indexes such a cell as
    /// the account its id names: its rule
    /// (`DotbitParser::parse_account_id_from_data`) reads the hash, the id,
    /// `next` and `expired_at`, never the bytes after them, and takes the name
    /// from the DAS witness. So the bytes are stated, not an error: no
    /// `account` segment (the byte map shows them as bytes no decode labels)
    /// and a summary that says so. No lossy text.
    #[test]
    fn test_analyze_cell_data_dotbit_non_utf8_tail_is_not_read_as_a_name() {
        let (info, data) = dotbit_account_cell(&[0xff, 0xfe]);

        let analysis = analyze(&info, &data).expect("cell data analysis");
        assert!(analysis.heuristic_guesses.is_empty(), "{analysis:?}");
        let decode = analysis.deterministic.expect("dotbit decode");
        assert_eq!(decode.kind, "dotbit_account");
        assert_eq!(
            segments_of(&decode),
            dotbit_fixed_segments(&format!("0x{}", "22".repeat(20)))
        );
        assert_eq!(
            decode.summary,
            "DAS account cell layout detected from type script; its 2 bytes after expired_at \
             are not UTF-8 and not read as an account name"
        );
    }

    /// A `.bit` AccountCell that names no account (its id all zero: the DAS
    /// root AccountCell) has no account name to read, whatever bytes follow
    /// `expired_at`, text or not (lane "rvom harvest, no re-sync", round 4):
    /// round 1's cell for A3 was made by hand with a tail that read as text.
    #[test]
    fn test_analyze_cell_data_dotbit_naming_no_account_reads_no_name_from_its_tail() {
        for (tail, bytes) in [
            (&b"root.bit"[..], "its 8 bytes after expired_at are"),
            (&[0x9f][..], "its 1 byte after expired_at is"),
        ] {
            let (info, mut data) = dotbit_account_cell(tail);
            data[32..52].copy_from_slice(&[0; 20]);

            let analysis = analyze(&info, &data).expect("cell data analysis");
            let decode = analysis.deterministic.expect("dotbit decode");
            assert_eq!(decode.kind, "dotbit_account");
            assert_eq!(
                segments_of(&decode),
                dotbit_fixed_segments(&format!("0x{}", "00".repeat(20)))
            );
            assert_eq!(
                decode.summary,
                format!(
                    "DAS account cell layout detected from type script; its account id is all \
                     zero, so it names no account, and {bytes} not read as an account name"
                )
            );
        }

        // with nothing after `expired_at`, nothing more is said
        let (info, mut data) = dotbit_account_cell(&[]);
        data[32..52].copy_from_slice(&[0; 20]);
        let decode = analyze(&info, &data)
            .expect("cell data analysis")
            .deterministic
            .expect("dotbit decode");
        assert_eq!(
            decode.summary,
            "DAS account cell layout detected from type script; its account id is all zero, so \
             it names no account"
        );
    }

    #[test]
    fn test_analyze_cell_data_builds_script_hint_for_short_udt_payload() {
        let info = LiveCellInfo {
            type_code_hash: Some(
                hex::decode(SUDT_CODE_HASH.trim_start_matches("0x"))
                    .unwrap()
                    .try_into()
                    .unwrap(),
            ),
            ..make_payload()
        };
        let info = positioned(info);
        let data = vec![0u8; 8];

        let analysis = analyze(&info, &data).expect("cell data analysis");
        assert!(analysis.deterministic.is_none());
        assert!(analysis.heuristic_guesses.iter().any(|g| {
            g.kind == "script_hint"
                && g.reason.contains("SUDT")
                && g.human_value
                    .as_deref()
                    .is_some_and(|v| v.contains("first 16 bytes"))
        }));
    }

    #[test]
    fn test_analyze_cell_data_does_not_force_dep_group_for_typed_unknown_cells() {
        let info = LiveCellInfo {
            type_code_hash: Some([0x99; 32]),
            ..make_payload()
        };
        let info = positioned(info);
        let mut data = Vec::new();
        data.extend_from_slice(&1u32.to_le_bytes());
        data.extend_from_slice(&[0xAB; 32]);
        data.extend_from_slice(&3u32.to_le_bytes());

        let analysis = analyze(&info, &data).expect("cell data analysis");
        assert!(analysis.deterministic.is_none());
    }

    // ── `.cell` (DotCell) fixtures ───────────────────────────────────────
    // Copied from `crates/indexer/src/parser/dotcell_fixtures.rs` (node-verified
    // chain data, 2026-09-24); that module is `#[cfg(test)]` in the indexer
    // crate and not reachable from here.

    /// `ACCOUNT_TYPE_CODE_HASH_MAINNET` (docs/metadata/scripts/dotcell-account.toml).
    const DOTCELL_ACCOUNT_TYPE_MAINNET: &str =
        "0xd96cee56727a2bb9a21408c154d278df5095fb4b4dcfd50516156424479bfe54";
    /// `ACCOUNT_LOCK_CODE_HASH_MAINNET` (docs/metadata/scripts/dotcell-account-lock.toml).
    const DOTCELL_ACCOUNT_LOCK_MAINNET: &str =
        "0x9f0f0ba142b58cba2fe047546cfd8481d5b1769437cd3533e6458b21b61871ab";

    fn hex_bytes(value: &str) -> Vec<u8> {
        hex::decode(value.trim_start_matches("0x")).unwrap()
    }

    #[test]
    fn test_cell_protocol_script_uses_registry_slugs() {
        let network = ckbadger_indexer::parser::registry::Network::Mainnet;
        let name_cell = LiveCellInfo {
            lock_code_hash: hex_bytes(DOTCELL_ACCOUNT_LOCK_MAINNET).try_into().unwrap(),
            lock_args: vec![],
            type_code_hash: Some(hex_bytes(DOTCELL_ACCOUNT_TYPE_MAINNET).try_into().unwrap()),
            type_hash_type: Some(1),
            type_args: Some(hex_bytes("0xb4f4302965b7d6421481a520ee7eb5971a5e808c")),
            ..make_payload()
        };
        let protocol = cell_protocol_script(network, &name_cell);
        assert_eq!(protocol.lock.as_deref(), Some("dotcell-account-lock"));
        assert_eq!(protocol.type_script.as_deref(), Some("dotcell-account"));

        // A plain lock with no type script names no protocol on either side;
        // `{lock: null, type: null}` is itself an answer, not an absence.
        let plain = make_payload();
        let protocol = cell_protocol_script(network, &plain);
        assert_eq!(protocol.lock, None);
        assert_eq!(protocol.type_script, None);
        let json = serde_json::to_value(&protocol).unwrap();
        assert_eq!(json, serde_json::json!({ "lock": null, "type": null }));
    }

    /// `M2_OUT1_DATA`: `support.cell` as registered on mainnet (105 bytes).
    const DOTCELL_SUPPORT_DATA: &str = "0x0372ad09e23868d88a8e85519ebeee56f60eda6c5a564e8a369a4c9d8ea29087e265b5fe7e7070b506f69bd8cabf9e4272111066455e00926c0057d926a44d83fc13b21ce037b1e31f4223e3c86757d926a44d83fc13b21ce037b1e31f4223e3c867737570706f7274";
    /// `M1_OUT0_DATA`: the mainnet ring root (98 bytes, empty label).
    const DOTCELL_RING_ROOT_DATA: &str = "0x0372ad09e23868d88a8e85519ebeee56f60eda6c5a564e8a369a4c9d8ea29087e20000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000";
    /// `PRICE_TYPE_CODE_HASH_MAINNET` (docs/metadata/scripts/dotcell-price.toml).
    const DOTCELL_PRICE_TYPE_MAINNET: &str =
        "0x97bf5f760cf72f918f13704d7184933b79d4ddc1fd85075762373e531152d4f9";
    /// `SALE_LOCK_CODE_HASH_MAINNET` (docs/metadata/scripts/dotcell-sale-lock.toml).
    const DOTCELL_SALE_LOCK_MAINNET: &str =
        "0x086c8f4e9d4272e3dfbaca399792f730e6604591e87931ee6d67047a3c900879";

    /// A mainnet `.cell` name cell: Account Lock (empty args) + Account type
    /// under the mainnet namespace.
    fn dotcell_name_info(data: &[u8]) -> ckbadger_store::PositionedCellInfo {
        positioned(LiveCellInfo {
            lock_code_hash: hex_bytes(DOTCELL_ACCOUNT_LOCK_MAINNET).try_into().unwrap(),
            lock_args: vec![],
            type_code_hash: Some(hex_bytes(DOTCELL_ACCOUNT_TYPE_MAINNET).try_into().unwrap()),
            type_hash_type: Some(1),
            type_args: Some(hex_bytes("0xb4f4302965b7d6421481a520ee7eb5971a5e808c")),
            data_size: data.len() as i32,
            ..make_payload()
        })
    }

    /// `support.cell`'s records witness, at its own output index (1) of its
    /// registration (`M2_REGISTER_SUPPORT`, mainnet tx
    /// 0xf20d2e9662dd0078a04ca929e4cf35191e939a8ea7f22536003ff5a70e17663e; the
    /// indexer's `dotcell_fixtures::M2_WITNESS_1`, chain data): the one read
    /// reads a `.cell` name with its records.
    const DOTCELL_SUPPORT_WITNESS: &str = "0x7f00000010000000550000007900000041000000ed734597ab6870f7b776f2a8027ff177955199ed326d8b9f87cf746459a90bb12a1bae3b6cf42d8099d6415562f9130513ae3200ce29175aeb395eec71e81f2f01200000007a3f3bc54d2f38c95ee986d87a0d3b4d2b1265a150bb56d82ea281397247490d020000000000";
    /// The mainnet ring root's records witness (`M1_RING_ROOT`, tx
    /// 0x219d1540e4dc06fd877a5094b93c5d5d302221b31fb972a4ff3d04f320f315ed,
    /// output 0).
    const DOTCELL_RING_ROOT_WITNESS: &str = "0x5b00000010000000550000005500000041000000fee51268d7edab7259e6f1fb460d2d523859de3e132f0910daa784ae288bc6295b666e226cca500c490e193bf5a412d68f3b5d1dbe9c7695c5934d2954420db500020000000000";

    fn support_witness() -> Vec<u8> {
        hex_bytes(DOTCELL_SUPPORT_WITNESS)
    }

    fn ring_root_witness() -> Vec<u8> {
        hex_bytes(DOTCELL_RING_ROOT_WITNESS)
    }

    fn dotcell_segment<'a>(
        decode: &'a CellDeterministicDecode,
        label: &str,
    ) -> &'a CellDataSegment {
        decode
            .segments
            .iter()
            .find(|s| s.label == label)
            .unwrap_or_else(|| panic!("segment {label} missing from {decode:?}"))
    }

    /// `support.cell` re-encoded in data layout 4 (first byte 0x04 or 0x84,
    /// its owner and manager the whole lock hash whose first 20 bytes are
    /// layout 3's), with its own records: the byte map is the layout 4
    /// table's (owner `[58..90]`, manager `[90..122]`, label from 122), and
    /// the first byte's segment says the byte, the layout and the high bit
    /// (lane "protocol drift", V).
    #[test]
    fn test_analyze_cell_data_decodes_a_layout_4_name_and_its_first_byte() {
        let v3 = hex_bytes(DOTCELL_SUPPORT_DATA);
        let mut owner = v3[58..78].to_vec();
        owner.extend_from_slice(&[0xabu8; 12]);
        for (first_byte, high_bit) in [(0x04u8, 0u8), (0x84, 1)] {
            let mut data = vec![first_byte];
            data.extend_from_slice(&v3[1..58]);
            data.extend_from_slice(&owner);
            data.extend_from_slice(&owner);
            data.extend_from_slice(&v3[98..]);
            let info = dotcell_name_info(&data);
            let analysis =
                analyze_with(&info, &data, Some(&support_witness())).expect("cell data analysis");
            let decode = analysis.deterministic.expect("dotcell name decode");
            assert_eq!(decode.kind, "dotcell_name");
            assert!(decode.summary.contains("(layout v4)"), "{}", decode.summary);
            let shape: Vec<(&str, i32, i32)> = decode
                .segments
                .iter()
                .map(|s| (s.label.as_str(), s.start, s.end))
                .collect();
            assert_eq!(
                shape,
                vec![
                    ("first_byte", 0, 1),
                    ("records_hash", 1, 33),
                    ("next_id", 33, 53),
                    ("expired_at", 53, 58),
                    ("owner_lock_hash", 58, 90),
                    ("manager_lock_hash", 90, 122),
                    ("label", 122, 129),
                ]
            );
            assert_eq!(
                decode.segments[0].human_value,
                format!("0x{first_byte:02x}: layout 4, high bit {high_bit}")
            );
            assert_eq!(
                dotcell_segment(&decode, "owner_lock_hash").human_value,
                format!("0x{}", hex::encode(&owner))
            );
            assert_eq!(
                dotcell_segment(&decode, "manager_lock_hash").human_value,
                format!("0x{} (same as owner)", hex::encode(&owner))
            );
        }
    }

    #[test]
    fn test_analyze_cell_data_decodes_dotcell_name() {
        let data = hex_bytes(DOTCELL_SUPPORT_DATA);
        let info = dotcell_name_info(&data);

        let analysis =
            analyze_with(&info, &data, Some(&support_witness())).expect("cell data analysis");
        let decode = analysis.deterministic.expect("dotcell name decode");
        assert_eq!(decode.kind, "dotcell_name");
        assert!(
            decode.summary.contains("support.cell"),
            "{}",
            decode.summary
        );

        let shape: Vec<(&str, i32, i32)> = decode
            .segments
            .iter()
            .map(|s| (s.label.as_str(), s.start, s.end))
            .collect();
        assert_eq!(
            shape,
            vec![
                // Re-pinned (lane "protocol drift", V): the first byte's
                // segment says the byte, its layout and its high bit (it was
                // `layout_version`, "3", while the read knew layout 3 alone).
                ("first_byte", 0, 1),
                ("records_hash", 1, 33),
                ("next_id", 33, 53),
                ("expired_at", 53, 58),
                ("owner_hash20", 58, 78),
                ("manager_hash20", 78, 98),
                ("label", 98, 105),
            ]
        );
        assert_eq!(decode.segments[0].human_value, "0x03: layout 3, high bit 0");
        assert_eq!(
            decode.segments[1].human_value,
            "0x72ad09e23868d88a8e85519ebeee56f60eda6c5a564e8a369a4c9d8ea29087e2"
        );
        assert_eq!(
            decode.segments[2].human_value,
            "0x65b5fe7e7070b506f69bd8cabf9e427211106645"
        );
        // 1,821,507,678 = 2027-09-21T06:21:18Z.
        assert!(
            decode.segments[3].human_value.contains("2027-09-21"),
            "{}",
            decode.segments[3].human_value
        );
        assert!(
            decode.segments[3].human_value.contains("1821507678"),
            "{}",
            decode.segments[3].human_value
        );
        assert!(
            decode.segments[3].meaning.contains("u40"),
            "{}",
            decode.segments[3].meaning
        );
        assert_eq!(
            decode.segments[4].human_value,
            "0x57d926a44d83fc13b21ce037b1e31f4223e3c867"
        );
        assert!(
            decode.segments[5].human_value.contains("same as owner"),
            "{}",
            decode.segments[5].human_value
        );
        assert_eq!(
            decode.segments[6].human_value,
            "support.cell · id 0x62d71147ac82b83c8531126cacb0d2f072bfd94a"
        );
    }

    #[test]
    fn test_analyze_cell_data_decodes_dotcell_sub_name_parent() {
        let mut data = hex_bytes(DOTCELL_SUPPORT_DATA);
        data.truncate(98);
        data.extend_from_slice(b"shop.support");
        let info = dotcell_name_info(&data);

        let analysis =
            analyze_with(&info, &data, Some(&support_witness())).expect("cell data analysis");
        let decode = analysis.deterministic.expect("dotcell sub-name decode");
        assert_eq!(decode.kind, "dotcell_name");
        let label = dotcell_segment(&decode, "label");
        assert_eq!((label.start, label.end), (98, 110));
        assert!(
            label.human_value.starts_with("shop.support.cell · id 0x"),
            "{}",
            label.human_value
        );
        assert!(
            label.human_value.contains("sub-name of support.cell"),
            "{}",
            label.human_value
        );
    }

    #[test]
    fn test_analyze_cell_data_decodes_dotcell_ring_root() {
        let data = hex_bytes(DOTCELL_RING_ROOT_DATA);
        let info = dotcell_name_info(&data);

        let analysis =
            analyze_with(&info, &data, Some(&ring_root_witness())).expect("cell data analysis");
        let decode = analysis.deterministic.expect("dotcell ring root decode");
        assert_eq!(decode.kind, "dotcell_ring_root");
        assert!(decode.summary.contains("ring root"), "{}", decode.summary);
        assert_eq!(
            dotcell_segment(&decode, "next_id").human_value,
            "end of ring"
        );
        let label = dotcell_segment(&decode, "label");
        assert_eq!((label.start, label.end), (98, 98));
        assert_eq!(label.human_value, "(empty)");
    }

    #[test]
    fn test_analyze_cell_data_decodes_dotcell_manager_delegated() {
        let mut data = hex_bytes(DOTCELL_SUPPORT_DATA);
        data[78..98].copy_from_slice(&[0xab; 20]);
        let info = dotcell_name_info(&data);

        let analysis =
            analyze_with(&info, &data, Some(&support_witness())).expect("cell data analysis");
        let decode = analysis.deterministic.expect("dotcell name decode");
        let manager = dotcell_segment(&decode, "manager_hash20");
        assert!(
            manager.human_value.contains("delegated"),
            "{}",
            manager.human_value
        );
        assert!(
            manager.human_value.contains(&"ab".repeat(20)),
            "{}",
            manager.human_value
        );
    }

    /// Re-pinned in re-sync round C (rule 7: a Cells Account cell the one
    /// read cannot read is an ordinary cell in the API as on both sync
    /// paths). It was `test_analyze_cell_data_dotcell_undecodable_is_an_error`,
    /// which pinned an error ("dotcell", "need>=98") for an Account-typed
    /// cell of 97 bytes: the cell page answered 500. Now it has no `.cell`
    /// decode and no error; nor has a name whose own-index witness is
    /// missing, while the same name with its witness is decoded.
    #[test]
    fn test_analyze_cell_data_dotcell_the_read_cannot_read_has_no_decode() {
        let mut short = hex_bytes(DOTCELL_SUPPORT_DATA);
        short.truncate(97);
        let info = dotcell_name_info(&short);
        let analysis = analyze_with(&info, &short, Some(&support_witness()))
            .expect("an ordinary cell is no error");
        assert!(analysis.deterministic.is_none(), "{analysis:?}");

        let data = hex_bytes(DOTCELL_SUPPORT_DATA);
        let info = dotcell_name_info(&data);
        let without_witness = analyze(&info, &data).expect("an ordinary cell is no error");
        assert!(
            without_witness.deterministic.is_none(),
            "{without_witness:?}"
        );
        let with_witness = analyze_with(&info, &data, Some(&support_witness())).unwrap();
        assert_eq!(with_witness.deterministic.unwrap().kind, "dotcell_name");
    }

    #[test]
    fn test_analyze_cell_data_dotcell_exact_decode_has_no_guesses() {
        let data = hex_bytes(DOTCELL_SUPPORT_DATA);
        let info = dotcell_name_info(&data);

        let analysis =
            analyze_with(&info, &data, Some(&support_witness())).expect("cell data analysis");
        assert!(analysis.deterministic.is_some());
        assert!(analysis.heuristic_guesses.is_empty());
        assert!(
            analysis
                .heuristic_guesses
                .iter()
                .all(|g| g.kind != "script_hint"),
            "a decoded cell gets no script hint: {:?}",
            analysis.heuristic_guesses
        );
    }

    #[test]
    fn test_analyze_cell_data_builds_script_hint_for_dotcell_family() {
        // A Price-typed cell this page does not decode says what it is.
        let price = positioned(LiveCellInfo {
            type_code_hash: Some(hex_bytes(DOTCELL_PRICE_TYPE_MAINNET).try_into().unwrap()),
            type_hash_type: Some(1),
            type_args: Some(vec![]),
            ..make_payload()
        });
        let data = vec![0x01, 0x9f, 0x24];
        let analysis = analyze(&price, &data).expect("cell data analysis");
        assert!(analysis.deterministic.is_none());
        assert_eq!(analysis.heuristic_guesses[0].kind, "script_hint");
        assert!(
            analysis.heuristic_guesses[0].reason.contains("Cells Price"),
            "{:?}",
            analysis.heuristic_guesses[0]
        );

        // No type script at all: the hint comes from the lock.
        let sale = positioned(LiveCellInfo {
            lock_code_hash: hex_bytes(DOTCELL_SALE_LOCK_MAINNET).try_into().unwrap(),
            lock_args: vec![0x11; 40],
            ..make_payload()
        });
        let analysis = analyze(&sale, &[]).expect("cell data analysis");
        assert!(analysis.deterministic.is_none());
        assert_eq!(analysis.heuristic_guesses[0].kind, "script_hint");
        assert!(
            analysis.heuristic_guesses[0]
                .reason
                .contains("Cells Sale Lock"),
            "{:?}",
            analysis.heuristic_guesses[0]
        );
    }

    #[test]
    fn test_is_known_script_label() {
        use crate::utils::is_known_script_name;
        assert!(!is_known_script_name(Some("unknown")));
        assert!(!is_known_script_name(Some(" Unknown ")));
        assert!(!is_known_script_name(Some(" ")));
        assert!(is_known_script_name(Some("Secp256k1")));
    }

    #[test]
    fn test_script_labels_from_semantic_tags() {
        use ckbadger_store::types::semantic_tags as st;

        // PLAIN (0) returns empty labels.
        assert!(script_labels_from_semantic_tags(st::PLAIN).is_empty());

        // Single bit.
        assert_eq!(script_labels_from_semantic_tags(st::DAO), vec!["NervosDAO"]);
        assert_eq!(script_labels_from_semantic_tags(st::SPORE), vec!["Spore"]);

        // Multiple bits.
        let labels = script_labels_from_semantic_tags(st::DAO | st::XUDT | st::CLUSTER);
        assert_eq!(labels, vec!["NervosDAO", "xUDT", "Spore Cluster"]);

        // did:ckb is an independent identity protocol with its own tag/label.
        assert_eq!(
            script_labels_from_semantic_tags(st::DID_CKB),
            vec!["did:ckb"]
        );
        assert_ne!(st::DID_CKB, st::SPORE);
        assert_ne!(st::DID_CKB, st::BIT_CELL);

        // All bits set.
        let all = st::DAO
            | st::SUDT
            | st::XUDT
            | st::DOTBIT
            | st::MNFT
            | st::SPORE
            | st::CLUSTER
            | st::DID_CKB;
        let labels = script_labels_from_semantic_tags(all);
        assert_eq!(labels.len(), 8);
    }

    /// An `addr_txs` row is keyed by its transaction's position, so it is
    /// canonical by construction; a row whose position has no transaction (an
    /// orphan the journal rollback would have deleted) is an error, not a row
    /// the page skips.
    #[test]
    fn test_address_transactions_page_rejects_an_orphaned_position() {
        let root = tempfile::tempdir().unwrap();
        let domain = CkbadgerStore::open_domain(root.path().join("domain")).unwrap();
        let lock_hash = [0xAA; 32];
        let tx_index = |hash: [u8; 32]| TxIndexEntry {
            tx_hash: hash,
            is_cellbase: false,
            timestamp: 1_700_000_000_000,
            inputs_count: 1,
            outputs_count: 1,
            fee: 0,
            tx_size: 1,
            cycles: None,
            semantic_tags: 0,
        };
        let mut domain_batch = StoreBatch::new(&domain);
        for block in [30, 20, 10] {
            domain_batch.put_addr_tx(
                &lock_hash,
                block,
                0,
                &ckbadger_store::types::AddrTxValue::new(0, false, true, 0),
            );
        }
        domain_batch.put_tx_index(20, 0, &tx_index([0x20; 32]));
        domain_batch.put_tx_index(10, 0, &tx_index([0x10; 32]));
        domain_batch.commit().unwrap();

        let err = domain
            .list_addr_txs_recent(&lock_hash, 3, None)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains(&format!(
                "addr_txs row of 0x{} points at block=30, tx_idx=0, which has no tx_index row",
                hex::encode(lock_hash)
            )),
            "{err}"
        );
        let rows = domain
            .list_addr_txs_recent(&lock_hash, 2, Some((30, 0)))
            .unwrap();
        assert_eq!(
            rows.iter()
                .map(|(block, _, hash, value)| (*block, hash.clone(), value.tx_type_str()))
                .collect::<Vec<_>>(),
            vec![
                (20, vec![0x20; 32], "received"),
                (10, vec![0x10; 32], "received")
            ]
        );
    }

    #[test]
    fn test_top_addresses_from_cache_respects_limit_order() {
        let cached = vec![
            CachedAddressEntry {
                lock_script_hash: "0x01".to_string(),
                balance: "300".to_string(),
                live_cells_count: 3,
                transactions_count: 30,
                last_activity_block: 100,
            },
            CachedAddressEntry {
                lock_script_hash: "0x02".to_string(),
                balance: "200".to_string(),
                live_cells_count: 2,
                transactions_count: 20,
                last_activity_block: 90,
            },
        ];
        let rows = top_addresses_from_cache(cached, 1);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].lock_script_hash, "0x01");
        assert_eq!(rows[0].balance, "300");
    }

    #[test]
    fn test_active_addresses_from_cache_filters_by_min_block() {
        let cached = vec![
            CachedAddressEntry {
                lock_script_hash: "0x01".to_string(),
                balance: "100".to_string(),
                live_cells_count: 1,
                transactions_count: 10,
                last_activity_block: 100,
            },
            CachedAddressEntry {
                lock_script_hash: "0x02".to_string(),
                balance: "90".to_string(),
                live_cells_count: 1,
                transactions_count: 9,
                last_activity_block: 80,
            },
        ];
        let rows = active_addresses_from_cache(cached, 90, 10);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].lock_script_hash, "0x01");
        assert_eq!(rows[0].last_activity_block, 100);
    }

    #[test]
    fn active_address_window_uses_effective_chain_time_not_assumed_block_rate() {
        let root = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(root.path().join("domain")).unwrap();
        let mut batch = StoreBatch::new(&store);
        for (number, chain_time_ms) in [(0, 0), (1, 86_400_000), (2, 172_800_000)] {
            batch.put_block_header(
                number,
                &ckbadger_store::types::CachedBlockHeader {
                    hash: vec![number as u8; 32],
                    timestamp: chain_time_ms,
                    chain_time_ms,
                    epoch_number: 0,
                    epoch_index: 0,
                    epoch_length: 1,
                    dao: vec![0; 32],
                    transactions_count: 1,
                    uncles_count: 0,
                    proposals_count: 0,
                    compact_target: 0,
                    miner_lock_hash: None,
                    cycles: None,
                },
            );
        }
        batch.commit().unwrap();
        assert_eq!(active_addresses_min_block(&store, 2, 1).unwrap(), 2);
    }

    #[test]
    fn test_parse_address_token_cursor_valid() {
        let cursor = format!("200:{}", "bb".repeat(32));
        let (balance, type_hash) = super::parse_address_token_cursor(&cursor).unwrap();
        assert_eq!(balance, 200);
        assert_eq!(type_hash, vec![0xBB; 32]);
    }

    #[test]
    fn test_parse_address_token_cursor_accepts_balance_above_u128() {
        let cursor = format!(
            "531691198313966349161522824112137830400:{}",
            "bb".repeat(32)
        );
        let (balance, _) = super::parse_address_token_cursor(&cursor).unwrap();
        assert_eq!(
            balance.to_string(),
            "531691198313966349161522824112137830400"
        );
    }

    #[test]
    fn test_parse_address_token_cursor_rejects_wrong_length_hash() {
        assert!(super::parse_address_token_cursor("200:aabbcc").is_err());
    }
}
