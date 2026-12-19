//! Generic character-device wrapper around a peripheral handle.

use core::task::Poll;
use portable_atomic::{AtomicBool, AtomicU8, Ordering};

use alloc::boxed::Box;
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex};
use file_system::{
    BaseOperations, CharacterDevice, Context, ControlCommandIdentifier, MountOperations,
    ReadyEvents, Size, ready,
};
use io_error::{Kind, Result};
use shared::AnyByLayout;

/// Class-specific handle wrapped by [`PeripheralDevice`].
///
/// Every method is a single synchronous attempt. It must return promptly
/// without waiting for hardware, because it runs on the executor. A peripheral
/// that would have to wait returns `Kind::WouldBlock` (for example when a
/// UART reports `WouldBlock`), and the caller decides whether to retry. Callers
/// do not retain buffers past the call.
///
/// `control` forwards command identifiers that the class defined itself. The
/// base never interprets them.
pub trait PeripheralHandle: Send {
    /// Set to true when `readiness` provides a precise probe.
    const HAS_READINESS: bool = false;

    /// A successful control can change the set of ready events.
    fn changes_readiness(_command: ControlCommandIdentifier) -> bool {
        false
    }

    /// Only handles with per-opening resources need the lock on close.
    const HAS_SESSION_CLEANUP: bool = false;

    fn end_session(&mut self) {}

    /// Clears session state when a new exclusive opening starts.
    fn start_session(&mut self) -> Result<()> {
        Ok(())
    }

    /// Read available bytes into `buffer`. `Ok(0)` means end of stream.
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize>;

    /// Write bytes from `buffer` and return the number accepted.
    fn write(&mut self, buffer: &[u8]) -> Result<usize>;

    /// Push queued output without waiting for the device to drain, if supported.
    fn flush(&mut self) -> Result<()> {
        Ok(())
    }

    /// Probe readiness without consuming data. The handle must notify the VFS
    /// after changes that can make events ready.
    fn readiness(&self, _interests: ReadyEvents) -> ReadyEvents {
        ReadyEvents::empty()
    }

    /// Class-defined control. The default rejects every command.
    fn control(
        &mut self,
        _command: ControlCommandIdentifier,
        _input: &AnyByLayout,
        _output: &mut AnyByLayout,
    ) -> Result<()> {
        Err(Kind::Unsupported)
    }
}

/// Marker stored in an opening's `Context`. Only the context that acquired the
/// device carries it, so closing a cloned context cannot release the device.
struct Opening;

const CLOSED: u8 = 0;
const OPEN: u8 = 1;
const CLOSING: u8 = 2;

/// Character device exposing a [`PeripheralHandle`] through the VFS polling contract.
///
/// Opening is exclusive: while one opening is held, another `open` returns
/// `Kind::ResourceBusy`. The exclusivity is released by `close` on the
/// opening's own context. A context created by `clone_context` does not own
/// the device. Read, write, flush and control never return `Pending`; they run
/// once through `ready` and return `WouldBlock` if the handle is in use.
/// Reads and writes ignore the absolute position because the device is a stream.
pub struct PeripheralDevice<H> {
    session: AtomicU8,
    readiness_retry: AtomicBool,
    handle: Mutex<CriticalSectionRawMutex, H>,
}

impl<H: PeripheralHandle> PeripheralDevice<H> {
    pub const fn new(handle: H) -> Self {
        Self {
            session: AtomicU8::new(CLOSED),
            readiness_retry: AtomicBool::new(false),
            handle: Mutex::new(handle),
        }
    }

    /// Runs `operation` on the handle once, without waiting for the lock.
    fn with_handle<R>(&self, operation: impl FnOnce(&mut H) -> Result<R>) -> Result<R> {
        let mut handle = self.handle.try_lock().map_err(|_| Kind::WouldBlock)?;
        let result = operation(&mut handle);
        drop(handle);
        if H::HAS_SESSION_CLEANUP && self.session.load(Ordering::Acquire) == CLOSING {
            self.finish_close();
        }
        self.notify_retry();
        result
    }

    // Close can race a readiness probe. The last lock holder completes cleanup
    // before another opening can acquire the session.
    fn finish_close(&self) {
        while let Ok(mut handle) = self.handle.try_lock() {
            if self.session.load(Ordering::Acquire) == CLOSING {
                handle.end_session();
                self.session.store(CLOSED, Ordering::Release);
            }
            drop(handle);
            self.notify_retry();
            // A delayed cleanup attempt can overlap a later session's close.
            if self.session.load(Ordering::Acquire) != CLOSING {
                break;
            }
        }
    }

    fn notify_retry(&self) {
        if H::HAS_READINESS && self.readiness_retry.swap(false, Ordering::AcqRel) {
            file_system::readiness::notify_readiness();
        }
    }
}

impl<H: PeripheralHandle> BaseOperations for PeripheralDevice<H> {
    fn open(&self, context: &mut Context) -> Result<()> {
        self.session
            .compare_exchange(CLOSED, OPEN, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| Kind::ResourceBusy)?;
        if let Err(error) = self.with_handle(H::start_session) {
            self.session.store(CLOSED, Ordering::Release);
            return Err(error);
        }
        context.set_private_data(Box::new(Opening));
        Ok(())
    }

    fn close(&self, context: &mut Context) -> Result<()> {
        if context.take_private_data_of_type::<Opening>().is_some() {
            if H::HAS_SESSION_CLEANUP {
                self.session.store(CLOSING, Ordering::Release);
                self.finish_close();
            } else {
                self.session.store(CLOSED, Ordering::Release);
            }
        }
        Ok(())
    }

    fn read(
        &self,
        _: &mut Context,
        _cx: &mut core::task::Context<'_>,
        buffer: &mut [u8],
        _absolute_position: Size,
    ) -> Poll<Result<usize>> {
        ready(|| self.with_handle(|handle| handle.read(buffer)))
    }

    fn write(
        &self,
        _: &mut Context,
        _cx: &mut core::task::Context<'_>,
        buffer: &[u8],
        _absolute_position: Size,
    ) -> Poll<Result<usize>> {
        ready(|| self.with_handle(|handle| handle.write(buffer)))
    }

    fn flush(&self, _: &mut Context, _cx: &mut core::task::Context<'_>) -> Poll<Result<()>> {
        ready(|| self.with_handle(|handle| handle.flush()))
    }

    fn control(
        &self,
        _: &mut Context,
        _cx: &mut core::task::Context<'_>,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<Result<()>> {
        ready(|| {
            let result = self.with_handle(|handle| handle.control(command, input, output));
            if result.is_ok() && H::changes_readiness(command) {
                file_system::readiness::notify_readiness();
            }
            result
        })
    }

    fn clone_context(&self, _: &Context) -> Result<Context> {
        Ok(Context::new_empty())
    }
}

impl<H: PeripheralHandle> MountOperations for PeripheralDevice<H> {}

impl<H: PeripheralHandle> CharacterDevice for PeripheralDevice<H> {
    fn readiness(&self, interests: ReadyEvents) -> Result<Option<ReadyEvents>> {
        if !H::HAS_READINESS {
            return Ok(None);
        }
        let probe = |handle: &mut H| Ok(Some(handle.readiness(interests)));
        match self.with_handle(probe) {
            Err(Kind::WouldBlock) => {
                self.readiness_retry.store(true, Ordering::Release);
                // Probe again in case the handle was released before the request.
                match self.with_handle(probe) {
                    Err(Kind::WouldBlock) => Ok(Some(ReadyEvents::empty())),
                    result => result,
                }
            }
            result => result,
        }
    }
}

#[cfg(test)]
#[allow(
    clippy::disallowed_types,
    reason = "host-only unit tests serialize the process-wide readiness hub with std::sync::Mutex"
)]
mod tests {
    extern crate std;

    use super::*;
    use core::task::Waker;
    use std::sync::{Arc, Mutex};

    /// The readiness hub is process-wide, so tests that register waiters or
    /// trigger notifications must not run at the same time.
    static READINESS_HUB_LOCK: Mutex<()> = Mutex::new(());

    #[derive(Default)]
    struct WakeCount(core::sync::atomic::AtomicUsize);

    impl std::task::Wake for WakeCount {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        }
    }

    #[derive(Default)]
    struct Sink {
        written: usize,
    }

    impl PeripheralHandle for Sink {
        fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
            buffer.fill(0);
            Ok(buffer.len())
        }

        fn write(&mut self, buffer: &[u8]) -> Result<usize> {
            self.written += buffer.len();
            Ok(buffer.len())
        }
    }

    #[test]
    fn open_is_exclusive_and_only_the_owning_context_releases_it() {
        let device = PeripheralDevice::new(Sink::default());
        let mut owner = Context::new_empty();
        let mut clone = device.clone_context(&owner).unwrap();

        device.open(&mut owner).unwrap();
        assert_eq!(
            device.open(&mut Context::new_empty()),
            Err(Kind::ResourceBusy)
        );

        // Closing a context that does not own the opening keeps the device held.
        device.close(&mut clone).unwrap();
        assert_eq!(
            device.open(&mut Context::new_empty()),
            Err(Kind::ResourceBusy)
        );

        device.close(&mut owner).unwrap();
        device.open(&mut Context::new_empty()).unwrap();
    }

    #[test]
    fn close_during_a_probe_defers_cleanup_until_unlock() {
        struct Session(bool);
        impl PeripheralHandle for Session {
            const HAS_SESSION_CLEANUP: bool = true;
            fn end_session(&mut self) {
                self.0 = true;
            }
            fn read(&mut self, _: &mut [u8]) -> Result<usize> {
                Ok(0)
            }
            fn write(&mut self, _: &[u8]) -> Result<usize> {
                Ok(0)
            }
        }
        let device = PeripheralDevice::new(Session(false));
        let mut owner = Context::new_empty();
        device.open(&mut owner).unwrap();
        device
            .with_handle(|handle| {
                device.close(&mut owner)?;
                assert!(!handle.0);
                assert_eq!(device.open(&mut owner), Err(Kind::ResourceBusy));
                Ok(())
            })
            .unwrap();
        assert!(device.with_handle(|handle| Ok(handle.0)).unwrap());
        device.open(&mut owner).unwrap();
        // The session handle still answers reads and writes after reopening.
        let mut cx = core::task::Context::from_waker(Waker::noop());
        let mut buffer = [0u8; 2];
        assert_eq!(
            device.read(&mut owner, &mut cx, &mut buffer, 0),
            Poll::Ready(Ok(0))
        );
        assert_eq!(
            device.write(&mut owner, &mut cx, &[7], 0),
            Poll::Ready(Ok(0))
        );
    }

    #[test]
    fn readiness_requests_retry_when_the_handle_is_busy() {
        let _hub = READINESS_HUB_LOCK.lock().unwrap();
        struct ReadySink;

        impl PeripheralHandle for ReadySink {
            const HAS_READINESS: bool = true;

            fn read(&mut self, _: &mut [u8]) -> Result<usize> {
                Err(Kind::Unsupported)
            }

            fn write(&mut self, buffer: &[u8]) -> Result<usize> {
                Ok(buffer.len())
            }

            fn readiness(&self, interests: ReadyEvents) -> ReadyEvents {
                ReadyEvents::WRITE & interests
            }
        }

        let device = PeripheralDevice::new(ReadySink);
        device
            .with_handle(|_| {
                assert_eq!(
                    device.readiness(ReadyEvents::WRITE),
                    Ok(Some(ReadyEvents::empty()))
                );
                assert!(device.readiness_retry.load(Ordering::Acquire));
                Ok(())
            })
            .unwrap();
        assert!(!device.readiness_retry.load(Ordering::Acquire));
        assert_eq!(
            device.readiness(ReadyEvents::WRITE),
            Ok(Some(ReadyEvents::WRITE))
        );
    }

    #[test]
    fn read_and_write_run_once_and_never_pend() {
        let device = PeripheralDevice::new(Sink::default());
        let mut context = Context::new_empty();
        let mut cx = core::task::Context::from_waker(Waker::noop());
        let mut buffer = [1u8; 3];

        assert_eq!(
            device.read(&mut context, &mut cx, &mut buffer, 0),
            Poll::Ready(Ok(3))
        );
        assert_eq!(buffer, [0; 3]);
        assert_eq!(
            device.write(&mut context, &mut cx, b"abcd", 0),
            Poll::Ready(Ok(4))
        );
        assert_eq!(device.with_handle(|handle| Ok(handle.written)), Ok(4));
    }

    #[test]
    fn open_reports_a_failed_start_session_and_stays_closed() {
        struct Failing;

        impl PeripheralHandle for Failing {
            fn start_session(&mut self) -> Result<()> {
                Err(Kind::InputOutput)
            }

            fn read(&mut self, _: &mut [u8]) -> Result<usize> {
                Ok(0)
            }

            fn write(&mut self, buffer: &[u8]) -> Result<usize> {
                Ok(buffer.len())
            }
        }

        let device = PeripheralDevice::new(Failing);
        assert_eq!(device.open(&mut Context::new_empty()), Err(Kind::InputOutput));
        // The failed opening left the session closed, not busy: the next
        // opening reaches start_session again instead of returning ResourceBusy.
        assert_eq!(device.open(&mut Context::new_empty()), Err(Kind::InputOutput));
        // The handle still answers reads and writes without a session.
        let mut context = Context::new_empty();
        let mut cx = core::task::Context::from_waker(Waker::noop());
        let mut buffer = [0u8; 2];
        assert_eq!(
            device.read(&mut context, &mut cx, &mut buffer, 0),
            Poll::Ready(Ok(0))
        );
        assert_eq!(
            device.write(&mut context, &mut cx, &[1], 0),
            Poll::Ready(Ok(1))
        );
    }

    #[test]
    fn close_runs_the_default_session_cleanup_and_releases_the_device() {
        struct Plain;

        impl PeripheralHandle for Plain {
            const HAS_SESSION_CLEANUP: bool = true;

            fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
                buffer.fill(1);
                Ok(buffer.len())
            }

            fn write(&mut self, buffer: &[u8]) -> Result<usize> {
                Ok(buffer.len())
            }
        }

        let device = PeripheralDevice::new(Plain);
        let mut owner = Context::new_empty();
        device.open(&mut owner).unwrap();
        // The default end_session needs no override: close completes the
        // cleanup itself and another opening can acquire the device.
        device.close(&mut owner).unwrap();
        device.open(&mut owner).unwrap();
        let mut cx = core::task::Context::from_waker(Waker::noop());
        let mut buffer = [0u8; 2];
        assert_eq!(
            device.read(&mut owner, &mut cx, &mut buffer, 0),
            Poll::Ready(Ok(2))
        );
        assert_eq!(buffer, [1; 2]);
        assert_eq!(
            device.write(&mut owner, &mut cx, &[3, 4], 0),
            Poll::Ready(Ok(2))
        );
    }

    const NOTIFYING_COMMAND: ControlCommandIdentifier =
        ControlCommandIdentifier::new_write::<u8, u8>(b't', 0x07);
    const REJECTED_COMMAND: ControlCommandIdentifier =
        ControlCommandIdentifier::new_write::<u8, u8>(b't', 0x08);

    struct Notifying {
        accepted: u8,
    }

    impl PeripheralHandle for Notifying {
        const HAS_READINESS: bool = true;

        fn changes_readiness(command: ControlCommandIdentifier) -> bool {
            command == NOTIFYING_COMMAND
        }

        fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
            buffer.fill(0);
            Ok(buffer.len())
        }

        fn write(&mut self, buffer: &[u8]) -> Result<usize> {
            Ok(buffer.len())
        }

        fn control(
            &mut self,
            command: ControlCommandIdentifier,
            _input: &AnyByLayout,
            _output: &mut AnyByLayout,
        ) -> Result<()> {
            if command == NOTIFYING_COMMAND {
                self.accepted += 1;
                Ok(())
            } else {
                Err(Kind::Unsupported)
            }
        }
    }

    #[test]
    fn a_successful_control_that_changes_readiness_wakes_waiters() {
        let _hub = READINESS_HUB_LOCK.lock().unwrap();
        let device = PeripheralDevice::new(Notifying { accepted: 0 });
        let mut context = Context::new_empty();
        let mut cx = core::task::Context::from_waker(Waker::noop());
        let count = Arc::new(WakeCount::default());
        let waker = Waker::from(count.clone());
        let waiter = core::pin::pin!(file_system::readiness::ReadinessWaiter::default());
        waiter.as_ref().register(&waker).unwrap();

        let input = 1u8;
        let mut output = 0u8;
        assert_eq!(
            device.control(
                &mut context,
                &mut cx,
                NOTIFYING_COMMAND,
                AnyByLayout::from(&input),
                AnyByLayout::from_mutable(&mut output)
            ),
            Poll::Ready(Ok(()))
        );
        assert_eq!(count.0.load(core::sync::atomic::Ordering::Relaxed), 1);
        assert_eq!(device.with_handle(|handle| Ok(handle.accepted)), Ok(1));

        // A rejected control does not notify, even on the same handle.
        assert_eq!(
            device.control(
                &mut context,
                &mut cx,
                REJECTED_COMMAND,
                AnyByLayout::from(&input),
                AnyByLayout::from_mutable(&mut output)
            ),
            Poll::Ready(Err(Kind::Unsupported))
        );
        assert_eq!(count.0.load(core::sync::atomic::Ordering::Relaxed), 1);
        assert_eq!(device.with_handle(|handle| Ok(handle.accepted)), Ok(1));

        // Reads and writes on the same handle still run once.
        let mut buffer = [0u8; 2];
        assert_eq!(
            device.read(&mut context, &mut cx, &mut buffer, 0),
            Poll::Ready(Ok(2))
        );
        assert_eq!(buffer, [0; 2]);
        assert_eq!(
            device.write(&mut context, &mut cx, &[9, 8], 0),
            Poll::Ready(Ok(2))
        );
    }
}
