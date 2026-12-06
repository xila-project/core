//! Executor supervision with a hardware watchdog (`watchdog` feature).
//!
//! A task that never yields stalls its executor (decision 0012). The
//! supervisor feeds a hardware watchdog only while every executor makes
//! progress, so a stalled executor resets the board instead of freezing it.
//!
//! # Platform hook
//!
//! Each platform executor loop creates an [`ExecutorHeartbeat`] on the
//! executor's thread and wraps every poll of the executor with it:
//!
//! ```ignore
//! let heartbeat = task::watchdog::ExecutorHeartbeat::new(executor.spawner());
//! loop {
//!     heartbeat.poll(|| unsafe { executor.poll() });
//!     wait_for_work();
//! }
//! ```
//!
//! Without the `watchdog` feature, the heartbeat is a zero-sized type that
//! only calls the poll.
//!
//! # Supervision
//!
//! The board spawns [`supervise`] once with its watchdog controller and
//! timeout. Every quarter of the timeout (the check interval), the supervisor
//! reads the state of each executor. An executor is healthy when it waits for
//! work, or when it completed a pass since the previous check. The supervisor
//! feeds the watchdog only when every executor is healthy.
//!
//! A sleeping executor does not poll, but it is not inside a pass, so an idle
//! board stays fed. The executor that runs the supervisor is covered too: if
//! it stalls, the supervisor does not run and does not feed.
//!
//! With timeout `T` and check interval `I = T / 4`, a single poll that lasts
//! less than `T - I` never causes a reset, and a poll that lasts more than
//! `T + I` always does. Choose `T` above the longest blocking poll of the
//! firmware, such as a flash erase.
//!
//! At most [`MAXIMUM_EXECUTORS`] executors are supervised. The heartbeat of
//! any further executor only calls the poll.
//!
//! Applications cannot feed, stop or reconfigure the watchdog. They read
//! [`status`] through `/devices/watchdog`.

#[cfg(not(feature = "watchdog"))]
pub use disabled::ExecutorHeartbeat;
#[cfg(all(test, feature = "watchdog"))]
use enabled::Watchdog;
#[cfg(feature = "watchdog")]
pub use enabled::{ExecutorHeartbeat, MAXIMUM_EXECUTORS, Status, status, supervise};

#[cfg(feature = "watchdog")]
mod enabled {
    use core::{convert::Infallible, marker::PhantomData, time::Duration};

    use embassy_executor::Spawner;
    use embassy_sync::blocking_mutex::{Mutex, raw::CriticalSectionRawMutex};
    use peripherals::watchdog::{Error, WatchdogController};
    use portable_atomic::{AtomicU32, AtomicUsize, Ordering};

    /// Number of executors the supervisor can follow.
    pub const MAXIMUM_EXECUTORS: usize = 4;

    /// Bit of an executor state that is set while the executor is inside a
    /// pass. The other bits count the completed passes.
    const BUSY: u32 = 1;

    /// Bit of [`Watchdog::flags`]: the controller can stop the watchdog.
    const CAN_STOP: u32 = 1 << 0;
    /// Bit of [`Watchdog::flags`]: the last check withheld the feed.
    const STARVED: u32 = 1 << 1;

    /// Registration of one executor.
    struct Slot {
        /// `Spawner::executor_id` of the executor, 0 while the slot is free.
        executor: AtomicUsize,
        /// Pass state, written only by the executor's thread.
        state: AtomicU32,
    }

    impl Slot {
        const fn new() -> Self {
            Self {
                executor: AtomicUsize::new(0),
                state: AtomicU32::new(0),
            }
        }
    }

    /// Executor registry and supervision state.
    pub(crate) struct Watchdog {
        slots: [Slot; MAXIMUM_EXECUTORS],
        count: AtomicUsize,
        registration: Mutex<CriticalSectionRawMutex, ()>,
        /// Timeout in milliseconds, 0 while no supervisor runs.
        timeout: AtomicU32,
        flags: AtomicU32,
        feeds: AtomicU32,
    }

    pub(crate) static WATCHDOG: Watchdog = Watchdog::new();

    impl Watchdog {
        pub(crate) const fn new() -> Self {
            Self {
                slots: [const { Slot::new() }; MAXIMUM_EXECUTORS],
                count: AtomicUsize::new(0),
                registration: Mutex::new(()),
                timeout: AtomicU32::new(0),
                flags: AtomicU32::new(0),
                feeds: AtomicU32::new(0),
            }
        }

        /// The slot of `executor`, claimed on first use. `None` when all slots
        /// are taken.
        fn register(&self, executor: usize) -> Option<&Slot> {
            self.registration.lock(|()| {
                let count = self.count.load(Ordering::Acquire);
                if let Some(slot) = self.slots[..count]
                    .iter()
                    .find(|slot| slot.executor.load(Ordering::Relaxed) == executor)
                {
                    return Some(slot);
                }
                let slot = self.slots.get(count)?;
                slot.executor.store(executor, Ordering::Relaxed);
                self.count.store(count + 1, Ordering::Release);
                Some(slot)
            })
        }

        fn registered(&self) -> &[Slot] {
            &self.slots[..self.count.load(Ordering::Acquire)]
        }

        /// Whether every executor is healthy. `previous` holds the states of
        /// the previous check and receives the current ones.
        pub(crate) fn check(&self, previous: &mut [u32; MAXIMUM_EXECUTORS]) -> bool {
            let mut healthy = true;
            for (slot, previous) in self.registered().iter().zip(previous.iter_mut()) {
                let state = slot.state.load(Ordering::Acquire);
                if state & BUSY != 0 && state == *previous {
                    healthy = false;
                }
                *previous = state;
            }
            healthy
        }

        pub(crate) async fn supervise<C: WatchdogController>(
            &self,
            controller: C,
            timeout: Duration,
        ) -> Result<Infallible, Error> {
            let milliseconds = u32::try_from(timeout.as_millis())
                .ok()
                .filter(|&milliseconds| milliseconds >= 4)
                .ok_or(Error::InvalidTimeout)?;
            let mut running = Running {
                controller,
                watchdog: self,
            };
            running.controller.start(timeout)?;
            let can_stop = if running.controller.can_stop() {
                CAN_STOP
            } else {
                0
            };
            self.flags.store(can_stop, Ordering::Relaxed);
            self.timeout.store(milliseconds, Ordering::Release);

            let interval = timeout / 4;
            let mut previous = [0; MAXIMUM_EXECUTORS];
            loop {
                crate::sleep(interval).await;
                if self.check(&mut previous) {
                    running.controller.feed();
                    let feeds = self.feeds.load(Ordering::Relaxed).wrapping_add(1);
                    self.feeds.store(feeds, Ordering::Relaxed);
                    self.flags.store(can_stop, Ordering::Relaxed);
                } else {
                    self.flags.store(can_stop | STARVED, Ordering::Relaxed);
                }
            }
        }

        pub(crate) fn status(&self) -> Status {
            let milliseconds = self.timeout.load(Ordering::Acquire);
            let flags = self.flags.load(Ordering::Relaxed);
            Status {
                timeout: (milliseconds != 0)
                    .then(|| Duration::from_millis(u64::from(milliseconds))),
                can_stop: flags & CAN_STOP != 0,
                starved: flags & STARVED != 0,
                feeds: self.feeds.load(Ordering::Relaxed),
                executors: self.registered().len(),
            }
        }
    }

    /// Controller of a running supervisor. Dropping it stops the watchdog
    /// where the hardware allows, so a cancelled supervisor does not leave
    /// a watchdog that nobody feeds.
    struct Running<'a, C: WatchdogController> {
        controller: C,
        watchdog: &'a Watchdog,
    }

    impl<C: WatchdogController> Drop for Running<'_, C> {
        fn drop(&mut self) {
            if self.controller.stop().is_ok() {
                self.watchdog.timeout.store(0, Ordering::Release);
            }
        }
    }

    /// Pass hook of one executor, for the platform's executor loop.
    ///
    /// It is created from the executor's [`Spawner`] and, like it, is
    /// `!Send`: the executor's thread is the only writer of its state.
    pub struct ExecutorHeartbeat {
        slot: Option<&'static Slot>,
        not_send: PhantomData<*mut ()>,
    }

    impl ExecutorHeartbeat {
        /// Heartbeat of the executor that owns `spawner`. Creating it again
        /// for the same executor reuses its registration.
        pub fn new(spawner: Spawner) -> Self {
            Self::register_in(&WATCHDOG, spawner)
        }

        pub(crate) fn register_in(watchdog: &'static Watchdog, spawner: Spawner) -> Self {
            Self {
                slot: watchdog.register(spawner.executor_id()),
                not_send: PhantomData,
            }
        }

        /// Run one pass of the executor. The executor counts as busy until
        /// `poll` returns. Never call it from a task.
        #[inline]
        pub fn poll<R>(&self, poll: impl FnOnce() -> R) -> R {
            let Some(slot) = self.slot else {
                return poll();
            };
            let state = slot.state.load(Ordering::Relaxed) & !BUSY;
            slot.state.store(state | BUSY, Ordering::Release);
            let result = poll();
            slot.state.store(state.wrapping_add(2), Ordering::Release);
            result
        }
    }

    /// State of the supervised watchdog.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Status {
        /// Timeout of the running watchdog, `None` while no supervisor runs.
        pub timeout: Option<Duration>,
        /// Whether the hardware can stop the watchdog.
        pub can_stop: bool,
        /// Whether the last check found a stalled executor and did not feed.
        pub starved: bool,
        /// Number of feeds since start-up, wrapping.
        pub feeds: u32,
        /// Number of supervised executors.
        pub executors: usize,
    }

    /// Start `controller` with `timeout` and feed it while every executor
    /// makes progress. Spawn it once, as a task of its own.
    ///
    /// It returns only when the controller rejects the timeout. A timeout
    /// below 4 milliseconds or above `u32::MAX` milliseconds is rejected with
    /// [`Error::InvalidTimeout`]. When the task is cancelled, it stops the
    /// watchdog if the hardware allows it.
    pub async fn supervise<C: WatchdogController>(
        controller: C,
        timeout: Duration,
    ) -> Result<Infallible, Error> {
        WATCHDOG.supervise(controller, timeout).await
    }

    /// Current state of the supervised watchdog.
    pub fn status() -> Status {
        WATCHDOG.status()
    }
}

#[cfg(not(feature = "watchdog"))]
mod disabled {
    use core::marker::PhantomData;

    use embassy_executor::Spawner;

    /// Pass hook of one executor; does nothing without the `watchdog` feature.
    pub struct ExecutorHeartbeat {
        not_send: PhantomData<*mut ()>,
    }

    impl ExecutorHeartbeat {
        /// Create the hook. It does nothing.
        #[inline(always)]
        pub fn new(_spawner: Spawner) -> Self {
            Self {
                not_send: PhantomData,
            }
        }

        /// Call `poll` and return its result.
        #[inline(always)]
        pub fn poll<R>(&self, poll: impl FnOnce() -> R) -> R {
            poll()
        }
    }
}

#[cfg(all(test, not(feature = "watchdog")))]
mod tests {
    use super::ExecutorHeartbeat;

    #[test]
    fn disabled_heartbeat_only_runs_the_poll() {
        assert_eq!(core::mem::size_of::<ExecutorHeartbeat>(), 0);
        let executor = alloc::boxed::Box::leak(alloc::boxed::Box::new(
            embassy_executor::raw::Executor::new(core::ptr::null_mut()),
        ));
        let heartbeat = ExecutorHeartbeat::new(executor.spawner());
        assert_eq!(heartbeat.poll(|| 42), 42);
    }
}

#[cfg(all(test, feature = "watchdog", not(xila_task_loom)))]
mod tests {
    use super::{ExecutorHeartbeat, MAXIMUM_EXECUTORS, Watchdog};
    use alloc::boxed::Box;
    use core::time::Duration;
    use embassy_executor::raw::Executor;
    use embassy_futures::select::{Either, select};
    use peripherals::watchdog::{Error, MockWatchdog};
    use portable_atomic::{AtomicBool, Ordering};

    fn leak<T>(value: T) -> &'static T {
        Box::leak(Box::new(value))
    }

    fn executor() -> &'static Executor {
        leak(Executor::new(core::ptr::null_mut()))
    }

    /// Run `future` to completion on a test executor, which drives its timers.
    fn run<F: core::future::Future<Output = ()> + 'static>(future: F) {
        let executor = leak(crate::test_executor::Executor::new());
        let pool = Box::leak(Box::new(embassy_executor::raw::TaskPool::<_, 1>::new()));
        executor.run(move |spawner, executor| {
            let token = pool
                .spawn(move || async move {
                    future.await;
                    executor.stop();
                })
                .unwrap();
            spawner.spawn(token);
        });
    }

    /// Wait until `condition` holds, for at most 5 seconds.
    async fn wait_until(condition: impl Fn() -> bool) {
        for _ in 0..5_000 {
            if condition() {
                return;
            }
            crate::sleep(Duration::from_millis(1)).await;
        }
        panic!("the condition did not hold within 5 seconds");
    }

    #[test]
    fn heartbeat_marks_the_pass_and_registers_each_executor_once() {
        let watchdog = leak(Watchdog::new());
        let first = executor();
        let heartbeat = ExecutorHeartbeat::register_in(watchdog, first.spawner());
        let _again = ExecutorHeartbeat::register_in(watchdog, first.spawner());
        assert_eq!(watchdog.status().executors, 1);

        let mut previous = [0; MAXIMUM_EXECUTORS];
        // Inside a pass, the first check sees a new state, the second sees a stall.
        heartbeat.poll(|| {
            assert!(watchdog.check(&mut previous));
            assert!(!watchdog.check(&mut previous));
        });
        // A completed pass, then an idle executor, are healthy.
        assert!(watchdog.check(&mut previous));
        assert!(watchdog.check(&mut previous));
    }

    #[test]
    fn executors_beyond_the_registry_are_not_supervised() {
        let watchdog = leak(Watchdog::new());
        for _ in 0..MAXIMUM_EXECUTORS {
            let _ = ExecutorHeartbeat::register_in(watchdog, executor().spawner());
        }
        let extra = ExecutorHeartbeat::register_in(watchdog, executor().spawner());
        assert_eq!(watchdog.status().executors, MAXIMUM_EXECUTORS);

        let mut previous = [0; MAXIMUM_EXECUTORS];
        extra.poll(|| {
            assert!(watchdog.check(&mut previous));
            assert!(watchdog.check(&mut previous));
        });
    }

    #[test]
    fn supervisor_rejects_invalid_timeouts() {
        let watchdog = leak(Watchdog::new());
        let hardware = leak(MockWatchdog::new(true));
        let result = crate::block_on(watchdog.supervise(hardware, Duration::from_millis(3)));
        assert_eq!(result.unwrap_err(), Error::InvalidTimeout);
        assert_eq!(hardware.timeout(), None);
    }

    #[test]
    fn supervisor_feeds_progressing_executors_and_stops_on_cancel() {
        let watchdog = leak(Watchdog::new());
        let hardware = leak(MockWatchdog::new(true));
        let timeout = Duration::from_millis(40);
        let supervision = select(
            watchdog.supervise(hardware, timeout),
            crate::sleep(Duration::from_millis(120)),
        );
        run(async move {
            let Either::Second(()) = supervision.await else {
                panic!("the supervisor returned");
            };
        });
        // About 12 checks of 10 milliseconds, all fed: no executor is registered.
        assert!(watchdog.status().feeds >= 4);
        assert!(!watchdog.status().starved);
        // Cancelling the supervisor stopped the hardware.
        assert_eq!(hardware.timeout(), None);
        assert_eq!(watchdog.status().timeout, None);
    }

    #[test]
    fn stalled_executor_stops_the_feeds_until_it_completes_its_pass() {
        let watchdog = leak(Watchdog::new());
        let hardware = leak(MockWatchdog::new(false));
        let stalled = leak(AtomicBool::new(false));
        let release = leak(AtomicBool::new(false));

        // A second executor whose pass blocks until the test releases it.
        let thread = std::thread::spawn(move || {
            let heartbeat = ExecutorHeartbeat::register_in(watchdog, executor().spawner());
            heartbeat.poll(|| {
                stalled.store(true, Ordering::Release);
                while !release.load(Ordering::Acquire) {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            });
        });

        let test = async move {
            wait_until(|| stalled.load(Ordering::Acquire)).await;
            assert_eq!(hardware.timeout(), Some(Duration::from_millis(40)));
            // Within two check intervals, the stall is seen and the feeds stop.
            wait_until(|| watchdog.status().starved).await;
            let feeds = hardware.feeds();
            crate::sleep(Duration::from_millis(50)).await;
            assert_eq!(hardware.feeds(), feeds);
            assert!(watchdog.status().starved);

            // The pass completes: the next checks feed again.
            release.store(true, Ordering::Release);
            wait_until(|| hardware.feeds() > feeds).await;
            assert!(!watchdog.status().starved);
        };
        run(async move {
            let supervision = select(
                watchdog.supervise(hardware, Duration::from_millis(40)),
                test,
            );
            let Either::Second(()) = supervision.await else {
                panic!("the supervisor returned");
            };
        });
        thread.join().unwrap();
        // The hardware cannot stop: the watchdog keeps its timeout.
        assert_eq!(hardware.timeout(), Some(Duration::from_millis(40)));
        assert!(!watchdog.status().can_stop);
    }
}
