//! Exact protocol descriptions from original cell bytes; no derived writes.
use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MnftPermissions {
    pub allow_claim: bool,
    pub allow_lock: bool,
    pub allow_extension: bool,
    pub allow_characteristic_update: bool,
    pub allow_transfer_before_claim: bool,
    pub allow_transfer_after_claim: bool,
    pub allow_destroy_before_claim: bool,
    pub allow_destroy_after_claim: bool,
}
// Official mNFT contract: configure bits are prohibitions (zero permits).
pub(crate) fn mnft_permissions(configure: u8) -> MnftPermissions {
    MnftPermissions {
        allow_claim: configure & 1 == 0,
        allow_lock: configure & 2 == 0,
        allow_extension: configure & 4 == 0,
        allow_characteristic_update: configure & 8 == 0,
        allow_transfer_before_claim: configure & 16 == 0,
        allow_transfer_after_claim: configure & 32 == 0,
        allow_destroy_before_claim: configure & 64 == 0,
        allow_destroy_after_claim: configure & 128 == 0,
    }
}

fn u32le(bytes: &[u8]) -> Result<u32> {
    Ok(u32::from_le_bytes(bytes.try_into().map_err(|_| {
        anyhow::anyhow!("expected 4-byte integer, got {}", bytes.len())
    })?))
}
fn u64le(bytes: &[u8]) -> Result<u64> {
    Ok(u64::from_le_bytes(bytes.try_into().map_err(|_| {
        anyhow::anyhow!("expected 8-byte integer, got {}", bytes.len())
    })?))
}
fn molecule_bytes(bytes: &[u8]) -> Result<&[u8]> {
    anyhow::ensure!(bytes.len() >= 4, "Molecule Bytes header truncated");
    anyhow::ensure!(
        u32le(&bytes[..4])? as usize == bytes.len() - 4,
        "Molecule Bytes length mismatch"
    );
    Ok(&bytes[4..])
}
fn molecule_fields(bytes: &[u8]) -> Result<Vec<&[u8]>> {
    anyhow::ensure!(bytes.len() >= 4, "Molecule table/vector truncated");
    anyhow::ensure!(
        u32le(&bytes[..4])? as usize == bytes.len(),
        "Molecule total length mismatch"
    );
    if bytes.len() == 4 {
        return Ok(Vec::new());
    }
    anyhow::ensure!(bytes.len() >= 8, "Molecule first offset missing");
    let first = u32le(&bytes[4..8])? as usize;
    anyhow::ensure!(
        first >= 8 && first.is_multiple_of(4) && first <= bytes.len(),
        "Molecule invalid first offset {first}"
    );
    let mut offsets = Vec::new();
    for chunk in bytes[4..first].as_chunks::<4>().0 {
        offsets.push(u32le(chunk)? as usize)
    }
    offsets.push(bytes.len());
    let mut fields = Vec::new();
    for pair in offsets.windows(2) {
        anyhow::ensure!(
            pair[0] >= first && pair[0] <= pair[1] && pair[1] <= bytes.len(),
            "Molecule noncanonical offsets"
        );
        fields.push(&bytes[pair[0]..pair[1]])
    }
    Ok(fields)
}
fn json_cbor(value: ciborium::Value) -> Result<Value> {
    use ciborium::Value as C;
    Ok(match value {
        C::Null => Value::Null,
        C::Bool(v) => Value::Bool(v),
        C::Text(v) => Value::String(v),
        C::Integer(v) => {
            let value: i128 = v.into();
            if (-9_007_199_254_740_991..=9_007_199_254_740_991).contains(&value) {
                Value::from(i64::try_from(value)?)
            } else {
                serde_json::json!({"$integer": value.to_string()})
            }
        }
        C::Bytes(v) => serde_json::json!({"$bytes":format!("0x{}",hex::encode(v))}),
        C::Array(items) => Value::Array(items.into_iter().map(json_cbor).collect::<Result<_>>()?),
        C::Map(items) => {
            let mut seen = std::collections::HashSet::new();
            let plain = items
                .iter()
                .all(|(key, _)| matches!(key,C::Text(text) if seen.insert(text)));
            if plain {
                let mut map = serde_json::Map::new();
                for (key, value) in items {
                    let C::Text(key) = key else {
                        unreachable!("validated text map")
                    };
                    map.insert(key, json_cbor(value)?);
                }
                Value::Object(map)
            } else {
                let pairs = items
                    .into_iter()
                    .map(|(key, value)| Ok(vec![json_cbor(key)?, json_cbor(value)?]))
                    .collect::<Result<Vec<_>>>()?;
                serde_json::json!({"$map":pairs})
            }
        }
        C::Tag(tag, value) => {
            serde_json::json!({"$tag":tag.to_string(),"value":json_cbor(*value)?})
        }
        C::Float(v) => {
            if let Some(number) = serde_json::Number::from_f64(v) {
                Value::Number(number)
            } else {
                serde_json::json!({"$float":if v.is_nan(){"NaN"}else if v.is_sign_negative(){"-Infinity"}else{"Infinity"}})
            }
        }
        _ => anyhow::bail!("unsupported CBOR value"),
    })
}
/// The DID of a did:ckb identity: `did:ckb:` + the lowercase unpadded base32
/// of the first 20 bytes of its id — the one encoder of every DID the API shows.
pub(crate) fn did_ckb_string(id: &[u8]) -> Result<String> {
    let head = id
        .get(..20)
        .ok_or_else(|| anyhow::anyhow!("DID type args shorter than 20 bytes"))?;
    Ok(format!(
        "did:ckb:{}",
        data_encoding::BASE32_NOPAD
            .encode(head)
            .to_ascii_lowercase()
    ))
}

/// A did:ckb cell's data decoded: its CBOR document (and the document as
/// lossless JSON), where the document's bytes are, the bytes of the
/// `document` field after it, and its local id.
struct DidCell<'a> {
    document: ciborium::Value,
    json: Value,
    /// The document's CBOR: the first CBOR value of the `document` field.
    raw: &'a [u8],
    /// Where `raw` starts in the cell data.
    raw_start: usize,
    /// The bytes of the `document` field after its first CBOR value. The
    /// contract validates one value and ignores what follows, so they are no
    /// part of the document.
    trailing: &'a [u8],
    local_id: Option<String>,
}

/// Why a did:ckb cell's data cannot be read as a did:ckb document — the
/// decoder's reason. Only the cell's bytes cause it: a value to state, never
/// an error.
#[derive(Debug, PartialEq)]
struct DidUnreadable(String);

/// The one decoder of a did:ckb cell's data, read as the type script reads it
/// (`DidCkbData` union 0, `DidCkbDataV1 { document: Bytes, local_id:
/// StringOpt }`): the document is the first CBOR value of `document`, and the
/// table needs those two fields and may carry more. Shared by `/protocol`,
/// the PDS grouping and the feed's `versionDiff.handleChanged`. Whatever it
/// cannot read is [`DidUnreadable`], with the reason.
fn did_cell(data: &[u8]) -> std::result::Result<DidCell<'_>, DidUnreadable> {
    let unreadable = |reason: String| DidUnreadable(reason);
    if data.len() < 4 {
        return Err(unreadable(format!(
            "cell data is {} bytes, shorter than the 4-byte DidCkbData union id",
            data.len()
        )));
    }
    let tag = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    if tag != 0 {
        return Err(unreadable(format!(
            "DidCkbData union id {tag} is not DidCkbDataV1 (0)"
        )));
    }
    let fields =
        molecule_fields(&data[4..]).map_err(|e| unreadable(format!("DidCkbDataV1 table: {e}")))?;
    if fields.len() < 2 {
        return Err(unreadable(format!(
            "DidCkbDataV1 table has {} field(s); document and local_id are fields 0 and 1",
            fields.len()
        )));
    }
    let field_bytes =
        molecule_bytes(fields[0]).map_err(|e| unreadable(format!("document Bytes: {e}")))?;
    let mut cursor = std::io::Cursor::new(field_bytes);
    let document: ciborium::Value = ciborium::from_reader(&mut cursor)
        .map_err(|e| unreadable(format!("document CBOR: {e}")))?;
    let consumed = usize::try_from(cursor.position())
        .map_err(|_| unreadable("document CBOR position exceeds usize".into()))?;
    let (raw, trailing) = field_bytes.split_at(consumed);
    let json = json_cbor(document.clone())
        .map_err(|e| unreadable(format!("document CBOR as JSON: {e}")))?;
    let local_id = if fields[1].is_empty() {
        None
    } else {
        let bytes =
            molecule_bytes(fields[1]).map_err(|e| unreadable(format!("local_id String: {e}")))?;
        Some(
            std::str::from_utf8(bytes)
                .map_err(|e| unreadable(format!("local_id is not UTF-8: {e}")))?
                .to_string(),
        )
    };
    Ok(DidCell {
        document,
        json,
        raw,
        raw_start: raw.as_ptr() as usize - data.as_ptr() as usize,
        trailing,
        local_id,
    })
}

/// A did:ckb document's handle: the value of its `alsoKnownAs` entry
/// (`Some(None)` when it has none). `None` when the handle cannot be located
/// — the document is unreadable ([`did_cell`]), not a CBOR map, or names
/// `alsoKnownAs` twice.
fn did_handle(data: &[u8]) -> Option<Option<ciborium::Value>> {
    let ciborium::Value::Map(entries) = did_cell(data).ok()?.document else {
        return None;
    };
    let mut handles = entries.into_iter().filter_map(|(key, value)| {
        matches!(&key, ciborium::Value::Text(text) if text == "alsoKnownAs").then_some(value)
    });
    let handle = handles.next();
    if handles.next().is_some() {
        return None;
    }
    Some(handle)
}

/// The personal data servers a did:ckb document names (`services.*` and
/// `service[]` entries of type `AtprotoPersonalDataServer`), sorted, once each.
fn did_pds_endpoints(document: &Value) -> Vec<String> {
    let mut pds = Vec::new();
    if let Some(services) = document.get("services").and_then(Value::as_object) {
        for service in services.values() {
            if service.get("type").and_then(Value::as_str) == Some("AtprotoPersonalDataServer") {
                if let Some(endpoint) = service.get("endpoint").and_then(Value::as_str) {
                    pds.push(endpoint.to_string())
                }
            }
        }
    }
    if let Some(services) = document.get("service").and_then(Value::as_array) {
        for service in services {
            if service.get("type").and_then(Value::as_str) == Some("AtprotoPersonalDataServer") {
                if let Some(endpoint) = service.get("serviceEndpoint").and_then(Value::as_str) {
                    pds.push(endpoint.to_string())
                }
            }
        }
    }
    pds.sort();
    pds.dedup();
    pds
}

/// `/protocol`'s decoded did:ckb version. The DID and item id come from the
/// item id (the type args); everything else from the cell's data as
/// [`did_cell`] reads it. An unreadable document says why
/// (`documentUnreadable`) and nothing it did not read.
fn did_document(
    cell: &std::result::Result<DidCell<'_>, DidUnreadable>,
    id: &[u8],
) -> Result<Value> {
    let did = did_ckb_string(id)?;
    let item_id = format!("0x{}", hex::encode(id));
    Ok(match cell {
        Ok(cell) => serde_json::json!({
            "did": did,
            "itemId": item_id,
            "documentUnreadable": null,
            "documentVersion": 1,
            "documentEncoding": "cborLosslessJson",
            "documentCborHex": format!("0x{}", hex::encode(cell.raw)),
            "documentTrailingBytes": cell.trailing.len(),
            "document": cell.json,
            "localId": cell.local_id,
            "pdsEndpoints": did_pds_endpoints(&cell.json),
        }),
        Err(DidUnreadable(reason)) => serde_json::json!({
            "did": did,
            "itemId": item_id,
            "documentUnreadable": reason,
        }),
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProtocolField {
    name: String,
    start: usize,
    end: usize,
    value_hex: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProtocolVersion {
    cell: super::asset_history::CellVersion,
    data_hex: String,
    fields: Vec<ProtocolField>,
    decoded: Value,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProtocolResponse {
    kind: String,
    item_id: String,
    versions: Vec<ProtocolVersion>,
    /// `.cell` only: the name's record edits, from the versions above.
    #[serde(skip_serializing_if = "Option::is_none")]
    record_edits: Option<DotCellRecordEdits>,
}

/// A `.cell` name's record edits (ID-DC4): every transaction the indexer
/// classified `edit_records` for the name, and who made the newest.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DotCellRecordEdits {
    count: usize,
    last: Option<DotCellLastRecordEdit>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DotCellLastRecordEdit {
    /// The manager named by the version the edit consumed — the authority
    /// over the name's records when it was edited.
    editor: super::identities::PartyRef,
    /// How many of the newest record edits in a row this editor made.
    editor_run: usize,
    tx_hash: String,
    block_number: i64,
    timestamp: String,
}

/// What [`dotcell_record_edits`] reads from one decoded `.cell` version.
struct DotCellVersionFacts {
    tx_hash: String,
    consumed_by_tx: Option<String>,
    manager_hash20: [u8; 20],
    block_number: i64,
    timestamp: String,
}

/// The record edits of `.cell` name `id` over its decoded versions (chain
/// order). A record edit is a transition: a version whose creating
/// transaction consumed exactly one earlier version of the name and whose own
/// actions for the name (the classification its item feed rows carry)
/// include `edit_records`. Its editor is the manager of the version it
/// consumed. A version that consumed none (a registration) is no edit and
/// needs no classification read; the transitions' classifications are read
/// together, with one batched read.
fn dotcell_record_edits(
    state: &crate::AppState,
    id: &[u8],
    versions: &[DotCellVersionFacts],
) -> std::result::Result<DotCellRecordEdits, crate::response::ApiRouteError> {
    use crate::response::ApiError;
    let mut transitions: Vec<(&DotCellVersionFacts, [u8; 20], Vec<u8>)> = Vec::new();
    for version in versions {
        let consumed: Vec<&DotCellVersionFacts> = versions
            .iter()
            .filter(|previous| previous.consumed_by_tx.as_deref() == Some(version.tx_hash.as_str()))
            .collect();
        let previous = match consumed.as_slice() {
            [] => continue,
            [previous] => previous,
            many => {
                return Err(ApiError::internal(format!(
                    ".cell 0x{} transaction {} consumed {} versions of the name",
                    hex::encode(id),
                    version.tx_hash,
                    many.len()
                )))
            }
        };
        let tx_hash = hex::decode(version.tx_hash.trim_start_matches("0x")).map_err(|e| {
            ApiError::internal(format!(".cell version hash {}: {e}", version.tx_hash))
        })?;
        transitions.push((version, previous.manager_hash20, tx_hash));
    }
    let hashes: Vec<Vec<u8>> = transitions
        .iter()
        .map(|(_, _, hash)| hash.clone())
        .collect();
    let own = super::assets::dotcell_own_actions(state, id, &hashes)?;
    let mut edits: Vec<(&DotCellVersionFacts, [u8; 20])> = Vec::new();
    for (version, editor, tx_hash) in transitions {
        let actions = own.get(&tx_hash).ok_or_else(|| {
            ApiError::internal(format!(
                ".cell 0x{} transition {} has no classification",
                hex::encode(id),
                version.tx_hash
            ))
        })?;
        if actions.iter().any(|action| action == "edit_records") {
            edits.push((version, editor));
        }
    }
    let last = match edits.last() {
        None => None,
        Some((version, editor)) => {
            let resolver =
                super::identities::DotCellPartyResolver::new(&state.store, &state.ckb_network);
            Some(DotCellLastRecordEdit {
                editor: resolver.resolve(editor)?,
                editor_run: edits
                    .iter()
                    .rev()
                    .take_while(|(_, made_by)| made_by == editor)
                    .count(),
                tx_hash: version.tx_hash.clone(),
                block_number: version.block_number,
                timestamp: version.timestamp.clone(),
            })
        }
    };
    Ok(DotCellRecordEdits {
        count: edits.len(),
        last,
    })
}

/// A table field's name: the schema's for the fields it names,
/// `appendedField{k}` for a field a compatible table appends (read by no
/// contract version).
fn protocol_field_name(schema: &[&str], index: usize) -> String {
    schema
        .get(index)
        .map(|name| name.to_string())
        .unwrap_or_else(|| format!("appendedField{index}"))
}

fn field(data: &[u8], name: &str, start: usize, end: usize) -> Result<ProtocolField> {
    let raw = data.get(start..end).ok_or_else(|| {
        anyhow::anyhow!(
            "protocol field {name} [{start},{end}) exceeds {} bytes",
            data.len()
        )
    })?;
    Ok(ProtocolField {
        name: name.to_string(),
        start,
        end,
        value_hex: format!("0x{}", hex::encode(raw)),
    })
}

/// Only the node's immutable creation transaction supplies bytes. There is no
/// network fallback and no substitution from a different cell version.
pub(crate) fn raw_transaction(
    state: &crate::AppState,
    version: &super::asset_history::CanonicalCellVersion,
) -> Result<ckbadger_indexer::rpc::TransactionView> {
    use ckb_types::prelude::*;
    let context = format!(
        "{}:{}",
        version.response.tx_hash, version.response.output_index
    );
    let reader = state.ckb_store.as_ref().ok_or_else(|| {
        anyhow::anyhow!("protocol data requires local CKB RocksDB reader: {context}")
    })?;
    let hash: [u8; 32] = version.tx_hash.as_slice().try_into()?;
    let (tx, block) = reader
        .get_transaction_with_block_number(&hash)?
        .ok_or_else(|| anyhow::anyhow!("protocol transaction missing in CKB store: {context}"))?;
    anyhow::ensure!(
        block as i128 == version.response.block_number as i128,
        "protocol transaction block mismatch: {context}"
    );
    anyhow::ensure!(
        tx.hash().as_slice() == hash,
        "protocol transaction hash mismatch: {context}"
    );
    let index = version.response.output_index as usize;
    let output = tx
        .outputs()
        .get(index)
        .ok_or_else(|| anyhow::anyhow!("protocol output missing: {context}"))?;
    let data = tx
        .outputs_data()
        .get(index)
        .ok_or_else(|| anyhow::anyhow!("protocol data missing: {context}"))?
        .raw_data();
    let cap: u64 = output.capacity().unpack();
    anyhow::ensure!(
        i128::from(cap) == i128::from(version.cell.capacity),
        "protocol capacity mismatch: {context}"
    );
    anyhow::ensure!(
        output.lock().calc_script_hash().as_slice() == version.cell.lock_script_hash(),
        "protocol lock mismatch: {context}"
    );
    let type_hash = output
        .type_()
        .to_opt()
        .map(|s| s.calc_script_hash().as_slice().to_vec());
    anyhow::ensure!(
        type_hash.as_deref()
            == version
                .cell
                .type_script_hash()
                .as_ref()
                .map(|hash| hash.as_slice()),
        "protocol type mismatch: {context}"
    );
    anyhow::ensure!(
        data.len() == version.cell.data_size as usize,
        "protocol data size mismatch: {context}"
    );
    let expected = version
        .cell
        .data_hash
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("canonical data hash missing: {context}"))?;
    verify_indexed_data_hash(&data, expected, &context)?;
    Ok(super::transactions::indexer_tx_view(
        &ckb_store_reader::convert_transaction_view(&tx),
    ))
}

/// Compare original node bytes with the indexer's persisted CellData hash.
/// CKB's `CellOutput::calc_data_hash` substitutes a zero sentinel for empty
/// data, but the indexer stores the Blake2b digest for every byte sequence.
fn verify_indexed_data_hash(data: &[u8], indexed: &[u8], context: &str) -> Result<()> {
    let digest = ckbadger_indexer::parser::script::ScriptParser::compute_data_hash(data);
    anyhow::ensure!(
        digest.as_slice() == indexed,
        "protocol data hash mismatch: {context}"
    );
    Ok(())
}

#[cfg(test)]
mod data_hash_tests {
    use super::verify_indexed_data_hash;

    #[test]
    fn empty_data_requires_the_indexer_digest_not_the_protocol_zero_sentinel() {
        let digest = ckbadger_indexer::parser::script::ScriptParser::compute_data_hash(&[]);
        assert_ne!(digest, [0; 32]);
        verify_indexed_data_hash(&[], &digest, "empty cell").unwrap();
        let error = verify_indexed_data_hash(&[], &[0; 32], "empty cell").unwrap_err();
        assert!(error
            .to_string()
            .contains("protocol data hash mismatch: empty cell"));
    }
}

/// DOB metadata names native TYPE_ID args, not a script usage reference. A
/// decoder-only deployment need not occur in the usage-to-version projection.
/// Read its unique current Cell directly and verify original local node bytes.
pub(crate) fn current_type_id_binary(
    state: &crate::AppState,
    args: &[u8; 32],
) -> Result<Option<Vec<u8>>> {
    let reference = crate::utils::address::compute_script_hash(
        &ckbadger_store::keys::TYPE_ID_CODE_HASH,
        1,
        args,
    );
    let Some(version) = super::asset_history::canonical_live_type_version(state, &reference)?
    else {
        return Ok(None);
    };
    anyhow::ensure!(
        version
            .cell
            .type_code_hash
            .zip(version.cell.type_hash_type)
            .is_some_and(|(code_hash, hash_type)| {
                ckbadger_store::keys::is_type_id_script(&code_hash, hash_type)
            })
            && version.cell.type_args.as_deref() == Some(args.as_slice()),
        "native Type ID script differs from requested decoder: args=0x{} outpoint={}:{}",
        hex::encode(args),
        version.response.tx_hash,
        version.response.output_index
    );
    let tx = raw_transaction(state, &version)?;
    let data = &tx.outputs_data[version.response.output_index as usize];
    let bytes = hex::decode(data.strip_prefix("0x").unwrap_or(data))?;
    // Same executable recognition as the owning script detector. Retirement
    // may leave a live TYPE_ID cell with non-executable data.
    if !ckbadger_store::keys::is_code_cell(&bytes) {
        return Ok(None);
    }
    Ok(Some(
        version
            .cell
            .data_hash
            .context("validated decoder data hash missing")?
            .to_vec(),
    ))
}

fn dotbit_algorithm_width(algorithm: u8) -> Result<usize> {
    match algorithm {
        1 => Ok(28),
        6 => Ok(32),
        8 => Ok(21),
        2 | 3 | 4 | 5 | 7 => Ok(20),
        _ => anyhow::bail!("unsupported .bit lock algorithm {algorithm}"),
    }
}
/// The owner and manager a `.bit` AccountCell's das-lock args name
/// (algorithm byte + key, twice). The args are chain bytes the indexer does
/// not check, so a failure is a value its callers state (R3, lane J).
fn dotbit_lock(args: &[u8]) -> Result<(Value, Value)> {
    let algorithm = *args
        .first()
        .ok_or_else(|| anyhow::anyhow!(".bit lock args empty"))?;
    let length = dotbit_algorithm_width(algorithm)?;
    let owner = args
        .get(1..1 + length)
        .ok_or_else(|| anyhow::anyhow!("truncated .bit owner args for algorithm {algorithm}"))?;
    let manager_type = *args
        .get(1 + length)
        .ok_or_else(|| anyhow::anyhow!("missing .bit manager algorithm"))?;
    let manager_length = dotbit_algorithm_width(manager_type)?;
    let manager = &args[2 + length..];
    anyhow::ensure!(
        manager.len() == manager_length,
        ".bit manager algorithm {manager_type} expects {manager_length} bytes, got {}",
        manager.len()
    );
    Ok((
        serde_json::json!({"algorithm":algorithm,"argsHex":format!("0x{}",hex::encode(owner))}),
        serde_json::json!({"algorithm":manager_type,"argsHex":format!("0x{}",hex::encode(manager))}),
    ))
}

/// What changed between an item's consumed version and the version the same
/// transaction created (ID-C1), from the two versions alone:
/// - `ownerChanged`: the owner each standard defines — the `.bit` das-lock
///   owner part (algorithm + owner args; a manager change is not an owner
///   change; `null` when either version's lock args name no owner
///   [`dotbit_lock`] reads), the cell's lock for Spore / m-NFT / did:ckb /
///   `.bit Cell`, and `null` for `.cell`, whose owner is a prefix inside the
///   name's data (its moves are its `protocolActions`).
/// - `dataChanged`: the cell data hash differs.
/// - `handleChanged` (did:ckb only): the documents' `alsoKnownAs` differ —
///   `false` without a node read when the data is unchanged, else both
///   documents decoded by [`did_cell`]; `null` when either document's handle
///   cannot be located (the document is unreadable, not a CBOR map, or names
///   `alsoKnownAs` twice).
pub(crate) fn version_diff(
    state: &crate::AppState,
    standard: super::assets::NftLifecycleStandard,
    old_version: &super::asset_history::CanonicalCellVersion,
    new_version: &super::asset_history::CanonicalCellVersion,
) -> Result<Value> {
    use super::assets::NftLifecycleStandard as S;
    let (old, new) = (&old_version.response, &new_version.response);
    let data_changed = old.data_hash != new.data_hash;
    let owner_changed = match standard {
        S::DotBit => {
            // `None`: the lock args name no das-lock owner [`dotbit_lock`]
            // reads (chain bytes), so whether the owner changed is not said.
            let owner = |version: &super::asset_history::CellVersion| -> Result<Option<Value>> {
                let args = hex::decode(
                    version
                        .lock
                        .args
                        .strip_prefix("0x")
                        .ok_or_else(|| anyhow::anyhow!(".bit lock args lack 0x"))?,
                )
                .with_context(|| {
                    format!(".bit cell {}:{}", version.tx_hash, version.output_index)
                })?;
                Ok(dotbit_lock(&args).ok().map(|(owner, _)| owner))
            };
            match (owner(old)?, owner(new)?) {
                (Some(before), Some(after)) => Value::Bool(before != after),
                _ => Value::Null,
            }
        }
        S::DotCell => Value::Null,
        _ => Value::Bool(old.owner_lock_hash != new.owner_lock_hash),
    };
    let mut diff = serde_json::json!({
        "ownerChanged": owner_changed,
        "dataChanged": data_changed,
    });
    if matches!(standard, S::DidCkb) {
        // Identical data bytes hold the identical document; otherwise both
        // documents are decoded from the node's creation transactions.
        let handle_changed = if !data_changed {
            Value::Bool(false)
        } else {
            let handle = |version: &super::asset_history::CanonicalCellVersion| -> Result<_> {
                let tx = raw_transaction(state, version)?;
                let index = usize::try_from(version.response.output_index)?;
                let data = tx.outputs_data.get(index).ok_or_else(|| {
                    anyhow::anyhow!("DID data missing: {}:{index}", version.response.tx_hash)
                })?;
                let data = hex::decode(data.trim_start_matches("0x")).with_context(|| {
                    format!("DID data hex {}:{index}", version.response.tx_hash)
                })?;
                Ok(did_handle(&data))
            };
            match (handle(old_version)?, handle(new_version)?) {
                (Some(before), Some(after)) => Value::Bool(before != after),
                _ => Value::Null,
            }
        };
        diff["handleChanged"] = handle_changed;
    }
    Ok(diff)
}

/// Why a `.bit` AccountCell version's account data cannot be read from its
/// transaction's witnesses (R3, lane J) — the witnesses' bytes cause it, so it
/// is stated on that version, never an error.
#[derive(Debug)]
struct DotbitWitnessUnreadable(String);

/// A transaction's witnesses as bytes. The hex is the API's own rendering of
/// the node's transaction, so a failure here is internal, not the chain's.
fn witness_bytes(tx: &ckbadger_indexer::rpc::TransactionView) -> Result<Vec<Vec<u8>>> {
    tx.witnesses
        .iter()
        .map(|witness| {
            hex::decode(witness.strip_prefix("0x").unwrap_or(witness))
                .with_context(|| format!("witness hex of tx {}", tx.hash))
        })
        .collect()
}

/// The AccountCellData the `.bit` AccountCell at output `index` (cell data
/// `data`, account `id`) commits to, read from its OWN witness: the DAS
/// AccountCellData witness whose `new` DataEntity names the output. Every
/// failure here is the witnesses' bytes — no witness names the output, or the
/// one that does is not the hash the cell commits to, names another account
/// or does not decode — so each is a [`DotbitWitnessUnreadable`] carrying the
/// decoder's reason. A witness elsewhere in the transaction that cannot be
/// read far enough to say which output it names is not this output's, and
/// its fault is not this version's: it is passed over, as the indexer passes
/// over a witness it cannot read (`parse_dotbit_witness_bundle`), and named
/// in the reason only when no witness names the output (round 3 of lane
/// "rvom harvest, no re-sync", item 4).
fn dotbit_account_witness(
    witnesses: &[Vec<u8>],
    index: usize,
    id: &[u8],
    data: &[u8],
) -> std::result::Result<Value, DotbitWitnessUnreadable> {
    read_dotbit_account_witness(witnesses, index, id, data)
        .map_err(|e| DotbitWitnessUnreadable(format!("{e:#}")))
}

/// The `new` DataEntity of a DAS AccountCellData witness (its Data table
/// after the 7-byte header): the output it names and its fields
/// (index/version/entity), `None` for a witness with no `new` entity.
type NewDataEntity<'a> = Option<(usize, Vec<&'a [u8]>)>;

fn dotbit_new_entity(data: &[u8]) -> Result<NewDataEntity<'_>> {
    let data_fields = molecule_fields(data)?;
    anyhow::ensure!(
        data_fields.len() == 3,
        ".bit witness Data needs dep/old/new"
    );
    if data_fields[2].is_empty() {
        return Ok(None);
    }
    let entity = molecule_fields(data_fields[2])?;
    anyhow::ensure!(
        entity.len() == 3,
        ".bit DataEntity needs index/version/entity"
    );
    Ok(Some((u32le(entity[0])? as usize, entity)))
}

fn read_dotbit_account_witness(
    witnesses: &[Vec<u8>],
    index: usize,
    id: &[u8],
    data: &[u8],
) -> Result<Value> {
    let mut found = None;
    // The AccountCellData witnesses that cannot be read as far as the output
    // their `new` DataEntity names: (position, why).
    let mut unread: Vec<(usize, String)> = Vec::new();
    for (position, bytes) in witnesses.iter().enumerate() {
        if bytes.get(..7) != Some(&[b'd', b'a', b's', 1, 0, 0, 0]) {
            continue;
        }
        let named = dotbit_new_entity(&bytes[7..]);
        let entity = match named {
            Ok(Some((named, entity))) if named == index => entity,
            Ok(_) => continue,
            Err(e) => {
                unread.push((position, format!("{e:#}")));
                continue;
            }
        };
        anyhow::ensure!(
            found.is_none(),
            "duplicate .bit new witness for output {index}"
        );
        let version = u32le(entity[1])?;
        let raw = molecule_bytes(entity[2])?;
        anyhow::ensure!(
            data.len() >= 32 && ckb_hash::blake2b_256(raw).as_slice() == &data[..32],
            ".bit witness entity hash differs from cell commitment"
        );
        let fields = molecule_fields(raw)?;
        let expected = match version {
            1 => 6,
            2 => 8,
            3 => 10,
            4 => 11,
            _ => anyhow::bail!("unsupported .bit AccountCellData version {version}"),
        };
        anyhow::ensure!(
            fields.len() == expected,
            ".bit AccountCellData v{version} field count {} != {expected}",
            fields.len()
        );
        anyhow::ensure!(
            fields[0] == id,
            ".bit witness account ID differs from indexed item"
        );
        let mut account = String::new();
        for character in molecule_fields(fields[1])? {
            let ch = molecule_fields(character)?;
            anyhow::ensure!(ch.len() == 2, "invalid .bit AccountChar");
            u32le(ch[0])?;
            account.push_str(std::str::from_utf8(molecule_bytes(ch[1])?)?);
        }
        if !account.ends_with(".bit") {
            account.push_str(".bit")
        }
        let status_index = if version == 1 { 4 } else { 6 };
        let records_index = if version == 1 { 5 } else { 7 };
        anyhow::ensure!(fields[status_index].len() == 1, ".bit status width invalid");
        let mut records = Vec::new();
        for record in molecule_fields(fields[records_index])? {
            let f = molecule_fields(record)?;
            anyhow::ensure!(f.len() == 5, ".bit Record field count invalid");
            records.push(serde_json::json!({"type":std::str::from_utf8(molecule_bytes(f[0])?)?,"key":std::str::from_utf8(molecule_bytes(f[1])?)?,"label":std::str::from_utf8(molecule_bytes(f[2])?)?,"value":std::str::from_utf8(molecule_bytes(f[3])?).ok(),"valueHex":format!("0x{}",hex::encode(molecule_bytes(f[3])?)),"ttl":u32le(f[4])?}));
        }
        // AccountCellData v1: id, account, registered_at, updated_at, status,
        // records. v2 replaces updated_at by last_transfer_account_at,
        // last_edit_manager_at, last_edit_records_at; v3 appends
        // enable_sub_account (Uint8) and renew_sub_account_price (Uint64); v4
        // appends approval.
        // Uint64 fields as exact decimal strings (seconds, or shannons).
        let u64_text = |index: usize| -> Result<Value> {
            Ok(Value::String(u64le(fields[index])?.to_string()))
        };
        let (updated_at, last_transfer, last_edit_manager, last_edit_records) = if version == 1 {
            (u64_text(3)?, Value::Null, Value::Null, Value::Null)
        } else {
            (Value::Null, u64_text(3)?, u64_text(4)?, u64_text(5)?)
        };
        let (enable_sub_account, renew_sub_account_price) = if version >= 3 {
            anyhow::ensure!(
                fields[8].len() == 1,
                ".bit enable_sub_account width invalid"
            );
            (Value::from(fields[8][0]), u64_text(9)?)
        } else {
            (Value::Null, Value::Null)
        };
        found = Some(
            serde_json::json!({"account":account,"witnessVersion":version,"registeredAt":u64le(fields[2])?.to_string(),"updatedAt":updated_at,"lastTransferAccountAt":last_transfer,"lastEditManagerAt":last_edit_manager,"lastEditRecordsAt":last_edit_records,"enableSubAccount":enable_sub_account,"renewSubAccountPrice":renew_sub_account_price,"status":fields[status_index][0],"records":records}),
        );
    }
    found.ok_or_else(|| {
        let mut reason =
            format!("the transaction carries no AccountCellData witness for output {index}");
        if let Some((position, why)) = unread.first() {
            reason.push_str(&format!(
                "; {} of the transaction could not be read far enough to say which output it names \
                 (witness {position}: {why})",
                match unread.len() {
                    1 => "1 AccountCellData witness".to_string(),
                    n => format!("{n} AccountCellData witnesses"),
                }
            ));
        }
        anyhow::anyhow!(reason)
    })
}

pub(crate) fn protocol(
    state: &crate::AppState,
    raw: &str,
    standard: super::assets::NftLifecycleStandard,
) -> crate::response::ApiResult<ProtocolResponse> {
    use super::assets::NftLifecycleStandard as S;
    use crate::response::{ok, ApiError};
    let id = super::asset_history::parse_item_id(raw, standard)?;
    let versions = super::asset_history::checked_versions(state, &id, standard)?;
    let mut response = Vec::new();
    let mut dotcell_versions: Vec<DotCellVersionFacts> = Vec::new();
    for version in versions {
        let parsed=(||->Result<ProtocolVersion>{
            let tx=raw_transaction(state,&version)?;let index=version.response.output_index as usize;
            let data=hex::decode(tx.outputs_data[index].strip_prefix("0x").unwrap_or(&tx.outputs_data[index]))?;
            let mut fields=Vec::new();
            let decoded=match standard {
                S::DidCkb=>{
                    // R1 (lane J): the fields are what the one decoder read; an
                    // unreadable document maps no field and says why.
                    let cell=did_cell(&data);
                    if let Ok(cell)=&cell {
                        fields.push(field(&data,"union",0,4)?);
                        let end=cell.raw_start+cell.raw.len();
                        fields.push(field(&data,"document",cell.raw_start,end)?);
                        if !cell.trailing.is_empty() {fields.push(field(&data,"documentTrailing",end,end+cell.trailing.len())?)}
                    }
                    did_document(&cell,&id)?
                },
                S::MnftToken=>{anyhow::ensure!(data.len()>=11,"mNFT token data shorter than 11 bytes");fields.push(field(&data,"version",0,1)?);fields.push(field(&data,"characteristic",1,9)?);fields.push(field(&data,"configure",9,10)?);fields.push(field(&data,"state",10,11)?);serde_json::json!({"characteristicHex":format!("0x{}",hex::encode(&data[1..9])),"configure":data[9],"state":data[10],"permissions":mnft_permissions(data[9]),"claimed":data[10]&1!=0,"locked":data[10]&2!=0})},
                S::Spore=>{
                    let parsed=ckbadger_indexer::parser::SporeParser::parse_spore_cell(&tx.outputs[index],&tx.outputs_data[index]).ok_or_else(||anyhow::anyhow!("invalid Spore molecule content"))?;
                    anyhow::ensure!(parsed.spore_id==id,"Spore payload ID differs from indexed item");
                    // R3 (re-sync round C, round 2): the fields where the one
                    // read reads them, as the Spore contracts read a
                    // `SporeData` (`from_compatible_slice`): no table parse of
                    // the route's own.
                    let layout=ckbadger_indexer::parser::SporeParser::spore_data_layout(&data).ok_or_else(||anyhow::anyhow!("the Spore read read this cell as a Spore and its layout finds no table"))?;
                    for (index,range) in layout.fields.iter().enumerate() {fields.push(field(&data,&protocol_field_name(&["contentType","content","clusterId"],index),range.start,range.end)?);}
                    let dna=if matches!(ckbadger_indexer::sync::dob_decode_worker::parse_dob_version_from_content_type(&parsed.content_type),Some(0|1)){ckbadger_indexer::parser::media_source::parse_dna_hex_from_content(&parsed.content)}else{None};
                    serde_json::json!({"contentHex":format!("0x{}",hex::encode(parsed.content)),"dnaHex":dna.map(|d|format!("0x{d}"))})
                },
                S::BitCell=>{
                    let bit=ckbadger_indexer::parser::BitCellParser::parse_cell(&tx.outputs[index],&tx.outputs_data[index]).ok_or_else(||anyhow::anyhow!("invalid .bit Cell payload"))?;
                    anyhow::ensure!(bit.identity_id==id,".bit Cell identity differs from indexed item");
                    if data.get(..4)==Some(&[0,0,0,0]) {
                        let slices=molecule_fields(&data[4..])?;
                        for (name,part) in ["witnessHash","expiredAt","account"].iter().zip(slices){let start=part.as_ptr() as usize-data.as_ptr() as usize;fields.push(field(&data,name,start,start+part.len())?);}
                    } else {
                        let slices=molecule_fields(&data)?;let content=molecule_bytes(slices[1])?;let start=content.as_ptr() as usize-data.as_ptr() as usize;
                        for(name,a,b)in [("prefix",0,1),("version",1,2),("witnessHash",2,22),("expiredAt",22,30),("account",30,content.len())]{fields.push(field(&data,name,start+a,start+b)?)}
                    }

                    let linked=state.store.get_identity(&bit.account_id)?.map(|entry|->Result<Value>{
                        anyhow::ensure!(entry.standard==ckbadger_store::IdentityStandard::DotBit,"linked .bit account has another identity standard");
                        let ckbadger_store::IdentityExtra::DotBit{registered_at,expired_at,..}=entry.extra else {anyhow::bail!("linked .bit account has incompatible metadata")};
                        Ok(serde_json::json!({"id":format!("0x{}",hex::encode(&bit.account_id)),"name":entry.name,"isLive":entry.is_live,"registeredAt":registered_at.map(|v|v.to_string()),"expiredAt":expired_at.map(|v|v.to_string())}))
                    }).transpose()?;
                    serde_json::json!({"identityId":format!("0x{}",hex::encode(&id)),"accountId":format!("0x{}",hex::encode(bit.account_id)),"account":bit.account,"expiredAt":bit.expired_at.to_string(),"linkedAccount":linked,"linkedAccountSource":"currentCanonicalAccount"})
                },
                S::DotBit=>{
                    let account=ckbadger_indexer::parser::DotbitParser::parse_account_cell(&tx.outputs[index],&tx.outputs_data[index]).ok_or_else(||anyhow::anyhow!("invalid .bit account cell"))?;
                    anyhow::ensure!(account.account_id==id,".bit cell identity differs from indexed item");
                    // R3 (lane J): what the witnesses cannot give is stated on
                    // this version (`witnessUnreadable`), and what the lock
                    // args cannot give likewise (`lockUnreadable`); what the
                    // cell itself says stands either way.
                    let mut value=match dotbit_account_witness(&witness_bytes(&tx)?,index,&id,&data) {
                        Ok(mut witness)=>{witness["witnessUnreadable"]=Value::Null;witness}
                        Err(DotbitWitnessUnreadable(reason))=>serde_json::json!({"witnessUnreadable":reason}),
                    };
                    let next_name=match &account.next_account_id {Some(next)=>state.store.get_identity(next)?.and_then(|e|e.name),None=>None};
                    let args=hex::decode(tx.outputs[index].lock.args.strip_prefix("0x").unwrap_or(&tx.outputs[index].lock.args))?;
                    let (owner,manager,lock_unreadable)=match dotbit_lock(&args) {Ok((owner,manager))=>(owner,manager,Value::Null),Err(e)=>(Value::Null,Value::Null,Value::String(format!("{e:#}")))};
                    let map=value.as_object_mut().expect("decoded account object");map.insert("accountId".into(),Value::String(format!("0x{}",hex::encode(&id))));map.insert("nextAccountId".into(),serde_json::to_value(account.next_account_id.map(|n|format!("0x{}",hex::encode(n))))?);map.insert("nextAccountName".into(),serde_json::to_value(next_name)?);map.insert("expiredAt".into(),serde_json::to_value(account.expired_at.map(|n|n.to_string()))?);map.insert("owner".into(),owner);map.insert("manager".into(),manager);map.insert("lockUnreadable".into(),lock_unreadable);
                    fields.push(field(&data,"accountDataHash",0,32)?);fields.push(field(&data,"accountId",32,52)?);if data.len()>=72 {fields.push(field(&data,"nextAccountId",52,72)?)}
                    if data.len()>=80{fields.push(field(&data,"expiredAt",72,80)?)}
                    // ID-B3: the account name the cell carries after expiredAt.
                    if data.len()>80{fields.push(field(&data,"account",80,data.len())?)}value
                },
                S::DotCell=>{
                    let name=ckbadger_indexer::parser::DotCellParser::parse_name_data(&data)?;anyhow::ensure!(name.id.as_slice()==id,".cell payload identity mismatch");
                    dotcell_versions.push(DotCellVersionFacts{tx_hash:version.response.tx_hash.clone(),consumed_by_tx:version.response.consumed_by_tx.clone(),manager_hash20:name.manager_hash20,block_number:version.response.block_number,timestamp:version.response.timestamp.clone()});
                    let witness=tx.witnesses.get(index).ok_or_else(||anyhow::anyhow!(".cell records witness missing at output {index}"))?;
                    let records=ckbadger_indexer::parser::DotCellParser::parse_witness_records(witness,&name.records_hash)?;
                    let resolver=super::identities::DotCellPartyResolver::new(&state.store,&state.ckb_network);
                    let owner=resolver.resolve(&name.owner_hash20).map_err(|(_,e)|anyhow::anyhow!("{}",e.0.message))?;let manager=resolver.resolve(&name.manager_hash20).map_err(|(_,e)|anyhow::anyhow!("{}",e.0.message))?;
                    for (n,a,b) in [("layoutVersion",0,1),("recordsHash",1,33),("nextId",33,53),("expiredAt",53,58),("owner",58,78),("manager",78,98),("label",98,data.len())]{fields.push(field(&data,n,a,b)?)}
                    let records:Vec<_>=records.iter().map(super::identities::dotcell_record_response).collect();
                    serde_json::json!({"name":format!("{}.cell",name.label),"label":name.label,"layoutVersion":name.layout_version,"expiredAt":name.expired_at.to_string(),"recordsHash":format!("0x{}",hex::encode(name.records_hash)),"nextId":format!("0x{}",hex::encode(name.next_id)),"owner":owner,"manager":manager,"records":records})
                }
            };
            Ok(ProtocolVersion{cell:version.response.clone(),data_hex:format!("0x{}",hex::encode(data)),fields,decoded})
        })().map_err(|e|ApiError::internal(format!("item=0x{} outpoint={}:{}: {e:#}",hex::encode(&id),version.response.tx_hash,version.response.output_index)))?;
        response.push(parsed);
    }
    let kind = match standard {
        S::Spore => "spore",
        S::MnftToken => "m-nft",
        S::DotBit => "dotbit",
        S::DidCkb => "did_ckb",
        S::BitCell => "bit_cell",
        S::DotCell => "dotcell",
    };
    let record_edits = match standard {
        S::DotCell => Some(dotcell_record_edits(state, &id, &dotcell_versions)?),
        _ => None,
    };
    ok(ProtocolResponse {
        kind: kind.to_string(),
        item_id: format!("0x{}", hex::encode(id)),
        versions: response,
        record_edits,
    })
}
pub(crate) async fn pds_groups(
    axum::extract::State(state): axum::extract::State<std::sync::Arc<crate::AppState>>,
) -> crate::response::ApiResult<Value> {
    tokio::task::spawn_blocking(move || pds_groups_read(&state))
        .await
        .map_err(|e| crate::response::ApiError::internal(e.to_string()))?
}
fn pds_groups_read(state: &crate::AppState) -> crate::response::ApiResult<Value> {
    let result = (|| -> Result<Value> {
        let collection =
            ckbadger_store::types::identity_sentinel_for(ckbadger_store::IdentityStandard::DidCkb);
        let ids = state
            .store
            .list_identity_ids_by_collection(collection, None, usize::MAX)?;
        let mut groups = std::collections::BTreeMap::<String, u64>::new();
        let mut total = 0u64;
        let mut without = 0u64;
        // R1 (lane J): live identities whose document [`did_cell`] cannot
        // read — counted in `totalLiveIdentities`, in no group and not in
        // `withoutPds` (whether they name a server is unknown).
        let mut unreadable = 0u64;
        for id in ids {
            let entry = state.store.get_identity(&id)?.ok_or_else(|| {
                anyhow::anyhow!("DID collection index points to missing identity")
            })?;
            anyhow::ensure!(
                entry.standard == ckbadger_store::IdentityStandard::DidCkb,
                "DID collection contains another identity standard"
            );
            if !entry.is_live {
                continue;
            }
            total += 1;
            let versions = super::asset_history::checked_versions(
                state,
                &id,
                super::assets::NftLifecycleStandard::DidCkb,
            )
            .map_err(|(_, error)| anyhow::anyhow!(error.0.message))?;
            let live = versions
                .iter()
                .find(|v| v.response.is_live)
                .ok_or_else(|| {
                    anyhow::anyhow!("live DID missing canonical cell: 0x{}", hex::encode(&id))
                })?;
            let tx = raw_transaction(state, live)?;
            let hex = &tx.outputs_data[live.response.output_index as usize];
            let raw = hex::decode(hex.trim_start_matches("0x"))?;
            let Ok(cell) = did_cell(&raw) else {
                unreadable += 1;
                continue;
            };
            let endpoints = did_pds_endpoints(&cell.json);
            if endpoints.is_empty() {
                without += 1
            }
            for endpoint in endpoints {
                *groups.entry(endpoint).or_default() += 1;
            }
        }
        Ok(
            serde_json::json!({"totalLiveIdentities":total,"withoutPds":without,"unreadableDocuments":unreadable,"groups":groups.into_iter().map(|(endpoint,count)|serde_json::json!({"endpoint":endpoint,"count":count})).collect::<Vec<_>>(),"source":"currentCanonicalDocuments"}),
        )
    })();
    crate::response::ok(
        result
            .map_err(|e| crate::response::ApiError::internal(format!("DID PDS grouping: {e:#}")))?,
    )
}

pub(crate) async fn cluster_protocol(
    axum::extract::State(state): axum::extract::State<std::sync::Arc<crate::AppState>>,
    axum::extract::Path(raw): axum::extract::Path<String>,
) -> crate::response::ApiResult<Value> {
    tokio::task::spawn_blocking(move||{
        let id=super::spore::parse_cluster_id_param(&raw)?;
        super::spore::read_cluster(&state,&id)?;
        let result=(||->Result<Value>{
            let current=super::asset_history::cluster_current(&state,&id)?;
            let Some(current)=current else {return Ok(serde_json::json!({"kind":"spore_cluster","clusterId":format!("0x{}",hex::encode(&id)),"source":"canonicalLiveTypeIndex","current":null}))};
            let tx=raw_transaction(&state,&current)?;
            let index=usize::try_from(current.response.output_index)?;
            let data=hex::decode(tx.outputs_data[index].trim_start_matches("0x"))?;
            let parsed=ckbadger_indexer::parser::SporeParser::parse_cluster_cell(&tx.outputs[index],&tx.outputs_data[index]).ok_or_else(||anyhow::anyhow!("invalid cluster payload"))?;
            anyhow::ensure!(parsed.cluster_id==id,"cluster payload ID disagrees with canonical index");
            // R3 (re-sync round C, round 2): the fields where the one read
            // reads a `ClusterData`, as the Cluster contracts read it (two
            // fields, or V2's three and any appended field): no field count
            // or table parse of the route's own.
            let layout=ckbadger_indexer::parser::SporeParser::cluster_data_layout(&data).ok_or_else(||anyhow::anyhow!("the Cluster read read this cell as a cluster and its layout finds no table"))?;
            let mut fields=Vec::new();
            for (index,range) in layout.fields.iter().enumerate() {
                fields.push(field(&data,&protocol_field_name(&["name","description","mutantId"],index),range.start,range.end)?);
            }
            let current=ProtocolVersion{cell:current.response,data_hex:format!("0x{}",hex::encode(data)),fields,decoded:serde_json::json!({"name":parsed.name,"description":parsed.description})};
            Ok(serde_json::json!({"kind":"spore_cluster","clusterId":format!("0x{}",hex::encode(&id)),"source":"canonicalLiveTypeIndex","current":current}))
        })();
        crate::response::ok(result.map_err(|e|crate::response::ApiError::internal(format!("cluster=0x{}: {e:#}",hex::encode(&id))))?)
    }).await.map_err(|e|crate::response::ApiError::internal(e.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;
    fn bytes(raw: &[u8]) -> Vec<u8> {
        let mut b = (raw.len() as u32).to_le_bytes().to_vec();
        b.extend(raw);
        b
    }
    fn table(fields: &[Vec<u8>]) -> Vec<u8> {
        let header = 4 * (fields.len() + 1);
        let total = header + fields.iter().map(Vec::len).sum::<usize>();
        let mut b = (total as u32).to_le_bytes().to_vec();
        let mut off = header;
        for f in fields {
            b.extend((off as u32).to_le_bytes());
            off += f.len()
        }
        for f in fields {
            b.extend(f)
        }
        b
    }
    #[test]
    fn cbor_integer_document_values_are_lossless_in_javascript() {
        use ciborium::Value as C;
        assert_eq!(
            json_cbor(C::Integer(u64::MAX.into())).unwrap(),
            serde_json::json!({"$integer":u64::MAX.to_string()})
        );
        assert_eq!(
            json_cbor(C::Integer((-9_007_199_254_740_992i64).into())).unwrap(),
            serde_json::json!({"$integer":"-9007199254740992"})
        );
        assert_eq!(
            json_cbor(C::Integer(9_007_199_254_740_991u64.into())).unwrap(),
            serde_json::json!(9_007_199_254_740_991u64)
        );
        assert_eq!(
            json_cbor(C::Tag(u64::MAX, Box::new(C::Null))).unwrap(),
            serde_json::json!({"$tag":u64::MAX.to_string(),"value":null})
        );
    }
    #[test]
    fn dotbit_lock_requires_exact_owner_and_manager_algorithm_widths() {
        for (owner, owner_len) in [
            (1, 28),
            (2, 20),
            (3, 20),
            (4, 20),
            (5, 20),
            (6, 32),
            (7, 20),
            (8, 21),
        ] {
            for (manager, manager_len) in [
                (1, 28),
                (2, 20),
                (3, 20),
                (4, 20),
                (5, 20),
                (6, 32),
                (7, 20),
                (8, 21),
            ] {
                let mut args = vec![owner];
                args.extend(vec![0x11; owner_len]);
                args.push(manager);
                args.extend(vec![0x22; manager_len]);
                let (o, m) = dotbit_lock(&args).unwrap();
                assert_eq!(o["algorithm"], owner);
                assert_eq!(m["algorithm"], manager);
                assert!(
                    dotbit_lock(&args[..args.len() - 1]).is_err(),
                    "truncated manager {manager}"
                );
                args.push(0);
                assert!(
                    dotbit_lock(&args).is_err(),
                    "trailing manager bytes {manager}"
                );
            }
            let args = vec![owner];
            assert!(dotbit_lock(&args).is_err());
        }
        assert!(dotbit_lock(&[0]).is_err());
    }
    #[test]
    fn arbitrary_cbor_non_json_values_remain_explicit_raw_evidence() {
        use ciborium::Value as C;
        let map = C::Map(vec![(C::Integer(1.into()), C::Bytes(vec![2]))]);
        assert_eq!(
            json_cbor(map).unwrap(),
            serde_json::json!({"$map":[[1,{"$bytes":"0x02"}]]})
        );
        assert_eq!(
            json_cbor(C::Float(f64::INFINITY)).unwrap(),
            serde_json::json!({"$float":"Infinity"})
        );
        assert_eq!(
            json_cbor(C::Float(f64::NAN)).unwrap(),
            serde_json::json!({"$float":"NaN"})
        );
        let duplicate = C::Map(vec![
            (C::Text("a".into()), C::Bool(true)),
            (C::Text("a".into()), C::Bool(false)),
        ]);
        assert_eq!(
            json_cbor(duplicate).unwrap(),
            serde_json::json!({"$map":[["a",true],["a",false]]})
        );
    }
    #[test]
    fn dotbit_witness_uses_only_matching_committed_new_entity() {
        let id = [0x33; 20];
        let raw = table(&[
            id.to_vec(),
            table(&[table(&[0u32.to_le_bytes().to_vec(), bytes(b"alice")])]),
            1u64.to_le_bytes().to_vec(),
            2u64.to_le_bytes().to_vec(),
            vec![0],
            table(&[]),
        ]);
        let entity = table(&[
            0u32.to_le_bytes().to_vec(),
            1u32.to_le_bytes().to_vec(),
            bytes(&raw),
        ]);
        let witness = |old: Vec<u8>, new: Vec<u8>| {
            let mut w = b"das\x01\0\0\0".to_vec();
            w.extend(table(&[vec![], old, new]));
            format!("0x{}", hex::encode(w))
        };
        let mut tx = ckbadger_indexer::rpc::TransactionView {
            hash: "0x00".into(),
            version: "0x0".into(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![],
            outputs: vec![],
            outputs_data: vec![],
            witnesses: vec![witness(entity.clone(), entity.clone())],
        };
        let hash = ckb_hash::blake2b_256(&raw);
        let witnesses = witness_bytes(&tx).unwrap();
        let decoded = dotbit_account_witness(&witnesses, 0, &id, &hash).unwrap();
        assert_eq!(decoded["account"], "alice.bit");
        assert!(dotbit_account_witness(&witnesses, 1, &id, &hash).is_err());
        assert!(dotbit_account_witness(&witnesses, 0, &id, &[0; 32])
            .unwrap_err()
            .0
            .contains("commitment"));
        tx.witnesses = vec![witness(entity, vec![])];
        // R3 (lane J): the reason a version states when its transaction
        // carries no AccountCellData witness for it.
        assert!(
            dotbit_account_witness(&witness_bytes(&tx).unwrap(), 0, &id, &hash)
                .unwrap_err()
                .0
                .contains("no AccountCellData witness for output 0")
        );
    }
    /// A version reads its own witness (round 3 of lane "rvom harvest, no
    /// re-sync", item 4; the reader's finding 5): a DAS AccountCellData
    /// witness elsewhere in the transaction that cannot be read far enough to
    /// say which output it names is not this version's, so its fault is not
    /// this version's either. The reader stopped at the first such witness
    /// and the version was served `witnessUnreadable` with another witness's
    /// reason although its own was sound. Where no witness names the output,
    /// the reason says so and names the witnesses that could not be read.
    #[test]
    fn a_dotbit_version_reads_its_own_witness_beside_a_malformed_one() {
        let id = [0x33; 20];
        let raw = table(&[
            id.to_vec(),
            table(&[table(&[0u32.to_le_bytes().to_vec(), bytes(b"alice")])]),
            1u64.to_le_bytes().to_vec(),
            2u64.to_le_bytes().to_vec(),
            vec![0],
            table(&[]),
        ]);
        let own = table(&[
            0u32.to_le_bytes().to_vec(),
            1u32.to_le_bytes().to_vec(),
            bytes(&raw),
        ]);
        let das = |body: Vec<u8>| {
            let mut w = b"das\x01\0\0\0".to_vec();
            w.extend(body);
            w
        };
        let hash = ckb_hash::blake2b_256(&raw);
        // its Data table cannot be read at all
        let garbage = das(vec![0xff; 5]);
        // a Data table whose new DataEntity has two fields, not index/version/entity
        let short_entity = das(table(&[
            vec![],
            vec![],
            table(&[1u32.to_le_bytes().to_vec(), vec![0; 4]]),
        ]));
        let sound = das(table(&[vec![], vec![], own]));
        for others in [vec![garbage.clone()], vec![short_entity.clone()]] {
            for before in [true, false] {
                let witnesses: Vec<Vec<u8>> = if before {
                    others.iter().cloned().chain([sound.clone()]).collect()
                } else {
                    [sound.clone()]
                        .into_iter()
                        .chain(others.iter().cloned())
                        .collect()
                };
                let decoded = dotbit_account_witness(&witnesses, 0, &id, &hash)
                    .unwrap_or_else(|e| panic!("before={before}: {}", e.0));
                assert_eq!(decoded["account"], "alice.bit", "before={before}");
            }
        }
        let reason = dotbit_account_witness(&[garbage, short_entity], 0, &id, &hash)
            .unwrap_err()
            .0;
        assert!(
            reason.contains("no AccountCellData witness for output 0")
                && reason
                    .contains("2 AccountCellData witnesses of the transaction could not be read"),
            "{reason}"
        );
    }
    #[test]
    fn dotbit_binary_record_value_is_lossless() {
        let id = [0x33; 20];
        let record = table(&[
            bytes(b"custom"),
            bytes(b"binary"),
            bytes(b""),
            bytes(&[0xff, 0, 0x80]),
            300u32.to_le_bytes().to_vec(),
        ]);
        let raw = table(&[
            id.to_vec(),
            table(&[table(&[0u32.to_le_bytes().to_vec(), bytes(b"alice")])]),
            1u64.to_le_bytes().to_vec(),
            2u64.to_le_bytes().to_vec(),
            vec![0],
            table(&[record]),
        ]);
        let entity = table(&[
            0u32.to_le_bytes().to_vec(),
            1u32.to_le_bytes().to_vec(),
            bytes(&raw),
        ]);
        let mut witness = b"das\x01\0\0\0".to_vec();
        witness.extend(table(&[vec![], vec![], entity]));
        let tx = ckbadger_indexer::rpc::TransactionView {
            hash: "0x00".into(),
            version: "0x0".into(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![],
            outputs: vec![],
            outputs_data: vec![],
            witnesses: vec![format!("0x{}", hex::encode(witness))],
        };
        let decoded = dotbit_account_witness(
            &witness_bytes(&tx).unwrap(),
            0,
            &id,
            &ckb_hash::blake2b_256(&raw),
        )
        .unwrap();
        assert!(decoded["records"][0]["value"].is_null());
        assert_eq!(decoded["records"][0]["valueHex"], "0xff0080");
    }
    #[test]
    fn mnft_configure_uses_all_eight_inverse_permission_bits() {
        let p = mnft_permissions(0xc0);
        assert!(
            p.allow_claim
                && p.allow_lock
                && p.allow_extension
                && p.allow_characteristic_update
                && p.allow_transfer_before_claim
                && p.allow_transfer_after_claim
        );
        assert!(!p.allow_destroy_before_claim && !p.allow_destroy_after_claim);
        for bit in 0..8 {
            let value = serde_json::to_value(mnft_permissions(1 << bit)).unwrap();
            assert_eq!(
                value
                    .as_object()
                    .unwrap()
                    .values()
                    .filter(|v| **v == false)
                    .count(),
                1
            );
        }
    }
    #[test]
    fn did_document_preserves_cbor_fields_and_full_item_id() {
        // {"alsoKnownAs":["at://alice.test"], "services":{}}
        let cbor = hex::decode(
            "a26b616c736f4b6e6f776e4173816f61743a2f2f616c6963652e74657374687365727669636573a0",
        )
        .unwrap();
        let mut data = 0u32.to_le_bytes().to_vec();
        data.extend(table(&[bytes(&cbor), Vec::new()]));
        let parsed = did_document(&did_cell(&data), &[0x11; 32]).unwrap();
        assert_eq!(parsed["document"]["alsoKnownAs"][0], "at://alice.test");
        assert_eq!(parsed["did"], "did:ckb:ceirceirceirceirceirceirceirceir");
        assert_eq!(parsed["itemId"], format!("0x{}", hex::encode([0x11; 32])));
        // R1 (lane J): truncated data is an unreadable document, stated as a
        // value with the decoder's reason — the DID and item id still read.
        let truncated = did_document(&did_cell(&data[..data.len() - 1]), &[0x11; 32]).unwrap();
        assert!(
            truncated["documentUnreadable"]
                .as_str()
                .unwrap()
                .contains("DidCkbDataV1 table"),
            "{truncated}"
        );
        assert_eq!(truncated["did"], "did:ckb:ceirceirceirceirceirceirceirceir");
        assert!(truncated.get("document").is_none(), "{truncated}");
    }

    /// R1 (lane J): `did_cell` reads what the did:ckb type script validates —
    /// one CBOR value (`validate_cbor_format` decodes one `cbor4ii` value and
    /// ignores the rest), the table's fields 0 and 1 — and states the rest.
    #[test]
    fn did_cell_reads_what_the_contract_validates_and_states_the_rest() {
        // {"a": 1}
        let cbor = vec![0xa1, 0x61, b'a', 0x01];
        let data = |union: u32, fields: &[Vec<u8>]| {
            let mut data = union.to_le_bytes().to_vec();
            data.extend(table(fields));
            data
        };
        let mut trailing = cbor.clone();
        trailing.extend([0xff, 0x00, 0x01]);
        let with_trailing = data(0, &[bytes(&trailing), Vec::new()]);
        let read = did_cell(&with_trailing).unwrap();
        assert_eq!(read.raw, cbor.as_slice());
        assert_eq!(read.trailing, &[0xff, 0x00, 0x01]);
        assert_eq!(read.json, serde_json::json!({"a": 1}));
        assert_eq!(read.raw_start, 4 + 12 + 4);
        let three_fields = data(0, &[bytes(&cbor), bytes(b"did:plc:x"), vec![7, 7]]);
        let read = did_cell(&three_fields).unwrap();
        assert_eq!(read.local_id.as_deref(), Some("did:plc:x"));
        assert!(read.trailing.is_empty());
        let reason = |data: &[u8]| did_cell(data).err().expect("unreadable").0;
        assert!(reason(&data(1, &[bytes(&cbor), Vec::new()])).contains("union id 1"));
        assert!(reason(&[0, 0]).contains("shorter than the 4-byte"));
        assert!(reason(&data(0, &[bytes(&cbor)])).contains("1 field(s)"));
        // A CBOR simple value the decoder does not express.
        assert!(
            reason(&data(0, &[bytes(&[0xa1, 0x61, b'a', 0xf0]), Vec::new()]))
                .contains("document CBOR")
        );
        assert!(reason(&data(0, &[bytes(&[]), Vec::new()])).contains("document CBOR"));
        assert!(reason(&data(0, &[bytes(&cbor), bytes(&[0xff])])).contains("not UTF-8"));
    }

    /// R-11: the handle is the document map's one `alsoKnownAs` value; a
    /// document whose handle cannot be located says so (`None`) rather than
    /// reading as "no handle".
    #[test]
    fn did_handle_locates_also_known_as_or_reports_it_unlocatable() {
        use ciborium::Value as C;
        let data = |document: C| {
            let mut cbor = Vec::new();
            ciborium::into_writer(&document, &mut cbor).unwrap();
            let mut data = 0u32.to_le_bytes().to_vec();
            data.extend(table(&[bytes(&cbor), Vec::new()]));
            data
        };
        let aka = |handle: &str| {
            (
                C::Text("alsoKnownAs".into()),
                C::Array(vec![C::Text(handle.into())]),
            )
        };
        assert_eq!(
            did_handle(&data(C::Map(vec![aka("at://alice.test")]))),
            Some(Some(C::Array(vec![C::Text("at://alice.test".into())])))
        );
        assert_eq!(
            did_handle(&data(C::Map(vec![(
                C::Text("services".into()),
                C::Map(vec![])
            )]))),
            Some(None)
        );
        assert_eq!(did_handle(&data(C::Array(vec![]))), None);
        assert_eq!(
            did_handle(&data(C::Map(vec![aka("at://a.test"), aka("at://b.test")]))),
            None
        );
        // R1 (lane J): an unreadable document's handle cannot be located.
        let mut truncated = data(C::Map(vec![aka("at://alice.test")]));
        truncated.pop();
        assert_eq!(did_handle(&truncated), None);
    }
}
