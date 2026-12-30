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
mod tests {
    use super::*;
    use crate::{DummyFileSystem, MemoryDevice};

    #[test]
    fn set_position_accepts_a_start_and_an_offset() {
        // Both use the default operation of their trait.
        let memory = MemoryDevice::<512>::from_vec(alloc::vec![0; 512]);
        let devices: [&dyn BaseOperations; 2] = [&DummyFileSystem, &memory];
        for device in devices {
            for (position, expected) in [
                (Position::Start(3), Ok(3)),
                (Position::Current(-4), Ok(6)),
                (Position::End(0), Err(Kind::Unsupported)),
            ] {
                let mut context = Context::new_empty();
                assert_eq!(device.set_position(&mut context, 10, &position), expected);
            }
        }
    }
}
