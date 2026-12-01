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
//! transaction created at the deposit's input index (RFC-0023's pairing), of
//! two kinds, both from the NODE at one anchor block `H` (the API's tip, read
//! first): a record the store lost cannot be drawn from the store's rows, so
//! the frame is the chain's (as S45 draws tokens).
//!
//! * pending at `H`: the withdrawing cells live at `H` (S31's observation of
//!   the node's live DAO cells, replayed back to `H`). Their deposits are
//!   consumed, and their records are `dao_deposits` rows in status 1.
//! * completed at or below `H`: the Nervos DAO cells the node's indexer lists
//!   as consumed in `[0, H]` (`get_transactions` on the DAO type script). A
//!   drawn one that is a deposit is passed over (it is reached as its own
//!   request's deposit); a withdrawing one is kept with its completion. Their
//!   deposits' records are `dao_deposits` rows in status 2, and each
//!   withdrawing cell is read through its `dao_by_withdraw_tx` row.
//!
//! Each kind is sorted (by out point; by block, transaction and input) and
//! shuffled by the run's seed (`LcgSampler`), and the first
//! `min(--sample-count, 50)` of each are held: reproducible from the chain at
//! `H` and the seed.
//!
//! ## What is compared, and where each side comes from
//!
//! The chain's side is the node's transactions (`get_transaction`): the
//! request transaction's block, its input at the request's index (the
//! deposit), each cell's data read by the one rule (`DaoParser::phase_at`), the
//! deposit's creating block, and for a completed withdrawal the completion's
//! block. A node whose chain breaks RFC-0023's pairing is an error, not a
//! finding.
//!
//! The record's side is the API's (it reads the domain store's `dao_deposits`,
//! `dao_by_withdraw_tx`, headers and cell markers, the append-only store's cell
//! payloads, and the node's own database through its CKB RocksDB reader; this
//! check writes nothing anywhere):
//!
//! * the cell page of both cells (`daoInfo`): the status, the deposit block,
//!   the request block and the completion block of the record the cell
//!   resolves to. The withdrawing cell's must be its deposit's own record (a
//!   request row resolves only to a deposit row that names it back as its
//!   request, so the deposit's record states the request's out point);
//! * the request transaction's detail, the deposit input's `daoPhase`: the
//!   record is a deposit's;
//! * a completed withdrawal's completion detail, the withdrawing input's
//!   `daoPhase`: the record is a request's, with the deposit block its data
//!   names.
//!
//! The record's state at `H` follows from its own blocks: a completion stated
//! above `H` is not compared. Every difference is a finding naming the cell,
//! the record and both values; there is no tolerance. A refusal of the API's
//! one resolver (a request row naming a deposit that does not name it back or
//! has no row, a cell recorded both ways, a consumed cell recorded neither way)
//! is the store's own statement of the disagreement: a finding with the API's
//! words. Any other refusal is an error; the `initializing` state (a bulk
//! build that has not written its records yet) is inconclusive.
//!
//! It reports the rows it read of each kind, and fails, besides, when the chain
//! holds a kind the check drew and it read no row of it: a check that can pass
//! having read no `dao_by_withdraw_tx` row is not this check.
//!
//! What it cannot see: which deposit row a withdrawing cell resolves to is
//! stated by no route; it is held by the resolver's back-check and by the two
//! cells' records being alike, so a second row alike in every stated field
//! that also names the request would pass. The compensation is held only
//! between the two cells of a withdrawal, not recomputed. Deposits never
//! consumed are S31's.
//!
//! Cost: S31's walk of the live DAO cells (~25 pages on mainnet), one walk of
//! the DAO history to `H` (~310 pages of 1,000 records), up to five node
//! transactions and four API reads (two cell pages, two details) a withdrawal,
//! 100 withdrawals at most: seconds to a minute, hence Sampling.

use std::collections::{BTreeMap, HashMap};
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
use crate::parser::dao::{DaoCellAt, DaoParser, DaoPhase};
use crate::parser::registry::Network;
use crate::rpc::{CkbRpcClient, IndexerIoType, IndexerSearchKey, TransactionWithStatus};

pub struct DaoConsumedCellsMatchNode;

/// Withdrawals held of each kind (pending at the anchor; completed at or below
/// it), at most.
const MAX_WITHDRAWALS_PER_KIND: usize = 50;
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

/// A cell by its out point.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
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
}

/// The completion that spent a withdrawing cell: its transaction, the input
/// that spent the cell, its block.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Completion {
    tx_hash: String,
    input: u32,
    block: u64,
}

/// One withdrawal as the node's transactions state it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ChainWithdrawal {
    deposit: CellRef,
    /// The block that created the deposit, which the withdrawing cell's data
    /// names.
    deposited_at: u64,
    /// The withdrawing cell: output `i` of the request transaction, whose
    /// input `i` is the deposit.
    request: CellRef,
    requested_at: u64,
    /// `None`: the withdrawing cell is unspent at the anchor.
    completion: Option<Completion>,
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
    pending: Vec<ChainWithdrawal>,
    completed: Vec<ChainWithdrawal>,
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

/// The phase of the Nervos DAO cell `cell` by its data, by the one rule; the
/// cell must be the DAO's.
fn chain_phase(
    network: Network,
    creator: &TransactionWithStatus,
    cell: &CellRef,
) -> anyhow::Result<(DaoPhase, u64)> {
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
    let at = DaoCellAt {
        network,
        block_number: i64::try_from(created_at)?,
        tx_hash: &crate::rpc::parse_hex_to_bytes(&cell.tx_hash),
        output_index: cell.index as usize,
    };
    Ok((
        DaoParser::phase_at(at, &crate::rpc::parse_hex_to_bytes(data))?,
        created_at,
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

/// The withdrawal whose withdrawing cell is `request`, as the node states it.
async fn chain_withdrawal(
    client: &CkbRpcClient,
    budget: &mut RunBudget,
    cache: &mut HashMap<String, TransactionWithStatus>,
    network: Network,
    request: CellRef,
    completion: Option<Completion>,
) -> anyhow::Result<ChainWithdrawal> {
    let request_tx = fetch_transaction(client, budget, cache, &request.tx_hash).await?;
    let (phase, requested_at) = chain_phase(network, &request_tx, &request)?;
    let DaoPhase::Withdrawing { deposit_block } = phase else {
        bail!(
            "the node's cell {} is a Nervos DAO deposit, not the withdrawing cell it was drawn as",
            request.name()
        );
    };
    // RFC-0023: the withdrawing cell at output i withdraws the deposit spent
    // as input i of the same transaction.
    let deposit = spent_by(&request_tx, &request.tx_hash, request.index)?;
    let deposit_tx = fetch_transaction(client, budget, cache, &deposit.tx_hash).await?;
    let (deposit_phase, deposited_at) = chain_phase(network, &deposit_tx, &deposit)?;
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
        request,
        requested_at,
        completion,
    })
}

/// Draw the withdrawals of both kinds from the node at `anchor`.
/// `Ok(Err(reason))` is an inconclusive source.
async fn sample_chain(
    client: &CkbRpcClient,
    budget: &mut RunBudget,
    network: Network,
    anchor: u64,
    per_kind: usize,
    seed: u64,
) -> anyhow::Result<Result<ChainSample, String>> {
    let observed = match observe_node_dao_cells(client, budget, network, anchor, anchor).await? {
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

    let mut sampler = LcgSampler::new(seed);
    sampler.shuffle(&mut pending);
    sampler.shuffle(&mut consumed);

    let mut sample = ChainSample {
        pending_population: pending.len(),
        consumed_population: consumed.len(),
        ..ChainSample::default()
    };
    let mut cache: HashMap<String, TransactionWithStatus> = HashMap::new();
    for request in pending.into_iter().take(per_kind) {
        if let Some(reason) = budget.exhausted() {
            return Ok(Err(reason));
        }
        sample
            .pending
            .push(chain_withdrawal(client, budget, &mut cache, network, request, None).await?);
    }
    for (block, tx_hash, input) in consumed {
        if sample.completed.len() == per_kind {
            break;
        }
        if let Some(reason) = budget.exhausted() {
            return Ok(Err(reason));
        }
        let spender = fetch_transaction(client, budget, &mut cache, &tx_hash).await?;
        let spent = spent_by(&spender, &tx_hash, input)?;
        let creator = fetch_transaction(client, budget, &mut cache, &spent.tx_hash).await?;
        match chain_phase(network, &creator, &spent)?.0 {
            DaoPhase::Deposit => sample.passed_over += 1,
            DaoPhase::Withdrawing { .. } => {
                let completion = Completion {
                    tx_hash,
                    input,
                    block,
                };
                sample.completed.push(
                    chain_withdrawal(client, budget, &mut cache, network, spent, Some(completion))
                        .await?,
                );
            }
        }
    }
    Ok(Ok(sample))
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

/// What a cell page said of a cell's record.
#[derive(Debug, Clone, PartialEq, Eq)]
enum RecordRead {
    Stated(DaoRecord),
    /// The page states no Nervos DAO record of the cell.
    Unrecorded,
    /// The API refused (its words): the resolver's refusal, or no such cell.
    Refused(String),
}

/// What a transaction detail said of one input's phase, read from its record.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PhaseRead {
    Deposit,
    Withdrawing {
        deposit_block: u64,
    },
    /// The detail states no Nervos DAO phase: the store does not hold the
    /// input as a Nervos DAO cell.
    NoPhase,
    Refused(String),
    /// A bulk build has not written the records yet.
    Initializing(String),
}

/// An API refusal that states the store's records disagree (the resolver's
/// words, or no such cell or transaction at a block the store has passed), or
/// an error for any other.
fn record_refusal(path: &str, status: u16, error: &str, message: String) -> anyhow::Result<String> {
    let resolver = status == 500 && RECORD_REFUSALS.iter().any(|words| message.contains(words));
    if resolver || status == 404 {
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
        } => RecordRead::Refused(record_refusal(&path, status, &error, message)?),
    })
}

/// The answers of the transaction details read, by transaction: each read
/// once (a request transaction can hold the deposits of several withdrawals).
type Details = HashMap<String, ApiAnswer<TransactionDetail>>;

/// The phase the detail of `tx_hash` states for its input `input`, which the
/// node says spends `spends`.
fn read_input_phase(
    ctx: &CheckContext,
    details: &mut Details,
    tx_hash: &str,
    input: u32,
    spends: &CellRef,
) -> anyhow::Result<PhaseRead> {
    let path = format!("transactions/{}/detail", tx_hash);
    if !details.contains_key(tx_hash) {
        let answer = api_get_answer::<TransactionDetail>(ctx, &path)?;
        details.insert(tx_hash.to_string(), answer);
    }
    let detail = match &details[tx_hash] {
        ApiAnswer::Body(detail) => detail,
        ApiAnswer::Refused {
            status,
            error,
            message,
        } => {
            if *status == 503 && error == "initializing" {
                return Ok(PhaseRead::Initializing(message.clone()));
            }
            return Ok(PhaseRead::Refused(record_refusal(
                &path,
                *status,
                error,
                message.clone(),
            )?));
        }
    };
    let row = detail
        .inputs
        .get(input as usize)
        .ok_or_else(|| anyhow!("GET {path}: no input {input}"))?;
    let previous = row
        .previous_output
        .as_ref()
        .ok_or_else(|| anyhow!("GET {path}: input {input} spends no cell"))?;
    if !previous.tx_hash.eq_ignore_ascii_case(&spends.tx_hash)
        || previous.index != i64::from(spends.index)
    {
        bail!(
            "GET {path}: input {input} spends {}:{}, the node's spends {}",
            previous.tx_hash,
            previous.index,
            spends.name()
        );
    }
    Ok(match &row.dao_phase {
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
        Some(phase) => bail!(
            "GET {path}: input {input} has an unknown phase '{}'",
            phase.phase
        ),
    })
}

/// Everything the API said of one withdrawal.
#[derive(Debug, Clone, PartialEq, Eq)]
struct WithdrawalReads {
    deposit: RecordRead,
    request: RecordRead,
    /// The request transaction's deposit input.
    deposit_phase: PhaseRead,
    /// The completion's withdrawing input; `None` for a pending withdrawal.
    request_phase: Option<PhaseRead>,
}

fn read_withdrawal(
    ctx: &CheckContext,
    details: &mut Details,
    withdrawal: &ChainWithdrawal,
) -> anyhow::Result<WithdrawalReads> {
    let deposit = read_record(ctx, &withdrawal.deposit)?;
    let request = read_record(ctx, &withdrawal.request)?;
    let deposit_phase = read_input_phase(
        ctx,
        details,
        &withdrawal.request.tx_hash,
        withdrawal.request.index,
        &withdrawal.deposit,
    )?;
    let request_phase = withdrawal
        .completion
        .as_ref()
        .map(|completion| {
            read_input_phase(
                ctx,
                details,
                &completion.tx_hash,
                completion.input,
                &withdrawal.request,
            )
        })
        .transpose()?;
    Ok(WithdrawalReads {
        deposit,
        request,
        deposit_phase,
        request_phase,
    })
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
        match (stated, chain.completion.as_ref()) {
            (None, None) => {}
            (Some(block), Some(completion)) if block == completion.block as i64 => {}
            (None, Some(completion)) => differences.push(format!(
                "{who} states no completion at or below block {anchor} (status {}, withdraw block \
                 {}); the node's transaction {} spent the withdrawing cell {request} in block {}",
                record.dao_status,
                optional(record.withdraw_block),
                completion.tx_hash,
                completion.block
            )),
            (Some(block), None) => differences.push(format!(
                "{who} states a completion in block {block}; the node's withdrawing cell {request} \
                 is unspent at block {anchor}"
            )),
            (Some(block), Some(completion)) => differences.push(format!(
                "{who} states a completion in block {block}; the node's transaction {} spent the \
                 withdrawing cell {request} in block {}",
                completion.tx_hash, completion.block
            )),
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

fn phase_difference(read: &PhaseRead, tx_hash: &str, expected: DaoPhase) -> Option<String> {
    let detail = format!("the transaction detail of {tx_hash}");
    match (read, expected) {
        (PhaseRead::Deposit, DaoPhase::Deposit) => None,
        (
            PhaseRead::Withdrawing { deposit_block },
            DaoPhase::Withdrawing {
                deposit_block: data,
            },
        ) if *deposit_block == data => None,
        (PhaseRead::Withdrawing { deposit_block }, DaoPhase::Deposit) => Some(format!(
            "{detail} reads it as a withdrawing cell of deposit block {deposit_block} (the record \
             it resolves to is a request's); its data on the node says a deposit"
        )),
        (
            PhaseRead::Withdrawing { deposit_block },
            DaoPhase::Withdrawing {
                deposit_block: data,
            },
        ) => Some(format!(
            "{detail} reads it as withdrawing the deposit of block {deposit_block}; its data on \
                 the node names deposit block {data}"
        )),
        (PhaseRead::Deposit, DaoPhase::Withdrawing { deposit_block }) => Some(format!(
            "{detail} reads it as a deposit (the record it resolves to is a deposit's); its data \
             on the node names its deposit's block {deposit_block}"
        )),
        (PhaseRead::NoPhase, _) => Some(format!(
            "{detail} states no Nervos DAO phase for it: the store does not hold it as a Nervos \
             DAO cell"
        )),
        (PhaseRead::Refused(message), _) => Some(format!("{detail} is refused: {message}")),
        (PhaseRead::Initializing(_), _) => None,
    }
}

/// Every finding of one withdrawal, by cell.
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
    if let Some(difference) = phase_difference(
        &reads.deposit_phase,
        &chain.request.tx_hash,
        DaoPhase::Deposit,
    ) {
        findings.entry(deposit).or_default().push(difference);
    }
    if let (Some(read), Some(completion)) = (&reads.request_phase, &chain.completion) {
        let data = DaoPhase::Withdrawing {
            deposit_block: chain.deposited_at,
        };
        if let Some(difference) = phase_difference(read, &completion.tx_hash, data) {
            findings.entry(request).or_default().push(difference);
        }
    }
    findings.retain(|_, details| !details.is_empty());
    findings
}

/// The rows read of each kind.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct RowsRead {
    /// Pending withdrawals' deposits whose record a cell page stated.
    status_1: usize,
    /// Completed withdrawals' deposits whose record a cell page stated.
    status_2: usize,
    /// Withdrawing cells read through their `dao_by_withdraw_tx` row: the
    /// record the cell page states is the deposit's own, and for a completed
    /// withdrawal its completion's detail read the cell as a request's.
    requests: usize,
    /// Of those, the completed withdrawals'.
    requests_by_detail: usize,
}

impl RowsRead {
    fn count(&mut self, reads: &WithdrawalReads, completed: bool) {
        if matches!(reads.deposit, RecordRead::Stated(_)) {
            if completed {
                self.status_2 += 1;
            } else {
                self.status_1 += 1;
            }
        }
        let deposits_own = match (&reads.deposit, &reads.request) {
            (RecordRead::Stated(of_deposit), RecordRead::Stated(of_request)) => {
                of_request.same_as(of_deposit)
            }
            _ => false,
        };
        let as_request = matches!(reads.request_phase, Some(PhaseRead::Withdrawing { .. }));
        if deposits_own && (!completed || as_request) {
            self.requests += 1;
            if completed {
                self.requests_by_detail += 1;
            }
        }
    }

    fn describe(&self) -> String {
        format!(
            "rows read: {} dao_deposits row(s) in status 1, {} in status 2, {} dao_by_withdraw_tx \
             row(s) ({} through a completion's transaction detail)",
            self.status_1, self.status_2, self.requests, self.requests_by_detail
        )
    }
}

/// A finding for each kind of row the chain says the store holds, of which
/// the check drew cells and read no row.
fn unread_kinds(sample: &ChainSample, read: RowsRead, anchor: u64) -> Vec<Finding> {
    let (pending, completed) = (sample.pending.len(), sample.completed.len());
    let mut findings = Vec::new();
    if pending > 0 && read.status_1 == 0 {
        findings.push(Finding {
            entity: "dao_deposits (status 1)".to_string(),
            details: vec![format!(
                "read no dao_deposits row in status 1, though the chain holds {} withdrawing \
                 cell(s) live at block {anchor} ({pending} drawn) whose deposits the store must \
                 record",
                sample.pending_population
            )],
        });
    }
    if completed > 0 && read.status_2 == 0 {
        findings.push(Finding {
            entity: "dao_deposits (status 2)".to_string(),
            details: vec![format!(
                "read no dao_deposits row in status 2, though the chain completed {completed} \
                 withdrawal(s) drawn at or below block {anchor} whose deposits the store must record"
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
        let network = Network::from_name(ctx.network)?;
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
                    match sample_chain(&client, &mut budget, network, height, per_kind, ctx.seed)
                        .await?
                    {
                        Ok(sample) => match reverify_anchor(&client, &mut budget, &anchor).await? {
                            Some(reason) => Err(reason),
                            None => Ok(sample),
                        },
                        Err(reason) => Err(reason),
                    };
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
        let sample = match sampled {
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
        progress.set_length((sample.pending.len() + sample.completed.len()) as u64);
        let mut details: Details = HashMap::new();
        let mut read = RowsRead::default();
        let mut by_cell: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (withdrawal, completed) in sample
            .pending
            .iter()
            .map(|w| (w, false))
            .chain(sample.completed.iter().map(|w| (w, true)))
        {
            let reads = read_withdrawal(ctx, &mut details, withdrawal)?;
            for phase in std::iter::once(&reads.deposit_phase).chain(reads.request_phase.iter()) {
                if let PhaseRead::Initializing(message) = phase {
                    return Ok(CheckResult::inconclusive(format!(
                        "the API's store has not written its Nervos DAO records yet: {message}"
                    )));
                }
            }
            read.count(&reads, completed);
            for (cell, differences) in compare_withdrawal(withdrawal, &reads, height) {
                by_cell.entry(cell).or_default().extend(differences);
            }
            progress.inc(1);
        }

        let held = sample.pending.len() + sample.completed.len();
        let checked = 2 * held as u64;
        let mut findings: Vec<Finding> = by_cell
            .into_iter()
            .map(|(entity, details)| Finding { entity, details })
            .collect();
        findings.extend(unread_kinds(&sample, read, height));
        let summary = format!(
            "{held} withdrawal(s) held at block {height}: {} pending of {} withdrawing cell(s) live \
             at it, {} completed of {} Nervos DAO cell(s) consumed at or below it ({} consumed \
             deposit(s) drawn and passed over); {}",
            sample.pending.len(),
            sample.pending_population,
            sample.completed.len(),
            sample.consumed_population,
            sample.passed_over,
            read.describe()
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

    /// Deposit `0xd1…:0` of block 10, asked to withdraw by `0xa1…` (block
    /// 20) at output 0, completed by `0xc1…` (input 2, block 30) when
    /// `completed`.
    fn withdrawal(completed: bool) -> ChainWithdrawal {
        ChainWithdrawal {
            deposit: cell(0xd1, 0),
            deposited_at: 10,
            request: cell(0xa1, 0),
            requested_at: 20,
            completion: completed.then(|| Completion {
                tx_hash: cell(0xc1, 0).tx_hash,
                input: 2,
                block: 30,
            }),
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
            deposit_phase: PhaseRead::Deposit,
            request_phase: completed.then_some(PhaseRead::Withdrawing { deposit_block: 10 }),
        }
    }

    /// The findings, as `(cell, every detail joined)`.
    fn findings(chain: &ChainWithdrawal, reads: &WithdrawalReads) -> Vec<(String, String)> {
        compare_withdrawal(chain, reads, ANCHOR)
            .into_iter()
            .map(|(cell, details)| (cell, details.join("\n")))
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
        assert!(findings(&withdrawal(false), &later).is_empty());
    }

    /// Every way a stated record can disagree with the chain is a finding
    /// on the cell that resolves to it, naming the record and both values.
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

        for (deposit_phase, request_phase, cell_name, words) in [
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
                PhaseRead::Deposit,
                PhaseRead::Refused("records it neither".into()),
                &request,
                "is refused: records it neither",
            ),
        ] {
            let reads = WithdrawalReads {
                deposit_phase,
                request_phase: Some(request_phase),
                ..agreeing(true)
            };
            let found = findings(&withdrawal(true), &reads);
            assert_eq!(found.len(), 1, "{words}: {found:?}");
            assert_eq!(&found[0].0, cell_name, "{words}");
            assert!(found[0].1.contains(words), "{words}: {found:?}");
        }
    }

    #[test]
    fn rows_are_counted_by_kind_and_a_kind_drawn_but_never_read_is_a_finding() {
        let mut read = RowsRead::default();
        read.count(&agreeing(false), false);
        read.count(&agreeing(true), true);
        assert_eq!(
            read,
            RowsRead {
                status_1: 1,
                status_2: 1,
                requests: 2,
                requests_by_detail: 1,
            }
        );
        // a completed withdrawal whose completion read its request as a
        // deposit's is no request row read
        let mut as_deposit = agreeing(true);
        as_deposit.request_phase = Some(PhaseRead::Deposit);
        let mut read = RowsRead::default();
        read.count(&as_deposit, true);
        assert_eq!(read.requests, 0);

        let sample = ChainSample {
            pending_population: 3,
            consumed_population: 9,
            passed_over: 4,
            pending: vec![withdrawal(false)],
            completed: vec![withdrawal(true)],
        };
        let all = RowsRead {
            status_1: 1,
            status_2: 1,
            requests: 2,
            requests_by_detail: 1,
        };
        assert!(unread_kinds(&sample, all, ANCHOR).is_empty());
        let none = unread_kinds(&sample, RowsRead::default(), ANCHOR);
        let entities: Vec<&str> = none.iter().map(|f| f.entity.as_str()).collect();
        assert_eq!(
            entities,
            vec![
                "dao_deposits (status 1)",
                "dao_deposits (status 2)",
                "dao_by_withdraw_tx"
            ]
        );
        assert!(none[2].details[0].contains("read no dao_by_withdraw_tx row"));
        // a kind the chain holds none of asks for no row
        let only_pending = ChainSample {
            completed: vec![],
            ..sample
        };
        let found = unread_kinds(
            &only_pending,
            RowsRead {
                status_1: 1,
                requests: 1,
                ..RowsRead::default()
            },
            ANCHOR,
        );
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn a_refusal_is_a_finding_in_the_resolvers_words_or_for_a_missing_cell_only() {
        for words in RECORD_REFUSALS {
            let message = format!("Nervos DAO cell 0xab:0 {words} 0xcd:1");
            assert_eq!(
                record_refusal("cells/0xab/0", 500, "internal_error", message.clone()).unwrap(),
                message
            );
        }
        assert!(record_refusal("cells/0xab/0", 404, "not_found", "Cell not found".into()).is_ok());
        let error = record_refusal(
            "cells/0xab/0",
            500,
            "internal_error",
            "spending transaction for cell 0xab:0 requires CKB RocksDB reader".into(),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("GET cells/0xab/0 returned 500"), "{error}");
        // the resolver's words in another status are no statement of it
        assert!(record_refusal("cells/0xab/0", 503, "x", RECORD_REFUSALS[0].into()).is_err());
    }

    /// The refusals the check reads as the store's statement are the words
    /// the API's resolver and its transaction detail say.
    #[test]
    fn the_resolvers_refusals_are_the_apis_words() {
        let sources = [
            include_str!("../../../ckbadger-store/src/dao_ops.rs"),
            include_str!("../../../api/src/routes/transactions.rs"),
        ];
        for words in RECORD_REFUSALS {
            let one_line = |source: &str| {
                source
                    .split_whitespace()
                    .filter(|word| *word != "\\")
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            assert!(
                sources
                    .iter()
                    .any(|source| one_line(source).contains(words)),
                "'{words}' is said by neither the resolver nor the transaction detail"
            );
        }
    }

    #[test]
    fn a_cell_is_named_and_read_back_as_s31_names_it() {
        let named = cell(0xab, 3).name();
        assert_eq!(named, format!("0x{}:3", "ab".repeat(32)));
        assert_eq!(CellRef::parse(&named).unwrap(), cell(0xab, 3));
        assert!(CellRef::parse("0xab").is_err());
    }
}
