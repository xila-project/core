use crate::{
    Error, RealtimeSample, RealtimeSource, RealtimeStatus, Result, Synchronization, Timestamp,
    realtime::Correction,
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

const NANOSECONDS_PER_SECOND: u64 = 1_000_000_000;

const fn greatest_common_divisor(mut first: u64, mut second: u64) -> u64 {
    while second != 0 {
        (first, second) = (second, first % second);
    }
    first
}

/// The ratio `NANOSECONDS_PER_SECOND / TICK_HZ` in lowest terms. The reduced
/// denominator is one for the common tick rates of 1 MHz and 1 GHz and a power
/// of two for 32,768 Hz and 16 MHz, so the compiler replaces the division by a
/// shift.
const TICK_GCD: u64 = greatest_common_divisor(NANOSECONDS_PER_SECOND, embassy_time::TICK_HZ);
const NANOSECONDS_PER_TICK_NUMERATOR: u64 = NANOSECONDS_PER_SECOND / TICK_GCD;
const NANOSECONDS_PER_TICK_DENOMINATOR: u64 = embassy_time::TICK_HZ / TICK_GCD;

// The remainder of the tick count is below `TICK_HZ`, so the product below
// stays under `NANOSECONDS_PER_TICK_DENOMINATOR * 10^9`.
const _: () = assert!(NANOSECONDS_PER_TICK_DENOMINATOR <= u64::MAX / NANOSECONDS_PER_SECOND);

fn duration_from_ticks(ticks: u64) -> Duration {
    // Split before scaling: Instant::as_nanos() can overflow a u64 even though
    // the timestamp still fits in a core Duration. The remainder scales with
    // 64-bit arithmetic, which is exact because of the assertion above.
    let remainder = ticks % embassy_time::TICK_HZ;
    Duration::new(
        ticks / embassy_time::TICK_HZ,
        (remainder * NANOSECONDS_PER_TICK_NUMERATOR / NANOSECONDS_PER_TICK_DENOMINATOR) as u32,
    )
}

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
/// allocation or I/O while locked. The critical section only copies or replaces
/// the correction. Each read calls the monotonic source before the critical
/// section, so a custom source need not be safe to call in it.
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
            realtime: Mutex::new(RefCell::new(RealtimeStatus::INVALID)),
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

    /// Copy the UTC correction, or fail while UTC is invalid. This is the only
    /// work in the critical section of a UTC read.
    fn correction(&self) -> Result<Correction> {
        self.realtime.lock(|state| state.borrow().correction())
    }

    /// Signed Unix UTC, or Unsynchronized until an epoch has been supplied.
    /// May jump in either direction; never use for elapsed time. Overflow is an
    /// error rather than a wrapped timestamp; a later set can recover the clock.
    ///
    /// The monotonic clock is read before the critical section.
    pub fn realtime_now(&self) -> Result<Timestamp> {
        let monotonic = self.monotonic_now();
        self.correction()?.timestamp_at(monotonic)
    }

    /// Whole Unix seconds of UTC, rounded toward the past. The result is the
    /// seconds of [`Manager::realtime_now`] and has the same errors. Prefer it
    /// for callers that discard the fraction of a second, such as file system
    /// timestamps: it needs no nanosecond arithmetic.
    pub fn realtime_seconds(&self) -> Result<i64> {
        let monotonic = self.monotonic_now();
        self.correction()?.seconds_at(monotonic)
    }

    /// Replace UTC and its provenance atomically at the current monotonic instant.
    /// Invalid samples or correction overflow leave all prior state untouched.
    /// This runtime-owned API does not grant guest users permission to change time.
    ///
    /// The monotonic clock is read, and the correction is computed, before the
    /// critical section. The critical section only stores the new status.
    pub fn set_realtime(&self, sample: RealtimeSample) -> Result<()> {
        if sample.resolution.is_zero() {
            return Err(Error::InvalidResolution);
        }
        let now = self.monotonic_now();
        let correction = Correction::for_timestamp(sample.timestamp, now)?;
        self.realtime.lock(|state| {
            *state.borrow_mut() = correction.into_status(Synchronization {
                source: sample.source,
                at_monotonic: now,
                resolution: sample.resolution,
                accuracy: sample.accuracy,
            });
        });
        // Notify after the clock lock is released: waiters must never run
        // inside the critical section.
        self.notify_change();
        Ok(())
    }

    /// Sample a trusted source explicitly; failed reads leave existing UTC intact.
    pub fn synchronize(&self, source: &dyn RealtimeSource) -> Result<()> {
        self.set_realtime(source.read()?)
    }

    /// Return the UTC correction and the current synchronization, if any.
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
        self.realtime
            .lock(|state| *state.borrow_mut() = RealtimeStatus::INVALID);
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
        // The 64-bit conversion equals the exact 128-bit one for every
        // remainder class and for the largest counter values.
        for ticks in [
            1,
            embassy_time::TICK_HZ - 1,
            embassy_time::TICK_HZ + 1,
            1_234_567_891_011,
            u64::MAX - 1,
        ] {
            let exact = u128::from(ticks) * 1_000_000_000 / u128::from(embassy_time::TICK_HZ);
            let converted = duration_from_ticks(ticks);
            assert_eq!(converted.as_nanos(), exact);
        }
        assert_eq!(
            duration_from_ticks(embassy_time::TICK_HZ),
            Duration::from_secs(1)
        );
    }
}
