//! System power device contract (`/devices/power`, kind `b'P'`).
//!
//! The device exposes hardware power actions and sleep controls. The lifecycle
//! subsystem stops tasks and commits storage before it requests shutdown.
//! Hosts restrict access through virtual file system permissions.
//!
//! | Number | Command | Direction | Input | Output | Effect |
//! |--------|---------|-----------|-------|--------|--------|
//! | `0x00` | `GET_CAPABILITIES` | Read | `()` | `u8` | Bit set of [`Capabilities`]. |
//! | `0x01` | `POWER_OFF` | Write | `u8` | `()` | Halt or power off with the given exit status. |
//! | `0x02` | `RESTART` | Write | `u8` | `()` | Reset or restart with the given exit status. |
//! | `0x03` | `SLEEP` | Write | `()` | `()` | Enter a low-power state. |
//! | `0x04` | `GET_SLEEP_POLICY` | Read | `()` | `u8` | Read the policy (0 disabled, 1 light sleep). |
//! | `0x05` | `SET_SLEEP_POLICY` | Write | `u8` | `()` | Select the sleep policy. |
//! | `0x06` | `GET_STATISTICS` | Read | `()` | [`Statistics`] | Read light sleep counters and diagnostics. |
//! | `0x07` | `GET_WAKE` | Read | `()` | [`Wake`] | Read the wake sources selected for deep sleep. |
//! | `0x08` | `SET_WAKE` | Write | [`Wake`] | `()` | Select wake sources for deep sleep. |
//!
//! The exit status applies only to hosted targets. An unsupported action
//! fails with `Unsupported`. A successful hardware action may never return.

use file_system::define_command;

define_command!(GET_CAPABILITIES, Read, crate::kind::POWER, 0x00, (), u8);
define_command!(POWER_OFF, Write, crate::kind::POWER, 0x01, u8, ());
define_command!(RESTART, Write, crate::kind::POWER, 0x02, u8, ());
define_command!(SLEEP, Write, crate::kind::POWER, 0x03, (), ());
define_command!(GET_SLEEP_POLICY, Read, crate::kind::POWER, 0x04, (), u8);
define_command!(SET_SLEEP_POLICY, Write, crate::kind::POWER, 0x05, u8, ());
define_command!(
    GET_STATISTICS,
    Read,
    crate::kind::POWER,
    0x06,
    (),
    Statistics
);
define_command!(GET_WAKE, Read, crate::kind::POWER, 0x07, (), Wake);
define_command!(SET_WAKE, Write, crate::kind::POWER, 0x08, Wake, ());

shared::plain_data! {
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Statistics {
        /// Number of light sleeps since boot.
        pub light_sleeps: u32,
        /// Time in light sleep since boot, in milliseconds.
        pub light_sleep_milliseconds: u32,
        /// Bit set of lock classes with a held lock.
        pub held_lock_classes: u8,
        /// Value of the last light sleep wake reason.
        pub last_wake_reason: u8,
        /// Set to zero when encoding.
        pub reserved: [u8; 2],
    }
}

impl Statistics {
    /// Encode the sleep counters and diagnostics from the task subsystem.
    #[inline]
    pub const fn new(
        light_sleeps: u32,
        light_sleep_milliseconds: u32,
        held_lock_classes: u8,
        last_wake_reason: u8,
    ) -> Self {
        Self {
            light_sleeps,
            light_sleep_milliseconds,
            held_lock_classes,
            last_wake_reason,
            reserved: [0; 2],
        }
    }
}

shared::plain_data! {
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Wake {
        /// Seconds until the timer wake. Zero means no timer wake.
        pub timer_seconds: u32,
        /// Bit set of selected sources.
        pub sources: u8,
        /// Set to zero when encoding.
        pub reserved: [u8; 3],
    }
}

impl Wake {
    pub const TIMER: u8 = 1 << 0;
    pub const PIN: u8 = 1 << 1;
}

const _: () = assert!(size_of::<Statistics>() == 12);
const _: () = assert!(size_of::<Wake>() == 8);

/// Bit set of the power actions and wake sources a target supports.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities(pub u8);

impl Capabilities {
    pub const NONE: Self = Self(0);
    pub const POWER_OFF: Self = Self(1 << 0);
    pub const RESTART: Self = Self(1 << 1);
    pub const SLEEP: Self = Self(1 << 2);
    pub const LIGHT_SLEEP: Self = Self(1 << 3);
    pub const WAKE_TIMER: Self = Self(1 << 4);
    pub const WAKE_PIN: Self = Self(1 << 5);

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use file_system::ControlCommand;
    use file_system::ControlDirectionFlags;

    #[test]
    fn commands_have_the_specified_numbers_and_directions() {
        use ControlDirectionFlags as Direction;

        let commands = [
            (GET_CAPABILITIES::IDENTIFIER, Direction::Read, 1),
            (POWER_OFF::IDENTIFIER, Direction::Write, 1),
            (RESTART::IDENTIFIER, Direction::Write, 1),
            (SLEEP::IDENTIFIER, Direction::Write, 0),
            (GET_SLEEP_POLICY::IDENTIFIER, Direction::Read, 1),
            (SET_SLEEP_POLICY::IDENTIFIER, Direction::Write, 1),
            (GET_STATISTICS::IDENTIFIER, Direction::Read, 12),
            (GET_WAKE::IDENTIFIER, Direction::Read, 8),
            (SET_WAKE::IDENTIFIER, Direction::Write, 8),
        ];
        for (number, (identifier, direction, size)) in commands.into_iter().enumerate() {
            assert_eq!(identifier.get_number(), number as u8);
            assert_eq!(identifier.get_kind(), crate::kind::POWER);
            assert_eq!(identifier.get_direction(), direction);
            assert_eq!(identifier.get_size(), size);
        }
    }

    #[test]
    fn capabilities_combine() {
        let capabilities = Capabilities::POWER_OFF.union(Capabilities::RESTART);
        assert!(capabilities.contains(Capabilities::RESTART));
        assert!(!capabilities.contains(Capabilities::SLEEP));
        assert!(Capabilities::NONE.contains(Capabilities::NONE));
        let wake = Capabilities::LIGHT_SLEEP
            .union(Capabilities::WAKE_TIMER)
            .union(Capabilities::WAKE_PIN);
        assert_eq!(wake.0, 0b11_1000);
    }

    #[test]
    fn statistics_clear_the_reserved_bytes() {
        let statistics = Statistics::new(3, 1_500, 0b101, 1);
        assert_eq!(
            statistics,
            Statistics {
                light_sleeps: 3,
                light_sleep_milliseconds: 1_500,
                held_lock_classes: 0b101,
                last_wake_reason: 1,
                reserved: [0; 2],
            }
        );
    }

    #[test]
    fn wake_sources_are_distinct_bits() {
        assert_eq!(Wake::TIMER & Wake::PIN, 0);
        let wake = Wake::default();
        assert_eq!(
            (wake.timer_seconds, wake.sources, wake.reserved),
            (0, 0, [0; 3])
        );
    }
}
