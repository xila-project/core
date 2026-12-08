//! Watchdog device contract (`/devices/watchdog`, kind `b'W'`).
//!
//! The node reports the state of the hardware watchdog that `task::watchdog`
//! feeds while every executor makes progress. It is read-only: applications
//! cannot feed, stop or reconfigure the watchdog, because a watchdog that a
//! program can disable no longer recovers the board from a hang. The board
//! selects the timeout when it starts the supervisor. Plain `read` and
//! `write` fail with `Unsupported`.
//!
//! | Number | Command      | Direction | Input | Output              | Effect                          |
//! |--------|--------------|-----------|-------|---------------------|---------------------------------|
//! | `0x00` | `GET_STATUS` | Read      | `()`  | `WatchdogStatusAbi` | Returns the state of the watchdog. |

use file_system::define_command;

/// Path of the watchdog device node in the virtual file system.
pub const WATCHDOG_PATH: &str = "/devices/watchdog";

/// Version of the watchdog control ABI payload.
pub const ABI_VERSION: u16 = 1;

/// Status flag: a supervisor runs and feeds the watchdog.
pub const RUNNING: u16 = 1 << 0;
/// Status flag: the hardware can stop the watchdog.
pub const CAN_STOP: u16 = 1 << 1;
/// Status flag: the last check found a stalled executor and did not feed.
pub const STARVED: u16 = 1 << 2;

shared::plain_data! {
    #[repr(C)]
    /// State of the supervised watchdog: 16 bytes without padding.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct WatchdogStatusAbi {
        /// [`ABI_VERSION`].
        pub version: u16,
        /// Bit set of [`RUNNING`], [`CAN_STOP`] and [`STARVED`].
        pub flags: u16,
        /// Timeout of the running watchdog in milliseconds, 0 when not running.
        pub timeout_milliseconds: u32,
        /// Number of feeds since start-up, wrapping.
        pub feeds: u32,
        /// Number of supervised executors.
        pub executors: u32,
    }
}

define_command!(
    GET_STATUS,
    Read,
    crate::kind::WATCHDOG,
    0,
    (),
    WatchdogStatusAbi
);

#[cfg(test)]
mod tests {
    use super::*;
    use file_system::{ControlCommand, ControlDirectionFlags};

    #[test]
    fn status_is_a_read_command_with_a_fixed_layout() {
        assert!(
            GET_STATUS::IDENTIFIER
                .get_direction()
                .contains(ControlDirectionFlags::Read)
        );
        assert!(
            !GET_STATUS::IDENTIFIER
                .get_direction()
                .contains(ControlDirectionFlags::Write)
        );
        assert_eq!(core::mem::size_of::<WatchdogStatusAbi>(), 16);
    }
}
