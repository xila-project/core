#![allow(clippy::disallowed_types, reason = "host-only test uses std atomics")]

use core::time::Duration;
use std::sync::atomic::{AtomicU64, Ordering};
use time::{
    ClockSource, Error, Manager, MonotonicClock, RealtimeSample, RealtimeSource, Timestamp,
};

struct Clock(AtomicU64);
impl MonotonicClock for Clock {
    fn now(&self) -> Duration {
        Duration::from_millis(self.0.load(Ordering::Relaxed))
    }
}
/// The timestamp for signed nanoseconds since the epoch. Tests only: the
/// division is 128-bit.
fn timestamp(nanos: i128) -> Timestamp {
    Timestamp::new(
        i64::try_from(nanos.div_euclid(1_000_000_000)).unwrap(),
        nanos.rem_euclid(1_000_000_000) as u32,
    )
    .unwrap()
}
fn sample(nanos: i128) -> RealtimeSample {
    RealtimeSample {
        timestamp: timestamp(nanos),
        source: ClockSource::Manual,
        resolution: Duration::from_millis(1),
        accuracy: None,
    }
}
#[test]
fn boot_is_invalid_until_explicitly_synchronized() {
    let clock = Clock(AtomicU64::new(500));
    let manager = Manager::with_clock(&clock);
    assert_eq!(manager.status().correction_seconds(), 0);
    assert_eq!(manager.status().correction_nanoseconds(), 0);
    assert_eq!(manager.status().synchronization(), None);
    assert_eq!(manager.realtime_now(), Err(Error::Unsynchronized));
    assert_eq!(manager.realtime_seconds(), Err(Error::Unsynchronized));
    clock.0.store(1500, Ordering::Relaxed);
    assert_eq!(manager.uptime(), Duration::from_secs(1));
    assert_eq!(manager.realtime_now(), Err(Error::Unsynchronized));
    manager.set_realtime(sample(10_000_000_001)).unwrap();
    assert_eq!(manager.realtime_now().unwrap().as_nanos(), 10_000_000_001);
    clock.0.store(2500, Ordering::Relaxed);
    assert_eq!(manager.realtime_now().unwrap().as_nanos(), 11_000_000_001);
    let sync = manager.status().synchronization().unwrap();
    assert_eq!(sync.source, ClockSource::Manual);
    assert_eq!(sync.at_monotonic, Duration::from_millis(1500));
    assert_eq!(sync.accuracy, None);
    assert_eq!(manager.realtime_resolution(), Duration::from_millis(1));
}
#[test]
fn repeated_signed_steps_preserve_monotonic_deadlines() {
    let clock = Clock(AtomicU64::new(5000));
    let manager = Manager::with_clock(&clock);
    let deadline = manager.monotonic_now() + Duration::from_secs(10);
    for nanos in [100_000_000_000, 1_000_000_000, -1, -2_000_000_001, 0] {
        manager.set_realtime(sample(nanos)).unwrap();
        assert_eq!(manager.realtime_now().unwrap().as_nanos(), nanos);
        assert_eq!(manager.monotonic_now(), Duration::from_secs(5));
        assert_eq!(manager.uptime(), Duration::ZERO);
        assert!(manager.monotonic_now() < deadline);
    }
    assert_eq!(manager.status().correction_seconds(), -5);
    assert_eq!(manager.status().correction_nanoseconds(), 0);
    clock.0.store(15000, Ordering::Relaxed);
    assert_eq!(manager.monotonic_now(), deadline);
    assert_eq!(manager.realtime_now().unwrap().as_nanos(), 10_000_000_000);
}
#[test]
fn overflow_is_reported_without_replacing_previous_synchronization() {
    let clock = Clock(AtomicU64::new(1));
    let manager = Manager::with_clock(&clock);
    manager.set_realtime(sample(42)).unwrap();
    let before = manager.status();
    // One millisecond before the smallest timestamp does not fit.
    let minimum = RealtimeSample {
        timestamp: Timestamp::new(i64::MIN, 0).unwrap(),
        ..sample(0)
    };
    assert_eq!(manager.set_realtime(minimum), Err(Error::Overflow));
    assert_eq!(manager.status(), before);
    assert_eq!(manager.realtime_now().unwrap().as_nanos(), 42);
    let maximum = RealtimeSample {
        timestamp: Timestamp::new(i64::MAX, 0).unwrap(),
        ..sample(0)
    };
    manager.set_realtime(maximum).unwrap();
    assert_eq!(manager.realtime_now().unwrap(), maximum.timestamp);
    assert_eq!(manager.realtime_seconds(), Ok(i64::MAX));
    // 1.001 seconds after the maximum set at 1 millisecond.
    clock.0.store(1001, Ordering::Relaxed);
    assert_eq!(manager.realtime_now(), Err(Error::Overflow));
    assert_eq!(manager.realtime_seconds(), Err(Error::Overflow));
    manager.set_realtime(sample(0)).unwrap();
    assert_eq!(manager.realtime_now().unwrap().as_nanos(), 0);
}
#[test]
fn seconds_read_matches_the_seconds_of_the_full_read() {
    let clock = Clock(AtomicU64::new(0));
    let manager = Manager::with_clock(&clock);
    for correction in [
        -2_500_000_000i128,
        -1_000_000_000,
        -1,
        0,
        1,
        999_999_999,
        1_700_000_000_500_000_000,
    ] {
        manager.set_realtime(sample(correction)).unwrap();
        for millis in [0, 1, 499, 500, 501, 999, 1000, 1001, 2500, 100_000] {
            clock.0.store(millis, Ordering::Relaxed);
            let full = manager.realtime_now().unwrap();
            assert_eq!(manager.realtime_seconds(), Ok(full.seconds()));
            assert_eq!(
                full.as_nanos().div_euclid(1_000_000_000),
                i128::from(full.seconds())
            );
        }
    }
}
#[test]
fn timestamp_constructors_and_ordering() {
    assert_eq!(Timestamp::new(0, 1_000_000_000), Err(Error::Overflow));
    assert_eq!(Timestamp::EPOCH, Timestamp::from_seconds(0));
    assert_eq!(
        Timestamp::new(-1, 500_000_000).unwrap().as_nanos(),
        -500_000_000
    );
    assert!(Timestamp::new(-1, 999_999_999).unwrap() < Timestamp::EPOCH);
    assert!(Timestamp::new(1, 0).unwrap() > Timestamp::new(0, 999_999_999).unwrap());
    assert!(Timestamp::new(-2, 5).unwrap() < Timestamp::new(-1, 0).unwrap());
    assert_eq!(
        Timestamp::try_from(Duration::new(5, 7)),
        Timestamp::new(5, 7)
    );
    assert_eq!(
        Timestamp::try_from(Duration::new(i64::MAX as u64, 999_999_999)),
        Timestamp::new(i64::MAX, 999_999_999)
    );
    assert_eq!(Timestamp::try_from(Duration::MAX), Err(Error::Overflow));
}
#[test]
fn timestamp_arithmetic_carries_and_borrows() {
    let half = Duration::from_millis(500);
    let third = Timestamp::new(10, 700_000_000).unwrap();
    assert_eq!(
        third.checked_add(half),
        Some(Timestamp::new(11, 200_000_000).unwrap())
    );
    assert_eq!(
        third.checked_sub(half),
        Some(Timestamp::new(10, 200_000_000).unwrap())
    );
    let early = Timestamp::new(10, 200_000_000).unwrap();
    assert_eq!(
        early.checked_sub(half),
        Some(Timestamp::new(9, 700_000_000).unwrap())
    );
    assert_eq!(
        Timestamp::EPOCH.checked_sub(half),
        Some(Timestamp::new(-1, 500_000_000).unwrap())
    );
    assert_eq!(
        Timestamp::new(i64::MAX, 999_999_999)
            .unwrap()
            .checked_add(Duration::from_nanos(1)),
        None
    );
    assert_eq!(
        Timestamp::new(i64::MAX, 0)
            .unwrap()
            .checked_add(Duration::from_secs(1)),
        None
    );
    assert_eq!(
        Timestamp::new(i64::MIN, 0)
            .unwrap()
            .checked_sub(Duration::from_nanos(1)),
        None
    );
    assert_eq!(
        Timestamp::new(i64::MIN, 0)
            .unwrap()
            .checked_sub(Duration::from_secs(1)),
        None
    );
    assert_eq!(
        Timestamp::new(i64::MIN, 0)
            .unwrap()
            .checked_add(Duration::from_secs(u64::MAX)),
        Some(Timestamp::new(i64::MAX, 0).unwrap())
    );
}
#[test]
fn unsigned_and_display_conversions_are_checked() {
    assert_eq!(timestamp(-1).try_into_duration(), Err(Error::Overflow));
    assert_eq!(timestamp(-1).seconds(), -1);
    assert_eq!(timestamp(-1).subsecond_nanoseconds(), 999_999_999);
    assert_eq!(timestamp(-1_000_000_001).seconds(), -2);
    assert_eq!(
        timestamp(-1_000_000_001).subsecond_nanoseconds(),
        999_999_999
    );
    assert_eq!(
        timestamp(1_000_000_001).try_into_duration(),
        Ok(Duration::new(1, 1))
    );
    assert_eq!(
        Timestamp::new(i64::MAX, 999_999_999)
            .unwrap()
            .try_into_duration(),
        Ok(Duration::new(i64::MAX as u64, 999_999_999))
    );
}
struct Source;
impl RealtimeSource for Source {
    fn read(&self) -> time::Result<RealtimeSample> {
        Ok(RealtimeSample {
            source: ClockSource::Rtc,
            accuracy: Some(Duration::from_secs(2)),
            ..sample(-100)
        })
    }
}
struct Failed;
impl RealtimeSource for Failed {
    fn read(&self) -> time::Result<RealtimeSample> {
        Err(Error::DeviceError(io_error::Kind::InputOutput))
    }
}
#[test]
fn explicit_source_updates_are_atomic_and_not_polled_by_reads() {
    let clock = Clock(AtomicU64::new(1));
    let manager = Manager::with_monotonic_clock(&Source, &clock).unwrap();
    assert_eq!(manager.realtime_now().unwrap().as_nanos(), -100);
    let status = manager.status();
    assert_eq!(status.synchronization().unwrap().source, ClockSource::Rtc);
    assert_eq!(
        status.synchronization().unwrap().accuracy,
        Some(Duration::from_secs(2))
    );
    assert!(manager.synchronize(&Failed).is_err());
    assert_eq!(manager.status(), status);
    manager.invalidate();
    assert_eq!(manager.realtime_now(), Err(Error::Unsynchronized));
    assert_eq!(manager.status().correction_seconds(), 0);
    assert_eq!(manager.status().correction_nanoseconds(), 0);
    assert_eq!(manager.status().synchronization(), None);
    let fresh = Manager::with_clock(&clock).status();
    assert_eq!(fresh.correction_seconds(), 0);
    assert_eq!(fresh.correction_nanoseconds(), 0);
}

#[test]
fn invalid_sample_keeps_clock_state_and_custom_resolution_is_respected() {
    struct Coarse;
    impl MonotonicClock for Coarse {
        fn now(&self) -> Duration {
            Duration::ZERO
        }
        fn resolution(&self) -> Duration {
            Duration::from_secs(1)
        }
    }
    let manager = Manager::with_clock(&Coarse);
    assert_eq!(manager.realtime_resolution(), Duration::from_secs(1));
    let mut update = sample(123);
    update.resolution = Duration::ZERO;
    assert_eq!(manager.set_realtime(update), Err(Error::InvalidResolution));
    assert_eq!(manager.realtime_now(), Err(Error::Unsynchronized));
    manager.set_realtime(sample(123)).unwrap();
    assert_eq!(manager.realtime_resolution(), Duration::from_secs(1));
    let before = manager.status();
    assert_eq!(manager.set_realtime(update), Err(Error::InvalidResolution));
    assert_eq!(manager.status(), before);
    assert!(Manager::with_monotonic_clock(&Failed, &Coarse).is_err());
}

#[test]
fn concurrent_readers_observe_complete_corrections() {
    // About 1.2 x 10^15 seconds: a different seconds and nanoseconds pair.
    const LARGE: i128 = (1 << 80) + 123;
    let clock = Clock(AtomicU64::new(1));
    let manager = Manager::with_clock(&clock);
    manager.set_realtime(sample(-1)).unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for _ in 0..1000 {
                manager.set_realtime(sample(LARGE)).unwrap();
                manager.set_realtime(sample(-1)).unwrap();
            }
        });
        for _ in 0..2 {
            scope.spawn(|| {
                for _ in 0..1000 {
                    let value = manager.realtime_now().unwrap().as_nanos();
                    assert!(value == -1 || value == LARGE);
                }
            });
        }
    });
}

#[test]
fn utc_read_uses_the_correction_stored_during_the_monotonic_read() {
    use std::sync::{OnceLock, atomic::AtomicBool};

    struct SteppingClock {
        now: AtomicU64,
        step: AtomicBool,
    }

    impl MonotonicClock for SteppingClock {
        fn now(&self) -> Duration {
            let seconds = self.now.load(Ordering::Relaxed);
            if self.step.swap(false, Ordering::Relaxed) {
                self.now.store(seconds + 1, Ordering::Relaxed);
                MANAGER
                    .get()
                    .unwrap()
                    .set_realtime(sample(10_500_000_000))
                    .unwrap();
            }
            Duration::from_secs(seconds)
        }
    }

    static CLOCK: SteppingClock = SteppingClock {
        now: AtomicU64::new(0),
        step: AtomicBool::new(false),
    };
    static MANAGER: OnceLock<Manager<'static>> = OnceLock::new();
    let manager = MANAGER.get_or_init(|| Manager::with_clock(&CLOCK));

    manager.set_realtime(sample(20_000_000_000)).unwrap();
    assert_eq!(manager.realtime_seconds(), Ok(20));
    CLOCK.step.store(true, Ordering::Relaxed);
    assert_eq!(manager.realtime_now(), Ok(timestamp(9_500_000_000)));
    assert_eq!(manager.realtime_now(), Ok(timestamp(10_500_000_000)));

    manager.set_realtime(sample(20_000_000_000)).unwrap();
    CLOCK.step.store(true, Ordering::Relaxed);
    assert_eq!(manager.realtime_seconds(), Ok(9));
    assert_eq!(manager.realtime_seconds(), Ok(10));
}

#[test]
fn status_reads_apply_negative_corrections_at_the_signed_limits() {
    const NANOS_PER_SECOND: i128 = 1_000_000_000;
    let clock = Clock(AtomicU64::new(0));
    let manager = Manager::with_clock(&clock);
    for correction in [
        i128::from(i64::MIN) * NANOS_PER_SECOND,
        i128::from(i64::MIN) * NANOS_PER_SECOND + 1,
        -500_000_000,
    ] {
        manager.set_realtime(sample(correction)).unwrap();
        let status = manager.status();
        for monotonic in [
            Duration::ZERO,
            Duration::from_nanos(499_999_999),
            Duration::from_millis(500),
            Duration::from_secs(1),
            Duration::new(i64::MAX as u64, 500_000_000),
            Duration::from_secs(i64::MAX as u64 + 1),
            Duration::new(u64::MAX, 999_999_999),
        ] {
            let exact = correction + monotonic.as_nanos() as i128;
            let seconds =
                i64::try_from(exact.div_euclid(NANOS_PER_SECOND)).map_err(|_| Error::Overflow);
            assert_eq!(
                status.timestamp_at(monotonic),
                seconds.map(|_| timestamp(exact))
            );
            assert_eq!(status.seconds_at(monotonic), seconds);
        }
    }
}
