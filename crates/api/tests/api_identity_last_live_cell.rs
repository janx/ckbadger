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
use crate::api_unreadable_protocol_cells::{type_script, BIT_CELL_ARGS, BIT_CELL_DATA};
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
}

const STANDARDS: [Standard; 3] = [Standard::DidCkb, Standard::BitCell, Standard::DotBit];

impl Standard {
    fn identity(self) -> IdentityStandard {
        match self {
            Standard::DidCkb => IdentityStandard::DidCkb,
            Standard::BitCell => IdentityStandard::BitCell,
            Standard::DotBit => IdentityStandard::DotBit,
        }
    }

    fn id_bytes(self) -> Vec<u8> {
        match self {
            Standard::DidCkb => DID_ID.to_vec(),
            Standard::BitCell => hex::decode(BIT_CELL_ARGS).unwrap(),
            Standard::DotBit => ACCOUNT_ID.to_vec(),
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
        };
        format!("/assets/identities/{slug}/items/{}", self.id())
    }

    fn list_path(self) -> String {
        let collection = match self {
            Standard::DidCkb => "did_ckb",
            Standard::BitCell => "bit-cell",
            Standard::DotBit => "dotbit",
        };
        format!("/assets/identities/{collection}/items?limit=100")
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
        let spent = ITEM_CKB * step.spends.len() as u64;
        let created = ITEM_CKB * outputs.len() as u64;
        let given_up = if number == 2 { 1 + salt } else { 1 };
        outputs.push(plain(FUND + spent - created - given_up, 0x20 + n as u8));
        let tx = c.tx(step_tag(number), inputs, outputs);
        blocks.push(c.block(number, 0, vec![tx]));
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
