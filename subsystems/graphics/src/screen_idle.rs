//! Dim and turn off the screen backlight after a period without input.
//!
//! The input layer calls [`ScreenIdleState::observe`] for every read of an
//! input device, and the graphics loop calls [`ScreenIdleState::tick`] after
//! each LVGL timer handler. Nothing runs between those calls, so an idle
//! screen costs no wake-ups beyond the ones that LVGL already makes.
//!
//! The first input after the backlight went off wakes the screen and is not
//! delivered: the rest of that touch or key press is also withheld, so that
//! a tap on a dark screen cannot press a button that nobody saw. The first
//! input while the screen is only dimmed wakes it and is delivered.
use crate::Result;
use crate::appearance::MINIMUM_BRIGHTNESS;
use core::cell::Cell;
use device::screen::BRIGHTNESS_OFF;
use portable_atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use task::power::{LockClass, SleepLock};

const AWAKE: u8 = 0;
const DIMMED: u8 = 1;
const OFF: u8 = 2;
/// Both timeouts are zero, or the screen has no brightness control.
const DISABLED: u8 = 3;

/// Backlight state of the main screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenState {
    /// The backlight is at the level that the user chose.
    Awake,
    /// The backlight is dimmed. The next input restores it.
    Dimmed,
    /// The backlight is off. The next input restores it and is not delivered.
    Off,
}

/// The backlight of a screen.
pub(crate) trait Backlight {
    fn level(&self) -> Result<u8>;
    fn set_level(&self, level: u8) -> Result<()>;
    fn sleep_lock(&self) -> &Cell<SleepLock>;
}

/// Level that a dimmed screen shows: a quarter of the chosen level, but never
/// below [`MINIMUM_BRIGHTNESS`] and never above the chosen level.
fn dimmed_level(level: u8) -> u8 {
    (level / 4).max(MINIMUM_BRIGHTNESS).min(level)
}

pub(crate) struct ScreenIdleState {
    /// Milliseconds without input before dimming. Zero never dims.
    dim_after: AtomicU32,
    /// Milliseconds without input before the backlight goes off. Zero never
    /// turns it off.
    off_after: AtomicU32,
    /// Tick time of the last input, in milliseconds.
    last_activity: AtomicU32,
    phase: AtomicU8,
    /// Level to restore on wake.
    saved_level: AtomicU8,
    /// The first input after a blank requested a restore for the next tick.
    wake_requested: AtomicBool,
}

/// The state of the process-wide graphics manager.
pub(crate) static STATE: ScreenIdleState = ScreenIdleState::new();

impl ScreenIdleState {
    pub(crate) const fn new() -> Self {
        Self {
            dim_after: AtomicU32::new(0),
            off_after: AtomicU32::new(0),
            last_activity: AtomicU32::new(0),
            phase: AtomicU8::new(DISABLED),
            saved_level: AtomicU8::new(u8::MAX),
            wake_requested: AtomicBool::new(false),
        }
    }

    /// Replace the timeouts. A blank screen wakes, and the countdown restarts.
    pub(crate) fn configure(&self, now: u32, dim_seconds: u16, off_seconds: u16) {
        self.dim_after
            .store(u32::from(dim_seconds) * 1000, Ordering::Relaxed);
        self.off_after
            .store(u32::from(off_seconds) * 1000, Ordering::Relaxed);
        self.last_activity.store(now, Ordering::Relaxed);
        if matches!(self.phase.load(Ordering::Relaxed), DIMMED | OFF) {
            self.wake_requested.store(true, Ordering::Relaxed);
        } else {
            self.finish_wake();
        }
    }

    fn finish_wake(&self) {
        let enabled = self.dim_after.load(Ordering::Relaxed) != 0
            || self.off_after.load(Ordering::Relaxed) != 0;
        self.phase
            .store(if enabled { AWAKE } else { DISABLED }, Ordering::Relaxed);
    }

    pub(crate) fn observes_input(&self) -> bool {
        self.phase.load(Ordering::Relaxed) != DISABLED
    }

    pub(crate) fn needs_tick(&self) -> bool {
        match self.phase.load(Ordering::Relaxed) {
            DISABLED => false,
            OFF => self.wake_requested.load(Ordering::Relaxed),
            _ => true,
        }
    }

    pub(crate) fn state(&self) -> ScreenState {
        match self.phase.load(Ordering::Relaxed) {
            DIMMED => ScreenState::Dimmed,
            OFF => ScreenState::Off,
            _ => ScreenState::Awake,
        }
    }

    /// Record one read of an input device and report whether the caller must
    /// withhold this event and preserve the last point delivered to LVGL.
    ///
    /// `active` tells that a user acted: a press, a key, or a pointer move.
    /// `swallowing` belongs to the input device and holds that it is
    /// withholding the gesture that woke the screen.
    pub(crate) fn observe(
        &self,
        now: u32,
        swallowing: &Cell<bool>,
        active: bool,
        pressed: bool,
    ) -> bool {
        let phase = self.phase.load(Ordering::Relaxed);
        if active && phase != DISABLED {
            self.last_activity.store(now, Ordering::Relaxed);
            if matches!(phase, OFF | DIMMED) {
                self.wake_requested.store(true, Ordering::Relaxed);
            }
        }
        let was_swallowing = swallowing.get();
        let withhold = phase == OFF || was_swallowing;
        if withhold {
            swallowing.set(pressed);
        }
        withhold
    }

    /// Restore the backlight after a wake, or dim or turn it off when the
    /// screen was idle for long enough.
    pub(crate) fn tick(&self, now: u32, backlight: &impl Backlight) {
        if self.wake_requested.swap(false, Ordering::Relaxed) {
            let mut lock = backlight.sleep_lock().take();
            let was_held = lock.is_held();
            if !was_held {
                lock = SleepLock::acquire(LockClass::Display);
            }
            if backlight
                .set_level(self.saved_level.load(Ordering::Relaxed))
                .is_ok()
            {
                self.finish_wake();
            } else if !was_held {
                lock = SleepLock::default();
            }
            backlight.sleep_lock().set(lock);
            return;
        }
        let phase = self.phase.load(Ordering::Relaxed);
        if matches!(phase, OFF | DISABLED) {
            return;
        }
        let dim_after = self.dim_after.load(Ordering::Relaxed);
        let off_after = self.off_after.load(Ordering::Relaxed);
        let idle = now.wrapping_sub(self.last_activity.load(Ordering::Relaxed));
        if off_after != 0 && idle >= off_after {
            self.blank(backlight, phase, OFF);
        } else if phase == AWAKE && dim_after != 0 && idle >= dim_after {
            self.blank(backlight, phase, DIMMED);
        }
    }

    fn blank(&self, backlight: &impl Backlight, from: u8, to: u8) {
        if from == AWAKE {
            match backlight.level() {
                Ok(level) => self.saved_level.store(level, Ordering::Relaxed),
                Err(_) => {
                    self.phase.store(DISABLED, Ordering::Relaxed);
                    return;
                }
            }
        }
        let level = if to == OFF {
            BRIGHTNESS_OFF
        } else {
            dimmed_level(self.saved_level.load(Ordering::Relaxed))
        };
        if backlight.set_level(level).is_ok() {
            self.phase.store(to, Ordering::Relaxed);
            if to == OFF {
                backlight.sleep_lock().set(SleepLock::default());
            }
        } else if from == DIMMED {
            // Keep the dimmed state so input can still restore the saved level.
            self.off_after.store(0, Ordering::Relaxed);
        } else {
            self.phase.store(DISABLED, Ordering::Relaxed);
        }
    }

    /// Keep a level that a caller asks for while the screen is dimmed or off,
    /// to restore it on wake. Returns `false` when the caller must write the
    /// level to the screen now.
    pub(crate) fn defer_level(&self, level: u8) -> bool {
        if matches!(self.phase.load(Ordering::Relaxed), DIMMED | OFF) {
            self.saved_level.store(level, Ordering::Relaxed);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;

    struct Fake {
        level: AtomicU8,
        supported: AtomicBool,
        sleep_lock: Cell<SleepLock>,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                level: AtomicU8::new(u8::MAX),
                supported: AtomicBool::new(true),
                sleep_lock: Cell::new(SleepLock::acquire(LockClass::Display)),
            }
        }

        fn sleep_lock_is_held(&self) -> bool {
            let lock = self.sleep_lock.take();
            let held = lock.is_held();
            self.sleep_lock.set(lock);
            held
        }
        fn level(&self) -> u8 {
            self.level.load(Ordering::Relaxed)
        }
    }

    impl Backlight for Fake {
        fn level(&self) -> Result<u8> {
            if self.supported.load(Ordering::Relaxed) {
                Ok(self.level.load(Ordering::Relaxed))
            } else {
                Err(Error::Unsupported)
            }
        }
        fn set_level(&self, level: u8) -> Result<()> {
            if self.supported.load(Ordering::Relaxed) {
                self.level.store(level, Ordering::Relaxed);
                Ok(())
            } else {
                Err(Error::Unsupported)
            }
        }

        fn sleep_lock(&self) -> &Cell<SleepLock> {
            &self.sleep_lock
        }
    }

    fn configured(dim: u16, off: u16) -> ScreenIdleState {
        let state = ScreenIdleState::new();
        state.configure(0, dim, off);
        state
    }

    #[test]
    fn dimmed_level_keeps_a_visible_minimum() {
        assert_eq!(dimmed_level(255), 63);
        assert_eq!(dimmed_level(100), MINIMUM_BRIGHTNESS);
        assert_eq!(dimmed_level(MINIMUM_BRIGHTNESS), MINIMUM_BRIGHTNESS);
        assert_eq!(dimmed_level(10), 10);
    }

    #[test]
    fn zero_timeouts_never_blank_the_screen() {
        let state = configured(0, 0);
        let screen = Fake::new();
        assert!(!state.needs_tick());
        assert!(!state.observes_input());
        state.tick(10_000_000, &screen);
        assert_eq!(screen.level(), u8::MAX);
        assert_eq!(state.state(), ScreenState::Awake);
    }

    #[test]
    fn the_screen_dims_then_turns_off_and_restores_the_chosen_level() {
        let state = configured(10, 30);
        let screen = Fake::new();
        screen.level.store(200, Ordering::Relaxed);
        let swallowing = Cell::new(false);

        let power_management = size_of::<SleepLock>() != 0;
        state.tick(9_999, &screen);
        assert_eq!((screen.level(), state.state()), (200, ScreenState::Awake));
        assert_eq!(screen.sleep_lock_is_held(), power_management);
        state.tick(10_000, &screen);
        assert_eq!((screen.level(), state.state()), (50, ScreenState::Dimmed));
        assert_eq!(screen.sleep_lock_is_held(), power_management);
        state.tick(29_999, &screen);
        assert_eq!(state.state(), ScreenState::Dimmed);
        state.tick(30_000, &screen);
        assert_eq!((screen.level(), state.state()), (0, ScreenState::Off));
        assert!(!screen.sleep_lock_is_held());

        // A tap on the dark screen wakes it and is withheld until release.
        assert!(state.observe(31_000, &swallowing, true, true));
        state.tick(31_010, &screen);
        assert_eq!((screen.level(), state.state()), (200, ScreenState::Awake));
        assert_eq!(screen.sleep_lock_is_held(), power_management);
        assert!(state.observe(31_050, &swallowing, true, true));
        assert!(state.observe(31_100, &swallowing, false, false));
        assert!(!state.observe(31_200, &swallowing, true, true));
    }

    #[test]
    fn a_failed_restore_leaves_the_sleep_lock_released() {
        let state = configured(0, 10);
        let screen = Fake::new();
        state.tick(10_000, &screen);
        screen.supported.store(false, Ordering::Relaxed);
        state.observe(11_000, &Cell::new(false), true, true);
        state.tick(11_001, &screen);
        assert_eq!(state.state(), ScreenState::Off);
        assert!(!screen.sleep_lock_is_held());
    }

    #[test]
    fn input_drained_in_the_same_pass_stays_withheld_until_the_backlight_is_restored() {
        let state = configured(0, 10);
        let screen = Fake::new();
        let pointer = Cell::new(false);
        let keyboard = Cell::new(false);
        state.tick(10_000, &screen);

        // A wheel step or pointer move wakes without a press.
        assert!(state.observe(11_000, &pointer, true, false));
        // A different device can still be read before the backlight is restored.
        assert!(state.observe(11_000, &keyboard, true, true));
        assert_eq!(state.state(), ScreenState::Off);

        state.tick(11_001, &screen);
        assert!(state.observe(11_002, &keyboard, true, true));
        assert!(state.observe(11_003, &keyboard, false, false));
        assert!(!state.observe(11_004, &keyboard, true, true));
    }

    #[test]
    fn input_while_dimmed_wakes_the_screen_and_is_delivered() {
        let state = configured(10, 0);
        let screen = Fake::new();
        let swallowing = Cell::new(false);
        state.tick(10_000, &screen);
        assert_eq!(state.state(), ScreenState::Dimmed);
        assert!(!state.observe(11_000, &swallowing, true, true));
        state.tick(11_001, &screen);
        assert_eq!(
            (screen.level(), state.state()),
            (u8::MAX, ScreenState::Awake)
        );
        // The countdown restarts from the input.
        state.tick(20_999, &screen);
        assert_eq!(state.state(), ScreenState::Awake);
        state.tick(21_000, &screen);
        assert_eq!(state.state(), ScreenState::Dimmed);
    }

    #[test]
    fn turning_off_directly_when_the_timeouts_are_equal_or_dimming_is_disabled() {
        for (dim, off) in [(0, 20), (20, 20), (30, 20)] {
            let state = configured(dim, off);
            let screen = Fake::new();
            state.tick(20_000, &screen);
            assert_eq!(state.state(), ScreenState::Off, "dim {dim} off {off}");
            assert_eq!(screen.level(), 0);
        }
    }

    #[test]
    fn a_released_pointer_that_did_not_move_does_not_count_as_input() {
        let state = configured(10, 0);
        let screen = Fake::new();
        let swallowing = Cell::new(false);
        assert!(!state.observe(9_000, &swallowing, false, false));
        state.tick(10_000, &screen);
        assert_eq!(state.state(), ScreenState::Dimmed);
    }

    #[test]
    fn input_does_not_blank_the_screen_while_a_finger_stays_down() {
        let state = configured(10, 0);
        let screen = Fake::new();
        let swallowing = Cell::new(false);
        for time in (1_000..=40_000).step_by(1_000) {
            state.observe(time, &swallowing, true, true);
            state.tick(time, &screen);
        }
        assert_eq!(state.state(), ScreenState::Awake);
    }

    #[test]
    fn a_screen_without_brightness_control_is_left_alone() {
        let state = configured(10, 20);
        let screen = Fake::new();
        screen.supported.store(false, Ordering::Relaxed);
        let swallowing = Cell::new(false);
        state.tick(100_000, &screen);
        assert_eq!(state.state(), ScreenState::Awake);
        // Input is never withheld on such a screen.
        assert!(!state.observe(100_001, &swallowing, true, true));
        // New timeouts try again.
        screen.supported.store(true, Ordering::Relaxed);
        state.configure(200_000, 10, 20);
        state.tick(210_000, &screen);
        assert_eq!(state.state(), ScreenState::Dimmed);
    }

    #[test]
    fn new_timeouts_wake_a_blank_screen() {
        let state = configured(10, 20);
        let screen = Fake::new();
        state.tick(20_000, &screen);
        assert_eq!(state.state(), ScreenState::Off);
        state.configure(25_000, 0, 0);
        state.tick(25_001, &screen);
        assert!(!state.needs_tick());
        assert_eq!(
            (screen.level(), state.state()),
            (u8::MAX, ScreenState::Awake)
        );
    }

    #[test]
    fn a_level_chosen_while_blank_is_restored_on_wake() {
        let state = configured(10, 20);
        let screen = Fake::new();
        state.tick(20_000, &screen);
        assert!(state.defer_level(120));
        assert_eq!(screen.level(), 0);
        state.observe(21_000, &Cell::new(false), true, true);
        state.tick(21_001, &screen);
        assert_eq!(screen.level(), 120);
        assert!(!state.defer_level(90));
    }
}
