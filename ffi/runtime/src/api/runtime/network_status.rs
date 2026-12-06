//! Whether the library may use the network.

use mln_engine::storage::network_status::Status;

use crate::{ffi, network};

/// Whether the library may use the network.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum NetworkStatus {
    Online = 1,
    Offline = 2,
}

impl From<Status> for NetworkStatus {
    fn from(status: Status) -> Self {
        match status {
            Status::Online => Self::Online,
            Status::Offline => Self::Offline,
        }
    }
}

impl From<NetworkStatus> for Status {
    fn from(status: NetworkStatus) -> Self {
        match status {
            NetworkStatus::Online => Self::Online,
            NetworkStatus::Offline => Self::Offline,
        }
    }
}

/// Reads whether the library may use the network.
#[ffi::export]
#[ffi(c_name = "network_get_status")]
#[must_use]
pub fn get_network_status() -> NetworkStatus {
    network::status().get().into()
}

/// Tells the library whether it may use the network.
///
/// While the status is [`NetworkStatus::Offline`], the library starts no
/// network requests. The requests that wait start when the status returns to
/// [`NetworkStatus::Online`]. The status starts as online and applies to every
/// runtime in the process.
#[ffi::export]
#[ffi(c_name = "network_set_status")]
pub fn set_network_status(status: NetworkStatus) {
    network::status().set(status.into());
}
