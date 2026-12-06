//! The network status that every runtime in the process follows.

use std::sync::{Arc, LazyLock};

use mln_engine::storage::network_status::NetworkStatus;

/// The process's network status: one instance, which every runtime that an
/// adapter creates shares, so that setting it reaches each of them.
#[must_use]
pub fn status() -> Arc<NetworkStatus> {
    static STATUS: LazyLock<Arc<NetworkStatus>> = LazyLock::new(Arc::default);
    Arc::clone(&STATUS)
}
