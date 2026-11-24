// Stable++ Asset (type script) — xudt_compatible
pub const ASSET_CODE_HASH_MAINNET: &str =
    "0x26a33e0815888a4a0614a0b7d09fa951e0993ff21e55905510104a0b1312032b";
pub const ASSET_CODE_HASH_TESTNET: &str =
    "0x1142755a044bf2ee358cba9f2da187ce928c91cd4dc8692ded0337efa677d21a";

// Stable++ Pool (type script)
pub const POOL_CODE_HASH_MAINNET: &str =
    "0x26622198b66240e437e323e0fecf1c26ba3c8c28a45f03ed3ebb9f7f2bdc0055";

// Stable++ Intent Lock (lock script)
pub const INTENT_LOCK_CODE_HASH_MAINNET: &str =
    "0x56fb632a13abdad7308d2e034baae1cb049e8e8ff23cc7c0b69449f617549733";

// Stable++ Vault Lock (lock script).
// NOTE: this const holds the OLD pool-guard value (0xff35…) that was mistakenly
// registered as the vault lock. Detection is now registry-backed and maps the
// CORRECTED vault code_hash (0x4ed68fcb…); this const is retained only for
// historical reference and negative-case tests — it no longer drives detection.
pub const VAULT_LOCK_CODE_HASH_MAINNET: &str =
    "0xff352022029a6ecf03e8a838b979a46e1231f05f9a3df9b4198f7eeb4afc2e67";

pub fn is_stablepp_asset(
    network: crate::parser::registry::Network,
    code_hash: &[u8],
    hash_type: i16,
) -> bool {
    crate::parser::registry::PROTOCOL_REGISTRY.is_on(
        network,
        code_hash,
        hash_type,
        crate::parser::registry::ProtocolScript::StablePpAsset,
    )
}

pub fn is_stablepp_pool(
    network: crate::parser::registry::Network,
    code_hash: &[u8],
    hash_type: i16,
) -> bool {
    crate::parser::registry::PROTOCOL_REGISTRY.is_on(
        network,
        code_hash,
        hash_type,
        crate::parser::registry::ProtocolScript::StablePpPool,
    )
}

pub fn is_stablepp_intent_lock(
    network: crate::parser::registry::Network,
    code_hash: &[u8],
    hash_type: i16,
) -> bool {
    crate::parser::registry::PROTOCOL_REGISTRY.is_on(
        network,
        code_hash,
        hash_type,
        crate::parser::registry::ProtocolScript::StablePpIntent,
    )
}

pub fn is_stablepp_vault_lock(
    network: crate::parser::registry::Network,
    code_hash: &[u8],
    hash_type: i16,
) -> bool {
    crate::parser::registry::PROTOCOL_REGISTRY.is_on(
        network,
        code_hash,
        hash_type,
        crate::parser::registry::ProtocolScript::StablePpVault,
    )
}

pub fn is_stablepp_script(
    network: crate::parser::registry::Network,
    code_hash: &[u8],
    hash_type: i16,
) -> bool {
    is_stablepp_asset(network, code_hash, hash_type)
        || is_stablepp_pool(network, code_hash, hash_type)
        || is_stablepp_intent_lock(network, code_hash, hash_type)
        || is_stablepp_vault_lock(network, code_hash, hash_type)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rpc::parse_hex_to_bytes;

    // --- is_stablepp_asset tests ---

    #[test]
    fn test_is_stablepp_asset_mainnet() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = parse_hex_to_bytes(ASSET_CODE_HASH_MAINNET);
        assert!(is_stablepp_asset(network, &code_hash, 1));
    }

    #[test]
    fn test_is_stablepp_asset_testnet() {
        let network = crate::parser::registry::Network::Testnet;
        let code_hash = parse_hex_to_bytes(ASSET_CODE_HASH_TESTNET);
        assert!(is_stablepp_asset(network, &code_hash, 1));
    }

    #[test]
    fn test_is_stablepp_asset_rejects_pool() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = parse_hex_to_bytes(POOL_CODE_HASH_MAINNET);
        assert!(!is_stablepp_asset(network, &code_hash, 1));
    }

    // --- is_stablepp_pool tests ---

    #[test]
    fn test_is_stablepp_pool_mainnet() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = parse_hex_to_bytes(POOL_CODE_HASH_MAINNET);
        assert!(is_stablepp_pool(network, &code_hash, 1));
    }

    #[test]
    fn test_is_stablepp_pool_rejects_asset() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = parse_hex_to_bytes(ASSET_CODE_HASH_MAINNET);
        assert!(!is_stablepp_pool(network, &code_hash, 1));
    }

    // --- is_stablepp_intent_lock tests ---

    #[test]
    fn test_is_stablepp_intent_lock_mainnet() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = parse_hex_to_bytes(INTENT_LOCK_CODE_HASH_MAINNET);
        assert!(is_stablepp_intent_lock(network, &code_hash, 1));
    }

    #[test]
    fn test_is_stablepp_intent_lock_rejects_vault() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = parse_hex_to_bytes(VAULT_LOCK_CODE_HASH_MAINNET);
        assert!(!is_stablepp_intent_lock(network, &code_hash, 1));
    }

    // --- is_stablepp_vault_lock tests ---

    /// Vault-bug regression: the CORRECTED vault code_hash (0x4ed68fcb…) is
    /// detected as the vault lock, while the old pool-guard value (0xff35…,
    /// still held by VAULT_LOCK_CODE_HASH_MAINNET) is NOT — it was never a vault.
    #[test]
    fn vault_lock_is_the_corrected_hash_not_the_pool_lock() {
        let network = crate::parser::registry::Network::Mainnet;
        let vault = parse_hex_to_bytes(
            "0x4ed68fcb7eaa4ff78d46a2fad88a32ce9caffd4b96a0a4bba96ff4871f018675",
        );
        let old_pool = parse_hex_to_bytes(VAULT_LOCK_CODE_HASH_MAINNET);
        assert!(is_stablepp_vault_lock(network, &vault, 1));
        assert!(!is_stablepp_vault_lock(network, &old_pool, 1));
    }

    #[test]
    fn test_is_stablepp_vault_lock_rejects_intent() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = parse_hex_to_bytes(INTENT_LOCK_CODE_HASH_MAINNET);
        assert!(!is_stablepp_vault_lock(network, &code_hash, 1));
    }

    // --- is_stablepp_script tests ---

    #[test]
    fn test_is_stablepp_script_matches_asset() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = parse_hex_to_bytes(ASSET_CODE_HASH_MAINNET);
        assert!(is_stablepp_script(network, &code_hash, 1));
    }

    #[test]
    fn test_is_stablepp_script_matches_pool() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = parse_hex_to_bytes(POOL_CODE_HASH_MAINNET);
        assert!(is_stablepp_script(network, &code_hash, 1));
    }

    #[test]
    fn test_is_stablepp_script_matches_intent() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = parse_hex_to_bytes(INTENT_LOCK_CODE_HASH_MAINNET);
        assert!(is_stablepp_script(network, &code_hash, 1));
    }

    #[test]
    fn test_is_stablepp_script_matches_vault() {
        let network = crate::parser::registry::Network::Mainnet;
        // The corrected vault code_hash composes into is_stablepp_script.
        let code_hash = parse_hex_to_bytes(
            "0x4ed68fcb7eaa4ff78d46a2fad88a32ce9caffd4b96a0a4bba96ff4871f018675",
        );
        assert!(is_stablepp_script(network, &code_hash, 1));
    }

    // --- negative tests ---

    #[test]
    fn test_is_stablepp_script_rejects_zero() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = vec![0u8; 32];
        assert!(!is_stablepp_script(network, &code_hash, 1));
    }

    #[test]
    fn test_is_stablepp_script_rejects_arbitrary() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = vec![0xAA; 32];
        assert!(!is_stablepp_script(network, &code_hash, 1));
    }

    #[test]
    fn test_all_hashes_are_32_bytes() {
        assert_eq!(parse_hex_to_bytes(ASSET_CODE_HASH_MAINNET).len(), 32);
        assert_eq!(parse_hex_to_bytes(ASSET_CODE_HASH_TESTNET).len(), 32);
        assert_eq!(parse_hex_to_bytes(POOL_CODE_HASH_MAINNET).len(), 32);
        assert_eq!(parse_hex_to_bytes(INTENT_LOCK_CODE_HASH_MAINNET).len(), 32);
        assert_eq!(parse_hex_to_bytes(VAULT_LOCK_CODE_HASH_MAINNET).len(), 32);
    }

    #[test]
    fn test_all_hashes_are_distinct() {
        let hashes = [
            parse_hex_to_bytes(ASSET_CODE_HASH_MAINNET),
            parse_hex_to_bytes(ASSET_CODE_HASH_TESTNET),
            parse_hex_to_bytes(POOL_CODE_HASH_MAINNET),
            parse_hex_to_bytes(INTENT_LOCK_CODE_HASH_MAINNET),
            parse_hex_to_bytes(VAULT_LOCK_CODE_HASH_MAINNET),
        ];
        for i in 0..hashes.len() {
            for j in (i + 1)..hashes.len() {
                assert_ne!(
                    hashes[i], hashes[j],
                    "hashes at index {} and {} collide",
                    i, j
                );
            }
        }
    }
}
