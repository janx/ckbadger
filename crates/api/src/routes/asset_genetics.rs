//! Whole-collection, read-time DOB evidence. VM output remains the sole trait
//! value source. Current decoder byte rules and cached results are separate.
use super::{asset_history, asset_protocol, assets::NftLifecycleStandard};
use crate::{
    response::{default_limit, ok, ApiError, ApiResult, ApiRouteError, CursorPaginatedResponse},
    utils::parse_hash32,
    AppState,
};
use anyhow::{ensure, Context, Result};
use axum::{
    extract::{Path, Query, State},
    routing::get,
    Router,
};
use ckbadger_store::{DecodeOutcome, ObjectEntry, ObjectStandard};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, sync::Arc};

pub(crate) fn merged_traits(
    entry: &ckbadger_store::DobDecodedEntry,
) -> Vec<super::spore::DobTraitResponse> {
    let mut traits: Vec<super::spore::DobTraitResponse> = Vec::new();
    for step in &entry.steps {
        let names: std::collections::HashSet<&str> = step
            .traits
            .iter()
            .map(|trait_value| trait_value.name.as_str())
            .collect();
        // A later decoder replaces a name's group. Values within that one
        // decoder output remain distinct evidence, including repeated values.
        traits.retain(|trait_value| !names.contains(trait_value.name.as_str()));
        traits.extend(
            step.traits
                .iter()
                .map(|trait_value| super::spore::DobTraitResponse {
                    name: trait_value.name.clone(),
                    value: trait_value.value.clone(),
                }),
        );
    }
    traits
}
fn is_dob(entry: &ObjectEntry) -> Result<bool> {
    let ckbadger_store::ObjectExtra::Spore { content_type, .. } = &entry.extra else {
        anyhow::bail!("Spore item has incompatible metadata")
    };
    Ok(matches!(
        ckbadger_indexer::sync::dob_decode_worker::parse_dob_version_from_content_type(
            content_type
        ),
        Some(0 | 1)
    ))
}
fn not_dob_traits() -> Value {
    json!({"status":"notDob","decodedAt":null,"traits":[],"source":"cachedVm","originalDecoderHashRecorded":false})
}
fn cached_traits(state: &AppState, id: &[u8]) -> Result<Value> {
    Ok(match state.store.get_dob_decode_outcome(id)? {
        Some(DecodeOutcome::Decoded(entry)) => {
            json!({"status":"decoded","decodedAt":entry.decoded_at.to_string(),"traits":merged_traits(&entry),"source":"cachedVm","originalDecoderHashRecorded":false})
        }
        Some(DecodeOutcome::Failed(failure)) => {
            json!({"status":"failed","decodedAt":null,"traits":[],"source":"cachedVm","originalDecoderHashRecorded":false,"reason":failure.message})
        }
        None => {
            json!({"status":"pending","decodedAt":null,"traits":[],"source":"cachedVm","originalDecoderHashRecorded":false})
        }
    })
}

pub(crate) fn cluster_items(state: &AppState, id: &[u8]) -> Result<Vec<(Vec<u8>, ObjectEntry)>> {
    let mut items = Vec::new();
    for row in state
        .store
        .prefix_iterator_cf(state.store.cf_spore_by_cluster(), id)
    {
        let (key, _) = row?;
        if !key.starts_with(id) {
            break;
        }
        ensure!(
            key.len() == 64,
            "cluster membership key width {}, cluster=0x{}",
            key.len(),
            hex::encode(id)
        );
        let item_id = key[32..].to_vec();
        let item = state.store.get_spore(&item_id)?.with_context(|| {
            format!(
                "cluster membership points to missing spore 0x{}",
                hex::encode(&item_id)
            )
        })?;
        ensure!(
            item.standard == ObjectStandard::Spore,
            "cluster membership points to non-spore"
        );
        let collection = item.collection_id.as_deref().with_context(|| {
            format!(
                "Spore 0x{} missing normalized collection membership",
                hex::encode(&item_id)
            )
        })?;
        ensure!(
            collection == id,
            "spore collection membership mismatch: 0x{}",
            hex::encode(&item_id)
        );
        items.push((item_id, item));
    }
    items.sort_by(|a, b| {
        b.1.created_at_block
            .cmp(&a.1.created_at_block)
            .then_with(|| a.0.cmp(&b.0))
    });
    Ok(items)
}

fn exact_bounds(value: &mut Value) {
    // Declared offsets are u64 protocol integers. Preserve them beyond JS's
    // exact-number range; mapped offsets are bounded by a real cell's bytes.
    if let Some(genes) = value.get_mut("genes").and_then(Value::as_array_mut) {
        for gene in genes {
            for key in ["byteOffset", "byteLength"] {
                if let Some(n) = gene.get(key).and_then(Value::as_u64) {
                    gene[key] = Value::String(n.to_string())
                }
            }
        }
    }
}

/// A decoder step's description as `currentPattern` serves it: the decoder
/// crate's reading (`supported`, or `unsupported` — the explorer describes no
/// byte mapping for that decoder binary), or `unreadable` (R4, lane J, J6) —
/// the creator wrote a decoder hash of another width than 32 bytes, or a
/// pattern the binary's reviewed dialect does not parse. Kept apart so
/// `unsupported` keeps its one meaning.
enum StepDescription {
    Pattern(ckbadger_dob_decoder::pattern::PatternDescription),
    Unreadable { reason: String },
}

impl StepDescription {
    fn to_json(&self) -> Result<Value> {
        Ok(match self {
            StepDescription::Pattern(description) => {
                let mut value = serde_json::to_value(description)?;
                exact_bounds(&mut value);
                value
            }
            StepDescription::Unreadable { reason } => {
                json!({"status":"unreadable","reason":reason})
            }
        })
    }
}

fn current_pattern(
    state: &AppState,
    cluster: Option<&ObjectEntry>,
    dna: Option<&[u8]>,
) -> Result<Value> {
    let Some(description) = cluster.and_then(|c| c.description.as_deref()) else {
        return Ok(json!({"status":"notDob","steps":[]}));
    };
    let metadata: Value = match serde_json::from_str(description) {
        Ok(v) => v,
        Err(_) => return Ok(json!({"status":"notDob","steps":[]})),
    };
    let Some(dob) = metadata.get("dob") else {
        return Ok(json!({"status":"notDob","steps":[]}));
    };
    use ckbadger_dob_decoder::pattern::PatternDescription;
    use ckbadger_dob_decoder::types::DecoderRef;
    use ckbadger_indexer::sync::dob_decode_worker::{
        parse_decoder_steps, parse_dob_version_from_cluster,
    };
    // R4 (lane J): the description is the cluster creator's bytes. A `dob`
    // the decoder's own parsers refuse is a status of its own, with their
    // reason and no steps — the indexer's DOB decode worker refuses the same
    // `dob` with the same two parsers and records each DOB spore of the
    // cluster as failed (`ClusterMetadataInvalid`).
    //
    // The description read here is the cluster's stored row, which holds the
    // cell's bytes as the chain has them (the indexer writes it from the
    // cluster cell). So the API cannot tell a row damaged in the store from a
    // description its creator wrote that the parsers refuse: both read as
    // `dobUnreadable` (a non-JSON description as `notDob`), not as a 500
    // (round 3 of lane "rvom harvest, no re-sync", item 6; the reader's
    // finding 6, no change).
    let unreadable =
        |e: anyhow::Error| json!({"status":"dobUnreadable","reason":format!("{e:#}"),"steps":[]});
    let version = match parse_dob_version_from_cluster(dob) {
        Ok(version) => version,
        Err(e) => return Ok(unreadable(e)),
    };
    let mut parsed_steps = match parse_decoder_steps(dob) {
        Ok(steps) => steps,
        Err(e) => return Ok(unreadable(e)),
    };
    if version == ckbadger_indexer::sync::dob_decode_worker::DobVersion::V0 {
        parsed_steps.truncate(1);
    }
    let mut steps = Vec::new();
    for (index, step) in parsed_steps.into_iter().enumerate() {
        let (kind, hash) = match &step.decoder_ref {
            DecoderRef::CodeHash(hash) => ("code_hash", hash),
            DecoderRef::TypeId(hash) => ("type_id", hash),
        };
        let reference = format!("0x{}", hex::encode(hash));
        let decoder = json!({"type":kind,"hash":reference});
        // `dnaUnmapped` (R4, lane J): why this DNA's bytes are not mapped by
        // a step whose pattern is described — a minter writes DNA of any
        // length, and an exact-range (legacy) pattern needs every byte.
        let (binary, description, mapped, dna_unmapped) = match <[u8; 32]>::try_from(
            hash.as_slice(),
        ) {
            // A decoder hash the creator wrote at another width names no
            // binary: said on this step.
            Err(_) => (
                None,
                StepDescription::Unreadable {
                    reason: format!(
                        "the decoder hash is {} bytes, not 32: {kind} {reference}",
                        hash.len()
                    ),
                },
                Vec::new(),
                None,
            ),
            Ok(hash) => {
                let binary = match step.decoder_ref {
                    DecoderRef::CodeHash(_) => Some(hash.to_vec()),
                    DecoderRef::TypeId(_) => {
                        asset_protocol::current_type_id_binary(state, &hash)
                            .with_context(|| format!("DOB decoder type_id args={reference}"))?
                    }
                };
                match &binary {
                    None => (
                        None,
                        StepDescription::Pattern(PatternDescription::Unsupported {
                            reason: format!(
                                "decoder reference has no current executable cell: {kind} {reference}"
                            ),
                        }),
                        Vec::new(),
                        None,
                    ),
                    Some(binary) => {
                        let binary_hash: [u8; 32] = binary
                            .as_slice()
                            .try_into()
                            .context("DOB binary hash width")?;
                        // The pattern is the creator's: one the binary's
                        // reviewed dialect does not parse is said on this step.
                        let description =
                            match ckbadger_dob_decoder::pattern::describe_serialized_pattern(
                                &binary_hash,
                                &step.pattern_json,
                            ) {
                                Ok(description) => StepDescription::Pattern(description),
                                Err(e) => StepDescription::Unreadable {
                                    reason: format!("{e:#}"),
                                },
                            };
                        let (mapped, dna_unmapped) = match (&description, dna) {
                            (
                                StepDescription::Pattern(
                                    described @ PatternDescription::Supported { .. },
                                ),
                                Some(dna),
                            ) => match ckbadger_dob_decoder::pattern::map_dna(described, dna) {
                                Ok(mapped) => (mapped, None),
                                Err(e) => (Vec::new(), Some(format!("{e:#}"))),
                            },
                            _ => (Vec::new(), None),
                        };
                        (Some(binary.clone()), description, mapped, dna_unmapped)
                    }
                }
            }
        };
        let desc = description.to_json()?;
        let mut bytes = serde_json::to_value(mapped)?;
        for gene in bytes.as_array_mut().expect("mapped array") {
            for key in ["declaredByteOffset", "declaredByteLength"] {
                if let Some(n) = gene.get(key).and_then(Value::as_u64) {
                    gene[key] = Value::String(n.to_string())
                }
            }
        }
        steps.push(json!({"step":index,"decoderReference":decoder,"decoderBinaryHash":binary.map(|h|format!("0x{}",hex::encode(h))),"description":desc,"bytes":bytes,"dnaUnmapped":dna_unmapped}));
    }
    Ok(
        json!({"status":"dob","version":version.number(),"source":"currentCanonicalDecoder","steps":steps}),
    )
}

pub(crate) fn spore_content(
    network: ckbadger_indexer::parser::registry::Network,
    state: &AppState,
    id: &[u8],
) -> Result<ckbadger_indexer::parser::spore::ParsedSporeCell> {
    let versions = asset_history::canonical_versions(state, id, NftLifecycleStandard::Spore)?;
    let first = versions
        .first()
        .context("Spore has no canonical cell version")?;
    let tx = asset_protocol::raw_transaction(state, first)?;
    let index = first.response.output_index as usize;
    let parsed = ckbadger_indexer::parser::SporeParser::parse_spore_cell(
        network,
        &tx.outputs[index],
        &tx.outputs_data[index],
    )
    .context("invalid Spore molecule")?;
    ensure!(parsed.spore_id == id, "Spore payload ID differs from index");
    Ok(parsed)
}
/// What a DOB object's content states: its DNA, and the `id` the minter wrote beside it (the DOB
/// protocols define no number; polish lane D6, D6-1, board 12, ask 1, ruled (a): the content's `id`
/// is the object's number). The one reading of a content's `id` for every route that states it
/// (the object's genetics, its collection's gallery, search).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct DnaId {
    /// The DNA as `0x` hex, where the content yields one.
    pub dna: Option<String>,
    /// The `id` where it is a JSON integer of 64 bits (`u64` or `i64`), as an exact decimal string:
    /// the object's number.
    pub number: Option<String>,
    /// The `id` where it is a JSON string, as it stands (lane D6's fix round, READ-D6 D3): no
    /// number (it was sent in `number`, so `"2730"` and `2730` read alike and no reader could write
    /// a number without reading a string as one), stated in a field of its own so the page still
    /// says what the content says.
    pub id_text: Option<String>,
}

/// [`DnaId`] of a content: nothing but for a DOB content type (`dob/0`, `dob/1`); its `id` read
/// from the content parsed as JSON, an integer as `number`, a string as `id_text`, and every other
/// shape (a float, an integer past 64 bits, which `serde_json` reads as a float, `null`, a bool,
/// an array, an object, no `id`, a content that is no JSON object) neither.
pub(crate) fn item_dna_id(content_type: &str, content: &[u8]) -> DnaId {
    if !matches!(
        ckbadger_indexer::sync::dob_decode_worker::parse_dob_version_from_content_type(
            content_type
        ),
        Some(0 | 1)
    ) {
        return DnaId::default();
    }
    let dna = ckbadger_indexer::parser::media_source::parse_dna_hex_from_content(content)
        .map(|s| format!("0x{s}"));
    let id = serde_json::from_slice::<Value>(content)
        .ok()
        .and_then(|v| v.get("id").cloned());
    let (number, id_text) = match id {
        Some(Value::Number(n)) if n.is_u64() || n.is_i64() => (Some(n.to_string()), None),
        Some(Value::String(text)) => (None, Some(text)),
        _ => (None, None),
    };
    DnaId {
        dna,
        number,
        id_text,
    }
}
/// A Spore's number for a route that names the object away from its own page (search; lane D6's
/// fix round, READ-D6 D2): the object route's own reading of its content (`spore_content`, then
/// `item_dna_id`), asked only of a DOB, as the page asks it (its row's content type): one read of
/// the content's first cell version, none for another Spore. A row that is no Spore is refused.
pub(crate) fn spore_number(
    state: &AppState,
    id: &[u8],
    entry: &ObjectEntry,
) -> Result<Option<String>> {
    let ckbadger_store::ObjectExtra::Spore { content_type, .. } = &entry.extra else {
        anyhow::bail!(
            "spore=0x{}: its row holds {:?}, not a Spore",
            hex::encode(id),
            entry.extra
        );
    };
    if !matches!(
        ckbadger_indexer::sync::dob_decode_worker::parse_dob_version_from_content_type(
            content_type
        ),
        Some(0 | 1)
    ) {
        return Ok(None);
    }
    let parsed = spore_content(state.network(), state, id)?;
    Ok(item_dna_id(&parsed.content_type, &parsed.content).number)
}

async fn object(State(state): State<Arc<AppState>>, Path(raw): Path<String>) -> ApiResult<Value> {
    tokio::task::spawn_blocking(move || object_read(state, raw))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
}
fn object_read(state: Arc<AppState>, raw: String) -> ApiResult<Value> {
    let network = state.network();
    let id = parse_hash32(&raw, "spore ID")?;
    let entry = state
        .store
        .get_spore(&id)
        .map_err(|e| ApiError::internal(e.to_string()))?
        .filter(|entry| entry.standard == ObjectStandard::Spore)
        .ok_or_else(|| ApiError::not_found("Spore not found"))?;
    let result = (|| -> Result<Value> {
        let parsed = spore_content(network, &state, &id)?;
        if !matches!(
            ckbadger_indexer::sync::dob_decode_worker::parse_dob_version_from_content_type(
                &parsed.content_type
            ),
            Some(0 | 1)
        ) {
            return Ok(
                json!({"dnaHex":null,"number":null,"idText":null,"cachedVmTraits":{"status":"notDob","decodedAt":null,"traits":[],"source":"cachedVm","originalDecoderHashRecorded":false},"currentPattern":{"status":"notDob","steps":[]}}),
            );
        }
        let DnaId {
            dna,
            number,
            id_text,
        } = item_dna_id(&parsed.content_type, &parsed.content);
        let bytes = dna
            .as_ref()
            .map(|d| hex::decode(d.trim_start_matches("0x")))
            .transpose()?;
        let cluster = entry
            .collection_id
            .as_ref()
            .map(|id| state.store.get_spore(id))
            .transpose()?
            .flatten();
        Ok(
            json!({"dnaHex":dna,"number":number,"idText":id_text,"cachedVmTraits":cached_traits(&state,&id)?,"currentPattern":current_pattern(&state,cluster.as_ref(),bytes.as_deref())?}),
        )
    })();
    ok(result.map_err(|e| ApiError::internal(format!("spore=0x{}: {e:#}", hex::encode(id))))?)
}

async fn insights(State(state): State<Arc<AppState>>, Path(raw): Path<String>) -> ApiResult<Value> {
    tokio::task::spawn_blocking(move || insights_read(state, raw))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
}
fn insights_read(state: Arc<AppState>, raw: String) -> ApiResult<Value> {
    let id = super::spore::parse_cluster_id_param(&raw)?;
    ok(cluster_insights(&state, &id)?)
}

/// The one producer of a Spore cluster's insights, whether the cluster is
/// addressed through `/spore/clusters` or `/assets/objects`.
pub(crate) fn cluster_insights(state: &AppState, id: &[u8]) -> Result<Value, ApiRouteError> {
    let (cluster, _) = super::spore::read_cluster(state, id)?;
    let result = (|| -> Result<Value> {
        let items = cluster_items(state, id)?;
        let mut owners: BTreeMap<Vec<u8>, u64> = BTreeMap::new();
        let mut distribution: BTreeMap<String, BTreeMap<String, u64>> = BTreeMap::new();
        let (mut live, mut decoded, mut pending, mut failed, mut non_dob) = (0, 0, 0, 0, 0);
        for (item_id, item) in &items {
            if !item.is_live {
                continue;
            }
            live += 1;
            let owner = item
                .owner_lock_hash
                .as_ref()
                .context("live Spore owner missing")?;
            *owners.entry(owner.clone()).or_default() += 1;
            if !is_dob(item)? {
                non_dob += 1;
                continue;
            }
            match state.store.get_dob_decode_outcome(item_id)? {
                Some(DecodeOutcome::Decoded(entry)) => {
                    decoded += 1;
                    let values: std::collections::BTreeSet<_> = merged_traits(&entry)
                        .into_iter()
                        .map(|trait_value| (trait_value.name, trait_value.value))
                        .collect();
                    for (name, value) in values {
                        *distribution
                            .entry(name)
                            .or_default()
                            .entry(value)
                            .or_default() += 1
                    }
                }
                Some(DecodeOutcome::Failed(_)) => failed += 1,
                None => pending += 1,
            }
        }
        let holders = super::assets::collection_holder_distribution(owners.values().copied())?;
        let traits: Vec<_> = if pending == 0 && failed == 0 {
            distribution.into_iter().map(|(name,values)|json!({"name":name,"values":values.into_iter().map(|(value,count)|json!({"value":value,"count":count})).collect::<Vec<_>>()})).collect()
        } else {
            Vec::new()
        };
        let (weekly, complete_through, calendar_anchor) =
            super::assets::nft_collection_weekly_activity(&state.store, &state.mem_cache, id)?;
        Ok(
            json!({"holderDistribution":holders,"weeklyActivity":weekly,"calendarSource":"indexedChainTimeUtc8","completeThrough":complete_through,"calendarAnchor":calendar_anchor,"genetics":{"liveItems":live,"eligibleItems":live-non_dob,"nonDobItems":non_dob,"decodedItems":decoded,"pendingItems":pending,"failedItems":failed,"complete":pending==0&&failed==0,"traits":traits},"currentPattern":current_pattern(state,cluster.as_ref(),None)?}),
        )
    })();
    result.map_err(|e| ApiError::internal(format!("cluster=0x{}: {e:#}", hex::encode(id))))
}

#[derive(Deserialize)]
struct GalleryParams {
    #[serde(default = "default_limit")]
    limit: i64,
    cursor: Option<String>,
    traits: Option<String>,
}
async fn gallery(
    State(state): State<Arc<AppState>>,
    Path(raw): Path<String>,
    Query(params): Query<GalleryParams>,
) -> ApiResult<CursorPaginatedResponse<Value>> {
    tokio::task::spawn_blocking(move || gallery_read(state, raw, params))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
}
fn gallery_read(
    state: Arc<AppState>,
    raw: String,
    params: GalleryParams,
) -> ApiResult<CursorPaginatedResponse<Value>> {
    let network = state.network();
    let id = super::spore::parse_cluster_id_param(&raw)?;
    super::spore::read_cluster(&state, &id)?;
    let limit = params.limit.clamp(1, 100);
    let cursor = crate::utils::params::parse_optional_block_id_cursor(
        params.cursor.as_deref(),
        "gallery cursor",
    )?;
    let filters: BTreeMap<String, String> = params
        .traits
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(|e| ApiError::bad_request(format!("traits must be a JSON string map: {e}")))?
        .unwrap_or_default();
    let mut matches = Vec::new();
    for (item_id, entry) in
        cluster_items(&state, &id).map_err(|e| ApiError::internal(format!("{e:#}")))?
    {
        if !entry.is_live {
            continue;
        }
        let eligible = is_dob(&entry).map_err(|e| ApiError::internal(e.to_string()))?;
        if !eligible && !filters.is_empty() {
            continue;
        }
        let traits = if eligible {
            cached_traits(&state, &item_id).map_err(|e| ApiError::internal(e.to_string()))?
        } else {
            not_dob_traits()
        };
        if !filters.is_empty() && traits["status"] != "decoded" {
            return Err(ApiError::service_unavailable(
                "Trait filtering requires complete live-collection VM decode coverage",
            ));
        }
        let values = traits["traits"].as_array().expect("trait array");
        if filters.iter().all(|(name, value)| {
            values
                .iter()
                .any(|t| t["name"] == *name && t["value"] == *value)
        }) {
            matches.push((item_id, entry, traits));
        }
    }
    let total = matches.len() as i64;
    if let Some(c) = &cursor {
        if !matches
            .iter()
            .any(|(id, e, _)| e.created_at_block == c.0 && *id == c.1)
        {
            return Err(ApiError::bad_request(
                "gallery cursor not in filtered scope",
            ));
        }
    }
    let mut selected: Vec<_> = matches
        .into_iter()
        .filter(|(id, e, _)| {
            cursor.as_ref().is_none_or(|c| {
                e.created_at_block < c.0 || (e.created_at_block == c.0 && *id > c.1)
            })
        })
        .take(limit as usize + 1)
        .collect();
    let more = selected.len() > limit as usize;
    selected.truncate(limit as usize);
    let next = if more {
        selected
            .last()
            .map(|(id, e, _)| format!("{}:0x{}", e.created_at_block, hex::encode(id)))
    } else {
        None
    };
    // OB-C3: each row's minting time is its minting block's indexed chain
    // time — the clock the collection's calendar files it under. One header
    // read per page.
    let mut mint_blocks: Vec<i64> = selected
        .iter()
        .map(|(_, e, _)| e.created_at_block)
        .collect();
    mint_blocks.sort_unstable();
    mint_blocks.dedup();
    let headers = state
        .store
        .get_block_headers_batch(&mint_blocks)
        .map_err(|e| ApiError::internal(format!("gallery minting headers: {e:#}")))?;
    let mut names = crate::utils::ScriptNamer::new(&state.store);
    let mut data = Vec::new();
    for (item_id, entry, traits) in selected {
        let mint_header = headers.get(&entry.created_at_block).ok_or_else(|| {
            ApiError::internal(format!(
                "gallery item 0x{} minting block {} has no header",
                hex::encode(&item_id),
                entry.created_at_block
            ))
        })?;
        let parsed = spore_content(network, &state, &item_id)
            .map_err(|e| ApiError::internal(format!("{e:#}")))?;
        // the gallery's rows name an object by its number (else its short id): a text id is the
        // object page's to state
        let DnaId { dna, number, .. } = item_dna_id(&parsed.content_type, &parsed.content);
        let versions =
            asset_history::checked_versions(&state, &item_id, NftLifecycleStandard::Spore)?;
        // The cell the row describes: a Spore's live cell, or, for a Spore
        // the read has not read since a transaction made its cell one it
        // refuses (live as last read: `utils::unread::reads_live`), the last
        // cell it read, which that transaction spent (the Spore detail's
        // rule, `utils::unread::last_cell_agrees`). Never a live cell it
        // does not have, and the Spore stays in the gallery, its row marked.
        let current = if crate::utils::unread::reads_live(entry.is_live, entry.unread.as_ref()) {
            versions
                .iter()
                .find(|v| v.response.is_live)
                .ok_or_else(|| ApiError::internal("live gallery item has no live cell"))?
        } else {
            let mark = crate::utils::unread::detail_mark(&state.store, entry.unread.as_ref())
                .map_err(|e| {
                    ApiError::internal(format!("gallery item 0x{}: {e:#}", hex::encode(&item_id)))
                })?;
            let last = versions.last().ok_or_else(|| {
                ApiError::internal(format!(
                    "gallery item 0x{} has no canonical cell",
                    hex::encode(&item_id)
                ))
            })?;
            if !crate::utils::unread::last_cell_agrees(
                entry.is_live,
                mark.as_ref(),
                last.response.is_live,
                last.response.consumed_by_tx.as_deref(),
            ) {
                return Err(ApiError::internal(format!(
                    "gallery item 0x{} is frozen but its last canonical cell {}:{} was not spent \
                     by the transaction its unread mark names",
                    hex::encode(&item_id),
                    last.response.tx_hash,
                    last.response.output_index
                )));
            }
            last
        };
        let mut item = serde_json::to_value(super::spore::spore_to_response(&item_id, &entry)?)
            .map_err(|e| ApiError::internal(e.to_string()))?;
        let object = item.as_object_mut().expect("Spore response object");
        object.insert("dnaHex".into(), json!(dna));
        object.insert("number".into(), json!(number));
        object.insert("traits".into(), traits["traits"].clone());
        object.insert("decodeStatus".into(), traits["status"].clone());
        object.insert("ownerAddress".into(), json!(current.response.owner_address));
        // OB-C3: the lock of the cell the row describes (above), named by the
        // scripts registry only, by its pair (code hash, hash type).
        object.insert(
            "lockCodeHash".into(),
            json!(format!("0x{}", hex::encode(current.cell.lock_code_hash))),
        );
        object.insert(
            "lockHashType".into(),
            json!(super::assets::lock_hash_type_label(
                &current.cell.lock_code_hash,
                current.cell.lock_hash_type
            )?),
        );
        let lock_name = super::assets::lock_kind(
            &mut names,
            &current.cell.lock_code_hash,
            current.cell.lock_hash_type,
        )?;
        object.insert(
            "lockKindBy".into(),
            json!(lock_name.as_ref().and_then(|name| name.by())),
        );
        object.insert("lockKind".into(), json!(lock_name.map(|name| name.name)));
        object.insert(
            "chainTime".into(),
            json!(mint_header.chain_time_ms.to_string()),
        );
        // The minting block's own header time (ms, the item rows' `createdBlockTimestamp`), what the
        // row's "date · #block" says, so a reader who follows the block link reads the same date;
        // `chainTime` stays for the calendar that files it (polish lane L's fix round, READ-L L11).
        object.insert(
            "createdBlockTimestamp".into(),
            json!(mint_header.timestamp.to_string()),
        );
        object.insert("txHash".into(), json!(current.response.tx_hash));
        object.insert("outputIndex".into(), json!(current.response.output_index));
        data.push(item);
    }
    ok(CursorPaginatedResponse::new(data, total, limit, next))
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/spore/objects/{spore_id}/genetics", get(object))
        .route("/spore/clusters/{cluster_id}/insights", get(insights))
        .route("/spore/clusters/{cluster_id}/gallery", get(gallery))
}

#[cfg(test)]
mod tests {
    #[test]
    fn vm_trait_groups_preserve_same_step_values_and_latest_step_overrides_group() {
        use ckbadger_store::{DobDecodedEntry, DobDecodedStep, DobDecodedTrait};
        let step = |index, values: Vec<(&str, &str)>| DobDecodedStep {
            step: index,
            media_type: "application/json".into(),
            size: 0,
            hash: String::new(),
            traits: values
                .into_iter()
                .map(|(name, value)| DobDecodedTrait {
                    name: name.into(),
                    value: value.into(),
                })
                .collect(),
        };
        let entry = DobDecodedEntry {
            steps: vec![
                step(0, vec![("Face", "Old"), ("Face", "Old2"), ("Color", "Red")]),
                step(
                    1,
                    vec![("Face", "Smile"), ("Face", "Wide"), ("Face", "Smile")],
                ),
            ],
            media_sources: vec![],
            decoded_at: 1,
        };
        let got: Vec<_> = super::merged_traits(&entry)
            .into_iter()
            .map(|t| (t.name, t.value))
            .collect();
        assert_eq!(
            got,
            [
                ("Color", "Red"),
                ("Face", "Smile"),
                ("Face", "Wide"),
                ("Face", "Smile")
            ]
            .map(|(n, v)| (n.into(), v.into()))
        );
    }
    #[test]
    fn dna_number_extraction_requires_dob_content_type() {
        assert_eq!(
            super::item_dna_id("image/svg+xml", b"00aabb"),
            super::DnaId::default()
        );
        assert_eq!(
            super::item_dna_id("dob/0", br#"{"id":18446744073709551615,"dna":"00aabb"}"#),
            super::DnaId {
                dna: Some("0x00aabb".into()),
                number: Some("18446744073709551615".into()),
                id_text: None,
            }
        );
    }

    /// Polish lane D6, D6-1 (board 12, ask 1, ruled (a)): an object's number is the `id` its
    /// content states beside its DNA, where that `id` is a JSON integer, written exactly; any other
    /// `id` is no number. A string was sent as it stood, in the same field and form as an integer
    /// (`"2730"` for both `2730` and `"2730"`), so no reader could write a number without reading a
    /// string as one; a float or an integer past 64 bits (which `serde_json` reads as a float) was
    /// already none. Lane D6's fix round (READ-D6 D3): a string `id` is stated in a field of its
    /// own (`id_text`), as it stands; every other shape is neither.
    #[test]
    fn dna_number_is_the_content_id_only_where_it_is_a_json_integer() {
        let id = |content: &str| super::item_dna_id("dob/1", content.as_bytes());
        let number = |n: &str| super::DnaId {
            dna: Some("0xaa".into()),
            number: Some(n.into()),
            id_text: None,
        };
        assert_eq!(id(r#"{"id":2730,"dna":"aa"}"#), number("2730"));
        assert_eq!(id(r#"{"id":0,"dna":"aa"}"#), number("0"));
        assert_eq!(id(r#"{"id":-5,"dna":"aa"}"#), number("-5"));
        assert_eq!(
            id(r#"{"id":-9223372036854775808,"dna":"aa"}"#),
            number("-9223372036854775808")
        );
        // a JSON string: no number, its text as it stands (an empty one too: the content states it)
        for (content, text) in [
            (r#"{"id":"2730","dna":"aa"}"#, "2730"),
            (r#"{"id":"0012","dna":"aa"}"#, "0012"),
            (r#"{"id":"A1","dna":"aa"}"#, "A1"),
            (r#"{"id":"","dna":"aa"}"#, ""),
            (r#"{"id":" 7 \u201c","dna":"aa"}"#, " 7 \u{201c}"),
        ] {
            assert_eq!(
                id(content),
                super::DnaId {
                    dna: Some("0xaa".into()),
                    number: None,
                    id_text: Some(text.into()),
                },
                "{content}"
            );
        }
        // every other shape is neither
        for neither in [
            r#"{"id":2.5,"dna":"aa"}"#,
            r#"{"id":2730.0,"dna":"aa"}"#,
            r#"{"id":1e3,"dna":"aa"}"#,
            r#"{"id":18446744073709551616,"dna":"aa"}"#,
            r#"{"id":-9223372036854775809,"dna":"aa"}"#,
            r#"{"id":null,"dna":"aa"}"#,
            r#"{"id":true,"dna":"aa"}"#,
            r#"{"id":[1],"dna":"aa"}"#,
            r#"{"id":{"n":1},"dna":"aa"}"#,
            r#"{"dna":"aa"}"#,
            r#"["aa"]"#,
            r#""aa""#,
            "aa",
        ] {
            let got = id(neither);
            assert_eq!((got.number, got.id_text), (None, None), "{neither}");
        }
        // raw-binary DNA (a 0 byte first) is no JSON: no id of either shape
        assert_eq!(
            super::item_dna_id("dob/0", &[0x00, 0xaa]),
            super::DnaId {
                dna: Some("0xaa".into()),
                number: None,
                id_text: None,
            }
        );
    }
}
