use crate::{Error, Result};
use core::time::Duration;

const NANOSECONDS_PER_SECOND: u32 = 1_000_000_000;

/// Unix time as signed whole seconds and a non-negative fraction of a second
/// in nanoseconds, since 1970-01-01 00:00:00 UTC, without timezone or DST.
///
/// The value is `seconds + nanoseconds / 10^9`. A time before the epoch has a
/// negative `seconds` and a positive `nanoseconds`: the value -0.5 s is
/// `seconds = -1` and `nanoseconds = 500_000_000`. Leap seconds follow the
/// supplying source's Unix/POSIX time convention.
///
/// The representation matches [`core::time::Duration`]. It needs no division
/// to read the seconds. The `i64` seconds cover about 2.9 x 10^11 years in
/// each direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Timestamp {
    // The field order gives the correct derived ordering.
    seconds: i64,
    nanoseconds: u32,
}

impl Timestamp {
    /// The Unix epoch, 1970-01-01 00:00:00 UTC.
    pub const EPOCH: Self = Self {
        seconds: 0,
        nanoseconds: 0,
    };

    /// Create a timestamp from whole Unix seconds and nanoseconds.
    ///
    /// # Errors
    ///
    /// Return [`Error::Overflow`] if `nanoseconds` is one second or more.
    pub const fn new(seconds: i64, nanoseconds: u32) -> Result<Self> {
        if nanoseconds >= NANOSECONDS_PER_SECOND {
            return Err(Error::Overflow);
        }
        Ok(Self {
            seconds,
            nanoseconds,
        })
    }

    /// Create a timestamp from whole Unix seconds.
    pub const fn from_seconds(seconds: i64) -> Self {
        Self {
            seconds,
            nanoseconds: 0,
        }
    }

    /// Whole Unix seconds, rounding toward the past (including before the epoch).
    pub const fn seconds(self) -> i64 {
        self.seconds
    }

    /// Nanoseconds after the whole second, in `0..1_000_000_000`.
    pub const fn subsecond_nanoseconds(self) -> u32 {
        self.nanoseconds
    }

    /// Return the signed nanoseconds since the Unix epoch.
    ///
    /// This builds a 128-bit value. Use [`Timestamp::seconds`] and
    /// [`Timestamp::subsecond_nanoseconds`] on paths that must stay small.
    pub const fn as_nanos(self) -> i128 {
        self.seconds as i128 * NANOSECONDS_PER_SECOND as i128 + self.nanoseconds as i128
    }

    /// Add `duration`, or return `None` if the seconds overflow an `i64`.
    pub const fn checked_add(self, duration: Duration) -> Option<Self> {
        let Some(seconds) = self.seconds.checked_add_unsigned(duration.as_secs()) else {
            return None;
        };
        let nanoseconds = self.nanoseconds + duration.subsec_nanos();
        if nanoseconds < NANOSECONDS_PER_SECOND {
            return Some(Self {
                seconds,
                nanoseconds,
            });
        }
        match seconds.checked_add(1) {
            Some(seconds) => Some(Self {
                seconds,
                nanoseconds: nanoseconds - NANOSECONDS_PER_SECOND,
            }),
            None => None,
        }
    }

    /// Subtract `duration`, or return `None` if the seconds overflow an `i64`.
    pub const fn checked_sub(self, duration: Duration) -> Option<Self> {
        let Some(seconds) = self.seconds.checked_sub_unsigned(duration.as_secs()) else {
            return None;
        };
        if self.nanoseconds >= duration.subsec_nanos() {
            return Some(Self {
                seconds,
                nanoseconds: self.nanoseconds - duration.subsec_nanos(),
            });
        }
        match seconds.checked_sub(1) {
            Some(seconds) => Some(Self {
                seconds,
                nanoseconds: self.nanoseconds + NANOSECONDS_PER_SECOND - duration.subsec_nanos(),
            }),
            None => None,
        }
    }

    /// Convert for consumers whose timestamp format excludes pre-epoch dates.
    ///
    /// # Errors
    ///
    /// Return [`Error::Overflow`] if the timestamp is before the epoch.
    pub fn try_into_duration(self) -> Result<Duration> {
        let seconds = u64::try_from(self.seconds).map_err(|_| Error::Overflow)?;
        Ok(Duration::new(seconds, self.nanoseconds))
    }
}

impl TryFrom<Duration> for Timestamp {
    type Error = Error;

    /// Return [`Error::Overflow`] if the seconds do not fit in an `i64`.
    fn try_from(value: Duration) -> Result<Self> {
        Ok(Self {
            seconds: i64::try_from(value.as_secs()).map_err(|_| Error::Overflow)?,
            nanoseconds: value.subsec_nanos(),
        })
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
    /// Monotonic time that the update used to anchor UTC.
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
/// The correction is the UTC at the monotonic epoch. Its value is
/// `correction_seconds + correction_nanoseconds / 10^9`, with the same sign
/// convention as [`Timestamp`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RealtimeStatus {
    /// Whole seconds, rounded toward the past, that the manager adds to the
    /// monotonic time to compute UTC.
    correction_seconds: i64,
    /// Nanoseconds after `correction_seconds`, in `0..1_000_000_000`.
    correction_nanoseconds: u32,
    /// Last successful update, or `None` while UTC is not valid.
    synchronization: Option<Synchronization>,
}

/// The part of [`RealtimeStatus`] that a UTC read needs. A read copies it in the
/// critical section and computes outside the critical section.
#[derive(Clone, Copy)]
pub(crate) struct Correction {
    seconds: i64,
    nanoseconds: u32,
}

impl Correction {
    /// UTC at the monotonic reading `monotonic`.
    pub(crate) fn timestamp_at(self, monotonic: Duration) -> Result<Timestamp> {
        Timestamp {
            seconds: self.seconds,
            nanoseconds: self.nanoseconds,
        }
        .checked_add(monotonic)
        .ok_or(Error::Overflow)
    }

    /// Whole seconds of UTC at the monotonic reading `monotonic`. The result is
    /// the seconds of [`Correction::timestamp_at`]. The fraction only determines
    /// whether to carry into the next second.
    pub(crate) fn seconds_at(self, monotonic: Duration) -> Result<i64> {
        let seconds = self
            .seconds
            .checked_add_unsigned(monotonic.as_secs())
            .ok_or(Error::Overflow)?;
        if self.nanoseconds + monotonic.subsec_nanos() >= NANOSECONDS_PER_SECOND {
            return seconds.checked_add(1).ok_or(Error::Overflow);
        }
        Ok(seconds)
    }

    /// The status that holds this correction and `synchronization`.
    pub(crate) fn into_status(self, synchronization: Synchronization) -> RealtimeStatus {
        RealtimeStatus {
            correction_seconds: self.seconds,
            correction_nanoseconds: self.nanoseconds,
            synchronization: Some(synchronization),
        }
    }

    /// The correction that makes UTC equal `timestamp` at the monotonic reading
    /// `monotonic`.
    pub(crate) fn for_timestamp(timestamp: Timestamp, monotonic: Duration) -> Result<Self> {
        let corrected = timestamp.checked_sub(monotonic).ok_or(Error::Overflow)?;
        Ok(Self {
            seconds: corrected.seconds,
            nanoseconds: corrected.nanoseconds,
        })
    }
}

impl RealtimeStatus {
    /// The status of an invalid clock: zero correction and no synchronization.
    pub(crate) const INVALID: Self = Self {
        correction_seconds: 0,
        correction_nanoseconds: 0,
        synchronization: None,
    };

    /// Whole correction seconds, rounded toward the past.
    pub const fn correction_seconds(&self) -> i64 {
        self.correction_seconds
    }

    /// Nanoseconds after the whole correction second, in `0..1_000_000_000`.
    pub const fn correction_nanoseconds(&self) -> u32 {
        self.correction_nanoseconds
    }

    /// The last stored synchronization, or `None` while UTC is invalid.
    pub const fn synchronization(&self) -> Option<Synchronization> {
        self.synchronization
    }

    /// The correction, or [`Error::Unsynchronized`] while UTC is invalid.
    pub(crate) fn correction(&self) -> Result<Correction> {
        if self.synchronization.is_none() {
            return Err(Error::Unsynchronized);
        }
        Ok(Correction {
            seconds: self.correction_seconds,
            nanoseconds: self.correction_nanoseconds,
        })
    }

    /// UTC at the monotonic reading `monotonic`.
    ///
    /// # Errors
    ///
    /// Return [`Error::Unsynchronized`] if no source set UTC, or
    /// [`Error::Overflow`] if the seconds do not fit in an `i64`.
    pub fn timestamp_at(&self, monotonic: Duration) -> Result<Timestamp> {
        self.correction()?.timestamp_at(monotonic)
    }

    /// Whole seconds of UTC at the monotonic reading `monotonic`, rounded toward
    /// the past. The result equals [`Timestamp::seconds`] of
    /// [`RealtimeStatus::timestamp_at`].
    ///
    /// # Errors
    ///
    /// Return the errors of [`RealtimeStatus::timestamp_at`].
    pub fn seconds_at(&self, monotonic: Duration) -> Result<i64> {
        self.correction()?.seconds_at(monotonic)
    }
}
