use core::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};

/// A future that calls its state machine through a function pointer.
///
/// The compiler generates the code of an `async` body again in each crate that awaits it,
/// and it often places a copy in the caller. A function pointer that the defining crate
/// creates keeps one copy for the whole image. The state stays in the caller, so there is
/// no allocation. The cost is one pointer in the state and one indirect call for each poll.
///
/// Create it with [`single_copy`].
#[must_use = "a future does nothing until it is awaited"]
pub struct SingleCopy<F: Future> {
    poll: fn(Pin<&mut F>, &mut Context<'_>) -> Poll<F::Output>,
    future: F,
}

/// Wrap `future`, so that its code exists one time in the image.
///
/// Call it from a function that has no type parameter and has the attribute
/// `#[inline(never)]`. In another function, each caller creates its own function pointer
/// and thus its own copy of the code. The state machine is in a private function with
/// the suffix `_body`:
///
/// ```
/// use shared::future::{SingleCopy, single_copy};
///
/// #[inline(never)]
/// pub fn count(text: &str) -> SingleCopy<impl Future<Output = usize>> {
///     single_copy(count_body(text))
/// }
///
/// async fn count_body(text: &str) -> usize {
///     text.len()
/// }
/// ```
pub fn single_copy<F: Future>(future: F) -> SingleCopy<F> {
    SingleCopy {
        poll: F::poll,
        future,
    }
}

impl<F: Future> Future for SingleCopy<F> {
    type Output = F::Output;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<F::Output> {
        // SAFETY: `future` is never moved out of `self`, and `SingleCopy` has no `Drop`
        // implementation, so the field stays pinned as long as `self` is.
        let (poll, future) = unsafe {
            let this = self.get_unchecked_mut();
            (this.poll, Pin::new_unchecked(&mut this.future))
        };
        poll(future, context)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::rc::Rc;
    use core::{future::poll_fn, pin::pin, task::Waker};

    #[inline(never)]
    fn append(
        text: &mut alloc::string::String,
        guard: Rc<()>,
    ) -> SingleCopy<impl Future<Output = usize>> {
        single_copy(async move {
            let mut polled = false;
            poll_fn(|_| {
                if core::mem::replace(&mut polled, true) {
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            })
            .await;
            text.push('b');
            drop(guard);
            text.len()
        })
    }

    #[test]
    fn keeps_the_state_between_polls_and_returns_the_output() {
        let mut text = "a".into();
        let mut context = Context::from_waker(Waker::noop());
        {
            let mut future = pin!(append(&mut text, Rc::new(())));
            assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
            assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(2));
        }
        assert_eq!(text, "ab");
    }

    #[test]
    fn drops_the_state_of_a_cancelled_future() {
        let guard = Rc::new(());
        let mut text = "a".into();
        {
            let mut future = pin!(append(&mut text, guard.clone()));
            let mut context = Context::from_waker(Waker::noop());
            assert!(future.as_mut().poll(&mut context).is_pending());
            assert_eq!(Rc::strong_count(&guard), 2);
        }
        assert_eq!(Rc::strong_count(&guard), 1);
        assert_eq!(text, "a");
    }
}
