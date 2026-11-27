mod activity_window;
pub use activity_window::ActivityWindowCache;
mod bounded;
mod mem_cache;
mod tip_memo;

pub use bounded::BoundedCache;
pub use mem_cache::InMemoryCache;
pub use tip_memo::TipMemo;

use serde::{de::DeserializeOwned, Serialize};
use std::time::Duration;

/// Cache backend using in-memory TTL cache.
/// Previously supported Redis; now always uses in-memory storage.
#[derive(Clone)]
pub struct CacheBackend {
    inner: InMemoryCache,
}

impl CacheBackend {
    pub fn new() -> Self {
        Self {
            inner: InMemoryCache::new(),
        }
    }

    pub async fn get<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        self.inner.get(key)
    }

    pub async fn set<T: Serialize>(&self, key: &str, value: &T, ttl: Duration) {
        self.inner.set(key, value, ttl);
    }

    pub async fn delete(&self, key: &str) {
        self.inner.delete(key);
    }
}

impl Default for CacheBackend {
    fn default() -> Self {
        Self::new()
    }
}

pub struct CacheKeys;

impl CacheKeys {
    // v2: the block time and the transaction rates cut (lane exactness, part A2, S5)
    pub const NETWORK_STATS: &'static str = "ckbadger:stats:network:v2";
    pub const LATEST_BLOCKS: &'static str = "ckbadger:blocks:latest";

    pub fn block_by_hash(hash: &str) -> String {
        format!("ckbadger:block:hash:{}", hash)
    }

    pub fn transaction(hash: &str) -> String {
        format!("ckbadger:tx:{}", hash)
    }

    pub fn mining_reward(hash: &str) -> String {
        format!("ckbadger:mining-reward:{}", hash)
    }

    pub fn address_balance(lock_hash_hex: &str) -> String {
        format!("ckbadger:addr:balance:{}", lock_hash_hex)
    }

    /// An address's chain view at one tip block. The value is a view of the
    /// chain, so the key names the view — the tip's number AND hash, as
    /// [`TipMemo`] does: an entry is never served for a later block, nor for a
    /// different block at the same height.
    pub fn address_balance_at(lock_hash_hex: &str, tip: Option<(i64, &[u8])>) -> String {
        match tip {
            Some((number, hash)) => format!(
                "{}:tip:{}:0x{}",
                Self::address_balance(lock_hash_hex),
                number,
                hex::encode(hash)
            ),
            None => format!("{}:tip:none", Self::address_balance(lock_hash_hex)),
        }
    }
}

pub struct CacheTtl;

impl CacheTtl {
    /// The network statistics answer (`/statistics/network`). The tip every page shows (the
    /// status line, the header strip, the first page of `/blocks` and `/transactions`) is this
    /// answer's, which a page reads every 10 s, so that tip trails the indexer by at most this
    /// life plus the page's interval: 5 + 10 s (the owner's ask of 2026-11-27; it was 10 + 10).
    /// The answer is computed only when a request finds no live entry: nothing computes it in
    /// the background.
    pub const NETWORK_STATS: Duration = Duration::from_secs(5);
    /// The recent-activity counts: `/stats/daily-activities` for 7 days or fewer, and
    /// `/stats/activity-summary-24h` (keyed by the tip block's hash besides). 10 s, the life they
    /// had while they borrowed [`Self::NETWORK_STATS`], which became 5 s for the tip alone.
    pub const RECENT_ACTIVITY: Duration = Duration::from_secs(10);
    pub const LATEST_BLOCKS: Duration = Duration::from_secs(5);
    pub const BLOCK: Duration = Duration::from_secs(300);
    pub const TRANSACTION: Duration = Duration::from_secs(300);
    pub const MEMPOOL_INFO: Duration = Duration::from_secs(2);
    pub const MINING_REWARD: Duration = Duration::from_secs(86400);
    pub const ADDRESS_BALANCE: Duration = Duration::from_secs(30);
    /// Chart data is primarily historical and changes slowly (new data only at current day)
    pub const CHART: Duration = Duration::from_secs(21600);
    /// Assets/tokens/object cached data TTL (refreshed every 30s by background loop)
    pub const ASSETS: Duration = Duration::from_secs(45);
    /// Asset ecosystem overview (homepage panel)
    pub const ASSET_ECOSYSTEM: Duration = Duration::from_secs(30);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_cache_backend_get_returns_none_for_missing() {
        let cache = CacheBackend::new();
        let result: Option<String> = cache.get("any_key").await;
        assert!(result.is_none());
    }

    #[tokio::test]
    async fn test_cache_backend_set_and_get() {
        let cache = CacheBackend::new();
        cache.set("key1", &42i64, Duration::from_secs(60)).await;
        let result: Option<i64> = cache.get("key1").await;
        assert_eq!(result, Some(42));
    }

    #[tokio::test]
    async fn test_cache_backend_delete() {
        let cache = CacheBackend::new();
        cache.set("key1", &42i64, Duration::from_secs(60)).await;
        cache.delete("key1").await;
        let result: Option<i64> = cache.get("key1").await;
        assert!(result.is_none());
    }

    #[test]
    fn test_cache_key_address_balance_format() {
        let key = CacheKeys::address_balance("abc123");
        assert_eq!(key, "ckbadger:addr:balance:abc123");
    }

    #[test]
    fn test_cache_key_address_balance_with_hex_hash() {
        let key = CacheKeys::address_balance("0xdeadbeef");
        assert!(key.starts_with("ckbadger:addr:balance:"));
        assert!(key.ends_with("0xdeadbeef"));
    }

    /// The address memo's key changes with the tip block: with its height,
    /// and with its hash at one height (a reorg), so a view of one block is
    /// never the answer for another.
    #[test]
    fn test_cache_key_address_balance_at_names_the_tip_block() {
        let at = |number: i64, hash: u8| {
            CacheKeys::address_balance_at("0xabc", Some((number, &[hash; 32])))
        };
        assert_eq!(
            at(7, 0x07),
            format!("ckbadger:addr:balance:0xabc:tip:7:0x{}", "07".repeat(32))
        );
        assert_ne!(at(7, 0x07), at(8, 0x07), "another height");
        assert_ne!(at(7, 0x07), at(7, 0x70), "same height, other block");
        assert_ne!(
            at(7, 0x07),
            CacheKeys::address_balance_at("0xabd", Some((7, &[0x07; 32]))),
            "another address"
        );
        assert_eq!(
            CacheKeys::address_balance_at("0xabc", None),
            "ckbadger:addr:balance:0xabc:tip:none"
        );
    }

    #[test]
    fn test_cache_key_mining_reward_format() {
        let key = CacheKeys::mining_reward("0xabc");
        assert_eq!(key, "ckbadger:mining-reward:0xabc");
    }

    #[test]
    fn test_cache_ttl_address_balance_is_short() {
        assert!(CacheTtl::ADDRESS_BALANCE.as_secs() >= 10);
        assert!(CacheTtl::ADDRESS_BALANCE.as_secs() <= 120);
    }

    #[test]
    fn test_cache_ttl_mining_reward_is_long() {
        assert!(CacheTtl::MINING_REWARD.as_secs() >= 3600);
    }

    #[test]
    fn test_cache_keys_are_unique() {
        let addr_key = CacheKeys::address_balance("test");
        let block_key = CacheKeys::block_by_hash("test");
        let tx_key = CacheKeys::transaction("test");
        assert_ne!(addr_key, block_key);
        assert_ne!(addr_key, tx_key);
        assert_ne!(block_key, tx_key);
    }

    #[test]
    fn test_cache_ttl_chart_is_six_hours() {
        assert_eq!(CacheTtl::CHART.as_secs(), 21600);
        assert_eq!(CacheTtl::CHART.as_secs() / 3600, 6);
    }

    /// The tip a page shows trails the indexer by at most the statistics answer's life plus the
    /// page's 10 s read: the life is 5 s (ask 5, 2026-11-27; it was 10). The recent-activity
    /// counts, which shared the constant, keep their 10 s.
    #[test]
    fn test_cache_ttl_network_stats_is_five_seconds_and_recent_activity_keeps_ten() {
        assert_eq!(CacheTtl::NETWORK_STATS, Duration::from_secs(5));
        assert_eq!(CacheTtl::RECENT_ACTIVITY, Duration::from_secs(10));
    }

    #[test]
    fn test_cache_ttl_chart_longer_than_block() {
        assert!(CacheTtl::CHART > CacheTtl::BLOCK);
        assert!(CacheTtl::CHART > CacheTtl::TRANSACTION);
        assert!(CacheTtl::CHART > CacheTtl::NETWORK_STATS);
    }
}
