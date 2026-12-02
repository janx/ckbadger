//! S46: the Nervos DAO records of the cells the chain has consumed, held to
//! the node.
//!
//! For Nervos DAO cells the chain has consumed, the record each resolves to
//! states what the chain says. A deposit spent by a withdrawal request and a
//! withdrawing cell spent by a completion are each answered by the API from
//! the indexer's RECORD of the cell (its transaction detail's input phase, its
//! cell page's DAO lifecycle), never from the cell's data, which the
//! append-only store does not keep (`LiveCellInfo` holds the data's length and
//! hash): a deposit by its own `dao_deposits` row, a withdrawing cell through
//! its `dao_by_withdraw_tx` row to its deposit's row, back-checked
//! (`resolve_dao_cell_record`, the API's one resolver). The two agree with the
//! chain because the writer wrote the record from the same data; this check is
//! what holds them together afterwards (READ-J6 L4). S31 holds the LIVE DAO
//! cells to the node through the lifecycle listing; it reads neither a
//! consumed cell's record nor `dao_by_withdraw_tx`.
//!
//! ## What is drawn
//!
//! Withdrawals, each a deposit and the withdrawing cell its request
//! transaction created at the deposit's input index (RFC-0023's pairing), from
//! the NODE at one anchor block `H` (the API's tip, read first): a record the
//! store lost cannot be drawn from the store's rows, so the frame is the
//! chain's (as S45 draws tokens).
//!
//! * every withdrawal of the request transactions that withdraw two deposits
//!   or more, at or below `H` (the only place a deposit can be paired with
//!   another's request): read from the DAO history walk below, a transaction
//!   that spends a DAO cell at an input and creates one at the output of the
//!   same index, at two indices or more (a completion that makes new deposits
//!   at the indices it spends has that shape too: its cells' data tell it
//!   apart); their indices taken in the seed's order of the transactions, until
//!   [`MAX_MULTI_DEPOSIT_WITHDRAWALS`] withdrawals are held (on mainnet at
//!   block 21,154,156: 22 of that shape with 453 indices, 21 of them requests
//!   withdrawing 450 deposits, the largest 62: all held);
//! * pending at `H`: the withdrawing cells live at `H` (S31's observation of
//!   the node's live DAO cells, replayed back to `H`);
//! * completed at or below `H`: the Nervos DAO cells the node's indexer lists
//!   as consumed in `[0, H]` (`get_transactions` on the DAO type script). A
//!   drawn deposit is passed over (it is reached as its own request's
//!   deposit); a withdrawing cell is kept with its completion.
//!
//! Each kind is sorted (by block and transaction; by out point; by block,
//! transaction and input) and shuffled by the run's seed (`LcgSampler`); the
//! first `min(--sample-count, 50)` of the pending and of the completed kind
//! are held: reproducible from the chain at `H` and the seed. 50 a kind is the
//! lane's choice for the cost: about 0.2 s a withdrawal on mainnet, so a run of
//! tens of seconds; a `--sample-count` above 50 changes nothing, a lower one
//! lowers it. A withdrawal of a multi-deposit transaction that the random
//! draws do not reach is held with its withdrawing cell "not live at `H`",
//! its completion taken from its record and held to the node (below).
//!
//! ## What is compared, and where each side comes from
//!
//! The chain's side is the node's transactions (`get_transaction`): the
//! request transaction's block, its input at the request's index (the
//! deposit), each cell's data read by the one rule (`DaoParser::phase`), the
//! deposit's creating block and lock, and for a completed withdrawal the
//! completion's transaction, input and block. A node whose chain breaks
//! RFC-0023's pairing is an error, not a finding.
//!
//! The record's side is the API's (it reads the domain store's `dao_deposits`,
//! `dao_by_withdraw_tx`, `dao_by_lock_block`, headers and cell markers, the
//! append-only store's cell payloads, and the node's own database through its
//! CKB RocksDB reader; this check writes nothing anywhere):
//!
//! * the cell page of both cells (`daoInfo`): the status, the deposit block,
//!   the request block and the completion block of the record the cell
//!   resolves to. The withdrawing cell's must be its deposit's own record;
//! * the deposit's own `dao_deposits` row, read through its lock's listing
//!   (`/dao/deposits/{lock}`, one row: a cursor just before the row's
//!   `dao_by_lock_block` key, the store's own key encoding): the request's out
//!   point and the completion's transaction the row states, held to the node's
//!   directly. A seek that does not land is confirmed before it is a finding:
//!   the lock's listing is walked by the API's own cursors; the row found there
//!   at the node's deposit block is an error about the seek (an API of another
//!   cursor rule, or this check's fault), never a finding;
//! * the request transaction's detail, the deposit input's `daoPhase`: the
//!   record is a deposit's;
//! * a completed withdrawal's completion detail, the withdrawing input's
//!   `daoPhase`: the record is a request's, with the deposit block its data
//!   names.
//!
//! The record's state at `H` follows from its own blocks: a completion stated
//! above `H` is not compared. Every difference is a finding naming the cell,
//! the record and both values; there is no tolerance. A refusal by the API that
//! is the store's own statement of a disagreement (the resolver's: a request
//! row naming a deposit that does not name it back or has no row, a cell
//! recorded both ways, a consumed cell recorded neither way; the cell page's
//! lifecycle refusal of a row that contradicts itself; the lock listing's
//! refusal stating a contradiction of the drawn deposit's own row, named by its
//! key, `LISTING_STATEMENTS`) is a finding in the API's words, and the run goes
//! on. A detail refused over one of its inputs is filed under its transaction.
//! An input the detail calls a Nervos DAO cell with no `daoPhase` is an API of
//! another build than this verify: an error that says so, never a finding.
//! Any other refusal is an error; the `initializing` state (a bulk build has
//! not written its records yet) is inconclusive. The anchor is held canonical
//! after the last record read and after the completions are settled against
//! the node (a completion no longer committed is no error there: the moved
//! anchor answers), as S31 holds its anchors; a moved anchor is inconclusive.
//! A run past the suite's budget (`--entity-budget-seconds`, its RPC and record
//! allowances) is inconclusive, never a pass: the record reads ask its clock
//! too.
//!
//! It reports the rows it read of each kind, by the chain's kind at `H`, and
//! fails, besides, when the chain holds a kind the check drew and it read no
//! row of it: a check that can pass having read no `dao_by_withdraw_tx` row is
//! not this check.
//!
//! What it does not hold of a record: every amount (`capacity`, the occupied
//! capacities, the rates; the compensation's value only between the two cells
//! of a withdrawal, never recomputed), the times, `withdraw_to_output_index`;
//! a `dao_by_withdraw_tx` row keyed by a cell that is no request, and any row
//! the chain's withdrawals do not reach; a completion a record states above `H`
//! (a later run that draws the cell meets it). Deposits never consumed are
//! S31's. Only the drawn withdrawals: a lone wrong row of a completed withdrawal
//! is met when a run draws it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

use anyhow::{anyhow, bail};

use super::checks::*;
use super::dao_cells::{
    dao_type_script, fetch_transaction, observe_node_dao_cells, outpoint_key, parse_hex_quantity,
    DaoCellKind,
};
use super::entity_history::run_on_dedicated_runtime;
use super::sampling::LcgSampler;
use super::source::{
    collect_transactions, qualify_source, reverify_anchor, RunBudget, SourceAnchor,
    SourceDeclaration, SourceQualification,
};
use crate::parser::dao::{DaoParser, DaoPhase};
use crate::parser::registry::ProtocolScript;
use crate::rpc::{
    CkbRpcClient, IndexerIoType, IndexerSearchKey, IndexerTxRecord, TransactionWithStatus,
};

pub struct DaoConsumedCellsMatchNode;

/// Withdrawals held of the pending and of the completed kind, at most.
const MAX_WITHDRAWALS_PER_KIND: usize = 50;
/// Withdrawals of the multi-deposit shape held every run, at most: the
/// transactions of the shape in the seed's order, their indices in order, until
/// this many are held (450 on mainnet at block 21,154,156, every one held). An
/// index whose output is a new deposit is passed over and holds nothing.
const MAX_MULTI_DEPOSIT_WITHDRAWALS: usize = 512;
/// A lock listing's page, walked to confirm a seek that did not land.
const LOCK_LISTING_PAGE_LIMIT: u32 = 100;
/// Runaway guard: the largest lock on mainnet holds 909 rows (10 pages).
const LOCK_LISTING_MAX_PAGES: usize = 1_000;
const GET_TRANSACTIONS_PAGE_LIMIT: u32 = 1_000;
/// Runaway guard: mainnet's DAO history is ~310 pages.
const GET_TRANSACTIONS_MAX_PAGES: usize = 10_000;
/// Findings listed in full; the rest are counted.
const MAX_LISTED_FINDINGS: usize = 200;

/// What the API's one resolver of a Nervos DAO cell's record
/// (`CkbadgerStore::resolve_dao_cell_record`, `crates/ckbadger-store/src/dao_ops.rs`)
/// and the transaction detail's reading of a consumed cell by it
/// (`crates/api/src/routes/transactions.rs`, `dao_phase`) say when they refuse
/// a record: a request row naming a deposit that has no row or does not name
/// it back, a cell recorded both ways, a consumed cell recorded neither way.
/// The store's own statement that its records disagree; the real routes' tests
/// (`crates/api/tests/api_dao_consumed_cells.rs`) hold these words.
const RECORD_REFUSALS: [&str; 3] = [
    "its withdrawal index names deposit",
    "is recorded both as a deposit and as the withdrawal request of deposit",
    "records it neither as a deposit nor as a withdrawal request",
];

/// What an I/O failure of the DAO listing says (`crates/api/src/routes/dao.rs`,
/// `crates/ckbadger-store/src/dao_ops.rs`): a store that could not be read, no
/// statement of a row.
const LISTING_READ_FAILURES: [&str; 2] = ["failed to read", "failed to iterate"];

/// What the DAO listing says when a row contradicts the store
/// (`crates/api/src/routes/dao.rs` `deposit_to_response`,
/// `crates/ckbadger-store/src/dao_ops.rs` the paginator and
/// `load_dao_entry_for_index`), each naming the row's out point key: the row's
/// lifecycle refused; a block the row names with no header (`missing …`) or a
/// header's time (`invalid …`); an index row naming no row; an index row
/// whose lock or block is not its row's. Only these, naming the drawn
/// deposit, are findings; every other refusal is an error.
const LISTING_STATEMENTS: [&str; 5] = [
    "failed to derive DAO compensation for outpoint 0x",
    " header for DAO deposit 0x",
    " timestamp for DAO deposit 0x",
    "index points to missing dao deposit",
    "dao_by_lock_block stale ",
];

/// A cell by its out point.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct CellRef {
    tx_hash: String,
    index: u32,
}

impl CellRef {
    /// `0x<tx hash>:<index>`, lower case: S31's name of a cell.
    fn name(&self) -> String {
        outpoint_key(&self.tx_hash, u64::from(self.index))
    }

    fn parse(name: &str) -> anyhow::Result<Self> {
        let (tx_hash, index) = name
            .rsplit_once(':')
            .ok_or_else(|| anyhow!("'{name}' is not an out point"))?;
        Ok(Self {
            tx_hash: tx_hash.to_ascii_lowercase(),
            index: index
                .parse()
                .map_err(|e| anyhow!("'{name}' is not an out point: {e}"))?,
        })
    }

    /// The store's key of the cell's out point (`keys::encode_outpoint`).
    fn store_key(&self) -> anyhow::Result<[u8; ckbadger_store::keys::OUTPOINT_KEY_SIZE]> {
        let tx = crate::rpc::parse_hex_to_bytes(&self.tx_hash);
        anyhow::ensure!(tx.len() == 32, "{} is no transaction hash", self.tx_hash);
        let index = i16::try_from(self.index)
            .map_err(|_| anyhow!("{}: its index exceeds a stored out point's", self.name()))?;
        Ok(ckbadger_store::keys::encode_outpoint(&tx, index))
    }
}

/// The completion that spent a withdrawing cell: its transaction, the input
/// that spent the cell, its block.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Completion {
    tx_hash: String,
    input: u32,
    block: u64,
}

/// What the node says of a withdrawing cell at the anchor.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ChainCompletion {
    /// Live at the anchor.
    Unspent,
    /// Spent at or below the anchor by this completion: drawn from the node's
    /// history, or the completion its record states, confirmed by the node.
    Spent(Completion),
    /// Not live at the anchor, its spender not drawn; `refuted` says why the
    /// completion transaction its record states is not its spender on the
    /// node (it spends no such cell, it is not committed, it is unknown).
    NotLive { refuted: Option<String> },
}

/// One withdrawal as the node's transactions state it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ChainWithdrawal {
    deposit: CellRef,
    /// The block that created the deposit, which the withdrawing cell's data
    /// names.
    deposited_at: u64,
    /// The deposit cell's lock script hash.
    deposit_lock: [u8; 32],
    /// The withdrawing cell: output `i` of the request transaction, whose
    /// input `i` is the deposit.
    request: CellRef,
    requested_at: u64,
    completion: ChainCompletion,
    /// Held because its request transaction withdraws two deposits or more.
    multi: bool,
}

impl ChainWithdrawal {
    /// Pending at the anchor (its deposit's row in status 1 there), by the
    /// chain; otherwise completed at or below it (status 2).
    fn pending(&self) -> bool {
        self.completion == ChainCompletion::Unspent
    }
}

/// What the node gave the check.
#[derive(Debug, Default)]
struct ChainSample {
    /// Withdrawing cells live at the anchor.
    pending_population: usize,
    /// Nervos DAO cells consumed in `[0, anchor]`.
    consumed_population: usize,
    /// Consumed deposits drawn among them and passed over.
    passed_over: usize,
    /// Transactions at or below the anchor with a DAO input and output at two
    /// indices or more, and their indices; the indices considered until
    /// [`MAX_MULTI_DEPOSIT_WITHDRAWALS`] withdrawals were held, and the
    /// transactions among them that are requests (withdraw two deposits or
    /// more; the rest are completions that make new deposits at the indices
    /// they spend).
    multi_population: usize,
    multi_indices: usize,
    multi_considered: usize,
    multi_requests: usize,
    withdrawals: Vec<ChainWithdrawal>,
}

fn block_of(tx: &TransactionWithStatus, hash: &str) -> anyhow::Result<u64> {
    if tx.tx_status.status != "committed" {
        bail!(
            "the node's transaction {hash} is {}, not committed",
            tx.tx_status.status
        );
    }
    let raw = tx
        .tx_status
        .block_number
        .as_deref()
        .ok_or_else(|| anyhow!("the node's transaction {hash} has no block number"))?;
    parse_hex_quantity(raw, "tx_status.block_number")
}

/// The phase of the Nervos DAO cell `cell` by its data, by the one rule, its
/// creating block and its lock script hash; the cell must be the DAO's. A cell
/// outside the DAO lifecycle (`DaoPhase::Unspendable`, lane X7) is read as
/// one: each caller says what it is to it.
fn chain_phase(
    creator: &TransactionWithStatus,
    cell: &CellRef,
) -> anyhow::Result<(DaoPhase, u64, [u8; 32])> {
    let created_at = block_of(creator, &cell.tx_hash)?;
    let body = creator
        .transaction
        .as_ref()
        .ok_or_else(|| anyhow!("the node's transaction {} has no body", cell.tx_hash))?;
    let output = body
        .outputs
        .get(cell.index as usize)
        .ok_or_else(|| anyhow!("the node holds no cell {}", cell.name()))?;
    if output.type_.as_ref() != Some(&dao_type_script()) {
        bail!("the node's cell {} is not a Nervos DAO cell", cell.name());
    }
    let data = body
        .outputs_data
        .get(cell.index as usize)
        .ok_or_else(|| anyhow!("the node holds no data of cell {}", cell.name()))?;
    let hash_type =
        ckbadger_common::hash_type_from_label(&output.lock.hash_type).ok_or_else(|| {
            anyhow!(
                "the node's cell {} has a lock of hash type '{}'",
                cell.name(),
                output.lock.hash_type
            )
        })?;
    let lock = ckbadger_common::script_hash(
        &crate::rpc::parse_hex_to_bytes(&output.lock.code_hash),
        hash_type,
        &crate::rpc::parse_hex_to_bytes(&output.lock.args),
    );
    Ok((
        DaoParser::phase(&crate::rpc::parse_hex_to_bytes(data)),
        created_at,
        lock,
    ))
}

/// The cell input `input` of the node's transaction `hash` spends.
fn spent_by(tx: &TransactionWithStatus, hash: &str, input: u32) -> anyhow::Result<CellRef> {
    let previous = &tx
        .transaction
        .as_ref()
        .ok_or_else(|| anyhow!("the node's transaction {hash} has no body"))?
        .inputs
        .get(input as usize)
        .ok_or_else(|| anyhow!("the node's transaction {hash} has no input {input}"))?
        .previous_output;
    Ok(CellRef {
        tx_hash: previous.tx_hash.to_ascii_lowercase(),
        index: u32::try_from(parse_hex_quantity(
            &previous.index,
            "previous_output.index",
        )?)?,
    })
}

/// The input of the node's transaction `hash` that spends `cell`, if any.
fn input_spending(
    tx: &TransactionWithStatus,
    hash: &str,
    cell: &CellRef,
) -> anyhow::Result<Option<u32>> {
    let inputs = &tx
        .transaction
        .as_ref()
        .ok_or_else(|| anyhow!("the node's transaction {hash} has no body"))?
        .inputs;
    for index in 0..inputs.len() {
        let input = u32::try_from(index)?;
        if spent_by(tx, hash, input)? == *cell {
            return Ok(Some(input));
        }
    }
    Ok(None)
}

/// The withdrawal whose withdrawing cell is `request`, as the node states it.
async fn chain_withdrawal(
    client: &CkbRpcClient,
    budget: &mut RunBudget,
    cache: &mut HashMap<String, TransactionWithStatus>,
    request: CellRef,
    completion: ChainCompletion,
    multi: bool,
) -> anyhow::Result<ChainWithdrawal> {
    let request_tx = fetch_transaction(client, budget, cache, &request.tx_hash).await?;
    let (phase, requested_at, _) = chain_phase(&request_tx, &request)?;
    let deposit_block = match phase {
        DaoPhase::Withdrawing { deposit_block } => deposit_block,
        DaoPhase::Deposit => bail!(
            "the node's cell {} is a Nervos DAO deposit, not the withdrawing cell it was drawn as",
            request.name()
        ),
        DaoPhase::Unspendable { data_len } => bail!(
            "the node's cell {} is a Nervos DAO-typed cell of {data_len} bytes of data, outside the DAO lifecycle, not the withdrawing cell it was drawn as",
            request.name()
        ),
    };
    // RFC-0023: the withdrawing cell at output i withdraws the deposit spent
    // as input i of the same transaction.
    let deposit = spent_by(&request_tx, &request.tx_hash, request.index)?;
    let deposit_tx = fetch_transaction(client, budget, cache, &deposit.tx_hash).await?;
    let (deposit_phase, deposited_at, deposit_lock) = chain_phase(&deposit_tx, &deposit)?;
    if deposit_phase != DaoPhase::Deposit || deposit_block != deposited_at {
        bail!(
            "the node's withdrawing cell {} (deposit block {deposit_block}) spends at its input {} \
             the cell {} ({deposit_phase:?}, created in block {deposited_at}): the chain breaks \
             RFC-0023's pairing",
            request.name(),
            request.index,
            deposit.name()
        );
    }
    Ok(ChainWithdrawal {
        deposit,
        deposited_at,
        deposit_lock,
        request,
        requested_at,
        completion,
        multi,
    })
}

/// The transactions among `records` (the DAO history, inputs and outputs)
/// that withdraw two deposits or more: by the DAO's rule a deposit spent as
/// input `i` has its withdrawing cell at output `i`, so such a transaction
/// spends a DAO cell at an input and creates one at the output of the same
/// index, at two indices or more. A completion that creates a new deposit at
/// the index of the request it spends has the same shape: the cells' data tell
/// it apart later. As `(block, transaction, indices)`, sorted.
fn multi_deposit_transactions(records: &[IndexerTxRecord]) -> Vec<(u64, String, Vec<u32>)> {
    let mut sides: BTreeMap<(u64, String), (HashSet<u32>, HashSet<u32>)> = BTreeMap::new();
    for record in records {
        let side = sides
            .entry((record.block_number, record.tx_hash.to_ascii_lowercase()))
            .or_default();
        match record.io_type {
            IndexerIoType::Input => side.0.insert(record.io_index),
            IndexerIoType::Output => side.1.insert(record.io_index),
        };
    }
    sides
        .into_iter()
        .filter_map(|((block, tx), (inputs, outputs))| {
            let mut both: Vec<u32> = inputs.intersection(&outputs).copied().collect();
            both.sort_unstable();
            (both.len() >= 2).then_some((block, tx, both))
        })
        .collect()
}

/// Draw the withdrawals of every kind from the node at `anchor`.
/// `Ok(Err(reason))` is an inconclusive source.
async fn sample_chain(
    client: &CkbRpcClient,
    budget: &mut RunBudget,
    anchor: u64,
    per_kind: usize,
    seed: u64,
) -> anyhow::Result<Result<ChainSample, String>> {
    let observed = match observe_node_dao_cells(client, budget, anchor, anchor).await? {
        Ok(observed) => observed,
        Err(reason) => return Ok(Err(reason)),
    };
    let mut pending: Vec<CellRef> = observed
        .cells_at(anchor)?
        .iter()
        .filter(|(_, cell)| matches!(cell.kind, DaoCellKind::Request { .. }))
        .map(|(name, _)| CellRef::parse(name))
        .collect::<anyhow::Result<_>>()?;
    pending.sort();
    let live: HashSet<CellRef> = pending.iter().cloned().collect();

    let history = collect_transactions(
        client,
        &IndexerSearchKey::exact_type(dao_type_script(), Some((0, anchor + 1))),
        GET_TRANSACTIONS_PAGE_LIMIT,
        GET_TRANSACTIONS_MAX_PAGES,
        budget,
    )
    .await?;
    if !history.complete {
        return Ok(Err(budget.exhausted().unwrap_or_else(|| {
            format!("the DAO history to block {anchor} was not enumerated completely")
        })));
    }
    let mut consumed: Vec<(u64, String, u32)> = history
        .records
        .iter()
        .filter(|record| record.io_type == IndexerIoType::Input)
        .map(|record| {
            (
                record.block_number,
                record.tx_hash.to_ascii_lowercase(),
                record.io_index,
            )
        })
        .collect();
    consumed.sort();
    consumed.dedup();
    let mut multi = multi_deposit_transactions(&history.records);

    let mut sampler = LcgSampler::new(seed);
    sampler.shuffle(&mut multi);
    sampler.shuffle(&mut pending);
    sampler.shuffle(&mut consumed);

    let mut sample = ChainSample {
        pending_population: pending.len(),
        consumed_population: consumed.len(),
        multi_population: multi.len(),
        multi_indices: multi.iter().map(|(_, _, indices)| indices.len()).sum(),
        ..ChainSample::default()
    };
    let mut cache: HashMap<String, TransactionWithStatus> = HashMap::new();
    let mut held: HashMap<CellRef, usize> = HashMap::new();

    // the multi-deposit kind is drawn first: every withdrawal held so far is its
    for (_, tx_hash, indices) in multi {
        if sample.withdrawals.len() == MAX_MULTI_DEPOSIT_WITHDRAWALS {
            break;
        }
        let before = sample.withdrawals.len();
        let tx = fetch_transaction(client, budget, &mut cache, &tx_hash).await?;
        for index in indices {
            if sample.withdrawals.len() == MAX_MULTI_DEPOSIT_WITHDRAWALS {
                break;
            }
            sample.multi_considered += 1;
            if let Some(reason) = budget.exhausted() {
                return Ok(Err(reason));
            }
            let request = CellRef {
                tx_hash: tx_hash.clone(),
                index,
            };
            match chain_phase(&tx, &request)?.0 {
                DaoPhase::Withdrawing { .. } => {}
                // a completion that made a new deposit at the index it spends
                DaoPhase::Deposit => continue,
                // a cell outside the DAO lifecycle at the index of a completion
                // (lane X7: 32 places from a deposit the transaction withdraws,
                // which the DAO script passes over): no withdrawal
                DaoPhase::Unspendable { .. } => continue,
            }
            let completion = if live.contains(&request) {
                ChainCompletion::Unspent
            } else {
                ChainCompletion::NotLive { refuted: None }
            };
            let withdrawal = chain_withdrawal(
                client,
                budget,
                &mut cache,
                request.clone(),
                completion,
                true,
            )
            .await?;
            held.insert(request, sample.withdrawals.len());
            sample.withdrawals.push(withdrawal);
        }
        if sample.withdrawals.len() > before {
            sample.multi_requests += 1;
        }
    }
    let mut drawn = 0;
    for request in pending {
        if drawn == per_kind {
            break;
        }
        if held.contains_key(&request) {
            continue;
        }
        if let Some(reason) = budget.exhausted() {
            return Ok(Err(reason));
        }
        let withdrawal = chain_withdrawal(
            client,
            budget,
            &mut cache,
            request.clone(),
            ChainCompletion::Unspent,
            false,
        )
        .await?;
        held.insert(request, sample.withdrawals.len());
        sample.withdrawals.push(withdrawal);
        drawn += 1;
    }
    let mut drawn = 0;
    for (block, tx_hash, input) in consumed {
        if drawn == per_kind {
            break;
        }
        if let Some(reason) = budget.exhausted() {
            return Ok(Err(reason));
        }
        let spender = fetch_transaction(client, budget, &mut cache, &tx_hash).await?;
        let spent = spent_by(&spender, &tx_hash, input)?;
        let creator = fetch_transaction(client, budget, &mut cache, &spent.tx_hash).await?;
        match chain_phase(&creator, &spent)?.0 {
            DaoPhase::Withdrawing { .. } => {}
            DaoPhase::Deposit => {
                sample.passed_over += 1;
                continue;
            }
            // The DAO script refuses a DAO input whose data is not 8 bytes: a
            // history that spends one is no chain this check can hold.
            DaoPhase::Unspendable { data_len } => bail!(
                "the node's history spends {} (in {tx_hash}), a Nervos DAO-typed cell of {data_len} bytes of data, outside the DAO lifecycle: the Nervos DAO script refuses such an input",
                spent.name()
            ),
        }
        let completion = ChainCompletion::Spent(Completion {
            tx_hash,
            input,
            block,
        });
        match held.get(&spent) {
            // a multi-deposit transaction's withdrawal the history reaches:
            // its completion is the node's own
            Some(&at) => sample.withdrawals[at].completion = completion,
            None => {
                let withdrawal =
                    chain_withdrawal(client, budget, &mut cache, spent.clone(), completion, false)
                        .await?;
                held.insert(spent, sample.withdrawals.len());
                sample.withdrawals.push(withdrawal);
                drawn += 1;
            }
        }
    }
    Ok(Ok(sample))
}

/// Settle the withdrawals the node's history did not reach as spent: the
/// completion each one's row states, held to the node (its transaction,
/// committed, spends the withdrawing cell); a stated transaction that spends no
/// such cell, is not committed or is unknown to the node is `refuted` (never an
/// error: after a reorg the anchor's re-verification, made after this, answers
/// for the run), an unstated one leaves it not live.
async fn settle_completions(
    client: &CkbRpcClient,
    budget: &mut RunBudget,
    withdrawals: &mut [ChainWithdrawal],
    claims: &[Option<String>],
) -> anyhow::Result<()> {
    for (withdrawal, claim) in withdrawals.iter_mut().zip(claims) {
        let (ChainCompletion::NotLive { .. }, Some(tx_hash)) = (&withdrawal.completion, claim)
        else {
            continue;
        };
        budget.charge_request();
        let refuted = |why: String| ChainCompletion::NotLive { refuted: Some(why) };
        let Some(tx) = client.get_transaction(tx_hash).await? else {
            withdrawal.completion = refuted(format!("{tx_hash} is unknown to the node"));
            continue;
        };
        if tx.tx_status.status != "committed" {
            withdrawal.completion = refuted(format!(
                "{tx_hash} is not committed on the node ({})",
                tx.tx_status.status
            ));
            continue;
        }
        withdrawal.completion = match input_spending(&tx, tx_hash, &withdrawal.request)? {
            Some(input) => ChainCompletion::Spent(Completion {
                tx_hash: tx_hash.to_ascii_lowercase(),
                input,
                block: block_of(&tx, tx_hash)?,
            }),
            None => refuted(format!(
                "{tx_hash} spends no cell {}",
                withdrawal.request.name()
            )),
        };
    }
    Ok(())
}

// ── What the API answers ──────────────────────────────────────────────────

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct LiveSummaryTip {
    tip: SummaryTip,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct SummaryTip {
    block: i64,
    hash: String,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CellPage {
    dao_info: Option<DaoRecord>,
}

/// The record a cell resolves to, as its cell page states it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DaoRecord {
    dao_status: String,
    deposit_block_number: i64,
    withdraw_request_block: Option<i64>,
    withdraw_block: Option<i64>,
    compensation: String,
    compensation_state: String,
}

impl DaoRecord {
    /// Whether two cells' records are one: every stated field alike (the
    /// compensation of a record still accruing moves with the tip each page
    /// is read at, and is left out).
    fn same_as(&self, other: &Self) -> bool {
        let accruing = self.compensation_state == "accruing";
        self.dao_status == other.dao_status
            && self.deposit_block_number == other.deposit_block_number
            && self.withdraw_request_block == other.withdraw_request_block
            && self.withdraw_block == other.withdraw_block
            && self.compensation_state == other.compensation_state
            && (accruing || self.compensation == other.compensation)
    }

    fn describe(&self) -> String {
        format!(
            "status {}, deposit block {}, request block {}, withdraw block {}, compensation {} ({})",
            self.dao_status,
            self.deposit_block_number,
            optional(self.withdraw_request_block),
            optional(self.withdraw_block),
            self.compensation,
            self.compensation_state
        )
    }
}

fn optional(block: Option<i64>) -> String {
    block.map_or_else(|| "none".to_string(), |block| block.to_string())
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct TransactionDetail {
    inputs: Vec<DetailInput>,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DetailInput {
    previous_output: Option<DetailOutPoint>,
    cell_type: Option<String>,
    dao_phase: Option<DetailPhase>,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DetailOutPoint {
    tx_hash: String,
    index: i64,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DetailPhase {
    phase: String,
    deposit_block: Option<String>,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct LockPage {
    data: Vec<LockRow>,
    next_cursor: Option<String>,
}

/// A deposit's `dao_deposits` row as its lock's listing states it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct LockRow {
    tx_hash: String,
    output_index: i64,
    deposit_block_number: i64,
    withdraw_request_tx_hash: Option<String>,
    withdraw_request_output_index: Option<i64>,
    withdraw_block: Option<i64>,
    withdraw_tx_hash: Option<String>,
}

impl LockRow {
    fn names(&self, cell: &CellRef) -> bool {
        self.tx_hash.eq_ignore_ascii_case(&cell.tx_hash)
            && self.output_index == i64::from(cell.index)
    }

    fn request(&self) -> Option<String> {
        Some(outpoint_key(
            self.withdraw_request_tx_hash.as_deref()?,
            u64::try_from(self.withdraw_request_output_index?).ok()?,
        ))
    }
}

/// What a cell page said of a cell's record.
#[derive(Debug, Clone, PartialEq, Eq)]
enum RecordRead {
    Stated(DaoRecord),
    /// The page states no Nervos DAO record of the cell.
    Unrecorded,
    /// The API refused, stating a disagreement in the store (its words).
    Refused(String),
}

/// What the deposit's lock listing said of its row.
#[derive(Debug, Clone, PartialEq, Eq)]
enum LockRead {
    Row(LockRow),
    /// The listing, walked whole by its own cursors (its rows and pages),
    /// holds no row of the deposit.
    NotListed {
        rows: usize,
        pages: usize,
    },
    /// The listing refused, stating a disagreement in the store (its words).
    Refused(String),
}

/// What a transaction detail said of one input's phase, read from its record.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PhaseRead {
    Deposit,
    Withdrawing {
        deposit_block: u64,
    },
    /// The detail states no Nervos DAO phase for an input it does not call a
    /// Nervos DAO cell: the store does not hold the input as one.
    NoPhase,
    /// The detail is refused over one of its inputs (the API's words).
    Refused(String),
    /// A bulk build has not written the records yet.
    Initializing(String),
}

/// A refusal of the cell page of `cell` that states a disagreement in the
/// store (its message), or an error for any other: the resolver's words; the
/// page's own refusals of the cell's record (`lookup_dao_info`,
/// `crates/api/src/routes/cells.rs`, which name the cell as `DAO cell <out
/// point> `: a row that contradicts itself, a status it does not know, a block
/// it names that has no header), but a header that could not be read; or no
/// such cell (404).
fn page_refusal(
    path: &str,
    cell: &CellRef,
    status: u16,
    error: &str,
    message: String,
) -> anyhow::Result<String> {
    let resolver = RECORD_REFUSALS.iter().any(|words| message.contains(words));
    let of_the_record = message.starts_with(&format!("DAO cell {} ", cell.name()))
        && !message.contains(" header read: ");
    if status == 404 || (status == 500 && (resolver || of_the_record)) {
        Ok(message)
    } else {
        bail!("GET {path} returned {status} {error}: {message}")
    }
}

/// A refusal of a transaction detail that states a disagreement in the store
/// (the resolver's words, or no such transaction), or an error for any other.
fn detail_refusal(path: &str, status: u16, error: &str, message: String) -> anyhow::Result<String> {
    let resolver = RECORD_REFUSALS.iter().any(|words| message.contains(words));
    if status == 404 || (status == 500 && resolver) {
        Ok(message)
    } else {
        bail!("GET {path} returned {status} {error}: {message}")
    }
}

/// A refusal of a lock's DAO listing that states a contradiction of the drawn
/// deposit's own row ([`LISTING_STATEMENTS`], naming its out point key; a
/// store it could not read is none), or an error for any other: a raw store
/// error, a statement of another row (the API reads `limit + 1` rows), any
/// other status.
fn listing_refusal(
    path: &str,
    deposit: &CellRef,
    status: u16,
    error: &str,
    message: String,
) -> anyhow::Result<String> {
    let key = format!("0x{}", hex::encode(deposit.store_key()?));
    let message_lower = message.to_ascii_lowercase();
    let statement = LISTING_STATEMENTS
        .iter()
        .any(|words| message.contains(words))
        && message_lower.contains(&key)
        && !LISTING_READ_FAILURES
            .iter()
            .any(|words| message.contains(words));
    if status == 500 && statement {
        Ok(message)
    } else {
        bail!("GET {path} returned {status} {error}: {message}")
    }
}

/// The record `cell` resolves to, by its cell page.
fn read_record(ctx: &CheckContext, cell: &CellRef) -> anyhow::Result<RecordRead> {
    let path = format!("cells/{}/{}", cell.tx_hash, cell.index);
    Ok(match api_get_answer::<CellPage>(ctx, &path)? {
        ApiAnswer::Body(page) => page
            .dao_info
            .map_or(RecordRead::Unrecorded, RecordRead::Stated),
        ApiAnswer::Refused {
            status,
            error,
            message,
        } => RecordRead::Refused(page_refusal(&path, cell, status, &error, message)?),
    })
}

/// The key just before `key` (big-endian minus one): an exclusive cursor at
/// which a listing's next row is the row of `key`.
fn key_before(key: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut before = key.to_vec();
    for byte in before.iter_mut().rev() {
        if *byte > 0 {
            *byte -= 1;
            return Ok(before);
        }
        *byte = 0xff;
    }
    bail!("no key comes before 0x{}", hex::encode(key))
}

/// The deposit's own row, read through its lock's listing: one row, after a
/// cursor just before its `dao_by_lock_block` key (`keys::encode_dao_by_lock_block_key`,
/// the store's own encoding of the listing's cursor; its wire form, `0x` and
/// the key's hex, and its meaning, rows after it, are restated here, tied to
/// the API by the route tests of one build).
///
/// A seek that does not land is confirmed before it is a finding
/// ([`walk_lock_listing`]). The walk answers one question, whether the
/// listing holds the row; it supplies no fact to compare where the seek
/// landed: a row it finds at the node's deposit block ends the run as an error
/// about the seek, and a row it finds at another block is compared exactly as
/// a row the seek found (the row's facts are compared one way, wherever it was
/// read).
fn read_lock_row(ctx: &CheckContext, withdrawal: &ChainWithdrawal) -> anyhow::Result<LockRead> {
    let key = ckbadger_store::keys::encode_dao_by_lock_block_key(
        &withdrawal.deposit_lock,
        i64::try_from(withdrawal.deposited_at)?,
        &withdrawal.deposit.store_key()?,
    );
    let lock = format!("0x{}", hex::encode(withdrawal.deposit_lock));
    let cursor = format!("0x{}", hex::encode(key_before(&key)?));
    let path = format!("dao/deposits/{}?limit=1&cursor={}", lock, cursor);
    let page = match api_get_answer::<LockPage>(ctx, &path)? {
        ApiAnswer::Body(page) => page,
        ApiAnswer::Refused {
            status,
            error,
            message,
        } => {
            return Ok(LockRead::Refused(listing_refusal(
                &path,
                &withdrawal.deposit,
                status,
                &error,
                message,
            )?))
        }
    };
    if let Some(row) = page
        .data
        .into_iter()
        .next()
        .filter(|row| row.names(&withdrawal.deposit))
    {
        return Ok(LockRead::Row(row));
    }
    match walk_lock_listing(ctx, &lock, &withdrawal.deposit)? {
        LockWalk::Found(row) if row.deposit_block_number == withdrawal.deposited_at as i64 => {
            bail!(
                "the listing of lock {lock} holds the row of {} at block {} (walked by its own \
             cursors), but the seek by this verify's cursor ({cursor}) did not land on it: the \
             API's cursor is not what this verify builds (an API of another build, or this \
             check's cursor is built wrongly); no finding is made of it",
                withdrawal.deposit.name(),
                withdrawal.deposited_at
            )
        }
        LockWalk::Found(row) => Ok(LockRead::Row(row)),
        LockWalk::NotFound { rows, pages } => Ok(LockRead::NotListed { rows, pages }),
        LockWalk::Refused(message) => Ok(LockRead::Refused(message)),
    }
}

/// What a walk of a lock's listing found of a deposit's row.
enum LockWalk {
    Found(LockRow),
    NotFound {
        rows: usize,
        pages: usize,
    },
    /// The listing refused, stating a contradiction of the deposit's own row.
    Refused(String),
}

/// Walk the listing of `lock` from its first page by the API's own cursors
/// (`nextCursor`), until the row of `deposit` or the end. A cursor that
/// repeats, or more than [`LOCK_LISTING_MAX_PAGES`] pages, is an error.
fn walk_lock_listing(
    ctx: &CheckContext,
    lock: &str,
    deposit: &CellRef,
) -> anyhow::Result<LockWalk> {
    let mut cursor: Option<String> = None;
    let mut seen: HashSet<String> = HashSet::new();
    let mut rows = 0;
    for pages in 1..=LOCK_LISTING_MAX_PAGES {
        let path = match cursor.as_deref() {
            Some(next) => format!(
                "dao/deposits/{}?limit={}&cursor={}",
                lock, LOCK_LISTING_PAGE_LIMIT, next
            ),
            None => format!("dao/deposits/{}?limit={}", lock, LOCK_LISTING_PAGE_LIMIT),
        };
        let page = match api_get_answer::<LockPage>(ctx, &path)? {
            ApiAnswer::Body(page) => page,
            ApiAnswer::Refused {
                status,
                error,
                message,
            } => {
                return Ok(LockWalk::Refused(listing_refusal(
                    &path, deposit, status, &error, message,
                )?))
            }
        };
        rows += page.data.len();
        if let Some(row) = page.data.into_iter().find(|row| row.names(deposit)) {
            return Ok(LockWalk::Found(row));
        }
        match page.next_cursor {
            None => return Ok(LockWalk::NotFound { rows, pages }),
            Some(next) => {
                if !seen.insert(next.clone()) {
                    bail!("GET {path}: the listing's cursor {next} repeats: it does not advance");
                }
                cursor = Some(next);
            }
        }
    }
    bail!(
        "the listing of lock {lock} did not end within {LOCK_LISTING_MAX_PAGES} pages of \
         {LOCK_LISTING_PAGE_LIMIT}"
    )
}

/// The answers of the transaction details read, by transaction: each read
/// once (a request transaction can hold the deposits of several withdrawals).
type Details = HashMap<String, ApiAnswer<TransactionDetail>>;

/// The phase `row` (input `input` of the detail of `tx_hash`) states. An
/// input the detail calls a Nervos DAO cell (`cellType`, the one class
/// vocabulary, `ProtocolScript::Dao`) with no `daoPhase` is an API of a build
/// before the input `daoPhase`: an error, never the store's statement.
fn phase_of(
    api_url: &str,
    tx_hash: &str,
    input: u32,
    row: &DetailInput,
) -> anyhow::Result<PhaseRead> {
    let path = format!("transactions/{tx_hash}/detail");
    Ok(match &row.dao_phase {
        None if row.cell_type.as_deref() == Some(ProtocolScript::Dao.slug()) => bail!(
            "the API at {api_url} answers no daoPhase for a Nervos DAO input (input {input} of \
             transaction {tx_hash}, cellType {}): it is another build than this verify; restart \
             the API with this build",
            ProtocolScript::Dao.slug()
        ),
        None => PhaseRead::NoPhase,
        Some(phase) if phase.phase == "deposit" => PhaseRead::Deposit,
        Some(phase) if phase.phase == "withdrawing" => {
            let raw = phase.deposit_block.as_deref().ok_or_else(|| {
                anyhow!("GET {path}: input {input} is withdrawing with no deposit block")
            })?;
            PhaseRead::Withdrawing {
                deposit_block: raw
                    .parse()
                    .map_err(|e| anyhow!("GET {path}: deposit block '{raw}': {e}"))?,
            }
        }
        // A cell in no DAO lifecycle (lane X7) cannot be spent: an input the
        // detail reads as one is no input of a valid chain.
        Some(phase) if phase.phase == "unspendable" => bail!(
            "GET {path}: input {input} is read as a Nervos DAO-typed cell in no DAO lifecycle \
             (unspendable), which the Nervos DAO script refuses to spend"
        ),
        Some(phase) => bail!(
            "GET {path}: input {input} has an unknown phase '{}'",
            phase.phase
        ),
    })
}

/// The detail of `tx_hash`, read once.
fn detail<'d>(
    ctx: &CheckContext,
    details: &'d mut Details,
    tx_hash: &str,
) -> anyhow::Result<&'d ApiAnswer<TransactionDetail>> {
    let path = format!("transactions/{}/detail", tx_hash);
    if !details.contains_key(tx_hash) {
        let answer = api_get_answer::<TransactionDetail>(ctx, &path)?;
        details.insert(tx_hash.to_string(), answer);
    }
    Ok(&details[tx_hash])
}

/// The phase the detail of `tx_hash` states for the input that spends
/// `spends`: at `input` where the node says so (it must be there), or, with
/// `None`, wherever the detail lists it (`Ok(None)`: it lists no such input).
fn read_input_phase(
    ctx: &CheckContext,
    details: &mut Details,
    tx_hash: &str,
    input: Option<u32>,
    spends: &CellRef,
) -> anyhow::Result<Option<PhaseRead>> {
    let path = format!("transactions/{tx_hash}/detail");
    let detail = match detail(ctx, details, tx_hash)? {
        ApiAnswer::Body(detail) => detail,
        ApiAnswer::Refused {
            status,
            error,
            message,
        } => {
            if *status == 503 && error == "initializing" {
                return Ok(Some(PhaseRead::Initializing(message.clone())));
            }
            return Ok(Some(PhaseRead::Refused(detail_refusal(
                &path,
                *status,
                error,
                message.clone(),
            )?)));
        }
    };
    let spends_cell = |row: &DetailInput| {
        row.previous_output.as_ref().is_some_and(|previous| {
            previous.tx_hash.eq_ignore_ascii_case(&spends.tx_hash)
                && previous.index == i64::from(spends.index)
        })
    };
    let at = match input {
        Some(input) => {
            let row = detail
                .inputs
                .get(input as usize)
                .ok_or_else(|| anyhow!("GET {path}: no input {input}"))?;
            if !spends_cell(row) {
                bail!(
                    "GET {path}: input {input} spends {:?}, the node's spends {}",
                    row.previous_output
                        .as_ref()
                        .map(|p| format!("{}:{}", p.tx_hash, p.index)),
                    spends.name()
                );
            }
            input
        }
        None => match detail.inputs.iter().position(spends_cell) {
            Some(at) => u32::try_from(at)?,
            None => return Ok(None),
        },
    };
    phase_of(&ctx.api_url, tx_hash, at, &detail.inputs[at as usize]).map(Some)
}

/// Everything the API said of one withdrawal.
#[derive(Debug, Clone, PartialEq, Eq)]
struct WithdrawalReads {
    deposit: RecordRead,
    request: RecordRead,
    lock_row: LockRead,
    /// The request transaction's deposit input.
    deposit_phase: PhaseRead,
    /// The completion's withdrawing input: the node's completion, or the one
    /// the deposit's row states for a withdrawing cell not live at the anchor
    /// whose spender the draw did not reach; `None` where there is none to
    /// read (pending, or no completion stated, or its detail lists no such
    /// input).
    request_phase: Option<PhaseRead>,
}

impl WithdrawalReads {
    /// The completion transaction the deposit's row states at or below the
    /// anchor.
    fn claimed_completion(&self, anchor: u64) -> Option<String> {
        let LockRead::Row(row) = &self.lock_row else {
            return None;
        };
        let block = row.withdraw_block?;
        (block <= anchor as i64)
            .then(|| row.withdraw_tx_hash.clone())
            .flatten()
    }
}

fn read_withdrawal(
    ctx: &CheckContext,
    details: &mut Details,
    withdrawal: &ChainWithdrawal,
    anchor: u64,
) -> anyhow::Result<WithdrawalReads> {
    let deposit = read_record(ctx, &withdrawal.deposit)?;
    let request = read_record(ctx, &withdrawal.request)?;
    let lock_row = read_lock_row(ctx, withdrawal)?;
    let deposit_phase = read_input_phase(
        ctx,
        details,
        &withdrawal.request.tx_hash,
        Some(withdrawal.request.index),
        &withdrawal.deposit,
    )?
    .ok_or_else(|| anyhow!("a detail read at an input always answers"))?;
    let mut reads = WithdrawalReads {
        deposit,
        request,
        lock_row,
        deposit_phase,
        request_phase: None,
    };
    reads.request_phase = match &withdrawal.completion {
        ChainCompletion::Unspent => None,
        ChainCompletion::Spent(completion) => read_input_phase(
            ctx,
            details,
            &completion.tx_hash,
            Some(completion.input),
            &withdrawal.request,
        )?,
        ChainCompletion::NotLive { .. } => match reads.claimed_completion(anchor) {
            Some(claim) => read_input_phase(ctx, details, &claim, None, &withdrawal.request)?,
            None => None,
        },
    };
    Ok(reads)
}

// ── The comparison ────────────────────────────────────────────────────────

/// Every difference between a stated record and the node's withdrawal at
/// `anchor`; `who` names the record.
fn record_differences(
    who: &str,
    record: &DaoRecord,
    chain: &ChainWithdrawal,
    anchor: u64,
) -> Vec<String> {
    let (deposit, request) = (chain.deposit.name(), chain.request.name());
    let mut differences = Vec::new();
    if record.deposit_block_number != chain.deposited_at as i64 {
        differences.push(format!(
            "{who} states deposit block {}; the node created the deposit {deposit} in block {}, \
             the block its withdrawing cell's data names",
            record.deposit_block_number, chain.deposited_at
        ));
    }
    if record.withdraw_request_block != Some(chain.requested_at as i64) {
        differences.push(format!(
            "{who} states request block {}; the node's transaction {} spent the deposit {deposit} \
             in block {}, creating {request}",
            optional(record.withdraw_request_block),
            chain.request.tx_hash,
            chain.requested_at
        ));
    }
    let consistent = matches!(
        (record.dao_status.as_str(), record.withdraw_block),
        ("withdrawing", None) | ("withdrawn", Some(_))
    );
    if record.dao_status == "deposited" {
        differences.push(format!(
            "{who} states status deposited; the node's transaction {} spent the deposit {deposit} \
             in block {}",
            chain.request.tx_hash, chain.requested_at
        ));
    } else if !consistent {
        differences.push(format!(
            "{who} states status {} with withdraw block {}: the record contradicts itself",
            record.dao_status,
            optional(record.withdraw_block)
        ));
    } else {
        let stated = record
            .withdraw_block
            .filter(|block| *block <= anchor as i64);
        match (stated, &chain.completion) {
            (None, ChainCompletion::Unspent) => {}
            (Some(block), ChainCompletion::Spent(completion))
                if block == completion.block as i64 => {}
            (None, ChainCompletion::Spent(completion)) => differences.push(format!(
                "{who} states no completion at or below block {anchor} (status {}, withdraw block \
                 {}); the node's transaction {} spent the withdrawing cell {request} in block {}",
                record.dao_status,
                optional(record.withdraw_block),
                completion.tx_hash,
                completion.block
            )),
            (None, ChainCompletion::NotLive { .. }) => differences.push(format!(
                "{who} states no completion at or below block {anchor} (status {}, withdraw block \
                 {}); the node's withdrawing cell {request} is not live at block {anchor}: spent at \
                 or below it",
                record.dao_status,
                optional(record.withdraw_block)
            )),
            (Some(block), ChainCompletion::Unspent) => differences.push(format!(
                "{who} states a completion in block {block}; the node's withdrawing cell {request} \
                 is unspent at block {anchor}"
            )),
            (Some(block), ChainCompletion::Spent(completion)) => differences.push(format!(
                "{who} states a completion in block {block}; the node's transaction {} spent the \
                 withdrawing cell {request} in block {}",
                completion.tx_hash, completion.block
            )),
            // the completion it states is held to the node by its
            // transaction, through the deposit's row
            (Some(_), ChainCompletion::NotLive { .. }) => {}
        }
    }
    differences
}

fn read_differences(
    read: &RecordRead,
    who: &str,
    chain: &ChainWithdrawal,
    anchor: u64,
) -> Vec<String> {
    match read {
        RecordRead::Stated(record) => record_differences(who, record, chain, anchor),
        RecordRead::Unrecorded => vec![format!(
            "the store records it neither as a deposit nor as a withdrawal request (its cell page \
             states no Nervos DAO record); the node's transaction {} created {} from the deposit \
             {} in block {}",
            chain.request.tx_hash,
            chain.request.name(),
            chain.deposit.name(),
            chain.requested_at
        )],
        RecordRead::Refused(message) => vec![format!("its cell page is refused: {message}")],
    }
}

/// Every difference between the deposit's row, as its lock's listing states
/// it, and the node: the request's out point and the completion's transaction.
fn lock_row_differences(read: &LockRead, chain: &ChainWithdrawal, anchor: u64) -> Vec<String> {
    let (deposit, request) = (chain.deposit.name(), chain.request.name());
    let lock = format!("0x{}", hex::encode(chain.deposit_lock));
    let row = match read {
        LockRead::Row(row) => row,
        LockRead::NotListed { rows, pages } => {
            return vec![format!(
                "the listing of its lock {lock}, walked whole by its own cursors ({rows} row(s) in \
                 {pages} page(s)), holds no row of it: its row is missing from the lock's index, or \
                 it is listed under another lock (the row's lock is not the cell's lock on the \
                 node). Neither of the other two causes of a seek that misses: a row of it at \
                 another deposit block than the node's would be in this walk, and the seek's own \
                 miss is ruled out by it"
            )]
        }
        LockRead::Refused(message) => {
            return vec![format!(
                "the listing of its lock {lock} is refused: {message}"
            )]
        }
    };
    let who = format!("the dao_deposits row of {deposit}, read through its lock's listing,");
    let mut differences = Vec::new();
    let named = row.request();
    if named.as_deref() != Some(request.as_str()) {
        differences.push(format!(
            "{who} names request {}; the node's transaction {} spent the deposit at its input {}, \
             creating its request {request}",
            named.as_deref().unwrap_or("none"),
            chain.request.tx_hash,
            chain.request.index
        ));
    }
    let stated = row
        .withdraw_block
        .filter(|block| *block <= anchor as i64)
        .and_then(|block| Some((block, row.withdraw_tx_hash.clone()?)));
    match (&chain.completion, stated) {
        (ChainCompletion::Spent(completion), Some((block, tx)))
            if !tx.eq_ignore_ascii_case(&completion.tx_hash) =>
        {
            differences.push(format!(
                "{who} states completion transaction {tx} (block {block}); the node's transaction \
                 {} spent its request {request} in block {}",
                completion.tx_hash, completion.block
            ))
        }
        (
            ChainCompletion::NotLive {
                refuted: Some(refuted),
            },
            Some((block, tx)),
        ) => differences.push(format!(
            "{who} states completion transaction {tx} (block {block}); on the node {refuted}, and \
             {request} is not live at block {anchor}"
        )),
        _ => {}
    }
    differences
}

fn phase_difference(read: &PhaseRead, expected: DaoPhase) -> Option<String> {
    match (read, expected) {
        (PhaseRead::Deposit, DaoPhase::Deposit) => None,
        (
            PhaseRead::Withdrawing { deposit_block },
            DaoPhase::Withdrawing {
                deposit_block: data,
            },
        ) if *deposit_block == data => None,
        (PhaseRead::Withdrawing { deposit_block }, DaoPhase::Deposit) => Some(format!(
            "reads it as a withdrawing cell of deposit block {deposit_block} (the record it \
             resolves to is a request's); its data on the node says a deposit"
        )),
        (
            PhaseRead::Withdrawing { deposit_block },
            DaoPhase::Withdrawing {
                deposit_block: data,
            },
        ) => Some(format!(
            "reads it as withdrawing the deposit of block {deposit_block}; its data on the node \
             names deposit block {data}"
        )),
        (PhaseRead::Deposit, DaoPhase::Withdrawing { deposit_block }) => Some(format!(
            "reads it as a deposit (the record it resolves to is a deposit's); its data on the \
             node names its deposit's block {deposit_block}"
        )),
        // A held withdrawal's cells are a deposit and its withdrawing cell on
        // the node (`chain_withdrawal` refuses any other); a cell in no DAO
        // lifecycle is never one of them, and is said as what the node holds.
        (
            PhaseRead::Deposit | PhaseRead::Withdrawing { .. },
            DaoPhase::Unspendable { data_len },
        ) => Some(format!(
            "reads it as a Nervos DAO lifecycle cell; its data on the node is {data_len} bytes, a \
             cell in no DAO lifecycle"
        )),
        (PhaseRead::NoPhase, _) => Some(
            "states no Nervos DAO phase for it and does not call it a Nervos DAO cell: the store \
             does not hold it as one"
                .to_string(),
        ),
        (PhaseRead::Refused(_) | PhaseRead::Initializing(_), _) => None,
    }
}

/// Every finding of one withdrawal, by entity: a cell, or a transaction whose
/// detail is refused (`transaction <hash>`).
fn compare_withdrawal(
    chain: &ChainWithdrawal,
    reads: &WithdrawalReads,
    anchor: u64,
) -> BTreeMap<String, Vec<String>> {
    let (deposit, request) = (chain.deposit.name(), chain.request.name());
    let mut findings: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let deposit_record = format!("the dao_deposits row of {deposit}");
    let request_record = "the record it resolves to through its dao_by_withdraw_tx row";

    findings
        .entry(deposit.clone())
        .or_default()
        .extend(read_differences(
            &reads.deposit,
            &deposit_record,
            chain,
            anchor,
        ));
    findings
        .entry(deposit.clone())
        .or_default()
        .extend(lock_row_differences(&reads.lock_row, chain, anchor));
    findings
        .entry(request.clone())
        .or_default()
        .extend(read_differences(
            &reads.request,
            request_record,
            chain,
            anchor,
        ));
    if let (RecordRead::Stated(of_deposit), RecordRead::Stated(of_request)) =
        (&reads.deposit, &reads.request)
    {
        if !of_request.same_as(of_deposit) {
            findings.entry(request.clone()).or_default().push(format!(
                "{request_record} is not its deposit {deposit}'s: it states {}, the deposit's row \
                 {}",
                of_request.describe(),
                of_deposit.describe()
            ));
        }
    }
    let mut phase = |read: &PhaseRead, tx_hash: &str, cell: &str, expected: DaoPhase| {
        if let PhaseRead::Refused(message) = read {
            findings
                .entry(format!("transaction {tx_hash}"))
                .or_default()
                .push(format!(
                    "its transaction detail is refused: {message} (read for the cell {cell})"
                ));
        } else if let Some(difference) = phase_difference(read, expected) {
            findings
                .entry(cell.to_string())
                .or_default()
                .push(format!("the transaction detail of {tx_hash} {difference}"));
        }
    };
    phase(
        &reads.deposit_phase,
        &chain.request.tx_hash,
        &deposit,
        DaoPhase::Deposit,
    );
    let completion_tx = match &chain.completion {
        ChainCompletion::Spent(completion) => Some(completion.tx_hash.clone()),
        ChainCompletion::NotLive { refuted: None } => reads.claimed_completion(anchor),
        _ => None,
    };
    if let (Some(read), Some(tx_hash)) = (&reads.request_phase, completion_tx) {
        let data = DaoPhase::Withdrawing {
            deposit_block: chain.deposited_at,
        };
        phase(read, &tx_hash, &request, data);
    }
    findings.retain(|_, details| !details.is_empty());
    findings
}

/// The rows read of each kind, by the chain's kind at the anchor (the status
/// the deposit's row must hold there), whatever the row states.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct RowsRead {
    /// Deposits of pending withdrawals whose record a cell page stated.
    pending: usize,
    /// Deposits of completed withdrawals whose record a cell page stated.
    completed: usize,
    /// Withdrawing cells read through their `dao_by_withdraw_tx` row: the
    /// record the cell page states is the deposit's own, and for a completed
    /// withdrawal its completion's detail read the cell as a request's.
    requests: usize,
    /// Of those, the completed withdrawals'.
    requests_by_detail: usize,
    /// Deposits whose own row their lock's listing stated.
    lock_rows: usize,
}

impl RowsRead {
    fn count(&mut self, reads: &WithdrawalReads, pending: bool) {
        if matches!(reads.deposit, RecordRead::Stated(_)) {
            if pending {
                self.pending += 1;
            } else {
                self.completed += 1;
            }
        }
        let deposits_own = match (&reads.deposit, &reads.request) {
            (RecordRead::Stated(of_deposit), RecordRead::Stated(of_request)) => {
                of_request.same_as(of_deposit)
            }
            _ => false,
        };
        let as_request = matches!(reads.request_phase, Some(PhaseRead::Withdrawing { .. }));
        if deposits_own && (pending || as_request) {
            self.requests += 1;
            if !pending {
                self.requests_by_detail += 1;
            }
        }
        if matches!(reads.lock_row, LockRead::Row(_)) {
            self.lock_rows += 1;
        }
    }

    fn describe(&self, anchor: u64) -> String {
        format!(
            "rows read, by the chain's kind at block {anchor}: {} dao_deposits row(s) of pending \
             withdrawals, {} of completed withdrawals, {} dao_by_withdraw_tx row(s) ({} also read \
             as a request's by a completion's detail), {} deposit row(s) through their lock's \
             listing",
            self.pending, self.completed, self.requests, self.requests_by_detail, self.lock_rows
        )
    }
}

/// A finding for each kind of row the chain says the store holds, of which
/// the check drew cells and read no row.
fn unread_kinds(sample: &ChainSample, read: RowsRead, anchor: u64) -> Vec<Finding> {
    let pending = sample.withdrawals.iter().filter(|w| w.pending()).count();
    let completed = sample.withdrawals.len() - pending;
    let mut findings = Vec::new();
    if pending > 0 && read.pending == 0 {
        findings.push(Finding {
            entity: "dao_deposits (pending withdrawals)".to_string(),
            details: vec![format!(
                "read no dao_deposits row of a pending withdrawal, though the chain holds {} \
                 withdrawing cell(s) live at block {anchor} ({pending} drawn) whose deposits the \
                 store must record",
                sample.pending_population
            )],
        });
    }
    if completed > 0 && read.completed == 0 {
        findings.push(Finding {
            entity: "dao_deposits (completed withdrawals)".to_string(),
            details: vec![format!(
                "read no dao_deposits row of a completed withdrawal, though the chain completed \
                 {completed} withdrawal(s) drawn at or below block {anchor} whose deposits the \
                 store must record"
            )],
        });
    }
    if pending + completed > 0 && read.requests == 0 {
        findings.push(Finding {
            entity: "dao_by_withdraw_tx".to_string(),
            details: vec![format!(
                "read no dao_by_withdraw_tx row, though the chain holds {} withdrawing cells the \
                 check drew ({pending} live at block {anchor}, {completed} consumed at or below it), \
                 each of which the store must reach through one",
                pending + completed
            )],
        });
    }
    if pending + completed > 0 && read.lock_rows == 0 {
        findings.push(Finding {
            entity: "dao_by_lock_block".to_string(),
            details: vec![format!(
                "read no deposit row through its lock's listing, though the chain holds {} \
                 deposits the check drew, each of which the store must list under its lock",
                pending + completed
            )],
        });
    }
    findings
}

impl Check for DaoConsumedCellsMatchNode {
    fn name(&self) -> &'static str {
        "dao_consumed_cells_match_node"
    }

    fn description(&self) -> &'static str {
        "Every sampled Nervos DAO cell the chain has consumed resolves to the record that states its phase, deposit block, request and completion as the node does"
    }

    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }

    fn requires_rpc(&self) -> bool {
        true
    }

    fn requires_sampling(&self) -> bool {
        true
    }

    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let rpc_url = ctx
            .rpc_url
            .clone()
            .ok_or_else(|| anyhow!("consumed DAO cell verification requires --rpc-url"))?;
        let per_kind = ctx.sample_count.min(MAX_WITHDRAWALS_PER_KIND);

        // The API's tip, before any record is read: every read after it is of
        // a view at or past it.
        let summary: LiveSummaryTip = api_get(ctx, "cells/live-summary")?;
        let anchor = SourceAnchor {
            block_number: u64::try_from(summary.tip.block)?,
            block_hash: summary.tip.hash,
        };
        let height = anchor.block_number;

        let declaration_path = ctx
            .verify_source_path
            .clone()
            .unwrap_or_else(|| PathBuf::from("verify-source.toml"));
        let declaration = SourceDeclaration::load(&declaration_path)?;
        let client = CkbRpcClient::new(rpc_url);
        let mut budget = ctx.entity_budget.to_run_budget();
        progress.set_message("node Nervos DAO withdrawals");
        type Sampled = Option<Result<ChainSample, String>>;
        let (qualification, sampled): (SourceQualification, Sampled) =
            run_on_dedicated_runtime(async {
                let qualification = qualify_source(
                    &client,
                    &mut budget,
                    declaration.as_ref(),
                    &declaration_path,
                    &anchor,
                )
                .await?;
                if !matches!(qualification, SourceQualification::Qualified(_)) {
                    return Ok((qualification, None));
                }
                let sampled =
                    sample_chain(&client, &mut budget, height, per_kind, ctx.seed).await?;
                Ok::<_, anyhow::Error>((qualification, Some(sampled)))
            })?;

        {
            let mut profile = ctx
                .source_profile
                .lock()
                .expect("verify source profile lock poisoned");
            if profile.is_none() {
                *profile = Some(qualification.to_report());
            }
        }
        if let SourceQualification::Inconclusive(reason) = &qualification {
            return Ok(CheckResult::inconclusive(format!(
                "chain source not qualified: {reason}"
            )));
        }
        let mut sample = match sampled {
            Some(Ok(sample)) => sample,
            Some(Err(reason)) => return Ok(CheckResult::inconclusive(reason)),
            None => unreachable!("a qualified source is always sampled"),
        };
        if sample.pending_population == 0 && sample.consumed_population == 0 {
            return Ok(CheckResult::not_applicable(format!(
                "the node holds no Nervos DAO cell consumed at or below block {height}"
            )));
        }

        progress.set_message("records of the drawn withdrawals");
        progress.set_length(sample.withdrawals.len() as u64);
        let mut details: Details = HashMap::new();
        let mut all_reads = Vec::with_capacity(sample.withdrawals.len());
        for withdrawal in &sample.withdrawals {
            if let Some(reason) = budget.time_exhausted() {
                return Ok(CheckResult::inconclusive(format!(
                    "the suite's budget ended the run before its record reads were done: {reason}"
                )));
            }
            let reads = read_withdrawal(ctx, &mut details, withdrawal, height)?;
            for phase in std::iter::once(&reads.deposit_phase).chain(reads.request_phase.iter()) {
                if let PhaseRead::Initializing(message) = phase {
                    return Ok(CheckResult::inconclusive(format!(
                        "the API's store has not written its Nervos DAO records yet: {message}"
                    )));
                }
            }
            all_reads.push(reads);
            progress.inc(1);
        }

        // After the last record read: the completions the draw did not reach,
        // held to the node, and the anchor, still canonical (S31's rule).
        progress.set_message("node completions and the anchor");
        let claims: Vec<Option<String>> = all_reads
            .iter()
            .map(|reads| reads.claimed_completion(height))
            .collect();
        let moved = run_on_dedicated_runtime(async {
            settle_completions(&client, &mut budget, &mut sample.withdrawals, &claims).await?;
            reverify_anchor(&client, &mut budget, &anchor).await
        })?;
        if let Some(reason) = moved {
            return Ok(CheckResult::inconclusive(reason));
        }

        let mut read = RowsRead::default();
        let mut by_entity: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (withdrawal, reads) in sample.withdrawals.iter().zip(&all_reads) {
            read.count(reads, withdrawal.pending());
            for (entity, differences) in compare_withdrawal(withdrawal, reads, height) {
                let details = by_entity.entry(entity).or_default();
                for difference in differences {
                    if !details.contains(&difference) {
                        details.push(difference);
                    }
                }
            }
        }

        let held = sample.withdrawals.len();
        let pending = sample.withdrawals.iter().filter(|w| w.pending()).count();
        let in_multi = sample.withdrawals.iter().filter(|w| w.multi).count();
        let checked = 2 * held as u64;
        let mut findings: Vec<Finding> = by_entity
            .into_iter()
            .map(|(entity, details)| Finding { entity, details })
            .collect();
        findings.extend(unread_kinds(&sample, read, height));
        let summary = format!(
            "{held} withdrawal(s) held at block {height}: {pending} pending of {} withdrawing \
             cell(s) live at it, {} completed of {} Nervos DAO cell(s) consumed at or below it ({} \
             consumed deposit(s) drawn and passed over); {} transaction(s) at or below it with a \
             DAO input and output at two indices or more ({} index(es) of that shape): \
             {in_multi} withdrawal(s) of {} request transaction(s) held from the first {} of \
             those index(es), the transactions in the seed's order (at most \
             {MAX_MULTI_DEPOSIT_WITHDRAWALS} withdrawals held); {}",
            sample.pending_population,
            held - pending,
            sample.consumed_population,
            sample.passed_over,
            sample.multi_population,
            sample.multi_indices,
            sample.multi_requests,
            sample.multi_considered,
            read.describe(height)
        );
        if findings.is_empty() {
            return Ok(CheckResult::pass_with_detail(checked, summary));
        }
        let total = findings.len();
        if total > MAX_LISTED_FINDINGS {
            findings.truncate(MAX_LISTED_FINDINGS);
            findings.push(Finding {
                entity: "…".to_string(),
                details: vec![format!(
                    "{} more difference(s) not listed",
                    total - MAX_LISTED_FINDINGS
                )],
            });
        }
        let mut result = CheckResult::fail(checked, findings);
        result.detail = Some(summary);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANCHOR: u64 = 100;

    fn cell(seed: u8, index: u32) -> CellRef {
        CellRef {
            tx_hash: format!("0x{}", hex::encode([seed; 32])),
            index,
        }
    }

    fn completion() -> Completion {
        Completion {
            tx_hash: cell(0xc1, 0).tx_hash,
            input: 2,
            block: 30,
        }
    }

    /// Deposit `0xd1…:0` of block 10, asked to withdraw by `0xa1…` (block
    /// 20) at output 0, completed by `0xc1…` (input 2, block 30) when
    /// `completed`.
    fn withdrawal(completed: bool) -> ChainWithdrawal {
        ChainWithdrawal {
            deposit: cell(0xd1, 0),
            deposited_at: 10,
            deposit_lock: [0x10; 32],
            request: cell(0xa1, 0),
            requested_at: 20,
            completion: if completed {
                ChainCompletion::Spent(completion())
            } else {
                ChainCompletion::Unspent
            },
            multi: false,
        }
    }

    fn record(status: &str, withdraw_block: Option<i64>) -> DaoRecord {
        DaoRecord {
            dao_status: status.to_string(),
            deposit_block_number: 10,
            withdraw_request_block: Some(20),
            withdraw_block,
            compensation: "123".to_string(),
            compensation_state: if withdraw_block.is_some() {
                "claimed"
            } else {
                "frozen"
            }
            .to_string(),
        }
    }

    fn lock_row(completed: bool) -> LockRow {
        LockRow {
            tx_hash: cell(0xd1, 0).tx_hash,
            output_index: 0,
            deposit_block_number: 10,
            withdraw_request_tx_hash: Some(cell(0xa1, 0).tx_hash),
            withdraw_request_output_index: Some(0),
            withdraw_block: completed.then_some(30),
            withdraw_tx_hash: completed.then(|| completion().tx_hash),
        }
    }

    /// What the API says of a withdrawal whose records agree with the chain.
    fn agreeing(completed: bool) -> WithdrawalReads {
        let stated = if completed {
            record("withdrawn", Some(30))
        } else {
            record("withdrawing", None)
        };
        WithdrawalReads {
            deposit: RecordRead::Stated(stated.clone()),
            request: RecordRead::Stated(stated),
            lock_row: LockRead::Row(lock_row(completed)),
            deposit_phase: PhaseRead::Deposit,
            request_phase: completed.then_some(PhaseRead::Withdrawing { deposit_block: 10 }),
        }
    }

    /// The findings, as `(entity, every detail joined)`.
    fn findings(chain: &ChainWithdrawal, reads: &WithdrawalReads) -> Vec<(String, String)> {
        compare_withdrawal(chain, reads, ANCHOR)
            .into_iter()
            .map(|(entity, details)| (entity, details.join("\n")))
            .collect()
    }

    #[test]
    fn records_that_say_what_the_chain_says_are_no_finding() {
        for completed in [false, true] {
            assert!(
                findings(&withdrawal(completed), &agreeing(completed)).is_empty(),
                "completed={completed}"
            );
        }
        // a completion after the anchor is not compared: the record's state
        // at the anchor is pending
        let mut later = agreeing(false);
        let completed_later = record("withdrawn", Some(ANCHOR as i64 + 1));
        later.deposit = RecordRead::Stated(completed_later.clone());
        later.request = RecordRead::Stated(completed_later);
        later.lock_row = LockRead::Row(LockRow {
            withdraw_block: Some(ANCHOR as i64 + 1),
            withdraw_tx_hash: Some(cell(0xc9, 0).tx_hash),
            ..lock_row(false)
        });
        assert!(findings(&withdrawal(false), &later).is_empty());
    }

    /// Every way a stated record disagrees with the chain is a finding on
    /// each cell that resolves to it, naming the record and both values.
    #[test]
    fn each_way_a_stated_record_disagrees_is_a_finding_on_its_cell() {
        let deposit = cell(0xd1, 0).name();
        let request = cell(0xa1, 0).name();
        let cases: Vec<(&str, bool, DaoRecord, Vec<&str>)> = vec![
            (
                "wrong deposit block",
                false,
                DaoRecord {
                    deposit_block_number: 11,
                    ..record("withdrawing", None)
                },
                vec!["deposit block 11", "in block 10"],
            ),
            (
                "wrong request block",
                false,
                DaoRecord {
                    withdraw_request_block: Some(21),
                    ..record("withdrawing", None)
                },
                vec!["request block 21", "in block 20"],
            ),
            (
                "still deposited",
                false,
                DaoRecord {
                    withdraw_request_block: None,
                    ..record("deposited", None)
                },
                vec!["status deposited", "in block 20"],
            ),
            (
                "contradicts itself",
                false,
                record("withdrawing", Some(30)),
                vec!["contradicts itself"],
            ),
            (
                "lost completion",
                true,
                record("withdrawing", None),
                vec!["no completion at or below block 100", "in block 30"],
            ),
            (
                "phantom completion",
                false,
                record("withdrawn", Some(30)),
                vec!["completion in block 30", "unspent at block 100"],
            ),
            (
                "completion in another block",
                true,
                record("withdrawn", Some(31)),
                vec!["completion in block 31", "in block 30"],
            ),
        ];
        for (case, completed, stated, words) in cases {
            let mut reads = agreeing(completed);
            reads.deposit = RecordRead::Stated(stated.clone());
            reads.request = RecordRead::Stated(stated);
            let found = findings(&withdrawal(completed), &reads);
            assert_eq!(
                found.len(),
                2,
                "{case}: both cells resolve to it: {found:?}"
            );
            for (cell, details) in &found {
                for word in &words {
                    assert!(
                        details.contains(word),
                        "{case}: {cell}: '{word}' in {details}"
                    );
                }
            }
            assert!(
                found.iter().any(|(cell, details)| *cell == deposit
                    && details.contains(&format!("the dao_deposits row of {deposit}"))),
                "{case}: {found:?}"
            );
            assert!(
                found.iter().any(|(cell, details)| *cell == request
                    && details.contains("through its dao_by_withdraw_tx row")),
                "{case}: {found:?}"
            );
        }
    }

    #[test]
    fn a_request_resolving_to_another_record_than_its_deposits_is_a_finding() {
        let mut reads = agreeing(true);
        reads.request = RecordRead::Stated(DaoRecord {
            compensation: "124".to_string(),
            ..record("withdrawn", Some(30))
        });
        let found = findings(&withdrawal(true), &reads);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].0, cell(0xa1, 0).name());
        assert!(found[0].1.contains("is not its deposit"), "{found:?}");
        assert!(found[0].1.contains("compensation 124"), "{found:?}");
        // a record still accruing is read at two tips: its compensation may
        // differ and the two are one record
        let accruing = DaoRecord {
            compensation_state: "accruing".to_string(),
            ..record("withdrawing", None)
        };
        assert!(accruing.same_as(&DaoRecord {
            compensation: "999".to_string(),
            ..accruing.clone()
        }));
    }

    /// READ-D7 D3: the deposit's own row, through its lock's listing, is held
    /// to the node's request out point and completion transaction.
    #[test]
    fn the_deposits_row_through_its_lock_names_the_nodes_request_and_completion() {
        let deposit = cell(0xd1, 0).name();
        let cases: Vec<(&str, LockRead, Vec<String>)> = vec![
            (
                "another request",
                LockRead::Row(LockRow {
                    withdraw_request_output_index: Some(1),
                    ..lock_row(true)
                }),
                vec![
                    "names request".to_string(),
                    cell(0xa1, 1).name(),
                    cell(0xa1, 0).name(),
                ],
            ),
            (
                "no request",
                LockRead::Row(LockRow {
                    withdraw_request_tx_hash: None,
                    withdraw_request_output_index: None,
                    ..lock_row(true)
                }),
                vec!["names request none".to_string()],
            ),
            (
                "another completion",
                LockRead::Row(LockRow {
                    withdraw_tx_hash: Some(cell(0xc9, 0).tx_hash),
                    ..lock_row(true)
                }),
                vec![
                    "completion transaction".to_string(),
                    cell(0xc9, 0).tx_hash,
                    completion().tx_hash,
                ],
            ),
            (
                "not listed",
                LockRead::NotListed { rows: 7, pages: 1 },
                vec![
                    "walked whole by its own cursors (7 row(s) in 1 page(s)), holds no row of it"
                        .to_string(),
                    "missing from the lock's index".to_string(),
                    "listed under another lock".to_string(),
                ],
            ),
            (
                "refused",
                LockRead::Refused("stale dao_by_lock_block index".to_string()),
                vec!["is refused: stale dao_by_lock_block index".to_string()],
            ),
        ];
        for (case, lock_read, words) in cases {
            let reads = WithdrawalReads {
                lock_row: lock_read,
                ..agreeing(true)
            };
            let found = findings(&withdrawal(true), &reads);
            assert_eq!(found.len(), 1, "{case}: {found:?}");
            assert_eq!(found[0].0, deposit, "{case}");
            for word in &words {
                assert!(
                    found[0].1.contains(word.as_str()),
                    "{case}: '{word}' in {found:?}"
                );
            }
        }
    }

    /// A withdrawal of a multi-deposit transaction whose spender the draw did
    /// not reach: its row's completion is held to the node after the reads.
    #[test]
    fn a_withdrawing_cell_not_live_is_held_by_the_completion_its_row_states() {
        let not_live = |refuted: Option<String>| ChainWithdrawal {
            completion: ChainCompletion::NotLive { refuted },
            ..withdrawal(true)
        };
        // the row states one, the node confirmed it (it is then Spent): no
        // finding; a refuted one is a finding on the deposit
        let stated = cell(0xc9, 0).tx_hash;
        let reads = WithdrawalReads {
            lock_row: LockRead::Row(LockRow {
                withdraw_tx_hash: Some(stated.clone()),
                ..lock_row(true)
            }),
            request_phase: None,
            ..agreeing(true)
        };
        for why in [
            format!("{stated} spends no cell {}", cell(0xa1, 0).name()),
            format!("{stated} is not committed on the node (pending)"),
            format!("{stated} is unknown to the node"),
        ] {
            let found = findings(&not_live(Some(why.clone())), &reads);
            assert_eq!(found.len(), 1, "{found:?}");
            assert!(found[0].1.contains(&why), "{found:?}");
            assert!(found[0].1.contains("is not live at block 100"), "{found:?}");
        }
        // a record stating no completion of a cell not live at the anchor
        let mut lost = agreeing(false);
        lost.request_phase = None;
        let found = findings(&not_live(None), &lost);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(
            found
                .iter()
                .all(|(_, d)| d.contains("not live at block 100")),
            "{found:?}"
        );
        assert_eq!(
            lost.claimed_completion(ANCHOR),
            None,
            "a pending row claims no completion"
        );
        assert_eq!(
            agreeing(true).claimed_completion(ANCHOR),
            Some(completion().tx_hash)
        );
    }

    /// READ-D7 D8: a refused detail is filed under its transaction, the cell
    /// that led there named second.
    #[test]
    fn an_unrecorded_or_refused_cell_and_a_wrong_phase_are_findings() {
        let (deposit, request) = (cell(0xd1, 0).name(), cell(0xa1, 0).name());
        let mut reads = agreeing(true);
        reads.deposit = RecordRead::Unrecorded;
        reads.request = RecordRead::Refused(
            "Nervos DAO cell x: its withdrawal index names deposit y, which has no record".into(),
        );
        let found = findings(&withdrawal(true), &reads);
        assert!(
            found
                .iter()
                .any(|(c, d)| *c == deposit && d.contains("neither")),
            "{found:?}"
        );
        assert!(
            found
                .iter()
                .any(|(c, d)| *c == request && d.contains("which has no record")),
            "{found:?}"
        );

        let request_tx = format!("transaction {}", cell(0xa1, 0).tx_hash);
        let completion_tx = format!("transaction {}", completion().tx_hash);
        for (deposit_phase, request_phase, entity, words) in [
            (
                PhaseRead::Withdrawing { deposit_block: 10 },
                PhaseRead::Withdrawing { deposit_block: 10 },
                &deposit,
                "reads it as a withdrawing cell",
            ),
            (
                PhaseRead::NoPhase,
                PhaseRead::Withdrawing { deposit_block: 10 },
                &deposit,
                "states no Nervos DAO phase",
            ),
            (
                PhaseRead::Deposit,
                PhaseRead::Deposit,
                &request,
                "reads it as a deposit",
            ),
            (
                PhaseRead::Deposit,
                PhaseRead::Withdrawing { deposit_block: 9 },
                &request,
                "deposit of block 9",
            ),
            (
                PhaseRead::Refused("records it neither".into()),
                PhaseRead::Withdrawing { deposit_block: 10 },
                &request_tx,
                "is refused: records it neither (read for the cell",
            ),
            (
                PhaseRead::Deposit,
                PhaseRead::Refused("records it neither".into()),
                &completion_tx,
                "is refused: records it neither (read for the cell",
            ),
        ] {
            let reads = WithdrawalReads {
                deposit_phase,
                request_phase: Some(request_phase),
                ..agreeing(true)
            };
            let found = findings(&withdrawal(true), &reads);
            assert_eq!(found.len(), 1, "{words}: {found:?}");
            assert_eq!(&found[0].0, entity, "{words}");
            assert!(found[0].1.contains(words), "{words}: {found:?}");
        }
    }

    /// The blocker of READ-D7: an input the detail calls a Nervos DAO cell
    /// with no `daoPhase` is an API of another build, an error; an input it
    /// does not call one is the store's statement.
    #[test]
    fn a_nervos_dao_input_with_no_phase_is_another_builds_api() {
        let row = |cell_type: &str, dao_phase: Option<DetailPhase>| DetailInput {
            previous_output: None,
            cell_type: Some(cell_type.to_string()),
            dao_phase,
        };
        let error = phase_of("http://api:1/api/v1", "0xab", 2, &row("nervos-dao", None))
            .unwrap_err()
            .to_string();
        for words in [
            "the API at http://api:1/api/v1 answers no daoPhase for a Nervos DAO input",
            "input 2 of transaction 0xab",
            "another build than this verify",
            "restart the API with this build",
        ] {
            assert!(error.contains(words), "'{words}' in {error}");
        }
        assert_eq!(
            phase_of("u", "0xab", 2, &row("plain", None)).unwrap(),
            PhaseRead::NoPhase
        );
        let deposit = DetailPhase {
            phase: "deposit".to_string(),
            deposit_block: None,
        };
        assert_eq!(
            phase_of("u", "0xab", 2, &row("nervos-dao", Some(deposit))).unwrap(),
            PhaseRead::Deposit
        );
    }

    /// Lane X7 fix round (READ-X7 Y3): an input the API reads as a cell in
    /// no DAO lifecycle is no input of a valid chain: an error naming it.
    #[test]
    fn a_nervos_dao_input_the_api_reads_as_outside_the_dao_lifecycle_is_an_error() {
        let row = DetailInput {
            previous_output: None,
            cell_type: Some("nervos-dao".to_string()),
            dao_phase: Some(DetailPhase {
                phase: "unspendable".to_string(),
                deposit_block: None,
            }),
        };
        let error = phase_of("http://api:1/api/v1", "0xab", 2, &row)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(
                "GET transactions/0xab/detail: input 2 is read as a Nervos DAO-typed cell in no \
                 DAO lifecycle (unspendable), which the Nervos DAO script refuses to spend"
            ),
            "{error}"
        );
    }

    // ── Lane X7 fix round (READ-X7 Y3): a node that holds a cell outside the
    // DAO lifecycle where S46 meets it ──

    /// `SPENDER` (block 90) spends `CREATOR`'s output 0 (block 80).
    const SPENDER: u64 = 0xe7;
    const CREATOR: u64 = 0xc7;

    fn node_hash(seed: u64) -> String {
        format!("0x{seed:064x}")
    }

    fn node_block_hash(n: u64) -> String {
        node_hash(1000 + n)
    }

    /// A node at block 102 whose DAO history to the anchor (100) holds one
    /// Nervos DAO input, `SPENDER`'s input 0, spending `CREATOR`'s output 0: a
    /// Nervos DAO-typed cell of 7 zero bytes, which no valid chain spends. It
    /// lists no live DAO cell.
    struct OutsideNode;

    impl wiremock::Respond for OutsideNode {
        fn respond(&self, request: &wiremock::Request) -> wiremock::ResponseTemplate {
            use serde_json::json;
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
            let params = &body["params"];
            let lock = json!({"code_hash": node_hash(0x9b), "hash_type": "type", "args": "0x"});
            let tx = |hash: u64,
                      inputs: serde_json::Value,
                      outputs: serde_json::Value,
                      data: serde_json::Value,
                      block: u64| {
                json!({
                    "transaction": {
                        "hash": node_hash(hash), "version": "0x0", "cell_deps": [],
                        "header_deps": [], "inputs": inputs, "outputs": outputs,
                        "outputs_data": data, "witnesses": []
                    },
                    "tx_status": {"status": "committed", "block_hash": node_block_hash(block),
                                  "block_number": format!("0x{block:x}")}
                })
            };
            let result = match body["method"].as_str().unwrap() {
                "get_indexer_tip" => {
                    json!({"block_number": "0x66", "block_hash": node_block_hash(102)})
                }
                "get_block_hash" => {
                    let n = u64::from_str_radix(
                        params[0].as_str().unwrap().trim_start_matches("0x"),
                        16,
                    )
                    .unwrap();
                    json!(node_block_hash(n))
                }
                "get_cells" => json!({"objects": [], "last_cursor": "0x"}),
                "get_transactions" => {
                    let from = params[0]["filter"]["block_range"][0].as_str().unwrap_or("");
                    if params[3].is_null() && from == "0x0" {
                        json!({
                            "objects": [{"block_number": "0x5a", "io_index": "0x0",
                                         "io_type": "input", "tx_hash": node_hash(SPENDER),
                                         "tx_index": "0x1"}],
                            "last_cursor": "0xt1"
                        })
                    } else {
                        json!({"objects": [], "last_cursor": "0xt2"})
                    }
                }
                "get_transaction" => {
                    let hash = params[0].as_str().unwrap();
                    if hash == node_hash(SPENDER) {
                        tx(
                            SPENDER,
                            json!([{"since": "0x0", "previous_output":
                                    {"tx_hash": node_hash(CREATOR), "index": "0x0"}}]),
                            json!([{"capacity": "0x4a817c800", "lock": lock, "type": null}]),
                            json!(["0x"]),
                            90,
                        )
                    } else if hash == node_hash(CREATOR) {
                        tx(
                            CREATOR,
                            json!([]),
                            json!([{"capacity": "0x4a817c800", "lock": lock,
                                    "type": serde_json::to_value(dao_type_script()).unwrap()}]),
                            json!(["0x00000000000000"]),
                            80,
                        )
                    } else {
                        panic!("unexpected transaction {hash}")
                    }
                }
                other => panic!("unexpected RPC {other}"),
            };
            wiremock::ResponseTemplate::new(200)
                .set_body_json(json!({"jsonrpc": "2.0", "id": body["id"], "result": result}))
        }
    }

    async fn outside_node() -> wiremock::MockServer {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::method("POST"))
            .respond_with(OutsideNode)
            .mount(&server)
            .await;
        server
    }

    /// The completed draw meets the spend of a cell outside the DAO lifecycle
    /// in the node's history: an error naming the cell and its spender.
    #[tokio::test]
    async fn a_completed_draw_that_meets_a_spent_cell_outside_the_dao_lifecycle_is_an_error() {
        let server = outside_node().await;
        let client = CkbRpcClient::new(server.uri());
        let mut budget = RunBudget::new(100, 10_000, std::time::Duration::from_secs(600));
        let error = match sample_chain(&client, &mut budget, ANCHOR, 5, 42).await {
            Err(error) => format!("{error:#}"),
            Ok(_) => {
                panic!("the spend of a cell outside the DAO lifecycle was drawn with no error")
            }
        };
        let spent = CellRef {
            tx_hash: node_hash(CREATOR),
            index: 0,
        };
        assert!(
            error.contains(&format!(
                "the node's history spends {} (in {}), a Nervos DAO-typed cell of 7 bytes of data, outside the DAO lifecycle: the Nervos DAO script refuses such an input",
                spent.name(),
                node_hash(SPENDER)
            )),
            "{error}"
        );
    }

    /// A cell drawn as a withdrawing cell that the node holds outside the DAO
    /// lifecycle (a node that answered its listing otherwise): an error naming
    /// the cell.
    #[tokio::test]
    async fn a_cell_drawn_as_withdrawing_that_the_node_holds_outside_the_dao_lifecycle_is_an_error()
    {
        let server = outside_node().await;
        let client = CkbRpcClient::new(server.uri());
        let mut budget = RunBudget::new(100, 10_000, std::time::Duration::from_secs(600));
        let request = CellRef {
            tx_hash: node_hash(CREATOR),
            index: 0,
        };
        let error = chain_withdrawal(
            &client,
            &mut budget,
            &mut HashMap::new(),
            request.clone(),
            ChainCompletion::Unspent,
            false,
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(
            error.contains(&format!(
                "the node's cell {} is a Nervos DAO-typed cell of 7 bytes of data, outside the DAO lifecycle, not the withdrawing cell it was drawn as",
                request.name()
            )),
            "{error}"
        );
    }

    #[test]
    fn rows_are_counted_by_the_chains_kind_and_a_kind_drawn_but_never_read_is_a_finding() {
        let mut read = RowsRead::default();
        read.count(&agreeing(false), true);
        read.count(&agreeing(true), false);
        assert_eq!(
            read,
            RowsRead {
                pending: 1,
                completed: 1,
                requests: 2,
                requests_by_detail: 1,
                lock_rows: 2,
            }
        );
        assert!(read
            .describe(7)
            .starts_with("rows read, by the chain's kind at block 7: 1 dao_deposits row(s) of pending withdrawals"));
        // a completed withdrawal whose completion read its request as a
        // deposit's is no request row read
        let mut as_deposit = agreeing(true);
        as_deposit.request_phase = Some(PhaseRead::Deposit);
        let mut read = RowsRead::default();
        read.count(&as_deposit, false);
        assert_eq!(read.requests, 0);

        let sample = ChainSample {
            pending_population: 3,
            consumed_population: 9,
            passed_over: 4,
            multi_population: 0,
            multi_indices: 0,
            multi_considered: 0,
            multi_requests: 0,
            withdrawals: vec![withdrawal(false), withdrawal(true)],
        };
        let all = RowsRead {
            pending: 1,
            completed: 1,
            requests: 2,
            requests_by_detail: 1,
            lock_rows: 2,
        };
        assert!(unread_kinds(&sample, all, ANCHOR).is_empty());
        let none = unread_kinds(&sample, RowsRead::default(), ANCHOR);
        let entities: Vec<&str> = none.iter().map(|f| f.entity.as_str()).collect();
        assert_eq!(
            entities,
            vec![
                "dao_deposits (pending withdrawals)",
                "dao_deposits (completed withdrawals)",
                "dao_by_withdraw_tx",
                "dao_by_lock_block"
            ]
        );
        assert!(none[2].details[0].contains("read no dao_by_withdraw_tx row"));
        // a kind the chain holds none of asks for no row
        let only_pending = ChainSample {
            withdrawals: vec![withdrawal(false)],
            ..sample
        };
        let found = unread_kinds(
            &only_pending,
            RowsRead {
                pending: 1,
                requests: 1,
                lock_rows: 1,
                ..RowsRead::default()
            },
            ANCHOR,
        );
        assert!(found.is_empty(), "{found:?}");
    }

    /// READ-D7 D3: the transactions that withdraw two deposits or more, read
    /// from the DAO history: a DAO input and a DAO output at one index, at two
    /// indices or more.
    #[test]
    fn multi_deposit_transactions_are_read_from_the_history() {
        let record = |tx: u8, block: u64, io_type: IndexerIoType, io_index: u32| IndexerTxRecord {
            tx_hash: cell(tx, 0).tx_hash,
            block_number: block,
            tx_index: 1,
            io_type,
            io_index,
        };
        use IndexerIoType::{Input, Output};
        let records = vec![
            // two deposits withdrawn, and a plain DAO input at 2
            record(0xa1, 20, Input, 0),
            record(0xa1, 20, Output, 0),
            record(0xa1, 20, Input, 1),
            record(0xa1, 20, Output, 1),
            record(0xa1, 20, Input, 2),
            // one deposit withdrawn
            record(0xa2, 21, Input, 0),
            record(0xa2, 21, Output, 0),
            // a completion of two requests, no DAO output
            record(0xc1, 30, Input, 0),
            record(0xc1, 30, Input, 1),
            // deposits at 0 and 1, nothing spent
            record(0xd1, 10, Output, 0),
            record(0xd1, 10, Output, 1),
        ];
        assert_eq!(
            multi_deposit_transactions(&records),
            vec![(20, cell(0xa1, 0).tx_hash, vec![0, 1])]
        );
    }

    #[test]
    fn a_refusal_is_a_finding_where_it_states_the_store_and_an_error_otherwise() {
        let d = cell(0xab, 0);
        let cell_page = format!("cells/{}/0", d.tx_hash);
        for words in RECORD_REFUSALS {
            let message = format!("Nervos DAO cell {} {words} 0xcd:1", d.name());
            assert_eq!(
                page_refusal(&cell_page, &d, 500, "internal_error", message.clone()).unwrap(),
                message
            );
            assert!(detail_refusal("t", 500, "internal_error", message).is_ok());
        }
        // the page's own refusal of the record (the lifecycle's words), but
        // not a header it could not read, nor another cell's, nor the tip's
        let of_record = format!(
            "DAO cell {} compensation: status-1 DAO deposit has completion fields: deposit_block=1",
            d.name()
        );
        assert!(page_refusal(&cell_page, &d, 500, "internal_error", of_record).is_ok());
        for not_a_statement in [
            format!("DAO cell {} block 7 header read: io error", d.name()),
            format!("DAO cell {}: no tip", d.name()),
            format!("DAO cell {} compensation: x", cell(0xcd, 0).name()),
            "spending transaction for cell x requires CKB RocksDB reader".to_string(),
        ] {
            let error = page_refusal(&cell_page, &d, 500, "internal_error", not_a_statement)
                .unwrap_err()
                .to_string();
            assert!(error.contains("returned 500"), "{error}");
        }
        assert!(page_refusal(&cell_page, &d, 404, "not_found", "Cell not found".into()).is_ok());
        assert!(detail_refusal("t", 503, "x", RECORD_REFUSALS[0].into()).is_err());
        // the listing: a statement of a contradiction of the drawn deposit's
        // own row is a finding; a statement of another row, a store it could
        // not read, another status, are errors
        let key = format!("0x{}", hex::encode(d.store_key().unwrap()));
        let other = format!("0x{}", hex::encode(cell(0xcd, 1).store_key().unwrap()));
        for statement in [
            format!("failed to derive DAO compensation for outpoint {key}: status-1 …"),
            format!("missing deposit header for DAO deposit {key} at block 7"),
            format!("invalid deposit timestamp for DAO deposit {key} at block 7: -1 ms"),
            format!(
                "stale dao_by_lock_block index points to missing dao deposit: index_key=0x00, \
                 outpoint_key={key}"
            ),
            format!(
                "dao_by_lock_block stale block: index_block=1, entry_block=2, outpoint_key={key}"
            ),
        ] {
            assert!(
                listing_refusal("l", &d, 500, "internal_error", statement.clone()).is_ok(),
                "{statement}"
            );
            let of_another = statement.replace(&key, &other);
            assert!(
                listing_refusal("l", &d, 500, "internal_error", of_another.clone()).is_err(),
                "{of_another}"
            );
        }
        assert!(listing_refusal(
            "l",
            &d,
            500,
            "internal_error",
            format!("failed to read deposit header for DAO deposit {key} at block 7: io")
        )
        .is_err());
        assert!(listing_refusal("l", &d, 400, "bad_request", "Invalid cursor".into()).is_err());
    }

    /// The refusals the check reads as the store's statement are the words
    /// the API says: the resolver's and the detail's phrases, the cell page's
    /// name of a cell's record, the listing's words of a store it could not
    /// read.
    #[test]
    fn the_refusals_are_the_apis_words() {
        let one_line = |source: &str| {
            source
                .split_whitespace()
                .filter(|word| *word != "\\")
                .collect::<Vec<_>>()
                .join(" ")
        };
        let dao_ops = one_line(include_str!("../../../ckbadger-store/src/dao_ops.rs"));
        let transactions = one_line(include_str!("../../../api/src/routes/transactions.rs"));
        let cells = include_str!("../../../api/src/routes/cells.rs");
        let dao = include_str!("../../../api/src/routes/dao.rs");
        for words in RECORD_REFUSALS {
            assert!(
                dao_ops.contains(words) || transactions.contains(words),
                "'{words}' is said by neither the resolver nor the transaction detail"
            );
        }
        assert!(cells.contains(r#"format!("DAO cell 0x{}:{output_index}""#));
        assert!(cells.contains("header read: {error}"));
        for words in LISTING_READ_FAILURES {
            assert!(
                dao.contains(words) || dao_ops.contains(words),
                "'{words}' is no failure the listing says"
            );
        }
        // the listing's statements, each a format of the route's or the
        // store's that names the row's out point key
        for (words, format) in [
            (
                LISTING_STATEMENTS[0],
                "failed to derive DAO compensation for outpoint 0x{}: {e:#}",
            ),
            (
                LISTING_STATEMENTS[1],
                "missing {event} header for DAO deposit 0x{} at block {block}",
            ),
            (
                LISTING_STATEMENTS[2],
                "invalid {event} timestamp for DAO deposit 0x{} at block {block}: {} ms",
            ),
            (
                LISTING_STATEMENTS[3],
                "stale {} index points to missing dao deposit: index_key=0x{}, outpoint_key=0x{}",
            ),
            (
                LISTING_STATEMENTS[4],
                "dao_by_lock_block stale lock hash: expected=0x{}, actual=0x{}, outpoint_key=0x{}",
            ),
        ] {
            assert!(
                format.contains(words.trim_end_matches("0x")),
                "{words} in {format}"
            );
            assert!(
                dao.contains(format) || dao_ops.contains(format),
                "the listing says no '{format}'"
            );
        }
    }

    /// READ-D7 R2: the lock listing's refusals are a whitelist. A raw store error (no phrase of a
    /// row's contradiction) is an error, never a finding against the store.
    #[test]
    fn a_listing_refusal_that_states_no_contradiction_of_a_row_is_an_error() {
        for raw in [
            "IO error: While open a file for random read: /data/domain/000123.sst: No such file",
            "Corruption: block checksum mismatch: stored = 1, computed = 2",
        ] {
            assert!(
                listing_refusal("l", &cell(0xab, 0), 500, "internal_error", raw.to_string())
                    .is_err(),
                "{raw}"
            );
        }
    }

    #[test]
    fn a_cell_is_named_and_keyed_and_the_cursor_lands_before_its_row() {
        let named = cell(0xab, 3).name();
        assert_eq!(named, format!("0x{}:3", "ab".repeat(32)));
        assert_eq!(CellRef::parse(&named).unwrap(), cell(0xab, 3));
        assert!(CellRef::parse("0xab").is_err());
        assert_eq!(
            cell(0xab, 3).store_key().unwrap(),
            ckbadger_store::keys::encode_outpoint(&[0xab; 32], 3)
        );
        assert_eq!(key_before(&[1, 0, 0]).unwrap(), vec![0, 0xff, 0xff]);
        assert_eq!(key_before(&[1, 2]).unwrap(), vec![1, 1]);
        assert!(key_before(&[0, 0]).is_err());
    }
}
