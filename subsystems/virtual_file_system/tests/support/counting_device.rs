use alloc::vec;
use file_system::{
    ControlCommand, DirectBaseOperations, DirectBlockDevice, MemoryDevice, MountOperations, Size,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use task::TaskIdentifier;
use virtual_file_system::{MountOptions, VirtualFileSystem};

pub(crate) enum EraseWrites {
    Count,
    Skip,
}

pub(crate) struct CountingDevice {
    erase_writes: EraseWrites,
    inner: &'static MemoryDevice<512>,
    writes: AtomicUsize,
}

impl CountingDevice {
    pub(crate) fn new(erase_writes: EraseWrites) -> &'static Self {
        Box::leak(Box::new(Self {
            erase_writes,
            inner: MemoryDevice::<512>::new_static(1024 * 512),
            writes: AtomicUsize::new(0),
        }))
    }

    pub(crate) fn reset_write_count(&self) {
        self.writes.store(0, Ordering::SeqCst);
    }

    pub(crate) fn write_count(&self) -> usize {
        self.writes.load(Ordering::SeqCst)
    }
}

impl DirectBaseOperations for CountingDevice {
    fn read(
        &self,
        context: &mut core::task::Context<'_>,
        buffer: &mut [u8],
        position: Size,
    ) -> core::task::Poll<io_error::Result<usize>> {
        self.inner.read(context, buffer, position)
    }

    fn write(
        &self,
        context: &mut core::task::Context<'_>,
        buffer: &[u8],
        position: Size,
    ) -> core::task::Poll<io_error::Result<usize>> {
        self.writes.fetch_add(1, Ordering::SeqCst);
        self.inner.write(context, buffer, position)
    }

    fn flush(
        &self,
        context: &mut core::task::Context<'_>,
    ) -> core::task::Poll<io_error::Result<()>> {
        self.inner.flush(context)
    }

    fn control(
        &self,
        context: &mut core::task::Context<'_>,
        command: file_system::ControlCommandIdentifier,
        input: &shared::AnyByLayout,
        output: &mut shared::AnyByLayout,
    ) -> core::task::Poll<io_error::Result<()>> {
        // Write directly to the inner device to exclude erase writes from the count.
        if matches!(self.erase_writes, EraseWrites::Skip)
            && command == file_system::block_device::ERASE::IDENTIFIER
        {
            let range = file_system::block_device::ERASE::cast_input(input)?;
            let block = vec![0u8; range.size as usize];
            return match self.inner.write(context, &block, range.position) {
                core::task::Poll::Ready(Ok(_)) => core::task::Poll::Ready(Ok(())),
                core::task::Poll::Ready(Err(error)) => core::task::Poll::Ready(Err(error)),
                core::task::Poll::Pending => core::task::Poll::Pending,
            };
        }
        self.inner.control(context, command, input, output)
    }
}

impl MountOperations for CountingDevice {}
impl DirectBlockDevice for CountingDevice {}

pub(crate) fn set_clock(time_manager: &time::Manager<'static>, seconds: i128) {
    time_manager
        .set_realtime(time::RealtimeSample {
            timestamp: time::Timestamp::from_seconds(i64::try_from(seconds).unwrap()),
            source: time::ClockSource::Manual,
            resolution: core::time::Duration::from_secs(1),
            accuracy: None,
        })
        .unwrap();
}

pub(crate) async fn initialize_counting(
    initial_seconds: i128,
    options: MountOptions,
    erase_writes: EraseWrites,
) -> (
    TaskIdentifier,
    &'static VirtualFileSystem,
    &'static time::Manager<'static>,
    &'static CountingDevice,
) {
    let time_manager = Box::leak(Box::new(time::Manager::unsynchronized()));
    set_clock(time_manager, initial_seconds);

    let task_manager = Box::leak(Box::new(task::Manager::new()));
    let users_manager = Box::leak(Box::new(users::Manager::new()));
    if !log::is_initialized() {
        log::initialize(&testing_support::logger::Logger).unwrap();
    }
    let task = task_manager.get_current_task_identifier().await;

    let device = CountingDevice::new(erase_writes);
    let file_system =
        little_fs::FileSystem::new_format(device, little_fs::Options::new(256)).unwrap();
    let virtual_file_system = Box::leak(Box::new(
        virtual_file_system::initialize_with_options(
            task_manager,
            users_manager,
            time_manager,
            file_system,
            1,
            options,
        )
        .unwrap(),
    ));

    (task, virtual_file_system, time_manager, device)
}
