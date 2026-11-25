//! S45: a token's rows against the node's own live cells (lane "verify token
//! cells").
//!
//! No other check holds a token's row, its supply and its holders to the
//! chain: a store whose bulk sync recorded no amount for the cells of the
//! xUDT-compatible deployments (the regression ca0a466f fixed) had no token
//! row, no holder and no transfer for their three tokens, and every check
//! passed. This one reads the chain's own
//! statement of who holds what: the live cells of a token's type script as
//! the node's indexer lists them, each cell's amount read here by the chain's
//! rule ([`cell_amount`]), summed per lock script, against the token row and
//! every holder row the explorer answers.
//!
//! ## The pick starts from the node
//!
//! A token the store lacks cannot be drawn from the store's rows, so the
//! sample is drawn from the chain. The UDT pairs are read from the registry
//! ([`udt_pairs`]): every code hash its entries name, on either network, by
//! each hash type, that the amount rule's pair test
//! (`UdtParser::is_udt_code_hash_bytes`) says is a token's. Under EVERY pair
//! the node's live cells are walked for their distinct type scripts, the
//! tokens the chain holds ([`Node::pair_tokens`]), and at most
//! `--sample-count` of each pair's tokens are drawn by the run's seed (all of
//! them when the pair holds no more). Where no token of a pair's sample
//! needs a row (below), the draw goes on past the sample until one that does
//! has been held to the explorer, or the pair holds none (the result line
//! says so, by pair). So a loss that takes a whole pair is seen by any run,
//! whatever the seed and the sample count.
//!
//! The walk does not read a pair's every cell. The node's type index is
//! ordered by (type script, block, transaction index, output index), and a
//! cursor is that key: the first cell after a cursor names the next token,
//! and the token's last cell (its exact script, read backwards) is the cursor
//! past all its cells. Three requests a token, whatever its cells: the third
//! takes the last cell of the token before once more, because the node seeks
//! to a cursor and skips one cell, the cursor's own while it is there and the
//! next token's first when it has been spent. The order is not taken on
//! trust: every cursor the node returns is held to the key of the cell it
//! came with, and a node that answers otherwise (another indexer) is refused.
//!
//! ## Which token needs a row
//!
//! A token needs a row exactly when one of its live cells carries a parsable
//! amount (16 data bytes or more), zero included: such a cell is filed as the
//! token's, and the API answers 500 for an indexed token cell that carries an
//! amount and finds no row (`transaction_cells`: "missing indexed token
//! metadata"). Only a token whose every live cell holds data under 16 bytes
//! may lack one; the result line counts those.
//!
//! ## One state on both sides
//!
//! The node and the explorer are read moments apart, and a token moves.
//! Rows that agree are agreement. Rows that differ are a finding only when
//! both sides read the same state of the token: the token is read again
//! between the block the explorer's view stood at and the node's indexer tip,
//! each read before and after; a difference stands when every one of those
//! blocks is the node's block at its height and the node lists no
//! transaction of the token between the lowest and the highest
//! ([`standing`]). Otherwise the token is read again, up to [`REREADS`]
//! times, each time once the explorer's indexer has reached the node's tip
//! (what S43 waits for); a token never read standing still is named and the
//! run is inconclusive, never a pass and never a finding. An explorer whose
//! indexer does not follow the node is not an error here: a token that stood
//! still since the explorer's block is still held to the node, and one that
//! moved is named.
//!
//! ## The node is a declared source
//!
//! The comparison goes both ways, so it believes the node's list is whole: a
//! node whose index was built from a later block, or with a filter, lists
//! fewer cells, and each missing cell would read as a holder the chain does
//! not have. The node is therefore qualified as S25 and S31 qualify it (the
//! operator's `verify-source.toml` against the live node); a node that is
//! not is inconclusive. The declaration does not cover a node that indexes
//! its transaction pool (`index_tx_pool`, off by default): its `get_cells`
//! leaves out the cells pending transactions spend, and a finding of a
//! holder the node lacks says so.
//!
//! ## What it does not reach
//!
//! - A deployment the registry does not hold, or one the indexer's pair rule
//!   does not call a token's: the pairs come through that rule, so the check
//!   sees the pairs the indexer sees. For the same reason the `standard`
//!   comparison can only show a store written under another rule than this
//!   build's, never a wrong rule.
//! - A token the chain holds no live cell of: the pick starts from the
//!   node's cells, so a row the explorer still holds for it is not read.
//! - A pair's tokens past `--sample-count` (none on mainnet at the default).
//! - The row of a token whose every live cell holds data under 16 bytes:
//!   such cells ask for none (the result line counts those tokens).
//! - A token the walk does not list. Its args are another token's args and
//!   more bytes, and those bytes, with its own cells' block, transaction
//!   index and output index after them, sort between that token's first and
//!   last cell: its cells lie inside the stretch the walk steps over. Five
//!   bytes `00 00 00 00 01` do under any token with cells on both sides of
//!   block 16,777,216; four zero bytes and a block number between the
//!   token's first and last block do.
//! - A token whose cells come and go under the walk in one way: the last
//!   cell of the token before is spent after the walk asked past it and is
//!   back (a reorg) when the walk takes it again. The node then skipped the
//!   next token's first cell unseen, and a next token of one live cell is
//!   not listed in that run.
//! - A token's history: transfers and their counts are not live cells.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;

use anyhow::{anyhow, bail, ensure, Context as _};
use ckbadger_common::TokenBalance;

use super::api_checks::{api_view_anchor, indexer_reaches_node_tip, AnchorRecord};
use super::checks::*;
use super::entity_history::run_on_dedicated_runtime;
use super::sampling::LcgSampler;
use super::source::{qualify_source, SourceAnchor, SourceDeclaration, SourceQualification};
use crate::label_import::{bundled::script_labels, ImportDeployment};
use crate::parser::registry::HASH_TYPES;
use crate::parser::script::ScriptParser;
use crate::parser::udt::{UdtParser, UdtStandard};
use crate::rpc::{parse_hex_to_bytes, CkbRpcClient, Script};

pub struct TokenRowsMatchNodeCells;

/// Live cells per `get_cells` answer when a token's cells are read.
const NODE_CELLS_PAGE: usize = if cfg!(test) { 3 } else { 1_000 };
/// Holder rows per `/tokens/{hash}/holders` answer (the route's most).
const HOLDERS_PAGE: usize = if cfg!(test) { 2 } else { 100 };
/// How many times a token whose rows differ is read again before it is
/// named as never read standing still.
const REREADS: usize = 5;
/// The rest between two of those reads.
const REREAD_INTERVAL: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_millis(5)
} else {
    std::time::Duration::from_secs(1)
};
/// Holder differences listed per token; the rest are counted.
const MAX_LISTED_HOLDERS: usize = 20;
/// Differences listed for a token never read standing still; the rest are
/// counted.
const MAX_LISTED_UNSETTLED: usize = 3;
/// The node's type index prefix (`KeyPrefix::CellTypeScript`): the first byte
/// of a type query's cursor.
const TYPE_INDEX_PREFIX: u8 = 0x60;
/// How many times in a row the walk asks again at one step, the node's cells
/// having moved under it, before it ends in error.
const WALK_RETAKES: usize = 8;
/// How many times the walk of one pair starts again (the token it stood on
/// lost every cell, its cursor with them) before it ends in error.
const WALK_RESTARTS: usize = 3;

/// The bytes of a UDT cell's amount.
const AMOUNT_BYTES: usize = 16;

/// A UDT cell's amount by the chain's rule (sUDT, RFC 25; the xUDT layout,
/// RFC 52): the first 16 bytes of its data, a little-endian `u128`. Data
/// under 16 bytes holds none. Stated here and not borrowed from the indexer's
/// parser: the check reads the chain on its own.
fn cell_amount(data: &[u8]) -> Option<u128> {
    let bytes: [u8; AMOUNT_BYTES] = data.get(..AMOUNT_BYTES)?.try_into().ok()?;
    Some(u128::from_le_bytes(bytes))
}

// ── The pairs ─────────────────────────────────────────────────────────────

/// A pair (code hash, hash type) whose cells are a token's, and the standard
/// its tokens' rows state.
#[derive(Debug, Clone, PartialEq, Eq)]
struct UdtPair {
    code_hash: [u8; 32],
    hash_type: u8,
    standard: UdtStandard,
}

impl UdtPair {
    fn code_hash_hex(&self) -> String {
        format!("0x{}", hex::encode(self.code_hash))
    }

    fn hash_type_label(&self) -> &'static str {
        ckbadger_common::hash_type_label(self.hash_type)
            .expect("a pair of the registry carries a hash type CKB defines")
    }

    /// The pair's type script with `args`.
    fn script(&self, args: &str) -> Script {
        Script {
            code_hash: self.code_hash_hex(),
            hash_type: self.hash_type_label().to_string(),
            args: args.to_string(),
        }
    }

    /// The pair on the result line: its standard, the head of its code hash,
    /// its hash type.
    fn short(&self) -> String {
        format!(
            "{} 0x{}…:{}",
            self.standard.as_str(),
            hex::encode(&self.code_hash[..4]),
            self.hash_type_label()
        )
    }
}

/// The UDT pairs, read from the registry itself: every code hash its entries
/// name on either network (a deployment's reference, its version's binary, a
/// pseudo deployment's code hash), by each hash type CKB defines, that THE
/// pair rule of the amount (`UdtParser::is_udt_code_hash_bytes`: sUDT, xUDT,
/// every `udt`-category deployment) says is a token's. Nothing is listed here
/// and the rule is not restated: the candidates are every entry's hashes, and
/// the rule alone decides.
///
/// The candidates are every network's hashes; the rule decides for
/// `network` alone (re-sync round E, rule 1): a `type` reference is a token's
/// only on the network whose deployment lists it, a validated version's
/// binary by a data hash type on both (round 5, K1: an `unread` or
/// `not_validated` version's binary on neither). Sorted by code hash, then
/// hash type.
fn udt_pairs(network: crate::parser::registry::Network) -> anyhow::Result<Vec<UdtPair>> {
    let mut code_hashes: BTreeSet<Vec<u8>> = BTreeSet::new();
    for meta in script_labels() {
        for deployments in [meta.mainnet.as_ref(), meta.testnet.as_ref()]
            .into_iter()
            .flatten()
        {
            for deployment in deployments.import_deployments() {
                match deployment {
                    ImportDeployment::Version(version) => {
                        code_hashes.insert(parse_hex_to_bytes(&version.canonical_ref_hash));
                        code_hashes.insert(parse_hex_to_bytes(&version.version_hash));
                    }
                    ImportDeployment::Pseudo(pseudo) => {
                        code_hashes.insert(parse_hex_to_bytes(&pseudo.code_hash));
                    }
                    // a declared retired Type ID runs no code and is no token
                    ImportDeployment::Retired(_) => {}
                }
            }
        }
    }
    let mut pairs = Vec::new();
    for code_hash in code_hashes {
        for hash_type in HASH_TYPES {
            let Some(standard) = UdtParser::is_udt_code_hash_bytes(network, &code_hash, hash_type)
            else {
                continue;
            };
            pairs.push(UdtPair {
                code_hash: code_hash.as_slice().try_into().map_err(|_| {
                    anyhow!(
                        "the registry's UDT code hash 0x{} is not 32 bytes",
                        hex::encode(&code_hash)
                    )
                })?,
                hash_type: u8::try_from(hash_type)?,
                standard,
            });
        }
    }
    Ok(pairs)
}

/// The places of `tokens` in the order the seed draws them.
fn draw_order(tokens: &[Script], seed: u64) -> Vec<usize> {
    let mut drawn: Vec<usize> = (0..tokens.len()).collect();
    LcgSampler::new(seed).shuffle(&mut drawn);
    drawn
}

/// At most `count` of `tokens`, drawn by `seed`, in the order they were
/// listed: every token of the pair can be drawn.
fn pick_tokens(tokens: &[Script], count: usize, seed: u64) -> Vec<&Script> {
    let mut drawn = draw_order(tokens, seed);
    drawn.truncate(count);
    drawn.sort_unstable();
    drawn.into_iter().map(|at| &tokens[at]).collect()
}

/// The tokens the draw comes to past the sample, in the order it draws them:
/// where no token of a pair's sample needs a row, the draw goes on through
/// these until one that does has been held to the explorer.
fn past_the_sample(tokens: &[Script], count: usize, seed: u64) -> Vec<&Script> {
    draw_order(tokens, seed)
        .into_iter()
        .skip(count)
        .map(|at| &tokens[at])
        .collect()
}

/// The seed of a pair's draw: the run's, the check's number and the pair
/// itself, so one pair's draw does not depend on how many pairs the registry
/// lists before it.
fn pair_seed(seed: u64, pair: &UdtPair) -> u64 {
    let head: [u8; 8] = pair.code_hash[..8]
        .try_into()
        .expect("eight bytes of a code hash");
    seed.wrapping_add(45) ^ u64::from_be_bytes(head) ^ u64::from(pair.hash_type)
}

// ── The node ──────────────────────────────────────────────────────────────

/// A block a read stood at.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Block {
    number: u64,
    hash: String,
}

impl std::fmt::Display for Block {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "block {} ({})", self.number, self.hash)
    }
}

impl Block {
    fn of_anchor(anchor: &AnchorRecord) -> anyhow::Result<Self> {
        Ok(Self {
            number: u64::try_from(anchor.block_number)
                .map_err(|_| anyhow!("the explorer's view names block {}", anchor.block_number))?,
            hash: anchor.block_hash.to_ascii_lowercase(),
        })
    }
}

#[derive(serde::Deserialize)]
struct RpcAnswer {
    #[serde(default)]
    result: Option<serde_json::Value>,
    #[serde(default)]
    error: Option<RpcFault>,
}

#[derive(serde::Deserialize)]
struct RpcFault {
    code: i64,
    message: String,
}

#[derive(Debug, serde::Deserialize)]
struct NodeCellsPage {
    objects: Vec<NodeCell>,
    last_cursor: String,
}

/// One live cell as the node's indexer lists it.
#[derive(Debug, serde::Deserialize)]
struct NodeCell {
    out_point: NodeOutPoint,
    output: NodeOutput,
    #[serde(default)]
    output_data: Option<String>,
    block_number: String,
    tx_index: String,
}

#[derive(Debug, serde::Deserialize)]
struct NodeOutPoint {
    tx_hash: String,
    index: String,
}

#[derive(Debug, serde::Deserialize)]
struct NodeOutput {
    lock: Script,
    #[serde(rename = "type")]
    type_: Option<Script>,
}

fn hex_u64(raw: &str, what: &str) -> anyhow::Result<u64> {
    let digits = raw
        .strip_prefix("0x")
        .ok_or_else(|| anyhow!("the node's {what} '{raw}' is not 0x-prefixed hex"))?;
    u64::from_str_radix(digits, 16).map_err(|e| anyhow!("the node's {what} '{raw}': {e}"))
}

fn hex_bytes(raw: &str, what: &str) -> anyhow::Result<Vec<u8>> {
    let digits = raw
        .strip_prefix("0x")
        .ok_or_else(|| anyhow!("the node's {what} '{raw}' is not 0x-prefixed hex"))?;
    hex::decode(digits).map_err(|e| anyhow!("the node's {what} '{raw}': {e}"))
}

/// A script as the node's index keys it: code hash, hash type byte, args.
fn script_raw(script: &Script) -> anyhow::Result<Vec<u8>> {
    let mut raw = hex_bytes(&script.code_hash, "code hash")?;
    ensure!(
        raw.len() == 32,
        "the node's code hash {} is not 32 bytes",
        script.code_hash
    );
    raw.push(
        ckbadger_common::hash_type_from_label(&script.hash_type)
            .ok_or_else(|| anyhow!("the node's hash type '{}'", script.hash_type))?,
    );
    raw.extend(hex_bytes(&script.args, "script args")?);
    Ok(raw)
}

fn script_hash_hex(script: &Script) -> String {
    format!(
        "0x{}",
        hex::encode(ScriptParser::compute_script_hash(script))
    )
}

impl NodeCell {
    fn out_point(&self) -> String {
        format!("{}:{}", self.out_point.tx_hash, self.out_point.index)
    }

    fn type_script(&self) -> anyhow::Result<&Script> {
        self.output.type_.as_ref().ok_or_else(|| {
            anyhow!(
                "the node listed cell {} without a type script for a type script query",
                self.out_point()
            )
        })
    }

    /// The cell's key in the node's type index: the index's prefix byte, the
    /// type script, the block (8 bytes, big endian), the transaction's index
    /// in it (4), the output's index (4).
    fn type_index_key(&self) -> anyhow::Result<Vec<u8>> {
        let mut key = vec![TYPE_INDEX_PREFIX];
        key.extend(script_raw(self.type_script()?)?);
        key.extend(hex_u64(&self.block_number, "block number")?.to_be_bytes());
        key.extend(u32::try_from(hex_u64(&self.tx_index, "transaction index")?)?.to_be_bytes());
        key.extend(u32::try_from(hex_u64(&self.out_point.index, "output index")?)?.to_be_bytes());
        Ok(key)
    }
}

/// A token's live cells as the node lists them, summed per lock.
#[derive(Debug, Default)]
struct NodeTokenCells {
    /// Every live cell of the type script, whatever its data.
    cells: u64,
    /// Those whose data is under 16 bytes: live cells that hold no amount.
    short_cells: u64,
    /// Those that hold an amount above zero.
    funded_cells: u64,
    /// Lock script hash → the sum of its cells' amounts (a lock whose cells
    /// all hold zero is here with zero, and is no holder).
    balances: BTreeMap<String, TokenBalance>,
    /// Lock script hash → its cells with data under 16 bytes.
    short_by_lock: BTreeMap<String, u64>,
}

impl NodeTokenCells {
    fn add(&mut self, lock: &Script, data: &[u8]) -> anyhow::Result<()> {
        self.cells += 1;
        let lock = script_hash_hex(lock);
        let Some(amount) = cell_amount(data) else {
            self.short_cells += 1;
            *self.short_by_lock.entry(lock).or_default() += 1;
            return Ok(());
        };
        if amount > 0 {
            self.funded_cells += 1;
        }
        let held = self.balances.entry(lock).or_default();
        *held = held
            .checked_add(&TokenBalance::from(amount))
            .ok_or_else(|| anyhow!("a lock's amounts sum past 256 bits"))?;
        Ok(())
    }

    /// The cells that carry an amount, zero included.
    fn amount_cells(&self) -> u64 {
        self.cells - self.short_cells
    }

    /// A token needs a row exactly when one of its live cells carries an
    /// amount (16 data bytes or more), zero included: such a cell is filed
    /// as the token's, and the API demands a row for it. Only a token whose
    /// every live cell holds data under 16 bytes may lack one.
    fn needs_row(&self) -> bool {
        self.amount_cells() > 0
    }

    /// The holders: the locks that hold an amount above zero.
    fn holders(&self) -> impl Iterator<Item = (&String, &TokenBalance)> {
        self.balances.iter().filter(|(_, held)| !held.is_zero())
    }

    fn supply(&self) -> anyhow::Result<TokenBalance> {
        self.balances
            .values()
            .try_fold(TokenBalance::zero(), |supply, held| {
                supply.checked_add(held)
            })
            .ok_or_else(|| anyhow!("the token's amounts sum past 256 bits"))
    }
}

/// The last token the walk of a pair listed and its last cell: the cursor
/// the next token is asked after.
struct WalkAnchor {
    token: Script,
    cursor: String,
    key: Vec<u8>,
}

/// The node's JSON-RPC, read as S43 and S44 read it (a blocking request per
/// call), with the node's own error kept: a method the node does not know is
/// an error that says so, not an empty answer.
struct Node<'a> {
    ctx: &'a CheckContext,
    url: &'a str,
}

impl Node<'_> {
    fn call(
        &self,
        method: &'static str,
        params: serde_json::Value,
    ) -> anyhow::Result<serde_json::Value> {
        let answer: RpcAnswer = self
            .ctx
            .http
            .post(self.url)
            .json(&serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": method, "params": params,
            }))
            .send()
            .with_context(|| format!("the node's {method}"))?
            .error_for_status()
            .with_context(|| format!("the node's {method}"))?
            .json()
            .with_context(|| format!("the node's {method} answer"))?;
        if let Some(fault) = answer.error {
            bail!(
                "the node's {method} answered RPC error {}: {}",
                fault.code,
                fault.message
            );
        }
        Ok(answer.result.unwrap_or(serde_json::Value::Null))
    }

    /// The block the node's indexer stands at.
    fn tip(&self) -> anyhow::Result<Block> {
        let tip = self.call("get_indexer_tip", serde_json::json!([]))?;
        Ok(Block {
            number: hex_u64(
                tip["block_number"].as_str().unwrap_or_default(),
                "indexer tip block number",
            )?,
            hash: tip["block_hash"]
                .as_str()
                .ok_or_else(|| anyhow!("the node's indexer tip names no block hash"))?
                .to_ascii_lowercase(),
        })
    }

    /// The hash of the node's block at `number`, if it holds one.
    fn block_hash(&self, number: u64) -> anyhow::Result<Option<String>> {
        let hash = self.call(
            "get_block_hash",
            serde_json::json!([format!("0x{number:x}")]),
        )?;
        Ok(hash.as_str().map(str::to_ascii_lowercase))
    }

    /// One answer of `get_cells` for the type script `script`: by `prefix`
    /// (every script that starts with it) or `exact`, in the type index's
    /// order (`asc`) or against it (`desc`), after `after`.
    fn cells(
        &self,
        script: &Script,
        mode: &str,
        with_data: bool,
        order: &str,
        limit: usize,
        after: Option<&str>,
    ) -> anyhow::Result<NodeCellsPage> {
        let page = self.call(
            "get_cells",
            serde_json::json!([
                {
                    "script": script,
                    "script_type": "type",
                    "script_search_mode": mode,
                    "with_data": with_data,
                },
                order,
                format!("0x{limit:x}"),
                after,
            ]),
        )?;
        let page: NodeCellsPage =
            serde_json::from_value(page).context("the node's get_cells answer")?;
        ensure!(
            page.objects.len() <= limit,
            "the node's get_cells answered {} cells for a limit of {limit}",
            page.objects.len()
        );
        Ok(page)
    }

    /// The cursor `cell` came with is its key in the type index. The walk of
    /// a pair's tokens rests on that order; a node that names its cursors
    /// otherwise is not read wrongly, it is refused.
    fn hold_cursor_to_key(cursor: &str, cell: &NodeCell) -> anyhow::Result<Vec<u8>> {
        let key = cell.type_index_key()?;
        ensure!(
            cursor
                .strip_prefix("0x")
                .is_some_and(|cursor| cursor.eq_ignore_ascii_case(&hex::encode(&key))),
            "the node's get_cells cursor {cursor} is not the type index key of the cell it came \
             with ({}, key 0x{}): this check walks a pair's tokens in the order of the node's \
             type index (type script, block, transaction index, output index), which a node whose \
             indexer orders its answers or names its cursors otherwise (a rich indexer) does not \
             offer",
            cell.out_point(),
            hex::encode(&key)
        );
        Ok(key)
    }

    /// The tokens the node holds live cells of under `pair`: the distinct
    /// type scripts of its cells, in the type index's order, without reading
    /// every cell. The first cell after the cursor names the next token; the
    /// token's last cell (its exact script, read backwards) is the cursor
    /// past all its cells.
    ///
    /// The node holds no view between two requests, and it seeks to a cursor
    /// and skips one cell: the cursor's own while it is there, the next
    /// token's first once the cursor's cell has been spent. So each step
    /// takes the last cell of the token before once more after asking past
    /// it, and steps on only when that is still the cursor: the cell was
    /// there before the request and after it. Where it is not (the token
    /// gained a cell, which the node then lists as the token again, or its
    /// last cell was spent), the walk takes the token's last cell as it is
    /// now and asks again, [`WALK_RETAKES`] times at one step before it ends
    /// in error. Three requests a token.
    fn pair_tokens(&self, pair: &UdtPair) -> anyhow::Result<Vec<Script>> {
        let every_args = pair.script("0x");
        let mut tokens: Vec<Script> = Vec::new();
        let mut listed: HashSet<String> = HashSet::new();
        let mut anchor: Option<WalkAnchor> = None;
        // how many times in a row the node's cells moved under this step
        let mut moved = 0usize;
        let mut restarts = 0usize;
        loop {
            let page = self.cells(
                &every_args,
                "prefix",
                false,
                "asc",
                1,
                anchor.as_ref().map(|stood| stood.cursor.as_str()),
            )?;
            if let Some(stood) = anchor.as_ref() {
                let last = self.cells(&stood.token, "exact", false, "desc", 1, None)?;
                let now = match last.objects.first() {
                    Some(cell) => Some(Self::hold_cursor_to_key(&last.last_cursor, cell)?),
                    None => None,
                };
                if now.as_ref() != Some(&stood.key) {
                    let token = stood.token.clone();
                    match now {
                        // the token gained a cell, or its last cell was
                        // spent: its last cell as it is now, and ask again
                        Some(key) => {
                            moved += 1;
                            ensure!(
                                moved <= WALK_RETAKES,
                                "the node listed token {} {} {} again past its last cell \
                                 {WALK_RETAKES} times over: its cells move at every step of the \
                                 walk",
                                token.code_hash,
                                token.hash_type,
                                token.args
                            );
                            anchor = Some(WalkAnchor {
                                token,
                                cursor: last.last_cursor,
                                key,
                            });
                        }
                        // every cell of the token is gone, its cursor with
                        // them: nothing of it is left to ask past
                        None => {
                            restarts += 1;
                            ensure!(
                                restarts <= WALK_RESTARTS,
                                "the walk of the pair started again {WALK_RESTARTS} times: each \
                                 time the token it stood on ({} {} {} the last) had lost every \
                                 cell",
                                token.code_hash,
                                token.hash_type,
                                token.args
                            );
                            tokens.clear();
                            listed.clear();
                            anchor = None;
                            moved = 0;
                        }
                    }
                    continue;
                }
            }
            let Some(first) = page.objects.first() else {
                return Ok(tokens);
            };
            let first_key = Self::hold_cursor_to_key(&page.last_cursor, first)?;
            let token = first.type_script()?.clone();
            ensure!(
                token.code_hash.eq_ignore_ascii_case(&every_args.code_hash)
                    && token.hash_type == every_args.hash_type,
                "the node listed cell {} of {} {} for the pair {} {}",
                first.out_point(),
                token.code_hash,
                token.hash_type,
                every_args.code_hash,
                every_args.hash_type
            );
            if let Some(stood) = anchor.as_ref() {
                ensure!(
                    first_key > stood.key,
                    "the node's get_cells answered cell {} at or before the cursor {}",
                    first.out_point(),
                    stood.cursor
                );
                if token == stood.token {
                    // a cell of the token before that the node held when it
                    // answered and no more when its last cell was taken
                    // again: ask again
                    moved += 1;
                    ensure!(
                        moved <= WALK_RETAKES,
                        "the node listed token {} {} {} again past its last cell {WALK_RETAKES} \
                         times over: its cells move at every step of the walk",
                        token.code_hash,
                        token.hash_type,
                        token.args
                    );
                    continue;
                }
            }
            let last = self.cells(&token, "exact", false, "desc", 1, None)?;
            let Some(last_cell) = last.objects.first() else {
                // every cell of the token spent between the two requests
                moved += 1;
                ensure!(
                    moved <= WALK_RETAKES,
                    "the node listed a cell of token {} {} {} and then none of it, \
                     {WALK_RETAKES} times over",
                    token.code_hash,
                    token.hash_type,
                    token.args
                );
                continue;
            };
            ensure!(
                last_cell.type_script()? == &token,
                "the node listed cell {} for another type script than the one asked",
                last_cell.out_point()
            );
            let key = Self::hold_cursor_to_key(&last.last_cursor, last_cell)?;
            ensure!(
                listed.insert(token.args.to_ascii_lowercase()),
                "the node listed token {} {} {} again after another token: its type index is not \
                 in key order",
                token.code_hash,
                token.hash_type,
                token.args
            );
            tokens.push(token.clone());
            anchor = Some(WalkAnchor {
                token,
                cursor: last.last_cursor,
                key,
            });
            moved = 0;
        }
    }

    /// Every live cell of `token`, summed per lock: page after page until
    /// the node answers none. A short page is not the end (as S31 reads): a
    /// node, or a gateway before it, that answers fewer cells than asked
    /// would otherwise end every large token early, the same at each read.
    fn token_cells(&self, token: &Script) -> anyhow::Result<NodeTokenCells> {
        let mut cells = NodeTokenCells::default();
        let mut cursors: HashSet<String> = HashSet::new();
        let mut after: Option<String> = None;
        loop {
            let page = self.cells(
                token,
                "exact",
                true,
                "asc",
                NODE_CELLS_PAGE,
                after.as_deref(),
            )?;
            if page.objects.is_empty() {
                return Ok(cells);
            }
            for cell in &page.objects {
                ensure!(
                    cell.type_script()? == token,
                    "the node listed cell {} for another type script than the one asked",
                    cell.out_point()
                );
                let data = cell.output_data.as_deref().ok_or_else(|| {
                    anyhow!("the node listed cell {} without its data", cell.out_point())
                })?;
                cells.add(&cell.output.lock, &hex_bytes(data, "cell data")?)?;
            }
            ensure!(
                cursors.insert(page.last_cursor.clone()),
                "the node's get_cells did not move past cursor {}",
                page.last_cursor
            );
            after = Some(page.last_cursor);
        }
    }

    /// The block of a transaction of `token` in blocks `after + 1 ..=
    /// through`, if the node lists one.
    fn token_moved_in(
        &self,
        token: &Script,
        after: u64,
        through: u64,
    ) -> anyhow::Result<Option<u64>> {
        let page = self.call(
            "get_transactions",
            serde_json::json!([
                {
                    "script": token,
                    "script_type": "type",
                    "script_search_mode": "exact",
                    "filter": {
                        "block_range": [format!("0x{:x}", after + 1), format!("0x{:x}", through + 1)],
                    },
                },
                "asc",
                "0x1",
                null,
            ]),
        )?;
        let objects = page["objects"]
            .as_array()
            .ok_or_else(|| anyhow!("the node's get_transactions answered no objects"))?;
        objects
            .first()
            .map(|record| {
                hex_u64(
                    record["block_number"].as_str().unwrap_or_default(),
                    "transaction block number",
                )
            })
            .transpose()
    }
}

// ── The explorer ──────────────────────────────────────────────────────────

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct TokenRowRecord {
    type_code_hash: String,
    type_hash_type: String,
    type_args: String,
    standard: String,
    total_supply: String,
    holders_count: i64,
    /// The row's live cells. The route always states them; a row that does
    /// not is an error ([`explorer_token`]).
    #[serde(default)]
    cells_count: Option<i64>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct HolderRowRecord {
    lock_script_hash: String,
    balance: String,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct HoldersPageRecord {
    data: Vec<HolderRowRecord>,
    total: Option<i64>,
    next_cursor: Option<String>,
    total_supply: String,
}

/// What the explorer answers for a token: its row and every holder row.
struct ExplorerToken {
    row: TokenRowRecord,
    /// The row's live cells.
    cells_count: i64,
    /// (lock script hash, balance) as listed, every page.
    holders: Vec<(String, TokenBalance)>,
    /// The holders list's own count and supply (its first page's).
    list_total: Option<i64>,
    list_supply: TokenBalance,
}

fn parse_balance(raw: &str, what: &str) -> anyhow::Result<TokenBalance> {
    raw.parse::<TokenBalance>()
        .map_err(|e| anyhow!("the explorer's {what} '{raw}': {e}"))
}

/// The token row and every holder row of `type_hash`; `None` when the
/// explorer has no row for it (a 404, and nothing else).
fn explorer_token(ctx: &CheckContext, type_hash: &str) -> anyhow::Result<Option<ExplorerToken>> {
    let Some(row) = api_get_or_not_found::<TokenRowRecord>(ctx, &format!("tokens/{type_hash}"))?
    else {
        return Ok(None);
    };
    let cells_count = row.cells_count.ok_or_else(|| {
        anyhow!(
            "GET tokens/{type_hash} states no `cellsCount` (missing or null): a token row always \
             states its live cells"
        )
    })?;
    let mut holders = Vec::new();
    let mut first: Option<(Option<i64>, TokenBalance)> = None;
    let mut cursors: HashSet<String> = HashSet::new();
    let mut cursor: Option<String> = None;
    loop {
        let path = match &cursor {
            None => format!("tokens/{type_hash}/holders?limit={HOLDERS_PAGE}"),
            Some(cursor) => {
                format!("tokens/{type_hash}/holders?limit={HOLDERS_PAGE}&cursor={cursor}")
            }
        };
        // the row left between two requests (a rollback): no row
        let Some(page) = api_get_or_not_found::<HoldersPageRecord>(ctx, &path)? else {
            return Ok(None);
        };
        if first.is_none() {
            first = Some((
                page.total,
                parse_balance(&page.total_supply, "holders list totalSupply")?,
            ));
        }
        for holder in page.data {
            holders.push((
                holder.lock_script_hash.to_ascii_lowercase(),
                parse_balance(&holder.balance, "holder balance")?,
            ));
        }
        let Some(next) = page.next_cursor else {
            break;
        };
        ensure!(
            cursors.insert(next.clone()),
            "GET tokens/{type_hash}/holders did not move past cursor {next}"
        );
        cursor = Some(next);
    }
    let (list_total, list_supply) = first.expect("the holders list answered a page");
    Ok(Some(ExplorerToken {
        row,
        cells_count,
        holders,
        list_total,
        list_supply,
    }))
}

/// Everything on which the explorer's answer for `token` is not the node's
/// cells: nothing when they agree. A token needs a row exactly when one of
/// its live cells carries an amount, zero included
/// ([`NodeTokenCells::needs_row`]); the missing row of a token whose every
/// live cell holds data under 16 bytes is no difference (the result line
/// counts such tokens).
fn token_differences(
    pair: &UdtPair,
    token: &Script,
    node: &NodeTokenCells,
    explorer: Option<&ExplorerToken>,
) -> anyhow::Result<Vec<String>> {
    let supply = node.supply()?;
    let holders: BTreeMap<&str, &TokenBalance> = node
        .holders()
        .map(|(lock, held)| (lock.as_str(), held))
        .collect();
    let Some(explorer) = explorer else {
        if !node.needs_row() {
            return Ok(Vec::new());
        }
        let mut missing = format!(
            "the explorer has no token row (its /tokens route answers 404): the node holds {} \
             live cell(s) of this type script, {} carrying an amount ({} above zero), under {} \
             holder(s), {supply} in all",
            node.cells,
            node.amount_cells(),
            node.funded_cells,
            holders.len()
        );
        if node.funded_cells == 0 {
            missing.push_str(
                "; zero is an amount: a cell that carries one is its token's, and the token \
                 needs a row",
            );
        }
        return Ok(vec![missing]);
    };
    let row = &explorer.row;
    let mut differences = Vec::new();
    if row.standard != pair.standard.as_str() {
        differences.push(format!(
            "standard: the pair's is {}, the token row states {}",
            pair.standard.as_str(),
            row.standard
        ));
    }
    if !(row.type_code_hash.eq_ignore_ascii_case(&token.code_hash)
        && row.type_hash_type == token.hash_type
        && row.type_args.eq_ignore_ascii_case(&token.args))
    {
        differences.push(format!(
            "type script: the node's is {} {} {}, the token row states {} {} {}",
            token.code_hash,
            token.hash_type,
            token.args,
            row.type_code_hash,
            row.type_hash_type,
            row.type_args
        ));
    }
    let row_supply = parse_balance(&row.total_supply, "token row totalSupply")?;
    if row_supply != supply {
        differences.push(format!(
            "supply: the node holds {supply}, the token row states {row_supply}"
        ));
    }
    if explorer.list_supply != supply {
        differences.push(format!(
            "supply: the node holds {supply}, the holders list states {}",
            explorer.list_supply
        ));
    }
    let holders_count = i64::try_from(holders.len())?;
    if row.holders_count != holders_count {
        differences.push(format!(
            "holders: the node holds {holders_count}, the token row states {}",
            row.holders_count
        ));
    }
    match explorer.list_total {
        Some(total) if total == holders_count => {}
        Some(total) => differences.push(format!(
            "holders: the node holds {holders_count}, the holders list states {total} in all"
        )),
        None => differences.push(format!(
            "holders: the node holds {holders_count}, the holders list states no total"
        )),
    }
    if i64::try_from(node.cells)? != explorer.cells_count {
        differences.push(format!(
            "live cells: the node holds {}, the token row states {}",
            node.cells, explorer.cells_count
        ));
    }

    // every holder row, both ways
    let mut by_holder = Vec::new();
    let mut listed: BTreeMap<&str, &TokenBalance> = BTreeMap::new();
    for (lock, balance) in &explorer.holders {
        if listed.insert(lock.as_str(), balance).is_some() {
            by_holder.push(format!("holder {lock}: the explorer lists it twice"));
        }
    }
    for (lock, held) in &holders {
        match listed.get(lock) {
            None => by_holder.push(format!(
                "holder {lock}: the node holds {held}, the explorer lists no holder row"
            )),
            Some(balance) if balance != held => by_holder.push(format!(
                "holder {lock}: the node holds {held}, the explorer lists {balance}"
            )),
            Some(_) => {}
        }
    }
    for (lock, balance) in &listed {
        if holders.contains_key(lock) {
            continue;
        }
        by_holder.push(
            match (node.short_by_lock.get(*lock), node.balances.get(*lock)) {
                (_, Some(_)) => format!(
                "holder {lock}: the explorer lists {balance}, the node's live cells under this \
                 lock hold amount zero"
            ),
                (Some(short), None) => format!(
                    "holder {lock}: the explorer lists {balance}, the node's {short} live cell(s) \
                 under this lock carry data under 16 bytes, which holds no amount"
                ),
                // the one difference a node that hides cells makes by itself
                (None, None) => format!(
                    "holder {lock}: the explorer lists {balance}, the node holds no live cell of the \
                     token under this lock (a node that indexes its transaction pool, \
                     `index_tx_pool`, leaves out the cells a pending transaction spends)"
                ),
            },
        );
    }
    let more = by_holder.len().saturating_sub(MAX_LISTED_HOLDERS);
    by_holder.truncate(MAX_LISTED_HOLDERS);
    differences.extend(by_holder);
    if more > 0 {
        differences.push(format!("{more} more holder(s) differ"));
    }
    Ok(differences)
}

// ── One token, read on both sides ─────────────────────────────────────────

/// One read of a token: the node's cells, then the explorer's rows.
struct Reading {
    node: NodeTokenCells,
    /// The explorer answered a token row.
    has_row: bool,
    /// The holder rows the explorer listed.
    holder_rows: usize,
    differences: Vec<String>,
}

fn read_token(
    node: &Node,
    pair: &UdtPair,
    token: &Script,
    type_hash: &str,
) -> anyhow::Result<Reading> {
    let cells = node.token_cells(token)?;
    let explorer = explorer_token(node.ctx, type_hash)?;
    let differences = token_differences(pair, token, &cells, explorer.as_ref())?;
    Ok(Reading {
        node: cells,
        has_row: explorer.is_some(),
        holder_rows: explorer.map_or(0, |explorer| explorer.holders.len()),
        differences,
    })
}

/// Whether a read of both sides read one state of the token.
enum Standing {
    /// It did; the words say where each side stood.
    Still(String),
    /// It did not, or it cannot be told; the words say why.
    Not(String),
}

/// Whether the token stood still across a read: `explorer` is the block the
/// explorer's view stood at before and after it, `node_tips` the node's
/// indexer tip before and after. It did when every one of those blocks is
/// the node's block at its height now (no reorg passed under the read), the
/// node's index reaches the highest, and the node lists no transaction of
/// the token above the lowest through the highest. The tips themselves may
/// move during the read: only the token must not.
fn standing(
    node: &Node,
    token: &Script,
    explorer: [&Option<AnchorRecord>; 2],
    node_tips: [&Block; 2],
) -> anyhow::Result<Standing> {
    let (Some(before), Some(after)) = (explorer[0], explorer[1]) else {
        return Ok(Standing::Not(
            "the explorer's store view names no block".to_string(),
        ));
    };
    let explorer = [Block::of_anchor(before)?, Block::of_anchor(after)?];
    let span = |blocks: [&Block; 2]| {
        if blocks[0] == blocks[1] {
            blocks[0].to_string()
        } else {
            format!("{} to {}", blocks[0], blocks[1])
        }
    };
    let stood = format!(
        "the explorer at {}, the node at {}",
        span([&explorer[0], &explorer[1]]),
        span(node_tips)
    );
    let blocks: BTreeSet<&Block> = explorer.iter().chain(node_tips).collect();
    if blocks.len() == 1 {
        return Ok(Standing::Still(format!("every read at {}", explorer[0])));
    }
    let lowest = blocks.iter().map(|block| block.number).min().unwrap_or(0);
    let highest = blocks.iter().map(|block| block.number).max().unwrap_or(0);
    let node_reach = node_tips[0].number.max(node_tips[1].number);
    if highest > node_reach {
        return Ok(Standing::Not(format!(
            "the node's indexer at {} is behind the explorer at {}: it cannot say yet whether \
             the token moved in between",
            node_tips[1],
            span([&explorer[0], &explorer[1]])
        )));
    }
    for block in &blocks {
        let now = node.block_hash(block.number)?;
        if now.as_deref() != Some(block.hash.as_str()) {
            return Ok(Standing::Not(format!(
                "{block} is not the node's block at that height now ({}): a reorg passed under \
                 the read ({stood})",
                now.as_deref().unwrap_or("it holds none")
            )));
        }
    }
    // two blocks of one height are not both the node's: the heights differ here
    if let Some(block) = node.token_moved_in(token, lowest, highest)? {
        return Ok(Standing::Not(format!(
            "the token moved in block {block}, between the two sides ({stood})"
        )));
    }
    Ok(Standing::Still(format!(
        "{stood}, no transaction of the token in blocks {}..={highest}",
        lowest + 1
    )))
}

/// How a token came out.
enum Settled {
    /// The rows are the node's cells.
    Equal { reading: Reading, reread: bool },
    /// They differ, both sides read with the token standing still.
    Differs { reading: Reading, stood: String },
    /// They differ, and no read was taken with the token standing still.
    Unsettled(String),
}

/// Read `token` on both sides until the rows agree or a difference stands.
///
/// The first read is not bracketed: rows that agree are agreement. Rows that
/// differ are read again, each read between the explorer's view block and
/// the node's indexer tip, taken once the explorer's indexer has reached the
/// node's tip (`lag` remembers, for the rest of the run, that it does not:
/// the wait is not paid twice). A difference stands when the token stood
/// still across such a read ([`standing`]).
fn settle_token(
    node: &Node,
    pair: &UdtPair,
    token: &Script,
    type_hash: &str,
    lag: &mut Option<String>,
) -> anyhow::Result<Settled> {
    let first = read_token(node, pair, token, type_hash)?;
    if first.differences.is_empty() {
        return Ok(Settled::Equal {
            reading: first,
            reread: false,
        });
    }
    let mut last = (first.differences, String::new());
    let mut readings = 1usize;
    for reread in 0..REREADS {
        if reread > 0 {
            std::thread::sleep(REREAD_INTERVAL);
        }
        if lag.is_none() {
            if let Err(behind) = indexer_reaches_node_tip(node.ctx, node.url)? {
                *lag = Some(behind);
            }
        }
        let explorer_before = api_view_anchor(node.ctx)?;
        let node_before = node.tip()?;
        let reading = read_token(node, pair, token, type_hash)?;
        let node_after = node.tip()?;
        let explorer_after = api_view_anchor(node.ctx)?;
        readings += 1;
        if reading.differences.is_empty() {
            return Ok(Settled::Equal {
                reading,
                reread: true,
            });
        }
        match standing(
            node,
            token,
            [&explorer_before, &explorer_after],
            [&node_before, &node_after],
        )? {
            Standing::Still(stood) => return Ok(Settled::Differs { reading, stood }),
            Standing::Not(why) => {
                last = (reading.differences, why);
                // an explorer that does not follow the node reads the same
                // again
                if lag.is_some() {
                    break;
                }
            }
        }
    }
    let more = last.0.len().saturating_sub(MAX_LISTED_UNSETTLED);
    last.0.truncate(MAX_LISTED_UNSETTLED);
    if more > 0 {
        last.0.push(format!("{more} more difference(s)"));
    }
    Ok(Settled::Unsettled(format!(
        "{type_hash} ({}): {} — never read with the token standing still in {readings} \
         reading(s); last: {}",
        pair.short(),
        last.0.join("; "),
        last.1
    )))
}

// ── The check ─────────────────────────────────────────────────────────────

impl Check for TokenRowsMatchNodeCells {
    fn name(&self) -> &'static str {
        "token_rows_match_node_cells"
    }
    fn description(&self) -> &'static str {
        "each sampled token's row and every holder row equal the node's own live cells of its \
         type script, summed per lock (tokens drawn from the node's cells under every UDT pair of \
         the registry, never from the store's rows)"
    }
    fn tier(&self) -> CheckTier {
        CheckTier::Sampling
    }
    fn requires_rpc(&self) -> bool {
        true
    }
    /// `--sample-count` bounds the tokens picked under each pair (the draw
    /// goes past it only to reach a token that needs a row).
    fn requires_sampling(&self) -> bool {
        true
    }
    /// At most `--sample-count` tokens of one pair until the pairs are
    /// walked; the real number then (`ProgressReporter::set_length`).
    fn estimated_total(&self, ctx: &CheckContext) -> Option<u64> {
        Some(ctx.sample_count as u64)
    }
    fn run(&self, ctx: &CheckContext, progress: &ProgressReporter) -> anyhow::Result<CheckResult> {
        let rpc_url = ctx
            .rpc_url
            .as_deref()
            .ok_or_else(|| anyhow!("token_rows_match_node_cells needs --rpc-url"))?;
        if ctx.sample_count == 0 {
            bail!(
                "token_rows_match_node_cells was run with --sample-count 0: an empty sample \
                 verifies nothing"
            );
        }

        // The node: its indexer answers, and its index is the whole chain's
        // by the operator's declaration (as S25 and S31 qualify it).
        let declaration_path = ctx
            .verify_source_path
            .clone()
            .unwrap_or_else(|| PathBuf::from("verify-source.toml"));
        let declaration = SourceDeclaration::load(&declaration_path)?;
        let client = CkbRpcClient::new(rpc_url);
        let mut budget = ctx.entity_budget.to_run_budget();
        progress.set_message("the node's index");
        let (node_tip, qualification) = run_on_dedicated_runtime(async {
            let tip = client.get_indexer_tip().await.with_context(|| {
                format!(
                    "the node at {rpc_url} does not answer get_indexer_tip: this check reads the \
                     node's own live cells, so the node must run its Indexer module (\"Indexer\" \
                     in the `modules` of `[rpc]` in its ckb.toml)"
                )
            })?;
            let anchor = SourceAnchor {
                block_number: tip.block_number,
                block_hash: tip.block_hash,
            };
            let qualification = qualify_source(
                &client,
                &mut budget,
                declaration.as_ref(),
                &declaration_path,
                &anchor,
            )
            .await?;
            Ok::<_, anyhow::Error>((anchor, qualification))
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

        // The walk: the tokens the node holds under every pair.
        let node = Node { ctx, url: rpc_url };
        let pairs = udt_pairs(ctx.registry_network()?)?;
        ensure!(!pairs.is_empty(), "the registry names no UDT pair");
        progress.set_message("the tokens under each pair");
        let mut walks: Vec<(&UdtPair, Vec<Script>)> = Vec::new();
        let mut none: Vec<String> = Vec::new();
        for pair in &pairs {
            let tokens = node
                .pair_tokens(pair)
                .with_context(|| format!("the tokens under {}", pair.short()))?;
            if tokens.is_empty() {
                none.push(pair.short());
            } else {
                walks.push((pair, tokens));
            }
        }
        if walks.is_empty() {
            return Ok(CheckResult::not_applicable(format!(
                "the node (indexer at block {}) holds no live cell under any of the {} UDT \
                 pair(s) of the registry",
                node_tip.block_number,
                pairs.len()
            )));
        }
        let tokens_listed: usize = walks.iter().map(|(_, tokens)| tokens.len()).sum();
        let explorer_tip = api_view_anchor(ctx)?;
        let mut planned: usize = walks
            .iter()
            .map(|(_, tokens)| tokens.len().min(ctx.sample_count))
            .sum();
        progress.set_length(planned as u64);
        progress.set_message("token rows against the node's cells");

        // The pick, pair by pair: at most --sample-count of its tokens, and
        // past them, in the seed's order, until a token that needs a row has
        // been held to the explorer: a pair whose rows are all gone is seen
        // whatever the seed drew first.
        let mut findings = Vec::new();
        let mut unsettled = Vec::new();
        let mut lag: Option<String> = None;
        let mut checked = 0u64;
        let (mut cells, mut short_cells, mut holder_rows) = (0u64, 0u64, 0usize);
        let (mut reread, mut rowless) = (0usize, 0usize);
        let mut held: Vec<String> = Vec::new();
        for (pair, tokens) in &walks {
            let seed = pair_seed(ctx.seed, pair);
            let sample = pick_tokens(tokens, ctx.sample_count, seed);
            let draw = sample.into_iter().map(|token| (token, false)).chain(
                past_the_sample(tokens, ctx.sample_count, seed)
                    .into_iter()
                    .map(|token| (token, true)),
            );
            // the tokens read, those of them past the sample, and those held
            // to the explorer that need a row
            let (mut read, mut past, mut rowed) = (0usize, 0usize, 0usize);
            for (token, beyond) in draw {
                if beyond {
                    if rowed > 0 {
                        break;
                    }
                    past += 1;
                    planned += 1;
                    progress.set_length(planned as u64);
                }
                read += 1;
                let type_hash = script_hash_hex(token);
                let settled = settle_token(&node, pair, token, &type_hash, &mut lag)
                    .with_context(|| format!("token {type_hash} ({})", pair.short()))?;
                progress.inc(1);
                let reading = match settled {
                    Settled::Unsettled(words) => {
                        unsettled.push(words);
                        continue;
                    }
                    Settled::Equal {
                        reading,
                        reread: again,
                    } => {
                        reread += usize::from(again);
                        rowless += usize::from(!reading.has_row);
                        reading
                    }
                    Settled::Differs { reading, stood } => {
                        let mut details = reading.differences.clone();
                        details.push(format!("read with the token standing still: {stood}"));
                        findings.push(Finding {
                            entity: format!(
                                "token {type_hash} ({} pair {}:{}, args {})",
                                pair.standard.as_str(),
                                pair.code_hash_hex(),
                                pair.hash_type_label(),
                                token.args
                            ),
                            details,
                        });
                        reading
                    }
                };
                checked += 1;
                rowed += usize::from(reading.node.needs_row());
                cells += reading.node.cells;
                short_cells += reading.node.short_cells;
                holder_rows += reading.holder_rows;
            }
            let note = match (past, rowed) {
                (0, 0) => " (no token that needs a row was held to the explorer)".to_string(),
                (past, 0) => format!(
                    " ({past} past the sample count; no token that needs a row was held to the \
                     explorer)"
                ),
                (0, _) => String::new(),
                (past, _) => {
                    format!(" ({past} past the sample count, to a token that needs a row)")
                }
            };
            held.push(format!("{} {read}/{}{note}", pair.short(), tokens.len()));
        }

        let mut summary =
            format!(
            "{} UDT pair(s) of the registry (every network's): {} hold live cells at the node, {} \
             hold none ({}); {} token(s) of {} held to the node's {} live cell(s) ({} with data \
             under 16 bytes) and {} holder row(s) of the explorer; per pair, tokens read of \
             tokens held: {}; node at block {}, explorer at block {}",
            pairs.len(),
            held.len(),
            none.len(),
            none.join(", "),
            checked,
            tokens_listed,
            cells,
            short_cells,
            holder_rows,
            held.join(", "),
            node_tip.block_number,
            explorer_tip
                .map_or_else(|| "none".to_string(), |anchor| anchor.block_number.to_string()),
        );
        if reread > 0 {
            summary.push_str(&format!(
                "; {reread} token(s) agreed on a re-read (the first read caught the two sides \
                 at two states)"
            ));
        }
        if rowless > 0 {
            summary.push_str(&format!(
                "; {rowless} token(s) whose every live cell holds data under 16 bytes have no \
                 token row (a cell that carries no amount asks for none)"
            ));
        }
        let unsettled = (!unsettled.is_empty()).then(|| {
            format!(
                "{} token(s) differ and were never read with the token standing still{} — rerun: \
                 {}",
                unsettled.len(),
                lag.as_ref()
                    .map(|behind| format!(" ({behind})"))
                    .unwrap_or_default(),
                unsettled.join(" | ")
            )
        });
        if !findings.is_empty() {
            return Ok(CheckResult {
                detail: Some(match unsettled {
                    Some(unsettled) => format!("{unsettled}; {summary}"),
                    None => summary,
                }),
                ..CheckResult::fail(checked, findings)
            });
        }
        if let Some(unsettled) = unsettled {
            return Ok(CheckResult::inconclusive(format!("{unsettled}; {summary}")));
        }
        Ok(CheckResult::pass_with_detail(checked, summary))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

    // ── The chain of the tests ───────────────────────────────────────────

    /// A UDT pair of mainnet's registry and the standard its token rows
    /// state.
    #[derive(Clone, Copy)]
    struct Pair {
        code_hash: &'static str,
        hash_type: &'static str,
        standard: &'static str,
    }

    const SUDT: Pair = Pair {
        code_hash: crate::parser::udt::SUDT_CODE_HASH,
        hash_type: "type",
        standard: "sudt",
    };
    const XUDT: Pair = Pair {
        code_hash: crate::parser::udt::XUDT_CODE_HASH_DATA1,
        hash_type: "data1",
        standard: "xudt",
    };
    /// Stable++ Asset, mainnet (RUSD's deployment): one of the three
    /// xUDT-compatible deployments whose tokens the re-synced store had no
    /// row for.
    const COMPATIBLE: Pair = Pair {
        code_hash: "0x26a33e0815888a4a0614a0b7d09fa951e0993ff21e55905510104a0b1312032b",
        hash_type: "type",
        standard: "xudt_compatible",
    };

    /// The sUDT binary of the testnet deployment by `data`
    /// (`0x48dbf59b…`, `binary_pairs = "validated"`): a deployment the
    /// metadata lists on testnet only, whose binary pair is both networks'
    /// (rule 1), so a token's code on a mainnet store too (re-sync round E,
    /// round 6, M4).
    const OTHER_NETWORK_SUDT: Pair = Pair {
        code_hash: "0x48dbf59b4c7ee1547238021b4869bceedf4eea6b43772e5d66ef8865b6ae7212",
        hash_type: "data",
        standard: "sudt",
    };

    /// USDI Asset's binary by `data1`, of a deployment the metadata lists on
    /// testnet only, whose version is `unread` (re-sync round E, round 5,
    /// K1): no pair of it is registered, on either network, so a cell under
    /// it is no token's.
    const ELSEWHERE: Pair = Pair {
        code_hash: "0x28a734e118e2f972004f44063a2e795088ca2ed1340dc48ad85ac9d84dcc94d8",
        hash_type: "data1",
        standard: "xudt_compatible",
    };

    impl Pair {
        /// The pair as the check's detail line names it.
        fn short(&self) -> String {
            format!(
                "{} {}…:{}",
                self.standard,
                &self.code_hash[..10],
                self.hash_type
            )
        }
    }

    fn token(pair: Pair, args: &[u8]) -> Script {
        Script {
            code_hash: pair.code_hash.to_string(),
            hash_type: pair.hash_type.to_string(),
            args: format!("0x{}", hex::encode(args)),
        }
    }

    /// The secp256k1 lock of `owner`.
    fn lock(owner: u8) -> Script {
        Script {
            code_hash: "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8"
                .to_string(),
            hash_type: "type".to_string(),
            args: format!("0x{}", hex::encode([owner; 20])),
        }
    }

    fn hash_hex(script: &Script) -> String {
        format!(
            "0x{}",
            hex::encode(ScriptParser::compute_script_hash(script))
        )
    }

    /// The data of a cell holding `amount`.
    fn amount(amount: u128) -> String {
        format!("0x{}", hex::encode(amount.to_le_bytes()))
    }

    /// Data too short for an amount (an owner-mode cell).
    const SHORT_DATA: &str = "0x0102";

    /// A live cell as the tests' node holds it.
    #[derive(Clone)]
    struct FakeCell {
        type_: Script,
        lock: Script,
        data: String,
        block: u64,
        tx_index: u32,
        index: u32,
        /// The node's `get_cells` answers (counted from 1) that hold the
        /// cell: from the first of the pair through the second. A cell
        /// created, or spent, while the check walks is one the node holds in
        /// some answers and not in others.
        seen: (usize, usize),
    }

    fn raw_script(script: &Script) -> Vec<u8> {
        let mut raw = hex::decode(script.code_hash.trim_start_matches("0x")).unwrap();
        raw.push(ckbadger_common::hash_type_from_label(&script.hash_type).unwrap());
        raw.extend(hex::decode(script.args.trim_start_matches("0x")).unwrap());
        raw
    }

    impl FakeCell {
        /// The cell's key in the node's type index: the index's prefix byte,
        /// the type script, the block, the transaction's index, the output's.
        fn key(&self) -> Vec<u8> {
            let mut key = vec![0x60];
            key.extend(raw_script(&self.type_));
            key.extend(self.block.to_be_bytes());
            key.extend(self.tx_index.to_be_bytes());
            key.extend(self.index.to_be_bytes());
            key
        }

        fn tx_hash(&self) -> String {
            format!("0x{:056x}{:08x}", self.block, self.tx_index)
        }

        /// The amount the cell holds: the first 16 bytes of its data.
        fn amount(&self) -> Option<u128> {
            let data = hex::decode(self.data.trim_start_matches("0x")).unwrap();
            let bytes: [u8; 16] = data.get(..16)?.try_into().unwrap();
            Some(u128::from_le_bytes(bytes))
        }
    }

    /// Live cells of `token`, one per holding (the lock's owner, the cell's
    /// data), in successive blocks from `first_block`.
    fn cells(token: &Script, first_block: u64, holdings: &[(u8, String)]) -> Vec<FakeCell> {
        holdings
            .iter()
            .enumerate()
            .map(|(at, (owner, data))| FakeCell {
                type_: token.clone(),
                lock: lock(*owner),
                data: data.clone(),
                block: first_block + at as u64,
                tx_index: 1,
                index: at as u32,
                seen: (0, usize::MAX),
            })
            .collect()
    }

    fn s1() -> Script {
        token(SUDT, &[0x51; 32])
    }
    fn s2() -> Script {
        token(SUDT, &[0x52; 32])
    }
    /// An xUDT token with flags in its args (36 bytes).
    fn x1() -> Script {
        let mut args = vec![0x71; 32];
        args.extend([0, 0, 0, 0]);
        token(XUDT, &args)
    }
    /// An xUDT token whose only live cell holds amount zero.
    fn x0() -> Script {
        token(XUDT, &[0x70; 32])
    }
    fn c1() -> Script {
        token(COMPATIBLE, &[0xc1; 32])
    }
    /// An xUDT token whose only live cell is an owner-mode cell (data too
    /// short for an amount): not in the tests' chain, added where a test
    /// needs a token that needs no row.
    fn xs() -> Script {
        token(XUDT, &[0x7f; 32])
    }

    /// The chain of the tests, 14 live cells of 5 tokens under 3 pairs:
    ///
    /// - sUDT `s1`: lock 1 holds 100 and 50 in two cells, lock 2 holds 7;
    ///   `s2`: lock 1 holds 9;
    /// - xUDT `x1`: lock 3 holds 1,000 in four cells of 250, lock 4 a cell of
    ///   amount zero (a live cell and no holder), lock 5 an owner-mode cell
    ///   whose data is too short for an amount (a live cell and no holder);
    ///   `x0`: one cell of amount zero (an amount: the token has its row,
    ///   of supply zero and no holder);
    /// - the compatible deployment's `c1`: locks 6, 7 and 8 hold 30, 20, 10.
    fn chain() -> Vec<FakeCell> {
        let mut chain = cells(
            &s1(),
            10,
            &[(1, amount(100)), (2, amount(7)), (1, amount(50))],
        );
        chain.extend(cells(&s2(), 20, &[(1, amount(9))]));
        chain.extend(cells(
            &x1(),
            30,
            &[
                (3, amount(250)),
                (3, amount(250)),
                (4, amount(0)),
                (3, amount(250)),
                (5, SHORT_DATA.to_string()),
                (3, amount(250)),
            ],
        ));
        chain.extend(cells(&x0(), 40, &[(9, amount(0))]));
        chain.extend(cells(
            &c1(),
            50,
            &[(6, amount(30)), (7, amount(20)), (8, amount(10))],
        ));
        chain
    }

    // ── What the explorer answers ────────────────────────────────────────

    /// A token as the tests' explorer answers it: its row and its holder
    /// rows, each figure its own so a test can make one wrong.
    #[derive(Clone)]
    struct ExplorerToken {
        script: Script,
        standard: String,
        total_supply: String,
        holders_count: i64,
        cells_count: Option<i64>,
        /// (lock script hash, balance), ranked.
        holders: Vec<(String, String)>,
        /// The holders list's own `total` and `totalSupply`, where a test
        /// makes them differ from the row's.
        list_total: Option<i64>,
        list_supply: Option<String>,
        /// The holders list hands out one cursor for ever.
        cursor_sticks: bool,
    }

    #[derive(Clone, Default)]
    struct Explorer {
        tokens: BTreeMap<String, ExplorerToken>,
    }

    impl Explorer {
        /// What a correct explorer answers for the live cells `node`: a row
        /// for each token one of whose cells carries an amount, zero
        /// included (a token whose every cell is too short for one has
        /// none); its supply and its holders the cells' amounts summed per
        /// lock (a lock that holds zero is no holder); its live cells every
        /// cell of the type script, whatever its data.
        fn of(node: &[FakeCell]) -> Self {
            let mut by_token: BTreeMap<String, Vec<&FakeCell>> = BTreeMap::new();
            for cell in node {
                by_token
                    .entry(hash_hex(&cell.type_))
                    .or_default()
                    .push(cell);
            }
            let mut tokens = BTreeMap::new();
            for (hash, cells) in by_token {
                let mut by_lock: BTreeMap<String, TokenBalance> = BTreeMap::new();
                let mut supply = TokenBalance::zero();
                for cell in &cells {
                    let Some(amount) = cell.amount() else {
                        continue;
                    };
                    let amount = TokenBalance::from(amount);
                    supply = supply.checked_add(&amount).unwrap();
                    let held = by_lock.entry(hash_hex(&cell.lock)).or_default();
                    *held = held.checked_add(&amount).unwrap();
                }
                if cells.iter().all(|cell| cell.amount().is_none()) {
                    continue;
                }
                let mut holders: Vec<(String, TokenBalance)> = by_lock
                    .into_iter()
                    .filter(|(_, held)| !held.is_zero())
                    .collect();
                holders.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
                let script = cells[0].type_.clone();
                let standard = [SUDT, XUDT, COMPATIBLE, ELSEWHERE, OTHER_NETWORK_SUDT]
                    .into_iter()
                    .find(|pair| {
                        pair.code_hash == script.code_hash && pair.hash_type == script.hash_type
                    })
                    .expect("a token of the tests' pairs")
                    .standard
                    .to_string();
                tokens.insert(
                    hash,
                    ExplorerToken {
                        script,
                        standard,
                        total_supply: supply.to_string(),
                        holders_count: holders.len() as i64,
                        cells_count: Some(cells.len() as i64),
                        holders: holders
                            .into_iter()
                            .map(|(lock, held)| (lock, held.to_string()))
                            .collect(),
                        list_total: None,
                        list_supply: None,
                        cursor_sticks: false,
                    },
                );
            }
            Self { tokens }
        }

        fn token(&mut self, script: &Script) -> &mut ExplorerToken {
            self.tokens
                .get_mut(&hash_hex(script))
                .expect("the explorer holds the token")
        }
    }

    // ── The node and the explorer of the tests ───────────────────────────

    /// The node's block at `number`.
    fn block_hash(number: u64) -> String {
        format!("0x{:064x}", 0xb10c_0000u64 + number)
    }

    const NODE_VERSION: &str = "0.999.0 (the tests' node)";

    #[derive(Default)]
    struct Counters {
        /// `get_cells` answers that carried a token's cells with their data.
        cell_pages: AtomicUsize,
        /// Every `get_cells` answer.
        cells_requests: AtomicUsize,
        holder_pages: AtomicUsize,
        stats_reads: AtomicUsize,
        tip_reads: AtomicUsize,
        /// The tokens whose row the check asked the explorer for.
        rows_asked: Mutex<BTreeSet<String>>,
    }

    /// The node (JSON-RPC at the server's root) and the explorer's API
    /// (`/api/v1`) of the tests.
    struct TokenCellsResponder {
        /// The node's live cells.
        node: Vec<FakeCell>,
        /// The block the node's indexer stands at.
        node_tip: u64,
        /// The node's tip moves on by one block at every read of it.
        node_tip_moves: bool,
        /// (token, block): the transactions `get_transactions` lists.
        moved: Vec<(Script, u64)>,
        /// The node runs its Indexer module.
        indexer: bool,
        /// The node's cursors are its type index keys (the RocksDB
        /// indexer's).
        cursors_are_keys: bool,
        /// A token the node lists under its pair and lists no cell of when
        /// asked for it alone.
        exact_hides: Option<Script>,
        /// A token whose first cell the node answers when asked for its last
        /// (the token alone, backwards).
        exact_lags: Option<Script>,
        /// The most cells the node answers at once, however many are asked
        /// (a node, or a gateway before it, with a limit of its own).
        page_cap: Option<usize>,
        /// What the explorer answers: a correct explorer's rows for the
        /// node's cells unless a test makes one wrong.
        explorer: Explorer,
        /// The block the explorer's store view stands at, and its hash where
        /// it is not the node's block at that height.
        explorer_tip: u64,
        explorer_tip_hash: Option<String>,
        /// What the explorer answers once its indexer has caught up with the
        /// node, its view then at the node's tip (`None`: `explorer` at
        /// `explorer_tip` throughout).
        explorer_late: Option<Explorer>,
        /// The read of `statistics/network` at which the explorer's synced
        /// block reaches the node's tip (1: the first; `usize::MAX`: never).
        catch_up: usize,
        counters: Arc<Counters>,
    }

    impl TokenCellsResponder {
        /// A node holding `node` at block 100 and a correct explorer at the
        /// same block.
        fn new(node: Vec<FakeCell>) -> Self {
            Self {
                explorer: Explorer::of(&node),
                node,
                node_tip: 100,
                node_tip_moves: false,
                moved: Vec::new(),
                indexer: true,
                cursors_are_keys: true,
                exact_hides: None,
                exact_lags: None,
                page_cap: None,
                explorer_tip: 100,
                explorer_tip_hash: None,
                explorer_late: None,
                catch_up: 1,
                counters: Arc::new(Counters::default()),
            }
        }

        fn node_tip_now(&self) -> u64 {
            if self.node_tip_moves {
                self.node_tip + self.counters.tip_reads.load(Ordering::SeqCst) as u64
            } else {
                self.node_tip
            }
        }

        fn caught_up(&self) -> bool {
            self.counters.stats_reads.load(Ordering::SeqCst) >= self.catch_up
        }

        /// The explorer's rows and the block its view stands at.
        fn explorer_view(&self) -> (&Explorer, u64, String) {
            match &self.explorer_late {
                Some(late) if self.caught_up() => {
                    let tip = self.node_tip_now();
                    (late, tip, block_hash(tip))
                }
                _ => (
                    &self.explorer,
                    self.explorer_tip,
                    self.explorer_tip_hash
                        .clone()
                        .unwrap_or_else(|| block_hash(self.explorer_tip)),
                ),
            }
        }

        fn api(&self, route: &str, request: &Request) -> ResponseTemplate {
            let query: BTreeMap<String, String> = request
                .url
                .query_pairs()
                .map(|(key, value)| (key.into_owned(), value.into_owned()))
                .collect();
            if route == "statistics/network" {
                let read = self.counters.stats_reads.fetch_add(1, Ordering::SeqCst) + 1;
                let synced = if read >= self.catch_up {
                    self.node_tip_now()
                } else {
                    self.explorer_tip
                };
                return ResponseTemplate::new(200).set_body_json(json!({
                    "latestBlock": synced,
                    "syncStatus": {
                        "isSyncing": true, "syncedBlock": synced, "tipBlock": self.node_tip_now(),
                    },
                    "deepForkStatus": { "detected": false },
                }));
            }
            let (explorer, tip, tip_hash) = self.explorer_view();
            let anchor = json!({ "blockNumber": tip, "blockHash": tip_hash });
            if route == "assets/summary" {
                return ResponseTemplate::new(200).set_body_json(json!({ "anchor": anchor }));
            }
            let rest = route
                .strip_prefix("tokens/")
                .unwrap_or_else(|| panic!("unexpected API route {route}"));
            let (hash, holders) = match rest.strip_suffix("/holders") {
                Some(hash) => (hash, true),
                None => (rest, false),
            };
            if !holders {
                self.counters
                    .rows_asked
                    .lock()
                    .unwrap()
                    .insert(hash.to_string());
            }
            let Some(token) = explorer.tokens.get(hash) else {
                return ResponseTemplate::new(404).set_body_json(json!({
                    "error": "not_found", "message": "Token not found",
                }));
            };
            if !holders {
                return ResponseTemplate::new(200).set_body_json(json!({
                    "typeScriptHash": hash,
                    "typeCodeHash": token.script.code_hash,
                    "typeHashType": token.script.hash_type,
                    "typeArgs": token.script.args,
                    "standard": token.standard,
                    "name": null,
                    "symbol": null,
                    "decimals": null,
                    "totalSupply": token.total_supply,
                    "maximumSupply": null,
                    "maximumSupplyStatus": "unknown",
                    "holdersCount": token.holders_count,
                    "transfersCount": 0,
                    "transfers24h": 0,
                    "cellsCount": token.cells_count,
                }));
            }
            self.counters.holder_pages.fetch_add(1, Ordering::SeqCst);
            let limit: usize = query["limit"].parse().unwrap();
            // the route's cursor: `<balance>:<lock hash, no 0x>`
            let start = match query.get("cursor") {
                None => 0,
                Some(cursor) => {
                    let (_, lock) = cursor.split_once(':').expect("a holders cursor");
                    token
                        .holders
                        .iter()
                        .position(|(listed, _)| listed.trim_start_matches("0x") == lock)
                        .expect("the cursor names a listed holder")
                        + 1
                }
            };
            let page: Vec<&(String, String)> =
                token.holders.iter().skip(start).take(limit).collect();
            let has_more = token.cursor_sticks || start + page.len() < token.holders.len();
            let next_cursor = has_more.then(|| match page.last() {
                Some((lock, balance)) => format!("{balance}:{}", lock.trim_start_matches("0x")),
                // past the last row, a cursor that sticks is the one asked
                None => query["cursor"].clone(),
            });
            ResponseTemplate::new(200).set_body_json(json!({
                "data": page
                    .iter()
                    .map(|(lock, balance)| json!({
                        "lockScriptHash": lock, "address": null, "balance": balance,
                        "lockCodeHash": null, "lockHashType": null, "lockKind": null,
                        "lockKindBy": null,
                    }))
                    .collect::<Vec<_>>(),
                "total": token.list_total.unwrap_or(token.holders_count),
                "limit": limit,
                "hasMore": has_more,
                "nextCursor": next_cursor,
                "firstRank": start + 1,
                "totalSupply": token.list_supply.as_ref().unwrap_or(&token.total_supply),
                "anchor": anchor,
            }))
        }

        /// `get_cells` as the node's RocksDB indexer answers it: the cells
        /// whose key starts with the query's script, in key order from the
        /// cursor (the entry at the cursor skipped), an exact query keeping
        /// only the keys of the script's own length.
        fn get_cells(&self, params: &Value) -> Value {
            let key = &params[0];
            assert_eq!(key["script_type"], "type", "{key}");
            let script: Script = serde_json::from_value(key["script"].clone()).unwrap();
            let exact = match key["script_search_mode"].as_str() {
                Some("exact") => true,
                Some("prefix") => false,
                other => panic!("script_search_mode {other:?}"),
            };
            let with_data = key["with_data"].as_bool().unwrap_or(true);
            let descending = match params[1].as_str() {
                Some("asc") => false,
                Some("desc") => true,
                other => panic!("order {other:?}"),
            } && !(exact && self.exact_lags.as_ref() == Some(&script));
            let limit =
                usize::from_str_radix(params[2].as_str().unwrap().trim_start_matches("0x"), 16)
                    .unwrap();
            let limit = self.page_cap.map_or(limit, |cap| limit.min(cap));
            let after = params
                .get(3)
                .and_then(Value::as_str)
                .map(|cursor| hex::decode(cursor.trim_start_matches("0x")).unwrap());
            if exact && with_data {
                self.counters.cell_pages.fetch_add(1, Ordering::SeqCst);
            }
            let request = self.counters.cells_requests.fetch_add(1, Ordering::SeqCst) + 1;
            let mut prefix = vec![0x60];
            prefix.extend(raw_script(&script));

            let mut keyed: Vec<(Vec<u8>, &FakeCell)> = self
                .node
                .iter()
                .filter(|cell| (cell.seen.0..=cell.seen.1).contains(&request))
                .filter(|cell| !(exact && self.exact_hides.as_ref() == Some(&cell.type_)))
                .map(|cell| (cell.key(), cell))
                .collect();
            let (listed, last_cursor): (Vec<&FakeCell>, String) = if self.cursors_are_keys {
                keyed.sort_by(|a, b| a.0.cmp(&b.0));
                if descending {
                    keyed.reverse();
                }
                let from = after.clone().unwrap_or_else(|| {
                    if descending {
                        [prefix.clone(), vec![0xff; 16]].concat()
                    } else {
                        prefix.clone()
                    }
                });
                let listed: Vec<(Vec<u8>, &FakeCell)> = keyed
                    .into_iter()
                    .filter(|(key, _)| {
                        if descending {
                            *key <= from
                        } else {
                            *key >= from
                        }
                    })
                    .skip(usize::from(after.is_some()))
                    .take_while(|(key, _)| key.starts_with(&prefix))
                    .filter(|(key, _)| !exact || key.len() == prefix.len() + 16)
                    .take(limit)
                    .collect();
                let cursor = listed
                    .last()
                    .map(|(key, _)| format!("0x{}", hex::encode(key)))
                    .unwrap_or_else(|| "0x".to_string());
                (listed.into_iter().map(|(_, cell)| cell).collect(), cursor)
            } else {
                // another indexer: the cells in the order they were created,
                // its cursor a count
                keyed.retain(|(key, _)| {
                    key.starts_with(&prefix) && (!exact || key.len() == prefix.len() + 16)
                });
                keyed.sort_by_key(|(_, cell)| (cell.block, cell.tx_index, cell.index));
                if descending {
                    keyed.reverse();
                }
                let skip = after.map_or(0, |cursor| {
                    u64::from_be_bytes(cursor.as_slice().try_into().unwrap()) as usize
                });
                let listed: Vec<&FakeCell> = keyed
                    .into_iter()
                    .skip(skip)
                    .take(limit)
                    .map(|(_, cell)| cell)
                    .collect();
                let cursor = format!("0x{:016x}", skip + listed.len());
                (listed, cursor)
            };
            let objects: Vec<Value> = listed
                .into_iter()
                .map(|cell| {
                    json!({
                        "block_number": format!("0x{:x}", cell.block),
                        "out_point": {
                            "index": format!("0x{:x}", cell.index), "tx_hash": cell.tx_hash(),
                        },
                        "output": {
                            "capacity": "0x34e62ce00", "lock": cell.lock, "type": cell.type_,
                        },
                        "output_data": if with_data { json!(cell.data) } else { Value::Null },
                        "tx_index": format!("0x{:x}", cell.tx_index),
                    })
                })
                .collect();
            json!({ "objects": objects, "last_cursor": last_cursor })
        }

        fn get_transactions(&self, params: &Value) -> Value {
            let key = &params[0];
            assert_eq!(key["script_type"], "type", "{key}");
            assert_eq!(key["script_search_mode"], "exact", "{key}");
            let script: Script = serde_json::from_value(key["script"].clone()).unwrap();
            let bound = |at: usize| {
                u64::from_str_radix(
                    key["filter"]["block_range"][at]
                        .as_str()
                        .expect("a block range")
                        .trim_start_matches("0x"),
                    16,
                )
                .unwrap()
            };
            let (start, end) = (bound(0), bound(1));
            let limit =
                usize::from_str_radix(params[2].as_str().unwrap().trim_start_matches("0x"), 16)
                    .unwrap();
            let objects: Vec<Value> = self
                .moved
                .iter()
                .filter(|(token, block)| *token == script && (start..end).contains(block))
                .take(limit)
                .map(|(_, block)| {
                    json!({
                        "block_number": format!("0x{block:x}"),
                        "io_index": "0x0",
                        "io_type": "output",
                        "tx_hash": format!("0x{block:064x}"),
                        "tx_index": "0x1",
                    })
                })
                .collect();
            json!({ "objects": objects, "last_cursor": "0x" })
        }

        fn node_rpc(&self, request: &Request) -> ResponseTemplate {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            let method = body["method"].as_str().unwrap_or_default();
            let params = &body["params"];
            let answer = |result: Value| {
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "jsonrpc": "2.0", "id": body["id"], "result": result }))
            };
            if !self.indexer
                && matches!(method, "get_cells" | "get_transactions" | "get_indexer_tip")
            {
                // a node whose `[rpc] modules` holds no "Indexer"
                return ResponseTemplate::new(200).set_body_json(json!({
                    "jsonrpc": "2.0",
                    "id": body["id"],
                    "error": { "code": -32601, "message": "Method not found" },
                }));
            }
            match method {
                "local_node_info" => answer(json!({ "version": NODE_VERSION })),
                "get_indexer_tip" => {
                    let tip = self.node_tip_now();
                    self.counters.tip_reads.fetch_add(1, Ordering::SeqCst);
                    answer(json!({
                        "block_number": format!("0x{tip:x}"), "block_hash": block_hash(tip),
                    }))
                }
                "get_tip_block_number" => answer(json!(format!("0x{:x}", self.node_tip_now()))),
                "get_block_hash" => {
                    let number = u64::from_str_radix(
                        params[0].as_str().unwrap().trim_start_matches("0x"),
                        16,
                    )
                    .unwrap();
                    answer(if number <= self.node_tip_now() {
                        json!(block_hash(number))
                    } else {
                        Value::Null
                    })
                }
                "get_cells" => answer(self.get_cells(params)),
                "get_transactions" => answer(self.get_transactions(params)),
                other => panic!("unexpected RPC method {other}"),
            }
        }
    }

    impl Respond for TokenCellsResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            match request.url.path().strip_prefix("/api/v1/") {
                Some(route) => self.api(route, request),
                None => self.node_rpc(request),
            }
        }
    }

    /// The operator's declaration of the tests' node, as S25 and S31 read
    /// it: a whole index, from genesis, of this node.
    fn declare_source(dir: &std::path::Path) -> std::path::PathBuf {
        let path = dir.join("verify-source.toml");
        std::fs::write(
            &path,
            format!(
                "genesisHash = \"{}\"\nnodeVersion = \"{NODE_VERSION}\"\n\
                 indexerVersion = \"{NODE_VERSION}\"\nbuildStartBlock = 0\n\
                 continuousFromGenesis = true\nprovenance = \"the tests' node\"\n",
                block_hash(0)
            ),
        )
        .unwrap();
        path
    }

    struct Run {
        sample_count: usize,
        seed: u64,
        /// The operator declared the node's index whole.
        declared: bool,
    }

    impl Default for Run {
        fn default() -> Self {
            Self {
                sample_count: 10,
                seed: 42,
                declared: true,
            }
        }
    }

    /// The check as `verify` runs it against `responder`.
    fn execute(responder: TokenCellsResponder, run: Run) -> CompletedCheck {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        runtime.block_on(async {
            Mock::given(wiremock::matchers::any())
                .respond_with(responder)
                .mount(&server)
                .await;
        });
        let dir = tempfile::tempdir().unwrap();
        let declaration = if run.declared {
            declare_source(dir.path())
        } else {
            dir.path().join("verify-source.toml")
        };
        let ctx = CheckContext {
            network: ckbadger_common::hardfork::NETWORK_MAINNET,
            api_url: format!("{}/api/v1", server.uri()),
            rpc_url: Some(server.uri()),
            explorer_url: None,
            http: reqwest::blocking::Client::new(),
            sample_count: run.sample_count,
            seed: run.seed,
            tolerance: 0.0,
            cache_dir: None,
            entities: Vec::new(),
            verify_source_path: Some(declaration),
            evidence_dir: None,
            entity_budget: Default::default(),
            source_profile: std::sync::Mutex::new(None),
        };
        execute_check(&TokenRowsMatchNodeCells, &ctx, &ProgressReporter::new(None))
    }

    /// The check's result against `responder`, by the default run.
    fn check(responder: TokenCellsResponder) -> CheckResult {
        result_of(execute(responder, Run::default()))
    }

    fn result_of(completed: CompletedCheck) -> CheckResult {
        completed
            .result
            .unwrap_or_else(|| panic!("the check did not run: {:?}", completed.status_reason))
    }

    /// The one finding of a failed result, with every detail in one string.
    fn one_finding(result: &CheckResult) -> (String, String) {
        assert_eq!(
            result.status,
            CheckStatus::Fail,
            "detail: {:?}, findings: {:?}",
            result.detail,
            result.findings
        );
        assert_eq!(result.findings.len(), 1, "{:?}", result.findings);
        let finding = &result.findings[0];
        (finding.entity.clone(), finding.details.join(" | "))
    }

    /// The pairs a result line names as holding no live cell at the node.
    fn pairs_without_cells(detail: &str) -> Vec<String> {
        detail
            .split_once("hold none (")
            .and_then(|(_, rest)| rest.split_once(')'))
            .unwrap_or_else(|| panic!("no pair without a live cell named in: {detail}"))
            .0
            .split(", ")
            .map(str::to_string)
            .collect()
    }

    /// A finding names its token by its type script hash and its pair, and
    /// the blocks both sides stood at.
    fn assert_names(entity: &str, details: &str, token: &Script, pair: Pair) {
        assert!(
            entity.contains(&hash_hex(token))
                && entity.contains(pair.code_hash)
                && entity.contains(pair.standard),
            "{entity}"
        );
        assert!(details.contains("block 100"), "{details}");
    }

    // ── Rows that match ──────────────────────────────────────────────────

    /// Every pair that holds a live cell is read, every token of each (the
    /// sample count holds them all), every live cell of each token (more than
    /// one answer of the node for `x1`), every holder row (more than one page
    /// for `c1`), and all agree: two cells of one lock are one holder, a
    /// zero-amount cell and an owner-mode cell are live cells and no holder,
    /// a token whose one cell carries amount zero has its row of supply zero.
    /// The result line says how many pairs, tokens, cells and holder rows
    /// were read, names each pair that holds no live cell, and the blocks of
    /// both sides.
    ///
    /// Re-pinned in round 2 (item 2): the chain's `x0`, one cell of amount
    /// zero, was a token that "needs no row" and the result line counted it
    /// as one without; zero is an amount, so `x0` needs its row, has it, and
    /// no token of the chain is without one.
    #[test]
    fn token_cells_check_passes_on_rows_that_match_the_node() {
        let responder = TokenCellsResponder::new(chain());
        let counters = responder.counters.clone();
        let result = check(responder);
        assert_eq!(
            result.status,
            CheckStatus::Pass,
            "detail: {:?}, findings: {:?}",
            result.detail,
            result.findings
        );
        assert_eq!(result.items_checked, 5);
        let detail = result.detail.unwrap_or_default();
        for words in [
            "3 hold live cells at the node".to_string(),
            "5 token(s) of 5".to_string(),
            "14 live cell(s)".to_string(),
            "1 with data under 16 bytes".to_string(),
            "7 holder row(s)".to_string(),
            format!("{} 2/2", SUDT.short()),
            format!("{} 2/2", XUDT.short()),
            format!("{} 1/1", COMPATIBLE.short()),
            "node at block 100".to_string(),
            "explorer at block 100".to_string(),
        ] {
            assert!(detail.contains(&words), "no {words:?} in: {detail}");
        }
        assert!(
            !detail.contains("have no token row"),
            "every token of the chain has its row: {detail}"
        );
        // the pairs of the registry that hold no live cell are named: the
        // xUDT binary by `data` and by `data2` among them, by `data1` not
        let none = pairs_without_cells(&detail);
        for (hash_type, named) in [("data", true), ("data2", true), ("data1", false)] {
            let name = format!("xudt {}…:{hash_type}", &XUDT.code_hash[..10]);
            assert_eq!(none.contains(&name), named, "{name} in {none:?}");
        }
        // x1's six cells took more than one answer of the node, c1's three
        // holders more than one page of the explorer
        assert!(counters.cell_pages.load(Ordering::SeqCst) > 5);
        assert!(counters.holder_pages.load(Ordering::SeqCst) > 5);
        assert_eq!(counters.rows_asked.lock().unwrap().len(), 5);
    }

    /// A lock's cells may sum past the width of one cell's amount: two cells
    /// of `u128::MAX` are one holder of twice that.
    #[test]
    fn token_cells_check_sums_a_lock_past_the_u128_width() {
        let node = cells(&s1(), 10, &[(1, amount(u128::MAX)), (1, amount(u128::MAX))]);
        let responder = TokenCellsResponder::new(node);
        assert_eq!(
            responder.explorer.tokens[&hash_hex(&s1())].holders[0].1,
            "680564733841876926926749214863536422910"
        );
        let result = check(responder);
        assert_eq!(result.status, CheckStatus::Pass, "{:?}", result.findings);
    }

    /// A token whose live cells all carry amount zero has a row like any
    /// other: it states supply zero, no holder, and its live cells.
    ///
    /// Re-pinned in round 2 (item 2): this read "may have a row (it held an
    /// amount once)", under the rule that a token needs a row only for an
    /// amount above zero. Zero is an amount: the row is due, and its absence
    /// is a finding
    /// (`token_cells_check_fails_when_a_token_whose_cells_carry_amount_zero_has_no_row`).
    #[test]
    fn token_cells_check_holds_a_row_of_a_token_that_holds_nothing_now() {
        let mut responder = TokenCellsResponder::new(chain());
        responder.explorer.tokens.insert(
            hash_hex(&x0()),
            ExplorerToken {
                script: x0(),
                standard: "xudt".to_string(),
                total_supply: "0".to_string(),
                holders_count: 0,
                cells_count: Some(1),
                holders: Vec::new(),
                list_total: None,
                list_supply: None,
                cursor_sticks: false,
            },
        );
        let result = check(responder);
        assert_eq!(result.status, CheckStatus::Pass, "{:?}", result.findings);
        assert!(
            !result
                .detail
                .unwrap_or_default()
                .contains("have no token row"),
            "every token has its row here"
        );

        let mut responder = TokenCellsResponder::new(chain());
        responder.explorer.tokens.insert(
            hash_hex(&x0()),
            ExplorerToken {
                script: x0(),
                standard: "xudt".to_string(),
                total_supply: "0".to_string(),
                holders_count: 0,
                cells_count: Some(0),
                holders: Vec::new(),
                list_total: None,
                list_supply: None,
                cursor_sticks: false,
            },
        );
        let (entity, details) = one_finding(&check(responder));
        assert_names(&entity, &details, &x0(), XUDT);
        assert!(
            details.contains("live cells: the node holds 1"),
            "{details}"
        );
    }

    // ── Rows that differ ─────────────────────────────────────────────────

    /// The regression (ca0a466f fixed its cause): the node holds cells of a
    /// token of an xUDT-compatible deployment and the explorer has no row for
    /// it. Seen whatever the seed and however few tokens a pair is sampled
    /// by: every pair is read in every run.
    #[test]
    fn token_cells_check_fails_when_the_explorer_has_no_row_for_a_token_the_node_holds() {
        for (sample_count, seed) in [(10, 42), (1, 1), (1, 2), (1, 3), (1, 7), (1, 99)] {
            let mut responder = TokenCellsResponder::new(chain());
            responder.explorer.tokens.remove(&hash_hex(&c1()));
            let result = result_of(execute(
                responder,
                Run {
                    sample_count,
                    seed,
                    ..Run::default()
                },
            ));
            let (entity, details) = one_finding(&result);
            assert_names(&entity, &details, &c1(), COMPATIBLE);
            assert!(
                details.contains("no token row")
                    && details.contains("3 live cell(s)")
                    && details.contains("60"),
                "sample count {sample_count}, seed {seed}: {details}"
            );
        }
    }

    #[test]
    fn token_cells_check_fails_on_a_wrong_standard() {
        let mut responder = TokenCellsResponder::new(chain());
        responder.explorer.token(&c1()).standard = "xudt".to_string();
        let result = check(responder);
        let (entity, details) = one_finding(&result);
        assert_names(&entity, &details, &c1(), COMPATIBLE);
        assert!(
            details.contains("standard: the pair's is xudt_compatible, the token row states xudt"),
            "{details}"
        );
        assert_eq!(result.items_checked, 5);
    }

    #[test]
    fn token_cells_check_fails_on_a_wrong_supply() {
        let mut responder = TokenCellsResponder::new(chain());
        responder.explorer.token(&s1()).total_supply = "158".to_string();
        let (entity, details) = one_finding(&check(responder));
        assert_names(&entity, &details, &s1(), SUDT);
        assert!(
            details.contains("supply: the node holds 157, the token row states 158"),
            "{details}"
        );
    }

    #[test]
    fn token_cells_check_fails_on_a_wrong_holders_count() {
        let mut responder = TokenCellsResponder::new(chain());
        responder.explorer.token(&s1()).holders_count = 3;
        let (entity, details) = one_finding(&check(responder));
        assert_names(&entity, &details, &s1(), SUDT);
        assert!(
            details.contains("holders: the node holds 2, the token row states 3"),
            "{details}"
        );
    }

    /// A holder the node has and the explorer lists no row for.
    #[test]
    fn token_cells_check_fails_on_a_missing_holder() {
        let mut responder = TokenCellsResponder::new(chain());
        let lost = hash_hex(&lock(2));
        responder
            .explorer
            .token(&s1())
            .holders
            .retain(|(holder, _)| *holder != lost);
        let (entity, details) = one_finding(&check(responder));
        assert_names(&entity, &details, &s1(), SUDT);
        assert!(
            details.contains(&format!(
                "holder {lost}: the node holds 7, the explorer lists no holder row"
            )),
            "{details}"
        );
    }

    /// A holder row of a lock the node holds no cell of the token under.
    #[test]
    fn token_cells_check_fails_on_a_holder_the_node_does_not_hold() {
        let mut responder = TokenCellsResponder::new(chain());
        let stranger = hash_hex(&lock(0xee));
        responder
            .explorer
            .token(&s1())
            .holders
            .push((stranger.clone(), "5".to_string()));
        let (entity, details) = one_finding(&check(responder));
        assert_names(&entity, &details, &s1(), SUDT);
        assert!(
            details.contains(&format!(
                "holder {stranger}: the explorer lists 5, the node holds no live cell of the \
                 token under this lock"
            )),
            "{details}"
        );
    }

    #[test]
    fn token_cells_check_fails_on_a_wrong_balance() {
        let mut responder = TokenCellsResponder::new(chain());
        let holder = hash_hex(&lock(1));
        responder
            .explorer
            .token(&s1())
            .holders
            .iter_mut()
            .find(|(listed, _)| *listed == holder)
            .unwrap()
            .1 = "151".to_string();
        let (entity, details) = one_finding(&check(responder));
        assert_names(&entity, &details, &s1(), SUDT);
        assert!(
            details.contains(&format!(
                "holder {holder}: the node holds 150, the explorer lists 151"
            )),
            "{details}"
        );
    }

    /// An owner-mode cell (data under 16 bytes) is a live cell and holds no
    /// amount: an explorer that read its two bytes as an amount lists a
    /// holder the chain does not have.
    #[test]
    fn token_cells_check_fails_when_a_short_data_cell_is_counted_as_a_holder() {
        let mut responder = TokenCellsResponder::new(chain());
        let owner = hash_hex(&lock(5));
        let row = responder.explorer.token(&x1());
        row.holders.push((owner.clone(), "513".to_string()));
        row.holders_count = 2;
        row.total_supply = "1513".to_string();
        let (entity, details) = one_finding(&check(responder));
        assert_names(&entity, &details, &x1(), XUDT);
        assert!(
            details.contains(&format!(
                "holder {owner}: the explorer lists 513, the node's 1 live cell(s) under this \
                 lock carry data under 16 bytes, which holds no amount"
            )),
            "{details}"
        );
        assert!(
            details.contains("supply: the node holds 1000, the token row states 1513"),
            "{details}"
        );
    }

    /// The row's live cells are every cell of the type script, the
    /// owner-mode cell and the zero-amount cell among them.
    #[test]
    fn token_cells_check_fails_on_a_live_cell_count_without_the_cells_that_hold_no_amount() {
        let mut responder = TokenCellsResponder::new(chain());
        responder.explorer.token(&x1()).cells_count = Some(5);
        let (entity, details) = one_finding(&check(responder));
        assert_names(&entity, &details, &x1(), XUDT);
        assert!(
            details.contains("live cells: the node holds 6, the token row states 5"),
            "{details}"
        );
    }

    // ── The pick ─────────────────────────────────────────────────────────

    /// Every pair that holds a live cell is read in every run, by at most
    /// `--sample-count` of its tokens, drawn by the seed: with a sample count
    /// of one, each of the three pairs is read by one token, and the seeds
    /// draw more than one of the sUDT pair's three tokens between them.
    #[test]
    fn token_cells_check_reads_every_pair_by_at_most_the_sample_count_of_its_tokens() {
        let mut node = chain();
        node.extend(cells(&token(SUDT, &[0x53; 32]), 60, &[(1, amount(4))]));
        let sudt_tokens: BTreeSet<String> = [s1(), s2(), token(SUDT, &[0x53; 32])]
            .iter()
            .map(hash_hex)
            .collect();
        let mut drawn = BTreeSet::new();
        for seed in 1..=8 {
            let responder = TokenCellsResponder::new(node.clone());
            let counters = responder.counters.clone();
            let result = result_of(execute(
                responder,
                Run {
                    sample_count: 1,
                    seed,
                    ..Run::default()
                },
            ));
            assert_eq!(result.status, CheckStatus::Pass, "{:?}", result.findings);
            assert_eq!(result.items_checked, 3, "one token of each pair");
            let detail = result.detail.unwrap_or_default();
            for words in [
                "3 token(s) of 6".to_string(),
                format!("{} 1/3", SUDT.short()),
                format!("{} 1/2", XUDT.short()),
                format!("{} 1/1", COMPATIBLE.short()),
            ] {
                assert!(
                    detail.contains(&words),
                    "seed {seed}: no {words:?} in: {detail}"
                );
            }
            let asked = counters.rows_asked.lock().unwrap().clone();
            assert_eq!(asked.len(), 3, "seed {seed}");
            assert!(asked.contains(&hash_hex(&c1())), "seed {seed}");
            drawn.extend(asked.intersection(&sudt_tokens).cloned());
        }
        assert!(drawn.len() > 1, "every seed drew the same sUDT token");

        let result = result_of(execute(
            TokenCellsResponder::new(node),
            Run {
                sample_count: 2,
                ..Run::default()
            },
        ));
        assert_eq!(result.items_checked, 5);
        let detail = result.detail.unwrap_or_default();
        assert!(
            detail.contains(&format!("{} 2/3", SUDT.short())),
            "{detail}"
        );
    }

    /// A pair the node holds no live cell under is named on the result line,
    /// not passed over.
    #[test]
    fn token_cells_check_names_a_pair_the_node_holds_no_live_cell_of() {
        let node = cells(&s1(), 10, &[(1, amount(100))]);
        let result = check(TokenCellsResponder::new(node));
        assert_eq!(result.status, CheckStatus::Pass, "{:?}", result.findings);
        assert_eq!(result.items_checked, 1);
        let detail = result.detail.unwrap_or_default();
        assert!(detail.contains("1 hold live cells at the node"), "{detail}");
        let none = pairs_without_cells(&detail);
        for (pair, named) in [(XUDT, true), (COMPATIBLE, true), (SUDT, false)] {
            assert_eq!(
                none.contains(&pair.short()),
                named,
                "{} in {none:?}",
                pair.short()
            );
        }
    }

    /// A node that holds no live cell under any pair leaves nothing to hold
    /// the rows to: not a pass over nothing.
    #[test]
    fn token_cells_check_is_not_applicable_when_no_pair_holds_a_live_cell() {
        let result = check(TokenCellsResponder::new(Vec::new()));
        assert_eq!(
            result.status,
            CheckStatus::NotApplicable,
            "{:?}",
            result.detail
        );
        let detail = result.detail.unwrap_or_default();
        assert!(detail.contains("no live cell under any"), "{detail}");
    }

    // ── A tip that moves ─────────────────────────────────────────────────

    /// `s1` as the chain held it one block ago: lock 2 had not received its
    /// 7 yet (block 100 pays them).
    fn chain_before_the_payment() -> Vec<FakeCell> {
        let payment = hash_hex(&lock(2));
        chain()
            .into_iter()
            .filter(|cell| !(cell.type_ == s1() && hash_hex(&cell.lock) == payment))
            .collect()
    }

    /// The token moved in a block the node has and the explorer's indexer has
    /// not reached: the first read differs, the check waits for the indexer
    /// and reads the token again, and the rows agree. No finding.
    #[test]
    fn token_cells_check_reads_again_a_token_that_moved_between_the_two_reads() {
        let responder = TokenCellsResponder {
            explorer: Explorer::of(&chain_before_the_payment()),
            explorer_tip: 99,
            explorer_late: Some(Explorer::of(&chain())),
            catch_up: 2,
            moved: vec![(s1(), 100)],
            ..TokenCellsResponder::new(chain())
        };
        let counters = responder.counters.clone();
        let result = check(responder);
        assert_eq!(
            result.status,
            CheckStatus::Pass,
            "detail: {:?}, findings: {:?}",
            result.detail,
            result.findings
        );
        assert_eq!(result.items_checked, 5);
        let detail = result.detail.unwrap_or_default();
        assert!(
            detail.contains("1 token(s) agreed on a re-read"),
            "{detail}"
        );
        assert!(counters.stats_reads.load(Ordering::SeqCst) >= 2);
    }

    /// A token that moves between the two sides at every read is never read
    /// standing still: the difference is no finding, and no pass either.
    #[test]
    fn token_cells_check_is_inconclusive_on_a_token_that_moves_at_every_read() {
        let result = check(TokenCellsResponder {
            explorer: Explorer::of(&chain_before_the_payment()),
            explorer_tip: 99,
            moved: vec![(s1(), 100)],
            ..TokenCellsResponder::new(chain())
        });
        assert_eq!(
            result.status,
            CheckStatus::Inconclusive,
            "detail: {:?}, findings: {:?}",
            result.detail,
            result.findings
        );
        let detail = result.detail.unwrap_or_default();
        assert!(
            detail.contains(&hash_hex(&s1()))
                && detail.contains("the token moved in block 100")
                && detail.contains("block 99"),
            "{detail}"
        );
        // its six differences: the first three, the rest counted
        assert!(
            detail.contains("supply: the node holds 157, the token row states 150")
                && detail.contains("3 more difference(s)"),
            "{detail}"
        );
    }

    /// The explorer one block behind the node, and no transaction of the
    /// token in that block: both sides read one state of the token, and the
    /// difference stands, naming both blocks.
    #[test]
    fn token_cells_check_holds_a_difference_across_blocks_the_token_stood_still_in() {
        let result = check(TokenCellsResponder {
            explorer: Explorer::of(&chain_before_the_payment()),
            explorer_tip: 99,
            ..TokenCellsResponder::new(chain())
        });
        let (entity, details) = one_finding(&result);
        assert_names(&entity, &details, &s1(), SUDT);
        assert!(
            details.contains(&format!(
                "holder {}: the node holds 7, the explorer lists no holder row",
                hash_hex(&lock(2))
            )) && details.contains("block 99")
                && details.contains("no transaction of the token in blocks 100..=100"),
            "{details}"
        );
    }

    /// The node's tip moves on at every read of it; the token does not move:
    /// a difference stands.
    #[test]
    fn token_cells_check_holds_a_difference_under_a_tip_that_moves_while_the_token_stands_still() {
        let mut responder = TokenCellsResponder {
            node_tip_moves: true,
            ..TokenCellsResponder::new(chain())
        };
        responder.explorer.token(&s1()).total_supply = "158".to_string();
        let (entity, details) = one_finding(&check(responder));
        assert_names(&entity, &details, &s1(), SUDT);
        assert!(
            details.contains("supply: the node holds 157, the token row states 158")
                && details.contains("no transaction of the token in blocks 101..="),
            "{details}"
        );
    }

    /// The explorer stands on a block the node does not hold at that height
    /// (a reorg the explorer's indexer has not followed yet): a difference
    /// read there says nothing about the rows.
    #[test]
    fn token_cells_check_holds_no_difference_read_on_a_block_the_node_does_not_hold() {
        for explorer_tip in [100, 99] {
            let mut responder = TokenCellsResponder {
                explorer_tip,
                explorer_tip_hash: Some(format!("0x{}", "0d".repeat(32))),
                ..TokenCellsResponder::new(chain())
            };
            responder.explorer.token(&s1()).total_supply = "158".to_string();
            let result = check(responder);
            assert_eq!(
                result.status,
                CheckStatus::Inconclusive,
                "explorer at {explorer_tip}: detail: {:?}, findings: {:?}",
                result.detail,
                result.findings
            );
            let detail = result.detail.unwrap_or_default();
            assert!(
                detail.contains(&hash_hex(&s1()))
                    && detail.contains(&"0d".repeat(32))
                    && detail.contains("is not the node's block"),
                "explorer at {explorer_tip}: {detail}"
            );
        }
    }

    /// The explorer ahead of the node's own indexer: the node cannot say yet
    /// whether the token moved in the blocks between.
    #[test]
    fn token_cells_check_holds_no_difference_read_ahead_of_the_nodes_indexer() {
        let mut responder = TokenCellsResponder {
            explorer_tip: 101,
            ..TokenCellsResponder::new(chain())
        };
        responder.explorer.token(&s1()).total_supply = "158".to_string();
        let result = check(responder);
        assert_eq!(
            result.status,
            CheckStatus::Inconclusive,
            "{:?}",
            result.findings
        );
        let detail = result.detail.unwrap_or_default();
        assert!(
            detail.contains(&hash_hex(&s1())) && detail.contains("is behind the explorer"),
            "{detail}"
        );
    }

    /// An explorer whose indexer does not follow the node (a store served
    /// with its indexer stopped), ten blocks behind: a token that stood still
    /// since is held to the node, and its difference stands; a token that
    /// moved since cannot be compared, and is named, with both blocks.
    #[test]
    fn token_cells_check_holds_what_stood_still_when_the_index_does_not_follow_the_node() {
        let mut responder = TokenCellsResponder {
            explorer: Explorer::of(&chain_before_the_payment()),
            explorer_tip: 90,
            catch_up: usize::MAX,
            moved: vec![(s1(), 95)],
            ..TokenCellsResponder::new(chain())
        };
        responder.explorer.token(&c1()).total_supply = "61".to_string();
        let result = check(responder);
        let (entity, details) = one_finding(&result);
        assert!(entity.contains(&hash_hex(&c1())), "{entity}");
        assert!(
            details.contains("supply: the node holds 60, the token row states 61")
                && details.contains("block 90")
                && details.contains("block 100"),
            "{details}"
        );
        assert_eq!(result.items_checked, 4, "s1 was not compared");
        let detail = result.detail.unwrap_or_default();
        assert!(
            detail.contains(&hash_hex(&s1()))
                && detail.contains("the token moved in block 95")
                && detail.contains("the indexer stands at block 90 and the node at 100"),
            "{detail}"
        );
    }

    // ── A node that cannot answer ────────────────────────────────────────

    /// Without `--rpc-url` the check does not run, and says what is missing:
    /// skipped, never a pass.
    #[test]
    fn token_cells_check_is_skipped_without_an_rpc_url() {
        let ctx = CheckContext {
            network: ckbadger_common::hardfork::NETWORK_MAINNET,
            api_url: "http://127.0.0.1:1/api/v1".to_string(),
            rpc_url: None,
            explorer_url: None,
            http: reqwest::blocking::Client::new(),
            sample_count: 10,
            seed: 42,
            tolerance: 0.0,
            cache_dir: None,
            entities: Vec::new(),
            verify_source_path: None,
            evidence_dir: None,
            entity_budget: Default::default(),
            source_profile: std::sync::Mutex::new(None),
        };
        let completed = execute_check(&TokenRowsMatchNodeCells, &ctx, &ProgressReporter::new(None));
        assert_eq!(completed.status, CheckStatus::Skipped);
        assert!(!completed.passed());
        let reason = completed.status_reason.unwrap_or_default();
        assert!(reason.contains("--rpc-url"), "{reason}");
    }

    /// A node that runs no Indexer module answers `get_indexer_tip` and
    /// `get_cells` "Method not found": an error that names the module, never
    /// a pass.
    #[test]
    fn token_cells_check_errs_naming_the_indexer_module_a_node_does_not_run() {
        let completed = execute(
            TokenCellsResponder {
                indexer: false,
                ..TokenCellsResponder::new(chain())
            },
            Run::default(),
        );
        assert_eq!(completed.status, CheckStatus::Error);
        let reason = completed.status_reason.unwrap_or_default();
        assert!(
            reason.contains("Indexer")
                && reason.contains("get_indexer_tip")
                && reason.contains("Method not found"),
            "{reason}"
        );
    }

    /// A node whose index the operator has not declared whole is no witness
    /// against the rows (a filtered index holds fewer cells): inconclusive,
    /// as S25 and S31 are.
    #[test]
    fn token_cells_check_is_inconclusive_on_a_node_index_the_operator_has_not_declared() {
        let mut responder = TokenCellsResponder::new(chain());
        responder.explorer.tokens.remove(&hash_hex(&c1()));
        let completed = execute(
            responder,
            Run {
                declared: false,
                ..Run::default()
            },
        );
        assert_eq!(completed.status, CheckStatus::Inconclusive);
        let reason = completed.status_reason.unwrap_or_default();
        assert!(
            reason.contains("chain source not qualified") && reason.contains("verify-source.toml"),
            "{reason}"
        );
    }

    /// The pick walks a pair's tokens in the order of the node's type index,
    /// which its cursors name. A node whose cursor is not that key (another
    /// indexer, another order) is refused, not read wrongly.
    #[test]
    fn token_cells_check_refuses_a_node_whose_cursor_is_not_its_type_index_key() {
        let completed = execute(
            TokenCellsResponder {
                cursors_are_keys: false,
                ..TokenCellsResponder::new(chain())
            },
            Run::default(),
        );
        assert_eq!(completed.status, CheckStatus::Error);
        let reason = completed.status_reason.unwrap_or_default();
        assert!(
            reason.contains("cursor") && reason.contains("type index key"),
            "{reason}"
        );
    }

    // ── The parts ────────────────────────────────────────────────────────

    /// The chain's rule, stated in the check itself: the first 16 bytes of a
    /// cell's data, little endian; data under 16 bytes holds no amount.
    #[test]
    fn cell_amount_is_the_first_sixteen_bytes_little_endian() {
        assert_eq!(cell_amount(&[]), None);
        assert_eq!(cell_amount(&[0xff; 15]), None);
        let mut data = vec![0u8; 16];
        data[0] = 0x01;
        data[1] = 0x02;
        assert_eq!(cell_amount(&data), Some(0x0201));
        // what follows the amount (an xUDT cell's extension data) is not it
        data.extend([0xff; 8]);
        assert_eq!(cell_amount(&data), Some(0x0201));
        assert_eq!(cell_amount(&[0xff; 16]), Some(u128::MAX));
    }

    /// The pairs are each network's own: exactly the pairs of its
    /// `udt`-category entries by THE pair rule on that network (the
    /// registry's statement, `udt_category_pairs_for_test(network)`), each
    /// with the standard the rule gives it, the three deployments of the
    /// regression among them, and the other network's `type` reference NOT
    /// among them; both networks read.
    ///
    /// RE-PINNED (re-sync round E, round 5, K3; was
    /// `udt_pairs_are_the_registrys_token_pairs_of_every_network`): its name
    /// and doc said the pairs were every network's, and its last assertion,
    /// under "testnet's xUDT reference, beside mainnet's pairs", held
    /// mainnet's own reference once rule 1 changed the constant (it held
    /// the union at the base). Rule 1 reads one network's pairs.
    #[test]
    fn udt_pairs_are_each_networks_own_token_pairs() {
        use crate::parser::registry::Network;
        for network in [Network::Mainnet, Network::Testnet] {
            let pairs = udt_pairs(network).unwrap();
            let ours: Vec<([u8; 32], u8)> = pairs
                .iter()
                .map(|pair| (pair.code_hash, pair.hash_type))
                .collect();
            let mut registrys: Vec<([u8; 32], u8)> =
                crate::parser::registry::udt_category_pairs_for_test(network)
                    .into_iter()
                    .map(|(_, code_hash, hash_type)| (code_hash, hash_type))
                    .collect();
            registrys.sort_unstable();
            registrys.dedup();
            assert_eq!(ours, registrys, "{network:?}");
            // The other network's xUDT reference by `type` is no pair here.
            let other_xudt = match network {
                Network::Mainnet => crate::parser::udt::XUDT_CODE_HASH_TYPE_TESTNET,
                Network::Testnet => crate::parser::udt::XUDT_CODE_HASH_TYPE_MAINNET,
            };
            assert!(
                !pairs
                    .iter()
                    .any(|pair| pair.code_hash_hex() == other_xudt && pair.hash_type == 1),
                "{network:?}: the other network's xUDT reference"
            );
        }
        let network = Network::Mainnet;
        let pairs = udt_pairs(network).unwrap();
        let ours: Vec<([u8; 32], u8)> = pairs
            .iter()
            .map(|pair| (pair.code_hash, pair.hash_type))
            .collect();
        let mut registrys: Vec<([u8; 32], u8)> =
            crate::parser::registry::udt_category_pairs_for_test(network)
                .into_iter()
                .map(|(_, code_hash, hash_type)| (code_hash, hash_type))
                .collect();
        // sorted, each once
        registrys.sort_unstable();
        registrys.dedup();
        assert_eq!(ours, registrys);

        let standard_of = |pair: Pair| {
            pairs
                .iter()
                .find(|listed| {
                    listed.code_hash_hex() == pair.code_hash
                        && listed.hash_type_label() == pair.hash_type
                })
                .map(|listed| listed.standard.as_str())
        };
        for pair in [SUDT, XUDT, COMPATIBLE] {
            assert_eq!(standard_of(pair), Some(pair.standard), "{}", pair.short());
        }
        // RE-PINNED (re-sync round E, round 5, K1): ELSEWHERE, the USDI
        // binary by data1, is an `unread` version's binary: no pair (it was
        // xudt_compatible).
        assert_eq!(standard_of(ELSEWHERE), None, "{}", ELSEWHERE.short());
        // ccBTC's and wCKB's deployments, the regression's other two
        for reference in [
            "0x092c2c4a26ea475a8e860c29cf00502103add677705e2ccd8d6fe5af3caa5ae3",
            "0x42a0b2aacc836c0fc2bbd421a9020de42b8411584190f30be547fdf54214acc3",
        ] {
            let pair = Pair {
                code_hash: reference,
                hash_type: "type",
                standard: "xudt_compatible",
            };
            assert_eq!(standard_of(pair), Some("xudt_compatible"), "{reference}");
        }
        // mainnet's own xUDT reference
        let mainnet_xudt = Pair {
            code_hash: crate::parser::udt::XUDT_CODE_HASH_TYPE_MAINNET,
            hash_type: "type",
            standard: "xudt",
        };
        assert_eq!(standard_of(mainnet_xudt), Some("xudt"));
        // a reference is its hash type's alone: ELSEWHERE's binary is no
        // token's code by `type`
        assert_eq!(
            standard_of(Pair {
                hash_type: "type",
                ..ELSEWHERE
            }),
            None
        );
    }

    #[test]
    fn pick_tokens_draws_by_the_seed_at_most_the_count_in_listing_order() {
        let tokens: Vec<Script> = (0u8..9).map(|at| token(SUDT, &[at; 32])).collect();
        let every = pick_tokens(&tokens, 1_000, 7);
        assert_eq!(every.len(), 9);
        assert!(every
            .iter()
            .zip(&tokens)
            .all(|(drawn, token)| *drawn == token));
        let three = pick_tokens(&tokens, 3, 7);
        assert_eq!(three.len(), 3);
        assert_eq!(three, pick_tokens(&tokens, 3, 7), "one seed, one draw");
        let places: Vec<usize> = three
            .iter()
            .map(|drawn| tokens.iter().position(|token| token == *drawn).unwrap())
            .collect();
        assert!(
            places.windows(2).all(|pair| pair[0] < pair[1]),
            "{places:?}"
        );
        let draws: BTreeSet<Vec<String>> = (0..16)
            .map(|seed| {
                pick_tokens(&tokens, 3, seed)
                    .into_iter()
                    .map(|token| token.args.clone())
                    .collect()
            })
            .collect();
        assert!(draws.len() > 1, "every seed drew the same tokens");
        assert!(pick_tokens(&[], 3, 7).is_empty());
    }

    /// `run` with a node of the tests answering `responder`.
    fn with_node<T>(responder: TokenCellsResponder, run: impl FnOnce(&Node) -> T) -> T {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = runtime.block_on(MockServer::start());
        runtime.block_on(async {
            Mock::given(wiremock::matchers::any())
                .respond_with(responder)
                .mount(&server)
                .await;
        });
        let url = server.uri();
        let ctx = CheckContext {
            network: ckbadger_common::hardfork::NETWORK_MAINNET,
            api_url: format!("{url}/api/v1"),
            rpc_url: Some(url.clone()),
            explorer_url: None,
            http: reqwest::blocking::Client::new(),
            sample_count: 10,
            seed: 42,
            tolerance: 0.0,
            cache_dir: None,
            entities: Vec::new(),
            verify_source_path: None,
            evidence_dir: None,
            entity_budget: Default::default(),
            source_profile: std::sync::Mutex::new(None),
        };
        run(&Node {
            ctx: &ctx,
            url: &url,
        })
    }

    fn xudt_pair() -> UdtPair {
        let network = crate::parser::registry::Network::Mainnet;
        udt_pairs(network)
            .unwrap()
            .into_iter()
            .find(|pair| {
                pair.code_hash_hex() == XUDT.code_hash && pair.hash_type_label() == XUDT.hash_type
            })
            .expect("mainnet's xUDT pair")
    }

    /// The walk lists each token of a pair once, in the type index's order,
    /// whatever its cells: a token of many cells, one of a single cell,
    /// tokens whose args extend another's (an xUDT with flags, 36 bytes,
    /// beside the same owner's token without, 32 bytes), a token of empty
    /// args. Two requests a token and one to find the end.
    #[test]
    fn the_walk_lists_each_token_of_a_pair_once_whatever_its_cells() {
        let owner = [0x71; 32];
        let plain = token(XUDT, &owner);
        let flags = |flags: [u8; 4]| token(XUDT, &[owner.as_slice(), flags.as_slice()].concat());
        let empty = token(XUDT, &[]);
        let other = token(XUDT, &[0x72; 32]);
        let mut node = Vec::new();
        for (script, first_block, count) in [
            (&plain, 1_000, 7),
            (&flags([0, 0, 0, 0]), 2_000, 2),
            (&flags([1, 0, 0, 0]), 3_000, 1),
            (&empty, 4_000, 3),
            (&other, 5_000, 1),
        ] {
            let holdings: Vec<(u8, String)> = (0..count).map(|_| (1, amount(1))).collect();
            node.extend(cells(script, first_block, &holdings));
        }
        // another pair's cells are no token of this one
        node.extend(cells(&s1(), 10, &[(1, amount(1))]));
        let listed = with_node(TokenCellsResponder::new(node), |node| {
            node.pair_tokens(&xudt_pair())
        })
        .unwrap();
        let args: Vec<&str> = listed.iter().map(|token| token.args.as_str()).collect();
        assert_eq!(
            args,
            vec![
                // the type index's order: the script's bytes, then the block
                empty.args.as_str(),
                flags([0, 0, 0, 0]).args.as_str(),
                plain.args.as_str(),
                flags([1, 0, 0, 0]).args.as_str(),
                other.args.as_str(),
            ]
        );
    }

    /// What the walk cannot reach, held here so the limit is a stated one: a
    /// token whose args are another token's args and more bytes, where those
    /// bytes, with its own cells' block, transaction index and output index
    /// after them, sort between that token's first and last cell (here four
    /// zero bytes and block 20 in four more, between the other token's cells
    /// of blocks 10 and 30). Its cells lie inside the stretch the walk steps
    /// over. No token on mainnet is in that place at block 21,075,926: a
    /// walk of every cell lists the tokens the walk lists (500 under xUDT,
    /// 94 under sUDT).
    #[test]
    fn the_walk_does_not_reach_a_token_whose_args_sort_inside_another_tokens_cells() {
        let owner = [0x71; 32];
        let outer = token(XUDT, &owner);
        let inside = token(
            XUDT,
            &[owner.as_slice(), &[0, 0, 0, 0], &20u32.to_be_bytes()].concat(),
        );
        let mut node = cells(&outer, 10, &[(1, amount(1))]);
        node.extend(cells(&outer, 30, &[(1, amount(1))]));
        node.extend(cells(&inside, 25, &[(2, amount(5))]));
        let listed = with_node(TokenCellsResponder::new(node), |node| {
            node.pair_tokens(&xudt_pair())
        })
        .unwrap();
        assert_eq!(listed, vec![outer]);
    }

    /// A token's read is its own cells only (an exact query): the cells of a
    /// token whose args extend its args are not summed into it.
    #[test]
    fn a_tokens_cells_are_its_exact_type_scripts() {
        let owner = [0x71; 32];
        let plain = token(XUDT, &owner);
        let extended = token(XUDT, &[owner.as_slice(), &[1, 0, 0, 0]].concat());
        let mut node = cells(&plain, 10, &[(1, amount(4)), (2, amount(6))]);
        node.extend(cells(&extended, 20, &[(1, amount(1_000))]));
        let read = with_node(TokenCellsResponder::new(node), |node| {
            node.token_cells(&plain)
        })
        .unwrap();
        assert_eq!(read.cells, 2);
        assert_eq!(read.supply().unwrap(), TokenBalance::from(10u128));
        assert_eq!(
            read.balances[&hash_hex(&lock(1))],
            TokenBalance::from(4u128)
        );
    }

    /// The holders list states its own count and supply, beside the row's.
    #[test]
    fn token_cells_check_fails_on_a_holders_list_that_states_another_total_or_supply() {
        let mut responder = TokenCellsResponder::new(chain());
        let row = responder.explorer.token(&c1());
        row.list_total = Some(4);
        row.list_supply = Some("61".to_string());
        let (entity, details) = one_finding(&check(responder));
        assert_names(&entity, &details, &c1(), COMPATIBLE);
        assert!(
            details.contains("holders: the node holds 3, the holders list states 4 in all")
                && details.contains("supply: the node holds 60, the holders list states 61"),
            "{details}"
        );
        assert!(!details.contains("the token row states"), "{details}");
    }

    /// The row names the type script the node's cells carry.
    #[test]
    fn token_cells_check_fails_on_a_row_of_another_type_script() {
        let mut responder = TokenCellsResponder::new(chain());
        responder.explorer.token(&s1()).script = s2();
        let (entity, details) = one_finding(&check(responder));
        assert_names(&entity, &details, &s1(), SUDT);
        assert!(
            details.contains(&format!(
                "type script: the node's is {} type {}, the token row states {} type {}",
                SUDT.code_hash,
                s1().args,
                SUDT.code_hash,
                s2().args
            )),
            "{details}"
        );
    }

    /// A lock whose cells hold amount zero is no holder, and a holder row
    /// listed twice is two rows.
    #[test]
    fn token_cells_check_fails_on_a_holder_row_of_a_lock_that_holds_zero_and_on_a_row_listed_twice()
    {
        let mut responder = TokenCellsResponder::new(chain());
        let empty = hash_hex(&lock(4));
        responder
            .explorer
            .token(&x1())
            .holders
            .push((empty.clone(), "0".to_string()));
        let (entity, details) = one_finding(&check(responder));
        assert_names(&entity, &details, &x1(), XUDT);
        assert!(
            details.contains(&format!(
                "holder {empty}: the explorer lists 0, the node's live cells under this lock hold \
                 amount zero"
            )),
            "{details}"
        );

        let mut responder = TokenCellsResponder::new(chain());
        let twice = hash_hex(&lock(3));
        responder
            .explorer
            .token(&x1())
            .holders
            .push((twice.clone(), "1000".to_string()));
        let (_, details) = one_finding(&check(responder));
        assert!(
            details.contains(&format!("holder {twice}: the explorer lists it twice")),
            "{details}"
        );
    }

    /// Twenty holders that differ are listed, the rest counted.
    #[test]
    fn token_cells_check_lists_twenty_holders_that_differ_and_counts_the_rest() {
        let many = token(SUDT, &[0x5f; 32]);
        let holdings: Vec<(u8, String)> = (1..=25).map(|owner| (owner, amount(10))).collect();
        let mut responder = TokenCellsResponder::new(cells(&many, 10, &holdings));
        for (_, balance) in &mut responder.explorer.token(&many).holders {
            *balance = "11".to_string();
        }
        let (_, details) = one_finding(&check(responder));
        assert_eq!(
            details
                .matches("the node holds 10, the explorer lists 11")
                .count(),
            20
        );
        assert!(details.contains("5 more holder(s) differ"), "{details}");
    }

    /// A holders list whose cursor does not move ends the check with an
    /// error, not a walk without end.
    #[test]
    fn token_cells_check_errs_on_a_holders_cursor_that_does_not_move() {
        let mut responder = TokenCellsResponder::new(chain());
        responder.explorer.token(&c1()).cursor_sticks = true;
        let completed = execute(responder, Run::default());
        assert_eq!(completed.status, CheckStatus::Error);
        let reason = completed.status_reason.unwrap_or_default();
        assert!(
            reason.contains(&hash_hex(&c1())) && reason.contains("did not move past cursor"),
            "{reason}"
        );
    }

    /// A node that lists a token's cell under its pair and none of it when
    /// asked for the token alone, time after time, is an error.
    #[test]
    fn the_walk_errs_on_a_token_the_node_lists_and_then_does_not() {
        let error = with_node(
            TokenCellsResponder {
                exact_hides: Some(x1()),
                ..TokenCellsResponder::new(chain())
            },
            |node| node.pair_tokens(&xudt_pair()),
        )
        .expect_err("the node contradicts itself");
        let words = format!("{error:#}");
        assert!(words.contains("and then none of it"), "{words}");
    }

    // ── Round 2 (what an independent read found) ─────────────────────────

    /// The row of a token whose live cells carry amount zero, as an explorer
    /// states it: no supply, no holder, its live cells.
    fn row_of_nothing(script: Script, cells: i64) -> ExplorerToken {
        ExplorerToken {
            script,
            standard: "xudt".to_string(),
            total_supply: "0".to_string(),
            holders_count: 0,
            cells_count: Some(cells),
            holders: Vec::new(),
            list_total: None,
            list_supply: None,
            cursor_sticks: false,
        }
    }

    /// A loss that takes a whole pair is seen by any run, at a sample count
    /// of one, whatever the seed: the xUDT pair holds a token that needs no
    /// row (`xs`: an owner-mode cell alone) beside two that need one, and
    /// the explorer has no row for any of the three. Where the seed draws
    /// `xs` first, the draw goes on past it to a token that needs a row.
    #[test]
    fn token_cells_check_sees_a_pair_without_rows_whatever_the_seed_and_the_sample_count() {
        let mut node = chain();
        node.extend(cells(&xs(), 70, &[(9, SHORT_DATA.to_string())]));
        let mut drew_past = 0;
        for seed in 0..24 {
            let mut responder = TokenCellsResponder::new(node.clone());
            for token in [x1(), x0(), xs()] {
                responder.explorer.tokens.remove(&hash_hex(&token));
            }
            let counters = responder.counters.clone();
            let result = result_of(execute(
                responder,
                Run {
                    sample_count: 1,
                    seed,
                    ..Run::default()
                },
            ));
            assert_eq!(
                result.status,
                CheckStatus::Fail,
                "seed {seed}: the xUDT pair has no row at all; detail: {:?}",
                result.detail
            );
            assert_eq!(
                result.findings.len(),
                1,
                "seed {seed}: {:?}",
                result.findings
            );
            let entity = &result.findings[0].entity;
            assert!(
                entity.contains(&hash_hex(&x1())) || entity.contains(&hash_hex(&x0())),
                "seed {seed}: {entity}"
            );
            if counters
                .rows_asked
                .lock()
                .unwrap()
                .contains(&hash_hex(&xs()))
            {
                drew_past += 1;
                let detail = result.detail.unwrap_or_default();
                let words = format!(
                    "{} 2/3 (1 past the sample count, to a token that needs a row)",
                    XUDT.short()
                );
                assert!(
                    detail.contains(&words),
                    "seed {seed}: no {words:?} in: {detail}"
                );
            }
        }
        assert!(
            drew_past > 0,
            "no seed drew the token that needs no row first"
        );
    }

    /// A pair none of whose tokens needs a row is read to its end, and the
    /// result line says so, by pair.
    #[test]
    fn token_cells_check_says_when_no_token_of_a_pair_needs_a_row() {
        let mut node = cells(&s1(), 10, &[(1, amount(100))]);
        node.extend(cells(&xs(), 70, &[(9, SHORT_DATA.to_string())]));
        node.extend(cells(
            &token(XUDT, &[0x7e; 32]),
            80,
            &[(9, SHORT_DATA.to_string())],
        ));
        let result = result_of(execute(
            TokenCellsResponder::new(node),
            Run {
                sample_count: 1,
                ..Run::default()
            },
        ));
        assert_eq!(result.status, CheckStatus::Pass, "{:?}", result.findings);
        assert_eq!(result.items_checked, 3, "the xUDT pair is read to its end");
        let detail = result.detail.unwrap_or_default();
        for words in [
            format!(
                "{} 2/2 (1 past the sample count; no token that needs a row was held to the \
                 explorer)",
                XUDT.short()
            ),
            // the sUDT pair's one token needs a row: no note beside it
            format!("{} 1/1;", SUDT.short()),
            "2 token(s) whose every live cell holds data under 16 bytes have no token row"
                .to_string(),
        ] {
            assert!(detail.contains(&words), "no {words:?} in: {detail}");
        }
    }

    /// A token needs a row when one of its live cells carries an amount (16
    /// data bytes or more), and zero is an amount: `x0`'s one cell carries
    /// amount zero, and an explorer without a row for it is a finding that
    /// says what it is.
    #[test]
    fn token_cells_check_fails_when_a_token_whose_cells_carry_amount_zero_has_no_row() {
        let mut responder = TokenCellsResponder::new(chain());
        responder.explorer.tokens.remove(&hash_hex(&x0()));
        let (entity, details) = one_finding(&check(responder));
        assert_names(&entity, &details, &x0(), XUDT);
        assert!(
            details.contains("no token row")
                && details.contains("1 live cell(s)")
                && details.contains("1 carrying an amount (0 above zero)")
                && details.contains("zero is an amount"),
            "{details}"
        );
    }

    /// Only a token whose every live cell holds data under 16 bytes may lack
    /// a row, and the result line counts it; where the explorer has a row
    /// for it, the row is held to the cells like any other.
    #[test]
    fn token_cells_check_lets_only_a_token_whose_every_cell_is_short_lack_a_row() {
        let mut node = chain();
        node.extend(cells(&xs(), 70, &[(9, SHORT_DATA.to_string())]));
        let explorer = |row_of_xs: Option<i64>| {
            let mut responder = TokenCellsResponder::new(node.clone());
            let rows = &mut responder.explorer.tokens;
            // x0's cell carries an amount (zero): its row
            rows.insert(hash_hex(&x0()), row_of_nothing(x0(), 1));
            match row_of_xs {
                Some(cells) => rows.insert(hash_hex(&xs()), row_of_nothing(xs(), cells)),
                None => rows.remove(&hash_hex(&xs())),
            };
            responder
        };

        let result = check(explorer(None));
        assert_eq!(result.status, CheckStatus::Pass, "{:?}", result.findings);
        assert_eq!(result.items_checked, 6);
        let detail = result.detail.unwrap_or_default();
        assert!(
            detail.contains(
                "1 token(s) whose every live cell holds data under 16 bytes have no token row"
            ),
            "{detail}"
        );

        let result = check(explorer(Some(1)));
        assert_eq!(result.status, CheckStatus::Pass, "{:?}", result.findings);
        assert!(
            !result
                .detail
                .unwrap_or_default()
                .contains("have no token row"),
            "every token has its row here"
        );

        let (entity, details) = one_finding(&check(explorer(Some(2))));
        assert_names(&entity, &details, &xs(), XUDT);
        assert!(
            details.contains("live cells: the node holds 1, the token row states 2"),
            "{details}"
        );
    }

    /// The token row always states its live cells: a row that states none
    /// (null or missing) is an error that names the field, not a comparison
    /// passed over.
    #[test]
    fn token_cells_check_errs_on_a_token_row_that_states_no_live_cell_count() {
        let mut responder = TokenCellsResponder::new(chain());
        responder.explorer.token(&s1()).cells_count = None;
        let completed = execute(responder, Run::default());
        assert_eq!(
            completed.status,
            CheckStatus::Error,
            "{:?}",
            completed.result.and_then(|result| result.detail)
        );
        let reason = completed.status_reason.unwrap_or_default();
        assert!(
            reason.contains(&hash_hex(&s1())) && reason.contains("cellsCount"),
            "{reason}"
        );
    }

    /// A token's cells end at an empty answer, not at a short one: a node
    /// that answers fewer cells than asked (here two, of the three asked)
    /// is read to the end all the same.
    #[test]
    fn token_cells_check_reads_a_tokens_cells_to_an_empty_answer() {
        let responder = TokenCellsResponder {
            page_cap: Some(2),
            ..TokenCellsResponder::new(chain())
        };
        let result = check(responder);
        assert_eq!(
            result.status,
            CheckStatus::Pass,
            "detail: {:?}, findings: {:?}",
            result.detail,
            result.findings
        );
        assert_eq!(result.items_checked, 5);
        let detail = result.detail.unwrap_or_default();
        assert!(detail.contains("14 live cell(s)"), "{detail}");
    }

    /// The pairs are every network's: a binary the registry lists on the
    /// other network only is a token's code on this one too (a binary pair is
    /// both networks'), so its pair is walked, named on the result line, and a
    /// token under it without a row is a finding. Re-sync round E, round 6,
    /// M4: again on a real pair, the testnet-listed sUDT binary by `data` on
    /// this (mainnet) store; K1 had re-pinned it to `unread`'s subject, which
    /// is now its own test below.
    #[test]
    fn token_cells_check_walks_a_pair_the_registry_holds_on_the_other_network() {
        let far = token(OTHER_NETWORK_SUDT, &[0xe1; 32]);
        let mut node = chain();
        node.extend(cells(&far, 90, &[(1, amount(5))]));

        let result = check(TokenCellsResponder::new(node.clone()));
        assert_eq!(result.status, CheckStatus::Pass, "{:?}", result.findings);
        assert_eq!(result.items_checked, 6);
        let detail = result.detail.unwrap_or_default();
        let words = format!("{} 1/1", OTHER_NETWORK_SUDT.short());
        assert!(detail.contains(&words), "no {words:?} in: {detail}");

        let mut responder = TokenCellsResponder::new(node);
        responder.explorer.tokens.remove(&hash_hex(&far));
        let (entity, details) = one_finding(&check(responder));
        assert_names(&entity, &details, &far, OTHER_NETWORK_SUDT);
        assert!(details.contains("no token row"), "{details}");
    }

    /// Re-sync round E, round 5, K1 (its own test since round 6, M4; it stood
    /// under the name above): an `unread` version registers no binary pair,
    /// so a cell under ELSEWHERE (the USDI binary by data1) is no token's: the
    /// check walks no pair of it, and a token there without a row is no
    /// finding.
    #[test]
    fn token_cells_check_walks_no_pair_of_an_unread_binary() {
        let far = token(ELSEWHERE, &[0xe1; 32]);
        let mut node = chain();
        node.extend(cells(&far, 90, &[(1, amount(5))]));

        let result = check(TokenCellsResponder::new(node.clone()));
        assert_eq!(result.status, CheckStatus::Pass, "{:?}", result.findings);
        assert_eq!(result.items_checked, 5);
        let detail = result.detail.unwrap_or_default();
        assert!(!detail.contains(&ELSEWHERE.short()), "{detail}");

        let mut responder = TokenCellsResponder::new(node);
        responder.explorer.tokens.remove(&hash_hex(&far));
        let result = check(responder);
        assert_eq!(result.status, CheckStatus::Pass, "{:?}", result.findings);
    }

    /// A holder the explorer lists and the node holds no cell for: the
    /// finding carries the hint that a node which indexes its transaction
    /// pool leaves out the cells pending transactions spend.
    #[test]
    fn token_cells_check_hints_at_a_node_that_indexes_its_pool_for_a_holder_the_node_lacks() {
        let mut responder = TokenCellsResponder::new(chain());
        responder
            .explorer
            .token(&s1())
            .holders
            .push((hash_hex(&lock(0xee)), "5".to_string()));
        let (_, details) = one_finding(&check(responder));
        assert!(details.contains("index_tx_pool"), "{details}");
    }

    /// A cell of the token made between the walk's taking its last cell and
    /// its next request (here `x0`'s second cell, held by the node from its
    /// third answer on) makes the node list the token again: the walk takes
    /// the token's last cell again and goes on.
    #[test]
    fn the_walk_takes_a_tokens_last_cell_again_when_the_token_gains_a_cell_under_it() {
        let mut late = cells(&x0(), 45, &[(9, amount(0))]);
        late[0].seen = (3, usize::MAX);
        let mut node = chain();
        node.extend(late);
        let listed = with_node(TokenCellsResponder::new(node), |node| {
            node.pair_tokens(&xudt_pair())
        })
        .unwrap();
        assert_eq!(listed, vec![x0(), x1()]);
    }

    /// A node that lists a token again past its last cell time after time
    /// (asked for `x1`'s last cell it answers the first) ends the walk in an
    /// error, after a bounded number of tries.
    #[test]
    fn the_walk_errs_when_the_node_lists_a_token_again_time_after_time() {
        let error = with_node(
            TokenCellsResponder {
                exact_lags: Some(x1()),
                ..TokenCellsResponder::new(chain())
            },
            |node| node.pair_tokens(&xudt_pair()),
        )
        .expect_err("the node never lets the walk past the token");
        let words = format!("{error:#}");
        assert!(
            words.contains(&x1().args) && words.contains("8 times over"),
            "{words}"
        );
    }

    /// The last cell of a token spent between the walk's taking it as its
    /// cursor and its next request (here `a`'s second cell, gone from the
    /// node's third answer on): the node seeks to the cursor and skips one
    /// cell, which is then the only cell of the next token. The walk sees
    /// that its cursor's cell is gone, takes the token's last cell again and
    /// asks again: no token is skipped.
    #[test]
    fn the_walk_does_not_skip_the_token_after_one_whose_last_cell_is_spent_under_it() {
        let (a, b, c) = (
            token(XUDT, &[0xa0; 32]),
            token(XUDT, &[0xb0; 32]),
            token(XUDT, &[0xc0; 32]),
        );
        let mut node = cells(&a, 10, &[(1, amount(1)), (1, amount(1))]);
        node[1].seen = (0, 2);
        node.extend(cells(&b, 20, &[(2, amount(2))]));
        node.extend(cells(&c, 30, &[(3, amount(3))]));
        let listed = with_node(TokenCellsResponder::new(node), |node| {
            node.pair_tokens(&xudt_pair())
        })
        .unwrap();
        assert_eq!(listed, vec![a, b, c]);
    }

    /// The same gap in another shape (round 2, the independent reader's): the
    /// five bytes `00 00 00 00 01` after another token's args sort inside
    /// that token's cells wherever it holds cells on both sides of block
    /// 16,777,216 (the block number's fifth byte turns from 00 to 01 there),
    /// whatever blocks the longer token's own cells are in.
    #[test]
    fn the_walk_does_not_reach_a_token_five_bytes_past_one_with_cells_across_block_16777216() {
        let owner = [0x71; 32];
        let outer = token(XUDT, &owner);
        let inside = token(XUDT, &[owner.as_slice(), &[0, 0, 0, 0, 1]].concat());
        let mut node = cells(&outer, 16_777_215, &[(1, amount(1))]);
        node.extend(cells(&outer, 16_777_217, &[(1, amount(1))]));
        node.extend(cells(&inside, 5, &[(2, amount(5))]));
        node.extend(cells(&inside, 21_000_000, &[(2, amount(5))]));
        let listed = with_node(TokenCellsResponder::new(node), |node| {
            node.pair_tokens(&xudt_pair())
        })
        .unwrap();
        assert_eq!(listed, vec![outer.clone()]);

        // with the outer token's cells on one side of that block only, the
        // longer token sorts past them and is listed
        let mut node = cells(&outer, 16_777_215, &[(1, amount(1))]);
        node.extend(cells(&inside, 5, &[(2, amount(5))]));
        let listed = with_node(TokenCellsResponder::new(node), |node| {
            node.pair_tokens(&xudt_pair())
        })
        .unwrap();
        assert_eq!(listed, vec![outer, inside]);
    }
}
