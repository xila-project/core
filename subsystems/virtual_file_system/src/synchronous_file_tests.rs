use super::*;
use alloc::boxed::Box;
use file_system::{BaseOperations, CharacterDevice, MountOperations};
use portable_atomic::{AtomicUsize, Ordering};

/// A character device that counts its `close` calls and returns a set result
/// from them.
struct CloseDevice {
    closed: AtomicUsize,
    result: Result<()>,
}

impl CloseDevice {
    const fn new(result: Result<()>) -> Self {
        Self {
            closed: AtomicUsize::new(0),
            result,
        }
    }
}

impl BaseOperations for CloseDevice {
    fn read(
        &self,
        _: &mut Context,
        _: &mut core::task::Context<'_>,
        _: &mut [u8],
        _: Size,
    ) -> core::task::Poll<Result<usize>> {
        core::task::Poll::Ready(Ok(0))
    }

    fn write(
        &self,
        _: &mut Context,
        _: &mut core::task::Context<'_>,
        buffer: &[u8],
        _: Size,
    ) -> core::task::Poll<Result<usize>> {
        core::task::Poll::Ready(Ok(buffer.len()))
    }

    fn clone_context(&self, _: &Context) -> Result<Context> {
        Ok(Context::new_empty())
    }

    fn close(&self, _: &mut Context) -> Result<()> {
        self.closed.fetch_add(1, Ordering::Relaxed);
        self.result
    }
}

impl MountOperations for CloseDevice {}

impl CharacterDevice for CloseDevice {}

/// Duplicates a file whose retain fails, and checks that the failed duplicate
/// closes the new context once.
fn check_rejected_duplicate(device: &'static CloseDevice) {
    let task_manager = Box::leak(Box::new(task::Manager::new()));
    let users_manager = Box::leak(Box::new(users::Manager::new()));
    let time_manager = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let virtual_file_system = Box::leak(Box::new(VirtualFileSystem::new(
        task_manager,
        users_manager,
        time_manager,
        memory_file_system::FileSystem::new(),
        1,
    )));

    // `SynchronousFile::new` leaves `device_inode` as `None`. The retain of a
    // character device without an inode fails with `BadDescriptor`.
    let file = SynchronousFile::new(
        virtual_file_system,
        ItemStatic::CharacterDevice(device),
        0,
        AccessFlags::Read.into(),
        Context::new_empty(),
    );

    assert!(matches!(file.duplicate(), Err(Kind::BadDescriptor)));
    assert_eq!(device.closed.load(Ordering::Relaxed), 1);
}

#[test]
fn rejected_duplicate_closes_the_new_context() {
    static DEVICE: CloseDevice = CloseDevice::new(Ok(()));
    check_rejected_duplicate(&DEVICE);
}

#[test]
fn rejected_duplicate_keeps_the_retain_error_when_close_fails() {
    static DEVICE: CloseDevice = CloseDevice::new(Err(Kind::InputOutput));
    check_rejected_duplicate(&DEVICE);
}
