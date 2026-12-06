use crate::{Error, Result};
use core::time::Duration;

const NANOS_PER_SECOND: i128 = 1_000_000_000;

/// Signed nanoseconds since 1970-01-01 00:00:00 UTC, without timezone or DST.
/// Leap seconds follow the supplying source's Unix/POSIX time convention.
/// The full i128 range is representable. The clock keeps UTC as 64-bit seconds
/// and nanoseconds, so [`Manager::set_realtime`](crate::Manager::set_realtime)
/// and [`Manager::realtime_now`](crate::Manager::realtime_now) reject a value
/// whose whole seconds do not fit in an `i64`. All conversions are checked.
///
/// Use [`Timestamp::from_parts`] and [`Timestamp::try_as_parts`] to avoid
/// 128-bit division on 32-bit targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Timestamp(i128);

impl Timestamp {
    /// Create a timestamp from signed nanoseconds since the Unix epoch.
    pub const fn from_nanos(nanoseconds: i128) -> Self {
        Self(nanoseconds)
    }

    /// Return the signed nanoseconds since the Unix epoch.
    pub const fn as_nanos(self) -> i128 {
        self.0
    }

    /// Create a timestamp from whole Unix seconds and nanoseconds.
    ///
    /// The value is `seconds * 1_000_000_000 + nanoseconds`. `nanoseconds`
    /// can exceed one second and then carries into the seconds. The
    /// computation uses one 64-bit by 64-bit multiplication and no division.
    pub const fn from_parts(seconds: i64, nanoseconds: u32) -> Self {
        Self(seconds as i128 * NANOS_PER_SECOND + nanoseconds as i128)
    }

    /// Whole Unix seconds, rounding toward the past (including before the epoch).
    pub fn try_as_seconds(self) -> Result<i64> {
        self.try_as_parts().map(|(seconds, _)| seconds)
    }

    /// Whole Unix seconds, rounding toward the past, and the nanoseconds of
    /// that second (in `0..1_000_000_000`).
    ///
    /// The seconds fail with [`Error::Overflow`] when they do not fit in an
    /// `i64`. The division uses 64-bit steps only, so the build links no
    /// 128-bit division routine.
    pub fn try_as_parts(self) -> Result<(i64, u32)> {
        const DIVISOR: u64 = NANOS_PER_SECOND as u64;
        let magnitude = self.0.unsigned_abs();
        let high = (magnitude >> 64) as u64;
        let low = magnitude as u64;
        // Long division of `high * 2^64 + low` by one billion in two steps of
        // 32 bits. The step remainder stays below one billion, so each step
        // fits in 62 bits. A `high` of at least the divisor gives a quotient
        // of at least 2^64.
        if high >= DIVISOR {
            return Err(Error::Overflow);
        }
        let step = (high << 32) | (low >> 32);
        let upper_quotient = step / DIVISOR;
        let step = ((step % DIVISOR) << 32) | (low & 0xFFFF_FFFF);
        let lower_quotient = step / DIVISOR;
        let remainder = (step % DIVISOR) as u32;
        // `upper_quotient` is below 2^32 because `high` is below the divisor.
        let quotient = (upper_quotient << 32) | lower_quotient;
        if self.0 >= 0 {
            let seconds = i64::try_from(quotient).map_err(|_| Error::Overflow)?;
            Ok((seconds, remainder))
        } else if remainder == 0 {
            // `-quotient` fits in an `i64` up to and including `i64::MIN`.
            let seconds = 0i64.checked_sub_unsigned(quotient).ok_or(Error::Overflow)?;
            Ok((seconds, 0))
        } else {
            // Round toward the past: `-(q + 1)` seconds and `1e9 - remainder`.
            let seconds = 0i64
                .checked_sub_unsigned(quotient)
                .and_then(|seconds| seconds.checked_sub(1))
                .ok_or(Error::Overflow)?;
            Ok((seconds, (DIVISOR as u32) - remainder))
        }
    }

    /// Convert for consumers whose timestamp format excludes pre-epoch dates.
    ///
    /// This function accepts the full unsigned 64-bit range of seconds and
    /// divides a 128-bit value. A consumer that needs whole seconds only should
    /// call [`Manager::realtime_seconds`](crate::Manager::realtime_seconds) instead.
    pub fn try_into_duration(self) -> Result<Duration> {
        if self.0 < 0 {
            return Err(Error::Overflow);
        }
        let seconds = u64::try_from(self.0 / NANOS_PER_SECOND).map_err(|_| Error::Overflow)?;
        Ok(Duration::new(seconds, (self.0 % NANOS_PER_SECOND) as u32))
    }
}

impl From<Duration> for Timestamp {
    fn from(value: Duration) -> Self {
        // Duration's u64 seconds always fit in signed i128 nanoseconds.
        Self(value.as_nanos() as i128)
    }
}

/// Provenance claimed by a trusted runtime caller, not an authentication mechanism.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockSource {
    /// The clock of the host operating system or browser.
    Host,
    /// A battery-backed real-time clock.
    Rtc,
    /// The firmware's build date, used as the fallback epoch when no real-time
    /// clock, network or manual source established UTC. It is never written
    /// back to a real-time clock.
    BuildDate,
    /// A value that a user or a runtime policy entered.
    Manual,
    /// A network time service.
    Network,
}

/// An epoch sample supplied by a platform or synchronization service.
///
/// `resolution` is the source's quantization, not an accuracy guarantee. `accuracy`
/// is a source-reported uncertainty at sampling time; None means unknown. Neither
/// field promises long-term accuracy: oscillator drift and suspend accumulate error.
/// The caller must account for acquisition/transport delay before submitting it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RealtimeSample {
    /// Epoch value at the time of sampling.
    pub timestamp: Timestamp,
    /// Provenance that the caller claims.
    pub source: ClockSource,
    /// Quantization of the source. It must not be zero.
    pub resolution: Duration,
    /// Uncertainty of the timestamp at the time of sampling. `None` means unknown.
    pub accuracy: Option<Duration>,
}

/// A trustworthy Unix epoch source: RTC driver, host, manual input or network service.
///
/// Reading is explicit, only at bootstrap or `Manager::synchronize`; realtime reads
/// never poll the source. A source must return an error rather than fabricate an
/// epoch when unavailable. The sample is anchored when read completes; slow sources
/// should compensate latency and include its uncertainty in the supplied accuracy.
pub trait RealtimeSource: Send + Sync {
    /// Read one sample from the source.
    ///
    /// # Errors
    ///
    /// Return an error if the source cannot supply an epoch.
    fn read(&self) -> Result<RealtimeSample>;
}

/// Description of the last successful UTC update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Synchronization {
    /// Source that the caller reported for the update.
    pub source: ClockSource,
    /// Monotonic time at which the update happened.
    pub at_monotonic: Duration,
    /// Resolution that the source reported.
    pub resolution: Duration,
    /// Accuracy that the source reported. `None` means unknown.
    pub accuracy: Option<Duration>,
}

/// No synchronization means UTC is invalid, regardless of the monotonic reading.
/// The correction starts at zero and is reset by explicit invalidation; it is
/// replaced (never accumulated) by each successful set operation.
///
/// The correction is `correction_seconds * 1_000_000_000 + correction_nanoseconds`
/// nanoseconds. The two fields are 64-bit and 32-bit parts, so that UTC
/// arithmetic needs no 128-bit operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RealtimeStatus {
    /// Signed whole seconds that the manager adds to the monotonic time to compute UTC.
    pub correction_seconds: i64,
    /// Nanoseconds in `0..1_000_000_000` that the manager adds after the seconds.
    /// For a negative correction the seconds round toward the past, so this
    /// value stays non-negative.
    pub correction_nanoseconds: u32,
    /// Last successful update, or `None` while UTC is not valid.
    pub synchronization: Option<Synchronization>,
}

impl RealtimeStatus {
    /// UTC at the monotonic instant `monotonic`, as whole Unix seconds (rounded
    /// toward the past) and the nanoseconds of that second.
    ///
    /// # Errors
    ///
    /// Return [`Error::Unsynchronized`] while UTC is invalid and
    /// [`Error::Overflow`] if the seconds do not fit in an `i64`.
    pub fn parts_at(&self, monotonic: Duration) -> Result<(i64, u32)> {
        if self.synchronization.is_none() {
            return Err(Error::Unsynchronized);
        }
        add_correction(
            monotonic,
            Correction {
                seconds: self.correction_seconds,
                nanoseconds: self.correction_nanoseconds,
            },
        )
    }
}

/// The part of [`RealtimeStatus`] that a UTC read needs. It is small, so a read
/// copies it out of the critical section.
#[derive(Clone, Copy)]
pub(crate) struct Correction {
    pub(crate) seconds: i64,
    pub(crate) nanoseconds: u32,
}

/// Add a correction to a monotonic reading. Use 64-bit arithmetic only.
pub(crate) fn add_correction(monotonic: Duration, correction: Correction) -> Result<(i64, u32)> {
    let monotonic_seconds = i64::try_from(monotonic.as_secs()).map_err(|_| Error::Overflow)?;
    let seconds = correction
        .seconds
        .checked_add(monotonic_seconds)
        .ok_or(Error::Overflow)?;
    // Both parts are below one second, so the sum is below two seconds.
    let nanoseconds = correction.nanoseconds + monotonic.subsec_nanos();
    if nanoseconds >= NANOS_PER_SECOND as u32 {
        let seconds = seconds.checked_add(1).ok_or(Error::Overflow)?;
        Ok((seconds, nanoseconds - NANOS_PER_SECOND as u32))
    } else {
        Ok((seconds, nanoseconds))
    }
}

/// The correction that makes `monotonic` read as `timestamp`. Use 64-bit
/// arithmetic only after the split of `timestamp`.
pub(crate) fn correction_for(timestamp: Timestamp, monotonic: Duration) -> Result<Correction> {
    let (seconds, nanoseconds) = timestamp.try_as_parts()?;
    let monotonic_seconds = i64::try_from(monotonic.as_secs()).map_err(|_| Error::Overflow)?;
    let seconds = seconds
        .checked_sub(monotonic_seconds)
        .ok_or(Error::Overflow)?;
    if nanoseconds >= monotonic.subsec_nanos() {
        Ok(Correction {
            seconds,
            nanoseconds: nanoseconds - monotonic.subsec_nanos(),
        })
    } else {
        Ok(Correction {
            seconds: seconds.checked_sub(1).ok_or(Error::Overflow)?,
            nanoseconds: nanoseconds + NANOS_PER_SECOND as u32 - monotonic.subsec_nanos(),
        })
    }
}
