//! The layout of the domain store: the one stamp that tells a build whether
//! it may read and write a store (lane rd/api-lock-names, the fix round's M1).
//!
//! A store states the layout it was built with (`sync_meta` `store_layout`,
//! a little-endian u32); a build states the layout it writes and reads
//! ([`STORE_LAYOUT`]). The indexer owns the stamp: it stamps a fresh store
//! before its first write and refuses any other store before writing
//! anything (`ckbadger_indexer::store_layout`); the API reads the same check
//! when it opens the store. A mismatch is never repaired: delete RocksDB and
//! re-sync from genesis.

use crate::keys::sync_meta_keys;
use crate::store::{
    CkbadgerStore, CF_LIVE_CODE_CELLS_BY_TYPE, CF_SYNC_META, CF_TOKEN_LABELS, DOMAIN_CFS,
};
use rocksdb::DB;

/// The layout of the domain store this build writes and reads.
///
/// One number for every layout change that needs a re-sync, raised by the
/// change that needs it:
///
/// - 1: the script changes alone (rd/script-pair-store, never re-synced on
///   its own). A store stamped 1 lacks the changes of 2.
/// - 2: the re-sync set (resync/all), one number for all of its changes:
///   - pair-keyed script labels: `script_info` is keyed
///     `code_hash ‖ hash_type` and holds the labels of the registry's pseudo
///     deployments only (Zero Lock, Type ID), no usage; a script is named by
///     the code its pair runs, and `DailyActivityStats.script_counts` is
///     keyed `"<code hash hex>:<hash type label>"`;
///   - usage counters of generic type references by their live code: a
///     generic (non Type ID) type reference is counted in a family by the
///     binaries its live code cells hold (`ReferenceCode`, the one family
///     rule);
///   - one-kind activity rows: each daily / hourly activity row counts each
///     non-cellbase transaction in exactly one kind (`ActivityKindCounts`;
///     the row's strict decode is [`crate::types::ACTIVITY_STATS_LAYOUT`]);
///   - the senders bit: a participant's tags carry `TAG_INPUT` when its lock
///     is the lock of at least one input (`tx_actions`, `addr_txs`,
///     `addr_txs_by_prefix` values).
/// - 3: live sync reads a batch's token max-supply claims in every batch,
///   as bulk build does (resync/all): a build stamped 2 read them only in a
///   batch that moved a UDT, so a store it live-synced can miss a claim
///   (`tokens` max supply).
/// - 4: one max-supply rule for both sync paths: a token's max supply is the
///   first claim at or after its first block, in chain order
///   (`token_helpers::token_max_supply_claim`). A store stamped 3 took, live,
///   whichever claim its batch cuts let through and, by bulk, a claim older
///   than the token.
/// - 5: an Omnilock max-supply claim counts for a token only when the token's
///   owner lock (the first 32 bytes of its type args) is the supply-mode
///   Omnilock holding the claim's info cell. A store stamped 4 can show a max
///   supply that any lock wrote for any token.
/// - 6: protocols by their pair (resync/protocol-pairs): the indexer
///   recognises a protocol and a standard lock by the pair its script runs
///   (`ProtocolRegistry::script`), so a cell locked by a protocol lock's code
///   hash under another hash type writes no protocol action, Fiber channel,
///   `.cell` listing or max-supply claim, and is a called lock
///   (`lock_calls`); a standard lock's binary by a data hash type is a
///   standard lock. A store stamped 5 holds those rows by code hash alone.
/// - 7: the recognised type codes that ran (resync/final, C7 of
///   resync/type-codes): each `tx_actions` row ends with
///   `recognized_type_codes`, every type script code the indexer recognises
///   that ran in the transaction, each pair (code hash, hash type) once, as
///   the one registry recognises it, beside the unrecognised `type_calls`
///   (the row's strict decode, [`crate::types::decode_stored_tx_actions`],
///   refuses a row without it: the row's own guard); a party for which a
///   recognised type ran that moved none of its items and took no DAO step
///   carries `TAG_TYPE_CALL` (a wallet merging its own token cells counts
///   under Script, never as a CKB transfer). A store stamped 6 lacks them.
/// - 8: a token row only for a token the chain holds (resync fix round M1):
///   label import keeps the curated labels in `token_labels` and writes no
///   `tokens` row, so a token's first block is the block of its first cell on
///   both paths and a claim made before it is never kept on its row; a row
///   holds what the chain says and the API joins the label when it reads the
///   token (fix round 2, B). A store stamped 7 holds label rows with first
///   block 0, from which live admitted a claim made before the token existed. And the
///   xUDT-extension claimant bound by its script (fix round S1): an
///   extension's cell is the Unique Cell by its registered pair, the last
///   such output with the extension's args giving the bound metadata and the
///   claim on both paths; a store stamped 7 took a claim and metadata from
///   any cell with those 20 bytes of args. And one pair rule for the
///   xUDT-compatible deployments (logic NOTE N3): a compatible deployment's
///   version binary by a data hash type is a UDT, as the xUDT binary is; a
///   store stamped 7 recognised their references only. And the live code
///   cells by their type script (fix round S3, `live_code_cells_by_type`):
///   one row per live code cell under a type script that is not Type ID,
///   from which the live rollup and the API settle a generic type reference
///   by its code cells only; a store stamped 7 has no such column family.
///   Layout 8 is unreleased, and the stamp stayed 8 through the fix rounds
///   that changed what its rows hold (round 2's B: a token row the chain's
///   alone; round 3: a creating open makes the newest column families first,
///   and a stored label states no standard): no store stamped 8 outlives its
///   test or its scratch run (a paired bulk run's stores are deleted by its
///   runner), and the owner's re-sync starts from a purge (the lead's ruling).
/// - 9: the code-cell indexes hold what the script list reads (lane "scripts
///   list"): each `cell_by_data_hash` row's value is the code cell's place
///   and time (the creating transaction's index in its block and the block's
///   timestamp, `CodeCellPlace`), and `live_code_cells_by_type` holds every
///   live code cell with a type script, Type ID included, its value the
///   binary, the Type ID flag and the cell's lock (`LiveCodeCellValue`). A
///   store stamped 8 holds empty code index values and indexes neither a
///   Type ID code cell nor any lock. No column family is added.
/// - 10: the rows of xUDT-compatible tokens (lane "compatible amount"): a
///   cell of a deployment of the registry's compatible list has its amount,
///   the first 16 bytes of its data, on both sync paths. The list is a rule,
///   not a set of names: every family of the registry's `udt` category but
///   sUDT and xUDT, on every network (mainnet's are the Stable++ asset of
///   RUSD, ccBTC and wCKB; testnet's include the USDI binary too), so a
///   testnet store stamped 9 is affected as a mainnet one is. Layout 9's bulk
///   sync read no amount for such a cell (resync fix round 4, item 1 gave it
///   its own tag, which the bulk amount parser's `_` arm took). What it wrote,
///   in both stores:
///   - the append-only store: each such cell's payload (`cells`) has no
///     `udt_amount`. A payload is written once, when its cell is created, and
///     never updated or deleted, so a layout-9 payload stays without its
///     amount, and the live path, which reads a consumed input's amount from
///     it after the take-over, reads none: only a re-sync repairs the store;
///   - the domain store: no token row, holder or transfer of such a token
///     (on mainnet RUSD, ccBTC and wCKB), no transfer count
///     (`TOKEN_TRANSFERS`) or `TOKEN_HOURLY` row; its `TOKEN_DAILY` rows
///     exist (every cell of the token counted, capacity and transactions)
///     with no mint, burn or transfer facts; activity rows that read the
///     consumed cells as no amount (a transfer read as a mint, the Stable++
///     supply direction wrong).
///
///   The API answers 500 on their cells. No row format and no column family
///   changes.
/// - 11: a token's row, and the order of a party's token deltas (lane "token
///   row and delta order"). What a layout-10 store holds otherwise:
///   - a token has its `tokens` row, and its transfer counter in
///     `stats_token`, from its first cell that carries an amount, the amount
///     zero included, on the live path as on the bulk path. Layout 10's LIVE
///     path made the row from a transfer only: a token whose first cells
///     held zero had no row until an amount moved (the API answers 500 on
///     its cells), and its row then says the block of that movement, so its
///     first block and its max-supply claim window are wrong and nothing
///     notices. This build stops rebuild-required at a consumed cell with an
///     amount whose token has no row; on a layout-10 store that stop would
///     come or not by the order of the chain;
///   - what a Unique Cell says of a token with a stored row reaches the row
///     in every batch the live UDT stage enters (one that creates or
///     consumes a token cell that carries an amount, or holds a max-supply
///     claim), whether or not the token itself moves in it. Layout 10's live
///     path handed a stored row its on-chain metadata only when the token
///     itself moved in the batch, or when the batch moved no token and held
///     a max-supply claim (layout 10's writer had no first-cell opener);
///   - a party's token deltas in a `tx_actions` row are in the chain's order
///     (the arrived as the party's created cells first show them, then the
///     departed as its consumed cells do), on both paths. Layout 10 stored
///     them in a hash order, each build's own;
///   - the block journal's rows of a block are numbered in the order of
///     (cf, key) (`BlockOverlay::finish`). Layout 10's were numbered in the
///     order the batch wrote them in, which for a dozen writers was a hash
///     order, each build's own. A rollback reads both alike;
///   - a token amount that is a SUM is exact above `u128::MAX`, in the wide
///     type (`ckbadger_common::TokenBalance`): a party's token delta in a
///     `tx_actions` row and a `token_transfers` row's amount. TWO ROW
///     FORMATS change with it: both held the amount as a fixed `u128` (16
///     bytes) and hold it compact now (`ckbadger_common::token::compact`: a
///     length byte and the value's significant bytes). A layout-10 build
///     summed a party's side in `u128` and stopped, on both sync paths, at a
///     valid transaction whose cells of one token sum above it for one lock
///     (owner mode). Live holders come from cells, as the bulk sync's.
///
///   No column family changes. The row formats that change are the two
///   named in the last item: a layout-10 `tx_actions` row that holds an item
///   delta, and every layout-10 `token_transfers` row, is not read as what
///   it holds (the 16 fixed bytes are taken for a length byte and what
///   follows it: the decode fails or gives another value); a `tx_actions`
///   row without an item delta has the same bytes. The bulk sync writes the
///   same `tokens` rows as layout 10's; only a re-sync puts the rows an
///   older LIVE path wrote, and every older row's token deltas, right.
/// - 12: a token's on-chain metadata is a function of the chain, by one
///   rule on both sync paths (lane "token metadata one rule"): the `name`,
///   `symbol`, `decimals`, `metadata_source` and `chain_metadata` of a
///   `tokens` row are the values of ONE binding of the token, whole: the
///   last extension binding in chain order among those that count, and
///   where none counts the first co-occurrence that counts; a binding
///   counts from the token's first block (the block its row says); a
///   Unique Cell an xUDT output's extension names is not read by the
///   co-occurrence inference (it is bound by extension to each token whose
///   extension names it: two tokens that name one cell are both bound to
///   it). What a layout-11 store holds otherwise:
///   - a row the LIVE path wrote was merged field by field, batch by batch
///     (an extension binding replaced only the fields it stated, a
///     co-occurrence filled the empty ones), so it can hold the name of one
///     binding beside the symbol of another, by where the batches were cut;
///     and it missed a binding made in a batch that held no token cell with
///     an amount and no max-supply claim, which the live path did not look
///     at;
///   - a row the BULK sync wrote took a binding made in a block before its
///     token's first block (the live path took it or not by the cut);
///   - on both paths, a token minted in the transaction that creates
///     another token's Unique Cell (named by that token's extension, that
///     token not minted itself: it is among the inputs, or its naming
///     output carries no amount) took that cell's name, symbol and decimals
///     as a co-occurrence;
///   - on both paths, a token minted beside a NAMED Unique Cell and an
///     UNNAMED one that says other values has no metadata (the two infos,
///     read together, were ambiguous); in layout 12 it has the unnamed
///     cell's, by co-occurrence. This is the one direction in which layout
///     12 gives the inference's name where layout 11 gave none.
///
///   No row format and no column family changes: the rows differ in what
///   they say, and nothing in a layout-11 row tells which rule wrote it.
///
///   The re-sync set of layout 12 carries more, with no number of its own
///   (lane "rvom harvest, re-sync set", round A):
///   - K1: a Spore, an m-NFT token or a `.bit` account moved by one
///     transaction (its cell consumed and created again by it; a `.bit`
///     account for another owner) counts one hourly transfer of its
///     collection (`stats_spore` 0x0D by the cluster, `stats_mnft` 0x0E by
///     the class or the `.bit` collection) on the live path as on the bulk
///     sync. A layout-11 build's LIVE path counted none (it consumed the
///     transaction's inputs before it inserted the outputs and counted only
///     a row still live at the insert), so a layout-11 store holds the
///     hourly transfer rows of the blocks its bulk sync built and none of
///     the blocks its live path wrote: each such collection's 24-hour
///     transfer count fell to zero within a day of the hand-over. The key
///     and the value are the same.
///   - P2d: a cell under the did:ckb type script whose type args are no id
///     this index holds (an id is 20 to 32 bytes) is no did:ckb item: an
///     ordinary cell on both sync paths, where it is created and where it
///     is spent, with no identity row, no outpoint index row and no
///     collection statistics, its type script a type call on its activity
///     rows (the indexer's `DidCkbParser::is_item_id`, one decision for
///     every reader). What an older build did with such a cell, by the
///     width of its type args:
///     - wider than 32 bytes: it stops, on both sync paths ("did:ckb item
///       id width is not indexable"), so no older store holds one. By the
///       contract's saved source, read with `ckb-std` 1.1.0 (its Type ID
///       check reads `args[0..20]` only), anyone can mint such a cell;
///       that the deployed binary is that source is not established (the
///       script is referenced by `type`, so its code can be replaced);
///     - none: it stops too, on both paths (the bulk sync "did:ckb cell
///       has empty type-script args", the live path the width error);
///     - 1 to 19 bytes: it indexed the cell as a did:ckb ITEM on both
///       paths (an identity row, outpoint rows, the collection's
///       statistics), and this build reads it as an ordinary cell, so an
///       older store that holds one holds rows this build does not write.
///       By the saved contract source no cell can carry such args (its Type
///       ID check needs 20 bytes, at a creation and at a spend), so no
///       store of a real chain should hold one; that rests on the source,
///       not on the deployed binary.
/// - 13: the re-sync set of rounds B, C and D (lane "rvom harvest, re-sync
///   set"). Round B, Fiber by cell: every Fiber cell's role (funding,
///   commitment, none) is decided by one function from the cell's own bytes
///   and the store's network, the same at its creation and at its spend, on
///   both sync paths, in the activity detector and in the API; channels are
///   tracked by cell, by one state machine on both paths (the live path
///   applies it to the cellbase as the bulk sync does). What a layout-12
///   store holds otherwise:
///   - `fiber_channel_by_commitment` was keyed by `blake2b(args)` (32 bytes),
///     a rotation deleted the row and a settlement left it (so a second cell
///     of a settled channel's args stopped the sync); its key is the
///     commitment cell's out
///     point now (`tx_hash ‖ index LE`, 36 bytes), the row names the channel
///     that tracked the cell and is never deleted by a spend (only a
///     rollback). A layout-12 row's key reads as no out point: a 32-byte
///     key is no row of this layout;
///   - `fiber_channels`: one channel per funding output (layout 12 opened
///     one per transaction, from its first funding output, and dropped a
///     second funding input, whose channel stayed open); a channel tracks ONE
///     commitment cell, the first commitment output of a transaction whose
///     first tracked Fiber input is the channel's (layout 12 tracked the
///     first commitment output of any force close or revocation, by its
///     args); a channel's participants are the transaction's cells with no
///     Fiber role, and may be none (layout 12 stopped the bulk sync, "has no
///     non-fiber participants"); the testnet's 20-byte P2WSH commitment is a
///     commitment cell (a force close into one was a cooperative close), with
///     no delay; a lock naming the other network's Fiber Type ID is an
///     ordinary cell (layout 12 opened, force-closed and tracked channels by
///     it). The row format is the same;
///   - `addr_fiber_channels`: the rows of those channels' participants;
///   - `tx_actions`: one Fiber action per Fiber-role input (in input order)
///     and one `channel_open` per funding output, each naming its cell's out
///     point (`channelOutpoint`; `commitmentOutpoint`; `oldCommitmentOutpoint`
///     and `newCommitmentOutpoint`), from the transaction's shape alone, never
///     from what the indexer tracks (layout 12 wrote one action a
///     transaction, from its first Fiber cell, with no commitment out
///     points).
///
///   A layout-12 build stopped BOTH sync paths, on every instance of a
///   network, at a spent Fiber-lock cell it did not track ("references a
///   channel with no indexed open"), at two channels force-closed into
///   equal commitment args ("duplicate commitment mapping") and at a second
///   commitment cell of a settled channel's args: shapes anyone can write (a
///   lock does not run when its cell is created).
///
///   Round C, "a protocol cell the protocol's one read cannot read is an
///   ordinary cell": ONE read per item protocol (Spore, Cluster, m-NFT
///   issuer / class / token, did:ckb, `.bit` AccountCell, `.bit Cell`,
///   `.cell` name; `parser::protocol_cell`) says from the cell's own bytes
///   and the store's network (a `.cell` name's namespace; the same
///   `Network` round B's Fiber role reads) whether it is the protocol's item
///   and which; the bulk sync, the live path, the activity builder and the
///   API take its verdict. A cell the
///   read refuses is an ordinary cell on both sync paths, with no item,
///   type-index, daily or collection row and the unindexed-protocol marker
///   (`object_outpoints` kind 0x05, until now the `.bit` AccountCell's
///   only) where it is created; its spend reads the marker. What a layout-12
///   store holds otherwise:
///   - its bulk sync stopped at a Spore, Cluster, m-NFT, `.bit Cell` or
///     `.cell` name cell its parse could not read, and its live path stopped
///     at a `.bit Cell` or `.cell` name, dropped a Cluster or m-NFT issuer /
///     class silently (no marker), and wrote the type index, the daily rows
///     and the cluster aggregate of a Spore or an m-NFT token it wrote no
///     item row for (its creation loop parsed by RPC output, without the
///     bulk sync's id width checks), so a store that passed such a cell holds
///     rows this build does not write;
///   - its live precompute counted every AccountCell-typed cell in the `.bit`
///     collection's day by its pair (the DAS root AccountCell among them,
///     which the bulk sync's facts never counted), and charged a consumed
///     Spore cell to the cluster its own transaction's new cell named (the
///     Spore type index read after the transaction's outputs wrote it);
///   - its live path had no consumption step for a Cluster, an m-NFT issuer
///     or an m-NFT class: a burned one stayed live with its owner where the
///     bulk sync marked it not live; the bulk sync stopped at the second
///     burn of a class id two cells held (the class's `type` reference and
///     its binary by a data hash type, which the class contract admits);
///   - both paths took the first 20-byte args they saw under the Cells
///     Account type script for the `.cell` namespace and stopped at any
///     other; the namespace is now a fact of the network, and a cell under
///     other args is an ordinary cell;
///   - (round 2) both paths stopped at the second spend of an m-NFT token id
///     two live cells held (the token's `type` reference and its binary by a
///     data hash type in one transaction, or two class cells of one id each
///     issuing it, both of which the contracts admit); the id now keeps one
///     row and a spend of a row already not live changes nothing;
///   - (round 2) both paths read a Spore's cluster id as whatever lay at the
///     cluster id field's offset up to the table's total size, so a Spore
///     whose `SporeData` has a fourth field (which every Spore contract
///     version reads with `from_compatible_slice` and ignores) was put in
///     the cluster that field named; the read now takes the fields as the
///     contracts do, and the cluster id is field 2 alone;
///   - (round 2) its live path decided a consumed Spore's cluster day in the
///     parser stage, ahead of the writer, from a store row a batch not yet
///     committed writes (the Spore type index row; an object collection's
///     consumed side it decided by the pair, with no store read); the writer
///     now decides it from the item's own row.
///
///   Round C changes no row format and no column family (round B changes
///   the commitment index's key): the marker's key and value are the `.bit`
///   one's, the rows differ in which cells have them.
///
///   Round D, "an identity row is keyed by its standard and its id, and a
///   `.bit` account keeps the fields a witness stated": `identity_data` is
///   keyed `standard(1B) ‖ id` (`keys::encode_identity_data_key`; `.bit` 01,
///   `.bit Cell` 02, did:ckb 03, `.cell` 04), every key one byte longer than a
///   layout-12 key, the values as they were but a `.bit` account's witness
///   fields. What a layout-12 store holds otherwise:
///   - every identity row under the bare id, the four standards in one id
///     space: the `.cell` sub-name `alice` under `bit` (label `alice.bit`)
///     and the `.bit` account `alice.bit` were one row, so the second of the
///     two stopped both sync paths ("dotcell id collision", "identity action
///     missing prior owner", ".bit account id collides with non-dotbit
///     identity entry"), or the live path wrote the account over a burnt
///     name's row (the API then answered 500 for the name's cell);
///   - a `.bit` account no DAS witness named stored with its id in hex as its
///     name, and an AccountCell re-created by a transaction without its
///     AccountCellData witness erased the name, `registered_at` and `status`
///     an earlier witness stated; both are now the value of the entity the
///     cell commits to (its bytes hash to the cell's `data[..32]`; round 3),
///     else the row's, else none, by one function both paths call. A
///     layout-12 store took them from the entity the transaction's witnesses
///     stated last for the id, which the sampled mainnet cells never told
///     apart.
///
///   Its round 2 keys the by-id out-point index by the item, as the row:
///   in `object_outpoint_by_id` a did:ckb item's rows are kind 0x06, a
///   `.bit Cell`'s 0x07, a `.cell` name's 0x08 (all were 0x01, a Spore's
///   kind, which stays; the `.bit` account's stays 0x04), so every read by
///   id names the standard it reads (two standards' items of one id were
///   one key range: the API answered 500 or took the other's cell). The
///   other indexes that point at an identity (by collection, by owner, the
///   derived `bit_cell_by_account`) name one standard; `object_outpoints`
///   (by out point) keeps one kind for Spore, did:ckb, `.bit Cell` and
///   `.cell` items, a reader by out point knowing the standard from the
///   cell's type script. The block journal's rows hold these longer keys as
///   bytes, and the `bit_cell_by_account` rebuild's cursor is the
///   `identity_data` row key. Round D changes those two keys' form and no
///   other row's.
///
///   Round E, "a pair is a protocol's only on the network that deploys it,
///   and only where the protocol's contract validates the cell": no row
///   format and no column family; fewer rows. Every reader of the registry
///   asks it for the store's network, so a cell whose lock names the OTHER
///   network's Type ID (it runs no code here and can never be spent) is a
///   cell under a lock nothing registers: no protocol action, count or
///   label, and a standard lock of the other network is a lock the
///   transaction calls (`lock_calls`). A version's binary by data, data1 and
///   data2 is a protocol's pair only where its contract validates a cell of
///   its own script under it as under its reference
///   (`docs/metadata/scripts/*.toml` `binary_pairs`): the `.bit Cell` and
///   `.bit` AccountCell binaries (the DAS contracts find the cells they check
///   by the configured Type ID) and the RGB++ and BTC time lock binaries (their
///   config is read from the code cell's own transaction, chosen by the spender
///   under a data hash type) are no such pairs, so a cell under them is an
///   ordinary cell on both sync paths, with no item row, marker or action;
///   and so is a cell under a build no source is shown to be (`unread`:
///   JoyID, the UTXOSwap intent lock, Stable++, ccBTC, USDI, wCKB, the Shadow
///   Lock's binary beside its own reference, the `.cell` deploy and testnet
///   builds, the testnet m-NFT builds; round 5, K1). A deployment's own
///   reference (by type, or a canonical data-hash reference) is not a
///   version's binary pair and stays. The Nervape Shadow Lock's testnet
///   deployment, the same binary under the same data1 reference as
///   mainnet's (440 live cells since block 15,002,682), is listed and so
///   imported on testnet (round 6, M1): a testnet store names its cells and
///   counts them under its family, as mainnet's (the registry read the
///   reference on both networks already: a data-hash reference is a binary
///   pair; no registered pair changes, the pin below keeps its 271 rows).
///   A `.bit` collection activity row exists only for a transaction that
///   consumed or created an AccountCell the index holds, on both sync paths
///   (round 7, N1; S2): a store a bulk sync wrote before holds a row and an
///   activity count for every mapped Transfer, Renew or Update with no cell
///   the one read gives `.bit` facts, and a daily count for a mapped Transfer
///   alone (mainnet at block 21,102,944: 18,076 rows of 653,283; 2 of them
///   `transfer_account`, one transfer each on their days), which the live
///   path never wrote. The DAS BalanceCell type `0xebafc1eb…` is ".bit
///   Balance Cell" (`bit-balance-cell`) and the IncomeCell type `0x6c1d69a3…`
///   ".bit Income Cell" (`bit-income-cell`), labels only (round 7, S6): a
///   store written before named the balance cells ".bit Income Cell" and
///   counted them under that family. A
///   layout-12 store read the other network's `type` pairs as the protocol's
///   and these binaries' pairs as the items': a `.bit Cell` under its binary
///   was an identity (two of one id spent stopped both sync paths). Every
///   registered pair by network and role is pinned beside this number
///   (`tests/layout_rows.rs`).
///
///   The stamp names the whole re-sync set, not a round: the set is merged
///   as one change, so no store of an intermediate build of it (round D's
///   first round wrote no by-id kind but 0x01) exists outside its
///   development, and a store written by such a build would carry 13 too and
///   not be refused.
/// - 14: lane "the `.bit` collection row says what its items' cells did".
///   Every identity collection activity row's actions are its items'
///   actions, on both sync paths. A `.bit`, did:ckb or `.bit Cell` row
///   (`db::writer::dotbit::IdentityTxItems` in the indexer): for each item
///   cell its transaction created, the action recorded on its out point by
///   the same call (no previous cell mint, the lock hash changed transfer,
///   the expiry later renew, else update), and for each item consumed and
///   not created again recycle (`.bit`) or burn (did:ckb, `.bit Cell`), each
///   once, in the enum's order; a row exists exactly when the transaction
///   created or consumed an item cell the index holds. A `.cell` row: what
///   its transaction did to every name its `dotcell` actions touch, the
///   ring neighbour a registration or recycle rewrote included (an update),
///   by the one reading the feed takes (`db::dotcell_name_changes`). A
///   layout-13 `.bit` row was the transaction's DAS action name's action
///   (`transfer_account` a transfer, `edit_manager` an update, …), for a
///   sub-account action or none "the same account id on both sides is a
///   transfer" whatever the lock, and an unknown name had no row: mainnet
///   (block 21,105,057) held 12,134 of 635,208 rows that said transfer where
///   the feed and the item pages said update or the other way round,
///   registrations without their rewritten neighbour's update, recycles
///   without theirs. A layout-13 did:ckb or `.bit Cell` row was "created and
///   consumed is a transfer" whatever the lock (the owner's store, build
///   bdd5d691: 1 of 115 did:ckb and 351 of 5,981 `.bit Cell` rows said
///   transfer where the feed said updated), a `.cell` row the distinct
///   actions of the transaction's own `dotcell` actions (91 of 216 said mint
///   where the feed said minted and updated: a registration beside its
///   relinked neighbour). And a collection's daily counts count a row's
///   actions by the one collection vocabulary
///   ([`crate::types::AssetAction::collection_change`]), so a recycle is a
///   burn transaction, as the feed calls it burned: a layout-13 store
///   counted none (252,391 `.bit` rows carry a recycle; a `.cell` recycle
///   row, the one other writer of a recycle, none either). Both change the
///   four identity collections' `identity_collection_activities` rows, their
///   `collection_activity_daily` rows and (`.bit`, `.cell`) their activity
///   counts; no row format and no column family change, so nothing in a row
///   tells which build wrote it. Registry 14 adds a field to every
///   `script_families` row (`retired_type_id`, the retired Type ID reference
///   the registry declares as the family's script, `None` for every other
///   family): every row's bytes change, and a row written before it lacks
///   the field and is refused when read, so a layout-14 store written before
///   registry 14 is rebuilt from genesis.
/// - **15** (lane "protocol drift", T, 2026-12-05): an item whose successor
///   the read cannot read is not gone. A transaction that consumes an
///   indexed item's cell and creates, under the same type script, a cell
///   the read refuses and none it reads as the item freezes the item
///   (`protocol_cell::freezes`): its row keeps its last readable state and
///   gets an unread mark ([`crate::unread::UnreadMark`], a new last field of
///   `ObjectEntry`, `IdentityEntry` and `DotCellRingRoot`), its collection
///   aggregate counts it (`unread_count`, a new last field of the three
///   aggregates), and nothing else about it moves; a layout-14 store
///   recorded it as burnt or recycled (the testnet `.cell` name
///   `up1127consent`, rewritten into data layout 4 at block 23,206,788).
///   The unreadable-protocol marker (`object_outpoints` 0x05) holds
///   protocol ‖ reason ‖ detail instead of nothing, and the DAS root
///   AccountCell has its own kind (0x09, value empty). Every item row and
///   aggregate row's bytes change (a row written before lacks the field and
///   is refused when read), so a layout-14 store is rebuilt from genesis.
///   Lane S (the same layout, unreleased): the mark also keeps the frozen
///   cell's lock hash, the holder who gives the item up at its re-read on
///   both paths; a second live cell of an item that only a contract its Type
///   ID can replace forbids (the m-NFT issuer, did:ckb, the `.bit Cell`, the
///   `.bit` AccountCell) is consumed as the m-NFT class's and token's were,
///   changing nothing of a row already consumed; a Spore and a Cluster of
///   one id stop both paths alike; a `.cell` expiry that goes down is a
///   `dotcell:expiry_decrease` action where both paths stopped.
///   Lane V (the same layout, unreleased): the read knows `.cell` data
///   layouts 3 and 4 (first bytes 0x03, 0x04, 0x83, 0x84), so testnet's names
///   of layout 4 are names, not ordinary cells. A `.cell` row
///   (`IdentityExtra::DotCell`) keeps the data's first byte (`first_byte`,
///   where `layout_version` was) and its owner and manager at the width the
///   chain stores them (`owner`, `manager`: a `ParticipantId`, a 20-byte
///   prefix under layout 3, the whole lock hash under layout 4, where
///   `owner_hash20` and `manager_hash20` were), and a live layout-4 name's
///   `owner_lock_hash` is its owner's whole lock hash; the owner index and
///   the holder counts still key a name by its owner's first 20 bytes. Every
///   `.cell` row's bytes change.
///
/// A store from before layouts were stamped carries no stamp: its
/// `script_info` rows are keyed by the code hash alone and sum every hash
/// type's usage, its activity rows are another layout, its participants
/// carry no senders bit.
pub const STORE_LAYOUT: u32 = 15;

/// What [`STORE_LAYOUT`] changed, for the refusal's words.
pub const STORE_LAYOUT_CHANGE: &str = "scripts labelled, named and counted by their pair (code \
     hash, hash type), generic type references counted by their live code, each transaction in \
     one activity kind, the senders bit on participants, a token's max supply its first claim \
     at or after its first block on both sync paths, made by the token's owner lock, protocols \
     recognised by their pair, the recognised type codes that ran on each activity, a token \
     row only once the chain holds the token and holding what the chain says, \
     an xUDT extension's Unique Cell bound by its pair, the live code cells indexed by their type \
     script, each code cell's place and time in the code index, every live code cell with a type \
     script indexed with its lock and whether its type is Type ID, the amounts of xUDT-compatible \
     tokens on both sync paths, a token's row from its first cell that carries an amount on both \
     sync paths, a party's token deltas in the chain's order, token sums exact above u128 (a \
     token delta and a transfer row hold their amount in a compact form), a token's on-chain \
     metadata the values of one binding, counted from the token's first block, on both sync \
     paths, a Unique Cell an extension names not read by the co-occurrence inference, the \
     hourly transfer of a Spore, an m-NFT token or a .bit account moved by one transaction \
     counted on the live path as on the bulk sync, Fiber channels tracked by cell (the commitment \
     index keyed by the commitment cell's out point, one action per Fiber cell, the testnet \
     P2WSH commitment read, the other network's Fiber Type ID an ordinary cell), a cell under \
     an item protocol's type script that its one read cannot read an ordinary cell with the \
     unindexed-protocol marker on both sync paths, a consumed Cluster, m-NFT issuer or m-NFT \
     class not live on the live path as on the bulk sync, the daily rows of an item's \
     collection by the cell's own read on the live path as on the bulk sync, an m-NFT token id \
     that two live cells hold one row on both sync paths, a Spore's cluster read from its data \
     as the Spore contracts read it, the .cell namespace a fact of the network, an identity row \
     keyed by its standard and its id, each identity standard's out points by id under its own \
     kind, a .bit account's name, registered_at and status what the witness entity its cell \
     commits to stated, else its row's, else none, every registered pair read on the store's \
     network alone (a lock under the other network's Type ID an ordinary cell), a binary's \
     data-hash pair a protocol's only where its contract's source shows it validates the cell (a \
     cell under any other binary by a data hash type an ordinary cell: the .bit Cell, .bit \
     AccountCell, RGB++ lock and BTC time lock binaries, and every build no source is shown to \
     be), the Nervape Shadow Lock's testnet deployment imported, named and counted (its data1 \
     reference, as on mainnet), a .bit collection activity row only for a transaction that \
     consumed or created an AccountCell on both sync paths, the DAS balance cells labelled .bit \
     Balance Cell and the income cells .bit Income Cell, every identity collection activity \
     row's actions those of its items on both sync paths: a .bit, did:ckb or .bit Cell row the \
     action recorded on each item cell its transaction created and, for one it consumed and did \
     not create again, recycle (.bit) or burn, a .cell row what its transaction did to every name \
     it touched, the relinked ring neighbour included, the DAS action name deciding none, a \
     recycle counted as a burn in a collection's daily counts, a script family row that holds \
     the retired Type ID reference the registry declares as its script, an item whose successor \
     the read cannot read frozen with an unread mark rather than recorded as gone, and the \
     unreadable-protocol marker naming the protocol and the reason";

/// A store this build may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreLayoutState {
    /// No row in any domain column family: nothing to misread. The indexer
    /// stamps it before its first write.
    Fresh,
    /// Stamped with [`STORE_LAYOUT`].
    Current,
    /// Still being created (resync fix round 3, M): RocksDB writes `CURRENT`
    /// before a creating open of this build has made every column family, so
    /// a reader can meet the store holding the first ones of
    /// [`domain_creation_order`] and no row and no stamp. Nothing to misread,
    /// and nothing to refuse: look again. A reader drops what it opened (a
    /// secondary never gains a column family made after it opened); the
    /// indexer's open makes the rest.
    NotReady,
}

/// The domain column families the newest layouts added, newest first: a
/// creating open makes them before every other ([`domain_creation_order`]).
/// Layout 8 added both.
///
/// THE RULE FOR THE NEXT LAYOUT: a layout's new column families are created
/// first. A layout that adds a column family puts it at the FRONT of this list
/// (and raises [`STORE_LAYOUT`]), so a store still being created always holds
/// the newest column families once it holds any, and a store of an earlier
/// layout, which lacks them, is never such a store and is refused by its
/// column families alone (resync fix round 3, M).
pub const DOMAIN_CFS_CREATED_FIRST: [&str; 2] = [CF_TOKEN_LABELS, CF_LIVE_CODE_CELLS_BY_TYPE];

/// The order in which a creating open makes the domain column families: the
/// order of its descriptors (`CkbadgerStore::open_domain`; RocksDB's
/// `DB::Open` makes each missing column family in that order, one MANIFEST
/// append each, after `NewDB` has written `CURRENT` with `default` alone).
/// [`DOMAIN_CFS_CREATED_FIRST`] first, then the rest in [`DOMAIN_CFS`] order
/// (resync fix round 3, M): a store a creating open of this build has not
/// finished holds `default` and the first column families of this order,
/// which always include the newest ones; an earlier build's store, which
/// lacks them, is never such a store.
pub fn domain_creation_order() -> Vec<&'static str> {
    DOMAIN_CFS_CREATED_FIRST
        .iter()
        .copied()
        .chain(
            DOMAIN_CFS
                .iter()
                .copied()
                .filter(|name| !DOMAIN_CFS_CREATED_FIRST.contains(name)),
        )
        .collect()
}

/// Whether a store's column families are what a creating open of this build
/// leaves before it has made them all (resync fix round 3, M): none that
/// this build does not know, and the ones it lacks exactly the last ones of
/// [`domain_creation_order`].
fn still_being_created(column_families: &StoreColumnFamilies) -> bool {
    if !column_families.unknown.is_empty() || column_families.missing.is_empty() {
        return false;
    }
    let order = domain_creation_order();
    let Some(made) = order.len().checked_sub(column_families.missing.len()) else {
        return false;
    };
    order[made..]
        .iter()
        .all(|name| column_families.missing.iter().any(|lacked| lacked == name))
}

/// How a store's column families differ from this build's (resync fix
/// round 2, A): the ones this build has that the store lacks, and the ones
/// the store has that this build does not know. Empty for a store this build
/// opened as primary (its open creates every column family it lacks, and
/// refuses one it does not know); a secondary opens the ones it holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StoreColumnFamilies {
    pub missing: Vec<String>,
    pub unknown: Vec<String>,
}

impl StoreColumnFamilies {
    /// The difference between `expected` (this build's column families of
    /// the store's class) and `existing` (the store's, `default` aside).
    pub fn of(expected: &[&str], existing: &[String]) -> Self {
        let missing = expected
            .iter()
            .filter(|name| !existing.iter().any(|have| have == *name))
            .map(|name| name.to_string())
            .collect();
        let unknown = existing
            .iter()
            .filter(|have| have.as_str() != "default" && !expected.contains(&have.as_str()))
            .cloned()
            .collect();
        Self { missing, unknown }
    }

    pub fn is_empty(&self) -> bool {
        self.missing.is_empty() && self.unknown.is_empty()
    }
}

/// A store this build must not use: built with another layout, or before
/// layouts were stamped (`found: None`), or with column families that are not
/// this build's (`column_families`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreLayoutMismatch {
    pub found: Option<u32>,
    pub column_families: StoreColumnFamilies,
}

impl StoreLayoutMismatch {
    /// A store stamped `found` (or not stamped) with this build's column
    /// families.
    pub fn stamped(found: Option<u32>) -> Self {
        Self {
            found,
            column_families: StoreColumnFamilies::default(),
        }
    }

    /// What is wrong, both layouts named, without the remedy (the indexer's
    /// `RebuildRequiredError` adds it with the network's store paths).
    pub fn diagnosis(&self) -> String {
        let built = match self.found {
            Some(layout) => format!("store layout {layout}"),
            None if self.column_families.is_empty() => {
                "no store layout stamp (a build from before store layouts were stamped)".to_string()
            }
            None => "no store layout stamp".to_string(),
        };
        let mut column_families = Vec::new();
        if !self.column_families.missing.is_empty() {
            column_families.push(format!(
                "without the column families {}",
                self.column_families.missing.join(", ")
            ));
        }
        if !self.column_families.unknown.is_empty() {
            column_families.push(format!(
                "with the column families {}, which this build does not know",
                self.column_families.unknown.join(", ")
            ));
        }
        let column_families = if column_families.is_empty() {
            String::new()
        } else {
            format!(" and {}", column_families.join(" and "))
        };
        format!(
            "the domain store was built with {built}{column_families}; this build reads and \
             writes store layout {STORE_LAYOUT} ({STORE_LAYOUT_CHANGE})"
        )
    }
}

impl std::fmt::Display for StoreLayoutMismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}: delete RocksDB and re-sync from genesis",
            self.diagnosis()
        )
    }
}

impl std::error::Error for StoreLayoutMismatch {}

impl CkbadgerStore {
    /// The layout stamp, if the store carries one. A value that is not four
    /// bytes is an error, named: it is no layout of any build.
    pub fn get_store_layout(&self) -> anyhow::Result<Option<u32>> {
        stamp_in(self.raw_db())
    }

    /// Stamp the store with `layout`. The indexer stamps a fresh store, and
    /// only a fresh one ([`Self::check_store_layout`]).
    pub fn set_store_layout(&self, layout: u32) -> anyhow::Result<()> {
        self.put_cf(
            self.cf_sync_meta(),
            sync_meta_keys::STORE_LAYOUT,
            &layout.to_le_bytes(),
        )
    }

    /// Whether no domain column family holds a row: a store no build has
    /// written yet.
    pub fn holds_no_domain_rows(&self) -> anyhow::Result<bool> {
        Ok(!holds_domain_rows_in(self.raw_db())?)
    }

    /// THE layout check, read by every opener: the indexer and label import
    /// before their first write, the API, `status`, the TUI and the
    /// sequencer on the secondary they open; and before an open that could
    /// change the store, by [`inspect_domain_store`]. The rule is
    /// [`layout_of`].
    pub fn check_store_layout(
        &self,
    ) -> anyhow::Result<Result<StoreLayoutState, StoreLayoutMismatch>> {
        layout_of(self.raw_db(), self.column_families())
    }
}

/// The layout stamp in `db`'s `sync_meta`, if any (none when the store has no
/// `sync_meta` at all).
fn stamp_in(db: &DB) -> anyhow::Result<Option<u32>> {
    let Some(sync_meta) = db.cf_handle(CF_SYNC_META) else {
        return Ok(None);
    };
    match db.get_cf(sync_meta, sync_meta_keys::STORE_LAYOUT)? {
        None => Ok(None),
        Some(bytes) => {
            let bytes: [u8; 4] = bytes.as_slice().try_into().map_err(|_| {
                anyhow::anyhow!(
                    "store_layout record is {} bytes, not 4: delete RocksDB and re-sync from \
                     genesis",
                    bytes.len()
                )
            })?;
            Ok(Some(u32::from_le_bytes(bytes)))
        }
    }
}

/// Whether any domain column family `db` opened holds a row.
/// (And whether `default` holds one: no build of ckbadger writes `default`,
/// so a row there is a foreign store's, evidence of a write, never a store
/// still being created; resync fix round 4, the third read's NOTE-1.)
fn holds_domain_rows_in(db: &DB) -> anyhow::Result<bool> {
    if let Some(row) = db.iterator(rocksdb::IteratorMode::Start).next() {
        row.map_err(|e| anyhow::anyhow!("read the first row of default: {e}"))?;
        return Ok(true);
    }
    for name in DOMAIN_CFS {
        let Some(cf) = db.cf_handle(name) else {
            continue;
        };
        if let Some(row) = db.iterator_cf(cf, rocksdb::IteratorMode::Start).next() {
            row.map_err(|e| anyhow::anyhow!("read the first row of {name}: {e}"))?;
            return Ok(true);
        }
    }
    Ok(false)
}

/// THE layout rule over a store's facts: its stamp against [`STORE_LAYOUT`],
/// its column families against this build's, whether it holds a row. A store
/// of this build's column families and layout is `Current`; one of this
/// build's column families with no row and no stamp is `Fresh`: this build
/// created it (its open creates every column family before any write) and
/// has not stamped it yet. One holding the first column families of
/// [`domain_creation_order`], no row and no stamp, is `NotReady`: a creating
/// open of this build is still making them, or stopped before it made them
/// all (resync fix round 3, M); and so is one holding them beside THIS
/// build's stamp: the stamp says this build made it, and the list is the stale
/// half of a reader's two reads (round 4, A). Any other is the inner error, each with
/// evidence of another layout: another stamp, rows and no stamp (a build from
/// before stamps), a column family this build does not know, or a set of
/// column families no creating open of this build leaves (an earlier build's
/// store, empty or not). The outer error is a read failure.
fn layout_of(
    db: &DB,
    column_families: &StoreColumnFamilies,
) -> anyhow::Result<Result<StoreLayoutState, StoreLayoutMismatch>> {
    let found = stamp_in(db)?;
    if column_families.is_empty() {
        match found {
            Some(layout) if layout == STORE_LAYOUT => return Ok(Ok(StoreLayoutState::Current)),
            None if !holds_domain_rows_in(db)? => return Ok(Ok(StoreLayoutState::Fresh)),
            _ => {}
        }
    } else if still_being_created(column_families)
        && match found {
            // this build made the store: the family list is the stale half of
            // a reader's two reads (listed before the creating open ended, the
            // stamp read after; resync fix round 4, A)
            Some(layout) => layout == STORE_LAYOUT,
            // no stamp: not ready only while nothing was written (this build
            // stamps before any row)
            None => !holds_domain_rows_in(db)?,
        }
    {
        return Ok(Ok(StoreLayoutState::NotReady));
    }
    Ok(Err(StoreLayoutMismatch {
        found,
        column_families: column_families.clone(),
    }))
}

/// What a reader can see changed in a store without opening it (resync fix
/// round 4, A): the MANIFEST its `CURRENT` names, and that MANIFEST's length.
/// A column family is made, and every flush and compaction installed, by an
/// append to the MANIFEST, and a new MANIFEST is named by a new `CURRENT`; so
/// a store whose signature has not changed has the same column families and
/// table files. A reader reads it BEFORE its open lists the families, so a
/// family made after that list changes it. One look reads `CURRENT` (a few
/// bytes) and the MANIFEST's metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreSignature {
    manifest: String,
    manifest_len: u64,
}

/// The [`StoreSignature`] of the store at `primary_path`; `None` while no
/// store exists there (no `CURRENT`).
pub fn store_signature(primary_path: &std::path::Path) -> anyhow::Result<Option<StoreSignature>> {
    let current = match std::fs::read_to_string(primary_path.join("CURRENT")) {
        Ok(current) => current,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => anyhow::bail!(
            "read the CURRENT of the store at '{}': {error}",
            primary_path.display()
        ),
    };
    let manifest = current.trim().to_string();
    let manifest_len = std::fs::metadata(primary_path.join(&manifest))
        .map_err(|error| {
            anyhow::anyhow!(
                "read the length of {manifest} in the store at '{}': {error}",
                primary_path.display()
            )
        })?
        .len();
    Ok(Some(StoreSignature {
        manifest,
        manifest_len,
    }))
}

/// What the domain store at `primary_path` is, read without writing anything
/// in it, for an opener whose open could create or change something
/// (resync fix round 2, A: the indexer's startup, label import, verify):
/// `None` while no store exists there (no `CURRENT`), else [`layout_of`].
///
/// The read: the store's column families listed from its MANIFEST, then a
/// secondary of the domain column families it holds, at `secondary_path`
/// (the only directory the read writes in: RocksDB's info log), with
/// options of its own: not the process's shared block cache, which the
/// first open in a process sizes for the opens after it, and no create
/// flag. The secondary is closed when this returns.
pub fn inspect_domain_store(
    primary_path: &std::path::Path,
    secondary_path: &std::path::Path,
) -> anyhow::Result<Option<Result<StoreLayoutState, StoreLayoutMismatch>>> {
    if !primary_path.join("CURRENT").exists() {
        return Ok(None);
    }
    let mut opts = rocksdb::Options::default();
    let mut table = rocksdb::BlockBasedOptions::default();
    // Index and filter blocks through a small cache of the read's own, not
    // held for every table file the secondary keeps open.
    table.set_block_cache(&rocksdb::Cache::new_lru_cache(8 << 20));
    table.set_cache_index_and_filter_blocks(true);
    opts.set_block_based_table_factory(&table);
    crate::store::refuse_secondary_in_store(primary_path, secondary_path)?;
    crate::store::prune_secondary_info_logs(secondary_path)?;
    let existing = DB::list_cf(&opts, primary_path).map_err(|e| {
        anyhow::anyhow!(
            "list the column families of the domain store at '{}': {e}",
            primary_path.display()
        )
    })?;
    let column_families = StoreColumnFamilies::of(DOMAIN_CFS, &existing);
    let held: Vec<&str> = DOMAIN_CFS
        .iter()
        .copied()
        .filter(|name| existing.iter().any(|have| have == name))
        .collect();
    let db = DB::open_cf_as_secondary(&opts, primary_path, secondary_path, held).map_err(|e| {
        anyhow::anyhow!(
            "read the domain store at '{}' (secondary at '{}'): {e}",
            primary_path.display(),
            secondary_path.display()
        )
    })?;
    Ok(Some(layout_of(&db, &column_families)?))
}

/// A domain store as an earlier build left it, for the tests of every opener
/// (resync fix round 2, A): written with plain RocksDB, never through this
/// build's open (which would create the column families this build added).
#[cfg(any(test, feature = "test-store"))]
pub mod earlier_layout_for_test {
    use crate::keys::sync_meta_keys;
    use crate::store::{CF_SYNC_META, DOMAIN_CFS};
    use std::path::Path;

    /// The column families this build added since layout 7, which an earlier
    /// build's store lacks.
    pub const ADDED_SINCE_LAYOUT_7: [&str; 2] = crate::layout_ops::DOMAIN_CFS_CREATED_FIRST;

    /// Create, at `path`, a domain store with every domain column family of
    /// this build but [`ADDED_SINCE_LAYOUT_7`], holding one row (the network
    /// identity) and the layout stamp `stamp`, if any.
    pub fn create_earlier_layout_domain_store(path: &Path, stamp: Option<u32>) {
        create_domain_store_by_hand(path, &earlier_layout_column_families(), true, stamp);
    }

    /// The domain column families of an earlier build's store: this build's
    /// but [`ADDED_SINCE_LAYOUT_7`].
    pub fn earlier_layout_column_families() -> Vec<&'static str> {
        DOMAIN_CFS
            .iter()
            .copied()
            .filter(|name| !ADDED_SINCE_LAYOUT_7.contains(name))
            .collect()
    }

    /// Create, at `path`, with plain RocksDB, a domain store holding
    /// `column_families` (and `default`), one row (the network identity in
    /// `sync_meta`) when `row`, and the layout stamp `stamp`, if any, flushed
    /// to a table file (resync fix round 3, tests NOTE-1: an inspection of it
    /// reads a table file, as on a real store).
    pub fn create_domain_store_by_hand(
        path: &Path,
        column_families: &[&str],
        row: bool,
        stamp: Option<u32>,
    ) {
        let mut opts = rocksdb::Options::default();
        opts.create_if_missing(true);
        opts.create_missing_column_families(true);
        let db = rocksdb::DB::open_cf(&opts, path, column_families).unwrap();
        if row || stamp.is_some() {
            let sync_meta = db
                .cf_handle(CF_SYNC_META)
                .expect("a row or a stamp is written in sync_meta");
            if row {
                db.put_cf(sync_meta, sync_meta_keys::NETWORK_IDENTITY, b"mainnet")
                    .unwrap();
            }
            if let Some(stamp) = stamp {
                db.put_cf(sync_meta, sync_meta_keys::STORE_LAYOUT, stamp.to_le_bytes())
                    .unwrap();
            }
            db.flush_cf(sync_meta).unwrap();
        }
    }

    /// What a creating open of this build leaves when it has made the first
    /// `made` domain column families (in [`crate::domain_creation_order`]) and
    /// no more: no row, no stamp.
    pub fn create_store_in_creation(path: &Path, made: usize) {
        let order = crate::layout_ops::domain_creation_order();
        create_domain_store_by_hand(path, &order[..made], false, None);
    }

    /// What a refusal must leave as it found it: the store directory's files
    /// (name, size, a hash of the content: resync fix round 3, tests NOTE-1,
    /// a file rewritten at its size is a change too) and the store's column
    /// families, each sorted.
    pub fn store_files_and_column_families(path: &Path) -> (Vec<(String, u64, u64)>, Vec<String>) {
        use std::hash::{Hash, Hasher};
        let mut files: Vec<(String, u64, u64)> = std::fs::read_dir(path)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                if entry.file_type().unwrap().is_file() {
                    std::fs::read(entry.path()).unwrap().hash(&mut hasher);
                }
                (
                    entry.file_name().to_string_lossy().into_owned(),
                    entry.metadata().unwrap().len(),
                    hasher.finish(),
                )
            })
            .collect();
        files.sort();
        let mut column_families = rocksdb::DB::list_cf(&rocksdb::Options::default(), path).unwrap();
        column_families.sort();
        (files, column_families)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ScriptInfo;

    fn store() -> (tempfile::TempDir, CkbadgerStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        (dir, store)
    }

    #[test]
    fn a_store_with_no_row_is_fresh() {
        let (_dir, store) = store();
        assert_eq!(
            store.check_store_layout().unwrap(),
            Ok(StoreLayoutState::Fresh)
        );
    }

    #[test]
    fn a_stamped_store_is_current() {
        let (_dir, store) = store();
        store.set_store_layout(STORE_LAYOUT).unwrap();
        assert_eq!(store.get_store_layout().unwrap(), Some(STORE_LAYOUT));
        assert_eq!(
            store.check_store_layout().unwrap(),
            Ok(StoreLayoutState::Current)
        );
    }

    /// A store from before the stamp: rows and no stamp. The words say what
    /// to do.
    #[test]
    fn a_store_with_rows_and_no_stamp_is_refused_with_the_way_out() {
        let (_dir, store) = store();
        store.set_network_identity("mainnet").unwrap();
        let mismatch = store.check_store_layout().unwrap().unwrap_err();
        assert_eq!(mismatch, StoreLayoutMismatch::stamped(None));
        let words = mismatch.to_string();
        assert!(
            words.contains("no store layout stamp")
                && words.contains(&format!("store layout {STORE_LAYOUT}"))
                && words.contains("delete RocksDB and re-sync from genesis"),
            "{words}"
        );
    }

    /// Stamp 1 is the script changes alone (rd/script-pair-store): a store
    /// built by that branch lacks the re-sync set's activity rows and senders
    /// bit, so this build refuses it.
    #[test]
    fn a_store_stamped_with_the_script_changes_alone_is_refused() {
        let (_dir, store) = store();
        store.set_store_layout(1).unwrap();
        assert_eq!(
            store.check_store_layout().unwrap(),
            Err(StoreLayoutMismatch::stamped(Some(1)))
        );
    }

    /// Stamp 2 is the re-sync set before live sync read a batch's max-supply
    /// claims in every batch: a store a build of it live-synced can miss a
    /// claim made in a batch with no UDT movement, so this build refuses it.
    #[test]
    fn a_store_stamped_before_live_claims_were_read_in_every_batch_is_refused() {
        let (_dir, store) = store();
        store.set_store_layout(2).unwrap();
        assert_eq!(
            store.check_store_layout().unwrap(),
            Err(StoreLayoutMismatch::stamped(Some(2)))
        );
    }

    /// Stamp 3 is the re-sync set before one max-supply rule held for both
    /// sync paths: a live store's claim depended on where its batches were
    /// cut, a bulk store took a claim older than the token. Refused.
    #[test]
    fn a_store_stamped_before_the_one_max_supply_rule_is_refused() {
        let (_dir, store) = store();
        store.set_store_layout(3).unwrap();
        assert_eq!(
            store.check_store_layout().unwrap(),
            Err(StoreLayoutMismatch::stamped(Some(3)))
        );
    }

    /// Stamp 4 is the re-sync set before an Omnilock claim was bound to the
    /// token's owner lock: its tokens can show a max supply any lock wrote.
    /// Refused.
    #[test]
    fn a_store_stamped_before_claims_were_bound_to_the_owner_is_refused() {
        let (_dir, store) = store();
        store.set_store_layout(4).unwrap();
        assert_eq!(
            store.check_store_layout().unwrap(),
            Err(StoreLayoutMismatch::stamped(Some(4)))
        );
    }

    /// Stamp 5 is the re-sync set before protocols were read by their pair
    /// (resync/all): its channels, actions, listings, claims and called locks
    /// took a protocol's code hash by any hash type, so this build refuses it.
    #[test]
    fn a_store_stamped_before_protocols_were_read_by_their_pair_is_refused() {
        let (_dir, store) = store();
        store.set_store_layout(5).unwrap();
        assert_eq!(
            store.check_store_layout().unwrap(),
            Err(StoreLayoutMismatch::stamped(Some(5)))
        );
    }

    /// Stamp 6 is the re-sync set before the recognised type codes (resync/protocol-pairs): its
    /// activity rows end at the participants, without the type codes that ran, so this build
    /// refuses it.
    #[test]
    fn a_store_stamped_before_the_recognised_type_codes_is_refused() {
        let (_dir, store) = store();
        store.set_store_layout(6).unwrap();
        assert_eq!(
            store.check_store_layout().unwrap(),
            Err(StoreLayoutMismatch::stamped(Some(6)))
        );
    }

    /// Stamp 7 is the re-sync set before the fix round's M1: label import
    /// wrote a token row with first block 0 for every labelled token, and
    /// live admitted a claim made before the token existed, so this build
    /// refuses it.
    #[test]
    fn a_store_stamped_with_label_placeholder_token_rows_is_refused() {
        let (_dir, store) = store();
        store.set_store_layout(7).unwrap();
        assert_eq!(
            store.check_store_layout().unwrap(),
            Err(StoreLayoutMismatch::stamped(Some(7)))
        );
    }

    /// Stamp 14 is the layout before lane "protocol drift", T: it recorded
    /// an item whose successor the read cannot read as gone, and its item
    /// and aggregate rows lack the unread fields, so this build refuses it.
    #[test]
    fn a_store_stamped_before_unread_items_were_frozen_is_refused() {
        let (_dir, store) = store();
        store.set_store_layout(14).unwrap();
        assert_eq!(
            store.check_store_layout().unwrap(),
            Err(StoreLayoutMismatch::stamped(Some(14)))
        );
    }

    #[test]
    fn a_store_of_another_layout_is_refused_naming_both() {
        let (_dir, store) = store();
        store.set_store_layout(STORE_LAYOUT + 1).unwrap();
        let mismatch = store.check_store_layout().unwrap().unwrap_err();
        assert_eq!(
            mismatch,
            StoreLayoutMismatch::stamped(Some(STORE_LAYOUT + 1))
        );
        let words = mismatch.to_string();
        assert!(
            words.contains(&format!("store layout {}", STORE_LAYOUT + 1))
                && words.contains(&format!("store layout {STORE_LAYOUT}")),
            "{words}"
        );
    }

    /// A row in any domain column family makes a store not fresh: the old
    /// layout's 32-byte label row alone is enough.
    #[test]
    fn any_domain_row_makes_a_store_not_fresh() {
        let (_dir, store) = store();
        let value = bincode::serialize(&ScriptInfo {
            name: "Default Lock".into(),
            ..Default::default()
        })
        .unwrap();
        store
            .put_cf(store.cf_script_info(), &[0x9b; 32], &value)
            .unwrap();
        assert_eq!(
            store.check_store_layout().unwrap(),
            Err(StoreLayoutMismatch::stamped(None))
        );
    }

    /// resync fix round 2, A: a store an earlier build left (without the
    /// column families this build added; one row and no stamp, or stamped 7)
    /// is read for what it is, writing nothing in it, and refused: by the
    /// inspection an opener makes before it opens, and by a secondary of it
    /// (the API, `status`, the TUI, the sequencer). The store's files and
    /// column families are as they were, so the earlier build still opens it.
    #[test]
    fn a_store_of_an_earlier_layout_is_read_without_writing_and_refused() {
        use earlier_layout_for_test::{
            create_earlier_layout_domain_store, store_files_and_column_families,
            ADDED_SINCE_LAYOUT_7,
        };
        for stamp in [None, Some(7)] {
            let dir = tempfile::tempdir().unwrap();
            let domain = dir.path().join("domain");
            create_earlier_layout_domain_store(&domain, stamp);
            let before = store_files_and_column_families(&domain);
            let assert_refused = |mismatch: StoreLayoutMismatch| {
                assert_eq!(mismatch.found, stamp);
                let words = mismatch.to_string();
                for added in ADDED_SINCE_LAYOUT_7 {
                    assert!(words.contains(added), "stamp {stamp:?}: {words}");
                }
                assert!(
                    words.contains(&format!(
                        "this build reads and writes store layout {STORE_LAYOUT}"
                    )) && words.contains("delete RocksDB and re-sync from genesis"),
                    "{words}"
                );
            };

            let inspected = inspect_domain_store(&domain, &dir.path().join("inspect"));
            match inspected {
                Ok(Some(Err(mismatch))) => assert_refused(mismatch),
                other => panic!("stamp {stamp:?}: the inspection refuses it, got {other:?}"),
            }

            let secondary =
                CkbadgerStore::open_domain_secondary(&domain, &dir.path().join("secondary"));
            match secondary.map(|store| store.check_store_layout()) {
                Ok(Ok(Err(mismatch))) => assert_refused(mismatch),
                Ok(other) => panic!("stamp {stamp:?}: a secondary refuses it, got {other:?}"),
                Err(error) => {
                    panic!("stamp {stamp:?}: a secondary opens it to refuse it: {error:#}")
                }
            }

            assert_eq!(
                store_files_and_column_families(&domain),
                before,
                "stamp {stamp:?}: the refused store is as it was"
            );
        }
    }

    /// resync fix round 4, the third read's NOTE-1: one list for the creation
    /// order, read by the creating open and by the rule: it begins with the
    /// column families the newest layout added (an earlier build's store
    /// lacks them), the tests' list of them is that same list, and the open
    /// makes them in that order.
    #[test]
    fn the_creation_order_begins_with_the_newest_layouts_column_families() {
        let order = domain_creation_order();
        assert_eq!(
            order[..DOMAIN_CFS_CREATED_FIRST.len()],
            DOMAIN_CFS_CREATED_FIRST
        );
        assert_eq!(
            earlier_layout_for_test::ADDED_SINCE_LAYOUT_7,
            DOMAIN_CFS_CREATED_FIRST
        );
        let mut sorted = order.clone();
        sorted.sort_unstable();
        let mut domain = DOMAIN_CFS.to_vec();
        domain.sort_unstable();
        assert_eq!(sorted, domain, "every domain column family, each once");
    }

    /// resync fix round 4, the third read's NOTE-1: a store of `default`
    /// alone (no domain family) holding a row in `default` was written (no
    /// build of ckbadger writes `default`: a foreign store at the path): it is
    /// refused, never taken for a creating open that has made nothing yet.
    #[test]
    fn a_store_with_a_row_in_default_alone_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let domain = dir.path().join("domain");
        {
            let mut opts = rocksdb::Options::default();
            opts.create_if_missing(true);
            let db = rocksdb::DB::open(&opts, &domain).unwrap();
            db.put(b"foreign", b"row").unwrap();
            db.flush().unwrap();
        }
        match inspect_domain_store(&domain, &dir.path().join("inspect")).unwrap() {
            Some(Err(mismatch)) => assert_eq!(mismatch.found, None),
            other => panic!("a row in `default` is refused, got {other:?}"),
        }
    }

    /// resync fix round 3, tests SHOULD-1: the column families alone refuse
    /// a store no other fact tells apart (each read by the inspection and by
    /// a secondary, nothing written in it): an earlier build's EMPTY store
    /// (its column families, no row, no stamp: never what a creating open of
    /// this build leaves, which makes the newest column families first); an
    /// earlier build's column families stamped with this build's layout; and
    /// this build's column families and one it does not know, stamped with
    /// this build's layout (refused, not opened).
    #[test]
    fn the_column_families_alone_refuse_a_store() {
        use earlier_layout_for_test::{
            create_domain_store_by_hand, earlier_layout_column_families,
            store_files_and_column_families, ADDED_SINCE_LAYOUT_7,
        };
        let earlier = earlier_layout_column_families();
        let mut with_unknown: Vec<&str> = DOMAIN_CFS.to_vec();
        with_unknown.push("a_column_family_of_a_later_build");
        // (the case, its column families, its stamp, the ones missing, the unknown ones)
        type Case<'a> = (
            &'a str,
            &'a [&'a str],
            Option<u32>,
            &'a [&'a str],
            &'a [&'a str],
        );
        let cases: [Case; 3] = [
            (
                "an earlier build's empty store",
                earlier.as_slice(),
                None,
                &ADDED_SINCE_LAYOUT_7,
                &[],
            ),
            (
                "an earlier build's column families stamped with this layout",
                earlier.as_slice(),
                Some(STORE_LAYOUT),
                &ADDED_SINCE_LAYOUT_7,
                &[],
            ),
            (
                "a column family this build does not know",
                with_unknown.as_slice(),
                Some(STORE_LAYOUT),
                &[],
                &["a_column_family_of_a_later_build"],
            ),
        ];
        for (case, column_families, stamp, missing, unknown) in cases {
            let dir = tempfile::tempdir().unwrap();
            let domain = dir.path().join("domain");
            create_domain_store_by_hand(&domain, column_families, false, stamp);
            let before = store_files_and_column_families(&domain);
            let expected = StoreLayoutMismatch {
                found: stamp,
                column_families: StoreColumnFamilies {
                    missing: missing.iter().map(|name| name.to_string()).collect(),
                    unknown: unknown.iter().map(|name| name.to_string()).collect(),
                },
            };
            assert_eq!(
                inspect_domain_store(&domain, &dir.path().join("inspect")).unwrap(),
                Some(Err(expected.clone())),
                "{case}: the inspection refuses it"
            );
            let secondary =
                CkbadgerStore::open_domain_secondary(&domain, &dir.path().join("secondary"))
                    .unwrap();
            assert_eq!(
                secondary.check_store_layout().unwrap(),
                Err(expected),
                "{case}: a secondary refuses it"
            );
            drop(secondary);
            assert_eq!(
                store_files_and_column_families(&domain),
                before,
                "{case}: the refused store is as it was"
            );
        }
    }

    /// resync fix round 3, tests NOTE-2: the inspection's pass paths, on
    /// stores this build's open made: one never stamped (fresh), and one
    /// stamped with its stamp flushed to a table file the store's own options
    /// wrote (the inspection opens with options of its own).
    #[test]
    fn the_inspection_passes_a_fresh_store_and_a_stamped_one() {
        let dir = tempfile::tempdir().unwrap();
        let domain = dir.path().join("domain");
        drop(CkbadgerStore::open_domain(&domain).unwrap());
        assert_eq!(
            inspect_domain_store(&domain, &dir.path().join("inspect")).unwrap(),
            Some(Ok(StoreLayoutState::Fresh))
        );
        {
            let store = CkbadgerStore::open_domain(&domain).unwrap();
            store.set_store_layout(STORE_LAYOUT).unwrap();
            store.flush_column_families(&[CF_SYNC_META]).unwrap();
        }
        assert_eq!(
            inspect_domain_store(&domain, &dir.path().join("inspect")).unwrap(),
            Some(Ok(StoreLayoutState::Current))
        );
    }

    /// resync fix round 3, item 5 (logic N-3, tests NOTE-9): a store path
    /// given with a trailing separator (a config's `data/domain/`) names the
    /// same store, and the inspection of it creates nothing inside it: its
    /// secondary's directory is the store's sibling.
    #[test]
    fn an_inspection_through_a_path_with_a_trailing_separator_creates_nothing_in_the_store() {
        use earlier_layout_for_test::{
            create_earlier_layout_domain_store, store_files_and_column_families,
        };
        let dir = tempfile::tempdir().unwrap();
        let domain = dir.path().join("domain");
        create_earlier_layout_domain_store(&domain, Some(7));
        let before = store_files_and_column_families(&domain);
        let given = std::path::PathBuf::from(format!("{}/", domain.display()));
        let secondary =
            crate::store::secondary_store_path(&given, crate::store::SecondaryStoreOwner::Inspect);
        assert!(matches!(
            inspect_domain_store(&given, &secondary).unwrap(),
            Some(Err(_))
        ));
        assert_eq!(
            store_files_and_column_families(&domain),
            before,
            "nothing is created inside the store"
        );
    }

    /// resync fix round 3, M (logic MUST-1): RocksDB writes `CURRENT` before
    /// a creating open has made every column family, so a reader can meet
    /// this build's store holding `default` and the first column families of
    /// [`domain_creation_order`], no row and no stamp. That store is still
    /// being created: not ready (look again), never refused, by the inspection
    /// an opener makes and by a secondary; nothing is written in it.
    #[test]
    fn a_store_still_being_created_is_not_ready_never_refused() {
        use earlier_layout_for_test::{create_store_in_creation, store_files_and_column_families};
        let all = domain_creation_order().len();
        for made in [0, 1, all / 2, all - 1] {
            let dir = tempfile::tempdir().unwrap();
            let domain = dir.path().join("domain");
            create_store_in_creation(&domain, made);
            let before = store_files_and_column_families(&domain);
            assert_eq!(
                inspect_domain_store(&domain, &dir.path().join("inspect")).unwrap(),
                Some(Ok(StoreLayoutState::NotReady)),
                "{made} of {all} made: the inspection waits"
            );
            let secondary =
                CkbadgerStore::open_domain_secondary(&domain, &dir.path().join("secondary"))
                    .unwrap();
            assert_eq!(
                secondary.check_store_layout().unwrap(),
                Ok(StoreLayoutState::NotReady),
                "{made} of {all} made: a secondary waits"
            );
            drop(secondary);
            assert_eq!(
                store_files_and_column_families(&domain),
                before,
                "{made} of {all} made: nothing is written in it"
            );
        }
    }

    /// A partial set of this build's column families beside THIS build's
    /// stamp is not ready: the stamp says this build made the store, and the
    /// list is the stale half of a reader's two reads (the families listed
    /// before the creating open ended, the stamp read after; resync fix round
    /// 4, A). Beside another layout's stamp, or beside rows with no stamp
    /// (this build stamps before any row), it is refused. Re-pinned on purpose
    /// (round 3 refused it beside this build's stamp too, which the race of
    /// the two reads turns into a refusal of this build's healthy store).
    #[test]
    fn a_partial_store_is_not_ready_beside_this_builds_stamp_and_refused_beside_another_or_rows() {
        use earlier_layout_for_test::create_domain_store_by_hand;
        let order = domain_creation_order();
        let made = &order[..order.len() - 1];
        for (row, stamp, refused) in [
            (false, Some(STORE_LAYOUT), false),
            (true, Some(STORE_LAYOUT), false),
            (false, Some(7), true),
            (true, None, true),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let domain = dir.path().join("domain");
            create_domain_store_by_hand(&domain, made, row, stamp);
            match inspect_domain_store(&domain, &dir.path().join("inspect")).unwrap() {
                Some(Err(mismatch)) if refused => assert_eq!(mismatch.found, stamp),
                Some(Ok(StoreLayoutState::NotReady)) if !refused => {}
                other => panic!("row {row}, stamp {stamp:?}: refused {refused}, got {other:?}"),
            }
        }
    }

    #[test]
    fn a_stamp_that_is_not_four_bytes_is_an_error() {
        let (_dir, store) = store();
        store
            .put_cf(store.cf_sync_meta(), sync_meta_keys::STORE_LAYOUT, &[1, 0])
            .unwrap();
        let err = store.get_store_layout().unwrap_err().to_string();
        assert!(err.contains("store_layout record is 2 bytes"), "{err}");
    }
}
