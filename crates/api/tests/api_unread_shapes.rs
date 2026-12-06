//! Lane "protocol drift", U, third dispatch: the item feeds read what the
//! indexer recorded for the shapes Lane T's third dispatch and Lane S made
//! both sync paths write.
//!
//! Every shape is built twice, for an m-NFT token and for a `.bit Cell` (two
//! protocols whose items neither sync path stops on after Lane S), and synced
//! on both paths: the bulk sync over the whole chain, and the live path block
//! by block. On each store the item's feed (`…/activities`) and the
//! `itemContext` of its activity feed are held, transaction by transaction,
//! to the activity rows the indexer wrote: the collection's recorded action
//! for the transaction (`…/activities` of the collection: the stored rows),
//! and the item's deltas in the transaction's activity row (who gave the item
//! up, who received it). A feed `unread` is a transaction the indexer
//! recorded no collection action and no item delta for; any other word is the
//! collection action it recorded.
//!
//! Holders: [`FIRST`] holds the item's first readable cell (A), [`SECOND`] a
//! second readable cell of it (B: two live cells of one id, which only the
//! protocols' contracts forbid), [`LAST`] the readable cell a shape ends
//! with, [`STRAY`] an unreadable cell under the item's type script that no
//! freeze made.

use crate::api_layout_pins::{
    lock_hash, node_block, plain, typed, Chain, FUND, GENESIS_C, GENESIS_CELLBASE,
    SECONDARY_EPOCH_REWARD,
};
use crate::api_unreadable_protocol_cells::{
    class_data, class_id, dotcell_name_cell, ok_json, records_witness, token_data, token_id,
    tx_with_witnesses, type_script, BIT_CELL_ARGS, BIT_CELL_DATA,
};
use crate::common::*;
use ckbadger_indexer::rpc::{BlockResponseWithCycles, CellOutput, Script};
use ckbadger_indexer::sync::live_test_support::{restart, write_live_batch};

const FIRST: u8 = 0x61;
const SECOND: u8 = 0x62;
const LAST: u8 = 0x63;
const STRAY: u8 = 0x64;

/// Every cell of an item, and every unreadable cell under its type script,
/// holds this much.
const ITEM_CKB: u64 = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item {
    MnftToken,
    BitCell,
}

const ITEMS: [Item; 2] = [Item::MnftToken, Item::BitCell];

impl Item {
    fn type_script(self) -> Script {
        match self {
            Item::MnftToken => type_script(
                ckbadger_indexer::parser::mnft::MNFT_TOKEN_CODE_HASH,
                &token_id(),
            ),
            Item::BitCell => type_script(
                ckbadger_indexer::parser::bit_cell::BIT_CELL_CODE_HASH_MAINNET,
                &hex::decode(BIT_CELL_ARGS).unwrap(),
            ),
        }
    }

    /// A readable cell of the item held by `owner`.
    fn readable(self, owner: u8) -> (CellOutput, String) {
        let data = match self {
            Item::MnftToken => token_data(),
            Item::BitCell => hex::decode(BIT_CELL_DATA).unwrap(),
        };
        typed(ITEM_CKB, owner, self.type_script(), &data)
    }

    /// A cell under the item's type script that its protocol's read refuses
    /// (an m-NFT token's data too short, a `.bit Cell`'s data that names no
    /// account), held by `owner`.
    fn unreadable(self, owner: u8) -> (CellOutput, String) {
        let data: &[u8] = match self {
            Item::MnftToken => &[0x01],
            Item::BitCell => &[1, 2, 3],
        };
        typed(ITEM_CKB, owner, self.type_script(), data)
    }

    fn id(self) -> String {
        match self {
            Item::MnftToken => format!("0x{}", hex::encode(token_id())),
            Item::BitCell => format!("0x{BIT_CELL_ARGS}"),
        }
    }

    fn id_bytes(self) -> Vec<u8> {
        hex::decode(&self.id()[2..]).unwrap()
    }

    /// The item's own routes.
    fn item_path(self) -> String {
        match self {
            Item::MnftToken => format!("/assets/objects/items/{}", self.id()),
            Item::BitCell => format!("/assets/identities/bit-cell/items/{}", self.id()),
        }
    }

    /// The item's collection's routes.
    fn collection_path(self) -> String {
        match self {
            Item::MnftToken => format!("/assets/objects/0x{}", hex::encode(class_id(0))),
            Item::BitCell => "/assets/identities/bit-cell".to_string(),
        }
    }
}

/// One output of a step: a readable cell of the item, or a cell under its
/// type script that the read refuses, each with its holder.
#[derive(Clone, Copy, Debug)]
enum Out {
    Readable(u8),
    Unreadable(u8),
}

/// One block of a shape: one transaction that spends the item cells
/// `spends` (each `(step, output index)`, steps from 1), one genesis funding
/// cell of its own, and creates `outputs`, then the change. An m-NFT token's
/// block 1 holds, before it, a transaction that creates the token's class.
struct Step {
    spends: &'static [(u64, u32)],
    outputs: &'static [Out],
}

fn step_tag(step: u64) -> u16 {
    0x0100 * step as u16 + 1
}

/// The transaction that creates an m-NFT token's class, in block 1 before
/// the token's first cell.
const CLASS_TAG: u16 = 0x00f1;

/// The chain of `steps`, one block each from block 1.
fn chain_of(item: Item, steps: &[Step]) -> (Chain, Vec<BlockResponseWithCycles>) {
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
            .outputs
            .iter()
            .map(|out| match out {
                Out::Readable(owner) => item.readable(*owner),
                Out::Unreadable(owner) => item.unreadable(*owner),
            })
            .collect();
        let mut txs = Vec::new();
        if number == 1 && item == Item::MnftToken {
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
        outputs.push(plain(FUND + spent - created - 1, 0x20 + n as u8));
        txs.push(c.tx(step_tag(number), inputs, outputs));
        blocks.push(c.block(number, 0, txs));
    }
    (c, blocks)
}

/// A store synced from `blocks` by one path, and the API over it.
struct Synced {
    app: axum::Router,
    domain: Arc<CkbadgerStore>,
    path: &'static str,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
}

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

/// `blocks` synced by the bulk sync (the whole chain) and by the live path
/// (block by block), each with the API over it and the node database.
async fn both_paths(blocks: &[BlockResponseWithCycles], node: &TestCkbChain) -> Vec<Synced> {
    let (bulk_domain, bulk_append, bulk_dirs) = stores();
    ckbadger_indexer::sync::bulk_build_node_blocks_into_stores_for_test(
        &bulk_domain,
        &bulk_append,
        blocks,
    )
    .unwrap_or_else(|e| panic!("the bulk sync: {e:#}"));
    let (live_domain, live_append, live_dirs) = stores();
    let indexer = restart(live_domain.clone(), live_append.clone(), "mainnet").unwrap();
    for (number, block) in blocks.iter().enumerate() {
        write_live_batch(&indexer, vec![block.clone()])
            .await
            .unwrap_or_else(|e| panic!("the live path, block {number}: {e:#}"));
    }
    drop(indexer);
    let mut synced = Vec::new();
    for (path, domain, append, dirs) in [
        ("bulk", bulk_domain, bulk_append, bulk_dirs),
        ("live", live_domain, live_append, live_dirs),
    ] {
        let app = create_router(test_config_with_ckb_db_path(
            domain.clone(),
            append,
            node.path.clone(),
            Some(node.cleanup.clone()),
        ))
        .await;
        synced.push(Synced {
            app,
            domain,
            path,
            _dirs: dirs,
        });
    }
    synced
}

fn node_of(blocks: &[BlockResponseWithCycles]) -> TestCkbChain {
    seed_ckb_chain(&blocks.iter().map(node_block).collect::<Vec<_>>())
}

/// One item delta of an activity row: the holder's lock hash and whether it
/// gave the item up.
type Delta = (String, bool);

fn gives(owner: u8) -> Delta {
    (lock_hash(owner), true)
}

fn gets(owner: u8) -> Delta {
    (lock_hash(owner), false)
}

/// What the indexer recorded for the item in block `number`'s transaction:
/// the collection actions its stored collection row lists (none: no row),
/// and the item's deltas in the transaction's activity row, sorted.
async fn recorded(
    synced: &Synced,
    chain: &Chain,
    item: Item,
    number: u64,
) -> (Vec<String>, Vec<Delta>) {
    let hash = chain.tx_hash(step_tag(number));
    let rows = ok_json(
        &synced.app,
        &format!("{}/activities?limit=100", item.collection_path()),
        None,
    )
    .await;
    let actions: Vec<String> = rows["data"]
        .as_array()
        .unwrap_or_else(|| panic!("{}: collection rows: {rows}", synced.path))
        .iter()
        .filter(|row| row["txHash"] == format!("0x{}", hex::encode(hash)).as_str())
        .flat_map(|row| {
            row["actions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|action| action.as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        })
        .collect();
    let (block, tx_index) = synced
        .domain
        .get_tx_location(&hash)
        .unwrap()
        .unwrap_or_else(|| panic!("{}: block {number}'s transaction", synced.path));
    let id = item.id_bytes();
    let mut deltas: Vec<Delta> = synced
        .domain
        .get_tx_actions(block, tx_index, &hash)
        .unwrap()
        .unwrap_or_else(|| panic!("{}: block {number}'s activity row", synced.path))
        .participants
        .iter()
        .flat_map(|participant| {
            participant
                .item_deltas
                .iter()
                .filter(|delta| delta.item_id == id)
                .map(|delta| {
                    (
                        format!("0x{}", hex::encode(participant.id.as_bytes())),
                        delta.negative,
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect();
    deltas.sort();
    (actions, deltas)
}

/// The item's feed, newest first: each transaction's block and action.
async fn feed(synced: &Synced, item: Item) -> Vec<(u64, String)> {
    let feed = ok_json(
        &synced.app,
        &format!("{}/activities?limit=100", item.item_path()),
        None,
    )
    .await;
    feed["data"]
        .as_array()
        .unwrap_or_else(|| panic!("{}: feed: {feed}", synced.path))
        .iter()
        .map(|row| {
            (
                row["blockNumber"].as_u64().unwrap(),
                row["actions"][0].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

/// The `itemContext.action` of each block's row of the item's activity feed.
async fn item_contexts(synced: &Synced, item: Item) -> Vec<(u64, String)> {
    let feed = ok_json(
        &synced.app,
        &format!("{}/activity-feed?limit=50", item.item_path()),
        None,
    )
    .await;
    let mut contexts: Vec<(u64, String)> = feed["data"]
        .as_array()
        .unwrap_or_else(|| panic!("{}: activity feed: {feed}", synced.path))
        .iter()
        .map(|row| {
            (
                row["blockNumber"].as_u64().unwrap(),
                row["itemContext"]["action"]
                    .as_str()
                    .unwrap_or_else(|| panic!("{}: row without itemContext: {row}", synced.path))
                    .to_string(),
            )
        })
        .collect();
    contexts.dedup();
    contexts
}

/// An expected feed word that is whatever the indexer recorded (the second
/// readable cell of a live item: the token's classifier and the `.bit
/// Cell`'s identity action decide it, and this file does not restate them);
/// the comparison with the recorded row still holds it.
const RECORDED: &str = "*";

/// The feed of `item` on both paths is `expected` (newest first; a
/// [`RECORDED`] word is not pinned), its activity feed's `itemContext` says
/// the same of every block, and every row is what the indexer recorded:
/// `unread` where it recorded no collection action and no item delta, else
/// the one collection action it recorded. `deltas` pins the item deltas of
/// the blocks that name them.
async fn assert_feed_is_what_the_indexer_recorded(
    chain: &Chain,
    blocks: &[BlockResponseWithCycles],
    item: Item,
    expected: &[(u64, &str)],
    deltas: &[(u64, Vec<Delta>)],
) {
    let node = node_of(blocks);
    for synced in both_paths(blocks, &node).await {
        let what = format!("{item:?}, {}", synced.path);
        let words = feed(&synced, item).await;
        let pins = |words: &[(u64, String)]| -> Vec<(u64, String)> {
            words
                .iter()
                .zip(expected)
                .map(|((block, word), (_, pinned))| {
                    let word = if *pinned == RECORDED { RECORDED } else { word };
                    (*block, word.to_string())
                })
                .collect()
        };
        let expected_words: Vec<(u64, String)> = expected
            .iter()
            .map(|(block, action)| (*block, action.to_string()))
            .collect();
        assert_eq!(words.len(), expected.len(), "{what}: the feed {words:?}");
        assert_eq!(pins(&words), expected_words, "{what}: the feed {words:?}");
        assert_eq!(
            item_contexts(&synced, item).await,
            words,
            "{what}: the activity feed's itemContext"
        );
        for (block, action) in &words {
            let (actions, item_deltas) = recorded(&synced, chain, item, *block).await;
            if action == "unread" {
                assert!(
                    actions.is_empty() && item_deltas.is_empty(),
                    "{what}: block {block} reads `unread`, the indexer recorded {actions:?} \
                     {item_deltas:?}"
                );
            } else {
                assert_eq!(
                    actions,
                    vec![action.clone()],
                    "{what}: block {block}: the feed's word and the collection row's"
                );
            }
            if let Some((_, pinned)) = deltas.iter().find(|(at, _)| at == block) {
                let mut pinned = pinned.clone();
                pinned.sort();
                assert_eq!(item_deltas, pinned, "{what}: block {block}'s item deltas");
            }
        }
    }
}

/// Lane T, third dispatch: a frozen item whose unreadable cell is spent
/// beside a readable cell of the same item reads nothing back (the readable
/// cell's consume is the transaction's consumed side). Blocks: 1 A, 2 B, 3 A
/// spent into a cell the read refuses (frozen), 4 B and that cell spent into
/// the item for [`LAST`].
#[tokio::test]
async fn a_frozen_item_spent_beside_a_readable_cell_of_it_is_read_as_recorded() {
    for item in ITEMS {
        let (chain, blocks) = chain_of(
            item,
            &[
                Step {
                    spends: &[],
                    outputs: &[Out::Readable(FIRST)],
                },
                Step {
                    spends: &[],
                    outputs: &[Out::Readable(SECOND)],
                },
                Step {
                    spends: &[(1, 0)],
                    outputs: &[Out::Unreadable(FIRST)],
                },
                Step {
                    spends: &[(2, 0), (3, 0)],
                    outputs: &[Out::Readable(LAST)],
                },
            ],
        );
        assert_feed_is_what_the_indexer_recorded(
            &chain,
            &blocks,
            item,
            &[(4, "transfer"), (3, "unread"), (2, RECORDED), (1, "mint")],
            &[(4, vec![gives(SECOND), gets(LAST)])],
        )
        .await;
    }
}

/// Lane S, family 1: two live cells of one item, each spent; the second
/// consume leaves the row as the first left it, and each spent cell is the
/// cell's own burn. Blocks: 1 A, 2 B, 3 A spent, 4 B spent.
#[tokio::test]
async fn two_live_cells_of_one_item_each_spent_are_read_as_recorded() {
    for item in ITEMS {
        let (chain, blocks) = chain_of(
            item,
            &[
                Step {
                    spends: &[],
                    outputs: &[Out::Readable(FIRST)],
                },
                Step {
                    spends: &[],
                    outputs: &[Out::Readable(SECOND)],
                },
                Step {
                    spends: &[(1, 0)],
                    outputs: &[],
                },
                Step {
                    spends: &[(2, 0)],
                    outputs: &[],
                },
            ],
        );
        assert_feed_is_what_the_indexer_recorded(
            &chain,
            &blocks,
            item,
            &[(4, "burn"), (3, "burn"), (2, RECORDED), (1, "mint")],
            &[(3, vec![gives(FIRST)]), (4, vec![gives(SECOND)])],
        )
        .await;
    }
}

/// Lane S, frozen item 3: an item frozen again while frozen (its second live
/// cell spent into a cell the read refuses) is one unread item with the
/// first freeze's mark, and a later transaction that spends the FIRST
/// freeze's unreadable cell into the item reads it back with its consumed
/// side (the way-back rule asks for an unreadable input under the item's type
/// script, any of them). Blocks: 1 A, 2 B, 3 A frozen, 4 B frozen, 5 the
/// first frozen cell spent into the item for [`LAST`].
#[tokio::test]
async fn an_item_frozen_again_while_frozen_is_read_as_recorded() {
    for item in ITEMS {
        let steps = [
            Step {
                spends: &[],
                outputs: &[Out::Readable(FIRST)],
            },
            Step {
                spends: &[],
                outputs: &[Out::Readable(SECOND)],
            },
            Step {
                spends: &[(1, 0)],
                outputs: &[Out::Unreadable(FIRST)],
            },
            Step {
                spends: &[(2, 0)],
                outputs: &[Out::Unreadable(SECOND)],
            },
            Step {
                spends: &[(3, 0)],
                outputs: &[Out::Readable(LAST)],
            },
        ];
        // Frozen twice, before the way back: one mark, the first freeze's.
        let (chain, blocks) = chain_of(item, &steps[..4]);
        let node = node_of(&blocks);
        for synced in both_paths(&blocks, &node).await {
            let what = format!("{item:?}, {}", synced.path);
            let detail = ok_json(&synced.app, &item.item_path(), None).await;
            assert_eq!(detail["unread"]["blockNumber"], 3, "{what}: {detail}");
            assert_eq!(
                detail["unread"]["txHash"],
                format!("0x{}", hex::encode(chain.tx_hash(step_tag(3)))).as_str(),
                "{what}: {detail}"
            );
            let collection = ok_json(&synced.app, &item.collection_path(), None).await;
            assert_eq!(collection["unreadCount"], 1, "{what}: {collection}");
            let words = feed(&synced, item).await;
            assert_eq!(
                words
                    .iter()
                    .filter(|(block, _)| *block != 2)
                    .cloned()
                    .collect::<Vec<_>>(),
                vec![
                    (4, "unread".to_string()),
                    (3, "unread".to_string()),
                    (1, "mint".to_string())
                ],
                "{what}: {words:?}"
            );
        }
        let (chain, blocks) = chain_of(item, &steps);
        assert_feed_is_what_the_indexer_recorded(
            &chain,
            &blocks,
            item,
            &[
                (5, "transfer"),
                (4, "unread"),
                (3, "unread"),
                (2, RECORDED),
                (1, "mint"),
            ],
            &[(5, vec![gives(FIRST), gets(LAST)])],
        )
        .await;
    }
}

/// Lane S, frozen item 2: a frozen item read back while its second live
/// cell still lives is given up by the frozen cell's holder (the mark's
/// `lock_hash`), not by the row's owner (the second cell's). Blocks: 1 A,
/// 2 B, 3 A frozen, 4 the frozen cell spent into the item for [`LAST`].
#[tokio::test]
async fn a_frozen_item_read_back_beside_its_live_second_cell_is_read_as_recorded() {
    for item in ITEMS {
        let (chain, blocks) = chain_of(
            item,
            &[
                Step {
                    spends: &[],
                    outputs: &[Out::Readable(FIRST)],
                },
                Step {
                    spends: &[],
                    outputs: &[Out::Readable(SECOND)],
                },
                Step {
                    spends: &[(1, 0)],
                    outputs: &[Out::Unreadable(FIRST)],
                },
                Step {
                    spends: &[(3, 0)],
                    outputs: &[Out::Readable(LAST)],
                },
            ],
        );
        assert_feed_is_what_the_indexer_recorded(
            &chain,
            &blocks,
            item,
            &[(4, "transfer"), (3, "unread"), (2, RECORDED), (1, "mint")],
            &[(4, vec![gives(FIRST), gets(LAST)])],
        )
        .await;
    }
}

/// A frozen item's second live cell spent alone (no unreadable output: an
/// ordinary consume, which leaves the row's mark), then the frozen cell spent
/// into the item: the item is still frozen there, and the way back reads it
/// with its consumed side. Blocks: 1 A, 2 B, 3 A frozen, 4 B spent, 5 the
/// frozen cell spent into the item for [`LAST`]. The token's block 5 is a
/// transfer (its consumed side, the frozen state, moves to [`LAST`]); the
/// `.bit Cell`'s is a Mint: its re-creation comes after its second live
/// cell's consume left its row not live, and a consume of a row already
/// consumed records no consumed state (lane S, round 2, R7: the owner's
/// ruling, the row view), while the frozen holder still gives the frozen
/// cell up. Before R7 the bulk sync stopped there for a `.bit Cell`
/// ("identity action missing prior owner").
#[tokio::test]
async fn a_frozen_item_whose_second_cell_is_spent_alone_is_read_back_as_recorded() {
    for item in ITEMS {
        let reread = match item {
            Item::MnftToken => "transfer",
            Item::BitCell => "mint",
        };
        let (chain, blocks) = chain_of(
            item,
            &[
                Step {
                    spends: &[],
                    outputs: &[Out::Readable(FIRST)],
                },
                Step {
                    spends: &[],
                    outputs: &[Out::Readable(SECOND)],
                },
                Step {
                    spends: &[(1, 0)],
                    outputs: &[Out::Unreadable(FIRST)],
                },
                Step {
                    spends: &[(2, 0)],
                    outputs: &[],
                },
                Step {
                    spends: &[(3, 0)],
                    outputs: &[Out::Readable(LAST)],
                },
            ],
        );
        assert_feed_is_what_the_indexer_recorded(
            &chain,
            &blocks,
            item,
            &[
                (5, reread),
                (4, "burn"),
                (3, "unread"),
                (2, RECORDED),
                (1, "mint"),
            ],
            &[
                (4, vec![gives(SECOND)]),
                (5, vec![gives(FIRST), gets(LAST)]),
            ],
        )
        .await;
    }
}

/// The way-back rule asks whether the transaction spends an unreadable cell
/// under the item's type script, not whether it is the one the freeze made:
/// block 1 creates A and, beside it, an unreadable cell under the same type
/// script (no freeze: nothing consumed); 2 A frozen; 3 that first unreadable
/// cell spent into the item for [`LAST`].
#[tokio::test]
async fn a_way_back_through_an_unreadable_cell_no_freeze_made_is_read_as_recorded() {
    for item in ITEMS {
        let (chain, blocks) = chain_of(
            item,
            &[
                Step {
                    spends: &[],
                    outputs: &[Out::Readable(FIRST), Out::Unreadable(STRAY)],
                },
                Step {
                    spends: &[(1, 0)],
                    outputs: &[Out::Unreadable(FIRST)],
                },
                Step {
                    spends: &[(1, 1)],
                    outputs: &[Out::Readable(LAST)],
                },
            ],
        );
        assert_feed_is_what_the_indexer_recorded(
            &chain,
            &blocks,
            item,
            &[(3, "transfer"), (2, "unread"), (1, "mint")],
            &[(3, vec![gives(FIRST), gets(LAST)])],
        )
        .await;
    }
}

/// Every route of the item, its collection and its holders answers on both
/// paths after each shape above.
#[tokio::test]
async fn every_route_of_these_shapes_answers() {
    let shapes: [&[Step]; 3] = [
        &[
            Step {
                spends: &[],
                outputs: &[Out::Readable(FIRST)],
            },
            Step {
                spends: &[],
                outputs: &[Out::Readable(SECOND)],
            },
            Step {
                spends: &[(1, 0)],
                outputs: &[Out::Unreadable(FIRST)],
            },
            Step {
                spends: &[(2, 0)],
                outputs: &[Out::Unreadable(SECOND)],
            },
        ],
        &[
            Step {
                spends: &[],
                outputs: &[Out::Readable(FIRST)],
            },
            Step {
                spends: &[],
                outputs: &[Out::Readable(SECOND)],
            },
            Step {
                spends: &[(1, 0)],
                outputs: &[Out::Unreadable(FIRST)],
            },
        ],
        &[
            Step {
                spends: &[],
                outputs: &[Out::Readable(FIRST)],
            },
            Step {
                spends: &[],
                outputs: &[Out::Readable(SECOND)],
            },
            Step {
                spends: &[(1, 0)],
                outputs: &[Out::Unreadable(FIRST)],
            },
            Step {
                spends: &[(3, 0)],
                outputs: &[Out::Readable(LAST)],
            },
        ],
    ];
    let mut refused = Vec::new();
    for item in ITEMS {
        for (shape, steps) in shapes.iter().enumerate() {
            // The third shape leaves two live readable cells of the item, no
            // freeze: a `.bit Cell`'s detail and its collection's item list
            // refuse that ("item has multiple live outpoints"), as they did
            // before this round for any two live `.bit Cell` cells of one id.
            // Not a frozen item's answer: lane U's third hand-back, STOP.
            if item == Item::BitCell && shape == 2 {
                continue;
            }
            let (_, blocks) = chain_of(item, steps);
            let node = node_of(&blocks);
            for synced in both_paths(&blocks, &node).await {
                let mut paths = vec![
                    item.item_path(),
                    format!("{}/activities", item.item_path()),
                    format!("{}/activity-feed", item.item_path()),
                    format!("{}/protocol", item.item_path()),
                    format!("{}/cell-versions", item.item_path()),
                    item.collection_path(),
                    format!("{}/items?limit=100", item.collection_path()),
                    format!("{}/holders", item.collection_path()),
                    format!("{}/activities", item.collection_path()),
                    format!("{}/activity-feed", item.collection_path()),
                    "/protocol-reads".to_string(),
                ];
                for holder in [FIRST, SECOND, LAST] {
                    paths.push(format!("/addresses/{}/cells", lock_hash(holder)));
                    paths.push(format!("/addresses/{}/holdings", lock_hash(holder)));
                }
                for path in paths {
                    let (status, json) = get_json(&synced.app, &path).await;
                    if status != StatusCode::OK {
                        refused.push(format!(
                            "{item:?}, shape {shape}, {}: {path}: {status} {json}",
                            synced.path
                        ));
                    }
                }
            }
        }
    }
    assert!(refused.is_empty(), "{}", refused.join("\n"));
}

// ---------------------------------------------------------------------------
// `.cell` names: the real shapes of testnet, and an expiry that goes down
// ---------------------------------------------------------------------------

/// The expiry every `.cell` name of these chains starts with (2100-01-01).
const EXPIRY: u64 = 4_102_444_800;
const DAY: u64 = 86_400;

/// One `.cell` name cell a step creates: its label, its first (layout) byte
/// and its expiry.
type Name = (&'static str, u8, u64);

/// One `.cell` step: the name cells it spends (each `(step, output index)`)
/// and the names it creates.
type NameStep<'a> = (&'a [(u64, u32)], &'a [Name]);

/// A chain of `.cell` steps, one block each from block 1: each one
/// transaction that spends the name cells `spends` (each `(step, output
/// index)`) and a genesis funding cell of its own, and creates `names` at its
/// first outputs, each with the records witness at its output index, then
/// the change.
fn name_chain(steps: &[NameStep]) -> (Chain, Vec<BlockResponseWithCycles>) {
    let mut c = Chain::default();
    let mut blocks = vec![c.block(0, 0, vec![])];
    for (n, (spends, names)) in steps.iter().enumerate() {
        let number = n as u64 + 1;
        let tx = name_tx(&mut c, step_tag(number), spends, names, n as u32);
        blocks.push(c.block(number, 0, vec![tx]));
    }
    (c, blocks)
}

/// The transaction of one `.cell` step ([`name_chain`]), tagged `tag`, funded
/// by the genesis cell `funding`.
fn name_tx(
    c: &mut Chain,
    tag: u16,
    spends: &[(u64, u32)],
    names: &[Name],
    funding: u32,
) -> ckbadger_indexer::rpc::TransactionView {
    let mut inputs: Vec<_> = spends
        .iter()
        .map(|(spent, index)| c.input(step_tag(*spent), *index))
        .collect();
    inputs.push(c.input(GENESIS_CELLBASE, funding));
    let mut outputs: Vec<_> = names
        .iter()
        .map(|(label, layout, expiry)| dotcell_name_cell(label, *layout, *expiry))
        .collect();
    let spent = ITEM_CKB * spends.len() as u64;
    let created = ITEM_CKB * outputs.len() as u64;
    outputs.push(plain(FUND + spent - created - 1, 0x20 + funding as u8));
    let mut witnesses = vec!["0x".to_string(); inputs.len().max(outputs.len())];
    for witness in witnesses.iter_mut().take(names.len()) {
        *witness = records_witness();
    }
    tx_with_witnesses(c, tag, inputs, outputs, witnesses)
}

fn name_path(name: &str) -> String {
    format!("/assets/identities/dotcell/items/{name}")
}

/// The answer of `path`, refused unless 200, naming the store's path.
async fn answer(synced: &Synced, path: &str) -> serde_json::Value {
    let (status, json) = get_json(&synced.app, path).await;
    assert_eq!(status, StatusCode::OK, "{}: {path}: {json}", synced.path);
    json
}

/// The feed of a `.cell` name, newest first: each transaction's block and
/// action.
async fn name_feed(synced: &Synced, name: &str) -> Vec<(u64, String)> {
    let feed = answer(synced, &format!("{}/activities?limit=100", name_path(name))).await;
    feed["data"]
        .as_array()
        .unwrap_or_else(|| panic!("{}: feed: {feed}", synced.path))
        .iter()
        .map(|row| {
            (
                row["blockNumber"].as_u64().unwrap(),
                row["actions"][0].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

/// Testnet's `up1127consent` (lane "protocol drift", the testnet bed of
/// 2026-12-06, built without Lane U): a name frozen at a transaction that
/// rewrote it into a layout the read refuses (block 2), whose unreadable cell
/// was spent once more into another unreadable cell (block 3). On that build
/// its activity feed, cell versions and protocol answered 500 ("item live
/// state disagrees with canonical versions") and the `.cell` list of live
/// names answered 500 ("live .cell name missing outpoint index"). Every one
/// answers on both paths, and says the name is at the state the read last
/// read. Re-pointed (lane "protocol drift", V): the unreadable cells' first
/// byte is 0x05, one the read does not know (it was 4, layout 4's, which the
/// read reads now: the real `up1127consent` reads as two edits,
/// `api_dotcell_layouts`).
#[tokio::test]
async fn a_frozen_name_whose_unreadable_cell_is_spent_into_another_answers_every_route() {
    let (chain, blocks) = name_chain(&[
        (&[], &[("frozen", 3, EXPIRY)]),
        (&[(1, 0)], &[("frozen", 0x05, EXPIRY)]),
        (&[(2, 0)], &[("frozen", 0x05, EXPIRY)]),
    ]);
    let node = node_of(&blocks);
    let freeze = format!("0x{}", hex::encode(chain.tx_hash(step_tag(2))));
    for synced in both_paths(&blocks, &node).await {
        let what = synced.path;
        let detail = answer(&synced, &name_path("frozen.cell")).await;
        assert_eq!(detail["isLive"], true, "{what}: {detail}");
        assert_eq!(detail["unread"]["blockNumber"], 2, "{what}: {detail}");
        assert_eq!(
            detail["unread"]["txHash"],
            freeze.as_str(),
            "{what}: {detail}"
        );
        let feed = answer(
            &synced,
            &format!("{}/activity-feed?limit=50", name_path("frozen.cell")),
        )
        .await;
        assert!(
            feed["data"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["blockNumber"] == 2 && row["itemContext"]["action"] == "unread"),
            "{what}: {feed}"
        );
        let versions = answer(
            &synced,
            &format!("{}/cell-versions", name_path("frozen.cell")),
        )
        .await;
        let live = versions
            .as_array()
            .or_else(|| versions["versions"].as_array())
            .or_else(|| versions["data"].as_array())
            .unwrap_or_else(|| panic!("{what}: versions: {versions}"))
            .iter()
            .filter(|version| version["isLive"] == true)
            .count();
        assert_eq!(
            live, 0,
            "{what}: the cell it last read is spent: {versions}"
        );
        answer(&synced, &format!("{}/protocol", name_path("frozen.cell"))).await;
        let names = answer(
            &synced,
            "/assets/identities/dotcell/items?limit=100&status=live",
        )
        .await;
        let row = names["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == "frozen.cell")
            .unwrap_or_else(|| panic!("{what}: the frozen name is live as last read: {names}"))
            .clone();
        assert_eq!(
            row["unread"],
            serde_json::json!({ "blockNumber": 2, "txIndex": 1 }),
            "{what}: {row}"
        );
        assert_eq!(
            name_feed(&synced, "frozen.cell").await,
            vec![(2, "unread".to_string()), (1, "mint".to_string())],
            "{what}"
        );
    }
}

/// Testnet's `v3-first-name`'s shape: frozen by a rewrite whose first byte
/// the read refuses (block 2), read again by a renew whose output's first
/// byte is 0x03 (block 3). Every answer of the name is 200 on both paths,
/// and its feed says `unread` then `renew`. Re-pointed (lane "protocol
/// drift", V): the rewrite's first byte is 0x85, one the read does not know
/// (it was 0x83, layout 3 with the first byte's high bit, which the read
/// reads now: the real pair is an edit and a renew, `api_dotcell_layouts`).
#[tokio::test]
async fn a_frozen_name_read_again_by_a_renew_answers_every_route() {
    let (chain, blocks) = name_chain(&[
        (&[], &[("again", 0x03, EXPIRY)]),
        (&[(1, 0)], &[("again", 0x85, EXPIRY)]),
        (&[(2, 0)], &[("again", 0x03, EXPIRY + 365 * DAY)]),
    ]);
    let node = node_of(&blocks);
    let renew = format!("0x{}", hex::encode(chain.tx_hash(step_tag(3))));
    for synced in both_paths(&blocks, &node).await {
        let what = synced.path;
        let detail = answer(&synced, &name_path("again.cell")).await;
        assert!(detail["unread"].is_null(), "{what}: read again: {detail}");
        assert_eq!(detail["isLive"], true, "{what}: {detail}");
        for route in ["activity-feed?limit=50", "cell-versions", "protocol"] {
            answer(&synced, &format!("{}/{route}", name_path("again.cell"))).await;
        }
        answer(
            &synced,
            "/assets/identities/dotcell/items?limit=100&status=live",
        )
        .await;
        answer(&synced, "/assets/identities/dotcell/activity-feed?limit=50").await;
        assert_eq!(
            name_feed(&synced, "again.cell").await,
            vec![
                (3, "renew".to_string()),
                (2, "unread".to_string()),
                (1, "mint".to_string())
            ],
            "{what}"
        );
        let versions = answer(
            &synced,
            &format!("{}/cell-versions", name_path("again.cell")),
        )
        .await;
        assert!(
            versions.to_string().contains(&renew),
            "{what}: the renew's cell is a version: {versions}"
        );
    }
}

/// Lane S's `.cell` action `expiry_decrease` (a name whose expiry went down
/// while its owner stayed: collection action Update, no named party): every
/// route that shows the name's history answers it on both paths, and none
/// reads it as a contract action (no `renew` anywhere).
#[tokio::test]
async fn a_dotcell_expiry_that_goes_down_reads_as_what_changed_on_every_route() {
    let (chain, blocks) = name_chain(&[
        (&[], &[("shorter", 3, EXPIRY)]),
        (&[(1, 0)], &[("shorter", 3, EXPIRY - DAY)]),
    ]);
    let node = node_of(&blocks);
    let tx = format!("0x{}", hex::encode(chain.tx_hash(step_tag(2))));
    for synced in both_paths(&blocks, &node).await {
        let what = synced.path;
        assert_eq!(
            name_feed(&synced, "shorter.cell").await,
            vec![(2, "update".to_string()), (1, "mint".to_string())],
            "{what}"
        );
        let mut answers = Vec::new();
        let item_feed = answer(
            &synced,
            &format!("{}/activity-feed?limit=50", name_path("shorter.cell")),
        )
        .await;
        let row = item_feed["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["blockNumber"] == 2)
            .unwrap_or_else(|| panic!("{what}: {item_feed}"))
            .clone();
        assert_eq!(row["itemContext"]["action"], "update", "{what}: {row}");
        assert_eq!(
            row["itemContext"]["protocolActions"],
            serde_json::json!(["expiry_decrease"]),
            "{what}: {row}"
        );
        answers.push(item_feed);
        let collection_feed =
            answer(&synced, "/assets/identities/dotcell/activity-feed?limit=50").await;
        let row = collection_feed["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["blockNumber"] == 2)
            .unwrap_or_else(|| panic!("{what}: {collection_feed}"))
            .clone();
        assert_eq!(
            row["collectionContext"]["action"], "update",
            "{what}: {row}"
        );
        answers.push(collection_feed);
        let recorded = answer(&synced, "/assets/identities/dotcell/activities?limit=50").await;
        let row = recorded["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["blockNumber"] == 2)
            .unwrap_or_else(|| panic!("{what}: {recorded}"))
            .clone();
        assert_eq!(
            row["actions"],
            serde_json::json!(["update"]),
            "{what}: {row}"
        );
        answers.push(recorded);
        let activity = answer(&synced, &format!("/transactions/{tx}/activity")).await;
        assert!(
            activity.to_string().contains("\"expiry_decrease\""),
            "{what}: the transaction's activity names the action: {activity}"
        );
        answers.push(activity);
        for route in ["", "/cell-versions", "/protocol"] {
            answers.push(answer(&synced, &format!("{}{route}", name_path("shorter.cell"))).await);
        }
        for json in answers {
            assert!(
                !json.to_string().contains("\"renew\""),
                "{what}: no answer reads an expiry that went down as a renew: {json}"
            );
        }
    }
    // The tx-pool mirror reads the pending transaction as the indexer
    // records it once committed.
    let committed = committed_dotcell_actions(&blocks, &chain, 2).await;
    assert_eq!(committed, vec!["expiry_decrease".to_string()]);
    let (_, before) = name_chain(&[(&[], &[("shorter", 3, EXPIRY)])]);
    let pending = blocks[2].block.transactions[1].clone();
    for (path, domain) in synced_domains(&before).await {
        assert_eq!(
            pending_dotcell_actions(domain, &before, &pending).await,
            committed,
            "the mirror over the {path} store"
        );
    }
}

// ---------------------------------------------------------------------------
// The tx-pool mirror
// ---------------------------------------------------------------------------

/// The `dotcell` actions the indexer recorded for block `number`'s
/// transaction of `blocks`, synced by the live path.
async fn committed_dotcell_actions(
    blocks: &[BlockResponseWithCycles],
    chain: &Chain,
    number: u64,
) -> Vec<String> {
    let node = node_of(blocks);
    let synced = both_paths(blocks, &node).await;
    let mut answers = Vec::new();
    for synced in &synced {
        let hash = chain.tx_hash(step_tag(number));
        let (block, tx_index) = synced.domain.get_tx_location(&hash).unwrap().unwrap();
        let actions: Vec<String> = synced
            .domain
            .get_tx_actions(block, tx_index, &hash)
            .unwrap()
            .unwrap()
            .protocol_actions
            .iter()
            .filter(|action| action.protocol == "dotcell")
            .map(|action| action.action.clone())
            .collect();
        answers.push(actions);
    }
    assert_eq!(answers[0], answers[1], "the two paths record one action");
    answers.remove(0)
}

/// `blocks` synced by the bulk sync and by the live path, each named by its
/// path.
async fn synced_domains(blocks: &[BlockResponseWithCycles]) -> Vec<(&'static str, Synced)> {
    let node = node_of(blocks);
    both_paths(blocks, &node)
        .await
        .into_iter()
        .map(|synced| (synced.path, synced))
        .collect()
}

fn rpc_script(script: &Script) -> ckb_store_reader::RpcScript {
    ckb_store_reader::RpcScript {
        code_hash: script.code_hash.clone(),
        hash_type: script.hash_type.clone(),
        args: script.args.clone(),
    }
}

/// The node's answer for a transaction of the chain.
pub(crate) fn rpc_tx(
    tx: &ckbadger_indexer::rpc::TransactionView,
) -> ckb_store_reader::RpcTransactionView {
    ckb_store_reader::RpcTransactionView {
        hash: tx.hash.clone(),
        version: tx.version.clone(),
        cell_deps: Vec::new(),
        header_deps: tx.header_deps.clone(),
        inputs: tx
            .inputs
            .iter()
            .map(|input| ckb_store_reader::RpcCellInput {
                since: input.since.clone(),
                previous_output: ckb_store_reader::RpcOutPoint {
                    tx_hash: input.previous_output.tx_hash.clone(),
                    index: input.previous_output.index.clone(),
                },
            })
            .collect(),
        outputs: tx
            .outputs
            .iter()
            .map(|output| ckb_store_reader::RpcCellOutput {
                capacity: output.capacity.clone(),
                lock: rpc_script(&output.lock),
                type_: output.type_.as_ref().map(rpc_script),
            })
            .collect(),
        outputs_data: tx.outputs_data.clone(),
        witnesses: tx.witnesses.clone(),
    }
}

pub(crate) fn hash32(hex_hash: &str) -> [u8; 32] {
    hex::decode(hex_hash.trim_start_matches("0x"))
        .unwrap()
        .try_into()
        .unwrap()
}

/// The node of a chain whose pool holds one pending transaction: every
/// committed transaction answers with its block, the pending one as
/// pending.
pub(crate) struct ChainPool {
    pub(crate) lookups: std::collections::HashMap<[u8; 32], ckbadger_api::pool::PoolTxLookup>,
    pub(crate) pending: [u8; 32],
}

#[async_trait::async_trait]
impl ckbadger_api::pool::PoolSource for ChainPool {
    async fn tx_pool_info(&self) -> Result<ckbadger_api::pool::TxPoolInfo, String> {
        Ok(ckbadger_api::pool::TxPoolInfo {
            tip_hash: [0x11; 32],
            tip_number: 100,
            last_txs_updated_at: 1,
        })
    }

    async fn raw_tx_pool_verbose(&self) -> Result<ckbadger_api::pool::RawTxPool, String> {
        Ok(ckbadger_api::pool::RawTxPool {
            pending: vec![(
                self.pending,
                ckbadger_api::pool::PoolEntryMeta {
                    fee: 100_000_000,
                    size: 1_000,
                    cycles: 1_000_000,
                    ancestors_count: 0,
                    time_added_to_pool_ms: 1_790_040_000_000,
                },
            )],
            proposed: Vec::new(),
        })
    }

    async fn get_transaction(
        &self,
        tx_hash: &[u8; 32],
    ) -> Result<Option<ckbadger_api::pool::PoolTxLookup>, String> {
        Ok(self.lookups.get(tx_hash).cloned())
    }

    async fn get_header(
        &self,
        _block_hash: &[u8; 32],
    ) -> Result<Option<ckbadger_api::pool::NodeHeader>, String> {
        Ok(None)
    }

    async fn get_header_by_number(
        &self,
        _number: u64,
    ) -> Result<Option<ckbadger_api::pool::NodeHeader>, String> {
        Ok(None)
    }
}

/// The `dotcell` actions of the tx-pool mirror's record of `pending`, the
/// mirror running over `store` (the chain `blocks` synced) with `pending` in
/// the node's pool.
async fn pending_dotcell_actions(
    store: Synced,
    blocks: &[BlockResponseWithCycles],
    pending: &ckbadger_indexer::rpc::TransactionView,
) -> Vec<String> {
    use ckbadger_api::pool::{NodeTxStatus, PoolTxLookup};
    let mut lookups = std::collections::HashMap::new();
    for block in blocks {
        let number =
            i64::from_str_radix(block.block.header.number.trim_start_matches("0x"), 16).unwrap();
        for tx in &block.block.transactions {
            lookups.insert(
                hash32(&tx.hash),
                PoolTxLookup {
                    status: NodeTxStatus::Committed,
                    transaction: Some(rpc_tx(tx)),
                    block_number: Some(number),
                    block_hash: Some(hash32(&block.block.header.hash)),
                },
            );
        }
    }
    let pending_hash = hash32(&pending.hash);
    lookups.insert(
        pending_hash,
        PoolTxLookup {
            status: NodeTxStatus::Pending,
            transaction: Some(rpc_tx(pending)),
            block_number: None,
            block_hash: None,
        },
    );
    let mirror = Arc::new(ckbadger_api::pool::PoolMirror::new(true));
    let mut refresher = ckbadger_api::pool::PoolRefresher::new(
        Arc::new(ChainPool {
            lookups,
            pending: pending_hash,
        }),
        store.domain.clone(),
        mirror.clone(),
        ckbadger_api::pool::PoolRefresherConfig {
            max_tracked_txs: std::num::NonZeroUsize::new(16).unwrap(),
            network: ckbadger_indexer::parser::registry::Network::Mainnet,
        },
    );
    let outcome = refresher.refresh_once().await;
    assert_eq!(outcome.error, None, "{outcome:?}");
    let snapshot = mirror.load();
    let record = snapshot.records.get(&pending_hash).unwrap_or_else(|| {
        panic!(
            "the mirror tracks the pending transaction: {:?}",
            snapshot.status
        )
    });
    record
        .actions
        .as_ref()
        .unwrap_or_else(|| panic!("the pending transaction is interpreted: {record:?}"))
        .protocol_actions
        .iter()
        .filter(|action| action.protocol == "dotcell")
        .map(|action| action.action.clone())
        .collect()
}

/// The first dispatch's STOP 1: a PENDING transaction that reads a frozen
/// name back (it spends the name's unreadable cell and creates the name
/// readable, renewed) reads in the tx-pool mirror as the indexer records it
/// once committed, never as a registration: the mirror passes the frozen
/// item from its row, by the way-back rule, with the frozen holder the mark's
/// lock hash, as the live path does. Re-pointed (lane "protocol drift", V):
/// the frozen cell's first byte is 0x85, one the read does not know (it was
/// 0x83, which the read reads now).
#[tokio::test]
async fn a_pending_reread_of_a_frozen_name_reads_as_the_indexer_records_it() {
    let (chain, blocks) = name_chain(&[
        (&[], &[("again", 0x03, EXPIRY)]),
        (&[(1, 0)], &[("again", 0x85, EXPIRY)]),
        (&[(2, 0)], &[("again", 0x03, EXPIRY + 365 * DAY)]),
    ]);
    let committed = committed_dotcell_actions(&blocks, &chain, 3).await;
    assert_eq!(committed, vec!["renew".to_string()], "the indexer's record");
    let pending = blocks[3].block.transactions[1].clone();
    for (path, domain) in synced_domains(&blocks[..3]).await {
        assert_eq!(
            pending_dotcell_actions(domain, &blocks[..3], &pending).await,
            committed,
            "the mirror over the {path} store"
        );
    }
}

/// Item 8 of the third dispatch: an address's `.cell` names
/// (`/addresses/{addr}/dotcell-names`) mark a frozen name with its row's
/// mark, the row form every list row carries, and a read name with `null`.
/// Blocks: 1 registers `kept`, 2 registers `frozen`, 3 rewrites `frozen`
/// into a first byte the read refuses (0x05; re-pointed by lane "protocol
/// drift", V, from 4, which the read reads now); both names are held by the
/// same owner prefix.
#[tokio::test]
async fn an_addresss_dotcell_names_mark_the_frozen_name_and_not_the_read_one() {
    let (_, blocks) = name_chain(&[
        (&[], &[("kept", 3, EXPIRY)]),
        (&[], &[("frozen", 3, EXPIRY)]),
        (&[(2, 0)], &[("frozen", 0x05, EXPIRY)]),
    ]);
    let node = node_of(&blocks);
    let owner = format!(
        "0x{}",
        hex::encode([crate::api_unreadable_protocol_cells::HOLDER; 32])
    );
    for synced in both_paths(&blocks, &node).await {
        let names = answer(
            &synced,
            &format!("/addresses/{owner}/dotcell-names?limit=100"),
        )
        .await;
        let row = |name: &str| {
            names["data"]
                .as_array()
                .unwrap_or_else(|| panic!("{}: {names}", synced.path))
                .iter()
                .find(|row| row["name"] == name)
                .unwrap_or_else(|| panic!("{}: {name} in {names}", synced.path))
                .clone()
        };
        assert!(
            row("kept.cell")["unread"].is_null(),
            "{}: {names}",
            synced.path
        );
        assert_eq!(
            row("frozen.cell")["unread"],
            serde_json::json!({ "blockNumber": 3, "txIndex": 1 }),
            "{}: {names}",
            synced.path
        );
    }
}
