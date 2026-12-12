use crate::{Status, is_in_coroutine};
use embassy_sync::once_lock::OnceLock;

static TIME: OnceLock<&'static time::Manager<'static>> = OnceLock::new();
/// Install the runtime's clock once. The native executable handler calls this
/// before launch. Earlier reads return Unavailable.
pub fn initialize(time_manager: &'static time::Manager<'static>) {
    TIME.get_or_init(|| time_manager);
}

/// Read monotonic nanoseconds from an arbitrary epoch; may return Overflow.
/// # Safety
/// Output must be aligned and writable.
pub unsafe extern "C" fn xila_time_monotonic(nanoseconds: *mut u64) -> Status {
    if nanoseconds.is_null() {
        return Status::InvalidArgument;
    }
    let Some(time) = TIME.try_get() else {
        return Status::Unavailable;
    };
    match u64::try_from(time.monotonic_now().as_nanos()) {
        Ok(value) => {
            unsafe { nanoseconds.write(value) };
            Status::Ok
        }
        Err(_) => Status::Overflow,
    }
}
/// Read signed Unix UTC nanoseconds; unsynchronized clocks return Unavailable.
/// # Safety
/// Output must be aligned and writable.
pub unsafe extern "C" fn xila_time_realtime(nanoseconds: *mut i64) -> Status {
    if nanoseconds.is_null() {
        return Status::InvalidArgument;
    }
    let Some(time) = TIME.try_get() else {
        return Status::Unavailable;
    };
    match time.realtime_now() {
        Ok(value) => match realtime_nanoseconds(value) {
            Some(value) => {
                unsafe { nanoseconds.write(value) };
                Status::Ok
            }
            None => Status::Overflow,
        },
        Err(time::Error::Overflow) => Status::Overflow,
        Err(_) => Status::Unavailable,
    }
}

fn realtime_nanoseconds(timestamp: time::Timestamp) -> Option<i64> {
    const NANOSECONDS_PER_SECOND: i64 = 1_000_000_000;
    let seconds = timestamp.seconds();
    let nanoseconds = i64::from(timestamp.subsecond_nanoseconds());
    // Move negative fractions to the next whole second. The whole-second
    // product can be below i64::MIN even when the complete timestamp fits.
    let (seconds, nanoseconds) = if seconds < 0 {
        (seconds + 1, nanoseconds - NANOSECONDS_PER_SECOND)
    } else {
        (seconds, nanoseconds)
    };
    seconds
        .checked_mul(NANOSECONDS_PER_SECOND)?
        .checked_add(nanoseconds)
}

/// Monotonic clock identifier for `xila_time_resolution`.
pub const XILA_CLOCK_MONOTONIC: u32 = 0;
/// Realtime (Unix UTC) clock identifier for `xila_time_resolution`.
pub const XILA_CLOCK_REALTIME: u32 = 1;

/// Read a clock's nominal quantization in nanoseconds. Actual precision can be
/// coarser. Realtime resolution stays readable while UTC is unsynchronized.
/// An unknown clock identifier returns InvalidArgument; an uninstalled clock
/// returns Unavailable. Outputs change only on success.
/// # Safety
/// Output must be aligned and writable.
pub unsafe extern "C" fn xila_time_resolution(clock: u32, nanoseconds: *mut u64) -> Status {
    if nanoseconds.is_null() || clock > XILA_CLOCK_REALTIME {
        return Status::InvalidArgument;
    }
    let Some(time) = TIME.try_get() else {
        return Status::Unavailable;
    };
    let resolution = if clock == XILA_CLOCK_MONOTONIC {
        time.monotonic_resolution()
    } else {
        time.realtime_resolution()
    };
    match u64::try_from(resolution.as_nanos()) {
        Ok(value) => {
            unsafe { nanoseconds.write(value) };
            Status::Ok
        }
        Err(_) => Status::Overflow,
    }
}

/// Suspend the caller for at least the given nanoseconds on the executor's clock.
/// Inside a coroutine this suspends it on the executor's timer, so other tasks
/// run meanwhile; zero yields once. Outside a coroutine there is no executor
/// waker for the timer, so the call polls the clock and zero returns at once.
/// UTC corrections do not affect the wait, and `u64::MAX` waits practically
/// forever.
pub extern "C" fn xila_time_sleep(nanoseconds: u64) -> Status {
    use embassy_time::{Instant, Timer};
    let deadline = task::deadline_after_nanoseconds(nanoseconds);
    if is_in_coroutine() {
        crate::suspend_dynamic(core::pin::pin!(Timer::at(deadline)));
    } else {
        while Instant::now() < deadline {
            core::hint::spin_loop();
        }
    }
    Status::Ok
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::Timestamp;

    #[test]
    fn realtime_nanoseconds_preserves_the_signed_range() -> time::Result<()> {
        for nanoseconds in [
            i64::MIN as i128 - 1,
            i64::MIN as i128,
            -1,
            0,
            i64::MAX as i128,
            i64::MAX as i128 + 1,
        ] {
            let timestamp = Timestamp::new(
                nanoseconds.div_euclid(1_000_000_000) as i64,
                nanoseconds.rem_euclid(1_000_000_000) as u32,
            )?;
            assert_eq!(
                realtime_nanoseconds(timestamp),
                i64::try_from(nanoseconds).ok()
            );
        }
        Ok(())
    }
}
