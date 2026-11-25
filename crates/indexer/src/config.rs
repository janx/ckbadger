use crate::parser::registry::Network;
use anyhow::{bail, Result};
use ckbadger_store::StoreRuntimeConfig;
use serde::Deserialize;

/// Maximum reorg depth before triggering deep fork handling.
/// CKB finalizes after 24 blocks, 36 provides safety margin.
pub const DEEP_FORK_DEPTH: u64 = ckbadger_common::MAX_SHALLOW_REORG_DEPTH;

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    /// Path to ckbadger domain RocksDB data directory.
    pub domain_data_path: String,
    /// Path to ckbadger append-only RocksDB data directory.
    pub append_only_data_path: String,
    /// Root directory for bulk-sync perf artifacts.
    #[serde(default)]
    pub bulk_sync_perf_output_root: String,
    /// Exact build identity propagated from CLI compile-time metadata.
    pub build_version: String,
    pub ckb_rpc_url: String,
    #[serde(default = "default_poll_interval_ms")]
    pub poll_interval_ms: u64,
    #[serde(default)]
    pub start_block: Option<u64>,
    #[serde(default = "default_bulk_sync_threshold")]
    pub bulk_sync_threshold: u64,
    /// Whole-process hard budget used by bulk build. `None` resolves to the
    /// store memory profile's per-network system RAM share.
    #[serde(default)]
    pub bulk_memory_budget_gb: Option<u64>,
    #[serde(default = "default_fast_sync_mode")]
    pub fast_sync_mode: bool,
    /// Resolved path to the CKB node RocksDB directory for direct reads.
    pub ckb_db_path: String,
    /// Path to workdir metadata override directory.
    #[serde(default)]
    pub metadata_path: Option<String>,
    /// CKB network identifier ("mainnet" or "testnet").
    #[serde(default = "default_network")]
    pub network: String,
    /// Force startup rollback cleanup before syncing.
    /// Used after unclean shutdowns to reconcile append-only aggregates.
    #[serde(default = "default_force_startup_cleanup")]
    pub force_startup_cleanup: bool,
    #[serde(default)]
    pub store_runtime_config: StoreRuntimeConfig,
    /// Path to the DOB decoder binary cache directory.
    #[serde(default = "default_decoder_cache_path")]
    pub decoder_cache_path: String,
    /// Path to the DOB decode output blobs directory.
    #[serde(default = "default_dob_decode_dir", alias = "media_dir")]
    pub dob_decode_dir: String,
    /// Directory where cycles calculation request files are written by the API.
    #[serde(default)]
    pub cycles_request_dir: Option<String>,
}

fn default_decoder_cache_path() -> String {
    "data/decoder-cache".to_string()
}

fn default_dob_decode_dir() -> String {
    "dob_decode".to_string()
}

fn default_poll_interval_ms() -> u64 {
    1000
}

fn default_bulk_sync_threshold() -> u64 {
    DEEP_FORK_DEPTH * 2
}

fn default_fast_sync_mode() -> bool {
    true
}

fn default_network() -> String {
    "mainnet".to_string()
}

fn default_force_startup_cleanup() -> bool {
    false
}

impl Config {
    /// The network this indexer serves (its configured `network`, "mainnet"
    /// or "testnet"): the one value every decision by network reads, from the
    /// configuration down (the join of re-sync rounds B and C, J1).
    pub fn network(&self) -> Network {
        // `validate` refuses a name `Network::from_name` does not know, at the
        // configuration's first use (re-sync round E, round 5, K2).
        Network::from_name(&self.network).unwrap_or_else(|e| panic!("config: {e:#}"))
    }

    pub fn validate(&self) -> Result<()> {
        Network::from_name(&self.network).map_err(|e| anyhow::anyhow!("config: {e:#}"))?;
        if self.build_version.trim().is_empty() {
            bail!("config: build_version must not be blank");
        }
        if self.ckb_db_path.trim().is_empty() {
            bail!("config: ckb_db_path is required and must not be blank");
        }
        if self.store_runtime_config.memory_budget_gb == Some(0) {
            bail!("config: store.memory_budget_gb must be > 0 when set");
        }
        if self.bulk_memory_budget_gb == Some(0) {
            bail!("config: indexer.bulk_memory_budget_gb must be > 0 when set");
        }
        // Bulk build records no journal entries and stops once it is within this
        // threshold of the chain tip, so the entity-stats coverage floor lands
        // at the last block it wrote. Live sync then has `bulk_sync_threshold`
        // blocks in which to build undo coverage before a legal shallow fork
        // (up to `DEEP_FORK_DEPTH`) can reach below the floor and demand a
        // rebuild. A threshold under that depth leaves no such room.
        if self.bulk_sync_threshold < DEEP_FORK_DEPTH {
            bail!(
                "config: indexer.bulk_sync_threshold ({}) must be >= DEEP_FORK_DEPTH ({}), \
                 otherwise bulk can hand off with fewer blocks than a legal shallow fork spans \
                 and the first reorg after handoff would demand a full rebuild",
                self.bulk_sync_threshold,
                DEEP_FORK_DEPTH
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The handoff must leave live at least a legal shallow fork's worth of
    /// blocks to build undo coverage over, or the first reorg after bulk would
    /// reach below the coverage floor and demand a rebuild.
    #[test]
    fn test_bulk_sync_threshold_below_deep_fork_depth_is_rejected() {
        let mut config = make_valid_config();
        config.bulk_sync_threshold = DEEP_FORK_DEPTH;
        config
            .validate()
            .expect("exactly DEEP_FORK_DEPTH is allowed");

        config.bulk_sync_threshold = DEEP_FORK_DEPTH - 1;
        let err = config.validate().unwrap_err();
        assert!(
            err.to_string().contains("must be >= DEEP_FORK_DEPTH"),
            "got: {err}"
        );
    }

    #[test]
    fn test_bulk_sync_threshold_is_twice_deep_fork_depth() {
        assert_eq!(default_bulk_sync_threshold(), DEEP_FORK_DEPTH * 2);
        assert_eq!(default_bulk_sync_threshold(), 72);
    }

    #[test]
    fn test_bulk_sync_threshold_exceeds_finalization() {
        const CKB_FINALIZATION_DEPTH: u64 = 24;
        assert!(
            default_bulk_sync_threshold() > CKB_FINALIZATION_DEPTH,
            "bulk_sync_threshold ({}) must exceed CKB finalization depth ({})",
            default_bulk_sync_threshold(),
            CKB_FINALIZATION_DEPTH
        );
    }

    fn make_valid_config() -> Config {
        Config {
            domain_data_path: "/tmp/test".to_string(),
            append_only_data_path: "/tmp/test-ao".to_string(),
            bulk_sync_perf_output_root: String::new(),
            build_version: "0.1.0+feature/foo@abcdef123456".to_string(),
            ckb_rpc_url: "http://localhost:8114".to_string(),
            poll_interval_ms: 1000,
            start_block: None,
            bulk_sync_threshold: 72,
            bulk_memory_budget_gb: None,
            fast_sync_mode: true,
            ckb_db_path: "/var/lib/ckb/data/db".to_string(),
            metadata_path: None,
            network: "mainnet".to_string(),
            force_startup_cleanup: false,
            store_runtime_config: StoreRuntimeConfig::default(),
            decoder_cache_path: default_decoder_cache_path(),
            dob_decode_dir: default_dob_decode_dir(),
            cycles_request_dir: None,
        }
    }

    /// Re-sync round E, round 5, K2: the network's one carrier is built by
    /// the function the network guard uses (`normalize_network`): an alias of
    /// mainnet reads mainnet's registry, and a name it does not know is
    /// refused at the configuration's first use (it read every name but
    /// exactly "mainnet" as testnet).
    #[test]
    fn the_network_is_read_by_the_guards_names_and_an_unknown_one_is_refused() {
        for name in ["mainnet", "ckb", " CKB "] {
            let mut config = make_valid_config();
            config.network = name.to_string();
            assert_eq!(config.network(), Network::Mainnet, "{name:?}");
        }
        for name in ["testnet", "pudge"] {
            let mut config = make_valid_config();
            config.network = name.to_string();
            assert_eq!(config.network(), Network::Testnet, "{name:?}");
        }
        let mut config = make_valid_config();
        config.network = "devnet".to_string();
        let err = config.validate().unwrap_err().to_string();
        assert!(err.contains("devnet"), "{err}");
    }

    #[test]
    fn test_validate_accepts_valid_config() {
        make_valid_config().validate().unwrap();
    }

    #[test]
    fn test_validate_rejects_blank_ckb_db_path() {
        let mut config = make_valid_config();
        config.ckb_db_path = "   ".to_string();
        let err = config.validate().unwrap_err();
        assert!(err.to_string().contains("ckb_db_path is required"));
    }

    #[test]
    fn test_validate_rejects_zero_store_memory_budget_override() {
        let mut config = make_valid_config();
        config.store_runtime_config.memory_budget_gb = Some(0);
        let err = config.validate().unwrap_err();
        assert!(err
            .to_string()
            .contains("store.memory_budget_gb must be > 0"));
    }

    #[test]
    fn test_validate_rejects_zero_bulk_process_memory_budget() {
        let mut config = make_valid_config();
        config.bulk_memory_budget_gb = Some(0);
        let err = config.validate().unwrap_err();
        assert!(err
            .to_string()
            .contains("indexer.bulk_memory_budget_gb must be > 0"));
    }

    #[test]
    fn test_validate_rejects_blank_build_version() {
        let mut config = make_valid_config();
        config.build_version = "   ".to_string();
        let err = config.validate().unwrap_err();
        assert!(err.to_string().contains("build_version must not be blank"));
    }
}
