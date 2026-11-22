//! S45: a token's rows against the node's own live cells (lane "verify token
//! cells").
//!
//! Tests first: this commit holds the check's name and needs, and its tests.
//! The check itself is not written and not registered yet.

use super::checks::*;

pub struct TokenRowsMatchNodeCells;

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
    /// `--sample-count` bounds the tokens picked under each pair.
    fn requires_sampling(&self) -> bool {
        true
    }
    fn run(
        &self,
        _ctx: &CheckContext,
        _progress: &ProgressReporter,
    ) -> anyhow::Result<CheckResult> {
        Ok(CheckResult::inconclusive(
            "token_rows_match_node_cells is not written yet (its tests come first)",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::script::ScriptParser;
    use crate::rpc::Script;
    use ckbadger_common::TokenBalance;
    use serde_json::{json, Value};
    use std::collections::{BTreeMap, BTreeSet};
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
    }

    fn script_raw(script: &Script) -> Vec<u8> {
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
            key.extend(script_raw(&self.type_));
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

    /// The chain of the tests, 14 live cells of 5 tokens under 3 pairs:
    ///
    /// - sUDT `s1`: lock 1 holds 100 and 50 in two cells, lock 2 holds 7;
    ///   `s2`: lock 1 holds 9;
    /// - xUDT `x1`: lock 3 holds 1,000 in four cells of 250, lock 4 a cell of
    ///   amount zero (a live cell and no holder), lock 5 an owner-mode cell
    ///   whose data is too short for an amount (a live cell and no holder);
    ///   `x0`: one cell of amount zero, so no token row;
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
    }

    #[derive(Clone, Default)]
    struct Explorer {
        tokens: BTreeMap<String, ExplorerToken>,
    }

    impl Explorer {
        /// What a correct explorer answers for the live cells `node`: a row
        /// for each token that holds an amount above zero; its supply and its
        /// holders the cells' amounts summed per lock (a lock that holds zero
        /// is no holder); its live cells every cell of the type script,
        /// whatever its data.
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
                if supply.is_zero() {
                    continue;
                }
                let mut holders: Vec<(String, TokenBalance)> = by_lock
                    .into_iter()
                    .filter(|(_, held)| !held.is_zero())
                    .collect();
                holders.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
                let script = cells[0].type_.clone();
                let standard = [SUDT, XUDT, COMPATIBLE]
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
            let has_more = start + page.len() < token.holders.len();
            let next_cursor = has_more.then(|| {
                let (lock, balance) = page.last().unwrap();
                format!("{balance}:{}", lock.trim_start_matches("0x"))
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
                "total": token.holders_count,
                "limit": limit,
                "hasMore": has_more,
                "nextCursor": next_cursor,
                "firstRank": start + 1,
                "totalSupply": token.total_supply,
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
            };
            let limit =
                usize::from_str_radix(params[2].as_str().unwrap().trim_start_matches("0x"), 16)
                    .unwrap();
            let after = params
                .get(3)
                .and_then(Value::as_str)
                .map(|cursor| hex::decode(cursor.trim_start_matches("0x")).unwrap());
            if exact && with_data {
                self.counters.cell_pages.fetch_add(1, Ordering::SeqCst);
            }
            let mut prefix = vec![0x60];
            prefix.extend(script_raw(&script));

            let mut keyed: Vec<(Vec<u8>, &FakeCell)> =
                self.node.iter().map(|cell| (cell.key(), cell)).collect();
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
    /// a token that holds no amount above zero needs no row. The result line
    /// says how many pairs, tokens, cells and holder rows were read, names
    /// each pair that holds no live cell, and the blocks of both sides.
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
            "1 token(s) whose live cells hold no amount above zero have no token row".to_string(),
            "node at block 100".to_string(),
            "explorer at block 100".to_string(),
        ] {
            assert!(detail.contains(&words), "no {words:?} in: {detail}");
        }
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
        assert!(counters.holder_pages.load(Ordering::SeqCst) > 4);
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

    /// A token whose live cells all hold amount zero may have a row (it held
    /// an amount once): the row then states supply zero, no holder, and its
    /// live cells.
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
}
