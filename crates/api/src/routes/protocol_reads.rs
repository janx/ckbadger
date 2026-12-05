//! `/protocol-reads`: the protocols this explorer reads as items, and how
//! what the chain runs for each stands against the reading (protocol drift
//! round, lane W).
//!
//! The indexer gives items (rows of their own: a Spore, a cluster, an m-NFT
//! issuer, class or token, a did:ckb, a `.bit Cell`, a `.bit` AccountCell, a
//! `.cell` name) to the cells of a handful of protocols, by ONE read per
//! protocol of a cell's bytes (`parser::protocol_cell`). That read was written
//! against the binaries someone read; a script referenced by Type ID can have
//! its binary replaced at any block by whoever holds its code cell, and a new
//! binary can change a layout or a rule with no sign in any cell's bytes. The
//! upgrade is the earliest sign, and it is a chain fact the store holds: the
//! indexer's Type ID lineage gives the new binary a version row and the
//! reference's binding (`script_reference_to_version`), and no registered
//! reference. So for each item protocol this answer states, per registered
//! reference, the binary it runs and whether the registry lists that binary
//! (`utils::is_registered_version`, the one decision the family page and the
//! code cell page read too).
//!
//! The set of item protocols is the indexer's own: the registry's protocol
//! pairs of this network (`PROTOCOL_REGISTRY.protocol_pairs_on`) whose cells
//! the indexer's classifier (`sync::classify_type_script_semantic_tag`) tags
//! with an item protocol (`CellSemanticTag::is_item_protocol`). No list beside
//! it. The answer is per protocol so that what a later lane adds of each (the
//! cells the read could not read, the items not read since) joins the same
//! object. Read only; the request's read view is pinned by the router's
//! middleware (`crate::pin_read_view`).

use axum::{extract::State, routing::get, Router};
use ckbadger_indexer::parser::did_ckb::DidCkbParser;
use ckbadger_indexer::parser::registry::{Network, PROTOCOL_REGISTRY};
use ckbadger_store::CkbadgerStore;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::response::{ok, ApiError, ApiResult};
use crate::utils::{hash_type_to_string, is_registered_for_reference, HASH_TYPE_LANES};
use crate::AppState;

/// The hash type byte `type`: a script that runs the code a Type ID cell holds.
const HASH_TYPE_TYPE: u8 = 1;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new().route("/protocol-reads", get(get_protocol_reads))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolReadsResponse {
    /// The network the answer is of ("mainnet" or "testnet"): this API's.
    pub network: String,
    /// Every item protocol the registry deploys on this network, by family id.
    pub protocols: Vec<ProtocolReadResponse>,
}

/// One protocol this explorer reads as items.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolReadResponse {
    /// The protocol's script family (its registry file stem, the family id
    /// label import writes): the family page it is.
    pub family_id: String,
    /// Each pair the registry registers for it on this network, `type` first,
    /// then by hash type in VM order and by code hash: its Type ID (this
    /// network's deployment), and every validated binary by every data hash
    /// type, either network's (a binary runs alike on both).
    pub references: Vec<ProtocolReferenceResponse>,
}

/// One registered reference of an item protocol and the binary it runs now.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolReferenceResponse {
    pub code_hash: String,
    pub hash_type: String,
    /// What the reference runs. By `type`: the binary the indexer binds the
    /// Type ID to (`script_reference_to_version`), `null` where it binds none
    /// (no live code cell under the Type ID on this network: never deployed
    /// here, or retired). By a data hash type: the reference itself, a binary
    /// the registry lists by definition.
    pub binary: Option<ProtocolBinaryResponse>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolBinaryResponse {
    pub version_hash: String,
    /// Whether the registry lists the binary for the protocol's family
    /// (`utils::is_registered_for_reference`, lane X): `false` for one the
    /// chain delivered under the Type ID that the registry does not list, and
    /// for one it lists only under another family, which this explorer's
    /// reading of the protocol's cells was not checked against.
    pub registered: bool,
    /// The binary's family (its version row's), the family page it belongs
    /// to; `null` for a binary with no row on this store (a binary the
    /// registry validates for the other network's deployment: its pairs by a
    /// data hash type run here too, and label import writes no row for it).
    pub family_id: Option<String>,
    /// By `type`: the live code cell under the Type ID that holds the binary
    /// and the block that created it; `null` for a data-hash reference.
    pub code_cell: Option<ProtocolCodeCellResponse>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolCodeCellResponse {
    pub tx_hash: String,
    pub output_index: i16,
    pub block_number: i64,
}

async fn get_protocol_reads(
    State(state): State<Arc<AppState>>,
) -> ApiResult<ProtocolReadsResponse> {
    let network = state.network();
    let store = state.store.clone();
    let answer = tokio::task::spawn_blocking(move || protocol_reads(&store, network))
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?
        .map_err(|error| ApiError::internal(format!("{error:#}")))?;
    ok(answer)
}

/// THE answer of `/protocol-reads` for `network`, from the store's rows.
pub fn protocol_reads(
    store: &CkbadgerStore,
    network: Network,
) -> anyhow::Result<ProtocolReadsResponse> {
    let mut protocols = Vec::new();
    for (family_id, mut pairs) in item_protocol_pairs(network) {
        pairs.sort_by_key(|(code_hash, hash_type)| {
            (
                HASH_TYPE_LANES.iter().position(|lane| lane == hash_type),
                *code_hash,
            )
        });
        let mut references = Vec::with_capacity(pairs.len());
        for (code_hash, hash_type) in pairs {
            let label = hash_type_to_string(hash_type).ok_or_else(|| {
                anyhow::anyhow!(
                    "{family_id}: registered pair 0x{} has hash type byte {hash_type}, which has \
                     no label",
                    hex::encode(code_hash)
                )
            })?;
            let binary = if hash_type == HASH_TYPE_TYPE {
                type_binding(store, family_id, &code_hash)?
            } else {
                Some(ProtocolBinaryResponse {
                    version_hash: hex0x(&code_hash),
                    registered: true,
                    family_id: store
                        .get_script_version(&code_hash)?
                        .and_then(|version| version.family_id),
                    code_cell: None,
                })
            };
            references.push(ProtocolReferenceResponse {
                code_hash: hex0x(&code_hash),
                hash_type: label.to_string(),
                binary,
            });
        }
        protocols.push(ProtocolReadResponse {
            family_id: family_id.to_string(),
            references,
        });
    }
    Ok(ProtocolReadsResponse {
        network: network.to_string(),
        protocols,
    })
}

/// The item protocols the registry deploys on `network`, each with its
/// registered pairs, by family id (the registry slug): every protocol pair of
/// the network whose cells the indexer's one classifier tags with an item
/// protocol. The classifier reads a type script's args for did:ckb alone (a
/// did:ckb cell is an item when its args are an item id,
/// `DidCkbParser::is_item_id`), so the pair is asked with an item id's args:
/// the question is whether an item cell under the pair is the protocol's item.
fn item_protocol_pairs(network: Network) -> BTreeMap<&'static str, Vec<([u8; 32], u8)>> {
    let item_id_args = vec![0u8; *DidCkbParser::ITEM_ID_BYTES.start()];
    let mut protocols: BTreeMap<&'static str, Vec<([u8; 32], u8)>> = BTreeMap::new();
    for ((code_hash, hash_type), protocol) in PROTOCOL_REGISTRY.protocol_pairs_on(network) {
        let tag = ckbadger_indexer::sync::classify_type_script_semantic_tag(
            network,
            Some(code_hash),
            Some(i16::from(hash_type)),
            Some(&item_id_args),
        );
        if !tag.is_item_protocol() {
            continue;
        }
        let code_hash: [u8; 32] = code_hash
            .try_into()
            .expect("the registry keys its pairs by 32-byte code hashes");
        protocols
            .entry(protocol.slug())
            .or_default()
            .push((code_hash, hash_type));
    }
    protocols
}

/// The binary the Type ID `reference` runs now: the indexer's binding
/// (`script_reference_to_version`, written only from Type ID lineage), the
/// live code cell under the Type ID that holds it (`live_code_cells_by_type`,
/// at most one under a Type ID), and the block that created that cell (the
/// version's last `type_id_deployments` entry under the reference: the indexer
/// adds one each block that creates a code cell of the version under it, and
/// the live cell is the last cell under the Type ID). `None` where the Type ID
/// is bound to nothing. A binding whose live code cell is missing, holds
/// another binary or stands under no Type ID, a bound version with no row and
/// one with no deployment under the reference are the store contradicting
/// itself: refused, naming the reference.
fn type_binding(
    store: &CkbadgerStore,
    family_id: &str,
    reference: &[u8; 32],
) -> anyhow::Result<Option<ProtocolBinaryResponse>> {
    let Some(version_hash) = store.get_script_reference_version_hash(HASH_TYPE_TYPE, reference)?
    else {
        return Ok(None);
    };
    let context = || {
        format!(
            "{family_id}: Type ID 0x{} is bound to 0x{}",
            hex::encode(reference),
            hex::encode(&version_hash)
        )
    };
    let version = store
        .get_script_version(&version_hash)?
        .ok_or_else(|| anyhow::anyhow!("{}, which has no script_versions row", context()))?;
    let cells = store.list_live_code_cells_by_type(reference)?;
    let [cell] = cells.as_slice() else {
        anyhow::bail!(
            "{}, but {} live code cells stand under it (a Type ID holds one)",
            context(),
            cells.len()
        );
    };
    anyhow::ensure!(
        cell.value.binary.as_slice() == version_hash.as_slice() && cell.value.native_type_id,
        "{}, but its live code cell 0x{}:{} holds 0x{}{}",
        context(),
        hex::encode(&cell.tx_hash),
        cell.output_index,
        hex::encode(cell.value.binary),
        if cell.value.native_type_id {
            ""
        } else {
            " under a type script that is not Type ID"
        }
    );
    let block_number = version
        .type_id_deployments
        .iter()
        .filter(|(deployed_under, _)| deployed_under.as_slice() == reference.as_slice())
        .map(|(_, block)| *block)
        .max()
        .ok_or_else(|| {
            anyhow::anyhow!(
                "{}, whose version row records no deployment under it",
                context()
            )
        })?;
    Ok(Some(ProtocolBinaryResponse {
        version_hash: hex0x(&version_hash),
        // Registered for the protocol's family (lane X): its Type ID running a
        // binary the registry lists only under another family is not.
        registered: is_registered_for_reference(&version_hash, &version, Some(family_id))?,
        family_id: version.family_id,
        code_cell: Some(ProtocolCodeCellResponse {
            tx_hash: hex0x(&cell.tx_hash),
            output_index: cell.output_index,
            block_number,
        }),
    }))
}

fn hex0x(bytes: &[u8]) -> String {
    format!("0x{}", hex::encode(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The set is the indexer's: on each network, every item protocol the
    /// registry deploys there and nothing else. The `.cell` Account Lock and
    /// Sale Lock (locks), the Price cell (a parameter), the Nervos DAO and the
    /// UDTs are protocols the indexer recognises without reading items.
    #[test]
    fn the_item_protocols_are_the_registry_pairs_the_indexer_reads_as_items() {
        for network in [Network::Mainnet, Network::Testnet] {
            let protocols = item_protocol_pairs(network);
            assert_eq!(
                protocols.keys().copied().collect::<Vec<_>>(),
                vec![
                    "bit-account",
                    "bit-cell",
                    "did-ckb",
                    "dotcell-account",
                    "m-nft",
                    "m-nft-class",
                    "m-nft-issuer",
                    "spore",
                    "spore-cluster",
                ],
                "{network}"
            );
            // each protocol registers its Type ID by `type` or its binary by
            // `data1` on this network
            for (family, pairs) in &protocols {
                assert!(!pairs.is_empty(), "{network} {family}");
            }
        }
        // `.cell`'s mainnet Type ID by `type`, and the binaries the registry
        // validates by every data hash type (three of its four versions)
        let dotcell = &item_protocol_pairs(Network::Mainnet)["dotcell-account"];
        assert_eq!(
            dotcell
                .iter()
                .filter(|(_, hash_type)| *hash_type == HASH_TYPE_TYPE)
                .map(|(code_hash, _)| hex::encode(code_hash))
                .collect::<Vec<_>>(),
            vec!["d96cee56727a2bb9a21408c154d278df5095fb4b4dcfd50516156424479bfe54"]
        );
        assert_eq!(dotcell.len(), 1 + 3 * 3);
    }
}
