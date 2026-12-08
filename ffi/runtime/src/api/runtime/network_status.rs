//! Whether the library may use the network, and how it decides.

use mln_runtime::NetworkReachability;

use crate::ffi;

/// Whether the library may use the network.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum NetworkStatus {
    Online = 1,
    Offline = 2,
}

impl From<NetworkReachability> for NetworkStatus {
    fn from(status: NetworkReachability) -> Self {
        match status {
            NetworkReachability::Online => Self::Online,
            NetworkReachability::Offline => Self::Offline,
        }
    }
}

/// How the library decides whether it may use the network.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum NetworkMode {
    /// Follows the operating system's network reachability while a runtime
    /// is alive, and assumes online where the platform can't report it.
    Automatic = 1,
    /// Permits network requests whatever the operating system's
    /// reachability.
    Online = 2,
    /// Disables network requests whatever the operating system's
    /// reachability.
    Offline = 3,
}

impl From<mln_runtime::NetworkMode> for NetworkMode {
    fn from(mode: mln_runtime::NetworkMode) -> Self {
        match mode {
            mln_runtime::NetworkMode::Automatic => Self::Automatic,
            mln_runtime::NetworkMode::Online => Self::Online,
            mln_runtime::NetworkMode::Offline => Self::Offline,
        }
    }
}

impl From<NetworkMode> for mln_runtime::NetworkMode {
    fn from(mode: NetworkMode) -> Self {
        match mode {
            NetworkMode::Automatic => Self::Automatic,
            NetworkMode::Online => Self::Online,
            NetworkMode::Offline => Self::Offline,
        }
    }
}

/// Reads whether the library may currently use the network.
///
/// In [`NetworkMode::Automatic`], it's the operating system's latest
/// reachability while a runtime is alive, and [`NetworkStatus::Online`]
/// otherwise.
#[ffi::export]
#[ffi(c_name = "network_get_status")]
#[must_use]
pub fn get_network_status() -> NetworkStatus {
    mln_runtime::network_status().into()
}

/// Reads how the library decides whether it may use the network.
#[ffi::export]
#[ffi(c_name = "network_get_mode")]
#[must_use]
pub fn get_network_mode() -> NetworkMode {
    mln_runtime::network_mode().into()
}

/// Sets how the library decides whether it may use the network.
///
/// The mode starts as [`NetworkMode::Automatic`] and applies to every runtime
/// in the process. While the status is [`NetworkStatus::Offline`], the library
/// starts no network requests. The requests that wait retry when the status
/// returns to [`NetworkStatus::Online`] or the active network path changes.
#[ffi::export]
#[ffi(c_name = "network_set_mode")]
pub fn set_network_mode(mode: NetworkMode) {
    mln_runtime::set_network_mode(mode.into());
}
