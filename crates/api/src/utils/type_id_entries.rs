//! THE reading of a Type ID entry's code cells (polish lane H3, fix rounds:
//! READ-H3 H6, READ-H3-2 R1): one function both routes that read
//! `ScriptVersionInfo.type_id_deployments` use, `/hardforks` (where a Type ID
//! starts running a version) and a script's history (every code cell a
//! deployment, with its consumption). Each route asks its own question of the
//! same checked list.
//!
//! An entry `(reference, block)` of a version's `type_id_deployments` says
//! that `block` created at least one code cell holding the version under a
//! Type ID type script whose hash is `reference`: the indexer writes one entry
//! a version, Type ID and block (both sync paths, undone with its block),
//! however many such cells the block created. A block can create several: the
//! same code re-created by a later transaction of the block (a new lock or
//! capacity), or the version returned to after another one in between. The
//! entry stands for all of them.

/// One code cell of a version, as the entry reading reads it.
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

/// Every code cell the entry (`reference`, `block`) stands for, in chain order
/// (transaction index, then output): among `candidates` (code cells of the
/// entry's version), those created at `block` under a type script whose hash
/// is `reference`. Empty when none is: a caller that holds every code cell of
/// the version in that block and needs the entry's cells refuses the entry
/// then (no sync leaves an entry without its cell), naming the version, the
/// Type ID and the block.
pub fn type_id_entry_cells<'a>(
    candidates: &'a [EntryCandidate],
    reference: &[u8],
    block: i64,
) -> Vec<&'a EntryCandidate> {
    let mut cells: Vec<&EntryCandidate> = candidates
        .iter()
        .filter(|cell| {
            cell.block == block
                && cell
                    .type_script_hash
                    .is_some_and(|hash| hash.as_slice() == reference)
        })
        .collect();
    cells.sort_by_key(|cell| (cell.tx_index, cell.output_index));
    cells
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

    /// The entry's cells are under the Type ID, in the entry's block: a plain
    /// copy earlier in the same block, a cell under another type script, and a
    /// cell under the Type ID in another block are not among them.
    #[test]
    fn an_entry_stands_for_the_cells_under_its_type_id_in_its_block() {
        let candidates = [
            cell(0x01, 0, 10, 0, None),
            cell(0x02, 0, 10, 1, Some(0x99)),
            cell(0x03, 1, 10, 2, Some(0x77)),
            cell(0x04, 0, 12, 0, Some(0x77)),
        ];
        assert_eq!(
            type_id_entry_cells(&candidates, &[0x77; 32], 10),
            vec![&candidates[2]]
        );
        assert_eq!(
            type_id_entry_cells(&candidates, &[0x77; 32], 12),
            vec![&candidates[3]]
        );
    }

    /// Several cells of the version under the Type ID in one block (a
    /// re-creation, a return after another version): the entry stands for
    /// every one, in chain order by transaction index, then output.
    #[test]
    fn an_entry_stands_for_every_cell_of_its_block_in_chain_order() {
        let candidates = [
            cell(0x05, 0, 20, 3, Some(0x77)),
            cell(0x06, 2, 20, 1, Some(0x77)),
            cell(0x06, 1, 20, 1, Some(0x77)),
        ];
        assert_eq!(
            type_id_entry_cells(&candidates, &[0x77; 32], 20),
            vec![&candidates[2], &candidates[1], &candidates[0]]
        );
    }

    /// A block whose code cells of the version stand under no type script, or
    /// under another one, holds no cell for the entry.
    #[test]
    fn no_cell_under_the_type_id_is_an_empty_list() {
        let candidates = [cell(0x07, 0, 30, 0, None), cell(0x08, 0, 30, 1, Some(0x99))];
        assert!(type_id_entry_cells(&candidates, &[0x77; 32], 30).is_empty());
        assert!(type_id_entry_cells(&[], &[0x77; 32], 30).is_empty());
    }
}
