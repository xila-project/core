//! Single-attempt adapters for synchronous C and operating system boundaries.
//!
//! The adapters are not methods of the operation traits. A method of an
//! object-safe trait is compiled for each implementation, because each virtual
//! table refers to it. The adapters are the same for each device, so a blanket
//! implementation compiles them only for the types that a caller uses, which
//! are mostly trait objects.
use super::{BaseOperations, DirectBaseOperations, polling::Operation};
use crate::{Context, ControlCommandIdentifier, Size};
use core::task::{Context as TaskContext, Poll, Waker};
use io_error::{Kind, Result};
use shared::AnyByLayout;

static PROBE_WAKER: &Waker = Waker::noop();

/// Returns whether a synchronous file adapter is probing this operation once.
pub fn is_synchronous_probe(context: &TaskContext<'_>) -> bool {
    core::ptr::eq(context.waker(), PROBE_WAKER)
}

fn immediate<T>(result: Poll<Result<T>>) -> Result<T> {
    match result {
        Poll::Ready(result) => result,
        // A synchronous adapter probes once: pending means "not ready now".
        Poll::Pending => Err(Kind::WouldBlock),
    }
}

/// Synchronous adapters of [`BaseOperations`].
///
/// Each method makes one attempt. It cancels the registration and returns
/// [`Kind::WouldBlock`] when the operation is pending. It never retries.
pub trait SynchronousOperations: BaseOperations {
    fn read_sync(
        &self,
        context: &mut Context,
        buffer: &mut [u8],
        absolute_position: Size,
    ) -> Result<usize>;
    fn write_sync(
        &self,
        context: &mut Context,
        buffer: &[u8],
        absolute_position: Size,
    ) -> Result<usize>;
    fn flush_sync(&self, context: &mut Context) -> Result<()>;
    fn control_sync(
        &self,
        context: &mut Context,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Result<()>;
    fn read_until_sync(
        &self,
        context: &mut Context,
        buffer: &mut [u8],
        absolute_position: Size,
        delimiter: &[u8],
    ) -> Result<usize>;
    fn write_pattern_sync(
        &self,
        context: &mut Context,
        pattern: &[u8],
        count: usize,
        absolute_position: Size,
    ) -> Result<usize>;
    fn write_vectored_sync(
        &self,
        context: &mut Context,
        buffers: &[&[u8]],
        absolute_position: Size,
    ) -> Result<usize>;
}

impl<T: BaseOperations + ?Sized> SynchronousOperations for T {
    fn read_sync(
        &self,
        context: &mut Context,
        buffer: &mut [u8],
        absolute_position: Size,
    ) -> Result<usize> {
        let mut cx = TaskContext::from_waker(PROBE_WAKER);
        let result = self.read(context, &mut cx, buffer, absolute_position);
        self.cancel_operation(context, Operation::Read);
        immediate(result)
    }
    fn write_sync(
        &self,
        context: &mut Context,
        buffer: &[u8],
        absolute_position: Size,
    ) -> Result<usize> {
        let mut cx = TaskContext::from_waker(PROBE_WAKER);
        let result = self.write(context, &mut cx, buffer, absolute_position);
        self.cancel_operation(context, Operation::Write);
        immediate(result)
    }
    fn flush_sync(&self, context: &mut Context) -> Result<()> {
        let mut cx = TaskContext::from_waker(PROBE_WAKER);
        let result = self.flush(context, &mut cx);
        self.cancel_operation(context, Operation::Flush);
        immediate(result)
    }
    fn control_sync(
        &self,
        context: &mut Context,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Result<()> {
        let mut cx = TaskContext::from_waker(PROBE_WAKER);
        let result = self.control(context, &mut cx, command, input, output);
        self.cancel_operation(context, Operation::Control);
        immediate(result)
    }
    fn read_until_sync(
        &self,
        context: &mut Context,
        buffer: &mut [u8],
        absolute_position: Size,
        delimiter: &[u8],
    ) -> Result<usize> {
        let mut cx = TaskContext::from_waker(PROBE_WAKER);
        let result = self.read_until(context, &mut cx, buffer, absolute_position, delimiter);
        self.cancel_operation(context, Operation::Read);
        immediate(result)
    }
    fn write_pattern_sync(
        &self,
        context: &mut Context,
        pattern: &[u8],
        count: usize,
        absolute_position: Size,
    ) -> Result<usize> {
        let mut cx = TaskContext::from_waker(PROBE_WAKER);
        let result = self.write_pattern(context, &mut cx, pattern, count, absolute_position);
        self.cancel_operation(context, Operation::Write);
        immediate(result)
    }
    fn write_vectored_sync(
        &self,
        context: &mut Context,
        buffers: &[&[u8]],
        absolute_position: Size,
    ) -> Result<usize> {
        let mut cx = TaskContext::from_waker(PROBE_WAKER);
        let result = self.write_vectored(context, &mut cx, buffers, absolute_position);
        self.cancel_operation(context, Operation::Write);
        immediate(result)
    }
}

/// Synchronous adapters of [`DirectBaseOperations`]; see [`SynchronousOperations`].
pub trait DirectSynchronousOperations: DirectBaseOperations {
    fn read_sync(&self, buffer: &mut [u8], absolute_position: Size) -> Result<usize>;
    fn write_sync(&self, buffer: &[u8], absolute_position: Size) -> Result<usize>;
    fn flush_sync(&self) -> Result<()>;
    fn control_sync(
        &self,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Result<()>;
    fn read_until_sync(
        &self,
        buffer: &mut [u8],
        absolute_position: Size,
        delimiter: &[u8],
    ) -> Result<usize>;
    fn write_pattern_sync(
        &self,
        pattern: &[u8],
        count: usize,
        absolute_position: Size,
    ) -> Result<usize>;
    fn write_vectored_sync(&self, buffers: &[&[u8]], absolute_position: Size) -> Result<usize>;
}

impl<T: DirectBaseOperations + ?Sized> DirectSynchronousOperations for T {
    fn read_sync(&self, buffer: &mut [u8], absolute_position: Size) -> Result<usize> {
        let mut cx = TaskContext::from_waker(PROBE_WAKER);
        let result = self.read(&mut cx, buffer, absolute_position);
        self.cancel_operation(Operation::Read);
        immediate(result)
    }
    fn write_sync(&self, buffer: &[u8], absolute_position: Size) -> Result<usize> {
        let mut cx = TaskContext::from_waker(PROBE_WAKER);
        let result = self.write(&mut cx, buffer, absolute_position);
        self.cancel_operation(Operation::Write);
        immediate(result)
    }
    fn flush_sync(&self) -> Result<()> {
        let mut cx = TaskContext::from_waker(PROBE_WAKER);
        let result = self.flush(&mut cx);
        self.cancel_operation(Operation::Flush);
        immediate(result)
    }
    fn control_sync(
        &self,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Result<()> {
        let mut cx = TaskContext::from_waker(PROBE_WAKER);
        let result = self.control(&mut cx, command, input, output);
        self.cancel_operation(Operation::Control);
        immediate(result)
    }
    fn read_until_sync(
        &self,
        buffer: &mut [u8],
        absolute_position: Size,
        delimiter: &[u8],
    ) -> Result<usize> {
        let mut cx = TaskContext::from_waker(PROBE_WAKER);
        let result = self.read_until(&mut cx, buffer, absolute_position, delimiter);
        self.cancel_operation(Operation::Read);
        immediate(result)
    }
    fn write_pattern_sync(
        &self,
        pattern: &[u8],
        count: usize,
        absolute_position: Size,
    ) -> Result<usize> {
        let mut cx = TaskContext::from_waker(PROBE_WAKER);
        let result = self.write_pattern(&mut cx, pattern, count, absolute_position);
        self.cancel_operation(Operation::Write);
        immediate(result)
    }
    fn write_vectored_sync(&self, buffers: &[&[u8]], absolute_position: Size) -> Result<usize> {
        let mut cx = TaskContext::from_waker(PROBE_WAKER);
        let result = self.write_vectored(&mut cx, buffers, absolute_position);
        self.cancel_operation(Operation::Write);
        immediate(result)
    }
}

#[cfg(test)]
#[allow(
    clippy::disallowed_types,
    reason = "host-only unit test counts probes and cancellations"
)]
mod tests {
    use super::*;
    use core::sync::atomic::{AtomicUsize, Ordering};

    /// Device that records whether each call ran with the probe waker or a
    /// task waker, and how many cancellations it saw.
    #[derive(Default)]
    struct Probe {
        probes: AtomicUsize,
        tasks: AtomicUsize,
        cancellations: AtomicUsize,
    }

    impl Probe {
        fn observe(&self, cx: &TaskContext<'_>) {
            if is_synchronous_probe(cx) {
                self.probes.fetch_add(1, Ordering::SeqCst);
            } else {
                self.tasks.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    impl DirectBaseOperations for Probe {
        fn read(
            &self,
            cx: &mut TaskContext<'_>,
            buffer: &mut [u8],
            _: Size,
        ) -> Poll<Result<usize>> {
            self.observe(cx);
            if let Some(slot) = buffer.first_mut() {
                *slot = b'\n';
            }
            Poll::Ready(Ok(buffer.len().min(1)))
        }
        fn write(&self, cx: &mut TaskContext<'_>, buffer: &[u8], _: Size) -> Poll<Result<usize>> {
            self.observe(cx);
            Poll::Ready(Ok(buffer.len()))
        }
        fn cancel_operation(&self, _: Operation) {
            self.cancellations.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn only_the_adapter_context_uses_the_probe_waker() {
        let probe_context = TaskContext::from_waker(PROBE_WAKER);
        assert!(is_synchronous_probe(&probe_context));

        let waker = PROBE_WAKER.clone();
        let mut task_context = TaskContext::from_waker(&waker);
        assert!(!is_synchronous_probe(&task_context));

        let device = Probe::default();
        assert_eq!(
            DirectBaseOperations::read(&device, &mut task_context, &mut [], 0),
            Poll::Ready(Ok(0))
        );
        assert_eq!(device.tasks.load(Ordering::SeqCst), 1);
        assert_eq!(device.probes.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn sync_adapters_probe_once_and_cancel_on_both_traits() {
        let device = Probe::default();
        let mut context = Context::new_empty();
        let mut buffer = [0u8; 4];
        let command = ControlCommandIdentifier::new_read::<usize, usize>(b'P', 1);
        let input = 0usize;
        let mut output = 0usize;

        assert_eq!(
            SynchronousOperations::read_sync(&device, &mut context, &mut buffer, 0),
            Ok(1)
        );
        assert_eq!(
            SynchronousOperations::write_sync(&device, &mut context, b"xy", 0),
            Ok(2)
        );
        assert_eq!(
            SynchronousOperations::flush_sync(&device, &mut context),
            Ok(())
        );
        assert_eq!(
            SynchronousOperations::control_sync(
                &device,
                &mut context,
                command,
                AnyByLayout::from(&input),
                AnyByLayout::from_mutable(&mut output),
            ),
            Err(Kind::Unsupported)
        );
        assert_eq!(
            SynchronousOperations::read_until_sync(&device, &mut context, &mut buffer, 0, b"\n"),
            Ok(1)
        );
        assert_eq!(
            SynchronousOperations::write_pattern_sync(&device, &mut context, b"ab", 2, 0),
            Ok(4)
        );
        assert_eq!(
            SynchronousOperations::write_vectored_sync(&device, &mut context, &[b"xy", b"z"], 0),
            Ok(3)
        );

        assert_eq!(
            DirectSynchronousOperations::read_sync(&device, &mut buffer, 0),
            Ok(1)
        );
        assert_eq!(
            DirectSynchronousOperations::write_sync(&device, b"xy", 0),
            Ok(2)
        );
        assert_eq!(DirectSynchronousOperations::flush_sync(&device), Ok(()));
        assert_eq!(
            DirectSynchronousOperations::control_sync(
                &device,
                command,
                AnyByLayout::from(&input),
                AnyByLayout::from_mutable(&mut output),
            ),
            Err(Kind::Unsupported)
        );
        assert_eq!(
            DirectSynchronousOperations::read_until_sync(&device, &mut buffer, 0, b"\n"),
            Ok(1)
        );
        assert_eq!(
            DirectSynchronousOperations::write_pattern_sync(&device, b"ab", 2, 0),
            Ok(4)
        );
        assert_eq!(
            DirectSynchronousOperations::write_vectored_sync(&device, &[b"xy", b"z"], 0),
            Ok(3)
        );

        // No call used a task waker, and each of the 14 adapter calls cancelled once.
        // The probe total is also 14 by coincidence: `flush` and `control` record no
        // probe, and some adapters poll the device more than once.
        assert_eq!(device.probes.load(Ordering::SeqCst), 14);
        assert_eq!(device.tasks.load(Ordering::SeqCst), 0);
        assert_eq!(device.cancellations.load(Ordering::SeqCst), 14);
    }
}
