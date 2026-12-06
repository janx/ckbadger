use crate::parser::registry::Network;
use std::collections::HashMap;

use anyhow::{anyhow, bail, Context, Result};
use ckbadger_common::TokenBalance;
use ckbadger_store::keys;
use ckbadger_store::{
    CkbadgerStore, TokenDailyDelta, TokenInfo, CF_ADDR_TOKENS_BY_BALANCE, CF_STATS_TOKEN,
    CF_TOKENS, CF_TOKEN_HOLDERS, CF_TOKEN_HOLDERS_BY_BALANCE,
};
use rocksdb::IteratorMode;
use rustc_hash::FxHashMap;

use super::{BulkReducer, ReducerContext};
use crate::parser::{ParsedUdtCell, UdtParser};
use crate::rpc::BlockResponseWithCycles;
use crate::sync::bulk_build::binary_facts::build_bulk_facts_arena_from_rpc_blocks;
use crate::sync::bulk_build::facts::{
    lost_udt_cell_amount, CellFacts, CellLocator, CellProtocolFacts, CellSemanticTag,
    ResolvedInputFacts, ResolvedTxFacts,
};
use crate::sync::bulk_build::interner::IdentityInterner;
use crate::sync::bulk_build::materialize::{MaterializedRow, Materializer};
use crate::sync::bulk_build::sequencer::BulkSequencer;
use crate::sync::types::InternId;

#[derive(Debug)]
pub(crate) struct TokenOwner {
    /// The network whose registered pairs say which lock is Omnilock and
    /// which type is the Unique Cell (no default: a silent network would be
    /// a fallback).
    network: crate::parser::registry::Network,
    tokens: FxHashMap<Vec<u8>, TokenAccum>,
    /// `TOKEN_DAILY` capacity/knowledge history by token type hash, then by
    /// UTC+8 date. Kept apart from `tokens` because its membership differs:
    /// every sUDT/xUDT-typed cell counts here (the live rule,
    /// `pipeline::token_daily_member`), while holders, supply, transfers and
    /// the token row need a u128 amount.
    daily_deltas: FxHashMap<Vec<u8>, FxHashMap<u32, TokenDailyDelta>>,
    /// On-chain max-supply claims (Omnilock supply-info cells, extension-bound
    /// Unique Cells): the first claim per token, as live keeps it.
    /// Every max-supply claim of the run per token, in chain order
    /// (block, transaction, output); the rule
    /// (`token_helpers::token_max_supply_claim`) picks the token's at finalize.
    max_supply_observations: FxHashMap<Vec<u8>, crate::sync::token_helpers::MaxSupplyClaims>,
    /// The current transaction's Unique Cell candidates
    /// (`token_helpers::unique_cell_candidate`), in output order: type args,
    /// type code hash, hash type, output index, info. An extension binds
    /// only within the creating transaction, as live binds it, and only the
    /// Unique Cell by its pair (`token_helpers::bound_unique_cell`). Cleared
    /// and reused per transaction.
    tx_unique_infos: Vec<(
        InternId,
        InternId,
        i16,
        u32,
        crate::sync::token_helpers::UniqueTokenInfo,
    )>,
    /// The output indexes of the current transaction's Unique Cells that an
    /// extension of the transaction names: each is its token's and names no
    /// other, so the co-occurrence inference does not read it
    /// (`token_helpers::issuance_cooccurrence`). Cleared with
    /// `tx_unique_infos`: only a transaction with a candidate can fill it.
    tx_named_unique_outputs: Vec<u32>,
    /// A token's one binding (keyed by token type hash) with the block of
    /// the transaction that made it: the last extension binding, else the
    /// first co-occurrence (`token_helpers`' rule, which the live path
    /// applies over a batch's bindings, `OnchainTokenInfoTimeline::winner_through`).
    /// The block is kept because a binding counts only from the token's
    /// first block: an extension binding made before the token's first cell
    /// with an amount is kept here until that block is known, and is then
    /// not the token's (a co-occurrence takes its place, and the snapshot
    /// row does not take it). Checked where a binding is made and at the
    /// end of the run, never per cell.
    token_onchain_info: FxHashMap<Vec<u8>, (i64, crate::sync::token_helpers::OnchainTokenInfo)>,
    /// One transaction's `TOKEN_DAILY` contribution per token, folded here
    /// before the single `daily_deltas` update per (token, day). Cleared and
    /// reused by every `apply_tx`: a transaction allocates nothing for it.
    daily_tx_scratch: Vec<(InternId, TokenDailyDelta)>,
    /// One token's transfer records of the current transaction (reused).
    daily_tx_records: Vec<ckbadger_store::TokenTransferFact>,
    /// Test-only: how many times `apply_tx` reached into `daily_deltas` for
    /// each `(token, day)`.
    #[cfg(test)]
    daily_map_updates: FxHashMap<(Vec<u8>, u32), u32>,
}

impl TokenOwner {
    /// The token owner of one network's bulk build.
    pub(crate) fn new(network: crate::parser::registry::Network) -> Self {
        Self {
            network,
            tokens: Default::default(),
            daily_deltas: Default::default(),
            max_supply_observations: Default::default(),
            tx_unique_infos: Default::default(),
            tx_named_unique_outputs: Default::default(),
            token_onchain_info: Default::default(),
            daily_tx_scratch: Default::default(),
            daily_tx_records: Default::default(),
            #[cfg(test)]
            daily_map_updates: Default::default(),
        }
    }
}

impl TokenOwner {
    #[cfg(test)]
    fn note_daily_map_update(&mut self, type_hash: &[u8], date: u32) {
        *self
            .daily_map_updates
            .entry((type_hash.to_vec(), date))
            .or_default() += 1;
    }

    pub(crate) fn estimated_bytes(&self) -> u64 {
        crate::sync::bulk_build::accounting::hash_map_bytes(&self.tokens, |type_hash, token| {
            crate::sync::bulk_build::accounting::bytes_vec_bytes(type_hash)
                + token.estimated_bytes()
        }) + crate::sync::bulk_build::accounting::hash_map_bytes(
            &self.daily_deltas,
            |type_hash, daily| {
                crate::sync::bulk_build::accounting::bytes_vec_bytes(type_hash)
                    + crate::sync::bulk_build::accounting::hash_map_serialized_bytes(daily)
            },
        ) + crate::sync::bulk_build::accounting::hash_map_bytes(
            &self.max_supply_observations,
            |k, claims| {
                crate::sync::bulk_build::accounting::bytes_vec_bytes(k)
                    + (claims.capacity()
                        * std::mem::size_of::<crate::sync::token_helpers::MaxSupplyObservation>())
                        as u64
            },
        ) + crate::sync::bulk_build::accounting::hash_map_bytes(
            &self.token_onchain_info,
            |k, (_, v)| {
                crate::sync::bulk_build::accounting::bytes_vec_bytes(k)
                    + 1
                    + v.info.name.len() as u64
                    + v.info.symbol.len() as u64
                    + 18
                    + std::mem::size_of::<i64>() as u64
            },
        )
    }

    /// Record one claim on the run's claims of its token, at its place.
    fn record_max_supply_claim(
        &mut self,
        token_type_hash: &[u8],
        max_supply: u128,
        claimant: crate::sync::token_helpers::MaxSupplyClaimant,
        tx: &ResolvedTxFacts<'_>,
        cell: &CellFacts,
    ) {
        let claim = crate::sync::token_helpers::MaxSupplyObservation {
            max_supply,
            block_number: tx.block_number,
            tx_index: tx.tx_index,
            output_index: cell.outpoint.index,
            claimant,
        };
        let claims = self
            .max_supply_observations
            .entry(token_type_hash.to_vec())
            .or_default();
        // Once the token exists, a claim the rule can never pick is not kept
        // (an Omnilock supply-info cell is claimed again by every mint): one
        // the rule refuses alone (not the token's), or one after the claim
        // the rule already picks.
        if let Some(token) = self.tokens.get(token_type_hash) {
            let picks = |claims: &[crate::sync::token_helpers::MaxSupplyObservation]| {
                crate::sync::token_helpers::token_max_supply_claim(
                    claims,
                    &token.type_args,
                    token.first_seen_block,
                    i64::MAX,
                )
            };
            if picks(std::slice::from_ref(&claim)).is_none()
                || picks(claims).is_some_and(|first| first.place() < claim.place())
            {
                return;
            }
        }
        crate::sync::token_helpers::insert_max_supply_claim(claims, claim);
    }

    fn observe_max_supply_from_output(
        &mut self,
        cell: &CellFacts,
        tx: &ResolvedTxFacts<'_>,
        ctx: &ReducerContext<'_>,
    ) {
        let lock_code_hash = ctx.resolve_identity(cell.lock_code_hash_id);
        if !crate::sync::token_helpers::is_omnilock(
            self.network,
            lock_code_hash,
            cell.lock_hash_type,
        ) {
            return;
        }
        let lock_args = ctx.resolve_identity(cell.lock_args_id);
        let Some(supply_info_type_hash) =
            crate::sync::token_helpers::extract_omnilock_supply_info_type_hash(lock_args)
        else {
            return;
        };
        let Some(type_hash_id) = cell.type_script_hash_id else {
            return;
        };
        let type_hash = ctx.resolve_identity(type_hash_id);
        if type_hash != supply_info_type_hash {
            return;
        }
        let Some((max_supply, token_type_hash)) =
            crate::sync::token_helpers::parse_omnilock_supply_info_cell_data(&cell.data)
        else {
            return;
        };
        // Every claim is kept; the rule picks the token's at finalize.
        let claimant = crate::sync::token_helpers::supply_omnilock_claimant(
            ctx.resolve_identity(cell.lock_script_hash_id),
        );
        self.record_max_supply_claim(&token_type_hash, max_supply, claimant, tx, cell);
    }

    fn observe_unique_cell_from_output(&mut self, cell: &CellFacts, ctx: &ReducerContext<'_>) {
        let Some(type_args_id) = cell.type_args_id else {
            return;
        };
        let Some(info) = crate::sync::token_helpers::unique_cell_candidate(
            ctx.resolve_identity(type_args_id),
            &cell.data,
        ) else {
            return;
        };
        // A typed cell's facts carry its code hash and hash type with its
        // args (one script); they are kept for the pair the extension rule
        // reads, with no lookup here.
        let (Some(type_code_hash_id), Some(type_hash_type)) =
            (cell.type_code_hash_id, cell.type_hash_type)
        else {
            return;
        };
        self.tx_unique_infos.push((
            type_args_id,
            type_code_hash_id,
            type_hash_type,
            cell.outpoint.index,
            info,
        ));
    }

    /// The extension binding, by the live rule
    /// (`token_helpers::collect_token_onchain_info`): an xUDT output whose
    /// extension scripts (facts-time `XudtExtensions`, args or witness mode)
    /// name a Unique Cell created by the SAME transaction binds that cell's
    /// info, displacing any co-occurrence binding; the bound cell's total
    /// supply is a max-supply claim
    /// (`token_helpers::collect_token_max_supply_observations`).
    fn resolve_unique_cell_for_xudt(
        &mut self,
        cell: &CellFacts,
        tx: &ResolvedTxFacts<'_>,
        ctx: &ReducerContext<'_>,
    ) {
        let Some(CellProtocolFacts::XudtExtensions(extension_args)) = &cell.protocol_facts else {
            return;
        };
        let Some(type_hash_id) = cell.type_script_hash_id else {
            return;
        };
        let token_type_hash = ctx.resolve_identity(type_hash_id);

        for args in extension_args {
            if args.len() != crate::sync::token_helpers::UNIQUE_TYPE_ARGS_LEN {
                continue;
            }
            // The extension rule (`token_helpers::bound_unique_cell`, live's
            // too): the last Unique Cell by its pair with these args.
            let Some((named_output, info)) = crate::sync::token_helpers::bound_unique_cell(
                self.network,
                self.tx_unique_infos.iter(),
                args.as_slice(),
                |(args_id, ..)| ctx.resolve_identity(*args_id),
                |(_, code_hash_id, hash_type, ..)| {
                    (ctx.resolve_identity(*code_hash_id), *hash_type)
                },
            )
            .map(|(.., output_index, info)| (*output_index, info.clone())) else {
                continue;
            };
            // The named cell is this token's: the co-occurrence inference
            // of this transaction does not read it.
            self.tx_named_unique_outputs.push(named_output);
            if let Some(total_supply) = info.total_supply {
                let token_type_hash = token_type_hash.to_vec();
                self.record_max_supply_claim(
                    &token_type_hash,
                    total_supply,
                    crate::sync::token_helpers::MaxSupplyClaimant::TokenExtension,
                    tx,
                    cell,
                );
            }
            // The last extension binding takes the place of any binding
            // before it. Whether it counts (its block against the token's
            // first block) is asked where it is read.
            self.token_onchain_info.insert(
                token_type_hash.to_vec(),
                (
                    tx.block_number,
                    crate::sync::token_helpers::OnchainTokenInfo {
                        info,
                        binding: crate::sync::token_helpers::OnchainInfoBinding::XudtExtension,
                    },
                ),
            );
        }
    }

    /// Same-tx issuance co-occurrence binding (RGB++-style issuance:
    /// `[unique info cell, xudt cells…]` with plain owner-hash xUDT args, so
    /// the extension path cannot see the association).
    ///
    /// Safety rules (`token_helpers::issuance_cooccurrence`, the one
    /// decision of both paths): the tx must contain at least one output
    /// typed with the deployed Unique Cell type script that no extension of
    /// the tx names (a named one is its token's, `tx_named_unique_outputs`),
    /// all parseable ones of those must agree on exactly one info, and the
    /// tx must mint exactly one xUDT type (an amount-carrying xUDT output
    /// whose type is absent from the resolved inputs). A co-occurrence is
    /// the token's binding only where the token
    /// has none that counts: it never displaces a binding made at or after
    /// the token's first block, and it takes the place of an extension
    /// binding made before it (which is not the token's).
    fn resolve_unique_info_by_issuance_cooccurrence(
        &mut self,
        tx: &ResolvedTxFacts<'_>,
        ctx: &ReducerContext<'_>,
    ) -> Result<()> {
        // The decision is `token_helpers::issuance_cooccurrence`, the one
        // function of both paths; this reads the bulk facts for it.
        let named = &self.tx_named_unique_outputs;
        let Some((minted, unique_info)) = crate::sync::token_helpers::issuance_cooccurrence(
            tx.cells.iter(),
            |cell: &CellFacts| {
                let (type_code_hash_id, type_hash_type) =
                    cell.type_code_hash_id.zip(cell.type_hash_type)?;
                (crate::sync::token_helpers::is_unique_cell(
                    self.network,
                    ctx.resolve_identity(type_code_hash_id),
                    type_hash_type,
                ) && !named.contains(&cell.outpoint.index))
                .then_some(cell.data.as_slice())
            },
            |cell: &CellFacts| {
                if !cell
                    .semantic_tag
                    .udt_standard()
                    .is_some_and(|standard| standard.is_xudt())
                {
                    return None;
                }
                // Which outputs carry an amount. `apply_tx` has read every
                // output of this transaction by the one rule before this
                // runs (`TokenCellView::from_output`), so an output without
                // an amount here is a cell that holds none: a lost amount
                // has stopped the transaction already.
                cell.udt_amount?;
                cell.type_script_hash_id
                    .map(|type_hash_id| ctx.resolve_identity(type_hash_id))
            },
            // Types carried by the resolved inputs veto a "mint" of the
            // same type.
            || {
                tx.resolved_inputs
                    .iter()
                    .filter_map(|input| {
                        input.type_script_hash_id.map(|id| ctx.resolve_identity(id))
                    })
                    .collect()
            },
        ) else {
            return Ok(());
        };

        // The minted token carries an amount in this transaction, so it has
        // its accumulator, and with it its first block.
        let first_block = self
            .tokens
            .get(minted)
            .map(|token| token.first_seen_block)
            .ok_or_else(|| {
                anyhow!(
                    "token minted beside a Unique Cell has no accumulator in bulk reducer: type_hash=0x{} block={} tx=0x{} tx_index={}",
                    hex::encode(minted),
                    tx.block_number,
                    hex::encode(tx.tx_hash),
                    tx.tx_index
                )
            })?;
        let bound = (
            tx.block_number,
            crate::sync::token_helpers::OnchainTokenInfo {
                info: unique_info,
                binding: crate::sync::token_helpers::OnchainInfoBinding::IssuanceCooccurrence,
            },
        );
        match self.token_onchain_info.entry(minted.to_vec()) {
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(bound);
            }
            std::collections::hash_map::Entry::Occupied(mut slot) => {
                // A binding from before the token's first block is not the
                // token's (it can only be an extension binding: a
                // co-occurrence mints an amount of the token). The first
                // co-occurrence that counts takes its place.
                if slot.get().0 < first_block {
                    slot.insert(bound);
                }
            }
        }
        Ok(())
    }
}

impl BulkReducer for TokenOwner {
    fn apply_tx(&mut self, tx: &ResolvedTxFacts<'_>, ctx: &ReducerContext<'_>) -> Result<()> {
        // Capacity history first: every sUDT/xUDT-typed cell, amount or not,
        // and one transaction per token the tx touches (the live parser's
        // `pipeline::add_token_daily_tx` counts the same set). The whole
        // contribution — member cells here, transfer records below — is
        // folded per token on the stack and lands in `daily_deltas` with ONE
        // update per (token, day) at the end of the transaction.
        let date = keys::timestamp_ms_to_date(tx.chain_time_ms);
        let mut daily = std::mem::take(&mut self.daily_tx_scratch);
        daily.clear();
        for input in &tx.resolved_inputs {
            if let Some(id) =
                token_daily_type_id(input.semantic_tag, input.type_script_hash_id, tx, "input")?
            {
                fold_daily_member(
                    &mut daily,
                    id,
                    -i128::from(input.capacity),
                    -i128::from(input.occupied_capacity),
                    -1,
                    ctx,
                    tx,
                )?;
            }
        }
        for cell in tx.cells.iter() {
            if let Some(id) =
                token_daily_type_id(cell.semantic_tag, cell.type_script_hash_id, tx, "output")?
            {
                fold_daily_member(
                    &mut daily,
                    id,
                    i128::from(cell.capacity),
                    i128::from(cell.occupied_capacity),
                    1,
                    ctx,
                    tx,
                )?;
            }
        }

        let input_views = tx
            .resolved_inputs
            .iter()
            .filter_map(|input| TokenCellView::from_input(input, ctx, tx).transpose())
            .collect::<Result<Vec<_>>>()?;
        let output_views = tx
            .cells
            .iter()
            .filter_map(|cell| TokenCellView::from_output(cell, ctx, tx).transpose())
            .collect::<Result<Vec<_>>>()?;

        for view in &input_views {
            let token = self
                .tokens
                .entry(view.type_hash.clone())
                .or_insert_with(|| TokenAccum::from_view(view, tx.block_number));
            token.apply_input(view, tx)?;
        }

        for view in &output_views {
            let token = self
                .tokens
                .entry(view.type_hash.clone())
                .or_insert_with(|| TokenAccum::from_view(view, tx.block_number));
            token.apply_output(view, tx)?;
        }

        let parsed_inputs = input_views
            .iter()
            .map(TokenCellView::to_parsed_udt_cell)
            .collect::<Vec<_>>();
        let parsed_outputs = output_views
            .iter()
            .map(TokenCellView::to_parsed_udt_cell)
            .collect::<Vec<_>>();
        let hour_bucket = tx.chain_time_ms.div_euclid(3_600_000);

        // Collect max_supply observations from omnilock supply info output cells
        for cell in tx.cells.iter() {
            self.observe_max_supply_from_output(cell, tx, ctx);
        }

        // This transaction's Unique Cell outputs, then the extension bindings
        // that name one of them (none without a Unique Cell output).
        if !self.tx_unique_infos.is_empty() {
            self.tx_unique_infos.clear();
            self.tx_named_unique_outputs.clear();
        }
        for cell in tx.cells.iter() {
            self.observe_unique_cell_from_output(cell, ctx);
        }
        if !self.tx_unique_infos.is_empty() {
            for cell in tx.cells.iter() {
                self.resolve_unique_cell_for_xudt(cell, tx, ctx);
            }
        }
        // Same-tx issuance co-occurrence binding (no extension flags)
        self.resolve_unique_info_by_issuance_cooccurrence(tx, ctx)?;

        let transfers = UdtParser::build_transfers_from_cells(&parsed_inputs, &parsed_outputs);
        for transfer in &transfers {
            let token = self
                .tokens
                .get_mut(&transfer.type_script_hash)
                .ok_or_else(|| {
                    anyhow!(
                        "token transfer missing live token accumulator in bulk reducer: type_hash=0x{} block={} tx=0x{} tx_index={}",
                        hex::encode(&transfer.type_script_hash),
                        tx.block_number,
                        hex::encode(tx.tx_hash),
                        tx.tx_index
                    )
                })?;
            token.record_transfer(hour_bucket, &transfer.type_script_hash, tx)?;
        }

        // This transaction's transfer records per token, in record order: the
        // day's transfer-transaction count and supply facts are these same
        // records (the live writer folds the records it persists the same way).
        // A transfer always moves a member cell of its token, so every record
        // belongs to a token already in `daily`.
        let mut records = std::mem::take(&mut self.daily_tx_records);
        let mut folded_records = 0usize;
        for (id, contribution) in daily.iter_mut() {
            let type_hash = ctx.resolve_identity(*id);
            records.clear();
            records.extend(
                transfers
                    .iter()
                    .filter(|transfer| transfer.type_script_hash == type_hash)
                    .map(|transfer| (transfer.is_mint, transfer.is_burn, transfer.amount.clone())),
            );
            if records.is_empty() {
                continue;
            }
            folded_records += records.len();
            contribution.add_transfer_tx(&records).with_context(|| {
                format!(
                    "token daily transfers: type_hash=0x{} tx=0x{}",
                    hex::encode(type_hash),
                    hex::encode(tx.tx_hash)
                )
            })?;
        }
        if folded_records != transfers.len() {
            let orphan = transfers
                .iter()
                .find(|transfer| {
                    !daily
                        .iter()
                        .any(|(id, _)| ctx.resolve_identity(*id) == transfer.type_script_hash)
                })
                .ok_or_else(|| {
                    anyhow!(
                        "token transfer records folded {folded_records} of {} although every record's token is counted: tx=0x{}",
                        transfers.len(),
                        hex::encode(tx.tx_hash)
                    )
                })?;
            bail!(
                "token transfer transaction without its counted token day: type_hash=0x{} date={} tx=0x{}",
                hex::encode(&orphan.type_script_hash),
                date,
                hex::encode(tx.tx_hash)
            );
        }

        // The one map update per (token, day) of this transaction.
        for (id, contribution) in daily.drain(..) {
            let type_hash = ctx.resolve_identity(id);
            #[cfg(test)]
            self.note_daily_map_update(type_hash, date);
            self.daily_deltas
                .entry(type_hash.to_vec())
                .or_default()
                .entry(date)
                .or_default()
                .merge(&contribution)
                .with_context(|| {
                    format!(
                        "token daily: type_hash=0x{} date={} block={} tx=0x{} tx_index={}",
                        hex::encode(type_hash),
                        date,
                        tx.block_number,
                        hex::encode(tx.tx_hash),
                        tx.tx_index
                    )
                })?;
        }
        self.daily_tx_scratch = daily;
        self.daily_tx_records = records;

        Ok(())
    }

    fn flush_sealed(&mut self, materializer: &mut Materializer<'_>) -> Result<()> {
        materializer.stream_sealed_aggregate_rows_bounded(|sink| {
            self.emit_sealed_rows(|row| sink.push(row))
        })
    }

    fn materialize_final(&self, materializer: &mut Materializer<'_>) -> Result<()> {
        materializer.materialize_final_snapshot_bounded(|sink| {
            self.emit_snapshot_rows(|row| sink.push(row))
        })
    }
}

impl TokenOwner {
    pub(crate) fn emit_sealed_rows<F>(&self, mut emit: F) -> Result<()>
    where
        F: FnMut(MaterializedRow) -> Result<()>,
    {
        let mut type_hashes: Vec<&Vec<u8>> = self.tokens.keys().collect();
        type_hashes.sort();

        for type_hash in type_hashes {
            let token = self
                .tokens
                .get(type_hash)
                .expect("sorted token type hash must exist");
            emit(MaterializedRow::new(
                CF_STATS_TOKEN,
                keys::encode_token_transfers_key(type_hash),
                token.transfers_count.to_le_bytes().to_vec(),
            ))?;

            let mut hour_buckets = token.hourly_transfers.iter().collect::<Vec<_>>();
            hour_buckets.sort_by_key(|(hour_bucket, _)| *hour_bucket);
            for (hour_bucket, count) in hour_buckets {
                emit(MaterializedRow::new(
                    CF_STATS_TOKEN,
                    keys::encode_token_hourly_key(type_hash, *hour_bucket),
                    count.to_le_bytes().to_vec(),
                ))?;
            }
        }

        let mut daily_type_hashes: Vec<&Vec<u8>> = self.daily_deltas.keys().collect();
        daily_type_hashes.sort();
        for type_hash in daily_type_hashes {
            let mut daily_dates = self.daily_deltas[type_hash].iter().collect::<Vec<_>>();
            daily_dates.sort_by_key(|(date, _)| *date);
            for (date, delta) in daily_dates {
                // Every recorded day counts at least the transaction that
                // created its entry, so every day is a row — including one
                // whose capacity netted to zero.
                if delta.tx_count == 0 {
                    bail!(
                        "token daily row without a transaction: type_hash=0x{} date={}",
                        hex::encode(type_hash),
                        date
                    );
                }
                emit(MaterializedRow::new(
                    CF_STATS_TOKEN,
                    keys::encode_token_daily_key(type_hash, *date).to_vec(),
                    bincode::serialize(delta)?,
                ))?;
            }
        }

        Ok(())
    }

    #[cfg(test)]
    fn build_sealed_rows(&self) -> Result<Vec<MaterializedRow>> {
        let mut rows = Vec::new();
        self.emit_sealed_rows(|row| {
            rows.push(row);
            Ok(())
        })?;
        Ok(rows)
    }

    pub(crate) fn emit_snapshot_rows<F>(&self, mut emit: F) -> Result<()>
    where
        F: FnMut(MaterializedRow) -> Result<()>,
    {
        let mut type_hashes: Vec<Vec<u8>> = self.tokens.keys().cloned().collect();
        type_hashes.sort();

        // Every row is the chain's, as live sync creates it: a curated label
        // is joined when the row is read, never stored in it (resync fix
        // round 2, B).
        for type_hash in &type_hashes {
            let token = self
                .tokens
                .get(type_hash)
                .expect("sorted token type hash must exist");
            let mut info = token.to_info(type_hash.clone());

            // max_supply: the token's claim by the one rule
            // (`token_helpers::token_max_supply_claim`: the first claim in
            // chain order at or after the token's first block;
            // `udt::apply_observed_max_supply`: a claim fills an unknown value).
            if let Some(claim) = self
                .max_supply_observations
                .get(type_hash)
                .and_then(|claims| {
                    crate::sync::token_helpers::token_max_supply_claim(
                        claims,
                        &info.type_args,
                        info.first_seen_block,
                        i64::MAX,
                    )
                })
            {
                crate::db::writer::udt::apply_observed_max_supply(
                    type_hash,
                    &mut info,
                    claim.max_supply,
                    true,
                );
            }

            // Name/symbol/decimals from the token's Unique Cell: the run's
            // one binding of the token, where it counts (made at or after
            // the token's first block, as the live path's
            // `OnchainTokenInfoTimeline::winner_through` asks), merged by
            // the single shared rule so a rebuild from genesis cannot store
            // different metadata than live sync would.
            let first_block = info.first_seen_block;
            crate::db::writer::udt::apply_onchain_token_info(
                type_hash,
                &mut info,
                self.token_onchain_info
                    .get(type_hash)
                    .filter(|(block, _)| *block >= first_block)
                    .map(|(_, bound)| bound),
            );

            emit(MaterializedRow::new(
                CF_TOKENS,
                type_hash.clone(),
                bincode::serialize(&info)?,
            ))?;

            for (lock_hash, balance) in token.holders.iter() {
                if balance.is_zero() {
                    continue;
                }
                emit(MaterializedRow::new(
                    CF_TOKEN_HOLDERS,
                    keys::encode_token_holder_key(type_hash, lock_hash).to_vec(),
                    balance.to_be_bytes().to_vec(),
                ))?;
                emit(MaterializedRow::new(
                    CF_TOKEN_HOLDERS_BY_BALANCE,
                    keys::encode_token_holder_balance_key(type_hash, balance, lock_hash).to_vec(),
                    Vec::new(),
                ))?;
                emit(MaterializedRow::new(
                    CF_ADDR_TOKENS_BY_BALANCE,
                    keys::encode_addr_token_balance_key(lock_hash, balance, type_hash).to_vec(),
                    Vec::new(),
                ))?;
            }
        }

        Ok(())
    }

    #[cfg(test)]
    fn build_snapshot_rows(&self) -> Result<Vec<MaterializedRow>> {
        let mut rows = Vec::new();
        self.emit_snapshot_rows(|row| {
            rows.push(row);
            Ok(())
        })?;
        Ok(rows)
    }

    #[cfg(test)]
    pub(crate) fn build_final_rows(&self) -> Result<super::super::materialize::OwnerFinalRows> {
        Ok(super::super::materialize::OwnerFinalRows {
            sealed_rows: self.build_sealed_rows()?,
            snapshot_rows: self.build_snapshot_rows()?,
        })
    }
}

#[derive(Debug, Clone)]
struct TokenAccum {
    type_code_hash: Vec<u8>,
    hash_type: u8,
    type_args: Vec<u8>,
    standard: &'static str,
    first_seen_block: i64,
    holders: FxHashMap<Vec<u8>, TokenBalance>,
    transfers_count: i64,
    hourly_transfers: FxHashMap<i64, i64>,
}

impl TokenAccum {
    fn estimated_bytes(&self) -> u64 {
        std::mem::size_of::<Self>() as u64
            + crate::sync::bulk_build::accounting::bytes_vec_bytes(&self.type_code_hash)
            + crate::sync::bulk_build::accounting::bytes_vec_bytes(&self.type_args)
            + self.standard.len() as u64
            + crate::sync::bulk_build::accounting::hash_map_bytes(
                &self.holders,
                |lock_hash, amount| {
                    crate::sync::bulk_build::accounting::bytes_vec_bytes(lock_hash)
                        + std::mem::size_of_val(amount) as u64
                },
            )
            + crate::sync::bulk_build::accounting::hash_map_serialized_bytes(&self.hourly_transfers)
    }

    fn from_view(view: &TokenCellView, first_seen_block: i64) -> Self {
        Self {
            type_code_hash: view.type_code_hash.clone(),
            hash_type: view.type_hash_type,
            type_args: view.type_args.clone(),
            standard: view.standard.as_str(),
            first_seen_block,
            holders: FxHashMap::default(),
            transfers_count: 0,
            hourly_transfers: FxHashMap::default(),
        }
    }

    fn apply_input(&mut self, view: &TokenCellView, tx: &ResolvedTxFacts<'_>) -> Result<()> {
        self.ensure_metadata(view, tx)?;
        let current = self
            .holders
            .get(&view.lock_hash)
            .cloned()
            .unwrap_or_else(TokenBalance::zero);
        let next = checked_sub_balance(
            &current,
            &TokenBalance::from(view.amount),
            "token holder balance",
            &view.type_hash,
            tx,
        )?;
        if next.is_zero() {
            self.holders.remove(&view.lock_hash);
        } else {
            self.holders.insert(view.lock_hash.clone(), next);
        }
        Ok(())
    }

    fn apply_output(&mut self, view: &TokenCellView, tx: &ResolvedTxFacts<'_>) -> Result<()> {
        self.ensure_metadata(view, tx)?;
        if tx.block_number < self.first_seen_block {
            self.first_seen_block = tx.block_number;
        }
        let current = self
            .holders
            .get(&view.lock_hash)
            .cloned()
            .unwrap_or_else(TokenBalance::zero);
        let next = checked_add_balance(
            &current,
            &TokenBalance::from(view.amount),
            "token holder balance",
            &view.type_hash,
            tx,
        )?;
        self.holders.insert(view.lock_hash.clone(), next);
        Ok(())
    }

    fn record_transfer(
        &mut self,
        hour_bucket: i64,
        type_hash: &[u8],
        tx: &ResolvedTxFacts<'_>,
    ) -> Result<()> {
        self.transfers_count = checked_next_i64(
            self.transfers_count,
            1,
            "token transfers_count",
            type_hash,
            tx,
        )?;

        let current_hourly = *self.hourly_transfers.get(&hour_bucket).unwrap_or(&0);
        let next_hourly =
            checked_next_i64(current_hourly, 1, "token hourly transfers", type_hash, tx)?;
        self.hourly_transfers.insert(hour_bucket, next_hourly);
        Ok(())
    }

    fn ensure_metadata(&self, view: &TokenCellView, tx: &ResolvedTxFacts<'_>) -> Result<()> {
        if self.type_code_hash != view.type_code_hash
            || self.hash_type != view.type_hash_type
            || self.type_args != view.type_args
            || self.standard != view.standard.as_str()
        {
            bail!(
                "token reducer metadata mismatch: type_hash=0x{}, block={}, tx=0x{}, tx_index={}",
                hex::encode(&view.type_hash),
                tx.block_number,
                hex::encode(tx.tx_hash),
                tx.tx_index
            );
        }
        Ok(())
    }

    /// The token's row: the row its first cell with an amount gave it (the
    /// one statement of both sync paths, `token_row_from_first_cell`), with
    /// the transfers the build counted.
    fn to_info(&self, _type_hash: Vec<u8>) -> TokenInfo {
        TokenInfo {
            transfers_count: self.transfers_count,
            ..crate::db::writer::udt::token_row_from_first_cell(
                &self.type_code_hash,
                self.hash_type,
                &self.type_args,
                self.standard,
                self.first_seen_block,
            )
        }
    }
}

/// The token owner's name in the error of a UDT cell whose amount is lost
/// ([`lost_udt_cell_amount`]).
const TOKEN_OWNER: &str = "bulk token owner";

#[derive(Debug, Clone)]
struct TokenCellView {
    type_hash: Vec<u8>,
    type_code_hash: Vec<u8>,
    type_hash_type: u8,
    type_args: Vec<u8>,
    lock_hash: Vec<u8>,
    amount: u128,
    /// The cell's token standard, from its tag (`CellSemanticTag::udt_standard`,
    /// the one classification of the cell's pair on the store's network).
    standard: crate::parser::UdtStandard,
}

impl TokenCellView {
    /// The view of a created cell that holds an amount of a token; `None`
    /// for any other cell. See [`Self::from_input`].
    fn from_output(
        cell: &CellFacts,
        ctx: &ReducerContext<'_>,
        tx: &ResolvedTxFacts<'_>,
    ) -> Result<Option<Self>> {
        let Some(standard) = cell.semantic_tag.udt_standard() else {
            return Ok(None);
        };
        let location = CellLocator::output(&cell.outpoint);
        let Some(amount) =
            UdtParser::recorded_amount(cell.udt_amount, cell.data_size).map_err(|lost| {
                lost_udt_cell_amount(TOKEN_OWNER, lost, cell.data_size, tx, location)
            })?
        else {
            return Ok(None);
        };
        Self::from_parts(
            standard,
            amount,
            cell.type_script_hash_id,
            cell.type_code_hash_id,
            cell.type_hash_type,
            cell.type_args_id,
            cell.lock_script_hash_id,
            ctx,
            tx,
            location,
        )
        .map(Some)
    }

    /// The view of a consumed cell that holds an amount of a token; `None`
    /// for any other cell.
    ///
    /// A cell is a token's by its tag (`CellSemanticTag::udt_standard`), and
    /// its amount is read by the one rule (`UdtParser::recorded_amount`) from
    /// what its facts carry. A UDT-tagged cell whose data is shorter than an
    /// amount holds none (an owner-mode cell, for one: the type script admits
    /// it): it is no holder and moves no supply, and has no view. Its
    /// capacity still belongs to the token's history, which `apply_tx`
    /// records for every UDT-tagged cell before building these views. A
    /// UDT-tagged cell whose amount is lost stops the build
    /// ([`lost_udt_cell_amount`]).
    fn from_input(
        input: &ResolvedInputFacts,
        ctx: &ReducerContext<'_>,
        tx: &ResolvedTxFacts<'_>,
    ) -> Result<Option<Self>> {
        let Some(standard) = input.semantic_tag.udt_standard() else {
            return Ok(None);
        };
        let location = CellLocator::input(&input.outpoint);
        let Some(amount) =
            UdtParser::recorded_amount(input.udt_amount, input.data_size).map_err(|lost| {
                lost_udt_cell_amount(TOKEN_OWNER, lost, input.data_size, tx, location)
            })?
        else {
            return Ok(None);
        };
        Self::from_parts(
            standard,
            amount,
            input.type_script_hash_id,
            input.type_code_hash_id,
            input.type_hash_type,
            input.type_args_id,
            input.lock_script_hash_id,
            ctx,
            tx,
            location,
        )
        .map(Some)
    }

    /// The view of a cell of `standard` that holds `amount`, from its type
    /// script's parts.
    #[allow(clippy::too_many_arguments)]
    fn from_parts(
        standard: crate::parser::UdtStandard,
        amount: u128,
        type_script_hash_id: Option<crate::sync::types::InternId>,
        type_code_hash_id: Option<crate::sync::types::InternId>,
        type_hash_type: Option<i16>,
        type_args_id: Option<crate::sync::types::InternId>,
        lock_script_hash_id: crate::sync::types::InternId,
        ctx: &ReducerContext<'_>,
        tx: &ResolvedTxFacts<'_>,
        location: CellLocator<'_>,
    ) -> Result<Self> {
        let type_hash = ctx
            .resolve_identity(type_script_hash_id.ok_or_else(|| {
                anyhow!(
                    "missing type_script_hash_id for UDT cell: block={}, tx=0x{}, tx_index={}, {}",
                    tx.block_number,
                    hex::encode(tx.tx_hash),
                    tx.tx_index,
                    location
                )
            })?)
            .to_vec();
        let type_code_hash = ctx
            .resolve_identity(type_code_hash_id.ok_or_else(|| {
                anyhow!(
                    "missing type_code_hash_id for UDT cell: block={}, tx=0x{}, tx_index={}, {}",
                    tx.block_number,
                    hex::encode(tx.tx_hash),
                    tx.tx_index,
                    location
                )
            })?)
            .to_vec();
        let type_hash_type = type_hash_type.ok_or_else(|| {
            anyhow!(
                "missing type_hash_type for UDT cell: block={}, tx=0x{}, tx_index={}, {}",
                tx.block_number,
                hex::encode(tx.tx_hash),
                tx.tx_index,
                location
            )
        })?;
        let type_args = ctx
            .resolve_identity(type_args_id.ok_or_else(|| {
                anyhow!(
                    "missing type_args_id for UDT cell: block={}, tx=0x{}, tx_index={}, {}",
                    tx.block_number,
                    hex::encode(tx.tx_hash),
                    tx.tx_index,
                    location
                )
            })?)
            .to_vec();
        let lock_hash = ctx.resolve_identity(lock_script_hash_id).to_vec();
        let type_hash_type = u8::try_from(type_hash_type).map_err(|_| {
            anyhow!(
                "UDT cell type_hash_type out of u8 range: type_hash=0x{}, hash_type={}, block={}, tx=0x{}, tx_index={}, {}",
                hex::encode(&type_hash),
                type_hash_type,
                tx.block_number,
                hex::encode(tx.tx_hash),
                tx.tx_index,
                location
            )
        })?;

        Ok(Self {
            type_hash,
            type_code_hash,
            type_hash_type,
            type_args,
            lock_hash,
            amount,
            standard,
        })
    }

    /// The view as the token helpers read a cell, its standard the tag's (no
    /// second registry lookup).
    fn to_parsed_udt_cell(&self) -> ParsedUdtCell {
        ParsedUdtCell {
            type_script_hash: self.type_hash.clone(),
            type_code_hash: self.type_code_hash.clone(),
            type_hash_type: i16::from(self.type_hash_type),
            type_args: self.type_args.clone(),
            lock_script_hash: self.lock_hash.clone(),
            amount: self.amount,
            standard: self.standard.clone(),
        }
    }
}

/// The token a cell's capacity history belongs to: its type script hash when
/// the cell is a UDT cell (a tag with a standard, `CellSemanticTag::udt_standard`:
/// sUDT, xUDT or xUDT-compatible, derived from the same
/// `UdtParser::is_udt_code_hash_bytes` test as the live rule
/// `pipeline::token_daily_member`), whether or not its data holds an amount.
fn token_daily_type_id(
    semantic_tag: CellSemanticTag,
    type_script_hash_id: Option<InternId>,
    tx: &ResolvedTxFacts<'_>,
    side: &str,
) -> Result<Option<InternId>> {
    if semantic_tag.udt_standard().is_none() {
        return Ok(None);
    }
    type_script_hash_id.map(Some).ok_or_else(|| {
        anyhow!(
            "{:?}-tagged {} cell has no type script hash: block={}, tx=0x{}, tx_index={}",
            semantic_tag,
            side,
            tx.block_number,
            hex::encode(tx.tx_hash),
            tx.tx_index
        )
    })
}

/// Fold one member cell into its token's entry of the transaction's
/// `TOKEN_DAILY` contribution: its signed capacity and occupied capacity, and
/// `live_cells_delta` (`+1` created, `-1` consumed) — the same per-cell facts
/// the live parser folds through `pipeline::add_token_daily_tx`. A token's
/// first member cell opens its entry with the transaction's one `tx_count`.
/// Tokens are matched by type script hash bytes; a transaction touches a
/// handful of tokens, so the scan is over a few entries.
fn fold_daily_member(
    daily: &mut Vec<(InternId, TokenDailyDelta)>,
    type_hash_id: InternId,
    owned_capacity_delta: i128,
    owned_knowledge_delta: i128,
    live_cells_delta: i64,
    ctx: &ReducerContext<'_>,
    tx: &ResolvedTxFacts<'_>,
) -> Result<()> {
    let type_hash = ctx.resolve_identity(type_hash_id);
    let position = match daily
        .iter()
        .position(|(seen, _)| ctx.resolve_identity(*seen) == type_hash)
    {
        Some(position) => position,
        None => {
            daily.push((
                type_hash_id,
                TokenDailyDelta {
                    tx_count: 1,
                    ..Default::default()
                },
            ));
            daily.len() - 1
        }
    };
    let entry = &mut daily[position].1;
    entry.owned_capacity_delta = checked_signed_i128(
        entry.owned_capacity_delta,
        owned_capacity_delta,
        "token daily owned_capacity_delta",
        type_hash,
        tx,
    )?;
    entry.owned_knowledge_delta = checked_signed_i128(
        entry.owned_knowledge_delta,
        owned_knowledge_delta,
        "token daily owned_knowledge_delta",
        type_hash,
        tx,
    )?;
    entry.live_cells_delta = entry
        .live_cells_delta
        .checked_add(live_cells_delta)
        .ok_or_else(|| {
            anyhow!(
                "token daily live_cells_delta overflow: type_hash=0x{} block={} tx=0x{} tx_index={}",
                hex::encode(type_hash),
                tx.block_number,
                hex::encode(tx.tx_hash),
                tx.tx_index
            )
        })?;
    Ok(())
}

fn checked_add_balance(
    current: &TokenBalance,
    amount: &TokenBalance,
    metric: &str,
    type_hash: &[u8],
    tx: &ResolvedTxFacts<'_>,
) -> Result<TokenBalance> {
    current.checked_add(amount).ok_or_else(|| {
        anyhow!(
            "{} overflow: type_hash=0x{}, current={}, amount={}, block={}, tx=0x{}, tx_index={}",
            metric,
            hex::encode(type_hash),
            current,
            amount,
            tx.block_number,
            hex::encode(tx.tx_hash),
            tx.tx_index
        )
    })
}

fn checked_sub_balance(
    current: &TokenBalance,
    amount: &TokenBalance,
    metric: &str,
    type_hash: &[u8],
    tx: &ResolvedTxFacts<'_>,
) -> Result<TokenBalance> {
    current.checked_sub(amount).ok_or_else(|| {
        anyhow!(
            "{} underflow: type_hash=0x{}, current={}, amount={}, block={}, tx=0x{}, tx_index={}",
            metric,
            hex::encode(type_hash),
            current,
            amount,
            tx.block_number,
            hex::encode(tx.tx_hash),
            tx.tx_index
        )
    })
}

fn checked_next_i64(
    current: i64,
    delta: i64,
    metric: &str,
    type_hash: &[u8],
    tx: &ResolvedTxFacts<'_>,
) -> Result<i64> {
    let next = current.checked_add(delta).ok_or_else(|| {
        anyhow!(
            "{} overflow: type_hash=0x{}, current={}, delta={}, block={}, tx=0x{}, tx_index={}",
            metric,
            hex::encode(type_hash),
            current,
            delta,
            tx.block_number,
            hex::encode(tx.tx_hash),
            tx.tx_index
        )
    })?;
    if next < 0 {
        bail!(
            "{} underflow: type_hash=0x{}, current={}, delta={}, next={}, block={}, tx=0x{}, tx_index={}",
            metric,
            hex::encode(type_hash),
            current,
            delta,
            next,
            tx.block_number,
            hex::encode(tx.tx_hash),
            tx.tx_index
        );
    }
    Ok(next)
}

fn checked_signed_i128(
    current: i128,
    delta: i128,
    metric: &str,
    type_hash: &[u8],
    tx: &ResolvedTxFacts<'_>,
) -> Result<i128> {
    current.checked_add(delta).ok_or_else(|| {
        anyhow!(
            "{} overflow: type_hash=0x{}, current={}, delta={}, block={}, tx=0x{}, tx_index={}",
            metric,
            hex::encode(type_hash),
            current,
            delta,
            tx.block_number,
            hex::encode(tx.tx_hash),
            tx.tx_index
        )
    })
}

#[doc(hidden)]
#[derive(Debug, Default, Clone)]
pub struct TokenStateSnapshot {
    pub tokens: HashMap<Vec<u8>, TokenInfo>,
    pub token_holders: HashMap<Vec<u8>, HashMap<Vec<u8>, TokenBalance>>,
    pub addr_tokens: HashMap<Vec<u8>, HashMap<Vec<u8>, TokenBalance>>,
    pub token_transfer_counts: HashMap<Vec<u8>, i64>,
    pub token_hourly_transfers: HashMap<Vec<u8>, HashMap<i64, i64>>,
    pub token_daily_deltas: HashMap<Vec<u8>, HashMap<u32, TokenDailyDelta>>,
}

#[doc(hidden)]
pub(crate) fn materialize_token_state_for_test(
    blocks: &[BlockResponseWithCycles],
) -> Result<TokenStateSnapshot> {
    let interner = IdentityInterner::default();
    let (arena, _) = build_bulk_facts_arena_from_rpc_blocks(blocks, &interner, Network::Mainnet)?;
    let resolved = BulkSequencer::default().resolve(&arena)?;
    let frozen = interner.snapshot_for_reads();
    let ctx = ReducerContext::new(&frozen);
    let mut owner = TokenOwner::new(crate::parser::registry::Network::Mainnet);

    for tx in &resolved {
        owner.apply_tx(tx, &ctx)?;
    }

    let root = super::super::unique_temp_test_dir("bulk-build-token-owner");
    std::fs::create_dir_all(&root)?;
    let domain_path = root.join("domain");
    let append_path = root.join("append-only");
    std::fs::create_dir_all(&domain_path)?;
    std::fs::create_dir_all(&append_path)?;

    let snapshot = {
        let domain_store = CkbadgerStore::open_domain(&domain_path)?;
        let append_store = CkbadgerStore::open_append_only(&append_path)?;
        let mut materializer = Materializer::new(&domain_store, &append_store);
        owner.flush_sealed(&mut materializer)?;
        owner.materialize_final(&mut materializer)?;
        let _ = materializer.finish();

        let tokens = domain_store
            .list_tokens()?
            .into_iter()
            .collect::<HashMap<_, _>>();

        let mut token_holders: HashMap<Vec<u8>, HashMap<Vec<u8>, TokenBalance>> = HashMap::new();
        let mut token_transfer_counts = HashMap::new();
        let mut token_hourly_transfers = HashMap::new();
        let mut token_daily_deltas = HashMap::new();
        for type_hash in tokens.keys() {
            let holders = domain_store
                .list_token_holders(type_hash, usize::MAX)?
                .into_iter()
                .collect::<HashMap<_, _>>();
            token_holders.insert(type_hash.clone(), holders);

            token_transfer_counts.insert(
                type_hash.clone(),
                domain_store.get_token_transfers_count(type_hash)?,
            );

            let prefix = keys::encode_token_hourly_prefix(type_hash);
            let iter = domain_store.prefix_iterator_cf(domain_store.cf_stats_token(), &prefix);
            let mut hourly = HashMap::new();
            for item in iter {
                let (key, value) = item.map_err(|e| {
                    anyhow!(
                        "failed to iterate stats_token hourly rows in token snapshot helper: type_hash=0x{}, error={}",
                        hex::encode(type_hash),
                        e
                    )
                })?;
                if !key.starts_with(prefix.as_slice()) {
                    break;
                }
                if key.len() != 41 {
                    bail!(
                        "invalid token hourly key length in token snapshot helper: type_hash=0x{}, len={}",
                        hex::encode(type_hash),
                        key.len()
                    );
                }
                if value.len() != 8 {
                    bail!(
                        "invalid token hourly value length in token snapshot helper: type_hash=0x{}, len={}",
                        hex::encode(type_hash),
                        value.len()
                    );
                }
                let hour_bucket = i64::from_be_bytes(
                    key[33..41]
                        .try_into()
                        .expect("hour bucket slice length must be 8"),
                );
                let count = i64::from_le_bytes(
                    value[..8]
                        .try_into()
                        .expect("hourly transfer value length must be 8"),
                );
                hourly.insert(hour_bucket, count);
            }
            if !hourly.is_empty() {
                token_hourly_transfers.insert(type_hash.clone(), hourly);
            }

            let daily_deltas = domain_store
                .list_token_daily_deltas(type_hash)?
                .into_iter()
                .collect::<HashMap<_, _>>();
            if !daily_deltas.is_empty() {
                token_daily_deltas.insert(type_hash.clone(), daily_deltas);
            }
        }

        let mut addr_tokens: HashMap<Vec<u8>, HashMap<Vec<u8>, TokenBalance>> = HashMap::new();
        let iter = domain_store.iterator_cf(
            domain_store.cf_addr_tokens_by_balance(),
            IteratorMode::Start,
        );
        for item in iter {
            let (key, value) = item?;
            if !value.is_empty() {
                bail!(
                    "addr_tokens_by_balance value must be empty in token snapshot helper: value_len={}",
                    value.len()
                );
            }
            let (lock_hash, balance, type_hash) = keys::decode_addr_token_balance_key(&key);
            addr_tokens
                .entry(lock_hash)
                .or_default()
                .insert(type_hash, balance);
        }

        TokenStateSnapshot {
            tokens,
            token_holders,
            addr_tokens,
            token_transfer_counts,
            token_hourly_transfers,
            token_daily_deltas,
        }
    };

    let _ = std::fs::remove_dir_all(&root);
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::bulk_build::facts::{CellFacts, OutPointKey, ResolvedInputFacts};
    use crate::sync::types::InternId;

    /// `TokenCellView` names the failing cell's block, tx, tx_index and side +
    /// outpoint exactly as below, for every arm on both sides. The location is
    /// formatted only when an arm fails.
    #[test]
    fn token_cell_view_errors_name_block_tx_and_outpoint() {
        let interner = IdentityInterner::default();
        let type_hash_id = interner.intern_bytes(vec![0xaa; 32]);
        let code_hash_id = interner.intern_bytes(vec![0xbb; 32]);
        let args_id = interner.intern_bytes(vec![0xcc; 20]);
        let lock_id = interner.intern_bytes(vec![0xdd; 32]);
        let frozen = interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);

        let prefix = |field: &str| format!("missing {field} for UDT cell:");
        type Parts = (
            Option<InternId>,
            Option<InternId>,
            Option<i16>,
            Option<InternId>,
        );
        let cases: [(Parts, String); 5] = [
            (
                (None, Some(code_hash_id), Some(1), Some(args_id)),
                prefix("type_script_hash_id"),
            ),
            (
                (Some(type_hash_id), None, Some(1), Some(args_id)),
                prefix("type_code_hash_id"),
            ),
            (
                (Some(type_hash_id), Some(code_hash_id), None, Some(args_id)),
                prefix("type_hash_type"),
            ),
            (
                (Some(type_hash_id), Some(code_hash_id), Some(1), None),
                prefix("type_args_id"),
            ),
            (
                (
                    Some(type_hash_id),
                    Some(code_hash_id),
                    Some(300),
                    Some(args_id),
                ),
                format!(
                    "UDT cell type_hash_type out of u8 range: type_hash=0x{}, hash_type=300,",
                    "aa".repeat(32)
                ),
            ),
        ];

        for ((type_hash, type_code, hash_type, type_args), head) in cases {
            let output = CellFacts {
                outpoint: OutPointKey::new([0xab; 32], 7),
                created_at_block: 500,
                created_by_block_dao_ar: 1,
                capacity: 142_00000000,
                lock_script_hash_id: lock_id,
                lock_code_hash_id: lock_id,
                lock_hash_type: 1,
                lock_args_id: args_id,
                type_script_hash_id: type_hash,
                type_code_hash_id: type_code,
                type_hash_type: hash_type,
                type_args_id: type_args,
                occupied_capacity: 142_00000000,
                data_size: 16,
                data: Vec::new(),
                data_hash: None,
                udt_amount: Some(1000),
                semantic_tag: CellSemanticTag::Sudt,
                dao_state: None,
                protocol_facts: None,
            };
            let input = ResolvedInputFacts {
                outpoint: OutPointKey::new([0xef; 32], 3),
                created_at_block: 400,
                created_by_block_dao_ar: 1,
                capacity: 142_00000000,
                occupied_capacity: 142_00000000,
                data_size: 16,
                data_hash: None,
                udt_amount: Some(1000),
                lock_script_hash_id: lock_id,
                lock_code_hash_id: lock_id,
                lock_hash_type: 1,
                lock_args_id: args_id,
                type_script_hash_id: type_hash,
                type_code_hash_id: type_code,
                type_hash_type: hash_type,
                type_args_id: type_args,
                semantic_tag: CellSemanticTag::Xudt,
                dao_state: None,
                dao_compensation_ars: None,
                protocol_facts: None,
            };
            let tx = ResolvedTxFacts {
                unread: None,
                tx_hash: [0xcd; 32],
                block_number: 500,
                block_hash: [0x01; 32],
                timestamp_ms: 1_700_000_000_000,
                chain_time_ms: 1_700_000_000_000,
                block_dao_ar: 1,
                tx_index: 4,
                dotbit_action: None,
                resolved_inputs: vec![input.clone()],
                cells: vec![output.clone()].into(),
            };

            let output_error =
                TokenCellView::from_output(&output, &ctx, &tx).expect_err("output arm must fail");
            assert_eq!(
                output_error.to_string(),
                format!(
                    "{head} block=500, tx=0x{}, tx_index=4, output outpoint=0x{}:7",
                    "cd".repeat(32),
                    "ab".repeat(32)
                )
            );
            let input_error =
                TokenCellView::from_input(&input, &ctx, &tx).expect_err("input arm must fail");
            assert_eq!(
                input_error.to_string(),
                format!(
                    "{head} block=500, tx=0x{}, tx_index=4, input outpoint=0x{}:3",
                    "cd".repeat(32),
                    "ef".repeat(32)
                )
            );
        }
    }

    #[test]
    fn token_owner_reduces_live_balances_and_removes_empty_holder() {
        let interner = IdentityInterner::default();
        let lock_a = interner.intern_bytes(vec![0xaa; 32]);
        let lock_b = interner.intern_bytes(vec![0xbb; 32]);
        let type_hash_id = interner.intern_bytes(vec![0xcc; 32]);
        let type_code_hash_id =
            interner.intern_bytes(hex::decode(&crate::parser::udt::SUDT_CODE_HASH[2..]).unwrap());
        let type_args_id = interner.intern_bytes(vec![0x12; 32]);
        // Pad interner to cover all InternIds used in test fixtures (up to 99)
        for i in interner.len()..=100 {
            interner.intern_bytes(vec![0xf0, (i >> 8) as u8, i as u8]);
        }
        let frozen = interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);

        let tx0 = ResolvedTxFacts {
            unread: None,
            tx_hash: [0x41; 32],
            block_number: 100,
            block_hash: [0x03; 32],
            timestamp_ms: 1_700_000_000_000,
            chain_time_ms: 1_700_000_000_000,
            block_dao_ar: 1,
            tx_index: 0,
            dotbit_action: None,
            resolved_inputs: Vec::new(),
            cells: vec![CellFacts {
                outpoint: OutPointKey::new([0x41; 32], 0),
                created_at_block: 100,
                created_by_block_dao_ar: 1,
                capacity: 200_00000000,
                lock_script_hash_id: lock_a,
                lock_code_hash_id: InternId::new(99),
                lock_hash_type: 1,
                lock_args_id: InternId::new(98),
                type_script_hash_id: Some(type_hash_id),
                type_code_hash_id: Some(type_code_hash_id),
                type_hash_type: Some(1),
                type_args_id: Some(type_args_id),
                occupied_capacity: 142_00000000,
                data_size: 16,
                data: Vec::new(),
                data_hash: None,
                udt_amount: Some(1000),
                semantic_tag: CellSemanticTag::Sudt,
                dao_state: None,
                protocol_facts: None,
            }]
            .into(),
        };
        let tx1 = ResolvedTxFacts {
            unread: None,
            tx_hash: [0x42; 32],
            block_number: 100,
            block_hash: [0x03; 32],
            timestamp_ms: 1_700_000_000_001,
            chain_time_ms: 1_700_000_000_001,
            block_dao_ar: 1,
            tx_index: 1,
            dotbit_action: None,
            resolved_inputs: vec![ResolvedInputFacts {
                outpoint: OutPointKey::new([0x41; 32], 0),
                created_at_block: 100,
                created_by_block_dao_ar: 1,
                capacity: 200_00000000,
                occupied_capacity: 142_00000000,
                data_size: 0,
                data_hash: None,
                udt_amount: Some(1000),
                lock_script_hash_id: lock_a,
                lock_code_hash_id: InternId::new(99),
                lock_hash_type: 1,
                lock_args_id: InternId::new(98),
                type_script_hash_id: Some(type_hash_id),
                type_code_hash_id: Some(type_code_hash_id),
                type_hash_type: Some(1),
                type_args_id: Some(type_args_id),
                semantic_tag: CellSemanticTag::Sudt,
                dao_state: None,
                dao_compensation_ars: None,
                protocol_facts: None,
            }],
            cells: vec![
                CellFacts {
                    outpoint: OutPointKey::new([0x42; 32], 0),
                    created_at_block: 100,
                    created_by_block_dao_ar: 1,
                    capacity: 200_00000000,
                    lock_script_hash_id: lock_b,
                    lock_code_hash_id: InternId::new(97),
                    lock_hash_type: 1,
                    lock_args_id: InternId::new(96),
                    type_script_hash_id: Some(type_hash_id),
                    type_code_hash_id: Some(type_code_hash_id),
                    type_hash_type: Some(1),
                    type_args_id: Some(type_args_id),
                    occupied_capacity: 142_00000000,
                    data_size: 16,
                    data: Vec::new(),
                    data_hash: None,
                    udt_amount: Some(600),
                    semantic_tag: CellSemanticTag::Sudt,
                    dao_state: None,
                    protocol_facts: None,
                },
                CellFacts {
                    outpoint: OutPointKey::new([0x42; 32], 1),
                    created_at_block: 100,
                    created_by_block_dao_ar: 1,
                    capacity: 200_00000000,
                    lock_script_hash_id: lock_a,
                    lock_code_hash_id: InternId::new(95),
                    lock_hash_type: 1,
                    lock_args_id: InternId::new(94),
                    type_script_hash_id: Some(type_hash_id),
                    type_code_hash_id: Some(type_code_hash_id),
                    type_hash_type: Some(1),
                    type_args_id: Some(type_args_id),
                    occupied_capacity: 142_00000000,
                    data_size: 16,
                    data: Vec::new(),
                    data_hash: None,
                    udt_amount: Some(400),
                    semantic_tag: CellSemanticTag::Sudt,
                    dao_state: None,
                    protocol_facts: None,
                },
            ]
            .into(),
        };
        let tx2 = ResolvedTxFacts {
            unread: None,
            tx_hash: [0x43; 32],
            block_number: 100,
            block_hash: [0x03; 32],
            timestamp_ms: 1_700_000_000_002,
            chain_time_ms: 1_700_000_000_002,
            block_dao_ar: 1,
            tx_index: 2,
            dotbit_action: None,
            resolved_inputs: vec![ResolvedInputFacts {
                outpoint: OutPointKey::new([0x42; 32], 1),
                created_at_block: 100,
                created_by_block_dao_ar: 1,
                capacity: 200_00000000,
                occupied_capacity: 142_00000000,
                data_size: 0,
                data_hash: None,
                udt_amount: Some(400),
                lock_script_hash_id: lock_a,
                lock_code_hash_id: InternId::new(95),
                lock_hash_type: 1,
                lock_args_id: InternId::new(94),
                type_script_hash_id: Some(type_hash_id),
                type_code_hash_id: Some(type_code_hash_id),
                type_hash_type: Some(1),
                type_args_id: Some(type_args_id),
                semantic_tag: CellSemanticTag::Sudt,
                dao_state: None,
                dao_compensation_ars: None,
                protocol_facts: None,
            }],
            cells: vec![CellFacts {
                outpoint: OutPointKey::new([0x43; 32], 0),
                created_at_block: 100,
                created_by_block_dao_ar: 1,
                capacity: 200_00000000,
                lock_script_hash_id: lock_b,
                lock_code_hash_id: InternId::new(93),
                lock_hash_type: 1,
                lock_args_id: InternId::new(92),
                type_script_hash_id: Some(type_hash_id),
                type_code_hash_id: Some(type_code_hash_id),
                type_hash_type: Some(1),
                type_args_id: Some(type_args_id),
                occupied_capacity: 142_00000000,
                data_size: 16,
                data: Vec::new(),
                data_hash: None,
                udt_amount: Some(400),
                semantic_tag: CellSemanticTag::Sudt,
                dao_state: None,
                protocol_facts: None,
            }]
            .into(),
        };

        let mut owner = TokenOwner::new(crate::parser::registry::Network::Mainnet);
        owner.apply_tx(&tx0, &ctx).expect("apply tx0");
        owner.apply_tx(&tx1, &ctx).expect("apply tx1");
        owner.apply_tx(&tx2, &ctx).expect("apply tx2");

        let token = owner.tokens.get(&vec![0xcc; 32]).expect("token");
        assert_eq!(token.holders.len(), 1);
        assert_eq!(
            token.holders.get(&vec![0xbb; 32]),
            Some(&TokenBalance::from(1000))
        );
        assert!(!token.holders.contains_key(&vec![0xaa; 32]));
    }

    #[test]
    fn token_owner_supports_supply_above_u128() {
        // Exact regression for the testnet bulk-sync failure: every cell amount is a valid
        // u128, while two live cells make both the token supply and aggregate domain wider.
        let amount = 200u128 << 120;
        let interner = IdentityInterner::default();
        let lock_a = interner.intern_bytes(vec![0xaa; 32]);
        let lock_b = interner.intern_bytes(vec![0xbb; 32]);
        let type_hash_id = interner.intern_bytes(vec![0xcc; 32]);
        let type_code_hash_id =
            interner.intern_bytes(hex::decode(&crate::parser::udt::SUDT_CODE_HASH[2..]).unwrap());
        let type_args_id = interner.intern_bytes(vec![0x12; 32]);
        for i in interner.len()..=100 {
            interner.intern_bytes(vec![0xf0, (i >> 8) as u8, i as u8]);
        }
        let frozen = interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);

        let cell_a = CellFacts {
            outpoint: OutPointKey::new([0x70; 32], 1),
            created_at_block: 6_019_278,
            created_by_block_dao_ar: 1,
            capacity: 200_00000000,
            lock_script_hash_id: lock_a,
            lock_code_hash_id: InternId::new(99),
            lock_hash_type: 1,
            lock_args_id: InternId::new(98),
            type_script_hash_id: Some(type_hash_id),
            type_code_hash_id: Some(type_code_hash_id),
            type_hash_type: Some(1),
            type_args_id: Some(type_args_id),
            occupied_capacity: 142_00000000,
            data_size: 16,
            data: Vec::new(),
            data_hash: None,
            udt_amount: Some(amount),
            semantic_tag: CellSemanticTag::Sudt,
            dao_state: None,
            protocol_facts: None,
        };
        let mut cell_b = cell_a.clone();
        cell_b.outpoint = OutPointKey::new([0x70; 32], 2);
        cell_b.lock_script_hash_id = lock_b;

        // Issuance: no UDT inputs, two sUDT outputs whose exact sum exceeds u128.
        let tx0 = ResolvedTxFacts {
            unread: None,
            tx_hash: [0x70; 32],
            block_number: 6_019_278,
            block_hash: [0x03; 32],
            timestamp_ms: 1_700_000_000_000,
            chain_time_ms: 1_700_000_000_000,
            block_dao_ar: 1,
            tx_index: 1,
            dotbit_action: None,
            resolved_inputs: Vec::new(),
            cells: vec![cell_a, cell_b].into(),
        };

        let mut owner = TokenOwner::new(crate::parser::registry::Network::Mainnet);
        owner
            .apply_tx(&tx0, &ctx)
            .expect("aggregate supply above u128 must remain exact");
        let token = owner.tokens.get(&vec![0xcc; 32]).expect("token");
        assert_eq!(token.holders.len(), 2);
        assert_eq!(
            token.holders.get(&vec![0xaa; 32]),
            Some(&TokenBalance::from(amount))
        );
        assert_eq!(
            token.holders.get(&vec![0xbb; 32]),
            Some(&TokenBalance::from(amount))
        );
        let total = token
            .holders
            .values()
            .try_fold(TokenBalance::zero(), |sum, balance| {
                sum.checked_add(balance)
            })
            .expect("test aggregate must fit TokenBalance");
        assert_eq!(total.to_string(), "531691198313966349161522824112137830400");
    }

    #[test]
    fn token_owner_rejects_type_hash_type_out_of_u8_range() {
        let interner = IdentityInterner::default();
        let lock_hash_id = interner.intern_bytes(vec![0xaa; 32]);
        let type_hash_id = interner.intern_bytes(vec![0xbb; 32]);
        let type_code_hash_id =
            interner.intern_bytes(hex::decode(&crate::parser::udt::SUDT_CODE_HASH[2..]).unwrap());
        let type_args_id = interner.intern_bytes(vec![0x11; 32]);
        let lock_code_hash_id = interner.intern_bytes(vec![0x22; 32]);
        let lock_args_id = interner.intern_bytes(vec![0x33; 20]);
        let frozen = interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);

        let tx = ResolvedTxFacts {
            unread: None,
            tx_hash: [0x55; 32],
            block_number: 123,
            block_hash: [0x66; 32],
            timestamp_ms: 1_700_000_000_000,
            chain_time_ms: 1_700_000_000_000,
            block_dao_ar: 1,
            tx_index: 0,
            dotbit_action: None,
            resolved_inputs: Vec::new(),
            cells: vec![CellFacts {
                outpoint: OutPointKey::new([0x55; 32], 0),
                created_at_block: 123,
                created_by_block_dao_ar: 1,
                capacity: 200_00000000,
                lock_script_hash_id: lock_hash_id,
                lock_code_hash_id,
                lock_hash_type: 1,
                lock_args_id,
                type_script_hash_id: Some(type_hash_id),
                type_code_hash_id: Some(type_code_hash_id),
                type_hash_type: Some(i16::from(u8::MAX) + 1),
                type_args_id: Some(type_args_id),
                occupied_capacity: 142_00000000,
                data_size: 16,
                data: Vec::new(),
                data_hash: None,
                udt_amount: Some(1000),
                semantic_tag: CellSemanticTag::Sudt,
                dao_state: None,
                protocol_facts: None,
            }]
            .into(),
        };

        let err = TokenOwner::new(crate::parser::registry::Network::Mainnet)
            .apply_tx(&tx, &ctx)
            .expect_err("invalid hash_type should fail fast");
        assert!(err.to_string().contains("out of u8 range"));
        assert!(err.to_string().contains("type_hash"));
    }

    #[test]
    fn token_owner_tolerates_sudt_cell_without_amount() {
        // Owner-mode / non-standard sUDT cells can carry data too short for a u128
        // amount. The sUDT type script skips amount validation in owner mode, so such
        // cells are legitimate on-chain state (seen live on testnet:
        // tx=0x6deec710afc17a2a8071879d0eabe9dda84b5715c55053fac450fe8df56ef7d8,
        // block=1001688, 5-byte data). The parse layer records `udt_amount=None`;
        // the reducer must skip such cells as token owners, not fail-fast the whole
        // sync — consistent with the xUDT branch and bulk_build/mod.rs token-transfer.
        let interner = IdentityInterner::default();
        let lock_hash_id = interner.intern_bytes(vec![0xaa; 32]);
        let type_hash_id = interner.intern_bytes(vec![0xbb; 32]);
        let type_code_hash_id =
            interner.intern_bytes(hex::decode(&crate::parser::udt::SUDT_CODE_HASH[2..]).unwrap());
        let type_args_id = interner.intern_bytes(vec![0x11; 32]);
        let lock_code_hash_id = interner.intern_bytes(vec![0x22; 32]);
        let lock_args_id = interner.intern_bytes(vec![0x33; 20]);
        let frozen = interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);

        let tx = ResolvedTxFacts {
            unread: None,
            tx_hash: [0x6d; 32],
            block_number: 1_001_688,
            block_hash: [0x66; 32],
            timestamp_ms: 1_700_000_000_000,
            chain_time_ms: 1_700_000_000_000,
            block_dao_ar: 1,
            tx_index: 1,
            dotbit_action: None,
            resolved_inputs: Vec::new(),
            cells: vec![CellFacts {
                outpoint: OutPointKey::new([0x6d; 32], 0),
                created_at_block: 1_001_688,
                created_by_block_dao_ar: 1,
                capacity: 200_00000000,
                lock_script_hash_id: lock_hash_id,
                lock_code_hash_id,
                lock_hash_type: 1,
                lock_args_id,
                type_script_hash_id: Some(type_hash_id),
                type_code_hash_id: Some(type_code_hash_id),
                type_hash_type: Some(1),
                type_args_id: Some(type_args_id),
                occupied_capacity: 142_00000000,
                data_size: 5,
                data: Vec::new(),
                data_hash: None,
                udt_amount: None,
                semantic_tag: CellSemanticTag::Sudt,
                dao_state: None,
                protocol_facts: None,
            }]
            .into(),
        };

        let mut owner = TokenOwner::new(crate::parser::registry::Network::Mainnet);
        owner
            .apply_tx(&tx, &ctx)
            .expect("sUDT cell without amount must be tolerated, not fail-fast");
        // The amount-less cell is skipped entirely: no token accumulator is created.
        assert!(!owner.tokens.contains_key(&vec![0xbb; 32]));
    }

    /// A UDT cell of one standard in a transaction at block 500, index 4, as
    /// the token owner is handed it: created (output 7 of the transaction) or
    /// consumed (the out point 0xef…:3), with what the facts builder recorded
    /// of its amount and its data length. Its type script is under a real pair
    /// of the standard.
    struct UdtCellOfTx {
        tag: CellSemanticTag,
        frozen: crate::sync::bulk_build::interner::FrozenIdentityView,
        type_hash_id: InternId,
        code_hash_id: InternId,
        hash_type: i16,
        args_id: InternId,
        lock_id: InternId,
    }

    impl UdtCellOfTx {
        /// One per UDT tag: sUDT and xUDT by their mainnet references, and a
        /// pair of the registry's compatible list.
        fn of_each_standard() -> Vec<Self> {
            let network = crate::parser::registry::Network::Mainnet;
            let code = |hash: &str| -> [u8; 32] {
                crate::rpc::parse_hex_to_bytes(hash)
                    .try_into()
                    .expect("a 32-byte code hash")
            };
            let pairs = [
                (code(crate::parser::udt::SUDT_CODE_HASH), 1u8),
                (code(crate::parser::udt::XUDT_CODE_HASH_TYPE_MAINNET), 1),
                crate::parser::registry::a_compatible_pair_for_test(),
            ];
            let cells: Vec<Self> = pairs
                .into_iter()
                .map(|(code_hash, hash_type)| {
                    let standard = UdtParser::is_udt_code_hash_bytes(
                        network,
                        &code_hash,
                        i16::from(hash_type),
                    )
                    .expect("a UDT pair of the amount rule");
                    let interner = IdentityInterner::default();
                    let type_hash_id = interner.intern_bytes(vec![0xaa; 32]);
                    let code_hash_id = interner.intern_bytes(code_hash.to_vec());
                    let args_id = interner.intern_bytes(vec![0xcc; 32]);
                    let lock_id = interner.intern_bytes(vec![0xdd; 32]);
                    Self {
                        tag: CellSemanticTag::of_udt(standard),
                        frozen: interner.snapshot_for_reads(),
                        type_hash_id,
                        code_hash_id,
                        hash_type: i16::from(hash_type),
                        args_id,
                        lock_id,
                    }
                })
                .collect();
            assert_eq!(
                cells.iter().map(|cell| cell.tag).collect::<Vec<_>>(),
                vec![
                    CellSemanticTag::Sudt,
                    CellSemanticTag::Xudt,
                    CellSemanticTag::XudtCompatible
                ],
                "every UDT tag"
            );
            cells
        }

        fn created(&self, udt_amount: Option<u128>, data_size: i32) -> CellFacts {
            CellFacts {
                outpoint: OutPointKey::new([0xcd; 32], 7),
                created_at_block: 500,
                created_by_block_dao_ar: 1,
                capacity: 200_00000000,
                lock_script_hash_id: self.lock_id,
                lock_code_hash_id: self.lock_id,
                lock_hash_type: 1,
                lock_args_id: self.args_id,
                type_script_hash_id: Some(self.type_hash_id),
                type_code_hash_id: Some(self.code_hash_id),
                type_hash_type: Some(self.hash_type),
                type_args_id: Some(self.args_id),
                occupied_capacity: 142_00000000,
                data_size,
                data: Vec::new(),
                data_hash: None,
                udt_amount,
                semantic_tag: self.tag,
                dao_state: None,
                protocol_facts: None,
            }
        }

        fn consumed(&self, udt_amount: Option<u128>, data_size: i32) -> ResolvedInputFacts {
            ResolvedInputFacts {
                outpoint: OutPointKey::new([0xef; 32], 3),
                created_at_block: 400,
                created_by_block_dao_ar: 1,
                capacity: 200_00000000,
                occupied_capacity: 142_00000000,
                data_size,
                data_hash: None,
                udt_amount,
                lock_script_hash_id: self.lock_id,
                lock_code_hash_id: self.lock_id,
                lock_hash_type: 1,
                lock_args_id: self.args_id,
                type_script_hash_id: Some(self.type_hash_id),
                type_code_hash_id: Some(self.code_hash_id),
                type_hash_type: Some(self.hash_type),
                type_args_id: Some(self.args_id),
                semantic_tag: self.tag,
                dao_state: None,
                dao_compensation_ars: None,
                protocol_facts: None,
            }
        }

        fn tx(inputs: Vec<ResolvedInputFacts>, cells: Vec<CellFacts>) -> ResolvedTxFacts<'static> {
            ResolvedTxFacts {
                unread: None,
                tx_hash: [0xcd; 32],
                block_number: 500,
                block_hash: [0x01; 32],
                timestamp_ms: 1_700_000_000_000,
                chain_time_ms: 1_700_000_000_000,
                block_dao_ar: 1,
                tx_index: 4,
                dotbit_action: None,
                resolved_inputs: inputs,
                cells: cells.into(),
            }
        }
    }

    /// Round 3 (1): the bulk behaviour, pinned unchanged. The reducer's
    /// refusal is the amount rule's one typed error with the cell's out point
    /// (`LostUdtAmountAt`, the type the live path reads as a corrupt stored
    /// row), and on the bulk path nothing gives it that class: the amount came
    /// from the build's own facts, and the run ends with the plain error. Its
    /// words are those of the test below.
    #[test]
    fn a_lost_amount_ends_the_bulk_reducer_with_the_typed_refusal_and_no_class() {
        use crate::parser::udt::LostUdtAmountAt;

        for cell in UdtCellOfTx::of_each_standard() {
            let ctx = ReducerContext::new(&cell.frozen);
            let sides = [
                (
                    UdtCellOfTx::tx(vec![cell.consumed(None, 16)], vec![]),
                    ([0xef; 32], 3),
                ),
                (
                    UdtCellOfTx::tx(vec![], vec![cell.created(None, 16)]),
                    ([0xcd; 32], 7),
                ),
            ];
            for (tx, (tx_hash, index)) in sides {
                let error = TokenOwner::new(crate::parser::registry::Network::Mainnet)
                    .apply_tx(&tx, &ctx)
                    .expect_err("a lost amount ends the bulk sync");
                let lost = error
                    .downcast_ref::<LostUdtAmountAt>()
                    .unwrap_or_else(|| panic!("the refusal is the rule's typed error: {error:#}"));
                assert_eq!(lost.out_point(), (&tx_hash[..], index), "{error:#}");
                assert!(
                    !crate::lifecycle::is_rebuild_required(&error),
                    "the bulk sync ends with the refusal as it is: {error:#}"
                );
            }
        }
    }

    /// The token owner reads a UDT cell's amount from what was recorded when
    /// the cell was created. A UDT-tagged cell with no amount and data that
    /// holds one (16 bytes, or 48: an amount and extension data) is the
    /// indexer's own lost amount, and the bulk build stops at it, naming the
    /// cell: consumed, its live-cell slot carries no amount; created, this
    /// batch's own facts builder read none from data that holds one, which is
    /// what layout 9's builder did for every xUDT-compatible cell. Both were
    /// skipped in silence (no token row, holder or transfer), to the end of a
    /// sync nothing stopped.
    #[test]
    fn token_owner_stops_at_a_udt_cell_whose_amount_is_lost() {
        for cell in UdtCellOfTx::of_each_standard() {
            let ctx = ReducerContext::new(&cell.frozen);
            let tag = cell.tag;
            for data_size in [16, 48] {
                let sides = [
                    (
                        UdtCellOfTx::tx(vec![cell.consumed(None, data_size)], vec![]),
                        format!("input outpoint=0x{}:3", "ef".repeat(32)),
                    ),
                    (
                        UdtCellOfTx::tx(vec![], vec![cell.created(None, data_size)]),
                        format!("output outpoint=0x{}:7", "cd".repeat(32)),
                    ),
                ];
                for (tx, side) in sides {
                    let mut owner = TokenOwner::new(crate::parser::registry::Network::Mainnet);
                    let error = match owner.apply_tx(&tx, &ctx) {
                        Ok(()) => panic!(
                            "a {tag:?} cell with a lost amount was skipped ({side}, {data_size} \
                             bytes): tokens {:?}",
                            owner.tokens.keys().collect::<Vec<_>>()
                        ),
                        Err(error) => format!("{error:#}"),
                    };
                    for part in [
                        "bulk token owner",
                        "the amount written when the cell was created is lost",
                        "block=500",
                        &format!("tx=0x{}", "cd".repeat(32)),
                        "tx_index=4",
                        side.as_str(),
                        &format!("data_size={data_size}"),
                    ] {
                        assert!(error.contains(part), "the error names {part}: {error}");
                    }
                }
            }
        }
    }

    /// A UDT-tagged cell whose data is shorter than an amount holds none (an
    /// owner-mode cell, for one): created or consumed, it is no holder and
    /// moves no supply, and nothing is logged of it. A recorded amount is the
    /// amount.
    #[test]
    fn token_owner_reads_a_udt_cell_by_the_one_rule() {
        use crate::label_import::test_log_capture::capture_warnings;

        for cell in UdtCellOfTx::of_each_standard() {
            let ctx = ReducerContext::new(&cell.frozen);
            let tag = cell.tag;
            for short in [0, 8, 15] {
                for tx in [
                    UdtCellOfTx::tx(vec![cell.consumed(None, short)], vec![]),
                    UdtCellOfTx::tx(vec![], vec![cell.created(None, short)]),
                ] {
                    let mut owner = TokenOwner::new(crate::parser::registry::Network::Mainnet);
                    let (result, logs) = capture_warnings(|| owner.apply_tx(&tx, &ctx));
                    result.expect("a cell that holds no amount");
                    assert!(owner.tokens.is_empty(), "{tag:?}, {short} bytes");
                    assert_eq!(logs, "", "{tag:?}, {short} bytes");
                }
            }
            for data_size in [16, 48] {
                // Created with 1000, then consumed: the holder, then no holder.
                let mut owner = TokenOwner::new(crate::parser::registry::Network::Mainnet);
                owner
                    .apply_tx(
                        &UdtCellOfTx::tx(vec![], vec![cell.created(Some(1000), data_size)]),
                        &ctx,
                    )
                    .unwrap();
                let balance = |owner: &TokenOwner| {
                    owner.tokens[&vec![0xaa; 32]]
                        .holders
                        .get(&vec![0xdd; 32])
                        .cloned()
                };
                assert_eq!(
                    balance(&owner),
                    Some(TokenBalance::from(1000u128)),
                    "{tag:?}, {data_size} bytes"
                );
                owner
                    .apply_tx(
                        &UdtCellOfTx::tx(vec![cell.consumed(Some(1000), data_size)], vec![]),
                        &ctx,
                    )
                    .unwrap();
                assert_eq!(balance(&owner), None, "{tag:?}, {data_size} bytes");
            }
        }
    }

    /// #11 / R3: a cell under the token's type script belongs to the token's
    /// capacity history whether or not its data carries a u128 amount (the
    /// live rule, `pipeline::token_daily_member`). Only the amount facets —
    /// holders, supply, transfers, the token row itself — need an amount.
    #[test]
    fn token_owner_counts_capacity_of_udt_cells_without_amount() {
        let interner = IdentityInterner::default();
        let lock_hash_id = interner.intern_bytes(vec![0xaa; 32]);
        let type_hash_id = interner.intern_bytes(vec![0xbb; 32]);
        let type_code_hash_id =
            interner.intern_bytes(hex::decode(&crate::parser::udt::SUDT_CODE_HASH[2..]).unwrap());
        let type_args_id = interner.intern_bytes(vec![0x11; 32]);
        let lock_code_hash_id = interner.intern_bytes(vec![0x22; 32]);
        let lock_args_id = interner.intern_bytes(vec![0x33; 20]);
        let frozen = interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);

        let owner_mode_cell = |tx_byte: u8, capacity: i64| CellFacts {
            outpoint: OutPointKey::new([tx_byte; 32], 0),
            created_at_block: 10,
            created_by_block_dao_ar: 1,
            capacity,
            lock_script_hash_id: lock_hash_id,
            lock_code_hash_id,
            lock_hash_type: 1,
            lock_args_id,
            type_script_hash_id: Some(type_hash_id),
            type_code_hash_id: Some(type_code_hash_id),
            type_hash_type: Some(1),
            type_args_id: Some(type_args_id),
            occupied_capacity: 142_00000000,
            data_size: 8,
            data: Vec::new(),
            data_hash: None,
            udt_amount: None,
            semantic_tag: CellSemanticTag::Sudt,
            dao_state: None,
            protocol_facts: None,
        };
        // 2023-11-15 (UTC+8) for both transactions.
        let ts = 1_700_000_000_000;
        let create = ResolvedTxFacts {
            unread: None,
            tx_hash: [0x01; 32],
            block_number: 10,
            block_hash: [0x66; 32],
            timestamp_ms: ts,
            chain_time_ms: ts,
            block_dao_ar: 1,
            tx_index: 1,
            dotbit_action: None,
            resolved_inputs: Vec::new(),
            cells: vec![owner_mode_cell(0x01, 200_00000000)].into(),
        };
        let mut owner = TokenOwner::new(crate::parser::registry::Network::Mainnet);
        owner.apply_tx(&create, &ctx).unwrap();

        let consumed = owner_mode_cell(0x01, 200_00000000);
        let consumed = ResolvedInputFacts {
            outpoint: consumed.outpoint,
            created_at_block: consumed.created_at_block,
            created_by_block_dao_ar: consumed.created_by_block_dao_ar,
            capacity: consumed.capacity,
            occupied_capacity: consumed.occupied_capacity,
            udt_amount: None,
            lock_script_hash_id: consumed.lock_script_hash_id,
            lock_code_hash_id: consumed.lock_code_hash_id,
            lock_hash_type: consumed.lock_hash_type,
            lock_args_id: consumed.lock_args_id,
            type_script_hash_id: consumed.type_script_hash_id,
            type_code_hash_id: consumed.type_code_hash_id,
            type_hash_type: consumed.type_hash_type,
            type_args_id: consumed.type_args_id,
            data_size: consumed.data_size,
            data_hash: None,
            semantic_tag: CellSemanticTag::Sudt,
            dao_state: None,
            dao_compensation_ars: None,
            protocol_facts: None,
        };
        let consume = ResolvedTxFacts {
            unread: None,
            tx_hash: [0x02; 32],
            block_number: 11,
            block_hash: [0x67; 32],
            timestamp_ms: ts + 1_000,
            chain_time_ms: ts + 1_000,
            block_dao_ar: 1,
            tx_index: 1,
            dotbit_action: None,
            resolved_inputs: vec![consumed],
            cells: vec![owner_mode_cell(0x02, 150_00000000)].into(),
        };
        owner.apply_tx(&consume, &ctx).unwrap();

        assert!(
            !owner.tokens.contains_key(&vec![0xbb; 32]),
            "no amount, so no token row, holders or transfers"
        );
        let daily_key = keys::encode_token_daily_key(&[0xbb; 32], keys::timestamp_ms_to_date(ts));
        let rows = owner.build_sealed_rows().unwrap();
        let daily: Vec<_> = rows
            .iter()
            .filter(|row| row.key.as_slice() == daily_key.as_slice())
            .collect();
        assert_eq!(daily.len(), 1, "one TOKEN_DAILY row: {rows:?}");
        let delta: TokenDailyDelta = bincode::deserialize(&daily[0].value).unwrap();
        assert_eq!(delta.owned_capacity_delta, 150_00000000);
        assert_eq!(delta.owned_knowledge_delta, 142_00000000);
        assert!(
            rows.iter()
                .all(|row| row.key.as_slice() == daily_key.as_slice()),
            "the daily row is the only row an amount-less token produces: {rows:?}"
        );
    }

    // -- issuance co-occurrence binding tests -----------------------------------

    /// Real mainnet vector: RGB++ Protocol issuance
    /// (tx 0xd088a12852664145773257eb1467cb0feca0d1d478968ce90b7f29bce24e2a4a,
    /// block 12,654,045), out[0] Unique Cell data:
    /// decimal=8, name="RGB++ Protocol", symbol="RGB++".
    const RGBPP_UNIQUE_CELL_DATA_HEX: &str = "080e5247422b2b2050726f746f636f6c055247422b2b";
    const UNIQUE_CELL_CODE_HASH_MAINNET_HEX: &str =
        "0x2c8c11c985da60b0a330c61a85507416d6382c130ba67f0c47ab071e00aec628";

    struct CooccurrenceInterns {
        frozen: crate::sync::bulk_build::interner::FrozenIdentityView,
        lock_hash: InternId,
        lock_code_hash: InternId,
        lock_args: InternId,
        unique_code_hash: InternId,
        unique_args: InternId,
        unique_type_hash: InternId,
        xudt_code_hash: InternId,
        xudt_args: InternId,
        xudt_type_hash: InternId,
    }

    fn cooccurrence_interns() -> CooccurrenceInterns {
        let interner = IdentityInterner::default();
        let lock_hash = interner.intern_bytes(vec![0xaa; 32]);
        let lock_code_hash = interner.intern_bytes(vec![0x22; 32]);
        let lock_args = interner.intern_bytes(vec![0x33; 20]);
        let unique_code_hash =
            interner.intern_bytes(hex::decode(&UNIQUE_CELL_CODE_HASH_MAINNET_HEX[2..]).unwrap());
        let unique_args = interner.intern_bytes(vec![0x98; 20]);
        let unique_type_hash = interner.intern_bytes(vec![0x50; 32]);
        let xudt_code_hash = interner
            .intern_bytes(hex::decode(&crate::parser::udt::XUDT_CODE_HASH_DATA1[2..]).unwrap());
        let xudt_args = interner.intern_bytes(vec![0x08; 32]);
        let xudt_type_hash = interner.intern_bytes(vec![0x91; 32]);
        let frozen = interner.snapshot_for_reads();
        CooccurrenceInterns {
            frozen,
            lock_hash,
            lock_code_hash,
            lock_args,
            unique_code_hash,
            unique_args,
            unique_type_hash,
            xudt_code_hash,
            xudt_args,
            xudt_type_hash,
        }
    }

    fn unique_info_cell_facts(ids: &CooccurrenceInterns, outpoint: OutPointKey) -> CellFacts {
        let data = hex::decode(RGBPP_UNIQUE_CELL_DATA_HEX).unwrap();
        CellFacts {
            outpoint,
            created_at_block: 12_654_045,
            created_by_block_dao_ar: 1,
            capacity: 200_00000000,
            lock_script_hash_id: ids.lock_hash,
            lock_code_hash_id: ids.lock_code_hash,
            lock_hash_type: 1,
            lock_args_id: ids.lock_args,
            type_script_hash_id: Some(ids.unique_type_hash),
            type_code_hash_id: Some(ids.unique_code_hash),
            type_hash_type: Some(2),
            type_args_id: Some(ids.unique_args),
            occupied_capacity: 142_00000000,
            data_size: data.len() as i32,
            data,
            data_hash: None,
            udt_amount: None,
            semantic_tag: CellSemanticTag::Plain,
            dao_state: None,
            protocol_facts: None,
        }
    }

    fn xudt_output_cell_facts(ids: &CooccurrenceInterns, outpoint: OutPointKey) -> CellFacts {
        CellFacts {
            outpoint,
            created_at_block: 12_654_045,
            created_by_block_dao_ar: 1,
            capacity: 200_00000000,
            lock_script_hash_id: ids.lock_hash,
            lock_code_hash_id: ids.lock_code_hash,
            lock_hash_type: 1,
            lock_args_id: ids.lock_args,
            type_script_hash_id: Some(ids.xudt_type_hash),
            type_code_hash_id: Some(ids.xudt_code_hash),
            type_hash_type: Some(2),
            type_args_id: Some(ids.xudt_args),
            occupied_capacity: 142_00000000,
            data_size: 16,
            data: Vec::new(),
            data_hash: None,
            udt_amount: Some(1000),
            semantic_tag: CellSemanticTag::Xudt,
            dao_state: None,
            protocol_facts: None,
        }
    }

    #[test]
    fn token_owner_binds_unique_info_by_issuance_cooccurrence() {
        // RGB++ issuance shape: a Unique-Cell-typed output plus exactly one
        // minted xUDT type (pure 32-byte owner-hash args, no extension flags).
        // The extension path cannot bind this; same-tx co-occurrence must.
        let ids = cooccurrence_interns();
        let ctx = ReducerContext::new(&ids.frozen);

        let tx = ResolvedTxFacts {
            unread: None,
            tx_hash: [0xd0; 32],
            block_number: 12_654_045,
            block_hash: [0x03; 32],
            timestamp_ms: 1_700_000_000_000,
            chain_time_ms: 1_700_000_000_000,
            block_dao_ar: 1,
            tx_index: 1,
            dotbit_action: None,
            resolved_inputs: Vec::new(),
            cells: vec![
                unique_info_cell_facts(&ids, OutPointKey::new([0xd0; 32], 0)),
                xudt_output_cell_facts(&ids, OutPointKey::new([0xd0; 32], 1)),
            ]
            .into(),
        };

        let mut owner = TokenOwner::new(crate::parser::registry::Network::Mainnet);
        owner.apply_tx(&tx, &ctx).expect("apply issuance tx");

        assert!(
            owner.token_onchain_info.contains_key(&vec![0x91; 32]),
            "single-mint issuance tx with a Unique Cell output must bind token info"
        );
    }

    #[test]
    fn token_owner_cooccurrence_skips_transfer_shaped_tx() {
        // The same xUDT type appears among the resolved inputs: a transfer, not
        // an issuance — must not bind.
        let ids = cooccurrence_interns();
        let ctx = ReducerContext::new(&ids.frozen);

        // Prior mint (no unique cell) so the transfer's input balance exists.
        let mint_tx = ResolvedTxFacts {
            unread: None,
            tx_hash: [0xd1; 32],
            block_number: 12_654_045,
            block_hash: [0x03; 32],
            timestamp_ms: 1_700_000_000_000,
            chain_time_ms: 1_700_000_000_000,
            block_dao_ar: 1,
            tx_index: 1,
            dotbit_action: None,
            resolved_inputs: Vec::new(),
            cells: vec![xudt_output_cell_facts(
                &ids,
                OutPointKey::new([0xd1; 32], 0),
            )]
            .into(),
        };

        let tx = ResolvedTxFacts {
            unread: None,
            tx_hash: [0xd2; 32],
            block_number: 12_654_050,
            block_hash: [0x03; 32],
            timestamp_ms: 1_700_000_000_000,
            chain_time_ms: 1_700_000_000_000,
            block_dao_ar: 1,
            tx_index: 1,
            dotbit_action: None,
            resolved_inputs: vec![ResolvedInputFacts {
                outpoint: OutPointKey::new([0xd1; 32], 0),
                created_at_block: 12_654_045,
                created_by_block_dao_ar: 1,
                capacity: 200_00000000,
                occupied_capacity: 142_00000000,
                data_size: 16,
                data_hash: None,
                udt_amount: Some(1000),
                lock_script_hash_id: ids.lock_hash,
                lock_code_hash_id: ids.lock_code_hash,
                lock_hash_type: 1,
                lock_args_id: ids.lock_args,
                type_script_hash_id: Some(ids.xudt_type_hash),
                type_code_hash_id: Some(ids.xudt_code_hash),
                type_hash_type: Some(2),
                type_args_id: Some(ids.xudt_args),
                semantic_tag: CellSemanticTag::Xudt,
                dao_state: None,
                dao_compensation_ars: None,
                protocol_facts: None,
            }],
            cells: vec![
                unique_info_cell_facts(&ids, OutPointKey::new([0xd2; 32], 0)),
                xudt_output_cell_facts(&ids, OutPointKey::new([0xd2; 32], 1)),
            ]
            .into(),
        };

        let mut owner = TokenOwner::new(crate::parser::registry::Network::Mainnet);
        owner.apply_tx(&mint_tx, &ctx).expect("apply mint tx");
        owner.apply_tx(&tx, &ctx).expect("apply transfer tx");

        assert!(
            !owner.token_onchain_info.contains_key(&vec![0x91; 32]),
            "a transfer-shaped tx must not be treated as an issuance"
        );
    }

    #[test]
    fn token_owner_cooccurrence_requires_single_minted_type() {
        // Two distinct xUDT types minted alongside one unique cell: ambiguous,
        // must bind neither.
        let interner = IdentityInterner::default();
        let lock_hash = interner.intern_bytes(vec![0xaa; 32]);
        let lock_code_hash = interner.intern_bytes(vec![0x22; 32]);
        let lock_args = interner.intern_bytes(vec![0x33; 20]);
        let unique_code_hash =
            interner.intern_bytes(hex::decode(&UNIQUE_CELL_CODE_HASH_MAINNET_HEX[2..]).unwrap());
        let unique_args = interner.intern_bytes(vec![0x98; 20]);
        let unique_type_hash = interner.intern_bytes(vec![0x50; 32]);
        let xudt_code_hash = interner
            .intern_bytes(hex::decode(&crate::parser::udt::XUDT_CODE_HASH_DATA1[2..]).unwrap());
        let xudt_args_a = interner.intern_bytes(vec![0x0a; 32]);
        let xudt_type_hash_a = interner.intern_bytes(vec![0x94; 32]);
        let xudt_args_b = interner.intern_bytes(vec![0x0b; 32]);
        let xudt_type_hash_b = interner.intern_bytes(vec![0x95; 32]);
        let frozen = interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);

        let data = hex::decode(RGBPP_UNIQUE_CELL_DATA_HEX).unwrap();
        let unique_cell = CellFacts {
            outpoint: OutPointKey::new([0xd3; 32], 0),
            created_at_block: 12_654_045,
            created_by_block_dao_ar: 1,
            capacity: 200_00000000,
            lock_script_hash_id: lock_hash,
            lock_code_hash_id: lock_code_hash,
            lock_hash_type: 1,
            lock_args_id: lock_args,
            type_script_hash_id: Some(unique_type_hash),
            type_code_hash_id: Some(unique_code_hash),
            type_hash_type: Some(2),
            type_args_id: Some(unique_args),
            occupied_capacity: 142_00000000,
            data_size: data.len() as i32,
            data,
            data_hash: None,
            udt_amount: None,
            semantic_tag: CellSemanticTag::Plain,
            dao_state: None,
            protocol_facts: None,
        };
        let mut xudt_a = unique_cell.clone();
        xudt_a.outpoint = OutPointKey::new([0xd3; 32], 1);
        xudt_a.type_script_hash_id = Some(xudt_type_hash_a);
        xudt_a.type_code_hash_id = Some(xudt_code_hash);
        xudt_a.type_args_id = Some(xudt_args_a);
        xudt_a.data = Vec::new();
        xudt_a.data_size = 16;
        xudt_a.udt_amount = Some(1000);
        xudt_a.semantic_tag = CellSemanticTag::Xudt;
        let mut xudt_b = xudt_a.clone();
        xudt_b.outpoint = OutPointKey::new([0xd3; 32], 2);
        xudt_b.type_script_hash_id = Some(xudt_type_hash_b);
        xudt_b.type_args_id = Some(xudt_args_b);

        let tx = ResolvedTxFacts {
            unread: None,
            tx_hash: [0xd3; 32],
            block_number: 12_654_045,
            block_hash: [0x03; 32],
            timestamp_ms: 1_700_000_000_000,
            chain_time_ms: 1_700_000_000_000,
            block_dao_ar: 1,
            tx_index: 1,
            dotbit_action: None,
            resolved_inputs: Vec::new(),
            cells: vec![unique_cell, xudt_a, xudt_b].into(),
        };

        let mut owner = TokenOwner::new(crate::parser::registry::Network::Mainnet);
        owner.apply_tx(&tx, &ctx).expect("apply multi-mint tx");

        assert!(!owner.token_onchain_info.contains_key(&vec![0x94; 32]));
        assert!(!owner.token_onchain_info.contains_key(&vec![0x95; 32]));
    }

    /// Lane "token metadata one rule", sentence 4, where the bulk sync
    /// decides it (round 2, T1): the owner's co-occurrence closure reads a
    /// Unique Cell output only when no extension of the transaction names
    /// it (`tx_named_unique_outputs`, filled by the extension pass of the
    /// same transaction). One transaction: output 0 the Unique Cell (the
    /// RGB++ info), output 1 a cell of token A, too short for an amount
    /// (so A is not minted), whose extension facts name `named` (the Unique
    /// Cell's args, or other args), output 2 the one minted xUDT type, B.
    #[test]
    fn token_owner_cooccurrence_reads_only_the_unique_cells_no_extension_names() {
        let interner = IdentityInterner::default();
        let lock_hash = interner.intern_bytes(vec![0xaa; 32]);
        let lock_code_hash = interner.intern_bytes(vec![0x22; 32]);
        let lock_args = interner.intern_bytes(vec![0x33; 20]);
        let unique_code_hash =
            interner.intern_bytes(hex::decode(&UNIQUE_CELL_CODE_HASH_MAINNET_HEX[2..]).unwrap());
        let unique_args = interner.intern_bytes(vec![0x98; 20]);
        let unique_type_hash = interner.intern_bytes(vec![0x50; 32]);
        let xudt_code_hash = interner
            .intern_bytes(hex::decode(&crate::parser::udt::XUDT_CODE_HASH_DATA1[2..]).unwrap());
        let xudt_args = interner.intern_bytes(vec![0x08; 32]);
        let xudt_type_hash = interner.intern_bytes(vec![0x91; 32]);
        let a_args = interner.intern_bytes(vec![0x09; 60]);
        let a_type_hash = interner.intern_bytes(vec![0x92; 32]);
        let ids = CooccurrenceInterns {
            frozen: interner.snapshot_for_reads(),
            lock_hash,
            lock_code_hash,
            lock_args,
            unique_code_hash,
            unique_args,
            unique_type_hash,
            xudt_code_hash,
            xudt_args,
            xudt_type_hash,
        };
        let ctx = ReducerContext::new(&ids.frozen);
        let (token_a, token_b) = (vec![0x92u8; 32], vec![0x91u8; 32]);

        let apply = |named: Vec<u8>| {
            let token_a_cell = CellFacts {
                type_script_hash_id: Some(a_type_hash),
                type_args_id: Some(a_args),
                data_size: 8,
                udt_amount: None,
                protocol_facts: Some(CellProtocolFacts::XudtExtensions(vec![named])),
                ..xudt_output_cell_facts(&ids, OutPointKey::new([0xd7; 32], 1))
            };
            let tx = ResolvedTxFacts {
                unread: None,
                tx_hash: [0xd7; 32],
                block_number: 12_654_046,
                block_hash: [0x03; 32],
                timestamp_ms: 1_700_000_000_000,
                chain_time_ms: 1_700_000_000_000,
                block_dao_ar: 1,
                tx_index: 1,
                dotbit_action: None,
                resolved_inputs: Vec::new(),
                cells: vec![
                    unique_info_cell_facts(&ids, OutPointKey::new([0xd7; 32], 0)),
                    token_a_cell,
                    xudt_output_cell_facts(&ids, OutPointKey::new([0xd7; 32], 2)),
                ]
                .into(),
            };
            let mut owner = TokenOwner::new(crate::parser::registry::Network::Mainnet);
            owner.apply_tx(&tx, &ctx).expect("apply the transaction");
            let binding = |token: &Vec<u8>| {
                owner
                    .token_onchain_info
                    .get(token)
                    .map(|(_, bound)| bound.binding)
            };
            (binding(&token_a), binding(&token_b))
        };
        use crate::sync::token_helpers::OnchainInfoBinding::{IssuanceCooccurrence, XudtExtension};

        // A's extension names the Unique Cell: it is A's, by the extension,
        // and B, minted beside it, is bound to nothing.
        assert_eq!(apply(vec![0x98; 20]), (Some(XudtExtension), None));
        // A's extension names other args: the Unique Cell is unnamed, and
        // the one minted type takes it by co-occurrence.
        assert_eq!(apply(vec![0x97; 20]), (None, Some(IssuanceCooccurrence)));
    }

    /// The extension binding the two tests below put into the owner by
    /// hand, made in `block`.
    fn hand_made_extension_binding(
        block: i64,
    ) -> (i64, crate::sync::token_helpers::OnchainTokenInfo) {
        (
            block,
            crate::sync::token_helpers::OnchainTokenInfo {
                info: crate::sync::token_helpers::UniqueTokenInfo {
                    decimal: 4,
                    name: "Ext".to_string(),
                    symbol: "EXT".to_string(),
                    total_supply: None,
                },
                binding: crate::sync::token_helpers::OnchainInfoBinding::XudtExtension,
            },
        )
    }

    #[test]
    fn token_owner_cooccurrence_never_displaces_extension_binding() {
        // A pre-existing extension-script binding (cryptographic) must survive a
        // later co-occurrence-shaped issuance tx carrying different info.
        //
        // (Lane "token metadata one rule", sentence 2: a binding is kept with
        // its block. This one is of the token's first block, 12,654,046, the
        // block of the issuance below (an earlier transaction of it), so it
        // counts. One from an earlier block is the next test.)
        let ids = cooccurrence_interns();
        let ctx = ReducerContext::new(&ids.frozen);

        let mut owner = TokenOwner::new(crate::parser::registry::Network::Mainnet);
        owner
            .token_onchain_info
            .insert(vec![0x91; 32], hand_made_extension_binding(12_654_046));

        let tx = ResolvedTxFacts {
            unread: None,
            tx_hash: [0xd6; 32],
            block_number: 12_654_046,
            block_hash: [0x03; 32],
            timestamp_ms: 1_700_000_000_000,
            chain_time_ms: 1_700_000_000_000,
            block_dao_ar: 1,
            tx_index: 1,
            dotbit_action: None,
            resolved_inputs: Vec::new(),
            cells: vec![
                unique_info_cell_facts(&ids, OutPointKey::new([0xd6; 32], 0)),
                xudt_output_cell_facts(&ids, OutPointKey::new([0xd6; 32], 1)),
            ]
            .into(),
        };
        owner.apply_tx(&tx, &ctx).expect("apply issuance tx");

        let (block, bound) = owner.token_onchain_info.get(&vec![0x91; 32]).unwrap();
        assert_eq!(
            bound.binding,
            crate::sync::token_helpers::OnchainInfoBinding::XudtExtension
        );
        assert_eq!(bound.info.name, "Ext");
        assert_eq!(*block, 12_654_046);
    }

    /// Lane "token metadata one rule", sentence 2, on the bulk owner: an
    /// extension binding made in a block BEFORE the token's first block is
    /// not the token's. The issuance of the test above, with the hand-made
    /// extension binding one block earlier (12,654,045): the co-occurrence
    /// of the token's first block takes its place. The owner kept the
    /// extension binding whatever its block.
    #[test]
    fn token_owner_cooccurrence_takes_the_place_of_an_extension_binding_before_the_first_block() {
        let ids = cooccurrence_interns();
        let ctx = ReducerContext::new(&ids.frozen);

        let mut owner = TokenOwner::new(crate::parser::registry::Network::Mainnet);
        owner
            .token_onchain_info
            .insert(vec![0x91; 32], hand_made_extension_binding(12_654_045));

        let tx = ResolvedTxFacts {
            unread: None,
            tx_hash: [0xd6; 32],
            block_number: 12_654_046,
            block_hash: [0x03; 32],
            timestamp_ms: 1_700_000_000_000,
            chain_time_ms: 1_700_000_000_000,
            block_dao_ar: 1,
            tx_index: 1,
            dotbit_action: None,
            resolved_inputs: Vec::new(),
            cells: vec![
                unique_info_cell_facts(&ids, OutPointKey::new([0xd6; 32], 0)),
                xudt_output_cell_facts(&ids, OutPointKey::new([0xd6; 32], 1)),
            ]
            .into(),
        };
        owner.apply_tx(&tx, &ctx).expect("apply issuance tx");

        let (block, bound) = owner.token_onchain_info.get(&vec![0x91; 32]).unwrap();
        assert_eq!(
            (*block, bound.binding),
            (
                12_654_046,
                crate::sync::token_helpers::OnchainInfoBinding::IssuanceCooccurrence
            ),
            "the first co-occurrence that counts: {bound:?}"
        );
        assert_ne!(bound.info.name, "Ext");
    }

    #[test]
    fn token_owner_materializes_cooccurrence_info_end_to_end() {
        // Full bulk pipeline on the real RGB++ issuance shape: cellbase creates
        // the owner's plain cell, the issuance tx spends it and creates
        // [unique info cell, xUDT cell]. The materialized TokenInfo must carry
        // the on-chain metadata even though the xUDT args are a pure 32-byte
        // owner hash (no extension flags).
        use crate::rpc::{
            BlockResponseWithCycles, BlockView, CellInput, CellOutput, HeaderView, OutPoint,
            Script, TransactionView,
        };
        use crate::sync::TEST_CELLBASE_WITNESS;

        let secp_lock = Script {
            code_hash: "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8"
                .to_string(),
            hash_type: "type".to_string(),
            args: format!("0x{}", "07".repeat(20)),
        };
        let unique_type = Script {
            code_hash: UNIQUE_CELL_CODE_HASH_MAINNET_HEX.to_string(),
            hash_type: "data1".to_string(),
            args: "0x98f5f2cb2782811ff64f7723c7d0a70e931296ac".to_string(),
        };
        let xudt_type = Script {
            code_hash: crate::parser::udt::XUDT_CODE_HASH_DATA1.to_string(),
            hash_type: "data1".to_string(),
            args: "0x08875c56644d39dd9629d291357d3026debc5d22fa88d924d60ce8f16dd50e70".to_string(),
        };

        let cellbase = TransactionView {
            hash: format!("0x{}", "aa".repeat(32)),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![CellInput {
                since: "0x0".to_string(),
                previous_output: OutPoint {
                    tx_hash: format!("0x{}", "00".repeat(32)),
                    index: "0xffffffff".to_string(),
                },
            }],
            outputs: vec![CellOutput {
                capacity: format!("0x{:x}", 2000_00000000u64),
                lock: secp_lock.clone(),
                type_: None,
            }],
            outputs_data: vec!["0x".to_string()],
            witnesses: vec![TEST_CELLBASE_WITNESS.to_string()],
        };

        let issuance = TransactionView {
            hash: format!("0x{}", "d0".repeat(32)),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![CellInput {
                since: "0x0".to_string(),
                previous_output: OutPoint {
                    tx_hash: cellbase.hash.clone(),
                    index: "0x0".to_string(),
                },
            }],
            outputs: vec![
                CellOutput {
                    capacity: format!("0x{:x}", 300_00000000u64),
                    lock: secp_lock.clone(),
                    type_: Some(unique_type),
                },
                CellOutput {
                    capacity: format!("0x{:x}", 300_00000000u64),
                    lock: secp_lock,
                    type_: Some(xudt_type.clone()),
                },
            ],
            outputs_data: vec![
                format!("0x{RGBPP_UNIQUE_CELL_DATA_HEX}"),
                "0x00800eb4e0eb0e000000000000000000".to_string(),
            ],
            witnesses: vec!["0x".to_string()],
        };

        let block = BlockResponseWithCycles {
            block: BlockView {
                header: HeaderView {
                    version: "0x0".to_string(),
                    compact_target: "0x1a08a97e".to_string(),
                    timestamp: "0x18c7b3b2b00".to_string(),
                    number: format!("0x{:x}", 12_654_045u64),
                    epoch: "0x7080006000028".to_string(),
                    parent_hash: format!("0x{}", "11".repeat(32)),
                    transactions_root: format!("0x{}", "22".repeat(32)),
                    proposals_hash: format!("0x{}", "33".repeat(32)),
                    extra_hash: format!("0x{}", "44".repeat(32)),
                    dao: format!("0x{}", "00".repeat(32)),
                    nonce: "0x1".to_string(),
                    hash: format!("0x{}", "99".repeat(32)),
                },
                uncles: vec![],
                transactions: vec![cellbase, issuance],
                proposals: vec![],
            },
            cycles: None,
        };

        let snapshot = materialize_token_state_for_test(&[block]).expect("materialize");
        let type_hash = crate::parser::script::ScriptParser::compute_script_hash(&xudt_type);
        let token = snapshot
            .tokens
            .get(&type_hash)
            .expect("xUDT token must be indexed");
        assert_eq!(
            token.name.as_deref(),
            Some("RGB++ Protocol"),
            "co-occurrence issuance binding must fill on-chain name"
        );
        assert_eq!(token.symbol.as_deref(), Some("RGB++"));
        assert_eq!(token.decimals, Some(8));
    }

    /// The curated label of `labelled_token_row`, as label import stores it
    /// (`token_labels`; resync fix round M1: label import writes no token row
    /// for a token the chain does not hold, so the label is seeded there).
    fn token_label() -> ckbadger_store::types::TokenLabel {
        ckbadger_store::types::TokenLabel {
            name: "Labelled".to_string(),
            symbol: "LBL".to_string(),
            decimals: 4,
            icon_url: Some("logo.png".to_string()),
            description: Some("curated".to_string()),
        }
    }

    /// The row the label makes when attached to the token's chain row.
    fn labelled_token_row() -> TokenInfo {
        TokenInfo {
            type_code_hash: vec![0x11; 32],
            hash_type: 1,
            type_args: vec![0x22; 32],
            standard: "xudt".to_string(),
            name: Some("Labelled".to_string()),
            symbol: Some("LBL".to_string()),
            decimals: Some(4),
            max_supply: None,
            first_seen_block: 7,
            icon_url: Some("logo.png".to_string()),
            description: Some("curated".to_string()),
            transfers_count: 0,
            metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
            chain_metadata: None,
        }
    }

    /// Bulk sync and live sync must store the same token metadata for the same
    /// chain data.
    ///
    /// They did not: `emit_snapshot_rows` overlaid the existing store row (the
    /// label written before the first block was indexed) on top of every
    /// on-chain observation without ever reading `OnchainInfoBinding`, while
    /// the live writer let a cryptographic extension binding win. The same
    /// token therefore ended up with a different name/symbol/decimals
    /// depending on whether its issuance block arrived during bulk or live
    /// sync — and a rebuild from genesis silently changed the answer.
    ///
    /// Re-pinned in resync fix round 2, B: the label is in `token_labels` and
    /// no writer reads it; both paths make the row from the chain alone (the
    /// live half starts from the chain's row, not a labelled one), and the
    /// curated icon and description are no part of it.
    #[test]
    fn bulk_and_live_agree_on_onchain_token_metadata_precedence() {
        let dir = tempfile::tempdir().unwrap();
        let domain_store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let type_hash = vec![0x7a; 32];
        let labelled = labelled_token_row();
        domain_store
            .put_token_label_direct(&type_hash, &token_label())
            .unwrap();

        for binding in [
            crate::sync::token_helpers::OnchainInfoBinding::XudtExtension,
            crate::sync::token_helpers::OnchainInfoBinding::IssuanceCooccurrence,
        ] {
            let observed = crate::sync::token_helpers::OnchainTokenInfo {
                info: crate::sync::token_helpers::UniqueTokenInfo {
                    decimal: 8,
                    name: "OnChain".to_string(),
                    symbol: "OC".to_string(),
                    total_supply: None,
                },
                binding,
            };

            let mut owner = TokenOwner::new(crate::parser::registry::Network::Mainnet);
            owner.tokens.insert(
                type_hash.clone(),
                TokenAccum {
                    type_code_hash: labelled.type_code_hash.clone(),
                    hash_type: labelled.hash_type,
                    type_args: labelled.type_args.clone(),
                    standard: "xudt",
                    first_seen_block: labelled.first_seen_block,
                    holders: FxHashMap::default(),
                    transfers_count: 0,
                    hourly_transfers: FxHashMap::default(),
                },
            );
            // a binding of the token's first block
            owner.token_onchain_info.insert(
                type_hash.clone(),
                (labelled.first_seen_block, observed.clone()),
            );

            let rows = owner.build_snapshot_rows().unwrap();
            let row = rows
                .iter()
                .find(|row| row.cf_name == CF_TOKENS && row.key == type_hash)
                .expect("bulk snapshot must emit the token row");
            let bulk: TokenInfo = bincode::deserialize(&row.value).unwrap();

            let mut live = TokenInfo {
                name: None,
                symbol: None,
                decimals: None,
                icon_url: None,
                description: None,
                metadata_source: None,
                ..labelled.clone()
            };
            crate::db::writer::udt::apply_onchain_token_info(
                &type_hash,
                &mut live,
                Some(&observed),
            );

            assert_eq!(
                (bulk.name.as_deref(), bulk.symbol.as_deref(), bulk.decimals),
                (live.name.as_deref(), live.symbol.as_deref(), live.decimals),
                "bulk and live must store identical token metadata for {binding:?}"
            );
            assert_eq!(bulk, live, "{binding:?}: the chain's row on both paths");
            assert_eq!((bulk.icon_url, bulk.description), (None, None));
        }
    }

    /// Re-pinned in resync fix round 2, B (it was
    /// `bulk_snapshot_reports_a_label_that_contradicts_the_chain`): no writer
    /// reads a label, so the bulk snapshot writes the chain's row and logs
    /// nothing of the label. A label that contradicts the token's own Unique
    /// Cell is reported where it is joined, by the API (`metadata.conflict`,
    /// `api_tokens::a_label_names_a_token_when_it_is_read_...`), on every
    /// store whichever path built it.
    #[test]
    fn bulk_snapshot_writes_the_chains_row_and_reads_no_label() {
        let dir = tempfile::tempdir().unwrap();
        let domain_store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let type_hash = vec![0x7b; 32];
        let labelled = labelled_token_row();
        domain_store
            .put_token_label_direct(&type_hash, &token_label())
            .unwrap();

        let mut owner = TokenOwner::new(crate::parser::registry::Network::Mainnet);
        owner.tokens.insert(
            type_hash.clone(),
            TokenAccum {
                type_code_hash: labelled.type_code_hash.clone(),
                hash_type: labelled.hash_type,
                type_args: labelled.type_args.clone(),
                standard: "xudt",
                first_seen_block: labelled.first_seen_block,
                holders: FxHashMap::default(),
                transfers_count: 0,
                hourly_transfers: FxHashMap::default(),
            },
        );
        // a binding of the token's first block
        owner.token_onchain_info.insert(
            type_hash.clone(),
            (
                labelled.first_seen_block,
                crate::sync::token_helpers::OnchainTokenInfo {
                    info: crate::sync::token_helpers::UniqueTokenInfo {
                        decimal: 8,
                        name: "OnChain".to_string(),
                        symbol: "OC".to_string(),
                        total_supply: None,
                    },
                    binding: crate::sync::token_helpers::OnchainInfoBinding::IssuanceCooccurrence,
                },
            ),
        );

        let (rows, logs) = crate::label_import::test_log_capture::capture_warnings(|| {
            owner.build_snapshot_rows().unwrap()
        });

        assert!(!logs.contains("LBL"), "no writer reads the label: {logs}");
        let row = rows
            .iter()
            .find(|row| row.cf_name == CF_TOKENS && row.key == type_hash)
            .expect("the token row");
        let row: TokenInfo = bincode::deserialize(&row.value).unwrap();
        assert_eq!(
            (row.name.as_deref(), row.symbol.as_deref(), row.decimals),
            (Some("OnChain"), Some("OC"), Some(8)),
            "the chain's fields"
        );
    }

    /// J15: one transaction's whole `TOKEN_DAILY` contribution reaches the
    /// per-token day map ONCE per (token, day) — every member cell's capacity
    /// / knowledge / live-cell delta, the transaction count, and all transfer,
    /// mint and burn records are folded on the stack first. Token T: two
    /// inputs, four outputs, five transfer legs and a mint; token U: one leg
    /// and a burn. (A mint and a burn of one token in one tx cannot both
    /// occur: `build_transfers_from_cells` nets each lock first.) A second
    /// transaction on the same day touches T's day once more.
    #[test]
    fn token_daily_map_is_updated_once_per_token_day_per_transaction() {
        let interner = IdentityInterner::default();
        let token_t = interner.intern_bytes(vec![0xc1; 32]);
        let token_u = interner.intern_bytes(vec![0xc2; 32]);
        let code =
            interner.intern_bytes(hex::decode(&crate::parser::udt::SUDT_CODE_HASH[2..]).unwrap());
        let args_t = interner.intern_bytes(vec![0x01; 32]);
        let args_u = interner.intern_bytes(vec![0x02; 32]);
        let lock_code = interner.intern_bytes(vec![0x22; 32]);
        let lock_args = interner.intern_bytes(vec![0x33; 20]);
        let locks: Vec<InternId> = (0..6u8)
            .map(|i| interner.intern_bytes(vec![0xa0 + i; 32]))
            .collect();
        let frozen = interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);
        let ts = 1_700_000_000_000;
        let day = keys::timestamp_ms_to_date(ts);

        let output =
            |tx_byte: u8, index: u32, lock: InternId, token: InternId, args, amount| CellFacts {
                outpoint: OutPointKey::new([tx_byte; 32], index),
                created_at_block: 10,
                created_by_block_dao_ar: 1,
                capacity: 200_00000000,
                lock_script_hash_id: lock,
                lock_code_hash_id: lock_code,
                lock_hash_type: 1,
                lock_args_id: lock_args,
                type_script_hash_id: Some(token),
                type_code_hash_id: Some(code),
                type_hash_type: Some(1),
                type_args_id: Some(args),
                occupied_capacity: 142_00000000,
                data_size: 16,
                data: Vec::new(),
                data_hash: None,
                udt_amount: Some(amount),
                semantic_tag: CellSemanticTag::Sudt,
                dao_state: None,
                protocol_facts: None,
            };
        let input = |cell: CellFacts| ResolvedInputFacts {
            outpoint: cell.outpoint,
            created_at_block: cell.created_at_block,
            created_by_block_dao_ar: cell.created_by_block_dao_ar,
            capacity: cell.capacity,
            occupied_capacity: cell.occupied_capacity,
            udt_amount: cell.udt_amount,
            lock_script_hash_id: cell.lock_script_hash_id,
            lock_code_hash_id: cell.lock_code_hash_id,
            lock_hash_type: cell.lock_hash_type,
            lock_args_id: cell.lock_args_id,
            type_script_hash_id: cell.type_script_hash_id,
            type_code_hash_id: cell.type_code_hash_id,
            type_hash_type: cell.type_hash_type,
            type_args_id: cell.type_args_id,
            data_size: cell.data_size,
            data_hash: None,
            semantic_tag: cell.semantic_tag,
            dao_state: None,
            dao_compensation_ars: None,
            protocol_facts: None,
        };
        let tx =
            |tx_byte: u8, inputs: Vec<ResolvedInputFacts>, cells: Vec<CellFacts>| ResolvedTxFacts {
                unread: None,
                tx_hash: [tx_byte; 32],
                block_number: 10,
                block_hash: [0x66; 32],
                timestamp_ms: ts,
                chain_time_ms: ts,
                block_dao_ar: 1,
                tx_index: 1,
                dotbit_action: None,
                resolved_inputs: inputs,
                cells: cells.into(),
            };

        let mut owner = TokenOwner::new(crate::parser::registry::Network::Mainnet);
        // Fund: A holds 1000 T, B 500 T, A 800 U.
        owner
            .apply_tx(
                &tx(
                    0x01,
                    Vec::new(),
                    vec![
                        output(0x01, 0, locks[0], token_t, args_t, 1000),
                        output(0x01, 1, locks[1], token_t, args_t, 500),
                        output(0x01, 2, locks[0], token_u, args_u, 800),
                    ],
                ),
                &ctx,
            )
            .unwrap();
        owner.daily_map_updates.clear();

        // T: A 1000 + B 500 -> C 300, D 300, E 300, F 700: legs A->C, A->D,
        // A->E, A->F 100, B->F 500, and a 100 mint to F. U: A 800 -> C 500:
        // one leg and a 300 burn.
        let big = tx(
            0x02,
            vec![
                input(output(0x01, 0, locks[0], token_t, args_t, 1000)),
                input(output(0x01, 1, locks[1], token_t, args_t, 500)),
                input(output(0x01, 2, locks[0], token_u, args_u, 800)),
            ],
            vec![
                output(0x02, 0, locks[2], token_t, args_t, 300),
                output(0x02, 1, locks[3], token_t, args_t, 300),
                output(0x02, 2, locks[4], token_t, args_t, 300),
                output(0x02, 3, locks[5], token_t, args_t, 700),
                output(0x02, 4, locks[2], token_u, args_u, 500),
            ],
        );
        let before_t = owner.daily_deltas[&vec![0xc1; 32]][&day].clone();
        let before_u = owner.daily_deltas[&vec![0xc2; 32]][&day].clone();
        owner.apply_tx(&big, &ctx).unwrap();

        let updates = |owner: &TokenOwner, byte: u8| {
            owner
                .daily_map_updates
                .get(&(vec![byte; 32], day))
                .copied()
                .unwrap_or_default()
        };
        assert_eq!(
            (updates(&owner, 0xc1), updates(&owner, 0xc2)),
            (1, 1),
            "one map update per (token, day) for the whole transaction"
        );

        // The folded contribution is exactly the per-field sum (the funding
        // transaction already minted 1500 T and 800 U that day).
        let after_t = &owner.daily_deltas[&vec![0xc1; 32]][&day];
        assert_eq!(after_t.tx_count, before_t.tx_count + 1);
        assert_eq!(after_t.transfer_tx_count, before_t.transfer_tx_count + 1);
        assert_eq!(
            (after_t.minted.clone(), after_t.mint_count),
            (TokenBalance::from(1600), before_t.mint_count + 1)
        );
        assert_eq!(after_t.burn_count, 0);
        assert_eq!(after_t.live_cells_delta, before_t.live_cells_delta + 2);
        assert_eq!(
            after_t.owned_capacity_delta,
            before_t.owned_capacity_delta + 2 * 200_00000000
        );
        assert_eq!(
            after_t.owned_knowledge_delta,
            before_t.owned_knowledge_delta + 2 * 142_00000000
        );
        let after_u = &owner.daily_deltas[&vec![0xc2; 32]][&day];
        assert_eq!(after_u.tx_count, before_u.tx_count + 1);
        assert_eq!(after_u.transfer_tx_count, before_u.transfer_tx_count + 1);
        assert_eq!(
            (
                after_u.burned.clone(),
                after_u.burn_count,
                after_u.mint_count
            ),
            (TokenBalance::from(300), 1, before_u.mint_count)
        );
        assert_eq!(after_u.live_cells_delta, before_u.live_cells_delta);
        assert_eq!(after_u.owned_capacity_delta, before_u.owned_capacity_delta);

        // Another transaction that day: one more update of T's day.
        owner
            .apply_tx(
                &tx(
                    0x03,
                    vec![input(output(0x02, 0, locks[2], token_t, args_t, 300))],
                    vec![output(0x03, 0, locks[3], token_t, args_t, 300)],
                ),
                &ctx,
            )
            .unwrap();
        assert_eq!((updates(&owner, 0xc1), updates(&owner, 0xc2)), (2, 1));
    }
}
