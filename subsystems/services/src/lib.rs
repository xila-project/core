//! Packaged services: programs that Xila starts at boot and restarts by policy.
//! The README describes the service files; decision record 0381 the design.
#![no_std]

extern crate alloc;

mod identity;
#[cfg(feature = "log_output")]
mod output;
mod service;
mod supervisor;

pub use identity::home;
pub use service::{Restart, Service};
pub use supervisor::{run, start};

use core::time::Duration;
use file_system::Path;

/// The directory that holds one file for each service.
pub const DIRECTORY: &Path = Path::SYSTEM_SERVICES;

/// The largest service file that is read, in bytes.
pub const MAXIMUM_FILE_SIZE: usize = 512;

/// The largest number of services. The supervisor ignores more files.
pub const MAXIMUM_SERVICES: usize = 8;

/// The largest number of consecutive restarts of one service with the
/// `on_failure` policy. The `always` policy has no limit.
pub const MAXIMUM_RESTARTS: u8 = 5;

/// The largest back-off, in time units.
pub const MAXIMUM_BACK_OFF: u32 = 300;

/// The run time, in time units, after which the restart count of a service
/// goes back to zero.
pub const STABLE_RUN_TIME: u32 = 60;

/// The time unit of [`start`]: the back-off before restart `n` is `2^(n - 1)`
/// units, at most [`MAXIMUM_BACK_OFF`].
pub const TIME_UNIT: Duration = Duration::from_secs(1);

// The standard input of every service, and the output and the error output of a
// service whose messages do not go to `/devices/log`.
pub const STANDARD_INPUT: &str = "/devices/standard_io/null";
pub const STANDARD_OUTPUT: &str = "/devices/standard_io/output";
pub const STANDARD_ERROR: &str = "/devices/standard_io/error";
