use ckbadger_store::types::SporeMediaProfile;

use crate::rpc::{parse_hex_to_bytes, CellOutput, TransactionView};

use super::bytes_to_safe_string;
use super::cell::ParsedCell;
use super::molecule::{bytes_in, bytes_opt_in, table_field_ranges_at_least};
use super::script::ScriptParser;

// Mainnet Spore v2 (latest)
pub const SPORE_CODE_HASH_MAINNET_V2: &str =
    "0x4a4dce1df3dffff7f8b2cd7dff7303df3b6150c9788cb75dcf6747247132b9f5";
// Testnet Spore v2 preview
pub const SPORE_CODE_HASH_TESTNET_V2: &str =
    "0x685a60219309029d01310311dba953d67029170ca4848a4ff638e57002130a0d";
// Testnet Spore v1 latest
pub const SPORE_CODE_HASH_TESTNET_V1: &str =
    "0xbbad126377d45f90a8ee120da988a2d7332c78ba8fd679aab478a19d6c133494";

// Mainnet Cluster v2 (latest)
pub const CLUSTER_CODE_HASH_MAINNET_V2: &str =
    "0x7366a61534fa7c7e6225ecc0d828ea3b5366adec2b58206f2ee84995fe030075";
// Testnet Cluster v2 preview
pub const CLUSTER_CODE_HASH_TESTNET_V2: &str =
    "0x0bbe768b519d8ea7b96d58f1182eb7e6ef96c541fbd9526975077ee09f049058";
// Testnet Cluster v1 latest
pub const CLUSTER_CODE_HASH_TESTNET_V1: &str =
    "0x598d793defef36e2eeba54a9b45130e4ca92822e1d193671f490950c3b856080";

#[derive(Debug, Clone)]
pub struct ParsedSporeCell {
    pub spore_id: Vec<u8>,
    pub type_script_hash: Vec<u8>,
    pub content_type: String,
    pub content: Vec<u8>,
    pub cluster_id: Option<Vec<u8>>,
    pub owner_lock_hash: Vec<u8>,
    /// Pre-computed media profile from parser stage (bulk sync).
    /// `None` means the writer should compute it on the fly (live sync).
    pub media_profile: Option<SporeMediaProfile>,
}

#[derive(Debug, Clone)]
pub struct ParsedClusterCell {
    pub cluster_id: Vec<u8>,
    pub type_script_hash: Vec<u8>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub owner_lock_hash: Vec<u8>,
}

pub struct SporeParser;

impl SporeParser {
    /// Spore NFT type scripts only. did:ckb is an independent identity
    /// protocol handled by `DidCkbParser`; it must never enter the Spore
    /// object pipeline.
    pub fn is_spore_nft_type_script(
        network: crate::parser::registry::Network,
        code_hash: &[u8],
        hash_type: i16,
    ) -> bool {
        crate::parser::registry::PROTOCOL_REGISTRY.is_on(
            network,
            code_hash,
            hash_type,
            crate::parser::registry::ProtocolScript::SporeNft,
        )
    }

    pub fn is_cluster_type_script(
        network: crate::parser::registry::Network,
        code_hash: &[u8],
        hash_type: i16,
    ) -> bool {
        crate::parser::registry::PROTOCOL_REGISTRY.is_on(
            network,
            code_hash,
            hash_type,
            crate::parser::registry::ProtocolScript::Cluster,
        )
    }

    pub fn parse_spore_cell(
        network: crate::parser::registry::Network,
        output: &CellOutput,
        data_hex: &str,
    ) -> Option<ParsedSporeCell> {
        let type_script = output.type_.as_ref()?;
        let type_code_hash = parse_hex_to_bytes(&type_script.code_hash);

        if !Self::is_spore_nft_type_script(
            network,
            &type_code_hash,
            ScriptParser::hash_type_to_i16(&type_script.hash_type),
        ) {
            return None;
        }

        let spore_id = parse_hex_to_bytes(&type_script.args);
        let type_script_hash = ScriptParser::compute_script_hash(type_script);
        let owner_lock_hash = ScriptParser::compute_script_hash(&output.lock);

        let data = parse_hex_to_bytes(data_hex);
        let spore_data = Self::parse_spore_data(&data)?;

        Some(ParsedSporeCell {
            spore_id,
            type_script_hash,
            content_type: spore_data.content_type,
            content: spore_data.content,
            cluster_id: spore_data.cluster_id,
            owner_lock_hash,
            media_profile: None,
        })
    }

    pub fn parse_spore_parsed_cell(
        network: crate::parser::registry::Network,
        cell: &ParsedCell,
    ) -> Option<ParsedSporeCell> {
        let type_code_hash = cell.type_code_hash.as_ref()?;
        let type_args = cell.type_args.as_ref()?;
        let type_script_hash = cell.type_script_hash.as_ref()?;

        if !Self::is_spore_nft_type_script(network, type_code_hash, cell.type_hash_type?) {
            return None;
        }

        if type_args.len() != 32 {
            return None;
        }

        let spore_data = Self::parse_spore_data(&cell.data)?;
        Some(ParsedSporeCell {
            spore_id: type_args.clone(),
            type_script_hash: type_script_hash.clone(),
            content_type: spore_data.content_type,
            content: spore_data.content,
            cluster_id: spore_data.cluster_id,
            owner_lock_hash: cell.lock_script_hash.clone(),
            media_profile: None,
        })
    }

    pub fn parse_cluster_cell(
        network: crate::parser::registry::Network,
        output: &CellOutput,
        data_hex: &str,
    ) -> Option<ParsedClusterCell> {
        let type_script = output.type_.as_ref()?;
        let type_code_hash = parse_hex_to_bytes(&type_script.code_hash);

        if !Self::is_cluster_type_script(
            network,
            &type_code_hash,
            ScriptParser::hash_type_to_i16(&type_script.hash_type),
        ) {
            return None;
        }

        let data = parse_hex_to_bytes(data_hex);
        let cluster_data = Self::parse_cluster_data(&data)?;

        let cluster_id = parse_hex_to_bytes(&type_script.args);
        let type_script_hash = ScriptParser::compute_script_hash(type_script);
        let owner_lock_hash = ScriptParser::compute_script_hash(&output.lock);

        Some(ParsedClusterCell {
            cluster_id,
            type_script_hash,
            name: cluster_data.name,
            description: cluster_data.description,
            owner_lock_hash,
        })
    }

    pub fn parse_cluster_parsed_cell(
        network: crate::parser::registry::Network,
        cell: &ParsedCell,
    ) -> Option<ParsedClusterCell> {
        let type_code_hash = cell.type_code_hash.as_ref()?;
        let type_args = cell.type_args.as_ref()?;
        let type_script_hash = cell.type_script_hash.as_ref()?;
        if !Self::is_cluster_type_script(network, type_code_hash, cell.type_hash_type?)
            || type_args.len() != 32
        {
            return None;
        }

        let cluster_data = Self::parse_cluster_data(&cell.data)?;
        Some(ParsedClusterCell {
            cluster_id: type_args.clone(),
            type_script_hash: type_script_hash.clone(),
            name: cluster_data.name,
            description: cluster_data.description,
            owner_lock_hash: cell.lock_script_hash.clone(),
        })
    }

    pub fn parse_spores(
        network: crate::parser::registry::Network,
        tx: &TransactionView,
    ) -> Vec<ParsedSporeCell> {
        super::validate_outputs_data_len(&tx.outputs, &tx.outputs_data, &tx.hash);
        tx.outputs
            .iter()
            .zip(tx.outputs_data.iter())
            .filter_map(|(output, data_hex)| Self::parse_spore_cell(network, output, data_hex))
            .collect()
    }

    pub fn parse_spores_with_output_indices(
        network: crate::parser::registry::Network,
        tx: &TransactionView,
    ) -> Vec<(usize, ParsedSporeCell)> {
        super::validate_outputs_data_len(&tx.outputs, &tx.outputs_data, &tx.hash);
        tx.outputs
            .iter()
            .zip(tx.outputs_data.iter())
            .enumerate()
            .filter_map(|(output_index, (output, data_hex))| {
                Self::parse_spore_cell(network, output, data_hex).map(|spore| (output_index, spore))
            })
            .collect()
    }

    pub fn parse_clusters(
        network: crate::parser::registry::Network,
        tx: &TransactionView,
    ) -> Vec<ParsedClusterCell> {
        super::validate_outputs_data_len(&tx.outputs, &tx.outputs_data, &tx.hash);
        tx.outputs
            .iter()
            .zip(tx.outputs_data.iter())
            .filter_map(|(output, data_hex)| Self::parse_cluster_cell(network, output, data_hex))
            .collect()
    }

    pub fn parse_clusters_with_output_indices(
        network: crate::parser::registry::Network,
        tx: &TransactionView,
    ) -> Vec<(usize, ParsedClusterCell)> {
        super::validate_outputs_data_len(&tx.outputs, &tx.outputs_data, &tx.hash);
        tx.outputs
            .iter()
            .zip(tx.outputs_data.iter())
            .enumerate()
            .filter_map(|(output_index, (output, data_hex))| {
                Self::parse_cluster_cell(network, output, data_hex)
                    .map(|cluster| (output_index, cluster))
            })
            .collect()
    }

    pub fn parse_spore_cluster_id_from_data(data: &[u8]) -> Option<Vec<u8>> {
        Self::parse_spore_data(data).and_then(|parsed| parsed.cluster_id)
    }

    /// Extract the raw content bytes from a Spore molecule.
    ///
    /// Used by the DOB decode worker to obtain DNA from a spore cell's
    /// output data without needing the full ParsedSporeCell context.
    pub(crate) fn parse_spore_content_from_data(data: &[u8]) -> Option<Vec<u8>> {
        Self::parse_spore_data(data).map(|parsed| parsed.content)
    }

    /// Where a `SporeData` table's fields lie in a cell's data, read as every
    /// Spore contract version reads it (`SporeData::from_compatible_slice`,
    /// spore-contract 0.1.0 to master): a molecule table whose total size is
    /// the data's length, of at least three fields (a compatible table may
    /// append more, which are not read), field `k` the bytes from offset `k`
    /// to offset `k + 1`; `content_type` and `content` a `Bytes` filling its
    /// field exactly, the cluster id field 2 and nothing else, a `BytesOpt`
    /// (an empty field is no cluster). [`Self::parse_spore_data`] is this
    /// layout's bytes and the API's cell data decode places its segments by
    /// it, so the bytes of a Spore are read one way (re-sync round C, round
    /// 2, R3). `None` exactly where the contract finds no `SporeData`.
    pub fn spore_data_layout(data: &[u8]) -> Option<SporeDataLayout> {
        let fields = table_field_ranges_at_least(data, 3)?;
        let field = |index: usize| -> Option<SporeBytesField> {
            let range = &fields[index];
            Some(SporeBytesField {
                start: range.start,
                value: bytes_in(data, range)?,
            })
        };
        let content_type = field(0)?;
        let content = field(1)?;
        let cluster_id = bytes_opt_in(data, &fields[2])?.map(|value| SporeBytesField {
            start: fields[2].start,
            value,
        });
        Some(SporeDataLayout {
            total_size: data.len(),
            fields,
            content_type,
            content,
            cluster_id,
        })
    }

    pub(crate) fn parse_spore_data(data: &[u8]) -> Option<SporeData> {
        let layout = Self::spore_data_layout(data)?;
        Some(SporeData {
            content_type: bytes_to_safe_string(&data[layout.content_type.value.clone()]),
            content: data[layout.content.value].to_vec(),
            cluster_id: layout.cluster_id.map(|field| data[field.value].to_vec()),
        })
    }

    /// Where a `ClusterData` table's fields lie, read as the Cluster
    /// contracts read it: 0.1.0 `ClusterData::from_slice` (two fields), 0.2.x
    /// `ClusterDataV2::from_compatible_slice` (name, description, mutant id,
    /// and any appended field, not read). A molecule table whose total size
    /// is the data's length, of at least two fields, `name` and
    /// `description` a `Bytes` filling its field exactly, a third field (V2's
    /// `mutant_id`) a `BytesOpt` (re-sync round C, round 2, R3). [`Self::parse_cluster_data`] is this layout's bytes; the
    /// API's per-item readers place their fields by it. `None` where no
    /// contract version finds a `ClusterData`.
    pub fn cluster_data_layout(data: &[u8]) -> Option<ClusterDataLayout> {
        let fields = table_field_ranges_at_least(data, 2)?;
        let field = |index: usize| -> Option<SporeBytesField> {
            let range = &fields[index];
            Some(SporeBytesField {
                start: range.start,
                value: bytes_in(data, range)?,
            })
        };
        let name = field(0)?;
        let description = field(1)?;
        let mutant_id = match fields.get(2) {
            Some(range) => bytes_opt_in(data, range)?.map(|value| SporeBytesField {
                start: range.start,
                value,
            }),
            None => None,
        };
        Some(ClusterDataLayout {
            total_size: data.len(),
            fields,
            name,
            description,
            mutant_id,
        })
    }

    pub(crate) fn parse_cluster_data(data: &[u8]) -> Option<ClusterData> {
        let layout = Self::cluster_data_layout(data)?;
        Some(ClusterData {
            name: Some(bytes_to_safe_string(&data[layout.name.value])),
            description: Some(bytes_to_safe_string(&data[layout.description.value])),
        })
    }
}

/// Where a `SporeData` table's fields lie ([`SporeParser::spore_data_layout`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SporeDataLayout {
    pub total_size: usize,
    /// Every field's range, in order: three, or more in a compatible table.
    pub fields: Vec<std::ops::Range<usize>>,
    pub content_type: SporeBytesField,
    pub content: SporeBytesField,
    /// Field 2, a `BytesOpt`: `None` when the field is empty (no cluster).
    pub cluster_id: Option<SporeBytesField>,
}

/// Where a `ClusterData` table's fields lie ([`SporeParser::cluster_data_layout`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClusterDataLayout {
    pub total_size: usize,
    /// Every field's range, in order: two, or more (V2's mutant id, appended
    /// fields).
    pub fields: Vec<std::ops::Range<usize>>,
    pub name: SporeBytesField,
    pub description: SporeBytesField,
    /// Field 2 when the table has one (V2's `mutant_id`, a `BytesOpt`):
    /// `None` when absent or empty.
    pub mutant_id: Option<SporeBytesField>,
}

/// A Molecule `Bytes` field: its length word at `start`, its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SporeBytesField {
    pub start: usize,
    pub value: std::ops::Range<usize>,
}

pub(crate) struct SporeData {
    pub(crate) content_type: String,
    pub(crate) content: Vec<u8>,
    pub(crate) cluster_id: Option<Vec<u8>>,
}

pub(crate) struct ClusterData {
    pub(crate) name: Option<String>,
    pub(crate) description: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::bit_cell::BIT_CELL_CODE_HASH_MAINNET;
    use crate::parser::cell::CellParser;
    use crate::parser::test_helpers::create_lock_script;
    use crate::rpc::{CellOutput, Script, TransactionView};

    fn create_spore_type_script(spore_id: &str) -> Script {
        Script {
            code_hash: SPORE_CODE_HASH_MAINNET_V2.to_string(),
            hash_type: "data1".to_string(),
            args: spore_id.to_string(),
        }
    }

    fn create_bit_cell_type_script(type_args: &str) -> Script {
        Script {
            code_hash: BIT_CELL_CODE_HASH_MAINNET.to_string(),
            hash_type: "type".to_string(),
            args: type_args.to_string(),
        }
    }

    fn create_cluster_type_script(cluster_id: &str) -> Script {
        Script {
            code_hash: CLUSTER_CODE_HASH_MAINNET_V2.to_string(),
            hash_type: "data1".to_string(),
            args: cluster_id.to_string(),
        }
    }

    fn encode_molecule_bytes(data: &[u8]) -> Vec<u8> {
        let len = data.len() as u32;
        let mut result = len.to_le_bytes().to_vec();
        result.extend_from_slice(data);
        result
    }

    fn create_spore_data(content_type: &str, content: &[u8], cluster_id: Option<&[u8]>) -> Vec<u8> {
        let content_type_bytes = encode_molecule_bytes(content_type.as_bytes());
        let content_bytes = encode_molecule_bytes(content);
        let cluster_id_bytes = cluster_id.map(encode_molecule_bytes);

        let offset_content_type = 16u32;
        let offset_content = offset_content_type + content_type_bytes.len() as u32;
        let offset_cluster_id = offset_content + content_bytes.len() as u32;
        let total_size =
            offset_cluster_id + cluster_id_bytes.as_ref().map(|b| b.len()).unwrap_or(0) as u32;

        let mut data = Vec::new();
        data.extend_from_slice(&total_size.to_le_bytes());
        data.extend_from_slice(&offset_content_type.to_le_bytes());
        data.extend_from_slice(&offset_content.to_le_bytes());
        data.extend_from_slice(&offset_cluster_id.to_le_bytes());
        data.extend_from_slice(&content_type_bytes);
        data.extend_from_slice(&content_bytes);
        if let Some(cid) = cluster_id_bytes {
            data.extend_from_slice(&cid);
        }
        data
    }

    fn create_cluster_data(name: &str, description: &str) -> Vec<u8> {
        let name_bytes = encode_molecule_bytes(name.as_bytes());
        let desc_bytes = encode_molecule_bytes(description.as_bytes());

        let offset_name = 16u32;
        let offset_desc = offset_name + name_bytes.len() as u32;
        let offset_end = offset_desc + desc_bytes.len() as u32;
        let total_size = offset_end;

        let mut data = Vec::new();
        data.extend_from_slice(&total_size.to_le_bytes());
        data.extend_from_slice(&offset_name.to_le_bytes());
        data.extend_from_slice(&offset_desc.to_le_bytes());
        data.extend_from_slice(&offset_end.to_le_bytes());
        data.extend_from_slice(&name_bytes);
        data.extend_from_slice(&desc_bytes);
        data
    }

    #[test]
    fn test_is_spore_nft_type_script_excludes_bit_cell_and_did_ckb() {
        let network = crate::parser::registry::Network::Mainnet;
        use crate::parser::test_helpers::real_did_ckb;

        let spore_hash = parse_hex_to_bytes(SPORE_CODE_HASH_MAINNET_V2);
        // registered by data1
        assert!(SporeParser::is_spore_nft_type_script(
            network,
            &spore_hash,
            2
        ));

        let bit_cell_hash = parse_hex_to_bytes(BIT_CELL_CODE_HASH_MAINNET);
        assert!(!SporeParser::is_spore_nft_type_script(
            network,
            &bit_cell_hash,
            1
        ));

        // did:ckb is an independent identity protocol, never a Spore NFT.
        for did_hash in [
            real_did_ckb::TYPE_CODE_HASH_TESTNET,
            real_did_ckb::TYPE_CODE_HASH_MAINNET,
        ] {
            assert!(!SporeParser::is_spore_nft_type_script(
                network,
                &parse_hex_to_bytes(did_hash),
                1
            ));
        }

        let other_hash = parse_hex_to_bytes(
            "0x0000000000000000000000000000000000000000000000000000000000000000",
        );
        assert!(!SporeParser::is_spore_nft_type_script(
            network,
            &other_hash,
            1
        ));
    }

    #[test]
    fn test_is_cluster_type_script() {
        let network = crate::parser::registry::Network::Mainnet;
        let cluster_hash = parse_hex_to_bytes(CLUSTER_CODE_HASH_MAINNET_V2);
        // registered by data1
        assert!(SporeParser::is_cluster_type_script(
            network,
            &cluster_hash,
            2
        ));

        let other_hash = parse_hex_to_bytes(
            "0x0000000000000000000000000000000000000000000000000000000000000000",
        );
        assert!(!SporeParser::is_cluster_type_script(
            network,
            &other_hash,
            1
        ));
    }

    #[test]
    fn test_real_did_ckb_cells_do_not_parse_as_spores() {
        let network = crate::parser::registry::Network::Mainnet;
        use crate::parser::test_helpers::real_did_ckb;

        // did:ckb identity cells are handled by DidCkbParser; the Spore object
        // pipeline must reject them on both the live and bulk parse paths.
        for (output, data_hex) in [real_did_ckb::cell_32(), real_did_ckb::cell_20()] {
            assert!(SporeParser::parse_spore_cell(network, &output, data_hex).is_none());
            let parsed_cell = CellParser::parse_output(&output, data_hex).expect("parsed cell");
            assert!(SporeParser::parse_spore_parsed_cell(network, &parsed_cell).is_none());
        }
    }

    #[test]
    fn excludes_testnet_bit_cell_from_spore() {
        let network = crate::parser::registry::Network::Mainnet;
        let t = parse_hex_to_bytes(
            "0x0b1f412fbae26853ff7d082d422c2bdd9e2ff94ee8aaec11240a5b34cc6e890f",
        );
        assert!(!crate::parser::did_ckb::DidCkbParser::is_type_script(
            network, &t, 1
        ));
        assert!(!SporeParser::is_spore_nft_type_script(network, &t, 1));
    }

    #[test]
    fn test_parse_spore_cell_basic() {
        let network = crate::parser::registry::Network::Mainnet;
        let spore_id = "0x1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef";
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_spore_type_script(spore_id)),
        };

        let data = create_spore_data("image/png", b"fake png data", None);
        let data_hex = format!("0x{}", hex::encode(&data));

        let result = SporeParser::parse_spore_cell(network, &output, &data_hex);
        assert!(result.is_some());

        let parsed = result.unwrap();
        assert_eq!(parsed.content_type, "image/png");
        assert_eq!(parsed.content, b"fake png data");
        assert!(parsed.cluster_id.is_none());
        assert_eq!(parsed.spore_id.len(), 32);
        assert_eq!(parsed.owner_lock_hash.len(), 32);
    }

    #[test]
    fn test_parse_spore_cell_with_cluster() {
        let network = crate::parser::registry::Network::Mainnet;
        let spore_id = "0x1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef";
        let cluster_id = [0xab; 32];
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_spore_type_script(spore_id)),
        };

        let data = create_spore_data("text/plain", b"hello world", Some(&cluster_id));
        let data_hex = format!("0x{}", hex::encode(&data));

        let result = SporeParser::parse_spore_cell(network, &output, &data_hex);
        assert!(result.is_some());

        let parsed = result.unwrap();
        assert!(parsed.cluster_id.is_some());
        assert_eq!(parsed.cluster_id.as_ref().unwrap().len(), 32);
    }

    #[test]
    fn test_parse_bit_cell_is_not_spore() {
        let network = crate::parser::registry::Network::Mainnet;
        let type_args = "0x1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef";
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_bit_cell_type_script(type_args)),
        };

        assert!(SporeParser::parse_spore_cell(network, &output, "0x0102030405").is_none());
    }

    #[test]
    fn test_parse_spore_cluster_id_from_data() {
        let cluster_id = [0xabu8; 32];
        let data = create_spore_data("text/plain", b"hello world", Some(&cluster_id));

        let parsed = SporeParser::parse_spore_cluster_id_from_data(&data).unwrap();
        assert_eq!(parsed, cluster_id.to_vec());
    }

    #[test]
    fn test_parse_spore_cell_non_spore_type() {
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

        let result = SporeParser::parse_spore_cell(network, &output, "0x");
        assert!(result.is_none());
    }

    #[test]
    fn test_parse_spore_cell_no_type_script() {
        let network = crate::parser::registry::Network::Mainnet;
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: None,
        };

        let result = SporeParser::parse_spore_cell(network, &output, "0x");
        assert!(result.is_none());
    }

    // Official spore_v1.mol ClusterData has two fields; V2 adds mutant_id.
    fn create_cluster_v1_data(name: &str, description: &str) -> Vec<u8> {
        let name = encode_molecule_bytes(name.as_bytes());
        let description = encode_molecule_bytes(description.as_bytes());
        let description_offset = 12 + name.len() as u32;
        let total = description_offset + description.len() as u32;
        let mut data = Vec::new();
        data.extend_from_slice(&total.to_le_bytes());
        data.extend_from_slice(&12u32.to_le_bytes());
        data.extend_from_slice(&description_offset.to_le_bytes());
        data.extend_from_slice(&name);
        data.extend_from_slice(&description);
        data
    }

    fn cluster_v1_output() -> CellOutput {
        CellOutput {
            capacity: "0x174876e800".into(),
            lock: create_lock_script(),
            type_: Some(Script {
                code_hash: CLUSTER_CODE_HASH_TESTNET_V1.into(),
                hash_type: "data1".into(),
                args: format!("0x{}", "ab".repeat(32)),
            }),
        }
    }

    #[test]
    fn test_parse_cluster_v1_live_preserves_description() {
        let network = crate::parser::registry::Network::Mainnet;
        for (name, description) in [
            ("Legacy", "A legacy collection"),
            ("", "描述 🦋"),
            ("Named", ""),
        ] {
            let raw = create_cluster_v1_data(name, description);
            let parsed = SporeParser::parse_cluster_cell(
                network,
                &cluster_v1_output(),
                &format!("0x{}", hex::encode(&raw)),
            )
            .unwrap();
            assert_eq!(parsed.name.as_deref(), Some(name));
            assert_eq!(parsed.description.as_deref(), Some(description));
        }
    }

    #[test]
    fn test_parse_cluster_v1_bulk_preserves_description() {
        let network = crate::parser::registry::Network::Mainnet;
        for (name, description) in [
            ("Legacy", "A legacy collection"),
            ("", "描述 🦋"),
            ("Named", ""),
        ] {
            let raw = create_cluster_v1_data(name, description);
            let cell =
                CellParser::parse_output(&cluster_v1_output(), &format!("0x{}", hex::encode(&raw)))
                    .unwrap();
            let parsed = SporeParser::parse_cluster_parsed_cell(network, &cell).unwrap();
            assert_eq!(parsed.name.as_deref(), Some(name));
            assert_eq!(parsed.description.as_deref(), Some(description));
            assert_eq!(
                cell.data, raw,
                "parsing does not rewrite immutable cell data"
            );
        }
    }

    #[test]
    fn test_parse_cluster_cell_basic() {
        let network = crate::parser::registry::Network::Mainnet;
        let cluster_id = "0xabcdef1234567890abcdef1234567890abcdef1234567890abcdef1234567890";
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_cluster_type_script(cluster_id)),
        };

        let data = create_cluster_data("My Collection", "A collection of art");
        let data_hex = format!("0x{}", hex::encode(&data));

        let result = SporeParser::parse_cluster_cell(network, &output, &data_hex);
        assert!(result.is_some());

        let parsed = result.unwrap();
        assert_eq!(parsed.name, Some("My Collection".to_string()));
        assert_eq!(parsed.description, Some("A collection of art".to_string()));
        assert_eq!(parsed.cluster_id.len(), 32);
        assert_eq!(parsed.owner_lock_hash.len(), 32);
    }

    #[test]
    fn test_parse_spore_parsed_cell_basic() {
        let network = crate::parser::registry::Network::Mainnet;
        let spore_id = "0x1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef";
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_spore_type_script(spore_id)),
        };
        let data = create_spore_data("image/png", b"fake png data", None);
        let data_hex = format!("0x{}", hex::encode(&data));
        let parsed_cell = CellParser::parse_output(&output, &data_hex).expect("parsed cell");

        let parsed =
            SporeParser::parse_spore_parsed_cell(network, &parsed_cell).expect("spore facts");

        assert_eq!(parsed.spore_id.len(), 32);
        assert_eq!(parsed.content_type, "image/png");
        assert_eq!(parsed.content, b"fake png data");
        assert!(parsed.cluster_id.is_none());
        assert_eq!(
            parsed.type_script_hash,
            parsed_cell.type_script_hash.unwrap()
        );
    }

    #[test]
    fn test_parse_spore_parsed_cell_excludes_bit_cell() {
        let network = crate::parser::registry::Network::Mainnet;
        let type_args = "0x1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef";
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_bit_cell_type_script(type_args)),
        };
        let parsed_cell = CellParser::parse_output(&output, "0x0102030405").expect("parsed cell");

        assert!(SporeParser::parse_spore_parsed_cell(network, &parsed_cell).is_none());
    }

    #[test]
    fn test_parse_cluster_parsed_cell_basic() {
        let network = crate::parser::registry::Network::Mainnet;
        let cluster_id = "0xabcdef1234567890abcdef1234567890abcdef1234567890abcdef1234567890";
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_cluster_type_script(cluster_id)),
        };
        let data = create_cluster_data("My Collection", "A collection of art");
        let data_hex = format!("0x{}", hex::encode(&data));
        let parsed_cell = CellParser::parse_output(&output, &data_hex).expect("parsed cell");

        let parsed =
            SporeParser::parse_cluster_parsed_cell(network, &parsed_cell).expect("cluster facts");

        assert_eq!(parsed.cluster_id.len(), 32);
        assert_eq!(parsed.name, Some("My Collection".to_string()));
        assert_eq!(parsed.description, Some("A collection of art".to_string()));
        assert_eq!(
            parsed.type_script_hash,
            parsed_cell.type_script_hash.unwrap()
        );
    }

    #[test]
    fn test_parse_cluster_cell_non_cluster_type() {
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

        let result = SporeParser::parse_cluster_cell(network, &output, "0x");
        assert!(result.is_none());
    }

    #[test]
    fn test_parse_spore_data_too_short() {
        let data = [0u8; 8];
        let result = SporeParser::parse_spore_data(&data);
        assert!(result.is_none());
    }

    #[test]
    fn test_parse_spore_content_from_data_extracts_content() {
        let content = b"{\"dna\":\"0xaabbccdd\"}";
        let data = create_spore_data("dob/0", content, Some(&[0x11; 32]));
        let extracted = SporeParser::parse_spore_content_from_data(&data).unwrap();
        assert_eq!(extracted, content.to_vec());
    }

    #[test]
    fn test_parse_spore_content_from_data_too_short() {
        let result = SporeParser::parse_spore_content_from_data(&[0u8; 8]);
        assert!(result.is_none());
    }

    #[test]
    fn test_parse_cluster_data_too_short() {
        let data = [0u8; 8];
        let result = SporeParser::parse_cluster_data(&data);
        assert!(result.is_none());
    }

    /// A molecule table of `fields`, each a `Bytes` of the given content, or
    /// a raw field when `None` is given for its Bytes (raw bytes as they are).
    fn table(fields: &[Vec<u8>]) -> Vec<u8> {
        let head = 4 * (fields.len() + 1);
        let total = head + fields.iter().map(Vec::len).sum::<usize>();
        let mut out = (total as u32).to_le_bytes().to_vec();
        let mut offset = head;
        for field in fields {
            out.extend_from_slice(&(offset as u32).to_le_bytes());
            offset += field.len();
        }
        for field in fields {
            out.extend_from_slice(field);
        }
        out
    }

    /// Re-sync round C, round 2, R3: the layout is `SporeData` read as every
    /// Spore contract reads it, `from_compatible_slice`: a table whose total
    /// size is the data's length, three fields or more, field `k` from offset
    /// `k` to offset `k + 1`; `content_type` and `content` a `Bytes` filling
    /// its field; the cluster id field 2 alone, a `BytesOpt` (an empty field
    /// is no cluster). Its bytes are what `parse_spore_data` reads.
    ///
    /// Re-pinned: it replaces `spore_data_layout_is_the_reads_bytes` (round
    /// C, rule 7), whose "with the None marker" case held a zero length word
    /// in the cluster id field as no cluster (the contract reads a cluster id
    /// of no bytes, and refuses it) and whose "overlong content" case held a
    /// `Bytes` that runs past its field as read (the contract refuses the
    /// table): both are now the contract's answers (the zero-length cluster
    /// id below; "overrun"). `test_read_bytes_field_invalid_range` went with
    /// `read_bytes_field`, which nothing calls: the bounds it held are the
    /// layout's (a field past the data, "short").
    #[test]
    fn spore_data_layout_is_the_contracts_compatible_read() {
        let with_cluster = create_spore_data("image/png", b"test", Some(&[0xab; 32]));
        let without = create_spore_data("text/plain", b"hello", None);
        for (name, data, cluster) in [
            ("with a cluster", &with_cluster, Some(vec![0xab; 32])),
            ("without", &without, None),
        ] {
            let layout = SporeParser::spore_data_layout(data).unwrap_or_else(|| panic!("{name}"));
            let read = SporeParser::parse_spore_data(data).unwrap();
            assert_eq!(
                bytes_to_safe_string(&data[layout.content_type.value.clone()]),
                read.content_type,
                "{name}"
            );
            assert_eq!(
                data[layout.content.value.clone()].to_vec(),
                read.content,
                "{name}"
            );
            assert_eq!(read.cluster_id, cluster, "{name}");
            assert_eq!(layout.fields.len(), 3, "{name}");
        }

        // The read's 75 bytes: four fields, field 2 empty, field 3 a 32-byte
        // Bytes. The contract holds it cluster-less (`cluster_id().to_opt()`
        // is none); the read took field 3 for the cluster id.
        let mut four = Vec::new();
        four.extend_from_slice(&75u32.to_le_bytes());
        for offset in [20u32, 34, 39, 39] {
            four.extend_from_slice(&offset.to_le_bytes());
        }
        four.extend_from_slice(&10u32.to_le_bytes());
        four.extend_from_slice(b"text/plain");
        four.extend_from_slice(&1u32.to_le_bytes());
        four.push(b'x');
        four.extend_from_slice(&32u32.to_le_bytes());
        four.extend_from_slice(&[0x59; 32]);
        let layout = SporeParser::spore_data_layout(&four).unwrap();
        assert_eq!(layout.fields.len(), 4);
        assert_eq!(layout.cluster_id, None);
        assert_eq!(
            SporeParser::parse_spore_data(&four).unwrap().cluster_id,
            None
        );

        // A cluster id field of a zero length word is a `Bytes` of no bytes,
        // not "none": the read then refuses a cluster id of 0 bytes.
        let empty_cluster = table(&[
            encode_molecule_bytes(b"text/plain"),
            encode_molecule_bytes(b"x"),
            encode_molecule_bytes(b""),
        ]);
        assert_eq!(
            SporeParser::parse_spore_data(&empty_cluster)
                .unwrap()
                .cluster_id,
            Some(Vec::new())
        );

        // Not `SporeData` to the contract, nor to the read: a `Bytes` whose
        // length word overruns its field; trailing bytes after the total
        // size; two fields; a total size past the data.
        let mut overrun = without.clone();
        let content_at = u32::from_le_bytes(overrun[8..12].try_into().unwrap()) as usize;
        let length = u32::from_le_bytes(overrun[content_at..content_at + 4].try_into().unwrap());
        overrun[content_at..content_at + 4].copy_from_slice(&(length + 1).to_le_bytes());
        let mut trailing = without.clone();
        trailing.push(0);
        let two = table(&[
            encode_molecule_bytes(b"text/plain"),
            encode_molecule_bytes(b"x"),
        ]);
        for (name, bad) in [
            ("overrun", &overrun[..]),
            ("trailing", &trailing[..]),
            ("two fields", &two[..]),
            ("short", &with_cluster[..with_cluster.len() - 1]),
            ("zeros", &[0u8; 16][..]),
        ] {
            assert!(SporeParser::spore_data_layout(bad).is_none(), "{name}");
            assert!(SporeParser::parse_spore_data(bad).is_none(), "{name}");
        }
    }

    /// R3: `ClusterData` read as the Cluster contracts read it: two fields
    /// (0.1.0) or more (0.2.x's `ClusterDataV2` and any appended field), name
    /// and description `Bytes` filling their fields. The read's 30-byte
    /// cluster, four fields (name `a`, description empty, mutant id none, a
    /// fourth of one byte): name `a`.
    #[test]
    fn cluster_data_layout_is_the_contracts_compatible_read() {
        let four = hex::decode(
            [
                "1e000000", "14000000", "19000000", "1d000000", "1d000000", "01000000", "61",
                "00000000", "ff",
            ]
            .concat(),
        )
        .unwrap();
        assert_eq!(four.len(), 30);
        let layout = SporeParser::cluster_data_layout(&four).unwrap();
        assert_eq!(layout.fields.len(), 4);
        let read = SporeParser::parse_cluster_data(&four).unwrap();
        assert_eq!(read.name.as_deref(), Some("a"));
        assert_eq!(read.description.as_deref(), Some(""));

        let v1 = create_cluster_data("Name", "Description");
        let read = SporeParser::parse_cluster_data(&v1).unwrap();
        assert_eq!(read.name.as_deref(), Some("Name"));
        assert_eq!(read.description.as_deref(), Some("Description"));

        let mut trailing = v1.clone();
        trailing.push(0);
        assert!(SporeParser::cluster_data_layout(&trailing).is_none());
        let one = table(&[encode_molecule_bytes(b"Name")]);
        assert!(SporeParser::cluster_data_layout(&one).is_none());

        // V2's third field is a `BytesOpt`: empty (no mutant), or a `Bytes`
        // filling it. Two zero bytes are neither: the 0.2.x Cluster contract
        // refuses the table, and so does the read.
        let mutant = table(&[
            encode_molecule_bytes(b"n"),
            encode_molecule_bytes(b"d"),
            encode_molecule_bytes(&[0x42; 32]),
        ]);
        let layout = SporeParser::cluster_data_layout(&mutant).unwrap();
        assert_eq!(&mutant[layout.mutant_id.unwrap().value], &[0x42; 32]);
        let not_bytes_opt = table(&[
            encode_molecule_bytes(b"n"),
            encode_molecule_bytes(b"d"),
            vec![0, 0],
        ]);
        assert!(SporeParser::cluster_data_layout(&not_bytes_opt).is_none());
    }

    #[test]
    fn test_cluster_id_parsed_as_32_bytes_not_28() {
        let network = crate::parser::registry::Network::Mainnet;
        let spore_id = "0x1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef";
        let cluster_id_32_bytes = [0xab; 32];
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_spore_type_script(spore_id)),
        };

        let data = create_spore_data("image/png", b"test", Some(&cluster_id_32_bytes));
        let data_hex = format!("0x{}", hex::encode(&data));

        let result = SporeParser::parse_spore_cell(network, &output, &data_hex);
        let parsed = result.expect("Should parse successfully");

        let cluster_id = parsed.cluster_id.expect("Should have cluster_id");
        assert_eq!(
            cluster_id.len(),
            32,
            "cluster_id must be 32 bytes, not 28 (molecule Bytes size = content length)"
        );
        assert_eq!(cluster_id, cluster_id_32_bytes.to_vec());
    }

    #[test]
    fn test_molecule_bytes_encoding() {
        let content = [0x12, 0x34, 0x56, 0x78];
        let encoded = encode_molecule_bytes(&content);

        assert_eq!(encoded.len(), 8);
        assert_eq!(&encoded[0..4], &[4, 0, 0, 0]);
        assert_eq!(&encoded[4..8], &content);
    }

    #[test]
    #[should_panic(expected = "outputs/outputs_data length mismatch")]
    fn test_parse_spores_panics_on_outputs_data_length_mismatch() {
        let network = crate::parser::registry::Network::Mainnet;
        let tx = TransactionView {
            hash: "0xdddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd".to_string(),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![],
            outputs: vec![CellOutput {
                capacity: "0x174876e800".to_string(),
                lock: create_lock_script(),
                type_: None,
            }],
            outputs_data: vec![],
            witnesses: vec![],
        };
        let _ = SporeParser::parse_spores(network, &tx);
    }

    #[test]
    #[should_panic(expected = "outputs/outputs_data length mismatch")]
    fn test_parse_clusters_panics_on_outputs_data_length_mismatch() {
        let network = crate::parser::registry::Network::Mainnet;
        let tx = TransactionView {
            hash: "0xeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee".to_string(),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![],
            outputs: vec![CellOutput {
                capacity: "0x174876e800".to_string(),
                lock: create_lock_script(),
                type_: None,
            }],
            outputs_data: vec![],
            witnesses: vec![],
        };
        let _ = SporeParser::parse_clusters(network, &tx);
    }

    #[test]
    fn test_parse_spores_with_output_indices_preserves_real_output_index() {
        let network = crate::parser::registry::Network::Mainnet;
        let spore_id = "0x1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef";
        let non_spore_output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: None,
        };
        let spore_output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(create_spore_type_script(spore_id)),
        };
        let data = create_spore_data("image/png", b"test", None);
        let data_hex = format!("0x{}", hex::encode(&data));

        let tx = TransactionView {
            hash: "0xaa".to_string(),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![],
            outputs: vec![non_spore_output, spore_output],
            outputs_data: vec!["0x".to_string(), data_hex],
            witnesses: vec![],
        };

        let parsed = SporeParser::parse_spores_with_output_indices(network, &tx);
        assert_eq!(parsed.len(), 1);
        assert_eq!(
            parsed[0].0, 1,
            "spore at output index 1 must preserve real index, not filtered index 0"
        );
    }
}
