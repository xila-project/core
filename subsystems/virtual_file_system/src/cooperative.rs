//! Cooperative yield for storage operations that complete without waiting.
//!
//! Storage backends such as LittleFS and the memory file system finish every
//! operation synchronously (decision 0081). A loop of file, directory or path
//! operations therefore runs as one executor pass: no other task runs, and the
//! watchdog supervisor (decision 0351) cannot feed the hardware watchdog.
//!
//! Asynchronous operations of the virtual file system charge work units to one
//! counter before they take a lock or start a storage transfer: one unit for a
//! path, directory or flush operation, and one unit for each started
//! [`BLOCK_SIZE`] bytes of a read or write. When the counter crosses a
//! multiple of [`YIELD_UNITS`], the operation wakes its own task and returns
//! `Poll::Pending` once. The executor then ends the pass and polls the other
//! ready tasks.
//!
//! A yield is useful only when an executor polls the operation. Two cases skip
//! the yield and keep it due, so that the next charged operation yields:
//!
//! - The waker has a null data pointer. Such a waker cannot identify a task:
//!   `task::block_on` (and `stackful::suspend_on` outside a coroutine) poll
//!   with one and poll again at once, so a `Poll::Pending` gives no other task
//!   a pass.
//! - A [`YieldSuppression`] exists. The graphics manager holds one with its
//!   lock, because other tasks wait for that lock with `task::block_on`, which
//!   spins forever when the holder is suspended on the same executor.
//!
//! The yield uses no timer and no browser macrotask callback, so callers that
//! drive a future with `task::block_on` cannot deadlock.
//!
//! See decision record 0360 and Core issue 1134.

use core::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};
use portable_atomic::{AtomicU8, Ordering};

/// Number of work units between two cooperative yields.
///
/// A power of two lets the counter wrap in one byte and turns the boundary
/// check into one exclusive OR and one mask.
pub(crate) const YIELD_UNITS: u8 = 8;

/// Number of bytes of a read or write that cost one work unit: the erase
/// block of the internal flash memories that Xila supports.
const BLOCK_SIZE: usize = 4096;

/// Maximum slice length for one write inside [`crate::File::write_to_path`],
/// equal to one full yield budget (`32 KiB`).
pub(crate) const WRITE_CHUNK_SIZE: usize = BLOCK_SIZE * YIELD_UNITS as usize;

const _: () = assert!(YIELD_UNITS.is_power_of_two() && YIELD_UNITS >= 2 && YIELD_UNITS <= 128);
const _: () = assert!(BLOCK_SIZE.is_power_of_two());

/// Work units charged since the virtual file system started, modulo 256.
///
/// One byte shared across tasks: it fits in the padding beside
/// `VirtualFileSystem::writes_frozen`, adding zero bytes to the struct size
/// and zero bytes of static RAM.
pub(crate) struct YieldBudget(AtomicU8);

const _: () = assert!(core::mem::size_of::<YieldBudget>() == 1);

impl YieldBudget {
    pub(crate) const fn new() -> Self {
        Self(AtomicU8::new(0))
    }

    /// Charge `units`, clamped to `1..=YIELD_UNITS`. Return `true` when the
    /// counter crosses a multiple of [`YIELD_UNITS`].
    ///
    /// The load and the store are separate on purpose. On targets without
    /// native atomic read-modify-write instructions, a fetch-add enters a
    /// critical section. If two executors charge simultaneously and one
    /// increment is lost, the next yield is delayed by one operation at most.
    #[inline(never)]
    pub(crate) fn charge_due(&self, units: u8) -> bool {
        let units = units.clamp(1, YIELD_UNITS);
        let previous = self.0.load(Ordering::Relaxed);
        let next = previous.wrapping_add(units);
        self.0.store(next, Ordering::Relaxed);
        (previous ^ next) & !(YIELD_UNITS - 1) != 0
    }

    /// Keep a skipped yield due: move the counter to one unit before the next
    /// multiple of [`YIELD_UNITS`], so that the next charge crosses it.
    fn keep_due(&self) {
        let current = self.0.load(Ordering::Relaxed);
        self.0.store(current | (YIELD_UNITS - 1), Ordering::Relaxed);
    }

    /// Charge `units`, yield once if a yield is due, and then poll `future`.
    pub(crate) fn yield_then<F>(&self, units: u8, future: F) -> YieldThen<'_, F> {
        YieldThen {
            due: self.charge_due(units).then_some(self),
            future,
        }
    }
}

/// Work units of a read or write of `bytes` bytes, in `1..=YIELD_UNITS`.
#[inline(never)]
pub(crate) fn transfer_units(bytes: usize) -> u8 {
    (bytes.saturating_sub(1) / BLOCK_SIZE + 1).min(YIELD_UNITS as usize) as u8
}

/// Number of live [`YieldSuppression`] values.
static SUPPRESSIONS: AtomicU8 = AtomicU8::new(0);

/// Skip the cooperative yields of every virtual file system while this value
/// exists. A skipped yield stays due and happens at the first charged
/// operation after the last suppression is dropped.
///
/// Hold one together with a lock that other tasks wait for with
/// `task::block_on` (the graphics lock). Without it, a task that holds such a
/// lock across a file operation could yield, and a peer task on the same
/// executor that blocks on the lock would spin forever. See decision 0360.
#[must_use = "the suppression ends when the value is dropped"]
pub struct YieldSuppression(());

impl YieldSuppression {
    #[inline(never)]
    pub fn new() -> Self {
        SUPPRESSIONS.fetch_add(1, Ordering::Relaxed);
        Self(())
    }
}

impl Default for YieldSuppression {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for YieldSuppression {
    #[inline(never)]
    fn drop(&mut self) {
        SUPPRESSIONS.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Return `true` when a `Poll::Pending` gives the other tasks a pass: the waker
/// reaches a task and no [`YieldSuppression`] exists.
pub(crate) fn can_yield(context: &Context<'_>) -> bool {
    !context.waker().data().is_null() && SUPPRESSIONS.load(Ordering::Relaxed) == 0
}

/// Take a due yield inside a poll function. When this returns `true`, the task
/// is already woken and the caller must return `Poll::Pending`.
///
/// When the waker cannot reach a task or a [`YieldSuppression`] exists, the
/// yield is skipped and stays due in `budget` (see the module documentation).
#[inline(never)]
pub(crate) fn consume_yield(
    pending: &mut bool,
    budget: &YieldBudget,
    context: &mut Context<'_>,
) -> bool {
    if !core::mem::replace(pending, false) {
        return false;
    }
    if !can_yield(context) {
        budget.keep_due();
        return false;
    }
    context.waker().wake_by_ref();
    true
}

/// Future that returns `Poll::Pending` once when a yield is due, then polls
/// `future` in place without an intermediate async state machine.
///
/// `due` holds the budget only while a yield is due. A reference has the same
/// size as the `bool` and padding that it replaces beside a lock future.
pub(crate) struct YieldThen<'a, F> {
    due: Option<&'a YieldBudget>,
    future: F,
}

impl<F: Future> Future for YieldThen<'_, F> {
    type Output = F::Output;

    #[inline(never)]
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        // SAFETY: `due` is not structurally pinned and `future` is never
        // moved out of `self`. `YieldThen` has no `Drop` implementation and is
        // `Unpin` only when `F` is `Unpin`.
        let this = unsafe { self.get_unchecked_mut() };
        if let Some(budget) = this.due.take()
            && consume_yield(&mut true, budget, context)
        {
            return Poll::Pending;
        }
        // SAFETY: `this.future` is structurally pinned inside `self`.
        unsafe { Pin::new_unchecked(&mut this.future) }.poll(context)
    }
}

#[cfg(test)]
#[allow(
    clippy::disallowed_types,
    reason = "host-only unit tests use std::sync::Arc for a test waker and std::sync::Mutex to serialize the suppression count"
)]
mod tests {
    extern crate std;

    use super::*;
    use core::{
        future::{poll_fn, ready},
        pin::pin,
        sync::atomic::{AtomicUsize, Ordering as AtomicOrdering},
        task::Waker,
    };
    use std::{
        sync::{Arc, Mutex, MutexGuard},
        task::Wake,
    };

    /// Serialize the tests: [`YieldSuppression`] changes a process-wide count.
    static SERIAL: Mutex<()> = Mutex::new(());

    fn serial() -> MutexGuard<'static, ()> {
        SERIAL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    struct CountingWaker(AtomicUsize);

    impl Wake for CountingWaker {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, AtomicOrdering::SeqCst);
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.0.fetch_add(1, AtomicOrdering::SeqCst);
        }
    }

    fn counting_waker() -> (Arc<CountingWaker>, Waker) {
        let wakes = Arc::new(CountingWaker(AtomicUsize::new(0)));
        let waker = Waker::from(wakes.clone());
        (wakes, waker)
    }

    /// Charge `units` and poll once with `context`. Return `true` on a yield.
    fn yields(budget: &YieldBudget, units: u8, context: &mut Context<'_>) -> bool {
        let mut future = pin!(budget.yield_then(units, ready(())));
        match future.as_mut().poll(context) {
            Poll::Pending => {
                assert_eq!(future.as_mut().poll(context), Poll::Ready(()));
                true
            }
            Poll::Ready(()) => false,
        }
    }

    #[test]
    fn transfer_units_weights_4096_byte_blocks_and_clamps() {
        assert_eq!(transfer_units(0), 1);
        assert_eq!(transfer_units(1), 1);
        assert_eq!(transfer_units(512), 1);
        assert_eq!(transfer_units(4096), 1);
        assert_eq!(transfer_units(4097), 2);
        assert_eq!(transfer_units(8192), 2);
        assert_eq!(transfer_units(8193), 3);
        assert_eq!(transfer_units(4096 * usize::from(YIELD_UNITS)), YIELD_UNITS);
        assert_eq!(transfer_units(usize::MAX), YIELD_UNITS);
    }

    #[test]
    fn budget_yields_on_every_boundary_including_u8_wraparound() {
        let _serial = serial();
        let budget = YieldBudget::new();
        let (wakes, waker) = counting_waker();
        let mut context = Context::from_waker(&waker);

        let mut yield_count = 0usize;
        for step in 1..=264usize {
            let expected = step % usize::from(YIELD_UNITS) == 0;
            assert_eq!(yields(&budget, 1, &mut context), expected, "step {step}");
            yield_count += usize::from(expected);
        }
        assert_eq!(yield_count, 264 / usize::from(YIELD_UNITS));
        assert_eq!(wakes.0.load(AtomicOrdering::SeqCst), yield_count);
    }

    #[test]
    fn multi_unit_charges_trigger_when_crossing_a_boundary() {
        let _serial = serial();
        let budget = YieldBudget::new();
        let (_wakes, waker) = counting_waker();
        let mut context = Context::from_waker(&waker);

        assert!(!yields(&budget, 5, &mut context));
        assert!(yields(&budget, 4, &mut context));
        // Full-budget charge always crosses a boundary.
        assert!(yields(&budget, YIELD_UNITS, &mut context));
    }

    #[test]
    fn yield_then_polls_inner_future_only_after_due_yield() {
        let _serial = serial();
        let budget = YieldBudget::new();
        let (wakes, waker) = counting_waker();
        let mut context = Context::from_waker(&waker);
        let polls = AtomicUsize::new(0);

        let mut future = pin!(budget.yield_then(
            YIELD_UNITS,
            poll_fn(|_| {
                let count = polls.fetch_add(1, AtomicOrdering::SeqCst) + 1;
                Poll::Ready(count)
            }),
        ));

        assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
        assert_eq!(polls.load(AtomicOrdering::SeqCst), 0);
        assert_eq!(wakes.0.load(AtomicOrdering::SeqCst), 1);

        assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(1));
        assert_eq!(polls.load(AtomicOrdering::SeqCst), 1);
    }

    /// The yield detection depends on this property of `task::block_on`.
    #[test]
    fn block_on_polls_with_a_null_data_waker() {
        assert!(task::block_on(poll_fn(|context| Poll::Ready(
            context.waker().data().is_null()
        ))));
    }

    #[test]
    fn block_on_skips_the_yield_and_keeps_it_due() {
        let _serial = serial();
        let budget = YieldBudget::new();
        let (wakes, waker) = counting_waker();
        let mut context = Context::from_waker(&waker);

        for start in 0..YIELD_UNITS {
            assert_eq!(
                task::block_on(budget.yield_then(YIELD_UNITS, ready(start))),
                start
            );
            // The next charge of one unit takes the skipped yield.
            assert!(yields(&budget, 1, &mut context), "start {start}");
            assert!(!yields(&budget, 1, &mut context), "start {start}");
        }
        assert_eq!(
            wakes.0.load(AtomicOrdering::SeqCst),
            usize::from(YIELD_UNITS)
        );
    }

    #[test]
    fn suppression_skips_the_yield_and_keeps_it_due() {
        let _serial = serial();
        let budget = YieldBudget::new();
        let (wakes, waker) = counting_waker();
        let mut context = Context::from_waker(&waker);

        {
            let _outer = YieldSuppression::new();
            let inner = YieldSuppression::new();
            for _ in 0..3 * YIELD_UNITS {
                assert!(!yields(&budget, 1, &mut context));
            }
            drop(inner);
            assert!(!yields(&budget, YIELD_UNITS, &mut context));
        }
        assert_eq!(wakes.0.load(AtomicOrdering::SeqCst), 0);
        assert!(yields(&budget, 1, &mut context));
        assert_eq!(wakes.0.load(AtomicOrdering::SeqCst), 1);
    }
}
