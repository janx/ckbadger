//! What the API says of what the read could not read (lane "protocol drift",
//! U): a cell under an item protocol's type script that the protocol's one
//! read refused (the unreadable-protocol marker, `object_outpoints` kind
//! 0x05), and an item whose successor the read refused (its row's unread
//! mark, `ckbadger_store::UnreadMark`).
//!
//! Every reason is said by its stored codes AND the one table of words
//! (`ckbadger_store::unread::{protocol_name, reason_words}`), which verify,
//! `ckbadger status` and the TUI read too. Read only.

use anyhow::{bail, ensure, Context, Result};
use ckbadger_indexer::parser::protocol_cell::{protocol_code, UnreadableProtocolCell};
use ckbadger_store::unread::{protocol_name, reason_words};
use ckbadger_store::{CkbadgerStore, NeverAnItem, UnreadMark, UnreadableProtocolMarker};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

/// Why the read refused a cell: the stored codes and their words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnreadableReasonResponse {
    /// The protocol's stable code (`ckbadger_store::unread::protocol_code`).
    pub protocol_code: u8,
    /// The protocol's name (`.cell name`, `Spore`, …).
    pub protocol: &'static str,
    /// The reason's stable code (`ckbadger_store::unread::reason_code`).
    pub reason_code: u8,
    /// The number the reason names (a width in bytes, a `.cell` name's first byte,
    /// …), 0 for a reason that names none.
    pub detail: u64,
    /// The reason in words.
    pub reason: String,
}

impl UnreadableReasonResponse {
    pub fn of_codes(protocol: u8, reason: u8, detail: u64) -> Result<Self> {
        Ok(Self {
            protocol_code: protocol,
            protocol: protocol_name(protocol)?,
            reason_code: reason,
            detail,
            reason: reason_words(reason, detail)?,
        })
    }

    pub fn of_marker(marker: &UnreadableProtocolMarker) -> Result<Self> {
        Self::of_codes(marker.protocol, marker.reason, marker.detail)
    }
}

/// A cell detail's `unreadable`: the protocol whose type script the cell is
/// under and why the read refused it. `infrastructure` is the protocol's own
/// cell that is never an item (the DAS root AccountCell).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnreadableCellResponse {
    #[serde(flatten)]
    pub reason: UnreadableReasonResponse,
    pub infrastructure: bool,
}

/// The read's verdict on the cell at `(tx_hash, output_index)`, held to what
/// the store recorded of it: the indexer records each output its read refuses
/// (a marker, or the infrastructure kind), from the same read. Any other
/// record is the store disagreeing with the read, refused naming the cell.
pub fn unreadable_cell(
    store: &CkbadgerStore,
    tx_hash: &[u8],
    output_index: i16,
    cell: &UnreadableProtocolCell,
) -> Result<UnreadableCellResponse> {
    let read = cell.marker()?;
    let stored = store.never_an_item(tx_hash, output_index)?;
    let agrees = match (&read, &stored) {
        (Some(read), Some(NeverAnItem::Unreadable(stored))) => read == stored,
        (None, Some(NeverAnItem::Infrastructure)) => true,
        _ => false,
    };
    ensure!(
        agrees,
        "cell 0x{}:{output_index}: the read refuses it ({}: {}{}), the store records {stored:?}",
        hex::encode(tx_hash),
        cell.protocol,
        cell.reason,
        if cell.infrastructure {
            ", infrastructure"
        } else {
            ""
        },
    );
    Ok(UnreadableCellResponse {
        reason: UnreadableReasonResponse::of_codes(
            protocol_code(cell.protocol)?,
            cell.reason.code(),
            cell.reason.detail(),
        )?,
        infrastructure: cell.infrastructure,
    })
}

/// An out point the read refused, with why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnreadableOutPointResponse {
    pub tx_hash: String,
    pub output_index: i16,
    #[serde(flatten)]
    pub reason: UnreadableReasonResponse,
}

impl UnreadableOutPointResponse {
    pub fn new(
        tx_hash: &[u8],
        output_index: i16,
        marker: &UnreadableProtocolMarker,
    ) -> Result<Self> {
        Ok(Self {
            tx_hash: format!("0x{}", hex::encode(tx_hash)),
            output_index,
            reason: UnreadableReasonResponse::of_marker(marker)?,
        })
    }
}

/// An item's unread mark as the answers give it: the transaction that
/// consumed the item's last readable cell and created, under its type script,
/// a cell the read refused, by its block and position. An item's row keeps
/// the last state the read read; the mark says it is that.
///
/// A list row carries the mark as its row holds it ([`row_mark`]); an item's
/// detail adds the transaction's hash and every output of it the read
/// refused, with why ([`mark_response`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnreadMarkResponse {
    pub block_number: i64,
    pub tx_index: u32,
    /// Details only: the transaction's hash.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tx_hash: Option<String>,
    /// Details only: every output of that transaction the read refused, in
    /// output order (at least one: the freeze needs one).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cells: Option<Vec<UnreadableOutPointResponse>>,
}

/// A list row's mark: what the row holds, no read.
pub fn row_mark(mark: Option<&UnreadMark>) -> Option<UnreadMarkResponse> {
    mark.map(|mark| UnreadMarkResponse {
        block_number: mark.block_number,
        tx_index: mark.tx_index,
        tx_hash: None,
        cells: None,
    })
}

/// A detail's mark: its transaction from `tx_index` (by block and position),
/// and that transaction's outputs that carry the unreadable-protocol marker.
/// A mark naming no transaction, or one with no such output, is the store
/// contradicting itself.
pub fn mark_response(store: &CkbadgerStore, mark: &UnreadMark) -> Result<UnreadMarkResponse> {
    let context = || {
        format!(
            "unread mark (block {}, transaction {})",
            mark.block_number, mark.tx_index
        )
    };
    let tx_index = i32::try_from(mark.tx_index).with_context(context)?;
    let Some(entry) = store
        .get_tx_index(mark.block_number, tx_index)
        .with_context(context)?
    else {
        bail!("{}: the store holds no such transaction", context());
    };
    let mut cells = Vec::new();
    for output_index in 0..entry.outputs_count {
        if let Some(marker) = store
            .get_unreadable_protocol_outpoint(&entry.tx_hash, output_index)
            .with_context(context)?
        {
            cells.push(UnreadableOutPointResponse::new(
                &entry.tx_hash,
                output_index,
                &marker,
            )?);
        }
    }
    ensure!(
        !cells.is_empty(),
        "{}: its transaction 0x{} has no output the read refused",
        context(),
        hex::encode(entry.tx_hash)
    );
    Ok(UnreadMarkResponse {
        block_number: mark.block_number,
        tx_index: mark.tx_index,
        tx_hash: Some(format!("0x{}", hex::encode(entry.tx_hash))),
        cells: Some(cells),
    })
}

/// Whether an item has a live cell the read reads: it is live and not frozen.
/// A frozen item's row is live as the read last read it, and the cell it last
/// read is spent: every answer that looks up an item's live cell asks this.
pub fn reads_live(is_live: bool, unread: Option<&UnreadMark>) -> bool {
    is_live && unread.is_none()
}

/// THE agreement of an item's live flag with its last readable cell (whether
/// that cell is live, and the hash of the transaction that spent it): a live
/// item's last cell is live and a gone one's is not, unless the item is
/// frozen (`mark`, a detail's: its row keeps the last state the read read,
/// live), whose last readable cell was spent by the transaction its mark
/// names. Anything else is the store contradicting itself, which the caller
/// refuses.
pub fn last_cell_agrees(
    is_live: bool,
    mark: Option<&UnreadMarkResponse>,
    last_is_live: bool,
    last_consumed_by_tx: Option<&str>,
) -> bool {
    match mark {
        Some(mark) => {
            is_live
                && !last_is_live
                && mark.tx_hash.is_some()
                && last_consumed_by_tx == mark.tx_hash.as_deref()
        }
        None => last_is_live == is_live,
    }
}

/// [`mark_response`] of an optional mark.
pub fn detail_mark(
    store: &CkbadgerStore,
    mark: Option<&UnreadMark>,
) -> Result<Option<UnreadMarkResponse>> {
    mark.map(|mark| mark_response(store, mark)).transpose()
}

/// How many unreadable-protocol markers one step of a walk of them reads.
pub const MARKER_PAGE: usize = 1_000;

/// The type script hashes of the marked cells each transaction consumed, by
/// its canonical position ([`unreadable_inputs_at`]).
pub type UnreadableInputs = HashMap<(i64, i32), Vec<[u8; 32]>>;

/// The type script hashes of the cells carrying the unreadable-protocol
/// marker that each transaction at `positions` consumed: what both sync paths
/// give the way-back rule as a transaction's unreadable inputs
/// (`protocol_cell::reads_back_with_consumed_side`), from the store's rows.
/// Every position has its entry, empty where it consumed none. The store
/// keeps no transaction's inputs, so this is one walk of the markers in pages
/// of [`MARKER_PAGE`] (each page's spends in one `consumed_cells` read), and
/// the type script of each marked cell a position consumed: linear in the
/// markers. `cells` is the append-only store (`CF_CELLS`).
pub fn unreadable_inputs_at(
    store: &CkbadgerStore,
    cells: &CkbadgerStore,
    positions: &HashSet<(i64, i32)>,
) -> Result<UnreadableInputs> {
    let mut inputs: UnreadableInputs = positions
        .iter()
        .map(|position| (*position, Vec::new()))
        .collect();
    if positions.is_empty() {
        return Ok(inputs);
    }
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
        let outpoints: Vec<(&[u8], i16)> = page
            .iter()
            .map(|((tx, index), _)| (tx.as_slice(), *index))
            .collect();
        let spent = store.get_consumed_cell_meta_batch(&outpoints, cells)?;
        for ((tx, index), _) in &page {
            let Some(meta) = spent.get(&(tx.clone(), *index)) else {
                continue;
            };
            let Some(consumed) = inputs.get_mut(&meta.consumer_position()) else {
                continue;
            };
            let script = cells
                .get_cell_by_outpoint_key(&ckbadger_store::keys::encode_outpoint(tx, *index))?
                .and_then(|cell| cell.type_script_hash())
                .with_context(|| {
                    format!(
                        "unreadable-protocol marker 0x{}:{index} names no stored cell with a \
                         type script",
                        hex::encode(tx)
                    )
                })?;
            consumed.push(script);
        }
        if page.len() < MARKER_PAGE {
            break;
        }
    }
    Ok(inputs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ckbadger_indexer::parser::dotcell::DotCellNameError;
    use ckbadger_indexer::parser::protocol_cell::UnreadableReason;
    use ckbadger_store::unread::{protocol_code, reason_code};
    use ckbadger_store::{StoreBatch, TxIndexEntry};

    fn store() -> (tempfile::TempDir, CkbadgerStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        (dir, store)
    }

    /// The read's verdict on a `.cell` name whose first byte is 0x05, one it
    /// does not know. Re-pointed (lane "protocol drift", V): it was layout
    /// 4's first byte, which the read reads now.
    fn unknown_first_byte() -> UnreadableProtocolCell {
        UnreadableProtocolCell {
            protocol: ckbadger_indexer::parser::protocol_cell::DOTCELL_NAME,
            reason: UnreadableReason::DotCellName(DotCellNameError::UnsupportedLayout {
                first_byte: 0x05,
            }),
            infrastructure: false,
        }
    }

    fn unknown_first_byte_marker() -> UnreadableProtocolMarker {
        UnreadableProtocolMarker::new(
            protocol_code::DOTCELL_NAME,
            reason_code::DOTCELL_UNSUPPORTED_LAYOUT,
            5,
        )
        .unwrap()
    }

    fn put_tx(batch: &mut StoreBatch, tx: [u8; 32], block: i64, index: i32, outputs: i16) {
        batch.put_tx_index(
            block,
            index,
            &TxIndexEntry {
                tx_hash: tx,
                is_cellbase: false,
                timestamp: 0,
                inputs_count: 1,
                outputs_count: outputs,
                fee: 0,
                tx_size: 1,
                cycles: None,
                semantic_tags: 0,
            },
        );
    }

    /// The read's verdict is answered by its codes and words when the store
    /// recorded the same marker; a store that recorded none, or another, is
    /// refused naming the cell.
    #[test]
    fn a_cells_verdict_is_the_reads_held_to_the_stores_record() {
        let (_dir, store) = store();
        let tx = [0x13u8; 32];
        let mut batch = StoreBatch::new(&store);
        batch.put_unreadable_protocol_outpoint(&tx, 0, &unknown_first_byte_marker());
        batch.put_unreadable_protocol_outpoint(
            &tx,
            1,
            &UnreadableProtocolMarker::new(
                protocol_code::DOTCELL_NAME,
                reason_code::DOTCELL_UNSUPPORTED_LAYOUT,
                6,
            )
            .unwrap(),
        );
        batch.commit().unwrap();
        let answer = unreadable_cell(&store, &tx, 0, &unknown_first_byte()).unwrap();
        assert_eq!(
            serde_json::to_value(&answer).unwrap(),
            serde_json::json!({
                "protocolCode": 9,
                "protocol": ".cell name",
                "reasonCode": 22,
                "detail": 5,
                "reason": "dotcell first byte 0x05 unsupported (the read knows 0x03, 0x04, 0x83, 0x84)",
                "infrastructure": false,
            })
        );
        for (index, recorded) in [(1, "detail: 6"), (2, "None")] {
            let error = unreadable_cell(&store, &tx, index, &unknown_first_byte())
                .unwrap_err()
                .to_string();
            assert!(
                error.contains(&format!("{}:{index}", hex::encode(tx))),
                "{error}"
            );
            assert!(error.contains("dotcell first byte 0x05"), "{error}");
            assert!(error.contains(recorded), "{error}");
        }
    }

    /// A mark is answered with its transaction's hash and every output of it
    /// the read refused; a mark whose transaction the store lacks, or which
    /// has no such output, is refused naming the mark.
    #[test]
    fn a_mark_names_its_transaction_and_the_cells_the_read_refused() {
        let (_dir, store) = store();
        let tx = [0x13u8; 32];
        let plain = [0x14u8; 32];
        let mut batch = StoreBatch::new(&store);
        put_tx(&mut batch, tx, 23_206_788, 1, 3);
        put_tx(&mut batch, plain, 23_206_790, 0, 1);
        batch.put_unreadable_protocol_outpoint(&tx, 0, &unknown_first_byte_marker());
        batch.put_unreadable_protocol_outpoint(&tx, 2, &unknown_first_byte_marker());
        batch.commit().unwrap();
        let mark = |block_number, tx_index| UnreadMark {
            block_number,
            tx_index,
            capacity: 20_500_000_000,
            occupied_capacity: 20_500_000_000,
            // The frozen cell's lock hash (lane "protocol drift", S); no
            // answer of a mark carries it.
            lock_hash: [0x58; 32],
        };
        let answer = mark_response(&store, &mark(23_206_788, 1)).unwrap();
        assert_eq!(answer.tx_hash, Some(format!("0x{}", hex::encode(tx))));
        assert_eq!(
            answer
                .cells
                .unwrap()
                .iter()
                .map(|cell| (cell.output_index, cell.reason.reason.as_str()))
                .collect::<Vec<_>>(),
            vec![
                (
                    0,
                    "dotcell first byte 0x05 unsupported (the read knows 0x03, 0x04, 0x83, 0x84)"
                ),
                (
                    2,
                    "dotcell first byte 0x05 unsupported (the read knows 0x03, 0x04, 0x83, 0x84)"
                ),
            ]
        );
        let missing = mark_response(&store, &mark(23_206_788, 2))
            .unwrap_err()
            .to_string();
        assert!(
            missing.contains("block 23206788, transaction 2"),
            "{missing}"
        );
        assert!(missing.contains("no such transaction"), "{missing}");
        let none = mark_response(&store, &mark(23_206_790, 0))
            .unwrap_err()
            .to_string();
        assert!(none.contains("has no output the read refused"), "{none}");
        assert!(none.contains(&hex::encode(plain)), "{none}");
    }
}
