use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use tracing::warn;

use ckbadger_common::TokenBalance;
use ckbadger_store::batch::StoreBatch;
use ckbadger_store::types::{TokenInfo, TokenTransferRecord};

use crate::parser::{ParsedUdtCell, ParsedUdtTransfer};
use crate::sync::token_helpers::{
    token_max_supply_claim, MaxSupplyClaims, MaxSupplyObservation, OnchainTokenInfoTimeline,
};

use ckbadger_store::keys;

use super::entity_stats::{apply_token_daily, EntityStatsOverlay, SharedEntityStatsOverlay};
use crate::sync::types::{EntityDateKey, TokenDailyChanges};

use super::BatchWriter;

/// Batch state for UDT writes.
///
/// The hourly transfer counters are no longer cached here: they live in the
/// batch-wide `EntityStatsOverlay`, whose block overlay journals them per
/// block. A private cache beside the overlay would be a second source of "the
/// current value".
pub(crate) struct UdtBatchState {
    stats: SharedEntityStatsOverlay,
}

impl BatchWriter {
    pub(crate) fn new_udt_batch_state(&self, stats: SharedEntityStatsOverlay) -> UdtBatchState {
        UdtBatchState { stats }
    }

    /// Per-block token daily capacity/knowledge deltas and transaction counts.
    ///
    /// Every mutation goes through the batch overlay, which records the value
    /// as of the end of the previous block the first time a given block touches
    /// a given key. Its block journal entry is what restores these rows
    /// after a shallow fork. Every contribution carries at least one transaction,
    /// so every one is written, including a net-zero capacity change.
    pub fn update_token_daily_deltas_batch(
        &self,
        changes: &TokenDailyChanges<EntityDateKey>,
        overlay: &mut EntityStatsOverlay,
    ) -> Result<()> {
        // One `multi_get` for every key this family touches, instead of a point
        // read per key inside the loop. The overlay keeps whatever a previous
        // writer already computed, so warming it can never resurrect a stale
        // pre-batch value (`prefetch_never_overwrites_a_value_the_batch_computed`).
        let mut prefetch_keys: Vec<Vec<u8>> = Vec::new();
        for (_, map) in changes.by_block() {
            for (type_hash, date_yyyymmdd) in map.keys() {
                prefetch_keys
                    .push(keys::encode_token_daily_key(type_hash, *date_yyyymmdd).to_vec());
            }
        }
        prefetch_keys.sort_unstable();
        prefetch_keys.dedup();
        overlay.prefetch(self.store.as_ref(), &prefetch_keys)?;

        for (block, map) in changes.by_block() {
            for ((type_hash, date_yyyymmdd), contribution) in map {
                let key = keys::encode_token_daily_key(type_hash, *date_yyyymmdd).to_vec();
                let ctx = || {
                    format!(
                        "token_daily type_hash=0x{} date={} block={}",
                        hex::encode(type_hash),
                        date_yyyymmdd,
                        block
                    )
                };
                if contribution.tx_count == 0 {
                    anyhow::bail!("token daily contribution without a transaction: {}", ctx());
                }
                let prev = overlay.current(self.store.as_ref(), &key)?;
                let next = apply_token_daily(prev.as_deref(), contribution, &ctx)?;
                overlay.mutate(*block, &key, next)?;
            }
        }
        Ok(())
    }

    /// Test-only adapter: run a flat `(entity, delta)` map through the real
    /// per-block writer as a single block — one transaction per entry — then
    /// stage the overlay.
    ///
    /// The value semantics these callers assert (accumulate, fail on a corrupt
    /// existing row) are covered here; the per-block journal semantics by
    /// `entity_stats`' own unit tests and `tests/entity_stats_rollback.rs`.
    #[cfg(test)]
    pub(crate) fn update_token_daily_deltas_batch_flat_for_test(
        &self,
        changes: &HashMap<(Vec<u8>, u32), (i128, i128)>,
        batch: &mut StoreBatch,
    ) -> Result<()> {
        let mut by_block = TokenDailyChanges::new();
        for (key, (capacity_delta, knowledge_delta)) in changes {
            by_block.add_tx(1, key.clone(), *capacity_delta, *knowledge_delta, 0)?;
        }
        let mut overlay = EntityStatsOverlay::standalone(self.store())?;
        self.update_token_daily_deltas_batch(&by_block, &mut overlay)?;
        overlay.stage_final(batch)
    }

    /// Look up UDT cell info for multiple outpoints.
    /// Returns (type_script_hash, type_code_hash, type_hash_type, type_args, lock_script_hash, amount, standard).
    ///
    /// `script_hashes` holds each input's script hashes as the parser derived
    /// them once for the batch; they are read from there, not derived again.
    pub fn get_udt_cells_info_batch(
        &self,
        network: crate::parser::registry::Network,
        outpoints: &[(&[u8], i16)],
        script_hashes: &crate::sync::types::InputScriptHashes,
    ) -> Result<HashMap<(Vec<u8>, i16), (Vec<u8>, Vec<u8>, i16, Vec<u8>, Vec<u8>, u128, String)>>
    {
        if outpoints.is_empty() {
            return Ok(HashMap::new());
        }

        // UDT cells are stored in live_cells CF with their cell info.
        // We need to look up the cell info and extract UDT-specific data from the type script.
        // However, live_cells don't store the full UDT amount — that's token-specific.
        // For the RocksDB path, UDT cell data is tracked via the tokens/token_holders CFs,
        // and the cell info in live_cells contains the type_script_hash for lookup.
        //
        // Since the caller needs this for transfer detection (to know what token is being
        // transferred when an input is consumed), we look up the cell info from the store.
        let mut result = HashMap::with_capacity(outpoints.len());

        for &(tx_hash, output_index) in outpoints {
            // UDT transfer inputs must come from pre-batch live state.
            // Do not fall back to consumed_cells here: historical consumed entries
            // can reintroduce already-spent cells and produce false negative deltas.
            let cell_info = self
                .store
                .get_cell(tx_hash, output_index, &self.append_only_store)?;

            if let Some(info) = cell_info {
                let (lock_script_hash, type_script_hash) = script_hashes
                    .get(&(tx_hash.to_vec(), output_index))
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "UDT input has no derived script hashes: outpoint=0x{}:{}",
                            hex::encode(tx_hash),
                            output_index
                        )
                    })?;
                // The cell's type script, whole or absent, from the payload's
                // one accessor (`LiveCellInfo::type_script`: a stored payload
                // has all of it or none, its codec refuses a partial one).
                // The parser derived the script hashes from the same payload,
                // so the two agree on whether the cell is typed. A cell
                // without a type script is no token's cell. A disagreement is
                // a defect of this build and is refused with the cell named.
                // (It was one pattern over four separate options that
                // skipped, in silence, every combination but "all present":
                // a second path for states that cannot be, and one that would
                // drop a token's consumed cell from its transfers.)
                let (type_script_hash, (type_code_hash, type_hash_type, type_args)) =
                    match (*type_script_hash, info.type_script()) {
                        (None, None) => continue,
                        (Some(type_script_hash), Some(type_script)) => {
                            (type_script_hash, type_script)
                        }
                        (derived, payload) => anyhow::bail!(
                            "{LIVE_TOKEN_WRITER}: the derived script hashes and the stored \
                             payload disagree on the consumed cell's type script: \
                             outpoint=0x{}:{}, derived type script hash present={}, payload \
                             type script present={}",
                            hex::encode(tx_hash),
                            output_index,
                            derived.is_some(),
                            payload.is_some()
                        ),
                    };

                // What the cell is, its pair says: a token's cell is a cell
                // under a UDT pair, by the amount rule's own test
                // (`UdtParser::is_udt_code_hash_bytes`), the test creation
                // applied when it recorded the cell's amount. Any other typed
                // cell is no UDT input. (It was "a token row stands under the
                // cell's type script hash": that read a LOST row as "no
                // token's cell" and passed the cell by.)
                let Some(standard) = crate::parser::UdtParser::is_udt_code_hash_bytes(
                    network,
                    type_code_hash,
                    type_hash_type,
                ) else {
                    continue;
                };
                let place = || {
                    format!(
                        "prev_outpoint=0x{}:{}, created_at_block={}, type_script_hash=0x{}, \
                         data_size={}",
                        hex::encode(tx_hash),
                        output_index,
                        info.created_at_block,
                        hex::encode(type_script_hash),
                        info.data_size
                    )
                };

                // The token's cell, read by the one rule
                // (`UdtParser::recorded_amount`) from its payload: the amount
                // recorded when the cell was created and its data length.
                //
                // The refusal is the rule's one typed error
                // (`LostUdtAmountAt`), which carries the cell's out point:
                // this writer reads cells by their out points and knows no
                // consumer, so its caller, which does, names the transaction
                // that spends the cell and gives the error the live path's
                // class (`sync::batch`, the UDT stage: rebuild-required).
                let recorded =
                    crate::parser::UdtParser::recorded_amount(info.udt_amount, info.data_size)
                        .map_err(|lost| {
                            anyhow::Error::new(lost.at(
                                LIVE_TOKEN_WRITER,
                                (tx_hash, i64::from(output_index)),
                                place(),
                            ))
                        })?;
                // A cell of the token whose data is shorter than an amount
                // holds none (an owner-mode cell, for one: the type script
                // admits it). It takes no part in transfer matching; its
                // capacity is in the token's history all the same
                // (`pipeline::token_daily_member`). The amount rule records
                // none for it, in silence for the xUDT layout and with a
                // warning for sUDT (`token_helpers::parse_parsed_cell_udt_amount`,
                // `binary_facts::parse_binary_udt_amount`).
                let Some(amount) = recorded else {
                    continue;
                };

                // The cell carries an amount, zero included: its token has
                // its row, from its first such cell (`TokenFirstCell`), on a
                // store either sync path of this build wrote. No row, or the
                // row of another standard than the cell's pair, is a lost
                // row: the typed refusal ([`LostTokenRowAt`]), which the
                // caller places and classes as it does a lost amount.
                let lost_row = |what: String| {
                    anyhow::Error::new(LostTokenRowAt {
                        what,
                        out_point: Some((tx_hash.to_vec(), i64::from(output_index))),
                        place: format!("{}, amount={amount}", place()),
                    })
                };
                let Some(token_info) = self.store.get_token(&type_script_hash)? else {
                    return Err(lost_row(
                        "the cell carries an amount and its token has no row: the row written \
                         when the token's first cell with an amount was created is lost"
                            .to_string(),
                    ));
                };
                if token_info.standard != standard.as_str() {
                    return Err(lost_row(format!(
                        "the cell carries an amount and its token's row is of standard `{}` and \
                         the cell's pair is `{}`: the row is not the one the token's first cell \
                         with an amount wrote",
                        token_info.standard,
                        standard.as_str()
                    )));
                }
                // The cell's type script is handed on from ONE source, its
                // own payload: the code hash, the hash type and the args the
                // pair test and the type script hash were made of. (The hash
                // type and the args came from the token's row, unchecked
                // against the payload's code hash beside them.) The row is
                // asked two things only: that it is there, and that it is of
                // the cell's standard.
                result.insert(
                    (tx_hash.to_vec(), output_index),
                    (
                        type_script_hash.to_vec(),
                        type_code_hash.to_vec(),
                        type_hash_type,
                        type_args.to_vec(),
                        lock_script_hash.to_vec(),
                        amount,
                        standard.as_str().to_string(),
                    ),
                );
            }
        }

        Ok(result)
    }

    /// Process a batch of UDT transfers: upsert tokens and update holder balances.
    /// Raw timestamps are preserved in transfer rows; chain times own hourly buckets.
    pub(crate) fn process_udt_transfers_batch_with_state(
        &self,
        transfers: &[(&ParsedUdtTransfer, &[u8], i64)],
        first_cells: &TokenFirstCells<'_>,
        holder_changes: &TokenHolderChanges,
        max_supply_observations: &HashMap<Vec<u8>, MaxSupplyClaims>,
        onchain_token_info: &HashMap<Vec<u8>, OnchainTokenInfoTimeline>,
        block_timestamps: &HashMap<i64, i64>,
        block_chain_times_ms: &HashMap<i64, i64>,
        batch: &mut StoreBatch,
        state: &mut UdtBatchState,
    ) -> Result<()> {
        // Step 1: Collect unique tokens and aggregate stats.
        //
        // Every set this writer walks while it writes is walked in KEY order
        // (the tokens the batch names, a block's holders), so which token's
        // or holder's error a bad batch meets first, and the order of its
        // store reads, are the same on every run. They were `HashMap`s
        // walked as they lay, each build's own order. (The walk no longer
        // decides the journal's bytes: a block's journal rows are numbered
        // in (cf, key) order where they are staged, `BlockOverlay::finish`.)
        // None of the sets has an order of its own to keep: a token's row,
        // counter and holders are one row a key, whatever order the batch
        // met them in.
        let mut token_updates: BTreeMap<Vec<u8>, TokenUpdate> = BTreeMap::new();
        // Keyed by block so the overlay can record one pre-image per block —
        // a batch-flat `(type_hash, hour)` key cannot say which block moved it.
        let mut hourly_transfer_updates: HashMap<(i64, Vec<u8>, i64), i64> = HashMap::new();

        for (transfer, tx_hash, block_number) in transfers {
            let entry = token_updates
                .entry(transfer.type_script_hash.clone())
                .or_insert_with(|| TokenUpdate {
                    transfers_by_block: BTreeMap::new(),
                    first_transfer: (*block_number, *tx_hash),
                });
            let in_block = entry.transfers_by_block.entry(*block_number).or_insert(0);
            *in_block = in_block.checked_add(1).ok_or_else(|| {
                anyhow::anyhow!(
                    "token transfers_count overflow: type_hash=0x{}, tx_hash=0x{}, block={}, current={}",
                    hex::encode(&transfer.type_script_hash),
                    hex::encode(tx_hash),
                    block_number,
                    in_block
                )
            })?;

            let chain_time_ms = block_chain_times_ms
                .get(block_number)
                .copied()
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "missing block chain time for UDT transfer aggregation: type_hash=0x{}, tx_hash=0x{}, block_number={}",
                        hex::encode(&transfer.type_script_hash),
                        hex::encode(tx_hash),
                        block_number
                    )
                })?;
            let hour_bucket = ckbadger_common::stats_bucket::stats_hour_index(chain_time_ms)?;
            *hourly_transfer_updates
                .entry((
                    *block_number,
                    transfer.type_script_hash.clone(),
                    hour_bucket,
                ))
                .or_insert(0) += 1;
        }

        // Step 2: the row of every token the batch says something about: a
        // transfer of it, its first cell that carries an amount, a
        // max-supply claim, on-chain metadata. ONE loop, and each token's row
        // is written once, through the batch, with ALL the batch says of it
        // ([`TokenRowThroughBatch`]).
        //
        // It was four places, each handing on a part: a batch with no
        // transfer wrote rows with their claims and metadata; a batch with
        // transfers wrote the moving tokens' rows with both, the rows of
        // tokens with a first cell and no transfer with both, and the rows
        // of claimed tokens without their metadata; a token named by
        // on-chain metadata alone was not visited. So what a Unique Cell
        // said of a token with a stored row reached that row or did not,
        // by whether an UNRELATED token moved in the batch. The bulk sync
        // applies it always.
        let mut named: BTreeSet<&[u8]> = BTreeSet::new();
        named.extend(token_updates.keys().map(Vec::as_slice));
        named.extend(first_cells.keys().copied());
        named.extend(max_supply_observations.keys().map(Vec::as_slice));
        named.extend(onchain_token_info.keys().map(Vec::as_slice));
        for type_hash in named {
            let update = token_updates.get(type_hash);
            // The stored row, or the row the token's first cell with an
            // amount creates in this batch ([`TokenFirstCell`]).
            let Some(base) = self.token_row_base(type_hash, first_cells)? else {
                match update {
                    // A transfer is of cells that carry an amount: its token
                    // had such a cell before the batch (a stored row) or has
                    // one created in it. Neither: the row is lost.
                    Some(update) => return Err(lost_row_of_a_moving_token(type_hash, update)),
                    // A claim or metadata naming a token the chain holds no
                    // cell with an amount of yet: no row to write it into.
                    None => continue,
                }
            };
            // The stats CF counter is the source of truth for accumulation;
            // the row's `transfers_count` is its copy.
            let transfers = match update {
                Some(update) => Some(TokenTransfersThroughBatch {
                    before: self.store.get_token_transfers_count(type_hash)?,
                    by_block: &update.transfers_by_block,
                }),
                None => None,
            };
            TokenRowThroughBatch {
                type_hash,
                base,
                transfers,
                max_supply: claims_of(max_supply_observations, type_hash),
                onchain: onchain_token_info.get(type_hash),
            }
            .write(batch)?;
            // The counter as of the end of every block that moves it, in
            // that block's scope.
            if let Some(transfers) = &transfers {
                for &block_number in transfers.by_block.keys() {
                    batch.at(block_number).put_token_transfers_count(
                        type_hash,
                        transfers.through(type_hash, block_number)?,
                    );
                }
            }
        }
        if transfers.is_empty() {
            // no amount moved: no hourly count, holder or transfer row
            return Ok(());
        }

        // Step 2.6: Update per-hour transfer counts using each transfer's block
        // timestamp, in ascending block order so each block's journal entry is
        // the previous block's value.
        let mut hourly_in_block_order: Vec<((i64, Vec<u8>, i64), i64)> =
            hourly_transfer_updates.into_iter().collect();
        hourly_in_block_order.sort_by(|a, b| a.0.cmp(&b.0));
        for ((block_number, type_hash, hour_bucket), count_delta) in hourly_in_block_order {
            let key = ckbadger_store::keys::encode_token_hourly_key(&type_hash, hour_bucket);
            state.stats.mutate_hourly(
                self.store.as_ref(),
                block_number,
                &key,
                count_delta,
                &|| {
                    format!(
                        "token_hourly type_hash=0x{} hour_bucket={} block={}",
                        hex::encode(&type_hash),
                        hour_bucket,
                        block_number
                    )
                },
            )?;
        }

        // Step 3: the holders, from the batch's CELLS ([`TokenHolderChanges`]:
        // per block and (token, lock), the sums of the amounts the block
        // created and consumed), as the bulk sync's are. A holder whose two
        // sums are equal keeps its balance: not read, not written.
        //
        // Step 4: Apply each block's balance changes on top of the balances
        // the previous block left, in that block's scope, so the holder rows
        // and both balance-ordered indexes are journaled per block. Holder
        // count is read from the resulting holder CF.
        let mut balances: HashMap<(Vec<u8>, Vec<u8>), TokenBalance> = HashMap::new();
        for (block_number, block_changes) in holder_changes {
            let mut batch = batch.at(*block_number);
            for (holder, change) in block_changes {
                let (received, sent) = (&change.created, &change.consumed);
                if received == sent {
                    continue;
                }
                let (type_hash, lock_hash) = holder;
                let old_balance = match balances.get(holder) {
                    Some(balance) => balance.clone(),
                    // A holder without a row holds nothing (rows are deleted at zero).
                    None => self
                        .store
                        .get_token_holder_balance(type_hash, lock_hash)?
                        .unwrap_or_else(TokenBalance::zero),
                };
                // Net-difference apply; checked_sub None is the preserved balance-underflow
                // guard (was `new_balance < 0`).
                let new_balance = if received >= sent {
                    let net = received
                        .checked_sub(sent)
                        .expect("ordered TokenBalance subtraction");
                    old_balance.checked_add(&net).ok_or_else(|| {
                        anyhow::anyhow!(
                            "token holder balance overflow: type_hash=0x{}, lock_hash=0x{}, block={}, balance={}, created={}, consumed={}",
                            hex::encode(type_hash),
                            hex::encode(lock_hash),
                            block_number,
                            old_balance,
                            received,
                            sent
                        )
                    })?
                } else {
                    let net = sent
                        .checked_sub(received)
                        .expect("ordered TokenBalance subtraction");
                    // The stored holder balance cannot explain the spend:
                    // rebuild-required (D-4c).
                    old_balance.checked_sub(&net).ok_or_else(|| {
                        super::aggregate_underflow(format!(
                            "token holder balance underflow: type_hash=0x{}, lock_hash=0x{}, block={}, balance={}, created={}, consumed={}",
                            hex::encode(type_hash),
                            hex::encode(lock_hash),
                            block_number,
                            old_balance,
                            received,
                            sent
                        ))
                    })?
                };

                if !old_balance.is_zero() {
                    batch.delete_token_holder_by_balance(type_hash, lock_hash, &old_balance);
                    batch.delete_addr_token_by_balance(lock_hash, type_hash, &old_balance);
                }

                if !new_balance.is_zero() {
                    batch.put_token_holder(type_hash, lock_hash, &new_balance);
                    batch.put_token_holder_by_balance(type_hash, lock_hash, &new_balance);
                    batch.put_addr_token_by_balance(lock_hash, type_hash, &new_balance);
                } else {
                    batch.delete_token_holder(type_hash, lock_hash);
                }
                balances.insert(holder.clone(), new_balance);
            }
        }

        // Step 6: Write individual transfer records for the token transfers tab,
        // each in its block's scope. Use a per-(type_hash, block_number) counter
        // as tx_idx to generate unique keys.
        let mut transfer_idx: HashMap<(Vec<u8>, i64), i32> = HashMap::new();
        for (transfer, tx_hash, block_number) in transfers {
            let idx = transfer_idx
                .entry((transfer.type_script_hash.clone(), *block_number))
                .or_insert(0);
            let timestamp = block_timestamps
                .get(block_number)
                .copied()
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "missing block timestamp for token transfer record: type_hash=0x{}, tx_hash=0x{}, block_number={}",
                        hex::encode(&transfer.type_script_hash),
                        hex::encode(tx_hash),
                        block_number
                    )
                })?;
            let record = TokenTransferRecord {
                tx_hash: tx_hash.to_vec(),
                block_number: *block_number,
                from_lock_hash: transfer.from_lock_hash.clone(),
                to_lock_hash: transfer.to_lock_hash.clone(),
                amount: transfer.amount.clone(),
                is_mint: transfer.is_mint,
                is_burn: transfer.is_burn,
                timestamp,
            };
            batch.at(*block_number).put_token_transfer(
                &transfer.type_script_hash,
                *block_number,
                *idx,
                &record,
            );
            *idx += 1;
        }

        Ok(())
    }
}

/// The first observed max supply fills an unknown one; a conflicting
/// observation keeps the stored value (reported once, by the final row).
/// Both sync paths apply on-chain max-supply claims through this rule: live
/// from the batch writer, bulk from `TokenOwner::emit_snapshot_rows`.
pub(crate) fn apply_observed_max_supply(
    type_hash: &[u8],
    info: &mut TokenInfo,
    observed: u128,
    report: bool,
) {
    match info.max_supply {
        Some(existing) if existing != observed => {
            if report {
                warn!(
                    token_type_hash = %hex::encode(type_hash),
                    existing_max_supply = existing,
                    observed_max_supply = observed,
                    "conflicting on-chain max supply observation; keeping existing value"
                );
            }
        }
        _ => {
            info.max_supply = Some(observed);
        }
    }
}

/// The live token writer's name in its refusals of a consumed cell.
const LIVE_TOKEN_WRITER: &str = "live token writer: consumed cell of a token";

/// The live token writer's refusal of a consumed cell under a UDT pair that
/// carries an amount, zero included, and whose token's row is not there (or
/// is the row of another standard than the cell's pair): a lost row.
///
/// A token has its row from its first cell that carries an amount
/// ([`TokenFirstCell`]), on both sync paths, so on a store this build wrote
/// every such cell finds its token's row:
///
/// - the bulk sync makes the token's accumulator from every UDT-tagged cell
///   with an amount (`TokenOwner::apply_tx`) and writes a row for every
///   accumulator (`emit_snapshot_rows`);
/// - the live path writes the row in the batch that creates the token's
///   first such cell, in that block's scope, with the cell's own rows: one
///   atomic domain commit. A rollback that takes the block takes both, and
///   the replay writes both;
/// - after the hand-over the live path reads the rows the bulk sync wrote;
/// - a cell created and consumed in one batch is read from the batch, not
///   from the store, and this reader is not asked;
/// - no writer deletes a token's row while the chain holds its first cell
///   (the row outlives the token's last cell; label import writes no row and
///   deletes none).
///
/// The one way the two paths differ is no chain a node serves: the live UDT
/// stage reads no cellbase output, and a cellbase output has no type script
/// (after genesis by the consensus rule; in genesis a chain spec gives a cell
/// a lock alone, or a TYPE_ID type script).
///
/// So on a store this build opens the state means one thing: a row this
/// build wrote, or should have written, is gone (corruption, or a defect of
/// this build). The other cause there was, a store of a build whose live
/// path made a row from a transfer only and met a token whose first cells
/// held zero, is another layout's store and is refused at start
/// (`STORE_LAYOUT` 11). Like a lost amount it is typed, carries the cell's out point
/// for the caller to name the transaction that spends the cell (where a
/// consumed cell read from the store showed it; the writer's own step, for a
/// cell the process still held in memory, names the token and the
/// transaction that moves it: `lost_row_of_a_moving_token`), and is the
/// rebuild-required stop on the live path (`lost_stored_udt_amount`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LostTokenRowAt {
    what: String,
    /// The consumed cell that showed the loss, where the reader of consumed
    /// cells met it; none where the writer's own step did (it knows the
    /// token and the transaction that moves it, and its place says them).
    out_point: Option<(Vec<u8>, i64)>,
    place: String,
}

impl LostTokenRowAt {
    /// The cell whose token's row is lost (the hash of the transaction that
    /// created it and its output index), where a cell showed the loss.
    pub(crate) fn out_point(&self) -> Option<(&[u8], i64)> {
        self.out_point
            .as_ref()
            .map(|(tx_hash, output_index)| (tx_hash.as_slice(), *output_index))
    }

    /// The same refusal with more of its place, put first (the transaction
    /// that spends the cell, which this writer's caller knows).
    pub(crate) fn with_place_before(mut self, more: &str) -> Self {
        self.place = format!("{more}, {}", self.place);
        self
    }
}

impl std::fmt::Display for LostTokenRowAt {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{LIVE_TOKEN_WRITER}: {}: {}",
            self.what, self.place
        )
    }
}

impl std::error::Error for LostTokenRowAt {}

/// The writer's own meeting with a lost row: a token MOVES in a batch that
/// neither finds its row in the store nor creates a cell of it that carries
/// an amount. What moves is cells that carry an amount, and with none
/// created in the batch they were consumed, from before it: the token had
/// its row ([`TokenFirstCell`]). The reader of consumed cells refuses such a
/// cell when the batch reads it from the store; this is the same fact for a
/// cell the process still held in memory, so it is the same typed refusal,
/// placed by the token and the transaction that moves it, and the same
/// rebuild-required stop on the live path.
#[cold]
fn lost_row_of_a_moving_token(type_hash: &[u8], update: &TokenUpdate<'_>) -> anyhow::Error {
    let (block_number, tx_hash) = update.first_transfer;
    anyhow::Error::new(LostTokenRowAt {
        what: "cells of the token that carry an amount move and its token has no row: the row \
               written when the token's first cell with an amount was created is lost"
            .to_string(),
        out_point: None,
        place: format!(
            "type_script_hash=0x{}, block={block_number}, tx_hash=0x{}",
            hex::encode(type_hash),
            hex::encode(tx_hash)
        ),
    })
}

/// Tests: the writer's own lost-row refusal (it names no consumed cell), for
/// a test of what its callers do with one.
#[cfg(test)]
pub(crate) fn lost_row_of_a_moving_token_for_test(
    type_hash: &[u8],
    block_number: i64,
    tx_hash: &[u8],
) -> anyhow::Error {
    lost_row_of_a_moving_token(
        type_hash,
        &TokenUpdate {
            transfers_by_block: BTreeMap::from([(block_number, 1)]),
            first_transfer: (block_number, tx_hash),
        },
    )
}

struct TokenUpdate<'a> {
    /// Transfers of this token per block of the batch.
    transfers_by_block: BTreeMap<i64, i64>,
    /// The token's first transfer of the batch: its block and transaction.
    first_transfer: (i64, &'a [u8]),
}

/// What gives a token its row: its first cell that carries an amount, the
/// amount zero included, at that cell's block.
///
/// THE statement of "this token now exists", for both sync paths. The bulk
/// token owner makes a token's accumulator from the first such cell it meets
/// (`TokenOwner::apply_tx`, `TokenAccum::from_view`); the live writer makes
/// the row from the first such cell a batch creates, when the store holds
/// none ([`TokenRowBase::CreatedBy`]). Both build the row by
/// [`token_row_from_first_cell`]. A cell carries an amount when it is under a
/// UDT pair and its data is 16 bytes or longer: `UdtParser::parse_udt_cell`
/// on the live path, a UDT tag with a recorded amount on the bulk path, the
/// one pair rule and the one amount rule under both. The two paths read
/// different forms of a cell (the node's JSON output and its data; the bulk
/// build's binary facts), so they share the rule and the row, not the line
/// of code that meets the cell; `sync::batch`'s zero-first tests hold them
/// to one store.
///
/// On the live path it was a transfer, and an amount of zero is no transfer:
/// a new token whose first cells held zero had no row until an amount moved
/// (the API answers 500 for an indexed cell with an amount and no row), and
/// its row then said the block of that movement.
#[derive(Clone, Copy)]
pub(crate) struct TokenFirstCell<'a> {
    pub(crate) cell: &'a ParsedUdtCell,
    pub(crate) block_number: i64,
}

/// What a batch changes of each holder's balance of each token, block by
/// block: for a (type script hash, lock script hash), the sums of the amounts
/// of the lock's cells of the token that the block CREATED and that it
/// CONSUMED, in the wide type ([`TokenBalance`]).
///
/// A holder's balance is the sum of its live cells of the token, so its
/// change in a block is exactly these two sums: this is what the bulk sync's
/// token owner applies cell by cell, and the live path now applies the same
/// (round 5). It was derived from the batch's transfers, which are a netted
/// view of the same cells: equal for every transaction whose transfers were
/// emitted, and different where the transfer builder skipped a token (a
/// netted amount above `u128`), so the two paths could hold other holders.
/// In key order, as every set the writer walks.
pub(crate) type TokenHolderChanges = BTreeMap<i64, BTreeMap<(Vec<u8>, Vec<u8>), HolderChange>>;

/// The two sums of [`TokenHolderChanges`] for one holder of one token in one
/// block.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct HolderChange {
    pub(crate) created: TokenBalance,
    pub(crate) consumed: TokenBalance,
}

/// Fold one cell that carries an amount into a batch's holder changes: a
/// cell `block_number` created (`created`) or consumed.
pub(crate) fn fold_holder_cell(
    changes: &mut TokenHolderChanges,
    block_number: i64,
    cell: &ParsedUdtCell,
    created: bool,
) {
    let change = changes
        .entry(block_number)
        .or_default()
        .entry((cell.type_script_hash.clone(), cell.lock_script_hash.clone()))
        .or_default();
    if created {
        change.created.add_cell_amount(cell.amount);
    } else {
        change.consumed.add_cell_amount(cell.amount);
    }
}

/// A batch's [`TokenFirstCell`]s, by type script hash.
///
/// The writer looks a token's first cell up in it; what it walks is the set
/// of every token the batch names (`named`, in key order), of which these
/// keys are a part. An ordered map, so that whatever does walk it meets the
/// tokens in one order on every run.
pub(crate) type TokenFirstCells<'a> = BTreeMap<&'a [u8], TokenFirstCell<'a>>;

/// The first cell of each token among `created`: every cell the batch
/// creates that carries an amount, with its block, in the chain's order.
pub(crate) fn token_first_cells<'a>(
    created: impl IntoIterator<Item = (i64, &'a ParsedUdtCell)>,
) -> TokenFirstCells<'a> {
    let mut first_cells = TokenFirstCells::new();
    for (block_number, cell) in created {
        first_cells
            .entry(cell.type_script_hash.as_slice())
            .or_insert(TokenFirstCell { cell, block_number });
    }
    first_cells
}

/// The row a token has from its first cell that carries an amount
/// ([`TokenFirstCell`]): its type script and standard, the block of that
/// cell, and nothing else yet. Both sync paths build a token's row from this
/// one: the live writer in [`TokenRowThroughBatch::row_through`], the bulk
/// token owner in `TokenAccum::to_info`.
pub(crate) fn token_row_from_first_cell(
    type_code_hash: &[u8],
    hash_type: u8,
    type_args: &[u8],
    standard: &str,
    first_seen_block: i64,
) -> TokenInfo {
    TokenInfo {
        type_code_hash: type_code_hash.to_vec(),
        hash_type,
        type_args: type_args.to_vec(),
        standard: standard.to_string(),
        name: None,
        symbol: None,
        decimals: None,
        max_supply: None,
        first_seen_block,
        icon_url: None,
        description: None,
        transfers_count: 0,
        metadata_source: None,
        chain_metadata: None,
    }
}

/// Where a token's row starts from in this batch.
///
/// A row exists exactly when the chain held a cell of the token that carries
/// an amount before the batch: label import writes no row for a token the
/// chain does not hold (resync fix round M1), so a stored row's first block
/// is its first such cell's.
enum TokenRowBase<'a> {
    /// The row the store held before the batch.
    Stored(Box<TokenInfo>),
    /// No row yet: the token's first cell with an amount is created in the
    /// batch and creates the row, at that cell's block, from the chain alone,
    /// as the bulk snapshot writer creates it (a label is joined when the row
    /// is read: resync fix round 2, B).
    CreatedBy(TokenFirstCell<'a>),
}

impl BatchWriter {
    /// Where `type_hash`'s row starts from in a batch with these first cells:
    /// the stored row; else the row its first cell with an amount creates in
    /// the batch; else none (the chain holds no such cell of it yet).
    fn token_row_base<'a>(
        &self,
        type_hash: &[u8],
        first_cells: &TokenFirstCells<'a>,
    ) -> Result<Option<TokenRowBase<'a>>> {
        Ok(match self.store.get_token(type_hash)? {
            Some(info) => Some(TokenRowBase::Stored(Box::new(info))),
            None => first_cells
                .get(type_hash)
                .map(|first_cell| TokenRowBase::CreatedBy(*first_cell)),
        })
    }
}

/// The `CF_STATS_TOKEN` transfer counter before the batch, plus this batch's
/// transfers per block.
#[derive(Clone, Copy)]
struct TokenTransfersThroughBatch<'a> {
    before: i64,
    by_block: &'a BTreeMap<i64, i64>,
}

impl TokenTransfersThroughBatch<'_> {
    fn through(&self, type_hash: &[u8], block_number: i64) -> Result<i64> {
        let mut total = self.before;
        for (block, count) in self.by_block.range(..=block_number) {
            total = total.checked_add(*count).ok_or_else(|| {
                anyhow::anyhow!(
                    "token total transfer count overflow: type_hash=0x{}, block={}, current={}, added={}",
                    hex::encode(type_hash),
                    block,
                    total,
                    count
                )
            })?;
        }
        Ok(total)
    }
}

/// One token's row through one live batch (J4).
///
/// A shallow rollback can land on any block inside the batch.
/// [`Self::row_through`] is the one rule for "the row as of the end of block
/// N": [`Self::write`] writes `row_through(N)` in the scope of every block N
/// that changes the row — creates it, moves its metadata or its transfer
/// count — so the block journal restores the row as of the end of any block.
struct TokenRowThroughBatch<'a> {
    type_hash: &'a [u8],
    base: TokenRowBase<'a>,
    /// `None` for a row this batch does not count transfers into.
    transfers: Option<TokenTransfersThroughBatch<'a>>,
    /// Every claim of the batch on this token, in chain order; the rule
    /// ([`token_max_supply_claim`]) says which one is the token's.
    max_supply: &'a [MaxSupplyObservation],
    onchain: Option<&'a OnchainTokenInfoTimeline>,
}

impl TokenRowThroughBatch<'_> {
    /// The row as of the end of `block_number`; `None` while it does not exist.
    /// `report` logs conflicts and divergences — only for the final row, so
    /// each is reported once.
    fn row_through(&self, block_number: i64, report: bool) -> Result<Option<TokenInfo>> {
        let mut row = match &self.base {
            TokenRowBase::Stored(row) => TokenInfo::clone(row),
            TokenRowBase::CreatedBy(TokenFirstCell {
                cell,
                block_number: created_at,
            }) => {
                if block_number < *created_at {
                    return Ok(None);
                }
                token_row_from_first_cell(
                    &cell.type_code_hash,
                    cell.type_hash_type as u8,
                    &cell.type_args,
                    cell.standard.as_str(),
                    *created_at,
                )
            }
        };
        // The token's row says whose claims count: its owner (type args) and
        // its first block (the stored row's, or the block of the cell that
        // creates it in this batch).
        if let Some(claim) = token_max_supply_claim(
            self.max_supply,
            &row.type_args,
            row.first_seen_block,
            block_number,
        ) {
            apply_observed_max_supply(self.type_hash, &mut row, claim.max_supply, report);
        }
        // The token's row says which bindings count too: those from its
        // first block on (`OnchainTokenInfoTimeline::winner_through`).
        if let Some(bound) = self
            .onchain
            .and_then(|timeline| timeline.winner_through(row.first_seen_block, block_number))
        {
            if report {
                apply_onchain_token_info(self.type_hash, &mut row, Some(bound));
            } else {
                row.merge_chain_metadata(&bound.chain_metadata());
            }
        }
        if let Some(transfers) = &self.transfers {
            row.transfers_count = transfers.through(self.type_hash, block_number)?;
        }
        Ok(Some(row))
    }

    /// Write the row in the scope of every block of the batch that changes
    /// it (its value at the end of that block).
    fn write(&self, batch: &mut StoreBatch) -> Result<()> {
        let mut change_blocks = BTreeSet::new();
        if let TokenRowBase::CreatedBy(first_cell) = &self.base {
            change_blocks.insert(first_cell.block_number);
            // A token has its transfer counter (`CF_STATS_TOKEN`) from its
            // row's first block, as the bulk sync writes one for every token:
            // the transfers through that block, zero when its first cell
            // moved no amount. A block of the batch that has a transfer of
            // the token writes the counter itself (the caller, per block).
            let transfers_in_first_block = self
                .transfers
                .is_some_and(|transfers| transfers.by_block.contains_key(&first_cell.block_number));
            if !transfers_in_first_block {
                let through_first_block = match &self.transfers {
                    Some(transfers) => {
                        transfers.through(self.type_hash, first_cell.block_number)?
                    }
                    None => 0,
                };
                batch
                    .at(first_cell.block_number)
                    .put_token_transfers_count(self.type_hash, through_first_block);
            }
        }
        change_blocks.extend(self.max_supply.iter().map(|claim| claim.block_number));
        if let Some(timeline) = self.onchain {
            change_blocks.extend(timeline.blocks());
        }
        if let Some(transfers) = &self.transfers {
            change_blocks.extend(transfers.by_block.keys().copied());
        }
        let mut last_written: Option<TokenInfo> = None;
        for block_number in change_blocks {
            let before = self.row_through(block_number - 1, false)?;
            let after = self.row_through(block_number, false)?;
            if before == after {
                continue;
            }
            let after = after.ok_or_else(|| {
                anyhow::anyhow!(
                    "token row disappears inside the batch that writes it: type_hash=0x{}, block={}",
                    hex::encode(self.type_hash),
                    block_number
                )
            })?;
            batch.at(block_number).put_token(self.type_hash, &after);
            last_written = Some(after);
        }
        // The row after the whole batch, computed once with reporting on so
        // each conflict or divergence is logged once; the last block's write
        // must be exactly that row.
        let final_row = self.row_through(i64::MAX, true)?;
        if let Some(last_written) = last_written {
            if final_row.as_ref() != Some(&last_written) {
                anyhow::bail!(
                    "token row after the batch differs from its last block's row: type_hash=0x{}",
                    hex::encode(self.type_hash)
                );
            }
        }
        Ok(())
    }
}

/// The batch's claims on `type_hash`, in chain order; none when it has none.
fn claims_of<'a>(
    claims: &'a HashMap<Vec<u8>, MaxSupplyClaims>,
    type_hash: &[u8],
) -> &'a [MaxSupplyObservation] {
    claims.get(type_hash).map_or(&[], Vec::as_slice)
}

/// How a token's on-chain Unique Cell metadata merges into the row about to
/// be stored. Both sync modes call this: live sync from the batch writer,
/// bulk sync from `TokenOwner::emit_snapshot_rows`, each with the binding
/// that counts for the token (`OnchainTokenInfoTimeline::winner_through`;
/// the bulk owner's one binding, from the token's first block). The rule
/// itself — one binding, whole: an extension binding takes the place of
/// what the row held, a co-occurrence is taken only by a row without a
/// binding — is `TokenInfo::merge_chain_metadata` (`ckbadger-store`
/// `token_metadata.rs`), the one definition (IV-26).
///
/// `info` must already carry whatever the store holds for this token: whether
/// a co-occurrence is taken is decided against it, and the report compares
/// with it.
///
/// What is reported (a warning, for the batch's final row): the binding
/// states a name, a symbol or decimals other than `info` holds
/// (`stored -> binding`). A stored row holds the values of one binding of
/// the token and no label, so this is a later binding against the one the
/// row holds. It fires on the live path, when the token's row is stored
/// already and the batch's binding that counts states other values: an
/// extension binding (the row then takes it, whole) or a co-occurrence (the
/// row keeps what it holds; the co-occurrence's values are kept nowhere).
/// It does not fire for a row the batch itself creates (a fresh row states
/// nothing), nor in the bulk sync, which merges a token's one binding into a
/// fresh row: so whether two bindings of a token are reported apart depends
/// on where the live batches are cut, as no stored row does. Nothing of a
/// disagreement is stored. A curated label against the chain is another
/// comparison, made where the label is: label import's log line
/// (`label_import::label_override_conflicts`) and the API's `conflict` on
/// the row it joins the label to.
pub(crate) fn apply_onchain_token_info(
    type_hash: &[u8],
    info: &mut TokenInfo,
    bound: Option<&crate::sync::token_helpers::OnchainTokenInfo>,
) {
    let Some(bound) = bound else {
        return;
    };
    if let Some(divergence) = info.merge_chain_metadata(&bound.chain_metadata()) {
        warn!(
            token_type_hash = %hex::encode(type_hash),
            binding = ?bound.binding,
            %divergence,
            row = match bound.binding {
                crate::sync::token_helpers::OnchainInfoBinding::XudtExtension => {
                    "takes the binding, whole"
                }
                crate::sync::token_helpers::OnchainInfoBinding::IssuanceCooccurrence => {
                    "keeps what it holds"
                }
            },
            "a binding of the token states other values than its stored row, which holds an \
             earlier binding's (shown as `stored -> binding`): an extension binding takes the \
             row's place, a co-occurrence leaves the row as it is"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::token_helpers::MaxSupplyClaimant;
    use std::sync::Arc;

    use ckbadger_store::batch::StoreBatch;
    use ckbadger_store::types::{LiveCellInfo, TokenInfo};
    use ckbadger_store::CkbadgerStore;

    /// These tests state a batch by its transfers. A token's row is made by
    /// its first cell that carries an amount, so each transfer stands for
    /// such a cell of its token, created in the transfer's block (the
    /// receiver's, with the amount moved): what a transfer's token has on a
    /// chain, in that block or before it.
    fn cells_of_transfers(
        transfers: &[(&ParsedUdtTransfer, &[u8], i64)],
    ) -> Vec<(i64, ParsedUdtCell)> {
        transfers
            .iter()
            .map(|(transfer, _, block_number)| {
                (
                    *block_number,
                    ParsedUdtCell {
                        type_script_hash: transfer.type_script_hash.clone(),
                        type_code_hash: transfer.type_code_hash.clone(),
                        type_hash_type: transfer.type_hash_type,
                        type_args: transfer.type_args.clone(),
                        lock_script_hash: transfer.to_lock_hash.clone(),
                        amount: transfer
                            .amount
                            .to_u128()
                            .expect("a transfer of these tests fits one cell"),
                        standard: transfer.standard.clone(),
                    },
                )
            })
            .collect()
    }

    /// These tests state a batch by its transfers, so a holder's change is
    /// what the transfers say: a receiver's amount created, a sender's
    /// consumed (on a chain the writer is handed the cells' own sums, of
    /// which the transfers are the netted view).
    fn holder_changes_of_transfers(
        transfers: &[(&ParsedUdtTransfer, &[u8], i64)],
    ) -> TokenHolderChanges {
        let mut changes = TokenHolderChanges::new();
        for (transfer, _, block_number) in transfers {
            let block = changes.entry(*block_number).or_default();
            if let Some(from) = transfer
                .from_lock_hash
                .as_ref()
                .filter(|from| !from.is_empty())
            {
                let side = &mut block
                    .entry((transfer.type_script_hash.clone(), from.clone()))
                    .or_default()
                    .consumed;
                *side = side.checked_add(&transfer.amount).unwrap();
            }
            if !transfer.to_lock_hash.is_empty() {
                let side = &mut block
                    .entry((
                        transfer.type_script_hash.clone(),
                        transfer.to_lock_hash.clone(),
                    ))
                    .or_default()
                    .created;
                *side = side.checked_add(&transfer.amount).unwrap();
            }
        }
        changes
    }

    /// A cell of token `token` under lock `lock` that carries `amount`, as
    /// the UDT stage holds it.
    fn amount_cell(token: u8, lock: u8, amount: u128) -> ParsedUdtCell {
        ParsedUdtCell {
            type_script_hash: vec![token; 32],
            type_code_hash: vec![0xCD; 32],
            type_hash_type: 1,
            type_args: vec![token; 20],
            lock_script_hash: vec![lock; 32],
            amount,
            standard: crate::parser::UdtStandard::Sudt,
        }
    }

    /// What a batch's holder changes come to for the writer: per block and
    /// (token, lock), the net of the two sums as (magnitude in decimal,
    /// negative), a net of zero left out. The holder step reads a change in
    /// no other way: it passes a holder whose sums are equal by, and applies
    /// the difference of the two.
    fn nets_of(changes: &TokenHolderChanges) -> BTreeMap<(i64, u8, u8), (String, bool)> {
        let mut nets = BTreeMap::new();
        for (block, holders) in changes {
            for ((token, lock), change) in holders {
                let (magnitude, negative) = match change.created.cmp(&change.consumed) {
                    std::cmp::Ordering::Equal => continue,
                    std::cmp::Ordering::Greater => {
                        (change.created.checked_sub(&change.consumed).unwrap(), false)
                    }
                    std::cmp::Ordering::Less => {
                        (change.consumed.checked_sub(&change.created).unwrap(), true)
                    }
                };
                nets.insert(
                    (*block, token[0], lock[0]),
                    (magnitude.to_string(), negative),
                );
            }
        }
        nets
    }

    /// Round 6 (C3): the production fold, directly (`fold_holder_cell` into
    /// `TokenHolderChanges`, what the live UDT stage hands the writer's
    /// holder step). Shape by shape:
    ///
    /// 1. a token cell with fewer than 16 data bytes is no amount cell (the
    ///    token rule makes none of it), so nothing is folded; the same
    ///    output with 16 bytes is folded;
    /// 2. a cell holding zero is folded as zero: its holder's two sums stay
    ///    equal;
    /// 3. a holder that spends a cell and gets a cell of the same amount in
    ///    one block: two equal sums, one entry;
    /// 4. a cell made and spent in one block: the same;
    /// 5. a cell made in one block of a batch and spent in the next: each
    ///    block its own entry;
    /// 6. two tokens and two locks crossed: four entries, nothing mixed;
    /// 7. two cells of `u128::MAX` to one holder: the sum, above u128.
    #[test]
    fn the_holder_fold_keeps_each_blocks_created_and_consumed_sums_per_token_and_lock() {
        let network = crate::parser::registry::Network::Mainnet;
        use crate::rpc::{CellOutput, Script};
        let change = |created: u128, consumed: u128| HolderChange {
            created: created.into(),
            consumed: consumed.into(),
        };
        let key = |token: u8, lock: u8| (vec![token; 32], vec![lock; 32]);

        // 1
        let output = CellOutput {
            capacity: "0x34e62ce00".to_string(),
            lock: Script {
                code_hash: format!("0x{}", "9b".repeat(32)),
                hash_type: "type".to_string(),
                args: format!("0x{}", "41".repeat(20)),
            },
            type_: Some(Script {
                code_hash: crate::parser::udt::SUDT_CODE_HASH.to_string(),
                hash_type: "type".to_string(),
                args: format!("0x{}", "11".repeat(32)),
            }),
        };
        let mut changes = TokenHolderChanges::new();
        for short in [
            "0x",
            "0x0102030405060708",
            "0x010203040506070809101112131415",
        ] {
            if let Some(cell) = crate::parser::UdtParser::parse_udt_cell(network, &output, short) {
                fold_holder_cell(&mut changes, 101, &cell, true);
            }
        }
        assert!(
            changes.is_empty(),
            "no amount cell, nothing folded: {changes:?}"
        );
        let sixteen = format!("0x{}", hex::encode(9u128.to_le_bytes()));
        let cell = crate::parser::UdtParser::parse_udt_cell(network, &output, &sixteen)
            .expect("16 data bytes are an amount");
        fold_holder_cell(&mut changes, 101, &cell, true);
        assert_eq!(
            changes[&101][&(cell.type_script_hash.clone(), cell.lock_script_hash.clone())],
            change(9, 0)
        );

        // 2
        let mut changes = TokenHolderChanges::new();
        fold_holder_cell(&mut changes, 101, &amount_cell(0xB7, 0x41, 0), true);
        assert_eq!(
            changes,
            BTreeMap::from([(101, BTreeMap::from([(key(0xB7, 0x41), change(0, 0))]))])
        );
        assert!(nets_of(&changes).is_empty());

        // 3
        let mut changes = TokenHolderChanges::new();
        fold_holder_cell(&mut changes, 101, &amount_cell(0xB7, 0x41, 5), false);
        fold_holder_cell(&mut changes, 101, &amount_cell(0xB7, 0x41, 5), true);
        assert_eq!(
            changes,
            BTreeMap::from([(101, BTreeMap::from([(key(0xB7, 0x41), change(5, 5))]))])
        );
        assert!(nets_of(&changes).is_empty());

        // 4
        let mut changes = TokenHolderChanges::new();
        let cell = amount_cell(0xB7, 0x41, 12);
        fold_holder_cell(&mut changes, 101, &cell, true);
        fold_holder_cell(&mut changes, 101, &cell, false);
        assert_eq!(
            changes,
            BTreeMap::from([(101, BTreeMap::from([(key(0xB7, 0x41), change(12, 12))]))])
        );

        // 5
        let mut changes = TokenHolderChanges::new();
        fold_holder_cell(&mut changes, 101, &cell, true);
        fold_holder_cell(&mut changes, 102, &cell, false);
        assert_eq!(
            changes,
            BTreeMap::from([
                (101, BTreeMap::from([(key(0xB7, 0x41), change(12, 0))])),
                (102, BTreeMap::from([(key(0xB7, 0x41), change(0, 12))])),
            ])
        );
        assert_eq!(
            nets_of(&changes),
            BTreeMap::from([
                ((101, 0xB7, 0x41), ("12".to_string(), false)),
                ((102, 0xB7, 0x41), ("12".to_string(), true)),
            ])
        );

        // 6
        let mut changes = TokenHolderChanges::new();
        for (token, lock, amount, created) in [
            (0xB7u8, 0x41u8, 1u128, true),
            (0xB8, 0x42, 4, true),
            (0xB7, 0x42, 2, true),
            (0xB8, 0x41, 3, false),
            (0xB7, 0x42, 20, false),
            (0xB8, 0x42, 4, true),
        ] {
            fold_holder_cell(
                &mut changes,
                101,
                &amount_cell(token, lock, amount),
                created,
            );
        }
        assert_eq!(
            changes,
            BTreeMap::from([(
                101,
                BTreeMap::from([
                    (key(0xB7, 0x41), change(1, 0)),
                    (key(0xB7, 0x42), change(2, 20)),
                    (key(0xB8, 0x41), change(0, 3)),
                    (key(0xB8, 0x42), change(8, 0)),
                ])
            )])
        );

        // 7
        let mut changes = TokenHolderChanges::new();
        fold_holder_cell(&mut changes, 101, &amount_cell(0xB7, 0x41, u128::MAX), true);
        fold_holder_cell(&mut changes, 101, &amount_cell(0xB7, 0x41, u128::MAX), true);
        assert_eq!(
            nets_of(&changes),
            BTreeMap::from([(
                (101, 0xB7, 0x41),
                ("680564733841876926926749214863536422910".to_string(), false)
            )])
        );
    }

    /// Round 6 (C3): the writer tests' projection is held to the production
    /// fold. The unit tests of this module state a batch by its transfers
    /// and feed the holder step `holder_changes_of_transfers`; production
    /// feeds it the fold of the batch's cells. For the same transactions the
    /// two come to the same thing for the holder step ([`nets_of`]): the
    /// transfers here are the ones the transfer builder makes of the very
    /// cells that are folded. Eight transactions in three blocks: a mint to
    /// two locks, a transfer with change, a cell made and spent in one
    /// block, a burn, a mint of two cells of `u128::MAX` to one lock, a cell
    /// holding zero, a transfer of 2 × `u128::MAX` to two locks, and two
    /// tokens crossed in one transaction (which leaves one holder with equal
    /// sums in the block: no net on either side). The nets are stated, so
    /// the comparison is not of two empty maps.
    #[test]
    fn the_writer_tests_projection_comes_to_the_production_folds_holder_changes() {
        const MAX: u128 = u128::MAX;
        let (t1, t2) = (0xB7u8, 0xB8u8);
        let (l1, l2, l3) = (0x41u8, 0x42u8, 0x43u8);
        // (block, consumed cells, created cells)
        let transactions: Vec<(i64, Vec<ParsedUdtCell>, Vec<ParsedUdtCell>)> = vec![
            (
                101,
                vec![],
                vec![amount_cell(t1, l1, 100), amount_cell(t1, l2, 50)],
            ),
            (
                101,
                vec![amount_cell(t1, l1, 100)],
                vec![amount_cell(t1, l2, 30), amount_cell(t1, l1, 70)],
            ),
            (
                101,
                vec![amount_cell(t1, l2, 30)],
                vec![amount_cell(t1, l3, 30)],
            ),
            (102, vec![amount_cell(t1, l2, 50)], vec![]),
            (
                102,
                vec![],
                vec![amount_cell(t2, l1, MAX), amount_cell(t2, l1, MAX)],
            ),
            (102, vec![], vec![amount_cell(t2, l3, 0)]),
            (
                103,
                vec![amount_cell(t2, l1, MAX), amount_cell(t2, l1, MAX)],
                vec![amount_cell(t2, l2, MAX), amount_cell(t2, l3, MAX)],
            ),
            (
                103,
                vec![amount_cell(t1, l1, 70), amount_cell(t2, l2, MAX)],
                vec![amount_cell(t1, l2, 70), amount_cell(t2, l1, MAX)],
            ),
        ];

        // production: every consumed and every created amount cell, folded
        let mut production = TokenHolderChanges::new();
        // the tests' way: the transfers the builder makes of the same cells
        let mut built: Vec<(ParsedUdtTransfer, [u8; 32], i64)> = Vec::new();
        for (place, (block, consumed, created)) in transactions.iter().enumerate() {
            for cell in consumed {
                fold_holder_cell(&mut production, *block, cell, false);
            }
            for cell in created {
                fold_holder_cell(&mut production, *block, cell, true);
            }
            for transfer in crate::parser::UdtParser::build_transfers_from_cells(consumed, created)
            {
                built.push((transfer, [place as u8 + 1; 32], *block));
            }
        }
        let transfers: Vec<(&ParsedUdtTransfer, &[u8], i64)> = built
            .iter()
            .map(|(transfer, tx_hash, block)| (transfer, tx_hash.as_slice(), *block))
            .collect();
        let projection = holder_changes_of_transfers(&transfers);

        let twice_max = "680564733841876926926749214863536422910".to_string();
        let max = MAX.to_string();
        let stated = BTreeMap::from([
            ((101, t1, l1), ("70".to_string(), false)),
            ((101, t1, l2), ("50".to_string(), false)),
            ((101, t1, l3), ("30".to_string(), false)),
            ((102, t1, l2), ("50".to_string(), true)),
            ((102, t2, l1), (twice_max, false)),
            ((103, t1, l1), ("70".to_string(), true)),
            ((103, t1, l2), ("70".to_string(), false)),
            ((103, t2, l1), (max.clone(), true)),
            ((103, t2, l3), (max, false)),
        ]);
        assert_eq!(nets_of(&production), stated, "the production fold");
        assert_eq!(nets_of(&projection), stated, "the writer tests' projection");
        // the holder with equal sums in block 103 (token 2, lock 2: MAX in,
        // MAX out) is an entry of both, with no net
        for (name, changes) in [("production", &production), ("projection", &projection)] {
            let entry = &changes[&103][&(vec![t2; 32], vec![l2; 32])];
            assert_eq!(entry.created, entry.consumed, "{name}: {entry:?}");
            assert!(!entry.created.is_zero(), "{name}: {entry:?}");
        }
    }

    /// Round 6 (C3): a holder whose created and consumed sums of a block are
    /// equal is neither read nor written. Before block 101 A holds 7 and B
    /// holds 5 of a token. In block 101 one transaction moves B's 5 to A and
    /// a second moves 5 from A on to C: A's cells of the block sum to 5
    /// created and 5 consumed. The holder changes are the production fold of
    /// those cells and the transfers are the builder's. The writer reads the
    /// holder rows of B and C and no other; the block's journal holds B's
    /// row (it goes) and C's (it comes) and nothing of A's, in the holder
    /// rows and in both balance-ordered indexes; A's row is as it was.
    #[test]
    fn a_holder_whose_two_sums_of_a_block_are_equal_is_neither_read_nor_written() {
        use crate::db::writer::journal_test_support::journal_entries;
        use ckbadger_store::block_overlay::{journal_seq, SharedBlockOverlay};

        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let token = 0xB7u8;
        let type_hash = vec![token; 32];
        let (a, b, c) = (0x41u8, 0x42u8, 0x43u8);
        store
            .put_token_direct(
                &type_hash,
                &TokenInfo {
                    type_code_hash: vec![0xCD; 32],
                    hash_type: 1,
                    type_args: vec![token; 20],
                    standard: "sudt".to_string(),
                    name: None,
                    symbol: None,
                    decimals: Some(8),
                    max_supply: None,
                    first_seen_block: 100,
                    icon_url: None,
                    description: None,
                    transfers_count: 0,
                    metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
                    chain_metadata: None,
                },
            )
            .unwrap();
        let mut seed = StoreBatch::new(&store);
        for (lock, balance) in [(a, 7u128), (b, 5u128)] {
            seed.put_token_holder(&type_hash, &[lock; 32], balance);
            seed.put_token_holder_by_balance(&type_hash, &[lock; 32], balance);
            seed.put_addr_token_by_balance(&[lock; 32], &type_hash, balance);
        }
        seed.commit().unwrap();

        let transactions = [
            (
                vec![amount_cell(token, b, 5)],
                vec![amount_cell(token, a, 5)],
            ),
            (
                vec![amount_cell(token, a, 5)],
                vec![amount_cell(token, c, 5)],
            ),
        ];
        let mut holder_changes = TokenHolderChanges::new();
        let mut built: Vec<(ParsedUdtTransfer, [u8; 32])> = Vec::new();
        let mut cells: Vec<(i64, ParsedUdtCell)> = Vec::new();
        for (place, (consumed, created)) in transactions.iter().enumerate() {
            for cell in consumed {
                fold_holder_cell(&mut holder_changes, 101, cell, false);
            }
            for cell in created {
                fold_holder_cell(&mut holder_changes, 101, cell, true);
                cells.push((101, cell.clone()));
            }
            for transfer in crate::parser::UdtParser::build_transfers_from_cells(consumed, created)
            {
                built.push((transfer, [place as u8 + 1; 32]));
            }
        }
        assert_eq!(
            holder_changes[&101][&(type_hash.clone(), vec![a; 32])],
            HolderChange {
                created: 5.into(),
                consumed: 5.into()
            },
            "A's two sums of the block are equal"
        );
        let transfers: Vec<(&ParsedUdtTransfer, &[u8], i64)> = built
            .iter()
            .map(|(transfer, tx_hash)| (transfer, tx_hash.as_slice(), 101i64))
            .collect();
        assert_eq!(transfers.len(), 2, "one transfer a transaction");
        let block_times: HashMap<i64, i64> = HashMap::from([(101, 1_700_000_000_000)]);

        let overlay = SharedBlockOverlay::new(&store).unwrap();
        let mut state = writer.new_udt_batch_state(SharedEntityStatsOverlay::sharing(&overlay));
        let mut batch = StoreBatch::journaled(&store, &overlay, 0);
        store.reset_read_call_counters();
        writer
            .process_udt_transfers_batch_with_state(
                &transfers,
                &first_cells_of(&cells),
                &holder_changes,
                &HashMap::new(),
                &HashMap::new(),
                &block_times,
                &block_times,
                &mut batch,
                &mut state,
            )
            .unwrap();
        assert_eq!(
            store.point_reads(ckbadger_store::CF_TOKEN_HOLDERS),
            2,
            "the holder rows of B and C are read, A's is not"
        );
        let mut counters = HashMap::new();
        batch
            .stage_journal(&mut |block| journal_seq(&mut counters, block))
            .unwrap();
        batch.commit().unwrap();

        let holder_key = |lock: u8| keys::encode_token_holder_key(&type_hash, &[lock; 32]).to_vec();
        let balance = |amount: u128| TokenBalance::from(amount).to_be_bytes().to_vec();
        assert_eq!(
            journal_entries(&store, ckbadger_store::CF_TOKEN_HOLDERS),
            vec![
                (101, holder_key(b), Some(balance(5))),
                (101, holder_key(c), None),
            ],
            "B's row goes and C's comes; nothing of A's is written"
        );
        for family in [
            ckbadger_store::CF_TOKEN_HOLDERS_BY_BALANCE,
            ckbadger_store::CF_ADDR_TOKENS_BY_BALANCE,
        ] {
            let of_a: Vec<_> = journal_entries(&store, family)
                .into_iter()
                .filter(|(_, key, _)| key.windows(32).any(|part| part == [a; 32]))
                .collect();
            assert!(
                of_a.is_empty(),
                "{family}: a row of A's is journaled: {of_a:?}"
            );
            assert_eq!(
                journal_entries(&store, family).len(),
                2,
                "{family}: B's and C's"
            );
        }
        let held = |lock: u8| {
            store
                .get_token_holder_balance(&type_hash, &[lock; 32])
                .unwrap()
                .map(|balance| balance.to_string())
        };
        assert_eq!(
            (held(a), held(b), held(c)),
            (Some("7".to_string()), None, Some("5".to_string()))
        );
    }

    fn first_cells_of(cells: &[(i64, ParsedUdtCell)]) -> TokenFirstCells<'_> {
        token_first_cells(
            cells
                .iter()
                .map(|(block_number, cell)| (*block_number, cell)),
        )
    }

    /// One batch's UDT writer state, built the way `write_parsed_batch` builds
    /// it (one entity stats overlay), around one transfer pass.
    fn process_transfers_in_one_batch(
        writer: &BatchWriter,
        transfers: &[(&ParsedUdtTransfer, &[u8], i64)],
        max_supply_observations: &HashMap<Vec<u8>, MaxSupplyClaims>,
        onchain_token_info: &HashMap<Vec<u8>, OnchainTokenInfoTimeline>,
        block_timestamps: &HashMap<i64, i64>,
        batch: &mut StoreBatch,
    ) -> Result<()> {
        let entity_stats = SharedEntityStatsOverlay::standalone(writer.store()).unwrap();
        let mut state = writer.new_udt_batch_state(entity_stats.clone());
        let cells = cells_of_transfers(transfers);
        writer.process_udt_transfers_batch_with_state(
            transfers,
            &first_cells_of(&cells),
            &holder_changes_of_transfers(transfers),
            max_supply_observations,
            onchain_token_info,
            block_timestamps,
            block_timestamps,
            batch,
            &mut state,
        )?;
        entity_stats.stage_final(batch)
    }

    #[test]
    /// W3: a token day counts its transactions, so a day whose capacity nets
    /// to zero keeps its row (with the count) instead of being deleted.
    fn test_update_token_daily_deltas_batch_accumulates_and_keeps_a_net_zero_day() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let type_hash = vec![0xAA; 32];

        let mut first = HashMap::new();
        first.insert((type_hash.clone(), 20240115u32), (100i128, 60i128));
        let mut batch = StoreBatch::new(&store);
        writer
            .update_token_daily_deltas_batch_flat_for_test(&first, &mut batch)
            .unwrap();
        batch.commit().unwrap();

        let mut second = HashMap::new();
        second.insert((type_hash.clone(), 20240115u32), (-20i128, -10i128));
        let mut batch = StoreBatch::new(&store);
        writer
            .update_token_daily_deltas_batch_flat_for_test(&second, &mut batch)
            .unwrap();
        batch.commit().unwrap();

        let delta = store
            .get_token_daily_delta(&type_hash, 20240115)
            .unwrap()
            .unwrap();
        assert_eq!(delta.owned_capacity_delta, 80);
        assert_eq!(delta.owned_knowledge_delta, 50);
        assert_eq!(delta.tx_count, 2);

        let mut third = HashMap::new();
        third.insert((type_hash.clone(), 20240115u32), (-80i128, -50i128));
        let mut batch = StoreBatch::new(&store);
        writer
            .update_token_daily_deltas_batch_flat_for_test(&third, &mut batch)
            .unwrap();
        batch.commit().unwrap();

        let delta = store
            .get_token_daily_delta(&type_hash, 20240115)
            .unwrap()
            .expect("a day with three transactions keeps its row");
        assert_eq!(
            delta,
            ckbadger_store::TokenDailyDelta {
                owned_capacity_delta: 0,
                owned_knowledge_delta: 0,
                tx_count: 3,
                ..Default::default()
            }
        );
    }

    #[test]
    fn test_update_token_daily_deltas_batch_fails_on_corrupted_existing_value() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let type_hash = vec![0xAC; 32];
        let date = 20240115u32;

        let key = ckbadger_store::keys::encode_token_daily_key(&type_hash, date);
        store
            .put_stats_key(&key, b"not-a-valid-bincode-token-delta")
            .unwrap();

        let mut changes = HashMap::new();
        changes.insert((type_hash, date), (1i128, 1i128));
        let mut batch = StoreBatch::new(&store);
        let err = writer
            .update_token_daily_deltas_batch_flat_for_test(&changes, &mut batch)
            .unwrap_err();
        // Same guard, raised by the token daily codec's width check, which
        // still names the family and the entity.
        assert!(
            err.to_string()
                .contains("entity daily delta has 31 bytes, expected 136")
                && err.to_string().contains("token_daily type_hash="),
            "got: {err}"
        );
    }

    /// A live cell whose payload carries type args but no type code hash (the
    /// shape a pre-v2 payload could decode to through `#[serde(default)]`) can
    /// no longer be resolved through the token's metadata: the v2 payload holds
    /// its whole type script or none, and the store refuses to write (or read)
    /// one that does not, naming the outpoint, so UDT matching never sees it.
    #[test]
    fn test_get_udt_cells_info_batch_never_sees_a_payload_without_type_code_hash() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());

        let tx_hash = vec![0xEF; 32];
        let output_index = 0i16;
        let cell = LiveCellInfo {
            capacity: 100_000_000,
            lock_code_hash: [0x33; 32],
            lock_hash_type: 1,
            lock_args: vec![0x44; 20],
            type_code_hash: None,
            type_hash_type: None,
            type_args: Some(vec![0x11; 20]),
            data_size: 16,
            udt_amount: Some(1234),
            data_hash: None,
        };
        let mut batch = StoreBatch::new(&store);
        let error = batch
            .put_cell_payload_by_outpoint(&tx_hash, output_index, &cell)
            .expect_err("a partial type script payload must not be stored")
            .to_string();
        assert!(error.contains("type script is partial"), "{error}");
        assert!(error.contains(&hex::encode(&tx_hash)), "{error}");
        assert!(batch.is_empty(), "nothing staged");
    }

    #[test]
    fn test_get_udt_cells_info_batch_does_not_use_consumed_cell_fallback() {
        let network = crate::parser::registry::Network::Mainnet;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        // The token's cell is under a real UDT pair (sUDT by `type`), with
        // its amount and its token's row: what the reader returns when it is
        // handed the cell. Re-pinned by lane "token row and delta order",
        // round 2: under the made-up code hash it had, the reader passed the
        // cell by as no token's (it asks the pair first now), so the test
        // could no longer fail if a consumed-cell fallback returned the cell.
        let type_code_hash: [u8; 32] =
            crate::rpc::parse_hex_to_bytes(crate::parser::udt::SUDT_CODE_HASH)
                .try_into()
                .unwrap();
        let tx_hash = vec![0xDC; 32];
        let output_index = 0i16;

        let token = TokenInfo {
            type_code_hash: type_code_hash.to_vec(),
            hash_type: 1,
            type_args: vec![0x11; 20],
            standard: "sudt".to_string(),
            name: None,
            symbol: None,
            decimals: None,
            max_supply: None,
            first_seen_block: 0,
            icon_url: None,
            description: None,
            transfers_count: 0,
            metadata_source: None,
            chain_metadata: None,
        };

        // The outpoint exists only in consumed_cells (already spent), not live_cells.
        // UDT input lookup must ignore it to avoid replaying historical spend deltas.
        let consumed_cell = LiveCellInfo {
            capacity: 100_000_000,
            lock_code_hash: [0x33; 32],
            lock_hash_type: 1,
            lock_args: vec![0x44; 20],
            type_code_hash: Some(type_code_hash),
            type_hash_type: Some(1),
            type_args: Some(vec![0x11; 20]),
            data_size: 16,
            udt_amount: Some(1234),
            data_hash: None,
        };
        // The token is registered under the cell's own type script hash.
        let type_hash = consumed_cell.type_script_hash().unwrap().to_vec();
        store.put_token_direct(&type_hash, &token).unwrap();
        let mut batch = StoreBatch::new(&store);
        batch.put_consumed_cell(&tx_hash, output_index, &consumed_cell, 1, 2, 1);
        batch.commit().unwrap();

        let outpoints = vec![(tx_hash.as_slice(), output_index)];
        // What the parser ships for this input.
        let shipped = crate::sync::types::InputScriptHashes::from([(
            (tx_hash.clone(), output_index),
            (
                consumed_cell.lock_script_hash(),
                consumed_cell.type_script_hash(),
            ),
        )]);
        let result = writer
            .get_udt_cells_info_batch(network, &outpoints, &shipped)
            .unwrap();
        assert!(
            result.is_empty(),
            "spent outpoints from consumed_cells must not be reused as UDT inputs"
        );
    }

    /// A.3: what a consumed cell is to the live token writer is its pair's
    /// to say (the amount rule's own test, `UdtParser::is_udt_code_hash_bytes`),
    /// and a cell under a UDT pair that carries an amount has its token's row
    /// (`TokenFirstCell`). Case by case, for a pair of each standard, a cell
    /// with 16 bytes of data and no row of its token in the store:
    /// an amount, zero included, is a lost row, refused with the cell's out
    /// point; no amount recorded is a lost amount, refused as before the row
    /// is asked for. A cell too short for an amount holds none and is passed
    /// by, row or no row. With the row of another standard than the pair's
    /// the row is not the token's: refused.
    #[test]
    fn test_get_udt_cells_info_batch_refuses_a_cell_with_an_amount_whose_token_row_is_lost() {
        let network = crate::parser::registry::Network::Mainnet;
        use crate::parser::udt::{LostUdtAmountAt, SUDT_CODE_HASH, XUDT_CODE_HASH_TYPE_MAINNET};
        let (compatible, compatible_hash_type) =
            crate::parser::registry::a_compatible_pair_for_test();
        let pairs: [([u8; 32], i16, &str); 3] = [
            (
                crate::rpc::parse_hex_to_bytes(SUDT_CODE_HASH)
                    .try_into()
                    .unwrap(),
                1,
                "sudt",
            ),
            (
                crate::rpc::parse_hex_to_bytes(XUDT_CODE_HASH_TYPE_MAINNET)
                    .try_into()
                    .unwrap(),
                1,
                "xudt",
            ),
            (
                compatible,
                i16::from(compatible_hash_type),
                "xudt_compatible",
            ),
        ];
        for (code_hash, hash_type, standard) in pairs {
            let cell_of = |data_size: i32, udt_amount: Option<u128>| LiveCellInfo {
                capacity: 200_00000000,
                lock_code_hash: [0x33; 32],
                lock_hash_type: 1,
                lock_args: vec![0x44; 20],
                type_code_hash: Some(code_hash),
                type_hash_type: Some(hash_type),
                type_args: Some(vec![0x99; 32]),
                data_size,
                udt_amount,
                data_hash: None,
            };
            let tx_hash = [0xE7u8; 32];
            // What the writer answers for the one consumed cell, with the
            // token row `row_standard` in the store or none.
            let read = |cell: &LiveCellInfo, row_standard: Option<&str>| {
                let dir = tempfile::tempdir().unwrap();
                let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
                let writer = BatchWriter::new(store.clone(), store.clone());
                let mut batch = StoreBatch::new(&store);
                batch.put_cell(&tx_hash, 5, cell, 77);
                if let Some(row_standard) = row_standard {
                    batch.put_token(
                        &cell.type_script_hash().unwrap(),
                        &token_row_from_first_cell(
                            &code_hash,
                            hash_type as u8,
                            &[0x99; 32],
                            row_standard,
                            77,
                        ),
                    );
                }
                batch.commit().unwrap();
                let shipped = crate::sync::types::InputScriptHashes::from([(
                    (tx_hash.to_vec(), 5),
                    (cell.lock_script_hash(), cell.type_script_hash()),
                )]);
                writer.get_udt_cells_info_batch(network, &[(tx_hash.as_slice(), 5)], &shipped)
            };

            // The token's own row: the cell is its, with its amount.
            for amount in [0u128, 500] {
                let read_cell = read(&cell_of(16, Some(amount)), Some(standard)).unwrap();
                assert_eq!(
                    read_cell
                        .values()
                        .map(|cell| (cell.5, cell.6.as_str()))
                        .collect::<Vec<_>>(),
                    vec![(amount, standard)],
                    "{standard}, amount {amount}, its row in the store"
                );
            }

            // An amount, zero included, and no row: the row is lost.
            for amount in [0u128, 500] {
                let error = match read(&cell_of(16, Some(amount)), None) {
                    Ok(read_cell) => panic!(
                        "{standard}: a consumed cell with the amount {amount} and no token row \
                         was passed by: {read_cell:?}"
                    ),
                    Err(error) => error,
                };
                let lost = error
                    .downcast_ref::<LostTokenRowAt>()
                    .unwrap_or_else(|| panic!("{standard}: the lost row's typed error: {error:#}"));
                assert_eq!(lost.out_point(), Some((&tx_hash[..], 5)));
                let words = format!("{error:#}");
                for part in [
                    "live token writer: consumed cell of a token",
                    "the cell carries an amount and its token has no row",
                    &format!("prev_outpoint=0x{}:5", hex::encode(tx_hash)),
                    "created_at_block=77",
                    "data_size=16",
                    &format!("amount={amount}"),
                ] {
                    assert!(
                        words.contains(part),
                        "{standard}: the error names {part}: {words}"
                    );
                }
            }

            // The row of another standard is not this token's row.
            let other = if standard == "sudt" { "xudt" } else { "sudt" };
            for row_standard in [other, "token"] {
                let error = match read(&cell_of(16, Some(500)), Some(row_standard)) {
                    Ok(read_cell) => panic!(
                        "{standard}: a cell whose token row says `{row_standard}` was read on: \
                         {read_cell:?}"
                    ),
                    Err(error) => error,
                };
                assert!(
                    error.downcast_ref::<LostTokenRowAt>().is_some(),
                    "{standard}: {error:#}"
                );
                let words = format!("{error:#}");
                assert!(
                    words.contains(&format!(
                        "its token's row is of standard `{row_standard}` and the cell's pair is \
                         `{standard}`"
                    )),
                    "{standard}: {words}"
                );
            }

            // No amount recorded for data that holds one: the lost amount,
            // refused before the row is asked for.
            let error = read(&cell_of(16, None), None).expect_err("a lost amount");
            assert!(
                error.downcast_ref::<LostUdtAmountAt>().is_some(),
                "{standard}: {error:#}"
            );

            // Too short for an amount: the cell holds none and is passed by,
            // with the token's row or without it.
            for row in [None, Some(standard)] {
                for data_size in [0, 8, 15] {
                    let read_cell = read(&cell_of(data_size, None), row).unwrap();
                    assert!(
                        read_cell.is_empty(),
                        "{standard}, {data_size} bytes, row {row:?}: {read_cell:?}"
                    );
                }
            }
        }
    }

    /// Round 2 (6): the reader hands on the cell's OWN type script (its
    /// payload's code hash, hash type and args), one source for all of it.
    /// It took the hash type and the args from the token's row and the code
    /// hash from the payload, and checked neither against the other. Here
    /// the row under the cell's type script hash says another hash type and
    /// other args than the cell's script: what is handed on is the cell's.
    #[test]
    fn test_get_udt_cells_info_batch_hands_on_the_cells_own_type_script() {
        let network = crate::parser::registry::Network::Mainnet;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let code_hash: [u8; 32] =
            crate::rpc::parse_hex_to_bytes(crate::parser::udt::SUDT_CODE_HASH)
                .try_into()
                .unwrap();
        let cell = LiveCellInfo {
            capacity: 200_00000000,
            lock_code_hash: [0x33; 32],
            lock_hash_type: 1,
            lock_args: vec![0x44; 20],
            type_code_hash: Some(code_hash),
            type_hash_type: Some(1),
            type_args: Some(vec![0x99; 32]),
            data_size: 16,
            udt_amount: Some(500),
            data_hash: None,
        };
        let tx_hash = [0xE8u8; 32];
        let mut batch = StoreBatch::new(&store);
        batch.put_cell(&tx_hash, 0, &cell, 77);
        batch.put_token(
            &cell.type_script_hash().unwrap(),
            &token_row_from_first_cell(&code_hash, 4, &[0x11; 20], "sudt", 77),
        );
        batch.commit().unwrap();
        let shipped = crate::sync::types::InputScriptHashes::from([(
            (tx_hash.to_vec(), 0),
            (cell.lock_script_hash(), cell.type_script_hash()),
        )]);
        let read = writer
            .get_udt_cells_info_batch(network, &[(tx_hash.as_slice(), 0)], &shipped)
            .unwrap();
        let read = read.values().next().expect("the token's cell");
        assert_eq!(
            (read.1.as_slice(), read.2, read.3.as_slice(), read.5),
            (&code_hash[..], 1, &[0x99u8; 32][..], 500),
            "the cell's code hash, hash type, args and amount"
        );
    }

    /// Round 3 (the reader's finding 7): the reader took a consumed cell's
    /// type script from four separate options (the parser's derived type
    /// script hash, and the payload's code hash, hash type and args) and
    /// skipped the cell, in silence, for any combination but "all present".
    /// A stored payload has its whole type script or none (its codec refuses
    /// a partial one), and the parser derives the hashes from that payload,
    /// so the two agree on a correct build: "the hash and no script" or "the
    /// script and no hash" is a defect, and a silent skip there would drop a
    /// token's consumed cell from its transfers. It is refused, the cell
    /// named. An untyped cell (neither) is no token's cell, as before.
    #[test]
    fn test_get_udt_cells_info_batch_refuses_a_cell_whose_derived_hash_and_payload_disagree() {
        let network = crate::parser::registry::Network::Mainnet;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let code_hash: [u8; 32] =
            crate::rpc::parse_hex_to_bytes(crate::parser::udt::SUDT_CODE_HASH)
                .try_into()
                .unwrap();
        let typed = LiveCellInfo {
            capacity: 200_00000000,
            lock_code_hash: [0x33; 32],
            lock_hash_type: 1,
            lock_args: vec![0x44; 20],
            type_code_hash: Some(code_hash),
            type_hash_type: Some(1),
            type_args: Some(vec![0x99; 32]),
            data_size: 16,
            udt_amount: Some(500),
            data_hash: None,
        };
        let untyped = LiveCellInfo {
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            ..typed.clone()
        };
        let (typed_tx, untyped_tx) = ([0xE9u8; 32], [0xEAu8; 32]);
        let mut batch = StoreBatch::new(&store);
        batch.put_cell(&typed_tx, 0, &typed, 77);
        batch.put_cell(&untyped_tx, 3, &untyped, 77);
        batch.put_token(
            &typed.type_script_hash().unwrap(),
            &token_row_from_first_cell(&code_hash, 1, &[0x99; 32], "sudt", 77),
        );
        batch.commit().unwrap();
        let hashes = |tx_hash: [u8; 32], index: i16, type_hash: Option<[u8; 32]>| {
            crate::sync::types::InputScriptHashes::from([(
                (tx_hash.to_vec(), index),
                (typed.lock_script_hash(), type_hash),
            )])
        };

        // agreeing: the typed cell is read, the untyped one is no token's cell
        let read = writer
            .get_udt_cells_info_batch(
                network,
                &[(typed_tx.as_slice(), 0)],
                &hashes(typed_tx, 0, typed.type_script_hash()),
            )
            .unwrap();
        assert_eq!(read.len(), 1);
        let read = writer
            .get_udt_cells_info_batch(
                network,
                &[(untyped_tx.as_slice(), 3)],
                &hashes(untyped_tx, 3, None),
            )
            .unwrap();
        assert!(read.is_empty(), "an untyped cell is no token's cell");

        // disagreeing, both ways: refused, the cell named
        for (what, tx_hash, index, type_hash, place) in [
            (
                "a typed payload and no derived type script hash",
                typed_tx,
                0i16,
                None,
                format!("outpoint=0x{}:0", hex::encode(typed_tx)),
            ),
            (
                "a derived type script hash and an untyped payload",
                untyped_tx,
                3,
                typed.type_script_hash(),
                format!("outpoint=0x{}:3", hex::encode(untyped_tx)),
            ),
        ] {
            let error = writer
                .get_udt_cells_info_batch(
                    network,
                    &[(tx_hash.as_slice(), index)],
                    &hashes(tx_hash, index, type_hash),
                )
                .expect_err(what);
            let words = format!("{error:#}");
            assert!(
                words.contains("disagree on the consumed cell's type script")
                    && words.contains(&place),
                "{what}: {words}"
            );
        }
    }

    #[test]
    fn test_get_udt_cells_info_batch_ignores_a_typed_cell_under_no_udt_pair() {
        let network = crate::parser::registry::Network::Mainnet;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let tx_hash = vec![0xEE; 32];
        let output_index = 0i16;

        // A typed cell under a pair that is no UDT pair (a made-up code hash
        // by `type`): no token's cell, whatever its data. Renamed by lane
        // "token row and delta order", round 2 (it was
        // `…_ignores_typed_cells_without_token_metadata`): the reader asks
        // the cell's pair what the cell is, no longer whether a token row
        // stands under its type script hash. A cell under a UDT pair with an
        // amount and no row is the lost row, refused:
        // `test_get_udt_cells_info_batch_refuses_a_cell_with_an_amount_whose_token_row_is_lost`.
        let cell = LiveCellInfo {
            capacity: 100_000_000,
            lock_code_hash: [0x33; 32],
            lock_hash_type: 1,
            lock_args: vec![0x44; 20],
            type_code_hash: Some([0x88; 32]),
            type_hash_type: Some(1),
            type_args: Some(vec![0x99; 32]),
            data_size: 16,
            udt_amount: None,
            data_hash: None,
        };
        let mut batch = StoreBatch::new(&store);
        batch.put_cell(&tx_hash, output_index, &cell, 1);
        batch.commit().unwrap();

        let outpoints = vec![(tx_hash.as_slice(), output_index)];
        // What the parser ships for this input.
        let shipped = crate::sync::types::InputScriptHashes::from([(
            (tx_hash.clone(), output_index),
            (cell.lock_script_hash(), cell.type_script_hash()),
        )]);
        let result = writer
            .get_udt_cells_info_batch(network, &outpoints, &shipped)
            .unwrap();
        assert!(
            result.is_empty(),
            "a typed cell under no UDT pair is no UDT input"
        );
    }

    #[test]
    fn test_get_udt_cells_info_batch_skips_xudt_cells_without_amount() {
        let network = crate::parser::registry::Network::Mainnet;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let tx_hash = vec![0xDD; 32];
        let output_index = 1i16;

        let token = TokenInfo {
            // The canonical xUDT by `data1`, a real UDT pair (re-pinned by
            // lane "token row and delta order", round 2: under the made-up
            // code hash it had, the reader passed the cell by before it read
            // its amount, and the test no longer reached what it names).
            type_code_hash: crate::rpc::parse_hex_to_bytes(
                crate::parser::udt::XUDT_CODE_HASH_DATA1,
            ),
            hash_type: 2, // data1
            type_args: vec![0x11; 32],
            standard: "xudt".to_string(),
            name: None,
            symbol: None,
            decimals: None,
            max_supply: None,
            first_seen_block: 0,
            icon_url: None,
            description: None,
            transfers_count: 0,
            metadata_source: None,
            chain_metadata: None,
        };

        let cell = LiveCellInfo {
            capacity: 100_000_000,
            lock_code_hash: [0x33; 32],
            lock_hash_type: 1,
            lock_args: vec![0x44; 20],
            type_code_hash: Some(
                crate::rpc::parse_hex_to_bytes(crate::parser::udt::XUDT_CODE_HASH_DATA1)
                    .try_into()
                    .unwrap(),
            ),
            type_hash_type: Some(2),
            type_args: Some(vec![0x11; 32]),
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        };
        // The token is registered under the cell's own type script hash.
        let type_hash = cell.type_script_hash().unwrap().to_vec();
        store.put_token_direct(&type_hash, &token).unwrap();
        let mut batch = StoreBatch::new(&store);
        batch.put_cell(&tx_hash, output_index, &cell, 1);
        batch.commit().unwrap();

        let outpoints = vec![(tx_hash.as_slice(), output_index)];
        // What the parser ships for this input.
        let shipped = crate::sync::types::InputScriptHashes::from([(
            (tx_hash.clone(), output_index),
            (cell.lock_script_hash(), cell.type_script_hash()),
        )]);
        let result = writer
            .get_udt_cells_info_batch(network, &outpoints, &shipped)
            .unwrap();
        assert!(result.is_empty());
    }

    #[test]
    fn test_get_udt_cells_info_batch_tolerates_sudt_cells_without_amount() {
        let network = crate::parser::registry::Network::Mainnet;
        // Owner-mode / non-standard sUDT cells can be typed cells that carry no
        // fungible amount (seen live on testnet). They must be skipped from UDT
        // transfer matching, not fail-fast the live writer — consistent with the
        // xUDT branch, the bulk reducer (owners/token.rs), and the parse layers.
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let tx_hash = vec![0xCC; 32];
        let output_index = 2i16;

        let token = TokenInfo {
            // sUDT by `type`, a real UDT pair (re-pinned by lane "token row
            // and delta order", round 2, as the xUDT test above).
            type_code_hash: crate::rpc::parse_hex_to_bytes(crate::parser::udt::SUDT_CODE_HASH),
            hash_type: 1,
            type_args: vec![0x21; 32],
            standard: "sudt".to_string(),
            name: None,
            symbol: None,
            decimals: None,
            max_supply: None,
            first_seen_block: 0,
            icon_url: None,
            description: None,
            transfers_count: 0,
            metadata_source: None,
            chain_metadata: None,
        };

        let cell = LiveCellInfo {
            capacity: 100_000_000,
            lock_code_hash: [0x33; 32],
            lock_hash_type: 1,
            lock_args: vec![0x44; 20],
            type_code_hash: Some(
                crate::rpc::parse_hex_to_bytes(crate::parser::udt::SUDT_CODE_HASH)
                    .try_into()
                    .unwrap(),
            ),
            type_hash_type: Some(1),
            type_args: Some(vec![0x21; 32]),
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        };
        // The token is registered under the cell's own type script hash.
        let type_hash = cell.type_script_hash().unwrap().to_vec();
        store.put_token_direct(&type_hash, &token).unwrap();
        let mut batch = StoreBatch::new(&store);
        batch.put_cell(&tx_hash, output_index, &cell, 1);
        batch.commit().unwrap();

        let outpoints = vec![(tx_hash.as_slice(), output_index)];
        // What the parser ships for this input.
        let shipped = crate::sync::types::InputScriptHashes::from([(
            (tx_hash.clone(), output_index),
            (cell.lock_script_hash(), cell.type_script_hash()),
        )]);
        let result = writer
            .get_udt_cells_info_batch(network, &outpoints, &shipped)
            .unwrap();
        assert!(result.is_empty());
    }

    /// A store holding one live cell of a token, as either sync path leaves
    /// it: the cell's payload under a real UDT pair with `data_size` bytes of
    /// data and `udt_amount` recorded, and the token's row under the cell's
    /// type script hash. Returns the writer, what the parser ships for the
    /// cell consumed as an input, and the token's type script hash.
    fn store_with_one_token_cell(
        pair: (&[u8; 32], u8),
        tx_hash: &[u8],
        output_index: i16,
        data_size: i32,
        udt_amount: Option<u128>,
    ) -> (
        tempfile::TempDir,
        BatchWriter,
        crate::sync::types::InputScriptHashes,
        Vec<u8>,
    ) {
        let network = crate::parser::registry::Network::Mainnet;
        let (code_hash, hash_type) = pair;
        let standard = crate::parser::UdtParser::is_udt_code_hash_bytes(
            network,
            code_hash,
            i16::from(hash_type),
        )
        .expect("a UDT pair of the amount rule");
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let cell = LiveCellInfo {
            capacity: 200_00000000,
            lock_code_hash: [0x33; 32],
            lock_hash_type: 1,
            lock_args: vec![0x44; 20],
            type_code_hash: Some(*code_hash),
            type_hash_type: Some(i16::from(hash_type)),
            type_args: Some(vec![0x21; 32]),
            data_size,
            udt_amount,
            data_hash: None,
        };
        let type_hash = cell.type_script_hash().unwrap().to_vec();
        let token = TokenInfo {
            type_code_hash: code_hash.to_vec(),
            hash_type,
            type_args: vec![0x21; 32],
            standard: standard.as_str().to_string(),
            name: None,
            symbol: None,
            decimals: None,
            max_supply: None,
            first_seen_block: 70,
            icon_url: None,
            description: None,
            transfers_count: 0,
            metadata_source: None,
            chain_metadata: None,
        };
        store.put_token_direct(&type_hash, &token).unwrap();
        let mut batch = StoreBatch::new(&store);
        batch.put_cell(tx_hash, output_index, &cell, 77);
        batch.commit().unwrap();
        let shipped = crate::sync::types::InputScriptHashes::from([(
            (tx_hash.to_vec(), output_index),
            (cell.lock_script_hash(), cell.type_script_hash()),
        )]);
        (dir, writer, shipped, type_hash)
    }

    /// One pair of each UDT standard: sUDT and xUDT by their mainnet
    /// references, and a pair of the registry's compatible list.
    fn a_pair_of_each_udt_standard() -> [([u8; 32], u8); 3] {
        let code = |hash: &str| -> [u8; 32] {
            crate::rpc::parse_hex_to_bytes(hash)
                .try_into()
                .expect("a 32-byte code hash")
        };
        [
            (code(crate::parser::udt::SUDT_CODE_HASH), 1),
            (code(crate::parser::udt::XUDT_CODE_HASH_TYPE_MAINNET), 1),
            crate::parser::registry::a_compatible_pair_for_test(),
        ]
    }

    /// The live token writer reads a consumed cell of a token from its stored
    /// payload. A payload with no amount and data that holds one (16 bytes,
    /// or 48: an amount and extension data) is a lost row of the indexer's
    /// own, as the bulk sync of the re-sync set wrote for every
    /// xUDT-compatible cell: the batch stops there, naming the cell. It was
    /// skipped in silence, and the cell's amount left its holder's balance
    /// unmoved (a transfer read as a mint).
    #[test]
    fn test_get_udt_cells_info_batch_stops_at_a_token_cell_whose_amount_is_lost() {
        let network = crate::parser::registry::Network::Mainnet;
        let tx_hash = vec![0xD1; 32];
        let output_index = 3i16;
        for (code_hash, hash_type) in a_pair_of_each_udt_standard() {
            for data_size in [16, 48] {
                let (_dir, writer, shipped, type_hash) = store_with_one_token_cell(
                    (&code_hash, hash_type),
                    &tx_hash,
                    output_index,
                    data_size,
                    None,
                );
                let result = writer.get_udt_cells_info_batch(
                    network,
                    &[(tx_hash.as_slice(), output_index)],
                    &shipped,
                );
                let error = match result {
                    Ok(read) => panic!(
                        "a token cell with a lost amount was skipped (0x{} by {hash_type}, \
                         {data_size} bytes): {read:?}",
                        hex::encode(code_hash)
                    ),
                    Err(error) => format!("{error:#}"),
                };
                for part in [
                    "live token writer",
                    "the amount written when the cell was created is lost",
                    &format!("prev_outpoint=0x{}:3", hex::encode(&tx_hash)),
                    "created_at_block=77",
                    &format!("type_script_hash=0x{}", hex::encode(&type_hash)),
                    &format!("data_size={data_size}"),
                ] {
                    assert!(error.contains(part), "the error names {part}: {error}");
                }
            }
        }
    }

    /// A cell of a token whose data is shorter than an amount holds none (an
    /// owner-mode cell, for one): consumed, it takes no part in transfer
    /// matching, and nothing is logged of it. A recorded amount is the amount.
    #[test]
    fn test_get_udt_cells_info_batch_reads_a_token_cell_by_the_one_rule() {
        let network = crate::parser::registry::Network::Mainnet;
        use crate::label_import::test_log_capture::capture_warnings;

        let tx_hash = vec![0xD2; 32];
        let output_index = 0i16;
        for (code_hash, hash_type) in a_pair_of_each_udt_standard() {
            for short in [0, 8, 15] {
                let (_dir, writer, shipped, _) = store_with_one_token_cell(
                    (&code_hash, hash_type),
                    &tx_hash,
                    output_index,
                    short,
                    None,
                );
                let (result, logs) = capture_warnings(|| {
                    writer.get_udt_cells_info_batch(
                        network,
                        &[(tx_hash.as_slice(), output_index)],
                        &shipped,
                    )
                });
                assert!(
                    result.expect("a cell that holds no amount").is_empty(),
                    "{short} bytes"
                );
                assert_eq!(logs, "", "{short} bytes");
            }
            for data_size in [16, 48] {
                let (_dir, writer, shipped, type_hash) = store_with_one_token_cell(
                    (&code_hash, hash_type),
                    &tx_hash,
                    output_index,
                    data_size,
                    Some(1234),
                );
                let read = writer
                    .get_udt_cells_info_batch(
                        network,
                        &[(tx_hash.as_slice(), output_index)],
                        &shipped,
                    )
                    .unwrap();
                let info = &read[&(tx_hash.clone(), output_index)];
                assert_eq!((&info.0, info.5), (&type_hash, 1234), "{data_size} bytes");
            }
        }
    }

    #[test]
    fn test_process_udt_transfers_batch_derives_supply_from_holders() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let type_hash = vec![0xAA; 32];
        let token = TokenInfo {
            type_code_hash: vec![0xCD; 32],
            hash_type: 1,
            type_args: vec![0x11; 32],
            standard: "sudt".to_string(),
            name: None,
            symbol: None,
            decimals: Some(8),
            max_supply: None,
            first_seen_block: 0,
            icon_url: None,
            description: None,
            transfers_count: 0,
            metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
            chain_metadata: None,
        };
        store.put_token_direct(&type_hash, &token).unwrap();

        let transfer = ParsedUdtTransfer {
            type_script_hash: type_hash.clone(),
            type_code_hash: vec![0xCD; 32],
            type_hash_type: 1,
            type_args: vec![0x11; 32],
            from_lock_hash: None,
            to_lock_hash: vec![0x22; 32],
            amount: 123u128.into(),
            standard: crate::parser::UdtStandard::Sudt,
            is_mint: true,
            is_burn: false,
        };

        let tx_hash = [0xEF; 32];
        let mut block_timestamps = HashMap::new();
        block_timestamps.insert(100i64, 1_700_000_000_000i64);
        let transfers = vec![(&transfer, tx_hash.as_slice(), 100i64)];
        let mut max_supply_observations = HashMap::new();
        max_supply_observations.insert(
            type_hash.clone(),
            vec![MaxSupplyObservation {
                max_supply: 1_000,
                block_number: 100,
                tx_index: 1,
                output_index: 0,
                // the token's owner lock (its type args) claims
                claimant: MaxSupplyClaimant::SupplyOmnilock([0x11; 32]),
            }],
        );

        let mut batch = StoreBatch::new(&store);
        process_transfers_in_one_batch(
            &writer,
            &transfers,
            &max_supply_observations,
            &HashMap::new(),
            &block_timestamps,
            &mut batch,
        )
        .unwrap();
        batch.commit().unwrap();

        let updated = store.get_token(&type_hash).unwrap().unwrap();
        assert_eq!(updated.max_supply, Some(1_000));
        assert_eq!(
            store.aggregate_token_holder_stats(&type_hash).unwrap(),
            (1, TokenBalance::from(123))
        );
    }

    #[test]
    fn test_process_udt_transfers_batch_persists_transfer_and_holder_updates_together() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let type_hash = vec![0xAD; 32];
        let token = TokenInfo {
            type_code_hash: vec![0xCD; 32],
            hash_type: 1,
            type_args: vec![0x11; 20],
            standard: "sudt".to_string(),
            name: None,
            symbol: None,
            decimals: Some(8),
            max_supply: None,
            first_seen_block: 100,
            icon_url: None,
            description: None,
            transfers_count: 0,
            metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
            chain_metadata: None,
        };
        store.put_token_direct(&type_hash, &token).unwrap();

        let to_lock_hash = vec![0x33; 32];
        let transfer = ParsedUdtTransfer {
            type_script_hash: type_hash.clone(),
            type_code_hash: vec![0xCD; 32],
            type_hash_type: 1,
            type_args: vec![0x11; 20],
            from_lock_hash: None,
            to_lock_hash: to_lock_hash.clone(),
            amount: 50u128.into(),
            standard: crate::parser::UdtStandard::Sudt,
            is_mint: true,
            is_burn: false,
        };

        let tx_hash = [0xEF; 32];
        let mut block_timestamps = HashMap::new();
        block_timestamps.insert(101i64, 1_700_000_000_000i64);
        let transfers = vec![(&transfer, tx_hash.as_slice(), 101i64)];

        let mut batch = StoreBatch::new(&store);
        process_transfers_in_one_batch(
            &writer,
            &transfers,
            &HashMap::new(),
            &HashMap::new(),
            &block_timestamps,
            &mut batch,
        )
        .unwrap();
        batch.commit().unwrap();

        let updated = store.get_token(&type_hash).unwrap().unwrap();
        assert_eq!(updated.transfers_count, 1);
        assert_eq!(
            store.aggregate_token_holder_stats(&type_hash).unwrap(),
            (1, TokenBalance::from(50))
        );
        assert_eq!(store.get_token_transfers_count(&type_hash).unwrap(), 1);
    }

    #[test]
    fn test_process_udt_transfers_batch_updates_ranked_holder_indexes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let type_hash = vec![0xAE; 32];
        let lock_a = vec![0x31; 32];
        let lock_b = vec![0x32; 32];
        store
            .put_token_direct(
                &type_hash,
                &TokenInfo {
                    type_code_hash: vec![0xCD; 32],
                    hash_type: 1,
                    type_args: vec![0x11; 20],
                    standard: "sudt".to_string(),
                    name: None,
                    symbol: None,
                    decimals: Some(8),
                    max_supply: None,
                    first_seen_block: 100,
                    icon_url: None,
                    description: None,
                    transfers_count: 0,
                    metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
                    chain_metadata: None,
                },
            )
            .unwrap();

        let mut seed = StoreBatch::new(&store);
        seed.put_token_holder(&type_hash, &lock_a, 100);
        seed.put_token_holder_by_balance(&type_hash, &lock_a, 100);
        seed.put_addr_token_by_balance(&lock_a, &type_hash, 100);
        seed.commit().unwrap();

        let transfer = ParsedUdtTransfer {
            type_script_hash: type_hash.clone(),
            type_code_hash: vec![0xCD; 32],
            type_hash_type: 1,
            type_args: vec![0x11; 20],
            from_lock_hash: Some(lock_a.clone()),
            to_lock_hash: lock_b.clone(),
            amount: 40u128.into(),
            standard: crate::parser::UdtStandard::Sudt,
            is_mint: false,
            is_burn: false,
        };

        let tx_hash = [0xEE; 32];
        let mut block_timestamps = HashMap::new();
        block_timestamps.insert(101i64, 1_700_000_000_000i64);
        let transfers = vec![(&transfer, tx_hash.as_slice(), 101i64)];

        let mut batch = StoreBatch::new(&store);
        process_transfers_in_one_batch(
            &writer,
            &transfers,
            &HashMap::new(),
            &HashMap::new(),
            &block_timestamps,
            &mut batch,
        )
        .unwrap();
        batch.commit().unwrap();

        assert_eq!(
            store
                .list_token_holders_by_balance(&type_hash, 10, None)
                .unwrap(),
            vec![
                (lock_a.clone(), TokenBalance::from(60)),
                (lock_b.clone(), TokenBalance::from(40)),
            ]
        );
        assert_eq!(
            store
                .list_address_tokens_by_balance(&lock_a, 10, None)
                .unwrap(),
            vec![(type_hash.clone(), TokenBalance::from(60))]
        );
        assert_eq!(
            store
                .list_address_tokens_by_balance(&lock_b, 10, None)
                .unwrap(),
            vec![(type_hash.clone(), TokenBalance::from(40))]
        );
    }

    /// Round 4 (the third reader's finding 2): what the writer's ordered
    /// sets do, now that the journal's numbering is `BlockOverlay::finish`'s
    /// and not the walk's. A batch that must fail for several tokens at once
    /// fails at the same one on every run: the lowest key, the first the
    /// loop over `named` meets. Eight tokens move with no row and no first
    /// cell in the batch (each the lost row); they are listed in no order,
    /// and the refusal names the lowest type script hash on every build of
    /// many. With `named` a hash set the token named is each build's own.
    #[test]
    fn test_a_batch_that_must_fail_for_several_tokens_names_the_lowest_on_every_build() {
        use ckbadger_store::block_overlay::SharedBlockOverlay;
        const BUILDS: usize = 16;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let tokens: [u8; 8] = [5, 2, 7, 0, 3, 6, 1, 4];
        let burns: Vec<ParsedUdtTransfer> = tokens
            .iter()
            .map(|token| ParsedUdtTransfer {
                type_script_hash: vec![0xB0 + token; 32],
                type_code_hash: vec![0xCD; 32],
                type_hash_type: 1,
                type_args: vec![*token; 20],
                from_lock_hash: Some(vec![0x40 + token; 32]),
                to_lock_hash: Vec::new(),
                amount: 5.into(),
                standard: crate::parser::UdtStandard::Sudt,
                is_mint: false,
                is_burn: true,
            })
            .collect();
        let tx_hash = [0x01u8; 32];
        let transfers: Vec<_> = burns
            .iter()
            .map(|burn| (burn, tx_hash.as_slice(), 101i64))
            .collect();
        let block_times: HashMap<i64, i64> = HashMap::from([(101, 1_700_000_000_000)]);

        let named: Vec<u8> = (0..BUILDS)
            .map(|_| {
                let overlay = SharedBlockOverlay::new(&store).unwrap();
                let mut state =
                    writer.new_udt_batch_state(SharedEntityStatsOverlay::sharing(&overlay));
                let mut batch = StoreBatch::journaled(&store, &overlay, 0);
                let error = writer
                    .process_udt_transfers_batch_with_state(
                        &transfers,
                        &first_cells_of(&[]),
                        &holder_changes_of_transfers(&transfers),
                        &HashMap::new(),
                        &HashMap::new(),
                        &block_times,
                        &block_times,
                        &mut batch,
                        &mut state,
                    )
                    .expect_err("eight tokens move without a row");
                assert!(
                    error.downcast_ref::<LostTokenRowAt>().is_some(),
                    "the lost row: {error:#}"
                );
                let words = format!("{error:#}");
                let named: Vec<u8> = tokens
                    .iter()
                    .copied()
                    .filter(|token| {
                        words.contains(&format!(
                            "type_script_hash=0x{}",
                            hex::encode([0xB0 + token; 32])
                        ))
                    })
                    .collect();
                assert_eq!(named.len(), 1, "the refusal names one token: {words}");
                named[0]
            })
            .collect();
        assert_eq!(
            named,
            vec![0u8; BUILDS],
            "every build fails at the token of the lowest type script hash (token 0 here), which \
             is neither the first nor the last listed"
        );
    }

    /// Round 4 (the third reader's finding 2), the holders: a batch that must
    /// fail for several holders of one token at once fails at the same one
    /// on every run, the lowest (type script hash, lock hash): the first the
    /// walk over a block's holders meets. Eight holders, listed in no order,
    /// each burn five units they do not hold; the underflow names the lowest
    /// lock hash on every build of many. With the block's holders in a hash
    /// map the holder named is each build's own.
    #[test]
    fn test_a_batch_that_must_fail_for_several_holders_names_the_lowest_on_every_build() {
        use ckbadger_store::block_overlay::SharedBlockOverlay;
        const BUILDS: usize = 16;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let type_hash = vec![0xB7u8; 32];
        let mut stored = StoreBatch::new(&store);
        stored.put_token(
            &type_hash,
            &token_row_from_first_cell(&[0xCD; 32], 1, &[0x11; 20], "sudt", 50),
        );
        stored.commit().unwrap();
        let holders: [u8; 8] = [5, 2, 7, 0, 3, 6, 1, 4];
        let burns: Vec<ParsedUdtTransfer> = holders
            .iter()
            .map(|holder| ParsedUdtTransfer {
                type_script_hash: type_hash.clone(),
                type_code_hash: vec![0xCD; 32],
                type_hash_type: 1,
                type_args: vec![0x11; 20],
                from_lock_hash: Some(vec![0x40 + holder; 32]),
                to_lock_hash: Vec::new(),
                amount: 5.into(),
                standard: crate::parser::UdtStandard::Sudt,
                is_mint: false,
                is_burn: true,
            })
            .collect();
        let tx_hash = [0x01u8; 32];
        let transfers: Vec<_> = burns
            .iter()
            .map(|burn| (burn, tx_hash.as_slice(), 101i64))
            .collect();
        let block_times: HashMap<i64, i64> = HashMap::from([(101, 1_700_000_000_000)]);

        let named: Vec<u8> = (0..BUILDS)
            .map(|_| {
                let overlay = SharedBlockOverlay::new(&store).unwrap();
                let mut state =
                    writer.new_udt_batch_state(SharedEntityStatsOverlay::sharing(&overlay));
                let mut batch = StoreBatch::journaled(&store, &overlay, 0);
                let error = writer
                    .process_udt_transfers_batch_with_state(
                        &transfers,
                        &first_cells_of(&[]),
                        &holder_changes_of_transfers(&transfers),
                        &HashMap::new(),
                        &HashMap::new(),
                        &block_times,
                        &block_times,
                        &mut batch,
                        &mut state,
                    )
                    .expect_err("eight holders spend what they do not hold");
                let words = format!("{error:#}");
                assert!(
                    words.contains("token holder balance underflow"),
                    "the underflow: {words}"
                );
                let named: Vec<u8> = holders
                    .iter()
                    .copied()
                    .filter(|holder| {
                        words.contains(&format!("lock_hash=0x{}", hex::encode([0x40 + holder; 32])))
                    })
                    .collect();
                assert_eq!(named.len(), 1, "the underflow names one holder: {words}");
                named[0]
            })
            .collect();
        assert_eq!(
            named,
            vec![0u8; BUILDS],
            "every build fails at the holder of the lowest lock hash (holder 0 here), which is \
             neither the first nor the last listed"
        );
    }

    /// Round 2 (4), as it stands since round 3: the token writer's rows
    /// through the journal's staging. Four batches (tokens with transfers
    /// and their holders; first cells no transfer touches; a batch without a
    /// transfer; claimed tokens), each written many times over on a store of
    /// its own: the `reorg_undo_log_by_block` rows of each are one byte
    /// string, whatever order the writer walked its sets in.
    ///
    /// When it was written a row's sequence number was the order the batch
    /// wrote it in, and this test told an ordered walk from a hash walk.
    /// Since round 3 `BlockOverlay::finish` numbers a block's rows by
    /// (cf, key), so this test is green for a hash walk too (the third
    /// reader's finding 2): it holds the writer's rows and `finish` together,
    /// not the writer's walk. What the ordered sets still decide, the key a
    /// failing batch fails at, is held by the two tests above.
    #[test]
    fn test_the_token_writers_journal_rows_are_one_byte_string_every_time() {
        use ckbadger_store::block_overlay::{journal_seq, SharedBlockOverlay};
        const BUILDS: usize = 24;
        const TOKENS: u8 = 6;

        let mint = |token: u8, holder: u8| ParsedUdtTransfer {
            type_script_hash: vec![0xB0 + token; 32],
            type_code_hash: vec![0xCD; 32],
            type_hash_type: 1,
            type_args: vec![token; 20],
            from_lock_hash: None,
            to_lock_hash: vec![0x40 + token * 2 + holder; 32],
            amount: (100 + u128::from(holder)).into(),
            standard: crate::parser::UdtStandard::Sudt,
            is_mint: true,
            is_burn: false,
        };
        // a token's first cell that holds zero: a row, and no transfer
        let zero_cell = |token: u8| {
            (
                101i64,
                ParsedUdtCell {
                    type_script_hash: vec![0xD0 + token; 32],
                    type_code_hash: vec![0xCD; 32],
                    type_hash_type: 1,
                    type_args: vec![0x80 + token; 20],
                    lock_script_hash: vec![0x70 + token; 32],
                    amount: 0,
                    standard: crate::parser::UdtStandard::Sudt,
                },
            )
        };
        struct Shape {
            name: &'static str,
            mints: Vec<ParsedUdtTransfer>,
            zero_cells: Vec<(i64, ParsedUdtCell)>,
            /// tokens that have their rows before the batch, and a
            /// max-supply claim each in it
            claimed: Vec<Vec<u8>>,
        }
        let shapes = [
            Shape {
                name: "six tokens, each minted to two holders (the tokens with transfers, and \
                       the holders of a block)",
                mints: (0..TOKENS)
                    .flat_map(|token| (0..2u8).map(move |holder| mint(token, holder)))
                    .collect(),
                zero_cells: vec![],
                claimed: vec![],
            },
            Shape {
                name: "one token minted beside six tokens' first cells holding zero (the first \
                       cells no transfer touches)",
                mints: vec![mint(0, 0)],
                zero_cells: (0..TOKENS).map(zero_cell).collect(),
                claimed: vec![],
            },
            Shape {
                name: "six tokens' first cells holding zero and no transfer (the keys of a batch \
                       without a transfer)",
                mints: vec![],
                zero_cells: (0..TOKENS).map(zero_cell).collect(),
                claimed: vec![],
            },
            Shape {
                name: "one token minted beside the max-supply claims of six stored tokens (the \
                       claimed tokens)",
                mints: vec![mint(0, 0)],
                zero_cells: vec![],
                claimed: (0..TOKENS).map(|token| vec![0xE0 + token; 32]).collect(),
            },
        ];

        let journal_of_one_build = |shape: &Shape| {
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let writer = BatchWriter::new(store.clone(), store.clone());
            let mut stored = StoreBatch::new(&store);
            for type_hash in &shape.claimed {
                stored.put_token(
                    type_hash,
                    &token_row_from_first_cell(&[0xCD; 32], 1, &type_hash[..20], "sudt", 50),
                );
            }
            stored.commit().unwrap();
            let claims: HashMap<Vec<u8>, MaxSupplyClaims> = shape
                .claimed
                .iter()
                .zip(0u32..)
                .map(|(type_hash, output_index)| {
                    (
                        type_hash.clone(),
                        vec![MaxSupplyObservation {
                            max_supply: 21_000_000,
                            block_number: 101,
                            tx_index: 1,
                            output_index,
                            claimant: crate::sync::token_helpers::MaxSupplyClaimant::TokenExtension,
                        }],
                    )
                })
                .collect();

            let tx_hash = [0x01u8; 32];
            let transfers: Vec<_> = shape
                .mints
                .iter()
                .map(|mint| (mint, tx_hash.as_slice(), 101i64))
                .collect();
            let mut cells = cells_of_transfers(&transfers);
            cells.extend(shape.zero_cells.iter().cloned());
            let block_times: HashMap<i64, i64> = HashMap::from([(101, 1_700_000_000_000)]);
            let overlay = SharedBlockOverlay::new(&store).unwrap();
            let mut state = writer.new_udt_batch_state(SharedEntityStatsOverlay::sharing(&overlay));
            let mut batch = StoreBatch::journaled(&store, &overlay, 0);
            writer
                .process_udt_transfers_batch_with_state(
                    &transfers,
                    &first_cells_of(&cells),
                    &holder_changes_of_transfers(&transfers),
                    &claims,
                    &HashMap::new(),
                    &block_times,
                    &block_times,
                    &mut batch,
                    &mut state,
                )
                .unwrap();
            let mut counters = HashMap::new();
            batch
                .stage_journal(&mut |block| journal_seq(&mut counters, block))
                .unwrap();
            batch.commit().unwrap();
            for type_hash in &shape.claimed {
                assert_eq!(
                    store.get_token(type_hash).unwrap().unwrap().max_supply,
                    Some(21_000_000),
                    "{}: the claim reached the stored row",
                    shape.name
                );
            }
            store
                .iterator_cf(
                    store.cf_reorg_undo_log_by_block(),
                    rocksdb::IteratorMode::Start,
                )
                .map(|row| {
                    let (key, value) = row.unwrap();
                    (key.to_vec(), value.to_vec())
                })
                .collect::<Vec<_>>()
        };

        let mut failures = Vec::new();
        for shape in &shapes {
            let first = journal_of_one_build(shape);
            assert!(
                first.len() >= usize::from(TOKENS),
                "{}: the batch journals a row for each of its tokens: {} rows",
                shape.name,
                first.len()
            );
            let different = (1..BUILDS)
                .filter(|_| journal_of_one_build(shape) != first)
                .count();
            if different != 0 {
                failures.push(format!(
                    "{different} of {} more builds wrote the journal's {} rows of block 101 in \
                     another order than the first: {}",
                    BUILDS - 1,
                    first.len(),
                    shape.name
                ));
            }
        }
        assert!(failures.is_empty(), "\n{}", failures.join("\n"));
    }

    /// One live batch mints to one holder in two blocks: the holder row, its
    /// balance-ordered index rows, the token row and its transfer counter are
    /// journaled at each block with the value the previous block left, and
    /// each transfer record at its own block, so the journal restores the
    /// rows as of the end of either block (store refactor lane B, B-3).
    #[test]
    fn test_process_udt_transfers_batch_journals_every_row_per_block() {
        use crate::db::writer::journal_test_support::journal_entries;
        use ckbadger_store::block_overlay::{journal_seq, SharedBlockOverlay};

        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let type_hash = vec![0xB7; 32];
        let lock = vec![0x41; 32];
        let token = TokenInfo {
            type_code_hash: vec![0xCD; 32],
            hash_type: 1,
            type_args: vec![0x11; 20],
            standard: "sudt".to_string(),
            name: None,
            symbol: None,
            decimals: Some(8),
            max_supply: None,
            first_seen_block: 100,
            icon_url: None,
            description: None,
            transfers_count: 0,
            metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
            chain_metadata: None,
        };
        store.put_token_direct(&type_hash, &token).unwrap();
        let mint = |amount: u128| ParsedUdtTransfer {
            type_script_hash: type_hash.clone(),
            type_code_hash: vec![0xCD; 32],
            type_hash_type: 1,
            type_args: vec![0x11; 20],
            from_lock_hash: None,
            to_lock_hash: lock.clone(),
            amount: amount.into(),
            standard: crate::parser::UdtStandard::Sudt,
            is_mint: true,
            is_burn: false,
        };
        let (first, second) = (mint(30), mint(12));
        let (tx_a, tx_b) = ([0x01u8; 32], [0x02u8; 32]);
        let transfers = vec![
            (&first, tx_a.as_slice(), 101i64),
            (&second, tx_b.as_slice(), 102i64),
        ];
        let block_times: HashMap<i64, i64> =
            HashMap::from([(101, 1_700_000_000_000), (102, 1_700_000_010_000)]);

        let overlay = SharedBlockOverlay::new(&store).unwrap();
        let mut state = writer.new_udt_batch_state(SharedEntityStatsOverlay::sharing(&overlay));
        let mut batch = StoreBatch::journaled(&store, &overlay, 0);
        let cells = cells_of_transfers(&transfers);
        writer
            .process_udt_transfers_batch_with_state(
                &transfers,
                &first_cells_of(&cells),
                &holder_changes_of_transfers(&transfers),
                &HashMap::new(),
                &HashMap::new(),
                &block_times,
                &block_times,
                &mut batch,
                &mut state,
            )
            .unwrap();
        let mut counters = HashMap::new();
        batch
            .stage_journal(&mut |block| journal_seq(&mut counters, block))
            .unwrap();
        batch.commit().unwrap();

        let holder_key = keys::encode_token_holder_key(&type_hash, &lock);
        let balance = |amount: u128| TokenBalance::from(amount).to_be_bytes().to_vec();
        assert_eq!(
            journal_entries(&store, ckbadger_store::CF_TOKEN_HOLDERS),
            vec![
                (101, holder_key.to_vec(), None),
                (102, holder_key.to_vec(), Some(balance(30))),
            ],
            "the holder row is journaled per block on the previous block's balance"
        );
        let by_balance = |amount: u128| {
            keys::encode_token_holder_balance_key(&type_hash, &TokenBalance::from(amount), &lock)
                .to_vec()
        };
        let mut ranked = vec![
            (101, by_balance(30), None),
            (102, by_balance(30), Some(Vec::new())),
            (102, by_balance(42), None),
        ];
        ranked.sort();
        assert_eq!(
            journal_entries(&store, ckbadger_store::CF_TOKEN_HOLDERS_BY_BALANCE),
            ranked,
            "block 102 moves the ranked row from 30 to 42"
        );
        assert_eq!(
            journal_entries(&store, ckbadger_store::CF_ADDR_TOKENS_BY_BALANCE).len(),
            3
        );
        let row = |transfers_count: i64| {
            bincode::serialize(&TokenInfo {
                transfers_count,
                ..token.clone()
            })
            .unwrap()
        };
        assert_eq!(
            journal_entries(&store, ckbadger_store::CF_TOKENS),
            vec![
                (101, type_hash.clone(), Some(row(0))),
                (102, type_hash.clone(), Some(row(1))),
            ],
            "the token row is written at every block that moves its transfer count"
        );
        let counter_key = keys::encode_token_transfers_key(&type_hash).to_vec();
        assert_eq!(
            journal_entries(&store, ckbadger_store::CF_STATS_TOKEN)
                .into_iter()
                .filter(|(_, key, _)| *key == counter_key)
                .collect::<Vec<_>>(),
            vec![
                (101, counter_key.clone(), None),
                (102, counter_key.clone(), Some(1i64.to_le_bytes().to_vec())),
            ]
        );
        let transfer_blocks: Vec<i64> =
            journal_entries(&store, ckbadger_store::store::CF_TOKEN_TRANSFERS)
                .into_iter()
                .map(|(block, _, previous)| {
                    assert_eq!(previous, None);
                    block
                })
                .collect();
        assert_eq!(transfer_blocks, vec![101, 102]);

        assert_eq!(
            store.get_token(&type_hash).unwrap().unwrap(),
            TokenInfo {
                transfers_count: 2,
                ..token.clone()
            }
        );
        assert_eq!(
            store.get_token_holder_balance(&type_hash, &lock).unwrap(),
            Some(TokenBalance::from(42))
        );
        assert_eq!(store.get_token_transfers_count(&type_hash).unwrap(), 2);
    }

    #[test]
    fn test_process_udt_transfers_batch_buckets_hourly_transfers_by_each_block_timestamp() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let type_hash = vec![0xA1; 32];
        let token = TokenInfo {
            type_code_hash: vec![0xCD; 32],
            hash_type: 1,
            type_args: vec![0x11; 20],
            standard: "sudt".to_string(),
            name: None,
            symbol: None,
            decimals: Some(8),
            max_supply: None,
            first_seen_block: 10,
            icon_url: None,
            description: None,
            transfers_count: 0,
            metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
            chain_metadata: None,
        };
        store.put_token_direct(&type_hash, &token).unwrap();

        let transfer_a = ParsedUdtTransfer {
            type_script_hash: type_hash.clone(),
            type_code_hash: vec![0xCD; 32],
            type_hash_type: 1,
            type_args: vec![0x11; 20],
            from_lock_hash: None,
            to_lock_hash: vec![0x44; 32],
            amount: 11u128.into(),
            standard: crate::parser::UdtStandard::Sudt,
            is_mint: true,
            is_burn: false,
        };
        let transfer_b = ParsedUdtTransfer {
            type_script_hash: type_hash.clone(),
            type_code_hash: vec![0xCD; 32],
            type_hash_type: 1,
            type_args: vec![0x11; 20],
            from_lock_hash: None,
            to_lock_hash: vec![0x55; 32],
            amount: 22u128.into(),
            standard: crate::parser::UdtStandard::Sudt,
            is_mint: true,
            is_burn: false,
        };

        let tx_hash_a = [0xE4; 32];
        let tx_hash_b = [0xE5; 32];
        let transfers = vec![
            (&transfer_a, tx_hash_a.as_slice(), 301i64),
            (&transfer_b, tx_hash_b.as_slice(), 302i64),
        ];
        let mut block_timestamps = HashMap::new();
        block_timestamps.insert(301i64, 3_599_000i64);
        block_timestamps.insert(302i64, 3_601_000i64);

        let mut batch = StoreBatch::new(&store);
        process_transfers_in_one_batch(
            &writer,
            &transfers,
            &HashMap::new(),
            &HashMap::new(),
            &block_timestamps,
            &mut batch,
        )
        .unwrap();
        batch.commit().unwrap();

        let hour0_key = ckbadger_store::keys::encode_token_hourly_key(&type_hash, 0);
        let hour1_key = ckbadger_store::keys::encode_token_hourly_key(&type_hash, 1);
        let hour0 = store.get_stats_key(&hour0_key).unwrap().unwrap();
        let hour1 = store.get_stats_key(&hour1_key).unwrap().unwrap();
        assert_eq!(i64::from_le_bytes(hour0[..8].try_into().unwrap()), 1);
        assert_eq!(i64::from_le_bytes(hour1[..8].try_into().unwrap()), 1);
    }

    #[test]
    fn test_process_udt_transfers_batch_with_state_accumulates_hourly_in_same_uncommitted_batch() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let type_hash = vec![0xB1; 32];
        let token = TokenInfo {
            type_code_hash: vec![0xCD; 32],
            hash_type: 1,
            type_args: vec![0x11; 20],
            standard: "sudt".to_string(),
            name: None,
            symbol: None,
            decimals: Some(8),
            max_supply: None,
            first_seen_block: 10,
            icon_url: None,
            description: None,
            transfers_count: 0,
            metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
            chain_metadata: None,
        };
        store.put_token_direct(&type_hash, &token).unwrap();

        let transfer_a = ParsedUdtTransfer {
            type_script_hash: type_hash.clone(),
            type_code_hash: vec![0xCD; 32],
            type_hash_type: 1,
            type_args: vec![0x11; 20],
            from_lock_hash: None,
            to_lock_hash: vec![0x77; 32],
            amount: 1u128.into(),
            standard: crate::parser::UdtStandard::Sudt,
            is_mint: true,
            is_burn: false,
        };
        let transfer_b = ParsedUdtTransfer {
            type_script_hash: type_hash.clone(),
            type_code_hash: vec![0xCD; 32],
            type_hash_type: 1,
            type_args: vec![0x11; 20],
            from_lock_hash: None,
            to_lock_hash: vec![0x88; 32],
            amount: 1u128.into(),
            standard: crate::parser::UdtStandard::Sudt,
            is_mint: true,
            is_burn: false,
        };

        let tx_hash_a = [0xF1; 32];
        let tx_hash_b = [0xF2; 32];
        let mut block_timestamps = HashMap::new();
        block_timestamps.insert(401i64, 3_600_000i64);
        // Raw time regresses before the hour even though parent t* reached it.
        block_timestamps.insert(402i64, 3_599_000i64);
        let block_chain_times_ms = HashMap::from([(401i64, 3_600_000i64), (402, 3_600_000)]);

        let first = vec![(&transfer_a, tx_hash_a.as_slice(), 401i64)];
        let second = vec![(&transfer_b, tx_hash_b.as_slice(), 402i64)];
        let mut batch = StoreBatch::new(&store);
        let entity_stats = SharedEntityStatsOverlay::standalone(writer.store()).unwrap();
        let mut state = writer.new_udt_batch_state(entity_stats.clone());
        let (first_cells, second_cells) = (cells_of_transfers(&first), cells_of_transfers(&second));
        writer
            .process_udt_transfers_batch_with_state(
                &first,
                &first_cells_of(&first_cells),
                &holder_changes_of_transfers(&first),
                &HashMap::new(),
                &HashMap::new(),
                &block_timestamps,
                &block_chain_times_ms,
                &mut batch,
                &mut state,
            )
            .unwrap();
        writer
            .process_udt_transfers_batch_with_state(
                &second,
                &first_cells_of(&second_cells),
                &holder_changes_of_transfers(&second),
                &HashMap::new(),
                &HashMap::new(),
                &block_timestamps,
                &block_chain_times_ms,
                &mut batch,
                &mut state,
            )
            .unwrap();
        entity_stats.stage_final(&mut batch).unwrap();
        batch.commit().unwrap();

        let hour1_key = ckbadger_store::keys::encode_token_hourly_key(&type_hash, 1);
        let hour1 = store.get_stats_key(&hour1_key).unwrap().unwrap();
        assert_eq!(i64::from_le_bytes(hour1[..8].try_into().unwrap()), 2);
        assert_eq!(
            store.list_token_transfers(&type_hash, 10, None).unwrap()[0]
                .2
                .timestamp,
            3_599_000
        );
    }

    #[test]
    fn test_process_udt_transfers_batch_applies_max_supply_without_transfers() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let type_hash = vec![0xAB; 32];
        let token = TokenInfo {
            type_code_hash: vec![0xCD; 32],
            hash_type: 1,
            type_args: vec![0x11; 32],
            standard: "sudt".to_string(),
            name: None,
            symbol: None,
            decimals: Some(8),
            max_supply: None,
            first_seen_block: 100,
            icon_url: None,
            description: None,
            transfers_count: 5,
            metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
            chain_metadata: None,
        };
        store.put_token_direct(&type_hash, &token).unwrap();

        let transfers: Vec<(&ParsedUdtTransfer, &[u8], i64)> = Vec::new();
        let block_timestamps = HashMap::new();
        let mut max_supply_observations = HashMap::new();
        max_supply_observations.insert(
            type_hash.clone(),
            vec![MaxSupplyObservation {
                max_supply: 1_000_000,
                block_number: 100,
                tx_index: 1,
                output_index: 0,
                // the token's owner lock (its type args) claims
                claimant: MaxSupplyClaimant::SupplyOmnilock([0x11; 32]),
            }],
        );

        let mut batch = StoreBatch::new(&store);
        process_transfers_in_one_batch(
            &writer,
            &transfers,
            &max_supply_observations,
            &HashMap::new(),
            &block_timestamps,
            &mut batch,
        )
        .unwrap();
        batch.commit().unwrap();

        let updated = store.get_token(&type_hash).unwrap().unwrap();
        assert_eq!(updated.max_supply, Some(1_000_000));
        assert_eq!(updated.transfers_count, 5);
        assert_eq!(
            store.aggregate_token_holder_stats(&type_hash).unwrap(),
            (0, TokenBalance::zero())
        );
    }

    #[test]
    fn test_process_udt_transfers_batch_mint_amount_above_i128_max() {
        // Regression (live-sync twin of the bulk-reducer crash): a canonical sUDT mint
        // whose amount (LE u128) exceeds i128::MAX must land in derived supply and the
        // holder balance without wrapping. The old `amount as i128` accumulation wrapped
        // 2.22e38 negative and drove the supply/holder underflow guards.
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let big: u128 = 222_044_604_925_031_325_468_940_491_728_862_838_784;
        let type_hash = vec![0xAF; 32];
        let to_lock_hash = vec![0x33; 32];
        let transfer = ParsedUdtTransfer {
            type_script_hash: type_hash.clone(),
            type_code_hash: vec![0xCD; 32],
            type_hash_type: 1,
            type_args: vec![0x11; 20],
            from_lock_hash: None,
            to_lock_hash: to_lock_hash.clone(),
            amount: big.into(),
            standard: crate::parser::UdtStandard::Sudt,
            is_mint: true,
            is_burn: false,
        };

        let tx_hash = [0xEF; 32];
        let mut block_timestamps = HashMap::new();
        block_timestamps.insert(4_743_232i64, 1_700_000_000_000i64);
        let transfers = vec![(&transfer, tx_hash.as_slice(), 4_743_232i64)];

        let mut batch = StoreBatch::new(&store);
        process_transfers_in_one_batch(
            &writer,
            &transfers,
            &HashMap::new(),
            &HashMap::new(),
            &block_timestamps,
            &mut batch,
        )
        .expect("mint above i128::MAX must not wrap/underflow");
        batch.commit().unwrap();

        assert_eq!(
            store.aggregate_token_holder_stats(&type_hash).unwrap(),
            (1, TokenBalance::from(big))
        );
        assert_eq!(
            store
                .get_token_holder_balance(&type_hash, &to_lock_hash)
                .unwrap(),
            Some(TokenBalance::from(big))
        );
    }

    #[test]
    fn test_process_udt_transfers_batch_errors_on_holder_balance_underflow() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let type_hash = vec![0xAC; 32];
        let lock_hash = vec![0x44; 32];
        let token = TokenInfo {
            type_code_hash: vec![0xCD; 32],
            hash_type: 1,
            type_args: vec![0x11; 20],
            standard: "sudt".to_string(),
            name: None,
            symbol: None,
            decimals: Some(8),
            max_supply: None,
            first_seen_block: 100,
            icon_url: None,
            description: None,
            transfers_count: 5,
            metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
            chain_metadata: None,
        };
        store.put_token_direct(&type_hash, &token).unwrap();

        let mut setup = StoreBatch::new(&store);
        setup.put_token_holder(&type_hash, &lock_hash, 10);
        setup.commit().unwrap();

        let transfer = ParsedUdtTransfer {
            type_script_hash: type_hash.clone(),
            type_code_hash: vec![0xCD; 32],
            type_hash_type: 1,
            type_args: vec![0x11; 20],
            from_lock_hash: Some(lock_hash),
            to_lock_hash: Vec::new(),
            amount: 20u128.into(),
            standard: crate::parser::UdtStandard::Sudt,
            is_mint: false,
            is_burn: true,
        };
        let tx_hash = [0xE1; 32];
        let transfers = vec![(&transfer, tx_hash.as_slice(), 200i64)];
        let mut block_timestamps = HashMap::new();
        block_timestamps.insert(200i64, 1_700_000_100_000i64);
        let max_supply_observations = HashMap::new();

        let mut batch = StoreBatch::new(&store);
        let err = process_transfers_in_one_batch(
            &writer,
            &transfers,
            &max_supply_observations,
            &HashMap::new(),
            &block_timestamps,
            &mut batch,
        )
        .unwrap_err();
        assert!(err.to_string().contains("token holder balance underflow"));
        // D-4c: the stored holder balance cannot explain the spend:
        // rebuild-required.
        assert!(crate::lifecycle::is_rebuild_required(&err), "{err:#}");
    }

    #[test]
    fn test_process_udt_transfers_batch_supports_supply_above_u128() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let type_hash = vec![0xAD; 32];
        let lock_a = vec![0x55; 32];
        let lock_b = vec![0x56; 32];
        let token = TokenInfo {
            type_code_hash: vec![0xCD; 32],
            hash_type: 1,
            type_args: vec![0x11; 20],
            standard: "sudt".to_string(),
            name: None,
            symbol: None,
            decimals: Some(8),
            max_supply: None,
            first_seen_block: 100,
            icon_url: None,
            description: None,
            transfers_count: 5,
            metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
            chain_metadata: None,
        };
        store.put_token_direct(&type_hash, &token).unwrap();

        let amount = 200u128 << 120;
        let transfer_a = ParsedUdtTransfer {
            type_script_hash: type_hash.clone(),
            type_code_hash: vec![0xCD; 32],
            type_hash_type: 1,
            type_args: vec![0x11; 20],
            from_lock_hash: None,
            to_lock_hash: lock_a,
            amount: amount.into(),
            standard: crate::parser::UdtStandard::Sudt,
            is_mint: true,
            is_burn: false,
        };
        let transfer_b = ParsedUdtTransfer {
            to_lock_hash: lock_b,
            ..transfer_a.clone()
        };
        let tx_hash_a = [0xE2; 32];
        let tx_hash_b = [0xE3; 32];
        let transfers = vec![
            (&transfer_a, tx_hash_a.as_slice(), 201i64),
            (&transfer_b, tx_hash_b.as_slice(), 201i64),
        ];
        let mut block_timestamps = HashMap::new();
        block_timestamps.insert(201i64, 1_700_000_200_000i64);
        let max_supply_observations = HashMap::new();

        let mut batch = StoreBatch::new(&store);
        process_transfers_in_one_batch(
            &writer,
            &transfers,
            &max_supply_observations,
            &HashMap::new(),
            &block_timestamps,
            &mut batch,
        )
        .unwrap();
        batch.commit().unwrap();

        let (holders_count, total_supply) = store.aggregate_token_holder_stats(&type_hash).unwrap();
        assert_eq!(holders_count, 2);
        assert_eq!(
            total_supply.to_string(),
            "531691198313966349161522824112137830400"
        );
    }

    #[test]
    fn test_process_udt_transfers_batch_errors_on_missing_block_chain_time() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let type_hash = vec![0xAE; 32];
        let transfer = ParsedUdtTransfer {
            type_script_hash: type_hash.clone(),
            type_code_hash: vec![0xCD; 32],
            type_hash_type: 1,
            type_args: vec![0x11; 20],
            from_lock_hash: None,
            to_lock_hash: vec![0x66; 32],
            amount: 10u128.into(),
            standard: crate::parser::UdtStandard::Sudt,
            is_mint: true,
            is_burn: false,
        };

        let tx_hash = [0xE3; 32];
        let transfers = vec![(&transfer, tx_hash.as_slice(), 202i64)];
        let block_timestamps = HashMap::new();
        let max_supply_observations = HashMap::new();

        let mut batch = StoreBatch::new(&store);
        let err = process_transfers_in_one_batch(
            &writer,
            &transfers,
            &max_supply_observations,
            &HashMap::new(),
            &block_timestamps,
            &mut batch,
        )
        .unwrap_err();
        assert!(err.to_string().contains("missing block chain time"));
        // D-4c: a batch input the caller failed to supply is not stored
        // state: a plain error.
        assert!(!crate::lifecycle::is_rebuild_required(&err), "{err:#}");
    }

    // -- apply_onchain_token_info binding semantics -----------------------------

    fn onchain_map(
        type_hash: &[u8],
        binding: crate::sync::token_helpers::OnchainInfoBinding,
    ) -> HashMap<Vec<u8>, crate::sync::token_helpers::OnchainTokenInfo> {
        let mut map = HashMap::new();
        map.insert(
            type_hash.to_vec(),
            crate::sync::token_helpers::OnchainTokenInfo {
                info: crate::sync::token_helpers::UniqueTokenInfo {
                    decimal: 8,
                    name: "OnChain".to_string(),
                    symbol: "OC".to_string(),
                    total_supply: None,
                },
                binding,
            },
        );
        map
    }

    fn token_with_metadata() -> TokenInfo {
        TokenInfo {
            type_code_hash: vec![0x55; 32],
            hash_type: 1,
            type_args: vec![0x66; 32],
            standard: "xudt".to_string(),
            name: Some("Labelled".to_string()),
            symbol: Some("LBL".to_string()),
            decimals: Some(4),
            max_supply: None,
            first_seen_block: 0,
            icon_url: None,
            description: None,
            transfers_count: 0,
            metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
            chain_metadata: None,
        }
    }

    fn token_without_metadata() -> TokenInfo {
        TokenInfo {
            name: None,
            symbol: None,
            decimals: None,
            metadata_source: None,
            ..token_with_metadata()
        }
    }

    /// A STORED row with the fields of [`token_with_metadata`]: the chain's,
    /// bound to a Unique Cell that says them, by `binding`. (A stored row
    /// holds no label; what gives it a name is a binding.)
    fn token_bound_by(binding: crate::sync::token_helpers::OnchainInfoBinding) -> TokenInfo {
        TokenInfo {
            metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Chain),
            chain_metadata: Some(ckbadger_store::types::ChainTokenMetadata {
                name: Some("Labelled".to_string()),
                symbol: Some("LBL".to_string()),
                decimals: 4,
                binding,
            }),
            ..token_with_metadata()
        }
    }

    /// A co-occurrence is taken, whole, only by a row that has no binding
    /// yet; a row bound already, by an extension or by an earlier
    /// co-occurrence, keeps what it holds.
    ///
    /// (Re-pinned in lane "token metadata one rule", sentence 1, from
    /// `test_apply_onchain_token_info_cooccurrence_fills_gaps_only`: the
    /// rule changed by the owner's word, from a merge field by field to one
    /// binding, whole. Its second half fed a row whose fields a label had
    /// written and that held no binding, which no store holds (a stored row
    /// is the chain's, resync fix round 2, B); "already-known metadata is
    /// never overwritten" is asserted of the rows that exist: one bound by
    /// an extension, one by an earlier co-occurrence.)
    #[test]
    fn test_apply_onchain_token_info_cooccurrence_is_taken_only_by_a_row_without_a_binding() {
        let type_hash = vec![0xAB; 32];
        let map = onchain_map(
            &type_hash,
            crate::sync::token_helpers::OnchainInfoBinding::IssuanceCooccurrence,
        );

        // A row without a binding takes it, whole…
        let mut empty = token_without_metadata();
        apply_onchain_token_info(&type_hash, &mut empty, map.get(&type_hash));
        assert_eq!(empty.name.as_deref(), Some("OnChain"));
        assert_eq!(empty.symbol.as_deref(), Some("OC"));
        assert_eq!(empty.decimals, Some(8));
        assert_eq!(
            empty.chain_metadata.as_ref().map(|chain| chain.binding),
            Some(crate::sync::token_helpers::OnchainInfoBinding::IssuanceCooccurrence)
        );

        // …but already-known metadata is never overwritten.
        for binding in [
            crate::sync::token_helpers::OnchainInfoBinding::XudtExtension,
            crate::sync::token_helpers::OnchainInfoBinding::IssuanceCooccurrence,
        ] {
            let mut bound = token_bound_by(binding);
            let before = bound.clone();
            apply_onchain_token_info(&type_hash, &mut bound, map.get(&type_hash));
            assert_eq!(bound.name.as_deref(), Some("Labelled"));
            assert_eq!(bound.symbol.as_deref(), Some("LBL"));
            assert_eq!(bound.decimals, Some(4));
            assert_eq!(bound, before, "{binding:?}: the row keeps its binding");
        }
    }

    #[test]
    fn test_apply_onchain_token_info_extension_binding_still_overwrites() {
        // An extension binding takes the place of whatever the row holds,
        // whole.
        //
        // (Round 2, T3: `token_with_metadata()` is a row whose fields a
        // LABEL wrote and that holds no binding. That is not a stored row's
        // state: a stored row is the chain's, and a label is joined when it
        // is read. This test and the others that hand the merge such a row,
        // here and in `label_import.rs`, hold the merge and its report on
        // that hand-made state.)
        let type_hash = vec![0xAC; 32];
        let map = onchain_map(
            &type_hash,
            crate::sync::token_helpers::OnchainInfoBinding::XudtExtension,
        );

        let mut labelled = token_with_metadata();
        apply_onchain_token_info(&type_hash, &mut labelled, map.get(&type_hash));
        assert_eq!(labelled.name.as_deref(), Some("OnChain"));
        assert_eq!(labelled.symbol.as_deref(), Some("OC"));
        assert_eq!(labelled.decimals, Some(8));
    }

    #[test]
    fn test_cooccurrence_binding_reports_metadata_it_is_forbidden_to_write() {
        // A co-occurrence that states other values than the row holds
        // writes nothing (the row keeps its binding) and is reported: a
        // disagreement dropped in silence is seen by nobody. (The test began
        // as the regression of a row a curated label had written, which won
        // over the token's own Unique Cell unseen: how the wrong RGB++
        // symbol survived until a human noticed it in the UI. No row holds a
        // label any more.)
        //
        // (Re-pinned in lane "token metadata one rule", sentence 1: the row
        // was one a label had written, with no binding, and the test pinned
        // that a co-occurrence filled gaps only. No store holds that row, and
        // a co-occurrence is taken whole by a row without a binding. The row
        // is now one the chain bound, by an extension, to the same values:
        // the co-occurrence that disagrees is still reported and still
        // writes nothing, which is what the test holds.)
        let type_hash = vec![0xAD; 32];
        let map = onchain_map(
            &type_hash,
            crate::sync::token_helpers::OnchainInfoBinding::IssuanceCooccurrence,
        );

        let mut labelled =
            token_bound_by(crate::sync::token_helpers::OnchainInfoBinding::XudtExtension);
        let (_, logs) = crate::label_import::test_log_capture::capture_warnings(|| {
            apply_onchain_token_info(&type_hash, &mut labelled, map.get(&type_hash));
        });

        assert!(
            logs.contains(&hex::encode(&type_hash)),
            "the contradicted token must be identified: {logs}"
        );
        assert!(
            logs.contains("LBL") && logs.contains("OC"),
            "both the stored and the on-chain value must be shown: {logs}"
        );
        // Precedence is unchanged: the heuristic binding still must not
        // overwrite already-known metadata.
        assert_eq!(labelled.name.as_deref(), Some("Labelled"));
        assert_eq!(labelled.symbol.as_deref(), Some("LBL"));
        assert_eq!(labelled.decimals, Some(4));
    }

    #[test]
    fn test_extension_binding_reports_the_label_it_overwrites() {
        let type_hash = vec![0xAE; 32];
        let map = onchain_map(
            &type_hash,
            crate::sync::token_helpers::OnchainInfoBinding::XudtExtension,
        );

        let mut labelled = token_with_metadata();
        let (_, logs) = crate::label_import::test_log_capture::capture_warnings(|| {
            apply_onchain_token_info(&type_hash, &mut labelled, map.get(&type_hash));
        });

        assert!(
            logs.contains(&hex::encode(&type_hash)),
            "the contradicted token must be identified: {logs}"
        );
    }

    #[test]
    fn test_agreeing_onchain_info_is_not_reported() {
        let type_hash = vec![0xAF; 32];
        let map = onchain_map(
            &type_hash,
            crate::sync::token_helpers::OnchainInfoBinding::IssuanceCooccurrence,
        );

        let mut agreeing = TokenInfo {
            name: Some("OnChain".to_string()),
            symbol: Some("OC".to_string()),
            decimals: Some(8),
            ..token_with_metadata()
        };
        let (_, logs) = crate::label_import::test_log_capture::capture_warnings(|| {
            apply_onchain_token_info(&type_hash, &mut agreeing, map.get(&type_hash));
        });
        assert!(logs.is_empty(), "agreement must be silent: {logs}");
    }

    #[test]
    fn test_empty_onchain_strings_assert_nothing_and_are_not_reported() {
        // A Unique Cell may carry an empty name/symbol. An empty field
        // asserts nothing, so the divergence check reports no conflict
        // against it.
        //
        // (Re-pinned in lane "token metadata one rule", sentence 1: the rule
        // changed by the owner's word. The write path skipped an empty name
        // or symbol of an extension binding and the row kept what it held;
        // the binding is now the row's, whole, so the name and the symbol
        // it leaves empty are empty in the row. The report is as it was.)
        let type_hash = vec![0xB0; 32];
        let mut map = onchain_map(
            &type_hash,
            crate::sync::token_helpers::OnchainInfoBinding::XudtExtension,
        );
        let entry = map.get_mut(&type_hash).unwrap();
        entry.info.name = String::new();
        entry.info.symbol = String::new();
        entry.info.decimal = 4;

        let mut labelled = token_with_metadata();
        let (_, logs) = crate::label_import::test_log_capture::capture_warnings(|| {
            apply_onchain_token_info(&type_hash, &mut labelled, map.get(&type_hash));
        });
        assert!(logs.is_empty(), "empty chain fields assert nothing: {logs}");
        assert_eq!(
            (
                labelled.name.as_deref(),
                labelled.symbol.as_deref(),
                labelled.decimals
            ),
            (None, None, Some(4)),
            "the extension binding, whole: its empty name and symbol are the row's"
        );
        assert_eq!(
            labelled.metadata_source,
            Some(ckbadger_store::types::TokenMetadataSource::Chain)
        );
    }
}
