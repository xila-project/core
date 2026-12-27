#![no_std]
#![warn(unreachable_pub, clippy::wildcard_imports)]

extern crate alloc;

mod null;

pub use null::NullDevice;

#[cfg(feature = "log_device")]
pub mod log;

#[cfg(feature = "hash")]
mod hash;
#[cfg(feature = "hash")]
pub use hash::HashDevice;

#[cfg(feature = "terminal")]
pub mod terminal;

#[cfg(feature = "wifi_mock")]
pub mod wifi;

#[cfg(feature = "bluetooth_mock")]
pub mod bluetooth;
