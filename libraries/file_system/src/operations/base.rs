//! One object-safe polling contract for device I/O.
use super::polling::Operation;
use crate::{Context, ControlCommandIdentifier, Position, Size};
use core::task::{Context as TaskContext, Poll};
use io_error::{Kind, Result};
use shared::AnyByLayout;

/// Complete an intrinsically synchronous backend operation with the polling contract.
/// The closure runs exactly once; busy errors remain errors.
pub fn ready<T>(operation: impl FnOnce() -> Result<T>) -> Poll<Result<T>> {
    Poll::Ready(operation())
}

/// Read byte by byte with `read` until `delimiter` or the end of `buffer`.
///
/// `read` receives the offset from the start position. An error or `Pending` after
/// the first byte ends the loop, and the caller receives the bytes so far.
fn read_until(
    buffer: &mut [u8],
    delimiter: &[u8],
    mut read: impl FnMut(&mut [u8], Size) -> Poll<Result<usize>>,
) -> Poll<Result<usize>> {
    if delimiter.is_empty() {
        return Poll::Ready(Err(Kind::InvalidArgument));
    }
    let mut total = 0;
    while total < buffer.len() {
        match read(&mut buffer[total..total + 1], total as Size) {
            Poll::Ready(Ok(0)) => break,
            Poll::Ready(Ok(n)) => total += n,
            result if total == 0 => return result,
            _ => break,
        }
        if buffer[..total].ends_with(delimiter) {
            break;
        }
    }
    Poll::Ready(Ok(total))
}

/// Write each buffer with `write` until a partial write.
///
/// An error or `Pending` after the first byte ends the loop, as in [`read_until`].
fn write_each<'a>(
    buffers: impl Iterator<Item = &'a [u8]>,
    mut write: impl FnMut(&[u8], Size) -> Poll<Result<usize>>,
) -> Poll<Result<usize>> {
    let mut total = 0;
    for buffer in buffers.filter(|buffer| !buffer.is_empty()) {
        match write(buffer, total as Size) {
            Poll::Ready(Ok(n)) => {
                total += n;
                if n < buffer.len() {
                    break;
                }
            }
            result if total == 0 => return result,
            _ => break,
        }
    }
    Poll::Ready(Ok(total))
}

/// Find the new position of a device without an end.
fn seek(current: Size, position: &Position) -> Result<Size> {
    match position {
        Position::Start(value) => Ok(*value),
        Position::Current(offset) => Ok(current.wrapping_add(*offset as Size)),
        Position::End(_) => Err(Kind::Unsupported),
    }
}

/// Device operations return `Poll` directly, including `read`. `Pending` requires
/// race-free waker registration and must not hide consumed bytes. Never retain
/// caller buffers or task-context pointers. Device-owned state belongs in the
/// opening context (or the device for context-free implementations).
///
/// [`super::SynchronousOperations`] holds the adapters for synchronous callers.
pub trait BaseOperations: Send + Sync {
    fn read(
        &self,
        context: &mut Context,
        cx: &mut TaskContext<'_>,
        buffer: &mut [u8],
        absolute_position: Size,
    ) -> Poll<Result<usize>>;
    fn write(
        &self,
        context: &mut Context,
        cx: &mut TaskContext<'_>,
        buffer: &[u8],
        absolute_position: Size,
    ) -> Poll<Result<usize>>;
    fn flush(&self, _context: &mut Context, _cx: &mut TaskContext<'_>) -> Poll<Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn control(
        &self,
        _context: &mut Context,
        _cx: &mut TaskContext<'_>,
        _command: ControlCommandIdentifier,
        _input: &AnyByLayout,
        _output: &mut AnyByLayout,
    ) -> Poll<Result<()>> {
        Poll::Ready(Err(Kind::Unsupported))
    }
    fn read_until(
        &self,
        context: &mut Context,
        cx: &mut TaskContext<'_>,
        buffer: &mut [u8],
        absolute_position: Size,
        delimiter: &[u8],
    ) -> Poll<Result<usize>> {
        read_until(buffer, delimiter, |buffer, offset| {
            self.read(context, cx, buffer, absolute_position + offset)
        })
    }
    fn write_pattern(
        &self,
        context: &mut Context,
        cx: &mut TaskContext<'_>,
        pattern: &[u8],
        count: usize,
        absolute_position: Size,
    ) -> Poll<Result<usize>> {
        write_each(core::iter::repeat_n(pattern, count), |buffer, offset| {
            self.write(context, cx, buffer, absolute_position + offset)
        })
    }
    fn write_vectored(
        &self,
        context: &mut Context,
        cx: &mut TaskContext<'_>,
        buffers: &[&[u8]],
        absolute_position: Size,
    ) -> Poll<Result<usize>> {
        write_each(buffers.iter().copied(), |buffer, offset| {
            self.write(context, cx, buffer, absolute_position + offset)
        })
    }
    /// Detach this opening's registration after completion, error or cancellation.
    /// This hook is idempotent and must not consume data or change the cursor.
    /// Wake and drop retired wakers outside device locks.
    fn cancel_operation(&self, _context: &mut Context, _operation: Operation) {}
    fn open(&self, _context: &mut Context) -> Result<()> {
        Ok(())
    }
    fn close(&self, _context: &mut Context) -> Result<()> {
        Ok(())
    }
    fn set_position(
        &self,
        _context: &mut Context,
        current: Size,
        position: &Position,
    ) -> Result<Size> {
        seek(current, position)
    }
    fn clone_context(&self, context: &Context) -> Result<Context>;
}

/// Device operations return `Poll` directly, including `read`. `Pending` requires
/// race-free waker registration and must not hide consumed bytes. Never retain
/// caller buffers or task-context pointers. Device-owned state belongs in the
/// opening context (or the device for context-free implementations).
///
/// `_sync` methods are explicit single-attempt adapters for synchronous C/OS
/// boundaries. They cancel registrations and return busy on Pending, never retry.
pub trait DirectBaseOperations: Send + Sync {
    fn read(
        &self,
        cx: &mut TaskContext<'_>,
        buffer: &mut [u8],
        absolute_position: Size,
    ) -> Poll<Result<usize>>;
    fn write(
        &self,
        cx: &mut TaskContext<'_>,
        buffer: &[u8],
        absolute_position: Size,
    ) -> Poll<Result<usize>>;
    fn flush(&self, _cx: &mut TaskContext<'_>) -> Poll<Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn control(
        &self,
        _cx: &mut TaskContext<'_>,
        _command: ControlCommandIdentifier,
        _input: &AnyByLayout,
        _output: &mut AnyByLayout,
    ) -> Poll<Result<()>> {
        Poll::Ready(Err(Kind::Unsupported))
    }
    fn read_until(
        &self,
        cx: &mut TaskContext<'_>,
        buffer: &mut [u8],
        absolute_position: Size,
        delimiter: &[u8],
    ) -> Poll<Result<usize>> {
        read_until(buffer, delimiter, |buffer, offset| {
            self.read(cx, buffer, absolute_position + offset)
        })
    }
    fn write_pattern(
        &self,
        cx: &mut TaskContext<'_>,
        pattern: &[u8],
        count: usize,
        absolute_position: Size,
    ) -> Poll<Result<usize>> {
        write_each(core::iter::repeat_n(pattern, count), |buffer, offset| {
            self.write(cx, buffer, absolute_position + offset)
        })
    }
    fn write_vectored(
        &self,
        cx: &mut TaskContext<'_>,
        buffers: &[&[u8]],
        absolute_position: Size,
    ) -> Poll<Result<usize>> {
        write_each(buffers.iter().copied(), |buffer, offset| {
            self.write(cx, buffer, absolute_position + offset)
        })
    }
    /// Detach the current operation's registration; see `BaseOperations`.
    fn cancel_operation(&self, _operation: Operation) {}
    fn open(&self) -> Result<()> {
        Ok(())
    }
    fn close(&self) -> Result<()> {
        Ok(())
    }
    fn set_position(&self, current: Size, position: &Position) -> Result<Size> {
        seek(current, position)
    }
}

impl<T: DirectBaseOperations> BaseOperations for T {
    fn read(
        &self,
        _: &mut Context,
        cx: &mut TaskContext<'_>,
        buffer: &mut [u8],
        absolute_position: Size,
    ) -> Poll<Result<usize>> {
        DirectBaseOperations::read(self, cx, buffer, absolute_position)
    }
    fn write(
        &self,
        _: &mut Context,
        cx: &mut TaskContext<'_>,
        buffer: &[u8],
        absolute_position: Size,
    ) -> Poll<Result<usize>> {
        DirectBaseOperations::write(self, cx, buffer, absolute_position)
    }
    fn flush(&self, _: &mut Context, cx: &mut TaskContext<'_>) -> Poll<Result<()>> {
        DirectBaseOperations::flush(self, cx)
    }
    fn control(
        &self,
        _: &mut Context,
        cx: &mut TaskContext<'_>,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<Result<()>> {
        DirectBaseOperations::control(self, cx, command, input, output)
    }
    fn read_until(
        &self,
        _: &mut Context,
        cx: &mut TaskContext<'_>,
        buffer: &mut [u8],
        absolute_position: Size,
        delimiter: &[u8],
    ) -> Poll<Result<usize>> {
        DirectBaseOperations::read_until(self, cx, buffer, absolute_position, delimiter)
    }
    fn write_pattern(
        &self,
        _: &mut Context,
        cx: &mut TaskContext<'_>,
        pattern: &[u8],
        count: usize,
        absolute_position: Size,
    ) -> Poll<Result<usize>> {
        DirectBaseOperations::write_pattern(self, cx, pattern, count, absolute_position)
    }
    fn write_vectored(
        &self,
        _: &mut Context,
        cx: &mut TaskContext<'_>,
        buffers: &[&[u8]],
        absolute_position: Size,
    ) -> Poll<Result<usize>> {
        DirectBaseOperations::write_vectored(self, cx, buffers, absolute_position)
    }
    fn open(&self, _: &mut Context) -> Result<()> {
        DirectBaseOperations::open(self)
    }
    fn close(&self, _: &mut Context) -> Result<()> {
        DirectBaseOperations::close(self)
    }
    fn set_position(&self, _: &mut Context, current: Size, position: &Position) -> Result<Size> {
        DirectBaseOperations::set_position(self, current, position)
    }
    fn clone_context(&self, _: &Context) -> Result<Context> {
        Ok(Context::new_empty())
    }
    fn cancel_operation(&self, _: &mut Context, operation: Operation) {
        DirectBaseOperations::cancel_operation(self, operation)
    }
}

#[cfg(test)]
#[allow(
    clippy::disallowed_types,
    reason = "host-only unit test counts probes and cancellations"
)]
mod tests {
    use super::*;
    use Poll::{Pending, Ready};
    use core::{
        sync::atomic::{AtomicUsize, Ordering},
        task::Waker,
    };

    /// The start position of each operation.
    const START: Size = 10;
    const TEXT: &[u8] = b"ab\r\ncd";
    const FAILED: Poll<Result<usize>> = Ready(Err(Kind::InputOutput));

    /// The position, the length and the result of each expected call.
    type Steps = &'static [(Size, usize, Poll<Result<usize>>)];

    struct Script(Steps, AtomicUsize);

    impl Script {
        fn next(&self, position: Size, length: usize) -> Poll<Result<usize>> {
            let step = self.0[self.1.fetch_add(1, Ordering::Relaxed)];
            assert_eq!((position, length), (step.0, step.1));
            step.2
        }
        fn read(&self, position: Size, buffer: &mut [u8]) -> Poll<Result<usize>> {
            buffer[0] = TEXT[(position - START) as usize];
            self.next(position, buffer.len())
        }
    }

    /// A device with the default operations of [`BaseOperations`].
    struct WithContext(Script);
    /// A device with the default operations of [`DirectBaseOperations`].
    struct Direct(Script);

    impl BaseOperations for WithContext {
        fn read(
            &self,
            _: &mut Context,
            _: &mut TaskContext<'_>,
            buffer: &mut [u8],
            position: Size,
        ) -> Poll<Result<usize>> {
            self.0.read(position, buffer)
        }
        fn write(
            &self,
            _: &mut Context,
            _: &mut TaskContext<'_>,
            buffer: &[u8],
            position: Size,
        ) -> Poll<Result<usize>> {
            self.0.next(position, buffer.len())
        }
        fn clone_context(&self, _: &Context) -> Result<Context> {
            Ok(Context::new_empty())
        }
    }

    impl DirectBaseOperations for Direct {
        fn read(
            &self,
            _: &mut TaskContext<'_>,
            buffer: &mut [u8],
            position: Size,
        ) -> Poll<Result<usize>> {
            self.0.read(position, buffer)
        }
        fn write(
            &self,
            _: &mut TaskContext<'_>,
            buffer: &[u8],
            position: Size,
        ) -> Poll<Result<usize>> {
            self.0.next(position, buffer.len())
        }
    }

    /// Run `operation` on both devices. Each must make exactly the calls in `steps`.
    #[track_caller]
    fn check(
        steps: Steps,
        expected: Poll<Result<usize>>,
        operation: impl Fn(
            &dyn BaseOperations,
            &mut Context,
            &mut TaskContext<'_>,
        ) -> Poll<Result<usize>>,
    ) {
        let with_context = WithContext(Script(steps, AtomicUsize::new(0)));
        let direct = Direct(Script(steps, AtomicUsize::new(0)));
        for (device, script) in [
            (&with_context as &dyn BaseOperations, &with_context.0),
            (&direct, &direct.0),
        ] {
            let mut context = TaskContext::from_waker(Waker::noop());
            assert_eq!(
                operation(device, &mut Context::new_empty(), &mut context),
                expected
            );
            assert_eq!(script.1.load(Ordering::Relaxed), steps.len());
        }
    }

    #[test]
    fn read_until_stops_at_the_delimiter_and_keeps_partial_data() {
        const ONE: Poll<Result<usize>> = Ready(Ok(1));
        let check_read = |steps, expected, delimiter: &[u8]| {
            check(steps, expected, |device, context, cx| {
                let mut buffer = [0; 5];
                let result = device.read_until(context, cx, &mut buffer, START, delimiter);
                if let Ready(Ok(count)) = result {
                    assert_eq!(buffer[..count], TEXT[..count]);
                }
                result
            });
        };
        check_read(&[], Ready(Err(Kind::InvalidArgument)), b"");
        check_read(
            &[(10, 1, ONE), (11, 1, ONE), (12, 1, ONE), (13, 1, ONE)],
            Ready(Ok(4)),
            b"\r\n",
        );
        check_read(
            &[
                (10, 1, ONE),
                (11, 1, ONE),
                (12, 1, ONE),
                (13, 1, ONE),
                (14, 1, ONE),
            ],
            Ready(Ok(5)),
            b"?",
        );
        check_read(&[(10, 1, Pending)], Pending, b"?");
        check_read(&[(10, 1, FAILED)], FAILED, b"?");
        check_read(&[(10, 1, Ready(Ok(0)))], Ready(Ok(0)), b"?");
        for steps in [
            &[(10, 1, ONE), (11, 1, Pending)],
            &[(10, 1, ONE), (11, 1, FAILED)],
            &[(10, 1, ONE), (11, 1, Ready(Ok(0)))],
        ] {
            check_read(steps, Ready(Ok(1)), b"?");
        }
    }

    #[test]
    fn write_vectored_and_write_pattern_stop_at_a_partial_write() {
        const TWO: Poll<Result<usize>> = Ready(Ok(2));
        let cases: [(Steps, _); 6] = [
            (&[(10, 2, TWO), (12, 2, TWO)], Ready(Ok(4))),
            (&[(10, 2, Ready(Ok(1)))], Ready(Ok(1))),
            (&[(10, 2, Pending)], Pending),
            (&[(10, 2, FAILED)], FAILED),
            (&[(10, 2, TWO), (12, 2, Pending)], Ready(Ok(2))),
            (&[(10, 2, TWO), (12, 2, FAILED)], Ready(Ok(2))),
        ];
        for (steps, expected) in cases {
            check(steps, expected, |device, context, cx| {
                device.write_vectored(context, cx, &[b"ab", b"", b"cd"], START)
            });
            check(steps, expected, |device, context, cx| {
                device.write_pattern(context, cx, b"ab", 2, START)
            });
        }
        check(&[], Ready(Ok(0)), |device, context, cx| {
            device.write_pattern(context, cx, b"", 2, START)
        });
    }

    #[test]
    fn set_position_accepts_a_start_and_an_offset() {
        for (position, expected) in [
            (Position::Start(3), Ok(3)),
            (Position::Current(-4), Ok(6)),
            (Position::End(0), Err(Kind::Unsupported)),
        ] {
            check(&[], Ready(Ok(0)), |device, context, _| {
                assert_eq!(device.set_position(context, START, &position), expected);
                Ready(Ok(0))
            });
        }
    }
}
