use std::collections::HashMap;

use crate::rpc::{parse_hex_to_bytes, CellOutput};
use anyhow::{anyhow, bail, Result};

use super::molecule::{parse_bytes, parse_dynvec_items, parse_table_fields_at_least};
use super::script::ScriptParser;

pub const DOTBIT_ACCOUNT_CELL_TYPE_ID: &str =
    "0x4f170a048198408f4f4d36bdbcddcebe7a0ae85244d3ab08fd40a80cbfc70918";
pub const DOTBIT_ACCOUNT_CELL_TYPE_ID_TESTNET: &str =
    "0x1106d9eaccde0995a7e07e80dd0ce7509f21752538dfdd1ee2526d24574846b1";
const HASH_BYTES_LEN: usize = 32;
const ACCOUNT_ID_LEN: usize = 20;
const DAS_WITNESS_HEADER_LEN: usize = 7; // "das"(3) + action_data_type(4)
const DAS_WITNESS_HEX_PREFIX: &str = "646173";
const DAS_ACCOUNT_CELL_ACTION_DATA_TYPE: [u8; 4] = [0x01, 0x00, 0x00, 0x00];
const DAS_ACTION_DATA_TYPE: [u8; 4] = [0x00, 0x00, 0x00, 0x00];

#[derive(Debug, Clone)]
pub struct ParsedDotbitAccount {
    pub account_id: Vec<u8>,
    pub account: Option<String>,
    pub type_script_hash: Vec<u8>,
    pub next_account_id: Option<Vec<u8>>,
    pub expired_at: Option<u64>,
    pub registered_at: Option<u64>,
    pub status: Option<u8>,
    pub owner_lock_hash: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct ParsedDotbitAccountOutput {
    pub output_index: i16,
    pub account: ParsedDotbitAccount,
}

/// A transaction's DAS witnesses as the one read of a `.bit` AccountCell's
/// AccountCellData needs them ([`parse_dotbit_witness_bundle`]; the read is
/// [`DotbitWitnessBundle::account_cell_data`]).
#[derive(Debug, Clone, Default)]
pub(crate) struct DotbitWitnessBundle {
    pub(crate) action: Option<String>,
    /// The bytes of the transaction's DAS AccountCellData witnesses, in their
    /// order.
    witnesses: Vec<Vec<u8>>,
    /// Every AccountCellData entity those witnesses carry (`dep`, `old`,
    /// `new`, whatever output it names), by the account id it states. Not
    /// hashed here: the read hashes only the entities of an AccountCell's own
    /// id.
    entities: HashMap<Vec<u8>, Vec<AccountCellEntityAt>>,
}

/// Where an AccountCellData entity sits: its version, its witness (in
/// [`DotbitWitnessBundle::witnesses`]) and its bytes' range there.
#[derive(Debug, Clone)]
struct AccountCellEntityAt {
    version: u32,
    witness: usize,
    range: std::ops::Range<usize>,
}

impl DotbitWitnessBundle {
    fn bytes(&self, at: &AccountCellEntityAt) -> &[u8] {
        &self.witnesses[at.witness][at.range.clone()]
    }

    /// THE one read of a `.bit` AccountCell's AccountCellData, which the bulk
    /// sync, the live path and the API's protocol evidence all take (re-sync
    /// round D, rounds 2 and 3): of the entities the transaction's DAS
    /// witnesses carry that state the cell's account id (`account_id`, from
    /// its data), the one whose bytes hash to the cell's commitment (its
    /// `data[..32]`, the account data hash the contract checks: the DAS
    /// witness parser finds an AccountCell's entity by its index and verifies
    /// `blake2b_256(entity) == data[..32]`). Its place (`dep`, `old`, `new`)
    /// and the index it names add nothing once the bytes are the committed
    /// bytes, and entities of one hash are one entity, however often they are
    /// carried. Then the entity's name must READ and hash to the id
    /// (`blake2b(name)[..20]`, the DAS definition; re-sync round E, round 2,
    /// F5: an entity whose account characters are empty or do not decode has
    /// no such name and gives no field) and the fields are read by the
    /// version's layout. `None`: no entity of the transaction is the one this
    /// cell commits to, or that entity is refused
    /// ([`Self::committed_entity_refusal`] says why), so the witnesses state
    /// nothing of THIS cell, even when another entity states its id.
    ///
    /// The index and the protocol evidence ([`read_dotbit_account_cell_data`])
    /// take one entity by this read; they could differ at two seams (re-sync
    /// round E, round 6, M2; `docs/STORE_SCHEMA.md`). (1) Widths and a
    /// record's field count (an entity whose name reads and hashes while
    /// another field has the wrong width, or a record of more than five
    /// fields, which the evidence refuses and the index reads): closed for the
    /// current DAS contracts (did-contracts 5186304b) not by the first decode,
    /// `parse_account_cell_witness` (libs/das-core/src/util.rs 988-1043; v1
    /// refused), whose `from_compatible_slice` (witness_parser.rs 368-389) is
    /// the compatible mode and admits more fields than the layout, but, on the
    /// paths the source shows, by `verify_account_witness_consistent`
    /// (libs/das-core/src/verifiers/account_cell.rs 304-454; most callers
    /// through `verify_account_cell_consistent_with_exception`, 643-665): an
    /// updated AccountCell's output must be version 4 and is re-read by
    /// `try_into_latest()` = `AccountCellDataReader::from_slice`, the strict
    /// verify (libs/das-types/rust/src/mixer.rs 337); a confirmation's new
    /// AccountCell is re-read the same way (proposal-cell-type 735-743). Not
    /// shown closed: an output AccountCell of `confirm_proposal` beyond the
    /// slices' items (proposal-cell-type 578-865 compares no count). (2) A
    /// record's `type`, `key` or `label` that is not UTF-8 (`verify_records_keys`
    /// runs at `edit_records` and pre-registration only; the Dutch-auction bid
    /// and `transfer_account`'s upgrade branch change records with no key
    /// check): the evidence answers 200 with `witnessUnreadable` saying why
    /// for an entity the index reads (`routes/asset_protocol.rs`). On mainnet
    /// at block 21,102,944 the evidence of every version of every `.bit`
    /// account reads whole (991,312 versions of 250,043 accounts;
    /// `docs/STORE_SCHEMA.md`), so neither seam has an instance there; the
    /// census compared no value with the index: one network at one block, not
    /// a guarantee. Not established: the cells earlier
    /// deployments validated.
    ///
    /// Per AccountCell output: one map lookup by the id and a blake2b of each
    /// entity of that id until one hashes to the commitment (mainnet's carry
    /// one or two distinct), then one field read and the name's blake2b.
    pub(crate) fn account_cell_data(
        &self,
        account_id: &[u8],
        data: &[u8],
    ) -> Option<DotbitWitnessAccountData> {
        let commitment = data.get(..HASH_BYTES_LEN)?;
        let at = self
            .entities
            .get(account_id)?
            .iter()
            .find(|at| ckb_hash::blake2b_256(self.bytes(at)).as_slice() == commitment)?;
        let read = parse_account_cell_entity(self.bytes(at), at.version).ok()?;
        (read.account_id == account_id).then(|| DotbitWitnessAccountData {
            name: read.name,
            registered_at: read.registered_at,
            status: read.status,
            entity: at.clone(),
        })
    }

    /// Why the one read refuses the entity this cell commits to when that
    /// entity names no account: its account characters are empty, or do not
    /// decode (the evidence's reason; re-sync round E, round 2, F5). `None`
    /// when the cell commits to no entity of the id, the entity is read, or
    /// it is refused for another reason (its fields, or a name that does not
    /// hash to the id).
    pub(crate) fn committed_entity_refusal(
        &self,
        account_id: &[u8],
        data: &[u8],
    ) -> Option<String> {
        let commitment = data.get(..HASH_BYTES_LEN)?;
        let at = self
            .entities
            .get(account_id)?
            .iter()
            .find(|at| ckb_hash::blake2b_256(self.bytes(at)).as_slice() == commitment)?;
        match parse_account_cell_entity(self.bytes(at), at.version) {
            Err(EntityRefusal::NoName(why)) => Some(format!(
                "the AccountCellData entity this cell commits to names no account: {why}"
            )),
            Ok(_) | Err(EntityRefusal::Fields | EntityRefusal::OtherName) => None,
        }
    }
}

/// What the one read ([`DotbitWitnessBundle::account_cell_data`]) takes of
/// an AccountCell from the entity it commits to: the three fields the index
/// stores, and where that entity sits, so the protocol evidence decodes the
/// same entity whole ([`read_dotbit_account_cell_data`]).
#[derive(Debug, Clone)]
pub(crate) struct DotbitWitnessAccountData {
    /// The name, which reads and hashes to the account's id.
    pub(crate) name: String,
    pub(crate) registered_at: Option<u64>,
    pub(crate) status: Option<u8>,
    entity: AccountCellEntityAt,
}

/// A `.bit` account's AccountCellData as the one read takes it, decoded whole
/// for the protocol evidence (`routes/asset_protocol.rs`). AccountCellData v1:
/// id, account, registered_at, updated_at, status, records; v2 replaces
/// updated_at by last_transfer_account_at, last_edit_manager_at,
/// last_edit_records_at; v3 appends enable_sub_account and
/// renew_sub_account_price; v4 appends approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DotbitAccountCellData {
    pub version: u32,
    /// The name, which reads and hashes to the account's id (else the entity
    /// is not read at all).
    pub account: String,
    /// As stated (0: none; the index stores `None` for 0).
    pub registered_at: u64,
    pub status: u8,
    /// v1 only.
    pub updated_at: Option<u64>,
    /// v2+.
    pub last_transfer_account_at: Option<u64>,
    pub last_edit_manager_at: Option<u64>,
    pub last_edit_records_at: Option<u64>,
    /// v3+.
    pub enable_sub_account: Option<u8>,
    pub renew_sub_account_price: Option<u64>,
    pub records: Vec<DotbitRecord>,
}

/// One record of an AccountCellData: type, key, label, value, ttl.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DotbitRecord {
    pub record_type: Vec<u8>,
    pub key: Vec<u8>,
    pub label: Vec<u8>,
    pub value: Vec<u8>,
    pub ttl: u32,
}

#[derive(Debug)]
pub(crate) struct ParsedDotbitCellData {
    pub(crate) account_id: Vec<u8>,
    pub(crate) account: Option<String>,
    pub(crate) next_account_id: Option<Vec<u8>>,
    pub(crate) expired_at: Option<u64>,
    pub(crate) registered_at: Option<u64>,
    pub(crate) status: Option<u8>,
}

pub struct DotbitParser;

impl DotbitParser {
    /// Return whether a type script is the canonical `.bit` AccountCell.
    /// `.bit Cell` is a separate identity asset with an independent lifecycle.
    pub fn is_account_cell_type_script(
        network: crate::parser::registry::Network,
        code_hash: &[u8],
        hash_type: i16,
    ) -> bool {
        crate::parser::registry::PROTOCOL_REGISTRY.is_on(
            network,
            code_hash,
            hash_type,
            crate::parser::registry::ProtocolScript::DotbitAccount,
        )
    }

    pub fn parse_account_cell(
        network: crate::parser::registry::Network,
        output: &CellOutput,
        data_hex: &str,
    ) -> Option<ParsedDotbitAccount> {
        let type_script = output.type_.as_ref()?;
        let type_code_hash = parse_hex_to_bytes(&type_script.code_hash);
        let data = parse_hex_to_bytes(data_hex);
        let parsed = Self::parse_identity_cell_data(
            network,
            &type_code_hash,
            ScriptParser::hash_type_to_i16(&type_script.hash_type),
            &data,
        )?;

        let type_script_hash = ScriptParser::compute_script_hash(type_script);
        let owner_lock_hash = ScriptParser::compute_script_hash(&output.lock);

        Some(ParsedDotbitAccount {
            account_id: parsed.account_id,
            account: parsed.account,
            type_script_hash,
            next_account_id: parsed.next_account_id,
            expired_at: parsed.expired_at,
            registered_at: parsed.registered_at,
            status: parsed.status,
            owner_lock_hash,
        })
    }

    /// The `.bit` account id an AccountCell OUTPUT's data names, by the rule
    /// the sync paths' one read takes (`protocol_cell::read_dotbit_account`
    /// over [`Self::parse_legacy_account_cell_data`]), for the API's decode of
    /// the cell's data (the cell page). `None` when the cell names no
    /// account: data shorter than `hash(32) + id(20)`, or an all-zero id (the
    /// DAS root AccountCell). The id is `data[32..52]` whatever the cell's
    /// type args ([`Self::parse_legacy_account_cell_data`]).
    pub fn parse_account_id_from_data(
        network: crate::parser::registry::Network,
        type_code_hash: &[u8],
        type_hash_type: i16,
        data: &[u8],
    ) -> Option<Vec<u8>> {
        Self::parse_identity_cell_data(network, type_code_hash, type_hash_type, data)
            .map(|parsed| parsed.account_id)
    }

    /// The DAS root AccountCell: the head of the account ring. Its data has
    /// an all-zero account id and `expired_at` = u64::MAX, so it names no
    /// account; it is protocol infrastructure, not an unparseable cell.
    pub(crate) fn is_das_root_account_cell(data: &[u8]) -> bool {
        const ID: std::ops::Range<usize> = HASH_BYTES_LEN..HASH_BYTES_LEN + ACCOUNT_ID_LEN;
        const EXPIRED_AT: std::ops::Range<usize> =
            HASH_BYTES_LEN + ACCOUNT_ID_LEN * 2..HASH_BYTES_LEN + ACCOUNT_ID_LEN * 2 + 8;
        data.len() >= EXPIRED_AT.end
            && data[ID].iter().all(|&byte| byte == 0)
            && data[EXPIRED_AT] == u64::MAX.to_le_bytes()
    }

    fn parse_identity_cell_data(
        network: crate::parser::registry::Network,
        type_code_hash: &[u8],
        type_hash_type: i16,
        data: &[u8],
    ) -> Option<ParsedDotbitCellData> {
        use crate::parser::registry::ProtocolScript;

        match crate::parser::registry::PROTOCOL_REGISTRY.protocol_on(
            network,
            type_code_hash,
            type_hash_type,
        ) {
            Some(ProtocolScript::DotbitAccount) => Self::parse_legacy_account_cell_data(data),
            _ => None,
        }
    }

    /// An AccountCell's data: `hash(32) ‖ id(20) ‖ next(20) ‖ expired_at(8) ‖
    /// account`. The account's id is `data[32..52]`, the bytes the DAS
    /// contracts bind (re-sync round E, E-add 1): das-core
    /// `data_parser::account_cell::get_id` reads them, proposal-cell-type's
    /// `is_account_correct` and `verify_witness_id` check the account's hash
    /// and the witness's id against them (dotbitHQ/did-contracts 5186304b,
    /// contracts/proposal-cell-type/src/entry.rs 1101-1150). No DAS contract
    /// reads an AccountCell's type args: the cells they check are found by
    /// code hash and hash type alone (das-core `find_cells_by_type_id`,
    /// libs/das-core/src/util.rs 93-138; `verify_cell_type_id`, entry.rs
    /// 867-888), so a cell under any args is the account its data names.
    /// `None`: data shorter than `hash + id`, or an all-zero id.
    pub(crate) fn parse_legacy_account_cell_data(data: &[u8]) -> Option<ParsedDotbitCellData> {
        let min_len = HASH_BYTES_LEN + ACCOUNT_ID_LEN;
        if data.len() < min_len {
            return None;
        }

        let account_id_from_data = &data[HASH_BYTES_LEN..HASH_BYTES_LEN + ACCOUNT_ID_LEN];
        if account_id_from_data.iter().all(|&byte| byte == 0) {
            return None;
        }
        let account_id = account_id_from_data.to_vec();

        let next_account_id = if data.len() >= HASH_BYTES_LEN + ACCOUNT_ID_LEN * 2 {
            let next_id =
                &data[HASH_BYTES_LEN + ACCOUNT_ID_LEN..HASH_BYTES_LEN + ACCOUNT_ID_LEN * 2];
            (!next_id.iter().all(|&byte| byte == 0)).then(|| next_id.to_vec())
        } else {
            None
        };

        let expired_at = if data.len() >= HASH_BYTES_LEN + ACCOUNT_ID_LEN * 2 + 8 {
            let offset = HASH_BYTES_LEN + ACCOUNT_ID_LEN * 2;
            let bytes: [u8; 8] = data[offset..offset + 8].try_into().ok()?;
            Some(u64::from_le_bytes(bytes))
        } else {
            None
        };

        Some(ParsedDotbitCellData {
            account_id,
            account: None,
            next_account_id,
            expired_at,
            registered_at: None,
            status: None,
        })
    }

    /// Extract the .bit action name from the transaction's ActionData witness.
    ///
    /// Layout: witness bytes = "das"(3) + ActionDataType(4) + ActionData(molecule table)
    /// ActionDataType 0x00000000 = ActionData witness
    /// ActionData molecule table: field[0] = Action (Bytes), field[1] = Params (Bytes)
    pub fn parse_das_action(witnesses: &[String]) -> Option<String> {
        parse_dotbit_witness_bundle(witnesses).action
    }
}

/// A transaction's DAS witnesses for the one read
/// ([`DotbitWitnessBundle::account_cell_data`]): the action, and every
/// AccountCellData entity by the account id it states, where it sits. Per
/// transaction: each DAS witness hex-decoded once and kept; per entity, its
/// DataEntity and its table read far enough for the id, no hash.
pub(crate) fn parse_dotbit_witness_bundle(witnesses: &[String]) -> DotbitWitnessBundle {
    let mut bundle = DotbitWitnessBundle::default();

    for witness in witnesses {
        if !witness_has_das_hex_prefix(witness) {
            continue;
        }
        let witness_bytes = parse_hex_to_bytes(witness);
        if witness_bytes.len() <= DAS_WITNESS_HEADER_LEN {
            continue;
        }
        if &witness_bytes[..3] != b"das" {
            continue;
        }

        let action_data_type = &witness_bytes[3..7];
        if action_data_type == DAS_ACTION_DATA_TYPE {
            if bundle.action.is_none() {
                bundle.action = parse_das_action_from_witness_bytes(&witness_bytes);
            }
        } else if action_data_type == DAS_ACCOUNT_CELL_ACTION_DATA_TYPE {
            let position = bundle.witnesses.len();
            parse_account_data_from_witness_bytes(position, &witness_bytes, &mut bundle.entities);
            bundle.witnesses.push(witness_bytes);
        }
    }

    bundle
}

fn witness_has_das_hex_prefix(witness: &str) -> bool {
    let Some(hex_body) = witness
        .strip_prefix("0x")
        .or_else(|| witness.strip_prefix("0X"))
    else {
        return false;
    };

    hex_body.len() > DAS_WITNESS_HEADER_LEN * 2
        && hex_body
            .get(..DAS_WITNESS_HEX_PREFIX.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(DAS_WITNESS_HEX_PREFIX))
}

fn parse_das_action_from_witness_bytes(witness_bytes: &[u8]) -> Option<String> {
    let fields = parse_table_fields_at_least(&witness_bytes[7..], 2)?;
    let action_bytes = parse_bytes(fields[0])?;
    let action = std::str::from_utf8(action_bytes).ok()?;
    Some(action.to_string())
}

fn parse_account_data_from_witness_bytes(
    position: usize,
    witness_bytes: &[u8],
    entities: &mut HashMap<Vec<u8>, Vec<AccountCellEntityAt>>,
) {
    let Some(data_fields) = parse_table_fields_at_least(&witness_bytes[7..], 3) else {
        return;
    };

    for data_entity_opt in data_fields {
        if data_entity_opt.is_empty() {
            continue;
        }
        let Some(data_entity_fields) = parse_table_fields_at_least(data_entity_opt, 3) else {
            continue;
        };
        if data_entity_fields[1].len() != 4 {
            continue;
        }
        let Ok(version_bytes) = <[u8; 4]>::try_from(data_entity_fields[1]) else {
            continue;
        };
        let version = u32::from_le_bytes(version_bytes);
        let Some(entity) = parse_bytes(data_entity_fields[2]) else {
            continue;
        };
        let Some(fields) = account_cell_entity_fields(entity, version) else {
            continue;
        };
        if fields[0].len() != ACCOUNT_ID_LEN {
            continue;
        }
        let start = entity.as_ptr() as usize - witness_bytes.as_ptr() as usize;
        entities
            .entry(fields[0].to_vec())
            .or_default()
            .push(AccountCellEntityAt {
                version,
                witness: position,
                range: start..start + entity.len(),
            });
    }
}

/// The fields of an AccountCellData entity of `version`: at least the
/// version's count (v4+ at least v4's).
fn account_cell_entity_fields(entity: &[u8], version: u32) -> Option<Vec<&[u8]>> {
    let min_field_count = match version {
        1 => 6,
        2 => 8,
        3 => 10,
        _ => 11, // v4+
    };
    parse_table_fields_at_least(entity, min_field_count)
}

/// The id an entity states and the three fields the index takes of it.
struct AccountCellEntityRead {
    account_id: Vec<u8>,
    name: String,
    registered_at: Option<u64>,
    status: Option<u8>,
}

/// Why an entity is not read.
enum EntityRefusal {
    /// Its table, or its id, does not read.
    Fields,
    /// Its account characters give no name: empty, or not decoding.
    NoName(&'static str),
    /// Its name does not hash to the id it states.
    OtherName,
}

/// The id an entity states and the three fields the index takes of it: the
/// name, `registered_at` (field 2, `None` for 0) and `status` (a Uint8: field
/// 4 in v1, field 6 from v2). Refused when the entity cannot be read, or its
/// name does not READ and hash to its id (R2 (a) in its strict form, re-sync
/// round E, round 2, F5: an entity with no name gives no field either).
fn parse_account_cell_entity(
    entity: &[u8],
    version: u32,
) -> std::result::Result<AccountCellEntityRead, EntityRefusal> {
    let fields = account_cell_entity_fields(entity, version).ok_or(EntityRefusal::Fields)?;
    let account_id = fields.first().ok_or(EntityRefusal::Fields)?.to_vec();
    if account_id.len() != ACCOUNT_ID_LEN {
        return Err(EntityRefusal::Fields);
    }
    let name = read_account_chars(fields.get(1).copied().ok_or(EntityRefusal::Fields)?)
        .map_err(EntityRefusal::NoName)?;
    if !names_account(&name, &account_id) {
        return Err(EntityRefusal::OtherName);
    }
    let registered_at = entity_u64(&fields, 2).filter(|value| *value != 0);
    let status = entity_u8(&fields, if version == 1 { 4 } else { 6 });
    Ok(AccountCellEntityRead {
        account_id,
        name,
        registered_at,
        status,
    })
}

/// The account id of the `.bit` account `name`: the first 20 bytes of the
/// blake2b (CKB personalization) of the name's bytes as written, `.bit`
/// included (the DAS definition; `parser/bit_cell.rs` reads a `.bit Cell`'s
/// account id so). No case is folded: a name in another case is another name.
/// The one place the id is computed from a name: the read of an entity
/// ([`names_account`]) and the site's search by name take it.
pub fn dotbit_account_id(name: &str) -> [u8; ACCOUNT_ID_LEN] {
    let hash = ckb_hash::blake2b_256(name.as_bytes());
    let mut account_id = [0u8; ACCOUNT_ID_LEN];
    account_id.copy_from_slice(&hash[..ACCOUNT_ID_LEN]);
    account_id
}

/// Whether `name` is the name of the account `account_id`
/// ([`dotbit_account_id`]).
fn names_account(name: &str, account_id: &[u8]) -> bool {
    dotbit_account_id(name).as_slice() == account_id
}

/// A Uint64 field of an entity; `None` unless it is 8 bytes.
fn entity_u64(fields: &[&[u8]], index: usize) -> Option<u64> {
    fields
        .get(index)
        .and_then(|field| <[u8; 8]>::try_from(*field).ok())
        .map(u64::from_le_bytes)
}

/// A Uint8 field of an entity; `None` unless it is 1 byte.
fn entity_u8(fields: &[&[u8]], index: usize) -> Option<u8> {
    fields
        .get(index)
        .and_then(|field| <[u8; 1]>::try_from(*field).ok())
        .map(|[byte]| byte)
}

/// The AccountCellData the AccountCell of `account_id` with `data` commits
/// to, as the one read ([`DotbitWitnessBundle::account_cell_data`]) takes it
/// from its transaction's `witnesses`, decoded whole: the protocol evidence's
/// read, so a `.bit` item's page shows one reading of its witness (re-sync
/// round D, rounds 2 and 3). `Ok(None)`: no entity of the witnesses is the
/// one the cell commits to (or it names another account). An error: the
/// entity the cell commits to names no account (its account characters are
/// empty, or do not decode: re-sync round E, round 2, F5; the index takes
/// nothing of it either), or it has a field the evidence decodes and it
/// cannot (a Uint64 of the version's layout not 8 bytes, the status not one
/// byte, a record not five fields), where the index takes none of that
/// field.
pub fn read_dotbit_account_cell_data(
    witnesses: &[String],
    account_id: &[u8],
    data: &[u8],
) -> Result<Option<DotbitAccountCellData>> {
    let bundle = parse_dotbit_witness_bundle(witnesses);
    let Some(taken) = bundle.account_cell_data(account_id, data) else {
        if let Some(why) = bundle.committed_entity_refusal(account_id, data) {
            bail!(why);
        }
        return Ok(None);
    };
    let entity = bundle.bytes(&taken.entity);
    let version = taken.entity.version;
    let fields = account_cell_entity_fields(entity, version)
        .ok_or_else(|| anyhow!("the AccountCellData entity the one read took no longer reads"))?;
    let u64_at = |index: usize| {
        entity_u64(&fields, index)
            .ok_or_else(|| anyhow!(".bit AccountCellData v{version} field {index} is not a Uint64"))
    };
    let u8_at = |index: usize| {
        entity_u8(&fields, index)
            .ok_or_else(|| anyhow!(".bit AccountCellData v{version} field {index} is not a Uint8"))
    };
    let (updated_at, last_transfer_account_at, last_edit_manager_at, last_edit_records_at) =
        if version == 1 {
            (Some(u64_at(3)?), None, None, None)
        } else {
            (None, Some(u64_at(3)?), Some(u64_at(4)?), Some(u64_at(5)?))
        };
    let (enable_sub_account, renew_sub_account_price) = if version >= 3 {
        (Some(u8_at(8)?), Some(u64_at(9)?))
    } else {
        (None, None)
    };
    let records_at = if version == 1 { 5 } else { 7 };
    let records = parse_dynvec_items(fields[records_at])
        .ok_or_else(|| anyhow!(".bit AccountCellData v{version} records do not read"))?
        .into_iter()
        .map(|record| {
            let parts = parse_table_fields_at_least(record, 5)
                .filter(|parts| parts.len() == 5)
                .ok_or_else(|| anyhow!(".bit Record field count invalid"))?;
            let bytes = |index: usize| {
                parse_bytes(parts[index])
                    .map(<[u8]>::to_vec)
                    .ok_or_else(|| anyhow!(".bit Record field {index} is not Bytes"))
            };
            Ok(DotbitRecord {
                record_type: bytes(0)?,
                key: bytes(1)?,
                label: bytes(2)?,
                value: bytes(3)?,
                ttl: <[u8; 4]>::try_from(parts[4])
                    .map(u32::from_le_bytes)
                    .map_err(|_| anyhow!(".bit Record ttl is not a Uint32"))?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Some(DotbitAccountCellData {
        version,
        account: taken.name.clone(),
        registered_at: u64_at(2)?,
        status: u8_at(if version == 1 { 4 } else { 6 })?,
        updated_at,
        last_transfer_account_at,
        last_edit_manager_at,
        last_edit_records_at,
        enable_sub_account,
        renew_sub_account_price,
        records,
    }))
}

/// An entity's name from its account characters (each an AccountChar table:
/// char_set_name Uint32, bytes Bytes), `.bit` appended. Refused, saying
/// which: characters that are empty, or that do not decode (a dynvec, table
/// or Bytes that does not read, bytes that are not UTF-8).
fn read_account_chars(account_chars: &[u8]) -> std::result::Result<String, &'static str> {
    const EMPTY: &str = "its account characters are empty";
    const UNDECODABLE: &str = "its account characters do not decode";
    let items = parse_dynvec_items(account_chars).ok_or(UNDECODABLE)?;
    let mut account = String::new();
    for item in items {
        let fields = parse_table_fields_at_least(item, 2).ok_or(UNDECODABLE)?;
        let char_bytes =
            parse_bytes(fields.get(1).copied().ok_or(UNDECODABLE)?).ok_or(UNDECODABLE)?;
        let ch = std::str::from_utf8(char_bytes).map_err(|_| UNDECODABLE)?;
        account.push_str(ch);
    }

    if account.is_empty() {
        return Err(EMPTY);
    }
    if !account.ends_with(".bit") {
        account.push_str(".bit");
    }
    Ok(account)
}

/// Real on-chain `.bit` AccountCell data, shared by the parser, activity and
/// sync tests.
#[cfg(test)]
pub(crate) mod fixtures {
    /// Mainnet AccountCell `0x85522974…3a80:0` ("metastrike.bit"): type args
    /// are EMPTY and the account id sits at `data[32..52]`.
    pub(crate) const MAINNET_ACCOUNT_CELL_DATA: &str = "0x8e9251dce982e23dbf2fbfbdf279723f624c4de0ecde0350e70b32a1cc91bae61e957e9874ee9607d3e04641a55759a1661d0d181ea3b9da44039b470df3f953ec3a12c60ec294e17a27336b000000006d657461737472696b652e626974";
    pub(crate) const MAINNET_ACCOUNT_CELL_ID: &str = "0x1e957e9874ee9607d3e04641a55759a1661d0d18";
    /// Mainnet DAS root AccountCell (tx `0x00a660fd…a87c`, output 0): all-zero
    /// account id, `next` = 0xff…ff, empty type args. It names no account.
    pub(crate) const MAINNET_ROOT_ACCOUNT_CELL_DATA: &str = "0xd58e4b5c3c1a2e5687de0bc1ed0bc2039fd8a5918092640793b765cecea083100000000000000000000000000000000000000000ffffffffffffffffffffffffffffffffffffffffffffffffffffffff1efc6340e3f0520d03a4af6f0dd9e152453482558358e5c79b92812654136d08b8b4ab3f45492a8942ba065938d5f065e29597aeb28941efe66e2c0d420d1a421748a38ee6f920076ba87f235f7c97137e4cf45be0af58b5f55355bc0996e7d0";

    /// AccountCell data in the mainnet layout: witness hash (32, zeros here) +
    /// account id (20) + next id (20) + expired_at (u64 LE). Hex, `0x`-prefixed.
    pub(crate) fn account_cell_data(
        account_id: [u8; 20],
        next: [u8; 20],
        expired_at: u64,
    ) -> String {
        let mut data = vec![0u8; 32];
        data.extend_from_slice(&account_id);
        data.extend_from_slice(&next);
        data.extend_from_slice(&expired_at.to_le_bytes());
        format!("0x{}", hex::encode(data))
    }

    /// A DAS `ActionData` witness: `"das"` + type `0x00000000` + the molecule
    /// table `{ action: Bytes, params: Bytes }` with empty params.
    pub(crate) fn das_action_witness(action: &str) -> String {
        let bytes = |payload: &[u8]| {
            let mut out = (payload.len() as u32).to_le_bytes().to_vec();
            out.extend_from_slice(payload);
            out
        };
        let fields = [bytes(action.as_bytes()), bytes(&[])];
        let header = 4 + 4 * fields.len();
        let total = header + fields.iter().map(Vec::len).sum::<usize>();
        let mut table = (total as u32).to_le_bytes().to_vec();
        let mut offset = header as u32;
        for field in &fields {
            table.extend_from_slice(&offset.to_le_bytes());
            offset += field.len() as u32;
        }
        for field in &fields {
            table.extend_from_slice(field);
        }
        let mut witness = b"das".to_vec();
        witness.extend_from_slice(&[0, 0, 0, 0]);
        witness.extend_from_slice(&table);
        format!("0x{}", hex::encode(witness))
    }

    #[test]
    fn das_action_witness_fixture_parses_back_to_its_action() {
        assert_eq!(
            super::DotbitParser::parse_das_action(&[das_action_witness("renew_account")])
                .as_deref(),
            Some("renew_account")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::test_helpers::create_lock_script;
    use crate::rpc::{CellDep, CellInput, CellOutput, OutPoint, Script, TransactionView};

    fn create_account_cell_type_script_with_args(args: &[u8]) -> Script {
        Script {
            code_hash: DOTBIT_ACCOUNT_CELL_TYPE_ID.to_string(),
            hash_type: "type".to_string(),
            args: format!("0x{}", hex::encode(args)),
        }
    }

    fn create_account_cell_data(
        account_id: &[u8; 20],
        next_account_id: Option<&[u8; 20]>,
        expired_at: Option<u64>,
    ) -> Vec<u8> {
        let mut data = vec![0u8; 32];

        data.extend_from_slice(account_id);

        if let Some(next_id) = next_account_id {
            data.extend_from_slice(next_id);
        } else {
            data.extend_from_slice(&[0u8; 20]);
        }

        if let Some(exp) = expired_at {
            data.extend_from_slice(&exp.to_le_bytes());
        }

        data
    }

    fn encode_molecule_table(fields: &[Vec<u8>]) -> Vec<u8> {
        let header_size = 4 + fields.len() * 4;
        let total_size: usize = header_size + fields.iter().map(|f| f.len()).sum::<usize>();
        let mut out = Vec::with_capacity(total_size);
        out.extend_from_slice(&(total_size as u32).to_le_bytes());
        let mut offset = header_size as u32;
        for field in fields {
            out.extend_from_slice(&offset.to_le_bytes());
            offset += field.len() as u32;
        }
        for field in fields {
            out.extend_from_slice(field);
        }
        out
    }

    fn encode_molecule_bytes(payload: &[u8]) -> Vec<u8> {
        let total_size = 4 + payload.len();
        let mut out = Vec::with_capacity(total_size);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(payload);
        out
    }

    fn encode_molecule_dynvec(items: &[Vec<u8>]) -> Vec<u8> {
        if items.is_empty() {
            return 4u32.to_le_bytes().to_vec();
        }
        let header_size = 4 + items.len() * 4;
        let total_size: usize = header_size + items.iter().map(|item| item.len()).sum::<usize>();
        let mut out = Vec::with_capacity(total_size);
        out.extend_from_slice(&(total_size as u32).to_le_bytes());

        let mut offset = header_size as u32;
        for item in items {
            out.extend_from_slice(&offset.to_le_bytes());
            offset += item.len() as u32;
        }
        for item in items {
            out.extend_from_slice(item);
        }
        out
    }

    fn encode_dotbit_account_cell_witness(account_id: &[u8; 20], account: &str) -> String {
        let mut account_items = Vec::new();
        let account_without_suffix = account.strip_suffix(".bit").unwrap_or(account);
        for ch in account_without_suffix.chars() {
            let char_table = encode_molecule_table(&[
                2u32.to_le_bytes().to_vec(), // En
                encode_molecule_bytes(ch.to_string().as_bytes()),
            ]);
            account_items.push(char_table);
        }
        let account_chars = encode_molecule_dynvec(&account_items);
        let records_empty = encode_molecule_dynvec(&[]);

        // AccountCellDataV3 entity
        let entity = encode_molecule_table(&[
            account_id.to_vec(), // id
            account_chars,       // account
            0u64.to_le_bytes().to_vec(),
            0u64.to_le_bytes().to_vec(),
            0u64.to_le_bytes().to_vec(),
            0u64.to_le_bytes().to_vec(),
            vec![0], // status
            records_empty,
            vec![0], // enable_sub_account
            0u64.to_le_bytes().to_vec(),
        ]);

        let data_entity = encode_molecule_table(&[
            0u32.to_le_bytes().to_vec(), // index
            3u32.to_le_bytes().to_vec(), // version v3
            encode_molecule_bytes(&entity),
        ]);

        let data = encode_molecule_table(&[
            Vec::new(),  // dep
            Vec::new(),  // old
            data_entity, // new
        ]);

        let mut witness = Vec::new();
        witness.extend_from_slice(b"das");
        witness.extend_from_slice(&DAS_ACCOUNT_CELL_ACTION_DATA_TYPE);
        witness.extend_from_slice(&data);
        format!("0x{}", hex::encode(witness))
    }

    fn encode_dotbit_account_cell_witness_v2(account_id: &[u8; 20], account: &str) -> String {
        let mut account_items = Vec::new();
        let account_without_suffix = account.strip_suffix(".bit").unwrap_or(account);
        for ch in account_without_suffix.chars() {
            let char_table = encode_molecule_table(&[
                2u32.to_le_bytes().to_vec(), // En
                encode_molecule_bytes(ch.to_string().as_bytes()),
            ]);
            account_items.push(char_table);
        }
        let account_chars = encode_molecule_dynvec(&account_items);
        let records_empty = encode_molecule_dynvec(&[]);

        // AccountCellDataV2 entity
        let entity = encode_molecule_table(&[
            account_id.to_vec(), // id
            account_chars,       // account
            0u64.to_le_bytes().to_vec(),
            0u64.to_le_bytes().to_vec(),
            0u64.to_le_bytes().to_vec(),
            0u64.to_le_bytes().to_vec(),
            vec![0], // status
            records_empty,
        ]);

        let data_entity = encode_molecule_table(&[
            0u32.to_le_bytes().to_vec(), // index
            2u32.to_le_bytes().to_vec(), // version v2
            encode_molecule_bytes(&entity),
        ]);

        let data = encode_molecule_table(&[
            Vec::new(),  // dep
            Vec::new(),  // old
            data_entity, // new
        ]);

        let mut witness = Vec::new();
        witness.extend_from_slice(b"das");
        witness.extend_from_slice(&DAS_ACCOUNT_CELL_ACTION_DATA_TYPE);
        witness.extend_from_slice(&data);
        format!("0x{}", hex::encode(witness))
    }

    fn create_dotbit_tx(account_id: &[u8; 20], include_witness: bool) -> TransactionView {
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_account_cell_type_script_with_args(account_id)),
        };
        let mut data = create_account_cell_data(account_id, None, None);
        let witnesses = if include_witness {
            let witness = encode_dotbit_account_cell_witness(account_id, "alice.bit");
            // The cell commits to its witness's entity (round 3: the read is
            // the entity a cell commits to).
            data = committing(data, &witness);
            vec![witness]
        } else {
            Vec::new()
        };
        let data_hex = format!("0x{}", hex::encode(data));

        TransactionView {
            hash: "0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
            version: "0x0".to_string(),
            cell_deps: Vec::<CellDep>::new(),
            header_deps: Vec::new(),
            inputs: vec![CellInput {
                since: "0x0".to_string(),
                previous_output: OutPoint {
                    tx_hash: "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
                        .to_string(),
                    index: "0x0".to_string(),
                },
            }],
            outputs: vec![output],
            outputs_data: vec![data_hex],
            witnesses,
        }
    }

    #[test]
    fn test_is_account_cell_type_script() {
        let network = crate::parser::registry::Network::Mainnet;
        let hash = parse_hex_to_bytes(DOTBIT_ACCOUNT_CELL_TYPE_ID);
        assert!(DotbitParser::is_account_cell_type_script(network, &hash, 1));

        let other = parse_hex_to_bytes(
            "0x0000000000000000000000000000000000000000000000000000000000000000",
        );
        assert!(!DotbitParser::is_account_cell_type_script(
            network, &other, 1
        ));
    }

    #[test]
    fn detects_testnet_bit_account() {
        let network = crate::parser::registry::Network::Testnet;
        let t = crate::rpc::parse_hex_to_bytes(
            "0x1106d9eaccde0995a7e07e80dd0ce7509f21752538dfdd1ee2526d24574846b1",
        );
        assert!(DotbitParser::is_account_cell_type_script(network, &t, 1));
    }

    #[test]
    fn test_parse_account_cell_basic() {
        let network = crate::parser::registry::Network::Mainnet;
        let account_id: [u8; 20] = [0xab; 20];
        let next_account_id: [u8; 20] = [0xcd; 20];
        let expired_at = 1735689600u64;

        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_account_cell_type_script_with_args(&account_id)),
        };

        let data = create_account_cell_data(&account_id, Some(&next_account_id), Some(expired_at));
        let data_hex = format!("0x{}", hex::encode(&data));

        let result = DotbitParser::parse_account_cell(network, &output, &data_hex);
        assert!(result.is_some());

        let parsed = result.unwrap();
        assert_eq!(parsed.account_id, account_id.to_vec());
        assert!(parsed.account.is_none());
        assert_eq!(parsed.next_account_id, Some(next_account_id.to_vec()));
        assert_eq!(parsed.expired_at, Some(expired_at));
    }

    #[test]
    fn test_parse_account_cell_no_next() {
        let network = crate::parser::registry::Network::Mainnet;
        let account_id: [u8; 20] = [0xab; 20];
        let expired_at = 1735689600u64;

        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_account_cell_type_script_with_args(&account_id)),
        };

        let data = create_account_cell_data(&account_id, None, Some(expired_at));
        let data_hex = format!("0x{}", hex::encode(&data));

        let result = DotbitParser::parse_account_cell(network, &output, &data_hex);
        assert!(result.is_some());

        let parsed = result.unwrap();
        assert_eq!(parsed.account_id, account_id.to_vec());
        assert!(parsed.account.is_none());
        assert!(parsed.next_account_id.is_none());
    }

    /// RE-PINNED (re-sync round E, E-add 1; was
    /// `test_parse_account_cell_uses_type_args_account_id_when_data_is_placeholder`,
    /// which took the args' id): the DAS contracts bind `data[32..52]` as the
    /// account's id and never read an AccountCell's type args, so a cell
    /// whose data id is zero names no account, whatever its args.
    #[test]
    fn test_parse_account_cell_takes_no_id_from_type_args_when_data_is_placeholder() {
        let network = crate::parser::registry::Network::Mainnet;
        let account_id_from_args: [u8; 20] = [0x44; 20];
        let placeholder_data_account_id: [u8; 20] = [0x00; 20];

        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_account_cell_type_script_with_args(
                &account_id_from_args,
            )),
        };

        let data = create_account_cell_data(&placeholder_data_account_id, None, None);
        let data_hex = format!("0x{}", hex::encode(&data));

        let result = DotbitParser::parse_account_cell(network, &output, &data_hex);
        assert!(result.is_none(), "{result:?}");
    }

    use super::fixtures::*;

    /// The live path's read of `tx`: `sync::batch::live_protocol_outputs`
    /// over the production parse of its outputs (`CellParser::parse_outputs`),
    /// which reads each AccountCell by `protocol_cell::read_dotbit_account`,
    /// the bulk sync's read. Each account by output index, and the outputs it
    /// reads as no account (re-sync round E, round 2, F4: the tests that went
    /// through the dead `parse_account_outputs` read through it).
    fn live_read(
        tx: &TransactionView,
    ) -> (
        Vec<(usize, crate::parser::protocol_cell::DotbitProtocolFacts)>,
        Vec<i16>,
    ) {
        let read = crate::sync::live_protocol_outputs(
            &live_tx_data(tx),
            1,
            crate::parser::registry::Network::Mainnet,
        )
        .expect("the live read");
        let unread = read.unread_output_indices_for_test();
        let accounts = read
            .items
            .into_iter()
            .enumerate()
            .filter_map(|(index, facts)| match facts {
                Some(crate::parser::protocol_cell::CellProtocolFacts::Dotbit(account)) => {
                    Some((index, account))
                }
                _ => None,
            })
            .collect();
        (accounts, unread)
    }

    /// `tx` as the live parser stage builds it (`CellParser::parse_outputs`).
    fn live_tx_data(tx: &TransactionView) -> crate::sync::types::TxData {
        let cells = crate::parser::cell::CellParser::parse_outputs(tx).expect("outputs");
        crate::sync::types::TxData {
            hash: parse_hex_to_bytes(&tx.hash).try_into().expect("32 bytes"),
            block_number: 1,
            tx_index: 1,
            inputs_count: i16::try_from(tx.inputs.len()).unwrap(),
            outputs_count: i16::try_from(cells.len()).unwrap(),
            is_cellbase: false,
            inputs: Vec::new(),
            cells,
            witnesses: tx.witnesses.clone(),
            total_input_capacity: 0,
            total_output_capacity: 0,
            fee: 0,
            tx_size: 0,
            cycles: None,
            timestamp: Default::default(),
            semantic_tags: 0,
        }
    }

    /// The one read of a parsed AccountCell (`protocol_cell::read_protocol_cell`
    /// over its bytes, as both sync paths call it), with no DAS witness.
    fn read_parsed_account(
        cell: &crate::parser::cell::ParsedCell,
    ) -> crate::parser::protocol_cell::ProtocolCellRead {
        crate::parser::protocol_cell::read_protocol_cell(
            crate::parser::protocol_cell::ProtocolCellBytes::of_parsed(cell).expect("typed"),
            crate::sync::CellSemanticTag::Dotbit,
            crate::parser::registry::Network::Mainnet,
            &DotbitWitnessBundle::default(),
            None,
        )
    }

    #[test]
    fn test_account_id_of_real_mainnet_account_cell_comes_from_data_with_empty_args() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = crate::rpc::parse_hex_to_bytes(DOTBIT_ACCOUNT_CELL_TYPE_ID);
        let data = crate::rpc::parse_hex_to_bytes(MAINNET_ACCOUNT_CELL_DATA);
        let id = crate::rpc::parse_hex_to_bytes(MAINNET_ACCOUNT_CELL_ID);

        assert_eq!(
            DotbitParser::parse_account_id_from_data(network, &code_hash, 1, &data),
            Some(id)
        );
    }

    /// The type args never stand in for a missing id: mainnet args are empty,
    /// and an input without its indexed id names no account.
    ///
    /// RE-PINNED (re-sync round E, E-add 1): the id reader takes no type args
    /// (no DAS contract reads them), so the cell with 20 non-zero bytes of
    /// args and no data goes through the read that sees its type script.
    #[test]
    fn test_account_id_never_comes_from_type_args_alone() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = crate::rpc::parse_hex_to_bytes(DOTBIT_ACCOUNT_CELL_TYPE_ID);
        let args = [0x2d; 20];
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_account_cell_type_script_with_args(&args)),
        };
        assert!(DotbitParser::parse_account_cell(network, &output, "0x").is_none());
        assert_eq!(
            DotbitParser::parse_account_id_from_data(network, &code_hash, 1, &[]),
            None
        );
    }

    /// The DAS root AccountCell and too-short data name no account, exactly as
    /// identity materialization skips them; 20 bytes of OUTPUT data are data,
    /// not an already-resolved id.
    #[test]
    fn test_root_and_short_account_cells_name_no_account() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = crate::rpc::parse_hex_to_bytes(DOTBIT_ACCOUNT_CELL_TYPE_ID);
        let root = crate::rpc::parse_hex_to_bytes(MAINNET_ROOT_ACCOUNT_CELL_DATA);
        assert_eq!(root.len(), 176);
        assert_eq!(
            DotbitParser::parse_account_id_from_data(network, &code_hash, 1, &root),
            None
        );
        assert_eq!(
            DotbitParser::parse_account_id_from_data(network, &code_hash, 1, &[0xAA; 20]),
            None
        );
        assert_eq!(
            DotbitParser::parse_account_id_from_data(network, &code_hash, 1, &[0xAA; 51]),
            None
        );
    }

    #[test]
    fn test_parse_account_cell_falls_back_to_data_account_id_when_type_args_missing() {
        let network = crate::parser::registry::Network::Mainnet;
        let account_id_from_data: [u8; 20] = [0x55; 20];

        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_account_cell_type_script_with_args(&[])),
        };

        let data = create_account_cell_data(&account_id_from_data, None, None);
        let data_hex = format!("0x{}", hex::encode(&data));

        let result = DotbitParser::parse_account_cell(network, &output, &data_hex);
        assert!(result.is_some());
        let parsed = result.unwrap();
        assert_eq!(parsed.account_id, account_id_from_data.to_vec());
    }

    #[test]
    fn test_parse_account_cell_no_type() {
        let network = crate::parser::registry::Network::Mainnet;
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: None,
        };

        let result = DotbitParser::parse_account_cell(network, &output, "0x");
        assert!(result.is_none());
    }

    #[test]
    fn test_parse_account_cell_wrong_type() {
        let network = crate::parser::registry::Network::Mainnet;
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(Script {
                code_hash: "0x0000000000000000000000000000000000000000000000000000000000000000"
                    .to_string(),
                hash_type: "type".to_string(),
                args: "0x".to_string(),
            }),
        };

        let result = DotbitParser::parse_account_cell(network, &output, "0x");
        assert!(result.is_none());
    }

    #[test]
    fn test_parse_account_cell_data_too_short() {
        let network = crate::parser::registry::Network::Mainnet;
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_account_cell_type_script_with_args(&[0x11; 20])),
        };

        let short_data = vec![0u8; 40];
        let data_hex = format!("0x{}", hex::encode(&short_data));

        let result = DotbitParser::parse_account_cell(network, &output, &data_hex);
        assert!(result.is_none());
    }

    #[test]
    fn test_account_read_extracts_human_readable_name_from_witness() {
        let account_id = account_id_of("alice.bit"); // the DAS id of the name the witness states (R2 (a))
        let tx = create_dotbit_tx(&account_id, true);

        let (accounts, _) = live_read(&tx);
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].0, 0);
        assert_eq!(accounts[0].1.account_id, account_id);
        assert_eq!(accounts[0].1.account.as_deref(), Some("alice.bit"));
    }

    #[test]
    fn test_account_read_of_a_parsed_cell_matches_the_raw_path() {
        let network = crate::parser::registry::Network::Mainnet;
        let account_id = [0x19u8; 20];
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_account_cell_type_script_with_args(&account_id)),
        };
        let data_hex = format!(
            "0x{}",
            hex::encode(create_account_cell_data(
                &account_id,
                None,
                Some(1735689600)
            ))
        );
        let parsed_cell =
            crate::parser::cell::CellParser::parse_output(&output, &data_hex).expect("parsed cell");

        let raw = DotbitParser::parse_account_cell(network, &output, &data_hex).expect("raw");
        let crate::parser::protocol_cell::ProtocolCellRead::Item(
            crate::parser::protocol_cell::CellProtocolFacts::Dotbit(read),
        ) = read_parsed_account(&parsed_cell)
        else {
            panic!("an account")
        };

        assert_eq!(read.account_id.to_vec(), raw.account_id);
        assert_eq!(
            read.next_account_id.map(|id| id.to_vec()),
            raw.next_account_id
        );
        assert_eq!(read.expired_at, raw.expired_at);
        // The type script hash and the owner on what the live read builds
        // (`live_protocol_outputs`; re-sync round E, round 4, J4: F4 compared
        // them on the parsed cell).
        let tx = TransactionView {
            hash: format!("0x{}", "ab".repeat(32)),
            version: "0x0".to_string(),
            cell_deps: Vec::<CellDep>::new(),
            header_deps: Vec::new(),
            inputs: Vec::new(),
            outputs: vec![output],
            outputs_data: vec![data_hex],
            witnesses: Vec::new(),
        };
        let live = crate::sync::live_protocol_outputs(&live_tx_data(&tx), 1, network)
            .expect("the live read");
        let built = &live.dotbit_accounts_for_test()[0].account;
        assert_eq!(built.account_id, raw.account_id);
        assert_eq!(built.type_script_hash, raw.type_script_hash);
        assert_eq!(built.owner_lock_hash, raw.owner_lock_hash);
        assert_eq!(built.next_account_id, raw.next_account_id);
        assert_eq!(built.expired_at, raw.expired_at);
    }

    /// An AccountCell whose data names an account is a `.bit` identity even
    /// when the DAS witness does not carry its name: the activity builder
    /// counts it from the data alone, so the partition must index it too, or
    /// its consumption could never be counted back (round-2 review #3). The
    /// name is simply unknown.
    #[test]
    fn test_account_read_indexes_an_account_whose_name_the_witness_lacks() {
        let account_id = [0x22u8; 20];
        let tx = create_dotbit_tx(&account_id, false);

        let (accounts, unindexed) = live_read(&tx);
        assert!(unindexed.is_empty());
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].1.account_id, account_id);
        assert_eq!(accounts[0].1.account, None);
    }

    /// Every AccountCell output is either an indexed account or reported as
    /// unindexed — exactly the cells whose data names no account (the root
    /// AccountCell) — and the partition agrees, output by output, with the id
    /// the activity builder reads from the same data. Other outputs are
    /// neither.
    #[test]
    fn test_account_read_partition_is_the_activity_identity_rule() {
        let network = crate::parser::registry::Network::Mainnet;
        let account_id = [0x23u8; 20];
        let mut tx = create_dotbit_tx(&account_id, true);
        let mut root = tx.outputs[0].clone();
        root.type_ = Some(Script {
            code_hash: DOTBIT_ACCOUNT_CELL_TYPE_ID.to_string(),
            hash_type: "type".to_string(),
            args: "0x".to_string(),
        });
        tx.outputs.push(root.clone());
        tx.outputs_data
            .push(super::fixtures::MAINNET_ROOT_ACCOUNT_CELL_DATA.to_string());
        let mut plain = tx.outputs[0].clone();
        plain.type_ = None;
        tx.outputs.push(plain);
        tx.outputs_data.push("0x".to_string());
        let mut nameless = tx.outputs[0].clone();
        nameless.type_ = Some(create_account_cell_type_script_with_args(&[0x24; 20]));
        tx.outputs.push(nameless);
        tx.outputs_data.push(format!(
            "0x{}",
            hex::encode(create_account_cell_data(&[0x24; 20], None, None))
        ));
        tx.outputs.push(root);
        tx.outputs_data
            .push(format!("0x{}", hex::encode([0xAA; 51])));

        let (accounts, unindexed) = live_read(&tx);
        assert_eq!(
            accounts.iter().map(|(index, _)| *index).collect::<Vec<_>>(),
            vec![0, 3]
        );
        assert_eq!(unindexed, vec![1, 4]);

        for (index, (output, data_hex)) in tx.outputs.iter().zip(&tx.outputs_data).enumerate() {
            let Some(type_script) = output.type_.as_ref() else {
                continue;
            };
            let from_data = DotbitParser::parse_account_id_from_data(
                network,
                &parse_hex_to_bytes(&type_script.code_hash),
                1,
                &parse_hex_to_bytes(data_hex),
            );
            let partitioned = accounts
                .iter()
                .find(|(output, _)| *output == index)
                .map(|(_, account)| account.account_id.to_vec());
            assert_eq!(from_data, partitioned, "output {index}");
        }
    }

    /// RE-PINNED (re-sync round E, E-add 1; was
    /// `test_parse_accounts_resolves_account_id_from_type_args`, whose cell
    /// carried the id in its args and a zero id in its data): the account's
    /// id is the data's, the bytes the DAS contracts bind; 20 non-zero bytes
    /// of type args naming another account change nothing.
    #[test]
    fn test_account_read_takes_the_account_id_from_data_not_type_args() {
        let account_id = account_id_of("alice.bit"); // the DAS id of the name the witness states (R2 (a))
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_account_cell_type_script_with_args(&[0x44; 20])),
        };
        let witness = encode_dotbit_account_cell_witness(&account_id, "alice.bit");
        // The cell commits to its witness's entity (round 3).
        let data_hex = format!(
            "0x{}",
            hex::encode(committing(
                create_account_cell_data(&account_id, None, None),
                &witness
            ))
        );

        let tx = TransactionView {
            hash: "0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
            version: "0x0".to_string(),
            cell_deps: Vec::<CellDep>::new(),
            header_deps: Vec::new(),
            inputs: vec![CellInput {
                since: "0x0".to_string(),
                previous_output: OutPoint {
                    tx_hash: "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
                        .to_string(),
                    index: "0x0".to_string(),
                },
            }],
            outputs: vec![output],
            outputs_data: vec![data_hex],
            witnesses: vec![encode_dotbit_account_cell_witness(&account_id, "alice.bit")],
        };

        let (accounts, _) = live_read(&tx);
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].0, 0);
        assert_eq!(accounts[0].1.account_id, account_id);
        assert_eq!(accounts[0].1.account.as_deref(), Some("alice.bit"));
    }

    /// RE-PINNED (re-sync round E, E-add 1): the account's id is in the
    /// cell's data, where the DAS contracts bind it (it was in the type args,
    /// with a zero data id, which names no account).
    #[test]
    fn test_account_read_preserves_original_output_index() {
        let account_id = [0x44u8; 20];
        let dotbit_output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_account_cell_type_script_with_args(&[])),
        };
        let dotbit_data_hex = format!(
            "0x{}",
            hex::encode(create_account_cell_data(&account_id, None, None))
        );

        let other_output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: None,
        };

        let tx = TransactionView {
            hash: "0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
            version: "0x0".to_string(),
            cell_deps: Vec::<CellDep>::new(),
            header_deps: Vec::new(),
            inputs: vec![CellInput {
                since: "0x0".to_string(),
                previous_output: OutPoint {
                    tx_hash: "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
                        .to_string(),
                    index: "0x0".to_string(),
                },
            }],
            outputs: vec![other_output, dotbit_output],
            outputs_data: vec!["0x".to_string(), dotbit_data_hex],
            witnesses: vec![encode_dotbit_account_cell_witness(&account_id, "alice.bit")],
        };

        let (accounts, _) = live_read(&tx);
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].0, 1);
        assert_eq!(accounts[0].1.account_id, account_id);
    }

    #[test]
    fn test_parse_dotbit_witness_bundle_supports_v2_bytes_fixvec() {
        let account_id = account_id_of("smartest.bit"); // the DAS id of the name the witness states (R2 (a))
        let witness = encode_dotbit_account_cell_witness_v2(&account_id, "smartest.bit");
        let result = parse_dotbit_witness_bundle(std::slice::from_ref(&witness));

        // Read for the cell that commits to the witness's entity (round 3).
        let data = result
            .account_cell_data(&account_id, &data_committing_to(&account_id, &witness))
            .expect("should find account");
        assert_eq!(data.name, "smartest.bit");
    }

    #[test]
    fn test_parse_dotbit_witness_bundle_extracts_account_data_and_action_once() {
        let account_id = account_id_of("alice.bit"); // the DAS id of the name the witness states (R2 (a))
        let account_witness = encode_dotbit_account_cell_witness(&account_id, "alice.bit");
        let action_witness = encode_das_action_witness("transfer_account");

        let data = data_committing_to(&account_id, &account_witness);
        let bundle = parse_dotbit_witness_bundle(&[account_witness, action_witness]);

        assert_eq!(bundle.action.as_deref(), Some("transfer_account"));
        // Read for the cell that commits to the witness's entity (round 3).
        let account = bundle
            .account_cell_data(&account_id, &data)
            .expect("account bundle entry");
        assert_eq!(account.name, "alice.bit");
    }

    /// A `.bit` account's id is the first 20 bytes of the blake2b (CKB
    /// personalization) of its name, `.bit` included: the DAS definition, as
    /// `parser/bit_cell.rs` (`parse_data`, `account_id`) and verify's
    /// `dotbit_account_id` state it.
    fn account_id_of(account: &str) -> [u8; 20] {
        ckb_hash::blake2b_256(account.as_bytes())[..20]
            .try_into()
            .unwrap()
    }

    /// The one computation of an account id from a name gives the ids mainnet
    /// holds: `metastrike.bit`'s AccountCell states
    /// [`fixtures::MAINNET_ACCOUNT_CELL_ID`] at `data[32..52]`, and the
    /// identity row of `21523.bit` (read from the mainnet store, 2026-11-27)
    /// is keyed `0x0000006c…fdc6`. The name's bytes as written: another case
    /// is another id.
    #[test]
    fn dotbit_account_id_is_the_id_mainnet_states_for_the_name() {
        assert_eq!(
            format!("0x{}", hex::encode(dotbit_account_id("metastrike.bit"))),
            fixtures::MAINNET_ACCOUNT_CELL_ID
        );
        assert_eq!(
            hex::encode(dotbit_account_id("21523.bit")),
            "0000006c18b43833ffdfbdd5aba20c28c9affdc6"
        );
        assert_ne!(
            dotbit_account_id("MetaStrike.bit"),
            dotbit_account_id("metastrike.bit")
        );
        assert!(names_account(
            "metastrike.bit",
            &dotbit_account_id("metastrike.bit")
        ));
        assert!(!names_account(
            "metastrike.bit",
            &dotbit_account_id("21523.bit")
        ));
    }

    /// The AccountCellData entity a DAS witness built here holds as its
    /// `new` DataEntity.
    fn new_entity(witness: &str) -> Vec<u8> {
        let bytes = parse_hex_to_bytes(witness);
        let data = parse_table_fields_at_least(&bytes[7..], 3).unwrap();
        let entity = parse_table_fields_at_least(data[2], 3).unwrap();
        parse_bytes(entity[2]).unwrap().to_vec()
    }

    /// `data` (an AccountCell's) with its account data hash, its first 32
    /// bytes, committing to `witness`'s `new` entity.
    fn committing(mut data: Vec<u8>, witness: &str) -> Vec<u8> {
        data[..32].copy_from_slice(&ckb_hash::blake2b_256(new_entity(witness)));
        data
    }

    /// An AccountCell's data committing to `witness`'s `new` entity: its
    /// account data hash (`blake2b_256` of the entity), the id, no next id,
    /// no expiry.
    fn data_committing_to(account_id: &[u8; 20], witness: &str) -> Vec<u8> {
        let mut data = ckb_hash::blake2b_256(new_entity(witness)).to_vec();
        data.extend_from_slice(account_id);
        data.extend_from_slice(&[0u8; 20]);
        data
    }

    /// Re-sync round D, round 2, R2 (a): an AccountCellData entity whose name
    /// does not hash to its id states no account's data (a name that does not
    /// hash to the id is not this account's name). RED at 8f719f77: the
    /// bundle took `alice.bit` for the id `0x1111…` and `bob.bit` for
    /// `alice.bit`'s id. Re-pinned in round 3 (the read is the entity the cell
    /// commits to): the cell committing to the misnamed entity reads nothing,
    /// and the cell committing to the well-named one beside it reads it (it
    /// was "an earlier entity of the id that reads stays").
    #[test]
    fn an_entity_whose_name_does_not_hash_to_its_id_is_not_read() {
        let alice = account_id_of("alice.bit");
        let name = |witnesses: &[String], id: &[u8; 20], committed: &str| {
            parse_dotbit_witness_bundle(witnesses)
                .account_cell_data(id, &data_committing_to(id, committed))
                .map(|data| Some(data.name))
        };
        let alices = encode_dotbit_account_cell_witness(&alice, "alice.bit");
        assert_eq!(
            name(std::slice::from_ref(&alices), &alice, &alices),
            Some(Some("alice.bit".to_string()))
        );
        let other = [0x11u8; 20];
        let misnamed = encode_dotbit_account_cell_witness(&other, "alice.bit");
        assert_eq!(
            name(std::slice::from_ref(&misnamed), &other, &misnamed),
            None,
            "alice.bit is not the name of 0x1111…"
        );
        let bobs = encode_dotbit_account_cell_witness(&alice, "bob.bit");
        let both = [alices.clone(), bobs.clone()];
        assert_eq!(
            name(&both, &alice, &bobs),
            None,
            "bob.bit is not the name of alice.bit's id"
        );
        assert_eq!(
            name(&both, &alice, &alices),
            Some(Some("alice.bit".to_string()))
        );
    }

    /// R2: the one read takes a v1 entity's status where AccountCellData v1
    /// holds it (id, account, registered_at, updated_at, status, records:
    /// field 4), as the API's evidence read it; it took none from a v1 entity.
    #[test]
    fn a_v1_entity_states_its_status_at_field_4() {
        let alice = account_id_of("alice.bit");
        let chars = encode_molecule_dynvec(&[encode_molecule_table(&[
            2u32.to_le_bytes().to_vec(),
            encode_molecule_bytes(b"alice"),
        ])]);
        let entity = encode_molecule_table(&[
            alice.to_vec(),
            chars,
            7u64.to_le_bytes().to_vec(),
            8u64.to_le_bytes().to_vec(),
            vec![3],
            encode_molecule_dynvec(&[]),
        ]);
        let data = encode_molecule_table(&[
            Vec::new(),
            Vec::new(),
            encode_molecule_table(&[
                0u32.to_le_bytes().to_vec(),
                1u32.to_le_bytes().to_vec(),
                encode_molecule_bytes(&entity),
            ]),
        ]);
        let mut witness = b"das".to_vec();
        witness.extend_from_slice(&DAS_ACCOUNT_CELL_ACTION_DATA_TYPE);
        witness.extend_from_slice(&data);
        let witnesses = [format!("0x{}", hex::encode(witness))];
        let data = data_committing_to(&alice, &witnesses[0]);
        let bundle = parse_dotbit_witness_bundle(&witnesses);
        let read = bundle.account_cell_data(&alice, &data).expect("alice.bit");
        assert_eq!(
            (Some(read.name.as_str()), read.registered_at, read.status),
            (Some("alice.bit"), Some(7), Some(3))
        );
        let whole = read_dotbit_account_cell_data(&witnesses, &alice, &data)
            .unwrap()
            .expect("the entity the read took");
        assert_eq!(whole.version, 1);
        assert_eq!(whole.updated_at, Some(8));
        assert_eq!((whole.registered_at, whole.status), (7, 3));
        assert_eq!(whole.last_transfer_account_at, None);
        assert!(whole.records.is_empty());
    }

    #[test]
    fn test_parse_dotbit_witness_bundle_handles_non_das_witnesses() {
        let bundle = parse_dotbit_witness_bundle(&["0xaabbccdd".to_string()]);

        assert!(bundle.action.is_none());
        assert!(bundle.entities.is_empty());
    }

    /// The predicate `parse_dotbit_witness_bundle` passes over a witness by.
    /// (This test and the next are named for `may_contain_das_witness`, its
    /// any-of-these wrapper, which only the bulk test seams' facts builder
    /// called: lane "bulk seams" removed both, and the tests hold the
    /// predicate itself.)
    #[test]
    fn test_may_contain_das_witness_detects_das_headers_without_full_decode() {
        let account_id = [0x33u8; 20];
        let account_witness = encode_dotbit_account_cell_witness(&account_id, "alice.bit");
        let action_witness = encode_das_action_witness("transfer_account");

        assert!(witness_has_das_hex_prefix(&account_witness));
        assert!(witness_has_das_hex_prefix(&action_witness));
    }

    #[test]
    fn test_may_contain_das_witness_rejects_non_das_and_too_short_witnesses() {
        assert!(!witness_has_das_hex_prefix("0x"));
        assert!(!witness_has_das_hex_prefix("0x64617300000000"));
        assert!(!witness_has_das_hex_prefix("0xaabbccdd"));
    }

    // ---- parse_das_action tests ----

    fn encode_das_action_witness(action: &str) -> String {
        let action_bytes = encode_molecule_bytes(action.as_bytes());
        let params_bytes = encode_molecule_bytes(&[]);
        let action_data = encode_molecule_table(&[action_bytes, params_bytes]);

        let mut witness = Vec::new();
        witness.extend_from_slice(b"das");
        witness.extend_from_slice(&DAS_ACTION_DATA_TYPE);
        witness.extend_from_slice(&action_data);
        format!("0x{}", hex::encode(witness))
    }

    #[test]
    fn test_parse_das_action_transfer_account() {
        let witness = encode_das_action_witness("transfer_account");
        let result = DotbitParser::parse_das_action(&[witness]);
        assert_eq!(result.as_deref(), Some("transfer_account"));
    }

    #[test]
    fn test_parse_das_action_recycle_expired_account() {
        let witness = encode_das_action_witness("recycle_expired_account");
        let result = DotbitParser::parse_das_action(&[witness]);
        assert_eq!(result.as_deref(), Some("recycle_expired_account"));
    }

    #[test]
    fn test_parse_das_action_confirm_proposal() {
        let witness = encode_das_action_witness("confirm_proposal");
        let result = DotbitParser::parse_das_action(&[witness]);
        assert_eq!(result.as_deref(), Some("confirm_proposal"));
    }

    #[test]
    fn test_parse_das_action_no_das_witness() {
        let plain_witness = "0xaabbccdd".to_string();
        let result = DotbitParser::parse_das_action(&[plain_witness]);
        assert!(result.is_none());
    }

    #[test]
    fn test_parse_das_action_wrong_action_data_type() {
        // Use AccountCellData type (0x01000000) — should NOT match ActionData (0x00000000)
        let account_witness = encode_dotbit_account_cell_witness(&[0x11; 20], "alice.bit");
        let result = DotbitParser::parse_das_action(&[account_witness]);
        assert!(result.is_none());
    }

    #[test]
    fn test_parse_das_action_picks_first_action_witness() {
        let action_witness = encode_das_action_witness("edit_records");
        let account_witness = encode_dotbit_account_cell_witness(&[0x11; 20], "alice.bit");
        // ActionData witness comes after AccountCellData — should still be found
        let result = DotbitParser::parse_das_action(&[account_witness, action_witness]);
        assert_eq!(result.as_deref(), Some("edit_records"));
    }

    #[test]
    fn test_parse_das_action_empty_witnesses() {
        let result = DotbitParser::parse_das_action(&[]);
        assert!(result.is_none());
    }

    // ---- registered_at / status enrichment tests ----

    #[test]
    fn test_account_read_extracts_registered_at_and_status() {
        let account_id = account_id_of("bob.bit"); // the DAS id of the name the witness states (R2 (a))
        let registered_at = 1700000000u64;
        let status = 1u8; // selling

        // Build a v3 witness with registered_at and status set
        let mut account_items = Vec::new();
        let account_str = "bob";
        for ch in account_str.chars() {
            let char_table = encode_molecule_table(&[
                2u32.to_le_bytes().to_vec(),
                encode_molecule_bytes(ch.to_string().as_bytes()),
            ]);
            account_items.push(char_table);
        }
        let account_chars = encode_molecule_dynvec(&account_items);
        let records_empty = encode_molecule_dynvec(&[]);

        let entity = encode_molecule_table(&[
            account_id.to_vec(),
            account_chars,
            registered_at.to_le_bytes().to_vec(), // field[2]
            0u64.to_le_bytes().to_vec(),
            0u64.to_le_bytes().to_vec(),
            0u64.to_le_bytes().to_vec(),
            vec![status], // field[6]
            records_empty,
            vec![0],
            0u64.to_le_bytes().to_vec(),
        ]);

        let data_entity = encode_molecule_table(&[
            0u32.to_le_bytes().to_vec(),
            3u32.to_le_bytes().to_vec(),
            encode_molecule_bytes(&entity),
        ]);

        let data = encode_molecule_table(&[Vec::new(), Vec::new(), data_entity]);

        let mut witness = Vec::new();
        witness.extend_from_slice(b"das");
        witness.extend_from_slice(&DAS_ACCOUNT_CELL_ACTION_DATA_TYPE);
        witness.extend_from_slice(&data);
        let witness_hex = format!("0x{}", hex::encode(witness));

        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_account_cell_type_script_with_args(&account_id)),
        };
        // The cell commits to its witness's entity (round 3).
        let data_hex = format!(
            "0x{}",
            hex::encode(committing(
                create_account_cell_data(&account_id, None, Some(1800000000)),
                &witness_hex
            ))
        );

        let tx = TransactionView {
            hash: "0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
            version: "0x0".to_string(),
            cell_deps: Vec::<CellDep>::new(),
            header_deps: Vec::new(),
            inputs: vec![CellInput {
                since: "0x0".to_string(),
                previous_output: OutPoint {
                    tx_hash: "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
                        .to_string(),
                    index: "0x0".to_string(),
                },
            }],
            outputs: vec![output],
            outputs_data: vec![data_hex],
            witnesses: vec![witness_hex],
        };

        let (accounts, _) = live_read(&tx);
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].1.account.as_deref(), Some("bob.bit"));
        assert_eq!(accounts[0].1.registered_at, Some(registered_at));
        assert_eq!(accounts[0].1.status, Some(status));
    }

    #[test]
    fn test_account_read_of_a_parsed_cell_takes_the_data_id_when_type_args_absent() {
        let account_id = [0x55u8; 20];
        // Build a ParsedCell with type_code_hash set to DotBit AccountCell
        // but type_args = None (simulating historical cells without type args).
        let dotbit_code_hash = crate::rpc::parse_hex_to_bytes(DOTBIT_ACCOUNT_CELL_TYPE_ID);
        let type_script_hash = vec![0xAA; 32]; // dummy

        let data = create_account_cell_data(&account_id, None, Some(1735689600));

        let parsed_cell = crate::parser::cell::ParsedCell {
            capacity: 100_00000000,
            lock_code_hash: vec![0; 32],
            lock_hash_type: 0,
            lock_args: vec![],
            lock_script_hash: vec![0xBB; 32],
            type_code_hash: Some(dotbit_code_hash),
            type_hash_type: Some(1),
            type_args: None, // <-- the key condition: no type_args
            type_script_hash: Some(type_script_hash),
            data_hash: [0; 32],
            data_size: data.len() as i32,
            data,
        };

        let crate::parser::protocol_cell::ProtocolCellRead::Item(
            crate::parser::protocol_cell::CellProtocolFacts::Dotbit(read),
        ) = read_parsed_account(&parsed_cell)
        else {
            panic!("should read data[32..52] when type_args is None")
        };
        assert_eq!(read.account_id, account_id);
    }

    #[test]
    fn test_account_read_of_a_parsed_cell_names_no_account_when_the_data_id_is_zero() {
        let dotbit_code_hash = crate::rpc::parse_hex_to_bytes(DOTBIT_ACCOUNT_CELL_TYPE_ID);

        let zero_account_id = [0u8; 20];
        let data = create_account_cell_data(&zero_account_id, None, None);

        let parsed_cell = crate::parser::cell::ParsedCell {
            capacity: 100_00000000,
            lock_code_hash: vec![0; 32],
            lock_hash_type: 0,
            lock_args: vec![],
            lock_script_hash: vec![0xBB; 32],
            type_code_hash: Some(dotbit_code_hash),
            type_hash_type: Some(1),
            type_args: None,
            type_script_hash: Some(vec![0xAA; 32]),
            data_hash: [0; 32],
            data_size: data.len() as i32,
            data,
        };

        let read = read_parsed_account(&parsed_cell);
        assert!(
            matches!(
                read,
                crate::parser::protocol_cell::ProtocolCellRead::Unreadable(_)
            ),
            "should name no account when the data's account id is zero: {read:?}"
        );
    }

    #[test]
    fn test_parse_outputs_errors_on_outputs_data_length_mismatch() {
        let tx = TransactionView {
            hash: "0xcccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc".to_string(),
            version: "0x0".to_string(),
            cell_deps: Vec::<CellDep>::new(),
            header_deps: Vec::new(),
            inputs: Vec::<CellInput>::new(),
            outputs: vec![CellOutput {
                capacity: "0x174876e800".to_string(),
                lock: create_lock_script(),
                type_: Some(create_account_cell_type_script_with_args(&[0x11; 20])),
            }],
            outputs_data: vec![],
            witnesses: vec![],
        };

        // The production parse of a transaction's outputs, which both sync
        // paths' reads take (it zipped the two lists, dropping the output
        // with no data).
        let err = crate::parser::cell::CellParser::parse_outputs(&tx).unwrap_err();
        assert!(
            err.to_string().contains("transaction outputs mismatch"),
            "{err}"
        );
    }
    // ---- Re-sync round D, round 3: the read by the cell's own commitment ----

    /// An AccountCellData v3 entity of `account_id` named `account`, stating
    /// `registered_at` and `status`.
    fn account_entity(
        account_id: &[u8; 20],
        account: &str,
        registered_at: u64,
        status: u8,
    ) -> Vec<u8> {
        let chars = account
            .strip_suffix(".bit")
            .unwrap_or(account)
            .chars()
            .map(|ch| {
                encode_molecule_table(&[
                    2u32.to_le_bytes().to_vec(),
                    encode_molecule_bytes(ch.to_string().as_bytes()),
                ])
            })
            .collect::<Vec<_>>();
        account_entity_of_chars(account_id, &chars, registered_at, status)
    }

    /// An AccountCellData v3 entity whose account characters are `chars`
    /// (each an AccountChar table, as built or not).
    fn account_entity_of_chars(
        account_id: &[u8; 20],
        chars: &[Vec<u8>],
        registered_at: u64,
        status: u8,
    ) -> Vec<u8> {
        encode_molecule_table(&[
            account_id.to_vec(),
            encode_molecule_dynvec(chars),
            registered_at.to_le_bytes().to_vec(),
            0u64.to_le_bytes().to_vec(),
            0u64.to_le_bytes().to_vec(),
            0u64.to_le_bytes().to_vec(),
            vec![status],
            encode_molecule_dynvec(&[]),
            vec![0],
            0u64.to_le_bytes().to_vec(),
        ])
    }

    /// Where a DataEntity sits in an AccountCellData witness.
    #[derive(Clone, Copy)]
    enum Place {
        Dep,
        Old,
        New,
    }

    /// A DAS AccountCellData witness holding `entity` (v3) at `place`, naming
    /// output `index`.
    fn witness_with(place: Place, index: u32, entity: &[u8]) -> String {
        let data_entity = encode_molecule_table(&[
            index.to_le_bytes().to_vec(),
            3u32.to_le_bytes().to_vec(),
            encode_molecule_bytes(entity),
        ]);
        let mut slots = [Vec::new(), Vec::new(), Vec::new()];
        slots[place as usize] = data_entity;
        let mut witness = b"das".to_vec();
        witness.extend_from_slice(&DAS_ACCOUNT_CELL_ACTION_DATA_TYPE);
        witness.extend_from_slice(&encode_molecule_table(&slots));
        format!("0x{}", hex::encode(witness))
    }

    /// A one-output transaction: an AccountCell of `account_id` whose data
    /// commits to `committed` (its first 32 bytes, `blake2b_256` of the
    /// entity's bytes), carrying `witnesses`.
    fn committed_account_tx(
        account_id: &[u8; 20],
        committed: &[u8],
        witnesses: Vec<String>,
    ) -> TransactionView {
        let mut data = ckb_hash::blake2b_256(committed).to_vec();
        data.extend_from_slice(account_id);
        data.extend_from_slice(&[0u8; 20]);
        data.extend_from_slice(&4_102_444_800u64.to_le_bytes());
        let mut tx = create_dotbit_tx(account_id, false);
        tx.outputs_data = vec![format!("0x{}", hex::encode(data))];
        tx.witnesses = witnesses;
        tx
    }

    /// What the live path's read (`live_read`, the read both sync paths
    /// take) takes of the transaction's one account: (name, registered_at,
    /// status). Re-pointed in re-sync round E, round 2, F4 (it read through
    /// the dead `parse_account_outputs`).
    fn read_of(tx: &TransactionView) -> (Option<String>, Option<u64>, Option<u8>) {
        let (accounts, _) = live_read(tx);
        let account = &accounts.first().expect("the account").1;
        (
            account.account.clone(),
            account.registered_at,
            account.status,
        )
    }

    /// Round 3 (the lead's ruling on R2 (c)): the read is the entity the cell
    /// commits to (`data[..32]` = the blake2b of its bytes), not the last
    /// entity of the transaction stating the id. RED at ee098c34: the lax
    /// read took the uncommitted entity placed last (status 2,
    /// registered_at 200).
    #[test]
    fn the_committed_entity_is_read_not_the_last_one_stating_the_id() {
        let alice = account_id_of("alice.bit");
        let committed = account_entity(&alice, "alice.bit", 100, 1);
        let other = account_entity(&alice, "alice.bit", 200, 2);
        let tx = committed_account_tx(
            &alice,
            &committed,
            vec![
                witness_with(Place::New, 0, &committed),
                witness_with(Place::Old, 0, &other),
            ],
        );
        assert_eq!(
            read_of(&tx),
            (Some("alice.bit".to_string()), Some(100), Some(1))
        );
    }

    /// An `old`-only entity whose bytes are not the cell's states nothing of
    /// this cell; nor does any entity when the cell commits to none of them.
    /// RED at ee098c34: the lax read named the account from it.
    #[test]
    fn an_entity_the_cell_does_not_commit_to_is_not_read() {
        let alice = account_id_of("alice.bit");
        let stated = account_entity(&alice, "alice.bit", 100, 1);
        let elsewhere = account_entity(&alice, "alice.bit", 300, 3);
        for place in [Place::Old, Place::New, Place::Dep] {
            let tx =
                committed_account_tx(&alice, &elsewhere, vec![witness_with(place, 0, &stated)]);
            assert_eq!(read_of(&tx), (None, None, None));
        }
    }

    /// The committed entity is read wherever it sits (`dep`, `old`, `new`)
    /// and whatever output index it names, and carried twice, byte for byte,
    /// it is one entity (mainnet's `force_recover_account_status`
    /// transactions carry their entity twice).
    #[test]
    fn the_committed_entity_is_read_from_any_place_under_any_index_and_twice_is_once() {
        let alice = account_id_of("alice.bit");
        let committed = account_entity(&alice, "alice.bit", 100, 153);
        let expected = (Some("alice.bit".to_string()), Some(100), Some(153));
        for place in [Place::Dep, Place::Old, Place::New] {
            for index in [0, 5] {
                let tx = committed_account_tx(
                    &alice,
                    &committed,
                    vec![witness_with(place, index, &committed)],
                );
                assert_eq!(read_of(&tx), expected);
            }
        }
        let twice = witness_with(Place::New, 0, &committed);
        let tx = committed_account_tx(&alice, &committed, vec![twice.clone(), twice]);
        assert_eq!(read_of(&tx), expected);
    }

    /// Re-sync round E, round 2, F2: two outputs of one id in one
    /// transaction, each committing to its OWN, different entity, each read
    /// its own (the read is per cell: `account_cell_data(id, data)`), through
    /// the production read both sync paths call. The shape is no chain's (the
    /// DAS ring holds one AccountCell an id, and the binary's data-hash pairs
    /// are no item pairs: re-sync round E, rule 2), so it is held here.
    #[test]
    fn two_outputs_of_one_id_each_read_the_entity_they_commit_to() {
        let alice = account_id_of("alice.bit");
        let first = account_entity(&alice, "alice.bit", 100, 1);
        let second = account_entity(&alice, "alice.bit", 200, 2);
        let bundle = parse_dotbit_witness_bundle(&[
            witness_with(Place::New, 0, &first),
            witness_with(Place::New, 1, &second),
        ]);
        for (entity, expected) in [(&first, (100, 1)), (&second, (200, 2))] {
            let mut data = ckb_hash::blake2b_256(entity).to_vec();
            data.extend_from_slice(&alice);
            data.extend_from_slice(&[0u8; 20]);
            data.extend_from_slice(&4_102_444_800u64.to_le_bytes());
            let read = crate::parser::protocol_cell::read_dotbit_account(&data, &bundle)
                .expect("an account");
            assert_eq!(
                (read.account, read.registered_at, read.status),
                (
                    Some("alice.bit".to_string()),
                    Some(expected.0),
                    Some(expected.1)
                )
            );
        }
    }

    /// Re-sync round E, round 2, F5 (R2 (a) in its strict form): an entity
    /// the cell commits to whose account characters are missing, or do not
    /// decode, has no name that hashes to the id: the read takes nothing of
    /// it (no `registered_at`, no `status`), and the evidence says which of
    /// the two it was.
    #[test]
    fn a_committed_entity_whose_name_does_not_read_is_not_read() {
        let alice = account_id_of("alice.bit");
        let not_utf8 = encode_molecule_table(&[
            2u32.to_le_bytes().to_vec(),
            encode_molecule_bytes(&[0xff, 0xfe]),
        ]);
        for (chars, why) in [
            (vec![], "its account characters are empty"),
            (vec![not_utf8], "its account characters do not decode"),
        ] {
            let entity = account_entity_of_chars(&alice, &chars, 100, 1);
            let tx =
                committed_account_tx(&alice, &entity, vec![witness_with(Place::New, 0, &entity)]);
            assert_eq!(read_of(&tx), (None, None, None), "{why}");
            let data = parse_hex_to_bytes(&tx.outputs_data[0]);
            let evidence = read_dotbit_account_cell_data(&tx.witnesses, &alice, &data)
                .map(|read| format!("{read:?}"));
            assert!(
                evidence
                    .as_ref()
                    .is_err_and(|e| e.to_string().contains(&format!("names no account: {why}"))),
                "{why}: {evidence:?}"
            );
        }
    }

    /// An entity the cell commits to that states ANOTHER id than the cell's
    /// data is not this account's (the contracts make no such cell:
    /// proposal-cell-type's `verify_witness_id` binds a new AccountCell's
    /// witness id to its data id, and account-cell-type keeps both from input
    /// to output), even beside an uncommitted entity of the cell's own id.
    /// RED at ee098c34: the lax read took that uncommitted entity.
    #[test]
    fn a_committed_entity_stating_another_id_is_not_this_accounts() {
        let alice = account_id_of("alice.bit");
        let bob = account_id_of("bob.bit");
        let bobs = account_entity(&bob, "bob.bit", 100, 1);
        let alices = account_entity(&alice, "alice.bit", 200, 2);
        let tx = committed_account_tx(
            &alice,
            &bobs,
            vec![
                witness_with(Place::New, 0, &bobs),
                witness_with(Place::Old, 0, &alices),
            ],
        );
        assert_eq!(read_of(&tx), (None, None, None));
    }
}
