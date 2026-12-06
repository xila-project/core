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
fn sample(nanos: i128) -> RealtimeSample {
    RealtimeSample {
        timestamp: Timestamp::from_nanos(nanos),
        source: ClockSource::Manual,
        resolution: Duration::from_millis(1),
        accuracy: None,
    }
}
#[test]
fn boot_is_invalid_until_explicitly_synchronized() {
    let clock = Clock(AtomicU64::new(500));
    let manager = Manager::with_clock(&clock);
    assert_eq!(manager.status().correction_seconds, 0);
    assert_eq!(manager.status().correction_nanoseconds, 0);
    assert_eq!(manager.status().synchronization, None);
    assert_eq!(manager.realtime_now(), Err(Error::Unsynchronized));
    assert_eq!(manager.realtime_seconds(), Err(Error::Unsynchronized));
    assert_eq!(manager.realtime_parts(), Err(Error::Unsynchronized));
    clock.0.store(1500, Ordering::Relaxed);
    assert_eq!(manager.uptime(), Duration::from_secs(1));
    assert_eq!(manager.realtime_now(), Err(Error::Unsynchronized));
    manager.set_realtime(sample(10_000_000_001)).unwrap();
    assert_eq!(manager.realtime_now().unwrap().as_nanos(), 10_000_000_001);
    clock.0.store(2500, Ordering::Relaxed);
    assert_eq!(manager.realtime_now().unwrap().as_nanos(), 11_000_000_001);
    let sync = manager.status().synchronization.unwrap();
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
    assert_eq!(manager.status().correction_seconds, -5);
    assert_eq!(manager.status().correction_nanoseconds, 0);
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
    assert_eq!(
        manager.set_realtime(sample(i128::MIN)),
        Err(Error::Overflow)
    );
    assert_eq!(manager.status(), before);
    assert_eq!(manager.realtime_now().unwrap().as_nanos(), 42);
    // Whole seconds beyond an `i64` do not fit in the correction.
    assert_eq!(
        manager.set_realtime(sample(i128::MAX)),
        Err(Error::Overflow)
    );
    assert_eq!(manager.status(), before);
    manager
        .set_realtime(RealtimeSample {
            timestamp: Timestamp::from_parts(i64::MAX, 0),
            ..sample(0)
        })
        .unwrap();
    assert_eq!(
        manager.realtime_parts(),
        Ok((i64::MAX, 0)),
        "the clock reads the set value back"
    );
    clock.0.store(2000, Ordering::Relaxed);
    assert_eq!(manager.realtime_now(), Err(Error::Overflow));
    assert_eq!(manager.realtime_seconds(), Err(Error::Overflow));
    manager.set_realtime(sample(0)).unwrap();
    assert_eq!(manager.realtime_now().unwrap().as_nanos(), 0);
}
#[test]
fn unsigned_and_display_conversions_are_checked() {
    assert_eq!(
        Timestamp::from_nanos(-1).try_into_duration(),
        Err(Error::Overflow)
    );
    assert_eq!(Timestamp::from_nanos(-1).try_as_seconds(), Ok(-1));
    assert_eq!(
        Timestamp::from_nanos(-1_000_000_001).try_as_seconds(),
        Ok(-2)
    );
    assert_eq!(
        Timestamp::from_nanos(i128::MAX).try_into_duration(),
        Err(Error::Overflow)
    );
    assert_eq!(
        Timestamp::from_nanos(i128::MAX).try_as_seconds(),
        Err(Error::Overflow)
    );
    assert_eq!(
        Timestamp::from_nanos(1_000_000_001).try_into_duration(),
        Ok(Duration::new(1, 1))
    );
    assert_eq!(
        Timestamp::from(Duration::MAX).try_into_duration(),
        Ok(Duration::MAX)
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
    assert_eq!(status.synchronization.unwrap().source, ClockSource::Rtc);
    assert_eq!(
        status.synchronization.unwrap().accuracy,
        Some(Duration::from_secs(2))
    );
    assert!(manager.synchronize(&Failed).is_err());
    assert_eq!(manager.status(), status);
    manager.invalidate();
    assert_eq!(manager.realtime_now(), Err(Error::Unsynchronized));
    assert_eq!(manager.status().correction_nanoseconds, 0);
    assert_eq!(manager.status().synchronization, None);
    assert_eq!(
        Manager::with_clock(&clock).status().correction_nanoseconds,
        0
    );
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
    const LARGE: i128 = (i64::MAX as i128) * 1_000_000_000;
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
fn seconds_round_toward_the_past_without_the_128_bit_value() {
    let clock = Clock(AtomicU64::new(0));
    let manager = Manager::with_clock(&clock);
    manager.set_realtime(sample(-1)).unwrap();
    assert_eq!(manager.realtime_seconds(), Ok(-1));
    assert_eq!(manager.realtime_parts(), Ok((-1, 999_999_999)));
    manager.set_realtime(sample(-1_000_000_001)).unwrap();
    assert_eq!(manager.realtime_seconds(), Ok(-2));
    assert_eq!(manager.realtime_parts(), Ok((-2, 999_999_999)));
    manager.set_realtime(sample(1_999_999_999)).unwrap();
    assert_eq!(manager.realtime_parts(), Ok((1, 999_999_999)));
    // One millisecond later the nanoseconds carry into the seconds.
    clock.0.store(1, Ordering::Relaxed);
    assert_eq!(manager.realtime_parts(), Ok((2, 999_999)));
    assert_eq!(manager.realtime_seconds(), Ok(2));
    assert_eq!(manager.realtime_now().unwrap().as_nanos(), 2_000_999_999);
}

#[test]
fn seconds_agree_with_the_full_resolution_value() {
    let clock = Clock(AtomicU64::new(0));
    let manager = Manager::with_clock(&clock);
    for start in [
        -3_999_999_999i128,
        -1_000_000_000,
        -1,
        0,
        999_999_999,
        1_700_000_000_123_456_789,
    ] {
        clock.0.store(0, Ordering::Relaxed);
        manager.set_realtime(sample(start)).unwrap();
        for milliseconds in [0, 1, 999, 1000, 1001, 123_456_789] {
            clock.0.store(milliseconds, Ordering::Relaxed);
            let full = manager.realtime_now().unwrap();
            assert_eq!(
                full.as_nanos(),
                start + i128::from(milliseconds) * 1_000_000
            );
            assert_eq!(
                manager.realtime_seconds().unwrap(),
                full.try_as_seconds().unwrap()
            );
            assert_eq!(
                manager.realtime_parts().unwrap(),
                full.try_as_parts().unwrap()
            );
        }
    }
}

#[test]
fn timestamp_parts_match_the_nanosecond_value() {
    const SECOND: i128 = 1_000_000_000;
    let values = [
        0,
        1,
        -1,
        SECOND - 1,
        SECOND,
        SECOND + 1,
        -SECOND + 1,
        -SECOND,
        -SECOND - 1,
        1_700_000_000 * SECOND + 123_456_789,
        -1_700_000_000 * SECOND - 123_456_789,
        i128::from(u32::MAX) * SECOND,
        i128::from(i64::MAX) * SECOND,
        i128::from(i64::MAX) * SECOND + SECOND - 1,
        i128::from(i64::MIN) * SECOND,
        i128::from(i64::MIN) * SECOND + 1,
        i128::from(u64::MAX) * SECOND,
    ];
    for value in values {
        let timestamp = Timestamp::from_nanos(value);
        let seconds = value.div_euclid(SECOND);
        match i64::try_from(seconds) {
            Ok(seconds_64) => {
                let nanoseconds = value.rem_euclid(SECOND) as u32;
                assert_eq!(
                    timestamp.try_as_parts(),
                    Ok((seconds_64, nanoseconds)),
                    "{value}"
                );
                assert_eq!(timestamp.try_as_seconds(), Ok(seconds_64), "{value}");
                assert_eq!(Timestamp::from_parts(seconds_64, nanoseconds), timestamp);
            }
            Err(_) => {
                assert_eq!(timestamp.try_as_parts(), Err(Error::Overflow), "{value}");
                assert_eq!(timestamp.try_as_seconds(), Err(Error::Overflow), "{value}");
            }
        }
    }
    for value in [i128::MAX, i128::MIN, i128::MIN + 1, i128::MAX - 1] {
        assert_eq!(
            Timestamp::from_nanos(value).try_as_parts(),
            Err(Error::Overflow)
        );
    }
    // Nanoseconds above one second carry.
    assert_eq!(
        Timestamp::from_parts(1, 2_000_000_001).as_nanos(),
        3_000_000_001
    );
}

#[test]
fn timestamp_parts_match_a_reference_on_pseudorandom_values() {
    const SECOND: i128 = 1_000_000_000;
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..20_000 {
        let value = (i128::from(next()) << 64 | i128::from(next())) >> (next() % 128);
        let timestamp = Timestamp::from_nanos(value);
        match i64::try_from(value.div_euclid(SECOND)) {
            Ok(seconds) => assert_eq!(
                timestamp.try_as_parts(),
                Ok((seconds, value.rem_euclid(SECOND) as u32)),
                "{value}"
            ),
            Err(_) => assert_eq!(timestamp.try_as_parts(), Err(Error::Overflow), "{value}"),
        }
    }
}

#[test]
fn status_reads_utc_at_a_given_monotonic_instant() {
    let clock = Clock(AtomicU64::new(1500));
    let manager = Manager::with_clock(&clock);
    assert_eq!(
        manager.status().parts_at(Duration::ZERO),
        Err(Error::Unsynchronized)
    );
    manager.set_realtime(sample(10_000_000_000)).unwrap();
    let status = manager.status();
    assert_eq!(status.correction_seconds, 8);
    assert_eq!(status.correction_nanoseconds, 500_000_000);
    assert_eq!(status.parts_at(Duration::from_millis(1500)), Ok((10, 0)));
    assert_eq!(
        status.parts_at(Duration::from_millis(2750)),
        Ok((11, 250_000_000))
    );
    assert_eq!(
        status.parts_at(Duration::from_secs(u64::MAX)),
        Err(Error::Overflow)
    );
}
