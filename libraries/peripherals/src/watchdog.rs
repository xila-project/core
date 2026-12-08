//! Hardware watchdog timer contract.
//!
//! A watchdog timer resets the system when nobody feeds it within its
//! timeout. Xila feeds it from `task::watchdog`, which supervises the
//! executors: a task that never yields stops the feeds, and the hardware
//! resets the board instead of leaving it frozen.
//!
//! A target implements [`WatchdogController`] once for the watchdog it
//! dedicates to the operating system, for example a timer group watchdog on
//! Espressif chips or the WDT peripheral of the nRF52840. Only the supervisor
//! owns the controller. Applications cannot reach it: they read the state
//! through `/devices/watchdog` (`device::watchdog`).

#[cfg(feature = "mock")]
mod mock;

#[cfg(feature = "mock")]
pub use mock::MockWatchdog;

use core::time::Duration;

/// Error of a watchdog controller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The hardware cannot use this timeout.
    InvalidTimeout,
    /// The hardware does not provide this action, for example stopping the
    /// nRF52840 WDT after it started.
    Unsupported,
    /// Any other hardware or driver failure.
    Other,
}

impl core::fmt::Display for Error {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(match self {
            Self::InvalidTimeout => "watchdog timeout is out of range",
            Self::Unsupported => "unsupported watchdog action",
            Self::Other => "watchdog action failed",
        })
    }
}

impl core::error::Error for Error {}

/// Hardware-facing watchdog timer.
///
/// The methods are called from a task, never from an interrupt handler.
pub trait WatchdogController {
    /// Starts the watchdog. The system resets when no [`Self::feed`] call
    /// arrives within `timeout`. A started watchdog that the hardware cannot
    /// reconfigure returns [`Error::Unsupported`].
    fn start(&mut self, timeout: Duration) -> Result<(), Error>;

    /// Restarts the timeout of a started watchdog.
    fn feed(&mut self);

    /// Stops the watchdog. The default reports [`Error::Unsupported`], as
    /// for hardware that runs until the next reset once started.
    fn stop(&mut self) -> Result<(), Error> {
        Err(Error::Unsupported)
    }

    /// Whether [`Self::stop`] can succeed on this hardware.
    fn can_stop(&self) -> bool {
        false
    }
}

impl<T: WatchdogController + ?Sized> WatchdogController for &mut T {
    fn start(&mut self, timeout: Duration) -> Result<(), Error> {
        (**self).start(timeout)
    }

    fn feed(&mut self) {
        (**self).feed();
    }

    fn stop(&mut self) -> Result<(), Error> {
        (**self).stop()
    }

    fn can_stop(&self) -> bool {
        (**self).can_stop()
    }
}
