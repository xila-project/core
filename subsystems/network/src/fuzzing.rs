//! Entry points for the fuzz harnesses in the repository `fuzz/` crate.
//!
//! The `fuzzing` feature enables this module. Firmware builds never enable it.

use core::time::Duration;

/// Parse an SNTP configuration file body. Returns the number of servers and
/// the resynchronization interval, or `None` when the file is rejected.
pub fn parse_sntp_configuration(text: &str) -> Option<(usize, Duration)> {
    crate::sntp::configuration::parse(text)
        .ok()
        .map(|configuration| (configuration.servers.len(), configuration.resync_interval))
}

/// The largest SNTP configuration file that the service reads.
pub const MAXIMUM_SNTP_CONFIGURATION_SIZE: usize =
    crate::sntp::configuration::MAXIMUM_CONFIGURATION_SIZE;
