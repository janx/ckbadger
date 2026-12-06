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
//! for the protocol's family (`utils::is_registered_for_reference`: listed,
//! and a version of that family; lane X: a registered Type ID can run a
//! binary the registry lists only under another family, and the code its
//! cells then run is not the code the reading was written against). That is
//! the one decision the family page, the code cell page and the lookup read
//! too.
//!
//! The set of item protocols is the indexer's own: the registry's protocol
//! pairs of this network (`PROTOCOL_REGISTRY.protocol_pairs_on`) whose cells
//! the indexer's classifier (`sync::classify_type_script_semantic_tag`) tags
//! with an item protocol (`CellSemanticTag::is_item_protocol`). No list beside
//! it. The answer is per protocol: beside the binaries, the cells the read
//! could not read (the unreadable-protocol markers, `object_outpoints` kind
//! 0x05, walked in pages) and the items it has not read since a transaction
//! made their cell one it could not read (the collection aggregates'
//! `unread_count`) (lane "protocol drift", U, step 4). Read only; the
//! request's read view is pinned by the router's middleware
//! (`crate::pin_read_view`).

use axum::{extract::State, routing::get, Router};
use ckbadger_indexer::parser::did_ckb::DidCkbParser;
use ckbadger_indexer::parser::registry::{Network, PROTOCOL_REGISTRY};
use ckbadger_store::CkbadgerStore;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::response::{ok, ApiError, ApiResult};
use crate::utils::unread::{UnreadableOutPointResponse, UnreadableReasonResponse};
use crate::utils::{hash_type_to_string, is_registered_for_reference, HASH_TYPE_LANES};
use crate::AppState;
use ckbadger_store::types::{IdentityStandard, ScriptFamilyInfo};
use ckbadger_store::unread::protocol_code;
use ckbadger_store::UnreadableProtocolMarker;
use std::collections::HashMap;

/// The hash type byte `type`: a script that runs the code a Type ID cell holds.
const HASH_TYPE_TYPE: u8 = 1;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new().route("/protocol-reads", get(get_protocol_reads))
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolReadsResponse {
    /// The network the answer is of ("mainnet" or "testnet"): this API's.
    pub network: String,
    /// Every item protocol the registry deploys on this network, by family id.
    pub protocols: Vec<ProtocolReadResponse>,
}

/// One protocol this explorer reads as items.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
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
    /// The cells under the protocol's type scripts that its read refused,
    /// from the unreadable-protocol markers (the indexer writes one for each
    /// such output, both sync paths; a spend never removes it).
    pub unreadable_cells: UnreadableCellsResponse,
    /// The protocol's items the read has not read since a transaction
    /// consumed their last readable cell and created, under the same type
    /// script, a cell the read refused: the sum of the collection
    /// aggregates' `unread_count` that count this protocol's items (Spores:
    /// every cluster aggregate, the clusterless Spores' included; m-NFT
    /// tokens: every class aggregate; each identity standard: its own).
    /// `null` for a protocol no aggregate counts (Cluster, m-NFT issuer,
    /// m-NFT class): its frozen items are not counted anywhere. A Spore whose
    /// cluster has no aggregate row is not counted either.
    pub unread_items: Option<i64>,
}

/// What the store holds of a protocol's cells its read refused.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct UnreadableCellsResponse {
    /// Every such cell the chain has created (live or spent).
    pub total: u64,
    /// Those not spent.
    pub live: u64,
    /// The first and the last by position (block, transaction, output);
    /// `null` when there is none.
    pub first: Option<UnreadableCellAtResponse>,
    pub last: Option<UnreadableCellAtResponse>,
    /// The count by reason, its detail included (the words of a reason name
    /// its detail), by reason code then detail.
    pub by_reason: Vec<UnreadableReasonCountResponse>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UnreadableCellAtResponse {
    pub block_number: i64,
    pub tx_index: i32,
    #[serde(flatten)]
    pub cell: UnreadableOutPointResponse,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UnreadableReasonCountResponse {
    #[serde(flatten)]
    pub reason: UnreadableReasonResponse,
    pub total: u64,
    pub live: u64,
    /// The first of them by position that is not spent; `null` when every
    /// one is spent.
    pub first_live: Option<UnreadableCellAtResponse>,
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
    /// The binary's family where it is another family's than the protocol's
    /// (its Type ID, registered for the protocol, running another family's
    /// binary: lane X's rule, `utils::other_family`), `null` otherwise (a
    /// data-hash reference is the protocol's own binary): the same fact as
    /// `familyId` against the protocol's, in the shape every answer that
    /// states a binary's `registered` gives it (protocol drift round, lane U,
    /// sixth dispatch).
    pub other_family: Option<crate::response::OtherFamilyResponse>,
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

/// THE answer of `/protocol-reads` for `network`, from the domain store's
/// rows (the route's, and `ckbadger status`'s on the store it opens).
pub fn protocol_reads(
    store: &CkbadgerStore,
    network: Network,
) -> anyhow::Result<ProtocolReadsResponse> {
    let mut unreadable = unreadable_cells_by_protocol(store)?;
    let unread_items = unread_items_by_protocol(store)?;
    // The family membership and the family rows, read once and only where a
    // Type ID is bound (its binary's `otherFamily`).
    let mut registry: Option<ScriptRegistryRows> = None;
    let mut protocols = Vec::new();
    for (family_id, mut pairs) in item_protocol_pairs(network) {
        let code = family_protocol_code(family_id)?;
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
                type_binding(store, family_id, &code_hash, &mut registry)?
            } else {
                Some(ProtocolBinaryResponse {
                    version_hash: hex0x(&code_hash),
                    registered: true,
                    family_id: store
                        .get_script_version(&code_hash)?
                        .and_then(|version| version.family_id),
                    other_family: None,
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
            unreadable_cells: unreadable.remove(&code).unwrap_or_default(),
            unread_items: unread_items.get(&code).copied(),
        });
    }
    if let Some(code) = unreadable.keys().next() {
        anyhow::bail!(
            "unreadable-protocol markers name protocol code {code}, which is no item protocol \
             the registry deploys on {network}"
        );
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
    registry: &mut Option<ScriptRegistryRows>,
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
    if registry.is_none() {
        let versions = store.list_script_versions()?;
        let families: HashMap<String, ScriptFamilyInfo> =
            store.list_script_families()?.into_iter().collect();
        let membership = crate::utils::script_membership(store, &versions, families.values())?;
        *registry = Some(ScriptRegistryRows {
            membership,
            families,
        });
    }
    let rows = registry
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("{}: the script registry was not read", context()))?;
    let other_family = crate::utils::other_family(
        &version_hash,
        &version,
        reference,
        &rows.membership,
        &rows.families,
    )?;
    Ok(Some(ProtocolBinaryResponse {
        version_hash: hex0x(&version_hash),
        // Registered for the protocol's family (lane X): its Type ID running a
        // binary the registry lists only under another family is not.
        registered: is_registered_for_reference(&version_hash, &version, Some(family_id))?,
        other_family,
        family_id: version.family_id,
        code_cell: Some(ProtocolCodeCellResponse {
            tx_hash: hex0x(&cell.tx_hash),
            output_index: cell.output_index,
            block_number,
        }),
    }))
}

/// The family membership and the family rows `/protocol-reads` reads a
/// bound binary's `otherFamily` by.
struct ScriptRegistryRows {
    membership: ckbadger_store::ScriptFamilyMembershipIndex,
    families: HashMap<String, ScriptFamilyInfo>,
}

/// The protocol code (`ckbadger_store::unread::protocol_code`: the first
/// byte of an unreadable-protocol marker, the protocol of the read that
/// refused the cell) of an item protocol's family. Held to the read by
/// `the_protocol_code_of_each_family_is_its_reads`.
fn family_protocol_code(family_id: &str) -> anyhow::Result<u8> {
    Ok(match family_id {
        "spore" => protocol_code::SPORE,
        "spore-cluster" => protocol_code::CLUSTER,
        "m-nft-issuer" => protocol_code::MNFT_ISSUER,
        "m-nft-class" => protocol_code::MNFT_CLASS,
        "m-nft" => protocol_code::MNFT_TOKEN,
        "did-ckb" => protocol_code::DID_CKB,
        "bit-cell" => protocol_code::BIT_CELL,
        "bit-account" => protocol_code::DOTBIT_ACCOUNT,
        "dotcell-account" => protocol_code::DOTCELL_NAME,
        other => anyhow::bail!("item protocol family {other:?} has no protocol code"),
    })
}

/// How many markers one step of the walk reads.
const MARKER_PAGE: usize = 1_000;

/// The unreadable-protocol markers, walked in pages of [`MARKER_PAGE`] (one
/// read of their transactions' positions and one of their spends a page: a
/// spent cell has its `consumed_cells` row), by protocol code. The cost is
/// linear in the markers: see the hand-back of lane U for the time on a store
/// with 100,000 of them.
fn unreadable_cells_by_protocol(
    store: &CkbadgerStore,
) -> anyhow::Result<BTreeMap<u8, UnreadableCellsResponse>> {
    let mut by_protocol: BTreeMap<u8, UnreadableCellsResponse> = BTreeMap::new();
    let mut by_reason: BTreeMap<(u8, u8, u64), ReasonTally> = BTreeMap::new();
    let mut after: Option<(Vec<u8>, i16)> = None;
    loop {
        let page = store.list_unreadable_protocol_outpoints(
            after.as_ref().map(|(tx, index)| (tx.as_slice(), *index)),
            MARKER_PAGE,
        )?;
        let Some(((last_tx, last_index), _)) = page.last() else {
            break;
        };
        after = Some((last_tx.clone(), *last_index));
        let mut tx_hashes: Vec<Vec<u8>> = page.iter().map(|((tx, _), _)| tx.clone()).collect();
        tx_hashes.dedup();
        let positions: HashMap<Vec<u8>, (i64, i32)> = store
            .get_txs_by_hash_batch(&tx_hashes)?
            .into_iter()
            .map(|(tx, row)| {
                row.map(|(block, index, _)| (tx.clone(), (block, index)))
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "unreadable-protocol marker of transaction 0x{}, which the store does \
                             not hold",
                            hex::encode(&tx)
                        )
                    })
            })
            .collect::<anyhow::Result<_>>()?;
        let keys: Vec<[u8; ckbadger_store::keys::OUTPOINT_KEY_SIZE]> = page
            .iter()
            .map(|((tx, index), _)| ckbadger_store::keys::encode_outpoint(tx, *index))
            .collect();
        let spent = store
            .multi_get_cf_sorted(
                keys.iter()
                    .map(|key| (store.cf_consumed_cells(), key.as_slice()))
                    .collect(),
            )
            .into_iter()
            .map(|row| row.map(|value| value.is_some()))
            .collect::<Result<Vec<bool>, _>>()?;
        for (((tx, index), marker), spent) in page.iter().zip(spent) {
            let (block_number, tx_index) = positions[tx];
            let live = !spent;
            let cells = by_protocol.entry(marker.protocol).or_default();
            cells.total += 1;
            cells.live += u64::from(live);
            let at = (block_number, tx_index, *index);
            let position = |cell: &UnreadableCellAtResponse| {
                (cell.block_number, cell.tx_index, cell.cell.output_index)
            };
            let cell_at = || -> anyhow::Result<UnreadableCellAtResponse> {
                Ok(UnreadableCellAtResponse {
                    block_number,
                    tx_index,
                    cell: UnreadableOutPointResponse::new(tx, *index, marker)?,
                })
            };
            if cells
                .first
                .as_ref()
                .is_none_or(|first| at < position(first))
            {
                cells.first = Some(cell_at()?);
            }
            if cells.last.as_ref().is_none_or(|last| at > position(last)) {
                cells.last = Some(cell_at()?);
            }
            let UnreadableProtocolMarker {
                protocol,
                reason,
                detail,
            } = *marker;
            let tally = by_reason.entry((protocol, reason, detail)).or_default();
            tally.total += 1;
            if live {
                tally.live += 1;
                if tally
                    .first_live
                    .as_ref()
                    .is_none_or(|first| at < position(first))
                {
                    tally.first_live = Some(cell_at()?);
                }
            }
        }
        if page.len() < MARKER_PAGE {
            break;
        }
    }
    for ((protocol, reason, detail), tally) in by_reason {
        by_protocol
            .get_mut(&protocol)
            .expect("every reason's protocol has its cells")
            .by_reason
            .push(UnreadableReasonCountResponse {
                reason: UnreadableReasonResponse::of_codes(protocol, reason, detail)?,
                total: tally.total,
                live: tally.live,
                first_live: tally.first_live,
            });
    }
    Ok(by_protocol)
}

/// One reason's cells, as the walk counts them.
#[derive(Default)]
struct ReasonTally {
    total: u64,
    live: u64,
    first_live: Option<UnreadableCellAtResponse>,
}

/// The collection aggregates' `unread_count`, summed by the protocol whose
/// items they count: every cluster aggregate counts Spores, every m-NFT class
/// aggregate m-NFT tokens, each identity aggregate its standard's items.
fn unread_items_by_protocol(store: &CkbadgerStore) -> anyhow::Result<BTreeMap<u8, i64>> {
    let mut sums = BTreeMap::new();
    let mut add = |code: u8, count: i64| -> anyhow::Result<()> {
        let sum: &mut i64 = sums.entry(code).or_default();
        *sum = sum
            .checked_add(count)
            .ok_or_else(|| anyhow::anyhow!("unread items of protocol code {code} overflow i64"))?;
        Ok(())
    };
    let identity_code = |standard: IdentityStandard| match standard {
        IdentityStandard::DidCkb => protocol_code::DID_CKB,
        IdentityStandard::BitCell => protocol_code::BIT_CELL,
        IdentityStandard::DotBit => protocol_code::DOTBIT_ACCOUNT,
        IdentityStandard::DotCell => protocol_code::DOTCELL_NAME,
    };
    // Every counted protocol answers a number, 0 where no aggregate exists
    // yet; a protocol no aggregate counts answers none.
    for code in [
        protocol_code::SPORE,
        protocol_code::MNFT_TOKEN,
        protocol_code::DID_CKB,
        protocol_code::BIT_CELL,
        protocol_code::DOTBIT_ACCOUNT,
        protocol_code::DOTCELL_NAME,
    ] {
        add(code, 0)?;
    }
    for (_, aggregate) in store.list_cluster_aggregates()? {
        add(protocol_code::SPORE, aggregate.unread_count)?;
    }
    for (_, aggregate) in store.list_mnft_collection_aggregates()? {
        add(protocol_code::MNFT_TOKEN, aggregate.unread_count)?;
    }
    for (_, aggregate) in store.list_identity_collection_aggregates()? {
        add(identity_code(aggregate.standard), aggregate.unread_count)?;
    }
    Ok(sums)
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

    /// Each family's protocol code is the one its read names when it refuses
    /// a cell under the family's own pair (an empty cell: refused by every
    /// read but did:ckb's, which takes a cell whose args are no item id as
    /// no item protocol at all, so its code is pinned on its own), and the
    /// nine families take the nine codes.
    #[test]
    fn the_protocol_code_of_each_family_is_its_reads() {
        use ckbadger_indexer::parser::protocol_cell::{
            read_classified_cell, ProtocolCellBytes, ProtocolCellRead,
        };
        for network in [Network::Mainnet, Network::Testnet] {
            let mut codes = Vec::new();
            for (family, pairs) in item_protocol_pairs(network) {
                let code = family_protocol_code(family).unwrap();
                codes.push(code);
                if family == "did-ckb" {
                    assert_eq!(code, protocol_code::DID_CKB);
                    continue;
                }
                for (code_hash, hash_type) in pairs {
                    let read = read_classified_cell(
                        ProtocolCellBytes {
                            type_code_hash: &code_hash,
                            type_hash_type: i16::from(hash_type),
                            type_args: &[],
                            type_script_hash: &[0x5c; 32],
                            data: &[],
                        },
                        network,
                        None,
                    );
                    let ProtocolCellRead::Unreadable(cell) = read else {
                        panic!("{network} {family}: an empty cell is refused: {read:?}");
                    };
                    assert_eq!(
                        ckbadger_indexer::parser::protocol_cell::protocol_code(cell.protocol)
                            .unwrap(),
                        code,
                        "{network} {family}: {}",
                        cell.protocol
                    );
                }
            }
            codes.sort_unstable();
            assert_eq!(codes, (1..=9).collect::<Vec<u8>>(), "{network}");
        }
        assert!(family_protocol_code("nervos-dao").is_err());
    }
}
