//! THE pairing of a Type ID entry with the code cell that made it (polish
//! lane H3, fix round, READ-H3 H6): one function both routes that read
//! `ScriptVersionInfo.type_id_deployments` use, `/hardforks` (each binding's
//! code cell) and a script's history (its "deployed by type" markers).
//!
//! An entry `(reference, block)` of a version's `type_id_deployments` says
//! that in `block` a code cell holding the version was created under a Type ID
//! type script whose hash is `reference` (the indexer writes one entry a
//! Type ID and block, both sync paths, undone with its block). The cell that
//! made it is the first such cell of that block by transaction index and
//! output; a later one in the same block is the same code re-created.

/// One code cell of a version, as the pairing reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryCandidate {
    pub tx_hash: Vec<u8>,
    pub output_index: i16,
    /// The block the cell was created in.
    pub block: i64,
    /// The creating transaction's index in its block.
    pub tx_index: u32,
    /// The hash of the cell's type script; `None` for a cell without one.
    pub type_script_hash: Option<[u8; 32]>,
}

/// The code cell that made the entry (`reference`, `block`): among
/// `candidates` (code cells of the entry's version), the first by
/// (transaction index, output) created at `block` under a type script whose
/// hash is `reference`. `None` when no candidate is; a caller that holds every
/// code cell of the version in that block refuses the entry then (no sync
/// leaves an entry without its cell), naming the version, the Type ID and the
/// block.
pub fn type_id_entry_cell<'a>(
    candidates: &'a [EntryCandidate],
    reference: &[u8],
    block: i64,
) -> Option<&'a EntryCandidate> {
    candidates
        .iter()
        .filter(|cell| {
            cell.block == block
                && cell
                    .type_script_hash
                    .is_some_and(|hash| hash.as_slice() == reference)
        })
        .min_by_key(|cell| (cell.tx_index, cell.output_index))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(
        tx: u8,
        output: i16,
        block: i64,
        tx_index: u32,
        type_hash: Option<u8>,
    ) -> EntryCandidate {
        EntryCandidate {
            tx_hash: vec![tx; 32],
            output_index: output,
            block,
            tx_index,
            type_script_hash: type_hash.map(|byte| [byte; 32]),
        }
    }

    /// The entry's cell is under the Type ID, in the entry's block: a plain
    /// copy earlier in the same block, a cell under another type script, and a
    /// cell under the Type ID in another block are not it.
    #[test]
    fn an_entry_pairs_with_the_cell_under_its_type_id_in_its_block() {
        let candidates = [
            cell(0x01, 0, 10, 0, None),
            cell(0x02, 0, 10, 1, Some(0x99)),
            cell(0x03, 1, 10, 2, Some(0x77)),
            cell(0x04, 0, 12, 0, Some(0x77)),
        ];
        assert_eq!(
            type_id_entry_cell(&candidates, &[0x77; 32], 10),
            Some(&candidates[2])
        );
        assert_eq!(
            type_id_entry_cell(&candidates, &[0x77; 32], 12),
            Some(&candidates[3])
        );
    }

    /// Two cells of the version under the Type ID in one block: the first by
    /// transaction index, then output, made the entry; the other re-created it.
    #[test]
    fn the_first_cell_of_its_block_made_the_entry() {
        let candidates = [
            cell(0x05, 0, 20, 3, Some(0x77)),
            cell(0x06, 2, 20, 1, Some(0x77)),
            cell(0x06, 1, 20, 1, Some(0x77)),
        ];
        assert_eq!(
            type_id_entry_cell(&candidates, &[0x77; 32], 20),
            Some(&candidates[2])
        );
    }

    /// A block whose code cells of the version stand under no type script, or
    /// under another one, holds no cell for the entry.
    #[test]
    fn no_cell_under_the_type_id_pairs_with_none() {
        let candidates = [cell(0x07, 0, 30, 0, None), cell(0x08, 0, 30, 1, Some(0x99))];
        assert_eq!(type_id_entry_cell(&candidates, &[0x77; 32], 30), None);
        assert_eq!(type_id_entry_cell(&[], &[0x77; 32], 30), None);
    }
}
