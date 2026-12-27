use super::*;
use alloc::{borrow::ToOwned, vec::Vec};
use file_system::{DirectBlockDevice, FileSystemOperations, Permissions};
use io_error::Kind;
use users::{
    GroupIdentifier, UserIdentifier,
    names::{SUDO_GROUP_IDENTIFIER, SUDO_GROUP_NAME},
};
use virtual_file_system::{FormatTarget, VirtualFileSystem};

const DEVICE_PATH: &str = "/devices/storage/sd_card";
const MOUNT_PATH: &str = "/media/sd_card";
const KIND: &str = "littlefs";

/// A card: the block device, mounted as a device node, with a format target
/// registered as the firmware does at boot.
async fn fixture() -> (
    TaskIdentifier,
    &'static VirtualFileSystem,
    &'static MemoryDevice<512>,
) {
    let (task, virtual_file_system) = initialize().await;
    let device = MemoryDevice::<512>::new_static(256 * 1024);
    register_card(virtual_file_system, task, device).await;
    (task, virtual_file_system, device)
}

async fn register_card(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    device: &'static MemoryDevice<512>,
) {
    for path in ["/devices", "/devices/storage", "/media", MOUNT_PATH] {
        let result = virtual_file_system.create_directory(task, &path).await;
        assert!(matches!(result, Ok(()) | Err(Kind::AlreadyExists)));
    }
    virtual_file_system
        .mount_static_with_permissions(
            task,
            &Path::from_str(DEVICE_PATH),
            virtual_file_system::ItemStatic::BlockDevice(device),
            Permissions::USER_READ_WRITE,
        )
        .await
        .unwrap();
    virtual_file_system
        .register_format_target(format_target(device))
        .await
        .unwrap();
}

/// The format target of the test card: LittleFS with a 256-byte cache.
fn format_target(device: &'static MemoryDevice<512>) -> FormatTarget {
    fn format(
        device: &'static dyn DirectBlockDevice,
    ) -> io_error::Result<Box<dyn FileSystemOperations>> {
        Ok(Box::new(little_fs::FileSystem::new_format(
            device,
            little_fs::Options::new(256),
        )?))
    }
    FormatTarget {
        device_path: Path::from_str(DEVICE_PATH).to_owned(),
        kind: KIND,
        mount_point: Path::from_str(MOUNT_PATH).to_owned(),
        device,
        format,
    }
}

/// Mount LittleFS on the card at the mount point, as the boot does.
async fn mount_card(
    virtual_file_system: &'static VirtualFileSystem,
    task: TaskIdentifier,
    device: &'static MemoryDevice<512>,
) {
    let file_system =
        little_fs::FileSystem::new_format(device, little_fs::Options::new(256)).unwrap();
    virtual_file_system
        .mount_file_system(file_system, &Path::from_str(MOUNT_PATH), task)
        .await
        .unwrap();
}

#[task::test]
async fn format_mounts_a_new_file_system_at_the_registered_mount_point() {
    let (task, virtual_file_system, _) = fixture().await;

    let outcome = virtual_file_system
        .format_block_device(task, &Path::from_str(DEVICE_PATH), KIND)
        .await
        .unwrap();
    assert_eq!(outcome.kind, KIND);
    assert_eq!(outcome.mount_point.as_str(), MOUNT_PATH);

    let statistics = virtual_file_system
        .get_statistics_for_task(task, &Path::from_str(MOUNT_PATH))
        .await
        .unwrap();
    assert_eq!(statistics.kind, file_system::Kind::Directory);
    File::write_to_path(
        virtual_file_system,
        task,
        Path::from_str("/media/sd_card/file"),
        b"data",
    )
    .await
    .unwrap();
    let mut buffer = Vec::new();
    File::read_from_path(
        virtual_file_system,
        task,
        Path::from_str("/media/sd_card/file"),
        &mut buffer,
    )
    .await
    .unwrap();
    assert_eq!(buffer, b"data");
}

#[task::test]
async fn format_erases_the_file_system_mounted_at_the_mount_point() {
    let (task, virtual_file_system, device) = fixture().await;
    mount_card(virtual_file_system, task, device).await;
    File::write_to_path(
        virtual_file_system,
        task,
        Path::from_str("/media/sd_card/old"),
        b"old",
    )
    .await
    .unwrap();

    virtual_file_system
        .format_block_device(task, &Path::from_str(DEVICE_PATH), KIND)
        .await
        .unwrap();

    assert_eq!(
        virtual_file_system
            .get_statistics_for_task(task, &Path::from_str("/media/sd_card/old"))
            .await,
        Err(Kind::NotFound),
        "the file of the old file system survives the format"
    );
    File::write_to_path(
        virtual_file_system,
        task,
        Path::from_str("/media/sd_card/new"),
        b"new",
    )
    .await
    .unwrap();
}

#[task::test]
async fn format_requires_root() {
    let (task, virtual_file_system, _device) = fixture().await;
    let users_manager = virtual_file_system.users_manager();
    let user = UserIdentifier::new(1001);
    let group = GroupIdentifier::new(user.as_u16());
    users_manager.add_group(group, "alice", &[]).unwrap();
    users_manager
        .add_user(user, "alice", group, "/users/alice")
        .unwrap();
    users_manager
        .add_group(SUDO_GROUP_IDENTIFIER, SUDO_GROUP_NAME, &[user])
        .unwrap();

    virtual_file_system
        .task_manager()
        .set_user(task, user)
        .unwrap();
    assert_eq!(
        virtual_file_system
            .format_block_device(task, &Path::from_str(DEVICE_PATH), KIND)
            .await,
        Err(Kind::OperationNotPermitted)
    );

    virtual_file_system
        .task_manager()
        .set_user(task, UserIdentifier::ROOT)
        .unwrap();
    virtual_file_system
        .format_block_device(task, &Path::from_str(DEVICE_PATH), KIND)
        .await
        .unwrap();
}

#[task::test]
async fn format_reports_an_unregistered_device_or_kind() {
    let (task, virtual_file_system, _device) = fixture().await;

    assert_eq!(
        virtual_file_system
            .format_block_device(task, &Path::from_str("/devices/storage/other"), KIND)
            .await,
        Err(Kind::NotFound)
    );
    assert_eq!(
        virtual_file_system
            .format_block_device(task, &Path::from_str(DEVICE_PATH), "other")
            .await,
        Err(Kind::NotFound)
    );
    assert_eq!(
        virtual_file_system
            .format_block_device(task, &Path::from_str("relative"), KIND)
            .await,
        Err(Kind::InvalidPath)
    );
}

#[task::test]
async fn format_refuses_an_open_device() {
    let (task, virtual_file_system, _device) = fixture().await;
    let file = File::open(
        virtual_file_system,
        task,
        Path::from_str(DEVICE_PATH),
        AccessFlags::Read.into(),
    )
    .await
    .unwrap();

    assert_eq!(
        virtual_file_system
            .format_block_device(task, &Path::from_str(DEVICE_PATH), KIND)
            .await,
        Err(Kind::ResourceBusy)
    );

    file.close(virtual_file_system).await.unwrap();
    virtual_file_system
        .format_block_device(task, &Path::from_str(DEVICE_PATH), KIND)
        .await
        .unwrap();
}

#[task::test]
async fn format_refuses_a_mounted_file_system_with_open_files() {
    let (task, virtual_file_system, device) = fixture().await;
    mount_card(virtual_file_system, task, device).await;
    let file = File::open(
        virtual_file_system,
        task,
        &Path::from_str("/media/sd_card/file"),
        Flags::new(AccessFlags::Write, Some(CreateFlags::CREATE_TRUNCATE), None),
    )
    .await
    .unwrap();

    assert_eq!(
        virtual_file_system
            .format_block_device(task, &Path::from_str(DEVICE_PATH), KIND)
            .await,
        Err(Kind::ResourceBusy),
        "the format unmounts a file system that still has an open file"
    );

    file.close(virtual_file_system).await.unwrap();
    virtual_file_system
        .format_block_device(task, &Path::from_str(DEVICE_PATH), KIND)
        .await
        .unwrap();
}

#[task::test]
async fn registration_validates_the_target() {
    let (_, virtual_file_system, device) = fixture().await;

    let target = format_target(device);
    assert_eq!(
        virtual_file_system
            .register_format_target(target.clone())
            .await,
        Err(Kind::AlreadyExists)
    );

    let mut invalid = target.clone();
    invalid.device_path = Path::from_str("/").to_owned();
    assert_eq!(
        virtual_file_system.register_format_target(invalid).await,
        Err(Kind::InvalidPath)
    );

    let mut invalid = target.clone();
    invalid.mount_point = Path::from_str("media").to_owned();
    assert_eq!(
        virtual_file_system.register_format_target(invalid).await,
        Err(Kind::InvalidPath)
    );

    let mut invalid = target.clone();
    invalid.kind = "";
    assert_eq!(
        virtual_file_system.register_format_target(invalid).await,
        Err(Kind::InvalidArgument)
    );

    let mut invalid = target;
    invalid.mount_point = Path::from_str(DEVICE_PATH).to_owned();
    assert_eq!(
        virtual_file_system.register_format_target(invalid).await,
        Err(Kind::InvalidArgument)
    );
}

#[task::test]
async fn format_refuses_the_device_backing_the_mounted_root() {
    let time_manager = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let device = MemoryDevice::<512>::new_static(1024 * 512);
    let (task, virtual_file_system) = initialize_with_device(time_manager, device).await;
    register_card(virtual_file_system, task, device).await;

    assert_eq!(
        virtual_file_system
            .format_block_device(task, DEVICE_PATH, KIND)
            .await,
        Err(Kind::ResourceBusy)
    );
    virtual_file_system
        .get_statistics_for_task(task, &"/media")
        .await
        .unwrap();
}

#[task::test]
async fn format_keeps_an_unrelated_file_system_at_the_mount_point() {
    let (task, virtual_file_system, _) = fixture().await;
    let other = MemoryDevice::<512>::new_static(256 * 1024);
    mount_card(virtual_file_system, task, other).await;

    assert_eq!(
        virtual_file_system
            .format_block_device(task, DEVICE_PATH, KIND)
            .await,
        Err(Kind::ResourceBusy)
    );
    File::write_to_path(virtual_file_system, task, "/media/sd_card/kept", b"data")
        .await
        .unwrap();
}

#[task::test]
async fn format_retains_backend_while_closed_file_object_exists() {
    use std::sync::atomic::Ordering;

    fn format(
        device: &'static dyn DirectBlockDevice,
    ) -> io_error::Result<Box<dyn FileSystemOperations>> {
        let backend = Box::new(little_fs::FileSystem::new_format(
            device,
            little_fs::Options::new(256),
        )?);
        let _ = allocation::WATCHED_BACKEND.compare_exchange(
            0,
            core::ptr::from_ref(backend.as_ref()) as usize,
            Ordering::Relaxed,
            Ordering::Relaxed,
        );
        Ok(backend)
    }

    let (task, virtual_file_system, device) = fixture().await;
    let mut target = format_target(device);
    target.kind = "tracked";
    target.format = format;
    virtual_file_system
        .register_format_target(target)
        .await
        .unwrap();
    virtual_file_system
        .format_block_device(task, DEVICE_PATH, "tracked")
        .await
        .unwrap();

    let mut file = File::open(
        virtual_file_system,
        task,
        "/media/sd_card/file",
        Flags::new(AccessFlags::Write, Some(CreateFlags::CREATE_TRUNCATE), None),
    )
    .await
    .unwrap()
    .into_synchronous_file();
    file.close_in_place().unwrap();
    let address = allocation::WATCHED_BACKEND.load(Ordering::Relaxed);
    assert_ne!(address, 0);
    assert_ne!(address, usize::MAX);
    let outcome = virtual_file_system
        .format_block_device(task, DEVICE_PATH, "tracked")
        .await;
    assert_eq!(
        allocation::WATCHED_BACKEND.load(Ordering::Relaxed),
        address,
        "the allocator freed the backend while the closed file object still held its reference"
    );
    assert_eq!(outcome, Err(Kind::ResourceBusy));
    assert_eq!(
        virtual_file_system.unmount(MOUNT_PATH, false).await,
        Err(Kind::ResourceBusy)
    );
    virtual_file_system.unmount(MOUNT_PATH, true).await.unwrap();
    assert_eq!(
        virtual_file_system
            .format_block_device(task, DEVICE_PATH, "tracked")
            .await,
        Err(Kind::ResourceBusy),
    );
    assert_eq!(allocation::WATCHED_BACKEND.load(Ordering::Relaxed), address);

    drop(file);
    virtual_file_system
        .format_block_device(task, DEVICE_PATH, "tracked")
        .await
        .unwrap();
    assert_eq!(
        allocation::WATCHED_BACKEND.load(Ordering::Relaxed),
        usize::MAX
    );
}

#[task::test]
async fn format_refuses_a_device_with_an_open_file_on_a_removed_node() {
    let (task, virtual_file_system) = initialize().await;
    virtual_file_system
        .mount_file_system(memory_file_system::FileSystem::new(), "/devices", task)
        .await
        .unwrap();
    let device = MemoryDevice::<512>::new_static(256 * 1024);
    register_card(virtual_file_system, task, device).await;
    let path = Path::from_str(DEVICE_PATH);
    let file = File::open(virtual_file_system, task, path, AccessFlags::Read.into())
        .await
        .unwrap();
    virtual_file_system.remove(task, path).await.unwrap();
    virtual_file_system
        .mount_static(
            task,
            path,
            virtual_file_system::ItemStatic::BlockDevice(device),
        )
        .await
        .unwrap();

    assert_eq!(
        virtual_file_system
            .format_block_device(task, &path, KIND)
            .await,
        Err(Kind::ResourceBusy)
    );
    file.close(virtual_file_system).await.unwrap();
}
