//! Items that break the front-end's rules.

pub const EPOCH: u32 = 0;

pub mod items;

#[cfg(target_os = "linux")]
pub mod linux;
