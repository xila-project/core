//! LittleFS storage for Xila block devices.
//!
//! Use [`FileSystem`] to format or mount a block device. Use [`mount_disk`]
//! to mount the LittleFS partition on an existing Xila disk.

#![no_std]
#![warn(missing_docs)]

extern crate alloc;

use littlefs2_sys as littlefs;

mod attributes;
mod callbacks;
mod configuration;
mod constants;
mod directory;
mod error;
mod file;
mod file_system;
mod flags;

use configuration::Configuration;
use directory::*;
use error::*;
use file::*;
pub use file_system::*;
use flags::*;
mod stubs;

mod open_metadata;

#[cfg(test)]
#[allow(
    clippy::disallowed_types,
    reason = "host-only power-loss tests count device operations with std atomics"
)]
mod power_loss;
