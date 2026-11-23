use bech32::primitives::decode::{CheckedHrpstring, CheckedHrpstringError};
use bech32::{Bech32, Checksum};
use ckbadger_common::address::CkbBech32m;

/// BIP-173's (legacy) Bech32 checksum without the length limit, as
/// [`CkbBech32m`] is Bech32m's: only to NAME an address that carries it,
/// however long ([`describe_non_bech32m_address`]), never to accept one.
#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
enum LegacyBech32 {}

impl Checksum for LegacyBech32 {
    type MidstateRepr = u32;
    const CODE_LENGTH: usize = usize::MAX;
    const CHECKSUM_LENGTH: usize = <Bech32 as Checksum>::CHECKSUM_LENGTH;
    const GENERATOR_SH: [u32; 5] = <Bech32 as Checksum>::GENERATOR_SH;
    const TARGET_RESIDUE: u32 = <Bech32 as Checksum>::TARGET_RESIDUE;
}

/// A lock script decoded from an RFC-0021 full CKB address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressLockScript {
    pub code_hash: Vec<u8>,
    pub hash_type: u8,
    pub args: Vec<u8>,
}

/// Decode an RFC-0021 full CKB address (`0x00 | code_hash | hash_type | args`)
/// into its lock script components.
///
/// This is the single address-parsing path for every API entry point that
/// accepts an address string. RFC-0021 mandates the Bech32m checksum for the
/// full (0x00) format, so the legacy Bech32 checksum is rejected — a payload
/// that only verifies under Bech32 is either a deprecated pre-2021 encoding or
/// a miscomputed checksum, never a valid full address. Case handling follows
/// the bech32 spec: all-lowercase and all-uppercase decode identically, mixed
/// case is rejected (by the bech32 crate itself). The checksum is
/// [`CkbBech32m`], the encoder's: RFC 0021 removes Bech32m's length limit, so
/// every address `script_to_address` writes decodes here, however long.
pub fn parse_address_to_script(address: &str) -> Result<AddressLockScript, String> {
    let checked = match CheckedHrpstring::new::<CkbBech32m>(address) {
        Ok(checked) => checked,
        Err(err) => return Err(describe_non_bech32m_address(address, &err)),
    };

    let hrp = checked.hrp().to_lowercase();
    if hrp != "ckb" && hrp != "ckt" {
        return Err(format!("Invalid address prefix: {}", hrp));
    }

    let payload: Vec<u8> = checked.byte_iter().collect();

    if payload.is_empty() {
        return Err("Empty address payload".to_string());
    }

    let format_type = payload[0];
    if format_type != 0x00 {
        return Err(format!(
            "Only full address format (0x00) is supported, got: 0x{:02x}",
            format_type
        ));
    }

    if payload.len() < 34 {
        return Err(format!(
            "Payload too short: expected at least 34 bytes, got {}",
            payload.len()
        ));
    }

    let hash_type = payload[33];
    if ckbadger_common::hash_type_label(hash_type).is_none() {
        return Err(format!(
            "Invalid hash_type byte: 0x{:02x} (RFC-0021 allows 0x00 data, 0x01 type, 0x02 data1, 0x04 data2)",
            hash_type
        ));
    }

    Ok(AddressLockScript {
        code_hash: payload[1..33].to_vec(),
        hash_type,
        args: payload[34..].to_vec(),
    })
}

/// Name the exact reason a non-Bech32m string was rejected. The Bech32 decode
/// below is NOT a fallback acceptance path — every branch returns an error —
/// it only distinguishes "deprecated bech32-checksum encoding" (short 0x01 /
/// pre-2021 full 0x02/0x04, and full-payload strings with a miscomputed
/// checksum) from plain garbage.
fn describe_non_bech32m_address(address: &str, bech32m_err: &CheckedHrpstringError) -> String {
    match CheckedHrpstring::new::<LegacyBech32>(address) {
        Ok(legacy) => match legacy.byte_iter().next() {
            Some(0x00) => "invalid checksum: RFC-0021 full addresses (format 0x00) require the \
                           bech32m checksum, found legacy bech32"
                .to_string(),
            Some(format_type) => format!(
                "Only full address format (0x00) is supported, got: 0x{:02x} (deprecated bech32-checksum encoding)",
                format_type
            ),
            None => "Empty address payload".to_string(),
        },
        Err(_) => bech32m_err.to_string(),
    }
}

/// Compute lock script hash from a CKB address.
///
/// Per RFC-0022, script hash is `ckbhash(molecule_encode(script))`.
/// This function decodes the address through [`parse_address_to_script`] and
/// computes the hash using proper Molecule encoding.
pub fn address_to_lock_script_hash(address: &str) -> Result<Vec<u8>, String> {
    let script = parse_address_to_script(address)?;
    Ok(compute_script_hash(
        &script.code_hash,
        script.hash_type,
        &script.args,
    ))
}

/// Compute script hash using Molecule serialization (RFC-0022), with the
/// workspace's one script-hash routine, [`ckbadger_common::script_hash`].
pub fn compute_script_hash(code_hash: &[u8], hash_type: u8, args: &[u8]) -> Vec<u8> {
    ckbadger_common::script_hash(code_hash, hash_type, args).to_vec()
}

/// Address-vs-hash routing: does `s` carry a CKB address HRP (`ckb1`/`ckt1`)?
///
/// Case-insensitive because the bech32 spec permits all-uppercase encodings;
/// mixed-case strings still route here and are then rejected by the decoder
/// itself, which is the accurate error (a mixed-case address is a broken
/// address, not a hex hash).
pub fn is_ckb_address(s: &str) -> bool {
    matches!(
        s.get(..4),
        Some(prefix) if prefix.eq_ignore_ascii_case("ckb1") || prefix.eq_ignore_ascii_case("ckt1")
    )
}

pub use ckbadger_common::script_to_address;

/// The address of a lock script, as the chain encodes it.
///
/// The ONE lock → address encoding for every response that names a party.
/// Every CKB script has an address: RFC 0021 sets no length limit
/// ([`ckbadger_common::address::CkbBech32m`]), so a lock with any length of
/// args encodes. A failure means the script (a stored `CF_LOCK_SCRIPTS` row,
/// or a mirrored pool cell) is not a CKB script — an unknown hash_type, a
/// code hash that is not 32 bytes: an error naming the lock hash, never a
/// guessed or fabricated address.
///
/// LEFT FROM BEFORE (A1 stopped after the encoder / decoder step): the
/// `Option`. Until this change a lock with more than 599 bytes of args was
/// ruled to have "no address form" and came back as `Ok(None)`; nothing
/// returns `None` any more, and the `Option`, with the branches of its callers
/// that read `None`, is still to be removed.
pub fn encode_lock_address(
    lock_hash: &[u8],
    code_hash: &[u8],
    hash_type: i16,
    args: &[u8],
    network: &str,
) -> anyhow::Result<Option<String>> {
    match script_to_address(code_hash, hash_type, args, network) {
        Ok(address) => Ok(Some(address)),
        Err(e) => Err(anyhow::anyhow!(
            "lock script cannot be encoded as an address: lock_hash=0x{}, hash_type={hash_type}, error={e}",
            hex::encode(lock_hash)
        )),
    }
}

/// A lock hash the chain view knows, with its script and address.
#[derive(Debug, Clone)]
pub struct ResolvedLockAddress {
    pub entry: ckbadger_store::types::LockScriptEntry,
    /// Always `Some` ([`encode_lock_address`], whose `Option` is left to be
    /// removed).
    pub address: Option<String>,
}

/// Resolve a full lock hash through `CF_LOCK_SCRIPTS`.
///
/// One semantic for every party resolver:
/// - a lock the store has never seen is `Ok(None)` (nothing known: no
///   address, no code hash, no kind);
/// - a known script is `Ok(Some(_))` with its entry (code hash, hash_type,
///   args) and its address;
/// - a store read failure, or a stored script that is not a CKB script, is
///   an error naming the lock hash ([`encode_lock_address`]).
pub fn resolve_lock_address(
    store: &ckbadger_store::CkbadgerStore,
    lock_hash: &[u8],
    network: &str,
) -> anyhow::Result<Option<ResolvedLockAddress>> {
    let Some(entry) = store.get_lock_script(lock_hash)? else {
        return Ok(None);
    };
    let address = encode_lock_address(
        lock_hash,
        &entry.code_hash,
        entry.hash_type,
        &entry.args,
        network,
    )?;
    Ok(Some(ResolvedLockAddress { entry, address }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lock args of the reference vectors: byte `i` is `(7 i + 3) mod 256`.
    fn reference_args(len: usize) -> Vec<u8> {
        (0..len).map(|i| ((i * 7 + 3) % 256) as u8).collect()
    }

    /// secp256k1-blake160, hash_type `type`, args `reference_args(600)`,
    /// mainnet: 1,025 characters, past the `bech32` crate's 1,023-character
    /// code length. From an independent BIP-350 encoder with no length cap
    /// (`lane-A-bip350-reference.py` of the 2026-11-12 review's lane A, run
    /// again for this change).
    const ARGS_600_MAINNET: &str = "ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqgrpgg3s8ex956rksjf2pt4uetvwdagrzy0j6w6f2ajh8qv0nk4mn374u0clurq69qmyg5nqde7g4x9xknpdphhvlvy3wffng98466mes7268vdlehd7nasyzgszu0z2tpn8fq5sn6kt4jxkuneszrca9vu5w4trw9lcmxafklza8c00ls9psf35gfg9umr63zt2fvkqemww47g8z53nz06dtd5h0pvn5xhmmj7eul6qyyq79says4nyw2qga892hrrdfchslux3k2fhg4fkzmma3wv60dwr6807m7sgzcjryszwt3483p5552ctanx6arms2yep9u75kkt8wkper8adh0ya0e0jqq8pc23cge2xyur73jd23dky6tswalgtrynn2s63takhhzvh5keurn7aa0uqv9pzxqlyckngw6zf9g9whn9d3eh4qvg37tfmf9tk2uup37w6hww86h3lrlsvrg5rv3zjvph8ez5c566v95x7anasj9e9xdq57htt0xretga3hlxah60kqsfzqt3uffvxvayzjz02ewkg6mj0xqg0r54nj364vdchlrvm4xmut5lpal7q5xpxx3p9qhnv02yfdf9jcr8de6hequ2jxvflf4dkjau9jws6l0wtm8nlgqssrckr5jzkv3egpr5u42uvd48z7rls6xefxaz4xct00k9enfa4c0galm06pqtzgvjqfewx57yxjj3tp0kvmt50wpgnyyhn6j6eva6c8yvl4kaun4l97gqqu8p28pr9gcns06xf429kcnfwpmhapvvjwd2r290k67ufj7jm8sw0mh4lsps5ygcrunz6dpmgfy4q467v4k8x75p3z8ed8dy4wetnsx8em2aecl278u07psdzsdjy2fsxuly2nzntfsksmmk0kzghy5e5zn6adduc09drkxlumklf7czpygpw8399sen5s2gfat96eqgmcgvm";

    /// secp256k1-blake160, hash_type `type`, args 0x11 × 600, mainnet (the
    /// same reference encoder): 1,025 characters.
    const SECP_ARGS_600_OF_11_MAINNET: &str = "ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg9zd4mt";

    /// `ARGS_600_MAINNET`'s payload under the LEGACY Bech32 checksum (BIP-173,
    /// constant 1): 1,025 characters. From an independent encoder with no
    /// length cap (`lane-H-bech32-legacy-vector.py`, run again for this
    /// change).
    const ARGS_600_LEGACY_BECH32: &str = "ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqgrpgg3s8ex956rksjf2pt4uetvwdagrzy0j6w6f2ajh8qv0nk4mn374u0clurq69qmyg5nqde7g4x9xknpdphhvlvy3wffng98466mes7268vdlehd7nasyzgszu0z2tpn8fq5sn6kt4jxkuneszrca9vu5w4trw9lcmxafklza8c00ls9psf35gfg9umr63zt2fvkqemww47g8z53nz06dtd5h0pvn5xhmmj7eul6qyyq79says4nyw2qga892hrrdfchslux3k2fhg4fkzmma3wv60dwr6807m7sgzcjryszwt3483p5552ctanx6arms2yep9u75kkt8wkper8adh0ya0e0jqq8pc23cge2xyur73jd23dky6tswalgtrynn2s63takhhzvh5keurn7aa0uqv9pzxqlyckngw6zf9g9whn9d3eh4qvg37tfmf9tk2uup37w6hww86h3lrlsvrg5rv3zjvph8ez5c566v95x7anasj9e9xdq57htt0xretga3hlxah60kqsfzqt3uffvxvayzjz02ewkg6mj0xqg0r54nj364vdchlrvm4xmut5lpal7q5xpxx3p9qhnv02yfdf9jcr8de6hequ2jxvflf4dkjau9jws6l0wtm8nlgqssrckr5jzkv3egpr5u42uvd48z7rls6xefxaz4xct00k9enfa4c0galm06pqtzgvjqfewx57yxjj3tp0kvmt50wpgnyyhn6j6eva6c8yvl4kaun4l97gqqu8p28pr9gcns06xf429kcnfwpmhapvvjwd2r290k67ufj7jm8sw0mh4lsps5ygcrunz6dpmgfy4q467v4k8x75p3z8ed8dy4wetnsx8em2aecl278u07psdzsdjy2fsxuly2nzntfsksmmk0kzghy5e5zn6adduc09drkxlumklf7czpygpw8399sen5s2gfat96eqa8gyfe";

    /// RFC 0021 removes Bech32m's length limit, so the decoder takes back
    /// every address the encoder writes, however long the lock args.
    #[test]
    fn test_parse_address_decodes_past_the_bech32_code_length() {
        let script = parse_address_to_script(ARGS_600_MAINNET)
            .expect("a 1,025-character full address decodes");
        assert_eq!(
            hex::encode(&script.code_hash),
            "9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8"
        );
        assert_eq!(script.hash_type, 1);
        assert_eq!(script.args, reference_args(600));
        assert_eq!(
            script_to_address(&script.code_hash, 1, &script.args, "mainnet").unwrap(),
            ARGS_600_MAINNET,
            "encode and decode are one round trip"
        );
        // Uppercase follows the same case rule as a short address.
        assert_eq!(
            parse_address_to_script(&ARGS_600_MAINNET.to_uppercase()).unwrap(),
            script
        );
    }

    /// A full address past 1,023 characters with the legacy checksum gets the
    /// same accurate refusal as a short one: the description path checks the
    /// legacy checksum without the length limit too.
    #[test]
    fn test_long_full_address_with_legacy_checksum_names_the_checksum() {
        LegacyBech32::sanity_check();
        let err = parse_address_to_script(ARGS_600_LEGACY_BECH32).unwrap_err();
        assert!(
            err.contains("require the bech32m checksum, found legacy bech32"),
            "got: {err}"
        );
    }

    #[test]
    fn resolve_lock_address_distinguishes_unknown_from_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let store = ckbadger_store::CkbadgerStore::open_test_unified(dir.path()).unwrap();
        let secp = hex::decode("9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8")
            .unwrap();
        let mut batch = ckbadger_store::batch::StoreBatch::new(&store);
        batch.put_lock_script(
            &[0x01; 32],
            &ckbadger_store::types::LockScriptEntry {
                code_hash: secp.clone(),
                hash_type: 1,
                args: vec![0x11; 20],
            },
        );
        batch.put_lock_script(
            &[0x02; 32],
            &ckbadger_store::types::LockScriptEntry {
                code_hash: secp.clone(),
                hash_type: 9,
                args: vec![0x11; 20],
            },
        );
        // A valid lock with 600 bytes of args: its address is 1,025 characters.
        batch.put_lock_script(
            &[0x04; 32],
            &ckbadger_store::types::LockScriptEntry {
                code_hash: secp.clone(),
                hash_type: 1,
                args: vec![0x11; 600],
            },
        );
        // The same args under a hash_type no CKB script has: still corrupt.
        batch.put_lock_script(
            &[0x05; 32],
            &ckbadger_store::types::LockScriptEntry {
                code_hash: secp.clone(),
                hash_type: 9,
                args: vec![0x11; 600],
            },
        );
        batch.commit().unwrap();

        let known = resolve_lock_address(&store, &[0x01; 32], "mainnet")
            .unwrap()
            .unwrap();
        assert_eq!(
            known.address,
            Some(script_to_address(&secp, 1, &[0x11; 20], "mainnet").unwrap())
        );
        assert!(resolve_lock_address(&store, &[0x03; 32], "mainnet")
            .unwrap()
            .is_none());
        let err = resolve_lock_address(&store, &[0x02; 32], "mainnet")
            .unwrap_err()
            .to_string();
        assert!(err.contains(&"02".repeat(32)), "{err}");
        // RE-PINNED (A1): it was `address == None`, "no address form". RFC 0021
        // sets no length limit: the lock has the reference address.
        let long_args = resolve_lock_address(&store, &[0x04; 32], "mainnet")
            .unwrap()
            .expect("a known script is resolved");
        assert_eq!(
            long_args.address.as_deref(),
            Some(SECP_ARGS_600_OF_11_MAINNET)
        );
        assert_eq!(long_args.entry.code_hash, secp);
        let err = resolve_lock_address(&store, &[0x05; 32], "mainnet")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains(&"05".repeat(32)) && err.contains("Unknown hash_type: 9"),
            "{err}"
        );
    }

    #[test]
    fn test_full_address_encoding() {
        let code_hash =
            hex::decode("9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8")
                .unwrap();
        let args = hex::decode("b39bbc0b3673c7d36450bc14cfcdad2d559c6c64").unwrap();

        let address = script_to_address(&code_hash, 1, &args, "mainnet").unwrap();

        assert_eq!(
            address,
            "ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqdnnw7qkdnnclfkg59uzn8umtfd2kwxceqxwquc4"
        );
    }

    #[test]
    fn test_testnet_address() {
        let code_hash =
            hex::decode("9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8")
                .unwrap();
        let args = hex::decode("b39bbc0b3673c7d36450bc14cfcdad2d559c6c64").unwrap();

        let address = script_to_address(&code_hash, 1, &args, "testnet").unwrap();

        assert!(address.starts_with("ckt"));
    }

    #[test]
    fn test_address_to_lock_script_hash() {
        let address = "ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqgvusznxg0wnndrzeqt7w9nya5t8lz09vce7r9rz";
        let hash = address_to_lock_script_hash(address).unwrap();

        assert_eq!(
            hex::encode(&hash),
            "fc72c0f5d59f3191db00b946e0c28e398d954288f54e80f1460ea38a55e269d1"
        );
    }

    #[test]
    fn test_compute_script_hash_matches_indexer() {
        let code_hash =
            hex::decode("9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8")
                .unwrap();
        let hash_type: u8 = 1;
        let args = hex::decode("0ce4053321ee9cda31640bf38b32768b3fc4f2b3").unwrap();

        let hash = compute_script_hash(&code_hash, hash_type, &args);

        assert_eq!(
            hex::encode(&hash),
            "fc72c0f5d59f3191db00b946e0c28e398d954288f54e80f1460ea38a55e269d1"
        );
    }

    /// Mainnet burn lock (secp sighash code hash, hash_type `type`, args = 20
    /// zero bytes): the valid RFC-0021 bech32m encoding, and the SAME payload
    /// wrapped in the legacy Bech32 checksum — the audited live probe
    /// (2026-08-01 agent E `format_probe_mainnet.txt`) that the API wrongly
    /// accepted and echoed back.
    const BURN_BECH32M: &str = "ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqgqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq5m759c";
    const BURN_WRONG_BECH32_CHECKSUM: &str = "ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqgqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqp8wcq6";

    #[test]
    fn test_full_address_requires_bech32m_checksum() {
        // Sanity: the canonical bech32m form decodes.
        let hash = address_to_lock_script_hash(BURN_BECH32M).unwrap();
        assert_eq!(hash.len(), 32);

        // RFC-0021 mandates bech32m for the full (0x00) format; the same
        // payload under the legacy bech32 checksum is invalid.
        let err = address_to_lock_script_hash(BURN_WRONG_BECH32_CHECKSUM)
            .expect_err("legacy bech32 checksum on a full (0x00) address must be rejected");
        assert!(
            err.contains("bech32m"),
            "error must name the checksum requirement, got: {err}"
        );
    }

    #[test]
    fn test_uppercase_bech32m_address_decodes_to_same_hash() {
        let lower = address_to_lock_script_hash(BURN_BECH32M).unwrap();
        let upper = address_to_lock_script_hash(&BURN_BECH32M.to_uppercase())
            .expect("all-uppercase bech32m is legal per the bech32 case rules");
        assert_eq!(lower, upper);
    }

    #[test]
    fn test_mixed_case_address_rejected() {
        let mut mixed = BURN_BECH32M.to_string();
        mixed.replace_range(0..1, "C");
        assert!(
            address_to_lock_script_hash(&mixed).is_err(),
            "mixed-case bech32 strings must be rejected"
        );
    }

    #[test]
    fn test_is_ckb_address_case_insensitive_prefix() {
        assert!(is_ckb_address("ckb1abc"));
        assert!(is_ckb_address("ckt1abc"));
        assert!(is_ckb_address("CKB1ABC"));
        assert!(is_ckb_address("CKT1ABC"));
        assert!(!is_ckb_address("0x9bd7e06f"));
        assert!(!is_ckb_address("ck"));
        assert!(!is_ckb_address("bc1qqqq"));
    }

    #[test]
    fn test_parse_address_to_script_decodes_full_address() {
        let script = parse_address_to_script(BURN_BECH32M).unwrap();
        assert_eq!(
            hex::encode(&script.code_hash),
            "9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8"
        );
        assert_eq!(script.hash_type, 1);
        assert_eq!(script.args, vec![0u8; 20]);

        // Round trip: re-encoding the decoded script yields the canonical form.
        assert_eq!(
            script_to_address(
                &script.code_hash,
                script.hash_type as i16,
                &script.args,
                "mainnet"
            )
            .unwrap(),
            BURN_BECH32M
        );
    }

    #[test]
    fn test_parse_address_rejects_invalid_hash_type_byte() {
        // A syntactically valid bech32m string whose payload carries the
        // undefined hash_type 0x03: RFC-0021 allows only 0x00/0x01/0x02/0x04,
        // and no such lock can exist on chain.
        let mut payload = vec![0x00];
        payload.extend_from_slice(&[0x9b; 32]);
        payload.push(0x03);
        payload.extend_from_slice(&[0x11; 20]);
        let address =
            bech32::encode::<bech32::Bech32m>(bech32::Hrp::parse("ckb").unwrap(), &payload)
                .unwrap();

        let err = parse_address_to_script(&address).unwrap_err();
        assert!(
            err.contains("hash_type") && err.contains("0x03"),
            "must name the invalid hash_type byte, got: {err}"
        );
    }

    /// Deprecated encodings keep an error naming their format byte (audit
    /// probe vectors: short 0x01 and pre-2021 full 0x04, both bech32).
    #[test]
    fn test_deprecated_bech32_formats_report_format_byte() {
        let err = address_to_lock_script_hash("ckb1qyqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqp28vuq")
            .unwrap_err();
        assert!(
            err.contains("0x01"),
            "short-format rejection must name the format byte, got: {err}"
        );
        let err = address_to_lock_script_hash(
            "ckb1qjda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq6ye5ql",
        )
        .unwrap_err();
        assert!(
            err.contains("0x04"),
            "old-full-format rejection must name the format byte, got: {err}"
        );
    }
}
