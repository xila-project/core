#[macro_export]
/// Evaluate a [`core::task::Poll`] value and return its value when it is ready.
///
/// If the value is `Poll::Pending`, the macro returns `Poll::Pending` from the enclosing function.
/// The enclosing function must return `Poll<_>`.
macro_rules! poll_ready {
    ($expr:expr) => {
        match $expr {
            core::task::Poll::Ready(val) => val,
            core::task::Poll::Pending => {
                return core::task::Poll::Pending;
            }
        }
    };
}

#[macro_export]
/// Poll a future once and return its value when it is ready.
///
/// The first argument is an expression that yields the future. The second argument is the
/// `&mut Context`. The macro pins the value of the first argument on the stack and polls it
/// one time. Because the expression runs at every call, a future that the expression
/// creates starts again at every call. If the future is pending, the macro returns
/// `Poll::Pending` from the enclosing function. The caller must have
/// `core::future::Future` in scope.
macro_rules! poll_pin_ready {
    ($pin:expr, $context:expr) => {
        $crate::poll_ready!(::core::pin::pin!($pin).poll($context))
    };
}
