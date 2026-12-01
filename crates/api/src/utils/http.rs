use std::sync::LazyLock;
use std::time::Duration;

/// The CKB node's JSON-RPC as one router reaches it: the node's URL and the
/// router's own HTTP clients for it, made once per [`crate::AppState`].
///
/// A `reqwest::Client` keeps its connections open for the next request, and
/// each connection is driven by a task on the tokio runtime that opened it.
/// So the clients belong to the state, which serves on one runtime, and never
/// to the process: a process-wide client hands a request to an open
/// connection whatever runtime drives it, and when that runtime ends, the
/// request in flight on it ends too ("error sending request", beneath it
/// "dispatch task is gone: runtime dropped the dispatch task").
#[derive(Clone)]
pub struct NodeRpc {
    url: String,
    /// Node calls with no deadline of their own.
    client: reqwest::Client,
    /// The tx-pool source's calls, bounded ([`crate::pool::HttpPoolSource`]).
    pool_client: reqwest::Client,
}

impl NodeRpc {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            client: reqwest::Client::new(),
            pool_client: crate::pool::source::pool_rpc_client(),
        }
    }

    /// The node's JSON-RPC URL.
    pub fn url(&self) -> &str {
        &self.url
    }

    pub(crate) fn client(&self) -> &reqwest::Client {
        &self.client
    }

    pub(crate) fn pool_client(&self) -> &reqwest::Client {
        &self.pool_client
    }
}

/// How long the frontend proxy waits for a co-located `ckbadger-api` to accept
/// the connection. Loopback either answers immediately or is not there.
const PROXY_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// How long the frontend proxy tolerates *silence* from an upstream.
///
/// This bounds the idle gap between reads (including the wait for the response
/// head), not the total transfer, so an arbitrarily long streaming response
/// stays safe while a wedged upstream is released instead of pinning the
/// connection forever.
pub(crate) const PROXY_READ_TIMEOUT: Duration = Duration::from_secs(60);

/// Dedicated HTTP client for the frontend reverse proxy.
///
/// Deliberately separate from [`NodeRpc`]'s clients: those serve CKB
/// JSON-RPC calls whose timeout policy is a different concern, whereas the
/// proxy relays browser traffic and must never let one stalled backend hold a
/// browser connection (and a pooled socket) open indefinitely.
static PROXY_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .connect_timeout(PROXY_CONNECT_TIMEOUT)
        .read_timeout(PROXY_READ_TIMEOUT)
        .build()
        .expect("proxy HTTP client with static timeouts")
});

/// Return a reference to the frontend reverse-proxy HTTP client.
pub fn proxy_http_client() -> &'static reqwest::Client {
    &PROXY_CLIENT
}
