//! Generic character-device wrapper around a peripheral handle.

use core::task::{Context as TaskContext, Poll, Waker};
use portable_atomic::{AtomicBool, AtomicUsize, Ordering};

use alloc::boxed::Box;
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex};
use file_system::{
    BaseOperations, CharacterDevice, Context, ControlCommandIdentifier, MountOperations, Operation,
    ReadyEvents, Size, readiness::ReadinessWaiter, ready,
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

    /// Clears session state when a new exclusive opening starts.
    fn start_session(&mut self) -> Result<()> {
        Ok(())
    }

    /// Whether the handle has session state that [`Self::end_session`] releases.
    /// Handles without it do not pay for the call.
    const HAS_SESSION_END: bool = false;

    /// Releases session state after the last descriptor of the opening closes.
    /// The device can call it later, after the operation that holds the handle
    /// releases it.
    fn end_session(&mut self) {}

    /// Set to true when a [`Self::read`] that returns `Kind::WouldBlock` waits:
    /// the handle then calls `notify_readiness` after the change that ends the
    /// wait. Without it, the caller receives the error.
    const READ_WAITS: bool = false;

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
    fn readiness(&mut self, _interests: ReadyEvents) -> ReadyEvents {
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

/// Stored in the `Context` of each descriptor of an opening: the one that
/// acquired the device and its duplicates.
#[derive(Default)]
struct Opening {
    /// Registration of the waiting read of this descriptor in the readiness hub.
    waiter: Option<core::pin::Pin<Box<ReadinessWaiter>>>,
}

/// The contexts that share an opening. It does not depend on the handle type, so
/// that its code exists once in the firmware.
struct Holders {
    /// Number of contexts that share the opening, `0` when the device is free.
    count: AtomicUsize,
    /// Set by the last close until `end_session` has run.
    ending: AtomicBool,
}

impl Holders {
    /// Value of `count` while the last close requests the end of the session.
    const ENDING: usize = usize::MAX;

    /// Gives a duplicate of `context` a share of its opening.
    fn join(&self, context: &Context) -> Context {
        if context.get_private_data_of_type::<Opening>().is_none() {
            return Context::new_empty();
        }
        self.count.fetch_add(1, Ordering::AcqRel);
        Context::new(Some(Opening::default()))
    }

    /// Removes `context` from the opening. Returns `true` when it was the last
    /// one: the device is then free and the session must end.
    fn leave(&self, context: &mut Context) -> bool {
        if context.take_private_data_of_type::<Opening>().is_none() {
            return false;
        }
        let previous = self
            .count
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                Some(if count == 1 { Self::ENDING } else { count - 1 })
            });
        if previous != Ok(1) {
            return false;
        }
        // Publish the request before the device is free, so that it runs
        // before the next session starts.
        self.ending.store(true, Ordering::Release);
        self.count.store(0, Ordering::Release);
        true
    }
}

/// Registers the waiting read of the descriptor of `context`.
fn register(context: &mut Context, waker: &Waker) -> Result<()> {
    context
        .get_private_data_mutable_of_type::<Opening>()
        .ok_or(Kind::InvalidArgument)?
        .waiter
        .get_or_insert_with(|| Box::pin(ReadinessWaiter::default()))
        .as_ref()
        .register(waker)
}

/// Character device exposing a [`PeripheralHandle`] through the VFS polling contract.
///
/// Opening is exclusive: while one opening is held, another `open` returns
/// `Kind::ResourceBusy`. A context created by `clone_context` shares the
/// opening. The `close` of the last context of the opening ends the session and
/// frees the device. Write, flush and control never return `Pending`; they run
/// once through `ready` and return `WouldBlock` if the handle is in use. Read
/// returns `Pending` only for a handle with `READ_WAITS`. Each descriptor then
/// has its own registration, which `cancel_operation` removes.
/// Reads and writes ignore the absolute position because the device is a stream.
pub struct PeripheralDevice<H> {
    holders: Holders,
    readiness_retry: AtomicBool,
    handle: Mutex<CriticalSectionRawMutex, H>,
}

impl<H: PeripheralHandle> PeripheralDevice<H> {
    pub const fn new(handle: H) -> Self {
        Self {
            holders: Holders {
                count: AtomicUsize::new(0),
                ending: AtomicBool::new(false),
            },
            readiness_retry: AtomicBool::new(false),
            handle: Mutex::new(handle),
        }
    }

    /// Runs `operation` on the handle once, without waiting for the lock.
    fn with_handle<R>(&self, operation: impl FnOnce(&mut H) -> Result<R>) -> Result<R> {
        let mut handle = self.handle.try_lock().map_err(|_| Kind::WouldBlock)?;
        self.end_pending_session(&mut handle);
        let result = operation(&mut handle);
        drop(handle);
        self.finish_session();
        self.notify_retry();
        result
    }

    /// Wakes the readiness probes that found the handle busy.
    fn notify_retry(&self) {
        if H::HAS_READINESS && self.readiness_retry.swap(false, Ordering::AcqRel) {
            file_system::readiness::notify_readiness();
        }
    }

    fn end_pending_session(&self, handle: &mut H) {
        if H::HAS_SESSION_END && self.holders.ending.swap(false, Ordering::AcqRel) {
            handle.end_session();
        }
    }

    /// Ends the session that a last close requested. When another operation
    /// holds the handle, that operation calls this after it releases the handle.
    fn finish_session(&self) {
        while H::HAS_SESSION_END && self.holders.ending.load(Ordering::Acquire) {
            let Ok(mut handle) = self.handle.try_lock() else {
                return;
            };
            self.end_pending_session(&mut handle);
            drop(handle);
            self.notify_retry();
        }
    }
}

impl<H: PeripheralHandle> BaseOperations for PeripheralDevice<H> {
    fn open(&self, context: &mut Context) -> Result<()> {
        self.holders
            .count
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| Kind::ResourceBusy)?;
        if let Err(error) = self.with_handle(H::start_session) {
            self.holders.count.store(0, Ordering::Release);
            return Err(error);
        }
        context.set_private_data(Box::default() as Box<Opening>);
        Ok(())
    }

    fn close(&self, context: &mut Context) -> Result<()> {
        if self.holders.leave(context) {
            self.finish_session();
        }
        Ok(())
    }

    fn read(
        &self,
        context: &mut Context,
        cx: &mut TaskContext<'_>,
        buffer: &mut [u8],
        _absolute_position: Size,
    ) -> Poll<Result<usize>> {
        let mut registered = false;
        loop {
            match self.with_handle(|handle| Ok(handle.read(buffer))) {
                Ok(Err(Kind::WouldBlock)) if H::READ_WAITS => {
                    if registered {
                        return Poll::Pending;
                    }
                    // Register, then probe again, so that no change is lost.
                    if let Err(error) = register(context, cx.waker()) {
                        return Poll::Ready(Err(error));
                    }
                    registered = true;
                }
                // A read that waits must not fail on a short contention of the
                // handle. It tries again.
                Err(Kind::WouldBlock) if H::READ_WAITS => {
                    cx.waker().wake_by_ref();
                    return Poll::Pending;
                }
                Ok(result) => return Poll::Ready(result),
                Err(error) => return Poll::Ready(Err(error)),
            }
        }
    }

    fn cancel_operation(&self, context: &mut Context, operation: Operation) {
        if H::READ_WAITS
            && operation == Operation::Read
            && let Some(opening) = context.get_private_data_mutable_of_type::<Opening>()
        {
            opening.waiter = None;
        }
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

    fn clone_context(&self, context: &Context) -> Result<Context> {
        Ok(self.holders.join(context))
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
        ended: usize,
    }

    impl PeripheralHandle for Sink {
        const HAS_SESSION_END: bool = true;

        fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
            buffer.fill(0);
            Ok(buffer.len())
        }

        fn write(&mut self, buffer: &[u8]) -> Result<usize> {
            self.written += buffer.len();
            Ok(buffer.len())
        }

        fn end_session(&mut self) {
            self.ended += 1;
        }
    }

    #[test]
    fn open_is_exclusive_until_the_last_context_closes() {
        let device = PeripheralDevice::new(Sink::default());
        let mut owner = Context::new_empty();
        device.open(&mut owner).unwrap();
        let mut duplicate = device.clone_context(&owner).unwrap();
        assert_eq!(
            device.open(&mut Context::new_empty()),
            Err(Kind::ResourceBusy)
        );

        // A context without the opening does not release it.
        device.close(&mut Context::new_empty()).unwrap();
        device.close(&mut owner).unwrap();
        assert_eq!(
            device.open(&mut Context::new_empty()),
            Err(Kind::ResourceBusy)
        );
        assert_eq!(device.with_handle(|handle| Ok(handle.ended)), Ok(0));

        device.close(&mut duplicate).unwrap();
        assert_eq!(device.with_handle(|handle| Ok(handle.ended)), Ok(1));
        device.open(&mut Context::new_empty()).unwrap();
    }

    #[test]
    fn session_ends_after_the_operation_that_holds_the_handle() {
        let device = PeripheralDevice::new(Sink::default());
        let mut owner = Context::new_empty();
        device.open(&mut owner).unwrap();

        device
            .with_handle(|handle| {
                device.close(&mut owner).unwrap();
                assert_eq!(handle.ended, 0);
                Ok(())
            })
            .unwrap();
        assert_eq!(device.with_handle(|handle| Ok(handle.ended)), Ok(1));
    }

    #[test]
    fn a_session_end_on_close_wakes_a_probe_that_found_the_handle_busy() {
        let _hub = READINESS_HUB_LOCK.lock().unwrap();
        struct Probing;
        static DEVICE: PeripheralDevice<Probing> = PeripheralDevice::new(Probing);

        impl PeripheralHandle for Probing {
            const HAS_READINESS: bool = true;
            const HAS_SESSION_END: bool = true;

            fn end_session(&mut self) {
                // The close holds the handle, so the probe finds it busy.
                assert_eq!(
                    DEVICE.readiness(ReadyEvents::WRITE),
                    Ok(Some(ReadyEvents::empty()))
                );
            }

            fn read(&mut self, _: &mut [u8]) -> Result<usize> {
                Ok(0)
            }

            fn write(&mut self, buffer: &[u8]) -> Result<usize> {
                Ok(buffer.len())
            }

            fn readiness(&mut self, interests: ReadyEvents) -> ReadyEvents {
                ReadyEvents::WRITE & interests
            }
        }

        let count = Arc::new(WakeCount::default());
        let waker = Waker::from(count.clone());
        let waiter = core::pin::pin!(file_system::readiness::ReadinessWaiter::default());
        waiter.as_ref().register(&waker).unwrap();
        let mut owner = Context::new_empty();

        DEVICE.open(&mut owner).unwrap();
        DEVICE.close(&mut owner).unwrap();

        assert_eq!(count.0.load(core::sync::atomic::Ordering::Relaxed), 1);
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

            fn readiness(&mut self, interests: ReadyEvents) -> ReadyEvents {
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
    fn clone_context_without_an_opening_returns_an_empty_context() {
        let device = PeripheralDevice::new(Sink::default());
        let context = Context::new_empty();

        let mut cloned = device.clone_context(&context).unwrap();

        // The clone carries no share of the opening: closing it changes nothing.
        device.close(&mut cloned).unwrap();
        device.open(&mut Context::new_empty()).unwrap();
    }

    #[test]
    fn open_fails_and_resets_the_count_when_the_handle_is_busy() {
        let device = PeripheralDevice::new(Sink::default());
        let mut owner = Context::new_empty();
        device.open(&mut owner).unwrap();

        device
            .with_handle(|handle| {
                // The last close requests the end of the session, but the handle
                // is locked, so `finish_session` cannot run it yet.
                device.close(&mut owner).unwrap();
                assert_eq!(handle.ended, 0);

                // The count is back to zero, but the handle is still locked.
                // The open takes the count, then fails on the lock and must
                // give the count back.
                let mut other = Context::new_empty();
                assert_eq!(device.open(&mut other), Err(Kind::WouldBlock));
                Ok(())
            })
            .unwrap();

        // The failed open gave the count back: the device is free.
        // The pending session end runs when the handle is released.
        assert_eq!(device.with_handle(|handle| Ok(handle.ended)), Ok(1));
        device.open(&mut Context::new_empty()).unwrap();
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
        // The failed opening leaves the session closed, not busy: the next
        // opening reaches `start_session` again.
        for _ in 0..2 {
            assert_eq!(
                device.open(&mut Context::new_empty()),
                Err(Kind::InputOutput)
            );
        }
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
    }
}
