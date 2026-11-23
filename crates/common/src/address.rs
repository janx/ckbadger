//! CKB address encoding (RFC-0021 full address format).
//!
//! Single canonical encoder shared by the API (response rendering) and the
//! verify suite (cross-checking rendered addresses against node data).

use bech32::{Checksum, Hrp};

/// Bech32m as RFC 0021 uses it: BIP-350's checksum with no length limit.
///
/// RFC 0021, "Wrap to Address": "The original version of Bech32/Bech32m
/// allows at most 90 characters long. Similar with BOLT, we simply remove the
/// length limit. The error correction function is disabled when the
/// Bech32/Bech32m string is longer than 90." Lock args are unbounded on
/// chain, so an address is too. The `bech32` crate's own [`bech32::Bech32m`]
/// carries a 1,023-character code length (the crate's limit, not the RFC's)
/// that both `bech32::encode` and `CheckedHrpstring::new` enforce. Same
/// constants as `bech32::Bech32m` (BIP-350), `CODE_LENGTH` unbounded.
///
/// The one checksum for both directions: [`script_to_address`] encodes with it
/// and the API's address decoder checks with it.
#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum CkbBech32m {}

impl Checksum for CkbBech32m {
    type MidstateRepr = u32;
    const CODE_LENGTH: usize = usize::MAX;
    const CHECKSUM_LENGTH: usize = <bech32::Bech32m as Checksum>::CHECKSUM_LENGTH;
    const GENERATOR_SH: [u32; 5] = <bech32::Bech32m as Checksum>::GENERATOR_SH;
    const TARGET_RESIDUE: u32 = <bech32::Bech32m as Checksum>::TARGET_RESIDUE;
}

/// Why a script cannot be written as an RFC-0021 full address: it is not a
/// CKB script. (A CKB script always has one: the address has no length
/// limit.)
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptAddressError {
    /// The code hash is not 32 bytes: not a CKB script.
    InvalidCodeHashLength(usize),
    /// The hash_type is not one the workspace table knows: not a CKB script.
    UnknownHashType(i16),
    /// Any other failure of the bech32 encoder.
    Encode(String),
}

impl std::fmt::Display for ScriptAddressError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidCodeHashLength(length) => {
                write!(f, "Invalid code_hash length: expected 32, got {length}")
            }
            Self::UnknownHashType(hash_type) => write!(f, "Unknown hash_type: {hash_type}"),
            Self::Encode(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for ScriptAddressError {}

/// Encode a lock script as an RFC-0021 full CKB address
/// (`0x00 | code_hash | hash_type | args`, bech32m).
///
/// `network` selects the HRP: `mainnet` → `ckb`, anything else → `ckt`.
/// Every CKB script encodes, whatever the length of its args
/// ([`CkbBech32m`]); an error means the script is not one.
pub fn script_to_address(
    code_hash: &[u8],
    hash_type: i16,
    args: &[u8],
    network: &str,
) -> Result<String, ScriptAddressError> {
    if code_hash.len() != 32 {
        return Err(ScriptAddressError::InvalidCodeHashLength(code_hash.len()));
    }

    let hrp = match network {
        "mainnet" => Hrp::parse("ckb").expect("'ckb' is a valid HRP"),
        _ => Hrp::parse("ckt").expect("'ckt' is a valid HRP"),
    };

    // The byte comes from the workspace's one hash_type table: a value that
    // table does not know (3, negatives, anything above 4) is not a CKB
    // hash_type and cannot be encoded into an address.
    let hash_type_byte = u8::try_from(hash_type)
        .ok()
        .filter(|byte| crate::hash_type_label(*byte).is_some())
        .ok_or(ScriptAddressError::UnknownHashType(hash_type))?;

    // RFC-0021 full payload: 0x00 | code_hash (32) | hash_type (1) | args
    let mut payload = Vec::with_capacity(1 + 32 + 1 + args.len());
    payload.push(0x00);
    payload.extend_from_slice(code_hash);
    payload.push(hash_type_byte);
    payload.extend_from_slice(args);

    bech32::encode::<CkbBech32m>(hrp, &payload)
        .map_err(|error| ScriptAddressError::Encode(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn test_testnet_hrp() {
        let code_hash = [0u8; 32];
        let address = script_to_address(&code_hash, 1, &[], "testnet").unwrap();
        assert!(address.starts_with("ckt1"));
    }

    /// `CkbBech32m` is BIP-350's Bech32m with the length limit removed and
    /// nothing else: the crate's consistency check passes and every checksum
    /// constant is `bech32::Bech32m`'s.
    #[test]
    fn test_ckb_bech32m_is_bech32m_without_the_length_limit() {
        CkbBech32m::sanity_check();
        assert_eq!(
            <CkbBech32m as Checksum>::GENERATOR_SH,
            [
                0x3b6a_57b2,
                0x2650_8e6d,
                0x1ea1_19fa,
                0x3d42_33dd,
                0x2a14_62b3
            ]
        );
        assert_eq!(<CkbBech32m as Checksum>::TARGET_RESIDUE, 0x2bc8_30a3);
        assert_eq!(<CkbBech32m as Checksum>::CHECKSUM_LENGTH, 6);
        assert_eq!(<bech32::Bech32m as Checksum>::CODE_LENGTH, 1023);
        assert_eq!(<CkbBech32m as Checksum>::CODE_LENGTH, usize::MAX);
    }

    /// Lock args of the reference vectors below: byte `i` is `(7 i + 3) mod 256`.
    fn reference_args(len: usize) -> Vec<u8> {
        (0..len).map(|i| ((i * 7 + 3) % 256) as u8).collect()
    }

    /// secp256k1-blake160, hash_type `type`, args `reference_args(600)` on
    /// mainnet: 1,025 characters, two past the `bech32` crate's
    /// 1,023-character code length. From an independent BIP-350 encoder with no
    /// length cap (`lane-A-bip350-reference.py` of the 2026-11-12 review's
    /// lane A, run again for this change: the same four vectors).
    const ARGS_600_MAINNET: &str = "ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqgrpgg3s8ex956rksjf2pt4uetvwdagrzy0j6w6f2ajh8qv0nk4mn374u0clurq69qmyg5nqde7g4x9xknpdphhvlvy3wffng98466mes7268vdlehd7nasyzgszu0z2tpn8fq5sn6kt4jxkuneszrca9vu5w4trw9lcmxafklza8c00ls9psf35gfg9umr63zt2fvkqemww47g8z53nz06dtd5h0pvn5xhmmj7eul6qyyq79says4nyw2qga892hrrdfchslux3k2fhg4fkzmma3wv60dwr6807m7sgzcjryszwt3483p5552ctanx6arms2yep9u75kkt8wkper8adh0ya0e0jqq8pc23cge2xyur73jd23dky6tswalgtrynn2s63takhhzvh5keurn7aa0uqv9pzxqlyckngw6zf9g9whn9d3eh4qvg37tfmf9tk2uup37w6hww86h3lrlsvrg5rv3zjvph8ez5c566v95x7anasj9e9xdq57htt0xretga3hlxah60kqsfzqt3uffvxvayzjz02ewkg6mj0xqg0r54nj364vdchlrvm4xmut5lpal7q5xpxx3p9qhnv02yfdf9jcr8de6hequ2jxvflf4dkjau9jws6l0wtm8nlgqssrckr5jzkv3egpr5u42uvd48z7rls6xefxaz4xct00k9enfa4c0galm06pqtzgvjqfewx57yxjj3tp0kvmt50wpgnyyhn6j6eva6c8yvl4kaun4l97gqqu8p28pr9gcns06xf429kcnfwpmhapvvjwd2r290k67ufj7jm8sw0mh4lsps5ygcrunz6dpmgfy4q467v4k8x75p3z8ed8dy4wetnsx8em2aecl278u07psdzsdjy2fsxuly2nzntfsksmmk0kzghy5e5zn6adduc09drkxlumklf7czpygpw8399sen5s2gfat96eqgmcgvm";

    /// The same lock with `reference_args(2000)` on testnet: 3,265 characters.
    const ARGS_2000_TESTNET: &str = "ckt1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqgrpgg3s8ex956rksjf2pt4uetvwdagrzy0j6w6f2ajh8qv0nk4mn374u0clurq69qmyg5nqde7g4x9xknpdphhvlvy3wffng98466mes7268vdlehd7nasyzgszu0z2tpn8fq5sn6kt4jxkuneszrca9vu5w4trw9lcmxafklza8c00ls9psf35gfg9umr63zt2fvkqemww47g8z53nz06dtd5h0pvn5xhmmj7eul6qyyq79says4nyw2qga892hrrdfchslux3k2fhg4fkzmma3wv60dwr6807m7sgzcjryszwt3483p5552ctanx6arms2yep9u75kkt8wkper8adh0ya0e0jqq8pc23cge2xyur73jd23dky6tswalgtrynn2s63takhhzvh5keurn7aa0uqv9pzxqlyckngw6zf9g9whn9d3eh4qvg37tfmf9tk2uup37w6hww86h3lrlsvrg5rv3zjvph8ez5c566v95x7anasj9e9xdq57htt0xretga3hlxah60kqsfzqt3uffvxvayzjz02ewkg6mj0xqg0r54nj364vdchlrvm4xmut5lpal7q5xpxx3p9qhnv02yfdf9jcr8de6hequ2jxvflf4dkjau9jws6l0wtm8nlgqssrckr5jzkv3egpr5u42uvd48z7rls6xefxaz4xct00k9enfa4c0galm06pqtzgvjqfewx57yxjj3tp0kvmt50wpgnyyhn6j6eva6c8yvl4kaun4l97gqqu8p28pr9gcns06xf429kcnfwpmhapvvjwd2r290k67ufj7jm8sw0mh4lsps5ygcrunz6dpmgfy4q467v4k8x75p3z8ed8dy4wetnsx8em2aecl278u07psdzsdjy2fsxuly2nzntfsksmmk0kzghy5e5zn6adduc09drkxlumklf7czpygpw8399sen5s2gfat96ertwfucppuwjkw28243hzludnw5m03wnu8hlczscyc6yy5z7d3ag394yktqvah82lyr32ge38ax4k6thskf6rtaae0v70aqzzq0zcwjg2ej89qywnj4t33k5utc07rgm9ym525mpda7chxd8khparhldlgypvfpjgp89c6ncs6229v97endw3ac9zvsj702tt9nhtqu3n7kmhjwhuheqqrsu9guyv4rzwplgex4gkmzd9c8wl593jfe4gdg47mtm3xt6tv7pelw7h7qxzs3rq0jvtf58dpyj5zhtejkcum6sxygl95a5j4m9wwqcl8dth8ratcl3lcxp52pkg3fxqmnu32v2ddxz6r0we7cfzujnxs20t44hnpu45wcmlnwma8mqgy3q9c7y5krxwjpfp84vhtydde8nqy8362eega2kxutl3kd6nd7960s7llq2rqnrgsjstek84zyk5jevpnkuatusw9frxyl56kmfw7ze8gd0hh9anel5qggputp6fptxgu5q36w24wxx6n30plcdrv5nw32nv9hhmzue576u85wlahaqs93yxfqyuhr20zrffg4shmxd468hq5fjzteafdvkwavrjx06mw7f6ljlyqqwrs4rs3j5vfc8ary64zmvf5hqam7skxf8x4p4zhmd0wye0fdnc88am6lcqc2zyvp7f3dxsa5yj2s2a0x2mrn02qc3ruknkj2hv4ecrrua4wuu040r78lqcx3gxez9ycrw0j9f3f45ctgdam8mpytj2v6pfawkk7v8jk3mr07dm05lvpqjyqhrcjjcve6g9yy74jav34hy7vqs78ft89r42cm307xeh2dhchf7rmlupgvzvdzz2p0xc75gj6jt9sxwmn40jpc4yvcn7n2md9mctyap477uhk087sppq83v8fy9verjsz8fe24ccm2w9u8lp5djjd692dsk7lvtnxnmts73mlkl5zqkyseyqnjudfugd99zkzlvekhg7uz3xgf08494jem4swgeltdme8t7tusqpcwz5wzx2338ql5vn25td3xjurh06zceyu65x52ld4acn9a9k0qulh0tlqrpgg3s8ex956rksjf2pt4uetvwdagrzy0j6w6f2ajh8qv0nk4mn374u0clurq69qmyg5nqde7g4x9xknpdphhvlvy3wffng98466mes7268vdlehd7nasyzgszu0z2tpn8fq5sn6kt4jxkuneszrca9vu5w4trw9lcmxafklza8c00ls9psf35gfg9umr63zt2fvkqemww47g8z53nz06dtd5h0pvn5xhmmj7eul6qyyq79says4nyw2qga892hrrdfchslux3k2fhg4fkzmma3wv60dwr6807m7sgzcjryszwt3483p5552ctanx6arms2yep9u75kkt8wkper8adh0ya0e0jqq8pc23cge2xyur73jd23dky6tswalgtrynn2s63takhhzvh5keurn7aa0uqv9pzxqlyckngw6zf9g9whn9d3eh4qvg37tfmf9tk2uup37w6hww86h3lrlsvrg5rv3zjvph8ez5c566v95x7anasj9e9xdq57htt0xretga3hlxah60kqsfzqt3uffvxvayzjz02ewkg6mj0xqg0r54nj364vdchlrvm4xmut5lpal7q5xpxx3p9qhnv02yfdf9jcr8de6hequ2jxvflf4dkjau9jws6l0wtm8nlgqssrckr5jzkv3egpr5u42uvd48z7rls6xefxaz4xct00k9enfa4c0galm06pqtzgvjqfewx57yxjj3tp0kvmt50wpgnyyhn6j6eva6c8yvl4kaun4l97gqqu8p28pr9gcns06xf429kcnfwpmhapvvjwd2r290k67ufj7jm8sw0mh4lsps5ygcrunz6dpmgfy4q467v4k8x75p3z8ed8dy4wetnsx8em2aecl278u07psdzsdjy2fsxuly2nzntfsksmmk0kzghy5e5zn6adduc09drkxlumklf7czpygpw8399sen5s2gfat96ertwfucppuwjkw28243hzludnw5m03wnu8hlczscyc6yy5z7d3ag394yktqvah82lyr32ge38ax4k6thskf6rtaae0v70aqzzq0zcwjg2ej89qywnj4t33k5utc07rgm9ym525mpda7chxd8khparhldlgypvfpjgp89c6ncs6229v97endw3ac9zvsj702ttqe09u8y";

    /// Code hash 0x9b × 32, hash_type `type`, args 0x77 × 600 on testnet
    /// (the same reference encoder): 1,025 characters.
    const ARGS_600_OF_77_TESTNET: &str = "ckt1qzdehxumnwdehxumnwdehxumnwdehxumnwdehxumnwdehxumnwdekqthwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwacpy0kjr";

    /// RFC 0021 on Bech32m's length limit: "we simply remove the length
    /// limit". Lock args are unbounded on chain, so a lock whose address is
    /// longer than 1,023 characters still has one, and it is the reference
    /// encoding.
    #[test]
    fn test_encodes_addresses_past_the_bech32_code_length() {
        let secp = hex::decode("9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8")
            .unwrap();
        let address = script_to_address(&secp, 1, &reference_args(600), "mainnet")
            .expect("600 bytes of lock args encode");
        assert_eq!(address.len(), 1_025);
        assert_eq!(address, ARGS_600_MAINNET);

        let address = script_to_address(&secp, 1, &reference_args(2_000), "testnet")
            .expect("2,000 bytes of lock args encode");
        assert_eq!(address.len(), 3_265);
        assert_eq!(address, ARGS_2000_TESTNET);
    }

    /// RE-PINNED (A1; it was `test_address_form_ends_at_bech32m_code_length`,
    /// which expected `TooLong` for 600 bytes of args on the sentence "an
    /// address stops at bech32m's 1023 characters"; RFC 0021 removes the
    /// limit, 1,023 is the `bech32` crate's). 599 bytes of args still give the
    /// 1,023 characters they gave; one byte more gives the reference address,
    /// 1,025 characters; and a script that is not a CKB script still says why,
    /// whatever its args.
    #[test]
    fn test_an_address_does_not_end_at_the_bech32_crates_code_length() {
        let code_hash = [0x9b; 32];
        let longest = script_to_address(&code_hash, 1, &[0x77; 599], "mainnet").unwrap();
        assert_eq!(longest.len(), 1023);
        assert_eq!(
            script_to_address(&code_hash, 1, &[0x77; 600], "testnet").as_deref(),
            Ok(ARGS_600_OF_77_TESTNET)
        );
        assert_eq!(
            script_to_address(&code_hash, 3, &[0x77; 600], "mainnet"),
            Err(ScriptAddressError::UnknownHashType(3))
        );
        assert_eq!(
            script_to_address(&[0x9b; 31], 1, &[0x77; 600], "mainnet"),
            Err(ScriptAddressError::InvalidCodeHashLength(31))
        );
    }

    #[test]
    fn test_rejects_bad_code_hash_and_hash_type() {
        assert!(script_to_address(&[0u8; 31], 1, &[], "mainnet").is_err());
        assert!(script_to_address(&[0u8; 32], 3, &[], "mainnet").is_err());
        assert!(script_to_address(&[0u8; 32], -1, &[], "mainnet").is_err());
        assert!(script_to_address(&[0u8; 32], 256, &[], "mainnet").is_err());
    }

    /// Every hash_type the workspace table knows encodes, and the byte in the
    /// payload is the table's byte — `data2` is 4, never 3.
    #[test]
    fn test_encodes_every_known_hash_type_with_its_table_byte() {
        for (label, byte) in [("data", 0u8), ("type", 1), ("data1", 2), ("data2", 4)] {
            assert_eq!(crate::hash_type_from_label(label), Some(byte));
            let address = script_to_address(&[0u8; 32], i16::from(byte), &[], "mainnet")
                .unwrap_or_else(|e| panic!("{label} must encode: {e}"));
            let (_, payload) = bech32::decode(&address).unwrap();
            assert_eq!(payload[33], byte, "{label}");
        }
    }
}
