//! Sleep policy for the executor idle path (`power_management` feature).
//!
//! A platform executor halts the CPU when no task is ready. With this
//! module, its idle path can enter light sleep instead: a state that gates
//! the high-frequency clocks, keeps RAM and resumes at the same place.
//! [`select_idle_state`] allows light sleep when all these conditions are
//! true:
//!
//! - the policy is `Policy::LightSleep` (it starts as
//!   `Policy::Disabled` at each boot);
//! - no [`SleepLock`] is held;
//! - the next timer is at least the minimum residency of the board away.
//!
//! # Sleep locks
//!
//! A driver holds a [`SleepLock`] while light sleep would break its work,
//! for example while a radio is on or while it waits for an interrupt that
//! cannot wake the chip:
//!
//! ```
//! use task::power::{LockClass, SleepLock};
//!
//! let lock = SleepLock::acquire(LockClass::Network);
//! // The radio is on.
//! drop(lock);
//! ```
//!
//! # Platform hook
//!
//! The idle path calls [`select_idle_state`] after it masked interrupts and
//! found no pending work, then halts or sleeps:
//!
//! ```ignore
//! match task::power::select_idle_state(until_next_timer, MINIMUM_RESIDENCY) {
//!     IdleState::Halt => halt(),
//!     IdleState::LightSleep => {
//!         let reason = light_sleep();
//!         task::power::record_light_sleep(microseconds_asleep, reason);
//!     }
//! }
//! ```
//!
//! Light sleep stops every core. A firmware with more than one executor
//! must leave the policy disabled: this module does not count idle
//! executors. The platform must also prevent work or lock acquisition
//! on another core between state selection and sleep entry.
//!
//! Without the `power_management` feature, [`SleepLock`] is a zero-sized
//! type, [`select_idle_state`] always returns [`IdleState::Halt`] and the
//! module adds no code or static data.

pub use peripherals::power::WakeReason;

#[cfg(not(feature = "power_management"))]
pub use disabled::{SleepLock, record_light_sleep, select_idle_state};
#[cfg(feature = "power_management")]
pub use enabled::{
    Policy, SleepLock, Statistics, policy, record_light_sleep, select_idle_state, set_policy,
    statistics,
};

/// Number of lock classes.
#[cfg(feature = "power_management")]
const LOCK_CLASSES: usize = 8;

/// The holder of a [`SleepLock`]. With power management enabled,
/// `Statistics::held_lock_classes` reports which classes hold a lock.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockClass {
    /// A screen that is not off.
    Display = 0,
    /// A network interface, for example a radio that is on.
    Network = 1,
    /// A console with a connected host or recent input.
    Console = 2,
    /// A storage transfer or transaction.
    Storage = 3,
    /// An open audio stream.
    Audio = 4,
    /// An enabled Bluetooth controller.
    Bluetooth = 5,
    /// A peripheral transfer that waits for an interrupt.
    Peripheral = 6,
    /// Any other holder.
    Other = 7,
}

/// What the executor idle path does until the next wake-up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdleState {
    /// Halt the CPU until the next interrupt. All clocks stay on.
    Halt,
    /// Enter light sleep until the next timer or an armed wake source.
    LightSleep,
}

#[cfg(feature = "power_management")]
mod enabled {
    use core::cell::Cell;

    use embassy_sync::blocking_mutex::{Mutex, raw::CriticalSectionRawMutex};
    use portable_atomic::{AtomicU8, Ordering};

    use super::{IdleState, LOCK_CLASSES, LockClass, WakeReason};

    /// The sleep policy that the user selected.
    #[repr(u8)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Policy {
        /// The idle path only halts the CPU. This is the state at boot.
        Disabled = 0,
        /// The idle path may enter light sleep.
        LightSleep = 1,
    }

    /// Counters for measurements and diagnostics.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Statistics {
        /// Number of light sleeps since boot. Wraps.
        pub light_sleeps: u32,
        /// Time in light sleep since boot, in milliseconds. Wraps after 49 days.
        pub light_sleep_milliseconds: u32,
        /// Bit set of the lock classes that hold a lock: bit `n` is the
        /// [`LockClass`] with value `n`.
        pub held_lock_classes: u8,
        /// The [`WakeReason`] of the last light sleep, as its value.
        pub last_wake_reason: u8,
    }

    #[derive(Clone, Copy)]
    struct SleepCounters {
        light_sleeps: u32,
        milliseconds: u32,
        remainder_microseconds: u16,
        last_wake_reason: WakeReason,
    }

    pub(super) struct Power {
        locks: [AtomicU8; LOCK_CLASSES],
        policy: AtomicU8,
        // Writers and statistics snapshots share one critical section.
        // The idle path reads only the policy and lock atomics.
        counters: Mutex<CriticalSectionRawMutex, Cell<SleepCounters>>,
    }

    pub(super) static POWER: Power = Power::new();

    impl Power {
        pub(super) const fn new() -> Self {
            Self {
                locks: [const { AtomicU8::new(0) }; LOCK_CLASSES],
                policy: AtomicU8::new(Policy::Disabled as u8),
                counters: Mutex::new(Cell::new(SleepCounters {
                    light_sleeps: 0,
                    milliseconds: 0,
                    remainder_microseconds: 0,
                    last_wake_reason: WakeReason::Unknown,
                })),
            }
        }

        pub(super) fn acquire(&self, class: LockClass) {
            self.counters.lock(|_| {
                let count = &self.locks[class as usize];
                let held = count.load(Ordering::Relaxed);
                // A wrapped count would allow sleep while locks are held.
                assert!(held != u8::MAX, "too many sleep locks of one class");
                count.store(held + 1, Ordering::Release);
            });
        }

        pub(super) fn release(&self, class: LockClass) {
            self.counters.lock(|_| {
                let count = &self.locks[class as usize];
                let held = count.load(Ordering::Relaxed);
                debug_assert!(held != 0, "sleep lock released twice");
                count.store(held.saturating_sub(1), Ordering::Release);
            });
        }

        pub(super) fn set_policy(&self, policy: Policy) {
            self.policy.store(policy as u8, Ordering::Release);
        }

        pub(super) fn policy(&self) -> Policy {
            if self.policy.load(Ordering::Acquire) == Policy::LightSleep as u8 {
                Policy::LightSleep
            } else {
                Policy::Disabled
            }
        }

        fn held_lock_classes(&self) -> u8 {
            let mut classes = 0;
            for (class, count) in self.locks.iter().enumerate() {
                if count.load(Ordering::Acquire) != 0 {
                    classes |= 1 << class;
                }
            }
            classes
        }

        pub(super) fn select_idle_state(
            &self,
            microseconds_until_next_timer: u64,
            minimum_residency_microseconds: u64,
        ) -> IdleState {
            if self.policy() == Policy::LightSleep
                && microseconds_until_next_timer >= minimum_residency_microseconds
                && self
                    .locks
                    .iter()
                    .all(|count| count.load(Ordering::Acquire) == 0)
            {
                IdleState::LightSleep
            } else {
                IdleState::Halt
            }
        }

        pub(super) fn record_light_sleep(&self, microseconds: u64, reason: WakeReason) {
            self.counters.lock(|counters| {
                let previous = counters.get();
                // Add only the remainder so a u64 duration cannot overflow.
                let remainder = (microseconds % 1_000) as u16 + previous.remainder_microseconds;
                let milliseconds =
                    ((microseconds / 1_000) as u32).wrapping_add(u32::from(remainder / 1_000));
                counters.set(SleepCounters {
                    light_sleeps: previous.light_sleeps.wrapping_add(1),
                    milliseconds: previous.milliseconds.wrapping_add(milliseconds),
                    remainder_microseconds: remainder % 1_000,
                    last_wake_reason: reason,
                });
            });
        }

        pub(super) fn statistics(&self) -> Statistics {
            self.counters.lock(|counters| {
                let counters = counters.get();
                Statistics {
                    light_sleeps: counters.light_sleeps,
                    light_sleep_milliseconds: counters.milliseconds,
                    held_lock_classes: self.held_lock_classes(),
                    last_wake_reason: counters.last_wake_reason as u8,
                }
            })
        }
    }

    /// Keeps the system out of light sleep until it is dropped.
    ///
    /// The guard is one byte. A leaked guard keeps the system out of light
    /// sleep until the next boot.
    #[must_use = "the lock is released when the guard is dropped"]
    #[derive(Debug, Default)]
    pub struct SleepLock(Option<LockClass>);

    impl SleepLock {
        /// Acquire a sleep lock for `class`.
        ///
        /// Acquisition and drop take a short critical section. Both can run
        /// in an interrupt handler that can enter the platform critical section.
        ///
        /// # Panics
        ///
        /// Panics when 255 locks of `class` are already held.
        pub fn acquire(class: LockClass) -> Self {
            POWER.acquire(class);
            Self(Some(class))
        }

        /// Whether this guard holds a lock. The default guard is empty.
        pub const fn is_held(&self) -> bool {
            self.0.is_some()
        }
    }

    impl Drop for SleepLock {
        fn drop(&mut self) {
            if let Some(class) = self.0 {
                POWER.release(class);
            }
        }
    }

    /// Select the sleep policy. The caller must enforce write access to the
    /// system power device before applying a user request.
    pub fn set_policy(policy: Policy) {
        POWER.set_policy(policy);
    }

    /// The selected sleep policy.
    pub fn policy() -> Policy {
        POWER.policy()
    }

    /// Select the state for an idle executor.
    ///
    /// `microseconds_until_next_timer` is the time to the next timer of the
    /// timer queue, `u64::MAX` when none is armed.
    /// `minimum_residency_microseconds` is the shortest light sleep that
    /// saves energy on the board.
    ///
    /// The function only loads atomics. Call it with interrupts masked,
    /// after the check for pending work, so that a lock acquired by an
    /// interrupt handler is seen at the next idle pass.
    pub fn select_idle_state(
        microseconds_until_next_timer: u64,
        minimum_residency_microseconds: u64,
    ) -> IdleState {
        POWER.select_idle_state(
            microseconds_until_next_timer,
            minimum_residency_microseconds,
        )
    }

    /// Record one light sleep of `microseconds` that `reason` ended.
    pub fn record_light_sleep(microseconds: u64, reason: WakeReason) {
        POWER.record_light_sleep(microseconds, reason);
    }

    /// The counters since boot.
    pub fn statistics() -> Statistics {
        POWER.statistics()
    }
}

#[cfg(not(feature = "power_management"))]
mod disabled {
    use super::{IdleState, LockClass, WakeReason};

    /// Keeps the system out of light sleep until it is dropped. Without the
    /// `power_management` feature the system never enters light sleep and
    /// the guard is a zero-sized type.
    #[must_use = "the lock is released when the guard is dropped"]
    #[derive(Debug, Default)]
    pub struct SleepLock(());

    impl SleepLock {
        /// Acquire a sleep lock for `class`.
        #[inline(always)]
        pub fn acquire(class: LockClass) -> Self {
            let _ = class;
            Self(())
        }

        /// Whether this guard holds a lock. Always false without power management.
        #[inline(always)]
        pub const fn is_held(&self) -> bool {
            false
        }
    }

    /// Select the state for an idle executor: always [`IdleState::Halt`]
    /// without the `power_management` feature.
    #[inline(always)]
    pub fn select_idle_state(
        microseconds_until_next_timer: u64,
        minimum_residency_microseconds: u64,
    ) -> IdleState {
        let _ = (
            microseconds_until_next_timer,
            minimum_residency_microseconds,
        );
        IdleState::Halt
    }

    /// Record one light sleep. Does nothing without the `power_management`
    /// feature.
    #[inline(always)]
    pub fn record_light_sleep(microseconds: u64, reason: WakeReason) {
        let _ = (microseconds, reason);
    }
}

#[cfg(all(test, not(feature = "power_management")))]
mod tests {
    use super::{IdleState, LockClass, SleepLock, WakeReason};

    #[test]
    fn disabled_feature_always_halts_and_adds_no_state() {
        assert_eq!(core::mem::size_of::<SleepLock>(), 0);
        let _lock = SleepLock::acquire(LockClass::Other);
        super::record_light_sleep(1_000, WakeReason::Timer);
        assert_eq!(super::select_idle_state(u64::MAX, 0), IdleState::Halt);
    }

    #[test]
    fn disabled_guards_never_hold_a_lock() {
        assert!(!SleepLock::acquire(LockClass::Display).is_held());
        assert!(!SleepLock::default().is_held());
    }
}

#[cfg(all(test, feature = "power_management"))]
mod tests {
    use super::enabled::{POWER, Policy, Power, SleepLock, Statistics};
    use super::{IdleState, LockClass, WakeReason};

    const RESIDENCY: u64 = 20_000;

    #[test]
    fn state_is_small() {
        assert_eq!(core::mem::size_of::<SleepLock>(), 1);
        assert_eq!(core::mem::size_of::<Power>(), 24);
        assert!(core::mem::size_of::<Statistics>() <= 12);
    }

    #[test]
    fn policy_starts_disabled_and_halts() {
        let power = Power::new();
        assert_eq!(power.policy(), Policy::Disabled);
        assert_eq!(
            power.select_idle_state(u64::MAX, RESIDENCY),
            IdleState::Halt
        );
    }

    #[test]
    fn light_sleep_needs_the_minimum_residency() {
        let power = Power::new();
        power.set_policy(Policy::LightSleep);
        assert_eq!(
            power.select_idle_state(RESIDENCY - 1, RESIDENCY),
            IdleState::Halt
        );
        assert_eq!(
            power.select_idle_state(RESIDENCY, RESIDENCY),
            IdleState::LightSleep
        );
        // No timer is armed.
        assert_eq!(
            power.select_idle_state(u64::MAX, RESIDENCY),
            IdleState::LightSleep
        );
        power.set_policy(Policy::Disabled);
        assert_eq!(
            power.select_idle_state(u64::MAX, RESIDENCY),
            IdleState::Halt
        );
    }

    #[test]
    fn a_held_lock_prevents_light_sleep_until_every_holder_released_it() {
        let power = Power::new();
        power.set_policy(Policy::LightSleep);
        power.acquire(LockClass::Network);
        power.acquire(LockClass::Network);
        power.acquire(LockClass::Display);
        assert_eq!(
            power.statistics().held_lock_classes,
            1 << LockClass::Network as u8 | 1 << LockClass::Display as u8
        );
        assert_eq!(
            power.select_idle_state(u64::MAX, RESIDENCY),
            IdleState::Halt
        );

        power.release(LockClass::Display);
        power.release(LockClass::Network);
        assert_eq!(
            power.select_idle_state(u64::MAX, RESIDENCY),
            IdleState::Halt
        );

        power.release(LockClass::Network);
        assert_eq!(power.statistics().held_lock_classes, 0);
        assert_eq!(
            power.select_idle_state(u64::MAX, RESIDENCY),
            IdleState::LightSleep
        );
    }

    #[test]
    #[should_panic(expected = "too many sleep locks")]
    fn a_lock_count_never_wraps() {
        let power = Power::new();
        for _ in 0..=u8::MAX {
            power.acquire(LockClass::Other);
        }
    }

    #[test]
    fn statistics_keep_the_time_below_one_millisecond() {
        let power = Power::new();
        assert_eq!(power.statistics(), Statistics::default());

        power.record_light_sleep(1_600, WakeReason::Timer);
        power.record_light_sleep(1_600, WakeReason::Pin);
        let statistics = power.statistics();
        assert_eq!(statistics.light_sleeps, 2);
        // 3,200 microseconds: the two remainders add up to one millisecond.
        assert_eq!(statistics.light_sleep_milliseconds, 3);
        assert_eq!(statistics.last_wake_reason, WakeReason::Pin as u8);

        power.record_light_sleep(u64::MAX, WakeReason::Other);
        let statistics = power.statistics();
        assert_eq!(statistics.light_sleeps, 3);
        assert_eq!(
            statistics.light_sleep_milliseconds,
            ((3_200_u128 + u128::from(u64::MAX)) / 1_000) as u32,
        );
        assert_eq!(statistics.last_wake_reason, WakeReason::Other as u8);
    }

    /// The only test that uses the process-wide state.
    #[test]
    fn the_guard_releases_its_lock_when_dropped() {
        let class = 1 << LockClass::Other as u8;
        assert_eq!(POWER.statistics().held_lock_classes & class, 0);
        let lock = SleepLock::acquire(LockClass::Other);
        assert_eq!(super::statistics().held_lock_classes & class, class);
        super::set_policy(Policy::LightSleep);
        assert_eq!(super::select_idle_state(u64::MAX, 0), IdleState::Halt);
        drop(lock);
        assert_eq!(super::statistics().held_lock_classes & class, 0);
        assert_eq!(super::select_idle_state(u64::MAX, 0), IdleState::LightSleep);
        super::set_policy(Policy::Disabled);
        assert_eq!(super::policy(), Policy::Disabled);
    }
}
