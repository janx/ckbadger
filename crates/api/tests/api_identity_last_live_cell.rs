//! Round 2 after the gate, lane A2, N1: two live readable cells of one
//! identity id. The ruling (the gate document's recommendation, accepted):
//! "取最后创建的那个 cell，即 token 已经在用的规则": for every standard whose ids
//! can have two live cells (`asset_history::several_live_cells_an_id`: the
//! m-NFT token, did:ckb, the `.bit Cell`, the `.bit` account) the live cell
//! an item answers is the one created last (by the chain's order: block,
//! transaction, output), as the store's token lookup answers it for the
//! token; a `.cell` name keeps its refusal.
//!
//! Each chain is synced by the live path a block a batch and by the bulk sync
//! to each block; at every block the item's detail and its collection's item
//! list are held to the chain and to the row the indexer wrote.

use crate::api_layout_pins::{
    hex32, lock_hash, node_block, plain, typed, Chain, DID_CKB_CODE_HASH, FUND, GENESIS_C,
    GENESIS_CELLBASE, SECONDARY_EPOCH_REWARD,
};
use crate::api_unreadable_protocol_cells::{
    class_data, class_id, token_data, token_id, type_script, BIT_CELL_ARGS, BIT_CELL_DATA,
};
use crate::common::*;
use ckbadger_indexer::rpc::{BlockResponseWithCycles, CellOutput, Script};
use ckbadger_indexer::sync::live_test_support::{restart, write_live_batch};
use ckbadger_store::types::IdentityStandard;

/// The holders: the first cell's, the second's, a third cell's.
const FIRST: u8 = 0x61;
const SECOND: u8 = 0x62;
const LAST: u8 = 0x63;

/// Every item cell holds this much.
const ITEM_CKB: u64 = 500;

/// The did:ckb item's id (its type args, 20 bytes).
const DID_ID: [u8; 20] = [0x4d; 20];
/// The `.bit` account's id (its AccountCell data names it).
const ACCOUNT_ID: [u8; 20] = [0x6a; 20];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Standard {
    DidCkb,
    BitCell,
    DotBit,
    /// The m-NFT token: the specification the identities' neighbour shapes
    /// are read against (round 3 after the gate, A3, item 2).
    MnftToken,
}

const STANDARDS: [Standard; 3] = [Standard::DidCkb, Standard::BitCell, Standard::DotBit];

impl Standard {
    fn identity(self) -> IdentityStandard {
        match self {
            Standard::DidCkb => IdentityStandard::DidCkb,
            Standard::BitCell => IdentityStandard::BitCell,
            Standard::DotBit => IdentityStandard::DotBit,
            Standard::MnftToken => unreachable!("the m-NFT token is no identity"),
        }
    }

    fn id_bytes(self) -> Vec<u8> {
        match self {
            Standard::DidCkb => DID_ID.to_vec(),
            Standard::BitCell => hex::decode(BIT_CELL_ARGS).unwrap(),
            Standard::DotBit => ACCOUNT_ID.to_vec(),
            Standard::MnftToken => token_id(),
        }
    }

    fn id(self) -> String {
        format!("0x{}", hex::encode(self.id_bytes()))
    }

    /// A readable cell of the item held by `owner`.
    fn cell(self, owner: u8) -> (CellOutput, String) {
        match self {
            Standard::DidCkb => typed(
                ITEM_CKB,
                owner,
                type_script(DID_CKB_CODE_HASH, &DID_ID),
                b"did",
            ),
            Standard::BitCell => typed(
                ITEM_CKB,
                owner,
                type_script(
                    ckbadger_indexer::parser::bit_cell::BIT_CELL_CODE_HASH_MAINNET,
                    &hex::decode(BIT_CELL_ARGS).unwrap(),
                ),
                &hex::decode(BIT_CELL_DATA).unwrap(),
            ),
            Standard::MnftToken => typed(
                ITEM_CKB,
                owner,
                type_script(
                    ckbadger_indexer::parser::mnft::MNFT_TOKEN_CODE_HASH,
                    &token_id(),
                ),
                &token_data(),
            ),
            Standard::DotBit => {
                // An AccountCell's data: the account hash (no witness: 32
                // bytes of 0x21), the id, no next id, an expiry.
                let mut data = vec![0x21; 32];
                data.extend_from_slice(&ACCOUNT_ID);
                data.extend_from_slice(&[0; 20]);
                data.extend_from_slice(&4_102_444_800u64.to_le_bytes());
                typed(
                    ITEM_CKB,
                    owner,
                    Script {
                        code_hash: ckbadger_indexer::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID
                            .to_string(),
                        hash_type: "type".to_string(),
                        args: "0x".to_string(),
                    },
                    &data,
                )
            }
        }
    }

    fn detail_path(self) -> String {
        let slug = match self {
            Standard::DidCkb => "did",
            Standard::BitCell => "bit-cell",
            Standard::DotBit => "dotbit",
            Standard::MnftToken => return format!("/assets/objects/items/{}", self.id()),
        };
        format!("/assets/identities/{slug}/items/{}", self.id())
    }

    fn list_path(self) -> String {
        format!("{}/items?limit=100", self.collection_path())
    }

    fn collection_path(self) -> String {
        let collection = match self {
            Standard::DidCkb => "did_ckb",
            Standard::BitCell => "bit-cell",
            Standard::DotBit => "dotbit",
            Standard::MnftToken => {
                return format!("/assets/objects/0x{}", hex::encode(class_id(0)))
            }
        };
        format!("/assets/identities/{collection}")
    }
}

/// One block of a chain: one transaction that spends the item cells
/// `spends` (each `(step, output index)`, steps from 1) and a genesis
/// funding cell of its own, and creates a cell of the item for each holder
/// of `creates`, then the change.
struct Step {
    spends: &'static [(u64, u32)],
    creates: &'static [u8],
}

fn step_tag(step: u64) -> u16 {
    0x0100 * step as u16 + 1
}

/// The transaction that creates the m-NFT token's class, in block 1 before
/// the token's first cell.
const CLASS_TAG: u16 = 0x00f1;

/// A cell of the chain: the step that created it, its output index, its
/// holder.
type Cell = (u64, u32, u8);

/// The chain of `steps`, one block each from block 1; step 2's change gives
/// up `salt` CKB more (its transaction hash, and so the by-id key order of
/// its cells against step 1's, moves with it).
fn chain_of(
    standard: Standard,
    steps: &[Step],
    salt: u64,
) -> (Chain, Vec<BlockResponseWithCycles>) {
    let mut c = Chain::default();
    let mut blocks = vec![c.block(0, 0, vec![])];
    for (n, step) in steps.iter().enumerate() {
        let number = n as u64 + 1;
        let mut inputs: Vec<_> = step
            .spends
            .iter()
            .map(|(spent, index)| c.input(step_tag(*spent), *index))
            .collect();
        inputs.push(c.input(GENESIS_CELLBASE, n as u32));
        let mut outputs: Vec<_> = step
            .creates
            .iter()
            .map(|owner| standard.cell(*owner))
            .collect();
        let mut txs = Vec::new();
        if number == 1 && standard == Standard::MnftToken {
            // The token's class, in its own transaction before the token.
            let funding = c.input(GENESIS_CELLBASE, 7);
            txs.push(c.tx(
                CLASS_TAG,
                vec![funding],
                vec![
                    typed(
                        ITEM_CKB,
                        FIRST,
                        type_script(
                            ckbadger_indexer::parser::mnft::MNFT_CLASS_CODE_HASH,
                            &class_id(0),
                        ),
                        &class_data("Class of a token with two cells"),
                    ),
                    plain(FUND - ITEM_CKB - 1, 0x27),
                ],
            ));
        }
        let spent = ITEM_CKB * step.spends.len() as u64;
        let created = ITEM_CKB * outputs.len() as u64;
        let given_up = if number == 2 { 1 + salt } else { 1 };
        outputs.push(plain(FUND + spent - created - given_up, 0x20 + n as u8));
        txs.push(c.tx(step_tag(number), inputs, outputs));
        blocks.push(c.block(number, 0, txs));
    }
    (c, blocks)
}

/// The chain of `steps` whose step 2 transaction hash sorts before step 1's
/// (`second_first`) or after it: the by-id key order of two cells of the id
/// made in those steps is then the creation order or its reverse.
fn ordered_chain(
    standard: Standard,
    steps: &[Step],
    second_first: bool,
) -> (Chain, Vec<BlockResponseWithCycles>) {
    for salt in 0..64 {
        let (chain, blocks) = chain_of(standard, steps, salt);
        if (chain.tx_hash(step_tag(2)) < chain.tx_hash(step_tag(1))) == second_first {
            return (chain, blocks);
        }
    }
    panic!("no salt under 64 orders step 2 before step 1: {second_first}");
}

/// The cells `steps` create, in creation order.
fn cells_of(steps: &[Step]) -> Vec<Cell> {
    steps
        .iter()
        .enumerate()
        .flat_map(|(n, step)| {
            step.creates
                .iter()
                .enumerate()
                .map(move |(index, owner)| (n as u64 + 1, index as u32, *owner))
        })
        .collect()
}

/// The block (from 1) that spends `cell`, up to `block`.
fn spent_at(steps: &[Step], cell: Cell, block: u64) -> Option<u64> {
    steps[..block as usize]
        .iter()
        .position(|step| step.spends.contains(&(cell.0, cell.1)))
        .map(|n| n as u64 + 1)
}

/// The item's cells live at `block`: created by then and not spent.
fn live_at(steps: &[Step], block: u64) -> Vec<Cell> {
    cells_of(steps)
        .into_iter()
        .filter(|cell| cell.0 <= block && spent_at(steps, *cell, block).is_none())
        .collect()
}

/// The token's rule for the row (re-sync round C, round 2, R1): one row an
/// id, its last event's. Live iff the last event is a creation (a
/// transaction spends before it creates, so a transfer leaves it live), and
/// then its cell is the cell created last.
fn row_model(steps: &[Step], block: u64) -> Option<Cell> {
    let cells: Vec<Cell> = cells_of(steps)
        .into_iter()
        .filter(|cell| cell.0 <= block)
        .collect();
    let last = *cells.last()?;
    let last_spent = cells
        .iter()
        .filter_map(|cell| spent_at(steps, *cell, block))
        .max();
    (last_spent.map(|b| (b, 0)) < Some((last.0, 1))).then_some(last)
}

/// One chain shape, named.
struct Shape {
    name: &'static str,
    steps: &'static [Step],
}

const SHAPES: &[Shape] = &[
    Shape {
        name: "A, B, A spent, B spent",
        steps: &[
            Step {
                spends: &[],
                creates: &[FIRST],
            },
            Step {
                spends: &[],
                creates: &[SECOND],
            },
            Step {
                spends: &[(1, 0)],
                creates: &[],
            },
            Step {
                spends: &[(2, 0)],
                creates: &[],
            },
        ],
    },
    Shape {
        name: "A, B, B spent, A spent",
        steps: &[
            Step {
                spends: &[],
                creates: &[FIRST],
            },
            Step {
                spends: &[],
                creates: &[SECOND],
            },
            Step {
                spends: &[(2, 0)],
                creates: &[],
            },
            Step {
                spends: &[(1, 0)],
                creates: &[],
            },
        ],
    },
    Shape {
        name: "A, B, A spent into C",
        steps: &[
            Step {
                spends: &[],
                creates: &[FIRST],
            },
            Step {
                spends: &[],
                creates: &[SECOND],
            },
            Step {
                spends: &[(1, 0)],
                creates: &[LAST],
            },
        ],
    },
    Shape {
        name: "A and B in one transaction, B spent, A spent",
        steps: &[
            Step {
                spends: &[],
                creates: &[FIRST, SECOND],
            },
            Step {
                spends: &[(1, 1)],
                creates: &[],
            },
            Step {
                spends: &[(1, 0)],
                creates: &[],
            },
        ],
    },
    Shape {
        name: "A, B, B spent into C",
        steps: &[
            Step {
                spends: &[],
                creates: &[FIRST],
            },
            Step {
                spends: &[],
                creates: &[SECOND],
            },
            Step {
                spends: &[(2, 0)],
                creates: &[LAST],
            },
        ],
    },
];

fn stores() -> (
    Arc<CkbadgerStore>,
    Arc<CkbadgerStore>,
    (tempfile::TempDir, tempfile::TempDir),
) {
    let domain_dir = tempfile::tempdir().unwrap();
    let append_dir = tempfile::tempdir().unwrap();
    let domain = Arc::new(CkbadgerStore::open_domain(domain_dir.path()).unwrap());
    let append = Arc::new(CkbadgerStore::open_append_only(append_dir.path()).unwrap());
    domain
        .set_genesis_baseline(&ckbadger_store::GenesisBaseline {
            total_issuance: GENESIS_C as i128,
            burnt: 0,
            virtual_occupied: 0,
        })
        .unwrap();
    domain
        .set_secondary_epoch_reward(SECONDARY_EPOCH_REWARD)
        .unwrap();
    (domain, append, (domain_dir, append_dir))
}

/// What the row the indexer wrote says of the item: live or not, its owner
/// (the holder byte whose lock hash it is).
fn row_of(domain: &CkbadgerStore, standard: Standard) -> Option<(bool, Option<u8>)> {
    domain
        .get_identity(standard.identity(), &standard.id_bytes())
        .unwrap()
        .map(|entry| {
            let owner = entry
                .owner_lock_hash
                .map(|hash| format!("0x{}", hex::encode(hash)));
            (
                entry.is_live,
                [FIRST, SECOND, LAST]
                    .into_iter()
                    .find(|holder| Some(lock_hash(*holder)) == owner),
            )
        })
}

/// What the item's detail and its collection's list row state of it: live or
/// not, and for a live item the cell (out point) and the owner beside it.
fn stated(
    item: &serde_json::Value,
) -> (
    bool,
    serde_json::Value,
    serde_json::Value,
    serde_json::Value,
) {
    (
        item["isLive"] == true,
        item["txHash"].clone(),
        item["outputIndex"].clone(),
        item["ownerLockHash"].clone(),
    )
}

/// What the store at `block` answers and holds of the item: the row the
/// indexer wrote is the token's rule ([`row_model`]), and the item's detail
/// and its list row state the row's state and, for a live row, the cell
/// created last, beside its holder (its lock is the row's owner). A row not
/// live states no cell, whatever cell of the id still lives.
async fn check_at(
    app: &axum::Router,
    domain: &CkbadgerStore,
    standard: Standard,
    steps: &[Step],
    chain: &Chain,
    block: u64,
    what: &str,
) -> Vec<String> {
    let mut wrong = Vec::new();
    let model = row_model(steps, block);
    let row = row_of(domain, standard);
    let row_expected = Some(match model {
        Some(cell) => (true, Some(cell.2)),
        None => (false, None),
    });
    if row != row_expected {
        wrong.push(format!(
            "{what}: the indexer's row is {row:?}, the token's rule {row_expected:?} \
             (live cells {:?})",
            live_at(steps, block)
        ));
    }
    let expected = match model {
        Some(cell) => (
            true,
            serde_json::json!(hex32(chain.tx_hash(step_tag(cell.0)))),
            serde_json::json!(cell.1),
            serde_json::json!(lock_hash(cell.2)),
        ),
        None => (
            false,
            serde_json::Value::Null,
            serde_json::Value::Null,
            serde_json::Value::Null,
        ),
    };
    // A row not live states its last owner (or none): only a live row's
    // owner is the cell's.
    let compare = |(live, tx, index, owner): (
        bool,
        serde_json::Value,
        serde_json::Value,
        serde_json::Value,
    )| {
        if live {
            (live, tx, index, owner)
        } else {
            (live, tx, index, serde_json::Value::Null)
        }
    };

    let path = standard.detail_path();
    let (status, detail) = get_json(app, &path).await;
    if status != StatusCode::OK {
        wrong.push(format!("{what}: {path}: {status} {detail}"));
    } else {
        if compare(stated(&detail)) != expected {
            wrong.push(format!(
                "{what}: the detail states {:?}, not {expected:?}",
                stated(&detail)
            ));
        }
    }

    let path = standard.list_path();
    let (status, list) = get_json(app, &path).await;
    if status != StatusCode::OK {
        wrong.push(format!("{what}: {path}: {status} {list}"));
    } else {
        let id = standard.id();
        let rows: Vec<_> = list["data"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .filter(|row| row["nftId"] == id.as_str())
                    .collect()
            })
            .unwrap_or_default();
        match rows.as_slice() {
            [row] => {
                let mut want = expected.clone();
                // A did:ckb list row states no cell (the list reads no out
                // point for did:ckb).
                if standard == Standard::DidCkb {
                    want.1 = serde_json::Value::Null;
                    want.2 = serde_json::Value::Null;
                }
                if compare(stated(row)) != want {
                    wrong.push(format!(
                        "{what}: the list row states {:?}, not {want:?}",
                        stated(row)
                    ));
                }
            }
            rows => wrong.push(format!(
                "{what}: {} list rows of the item: {list}",
                rows.len()
            )),
        }
    }
    wrong
}

/// `blocks` written by the live path a block a batch and by the bulk sync to
/// each block, [`check_at`] at every block from 1.
async fn check_chain(
    standard: Standard,
    steps: &[Step],
    (chain, blocks): &(Chain, Vec<BlockResponseWithCycles>),
    name: &str,
) -> Vec<String> {
    let node = seed_ckb_chain(&blocks.iter().map(node_block).collect::<Vec<_>>());
    let mut found = Vec::new();
    let (domain, append, _dirs) = stores();
    let indexer = restart(domain.clone(), append.clone(), "mainnet").unwrap();
    for (number, block) in blocks.iter().enumerate() {
        write_live_batch(&indexer, vec![block.clone()])
            .await
            .unwrap_or_else(|e| panic!("{name}: live block {number}: {e:#}"));
        if number == 0 {
            continue;
        }
        let app = create_router(test_config_with_ckb_db_path(
            domain.clone(),
            append.clone(),
            node.path.clone(),
            Some(node.cleanup.clone()),
        ))
        .await;
        found.extend(
            check_at(
                &app,
                &domain,
                standard,
                steps,
                chain,
                number as u64,
                &format!("{name}, live, block {number}"),
            )
            .await,
        );
    }
    drop(indexer);
    for number in 1..blocks.len() {
        let (bulk_domain, bulk_append, _bulk_dirs) = stores();
        ckbadger_indexer::sync::bulk_build_node_blocks_into_stores_for_test(
            &bulk_domain,
            &bulk_append,
            &blocks[..=number],
        )
        .unwrap_or_else(|e| panic!("{name}: bulk build to {number}: {e:#}"));
        let app = create_router(test_config_with_ckb_db_path(
            bulk_domain.clone(),
            bulk_append,
            node.path.clone(),
            Some(node.cleanup.clone()),
        ))
        .await;
        found.extend(
            check_at(
                &app,
                &bulk_domain,
                standard,
                steps,
                chain,
                number as u64,
                &format!("{name}, bulk to {number}"),
            )
            .await,
        );
    }
    found
}

/// The ruling of N1, for every identity standard whose ids can have two live
/// cells and every shape above, each in both by-id key orders (the later
/// cell's transaction hash before the earlier one's, and after it): at every
/// block, over the live path a block a batch and the bulk sync to that block,
/// the indexer's row is the token's rule, and the item's detail and its
/// collection's list row answer (no 500: a `.bit Cell` with two live cells
/// answered "item has multiple live outpoints"), stating the row's state and,
/// for a live row, the cell created last beside its holder (a `.bit`
/// account's answered the first live cell in key order, a did:ckb item's the
/// first created). Where the row is not live while a cell of the id still
/// lives (after any consume, the token's rule since re-sync round C, round 2,
/// R1: "A, B, A spent" at block 3 leaves B, the cell created last, live; "A,
/// B, B spent" leaves A), the answer states no cell, as the row does.
#[tokio::test]
async fn an_identitys_live_cell_is_the_one_created_last_at_every_block() {
    let mut wrong = Vec::new();
    for standard in STANDARDS {
        for shape in SHAPES {
            for second_first in [false, true] {
                let chain = ordered_chain(standard, shape.steps, second_first);
                wrong.extend(
                    check_chain(
                        standard,
                        shape.steps,
                        &chain,
                        &format!(
                            "{standard:?}, {} (step 2's hash first: {second_first})",
                            shape.name
                        ),
                    )
                    .await,
                );
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// ---------------------------------------------------------------------------
// Round 3 after the gate, lane A3, item 2: N1's neighbour shapes, read by the
// token's rule
// ---------------------------------------------------------------------------

/// The shapes N1 left as neighbours: one address holding two cells of one
/// id, one transaction creating two, one transaction consuming two (into a
/// cell of a third holder, and into one of the first cell's holder).
const NEIGHBOUR_SHAPES: &[Shape] = &[
    Shape {
        name: "A and B held by one address",
        steps: &[
            Step {
                spends: &[],
                creates: &[FIRST],
            },
            Step {
                spends: &[],
                creates: &[FIRST],
            },
        ],
    },
    Shape {
        name: "A and B in one transaction",
        steps: &[Step {
            spends: &[],
            creates: &[FIRST, SECOND],
        }],
    },
    Shape {
        name: "A and B spent in one transaction into C of another holder",
        steps: &[
            Step {
                spends: &[],
                creates: &[FIRST],
            },
            Step {
                spends: &[],
                creates: &[SECOND],
            },
            Step {
                spends: &[(1, 0), (2, 0)],
                creates: &[LAST],
            },
        ],
    },
    Shape {
        name: "A and B spent in one transaction into C of A's holder",
        steps: &[
            Step {
                spends: &[],
                creates: &[FIRST],
            },
            Step {
                spends: &[],
                creates: &[SECOND],
            },
            Step {
                spends: &[(1, 0), (2, 0)],
                creates: &[FIRST],
            },
        ],
    },
];

/// `blocks` synced by the bulk sync and, apart, by the live path a block a
/// batch: the API over each store at the chain's end.
/// The node database the routes read, kept as long as the stores.
struct SyncedAtTheEnd {
    apps: Vec<(
        &'static str,
        axum::Router,
        (tempfile::TempDir, tempfile::TempDir),
    )>,
    _node: TestCkbChain,
}

async fn synced_at_the_end(blocks: &[BlockResponseWithCycles], name: &str) -> SyncedAtTheEnd {
    let mut apps = Vec::new();
    let node = seed_ckb_chain(&blocks.iter().map(node_block).collect::<Vec<_>>());
    let (bulk_domain, bulk_append, bulk_dirs) = stores();
    ckbadger_indexer::sync::bulk_build_node_blocks_into_stores_for_test(
        &bulk_domain,
        &bulk_append,
        blocks,
    )
    .unwrap_or_else(|e| panic!("{name}: the bulk sync: {e:#}"));
    let (live_domain, live_append, live_dirs) = stores();
    let indexer = restart(live_domain.clone(), live_append.clone(), "mainnet").unwrap();
    for (number, block) in blocks.iter().enumerate() {
        write_live_batch(&indexer, vec![block.clone()])
            .await
            .unwrap_or_else(|e| panic!("{name}: live block {number}: {e:#}"));
    }
    drop(indexer);
    for (path, domain, append, dirs) in [
        ("bulk", bulk_domain, bulk_append, bulk_dirs),
        ("live", live_domain, live_append, live_dirs),
    ] {
        let app = create_router(test_config_with_ckb_db_path(
            domain,
            append,
            node.path.clone(),
            Some(node.cleanup.clone()),
        ))
        .await;
        apps.push((path, app, dirs));
    }
    SyncedAtTheEnd { apps, _node: node }
}

/// When `cell`'s holder has held the item since, by the token's rule for
/// cells and the owner's ruling (2026-12-06: the earlier) for a cell made
/// from several: the earliest start among the cells of its own holder its
/// creating transaction consumed, each by this same rule; with none of them,
/// its own creation. Another holder's consumed cell does not enter.
fn held_since(steps: &[Step], cell: Cell) -> u64 {
    let cells = cells_of(steps);
    steps[cell.0 as usize - 1]
        .spends
        .iter()
        .filter_map(|spent| {
            cells
                .iter()
                .find(|c| (c.0, c.1) == *spent && c.2 == cell.2)
                .copied()
        })
        .map(|consumed| held_since(steps, consumed))
        .fold(cell.0, u64::min)
}

/// What one synced store answers for the item of `standard` after `shape`:
/// every route of the item, its collection and its holders, with the facts
/// the token's rule fixes: what did not answer, or answered otherwise.
async fn neighbour_answers(
    app: &axum::Router,
    standard: Standard,
    shape: &Shape,
    chain: &Chain,
    what: &str,
) -> Vec<String> {
    let mut wrong = Vec::new();
    let mut paths = vec![
        standard.detail_path(),
        format!("{}/activities", standard.detail_path()),
        format!("{}/activity-feed", standard.detail_path()),
        format!("{}/cell-versions", standard.detail_path()),
        standard.list_path(),
        standard.collection_path(),
        format!("{}/activities", standard.collection_path()),
    ];
    for holder in [FIRST, SECOND, LAST] {
        paths.push(format!("/addresses/{}/cells", lock_hash(holder)));
        paths.push(format!("/addresses/{}/holdings", lock_hash(holder)));
    }
    for path in &paths {
        let (status, json) = get_json(app, path).await;
        if status != StatusCode::OK {
            wrong.push(format!("{what}: {path}: {status} {json}"));
        }
    }

    // One address's holdings count each id once (rule M): the holder of A
    // and B holds one item.
    let last = shape.steps.len() as u64;
    let class = if standard == Standard::MnftToken {
        "object"
    } else {
        "identity"
    };
    for holder in [FIRST, SECOND, LAST] {
        let holds = live_at(shape.steps, last)
            .iter()
            .any(|cell| cell.2 == holder);
        let (status, json) =
            get_json(app, &format!("/addresses/{}/holdings", lock_hash(holder))).await;
        if status == StatusCode::OK && json["holdings"][class] != i64::from(holds) {
            wrong.push(format!(
                "{what}: holder 0x{holder:02x} holds {} items of the {class} class, not {}: {}",
                json["holdings"][class],
                i64::from(holds),
                json["holdings"]
            ));
        }
    }

    // The item's feed lists each of its transactions once.
    let (status, feed) = get_json(
        app,
        &format!("{}/activities?limit=100", standard.detail_path()),
    )
    .await;
    if status == StatusCode::OK {
        let rows = feed["data"].as_array().cloned().unwrap_or_default();
        let mut hashes: Vec<String> = rows
            .iter()
            .map(|row| row["txHash"].as_str().unwrap_or_default().to_string())
            .collect();
        hashes.sort();
        hashes.dedup();
        if hashes.len() != rows.len() || rows.len() != shape.steps.len() {
            wrong.push(format!(
                "{what}: the item feed lists {} rows of {} transactions, the chain {}: {feed}",
                rows.len(),
                hashes.len(),
                shape.steps.len()
            ));
        }
    }

    // An identity cell's held-since history (identities only: a token cell
    // has none) follows its creating transaction's consumed cell of its own
    // holder: none, then it is held since its own creation.
    if standard != Standard::MnftToken {
        for cell in live_at(shape.steps, last) {
            let since = held_since(shape.steps, cell);
            let (status, cells) = get_json(
                app,
                &format!("/addresses/{}/cells?limit=100", lock_hash(cell.2)),
            )
            .await;
            if status != StatusCode::OK {
                continue;
            }
            let tx = hex32(chain.tx_hash(step_tag(cell.0)));
            let row = cells["data"].as_array().and_then(|rows| {
                rows.iter()
                    .find(|row| row["txHash"] == tx.as_str() && row["outputIndex"] == cell.1)
            });
            match row {
                Some(row) if row["heldSinceBlock"] == since => {}
                _ => wrong.push(format!(
                    "{what}: cell {cell:?} is held since {:?}, not {since}",
                    row.map(|row| row["heldSinceBlock"].clone())
                )),
            }
        }
    }
    wrong
}

/// Round 3 after the gate, A3, item 2 (the owner: "2 按你的建议"): N1's
/// neighbour shapes answer by the token's rule, from the one list
/// `several_live_cells_an_id`. Each shape is synced for the m-NFT token (the
/// specification: every route of it answers) and for did:ckb, the `.bit
/// Cell` and the `.bit` account, on both sync paths, and each answers as the
/// token does: one address holding two cells of one id holds one item; a
/// transaction creating two cells of one id, or consuming two, is one row of
/// the item's feed; a cell created by a transaction that consumed two cells
/// of its id is held since its own creation, or since the consumed cell of
/// its own holder.
#[tokio::test]
async fn the_neighbour_shapes_answer_as_the_token_does() {
    let mut wrong = Vec::new();
    for shape in NEIGHBOUR_SHAPES {
        for standard in [
            Standard::MnftToken,
            Standard::DidCkb,
            Standard::BitCell,
            Standard::DotBit,
        ] {
            let name = format!("{standard:?}, {}", shape.name);
            let (chain, blocks) = chain_of(standard, shape.steps, 0);
            let synced = synced_at_the_end(&blocks, &name).await;
            for (path, app, _dirs) in &synced.apps {
                wrong.extend(
                    neighbour_answers(app, standard, shape, &chain, &format!("{name}, {path}"))
                        .await,
                );
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The owner's ruling on round 3's question (2026-12-06, "2 按你的建议": the
/// earlier, "我建议算较早的，因为持有人一直没变"): a cell made by a transaction
/// that consumes several cells of its id held by its own holder is held
/// since the earliest start among them, each by the same rule. Shapes: two
/// cells of one holder from blocks 1 and 2 merged (the inputs in creation
/// order, and reversed); three; another holder's cell from an earlier block
/// beside them (it does not enter); a chain of two such transactions. Each
/// synced for the m-NFT token (every route answers) and for did:ckb, the
/// `.bit Cell` and the `.bit` account on both sync paths: every route
/// answers, and each live cell's `heldSinceBlock` is the rule's.
#[tokio::test]
async fn a_cell_from_cells_of_its_own_holder_is_held_since_the_earliest() {
    let shapes: &[Shape] = &[
        Shape {
            name: "A (1) and B (2) of one holder into C",
            steps: &[
                Step {
                    spends: &[],
                    creates: &[FIRST],
                },
                Step {
                    spends: &[],
                    creates: &[FIRST],
                },
                Step {
                    spends: &[(1, 0), (2, 0)],
                    creates: &[FIRST],
                },
            ],
        },
        Shape {
            name: "B (2) and A (1) of one holder into C, inputs reversed",
            steps: &[
                Step {
                    spends: &[],
                    creates: &[FIRST],
                },
                Step {
                    spends: &[],
                    creates: &[FIRST],
                },
                Step {
                    spends: &[(2, 0), (1, 0)],
                    creates: &[FIRST],
                },
            ],
        },
        Shape {
            name: "three cells of one holder into C",
            steps: &[
                Step {
                    spends: &[],
                    creates: &[FIRST],
                },
                Step {
                    spends: &[],
                    creates: &[FIRST],
                },
                Step {
                    spends: &[],
                    creates: &[FIRST],
                },
                Step {
                    spends: &[(3, 0), (1, 0), (2, 0)],
                    creates: &[FIRST],
                },
            ],
        },
        Shape {
            name: "another holder's earlier cell beside two of the holder's",
            steps: &[
                Step {
                    spends: &[],
                    creates: &[SECOND],
                },
                Step {
                    spends: &[],
                    creates: &[FIRST],
                },
                Step {
                    spends: &[],
                    creates: &[FIRST],
                },
                Step {
                    spends: &[(1, 0), (2, 0), (3, 0)],
                    creates: &[FIRST],
                },
            ],
        },
        Shape {
            name: "a chain of two such transactions",
            steps: &[
                Step {
                    spends: &[],
                    creates: &[FIRST],
                },
                Step {
                    spends: &[],
                    creates: &[FIRST],
                },
                Step {
                    spends: &[(1, 0), (2, 0)],
                    creates: &[FIRST],
                },
                Step {
                    spends: &[],
                    creates: &[FIRST],
                },
                Step {
                    spends: &[(3, 0), (4, 0)],
                    creates: &[FIRST],
                },
            ],
        },
    ];
    let mut wrong = Vec::new();
    for shape in shapes {
        for standard in [
            Standard::MnftToken,
            Standard::DidCkb,
            Standard::BitCell,
            Standard::DotBit,
        ] {
            let name = format!("{standard:?}, {}", shape.name);
            let (chain, blocks) = chain_of(standard, shape.steps, 0);
            let synced = synced_at_the_end(&blocks, &name).await;
            for (path, app, _dirs) in &synced.apps {
                wrong.extend(
                    neighbour_answers(app, standard, shape, &chain, &format!("{name}, {path}"))
                        .await,
                );
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
