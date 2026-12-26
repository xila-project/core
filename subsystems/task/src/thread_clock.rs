//! The processor time of the current thread.

#![cfg_attr(
    not(feature = "profiling"),
    allow(unreachable_pub, reason = "only `profiling` makes the function public")
)]

/// Current OS-thread CPU time, not elapsed time or whole-process CPU time.
pub fn thread_cpu_nanoseconds() -> Option<u64> {
    let mut value = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut value) } != 0 {
        return None;
    }
    Some(value.tv_sec as u64 * 1_000_000_000 + value.tv_nsec as u64)
}
