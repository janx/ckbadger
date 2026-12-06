//! What the store keeps about cells an item protocol's read cannot read
//! (store layout 15, lane "protocol drift", T).
//!
//! Two records, both in the domain store and both written by the indexer
//! alone:
//!
//! - **The unreadable-protocol marker** (`object_outpoints`, kind
//!   [`keys::object_outpoint_kind::UNINDEXED_PROTOCOL_OUTPUT`]): one row per
//!   output under an item protocol's type script that the protocol's one read
//!   refused, its value [`UnreadableProtocolMarker`]: which protocol, why
//!   ([`reason_code`]), and the number the reason names. The protocol's own
//!   infrastructure (the DAS root AccountCell) is never an item and has its
//!   own kind, value empty
//!   ([`keys::object_outpoint_kind::PROTOCOL_INFRASTRUCTURE_OUTPUT`]), so
//!   the unreadable kind's prefix holds unreadable cells only.
//! - **The unread mark** ([`UnreadMark`]) on an item's row: the item's cell
//!   was consumed by a transaction that created, under the same type script,
//!   a cell the read refused and no cell the read reads as the same item.
//!   The chain did not say the item is gone; the index does not know what it
//!   is now. The row keeps the last state the read could read; the mark
//!   points at the transaction (block number and position) and keeps what a
//!   later re-read needs to apply that consume (the frozen cell's capacity
//!   and occupied capacity).
//!
//! The codes are written to disk: a code never changes meaning, and a new
//! reason takes the next free code. `the_code_tables_are_pinned` holds them.

use anyhow::{anyhow, bail, ensure, Result};
use serde::{Deserialize, Serialize};

use crate::keys;
use crate::store::CkbadgerStore;

/// The protocol a marker names (the first byte of its value).
pub mod protocol_code {
    pub const SPORE: u8 = 1;
    pub const CLUSTER: u8 = 2;
    pub const MNFT_ISSUER: u8 = 3;
    pub const MNFT_CLASS: u8 = 4;
    pub const MNFT_TOKEN: u8 = 5;
    pub const DID_CKB: u8 = 6;
    pub const BIT_CELL: u8 = 7;
    pub const DOTBIT_ACCOUNT: u8 = 8;
    pub const DOTCELL_NAME: u8 = 9;
}

/// Why the read refused the cell (the second byte of a marker's value). The
/// detail ([`UnreadableProtocolMarker::detail`]) of each is named beside it.
pub mod reason_code {
    /// Spore: type args of `detail` bytes, a Spore id is 32.
    pub const SPORE_ID_WIDTH: u8 = 1;
    /// Spore: data of `detail` bytes is not a SporeData table.
    pub const SPORE_DATA: u8 = 2;
    /// Spore: the cluster id it names is `detail` bytes, a Cluster id is 32.
    pub const SPORE_CLUSTER_ID_WIDTH: u8 = 3;
    /// Cluster: type args of `detail` bytes, a Cluster id is 32.
    pub const CLUSTER_ID_WIDTH: u8 = 4;
    /// Cluster: data of `detail` bytes is not a ClusterData table.
    pub const CLUSTER_DATA: u8 = 5;
    /// m-NFT issuer: a type script hash of `detail` bytes.
    pub const MNFT_ISSUER_TYPE_SCRIPT_HASH_WIDTH: u8 = 6;
    /// m-NFT issuer: data of `detail` bytes is not issuer data.
    pub const MNFT_ISSUER_DATA: u8 = 7;
    /// m-NFT class: type args of `detail` bytes, a class id is 24.
    pub const MNFT_CLASS_ID_WIDTH: u8 = 8;
    /// m-NFT class: data of `detail` bytes is not class data.
    pub const MNFT_CLASS_DATA: u8 = 9;
    /// m-NFT token: type args of `detail` bytes, a token id is at least 28.
    pub const MNFT_TOKEN_ID_WIDTH: u8 = 10;
    /// m-NFT token: data of `detail` bytes is not token data.
    pub const MNFT_TOKEN_DATA: u8 = 11;
    /// The m-NFT tag's type script is no m-NFT deployment (detail 0).
    pub const MNFT_NOT_A_DEPLOYMENT: u8 = 12;
    /// did:ckb: type args of `detail` bytes, an item id is 20 to 32.
    pub const DID_CKB_ID_WIDTH: u8 = 13;
    /// `.bit Cell`: data of `detail` bytes names no `.bit` account.
    pub const BIT_CELL_DATA: u8 = 14;
    /// `.bit Cell`: type args of `detail` bytes are neither empty nor a
    /// non-zero 32-byte id.
    pub const BIT_CELL_ID_ARGS: u8 = 15;
    /// The DAS root AccountCell: protocol infrastructure, never an item
    /// (detail 0). Never in a marker: its out point has its own kind.
    pub const DAS_ROOT_ACCOUNT_CELL: u8 = 16;
    /// `.bit` AccountCell: data of `detail` bytes names no account.
    pub const DOTBIT_ACCOUNT_DATA: u8 = 17;
    /// `.bit` AccountCell: an account id of `detail` bytes, expected 20.
    pub const DOTBIT_ACCOUNT_ID_WIDTH: u8 = 18;
    /// `.cell` name: type args of `detail` bytes, a namespace is 20.
    pub const DOTCELL_NAMESPACE_WIDTH: u8 = 19;
    /// `.cell` name: type args that are not this network's namespace
    /// (detail 0; the args are the cell's own).
    pub const DOTCELL_FOREIGN_NAMESPACE: u8 = 20;
    /// `.cell` name: data of `detail` bytes, shorter than the header.
    pub const DOTCELL_DATA_TOO_SHORT: u8 = 21;
    /// `.cell` name: a first byte that is no data layout the read knows,
    /// `detail` that byte as the chain has it (the read knows 0x03, 0x04,
    /// 0x83, 0x84: layouts 3 and 4, with or without the byte's high bit).
    pub const DOTCELL_UNSUPPORTED_LAYOUT: u8 = 22;
    /// `.cell` name: the label is not UTF-8; `detail` is the length of its
    /// valid prefix.
    pub const DOTCELL_LABEL_NOT_UTF8: u8 = 23;
    /// `.cell` name: no witness at its own output index (detail 0).
    pub const DOTCELL_NO_OWN_WITNESS: u8 = 24;
    /// `.cell` name: the records payload does not hash to the cell's records
    /// hash (detail 0).
    pub const DOTCELL_RECORDS_MISMATCH: u8 = 25;
    /// `.cell` name: the witness or its records payload does not decode
    /// (detail 0).
    pub const DOTCELL_RECORDS_UNREADABLE: u8 = 26;
}

/// Every reason code with the protocol it belongs to, in code order: the
/// one table the codec checks a marker against.
pub const REASON_PROTOCOLS: &[(u8, u8)] = &[
    (reason_code::SPORE_ID_WIDTH, protocol_code::SPORE),
    (reason_code::SPORE_DATA, protocol_code::SPORE),
    (reason_code::SPORE_CLUSTER_ID_WIDTH, protocol_code::SPORE),
    (reason_code::CLUSTER_ID_WIDTH, protocol_code::CLUSTER),
    (reason_code::CLUSTER_DATA, protocol_code::CLUSTER),
    (
        reason_code::MNFT_ISSUER_TYPE_SCRIPT_HASH_WIDTH,
        protocol_code::MNFT_ISSUER,
    ),
    (reason_code::MNFT_ISSUER_DATA, protocol_code::MNFT_ISSUER),
    (reason_code::MNFT_CLASS_ID_WIDTH, protocol_code::MNFT_CLASS),
    (reason_code::MNFT_CLASS_DATA, protocol_code::MNFT_CLASS),
    (reason_code::MNFT_TOKEN_ID_WIDTH, protocol_code::MNFT_TOKEN),
    (reason_code::MNFT_TOKEN_DATA, protocol_code::MNFT_TOKEN),
    (
        reason_code::MNFT_NOT_A_DEPLOYMENT,
        protocol_code::MNFT_TOKEN,
    ),
    (reason_code::DID_CKB_ID_WIDTH, protocol_code::DID_CKB),
    (reason_code::BIT_CELL_DATA, protocol_code::BIT_CELL),
    (reason_code::BIT_CELL_ID_ARGS, protocol_code::BIT_CELL),
    (
        reason_code::DAS_ROOT_ACCOUNT_CELL,
        protocol_code::DOTBIT_ACCOUNT,
    ),
    (
        reason_code::DOTBIT_ACCOUNT_DATA,
        protocol_code::DOTBIT_ACCOUNT,
    ),
    (
        reason_code::DOTBIT_ACCOUNT_ID_WIDTH,
        protocol_code::DOTBIT_ACCOUNT,
    ),
    (
        reason_code::DOTCELL_NAMESPACE_WIDTH,
        protocol_code::DOTCELL_NAME,
    ),
    (
        reason_code::DOTCELL_FOREIGN_NAMESPACE,
        protocol_code::DOTCELL_NAME,
    ),
    (
        reason_code::DOTCELL_DATA_TOO_SHORT,
        protocol_code::DOTCELL_NAME,
    ),
    (
        reason_code::DOTCELL_UNSUPPORTED_LAYOUT,
        protocol_code::DOTCELL_NAME,
    ),
    (
        reason_code::DOTCELL_LABEL_NOT_UTF8,
        protocol_code::DOTCELL_NAME,
    ),
    (
        reason_code::DOTCELL_NO_OWN_WITNESS,
        protocol_code::DOTCELL_NAME,
    ),
    (
        reason_code::DOTCELL_RECORDS_MISMATCH,
        protocol_code::DOTCELL_NAME,
    ),
    (
        reason_code::DOTCELL_RECORDS_UNREADABLE,
        protocol_code::DOTCELL_NAME,
    ),
];

/// The name of the protocol a code names: the names the indexer's read gives
/// its protocols (`ckbadger_indexer::parser::protocol_cell::SPORE`, …; the
/// indexer's test holds the two together). An unknown code is the store
/// contradicting itself.
pub fn protocol_name(protocol: u8) -> Result<&'static str> {
    use protocol_code::*;
    Ok(match protocol {
        SPORE => "Spore",
        CLUSTER => "Cluster",
        MNFT_ISSUER => "m-NFT issuer",
        MNFT_CLASS => "m-NFT class",
        MNFT_TOKEN => "m-NFT token",
        DID_CKB => "did:ckb",
        BIT_CELL => ".bit Cell",
        DOTBIT_ACCOUNT => ".bit AccountCell",
        DOTCELL_NAME => ".cell name",
        other => bail!("unknown protocol code {other} in an unreadable-protocol marker"),
    })
}

/// THE words of an unreadable reason from what the store keeps of it: its
/// code and its detail (lane "protocol drift", U, step 1). The API, verify,
/// `ckbadger status` and the TUI all say a reason by this one function.
///
/// Where the read's own text (`ckbadger_indexer::parser::protocol_cell::
/// UnreadableReason`'s `Display`, the log line) needs nothing but the code
/// and the detail, these are its words, letter for letter (the indexer's test
/// holds them together). Six reasons' text names what the store does not
/// keep (a type script, two namespaces, two hashes, a decoder's message, the
/// length of an invalid UTF-8 sequence, the header length a `.cell` name of
/// its first byte's layout needs); they keep general words:
/// [`reason_code::MNFT_NOT_A_DEPLOYMENT`],
/// [`reason_code::DOTCELL_FOREIGN_NAMESPACE`],
/// [`reason_code::DOTCELL_DATA_TOO_SHORT`],
/// [`reason_code::DOTCELL_LABEL_NOT_UTF8`],
/// [`reason_code::DOTCELL_RECORDS_MISMATCH`],
/// [`reason_code::DOTCELL_RECORDS_UNREADABLE`]. The DAS root AccountCell
/// (infrastructure, never in a marker) has its words too: a cell's own read
/// gives that reason. An unknown code is the store contradicting itself.
pub fn reason_words(reason: u8, detail: u64) -> Result<String> {
    use reason_code::*;
    Ok(match reason {
        SPORE_ID_WIDTH => format!("type args are {detail} bytes, a Spore id is 32"),
        SPORE_DATA => format!("data ({detail} bytes) is not a SporeData table"),
        SPORE_CLUSTER_ID_WIDTH => format!("cluster id is {detail} bytes, a Cluster id is 32"),
        CLUSTER_ID_WIDTH => format!("type args are {detail} bytes, a Cluster id is 32"),
        CLUSTER_DATA => format!("data ({detail} bytes) is not a ClusterData table"),
        MNFT_ISSUER_TYPE_SCRIPT_HASH_WIDTH => format!("type script hash is {detail} bytes"),
        MNFT_ISSUER_DATA => format!("data ({detail} bytes) is not m-NFT issuer data"),
        MNFT_CLASS_ID_WIDTH => format!("type args are {detail} bytes, an m-NFT class id is 24"),
        MNFT_CLASS_DATA => format!("data ({detail} bytes) is not m-NFT class data"),
        MNFT_TOKEN_ID_WIDTH => {
            format!("type args are {detail} bytes, an m-NFT token id is at least 28")
        }
        MNFT_TOKEN_DATA => format!("data ({detail} bytes) is not m-NFT token data"),
        MNFT_NOT_A_DEPLOYMENT => "the m-NFT tag's type script is not an m-NFT deployment".into(),
        DID_CKB_ID_WIDTH => {
            format!("type args are {detail} bytes, a did:ckb item id is 20 to 32")
        }
        BIT_CELL_DATA => format!("data ({detail} bytes) names no .bit account"),
        BIT_CELL_ID_ARGS => {
            format!("type args ({detail} bytes) are neither empty nor a non-zero 32-byte id")
        }
        DAS_ROOT_ACCOUNT_CELL => "DAS root AccountCell, not an account".into(),
        DOTBIT_ACCOUNT_DATA => {
            format!("unparseable DotBit AccountCell: its data ({detail} bytes) names no account")
        }
        DOTBIT_ACCOUNT_ID_WIDTH => format!("account id is {detail} bytes, expected 20"),
        DOTCELL_NAMESPACE_WIDTH => format!("type args are {detail} bytes, a .cell namespace is 20"),
        DOTCELL_FOREIGN_NAMESPACE => "type args are not this network's .cell namespace".into(),
        DOTCELL_DATA_TOO_SHORT => format!("dotcell name data too short: len={detail}"),
        DOTCELL_UNSUPPORTED_LAYOUT => format!(
            "dotcell first byte 0x{detail:02x} unsupported (the read knows 0x03, 0x04, 0x83, 0x84)"
        ),
        DOTCELL_LABEL_NOT_UTF8 => format!("dotcell label is not UTF-8 from index {detail}"),
        DOTCELL_NO_OWN_WITNESS => "no witness at its output index".into(),
        DOTCELL_RECORDS_MISMATCH => "records: dotcell records hash mismatch".into(),
        DOTCELL_RECORDS_UNREADABLE => {
            "records: the witness or its records payload does not decode".into()
        }
        other => bail!("unknown reason code {other} in an unreadable-protocol marker"),
    })
}

/// The width of a marker's value: protocol (1) ‖ reason (1) ‖ detail (8,
/// big-endian).
pub const UNREADABLE_PROTOCOL_MARKER_LEN: usize = 10;

/// The value of an unreadable-protocol marker: the protocol whose read
/// refused the cell, the reason, and the number the reason names (see
/// [`reason_code`]; 0 for a reason that names none).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct UnreadableProtocolMarker {
    pub protocol: u8,
    pub reason: u8,
    pub detail: u64,
}

impl UnreadableProtocolMarker {
    /// A marker of a known (protocol, reason) pair that is not
    /// infrastructure; any other pair is a writer bug.
    pub fn new(protocol: u8, reason: u8, detail: u64) -> Result<Self> {
        let marker = Self {
            protocol,
            reason,
            detail,
        };
        marker.check()?;
        Ok(marker)
    }

    fn check(&self) -> Result<()> {
        let Some(&(_, owner)) = REASON_PROTOCOLS
            .iter()
            .find(|(reason, _)| *reason == self.reason)
        else {
            bail!(
                "unknown reason code {} in an unreadable-protocol marker",
                self.reason
            );
        };
        ensure!(
            owner == self.protocol,
            "unreadable-protocol reason code {} belongs to protocol {owner}, not {}",
            self.reason,
            self.protocol
        );
        ensure!(
            self.reason != reason_code::DAS_ROOT_ACCOUNT_CELL,
            "the DAS root AccountCell is protocol infrastructure, never an unreadable-protocol marker"
        );
        Ok(())
    }

    pub fn encode(&self) -> [u8; UNREADABLE_PROTOCOL_MARKER_LEN] {
        let mut value = [0u8; UNREADABLE_PROTOCOL_MARKER_LEN];
        value[0] = self.protocol;
        value[1] = self.reason;
        value[2..].copy_from_slice(&self.detail.to_be_bytes());
        value
    }

    /// The one decoder: a value of any other width, or of a code pair the
    /// tables do not hold, is the store contradicting itself, named by its
    /// key.
    pub fn decode(key: &[u8], value: &[u8]) -> Result<Self> {
        let context = || format!("unreadable-protocol marker 0x{}", crate::bytes_to_hex(key));
        let bytes: [u8; UNREADABLE_PROTOCOL_MARKER_LEN] = value.try_into().map_err(|_| {
            anyhow!(
                "{}: value is {} bytes, a marker is {UNREADABLE_PROTOCOL_MARKER_LEN}",
                context(),
                value.len()
            )
        })?;
        let marker = Self {
            protocol: bytes[0],
            reason: bytes[1],
            detail: u64::from_be_bytes(bytes[2..].try_into().expect("8 bytes")),
        };
        marker
            .check()
            .map_err(|error| anyhow!("{}: {error}", context()))?;
        Ok(marker)
    }
}

/// Why a consumed cell under an item protocol's type script was never an
/// item: the two `object_outpoints` kinds a spend accepts in place of the
/// item's row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NeverAnItem {
    /// The read refused it ([`keys::object_outpoint_kind::UNINDEXED_PROTOCOL_OUTPUT`]).
    Unreadable(UnreadableProtocolMarker),
    /// Protocol infrastructure
    /// ([`keys::object_outpoint_kind::PROTOCOL_INFRASTRUCTURE_OUTPUT`]).
    Infrastructure,
}

/// The unread mark on an item's row ([`crate::types::ObjectEntry::unread`],
/// [`crate::types::IdentityEntry::unread`],
/// [`crate::types::DotCellRingRoot::unread`]): the transaction that consumed
/// the item's last readable cell and created, under the same type script, a
/// cell the read refused (by its block number and position: a pointer, not a
/// hash), and the frozen cell's capacity and occupied capacity, which the
/// re-read's consume debits from the item's day, and its lock hash: the
/// frozen holder, who gives the item up where its re-read takes the frozen
/// state as its consumed side (lane "protocol drift", S: every fact about the
/// frozen item from its frozen state, never the row's owner, which a second
/// live cell of the item's creation rewrites; a `.cell` name's holders are
/// in its data, so its mark's lock hash is the name cell's lock and names
/// nobody).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreadMark {
    pub block_number: i64,
    pub tx_index: u32,
    pub capacity: u64,
    pub occupied_capacity: u64,
    pub lock_hash: [u8; 32],
}

impl UnreadMark {
    /// The mark of an item frozen again while frozen: a second live cell of
    /// it spent into a cell the read refuses (lane "protocol drift", S). The
    /// item stays unread since its first freeze, by the first frozen cell's
    /// holder (block, position and lock hash unchanged), and the mark takes
    /// `again`'s capacities beside its own: a freeze defers its cell's debit
    /// from the item's day to the late consume of the re-read, which debits
    /// the mark, so every frozen cell's leaves the day once.
    pub fn frozen_again(self, again: UnreadMark) -> Result<UnreadMark> {
        let overflow = || {
            anyhow!(
                "the unread mark of block {} position {} overflows with another frozen cell's capacity",
                self.block_number,
                self.tx_index
            )
        };
        Ok(UnreadMark {
            capacity: self
                .capacity
                .checked_add(again.capacity)
                .ok_or_else(overflow)?,
            occupied_capacity: self
                .occupied_capacity
                .checked_add(again.occupied_capacity)
                .ok_or_else(overflow)?,
            ..self
        })
    }

    /// A row's mark after a freeze: `mark` on a row not frozen, else the
    /// row's mark [`Self::frozen_again`]. `true` with it when the row was not
    /// frozen (its collection's `unread_count` counts it then, and only then).
    pub fn after_freeze(row: Option<UnreadMark>, mark: UnreadMark) -> Result<(UnreadMark, bool)> {
        match row {
            Some(previous) => Ok((previous.frozen_again(mark)?, false)),
            None => Ok((mark, true)),
        }
    }
}

/// One row of [`CkbadgerStore::list_unreadable_protocol_outpoints`].
pub type UnreadableProtocolOutpoint = ((Vec<u8>, i16), UnreadableProtocolMarker);

impl CkbadgerStore {
    /// The marker of an output the read refused, if it has one.
    pub fn get_unreadable_protocol_outpoint(
        &self,
        tx_hash: &[u8],
        output_index: i16,
    ) -> Result<Option<UnreadableProtocolMarker>> {
        let key = keys::encode_unindexed_protocol_outpoint_key(tx_hash, output_index);
        self.get_cf(self.cf_object_outpoints(), &key)?
            .map(|value| UnreadableProtocolMarker::decode(&key, &value))
            .transpose()
    }

    /// Whether this out point is the protocol's own infrastructure (its kind
    /// holds an empty value; any other value is corruption).
    pub fn is_protocol_infrastructure_outpoint(
        &self,
        tx_hash: &[u8],
        output_index: i16,
    ) -> Result<bool> {
        let key = keys::encode_protocol_infrastructure_outpoint_key(tx_hash, output_index);
        match self.get_cf(self.cf_object_outpoints(), &key)? {
            Some(value) if !value.is_empty() => bail!(
                "protocol infrastructure outpoint marker carries a value: tx_hash=0x{}, output_index={}, value_len={}",
                crate::bytes_to_hex(tx_hash),
                output_index,
                value.len()
            ),
            Some(_) => Ok(true),
            None => Ok(false),
        }
    }

    /// Whether, and why, a cell under an item protocol's type script was never
    /// an item: its unreadable-protocol marker or its infrastructure row.
    /// Both is the store contradicting itself.
    pub fn never_an_item(&self, tx_hash: &[u8], output_index: i16) -> Result<Option<NeverAnItem>> {
        let unreadable = self.get_unreadable_protocol_outpoint(tx_hash, output_index)?;
        let infrastructure = self.is_protocol_infrastructure_outpoint(tx_hash, output_index)?;
        match (unreadable, infrastructure) {
            (Some(_), true) => bail!(
                "out point 0x{}:{output_index} holds both an unreadable-protocol marker and a protocol infrastructure row",
                crate::bytes_to_hex(tx_hash)
            ),
            (Some(marker), false) => Ok(Some(NeverAnItem::Unreadable(marker))),
            (None, true) => Ok(Some(NeverAnItem::Infrastructure)),
            (None, false) => Ok(None),
        }
    }

    /// The unreadable-protocol markers in out-point order, after
    /// `after` (exclusive; `None`: from the first), at most `limit`: the walk
    /// of the unreadable kind's prefix, each row decoded.
    pub fn list_unreadable_protocol_outpoints(
        &self,
        after: Option<(&[u8], i16)>,
        limit: usize,
    ) -> Result<Vec<UnreadableProtocolOutpoint>> {
        let prefix = [keys::object_outpoint_kind::UNINDEXED_PROTOCOL_OUTPUT];
        let start: Vec<u8> = match after {
            Some((tx_hash, output_index)) => {
                keys::encode_unindexed_protocol_outpoint_key(tx_hash, output_index).to_vec()
            }
            None => prefix.to_vec(),
        };
        let mut rows = Vec::new();
        for row in self.iterator_cf(
            self.cf_object_outpoints(),
            rocksdb::IteratorMode::From(&start, rocksdb::Direction::Forward),
        ) {
            let (key, value) = row?;
            if !key.starts_with(&prefix) {
                break;
            }
            if after.is_some() && key.as_ref() == start.as_slice() {
                continue;
            }
            if rows.len() == limit {
                break;
            }
            ensure!(
                key.len() == keys::UNINDEXED_PROTOCOL_OUTPOINT_KEY_SIZE,
                "unreadable-protocol marker key 0x{} is {} bytes, expected {}",
                crate::bytes_to_hex(&key),
                key.len(),
                keys::UNINDEXED_PROTOCOL_OUTPOINT_KEY_SIZE
            );
            let marker = UnreadableProtocolMarker::decode(&key, &value)?;
            rows.push((keys::decode_outpoint(&key[1..]), marker));
        }
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch::StoreBatch;

    fn test_store() -> (tempfile::TempDir, CkbadgerStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        (dir, store)
    }

    /// The codes are on disk: each keeps its number and its protocol.
    #[test]
    fn the_code_tables_are_pinned() {
        use protocol_code::*;
        assert_eq!(
            [
                SPORE,
                CLUSTER,
                MNFT_ISSUER,
                MNFT_CLASS,
                MNFT_TOKEN,
                DID_CKB,
                BIT_CELL,
                DOTBIT_ACCOUNT,
                DOTCELL_NAME
            ],
            [1, 2, 3, 4, 5, 6, 7, 8, 9]
        );
        let table: Vec<(u8, u8)> = REASON_PROTOCOLS.to_vec();
        assert_eq!(
            table,
            vec![
                (1, 1),
                (2, 1),
                (3, 1),
                (4, 2),
                (5, 2),
                (6, 3),
                (7, 3),
                (8, 4),
                (9, 4),
                (10, 5),
                (11, 5),
                (12, 5),
                (13, 6),
                (14, 7),
                (15, 7),
                (16, 8),
                (17, 8),
                (18, 8),
                (19, 9),
                (20, 9),
                (21, 9),
                (22, 9),
                (23, 9),
                (24, 9),
                (25, 9),
                (26, 9),
            ]
        );
        assert_eq!(reason_code::DOTCELL_UNSUPPORTED_LAYOUT, 22);
        assert_eq!(reason_code::DAS_ROOT_ACCOUNT_CELL, 16);
    }

    /// Every code of the tables has its words; any other code is refused
    /// (the words are held to the read's own text by the indexer's
    /// `the_words_of_a_stored_reason_are_the_reads_own_text`).
    #[test]
    fn every_stored_code_has_its_words_and_no_other_code_does() {
        for &(reason, protocol) in REASON_PROTOCOLS {
            assert!(!reason_words(reason, 7).unwrap().is_empty(), "{reason}");
            assert!(!protocol_name(protocol).unwrap().is_empty(), "{protocol}");
        }
        // Re-pinned (lane "protocol drift", V): the read knows the first
        // bytes 0x03, 0x04, 0x83 and 0x84, so the words of a stored
        // unsupported first byte are pinned on one it does not know (0x05).
        assert_eq!(
            reason_words(reason_code::DOTCELL_UNSUPPORTED_LAYOUT, 5).unwrap(),
            "dotcell first byte 0x05 unsupported (the read knows 0x03, 0x04, 0x83, 0x84)"
        );
        assert_eq!(
            reason_words(reason_code::DOTCELL_DATA_TOO_SHORT, 104).unwrap(),
            "dotcell name data too short: len=104",
            "the header length needed is the layout's, which the store does not keep"
        );
        assert_eq!(
            protocol_name(protocol_code::DOTCELL_NAME).unwrap(),
            ".cell name"
        );
        for code in [0u8, 27, 255] {
            let error = reason_words(code, 0).unwrap_err().to_string();
            assert!(error.contains(&format!("reason code {code}")), "{error}");
        }
        for code in [0u8, 10, 255] {
            let error = protocol_name(code).unwrap_err().to_string();
            assert!(error.contains(&format!("protocol code {code}")), "{error}");
        }
    }

    #[test]
    fn a_marker_round_trips_and_any_other_value_is_refused_by_its_key() {
        let key = keys::encode_unindexed_protocol_outpoint_key(&[0xab; 32], 1);
        let marker = UnreadableProtocolMarker::new(
            protocol_code::DOTCELL_NAME,
            reason_code::DOTCELL_UNSUPPORTED_LAYOUT,
            4,
        )
        .unwrap();
        let bytes = marker.encode();
        assert_eq!(bytes, [9, 22, 0, 0, 0, 0, 0, 0, 0, 4]);
        assert_eq!(
            UnreadableProtocolMarker::decode(&key, &bytes).unwrap(),
            marker
        );
        for (value, expected) in [
            (Vec::new(), "value is 0 bytes"),
            (bytes[..9].to_vec(), "value is 9 bytes"),
            ([bytes.as_slice(), &[0]].concat(), "value is 11 bytes"),
            (vec![9, 99, 0, 0, 0, 0, 0, 0, 0, 0], "unknown"),
            (vec![1, 22, 0, 0, 0, 0, 0, 0, 0, 4], "belongs to protocol 9"),
            (vec![8, 16, 0, 0, 0, 0, 0, 0, 0, 0], "infrastructure"),
        ] {
            let error = UnreadableProtocolMarker::decode(&key, &value)
                .unwrap_err()
                .to_string();
            assert!(error.contains(expected), "{error}");
            assert!(error.contains(&crate::bytes_to_hex(&key)), "{error}");
        }
        assert!(UnreadableProtocolMarker::new(
            protocol_code::DOTBIT_ACCOUNT,
            reason_code::DAS_ROOT_ACCOUNT_CELL,
            0
        )
        .is_err());
    }

    #[test]
    fn the_two_kinds_are_told_apart_and_both_never_an_item() {
        let (_dir, store) = test_store();
        let tx = [0xc7u8; 32];
        let marker =
            UnreadableProtocolMarker::new(protocol_code::SPORE, reason_code::SPORE_DATA, 3)
                .unwrap();
        let mut batch = StoreBatch::new(&store);
        batch.put_unreadable_protocol_outpoint(&tx, 0, &marker);
        batch.put_protocol_infrastructure_outpoint(&tx, 1);
        batch.commit().unwrap();

        assert_eq!(
            store.get_unreadable_protocol_outpoint(&tx, 0).unwrap(),
            Some(marker)
        );
        assert_eq!(
            store.get_unreadable_protocol_outpoint(&tx, 1).unwrap(),
            None
        );
        assert!(!store.is_protocol_infrastructure_outpoint(&tx, 0).unwrap());
        assert!(store.is_protocol_infrastructure_outpoint(&tx, 1).unwrap());
        assert_eq!(
            store.never_an_item(&tx, 0).unwrap(),
            Some(NeverAnItem::Unreadable(marker))
        );
        assert_eq!(
            store.never_an_item(&tx, 1).unwrap(),
            Some(NeverAnItem::Infrastructure)
        );
        assert_eq!(store.never_an_item(&tx, 2).unwrap(), None);
        assert!(store.is_unindexed_protocol_outpoint(&tx, 0).unwrap());
        assert!(store.is_unindexed_protocol_outpoint(&tx, 1).unwrap());
        assert!(!store.is_unindexed_protocol_outpoint(&tx, 2).unwrap());
        // The walk of the unreadable kind sees the unreadable cell alone.
        assert_eq!(
            store.list_unreadable_protocol_outpoints(None, 10).unwrap(),
            vec![((tx.to_vec(), 0), marker)]
        );
    }

    #[test]
    fn the_walk_of_the_unreadable_kind_is_paged_in_out_point_order() {
        let (_dir, store) = test_store();
        let mut batch = StoreBatch::new(&store);
        let marker = |detail| {
            UnreadableProtocolMarker::new(
                protocol_code::DOTCELL_NAME,
                reason_code::DOTCELL_UNSUPPORTED_LAYOUT,
                detail,
            )
            .unwrap()
        };
        for (tag, index) in [(0x30u8, 2i16), (0x10, 0), (0x20, 5), (0x10, 1)] {
            batch.put_unreadable_protocol_outpoint(&[tag; 32], index, &marker(u64::from(tag)));
        }
        // Rows of the kinds on either side are not walked.
        batch.put_dotbit_account_outpoint(&[0x05; 32], 0, &[0x11; 20]);
        batch.put_protocol_infrastructure_outpoint(&[0x01; 32], 0);
        batch.commit().unwrap();

        let first = store.list_unreadable_protocol_outpoints(None, 2).unwrap();
        assert_eq!(
            first,
            vec![
                ((vec![0x10; 32], 0), marker(0x10)),
                ((vec![0x10; 32], 1), marker(0x10)),
            ]
        );
        let last = &first[1].0;
        let rest = store
            .list_unreadable_protocol_outpoints(Some((&last.0, last.1)), 10)
            .unwrap();
        assert_eq!(
            rest,
            vec![
                ((vec![0x20; 32], 5), marker(0x20)),
                ((vec![0x30; 32], 2), marker(0x30)),
            ]
        );
        assert!(store
            .list_unreadable_protocol_outpoints(Some((&[0x30; 32], 2)), 10)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn a_marker_of_another_width_in_the_store_is_an_error_naming_its_key() {
        let (_dir, store) = test_store();
        let tx = [0xc4u8; 32];
        let key = keys::encode_unindexed_protocol_outpoint_key(&tx, 2);
        store
            .put_cf(store.cf_object_outpoints(), &key, b"x")
            .unwrap();
        let error = store
            .get_unreadable_protocol_outpoint(&tx, 2)
            .unwrap_err()
            .to_string();
        assert!(error.contains("value is 1 bytes"), "{error}");
        assert!(error.contains(&hex::encode(tx)), "{error}");
        assert!(store.list_unreadable_protocol_outpoints(None, 10).is_err());
    }

    /// A freeze of a row already frozen (lane "protocol drift", S): the
    /// first freeze's block, position and lock hash stay, the capacities
    /// add up, and the row is not counted again; a row not frozen takes the
    /// mark and is counted.
    #[test]
    fn a_freeze_of_a_frozen_row_keeps_its_first_mark_and_adds_the_capacities() {
        let first = UnreadMark {
            block_number: 3,
            tx_index: 1,
            capacity: 1_000,
            occupied_capacity: 100,
            lock_hash: [0x61; 32],
        };
        let again = UnreadMark {
            block_number: 4,
            tx_index: 2,
            capacity: 500,
            occupied_capacity: 90,
            lock_hash: [0x62; 32],
        };
        assert_eq!(
            UnreadMark::after_freeze(None, first).unwrap(),
            (first, true)
        );
        assert_eq!(
            UnreadMark::after_freeze(Some(first), again).unwrap(),
            (
                UnreadMark {
                    capacity: 1_500,
                    occupied_capacity: 190,
                    ..first
                },
                false
            )
        );
        let full = UnreadMark {
            capacity: u64::MAX,
            ..first
        };
        let error = full.frozen_again(again).unwrap_err().to_string();
        assert!(error.contains("block 3 position 1"), "{error}");
    }
}
