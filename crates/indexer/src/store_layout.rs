//! The store layout guard: the indexer owns the domain store's layout stamp
//! (`ckbadger_store::STORE_LAYOUT`, `sync_meta` `store_layout`).
//!
//! Every process that writes the chain stores calls [`refuse_before_open`]
//! before it opens them (an open creates the column families a store lacks:
//! a store this build refuses is read without writing anything in it,
//! resync fix round 2, A) and [`ensure_store_layout`] before its first write:
//! the indexer (`entry::open_chain_stores_for_startup`) and `ckbadger
//! label-import` (`entry::run_label_import`). A fresh store is stamped; a store of the
//! build's layout passes; any other store is refused, nothing written, with
//! both layouts named and the remedy. The API reads the same check when it
//! opens the store and never stamps: it waits on a store with no row and no
//! stamp yet (a fresh start, stamped here before the append-only store is
//! created) and refuses any other as rebuild-required, exit 78, as this
//! refusal is (resync fix round N7).

use anyhow::Result;
use ckbadger_store::{
    secondary_store_path, CkbadgerStore, SecondaryStoreOwner, StoreLayoutState, STORE_LAYOUT,
};

use crate::lifecycle::RebuildRequiredError;

/// Before an open that could create or change anything in the domain store
/// at `domain_data_path` (resync fix round 2, A): read the store for what it
/// is, writing nothing in it (`ckbadger_store::inspect_domain_store`), and
/// refuse a store this build must not use (another stamp, rows and no stamp,
/// column families that are not this build's), rebuild-required, so nothing
/// is created in it and the build that wrote it can still open it. No store
/// yet (`None`), a store still being created, a fresh store and a store of
/// this build's layout pass, said: the indexer's open makes a store still
/// being created whole and stamps a fresh one ([`ensure_store_layout`]); a
/// hand-run label-import says to try again on one still being created
/// (resync fix round 3, M).
pub fn refuse_before_open(domain_data_path: &std::path::Path) -> Result<Option<StoreLayoutState>> {
    let inspected = ckbadger_store::inspect_domain_store(
        domain_data_path,
        &secondary_store_path(domain_data_path, SecondaryStoreOwner::Inspect),
    )?;
    match inspected {
        Some(Err(mismatch)) => Err(anyhow::Error::new(RebuildRequiredError::new(
            mismatch.diagnosis(),
        ))),
        None => Ok(None),
        Some(Ok(state)) => Ok(Some(state)),
    }
}

/// Stamp a fresh store with [`STORE_LAYOUT`], pass a store of that layout,
/// and refuse any other (`RebuildRequiredError`) before anything is written.
pub fn ensure_store_layout(store: &CkbadgerStore) -> Result<()> {
    match store.check_store_layout()? {
        Ok(StoreLayoutState::Current) => Ok(()),
        Ok(StoreLayoutState::Fresh) => store.set_store_layout(STORE_LAYOUT),
        Ok(StoreLayoutState::NotReady) => anyhow::bail!(
            "the domain store opened as primary lacks column families: a primary open makes \
             every one"
        ),
        Err(mismatch) => Err(anyhow::Error::new(RebuildRequiredError::new(
            mismatch.diagnosis(),
        ))),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ckbadger_store::store::DOMAIN_CFS;
    use ckbadger_store::types::ScriptInfo;

    /// Every row of every domain column family, in order: what a refusal must
    /// leave as it found it.
    pub(crate) fn domain_rows(store: &CkbadgerStore) -> Vec<(String, Vec<u8>, Vec<u8>)> {
        let mut rows = Vec::new();
        for name in DOMAIN_CFS {
            if !store.cf_handle_exists(name) {
                continue;
            }
            for row in store.iterator_cf(store.cf(name), rocksdb::IteratorMode::Start) {
                let (key, value) = row.unwrap();
                rows.push((name.to_string(), key.to_vec(), value.to_vec()));
            }
        }
        rows
    }

    /// A store an older build wrote: its network identity and a `script_info`
    /// row keyed by the code hash alone, and no layout stamp.
    pub(crate) fn seed_pre_layout_store(store: &CkbadgerStore) {
        store.set_network_identity("mainnet").unwrap();
        let value = bincode::serialize(&ScriptInfo {
            name: "Default Lock".into(),
            ..Default::default()
        })
        .unwrap();
        store
            .put_cf(store.cf_script_info(), &[0x9b; 32], &value)
            .unwrap();
    }

    #[test]
    fn a_fresh_store_is_stamped_with_the_builds_layout() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        ensure_store_layout(&store).unwrap();
        assert_eq!(store.get_store_layout().unwrap(), Some(STORE_LAYOUT));
        // and passes from then on
        ensure_store_layout(&store).unwrap();
    }

    #[test]
    fn a_store_from_before_layouts_is_refused_before_anything_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        seed_pre_layout_store(&store);
        let before = domain_rows(&store);

        let error = ensure_store_layout(&store).unwrap_err();
        assert!(crate::lifecycle::is_rebuild_required(&error), "{error:#}");
        let words = error.to_string();
        assert!(
            words.contains("no store layout stamp")
                && words.contains(&format!("store layout {STORE_LAYOUT}"))
                && words.contains("delete RocksDB and re-sync from genesis"),
            "{words}"
        );
        assert_eq!(domain_rows(&store), before, "a refusal writes nothing");
        assert_eq!(store.get_store_layout().unwrap(), None);
    }

    /// The re-sync set (resync/all) changes the layout once for all of its
    /// changes. A store built by rd/script-pair-store alone carries stamp 1
    /// (scripts by their pair) but its activity rows count a transaction in
    /// several kinds and its participants carry no senders bit: refused, with
    /// nothing written.
    #[test]
    fn a_store_stamped_by_the_script_pair_branch_alone_is_refused_before_anything_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        store.set_network_identity("mainnet").unwrap();
        // that branch's label row: keyed by the pair (code hash ‖ hash type)
        let mut key = vec![0x9b; 32];
        key.push(1);
        let value = bincode::serialize(&ScriptInfo {
            name: "Default Lock".into(),
            ..Default::default()
        })
        .unwrap();
        store.put_cf(store.cf_script_info(), &key, &value).unwrap();
        store.set_store_layout(1).unwrap();
        let before = domain_rows(&store);

        let error = ensure_store_layout(&store).unwrap_err();
        assert!(crate::lifecycle::is_rebuild_required(&error), "{error:#}");
        let words = error.to_string();
        assert!(
            words.contains("store layout 1")
                && words.contains(&format!("store layout {STORE_LAYOUT}"))
                && words.contains("delete RocksDB and re-sync from genesis"),
            "{words}"
        );
        assert_eq!(domain_rows(&store), before, "a refusal writes nothing");
        assert_eq!(store.get_store_layout().unwrap(), Some(1));
    }

    /// A store built by resync/int (fix/activity-kinds and the senders bit)
    /// alone carries no stamp: its one-kind activity rows are there, its
    /// script labels are keyed by the code hash alone. Refused, nothing
    /// written.
    #[test]
    fn a_store_built_by_the_activity_kinds_branch_alone_is_refused_before_anything_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        store.set_network_identity("mainnet").unwrap();
        // that branch's day row: the one-kind layout, its prefix and all
        store
            .put_daily_activity_stats(
                "20261119",
                &ckbadger_store::types::DailyActivityStats::default(),
            )
            .unwrap();
        let before = domain_rows(&store);

        let error = ensure_store_layout(&store).unwrap_err();
        assert!(crate::lifecycle::is_rebuild_required(&error), "{error:#}");
        let words = error.to_string();
        assert!(
            words.contains("no store layout stamp")
                && words.contains(&format!("store layout {STORE_LAYOUT}"))
                && words.contains("delete RocksDB and re-sync from genesis"),
            "{words}"
        );
        assert_eq!(domain_rows(&store), before, "a refusal writes nothing");
        assert_eq!(store.get_store_layout().unwrap(), None);
    }

    /// The recognised type codes (C7, layout 7) change the layout once more: a
    /// store built by resync/protocol-pairs carries stamp 6, and its activities
    /// rows end at the participants, without the type codes that ran (the
    /// row's strict decode refuses such a row too, the row's own guard).
    /// Refused before anything is written, both layouts named.
    #[test]
    fn a_store_stamped_before_the_recognised_type_codes_is_refused_before_anything_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        store.set_network_identity("mainnet").unwrap();
        store.set_store_layout(6).unwrap();
        let before = domain_rows(&store);

        let error = ensure_store_layout(&store).unwrap_err();
        assert!(crate::lifecycle::is_rebuild_required(&error), "{error:#}");
        let words = error.to_string();
        assert!(
            words.contains("store layout 6")
                && words.contains(&format!("store layout {STORE_LAYOUT}"))
                && words.contains("recognised type codes")
                && words.contains("delete RocksDB and re-sync from genesis"),
            "{words}"
        );
        assert_eq!(domain_rows(&store), before, "a refusal writes nothing");
        assert_eq!(store.get_store_layout().unwrap(), Some(6));
    }

    /// The fix round's M1 (layout 8): a store stamped 7 holds a token row with
    /// first block 0 for every labelled token, held by the chain or not.
    /// Refused before anything is written, both layouts named.
    #[test]
    fn a_store_stamped_with_label_placeholder_token_rows_is_refused_before_anything_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        store.set_network_identity("mainnet").unwrap();
        store.set_store_layout(7).unwrap();
        let before = domain_rows(&store);

        let error = ensure_store_layout(&store).unwrap_err();
        assert!(crate::lifecycle::is_rebuild_required(&error), "{error:#}");
        let words = error.to_string();
        assert!(
            words.contains("store layout 7")
                && words.contains(&format!("store layout {STORE_LAYOUT}"))
                && words.contains("a token row only once the chain holds the token")
                && words.contains("delete RocksDB and re-sync from genesis"),
            "{words}"
        );
        assert_eq!(domain_rows(&store), before, "a refusal writes nothing");
        assert_eq!(store.get_store_layout().unwrap(), Some(7));
    }

    /// Lane "scripts list" (layout 9): a store stamped 8 files its code
    /// cells in the code index with an empty value and indexes neither a Type
    /// ID code cell nor any code cell's lock by its type. Refused before
    /// anything is written, both layouts named.
    #[test]
    fn a_store_stamped_with_empty_code_index_values_is_refused_before_anything_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        store.set_network_identity("mainnet").unwrap();
        store.set_store_layout(8).unwrap();
        let before = domain_rows(&store);

        let error = ensure_store_layout(&store).unwrap_err();
        assert!(crate::lifecycle::is_rebuild_required(&error), "{error:#}");
        let words = error.to_string();
        assert!(
            words.contains("store layout 8")
                && words.contains(&format!("store layout {STORE_LAYOUT}"))
                && words.contains("each code cell's place and time in the code index")
                && words.contains("delete RocksDB and re-sync from genesis"),
            "{words}"
        );
        assert_eq!(domain_rows(&store), before, "a refusal writes nothing");
        assert_eq!(store.get_store_layout().unwrap(), Some(8));
    }

    /// Lane "compatible amount" (layout 10): a store stamped 9 that a bulk
    /// sync wrote holds no amount for any cell of an xUDT-compatible
    /// deployment (on mainnet RUSD, ccBTC and wCKB; testnet's too), so no
    /// token row, holder or transfer of such a token, and activity rows that
    /// read their consumed cells as no amount; the API answers 500 on their
    /// cells. Refused before anything is written, both layouts named.
    #[test]
    fn a_store_stamped_without_compatible_token_rows_is_refused_before_anything_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        store.set_network_identity("mainnet").unwrap();
        store.set_store_layout(9).unwrap();
        let before = domain_rows(&store);

        let error = ensure_store_layout(&store).unwrap_err();
        assert!(crate::lifecycle::is_rebuild_required(&error), "{error:#}");
        let words = error.to_string();
        assert!(
            words.contains("store layout 9")
                && words.contains(&format!("store layout {STORE_LAYOUT}"))
                && words.contains("the amounts of xUDT-compatible tokens on both sync paths")
                && words.contains("delete RocksDB and re-sync from genesis"),
            "{words}"
        );
        assert_eq!(domain_rows(&store), before, "a refusal writes nothing");
        assert_eq!(store.get_store_layout().unwrap(), Some(9));
    }

    /// Lane "token row and delta order" (layout 11): a store stamped 10
    /// that the LIVE path wrote holds a token whose first cells held zero
    /// with no row, or with a row dated from a later block (its first block
    /// and its claim window wrong, which nothing notices), and every party's
    /// token deltas in a hash order of the build that wrote them. Refused
    /// before anything is written, both layouts named.
    #[test]
    fn a_store_stamped_before_the_first_cell_token_rows_is_refused_before_anything_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        store.set_network_identity("mainnet").unwrap();
        store.set_store_layout(10).unwrap();
        let before = domain_rows(&store);

        let error = ensure_store_layout(&store).unwrap_err();
        assert!(crate::lifecycle::is_rebuild_required(&error), "{error:#}");
        let words = error.to_string();
        assert!(
            words.contains("store layout 10")
                && words.contains(&format!("store layout {STORE_LAYOUT}"))
                && words.contains(
                    "a token's row from its first cell that carries an amount on both sync paths"
                )
                && words.contains("a party's token deltas in the chain's order")
                && words.contains("delete RocksDB and re-sync from genesis"),
            "{words}"
        );
        assert_eq!(domain_rows(&store), before, "a refusal writes nothing");
        assert_eq!(store.get_store_layout().unwrap(), Some(10));
    }

    /// Lane "token metadata one rule" (layout 12): a store stamped 11 holds
    /// `tokens` rows whose on-chain metadata is not a function of the chain.
    /// A row the LIVE path wrote was merged field by field, by where its
    /// batches were cut (the name of one binding beside the symbol of
    /// another), and missed a binding made in a batch with no token amount
    /// and no claim; a row the BULK sync wrote took a binding made before
    /// its token's first block; and on both paths a token minted beside
    /// another token's named Unique Cell took that cell's name, and one
    /// minted beside a named and an unnamed Unique Cell had none (it has
    /// the unnamed cell's now). Refused before anything is written, both
    /// layouts named.
    ///
    /// (Round 2, W1: the last phrase of the refusal's words read "a Unique
    /// Cell an extension names naming no other token", which says more
    /// than the rule: only the co-occurrence inference is shut out, and two
    /// tokens whose extensions name one cell are both bound to it. The
    /// phrase asserted here follows the words.)
    ///
    /// (Lane "rvom harvest, re-sync set", round A, part 3, W-c: the re-sync
    /// set of layout 12 carries K1 too, a change of what a store holds
    /// against layout 11 (the hourly transfer rows a layout-11 LIVE path
    /// never wrote), which the layout's doc said and the refusal's words did
    /// not. The words now say it, and the phrase is asserted here beside the
    /// others: a re-pin by adding, nothing taken out.)
    #[test]
    fn a_store_stamped_before_the_one_metadata_rule_is_refused_before_anything_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        store.set_network_identity("mainnet").unwrap();
        store.set_store_layout(11).unwrap();
        let before = domain_rows(&store);

        let error = ensure_store_layout(&store).unwrap_err();
        assert!(crate::lifecycle::is_rebuild_required(&error), "{error:#}");
        let words = error.to_string();
        assert!(
            words.contains("store layout 11")
                && words.contains(&format!("store layout {STORE_LAYOUT}"))
                && words.contains(
                    "a token's on-chain metadata the values of one binding, counted from the \
                     token's first block, on both sync paths"
                )
                && words.contains(
                    "a Unique Cell an extension names not read by the co-occurrence inference"
                )
                && words.contains(
                    "the hourly transfer of a Spore, an m-NFT token or a .bit account moved by \
                     one transaction counted on the live path as on the bulk sync"
                )
                && words.contains("delete RocksDB and re-sync from genesis"),
            "{words}"
        );
        assert_eq!(domain_rows(&store), before, "a refusal writes nothing");
        assert_eq!(store.get_store_layout().unwrap(), Some(11));
    }

    /// Re-sync round C (layout 13): a store stamped 12 was written by a build
    /// that read a cell under an item protocol's type script with a parse of
    /// its own on each path: its bulk sync stopped at a cell the parse could
    /// not read, its LIVE path dropped such a cell silently (Cluster, m-NFT
    /// issuer and class), wrote type-index, daily and cluster rows for a
    /// Spore or an m-NFT token it had no row for, stopped at an unreadable
    /// `.cell` name or `.bit Cell`, counted the DAS root AccountCell in the
    /// `.bit` collection's day, charged a consumed Spore cell to the cluster
    /// its transaction's new cell named, kept a burned Cluster, m-NFT issuer
    /// or class live with its owner, and took the first `.cell` namespace it
    /// saw for the network's; it also stopped at the second spend of an m-NFT
    /// token id two live cells held, and put a Spore whose `SporeData` has a
    /// fourth field in the cluster that field named (re-sync round C, round
    /// 2); it keyed every identity row by its bare id, so the `.cell` sub-name
    /// `alice` under `bit` and the `.bit` account `alice.bit` were one row,
    /// stored a `.bit` account no witness named with its id in hex as its
    /// name, let a witness-less AccountCell erase the fields an earlier
    /// witness stated, and read the identity standards' out points by id
    /// under one kind (re-sync round D); nothing in a row tells which build
    /// wrote it.
    /// Refused before anything is written, both layouts named.
    #[test]
    fn a_store_stamped_before_the_unreadable_protocol_cell_rule_is_refused_before_anything_is_written(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        store.set_network_identity("mainnet").unwrap();
        store.set_store_layout(12).unwrap();
        let before = domain_rows(&store);

        let error = ensure_store_layout(&store).unwrap_err();
        assert!(crate::lifecycle::is_rebuild_required(&error), "{error:#}");
        let words = error.to_string();
        assert!(
            words.contains("store layout 12")
                && words.contains(&format!("store layout {STORE_LAYOUT}"))
                && words.contains(
                    "a cell under an item protocol's type script that its one read cannot \
                     read an ordinary cell with the unindexed-protocol marker on both sync paths"
                )
                && words.contains(
                    "a consumed Cluster, m-NFT issuer or m-NFT class not live on the live path \
                     as on the bulk sync"
                )
                && words.contains(
                    "the daily rows of an item's collection by the cell's own read on the live \
                     path as on the bulk sync"
                )
                && words.contains(
                    "an m-NFT token id that two live cells hold one row on both sync paths"
                )
                && words.contains(
                    "a Spore's cluster read from its data as the Spore contracts read it"
                )
                && words.contains("the .cell namespace a fact of the network")
                && words.contains("an identity row keyed by its standard and its id")
                && words.contains(
                    "each identity standard's out points by id under its own kind"
                )
                // Re-pinned in re-sync round D, round 3: the read is the
                // entity the cell commits to (was "what a witness stated").
                && words.contains(
                    "a .bit account's name, registered_at and status what the witness entity its \
                     cell commits to stated, else its row's, else none"
                )
                // Re-sync round E: the registry read on the store's network,
                // and a binary's data-hash pair the protocol's only where its
                // contract validates the cell.
                && words.contains(
                    "every registered pair read on the store's network alone (a lock under the \
                     other network's Type ID an ordinary cell)"
                )
                // Re-pinned in round 5 (K1): an `unread` build registers
                // no binary pair either.
                && words.contains(
                    "a binary's data-hash pair a protocol's only where its contract's source \
                     shows it validates the cell (a cell under any other binary by a data hash \
                     type an ordinary cell: the .bit Cell, .bit AccountCell, RGB++ lock and BTC \
                     time lock binaries, and every build no source is shown to be)"
                )
                // Round 6 (M1): the Shadow Lock's testnet deployment.
                && words.contains(
                    "the Nervape Shadow Lock's testnet deployment imported, named and counted \
                     (its data1 reference, as on mainnet)"
                )
                // Round 7 (N1): the `.bit` collection activity index.
                && words.contains(
                    "a .bit collection activity row only for a transaction that consumed or \
                     created an AccountCell on both sync paths"
                )
                // Round 7 (S6): the DAS balance and income cell labels.
                && words.contains(
                    "the DAS balance cells labelled .bit Balance Cell and the income cells .bit \
                     Income Cell"
                )
                && words.contains("delete RocksDB and re-sync from genesis"),
            "{words}"
        );
        assert_eq!(domain_rows(&store), before, "a refusal writes nothing");
        assert_eq!(store.get_store_layout().unwrap(), Some(12));
    }

    /// Re-sync round B (layout 13): a store stamped 12 keys its Fiber
    /// commitment index by `blake2b(args)` (32 bytes) where this build reads
    /// commitment out points (36 bytes), opened one channel a transaction,
    /// tracked the other network's Fiber Type ID and wrote one Fiber action a
    /// transaction. Refused before anything is written, both layouts named.
    #[test]
    fn a_store_stamped_before_fiber_by_cell_is_refused_before_anything_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        store.set_network_identity("mainnet").unwrap();
        store.set_store_layout(12).unwrap();
        let before = domain_rows(&store);

        let error = ensure_store_layout(&store).unwrap_err();
        assert!(crate::lifecycle::is_rebuild_required(&error), "{error:#}");
        let words = error.to_string();
        assert!(
            words.contains("store layout 12")
                && words.contains(&format!("store layout {STORE_LAYOUT}"))
                && words.contains(
                    "Fiber channels tracked by cell (the commitment index keyed by the \
                     commitment cell's out point, one action per Fiber cell, the testnet P2WSH \
                     commitment read, the other network's Fiber Type ID an ordinary cell)"
                )
                && words.contains("delete RocksDB and re-sync from genesis"),
            "{words}"
        );
        assert_eq!(domain_rows(&store), before, "a refusal writes nothing");
        assert_eq!(store.get_store_layout().unwrap(), Some(12));
    }

    /// Lane "protocol drift", T (layout 15): a store stamped 14 recorded an
    /// item whose successor the read cannot read as gone, and its item and
    /// aggregate rows lack the unread fields. Refused before anything is
    /// written, both layouts named, the words saying what layout 15 is.
    #[test]
    fn a_store_stamped_before_unread_items_were_frozen_is_refused_before_anything_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        store.set_network_identity("testnet").unwrap();
        store.set_store_layout(14).unwrap();
        let before = domain_rows(&store);

        let error = ensure_store_layout(&store).unwrap_err();
        assert!(crate::lifecycle::is_rebuild_required(&error), "{error:#}");
        let words = error.to_string();
        assert!(
            words.contains("store layout 14")
                && words.contains(&format!("store layout {STORE_LAYOUT}"))
                && words.contains(
                    "an item whose successor the read cannot read frozen with an unread mark \
                     rather than recorded as gone, and the unreadable-protocol marker naming the \
                     protocol and the reason"
                )
                && words.contains("delete RocksDB and re-sync from genesis"),
            "{words}"
        );
        assert_eq!(domain_rows(&store), before, "a refusal writes nothing");
        assert_eq!(store.get_store_layout().unwrap(), Some(14));
    }

    /// Lane "the `.bit` collection row says what its items' cells did"
    /// (layout 14): a store stamped 13 holds identity collection activity
    /// rows of another classification: `.bit` rows of the transaction's DAS
    /// action name (and of the generic "same id on both sides is a
    /// transfer"), no row for a transaction under an unknown DAS name;
    /// did:ckb and `.bit Cell` rows of "created and consumed is a transfer";
    /// `.cell` rows without the relinked ring neighbour's update; and
    /// collection days that count a recycle as nothing; nothing in a row
    /// tells which build wrote it. Refused before anything is written, both
    /// layouts named, the words saying what layout 14 is for every identity
    /// collection (round 2; the test was
    /// `a_store_stamped_before_the_dotbit_rows_of_their_account_cells_is_refused_before_anything_is_written`,
    /// whose words named the `.bit` rows alone).
    #[test]
    fn a_store_stamped_before_the_identity_rows_of_their_items_is_refused_before_anything_is_written(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        store.set_network_identity("mainnet").unwrap();
        store.set_store_layout(13).unwrap();
        let before = domain_rows(&store);

        let error = ensure_store_layout(&store).unwrap_err();
        assert!(crate::lifecycle::is_rebuild_required(&error), "{error:#}");
        let words = error.to_string();
        assert!(
            words.contains("store layout 13")
                && words.contains(&format!("store layout {STORE_LAYOUT}"))
                && words.contains(
                    "every identity collection activity row's actions those of its items on both \
                     sync paths: a .bit, did:ckb or .bit Cell row the action recorded on each item \
                     cell its transaction created and, for one it consumed and did not create \
                     again, recycle (.bit) or burn, a .cell row what its transaction did to every \
                     name it touched, the relinked ring neighbour included, the DAS action name \
                     deciding none"
                )
                && words.contains("a recycle counted as a burn in a collection's daily counts")
                && words.contains("delete RocksDB and re-sync from genesis"),
            "{words}"
        );
        assert_eq!(domain_rows(&store), before, "a refusal writes nothing");
        assert_eq!(store.get_store_layout().unwrap(), Some(13));
    }

    #[test]
    fn a_store_of_another_layout_is_refused_naming_both() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        store.set_store_layout(STORE_LAYOUT + 1).unwrap();
        let before = domain_rows(&store);
        let error = ensure_store_layout(&store).unwrap_err();
        assert!(crate::lifecycle::is_rebuild_required(&error));
        assert!(
            error
                .to_string()
                .contains(&format!("store layout {}", STORE_LAYOUT + 1)),
            "{error}"
        );
        assert_eq!(domain_rows(&store), before);
    }

    /// The UDT pair set this build's amount rule runs on, pinned beside the
    /// store layout it is written for (lane "amount fail fast", round 3).
    ///
    /// The set is compiled in from the registry's `udt` category
    /// (`parser::registry`, the bundled script metadata). For a cell of one of
    /// these pairs creation records an amount, and every reader of a recorded
    /// amount takes "a UDT pair, data that holds an amount, none recorded" for
    /// a lost amount and stops (`UdtParser::recorded_amount`). A store holds
    /// what the pair set of the build that wrote it recorded. So a pair ADDED
    /// by a later build makes every cell of that pair already in the store a
    /// cell with a lost amount: the live path stops rebuild-required at the
    /// first one consumed, and until then the API refuses each address that
    /// owns one. A pair REMOVED leaves recorded amounts no reader asks for
    /// and the token rows of a script that is a token no more. Either way
    /// the store of the build before is not this build's store, and saying
    /// so is what `STORE_LAYOUT` is for.
    ///
    /// This test is MEANT to fail on a legitimate change of the registry.
    /// That is its job: the pair set and the layout number live in two
    /// crates, every other test follows the registry wherever it goes, and
    /// nothing else makes the author of such a change think of the layout.
    /// What to do is in the failure's words.
    #[test]
    fn the_udt_pair_set_is_pinned_beside_the_store_layout() {
        /// The store layout at which the list below became the pair set. A
        /// later layout with the same set leaves this number as it is: the
        /// test fails on a change of the SET, and a layout bumped for another
        /// reason has nothing to say here.
        const PINNED_AT_STORE_LAYOUT: u32 = 13;
        /// Every pair of the registry's `udt` category on each network
        /// (mainnet, then testnet), as the registry gives them (sorted), one a
        /// line: its network, its slug, its code hash, its hash type. A
        /// reference by `type` is its own network's alone (re-sync round E,
        /// rule 1: the set was both networks' union, re-pinned at layout 13).
        /// RE-PINNED (round 5, K1): the xUDT-compatible versions are `unread`,
        /// so their binaries by data, data1, data2 are no pair: 64 lines to
        /// 28 (36 leave: ccBTC 12, Stable++ Asset 12, USDI 6, wCKB 6); their
        /// references stay.
        const PINNED_UDT_PAIRS: &str = "\
mainnet ccbtc-asset 0x092c2c4a26ea475a8e860c29cf00502103add677705e2ccd8d6fe5af3caa5ae3 type
mainnet simple-udt 0x48dbf59b4c7ee1547238021b4869bceedf4eea6b43772e5d66ef8865b6ae7212 data
mainnet simple-udt 0x48dbf59b4c7ee1547238021b4869bceedf4eea6b43772e5d66ef8865b6ae7212 data1
mainnet simple-udt 0x48dbf59b4c7ee1547238021b4869bceedf4eea6b43772e5d66ef8865b6ae7212 data2
mainnet simple-udt 0x5e7a36a77e68eecc013dfa2fe6a23f3b6c344b04005808694ae6dd45eea4cfd5 type
mainnet simple-udt 0xe1e354d6d643ad42724d40967e334984534e0367405c5ae42a9d7d63d77df419 data
mainnet simple-udt 0xe1e354d6d643ad42724d40967e334984534e0367405c5ae42a9d7d63d77df419 data1
mainnet simple-udt 0xe1e354d6d643ad42724d40967e334984534e0367405c5ae42a9d7d63d77df419 data2
mainnet stable-asset 0x26a33e0815888a4a0614a0b7d09fa951e0993ff21e55905510104a0b1312032b type
mainnet wckb-asset 0x42a0b2aacc836c0fc2bbd421a9020de42b8411584190f30be547fdf54214acc3 type
mainnet xudt 0x50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95 data
mainnet xudt 0x50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95 data1
mainnet xudt 0x50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95 data2
mainnet xudt 0xbfa35a9c38a676682b65ade8f02be164d48632281477e36f8dc2f41f79e56bfc type
testnet ccbtc-asset 0x98701eaf939113606a8a70013fd2e8f27b8f1e234acdc329f3d71f9e9d3d3233 type
testnet simple-udt 0x48dbf59b4c7ee1547238021b4869bceedf4eea6b43772e5d66ef8865b6ae7212 data
testnet simple-udt 0x48dbf59b4c7ee1547238021b4869bceedf4eea6b43772e5d66ef8865b6ae7212 data1
testnet simple-udt 0x48dbf59b4c7ee1547238021b4869bceedf4eea6b43772e5d66ef8865b6ae7212 data2
testnet simple-udt 0xc5e5dcf215925f7ef4dfaf5f4b4f105bc321c02776d6e7d52a1db3fcd9d011a4 type
testnet simple-udt 0xe1e354d6d643ad42724d40967e334984534e0367405c5ae42a9d7d63d77df419 data
testnet simple-udt 0xe1e354d6d643ad42724d40967e334984534e0367405c5ae42a9d7d63d77df419 data1
testnet simple-udt 0xe1e354d6d643ad42724d40967e334984534e0367405c5ae42a9d7d63d77df419 data2
testnet stable-asset 0x1142755a044bf2ee358cba9f2da187ce928c91cd4dc8692ded0337efa677d21a type
testnet usdi-asset 0xcc9dc33ef234e14bc788c43a4848556a5fb16401a04662fc55db9bb201987037 type
testnet xudt 0x25c29dc317811a6f6f3985a7a9ebc4838bd388d19d0feeecf0bcd60f6c0975bb type
testnet xudt 0x50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95 data
testnet xudt 0x50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95 data1
testnet xudt 0x50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95 data2
";

        let pinned: Vec<&str> = PINNED_UDT_PAIRS.lines().collect();
        let registry: Vec<String> = [
            (crate::parser::registry::Network::Mainnet, "mainnet"),
            (crate::parser::registry::Network::Testnet, "testnet"),
        ]
        .into_iter()
        .flat_map(|(network, name)| {
            crate::parser::registry::udt_category_pairs_for_test(network)
                .into_iter()
                .map(move |(slug, code_hash, hash_type)| {
                    format!(
                        "{name} {slug} 0x{} {}",
                        hex::encode(code_hash),
                        ckbadger_common::hash_type_label(hash_type)
                            .expect("a registered pair's hash type is one of CKB's")
                    )
                })
        })
        .collect();
        let lines = |pairs: Vec<&str>| {
            if pairs.is_empty() {
                "(none)".to_string()
            } else {
                pairs.join("\n")
            }
        };
        let added: Vec<&str> = registry
            .iter()
            .map(String::as_str)
            .filter(|pair| !pinned.contains(pair))
            .collect();
        let removed: Vec<&str> = pinned
            .iter()
            .copied()
            .filter(|pair| !registry.iter().any(|known| known == pair))
            .collect();
        assert!(
            added.is_empty() && removed.is_empty(),
            "the registry's UDT pair set is not the set pinned at store layout \
             {PINNED_AT_STORE_LAYOUT} (`STORE_LAYOUT` is {STORE_LAYOUT}).\n\
             in the registry and not pinned:\n{}\n\
             pinned and not in the registry:\n{}\n\
             A pair added or removed changes what creation records for cells that are already \
             in a store: a cell of an added pair has no recorded amount there, and the live \
             path stops rebuild-required at the first one consumed. A store this build's pair \
             set did not write is another layout's store. So:\n\
             1. bump `STORE_LAYOUT` (crates/ckbadger-store/src/layout_ops.rs) and say the \
             change in its doc and in `STORE_LAYOUT_CHANGE`: older stores are then refused at \
             start, with the way out (delete RocksDB and re-sync from genesis);\n\
             2. re-pin `PINNED_UDT_PAIRS` and `PINNED_AT_STORE_LAYOUT` in this test to the \
             registry's set and the new layout number.",
            lines(added),
            lines(removed)
        );
        assert_eq!(
            registry, pinned,
            "the pinned list is the registry's set in another order or with a pair twice: \
             write it as the registry gives it (sorted, each pair once)"
        );
    }
}
