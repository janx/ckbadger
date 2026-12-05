//! Cell display evidence for transaction tiles. Raw fields come from the actual
//! outpoint; indexed metadata only supplies the asset's immutable identity.
use anyhow::{anyhow, ensure, Context, Result};
use ckbadger_indexer::parser::{
    protocol_cell::{read_classified_cell, CellProtocolFacts, ProtocolCellBytes, ProtocolCellRead},
    registry::{ProtocolScript, PROTOCOL_REGISTRY},
    udt::{UdtParser, UdtStandard},
};
use ckbadger_store::{
    types::{IdentityStandard, ObjectExtra, ObjectStandard},
    CkbadgerStore,
};
use serde::Serialize;

use crate::response::ScriptResponse;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellDisplay {
    /// `token | object | identity | collection | file`: a `collection` is a
    /// Spore cluster or m-NFT class cell (`standard` `spore` / `m-nft`).
    pub kind: &'static str,
    pub standard: String,
    /// Asset id, or the full type-script hash for tokens/files.
    pub id: String,
    pub name: Option<String>,
    pub collection_id: Option<String>,
    pub collection_name: Option<String>,
    pub symbol: Option<String>,
    pub decimals: Option<u8>,
    /// Exact raw token amount, without decimal scaling; `None` for a token
    /// cell exactly when `no_amount_reason` says why its data holds none.
    pub amount: Option<String>,
    /// A token-typed cell whose data is too short for an amount (see
    /// [`read_udt_amount`]): why there is no readable amount. `None` otherwise.
    pub no_amount_reason: Option<String>,
    pub composition_tier: Option<String>,
}
impl CellDisplay {
    fn new(kind: &'static str, standard: &str, id: &[u8]) -> Self {
        Self {
            kind,
            standard: standard.into(),
            id: format!("0x{}", hex::encode(id)),
            name: None,
            collection_id: None,
            collection_name: None,
            symbol: None,
            decimals: None,
            amount: None,
            no_amount_reason: None,
            composition_tier: None,
        }
    }
}

/// What a sUDT/xUDT-typed cell's data says about its amount.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UdtAmountReading {
    Amount(u128),
    /// The data is too short for an amount; `reason` says so with its length.
    NoAmount {
        reason: String,
    },
}

/// Read a sUDT/xUDT-typed cell's amount by the indexer's one rule,
/// [`UdtParser::parse_amount`]: the first 16 bytes as u128 LE (extension data
/// may follow). Shorter data is on-chain fact, not corruption — the type
/// script admits it (owner mode), and the indexer records such a cell with no
/// amount: never a holder, moving no supply, its capacity still in the
/// token's history. So it is described, never an error, and every display of
/// a token cell (transaction tiles, address holdings, the cell page) reads it
/// through this one function.
pub fn read_udt_amount(standard: &UdtStandard, data: &[u8]) -> UdtAmountReading {
    match UdtParser::parse_amount(data) {
        Some(amount) => UdtAmountReading::Amount(amount),
        None => UdtAmountReading::NoAmount {
            reason: format!(
                "{} data is {} byte{}; an amount is its first 16 bytes (u128 LE)",
                match standard {
                    UdtStandard::Sudt => "sUDT",
                    UdtStandard::Xudt => "xUDT",
                    UdtStandard::XudtCompatible => "xUDT-compatible",
                },
                data.len(),
                if data.len() == 1 { "" } else { "s" }
            ),
        },
    }
}

/// Whether a cell under this type script CAN have a display, by its pair:
/// a token, a file, or a cell of an item protocol (the read decides whether
/// it is one, [`from_parts`]); a cell under the did:ckb type script only when
/// its type args are an id (20 to 32 bytes: the indexer's one decision,
/// `DidCkbParser::is_item_id`, made at classification). A caller asks it
/// before it fetches the cell's data.
pub fn has_display(
    network: ckbadger_indexer::parser::registry::Network,
    script: Option<&ScriptResponse>,
) -> Result<bool> {
    let Some(script) = script else {
        return Ok(false);
    };
    let code_hash = hex::decode(script.code_hash.trim_start_matches("0x"))?;
    let hash_type = i16::from(
        ckbadger_common::hash_type_from_label(&script.hash_type)
            .ok_or_else(|| anyhow!("invalid script hash type {}", script.hash_type))?,
    );
    if UdtParser::is_udt_code_hash_bytes(network, &code_hash, hash_type).is_some() {
        return Ok(true);
    }
    Ok(
        match PROTOCOL_REGISTRY.protocol_on(network, &code_hash, hash_type) {
            Some(
                ProtocolScript::SporeNft
                | ProtocolScript::Cluster
                | ProtocolScript::MnftClass
                | ProtocolScript::MnftToken
                | ProtocolScript::BitCell
                | ProtocolScript::DotbitAccount
                | ProtocolScript::DotCellAccount
                | ProtocolScript::Ckbfs,
            ) => true,
            Some(ProtocolScript::DidCkb) => {
                ckbadger_indexer::parser::did_ckb::DidCkbParser::is_item_id(&hex::decode(
                    script.args.trim_start_matches("0x"),
                )?)
            }
            _ => false,
        },
    )
}

/// What the index records of an out point under an item protocol's type
/// script: the item's id its creation was indexed under, or the
/// unindexed-protocol marker (its creation's one read could not read it: an
/// ordinary cell). `item_id` is the protocol's own out-point record (the
/// `.bit` account id, the Spore / identity id, the m-NFT token id). Both
/// sync paths write exactly one of the two where the cell is created, so
/// neither, or both, is a row the index lost or wrote twice: an error naming
/// the out point.
pub(crate) fn recorded_protocol_item(
    store: &CkbadgerStore,
    protocol: &str,
    tx_hash: &[u8],
    index: i16,
    item_id: Option<Vec<u8>>,
) -> Result<Option<Vec<u8>>> {
    let unindexed = store.is_unindexed_protocol_outpoint(tx_hash, index)?;
    match (item_id, unindexed) {
        (Some(id), false) => Ok(Some(id)),
        (None, true) => Ok(None),
        (Some(id), true) => Err(anyhow!(
            "{protocol} cell 0x{}:{index} is recorded both as item 0x{} and with the \
             unindexed-protocol marker",
            hex::encode(tx_hash),
            hex::encode(&id)
        )),
        (None, false) => Err(anyhow!(
            "{protocol} cell 0x{}:{index} has neither its item id nor the unindexed-protocol \
             marker: the index lost a row",
            hex::encode(tx_hash)
        )),
    }
}

/// Whether a `.bit` AccountCell is an account, by the index's record
/// ([`recorded_protocol_item`]): the account's id (`object_outpoints`,
/// `DOTBIT_ACCOUNT`), or `None` for a cell its creation's one read did not
/// read as an account (the DAS root AccountCell, data too short to name
/// one). A reader with the cell's bytes reads the one read itself
/// ([`from_parts`]); a reader with only the out point (the address routes)
/// reads this record.
pub(crate) fn recorded_dotbit_account(
    store: &CkbadgerStore,
    tx_hash: &[u8],
    index: i16,
) -> Result<Option<Vec<u8>>> {
    recorded_protocol_item(
        store,
        ".bit AccountCell",
        tx_hash,
        index,
        store.get_dotbit_account_id_by_outpoint(tx_hash, index)?,
    )
}

/// What a display knows of its cell's protocol read, the indexer's ONE read
/// (`protocol_cell::read_classified_cell`, re-sync round C): a cell that read
/// does not read as an item is an ordinary cell and has no display, as both
/// sync paths index it.
#[derive(Debug, Clone, Copy)]
pub enum ProtocolRead<'a> {
    /// The raw witness at the cell's own output index in the transaction that
    /// created it (`None`: it has none there): the display makes the read
    /// (a `.cell` name's records are in that witness).
    OwnWitness(Option<&'a [u8]>),
    /// That read, made by the caller (the tx-pool mirror's
    /// `ResolvedCell::protocol_item`, the cell page's own read): the item's
    /// facts, or `None` for a cell it does not read as an item.
    Item(Option<&'a CellProtocolFacts>),
}

/// The one read of a typed cell from its API script and data, for a caller
/// that shows the cell (the cell page reads it once for the display and the
/// data decode). `network` is the API's network (`AppState::network`),
/// by which the read names the `.cell` namespace.
pub fn read_cell(
    type_script: &ScriptResponse,
    data: &[u8],
    network: ckbadger_indexer::parser::registry::Network,
    own_witness: Option<&[u8]>,
) -> Result<ProtocolCellRead> {
    let code_hash = hex::decode(type_script.code_hash.trim_start_matches("0x"))
        .context("type script code hash")?;
    let hash_type = ckbadger_common::hash_type_from_label(&type_script.hash_type)
        .ok_or_else(|| anyhow!("invalid script hash type {}", type_script.hash_type))?;
    let args =
        hex::decode(type_script.args.trim_start_matches("0x")).context("type script args")?;
    let type_script_hash = crate::utils::address::compute_script_hash(&code_hash, hash_type, &args);
    Ok(read_classified_cell(
        ProtocolCellBytes {
            type_code_hash: &code_hash,
            type_hash_type: i16::from(hash_type),
            type_args: &args,
            type_script_hash: &type_script_hash,
            data,
        },
        network,
        own_witness,
    ))
}

/// A cell's display: a token (by its pair), a file (CKBFS), or the item or
/// collection the protocol's one read reads it as. `indexed` says whether the
/// cell is in a committed transaction: an item the read reads then has its
/// row (both sync paths write it from the same read), so a missing row is
/// the index contradicting itself; a pending cell needs none.
pub fn from_parts(
    store: &CkbadgerStore,
    network: ckbadger_indexer::parser::registry::Network,
    type_script: Option<&ScriptResponse>,
    data: &[u8],
    read: ProtocolRead<'_>,
    indexed: bool,
) -> Result<Option<CellDisplay>> {
    if !has_display(network, type_script)? {
        return Ok(None);
    }
    let type_script = type_script.expect("has_display is false without a type script");
    let code_hash = hex::decode(type_script.code_hash.trim_start_matches("0x"))?;
    let type_hash_type = i16::from(
        ckbadger_common::hash_type_from_label(&type_script.hash_type)
            .ok_or_else(|| anyhow!("invalid script hash type {}", type_script.hash_type))?,
    );
    let args = hex::decode(type_script.args.trim_start_matches("0x"))?;
    let type_hash =
        crate::utils::address::compute_script_hash(&code_hash, type_hash_type as u8, &args);
    if let Some(standard) = UdtParser::is_udt_code_hash_bytes(network, &code_hash, type_hash_type) {
        let mut result = CellDisplay::new("token", standard.as_str(), &type_hash);
        match read_udt_amount(&standard, data) {
            UdtAmountReading::Amount(amount) => result.amount = Some(amount.to_string()),
            UdtAmountReading::NoAmount { reason } => result.no_amount_reason = Some(reason),
        }
        let token = crate::token_identity::get_token(store, &type_hash)?;
        // A token has its row from its first cell that carries an amount,
        // the amount zero included, on both sync paths (the indexer's
        // `TokenFirstCell`): an indexed cell with an amount must find one,
        // while a cell too short for an amount may be of a type under which
        // no cell with an amount was ever created.
        ensure!(
            !indexed || token.is_some() || result.amount.is_none(),
            "missing indexed token metadata {}",
            result.id
        );
        if let Some(token) = token {
            result.name = token.name;
            result.symbol = token.symbol;
            result.decimals = token
                .decimals
                .map(u8::try_from)
                .transpose()
                .context("invalid token decimals")?;
        }
        return Ok(Some(result));
    }
    let protocol = PROTOCOL_REGISTRY.protocol_on(network, &code_hash, type_hash_type);
    if protocol == Some(ProtocolScript::Ckbfs) {
        // A CKBFS-typed cell whose data the file read cannot read is an
        // ordinary cell, by the rule every protocol read follows (re-sync
        // round C): no display, never an error.
        let Ok(name) = ckbfs_filename(data) else {
            return Ok(None);
        };
        let mut result = CellDisplay::new("file", "ckbfs", &type_hash);
        result.name = name;
        return Ok(Some(result));
    }
    let read_here;
    let item = match read {
        ProtocolRead::Item(item) => item,
        ProtocolRead::OwnWitness(own_witness) => {
            read_here = read_cell(type_script, data, network, own_witness)?.into_item();
            read_here.as_ref()
        }
    };
    // A cell the read does not read as an item is an ordinary cell.
    let Some(item) = item else {
        return Ok(None);
    };
    match (protocol, item) {
        (Some(ProtocolScript::SporeNft), CellProtocolFacts::Spore(spore)) => object_display(
            store,
            &spore.spore_id,
            spore.cluster_id.as_ref().map(|id| id.as_slice()),
            ObjectStandard::Spore,
            indexed,
        ),
        (Some(ProtocolScript::MnftToken), CellProtocolFacts::MnftToken(token)) => object_display(
            store,
            &token.token_id,
            Some(&token.class_id),
            ObjectStandard::MnftToken,
            indexed,
        ),
        // A collection cell shows its own data's name: a historical cell
        // keeps the name it had (an m-NFT class row holds the latest).
        (Some(ProtocolScript::Cluster), CellProtocolFacts::Cluster(cluster)) => collection_display(
            store,
            &cluster.cluster_id,
            cluster.name.clone(),
            ObjectStandard::SporeCluster,
            indexed,
        ),
        (Some(ProtocolScript::MnftClass), CellProtocolFacts::MnftClass(class)) => {
            collection_display(
                store,
                &class.class_id,
                class.name.clone(),
                ObjectStandard::MnftClass,
                indexed,
            )
        }
        // An issuer is named by no page as an item or a collection.
        (Some(ProtocolScript::MnftIssuer), CellProtocolFacts::MnftIssuer(_)) => Ok(None),
        // did:ckb supplies no name: its mutable document is not indexed as
        // one.
        (Some(ProtocolScript::DidCkb), CellProtocolFacts::DidCkb(did)) => {
            identity_display(store, &did.did_id, None, IdentityStandard::DidCkb, indexed)
        }
        (Some(ProtocolScript::BitCell), CellProtocolFacts::BitCell(bit_cell)) => identity_display(
            store,
            &bit_cell.identity_id,
            Some(bit_cell.account.clone()),
            IdentityStandard::BitCell,
            indexed,
        ),
        // The read takes no DAS witness here: the account's name is its
        // row's (learned from validated witnesses at indexing time), unknown
        // on a pool cell.
        (Some(ProtocolScript::DotbitAccount), CellProtocolFacts::Dotbit(account)) => {
            identity_display(
                store,
                &account.account_id,
                None,
                IdentityStandard::DotBit,
                indexed,
            )
        }
        // The ring root is protocol infrastructure, not a name.
        (Some(ProtocolScript::DotCellAccount), CellProtocolFacts::DotCell(dotcell))
            if dotcell.name.is_root() =>
        {
            Ok(None)
        }
        (Some(ProtocolScript::DotCellAccount), CellProtocolFacts::DotCell(dotcell)) => {
            identity_display(
                store,
                &dotcell.name.id,
                Some(format!("{}.cell", dotcell.name.label)),
                IdentityStandard::DotCell,
                indexed,
            )
        }
        // One read, two tags: a code bug, never a chain shape (the read is
        // chosen by the same pair).
        (protocol, item) => Err(anyhow!(
            "cell type=0x{} ({}) carries another protocol's read: {item:?}",
            hex::encode(&type_hash),
            protocol.map(|p| p.slug()).unwrap_or("unrecognized"),
        )),
    }
}

/// An object item's display: its id, its row's immutable facts, and the
/// collection its cell names.
fn object_display(
    store: &CkbadgerStore,
    id: &[u8],
    collection_id: Option<&[u8]>,
    standard: ObjectStandard,
    indexed: bool,
) -> Result<Option<CellDisplay>> {
    let mut result = CellDisplay::new("object", standard.asset_standard(), id);
    let entry = if standard == ObjectStandard::Spore {
        store.get_spore(id)?
    } else {
        store.get_mnft(id)?
    };
    ensure!(
        !indexed || entry.is_some(),
        "missing indexed object metadata {}",
        result.id
    );
    // Spore item name/content and collection membership are immutable. We
    // never use current ownership/liveness to describe this historical cell.
    if let Some(entry) = entry {
        ensure!(
            entry.standard == standard,
            "object {} standard mismatch",
            result.id
        );
        if standard == ObjectStandard::Spore {
            result.name = entry.name;
        }
        match entry.extra {
            ObjectExtra::Spore { media_profile, .. } if standard == ObjectStandard::Spore => {
                result.composition_tier = Some(media_profile.tier.as_str().into());
            }
            ObjectExtra::MnftToken { .. } if standard == ObjectStandard::MnftToken => {}
            extra => anyhow::bail!(
                "object {} standard {:?} disagrees with payload variant {:?}",
                result.id,
                standard,
                extra
            ),
        }
    }
    if let Some(collection_id) = collection_id {
        result.collection_id = Some(format!("0x{}", hex::encode(collection_id)));
        if standard == ObjectStandard::Spore {
            result.collection_name = spore_cluster_name(store, collection_id, &result.id)?;
        }
        // mNFT class names/renderers can change. A token cell only proves
        // its class id; the latest class row is not historical evidence.
    }
    Ok(Some(result))
}

/// A collection cell's display (a Spore cluster, an m-NFT class): its id and
/// the name its own data gives. A cell the read reads got its row when it was
/// indexed (both sync paths write it from that read), so an indexed one whose
/// row is missing, or of another standard, is the index contradicting
/// itself; a pending one needs no row.
fn collection_display(
    store: &CkbadgerStore,
    id: &[u8],
    name: Option<String>,
    standard: ObjectStandard,
    indexed: bool,
) -> Result<Option<CellDisplay>> {
    let mut result = CellDisplay::new("collection", standard.asset_standard(), id);
    let entry = if standard == ObjectStandard::SporeCluster {
        store.get_spore(id)?
    } else {
        store.get_mnft(id)?
    };
    ensure!(
        !indexed || entry.is_some(),
        "missing indexed collection metadata {}",
        result.id
    );
    if let Some(entry) = entry {
        ensure!(
            entry.standard == standard,
            "collection {} standard mismatch",
            result.id
        );
    }
    result.name = name;
    Ok(Some(result))
}

/// An identity item's display: its id and its name. A `.bit` account's name
/// is its row's (what the index's one read took from the AccountCellData
/// entity each of its cells commits to, `DotbitWitnessBundle::account_cell_data`:
/// the entity whose bytes hash to the cell's `data[..32]`, under a name that
/// hashes to the id; `None` when no witness has named it); every other name
/// comes from this outpoint's bytes, and did:ckb supplies none. The row read is the `standard` item's
/// (`identity_data` is keyed by the standard and the id): another standard's
/// item of the same id bytes is another row, and a row whose value states
/// another standard than its key is the store's read's error.
fn identity_display(
    store: &CkbadgerStore,
    id: &[u8],
    name: Option<String>,
    standard: IdentityStandard,
    indexed: bool,
) -> Result<Option<CellDisplay>> {
    let mut result = CellDisplay::new("identity", standard.as_str(), id);
    let entry = store.get_identity(standard, id)?;
    ensure!(
        !indexed || entry.is_some(),
        "missing indexed identity metadata {}",
        result.id
    );
    result.name = if let Some(entry) = entry {
        if standard == IdentityStandard::DotBit {
            entry.name
        } else {
            name
        }
    } else {
        name
    };
    Ok(Some(result))
}

/// The name of the Spore cluster `cluster_id` that object `object` belongs
/// to: the cluster row's (immutable) name; `None` when the index holds no
/// row of it. A readable Spore may name a cluster the index holds no row of
/// (a cluster cell its read could not read is an ordinary cell): both sync
/// paths index the Spore with that cluster id and no description (re-sync
/// round C, P3c), so its display names the id and no name. A row of another
/// kind is an error no chain the Spore contracts admit reaches (re-sync round
/// C, round 2, R3): since the read takes the cluster id from `SporeData`'s
/// field 2 alone, as every contract version does, a Spore with a cluster id
/// was created beside a cell dep whose type script runs a Cluster binary and
/// whose args ARE that id (0.1.0 `get_position_by_type_args`:
/// `CLUSTER_CODE_HASHES.contains(&script.code_hash().unpack()) &&
/// script.args().as_slice()[..] == args[..]`; 0.2.x
/// `find_position_by_type_args(&cluster_id, CellDep,
/// Some(check_cluster_code_hash)).ok_or(Error::ClusterCellNotInDep)?`), and a
/// Cluster's args begin with the Type ID of its own creation (`verify_type_id`),
/// as a Spore's do of its own: no Spore id is a cluster's, and `spore_data`
/// holds only Spores and clusters.
fn spore_cluster_name(
    store: &CkbadgerStore,
    cluster_id: &[u8],
    object: &str,
) -> Result<Option<String>> {
    let Some(collection) = store.get_spore(cluster_id)? else {
        return Ok(None);
    };
    ensure!(
        collection.standard == ObjectStandard::SporeCluster
            && matches!(collection.extra, ObjectExtra::SporeCluster),
        "object {object} collection is not a Spore cluster",
    );
    Ok(collection.name)
}

/// A collection named by an item delta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeltaCollection {
    pub id: String,
    pub name: Option<String>,
}

/// What an object item delta names besides its id (TX-12, TX-29): its
/// collection, its asset class and its composition tier — the facts its
/// transaction tile ([`CellDisplay`]) shows, by the same rules: a spore's
/// cluster name and media tier are immutable evidence; an m-NFT token proves
/// only its class id (the class row's name and tier can change).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectDeltaContext {
    pub collection: Option<DeltaCollection>,
    /// The site's asset class (`dao | token | object | identity`): always
    /// `object` for an object item.
    pub class: &'static str,
    /// `CompositionTier::as_str` (`pure_ckb | btc_ckb | decentralized_mixture |
    /// centralized_mixture | unknown | decode_pending`) for a spore; `None`
    /// for a cluster and an m-NFT token.
    pub composition: Option<&'static str>,
    /// What the object is ([`ObjectDeltaRole::as_str`]); `None` only on a pool
    /// row whose object is not indexed yet.
    pub role: Option<&'static str>,
    /// An m-NFT token's index in its class, as the indexer read it from the
    /// token's type args (`ObjectExtra::MnftToken::token_index`): its own page,
    /// its class's list and its class's feed name it "<class name> #<index>"
    /// (polish lane S, closing P1-3: the class's feed named it by its id).
    /// Absent for every other object.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_index: Option<u32>,
}

/// The object cells the activity writer emits object item deltas for
/// (`emit_object_item_deltas` over the Spore / Cluster type scripts and the
/// m-NFT token type script) — every kind a committed delta can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectDeltaRole {
    Spore,
    Cluster,
    MnftToken,
}

impl ObjectDeltaRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Spore => "spore",
            Self::Cluster => "cluster",
            Self::MnftToken => "mnft_token",
        }
    }
}

/// [`ObjectDeltaContext`] of the object `object_id` (a spore, a Spore cluster
/// or an m-NFT token), read from its indexed row: each kind is described by
/// its own facts.
///
/// - spore: its cluster (immutable name; the Sole Spores sentinel with no
///   name for a clusterless spore) and its media tier;
/// - cluster: itself (its own id and immutable name), no composition — a
///   cluster holds no media;
/// - m-NFT token: its class id only (the class row's name and tier are
///   mutable, not evidence about this item).
///
/// `indexed` says whether the delta comes from a committed transaction. A
/// committed delta's object row is written in the same batch, so an id that
/// names no spore, cluster or m-NFT token is an error. A pool (pending) delta
/// may name an object whose creating transaction is the pending one: no row
/// exists yet, so nothing is known about its kind, collection or composition
/// and all three are `None` — the same rule as a pending tile ([`from_parts`]
/// with `indexed == false`).
pub fn object_delta_context(
    store: &CkbadgerStore,
    object_id: &[u8],
    indexed: bool,
) -> Result<ObjectDeltaContext> {
    let id = format!("0x{}", hex::encode(object_id));
    if let Some(entry) = store.get_spore(object_id)? {
        return match (&entry.standard, &entry.extra) {
            (ObjectStandard::Spore, ObjectExtra::Spore { media_profile, .. }) => {
                let cluster = entry.collection_id.as_deref().with_context(|| {
                    format!("spore {id} has no collection (not even Sole Spores)")
                })?;
                Ok(ObjectDeltaContext {
                    collection: Some(DeltaCollection {
                        id: format!("0x{}", hex::encode(cluster)),
                        name: if cluster == ckbadger_store::types::SOLE_SPORES_SENTINEL_COLLECTION
                        {
                            None
                        } else {
                            spore_cluster_name(store, cluster, &id)?
                        },
                    }),
                    class: "object",
                    composition: Some(media_profile.tier.as_str()),
                    role: Some(ObjectDeltaRole::Spore.as_str()),
                    token_index: None,
                })
            }
            (ObjectStandard::SporeCluster, ObjectExtra::SporeCluster) => {
                // A cluster IS its collection (both writers store it with no
                // parent); one that names a parent contradicts that.
                if let Some(parent) = &entry.collection_id {
                    anyhow::bail!(
                        "Spore cluster {id} names a parent collection 0x{}",
                        hex::encode(parent)
                    );
                }
                Ok(ObjectDeltaContext {
                    collection: Some(DeltaCollection {
                        id: id.clone(),
                        name: entry.name,
                    }),
                    class: "object",
                    composition: None,
                    role: Some(ObjectDeltaRole::Cluster.as_str()),
                    token_index: None,
                })
            }
            (standard, extra) => anyhow::bail!(
                "object item delta {id} names a {standard:?} row with payload {extra:?} in the spore store, \
                 neither a spore nor a Spore cluster"
            ),
        };
    }
    if let Some(entry) = store.get_mnft(object_id)? {
        let token_index = match (&entry.standard, &entry.extra) {
            (ObjectStandard::MnftToken, ObjectExtra::MnftToken { token_index, .. }) => *token_index,
            (standard, _) => {
                anyhow::bail!("object item delta {id} names a {standard:?} m-NFT row, not a token")
            }
        };
        let class = entry
            .collection_id
            .with_context(|| format!("m-NFT token {id} has no class"))?;
        return Ok(ObjectDeltaContext {
            collection: Some(DeltaCollection {
                id: format!("0x{}", hex::encode(&class)),
                name: None,
            }),
            class: "object",
            composition: None,
            role: Some(ObjectDeltaRole::MnftToken.as_str()),
            token_index: Some(token_index),
        });
    }
    ensure!(
        !indexed,
        "object item delta {id} names no indexed spore, Spore cluster or m-NFT token"
    );
    Ok(ObjectDeltaContext {
        collection: None,
        class: "object",
        composition: None,
        role: None,
        token_index: None,
    })
}

/// The common Molecule prefix in CKBFS RFC.md / RFC.v3.md is index,
/// checksum, content_type Bytes, filename Bytes. The contract uses compatible
/// decoding, so additional fields are legal. Metadata extraction validates the
/// table and Bytes boundaries; checksum/backlinks remain consensus concerns.
/// Bytes are not necessarily UTF-8: absence of display text preserves a valid
/// file's exact identity without inventing a lossy name.
/// https://github.com/code-monad/ckbfs/blob/master/contracts/ckbfs/src/entry.rs
fn ckbfs_filename(data: &[u8]) -> Result<Option<String>> {
    let fields = molecule_fields(data)?;
    ensure!(
        fields.len() >= 4,
        "expected at least 4 CKBFS fields, got {}",
        fields.len()
    );
    molecule_bytes(fields[2])?;
    Ok(std::str::from_utf8(molecule_bytes(fields[3])?)
        .ok()
        .map(str::to_owned))
}
/// The witness a CKBFS cell's content starts at: the cell data's first field.
/// Verified against mainnet cells of both bundled deployments: the 4-field
/// table (`0xb5d13ffe…`) holds a `Uint32` (`01000000` → witness 1); the
/// 5-field table (`0x31e63762…`) holds a `Uint32` fixvec of every content
/// witness (`0300000001000000…` → [1, 2, 3]), whose head is the first entry.
/// Any other shape is an error: the contract checks the content witness the
/// index names, so a cell whose index cannot be read is not guessed at.
pub(crate) fn ckbfs_head_witness_index(data: &[u8]) -> Result<usize> {
    let fields = molecule_fields(data)?;
    let index = match fields.len() {
        4 => {
            let index = fields[0];
            ensure!(
                index.len() == 4,
                "CKBFS 4-field index must be a Uint32, got {} bytes",
                index.len()
            );
            u32_at(index, 0)?
        }
        5 => {
            let indexes = fields[0];
            let count = u32_at(indexes, 0)?;
            ensure!(
                count.checked_mul(4).and_then(|bytes| bytes.checked_add(4)) == Some(indexes.len()),
                "CKBFS 5-field index fixvec declares {count} entries in {} bytes",
                indexes.len()
            );
            ensure!(count > 0, "CKBFS 5-field index fixvec names no witness");
            u32_at(indexes, 4)?
        }
        count => anyhow::bail!("CKBFS cell data has {count} fields; expected 4 or 5"),
    };
    Ok(index)
}
fn u32_at(data: &[u8], at: usize) -> Result<usize> {
    Ok(u32::from_le_bytes(
        data.get(at..at + 4)
            .ok_or_else(|| anyhow!("truncated Molecule header"))?
            .try_into()?,
    ) as usize)
}
fn molecule_fields(data: &[u8]) -> Result<Vec<&[u8]>> {
    ensure!(
        u32_at(data, 0)? == data.len(),
        "Molecule total size mismatch"
    );
    if data.len() == 4 {
        return Ok(vec![]);
    }
    let first = u32_at(data, 4)?;
    ensure!(
        first >= 8 && first % 4 == 0 && first <= data.len(),
        "invalid Molecule first offset {first}"
    );
    let count = first / 4 - 1;
    let mut offsets = (0..count)
        .map(|i| u32_at(data, 4 + 4 * i))
        .collect::<Result<Vec<_>>>()?;
    offsets.push(data.len());
    ensure!(
        offsets
            .windows(2)
            .all(|w| w[0] <= w[1] && w[1] <= data.len()),
        "invalid Molecule field offsets"
    );
    Ok(offsets.windows(2).map(|w| &data[w[0]..w[1]]).collect())
}
fn molecule_bytes(data: &[u8]) -> Result<&[u8]> {
    let n = u32_at(data, 0)?;
    ensure!(n == data.len() - 4, "Molecule Bytes length mismatch");
    Ok(&data[4..])
}

#[cfg(test)]
mod tests {
    use super::{read_udt_amount, UdtAmountReading};
    use ckbadger_indexer::parser::udt::UdtStandard;

    /// Lane B (B3): one amount rule for every display, the indexer's.
    #[test]
    fn udt_amount_is_the_first_16_bytes_or_a_described_absence() {
        let no = |standard, len: usize| match read_udt_amount(&standard, &vec![0x01; len]) {
            UdtAmountReading::NoAmount { reason } => reason,
            other => panic!("{len} bytes read as {other:?}"),
        };
        assert_eq!(
            no(UdtStandard::Xudt, 0),
            "xUDT data is 0 bytes; an amount is its first 16 bytes (u128 LE)"
        );
        assert_eq!(
            no(UdtStandard::Sudt, 1),
            "sUDT data is 1 byte; an amount is its first 16 bytes (u128 LE)"
        );
        assert!(no(UdtStandard::Xudt, 15).starts_with("xUDT data is 15 bytes"));
        let mut data = 42u128.to_le_bytes().to_vec();
        assert_eq!(
            read_udt_amount(&UdtStandard::Xudt, &data),
            UdtAmountReading::Amount(42)
        );
        data.extend_from_slice(&[0xff; 7]); // xUDT extension data after the amount
        assert_eq!(
            read_udt_amount(&UdtStandard::Xudt, &data),
            UdtAmountReading::Amount(42)
        );
    }

    use super::*;
    fn table(fields: &[Vec<u8>]) -> Vec<u8> {
        let mut offset = 4 * (fields.len() + 1);
        let total = offset + fields.iter().map(Vec::len).sum::<usize>();
        let mut out = (total as u32).to_le_bytes().to_vec();
        for f in fields {
            out.extend_from_slice(&(offset as u32).to_le_bytes());
            offset += f.len();
        }
        for f in fields {
            out.extend_from_slice(f);
        }
        out
    }
    fn bytes(data: &[u8]) -> Vec<u8> {
        let mut out = (data.len() as u32).to_le_bytes().to_vec();
        out.extend_from_slice(data);
        out
    }
    fn fields() -> Vec<Vec<u8>> {
        vec![
            0u32.to_le_bytes().to_vec(),
            42u32.to_le_bytes().to_vec(),
            bytes(b"text/plain"),
            bytes("文件.json".as_bytes()),
        ]
    }
    #[test]
    fn ckbfs_metadata_decodes_both_bundled_schemas() {
        assert_eq!(
            ckbfs_filename(&table(&fields())).unwrap().as_deref(),
            Some("文件.json")
        );
        let mut v2 = fields();
        v2[0] = [2u32.to_le_bytes(), 3u32.to_le_bytes(), 5u32.to_le_bytes()].concat();
        let backlink = table(&[
            bytes(&[0x17; 32]),
            [1u32.to_le_bytes(), 2u32.to_le_bytes()].concat(),
            42u32.to_le_bytes().to_vec(),
        ]);
        v2.push(table(&[backlink]));
        assert_eq!(
            ckbfs_filename(&table(&v2)).unwrap().as_deref(),
            Some("文件.json")
        );
        v2[0] = 0u32.to_le_bytes().to_vec();
        v2[4] = 4u32.to_le_bytes().to_vec();
        assert_eq!(
            ckbfs_filename(&table(&v2)).unwrap().as_deref(),
            Some("文件.json")
        );
    }
    #[test]
    fn ckbfs_head_witness_index_reads_both_bundled_layouts() {
        // 4 fields: a Uint32 index.
        let mut v3 = fields();
        v3[0] = 7u32.to_le_bytes().to_vec();
        assert_eq!(ckbfs_head_witness_index(&table(&v3)).unwrap(), 7);
        // 5 fields: a Uint32 fixvec whose first entry is the head witness.
        let mut v2 = fields();
        v2[0] = [3u32, 4, 2, 9]
            .iter()
            .flat_map(|n| n.to_le_bytes())
            .collect();
        v2.push(4u32.to_le_bytes().to_vec());
        assert_eq!(ckbfs_head_witness_index(&table(&v2)).unwrap(), 4);
        // A fixvec whose count disagrees with its width, or that is empty.
        v2[0] = [2u32, 4].iter().flat_map(|n| n.to_le_bytes()).collect();
        assert!(ckbfs_head_witness_index(&table(&v2)).is_err());
        v2[0] = 0u32.to_le_bytes().to_vec();
        assert!(ckbfs_head_witness_index(&table(&v2)).is_err());
        // A 4-field index that is not a Uint32, and other field counts.
        v3[0] = [1u32, 1].iter().flat_map(|n| n.to_le_bytes()).collect();
        assert!(ckbfs_head_witness_index(&table(&v3)).is_err());
        assert!(ckbfs_head_witness_index(&table(&fields()[..3])).is_err());
        assert!(ckbfs_head_witness_index(&[1, 2, 3]).is_err());
    }
    #[test]
    fn ckbfs_metadata_accepts_binary_names_but_rejects_malformed_molecule() {
        let valid = table(&fields());
        for len in 0..valid.len() {
            assert!(ckbfs_filename(&valid[..len]).is_err(), "truncated at {len}");
        }
        let mut bad = valid.clone();
        bad[4..8].copy_from_slice(&999u32.to_le_bytes());
        assert!(ckbfs_filename(&bad).is_err());
        let mut f = fields();
        f[3] = bytes(&[0xff]);
        assert!(ckbfs_filename(&table(&f)).unwrap().is_none());
        f = fields();
        f[3][0..4].copy_from_slice(&999u32.to_le_bytes());
        assert!(ckbfs_filename(&table(&f)).is_err());
        f = fields();
        f.push(vec![0xff]);
        assert_eq!(
            ckbfs_filename(&table(&f)).unwrap().as_deref(),
            Some("文件.json")
        );
        f = fields();
        f[2] = vec![0];
        assert!(ckbfs_filename(&table(&f)).is_err());
    }
    #[test]
    fn unknown_protocol_does_not_decode_lookalike_file_bytes() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let script = ScriptResponse {
            code_hash: format!("0x{}", "44".repeat(32)),
            hash_type: "data1".into(),
            args: "0x".into(),
        };
        assert!(from_parts(
            &store,
            ckbadger_indexer::parser::registry::Network::Mainnet,
            Some(&script),
            &table(&fields()),
            ProtocolRead::OwnWitness(None),
            true
        )
        .unwrap()
        .is_none());
    }
    /// Lane "rvom harvest", P2d: a cell under the did:ckb type script has a
    /// display exactly when its type args are an id this index holds (20 to
    /// 32 bytes, the indexer's one rule `DidCkbParser::is_item_id`): an
    /// indexed cell and a pending one alike. With other args it is no item:
    /// no display, and no error for the identity row it has none of (the
    /// display answered `missing indexed identity metadata` for an indexed
    /// one, and named a pending one an identity of its args).
    #[test]
    fn a_did_ckb_typed_cell_has_a_display_exactly_when_its_type_args_are_an_id() {
        let network = ckbadger_indexer::parser::registry::Network::Mainnet;
        let dir = tempfile::TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let ((code_hash, hash_type), _) = PROTOCOL_REGISTRY
            .protocol_pairs_on(network)
            .find(|(_, p)| *p == ProtocolScript::DidCkb)
            .unwrap();
        let script_of = |args_len: usize| ScriptResponse {
            code_hash: format!("0x{}", hex::encode(code_hash)),
            hash_type: ckbadger_common::hash_type_label(hash_type).unwrap().into(),
            args: format!("0x{}", "71".repeat(args_len)),
        };
        for (args_len, is_item) in [
            (0, false),
            (19, false),
            (20, true),
            (32, true),
            (33, false),
            (64, false),
        ] {
            let script = script_of(args_len);
            assert_eq!(
                has_display(network, Some(&script)).unwrap(),
                is_item,
                "{args_len} bytes of type args"
            );
            // a pending cell (no row is asked for)
            let pending = from_parts(
                &store,
                ckbadger_indexer::parser::registry::Network::Mainnet,
                Some(&script),
                b"did",
                ProtocolRead::OwnWitness(None),
                false,
            )
            .unwrap();
            assert_eq!(
                pending
                    .as_ref()
                    .map(|display| (display.kind, display.id.clone())),
                is_item.then(|| ("identity", script.args.clone())),
                "{args_len} bytes of type args, pending"
            );
            // an indexed cell: an item must find its row, a cell that is no
            // item has none to find
            let indexed = from_parts(
                &store,
                ckbadger_indexer::parser::registry::Network::Mainnet,
                Some(&script),
                b"did",
                ProtocolRead::OwnWitness(None),
                true,
            );
            if is_item {
                assert!(
                    format!("{:#}", indexed.unwrap_err())
                        .contains("missing indexed identity metadata"),
                    "{args_len} bytes of type args, indexed"
                );
            } else {
                assert!(
                    indexed.unwrap().is_none(),
                    "{args_len} bytes of type args, indexed"
                );
            }
        }
    }
    #[test]
    fn pending_spore_has_exact_identity_without_inventing_media_or_collection_name() {
        let network = ckbadger_indexer::parser::registry::Network::Mainnet;
        let dir = tempfile::TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        // a pair Spore runs, its hash type with it (resync/protocol-pairs)
        let ((code_hash, hash_type), _) = PROTOCOL_REGISTRY
            .protocol_pairs_on(network)
            .find(|(_, p)| *p == ProtocolScript::SporeNft)
            .unwrap();
        let script = ScriptResponse {
            code_hash: format!("0x{}", hex::encode(code_hash)),
            hash_type: ckbadger_common::hash_type_label(hash_type).unwrap().into(),
            args: format!("0x{}", "33".repeat(32)),
        };
        let data = table(&[bytes(b"text/plain"), bytes(b"test"), bytes(&[0x44; 32])]);
        let item = from_parts(
            &store,
            ckbadger_indexer::parser::registry::Network::Mainnet,
            Some(&script),
            &data,
            ProtocolRead::OwnWitness(None),
            false,
        )
        .unwrap()
        .unwrap();
        assert_eq!(item.kind, "object");
        assert_eq!(item.id, format!("0x{}", "33".repeat(32)));
        assert_eq!(item.collection_id, Some(format!("0x{}", "44".repeat(32))));
        assert!(
            item.name.is_none()
                && item.collection_name.is_none()
                && item.composition_tier.is_none()
        );
    }
    /// TX-12 / TX-29: an object item delta names its collection, asset class
    /// and composition tier — the facts its transaction tile shows — read
    /// from the spore and cluster rows.
    #[test]
    fn object_delta_context_names_collection_class_and_composition() {
        use ckbadger_store::{
            types::{CompositionTier, ObjectEntry, SporeMediaProfile},
            StoreBatch,
        };
        let dir = tempfile::TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let cluster = vec![0x86; 32];
        let spore = vec![0x51; 32];
        let token = [vec![0x3c; 24], vec![0, 0, 0, 7]].concat();
        let entry =
            |standard, collection_id: Option<Vec<u8>>, name: Option<&str>, extra| ObjectEntry {
                unread: None,
                standard,
                collection_id,
                token_id: None,
                owner_lock_hash: None,
                name: name.map(str::to_string),
                description: None,
                is_live: true,
                created_at_block: 1,
                created_at_tx: vec![0; 32],
                extra,
            };
        let mut batch = StoreBatch::new(&store);
        batch.put_spore(
            &cluster,
            &entry(
                ObjectStandard::SporeCluster,
                None,
                Some("Nervape"),
                ObjectExtra::SporeCluster,
            ),
        );
        batch.put_spore(
            &spore,
            &entry(
                ObjectStandard::Spore,
                Some(cluster.clone()),
                None,
                ObjectExtra::Spore {
                    content_type: "application/vnd.cell.dob@v1".into(),
                    content_length: 10,
                    media_profile: SporeMediaProfile {
                        tier: CompositionTier::BtcCkb,
                        ..Default::default()
                    },
                },
            ),
        );
        batch.put_mnft(
            &token,
            &entry(
                ObjectStandard::MnftToken,
                Some(token[..24].to_vec()),
                None,
                ObjectExtra::MnftToken {
                    token_index: 7,
                    characteristic: vec![0; 8],
                    configure: 0,
                    state: 0,
                },
            ),
        );
        batch.commit().unwrap();

        assert_eq!(
            serde_json::to_value(object_delta_context(&store, &spore, true).unwrap()).unwrap(),
            serde_json::json!({
                "collection": {"id": format!("0x{}", "86".repeat(32)), "name": "Nervape"},
                "class": "object",
                "composition": "btc_ckb",
                "role": "spore",
            })
        );
        // A cluster (its creation / transfer emits an object delta too) is its
        // own collection and holds no media.
        assert_eq!(
            serde_json::to_value(object_delta_context(&store, &cluster, true).unwrap()).unwrap(),
            serde_json::json!({
                "collection": {"id": format!("0x{}", "86".repeat(32)), "name": "Nervape"},
                "class": "object",
                "composition": null,
                "role": "cluster",
            })
        );
        // An m-NFT token names its class; the class's mutable current name and
        // tier are not evidence about this item (the tile's rule). Its index in
        // its class is (polish lane S: its class's page names it "<class> #7",
        // as its own page and the class's list do); a spore and a cluster have
        // none.
        assert_eq!(
            serde_json::to_value(object_delta_context(&store, &token, true).unwrap()).unwrap(),
            serde_json::json!({
                "collection": {"id": format!("0x{}", "3c".repeat(24)), "name": null},
                "class": "object",
                "composition": null,
                "role": "mnft_token",
                "tokenIndex": 7,
            })
        );
        // An object delta naming no indexed object is an error, not a blank.
        let error = object_delta_context(&store, &[0x99; 32], true)
            .unwrap_err()
            .to_string();
        assert!(error.contains("0x9999"), "{error}");
        // A pending delta's object may not be indexed yet: nothing is known
        // about it beyond its class.
        assert_eq!(
            serde_json::to_value(object_delta_context(&store, &[0x99; 32], false).unwrap())
                .unwrap(),
            serde_json::json!({
                "collection": null, "class": "object", "composition": null, "role": null,
            })
        );
        // An indexed object reads the same from a pending row.
        assert_eq!(
            object_delta_context(&store, &spore, false).unwrap(),
            object_delta_context(&store, &spore, true).unwrap()
        );
        // A spore-store row that is neither a spore nor a cluster is no object
        // the activity writer emits deltas for: an error naming it.
        let foreign = vec![0x5f; 32];
        let mut batch = StoreBatch::new(&store);
        batch.put_spore(
            &foreign,
            &entry(
                ObjectStandard::MnftIssuer,
                None,
                None,
                ObjectExtra::MnftIssuer {
                    class_count: 0,
                    set_count: 0,
                    info: None,
                },
            ),
        );
        // A cluster row that names a parent collection contradicts both writers.
        let nested = vec![0x6e; 32];
        batch.put_spore(
            &nested,
            &entry(
                ObjectStandard::SporeCluster,
                Some(cluster.clone()),
                Some("Nested"),
                ObjectExtra::SporeCluster,
            ),
        );
        batch.commit().unwrap();
        let error = object_delta_context(&store, &foreign, true)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(&"5f".repeat(32)) && error.contains("MnftIssuer"),
            "{error}"
        );
        let error = object_delta_context(&store, &nested, true)
            .unwrap_err()
            .to_string();
        assert!(error.contains("parent collection 0x8686"), "{error}");
    }

    #[test]
    fn historical_mnft_does_not_borrow_mutable_current_class_metadata() {
        use ckbadger_store::{
            types::{CompositionTier, ObjectEntry},
            StoreBatch,
        };
        let dir = tempfile::TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let id = vec![0x33; 28];
        let class = id[..24].to_vec();
        let token = ObjectEntry {
            unread: None,
            standard: ObjectStandard::MnftToken,
            collection_id: Some(class.clone()),
            token_id: None,
            owner_lock_hash: None,
            name: None,
            description: None,
            is_live: false,
            created_at_block: 1,
            created_at_tx: vec![0; 32],
            extra: ObjectExtra::MnftToken {
                token_index: 0x33333333,
                characteristic: vec![0; 8],
                configure: 0,
                state: 0,
            },
        };
        let current_class = ObjectEntry {
            unread: None,
            standard: ObjectStandard::MnftClass,
            collection_id: None,
            token_id: None,
            owner_lock_hash: None,
            name: Some("changed later".into()),
            description: None,
            is_live: true,
            created_at_block: 1,
            created_at_tx: vec![0; 32],
            extra: ObjectExtra::MnftClass {
                description: None,
                renderer: Some("https://changed-later.example".into()),
                total: 10,
                issued: 1,
                configure: 0,
                composition_tier: CompositionTier::CentralizedMixture,
            },
        };
        let mut batch = StoreBatch::new(&store);
        batch.put_mnft(&id, &token);
        batch.put_mnft(&class, &current_class);
        batch.commit().unwrap();
        let script = ScriptResponse {
            code_hash: ckbadger_indexer::parser::mnft::MNFT_TOKEN_CODE_HASH.into(),
            hash_type: "type".into(),
            args: format!("0x{}", hex::encode(&id)),
        };
        let item = from_parts(
            &store,
            ckbadger_indexer::parser::registry::Network::Mainnet,
            Some(&script),
            &[0; 11],
            ProtocolRead::OwnWitness(None),
            true,
        )
        .unwrap()
        .unwrap();
        assert_eq!(item.id, format!("0x{}", hex::encode(id)));
        assert_eq!(
            item.collection_id,
            Some(format!("0x{}", hex::encode(class)))
        );
        assert!(
            item.name.is_none()
                && item.collection_name.is_none()
                && item.composition_tier.is_none()
        );
    }
    #[test]
    fn spore_metadata_payload_variant_mismatch_is_contextual() {
        let network = ckbadger_indexer::parser::registry::Network::Mainnet;
        use ckbadger_store::types::ObjectEntry;
        let dir = tempfile::TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let id = [0x33; 32];
        store
            .put_spore_direct(
                &id,
                &ObjectEntry {
                    unread: None,
                    standard: ObjectStandard::Spore,
                    collection_id: None,
                    token_id: None,
                    owner_lock_hash: None,
                    name: None,
                    description: None,
                    is_live: false,
                    created_at_block: 1,
                    created_at_tx: vec![0; 32],
                    extra: ObjectExtra::SporeCluster,
                },
            )
            .unwrap();
        // a pair Spore runs, its hash type with it (resync/protocol-pairs)
        let ((code_hash, hash_type), _) = PROTOCOL_REGISTRY
            .protocol_pairs_on(network)
            .find(|(_, p)| *p == ProtocolScript::SporeNft)
            .unwrap();
        let script = ScriptResponse {
            code_hash: format!("0x{}", hex::encode(code_hash)),
            hash_type: ckbadger_common::hash_type_label(hash_type).unwrap().into(),
            args: format!("0x{}", hex::encode(id)),
        };
        let data = table(&[bytes(b"text/plain"), bytes(b"test"), vec![]]);
        let error = from_parts(
            &store,
            ckbadger_indexer::parser::registry::Network::Mainnet,
            Some(&script),
            &data,
            ProtocolRead::OwnWitness(None),
            true,
        )
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("payload variant") && error.contains(&hex::encode(id)),
            "{error}"
        );
    }

    /// A type script of `protocol`'s first registered pair with `args`.
    fn deployment(protocol: ProtocolScript, args: &[u8]) -> ScriptResponse {
        let network = ckbadger_indexer::parser::registry::Network::Mainnet;
        let ((code_hash, hash_type), _) = PROTOCOL_REGISTRY
            .protocol_pairs_on(network)
            .find(|(_, p)| *p == protocol)
            .unwrap();
        ScriptResponse {
            code_hash: format!("0x{}", hex::encode(code_hash)),
            hash_type: ckbadger_common::hash_type_label(hash_type).unwrap().into(),
            args: format!("0x{}", hex::encode(args)),
        }
    }

    /// m-NFT class data: version, total and issued (u32 BE), configure, then
    /// name, description and renderer as u16-BE vartexts.
    fn class_data(name: &str) -> Vec<u8> {
        let mut data = vec![0u8];
        data.extend_from_slice(&10u32.to_be_bytes());
        data.extend_from_slice(&3u32.to_be_bytes());
        data.push(0);
        for text in [name, "a class", ""] {
            data.extend_from_slice(&(text.len() as u16).to_be_bytes());
            data.extend_from_slice(text.as_bytes());
        }
        data
    }

    fn collection_row(standard: ObjectStandard) -> ckbadger_store::types::ObjectEntry {
        ckbadger_store::types::ObjectEntry {
            unread: None,
            standard,
            collection_id: None,
            token_id: None,
            owner_lock_hash: None,
            name: Some("renamed later".into()),
            description: None,
            is_live: true,
            created_at_block: 1,
            created_at_tx: vec![0; 32],
            extra: if standard == ObjectStandard::SporeCluster {
                ObjectExtra::SporeCluster
            } else {
                ObjectExtra::MnftClass {
                    description: None,
                    renderer: None,
                    total: 10,
                    issued: 3,
                    configure: 0,
                    composition_tier: ckbadger_store::types::CompositionTier::Unknown,
                }
            },
        }
    }

    /// Re-sync round C, D1: a Spore cluster cell and an m-NFT class cell the
    /// one read reads show a `collection` display: the cluster id (32 bytes)
    /// / class id (24 bytes), `standard` as the object display has it, and
    /// the name THIS cell's data gives, not the row's current one; every
    /// other field null. Before, neither type had a display. A cell the read
    /// cannot read has none, whether the display reads it or the caller did.
    #[test]
    fn a_readable_cluster_or_class_cell_shows_a_collection_display() {
        let network = ckbadger_indexer::parser::registry::Network::Mainnet;
        let dir = tempfile::TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let cluster_id = [0x57; 32];
        let mut class_id = vec![0x58; 20];
        class_id.extend_from_slice(&7u32.to_be_bytes());
        let mut batch = ckbadger_store::StoreBatch::new(&store);
        batch.put_spore(&cluster_id, &collection_row(ObjectStandard::SporeCluster));
        batch.put_mnft(&class_id, &collection_row(ObjectStandard::MnftClass));
        batch.commit().unwrap();
        let cases = [
            (
                deployment(ProtocolScript::Cluster, &cluster_id),
                table(&[bytes(b"Then"), bytes(b"a cluster")]),
                "spore",
                cluster_id.to_vec(),
            ),
            (
                deployment(ProtocolScript::MnftClass, &class_id),
                class_data("Then"),
                "m-nft",
                class_id.clone(),
            ),
        ];
        for (script, data, standard, id) in &cases {
            assert!(has_display(network, Some(script)).unwrap(), "{standard}");
            for indexed in [true, false] {
                let shown = from_parts(
                    &store,
                    ckbadger_indexer::parser::registry::Network::Mainnet,
                    Some(script),
                    data,
                    ProtocolRead::OwnWitness(None),
                    indexed,
                )
                .unwrap()
                .unwrap_or_else(|| panic!("{standard} collection cell has no display"));
                assert_eq!(
                    serde_json::to_value(&shown).unwrap(),
                    serde_json::json!({
                        "kind": "collection",
                        "standard": standard,
                        "id": format!("0x{}", hex::encode(id)),
                        "name": "Then",
                        "collectionId": null,
                        "collectionName": null,
                        "symbol": null,
                        "decimals": null,
                        "amount": null,
                        "noAmountReason": null,
                        "compositionTier": null,
                    }),
                    "{standard} indexed={indexed}"
                );
            }
            for read in [ProtocolRead::OwnWitness(None), ProtocolRead::Item(None)] {
                let unreadable = from_parts(
                    &store,
                    ckbadger_indexer::parser::registry::Network::Mainnet,
                    Some(script),
                    b"junk",
                    read,
                    true,
                );
                assert!(
                    matches!(unreadable, Ok(None)),
                    "{standard} {read:?}: {unreadable:?}"
                );
            }
        }
    }

    /// D1, like the object and identity displays: a cluster / class cell the
    /// read reads got its row when it was indexed, so an indexed one without
    /// its row is the index contradicting itself; a pending one needs none.
    /// An m-NFT issuer cell has no display.
    #[test]
    fn an_indexed_collection_cell_requires_its_row_and_an_issuer_has_none() {
        let network = ckbadger_indexer::parser::registry::Network::Mainnet;
        let dir = tempfile::TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let script = deployment(ProtocolScript::Cluster, &[0x59; 32]);
        let data = table(&[bytes(b"Orphan"), bytes(b"")]);
        let shown = |indexed| {
            from_parts(
                &store,
                ckbadger_indexer::parser::registry::Network::Mainnet,
                Some(&script),
                &data,
                ProtocolRead::OwnWitness(None),
                indexed,
            )
        };
        let error = shown(true).unwrap_err().to_string();
        assert!(
            error.contains("missing indexed collection metadata")
                && error.contains(&"59".repeat(32)),
            "{error}"
        );
        assert_eq!(shown(false).unwrap().unwrap().kind, "collection");
        let issuer = deployment(ProtocolScript::MnftIssuer, &[0x5b; 32]);
        assert!(!has_display(network, Some(&issuer)).unwrap());
    }

    /// Re-sync round C, rule 7: a CKBFS-typed cell whose data the file read
    /// cannot read is an ordinary cell, as a protocol cell the one read
    /// cannot read is: no display (it was an error, "invalid CKBFS cell
    /// data", and the transaction detail answered 500).
    #[test]
    fn a_ckbfs_cell_the_file_read_cannot_read_has_no_display() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let script = deployment(ProtocolScript::Ckbfs, &[0x5c; 32]);
        let shown = |data: &[u8]| {
            from_parts(
                &store,
                ckbadger_indexer::parser::registry::Network::Mainnet,
                Some(&script),
                data,
                ProtocolRead::OwnWitness(None),
                true,
            )
        };
        assert!(shown(&[1, 2, 3]).unwrap().is_none());
        assert_eq!(
            shown(&table(&fields())).unwrap().unwrap().name.as_deref(),
            Some("文件.json")
        );
    }

    /// The DAS root AccountCell: account hash, the all-zero account id, a next
    /// id, `expired_at = u64::MAX`, no name. Every registration in its slot
    /// re-creates it.
    fn das_root_account_cell_data() -> Vec<u8> {
        let mut data = vec![0x11; 32];
        data.extend_from_slice(&[0; 20]);
        data.extend_from_slice(&[0x22; 20]);
        data.extend_from_slice(&u64::MAX.to_le_bytes());
        data
    }

    /// Review finding 9: a `.bit` AccountCell whose data names no account is
    /// not an identity to the indexer (the one read,
    /// `protocol_cell::read_dotbit_account`, on both sync paths: logged, no
    /// identity row, the unindexed-protocol marker), so its display is none,
    /// like any plain cell. It was reported
    /// `malformed`, which failed the whole transaction detail and cell page
    /// (500) for every transaction re-creating the DAS root AccountCell. An
    /// AccountCell that does name an account is an identity, and its missing
    /// row in an indexed transaction stays an error.
    #[test]
    fn dotbit_account_cell_naming_no_account_has_no_display_like_the_indexer() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let script = ScriptResponse {
            code_hash: ckbadger_indexer::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID.into(),
            hash_type: "type".into(),
            args: "0x".into(),
        };
        let root = das_root_account_cell_data();
        for indexed in [true, false] {
            assert!(
                from_parts(
                    &store,
                    ckbadger_indexer::parser::registry::Network::Mainnet,
                    Some(&script),
                    &root,
                    ProtocolRead::OwnWitness(None),
                    indexed
                )
                .unwrap()
                .is_none(),
                "indexed={indexed}"
            );
        }

        let mut named = root;
        named[32..52].copy_from_slice(&[0x5a; 20]);
        let error = from_parts(
            &store,
            ckbadger_indexer::parser::registry::Network::Mainnet,
            Some(&script),
            &named,
            ProtocolRead::OwnWitness(None),
            true,
        )
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("missing indexed identity metadata") && error.contains(&"5a".repeat(20)),
            "{error}"
        );
    }

    /// The one decision's record (round 3 of lane "rvom harvest, no re-sync",
    /// item 1): an out point the index records as an account is that account;
    /// one it marks as naming no account is none; neither record, or both, is
    /// an error naming the out point.
    #[test]
    fn recorded_dotbit_account_reads_the_indexers_record_and_refuses_neither_or_both() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let tx = [0x7a; 32];
        let mut batch = ckbadger_store::StoreBatch::new(&store);
        batch.put_dotbit_account_outpoint(&tx, 0, &[0x5a; 20]);
        // An AccountCell whose data names no account: the unreadable-protocol
        // marker the indexer writes for it (store layout 15).
        let names_no_account = ckbadger_store::UnreadableProtocolMarker::new(
            ckbadger_store::unread::protocol_code::DOTBIT_ACCOUNT,
            ckbadger_store::unread::reason_code::DOTBIT_ACCOUNT_DATA,
            12,
        )
        .unwrap();
        batch.put_unreadable_protocol_outpoint(&tx, 1, &names_no_account);
        batch.put_dotbit_account_outpoint(&tx, 3, &[0x5b; 20]);
        batch.put_unreadable_protocol_outpoint(&tx, 3, &names_no_account);
        batch.commit().unwrap();
        assert_eq!(
            recorded_dotbit_account(&store, &tx, 0).unwrap(),
            Some(vec![0x5a; 20])
        );
        assert_eq!(recorded_dotbit_account(&store, &tx, 1).unwrap(), None);
        let lost = recorded_dotbit_account(&store, &tx, 2)
            .unwrap_err()
            .to_string();
        // Re-pinned in re-sync round C: the record is the one every item
        // protocol's out point has (`recorded_protocol_item`), so its words
        // name the item id and the unindexed-protocol marker (they named the
        // account id and "the marker that it names no account").
        assert!(
            lost.contains(&format!("0x{}:2", "7a".repeat(32)))
                && lost.contains(".bit AccountCell")
                && lost.contains("neither its item id nor the unindexed-protocol marker"),
            "{lost}"
        );
        let twice = recorded_dotbit_account(&store, &tx, 3)
            .unwrap_err()
            .to_string();
        assert!(
            twice.contains(&format!("0x{}:3", "7a".repeat(32)))
                && twice.contains(&"5b".repeat(20))
                && twice.contains("both"),
            "{twice}"
        );
    }
}
