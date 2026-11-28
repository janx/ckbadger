//! NC-Max proposals: a block's proposal zone and its commitment window.
//!
//! The single shared path for the on-chain facts every endpoint that shows
//! proposals relies on — `/graph/proposals/{block_number}`,
//! `/blocks/{id}/proposals`, `/blocks/{id}/proposal-fees`, `/pipeline`,
//! `/transactions/{hash}/lifecycle`:
//! - which short ids a block proposes ([`block_proposal_zone`]: its own
//!   proposals plus those of the uncles it embeds),
//! - which committed transactions a short id names, wherever the chain
//!   committed them ([`named_commitments`], over the store's hash-prefix
//!   read: a block's proposal rows, whose transaction may have been committed
//!   before the window opened, on an earlier proposal), and
//! - which proposal a commitment was made on ([`earliest_proposal_in_window`]),
//!
//! put together by [`resolve_proposals`] ([`resolve_block_proposals`] over the
//! store and the node): the one answer to "which transactions did this
//! block's proposals commit" under all four routes that say it (READ-Q Q3;
//! POSTMORTEM API-012, "two endpoints, one fact": the window scan the other
//! three kept, first match wins and a cellbase counting, is gone).
//!
//! Keeping one implementation of each is what stops the endpoints from
//! disagreeing about the same chain data. The window itself is the chain's
//! consensus `tx_proposal_window` ([`crate::consensus::ProposalWindow`]),
//! never a constant.

use ckb_store_reader::CkbChainReader;
use ckb_types::prelude::*;
use ckbadger_store::CkbadgerStore;
use serde::{Deserialize, Serialize};
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;
use std::sync::Arc;

use crate::cache::BoundedCache;
use crate::consensus::ProposalWindow;

/// One entry of a block's proposal zone: the short id, plus the uncle that
/// carried it when it did not come from the block's own `proposals()`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ZoneProposal {
    /// The 10-byte proposal short id (a transaction hash prefix).
    pub short_id: Vec<u8>,
    /// `None` for a proposal in the block's own `proposals()`.
    pub uncle: Option<ZoneUncle>,
}

/// The embedded uncle a zone entry came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ZoneUncle {
    /// Position of the uncle in the containing block's `uncles()`.
    pub index: usize,
    /// The uncle's own header number (not the containing block's).
    pub number: i64,
    pub hash: [u8; 32],
}

/// The whole proposal zone CKB consensus attributes to `block`: its own
/// `proposals()` plus the proposal zones of the uncles it embeds — the set
/// `BlockView::union_proposal_ids` yields, in a stable order.
///
/// A proposal borne by an uncle belongs to the main-chain block that embeds
/// the uncle — that is the block whose commitment window the proposal opens.
pub(crate) fn block_proposal_zone(block: &ckb_types::core::BlockView) -> Vec<ZoneProposal> {
    zone_from_rows(&block.data().proposals(), block.uncles())
}

/// A proposal zone from the two rows it is made of — the block's own proposal
/// ids and its uncles — as the node stores them beside the header
/// (`CkbChainReader::get_block_proposal_rows`, no transactions read).
///
/// Order and de-duplication: the block's own proposals first, in block order,
/// then each uncle's in embedding order. The block's own zone wins over its
/// uncles' when both carry an id, and an id listed by two embedded uncles is
/// one proposal, attributed to the first uncle in embedding order.
pub(crate) fn zone_from_rows(
    proposals: &ckb_types::packed::ProposalShortIdVec,
    uncles: ckb_types::core::UncleBlockVecView,
) -> Vec<ZoneProposal> {
    let mut seen: HashSet<Vec<u8>> = HashSet::new();
    let mut zone = Vec::new();

    for proposal_id in proposals.clone().into_iter() {
        let short_id = proposal_id.raw_data().to_vec();
        if seen.insert(short_id.clone()) {
            zone.push(ZoneProposal {
                short_id,
                uncle: None,
            });
        }
    }

    for (index, uncle) in uncles.into_iter().enumerate() {
        let carrier = ZoneUncle {
            index,
            number: uncle.number() as i64,
            hash: uncle.hash().unpack(),
        };
        for proposal_id in uncle.data().proposals().into_iter() {
            let short_id = proposal_id.raw_data().to_vec();
            if seen.insert(short_id.clone()) {
                zone.push(ZoneProposal {
                    short_id,
                    uncle: Some(carrier.clone()),
                });
            }
        }
    }

    zone
}

/// The block whose reward block `number`'s cellbase pays: `number -
/// (farthest + 1)`, CKB's finalization delay (ckb `build_cellbase`: "miner
/// should collect the block reward for finalize target H(c - w_far - 1)").
///
/// `None` when that target would be genesis or earlier (blocks `0 ..=
/// farthest + 1`): CKB finalizes no reward there and such a cellbase has no
/// output. The one rule the block page, transaction rows and `/pipeline` use.
pub(crate) fn cellbase_reward_target(window: ProposalWindow, number: i64) -> Option<i64> {
    let target = number - (window.farthest() + 1);
    (target > 0).then_some(target)
}

/// The canonical transactions a proposal short id names, in chain order (block,
/// then index in the block), from the store's hash-prefix read (`candidates`:
/// `(tx_hash, block, index)`), wherever the chain committed them.
///
/// A short id is the first ten bytes of a transaction hash (RFC 0020: the
/// proposal id is "the first p_len bits of the transaction hash"), and "when
/// multiple transactions share the same txpids, all of them are considered
/// proposed": the id names every one of them. A cellbase (index 0) and a
/// genesis transaction (block 0) are committed without any proposal
/// (commitment is of non-cellbase transactions; block 0 is the chain spec's),
/// so one sharing the bytes is not what a proposal names: told apart by the
/// chain's rule and left out. An index row that does not start with the id is
/// the index's error.
pub(crate) fn named_commitments(
    short_id: &[u8],
    candidates: &[([u8; 32], i64, i32)],
) -> Result<Vec<([u8; 32], i64, i32)>, String> {
    let mut named = Vec::with_capacity(candidates.len());
    for (tx_hash, block, index) in candidates {
        if !tx_hash.starts_with(short_id) {
            return Err(format!(
                "short id 0x{}: the hash index answered 0x{}, which does not start with it",
                hex::encode(short_id),
                hex::encode(tx_hash)
            ));
        }
        if *index != 0 && *block != 0 {
            named.push((*tx_hash, *block, *index));
        }
    }
    named.sort_by_key(|(_, block, index)| (*block, *index));
    Ok(named)
}

/// The heights whose proposal zones count for a commitment in `commit_block`:
/// its proposal range `[commit_block - farthest, commit_block - closest]`
/// above genesis. ckb counts no proposal of the genesis block: its commit
/// verifier stops at genesis (`TwoPhaseCommitVerifier`, `header.is_genesis()`)
/// and its reward walk starts a proposal range at 1 (`proposal_reward`,
/// `H(p) > H(0)`); numbers below genesis are not blocks (READ-Q2: block 0's
/// zone was counted, the one difference from ckb).
fn proposing_heights(window: ProposalWindow, commit_block: i64) -> impl Iterator<Item = i64> {
    window.proposal_range(commit_block).filter(|n| *n > 0)
}

/// Where a committed transaction's proposal was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProposalHit {
    /// Main-chain block whose zone (own or uncle-borne) carried the short id.
    pub block_number: i64,
    pub uncle: Option<ZoneUncle>,
}

/// A block's proposal zone as [`earliest_proposal_in_window`] asks it: the
/// entry for a short id, if the zone carries it. A zone as read
/// ([`block_proposal_zone`]) answers by a scan; an [`IndexedZone`] by a lookup.
pub(crate) trait ProposalZone {
    fn entry(&self, short_id: &[u8]) -> Option<&ZoneProposal>;
}

impl ProposalZone for [ZoneProposal] {
    fn entry(&self, short_id: &[u8]) -> Option<&ZoneProposal> {
        self.iter().find(|p| p.short_id == short_id)
    }
}

impl ProposalZone for Vec<ZoneProposal> {
    fn entry(&self, short_id: &[u8]) -> Option<&ZoneProposal> {
        self.as_slice().entry(short_id)
    }
}

impl<T: ProposalZone + ?Sized> ProposalZone for &T {
    fn entry(&self, short_id: &[u8]) -> Option<&ZoneProposal> {
        (**self).entry(short_id)
    }
}

/// A proposal zone indexed by short id, kept to the ids a request asks
/// (`keep`): the entry of an asked id is the zone's own (the zone carries each
/// id once, [`block_proposal_zone`]), so the earliest proposal of an asked id
/// is the same as in the whole zone.
pub(crate) struct IndexedZone(HashMap<Vec<u8>, ZoneProposal>);

impl IndexedZone {
    /// The entries of `zone` under the ids in `keep`, by id (copies of those
    /// entries only: a kept zone is shared, READ-Q3 Q3-5 a).
    pub(crate) fn new(zone: &[ZoneProposal], keep: &HashSet<&[u8]>) -> Self {
        IndexedZone(
            zone.iter()
                .filter(|p| keep.contains(p.short_id.as_slice()))
                .map(|p| (p.short_id.clone(), p.clone()))
                .collect(),
        )
    }
}

impl ProposalZone for IndexedZone {
    fn entry(&self, short_id: &[u8]) -> Option<&ZoneProposal> {
        self.0.get(short_id)
    }
}

/// The proposal a transaction committed in `commit_block` was committed
/// under: the EARLIEST one inside `[commit_block - farthest, commit_block -
/// closest]` — the proposal CKB pays the proposal reward for. Only blocks
/// above genesis are asked ([`proposing_heights`]).
///
/// `zone_of(n)` yields block `n`'s proposal zone ([`block_proposal_zone`]),
/// `Ok(None)` for a block the caller does not have, or an error that aborts.
pub(crate) fn earliest_proposal_in_window<Z, E>(
    window: ProposalWindow,
    commit_block: i64,
    short_id: &[u8],
    mut zone_of: impl FnMut(i64) -> Result<Option<Z>, E>,
) -> Result<Option<ProposalHit>, E>
where
    Z: ProposalZone,
{
    for block_number in proposing_heights(window, commit_block) {
        let Some(zone) = zone_of(block_number)? else {
            continue;
        };
        if let Some(entry) = zone.entry(short_id) {
            return Ok(Some(ProposalHit {
                block_number,
                uncle: entry.uncle.clone(),
            }));
        }
    }
    Ok(None)
}

/// One canonical transaction a block's proposal names, and where the chain
/// committed it ([`resolve_proposals`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProposalCommitment {
    pub tx_hash: [u8; 32],
    pub block_number: i64,
    /// Its index in the committing block.
    pub tx_index: i32,
    /// Committed inside the proposing block's commitment window
    /// (`number + closest ..= number + farthest`).
    pub in_window: bool,
    /// The proposal it was committed on — the earliest in the committing
    /// block's proposal range, the one CKB pays the proposal reward for — when
    /// that is another block's; `None` when it is the proposing block's own
    /// zone (then it is inside the window).
    pub committed_on: Option<ProposalHit>,
}

/// THE resolver of "which transactions did a block's proposals commit": for
/// each entry of `zone` (block `block_number`'s proposal zone), index-aligned,
/// every canonical transaction its short id names ([`named_commitments`] over
/// `candidates`, the store's hash-prefix read for that id), each classified
/// as inside the block's window or not, with the proposal it was committed on
/// ([`earliest_proposal_in_window`]). Every route that says what a proposal
/// committed reads this: `/blocks/{id}/proposals`, `/blocks/{id}/proposal-fees`,
/// `/graph/proposals/{n}` and `/pipeline`.
///
/// `zone_at(n)` yields canonical block `n`'s zone: asked once for each block of
/// a commitment's proposal range (every one exists, at or below the committing
/// block); each read zone is indexed by id, kept to the asked ids. A
/// commitment no block in its range proposed breaks the chain's rule: an error
/// naming it, as is an index row not under its id.
pub(crate) fn resolve_proposals<E>(
    window: ProposalWindow,
    block_number: i64,
    zone: &[ZoneProposal],
    candidates: &[Vec<([u8; 32], i64, i32)>],
    mut zone_at: impl FnMut(i64) -> Result<Arc<Vec<ZoneProposal>>, E>,
    error: impl Fn(String) -> E,
) -> Result<Vec<Vec<ProposalCommitment>>, E> {
    if candidates.len() != zone.len() {
        return Err(error(format!(
            "block {block_number}: {} candidate lists for {} proposals",
            candidates.len(),
            zone.len()
        )));
    }
    let named = zone
        .iter()
        .zip(candidates)
        .map(|(proposal, found)| named_commitments(&proposal.short_id, found))
        .collect::<Result<Vec<_>, String>>()
        .map_err(&error)?;
    let asked: HashSet<&[u8]> = zone.iter().map(|p| p.short_id.as_slice()).collect();
    let mut zones: HashMap<i64, IndexedZone> =
        HashMap::from([(block_number, IndexedZone::new(zone, &asked))]);
    for (_, commit_block, _) in named.iter().flatten() {
        for n in proposing_heights(window, *commit_block) {
            if let Entry::Vacant(slot) = zones.entry(n) {
                slot.insert(IndexedZone::new(&zone_at(n)?, &asked));
            }
        }
    }
    let window_blocks = window.commit_range(block_number);
    zone.iter()
        .zip(named)
        .map(|(proposal, named)| {
            named
                .into_iter()
                .map(|(tx_hash, commit_block, tx_index)| {
                    let hit = earliest_proposal_in_window(
                        window,
                        commit_block,
                        &proposal.short_id,
                        |n| {
                            zones.get(&n).map(Some).ok_or_else(|| {
                                error(format!("proposal-range block {n} was not read"))
                            })
                        },
                    )?
                    .ok_or_else(|| {
                        error(format!(
                            "tx 0x{} committed in {commit_block} under short id 0x{}: no block \
                             in its proposal range {}..={} proposed it",
                            hex::encode(tx_hash),
                            hex::encode(&proposal.short_id),
                            commit_block - window.farthest(),
                            commit_block - window.closest()
                        ))
                    })?;
                    let in_window = window_blocks.contains(&commit_block);
                    // Inside the window this block is in the commitment's range,
                    // so the earliest proposal is this block's or an earlier one.
                    if in_window && hit.block_number > block_number {
                        return Err(error(format!(
                            "tx 0x{} committed in {commit_block} inside block {block_number}'s \
                             window, yet its earliest proposal is the later block {}",
                            hex::encode(tx_hash),
                            hit.block_number
                        )));
                    }
                    Ok(ProposalCommitment {
                        tx_hash,
                        block_number: commit_block,
                        tx_index,
                        in_window,
                        committed_on: (hit.block_number != block_number).then_some(hit),
                    })
                })
                .collect::<Result<Vec<_>, E>>()
        })
        .collect()
}

/// How many canonical zones [`ProposalZoneCache`] keeps: the range blocks of
/// many resolutions (a resolution reads at most `farthest - closest + 1`
/// blocks a commitment, mostly shared). The oldest insert goes first. Sized
/// (READ-Q3 Q3-5 b): a zone entry is 80 bytes and its 10-byte id one more
/// allocation, about 110 bytes; a zone holds up to 4,500 ids (a block's own
/// 1,500 and two uncles' 1,500 each), about 0.5 MB, so the bound is about
/// 130 MB at that shape everywhere; today's zones hold tens of ids.
pub(crate) const PROPOSAL_ZONE_CACHE: NonZeroUsize = match NonZeroUsize::new(256) {
    Some(capacity) => capacity,
    None => unreachable!(),
};

/// The canonical zones [`canonical_zone`] has read, kept by BLOCK HASH
/// (READ-Q2 Q2-5): a block hash fixes the block's own proposals and the
/// uncles it embeds, so a kept zone can never go stale; a reorg replaces a
/// height's block, which is another hash, and the store's hash at a height
/// is read on every call. Shared by the four routes that resolve proposals.
pub struct ProposalZoneCache(BoundedCache<[u8; 32], Arc<Vec<ZoneProposal>>>);

impl ProposalZoneCache {
    pub fn new() -> Self {
        Self(BoundedCache::new(PROPOSAL_ZONE_CACHE))
    }
}

impl Default for ProposalZoneCache {
    fn default() -> Self {
        Self::new()
    }
}

/// Canonical block `number`'s proposal zone, read from the node's proposals
/// and uncles rows only ([`zone_from_rows`]; READ-Q Q4: the whole block with
/// its transactions was read for them), BY THE HASH THE STORE INDEXED AT THAT
/// HEIGHT, as every other reader of the node's rows reads a block (READ-Q2
/// Q2-7): a hash names one block, so no other block's zone can be read, and a
/// reorg in flight does not fail it (ckb's `detach_block` deletes a detached
/// block's index and transaction-info rows only; its header, uncles and
/// proposals rows stay). The store indexed a block the node does not hold: an
/// error naming the height and the hash. Above the store's tip is an error:
/// every block a resolution reads is at or below a commitment the store holds.
/// A zone read once is kept by that hash in `zones` and not read again.
pub(crate) fn canonical_zone(
    node: &CkbChainReader,
    store: &CkbadgerStore,
    zones: &ProposalZoneCache,
    tip: i64,
    number: i64,
) -> Result<Arc<Vec<ZoneProposal>>, String> {
    if number > tip {
        return Err(format!("block {number} is above the canonical tip {tip}"));
    }
    let indexed = store
        .get_block_header(number)
        .map_err(|e| format!("block {number} header read: {e}"))?
        .ok_or_else(|| format!("no canonical header at block {number} below tip {tip}"))?;
    let hash = <[u8; 32]>::try_from(indexed.hash.as_slice()).map_err(|_| {
        format!(
            "canonical block {number} hash is {} bytes, not 32",
            indexed.hash.len()
        )
    })?;
    zone_by_hash(zones, hash, || {
        let (own, uncles) = node
            .get_block_proposal_rows(&hash)
            .map_err(|e| format!("canonical block {number}: CKB node store read failed: {e:#}"))?
            .ok_or_else(|| {
                format!(
                    "canonical block {number} 0x{} is not in the node DB",
                    hex::encode(hash)
                )
            })?;
        Ok(zone_from_rows(&own, uncles))
    })
}

/// Block `hash`'s zone from `zones`, else `read()` once and kept by the hash
/// (a failed read keeps nothing). The kept zone itself, shared, never a copy.
fn zone_by_hash(
    zones: &ProposalZoneCache,
    hash: [u8; 32],
    read: impl FnOnce() -> Result<Vec<ZoneProposal>, String>,
) -> Result<Arc<Vec<ZoneProposal>>, String> {
    if let Some(zone) = zones.0.get(&hash) {
        return Ok(zone);
    }
    let zone = Arc::new(read()?);
    zones.0.insert(hash, zone.clone());
    Ok(zone)
}

/// Of the commitments one id of block `N`'s zone names ([`resolve_proposals`],
/// chain order), the one CKB pays `N`'s proposal reward for, if it pays one:
/// ckb's `proposal_reward` walks `N`'s window from its last block back and
/// takes the id out of `N`'s proposals at the FIRST transaction it meets under
/// it, block order inside a block, so of the commitments inside the window it
/// is the one in the latest block, the first by index there (READ-Q2 Q2-3: two
/// transactions under one id, both committed in the window, were both
/// counted). It pays that one, without asking any other proposer, when it is
/// in the window's last block (`N + farthest`, the walk's first block); in an
/// earlier commit block `c` only when no block below `N` in `c`'s competing
/// range proposed the id, the range starting at `max(c - farthest, 1)`. For
/// `N >= 2` that is `committed_on` none. For `N = 1` the clamp puts block 1's
/// own zone in that range for every `c` but the last (READ-Q3 Q3-1), so block
/// 1 is paid only for a commitment in `1 + farthest`. Block 0 proposes nothing
/// on any chain served (its zone counts for nothing, [`proposing_heights`]).
pub(crate) fn paid_commitment(
    window: ProposalWindow,
    proposer: i64,
    commitments: &[ProposalCommitment],
) -> Option<&ProposalCommitment> {
    let last = commitments
        .iter()
        .filter(|c| c.in_window)
        .map(|c| c.block_number)
        .max()?;
    let met = commitments
        .iter()
        .filter(|c| c.in_window && c.block_number == last)
        .min_by_key(|c| c.tx_index)?;
    let paid = met.block_number == proposer + window.farthest()
        || (proposer >= 2 && met.committed_on.is_none());
    paid.then_some(met)
}

/// [`resolve_proposals`] over the store and the node, in the store's view up
/// to `tip` (the request's pinned read): the candidates are the store's hash
/// prefix read for every id of `zone` (one iterator), the range zones
/// `zone_at`'s, which is [`canonical_zone`] or a cache of the same canonical
/// zones (`/pipeline`'s loaded chain). Errors name the block.
pub(crate) fn resolve_block_proposals(
    store: &CkbadgerStore,
    window: ProposalWindow,
    block_number: i64,
    zone: &[ZoneProposal],
    zone_at: impl FnMut(i64) -> Result<Arc<Vec<ZoneProposal>>, String>,
) -> Result<Vec<Vec<ProposalCommitment>>, String> {
    let candidates = store
        .get_tx_locations_by_hash_prefixes(
            &zone
                .iter()
                .map(|p| p.short_id.as_slice())
                .collect::<Vec<_>>(),
        )
        .map_err(|e| format!("block {block_number} proposals: {e:#}"))?;
    resolve_proposals(window, block_number, zone, &candidates, zone_at, |detail| {
        format!("block {block_number} proposals: {detail}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ckb_types::core::{BlockBuilder, EpochNumberWithFraction, UncleBlockView};
    use ckb_types::packed::ProposalShortId;
    use std::convert::Infallible;

    fn id(byte: u8) -> ProposalShortId {
        ProposalShortId::new([byte; 10])
    }

    fn uncle(number: u64, ids: &[u8], nonce: u128) -> UncleBlockView {
        let epoch = EpochNumberWithFraction::new(1, 0, 1800);
        let mut builder = BlockBuilder::default()
            .number(number.pack())
            .epoch(epoch.pack())
            .nonce(nonce.pack());
        for byte in ids {
            builder = builder.proposal(id(*byte));
        }
        builder.build().as_uncle()
    }

    fn window() -> ProposalWindow {
        ProposalWindow::new(2, 10).unwrap()
    }

    fn own(byte: u8) -> ZoneProposal {
        ZoneProposal {
            short_id: vec![byte; 10],
            uncle: None,
        }
    }

    #[test]
    fn cellbase_reward_target_is_the_finalization_delay_back_and_never_genesis() {
        // Mainnet window {2, 10}: block X pays X - 11; blocks 0..=11 pay nothing.
        assert_eq!(
            cellbase_reward_target(window(), 20_827_932),
            Some(20_827_921)
        );
        assert_eq!(cellbase_reward_target(window(), 12), Some(1));
        assert_eq!(cellbase_reward_target(window(), 11), None);
        assert_eq!(cellbase_reward_target(window(), 0), None);
    }

    #[test]
    fn earliest_proposal_is_the_first_in_the_window() {
        let zones: std::collections::HashMap<i64, Vec<ZoneProposal>> = [
            (1, vec![own(7)]),
            (3, vec![own(7)]),
            (5, vec![own(7), own(8)]),
        ]
        .into();
        let zone_of = |n: i64| Ok::<_, Infallible>(zones.get(&n).map(Vec::as_slice));

        // Commit at 12: window [2, 10]; block 1 is outside it.
        let hit = earliest_proposal_in_window(window(), 12, &[7; 10], zone_of).unwrap();
        assert_eq!(hit.map(|h| h.block_number), Some(3));
        // Commit at 4: window [-6, 2] — only blocks 0..=2 exist to ask.
        let hit = earliest_proposal_in_window(window(), 4, &[7; 10], zone_of).unwrap();
        assert_eq!(hit.map(|h| h.block_number), Some(1));
        // Commit at 6: window [-4, 4] reaches block 3 but not 5.
        let hit = earliest_proposal_in_window(window(), 6, &[8; 10], zone_of).unwrap();
        assert_eq!(hit, None);
    }

    /// ckb counts no proposal of the genesis block: its commit verifier stops
    /// at genesis and its reward walk starts a proposal range at 1 ("H(p) >
    /// H(0)"). Block 0's zone is no proposal a commitment was made on (READ-Q2,
    /// the one difference from ckb).
    #[test]
    fn earliest_proposal_is_never_the_genesis_blocks() {
        let zones: std::collections::HashMap<i64, Vec<ZoneProposal>> =
            [(0, vec![own(7)]), (1, vec![own(7)])].into();
        let zone_of = |n: i64| Ok::<_, Infallible>(zones.get(&n).map(Vec::as_slice));
        let hit = earliest_proposal_in_window(window(), 5, &[7; 10], zone_of).unwrap();
        assert_eq!(hit.map(|h| h.block_number), Some(1));
        let only_genesis: std::collections::HashMap<i64, Vec<ZoneProposal>> =
            [(0, vec![own(7)])].into();
        let hit = earliest_proposal_in_window(window(), 5, &[7; 10], |n| {
            Ok::<_, Infallible>(only_genesis.get(&n).map(Vec::as_slice))
        })
        .unwrap();
        assert_eq!(hit, None);
    }

    /// READ-Q2 Q2-6 (d): the resolver on its own, over zones and candidates
    /// handed to it. Block 100's zone: its own id 0x0A, then 0x0B carried by
    /// its uncle (number 99). Under 0x0A: one transaction committed in 103
    /// (inside the window, on 100's own proposal) and one in 113 (after the
    /// window, on 111's proposal); under 0x0B: one committed in 100 itself,
    /// before the window, on 95's proposal, and a cellbase sharing the bytes.
    /// Every range block is asked once, the zones read kept to the asked ids.
    #[test]
    fn resolve_proposals_states_every_named_transaction_its_window_and_proposal() {
        let uncle = ZoneUncle {
            index: 0,
            number: 99,
            hash: [0x99; 32],
        };
        let zone = vec![
            own(0x0A),
            ZoneProposal {
                short_id: vec![0x0B; 10],
                uncle: Some(uncle.clone()),
            },
        ];
        let hash = |id: u8, tail: u8| {
            let mut hash = [tail; 32];
            hash[..10].copy_from_slice(&[id; 10]);
            hash
        };
        let candidates = vec![
            vec![(hash(0x0A, 2), 113, 1), (hash(0x0A, 1), 103, 2)],
            vec![(hash(0x0B, 3), 100, 1), (hash(0x0B, 4), 107, 0)],
        ];
        let zones: HashMap<i64, Vec<ZoneProposal>> =
            [(95, vec![own(0x0B), own(0x0C)]), (111, vec![own(0x0A)])].into();
        let mut asked = Vec::new();
        let resolved = resolve_proposals(
            window(),
            100,
            &zone,
            &candidates,
            |n| {
                asked.push(n);
                Ok::<_, String>(Arc::new(zones.get(&n).cloned().unwrap_or_default()))
            },
            |e| e,
        )
        .unwrap();
        let mut asked_sorted = asked.clone();
        asked_sorted.sort_unstable();
        asked_sorted.dedup();
        assert_eq!(
            asked.len(),
            asked_sorted.len(),
            "each block once: {asked:?}"
        );
        // 100's range 90..=98, 103's 93..=101, 113's 103..=111; the block itself not asked
        let expected: Vec<i64> = (90..=101).filter(|n| *n != 100).chain(103..=111).collect();
        assert_eq!(asked_sorted, expected);
        assert_eq!(
            resolved,
            vec![
                vec![
                    ProposalCommitment {
                        tx_hash: hash(0x0A, 1),
                        block_number: 103,
                        tx_index: 2,
                        in_window: true,
                        committed_on: None,
                    },
                    ProposalCommitment {
                        tx_hash: hash(0x0A, 2),
                        block_number: 113,
                        tx_index: 1,
                        in_window: false,
                        committed_on: Some(ProposalHit {
                            block_number: 111,
                            uncle: None,
                        }),
                    },
                ],
                vec![ProposalCommitment {
                    tx_hash: hash(0x0B, 3),
                    block_number: 100,
                    tx_index: 1,
                    in_window: false,
                    committed_on: Some(ProposalHit {
                        block_number: 95,
                        uncle: None,
                    }),
                }],
            ]
        );
        // a commitment no block in its range proposed is the chain's rule broken
        let error = resolve_proposals(
            window(),
            100,
            &zone[..1],
            &[vec![(hash(0x0A, 5), 120, 1)]],
            |_| Ok::<_, String>(Arc::new(Vec::new())),
            |e| e,
        )
        .unwrap_err();
        assert!(
            error.contains("no block in its proposal range 110..=118"),
            "{error}"
        );
    }

    /// READ-Q2 Q2-3: ckb pays one commitment an id, the first its reward walk
    /// meets from the window's last block back: the latest block's, the first
    /// by index there; a commitment outside the window is never it.
    #[test]
    fn the_paid_commitment_is_the_latest_blocks_first_inside_the_window() {
        let at = |block_number: i64, tx_index: i32, in_window: bool| ProposalCommitment {
            tx_hash: [tx_index as u8; 32],
            block_number,
            tx_index,
            in_window,
            committed_on: None,
        };
        let paid = |proposer: i64, commitments: &[ProposalCommitment]| {
            paid_commitment(window(), proposer, commitments).cloned()
        };
        assert_eq!(paid(101, &[]), None);
        assert_eq!(paid(101, &[at(99, 1, false)]), None);
        assert_eq!(
            paid(
                101,
                &[at(103, 1, true), at(106, 1, true), at(113, 1, false)]
            ),
            Some(at(106, 1, true))
        );
        assert_eq!(
            paid(102, &[at(104, 2, true), at(104, 1, true)]),
            Some(at(104, 1, true))
        );
        // an earlier block of its range proposed it first: the id is taken out, unpaid
        let mut earlier = at(106, 1, true);
        earlier.committed_on = Some(ProposalHit {
            block_number: 99,
            uncle: None,
        });
        assert_eq!(paid(101, &[at(103, 1, true), earlier]), None);
    }

    /// READ-Q3 Q3-1: for block 1 ckb's walk clamps each commit block's
    /// competing proposal block to 1 (`max(c - farthest, 1)`), so block 1's own
    /// zone counts as an earlier proposer for every commit block but the
    /// window's last, `1 + farthest`, where no proposer is asked: ckb pays block
    /// 1 only for a commitment in block 11 (mainnet's window).
    #[test]
    fn block_one_is_paid_only_for_a_commitment_in_its_windows_last_block() {
        let at = |block_number: i64, tx_index: i32| ProposalCommitment {
            tx_hash: [tx_index as u8; 32],
            block_number,
            tx_index,
            in_window: true,
            committed_on: None,
        };
        for c in 3..=10 {
            assert_eq!(
                paid_commitment(window(), 1, &[at(c, 1)]),
                None,
                "commit in {c}"
            );
        }
        assert_eq!(paid_commitment(window(), 1, &[at(11, 1)]), Some(&at(11, 1)));
        assert_eq!(
            paid_commitment(window(), 1, &[at(3, 1), at(11, 2)]),
            Some(&at(11, 2))
        );
        // the walk meets block 11's first; one in 10 under the same id is not looked at
        assert_eq!(
            paid_commitment(window(), 1, &[at(11, 1), at(10, 1)]),
            Some(&at(11, 1))
        );
        // block 2's walk is the rule of every later block: block 1 is an earlier proposer
        assert_eq!(paid_commitment(window(), 2, &[at(10, 1)]), Some(&at(10, 1)));
    }

    /// READ-Q2 Q2-5: a canonical zone is read once by its block hash (a hash
    /// fixes the block's proposals and uncles); another hash is read; a failed
    /// read keeps nothing.
    #[test]
    fn a_zone_is_read_once_by_its_block_hash() {
        let zones = ProposalZoneCache::new();
        let mut reads = 0;
        let first = zone_by_hash(&zones, [1; 32], || {
            reads += 1;
            Ok(vec![own(7)])
        })
        .unwrap();
        let again = zone_by_hash(&zones, [1; 32], || {
            reads += 1;
            Ok(vec![own(7)])
        })
        .unwrap();
        assert_eq!(*again, vec![own(7)]);
        assert_eq!(reads, 1);
        // READ-Q3 Q3-5 a: the kept zone itself, no copy of its entries
        assert!(Arc::ptr_eq(&first, &again));
        zone_by_hash(&zones, [2; 32], || {
            reads += 1;
            Ok(Vec::new())
        })
        .unwrap();
        assert_eq!(reads, 2);
        assert!(zone_by_hash(&zones, [3; 32], || Err("unreadable".to_string())).is_err());
        let mut read_again = false;
        zone_by_hash(&zones, [3; 32], || {
            read_again = true;
            Ok(Vec::new())
        })
        .unwrap();
        assert!(read_again);
    }

    #[test]
    fn earliest_proposal_stops_on_a_source_error() {
        let err = earliest_proposal_in_window(window(), 12, &[7; 10], |n| {
            Err::<Option<Vec<ZoneProposal>>, String>(format!("block {n} unavailable"))
        })
        .unwrap_err();
        assert_eq!(err, "block 2 unavailable");
    }

    #[test]
    fn named_commitments_are_every_proposed_transaction_under_the_id_in_chain_order() {
        let short_id = [0xA2u8; 10];
        let hash = |tail: u8| {
            let mut hash = [tail; 32];
            hash[..10].copy_from_slice(&short_id);
            hash
        };
        // nothing under the id: not committed
        assert_eq!(named_commitments(&short_id, &[]), Ok(vec![]));
        // one transaction: it, wherever it was committed
        assert_eq!(
            named_commitments(&short_id, &[(hash(1), 21_120_342, 3)]),
            Ok(vec![(hash(1), 21_120_342, 3)])
        );
        // a cellbase and a genesis transaction are never proposed: not named
        assert_eq!(
            named_commitments(
                &short_id,
                &[(hash(2), 500, 0), (hash(3), 0, 1), (hash(1), 21_120_342, 3)]
            ),
            Ok(vec![(hash(1), 21_120_342, 3)])
        );
        // two proposed transactions under one id: RFC 0020 counts both proposed, and the id
        // names both, in chain order (the index answers in hash order)
        assert_eq!(
            named_commitments(
                &short_id,
                &[(hash(1), 12, 1), (hash(4), 9, 2), (hash(5), 9, 1)]
            ),
            Ok(vec![(hash(5), 9, 1), (hash(4), 9, 2), (hash(1), 12, 1)])
        );
        // an index row that is not under the id is the index's error, not a match
        assert!(named_commitments(&short_id, &[([0x11; 32], 9, 1)]).is_err());
    }

    #[test]
    fn zone_is_own_proposals_then_uncles_deduplicated() {
        let epoch = EpochNumberWithFraction::new(1, 0, 1800);
        let first_uncle = uncle(9, &[2, 3], 1);
        let second_uncle = uncle(9, &[3, 4], 2);
        let first_hash: [u8; 32] = first_uncle.hash().unpack();
        let second_hash: [u8; 32] = second_uncle.hash().unpack();
        let block = BlockBuilder::default()
            .number(10u64.pack())
            .epoch(epoch.pack())
            .proposal(id(1))
            .proposal(id(2))
            .uncle(first_uncle)
            .uncle(second_uncle)
            .build();

        let zone = block_proposal_zone(&block);
        let ids: Vec<u8> = zone.iter().map(|p| p.short_id[0]).collect();
        // 2 is the block's own (not the first uncle's); 3 belongs to the first
        // uncle that lists it; 4 to the second.
        assert_eq!(ids, vec![1, 2, 3, 4]);
        assert_eq!(zone[0].uncle, None);
        assert_eq!(zone[1].uncle, None);
        assert_eq!(
            zone[2].uncle,
            Some(ZoneUncle {
                index: 0,
                number: 9,
                hash: first_hash
            })
        );
        assert_eq!(
            zone[3].uncle,
            Some(ZoneUncle {
                index: 1,
                number: 9,
                hash: second_hash
            })
        );
    }
}
