//! System power controller contract.
//!
//! A target implements the actions it supports. Default methods return
//! [`Kind::Unsupported`].

use io_error::{Kind, Result};

/// Hardware power actions and deep sleep wake selection.
///
/// The lifecycle calls `power_off`, `restart` and `sleep` after it stops tasks
/// and commits storage. Those methods must complete without waiting for other
/// tasks and may never return.
pub trait PowerController {
    /// Supported operations as `device::power::Capabilities` bits.
    ///
    /// Bits 0 to 5 are power off, restart, sleep, light sleep, timer wake and
    /// pin wake, in that order.
    fn capabilities(&self) -> u8;

    /// Halt or remove power. `status` is a process exit status on hosted
    /// targets and ignored elsewhere.
    fn power_off(&mut self, status: u8) -> Result<()> {
        let _ = status;
        Err(Kind::Unsupported)
    }

    /// Reset the system or restart the runtime instance.
    fn restart(&mut self, status: u8) -> Result<()> {
        let _ = status;
        Err(Kind::Unsupported)
    }

    /// Enter a low-power state the system resumes from.
    fn sleep(&mut self) -> Result<()> {
        Err(Kind::Unsupported)
    }

    /// Select wake sources for deep sleep.
    ///
    /// `timer_seconds` is the time until a timer wake. Zero disables the timer.
    /// In `sources`, bit 0 selects the timer and bit 1 selects a pin source.
    /// Return [`Kind::Unsupported`] if the target cannot arm a selected source.
    fn set_wake(&mut self, timer_seconds: u32, sources: u8) -> Result<()> {
        let _ = (timer_seconds, sources);
        Err(Kind::Unsupported)
    }

    /// Return the selected wake configuration as (timer seconds, source bits).
    fn wake(&self) -> Result<(u32, u8)> {
        Err(Kind::Unsupported)
    }
}

/// Hardware operations for a platform executor's light sleep path.
pub trait SleepController {
    /// Microseconds until the next timer of the timer queue.
    /// Return `u64::MAX` when no timer is armed.
    fn microseconds_until_next_timer(&self) -> u64;

    /// Shortest sleep that saves energy on this board.
    fn minimum_residency_microseconds(&self) -> u64;

    /// Enter light sleep until the next timer or a wake source.
    /// The executor calls this with interrupts masked.
    fn light_sleep(&mut self) -> WakeReason;
}

/// What ended a light sleep.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WakeReason {
    /// No light sleep ended yet, or the platform cannot tell.
    Unknown = 0,
    /// The sleep timer, armed for the next timer of the timer queue.
    Timer = 1,
    /// A pin: a touch panel interrupt, a button or a header pin.
    Pin = 2,
    /// Console input or a host connection.
    Console = 3,
    /// Any other wake source.
    Other = 4,
}

#[cfg(test)]
mod tests {
    use io_error::Kind;

    use super::PowerController;

    struct Minimal;

    impl PowerController for Minimal {
        fn capabilities(&self) -> u8 {
            0
        }
    }

    #[test]
    fn default_actions_are_unsupported() {
        let mut controller = Minimal;
        assert_eq!(controller.capabilities(), 0);
        assert_eq!(controller.power_off(0), Err(Kind::Unsupported));
        assert_eq!(controller.restart(0), Err(Kind::Unsupported));
        assert_eq!(controller.sleep(), Err(Kind::Unsupported));
        assert_eq!(controller.set_wake(10, 1), Err(Kind::Unsupported));
        assert_eq!(controller.wake(), Err(Kind::Unsupported));
    }
}
