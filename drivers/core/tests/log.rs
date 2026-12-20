//! `/devices/log` through the virtual file system.

use core::time::Duration;

use device::log::{CLEAR, GET_LEVELS, LOG_PATH, SET_CONSOLE_LEVEL, SET_RING_LEVEL};
use file_system::{AccessFlags, Flags, MemoryDevice, Permission, Permissions, Special};
use io_error::Kind;
use log::ring::{self, RingBuffer};
use log::{LevelFilter, information};
use task::TaskIdentifier;
use users::names::{SUDO_GROUP_IDENTIFIER, SUDO_GROUP_NAME};
use users::{GroupIdentifier, UserIdentifier};
use virtual_file_system::{File, VirtualFileSystem};

testing_support::instantiate_global_allocator!();

static RING: RingBuffer<512> = RingBuffer::new();

async fn initialize() -> (TaskIdentifier, &'static VirtualFileSystem) {
    let time_manager = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let task_manager = Box::leak(Box::new(task::Manager::new()));
    let users_manager = Box::leak(Box::new(users::Manager::new()));
    ring::install(&RING, || Duration::from_millis(1_500));
    log::initialize(&testing_support::logger::Logger).unwrap();
    let task = task_manager.get_current_task_identifier().await;
    let device = MemoryDevice::<512>::new_static(1024 * 512);
    let options = little_fs::Options::new(256);
    little_fs::FileSystem::format(device, options).unwrap();
    let file_system = little_fs::FileSystem::new(device, options).unwrap();
    let virtual_file_system = Box::leak(Box::new(
        virtual_file_system::initialize(task_manager, users_manager, time_manager, file_system)
            .unwrap(),
    ));
    virtual_file_system
        .create_directory(task, &"/devices")
        .await
        .unwrap();
    (task, virtual_file_system)
}

async fn open<'a>(
    virtual_file_system: &'a VirtualFileSystem,
    task: TaskIdentifier,
    access: AccessFlags,
) -> File<'a> {
    File::open(
        virtual_file_system,
        task,
        LOG_PATH,
        Flags::new(access, None, None),
    )
    .await
    .unwrap()
}

async fn read_all(file: &mut File<'_>) -> String {
    let mut bytes = Vec::new();
    let mut buffer = [0; 64];
    loop {
        let count = file.read(&mut buffer).await.unwrap();
        if count == 0 {
            return String::from_utf8(bytes).unwrap();
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
}

#[task::test]
async fn log_device_reads_the_ring_and_controls_it() {
    let (task, virtual_file_system) = initialize().await;
    drivers_core::log::mount(virtual_file_system, task)
        .await
        .unwrap();

    let statistics = virtual_file_system.get_statistics(&LOG_PATH).await.unwrap();
    assert_eq!(statistics.group, SUDO_GROUP_IDENTIFIER);
    assert_eq!(
        statistics.permissions,
        Permissions::new(
            Permission::READ_WRITE,
            Permission::Read,
            Permission::empty(),
            Special::NONE,
        )
    );

    ring::clear();
    information!(target: "test", "First");

    let mut reader = open(virtual_file_system, task, AccessFlags::Read).await;
    assert_eq!(
        read_all(&mut reader).await,
        "[1.500] information test: First\n"
    );
    // A later read gives the lines that came after.
    information!(target: "test", "Second");
    assert_eq!(
        read_all(&mut reader).await,
        "[1.500] information test: Second\n"
    );

    let levels = reader.control(GET_LEVELS, &()).await.unwrap();
    assert_eq!(levels.console, LevelFilter::Information as u8);
    assert_eq!(levels.ring, LevelFilter::Information as u8);
    // A read-only open cannot change the log.
    assert_eq!(reader.control(CLEAR, &()).await, Err(Kind::BadDescriptor));

    let mut writer = open(virtual_file_system, task, AccessFlags::READ_WRITE).await;
    assert_eq!(writer.write(b"x").await, Err(Kind::Unsupported));
    writer
        .control(SET_CONSOLE_LEVEL, &(LevelFilter::Error as u8))
        .await
        .unwrap();
    writer
        .control(SET_RING_LEVEL, &(LevelFilter::Debug as u8))
        .await
        .unwrap();
    assert_eq!(log::console_level(), LevelFilter::Error);
    assert_eq!(log::ring_level(), LevelFilter::Debug);
    assert_eq!(
        writer.control(SET_RING_LEVEL, &6).await,
        Err(Kind::InvalidArgument)
    );
    writer.control(CLEAR, &()).await.unwrap();
    let mut late = open(virtual_file_system, task, AccessFlags::Read).await;
    assert_eq!(read_all(&mut late).await, "");

    for file in [reader, writer, late] {
        file.close(virtual_file_system).await.unwrap();
    }

    check_permissions_of_other_users(virtual_file_system, task).await;
}

/// A member of the `sudo` group reads the log but cannot control it. Another
/// user cannot open it. This runs in the same test as the rest because the ring
/// and the logger are global.
async fn check_permissions_of_other_users(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
) {
    let member = UserIdentifier::new(1000);
    let plain = UserIdentifier::new(1001);
    let users_manager = virtual_file_system.users_manager();
    for (user, name) in [(member, "member"), (plain, "plain")] {
        users_manager
            .add_user(user, name, GroupIdentifier::ROOT, "/")
            .await
            .unwrap();
    }
    users_manager
        .add_group(SUDO_GROUP_IDENTIFIER, SUDO_GROUP_NAME, &[member])
        .await
        .unwrap();

    // The formatted file system has no permission for other users.
    for directory in ["/", "/devices"] {
        virtual_file_system
            .set_permissions(task, directory, Permissions::DIRECTORY_DEFAULT)
            .await
            .unwrap();
    }
    information!(target: "test", "Third");

    virtual_file_system
        .task_manager()
        .set_user(task, member)
        .unwrap();
    let mut reader = open(virtual_file_system, task, AccessFlags::Read).await;
    assert_eq!(
        read_all(&mut reader).await,
        "[1.500] information test: Third\n"
    );
    reader.control(GET_LEVELS, &()).await.unwrap();
    assert_eq!(reader.control(CLEAR, &()).await, Err(Kind::BadDescriptor));
    reader.close(virtual_file_system).await.unwrap();
    for access in [AccessFlags::Write, AccessFlags::READ_WRITE] {
        let result = File::open(virtual_file_system, task, LOG_PATH, access.into()).await;
        assert!(matches!(result, Err(Kind::PermissionDenied)));
    }

    virtual_file_system
        .task_manager()
        .set_user(task, plain)
        .unwrap();
    let result = File::open(
        virtual_file_system,
        task,
        LOG_PATH,
        AccessFlags::Read.into(),
    )
    .await;
    assert!(matches!(result, Err(Kind::PermissionDenied)));
}
