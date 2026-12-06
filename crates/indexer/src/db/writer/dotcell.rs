//! Live-sync writer for `.cell` (DotCell) names.
//!
//! Mirrors the did:ckb identity writer: every key it touches written in the
//! block's scope (the block journal records its previous value), checked
//! arithmetic on every counter, and the owner index keyed by the owner's
//! 20-byte prefix (the whole owner under data layout 3, the first 20 bytes of
//! the whole lock hash under layout 4), so one holder's names of both layouts
//! are one holder's. The ring root is protocol infrastructure and deliberately
//! never becomes an identity.

use anyhow::{anyhow, bail, Result};

use ckbadger_store::batch::StoreBatch;
use ckbadger_store::keys;
use ckbadger_store::types::{
    derive_dotcell_id, DotCellNameData, DotCellRecord, DotCellRingRoot, IdentityEntry,
    IdentityExtra, IdentityStandard, DOTCELL_SENTINEL_COLLECTION,
};

use super::spore::{IdentityOwnerKeyKind, SporeBatchState};
use super::BatchWriter;

/// `blake2b("")[..20]` — the id every namespace's ring root carries.
pub(crate) fn dotcell_root_id() -> [u8; 20] {
    derive_dotcell_id("")
}

fn checked_inc(current: i64, label: &str, id: &[u8]) -> Result<i64> {
    current.checked_add(1).ok_or_else(|| {
        anyhow!(
            "{label} overflow: id=0x{}, current={current}",
            hex::encode(id)
        )
    })
}

/// A `.cell` aggregate count going below zero is rebuild-required, like
/// its did:ckb and spore siblings (finding 13).
fn checked_dec(current: i64, label: &str, id: &[u8]) -> Result<i64> {
    if current <= 0 {
        return Err(super::aggregate_underflow(format!(
            "{label} underflow: id=0x{}, current={current}",
            hex::encode(id)
        )));
    }
    Ok(current - 1)
}

impl BatchWriter {
    /// Index one `.cell` name cell (or record the ring root it is). The name
    /// was read under the network's namespace (`protocol_cell::read_dotcell`):
    /// a Cells Account cell under other args has no name and never comes here
    /// (re-sync round C, rule 4).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn insert_dotcell_name(
        &self,
        name: &DotCellNameData,
        records: &[DotCellRecord],
        namespace_args: &[u8; 20],
        tx_hash: &[u8],
        output_index: i16,
        block_number: i64,
        block_timestamp_ms: i64,
        batch: &mut StoreBatch,
        state: &mut SporeBatchState,
    ) -> Result<()> {
        super::ensure_outpoint_indexable_item_id(&name.id, "dotcell", tx_hash, output_index)?;

        if name.is_root() {
            // Protocol infrastructure: the ring root has no owner and is not a
            // name anyone holds. It still needs a reverse index row so its
            // re-creation resolves on the consume side.
            let previous = state.get_dotcell_ring(self.store.as_ref(), namespace_args)?;
            let root = DotCellRingRoot {
                unread: None,
                root_tx_hash: tx_hash.to_vec(),
                root_output_index: output_index,
                first_id: name.next_id,
                created_at_block: previous
                    .as_ref()
                    .map(|p| p.created_at_block)
                    .unwrap_or(block_number),
            };
            batch.put_dotcell_ring(namespace_args, &root);
            state.put_dotcell_ring(namespace_args, root);
            let root_id = dotcell_root_id();
            self.put_object_outpoint_rows(
                keys::ItemById::DotCell,
                &root_id,
                tx_hash,
                output_index,
                batch,
                state,
            )?;
            return Ok(());
        }

        // The name's own row (`identity_data` under (DotCell, id)): another
        // standard's item of the same id bytes — the `.bit` account
        // `alice.bit` beside the sub-name `alice` under `bit` — is another row.
        let existing =
            state.get_identity(self.store.as_ref(), IdentityStandard::DotCell, &name.id)?;
        let was_live = existing.as_ref().is_some_and(|e| e.is_live);
        let old_owner20 = existing
            .as_ref()
            .filter(|_| was_live)
            .map(|e| dotcell_owner20(&e.extra, &name.id))
            .transpose()?;
        let new_owner20 = name.owner.prefix20();
        let holding_starts_here =
            dotcell_holding_starts_here(existing.as_ref(), name, block_timestamp_ms)?;

        let entry = IdentityEntry {
            unread: None,
            standard: IdentityStandard::DotCell,
            owner_lock_hash: dotcell_owner_lock_hash(name),
            name: Some(format!("{}.cell", name.label)),
            is_live: true,
            created_at_block: match existing.as_ref() {
                Some(e) if !holding_starts_here => e.created_at_block,
                _ => block_number,
            },
            created_at_tx: match existing.as_ref() {
                Some(e) if !holding_starts_here => e.created_at_tx.clone(),
                _ => tx_hash.to_vec(),
            },
            extra: IdentityExtra::DotCell {
                label: name.label.clone(),
                namespace_args: *namespace_args,
                first_byte: name.first_byte,
                expired_at: name.expired_at,
                owner: name.owner,
                manager: name.manager,
                next_id: name.next_id,
                records_hash: name.records_hash,
                records: records.to_vec(),
                parent_id: name.parent_id(),
            },
        };
        batch.put_identity(&name.id, &entry);
        state.put_identity(&name.id, entry);
        self.put_object_outpoint_rows(
            keys::ItemById::DotCell,
            &name.id,
            tx_hash,
            output_index,
            batch,
            state,
        )?;

        // Owner index (an empty value: the key is the fact), keyed by the
        // owner's prefix: an owner that keeps its prefix across a layout 3 →
        // 4 rewrite keeps its row.
        if let Some(old) = old_owner20 {
            if old != new_owner20 {
                batch.delete_dotcell_name_by_owner(&old, &name.id);
            }
        }
        if old_owner20 != Some(new_owner20) {
            batch.put_dotcell_name_by_owner(&new_owner20, &name.id);
        }

        // Sub-names are listed under their parent through the same
        // collection index, keyed by the parent's padded id.
        if existing.is_none() {
            if let Some(parent) = name.parent_id() {
                batch.put_identity_by_collection(&keys::pad_id_32(&parent), &name.id);
            }
        }

        let collection = &DOTCELL_SENTINEL_COLLECTION;
        let mut agg = state.get_identity_agg(self.store.as_ref(), collection)?;
        if agg.standard == IdentityStandard::default() && agg.total_count == 0 {
            agg.standard = IdentityStandard::DotCell;
            agg.name = Some(".cell".to_string());
        }
        if existing.is_none() {
            batch.put_identity_by_collection(collection, &name.id);
            agg.total_count = checked_inc(agg.total_count, "dotcell total_count", &name.id)?;
            agg.live_count = checked_inc(agg.live_count, "dotcell live_count", &name.id)?;
        } else if !was_live {
            agg.live_count =
                checked_inc(agg.live_count, "dotcell live_count on reactivate", &name.id)?;
        }
        self.apply_identity_owner_transition(
            collection,
            IdentityOwnerKeyKind::Prefix20,
            old_owner20.as_ref().map(|o| &o[..]),
            Some(&new_owner20[..]),
            &mut agg,
            batch,
            state,
        )?;
        state.put_identity_agg(collection, agg, batch);
        Ok(())
    }

    /// A frozen `.cell` name's frozen state (store layout 15): its name as
    /// its row keeps it, when the row carries the unread mark, else `None`.
    pub(crate) fn frozen_dotcell_name(
        &self,
        id: &[u8; 20],
        state: &mut SporeBatchState,
    ) -> Result<Option<DotCellNameData>> {
        self.frozen_identity_row(IdentityStandard::DotCell, id, state)?
            .map(|entry| dotcell_name_from_extra(&entry.extra, id))
            .transpose()
    }

    /// Freeze a `.cell` name, or its namespace's ring root (the freeze rule,
    /// `protocol_cell::freezes`): the name's row gets the unread mark and the
    /// `.cell` collection aggregate counts it unread; the ring root's row
    /// keeps the last readable root and gets the mark. Nothing else changes.
    /// Returns the name's state, which the classifier reads as the consumed
    /// side (`None` for the ring root, which owns no identity state, as
    /// [`Self::consume_dotcell_name`] returns).
    pub(crate) fn freeze_dotcell_name(
        &self,
        id: &[u8; 20],
        namespace: &[u8; 20],
        mark: ckbadger_store::UnreadMark,
        batch: &mut StoreBatch,
        state: &mut SporeBatchState,
    ) -> Result<Option<DotCellNameData>> {
        if *id == dotcell_root_id() {
            let mut root = state
                .get_dotcell_ring(self.store.as_ref(), namespace)?
                .ok_or_else(|| {
                    anyhow!(
                        "frozen .cell ring root of namespace 0x{} has no ring row: block={} tx_index={}",
                        hex::encode(namespace),
                        mark.block_number,
                        mark.tx_index
                    )
                })?;
            root.unread = Some(ckbadger_store::UnreadMark::after_freeze(root.unread, mark)?.0);
            batch.put_dotcell_ring(namespace, &root);
            state.put_dotcell_ring(namespace, root);
            return Ok(None);
        }
        let entry = state
            .get_identity(self.store.as_ref(), IdentityStandard::DotCell, id)?
            .ok_or_else(|| {
                super::dotbit::missing_identity_at_consume(IdentityStandard::DotCell, id)
            })?;
        let previous = dotcell_name_from_extra(&entry.extra, id)?;
        self.freeze_identity(IdentityStandard::DotCell, id, mark, batch, state)?;
        Ok(Some(previous))
    }

    /// Mark a `.cell` name consumed and return the state it had, which the
    /// activity builder needs: an input cell reaches it without its data.
    pub(crate) fn consume_dotcell_name(
        &self,
        id: &[u8; 20],
        batch: &mut StoreBatch,
        state: &mut SporeBatchState,
    ) -> Result<Option<DotCellNameData>> {
        if *id == dotcell_root_id() {
            // The ring root is re-created by every registration; it owns no
            // identity state to consume.
            return Ok(None);
        }
        let mut entry = state
            .get_identity(self.store.as_ref(), IdentityStandard::DotCell, id)?
            .ok_or_else(|| {
                super::dotbit::missing_identity_at_consume(IdentityStandard::DotCell, id)
            })?;
        if !entry.is_live {
            bail!(
                "dotcell identity already consumed: id=0x{}",
                hex::encode(id)
            );
        }
        let previous = dotcell_name_from_extra(&entry.extra, id)?;
        let old_owner = previous.owner.prefix20();

        // The extra's owner stays as it was so a recycled name can still show
        // its last owner; the live index and counters drop it, and so does
        // `owner_lock_hash`, which names a current holder only (as for every
        // identity standard).
        entry.is_live = false;
        entry.owner_lock_hash = None;
        batch.put_identity(id, &entry);
        state.put_identity(id, entry);

        batch.delete_dotcell_name_by_owner(&old_owner, id);

        let collection = &DOTCELL_SENTINEL_COLLECTION;
        let mut agg = state.get_identity_agg(self.store.as_ref(), collection)?;
        agg.live_count = checked_dec(agg.live_count, "dotcell live_count on consume", id)?;
        self.apply_identity_owner_transition(
            collection,
            IdentityOwnerKeyKind::Prefix20,
            Some(&old_owner[..]),
            None,
            &mut agg,
            batch,
            state,
        )?;
        state.put_identity_agg(collection, agg, batch);
        Ok(Some(previous))
    }
}

/// `IdentityEntry.owner_lock_hash` of a live `.cell` name: the owner's whole
/// lock hash where its layout stores one (layout 4), else `None` (layout 3
/// stores 20 bytes; a padded 32-byte value would be a lock hash nobody can
/// look up). The ONE derivation, both sync paths' inserts write it; a consume
/// clears it (the extra keeps the last owner).
pub(crate) fn dotcell_owner_lock_hash(name: &DotCellNameData) -> Option<Vec<u8>> {
    match name.owner {
        ckbadger_store::types::ParticipantId::Lock(hash) => Some(hash.to_vec()),
        ckbadger_store::types::ParticipantId::LockPrefix(_) => None,
    }
}

/// Whether writing `name` starts a new holding of an already-known name: a
/// takeover of a lapsed name (`is_expired_takeover`, the classifier's own
/// rule), whose `created_at` restarts at the takeover. Both sync paths decide
/// `created_at` through here.
pub(crate) fn dotcell_holding_starts_here(
    existing: Option<&IdentityEntry>,
    name: &DotCellNameData,
    block_timestamp_ms: i64,
) -> Result<bool> {
    let Some(entry) = existing else {
        return Ok(false);
    };
    match &entry.extra {
        IdentityExtra::DotCell {
            expired_at, owner, ..
        } => super::dotcell_detector::is_expired_takeover(
            *expired_at,
            owner,
            &name.owner,
            block_timestamp_ms,
        ),
        other => Err(anyhow!(
            "dotcell identity 0x{} carries {:?} instead of DotCell extra",
            hex::encode(name.id),
            std::mem::discriminant(other)
        )),
    }
}

/// The owner index key of a name's row: its owner's 20-byte prefix.
fn dotcell_owner20(extra: &IdentityExtra, id: &[u8; 20]) -> Result<[u8; 20]> {
    match extra {
        IdentityExtra::DotCell { owner, .. } => Ok(owner.prefix20()),
        other => Err(anyhow!(
            "dotcell identity 0x{} carries {:?} instead of DotCell extra",
            hex::encode(id),
            std::mem::discriminant(other)
        )),
    }
}

/// Rebuild the on-chain name data from the identity entry the indexer wrote
/// when the cell was created. This is what makes the live path's input view
/// equal to the bulk path's, which reads the same fields from stored facts.
/// The one path from a `.cell` row to its name: the live path's consumes and
/// way back read it here, and so does the API's tx-pool mirror for a frozen
/// name a pending transaction reads back (`db::dotcell_name_from_extra`).
pub fn dotcell_name_from_extra(extra: &IdentityExtra, id: &[u8; 20]) -> Result<DotCellNameData> {
    match extra {
        IdentityExtra::DotCell {
            label,
            first_byte,
            expired_at,
            owner,
            manager,
            next_id,
            records_hash,
            ..
        } => {
            let derived = derive_dotcell_id(label);
            if derived != *id {
                bail!(
                    "dotcell identity 0x{} stores label {:?}, which hashes to 0x{}",
                    hex::encode(id),
                    label,
                    hex::encode(derived)
                );
            }
            Ok(DotCellNameData {
                first_byte: *first_byte,
                records_hash: *records_hash,
                next_id: *next_id,
                expired_at: *expired_at,
                owner: *owner,
                manager: *manager,
                label: label.clone(),
                id: *id,
            })
        }
        other => Err(anyhow!(
            "dotcell identity 0x{} carries {:?} instead of DotCell extra",
            hex::encode(id),
            std::mem::discriminant(other)
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::test_helpers::real_dotcell as fixture;
    use crate::parser::{DotCellNameData, DotCellParser};
    use crate::rpc::parse_hex_to_bytes;
    use ckbadger_store::batch::StoreBatch;
    use ckbadger_store::types::{
        IdentityExtra, IdentityStandard, ParticipantId, DOTCELL_SENTINEL_COLLECTION,
    };
    use ckbadger_store::CkbadgerStore;
    use std::sync::Arc;

    use crate::db::writer::entity_stats::SharedEntityStatsOverlay;
    use crate::db::writer::BatchWriter;

    /// Finding 13: a `.cell` aggregate count going below zero is
    /// rebuild-required, like its did:ckb and spore siblings.
    #[test]
    fn a_dotcell_count_underflow_is_rebuild_required() {
        assert_eq!(
            checked_dec(2, "dotcell live_count", &[0x01; 20]).unwrap(),
            1
        );
        let err = checked_dec(0, "dotcell live_count on consume", &[0x02; 20]).unwrap_err();
        assert!(crate::lifecycle::is_rebuild_required(&err), "{err:#}");
        let text = err.to_string();
        assert!(
            text.contains("dotcell live_count on consume underflow"),
            "{text}"
        );
        assert!(text.contains(&hex::encode([0x02; 20])), "{text}");
    }

    /// 2023-11-14: every fixture name's expiry lies after this, so no test
    /// write here is a takeover unless it says so.
    const TEST_BLOCK_TIME_MS: i64 = 1_700_000_000_000;

    fn writer_for_test() -> (Arc<CkbadgerStore>, BatchWriter, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        (store, writer, dir)
    }

    fn new_state(writer: &BatchWriter) -> SporeBatchState {
        writer.new_spore_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap())
    }

    fn mainnet_namespace() -> [u8; 20] {
        parse_hex_to_bytes(fixture::NAMESPACE_ARGS_MAINNET)
            .try_into()
            .unwrap()
    }

    fn hex20(hex: &str) -> [u8; 20] {
        parse_hex_to_bytes(hex).try_into().unwrap()
    }

    /// `support.cell`, exactly as mainnet block 20,518,306 wrote it.
    fn support_name() -> DotCellNameData {
        DotCellParser::parse_name_data(&parse_hex_to_bytes(fixture::M2_OUT1_DATA)).unwrap()
    }

    fn ring_root_name() -> DotCellNameData {
        DotCellParser::parse_name_data(&parse_hex_to_bytes(fixture::M1_OUT0_DATA)).unwrap()
    }

    #[test]
    fn insert_dotcell_name_writes_entry_index_owner_row_and_agg() {
        let (store, writer, _dir) = writer_for_test();
        let name = support_name();
        let tx_hash = parse_hex_to_bytes(fixture::M2_REGISTER_SUPPORT.tx_hash);
        let owner = hex20("0x57d926a44d83fc13b21ce037b1e31f4223e3c867");

        let mut batch = StoreBatch::new(writer.store());
        let mut state = new_state(&writer);
        writer
            .insert_dotcell_name(
                &name,
                &[],
                &mainnet_namespace(),
                &tx_hash,
                1,
                20_518_306,
                TEST_BLOCK_TIME_MS,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        let entry = store
            .get_identity(IdentityStandard::DotCell, &name.id)
            .unwrap()
            .expect("identity entry under the 20-byte name id");
        assert_eq!(entry.standard, IdentityStandard::DotCell);
        assert_eq!(entry.name.as_deref(), Some("support.cell"));
        assert!(entry.is_live);
        assert_eq!(
            entry.owner_lock_hash, None,
            "the chain gives a 20-byte prefix, never a full lock hash"
        );
        assert_eq!(entry.created_at_block, 20_518_306);
        assert_eq!(entry.created_at_tx, tx_hash);
        match &entry.extra {
            IdentityExtra::DotCell {
                label,
                namespace_args,
                first_byte,
                expired_at,
                owner: stored_owner,
                manager,
                next_id,
                records,
                parent_id,
                ..
            } => {
                assert_eq!(label, "support");
                assert_eq!(*namespace_args, mainnet_namespace());
                assert_eq!(*first_byte, 3);
                assert_eq!(*expired_at, 1_821_507_678);
                assert_eq!(*stored_owner, ParticipantId::LockPrefix(owner));
                assert_eq!(*manager, ParticipantId::LockPrefix(owner));
                assert_eq!(
                    next_id.to_vec(),
                    parse_hex_to_bytes("0x65b5fe7e7070b506f69bd8cabf9e427211106645")
                );
                assert!(records.is_empty());
                assert_eq!(*parent_id, None);
            }
            other => panic!("expected DotCell extra, got {other:?}"),
        }

        assert_eq!(
            store
                .list_identity_ids_by_collection(&DOTCELL_SENTINEL_COLLECTION, None, 10)
                .unwrap(),
            vec![name.id.to_vec()]
        );
        assert_eq!(
            store
                .list_dotcell_names_by_owner20(&owner, None, 10)
                .unwrap(),
            vec![name.id]
        );
        assert_eq!(
            store
                .get_dotcell_owner20_count(&DOTCELL_SENTINEL_COLLECTION, &owner)
                .unwrap(),
            1
        );

        let agg = store
            .get_identity_collection_aggregate(&DOTCELL_SENTINEL_COLLECTION)
            .unwrap()
            .expect("dotcell aggregate");
        assert_eq!(agg.standard, IdentityStandard::DotCell);
        assert_eq!(agg.name.as_deref(), Some(".cell"));
        assert_eq!(agg.total_count, 1);
        assert_eq!(agg.live_count, 1);
        assert_eq!(agg.holders_count, 1);

        assert_eq!(
            writer.get_spore_id_by_outpoint(&tx_hash, 1).unwrap(),
            Some(name.id.to_vec()),
            "the per-item activity feed reads the outpoint reverse index"
        );
    }

    #[test]
    fn ring_root_is_recorded_but_not_an_identity() {
        let (store, writer, _dir) = writer_for_test();
        let root = ring_root_name();
        let tx_hash = parse_hex_to_bytes(fixture::M1_RING_ROOT.tx_hash);

        let mut batch = StoreBatch::new(writer.store());
        let mut state = new_state(&writer);
        writer
            .insert_dotcell_name(
                &root,
                &[],
                &mainnet_namespace(),
                &tx_hash,
                0,
                20_515_882,
                TEST_BLOCK_TIME_MS,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        assert!(
            store.list_identities(usize::MAX).unwrap().is_empty(),
            "the ring root is protocol infrastructure, not a name anyone holds"
        );
        assert!(store
            .get_identity_collection_aggregate(&DOTCELL_SENTINEL_COLLECTION)
            .unwrap()
            .is_none());

        let ring = store
            .get_dotcell_ring(&mainnet_namespace())
            .unwrap()
            .expect("ring root row");
        assert_eq!(ring.root_tx_hash, tx_hash);
        assert_eq!(ring.root_output_index, 0);
        assert_eq!(ring.first_id, root.next_id);
        assert_eq!(ring.created_at_block, 20_515_882);

        assert_eq!(
            writer.get_spore_id_by_outpoint(&tx_hash, 0).unwrap(),
            Some(dotcell_root_id().to_vec()),
            "the root cell still needs a reverse index so its re-creation resolves"
        );
    }

    /// Re-pinned in re-sync round C (rule 4: the `.cell` namespace is a fact
    /// of the network, and a Cells Account cell under other args is no name,
    /// an ordinary cell, never a stop). It was `second_namespace_args_is_an_error`,
    /// which pinned the writer's stop "a second .cell namespace appeared" for
    /// `support.cell` written under `[0xFF; 20]` after mainnet's ring root.
    /// Now the namespace is decided by the one read, not by the writer:
    /// `support`'s real cell (M2 output 1 and its own witness) reads as a name
    /// under mainnet's namespace and is unreadable under `[0xFF; 20]`, with a
    /// reason naming both; the writer, never handed a name the read refused,
    /// keeps exactly the network's ring row.
    #[test]
    fn a_second_namespace_is_an_ordinary_cell_not_an_error() {
        use crate::parser::protocol_cell::{
            read_classified_cell, ProtocolCellBytes, ProtocolCellRead, DOTCELL_NAME,
        };
        let (store, writer, _dir) = writer_for_test();
        let mut batch = StoreBatch::new(writer.store());
        let mut state = new_state(&writer);
        writer
            .insert_dotcell_name(
                &ring_root_name(),
                &[],
                &mainnet_namespace(),
                &parse_hex_to_bytes(fixture::M1_RING_ROOT.tx_hash),
                0,
                20_515_882,
                TEST_BLOCK_TIME_MS,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        let code_hash = parse_hex_to_bytes(fixture::ACCOUNT_TYPE_CODE_HASH_MAINNET);
        let data = parse_hex_to_bytes(fixture::M2_OUT1_DATA);
        let witness = parse_hex_to_bytes(fixture::M2_WITNESS_1);
        let read = |args: &[u8]| {
            read_classified_cell(
                ProtocolCellBytes {
                    type_code_hash: &code_hash,
                    type_hash_type: 1,
                    type_args: args,
                    type_script_hash: &[0x5c; 32],
                    data: &data,
                },
                crate::parser::registry::Network::Mainnet,
                Some(&witness),
            )
        };
        assert!(
            matches!(read(&mainnet_namespace()), ProtocolCellRead::Item(_)),
            "support.cell reads under mainnet's namespace"
        );
        let ProtocolCellRead::Unreadable(cell) = read(&[0xFF; 20]) else {
            panic!("a name under another namespace must not read as a name");
        };
        assert_eq!(cell.protocol, DOTCELL_NAME);
        assert_eq!(
            cell.reason.to_string(),
            format!(
                "type args 0x{} are not this network's .cell namespace 0x{}",
                "ff".repeat(20),
                hex::encode(mainnet_namespace())
            )
        );
        assert_eq!(
            store
                .list_dotcell_rings()
                .unwrap()
                .into_iter()
                .map(|(namespace, _)| namespace)
                .collect::<Vec<_>>(),
            vec![mainnet_namespace()]
        );
    }

    /// Data layout 4 (lane "protocol drift", V): the row keeps the whole
    /// owner and manager, `owner_lock_hash` is the owner's whole lock hash
    /// while the name is live, and the owner index and the holder count key
    /// the name by the owner's first 20 bytes, so a holder's layout 3 name and
    /// layout 4 name are one holder's two names. A consume clears
    /// `owner_lock_hash` and keeps the whole owner in the extra. Real cells:
    /// `up1127consent` in layout 4 (T10's output 0) and `spentchange8f5a1d6f`
    /// in layout 3 (T13's input 0), one holder (`0x58e6c6f8…`).
    #[test]
    fn a_layout_4_name_is_indexed_by_its_owners_prefix_beside_the_same_holders_layout_3_name() {
        let (store, writer, _dir) = writer_for_test();
        let v4 = DotCellParser::parse_name_data(&parse_hex_to_bytes(
            fixture::T10_EDIT_INTO_LAYOUT_4.outputs[0].data,
        ))
        .unwrap();
        let v3 = DotCellParser::parse_name_data(&parse_hex_to_bytes(
            fixture::T13_REGISTER_NEW_04.inputs[0].data,
        ))
        .unwrap();
        let whole: [u8; 32] = parse_hex_to_bytes(
            "0x58e6c6f873af57732daae458be3c56c2c847b14123b09908c29da905e754fc42",
        )
        .try_into()
        .unwrap();
        let prefix: [u8; 20] = whole[..20].try_into().unwrap();
        assert_eq!(v4.owner, ParticipantId::Lock(whole));
        assert_eq!(v3.owner, ParticipantId::LockPrefix(prefix));

        let mut batch = StoreBatch::new(writer.store());
        let mut state = new_state(&writer);
        for (name, tx) in [(&v3, [0xA3u8; 32]), (&v4, [0xA4u8; 32])] {
            writer
                .insert_dotcell_name(
                    name,
                    &[],
                    &mainnet_namespace(),
                    &tx,
                    0,
                    100,
                    TEST_BLOCK_TIME_MS,
                    &mut batch,
                    &mut state,
                )
                .unwrap();
        }
        batch.commit().unwrap();

        let row = |id: &[u8; 20]| {
            store
                .get_identity(IdentityStandard::DotCell, id)
                .unwrap()
                .unwrap()
        };
        let v4_row = row(&v4.id);
        assert_eq!(v4_row.owner_lock_hash, Some(whole.to_vec()));
        match &v4_row.extra {
            IdentityExtra::DotCell {
                first_byte,
                owner,
                manager,
                ..
            } => {
                assert_eq!(*first_byte, 0x04);
                assert_eq!(*owner, ParticipantId::Lock(whole));
                assert_eq!(*manager, ParticipantId::Lock(whole));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            row(&v3.id).owner_lock_hash,
            None,
            "layout 3 stores 20 bytes"
        );
        let mut listed = store
            .list_dotcell_names_by_owner20(&prefix, None, 10)
            .unwrap();
        listed.sort();
        let mut expected = vec![v3.id, v4.id];
        expected.sort();
        assert_eq!(listed, expected, "one prefix lists both layouts' names");
        assert_eq!(
            store
                .get_dotcell_owner20_count(&DOTCELL_SENTINEL_COLLECTION, &prefix)
                .unwrap(),
            2
        );
        let agg = store
            .get_identity_collection_aggregate(&DOTCELL_SENTINEL_COLLECTION)
            .unwrap()
            .unwrap();
        assert_eq!(agg.holders_count, 1, "one holder of both names");
        assert_eq!(agg.live_count, 2);

        let mut batch = StoreBatch::new(writer.store());
        let mut state = new_state(&writer);
        let previous = writer
            .consume_dotcell_name(&v4.id, &mut batch, &mut state)
            .unwrap()
            .expect("the name's state");
        assert_eq!(
            previous, v4,
            "the row rebuilds the name as the chain had it"
        );
        batch.commit().unwrap();
        let consumed = row(&v4.id);
        assert!(!consumed.is_live);
        assert_eq!(consumed.owner_lock_hash, None, "no current holder");
        match &consumed.extra {
            IdentityExtra::DotCell { owner, .. } => {
                assert_eq!(*owner, ParticipantId::Lock(whole), "the last owner stays")
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            store
                .get_dotcell_owner20_count(&DOTCELL_SENTINEL_COLLECTION, &prefix)
                .unwrap(),
            1
        );
        let agg = store
            .get_identity_collection_aggregate(&DOTCELL_SENTINEL_COLLECTION)
            .unwrap()
            .unwrap();
        assert_eq!(agg.holders_count, 1);
    }

    #[test]
    fn consume_then_reinsert_moves_owner_and_keeps_total() {
        let (store, writer, _dir) = writer_for_test();
        let mut name = support_name();
        let owner_a = name.owner.prefix20();
        let tx_hash = parse_hex_to_bytes(fixture::M2_REGISTER_SUPPORT.tx_hash);

        let mut batch = StoreBatch::new(writer.store());
        let mut state = new_state(&writer);
        writer
            .insert_dotcell_name(
                &name,
                &[],
                &mainnet_namespace(),
                &tx_hash,
                1,
                100,
                TEST_BLOCK_TIME_MS,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        // Transfer: the same id is consumed and re-created under a new owner.
        let owner_b = hex20("0xac55d7dab2e9a4b85775a811bb4063e94cc98182");
        let mut batch = StoreBatch::new(writer.store());
        let mut state = new_state(&writer);
        let prev = writer
            .consume_dotcell_name(&name.id, &mut batch, &mut state)
            .unwrap()
            .expect("consume returns the state the name had");
        assert_eq!(prev.owner, ParticipantId::LockPrefix(owner_a));
        name.owner = ParticipantId::LockPrefix(owner_b);
        name.manager = ParticipantId::LockPrefix(owner_b);
        writer
            .insert_dotcell_name(
                &name,
                &[],
                &mainnet_namespace(),
                &[0xEE; 32],
                0,
                101,
                TEST_BLOCK_TIME_MS,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        let agg = store
            .get_identity_collection_aggregate(&DOTCELL_SENTINEL_COLLECTION)
            .unwrap()
            .unwrap();
        assert_eq!(agg.total_count, 1, "the same name, not a second one");
        assert_eq!(agg.live_count, 1);
        assert_eq!(agg.holders_count, 1);
        assert!(store
            .list_dotcell_names_by_owner20(&owner_a, None, 10)
            .unwrap()
            .is_empty());
        assert_eq!(
            store
                .list_dotcell_names_by_owner20(&owner_b, None, 10)
                .unwrap(),
            vec![name.id]
        );
        assert_eq!(
            store
                .get_dotcell_owner20_count(&DOTCELL_SENTINEL_COLLECTION, &owner_a)
                .unwrap(),
            0
        );
        assert_eq!(
            store
                .get_dotcell_owner20_count(&DOTCELL_SENTINEL_COLLECTION, &owner_b)
                .unwrap(),
            1
        );
    }

    #[test]
    fn consume_dotcell_drops_the_owner_row_and_live_count() {
        let (store, writer, _dir) = writer_for_test();
        let name = support_name();
        let owner = name.owner.prefix20();

        let mut batch = StoreBatch::new(writer.store());
        let mut state = new_state(&writer);
        writer
            .insert_dotcell_name(
                &name,
                &[],
                &mainnet_namespace(),
                &[0xAA; 32],
                0,
                100,
                TEST_BLOCK_TIME_MS,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        let mut batch = StoreBatch::new(writer.store());
        let mut state = new_state(&writer);
        writer
            .consume_dotcell_name(&name.id, &mut batch, &mut state)
            .unwrap();
        batch.commit().unwrap();

        let entry = store
            .get_identity(IdentityStandard::DotCell, &name.id)
            .unwrap()
            .unwrap();
        assert!(!entry.is_live);
        match &entry.extra {
            IdentityExtra::DotCell {
                owner: stored_owner,
                ..
            } => assert_eq!(
                *stored_owner,
                ParticipantId::LockPrefix(owner),
                "a recycled name keeps its last owner for display"
            ),
            other => panic!("{other:?}"),
        }
        assert!(store
            .list_dotcell_names_by_owner20(&owner, None, 10)
            .unwrap()
            .is_empty());
        let agg = store
            .get_identity_collection_aggregate(&DOTCELL_SENTINEL_COLLECTION)
            .unwrap()
            .unwrap();
        assert_eq!(agg.total_count, 1);
        assert_eq!(agg.live_count, 0);
        assert_eq!(agg.holders_count, 0);

        let err = writer
            .consume_dotcell_name(
                &name.id,
                &mut StoreBatch::new(writer.store()),
                &mut new_state(&writer),
            )
            .unwrap_err();
        assert!(err.to_string().contains("already consumed"), "{err}");
    }

    #[test]
    fn consuming_a_name_that_was_never_indexed_is_an_error() {
        let (_store, writer, _dir) = writer_for_test();
        let err = writer
            .consume_dotcell_name(
                &[0x11; 20],
                &mut StoreBatch::new(writer.store()),
                &mut new_state(&writer),
            )
            .unwrap_err();
        assert!(
            err.to_string().contains("missing dotcell identity"),
            "{err}"
        );
    }

    /// Every `.cell` row the writer touches is written in the block's
    /// journaled scope, so the block journal records its previous value.
    #[test]
    fn every_dotcell_write_is_journaled_with_its_previous_value() {
        use crate::db::writer::journal_test_support::journal_entries;

        let (store, writer, _dir) = writer_for_test();
        let mut state = new_state(&writer);
        ckbadger_store::commit_journaled_block(store.as_ref(), 100, |batch| {
            writer
                .insert_dotcell_name(
                    &ring_root_name(),
                    &[],
                    &mainnet_namespace(),
                    &[0xAA; 32],
                    0,
                    100,
                    TEST_BLOCK_TIME_MS,
                    batch,
                    &mut state,
                )
                .unwrap();
            writer
                .insert_dotcell_name(
                    &support_name(),
                    &[],
                    &mainnet_namespace(),
                    &[0xBB; 32],
                    0,
                    100,
                    TEST_BLOCK_TIME_MS,
                    batch,
                    &mut state,
                )
                .unwrap();
        })
        .unwrap();

        let name = support_name();
        for (cf, key) in [
            (
                ckbadger_store::CF_IDENTITY_DATA,
                keys::encode_identity_data_key(IdentityStandard::DotCell, &name.id).to_vec(),
            ),
            (
                ckbadger_store::CF_DOTCELL_NAME_BY_OWNER,
                keys::encode_dotcell_name_by_owner_key(&name.owner.prefix20(), &name.id).to_vec(),
            ),
            (
                ckbadger_store::CF_DOTCELL_RING,
                mainnet_namespace().to_vec(),
            ),
        ] {
            assert!(
                journal_entries(&store, cf).contains(&(100, key.clone(), None)),
                "no journal entry for {cf} key 0x{}: {:?}",
                hex::encode(&key),
                journal_entries(&store, cf)
            );
        }
    }

    /// Re-sync round D, rule 2 (re-pinned from
    /// `a_name_id_already_used_by_another_standard_is_an_error`, which pinned
    /// the "dotcell id collision" stop): another standard's item of the name's
    /// id bytes is another row. The name is written beside it; that row is
    /// left byte for byte as it was.
    #[test]
    fn a_name_id_another_standard_holds_is_another_row() {
        let (store, writer, _dir) = writer_for_test();
        let name = support_name();
        let did = ckbadger_store::types::IdentityEntry {
            unread: None,
            standard: IdentityStandard::DidCkb,
            owner_lock_hash: Some(vec![0x33; 32]),
            name: None,
            is_live: true,
            created_at_block: 1,
            created_at_tx: vec![0x44; 32],
            extra: IdentityExtra::DidCkb,
        };

        let mut batch = StoreBatch::new(writer.store());
        batch.put_identity(&name.id, &did);
        batch.commit().unwrap();
        let did_row = || {
            store
                .get_cf(
                    store.cf_identity_data(),
                    &keys::encode_identity_data_key(IdentityStandard::DidCkb, &name.id),
                )
                .unwrap()
        };
        let before = did_row();

        let mut batch = StoreBatch::new(writer.store());
        writer
            .insert_dotcell_name(
                &name,
                &[],
                &mainnet_namespace(),
                &[0xAA; 32],
                0,
                100,
                TEST_BLOCK_TIME_MS,
                &mut batch,
                &mut new_state(&writer),
            )
            .unwrap();
        batch.commit().unwrap();

        assert_eq!(did_row(), before, "the did:ckb row is untouched");
        let named = store
            .get_identity(IdentityStandard::DotCell, &name.id)
            .unwrap()
            .expect("the .cell row beside it");
        assert_eq!(named.name.as_deref(), Some("support.cell"));
        assert!(named.is_live);
        assert_eq!(store.list_identities(usize::MAX).unwrap().len(), 2);
    }

    #[test]
    fn sub_name_is_indexed_under_its_parent_id_too() {
        let (store, writer, _dir) = writer_for_test();
        let sub =
            DotCellParser::parse_name_data(&parse_hex_to_bytes(fixture::T3_OUT1_DATA)).unwrap();
        let parent_id = sub.parent_id().expect("sub-name has a parent");
        let namespace: [u8; 20] = parse_hex_to_bytes(fixture::NAMESPACE_ARGS_TESTNET)
            .try_into()
            .unwrap();

        let mut batch = StoreBatch::new(writer.store());
        let mut state = new_state(&writer);
        writer
            .insert_dotcell_name(
                &sub,
                &[],
                &namespace,
                &[0xAA; 32],
                1,
                22_367_979,
                TEST_BLOCK_TIME_MS,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        assert_eq!(
            store
                .list_identity_ids_by_collection(&parent_id, None, 10)
                .unwrap(),
            vec![sub.id.to_vec()],
            "the parent's children are listed through the same collection index"
        );
        assert_eq!(
            store
                .list_identity_ids_by_collection(&DOTCELL_SENTINEL_COLLECTION, None, 10)
                .unwrap(),
            vec![sub.id.to_vec()],
            "and it is still a name of the .cell collection"
        );
    }
}
