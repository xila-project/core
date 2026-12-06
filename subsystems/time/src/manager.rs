use crate::{
    Error, RealtimeSample, RealtimeSource, RealtimeStatus, Result, Synchronization, Timestamp,
    realtime::{Correction, add_correction, correction_for},
};
use core::cell::{Cell, RefCell};
use core::time::Duration;
use embassy_sync::blocking_mutex::{Mutex, raw::CriticalSectionRawMutex};
use embassy_sync::signal::Signal;

/// Nominal resolution of the default monotonic source, rounded up to nanoseconds.
/// Actual precision can be coarser (for example, browser privacy restrictions).
const MONOTONIC_RESOLUTION: Duration =
    Duration::from_nanos(1_000_000_000u64.div_ceil(embassy_time::TICK_HZ));

/// An elapsed-time source with a stable, arbitrary epoch.
///
/// Values must never decrease or wrap during a boot, including across concurrent
/// reads. UTC corrections must not affect this source. Suspend accounting is a
/// platform property; callers must not assume suspended time is included.
pub trait MonotonicClock: Send + Sync {
    /// Return the elapsed time since the epoch of this clock.
    fn now(&self) -> Duration;

    /// Nominal source quantization; override for custom platform clocks.
    fn resolution(&self) -> Duration {
        MONOTONIC_RESOLUTION
    }
}

/// The executor's Embassy clock, shared with task timers and WASI deadlines.
///
/// Native uses `std::time::Instant`; browsers use `performance.now()` through
/// Embassy's wasm driver. Both currently use 1 MHz ticks (1 microsecond nominal
/// resolution). Suspend behavior follows the OS/browser and is not portable;
/// browser throttling can delay wakeups independently of clock readings.
///
/// Embedded platforms must supply an Embassy hardware time driver and tick rate.
/// If its counter stops in low-power sleep, this clock excludes that interval.
/// Deep sleep/reset starts a new epoch; instants must never be persisted.
/// Embassy's u64 tick counter must not wrap within a boot (at 1 MHz its range is
/// about 584,000 years). Hardware drivers must extend narrower counters.
pub struct EmbassyClock;

impl MonotonicClock for EmbassyClock {
    fn now(&self) -> Duration {
        duration_from_ticks(embassy_time::Instant::now().as_ticks())
    }
}

static EMBASSY_CLOCK: EmbassyClock = EmbassyClock;

fn duration_from_ticks(ticks: u64) -> Duration {
    duration_from_ticks_at(ticks, embassy_time::TICK_HZ)
}

/// Convert `ticks` at `tick_hz` ticks per second. The function is `inline(always)`
/// so that the tick rate is a constant in the firmware.
///
/// Split before scaling: `Instant::as_nanos()` can overflow a `u64` even though
/// the timestamp still fits in a core `Duration`. The scaling of the remainder
/// uses 64-bit arithmetic: the remainder is below `tick_hz`, so the product is
/// below `tick_hz * 1e9`, which fits in a `u64` for each rate up to 18 GHz. A rate
/// that divides one second exactly, such as 1 MHz, needs a multiplication only.
#[inline(always)]
const fn duration_from_ticks_at(ticks: u64, tick_hz: u64) -> Duration {
    assert!(tick_hz > 0 && tick_hz <= u64::MAX / NANOSECONDS_PER_SECOND);
    let remainder = ticks % tick_hz;
    let nanoseconds = if NANOSECONDS_PER_SECOND.is_multiple_of(tick_hz) {
        remainder * (NANOSECONDS_PER_SECOND / tick_hz)
    } else {
        remainder * NANOSECONDS_PER_SECOND / tick_hz
    };
    Duration::new(ticks / tick_hz, nanoseconds as u32)
}

const NANOSECONDS_PER_SECOND: u64 = 1_000_000_000;

/// System-owned UTC clock anchored to monotonic time, independent of shell lifetime.
///
/// `with_clock`/`unsynchronized` boot with zero correction and invalid UTC. Targets
/// without an RTC use these until manual or network initialization. `new` bootstraps
/// once from a trusted source (native/browser use the host clock); source failure is
/// returned so the runtime may explicitly fall back to an unsynchronized manager.
/// Nothing survives reset: persistence and source selection are runtime policy.
///
/// Corrections step immediately, in either direction; there is no slew. Monotonic
/// deadlines and uptime are unchanged. UTC subsequently advances at the monotonic
/// source's rate, including its suspend behavior; resynchronize after suspend when
/// that source stops during sleep. Nominal resolution is the coarser of the epoch
/// sample and monotonic clock. Accuracy is unknown unless supplied by the source,
/// and is not maintained as a bound as time elapses. No timezone or DST is applied.
///
/// State updates and reads are serialized with a short critical section, without
/// allocation, I/O, monotonic clock read or arithmetic while locked: the
/// section copies or replaces the correction (an `i64` and a `u32`) and
/// the synchronization record. Custom monotonic sources must be nonblocking.
///
/// Every successful `set_realtime` and every `invalidate` also bumps
/// [`Manager::change_generation`] and signals [`Manager::wait_for_change`] after
/// the critical section is released, so a runtime service (for example the
/// real-time clock write-back task) can react to UTC changes without polling and
/// without holding the clock lock. The signal has a single consumer.
pub struct Manager<'a> {
    monotonic_clock: &'a dyn MonotonicClock,
    start_time: Duration,
    realtime: Mutex<CriticalSectionRawMutex, RefCell<RealtimeStatus>>,
    changes: Mutex<CriticalSectionRawMutex, Cell<u64>>,
    change_signal: Signal<CriticalSectionRawMutex, u64>,
}

impl<'a> Manager<'a> {
    /// Create a manager and synchronize UTC once from `source`.
    /// The monotonic clock is [`EmbassyClock`].
    ///
    /// # Errors
    ///
    /// Return the error of `source`. Return [`Error::InvalidResolution`] or [`Error::Overflow`] if
    /// the sample is not valid.
    pub fn new(source: &dyn RealtimeSource) -> Result<Self> {
        Self::with_monotonic_clock(source, &EMBASSY_CLOCK)
    }

    /// Construct a manager and initialize UTC once from a trusted epoch source.
    /// Its monotonic epoch must agree with the executor for absolute deadlines.
    pub fn with_monotonic_clock(
        source: &dyn RealtimeSource,
        monotonic_clock: &'a dyn MonotonicClock,
    ) -> Result<Self> {
        let manager = Self::with_clock(monotonic_clock);
        manager.synchronize(source)?;
        Ok(manager)
    }

    /// Start with invalid UTC; elapsed time is available immediately.
    pub fn unsynchronized() -> Self {
        Self::with_clock(&EMBASSY_CLOCK)
    }

    /// Start with invalid UTC and a platform-specific monotonic source.
    /// The default resolution constant describes Embassy; custom implementations
    /// must report their own resolution through `MonotonicClock::resolution`.
    pub fn with_clock(monotonic_clock: &'a dyn MonotonicClock) -> Self {
        Self {
            monotonic_clock,
            start_time: monotonic_clock.now(),
            realtime: Mutex::new(RefCell::new(RealtimeStatus {
                correction_seconds: 0,
                correction_nanoseconds: 0,
                synchronization: None,
            })),
            changes: Mutex::new(Cell::new(0)),
            change_signal: Signal::new(),
        }
    }

    /// Monotonic time since the source's arbitrary epoch, independent of UTC.
    /// Use this epoch for absolute deadlines; use `uptime` for manager lifetime.
    pub fn monotonic_now(&self) -> Duration {
        self.monotonic_clock.now()
    }

    /// Return the nominal quantization of the monotonic clock.
    pub fn monotonic_resolution(&self) -> Duration {
        self.monotonic_clock.resolution()
    }

    /// Elapsed time since this manager was initialized, independent of UTC.
    pub fn uptime(&self) -> Duration {
        self.monotonic_now() - self.start_time
    }

    /// Milliseconds modulo 2^32, for wrapping tick consumers such as LVGL.
    /// Wraps every ~49.7 days; compute differences with wrapping subtraction
    /// and sample at intervals shorter than one complete wrap.
    pub fn monotonic_milliseconds_wrapping(&self) -> u32 {
        self.monotonic_now().as_millis() as u32
    }

    /// Signed Unix UTC, or Unsynchronized until an epoch has been supplied.
    /// May jump in either direction; never use for elapsed time. Overflow is an
    /// error rather than a wrapped timestamp; a later set can recover the clock.
    ///
    /// Use [`Manager::realtime_seconds`] when whole seconds are enough: the
    /// result of this function is a 128-bit value.
    pub fn realtime_now(&self) -> Result<Timestamp> {
        let (seconds, nanoseconds) = self.realtime_parts()?;
        Ok(Timestamp::from_parts(seconds, nanoseconds))
    }

    /// Whole Unix seconds of UTC, rounded toward the past, or Unsynchronized
    /// until an epoch has been supplied. The result is negative before 1970.
    ///
    /// The computation is the same as [`Manager::realtime_now`] without the
    /// nanoseconds in the result. Consumers that store whole seconds, such as
    /// file system timestamps, should call this function.
    pub fn realtime_seconds(&self) -> Result<i64> {
        self.realtime_parts().map(|(seconds, _)| seconds)
    }

    /// Whole Unix seconds of UTC, rounded toward the past, and the nanoseconds
    /// of that second, in 64-bit and 32-bit parts.
    ///
    /// The monotonic clock is read before the critical section. The critical
    /// section copies the correction (12 bytes) and does no arithmetic. A
    /// concurrent [`Manager::set_realtime`] can therefore make this read use a
    /// monotonic reading from just before the step with the new correction. The
    /// result is then the new UTC at that earlier instant, so it can be earlier
    /// than the stepped value by at most the duration of the read.
    pub fn realtime_parts(&self) -> Result<(i64, u32)> {
        let monotonic = self.monotonic_now();
        let correction = self.realtime.lock(|state| {
            let state = state.borrow();
            state.synchronization.is_some().then_some(Correction {
                seconds: state.correction_seconds,
                nanoseconds: state.correction_nanoseconds,
            })
        });
        add_correction(monotonic, correction.ok_or(Error::Unsynchronized)?)
    }

    /// Replace UTC and its provenance atomically at the current monotonic instant.
    /// Invalid samples or correction overflow leave all prior state untouched.
    /// This runtime-owned API does not grant guest users permission to change time.
    ///
    /// The correction keeps whole seconds in an `i64`. A timestamp whose whole
    /// seconds do not fit in an `i64` fails with [`Error::Overflow`].
    pub fn set_realtime(&self, sample: RealtimeSample) -> Result<()> {
        if sample.resolution.is_zero() {
            return Err(Error::InvalidResolution);
        }
        // Read the clock and compute the correction before the critical
        // section. The critical section only replaces the state.
        let now = self.monotonic_now();
        let correction = correction_for(sample.timestamp, now)?;
        let status = RealtimeStatus {
            correction_seconds: correction.seconds,
            correction_nanoseconds: correction.nanoseconds,
            synchronization: Some(Synchronization {
                source: sample.source,
                at_monotonic: now,
                resolution: sample.resolution,
                accuracy: sample.accuracy,
            }),
        };
        self.realtime.lock(|state| *state.borrow_mut() = status);
        // Notify after the clock lock is released: waiters must never run
        // inside the critical section.
        self.notify_change();
        Ok(())
    }

    /// Sample a trusted source explicitly; failed reads leave existing UTC intact.
    pub fn synchronize(&self, source: &dyn RealtimeSource) -> Result<()> {
        self.set_realtime(source.read()?)
    }

    /// Return the UTC correction in nanoseconds and the current synchronization, if any.
    pub fn status(&self) -> RealtimeStatus {
        self.realtime.lock(|state| *state.borrow())
    }

    /// The current synchronization, or `None` while UTC is invalid.
    pub fn synchronization(&self) -> Option<Synchronization> {
        self.status().synchronization
    }

    /// Generation of the UTC state. Increases on every successful
    /// [`Manager::set_realtime`] and every [`Manager::invalidate`]; read it to
    /// then wait for the next change with [`Manager::wait_for_change`].
    pub fn change_generation(&self) -> u64 {
        self.changes.lock(|changes| changes.get())
    }

    /// Waits until the UTC state changed after `generation` and returns the new
    /// generation. The signal has a single consumer: one waiter at a time.
    pub async fn wait_for_change(&self, generation: u64) -> u64 {
        loop {
            let signaled = self.change_signal.wait().await;
            if signaled > generation {
                return signaled;
            }
        }
    }

    /// Bumps the generation and signals waiters. Called after the clock lock is
    /// released, never inside it.
    fn notify_change(&self) {
        let generation = self.changes.lock(|changes| {
            let next = changes.get().wrapping_add(1);
            changes.set(next);
            next
        });
        self.change_signal.signal(generation);
    }

    /// Mark UTC invalid without disturbing the monotonic clock or its deadlines.
    pub fn invalidate(&self) {
        self.realtime.lock(|state| {
            *state.borrow_mut() = RealtimeStatus {
                correction_seconds: 0,
                correction_nanoseconds: 0,
                synchronization: None,
            };
        });
        self.notify_change();
    }

    /// Nominal quantization; this remains queryable while UTC is invalid.
    pub fn realtime_resolution(&self) -> Duration {
        self.status()
            .synchronization
            .map_or(self.monotonic_resolution(), |sync| {
                sync.resolution.max(self.monotonic_resolution())
            })
    }
}

/// Create a [`Manager`] that synchronizes UTC once from `source`.
/// This function calls [`Manager::new`] and returns its errors.
pub fn initialize(source: &dyn RealtimeSource) -> Result<Manager<'static>> {
    Manager::new(source)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tick_conversion_does_not_overflow_at_counter_limit() {
        assert_eq!(
            duration_from_ticks(u64::MAX),
            Duration::new(18_446_744_073_709, 551_615_000)
        );
        assert_eq!(duration_from_ticks(0), Duration::ZERO);
        assert_eq!(
            duration_from_ticks(embassy_time::TICK_HZ),
            Duration::from_secs(1)
        );
    }

    #[test]
    fn tick_conversion_matches_the_wide_reference_at_each_tick_rate() {
        // 32768 Hz is a low-frequency crystal, 5_242_880_000 Hz is the highest
        // rate of Embassy, and 1_000_000 Hz divides one second exactly.
        for tick_hz in [1, 1_000, 32_768, 1_000_000, 16_000_000, 5_242_880_000u64] {
            for ticks in [
                0,
                1,
                tick_hz - 1,
                tick_hz,
                tick_hz + 1,
                123_456_789_012,
                u64::MAX / 3,
                u64::MAX,
            ] {
                let expected_nanoseconds =
                    (u128::from(ticks % tick_hz) * 1_000_000_000 / u128::from(tick_hz)) as u32;
                assert_eq!(
                    duration_from_ticks_at(ticks, tick_hz),
                    Duration::new(ticks / tick_hz, expected_nanoseconds),
                    "{ticks} ticks at {tick_hz} Hz"
                );
            }
        }
    }
}
