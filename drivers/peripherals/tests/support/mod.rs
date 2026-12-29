mod allocation;

use file_system::{AccessFlags, Flags, MemoryDevice};
use task::TaskIdentifier;
use virtual_file_system::{File, VirtualFileSystem};

pub(crate) async fn initialize_with_managers() -> (
    TaskIdentifier,
    &'static VirtualFileSystem,
    &'static task::Manager,
    &'static users::Manager,
) {
    let time_manager = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let task_instance = Box::leak(Box::new(task::Manager::new()));
    let users_manager = Box::leak(Box::new(users::Manager::new()));

    if !log::is_initialized() {
        log::initialize(&testing_support::logger::Logger).unwrap();
    }

    let task = task_instance.get_current_task_identifier().await;

    let device = MemoryDevice::<512>::new_static(1024 * 512);
    let options = little_fs::Options::new(256);
    little_fs::FileSystem::format(device, options).unwrap();
    let file_system = little_fs::FileSystem::new(device, options).unwrap();

    let virtual_file_system = Box::leak(Box::new(
        virtual_file_system::initialize(task_instance, users_manager, time_manager, file_system, 1)
            .unwrap(),
    ));

    (task, virtual_file_system, task_instance, users_manager)
}

pub(crate) async fn initialize() -> (TaskIdentifier, &'static VirtualFileSystem) {
    let (task, virtual_file_system, ..) = initialize_with_managers().await;
    (task, virtual_file_system)
}

#[allow(dead_code, reason = "not every test binary opens a node this way")]
pub(crate) async fn open<'a>(
    vfs: &'a VirtualFileSystem,
    task: TaskIdentifier,
    path: &str,
) -> io_error::Result<File<'a>> {
    File::open(
        vfs,
        task,
        path,
        Flags::new(AccessFlags::READ_WRITE, None, None),
    )
    .await
}
