#![no_std]

extern crate alloc;

mod null;

pub use null::*;

#[cfg(feature = "hash")]
mod hash;
#[cfg(feature = "hash")]
pub use hash::HashDevice;

#[cfg(feature = "wifi_mock")]
pub mod wifi;

#[cfg(feature = "bluetooth_mock")]
pub mod bluetooth;
