//! Fiber Network lock identification: which cells are channel cells.
//!
//! Lock args are not validated when a cell is created, so anyone can create a
//! cell whose lock code hash is the Fiber funding or commitment lock with any
//! args, hash type, type script and data. The shape of those bytes is
//! therefore never an indexer invariant. Whether a cell IS a Fiber channel
//! cell — its role — is decided here, by ONE function, [`fiber_cell_role`],
//! from the cell's own bytes and the network the store is of. A cell either
//! fits a layout some deployment of its network's lock itself accepts — then
//! it is a funding or commitment cell — or it is an ordinary cell: indexed
//! like any other, never opening, closing or tracking a channel. The live
//! detector and writer, the bulk reducer and the API evidence all call it and
//! nothing else; the API's lock-args display decodes a lock script (not a
//! cell) with its layout step, [`parse_commitment_lock`].
//!
//! The role is decided in two steps, so a cell whose lock is not a Fiber lock
//! costs only the registry's one pair lookup (the bulk hot path): first the
//! lock's pair on the network (`PROTOCOL_REGISTRY.protocol_on`: the network's
//! own Type IDs by `type`, and each registered binary by data, data1 and
//! data2 on either network), and only on a hit the args layout and, for a
//! typed funding cell, its data size.
//!
//! The layouts are the deployed upstream lock sources (nervosnetwork/
//! fiber-scripts), every deployment under the same Type ID code hashes below:
//!
//! | Deployment (mainnet / testnet)                       | commitment-lock args          |
//! | ---------------------------------------------------- | ----------------------------- |
//! | — / 2024-05-13, 2024-06-14, 2024-06-28 (P2WSH)        | 20 (witness-script hash)      |
//! | v1 2025-02-28, v2 2025-04-14 / 2024-09-14, v3, v4     | 36, or 56 (pending-HTLC hash) |
//! | v0.6.0 2026-01-14 / 2025-11-25                        | 57                            |
//! | 0.7.0 2026-11-09 / 2026-10-21                         | 57, or 58 ending in 0x01      |
//!
//! The 20-byte P2WSH commitment (testnet only, before the daric redesign of
//! 2024-08-16; fiber-scripts ed176dfe49, 73709c6b68, 400a3d5c89) is the
//! blake2b-160 of the witness script that carries the delay and the keys; the
//! args alone carry no pubkey hash, delay or version, so a channel tracked
//! through one has no delay here. Only the testnet Type ID ran it: under each
//! registered binary by a data hash type (the commitment lock's four, v1
//! `ff746c65`, v2 `f5e5879b`, v0.6.0 `7e35b1d7` and 0.7.0 `af248aab`, none of
//! which accepts it) and on mainnet, which never deployed it, 20-byte
//! commitment args are an ordinary cell.
//! Every deployed funding lock reads `args[0..20]` and ignores the rest.

use anyhow::{bail, Result};

use crate::parser::registry::{Network, ProtocolScript, PROTOCOL_REGISTRY};
// Mainnet code hashes
pub const FUNDING_LOCK_CODE_HASH_MAINNET: &str =
    "0xe45b1f8f21bff23137035a3ab751d75b36a981deec3e7820194b9c042967f4f1";
pub const COMMITMENT_LOCK_CODE_HASH_MAINNET: &str =
    "0x2d45c4d3ed3e942f1945386ee82a5d1b7e4bb16d7fe1ab015421174ab747406c";

// Testnet code hashes
pub const FUNDING_LOCK_CODE_HASH_TESTNET: &str =
    "0x6c67887fe201ee0c7853f1682c0b77c0e6214044c156c7558269390a8afa6d7c";
pub const COMMITMENT_LOCK_CODE_HASH_TESTNET: &str =
    "0x740dee83f87c6f309824d8fd3fbdd3c8380ee6fc9acc90b1a748438afcdf81d8";

/// Decode a `0x`-prefixed 64-digit hex constant at compile time.
const fn code_hash_bytes(hex: &str) -> [u8; 32] {
    const fn nibble(digit: u8) -> u8 {
        match digit {
            b'0'..=b'9' => digit - b'0',
            b'a'..=b'f' => digit - b'a' + 10,
            _ => panic!("Fiber code hash constant must be lowercase hex"),
        }
    }
    let bytes = hex.as_bytes();
    assert!(bytes.len() == 66 && bytes[0] == b'0' && bytes[1] == b'x');
    let mut out = [0u8; 32];
    let mut i = 0;
    while i < 32 {
        out[i] = (nibble(bytes[2 + 2 * i]) << 4) | nibble(bytes[3 + 2 * i]);
        i += 1;
    }
    out
}

/// The testnet commitment lock's Type ID: the one deployment that ran the
/// 20-byte P2WSH layout.
const COMMITMENT_TESTNET: [u8; 32] = code_hash_bytes(COMMITMENT_LOCK_CODE_HASH_TESTNET);

/// The commitment-lock features byte of the 58-byte layout:
/// `FEATURE_ONCHAIN_FULL_PAYMENT_HASH`, the only value the 0.7.0 lock accepts
/// (`resolve_htlc_layout`: `58 if args[57] == 0x01`).
pub const FEATURE_ONCHAIN_FULL_PAYMENT_HASH: u8 = 0x01;

/// Funding-lock args as every deployed funding lock reads them:
/// `pubkey_hash.copy_from_slice(&args[0..20])`. Bytes after the first 20 are
/// ignored by the lock, so they are ignored here too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FundingLockArgs<'a> {
    /// Blake2b-160 of the channel's aggregated public key (`args[0..20]`).
    pub pubkey_hash: &'a [u8; 20],
}

/// The commitment-lock args layouts deployed versions accept; see the module
/// table. The common head (`args[0..36]`) is in [`CommitmentLockArgs`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitmentLockLayout<'a> {
    /// 36 bytes (daric locks, mainnet v1–v2): no pending HTLCs.
    Legacy36,
    /// 56 bytes (daric locks, mainnet v1–v2): `args[36..56]` is the
    /// blake2b-160 of the pending HTLCs the unlock witness reveals.
    Legacy56 { pending_htlcs_hash: &'a [u8; 20] },
    /// 57 bytes (v0.6.0 onward; 0.7.0's "legacy" HTLC layout):
    /// `args[36..56]` settlement script hash, `args[56]` settlement flag
    /// (0x00 first settlement, anything else a later one).
    Full57 {
        settlement_hash: &'a [u8; 20],
        settlement_flag: u8,
    },
    /// 58 bytes (0.7.0 "v1" HTLC layout): the 57-byte fields plus the
    /// features byte [`FEATURE_ONCHAIN_FULL_PAYMENT_HASH`].
    Full58 {
        settlement_hash: &'a [u8; 20],
        settlement_flag: u8,
    },
}

impl CommitmentLockLayout<'_> {
    /// The layout's name in API responses (`lockFormat`).
    pub fn name(&self) -> &'static str {
        match self {
            Self::Legacy36 => "legacy36",
            Self::Legacy56 { .. } => "legacy56",
            Self::Full57 { .. } => "full57",
            Self::Full58 { .. } => "full58",
        }
    }
}

/// Commitment-lock args that fit a deployed layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommitmentLockArgs<'a> {
    /// `args[0..20]`: blake2b-160 of the commitment's public key.
    pub pubkey_hash: &'a [u8; 20],
    /// `args[20..28]`, little-endian: the delay as a CKB `since` value. The
    /// lock reads it only on settlement paths (never on revocation), so any
    /// value is accepted here.
    pub delay_epoch: u64,
    /// `args[28..36]`, big-endian: the commitment version (the lock compares
    /// the eight bytes lexicographically).
    pub version: u64,
    pub layout: CommitmentLockLayout<'a>,
}

impl<'a> CommitmentLockArgs<'a> {
    /// The settlement script hash of the 57- and 58-byte layouts.
    pub fn settlement_hash(&self) -> Option<&'a [u8; 20]> {
        match self.layout {
            CommitmentLockLayout::Full57 {
                settlement_hash, ..
            }
            | CommitmentLockLayout::Full58 {
                settlement_hash, ..
            } => Some(settlement_hash),
            CommitmentLockLayout::Legacy36 | CommitmentLockLayout::Legacy56 { .. } => None,
        }
    }

    /// The settlement flag of the 57- and 58-byte layouts.
    pub fn settlement_flag(&self) -> Option<u8> {
        match self.layout {
            CommitmentLockLayout::Full57 {
                settlement_flag, ..
            }
            | CommitmentLockLayout::Full58 {
                settlement_flag, ..
            } => Some(settlement_flag),
            CommitmentLockLayout::Legacy36 | CommitmentLockLayout::Legacy56 { .. } => None,
        }
    }
}

/// Whether the lock pair runs a Fiber funding lock on `network`: a
/// prefilter of the activity detector's batch scan. Whether a cell is a
/// funding cell is [`fiber_cell_role`]'s alone.
pub fn is_funding_lock(
    network: crate::parser::registry::Network,
    code_hash: &[u8],
    hash_type: i16,
) -> bool {
    PROTOCOL_REGISTRY.is_on(network, code_hash, hash_type, ProtocolScript::FiberFunding)
}

/// Whether the lock pair runs a Fiber commitment lock on `network`: a
/// prefilter, as [`is_funding_lock`].
pub fn is_commitment_lock(
    network: crate::parser::registry::Network,
    code_hash: &[u8],
    hash_type: i16,
) -> bool {
    PROTOCOL_REGISTRY.is_on(
        network,
        code_hash,
        hash_type,
        ProtocolScript::FiberCommitment,
    )
}

/// Whether the lock pair runs a Fiber lock (funding or commitment) on
/// `network`: [`fiber_cell_role`]'s first step alone, for a builder that
/// scans a transaction before it allocates anything.
pub fn is_fiber_lock_on(network: Network, code_hash: &[u8], hash_type: i16) -> bool {
    matches!(
        PROTOCOL_REGISTRY.protocol_on(network, code_hash, hash_type),
        Some(ProtocolScript::FiberFunding | ProtocolScript::FiberCommitment)
    )
}

/// Byte width of the UDT amount prefix carried by a UDT-funded funding cell:
/// THE length of a UDT cell's amount, [`UdtParser::AMOUNT_BYTES`], by
/// definition (re-sync round B, round 2, R3). The role function calls a typed
/// cell shorter than this ordinary, and the amount parse reads one of this
/// length or longer, so the two never disagree: a typed funding cell the role
/// function accepts always holds an amount.
///
/// [`UdtParser::AMOUNT_BYTES`]: crate::parser::udt::UdtParser::AMOUNT_BYTES
pub const FUNDING_UDT_AMOUNT_LEN: usize = crate::parser::udt::UdtParser::AMOUNT_BYTES;

/// Parse the token amount held by a UDT-funded Fiber funding cell.
///
/// Every CKB UDT standard seen funding a Fiber channel encodes the amount as a
/// 16-byte little-endian prefix of cell data. Verified against live funding
/// cells of all four kinds present on chain (xUDT `0x25c29dc3…`, USDI
/// `0xcc9dc33e…`, Stable++ Asset `0x1142755a…`, sUDT `0xc5e5dcf2…`).
///
/// This is the single parse path for funding-cell UDT amounts, shared by the
/// live detector and the bulk reducer. Returns `None` when the data is too
/// short to hold an amount; [`fiber_cell_role`] never calls a typed cell
/// whose data is that short a funding cell, so a caller that gets `None` for
/// a cell the role function accepted has found an indexer bug.
pub fn parse_funding_udt_amount(data: &[u8]) -> Option<u128> {
    crate::parser::udt::UdtParser::parse_amount(data)
}

/// The funding-lock args every deployed funding lock accepts: at least 20
/// bytes, of which it reads the first 20. `None` for shorter args, which no
/// funding lock can ever unlock (`&args[0..20]` aborts the script).
pub fn parse_funding_lock_args(args: &[u8]) -> Option<FundingLockArgs<'_>> {
    args.first_chunk::<20>()
        .map(|pubkey_hash| FundingLockArgs { pubkey_hash })
}

/// The funding-cell layout step of [`fiber_cell_role`] (whose first step
/// already found the lock's pair a funding lock on the network): its args
/// must fit [`parse_funding_lock_args`], and a cell that carries a type
/// script funds a UDT channel, so its data (`data_len` bytes) must hold the
/// 16-byte little-endian amount. `None`: an ordinary cell, never a channel.
fn parse_funding_cell(
    lock_args: &[u8],
    typed: bool,
    data_len: usize,
) -> Option<FundingLockArgs<'_>> {
    if typed && data_len < FUNDING_UDT_AMOUNT_LEN {
        return None;
    }
    parse_funding_lock_args(lock_args)
}

/// The commitment-lock args layouts that carry a pubkey hash, delay and
/// version in the args (36, 56, 57, or 58 bytes ending in
/// [`FEATURE_ONCHAIN_FULL_PAYMENT_HASH`]); `None` for anything else. The
/// layouts a deployment accepted, the testnet P2WSH one included, are
/// [`parse_commitment_lock`]'s; a cell's role is [`fiber_cell_role`]'s.
pub fn parse_commitment_lock_args(args: &[u8]) -> Option<CommitmentLockArgs<'_>> {
    let (head, rest) = args.split_first_chunk::<36>()?;
    let layout = match rest.len() {
        0 => CommitmentLockLayout::Legacy36,
        20 => CommitmentLockLayout::Legacy56 {
            pending_htlcs_hash: rest.first_chunk::<20>()?,
        },
        21 | 22 => {
            let (settlement_hash, tail) = rest.split_first_chunk::<20>()?;
            match *tail {
                [settlement_flag] => CommitmentLockLayout::Full57 {
                    settlement_hash,
                    settlement_flag,
                },
                [settlement_flag, FEATURE_ONCHAIN_FULL_PAYMENT_HASH] => {
                    CommitmentLockLayout::Full58 {
                        settlement_hash,
                        settlement_flag,
                    }
                }
                _ => return None,
            }
        }
        _ => return None,
    };
    let (pubkey_hash, tail) = head.split_first_chunk::<20>()?;
    let (delay, version) = tail.split_first_chunk::<8>()?;
    Some(CommitmentLockArgs {
        pubkey_hash,
        delay_epoch: u64::from_le_bytes(*delay),
        version: u64::from_be_bytes(*version.first_chunk::<8>()?),
        layout,
    })
}

/// A commitment lock's args, in one of the layouts its deployments accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitmentLock<'a> {
    /// The 2024 testnet P2WSH lock (fiber-scripts ed176dfe49 / 73709c6b68 /
    /// 400a3d5c89): exactly 20 bytes, `blake2b_256(witness_script)[0..20]`.
    /// The delay and the keys are in the witness script, revealed only by
    /// the spend, so these args carry none.
    WitnessScriptHash(&'a [u8; 20]),
    /// Every later lock: a pubkey hash, the delay and the version in the
    /// args, then the layout's tail.
    Args(CommitmentLockArgs<'a>),
}

impl CommitmentLock<'_> {
    /// The delay `since` value the args carry; `None` for the P2WSH layout,
    /// whose delay is in the witness script.
    pub fn delay_epoch(&self) -> Option<u64> {
        match self {
            Self::WitnessScriptHash(_) => None,
            Self::Args(args) => Some(args.delay_epoch),
        }
    }

    /// The layout's name in API responses (`lockFormat`).
    pub fn layout_name(&self) -> &'static str {
        match self {
            Self::WitnessScriptHash(_) => "p2wsh20",
            Self::Args(args) => args.layout.name(),
        }
    }
}

/// The commitment-lock args the deployment under `code_hash` accepted: the
/// layouts of [`parse_commitment_lock_args`], plus the 20-byte P2WSH layout
/// under the testnet Type ID, the only one that ran it. This is the layout
/// step of [`fiber_cell_role`]; on its own it decodes a lock script's args
/// (the API's lock-args display), not a cell's role.
pub fn parse_commitment_lock<'a>(code_hash: &[u8], args: &'a [u8]) -> Option<CommitmentLock<'a>> {
    if code_hash == COMMITMENT_TESTNET.as_slice() {
        if let Ok(witness_script_hash) = <&[u8; 20]>::try_from(args) {
            return Some(CommitmentLock::WitnessScriptHash(witness_script_hash));
        }
    }
    parse_commitment_lock_args(args).map(CommitmentLock::Args)
}

/// What a cell is in the Fiber protocol, decided by [`fiber_cell_role`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FiberCellRole<'a> {
    /// A channel funding cell: its creation opens a channel, its spend
    /// closes it.
    Funding(FundingLockArgs<'a>),
    /// A channel commitment cell (which channel, if any, is the sync paths'
    /// business: only a commitment created by a tracked channel input is
    /// tracked).
    Commitment(CommitmentLock<'a>),
    /// Any other cell, including one naming a Fiber lock whose pair runs no
    /// Fiber lock on the network or whose bytes no deployed lock accepts.
    Ordinary,
}

/// THE Fiber role of a cell: the one arbiter every caller uses, the same at
/// the cell's creation and at its spend (its own bytes, the store's network).
///
/// Two steps. First the registry's one lookup of the lock's pair on
/// `network` (`PROTOCOL_REGISTRY.protocol_on`): a cell whose lock pair runs
/// no Fiber lock there — any other lock, the other network's Fiber Type ID,
/// a Fiber code hash by a hash type nothing is registered at — is `Ordinary`
/// before any other argument is read. Then, on a hit: the args must fit a
/// layout that deployment accepted ([`parse_commitment_lock`] for a
/// commitment lock), and a funding cell that carries a type script (`typed`)
/// funds a UDT channel, so its data (`data_size` bytes) must hold the 16-byte
/// amount.
///
/// `Err` only for a negative `data_size` on a funding-lock cell: the caller's
/// own cell facts contradicting themselves, never a chain shape.
#[inline]
pub fn fiber_cell_role<'a>(
    network: Network,
    lock_code_hash: &[u8],
    lock_hash_type: i16,
    lock_args: &'a [u8],
    typed: bool,
    data_size: i32,
) -> Result<FiberCellRole<'a>> {
    match PROTOCOL_REGISTRY.protocol_on(network, lock_code_hash, lock_hash_type) {
        Some(ProtocolScript::FiberFunding) => {
            let Ok(data_len) = usize::try_from(data_size) else {
                bail!("Fiber funding-lock cell has a negative data_size {data_size}");
            };
            Ok(parse_funding_cell(lock_args, typed, data_len)
                .map_or(FiberCellRole::Ordinary, FiberCellRole::Funding))
        }
        Some(ProtocolScript::FiberCommitment) => {
            Ok(parse_commitment_lock(lock_code_hash, lock_args)
                .map_or(FiberCellRole::Ordinary, FiberCellRole::Commitment))
        }
        _ => Ok(FiberCellRole::Ordinary),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rpc::parse_hex_to_bytes;

    // --- is_funding_lock tests ---

    #[test]
    fn test_is_funding_lock_mainnet() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = parse_hex_to_bytes(FUNDING_LOCK_CODE_HASH_MAINNET);
        assert!(is_funding_lock(network, &code_hash, 1));
    }

    #[test]
    fn test_is_funding_lock_testnet() {
        let network = crate::parser::registry::Network::Testnet;
        let code_hash = parse_hex_to_bytes(FUNDING_LOCK_CODE_HASH_TESTNET);
        assert!(is_funding_lock(network, &code_hash, 1));
    }

    #[test]
    fn test_is_funding_lock_rejects_commitment_hash() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = parse_hex_to_bytes(COMMITMENT_LOCK_CODE_HASH_MAINNET);
        assert!(!is_funding_lock(network, &code_hash, 1));
    }

    #[test]
    fn test_is_funding_lock_rejects_zero() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = vec![0u8; 32];
        assert!(!is_funding_lock(network, &code_hash, 1));
    }

    // --- is_commitment_lock tests ---

    #[test]
    fn test_is_commitment_lock_mainnet() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = parse_hex_to_bytes(COMMITMENT_LOCK_CODE_HASH_MAINNET);
        assert!(is_commitment_lock(network, &code_hash, 1));
    }

    #[test]
    fn test_is_commitment_lock_testnet() {
        let network = crate::parser::registry::Network::Testnet;
        let code_hash = parse_hex_to_bytes(COMMITMENT_LOCK_CODE_HASH_TESTNET);
        assert!(is_commitment_lock(network, &code_hash, 1));
    }

    #[test]
    fn test_is_commitment_lock_rejects_funding_hash() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = parse_hex_to_bytes(FUNDING_LOCK_CODE_HASH_MAINNET);
        assert!(!is_commitment_lock(network, &code_hash, 1));
    }

    #[test]
    fn test_is_commitment_lock_rejects_zero() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = vec![0u8; 32];
        assert!(!is_commitment_lock(network, &code_hash, 1));
    }

    // --- the Fiber lock pairs, by network (re-sync round E, round 3, H2) ---
    //
    // RE-POINTED: these held `all_fiber_lock_code_hashes()`, a list of both
    // networks' references that no production code asked (rule 1 leaves no
    // lookup over both networks together). Each now asks the lookup
    // production asks, by network, and holds of each network what it held of
    // both.

    /// Each network's Fiber lock references by `type`.
    fn fiber_type_references(network: Network) -> Vec<(Vec<u8>, ProtocolScript)> {
        PROTOCOL_REGISTRY
            .protocol_pairs_on(network)
            .filter(|((_, hash_type), protocol)| {
                *hash_type == 1
                    && matches!(
                        protocol,
                        ProtocolScript::FiberFunding | ProtocolScript::FiberCommitment
                    )
            })
            .map(|((code_hash, _), protocol)| (code_hash.to_vec(), protocol))
            .collect()
    }

    #[test]
    fn test_fiber_lock_references_count_two_on_each_network() {
        for network in [Network::Mainnet, Network::Testnet] {
            assert_eq!(fiber_type_references(network).len(), 2, "{network:?}");
        }
    }

    #[test]
    fn test_fiber_lock_references_contain_both_locks_on_each_network() {
        for (network, funding, commitment) in [
            (
                Network::Mainnet,
                FUNDING_LOCK_CODE_HASH_MAINNET,
                COMMITMENT_LOCK_CODE_HASH_MAINNET,
            ),
            (
                Network::Testnet,
                FUNDING_LOCK_CODE_HASH_TESTNET,
                COMMITMENT_LOCK_CODE_HASH_TESTNET,
            ),
        ] {
            let references = fiber_type_references(network);
            assert!(
                references.contains(&(parse_hex_to_bytes(funding), ProtocolScript::FiberFunding))
            );
            assert!(references.contains(&(
                parse_hex_to_bytes(commitment),
                ProtocolScript::FiberCommitment
            )));
            assert!(is_fiber_lock_on(network, &parse_hex_to_bytes(funding), 1));
            assert!(is_fiber_lock_on(
                network,
                &parse_hex_to_bytes(commitment),
                1
            ));
        }
    }

    /// Each Fiber lock reference of the metadata is a 32-byte hash, read
    /// where the metadata's string is read (the bundled files the registry is
    /// built from), on each network that lists the lock. Re-sync round E,
    /// round 6, M6: it read the registry's keys, `[u8; 32]`, so it could not
    /// fail.
    #[test]
    fn test_fiber_lock_references_are_32_bytes_on_each_network() {
        let mut read = Vec::new();
        for script in crate::label_import::bundled::script_labels() {
            let slug = script.metadata_slug.clone().unwrap_or_default();
            if slug != "fiber-funding-lock" && slug != "fiber-commitment-lock" {
                continue;
            }
            for (network, listed) in [("mainnet", &script.mainnet), ("testnet", &script.testnet)] {
                for version in listed.iter().flat_map(|listed| &listed.versions) {
                    let reference = parse_hex_to_bytes(&version.canonical_ref_hash);
                    assert_eq!(
                        reference.len(),
                        32,
                        "{slug} {network}: reference {} is not a 32-byte hash",
                        version.canonical_ref_hash
                    );
                    read.push((slug.clone(), network));
                }
            }
        }
        for lock in ["fiber-funding-lock", "fiber-commitment-lock"] {
            for network in ["mainnet", "testnet"] {
                assert!(
                    read.iter().any(|(slug, at)| slug == lock && *at == network),
                    "no {lock} reference listed on {network}"
                );
            }
        }
    }

    // --- parse_funding_lock_args / parse_funding_cell tests ---

    #[test]
    fn test_parse_funding_lock_args_valid() {
        let pubkey_hash = [0xAA; 20];
        let parsed = parse_funding_lock_args(&pubkey_hash).unwrap();
        assert_eq!(parsed.pubkey_hash, &pubkey_hash);
    }

    /// Every deployed funding lock reads `args[0..20]` and ignores the rest
    /// (fiber-scripts funding-lock `pubkey_hash.copy_from_slice(&args[0..20])`),
    /// so longer args are funding args with the same pubkey hash.
    #[test]
    fn test_parse_funding_lock_args_with_extra_bytes() {
        let mut args = vec![0xBB; 20];
        args.extend_from_slice(&[0xFF; 10]); // extra bytes beyond 20
        let parsed = parse_funding_lock_args(&args).unwrap();
        assert_eq!(parsed.pubkey_hash, &[0xBB; 20]);
    }

    #[test]
    fn test_parse_funding_lock_args_too_short() {
        let args = vec![0xAA; 19];
        assert!(parse_funding_lock_args(&args).is_none());
    }

    #[test]
    fn test_parse_funding_lock_args_empty() {
        assert!(parse_funding_lock_args(&[]).is_none());
    }

    #[test]
    fn funding_cell_untyped_needs_only_the_args() {
        let args = [0xAA; 20];
        assert_eq!(
            parse_funding_cell(&args, false, 0).unwrap().pubkey_hash,
            &args
        );
        assert!(parse_funding_cell(&args[..19], false, 0).is_none());
    }

    /// R3 of re-sync round B, round 2: the role function's data-size rule and
    /// the amount parse are one length, so at every data length a typed
    /// funding cell is a funding cell exactly when its amount parses (the
    /// shape builders' "accepted by the role function but its data cannot
    /// hold…" error is unreachable).
    #[test]
    fn a_typed_funding_cell_is_a_funding_cell_exactly_when_its_amount_parses() {
        let args = [0xAA; 20];
        for len in 0..=FUNDING_UDT_AMOUNT_LEN * 2 {
            let data = vec![0x01u8; len];
            assert_eq!(
                parse_funding_cell(&args, true, len).is_some(),
                parse_funding_udt_amount(&data).is_some(),
                "data length {len}"
            );
        }
    }

    #[test]
    fn funding_cell_typed_needs_data_that_holds_the_udt_amount() {
        let args = [0xAA; 20];
        assert!(parse_funding_cell(&args, true, FUNDING_UDT_AMOUNT_LEN - 1).is_none());
        assert!(parse_funding_cell(&args, true, 8).is_none());
        assert!(parse_funding_cell(&args, true, 0).is_none());
        assert!(parse_funding_cell(&args, true, FUNDING_UDT_AMOUNT_LEN).is_some());
        assert!(parse_funding_cell(&args, true, 24).is_some());
        assert!(parse_funding_cell(&args[..5], true, FUNDING_UDT_AMOUNT_LEN).is_none());
    }

    // --- parse_commitment_lock_args tests ---

    fn commitment_args_of_len(len: usize) -> Vec<u8> {
        let mut args = vec![0x11; 20];
        args.extend_from_slice(&0xa000_0100_0000_0001u64.to_le_bytes());
        args.extend_from_slice(&1u64.to_be_bytes());
        args.resize(len.max(36), 0x22);
        args.truncate(len);
        args
    }

    #[test]
    fn test_parse_commitment_lock_args_valid() {
        let mut args = Vec::with_capacity(57);
        let pubkey_hash = [0x11; 20];
        args.extend_from_slice(&pubkey_hash);

        let delay_epoch: u64 = 0x2000_0400_0000_0006; // example epoch value
        args.extend_from_slice(&delay_epoch.to_le_bytes());

        let version: u64 = 1;
        args.extend_from_slice(&version.to_be_bytes());

        let settlement_hash = [0x22; 20];
        args.extend_from_slice(&settlement_hash);

        let settlement_flag: u8 = 0x01;
        args.push(settlement_flag);

        assert_eq!(args.len(), 57);

        let parsed = parse_commitment_lock_args(&args).unwrap();
        assert_eq!(parsed.pubkey_hash, &pubkey_hash);
        assert_eq!(parsed.delay_epoch, delay_epoch);
        assert_eq!(parsed.version, version);
        assert_eq!(
            parsed.layout,
            CommitmentLockLayout::Full57 {
                settlement_hash: &settlement_hash,
                settlement_flag,
            }
        );
        assert_eq!(parsed.settlement_hash(), Some(&settlement_hash));
        assert_eq!(parsed.settlement_flag(), Some(settlement_flag));
    }

    #[test]
    fn test_parse_commitment_lock_args_short_format() {
        // 36-byte format: pubkey_hash(20) + delay_epoch(8) + version(8)
        let mut args = Vec::with_capacity(36);
        let pubkey_hash = [0x55; 20];
        args.extend_from_slice(&pubkey_hash);

        let delay_epoch: u64 = 42;
        args.extend_from_slice(&delay_epoch.to_le_bytes());

        let version: u64 = 3;
        args.extend_from_slice(&version.to_be_bytes());

        assert_eq!(args.len(), 36);

        let parsed = parse_commitment_lock_args(&args).unwrap();
        assert_eq!(parsed.pubkey_hash, &pubkey_hash);
        assert_eq!(parsed.delay_epoch, delay_epoch);
        assert_eq!(parsed.version, version);
        assert_eq!(parsed.layout, CommitmentLockLayout::Legacy36);
        assert_eq!(parsed.settlement_hash(), None);
        assert_eq!(parsed.settlement_flag(), None);
    }

    /// The daric locks (mainnet v1-v2) accept 56 bytes: the 36-byte head plus
    /// the blake2b-160 of the pending HTLCs (their ArgsLenError is
    /// `args.len() != 36 && args.len() != 56`).
    #[test]
    fn commitment_args_56_carry_the_pending_htlcs_hash() {
        let mut args = commitment_args_of_len(36);
        args.extend_from_slice(&[0x77; 20]);
        let parsed = parse_commitment_lock_args(&args).unwrap();
        assert_eq!(
            parsed.layout,
            CommitmentLockLayout::Legacy56 {
                pending_htlcs_hash: &[0x77; 20],
            }
        );
        assert_eq!(parsed.settlement_hash(), None);
        assert_eq!(parsed.settlement_flag(), None);
        assert_eq!(parsed.pubkey_hash, &[0x11; 20]);
    }

    /// The 0.7.0 lock's v1 layout: 58 bytes ending in
    /// FEATURE_ONCHAIN_FULL_PAYMENT_HASH; settlement hash and flag as in 57.
    #[test]
    fn commitment_args_58_with_full_payment_hash_feature() {
        let mut args = commitment_args_of_len(36);
        args.extend_from_slice(&[0x33; 20]);
        args.push(0x00);
        args.push(FEATURE_ONCHAIN_FULL_PAYMENT_HASH);
        let parsed = parse_commitment_lock_args(&args).unwrap();
        assert_eq!(
            parsed.layout,
            CommitmentLockLayout::Full58 {
                settlement_hash: &[0x33; 20],
                settlement_flag: 0x00,
            }
        );
        assert_eq!(parsed.settlement_flag(), Some(0x00));
    }

    /// Lengths between the deployed layouts fit no lock (the old
    /// `test_parse_commitment_lock_args_between_short_and_full` accepted 40
    /// bytes as the 36-byte format).
    #[test]
    fn commitment_args_between_layouts_are_rejected() {
        for len in [21, 35, 37, 40, 55] {
            assert!(
                parse_commitment_lock_args(&commitment_args_of_len(len)).is_none(),
                "{len}-byte args fit no deployed commitment-lock layout"
            );
        }
    }

    /// No deployed lock accepts more than 58 bytes (the old
    /// `test_parse_commitment_lock_args_with_extra_bytes` accepted 60 bytes as
    /// the 57-byte format).
    #[test]
    fn commitment_args_longer_than_58_are_rejected() {
        for len in [59, 60, 64] {
            assert!(
                parse_commitment_lock_args(&commitment_args_of_len(len)).is_none(),
                "{len}-byte args fit no deployed commitment-lock layout"
            );
        }
    }

    #[test]
    fn commitment_args_58_need_the_full_payment_hash_feature() {
        for features in [0x00u8, 0x02, 0xff] {
            let mut args = commitment_args_of_len(57);
            args.push(features);
            assert!(
                parse_commitment_lock_args(&args).is_none(),
                "58-byte args with features 0x{features:02x} are rejected by the 0.7.0 lock"
            );
        }
    }

    /// The 20-byte P2WSH commitment of the 2024 testnet deployments carries
    /// no pubkey hash, delay or version, so it is not one of these layouts:
    /// it is [`parse_commitment_lock`]'s testnet-only layout (lane "re-sync
    /// round B", rule 1; was `commitment_args_20_byte_p2wsh_is_not_modelled`,
    /// the same assertion, renamed: the layout is modelled now, elsewhere).
    #[test]
    fn commitment_args_parser_has_no_20_byte_layout() {
        assert!(parse_commitment_lock_args(&[0x44; 20]).is_none());
    }

    #[test]
    fn test_parse_commitment_lock_args_too_short() {
        let args = vec![0u8; 35]; // one byte short of minimum
        assert!(parse_commitment_lock_args(&args).is_none());
    }

    #[test]
    fn test_parse_commitment_lock_args_empty() {
        assert!(parse_commitment_lock_args(&[]).is_none());
    }

    #[test]
    fn test_parse_commitment_lock_args_zero_values() {
        let args = vec![0u8; 57];
        let parsed = parse_commitment_lock_args(&args).unwrap();
        assert_eq!(parsed.pubkey_hash, &[0u8; 20]);
        assert_eq!(parsed.delay_epoch, 0);
        assert_eq!(parsed.version, 0);
        assert_eq!(parsed.settlement_hash(), Some(&[0u8; 20]));
        assert_eq!(parsed.settlement_flag(), Some(0));
    }

    #[test]
    fn test_parse_commitment_lock_args_endianness() {
        let mut args = Vec::with_capacity(57);
        args.extend_from_slice(&[0u8; 20]); // pubkey_hash

        // delay_epoch = 0x0102030405060708 in LE
        let delay_bytes: [u8; 8] = [0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01];
        args.extend_from_slice(&delay_bytes);

        // version = 0x0102030405060708 in BE
        let version_bytes: [u8; 8] = [0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08];
        args.extend_from_slice(&version_bytes);

        args.extend_from_slice(&[0u8; 20]); // settlement_hash
        args.push(0); // settlement_flag

        let parsed = parse_commitment_lock_args(&args).unwrap();
        assert_eq!(parsed.delay_epoch, 0x0102030405060708);
        assert_eq!(parsed.version, 0x0102030405060708);
    }

    /// Real mainnet commitment args: the 36-byte force close 0x2bce4f4c…
    /// (block 15676315) and the 58-byte 0.7.0 partial settlement 0x255f83e7…
    /// (block 20967938, channel 0xe1a939e4…).
    #[test]
    fn commitment_args_real_mainnet_vectors() {
        let short = parse_hex_to_bytes(
            "0xac47cad13bef8a2b025abb8726b72bc59d6ffdef06000000000100a00000000000000000",
        );
        let parsed = parse_commitment_lock_args(&short).unwrap();
        assert_eq!(parsed.layout.name(), "legacy36");
        assert_eq!(parsed.delay_epoch, 11_529_216_145_580_097_542);
        assert_eq!(parsed.version, 0);

        let v1 = parse_hex_to_bytes(
            "0x5c494edc86cce3a4d5692364453193e6ed9c695401000000000100a00000000000000002f4bb16e4d4b49bb983db6d5ec191cd860c06712b0101",
        );
        let parsed = parse_commitment_lock_args(&v1).unwrap();
        assert_eq!(parsed.layout.name(), "full58");
        assert_eq!(
            parsed.pubkey_hash.as_slice(),
            parse_hex_to_bytes("0x5c494edc86cce3a4d5692364453193e6ed9c6954")
        );
        assert_eq!(parsed.delay_epoch, 11_529_216_145_580_097_537);
        assert_eq!(parsed.version, 2);
        assert_eq!(
            parsed.settlement_hash().unwrap().as_slice(),
            parse_hex_to_bytes("0xf4bb16e4d4b49bb983db6d5ec191cd860c06712b")
        );
        assert_eq!(parsed.settlement_flag(), Some(0x01));
    }

    #[test]
    fn commitment_layout_names() {
        let head = commitment_args_of_len(36);
        let with = |tail: &[u8]| [head.as_slice(), tail].concat();
        let name = |args: &[u8]| parse_commitment_lock_args(args).unwrap().layout.name();
        assert_eq!(name(&head), "legacy36");
        assert_eq!(name(&with(&[0; 20])), "legacy56");
        assert_eq!(name(&with(&[0; 21])), "full57");
        assert_eq!(name(&with(&[[0; 21].as_slice(), &[1]].concat())), "full58");
    }

    // --- fiber_cell_role / parse_commitment_lock tests (lane "re-sync round B", rule 1) ---

    fn code(hex: &str) -> Vec<u8> {
        parse_hex_to_bytes(hex)
    }

    fn role<'a>(
        network: Network,
        code_hash: &str,
        hash_type: i16,
        args: &'a [u8],
        typed: bool,
        data_size: i32,
    ) -> FiberCellRole<'a> {
        fiber_cell_role(network, &code(code_hash), hash_type, args, typed, data_size).unwrap()
    }

    /// The live builds of the two locks (`docs/metadata/scripts/fiber-*.toml`
    /// `version_hash`), each one binary on both networks; every registered
    /// binary of each is in [`FUNDING_BINARIES`] and [`COMMITMENT_BINARIES`].
    const FUNDING_BINARY: &str =
        "0x17b1910fbcfdfc146ee2ed05587f0e862b799d33ca3c8e1c52d18f2f67716e47";

    /// Every registered binary of the funding lock (registry 14's fix round,
    /// D2: the builds of a71e0997 and 1afdf80d, then the live one).
    const FUNDING_BINARIES: [&str; 3] = [
        "0x148d9176f78bc13d9d2ec65e3630df9fd6a2019364463dbc5ca69bcf660540c0",
        "0xafbdaace69c341d974c9761b2f3f31bd19046e87e6e5f5dc4b7cd253aad87f62",
        FUNDING_BINARY,
    ];
    const COMMITMENT_BINARY: &str =
        "0x7e35b1d77d1ec4967ff81829f3af9022572ad8ce3197f7b58ea062a09de666df";

    /// Every registered binary of the commitment lock (registry 14: v1, v2,
    /// v0.6.0, 0.7.0), each a pair by data, data1 and data2 on both networks.
    const COMMITMENT_BINARIES: [&str; 4] = [
        "0xff746c652d4c4852fd54d4494cfbde6f733c117618e993f43022237552e4f920",
        "0xf5e5879b3345ed1e920d4211ebad09c9d7f39fff0f2fab6656172d86d007054e",
        COMMITMENT_BINARY,
        "0xaf248aab17849f9637434daff9b7d6f868951f8c209ab2de9bc18d2bc45d3cc1",
    ];

    #[test]
    fn the_testnet_commitment_constant_decodes_to_its_hex() {
        assert_eq!(
            COMMITMENT_TESTNET.to_vec(),
            code(COMMITMENT_LOCK_CODE_HASH_TESTNET)
        );
    }

    /// Step one: a lock that is not a Fiber lock is ordinary before any other
    /// argument is read — even a negative data size, which only a funding
    /// cell's role would read, is not looked at.
    #[test]
    fn role_of_a_non_fiber_lock_is_ordinary_before_reading_the_cell() {
        let secp = "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8";
        for network in [Network::Mainnet, Network::Testnet] {
            assert_eq!(
                role(network, secp, 1, &[0xAA; 20], true, -1),
                FiberCellRole::Ordinary
            );
        }
    }

    #[test]
    fn role_of_valid_mainnet_cells() {
        let funding = role(
            Network::Mainnet,
            FUNDING_LOCK_CODE_HASH_MAINNET,
            1,
            &[0xAA; 20],
            false,
            0,
        );
        assert_eq!(
            funding,
            FiberCellRole::Funding(FundingLockArgs {
                pubkey_hash: &[0xAA; 20]
            })
        );
        let args = commitment_args_of_len(57);
        let FiberCellRole::Commitment(lock) = role(
            Network::Mainnet,
            COMMITMENT_LOCK_CODE_HASH_MAINNET,
            1,
            &args,
            false,
            0,
        ) else {
            panic!("a 57-byte mainnet commitment cell is a commitment cell");
        };
        assert_eq!(lock.layout_name(), "full57");
        assert_eq!(lock.delay_epoch(), Some(0xa000_0100_0000_0001));
    }

    /// The first step is the registry's pair rule: a Type ID code hash by a
    /// data hash type names no binary (no Fiber cell), and every registered
    /// binary by data, data1 or data2 runs its lock (a Fiber cell) on either
    /// network.
    #[test]
    fn role_reads_the_lock_by_its_registered_pair() {
        let commitment = commitment_args_of_len(36);
        for hash_type in [0i16, 2, 4] {
            assert_eq!(
                role(
                    Network::Mainnet,
                    FUNDING_LOCK_CODE_HASH_MAINNET,
                    hash_type,
                    &[0xAA; 20],
                    false,
                    0
                ),
                FiberCellRole::Ordinary,
                "funding Type ID by {hash_type}"
            );
            assert_eq!(
                role(
                    Network::Mainnet,
                    COMMITMENT_LOCK_CODE_HASH_MAINNET,
                    hash_type,
                    &commitment,
                    false,
                    0
                ),
                FiberCellRole::Ordinary,
                "commitment Type ID by {hash_type}"
            );
            for network in [Network::Mainnet, Network::Testnet] {
                for binary in FUNDING_BINARIES {
                    assert!(
                        matches!(
                            role(network, binary, hash_type, &[0xAA; 20], false, 0),
                            FiberCellRole::Funding(_)
                        ),
                        "funding binary {binary} by {hash_type} on {network:?}"
                    );
                }
                for binary in COMMITMENT_BINARIES {
                    assert!(
                        matches!(
                            role(network, binary, hash_type, &commitment, false, 0),
                            FiberCellRole::Commitment(CommitmentLock::Args(_))
                        ),
                        "commitment binary {binary} by {hash_type} on {network:?}"
                    );
                }
            }
        }
    }

    /// Rule 4: a network's own Type IDs only. The other network's Type ID is
    /// held by no cell here, so a lock naming it runs no code.
    #[test]
    fn role_accepts_only_the_networks_own_type_ids() {
        let commitment = commitment_args_of_len(57);
        for (network, funding, commitment_code) in [
            (
                Network::Mainnet,
                FUNDING_LOCK_CODE_HASH_TESTNET,
                COMMITMENT_LOCK_CODE_HASH_TESTNET,
            ),
            (
                Network::Testnet,
                FUNDING_LOCK_CODE_HASH_MAINNET,
                COMMITMENT_LOCK_CODE_HASH_MAINNET,
            ),
        ] {
            assert_eq!(
                role(network, funding, 1, &[0xAA; 20], false, 0),
                FiberCellRole::Ordinary
            );
            assert_eq!(
                role(network, commitment_code, 1, &commitment, false, 0),
                FiberCellRole::Ordinary
            );
        }
        assert!(matches!(
            role(
                Network::Testnet,
                FUNDING_LOCK_CODE_HASH_TESTNET,
                1,
                &[0xAA; 20],
                false,
                0
            ),
            FiberCellRole::Funding(_)
        ));
    }

    /// Rule 1: the testnet commitment lock also accepted the 20-byte P2WSH
    /// args (no pubkey hash, delay or version); mainnet never deployed that
    /// layout, and no registered binary (the four, each on both networks)
    /// accepts it.
    #[test]
    fn role_testnet_commitment_accepts_the_20_byte_p2wsh_layout() {
        let args = [0x44; 20];
        let testnet = role(
            Network::Testnet,
            COMMITMENT_LOCK_CODE_HASH_TESTNET,
            1,
            &args,
            false,
            0,
        );
        assert_eq!(
            testnet,
            FiberCellRole::Commitment(CommitmentLock::WitnessScriptHash(&args))
        );
        let FiberCellRole::Commitment(lock) = testnet else {
            unreachable!()
        };
        assert_eq!(lock.delay_epoch(), None);
        assert_eq!(lock.layout_name(), "p2wsh20");
        assert_eq!(
            role(
                Network::Mainnet,
                COMMITMENT_LOCK_CODE_HASH_MAINNET,
                1,
                &args,
                false,
                0
            ),
            FiberCellRole::Ordinary
        );
        for network in [Network::Mainnet, Network::Testnet] {
            for binary in COMMITMENT_BINARIES {
                for hash_type in [0, 2, 4] {
                    assert_eq!(
                        role(network, binary, hash_type, &args, false, 0),
                        FiberCellRole::Ordinary,
                        "the registered binary {binary} by {hash_type} on {network:?}"
                    );
                }
            }
        }
        // The later testnet layouts are still accepted; other lengths are not.
        assert!(matches!(
            role(
                Network::Testnet,
                COMMITMENT_LOCK_CODE_HASH_TESTNET,
                1,
                &commitment_args_of_len(36),
                false,
                0
            ),
            FiberCellRole::Commitment(CommitmentLock::Args(_))
        ));
        for len in [19, 21, 35] {
            assert_eq!(
                role(
                    Network::Testnet,
                    COMMITMENT_LOCK_CODE_HASH_TESTNET,
                    1,
                    &vec![0x44; len],
                    false,
                    0
                ),
                FiberCellRole::Ordinary,
                "{len}-byte testnet commitment args"
            );
        }
    }

    #[test]
    fn role_typed_funding_cell_needs_data_that_holds_the_udt_amount() {
        let typed = |data_size| {
            role(
                Network::Testnet,
                FUNDING_LOCK_CODE_HASH_TESTNET,
                1,
                &[0xAA; 20],
                true,
                data_size,
            )
        };
        assert_eq!(typed(15), FiberCellRole::Ordinary);
        assert!(matches!(typed(16), FiberCellRole::Funding(_)));
    }

    /// A negative data size on a funding-lock cell is the caller's own facts
    /// contradicting themselves: an error, never a role.
    #[test]
    fn role_negative_data_size_on_a_funding_cell_is_an_error() {
        let error = fiber_cell_role(
            Network::Mainnet,
            &code(FUNDING_LOCK_CODE_HASH_MAINNET),
            1,
            &[0xAA; 20],
            false,
            -1,
        )
        .expect_err("a negative data size is an indexer invariant violation");
        assert!(
            error.to_string().contains("negative data_size -1"),
            "{error}"
        );
    }

    #[test]
    fn parse_commitment_lock_reads_p2wsh_only_under_the_testnet_type_id() {
        let args = [0x55; 20];
        assert_eq!(
            parse_commitment_lock(&code(COMMITMENT_LOCK_CODE_HASH_TESTNET), &args),
            Some(CommitmentLock::WitnessScriptHash(&args))
        );
        for other in std::iter::once(COMMITMENT_LOCK_CODE_HASH_MAINNET).chain(COMMITMENT_BINARIES) {
            assert_eq!(parse_commitment_lock(&code(other), &args), None);
        }
        let full = commitment_args_of_len(57);
        for code_hash in [
            COMMITMENT_LOCK_CODE_HASH_MAINNET,
            COMMITMENT_LOCK_CODE_HASH_TESTNET,
        ]
        .into_iter()
        .chain(COMMITMENT_BINARIES)
        {
            assert_eq!(
                parse_commitment_lock(&code(code_hash), &full),
                parse_commitment_lock_args(&full).map(CommitmentLock::Args)
            );
        }
    }

    // --- parse_funding_udt_amount tests ---

    /// Real UDT-funded funding cells captured from the testnet node
    /// (2026-08-03). One per UDT kind present on chain, covering every
    /// standard that funds a Fiber channel today.
    #[test]
    fn test_parse_funding_udt_amount_real_funding_cells() {
        // (funding tx, cell data hex, expected amount)
        let vectors: [(&str, &str, u128); 4] = [
            // xUDT 0x25c29dc3… — tx 0x669579d99c12672d589b38e364e13af566b8e113e0d6f239debdd5a76cb5b59b:0
            (
                "0x669579d99c12672d589b38e364e13af566b8e113e0d6f239debdd5a76cb5b59b",
                "0x00d6b45f150000000000000000000000",
                91_800_000_000,
            ),
            // USDI 0xcc9dc33e… — tx 0x4d49307f8d0572947e53bfbf35b06ce9c56a4affa43eef1a3ded311b67e28e4c:0
            (
                "0x4d49307f8d0572947e53bfbf35b06ce9c56a4affa43eef1a3ded311b67e28e4c",
                "0x32ca9a3b000000000000000000000000",
                1_000_000_050,
            ),
            // Stable++ Asset 0x1142755a… — tx 0x6b1f20dd62f84db5c4cd5847163de1b1098d3c9eadd19f2e62d901527b8751bd:0
            (
                "0x6b1f20dd62f84db5c4cd5847163de1b1098d3c9eadd19f2e62d901527b8751bd",
                "0x00e40b54020000000000000000000000",
                10_000_000_000,
            ),
            // sUDT 0xc5e5dcf2… — tx 0xb137cc910b6b44033eb03bfaec451a8d428d811c7ed8dc211564dd47f56d909f:0
            (
                "0xb137cc910b6b44033eb03bfaec451a8d428d811c7ed8dc211564dd47f56d909f",
                "0x29000000000000000000000000000000",
                41,
            ),
        ];

        for (funding_tx, data_hex, expected) in vectors {
            let data = parse_hex_to_bytes(data_hex);
            assert_eq!(data.len(), FUNDING_UDT_AMOUNT_LEN);
            assert_eq!(
                parse_funding_udt_amount(&data),
                Some(expected),
                "amount mismatch for funding cell {funding_tx}"
            );
        }
    }

    /// A CKB-only funding cell carries empty data — there is no amount to read.
    /// Vector: testnet tx 0x4400f63c…:0 (`outputs_data[0] == "0x"`).
    #[test]
    fn test_parse_funding_udt_amount_ckb_only_funding_cell_is_none() {
        assert_eq!(parse_funding_udt_amount(&[]), None);
    }

    #[test]
    fn test_parse_funding_udt_amount_short_data_is_none() {
        assert_eq!(parse_funding_udt_amount(&[0u8; 15]), None);
    }

    #[test]
    fn test_parse_funding_udt_amount_ignores_trailing_extension_data() {
        // xUDT cells may carry extension data after the amount prefix.
        let mut data = 12_345u128.to_le_bytes().to_vec();
        data.extend_from_slice(&[0xAB; 8]);
        assert_eq!(parse_funding_udt_amount(&data), Some(12_345));
    }

    // --- cross-function tests ---

    #[test]
    fn test_funding_and_commitment_hashes_are_distinct() {
        let network = crate::parser::registry::Network::Mainnet;
        let funding_mainnet = parse_hex_to_bytes(FUNDING_LOCK_CODE_HASH_MAINNET);
        let commitment_mainnet = parse_hex_to_bytes(COMMITMENT_LOCK_CODE_HASH_MAINNET);
        assert_ne!(funding_mainnet, commitment_mainnet);

        // Funding hash should not match commitment check
        assert!(!is_commitment_lock(network, &funding_mainnet, 1));
        // Commitment hash should not match funding check
        assert!(!is_funding_lock(network, &commitment_mainnet, 1));
    }

    #[test]
    fn test_mainnet_and_testnet_hashes_are_distinct() {
        let funding_mainnet = parse_hex_to_bytes(FUNDING_LOCK_CODE_HASH_MAINNET);
        let funding_testnet = parse_hex_to_bytes(FUNDING_LOCK_CODE_HASH_TESTNET);
        assert_ne!(funding_mainnet, funding_testnet);

        let commitment_mainnet = parse_hex_to_bytes(COMMITMENT_LOCK_CODE_HASH_MAINNET);
        let commitment_testnet = parse_hex_to_bytes(COMMITMENT_LOCK_CODE_HASH_TESTNET);
        assert_ne!(commitment_mainnet, commitment_testnet);
    }
}
