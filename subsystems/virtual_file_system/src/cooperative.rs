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
//! The yield uses no timer and no browser macrotask callback, so callers that
//! drive a future with `task::block_on` or `stackful::suspend_on` outside a
//! coroutine poll it again immediately and cannot deadlock.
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

    /// Charge `units` and return a future that yields once if a yield is due.
    pub(crate) fn charge(&self, units: u8) -> YieldIfDue {
        YieldIfDue {
            pending: self.charge_due(units),
        }
    }

    /// Charge `units`, yield once if a yield is due, and then poll `future`.
    pub(crate) fn yield_then<F>(&self, units: u8, future: F) -> YieldThen<F> {
        YieldThen {
            pending: self.charge_due(units),
            future,
        }
    }
}

/// Work units of a read or write of `bytes` bytes, in `1..=YIELD_UNITS`.
#[inline(never)]
pub(crate) fn transfer_units(bytes: usize) -> u8 {
    (bytes.saturating_sub(1) / BLOCK_SIZE + 1).min(YIELD_UNITS as usize) as u8
}

/// Take a due yield inside a poll function. When this returns `true`, the task
/// is already woken and the caller must return `Poll::Pending`.
#[inline(never)]
pub(crate) fn consume_yield(pending: &mut bool, context: &mut Context<'_>) -> bool {
    let due = core::mem::replace(pending, false);
    if due {
        context.waker().wake_by_ref();
    }
    due
}

/// Future that returns `Poll::Pending` once when a yield is due.
pub(crate) struct YieldIfDue {
    pending: bool,
}

impl Future for YieldIfDue {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        if consume_yield(&mut self.pending, context) {
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    }
}

/// Future that returns `Poll::Pending` once when a yield is due, then polls
/// `future` in place without an intermediate async state machine.
pub(crate) struct YieldThen<F> {
    pending: bool,
    future: F,
}

impl<F: Future> Future for YieldThen<F> {
    type Output = F::Output;

    #[inline(never)]
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        // SAFETY: `pending` is not structurally pinned and `future` is never
        // moved out of `self`. `YieldThen` has no `Drop` implementation and is
        // `Unpin` only when `F` is `Unpin`.
        let this = unsafe { self.get_unchecked_mut() };
        if consume_yield(&mut this.pending, context) {
            return Poll::Pending;
        }
        // SAFETY: `this.future` is structurally pinned inside `self`.
        unsafe { Pin::new_unchecked(&mut this.future) }.poll(context)
    }
}

#[cfg(test)]
#[allow(
    clippy::disallowed_types,
    reason = "host-only unit tests use std::sync::Arc for a test waker"
)]
mod tests {
    extern crate std;

    use super::*;
    use core::{
        pin::pin,
        sync::atomic::{AtomicUsize, Ordering as AtomicOrdering},
        task::Waker,
    };
    use std::{sync::Arc, task::Wake};

    struct CountingWaker(AtomicUsize);

    impl Wake for CountingWaker {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, AtomicOrdering::SeqCst);
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.0.fetch_add(1, AtomicOrdering::SeqCst);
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
        let budget = YieldBudget::new();
        let wakes = Arc::new(CountingWaker(AtomicUsize::new(0)));
        let waker = Waker::from(wakes.clone());
        let mut context = Context::from_waker(&waker);

        let mut yield_count = 0usize;
        for step in 1..=264usize {
            let mut future = pin!(budget.charge(1));
            let first = future.as_mut().poll(&mut context);
            if step % usize::from(YIELD_UNITS) == 0 {
                assert_eq!(first, Poll::Pending, "step {step} should yield");
                assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(()));
                yield_count += 1;
            } else {
                assert_eq!(first, Poll::Ready(()), "step {step} should not yield");
            }
        }
        assert_eq!(yield_count, 264 / usize::from(YIELD_UNITS));
        assert_eq!(wakes.0.load(AtomicOrdering::SeqCst), yield_count);
    }

    #[test]
    fn multi_unit_charges_trigger_when_crossing_a_boundary() {
        let budget = YieldBudget::new();
        let mut context = Context::from_waker(Waker::noop());

        assert_eq!(pin!(budget.charge(5)).poll(&mut context), Poll::Ready(()));
        let mut crossed = pin!(budget.charge(4));
        assert_eq!(crossed.as_mut().poll(&mut context), Poll::Pending);
        assert_eq!(crossed.as_mut().poll(&mut context), Poll::Ready(()));

        // Full-budget charge always crosses a boundary.
        let mut full = pin!(budget.charge(YIELD_UNITS));
        assert_eq!(full.as_mut().poll(&mut context), Poll::Pending);
        assert_eq!(full.as_mut().poll(&mut context), Poll::Ready(()));
    }

    #[test]
    fn yield_then_polls_inner_future_only_after_due_yield() {
        let budget = YieldBudget::new();
        let wakes = Arc::new(CountingWaker(AtomicUsize::new(0)));
        let waker = Waker::from(wakes.clone());
        let mut context = Context::from_waker(&waker);
        let polls = AtomicUsize::new(0);

        let mut future = pin!(budget.yield_then(
            YIELD_UNITS,
            core::future::poll_fn(|_| {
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

    #[test]
    fn block_on_completes_without_deadlocking() {
        let budget = YieldBudget::new();
        task::block_on(budget.charge(YIELD_UNITS));
        assert_eq!(
            task::block_on(budget.yield_then(YIELD_UNITS, core::future::ready(7))),
            7
        );
    }
}
