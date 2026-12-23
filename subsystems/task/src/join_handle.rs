use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use portable_atomic_util::Arc;

/// A result can cross threads only when it is Send.
/// ```compile_fail
/// fn require_send<T: Send>() {}
/// require_send::<task::JoinHandle<std::rc::Rc<()>>>();
/// ```
/// ```compile_fail
/// fn require_sync<T: Sync>() {}
/// require_sync::<task::JoinHandle<std::rc::Rc<()>>>();
/// ```
pub struct JoinHandle<T>(Arc<Signal<CriticalSectionRawMutex, T>>);

unsafe impl<T: Send> Send for JoinHandle<T> {}
unsafe impl<T: Send> Sync for JoinHandle<T> {}

impl<T> JoinHandle<T> {
    /// Create a pair of handles that share one result slot.
    ///
    /// The task keeps one handle to send the result. The caller keeps the other handle to wait for
    /// the result.
    pub fn new() -> (Self, Self) {
        let signal = Signal::<CriticalSectionRawMutex, T>::new();

        let arc = Arc::new(signal);

        (Self(arc.clone()), Self(arc))
    }

    pub(crate) fn signal(&self, value: T) {
        self.0.signal(value);
    }

    /// Wait until the task sends its result, and return it.
    pub async fn join(self) -> T {
        self.0.wait().await
    }

    /// Return the result if the task sent it. Otherwise register the waker of
    /// `context`, which the task wakes when it sends its result, and return
    /// `Pending`. A returned result is taken: poll a handle to completion at
    /// most one time. One waker is kept, so only one task may wait on a handle.
    pub fn poll_join(&mut self, context: &mut core::task::Context<'_>) -> core::task::Poll<T> {
        core::pin::pin!(self.0.wait()).poll(context)
    }

    /// Observe completion without consuming the result or waiting.
    pub fn is_finished(&self) -> bool {
        self.0.signaled()
    }
}

#[cfg(test)]
mod tests {
    use super::JoinHandle;
    use core::task::{Context, Poll, Waker};
    use portable_atomic::{AtomicBool, Ordering};
    use portable_atomic_util::{Arc, task::Wake};

    struct Flag(AtomicBool);

    impl Wake for Flag {
        fn wake(this: Arc<Self>) {
            this.0.store(true, Ordering::Relaxed);
        }
    }

    #[test]
    fn poll_join_wakes_the_waiter_and_returns_the_result() {
        let flag = Arc::new(Flag(AtomicBool::new(false)));
        let waker = Waker::from(flag.clone());
        let mut context = Context::from_waker(&waker);
        let (sender, mut receiver) = JoinHandle::new();
        assert_eq!(receiver.poll_join(&mut context), Poll::Pending);
        assert!(!flag.0.load(Ordering::Relaxed));
        sender.signal(7);
        assert!(flag.0.load(Ordering::Relaxed));
        assert_eq!(receiver.poll_join(&mut context), Poll::Ready(7));
    }
}
