//! The limit on the processor time of one poll in the tests.
//!
//! All tasks of an executor run in turns, so a poll that does too much work
//! stops each other task. `#[task::test]` fails when one poll of a task uses
//! more processor time than the limit.
//!
//! The clock counts only the time in which the thread runs, so the load of the
//! computer changes the result only a little. Thus a poll that sleeps is not
//! found. A poll that never ends is not reported. `task::block_on` is a busy
//! loop, so a wait in it counts completely.
//!
//! If the environment variable `XILA_TEST_POLL_TIMES` names a file, each test
//! adds one line to it: the time of its longest poll in microseconds, and the
//! function that made the task.
//!
//! The environment variable `XILA_TEST_POLL_LIMIT_OFF` removes the limit, for a
//! build with other times, such as the coverage build.

use core::time::Duration;
use std::{
    format,
    io::Write,
    sync::{Mutex, MutexGuard, PoisonError},
};

#[cfg(feature = "test_harness")]
pub(crate) use measured_future::MeasuredFuture;

/// The processor time that one poll can use in a test.
///
/// The value is 3.5 times the longest poll of the tests on a shared runner
/// (704 ms on 2026-12-26). The same poll needed 239 ms on another runner, so a
/// smaller margin gives random failures (decision record 0457).
///
/// This is a value for the computer that runs the tests, in a build without
/// optimization. It is not the time of the same poll on a board.
pub const DEFAULT_POLL_LIMIT: Duration = Duration::from_millis(2500);

#[derive(Default)]
struct State {
    /// The limit of the current test. `None` permits each poll.
    limit: Option<Duration>,
    /// The reason of a higher limit.
    reason: Option<&'static str>,
    /// The longest poll and the type name of the function that made the task.
    longest: Option<(Duration, &'static str)>,
}

static STATE: Mutex<State> = Mutex::new(State {
    limit: None,
    reason: None,
    longest: None,
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Use a higher limit until the end of the current test.
///
/// `reason` says why the poll cannot be divided. A failure of the test shows it.
/// The highest limit applies when a test calls this function more than one time.
pub fn raise_poll_limit(limit: Duration, reason: &'static str) {
    assert!(!reason.is_empty(), "a higher poll limit needs a reason");
    let mut state = state();
    if state.limit.is_some_and(|current| limit > current) {
        state.limit = Some(limit);
        state.reason = Some(reason);
    }
}

/// Forget the polls and the limit of the previous test.
pub(crate) fn reset_poll_limit() {
    *state() = State {
        limit: std::env::var_os("XILA_TEST_POLL_LIMIT_OFF")
            .is_none()
            .then_some(DEFAULT_POLL_LIMIT),
        ..State::default()
    };
}

/// Panic when one poll of the current test was longer than the limit.
#[doc(hidden)]
pub fn check_poll_limit() {
    let State {
        limit,
        reason,
        longest,
    } = core::mem::take(&mut *state());
    let Some((time, origin)) = longest else {
        return;
    };
    if let Some(path) = std::env::var_os("XILA_TEST_POLL_TIMES") {
        // One write for each line, because tests of other processes use the same file.
        let line = format!("{} {origin}\n", time.as_micros());
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut file| file.write_all(line.as_bytes()))
            .expect("write the poll time");
    }
    if let Some(limit) = limit {
        assert!(
            time <= limit,
            "one poll held the executor for {time:?} of processor time, but the limit is {limit:?} ({}). The task is from {origin}",
            reason.unwrap_or("the default limit"),
        );
    }
}

#[cfg(feature = "test_harness")]
mod measured_future {
    use core::{
        future::Future,
        pin::Pin,
        task::{Context, Poll},
        time::Duration,
    };

    /// The processor time of this thread, or `None` on a host without this clock.
    fn processor_time() -> Option<Duration> {
        cfg_select! {
            all(target_os = "linux", not(miri)) => {
                crate::thread_clock::thread_cpu_nanoseconds().map(Duration::from_nanos)
            }
            _ => None,
        }
    }

    /// The future of a task. It records the processor time of its longest poll.
    pub(crate) struct MeasuredFuture<F> {
        origin: &'static str,
        future: F,
    }

    impl<F> MeasuredFuture<F> {
        pub(crate) fn new(origin: &'static str, future: F) -> Self {
            Self { origin, future }
        }
    }

    impl<F: Future> Future for MeasuredFuture<F> {
        type Output = F::Output;

        fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<F::Output> {
            // SAFETY: `future` is pinned with this value: nothing moves it out,
            // and this type has no `Drop` implementation. Read `origin` through the
            // same exclusive reference: a shared reference to the whole value would
            // conflict with the references that a suspended `future` keeps to itself.
            let (origin, future) = unsafe {
                let this = self.get_unchecked_mut();
                (this.origin, Pin::new_unchecked(&mut this.future))
            };
            let start = processor_time();
            let result = future.poll(context);
            if let (Some(start), Some(end)) = (start, processor_time()) {
                let time = end.saturating_sub(start);
                let mut state = super::state();
                if state.longest.is_none_or(|(longest, _)| time > longest) {
                    state.longest = Some((time, origin));
                }
            }
            result
        }
    }
}

#[cfg(all(test, feature = "test_harness", target_os = "linux", not(miri)))]
mod tests {
    use super::*;
    use crate::{test, thread_clock::thread_cpu_nanoseconds, yield_now};

    /// A small limit, so that the tests are fast. They set it themselves, so they also
    /// pass when the environment removes the default limit.
    const LIMIT: Duration = Duration::from_millis(100);

    fn use_test_limit() {
        state().limit = Some(LIMIT);
    }

    /// Hold the executor for this processor time, in one poll.
    fn work(time: Duration) {
        let start = thread_cpu_nanoseconds().unwrap();
        while Duration::from_nanos(thread_cpu_nanoseconds().unwrap() - start) < time {
            core::hint::spin_loop();
        }
    }

    #[test(task_path = crate)]
    #[should_panic(expected = "a_poll_above_the_limit_fails_the_test")]
    async fn a_poll_above_the_limit_fails_the_test() {
        use_test_limit();
        work(LIMIT);
    }

    #[test(task_path = crate)]
    #[should_panic(expected = "one poll held the executor")]
    async fn a_poll_of_another_task_fails_the_test() {
        use_test_limit();
        crate::test_manager()
            .spawn(
                crate::Manager::ROOT_TASK_IDENTIFIER,
                "Worker",
                None,
                async |_| work(LIMIT),
            )
            .await
            .unwrap()
            .0
            .join()
            .await;
    }

    #[test(task_path = crate)]
    async fn a_higher_limit_permits_a_long_poll() {
        use_test_limit();
        raise_poll_limit(LIMIT * 4, "this test makes a long poll");
        work(LIMIT);
    }

    #[test(task_path = crate)]
    #[should_panic(expected = "a reason in the message")]
    async fn a_failure_shows_the_reason_of_a_higher_limit() {
        use_test_limit();
        raise_poll_limit(LIMIT * 2, "a reason in the message");
        work(LIMIT * 2);
    }

    #[test(task_path = crate)]
    async fn the_limit_applies_to_each_poll() {
        use_test_limit();
        for _ in 0..4 {
            work(LIMIT / 3);
            yield_now().await;
        }
    }

    #[test(task_path = crate)]
    async fn a_poll_that_sleeps_uses_no_processor_time() {
        use_test_limit();
        std::thread::sleep(LIMIT * 2);
    }
}
