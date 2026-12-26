//! Power-cut sweep through the VFS: a fault-injecting block device stops
//! writes after every possible number of program operations during a file
//! create and a directory create, the file system is remounted, and the entry
//! must be absent, complete with the requested owner and permissions, or
//! attribute-less and removable through the VFS (as root, as the parent
//! owner, and replaceable by an exclusive create or a mkdir).

use core::assert_matches;

use super::*;
use alloc::vec;
use file_system::{
    ControlCommand, DirectBaseOperations, DirectBlockDevice, MountOperations, Permissions, Size,
};
use io_error::Kind;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use virtual_file_system::{File, ItemStatic, MountOptions, VirtualFileSystem};

/// In-memory flash-like device: program operations are counted, and after
/// `fail_after` of them writes and erases fail, simulating a power loss.
struct FaultDevice {
    inner: &'static MemoryDevice<512>,
    progs: AtomicUsize,
    fail_after: AtomicUsize,
    failed: AtomicBool,
}

impl FaultDevice {
    fn new() -> &'static Self {
        Box::leak(Box::new(Self {
            inner: MemoryDevice::<512>::new_static(1024 * 512),
            progs: AtomicUsize::new(0),
            fail_after: AtomicUsize::new(usize::MAX),
            failed: AtomicBool::new(false),
        }))
    }

    fn reset_progs(&self) {
        self.progs.store(0, Ordering::SeqCst);
    }

    fn progs(&self) -> usize {
        self.progs.load(Ordering::SeqCst)
    }

    fn fail_after(&self, count: usize) {
        self.fail_after.store(count, Ordering::SeqCst);
    }

    fn allow_all(&self) {
        self.fail_after.store(usize::MAX, Ordering::SeqCst);
        self.failed.store(false, Ordering::SeqCst);
    }
}

impl DirectBaseOperations for FaultDevice {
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
        let count = self.progs.fetch_add(1, Ordering::SeqCst) + 1;
        if self.failed.load(Ordering::SeqCst) || count > self.fail_after.load(Ordering::SeqCst) {
            self.failed.store(true, Ordering::SeqCst);
            return core::task::Poll::Ready(Err(Kind::InputOutput));
        }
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
        if command == file_system::block_device::ERASE::IDENTIFIER {
            // After the power cut, erases fail too. An erase is not a program
            // operation: zero the block directly on the inner device so it
            // does not count towards the program count.
            if self.failed.load(Ordering::SeqCst) {
                return core::task::Poll::Ready(Err(Kind::InputOutput));
            }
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

impl MountOperations for FaultDevice {}
impl DirectBlockDevice for FaultDevice {}

fn options() -> little_fs::Options {
    little_fs::Options::new(256)
}

fn set_clock(time_manager: &time::Manager<'static>, seconds: i128) {
    time_manager
        .set_realtime(time::RealtimeSample {
            timestamp: time::Timestamp::from_seconds(i64::try_from(seconds).unwrap()),
            source: time::ClockSource::Manual,
            resolution: core::time::Duration::from_secs(1),
            accuracy: None,
        })
        .unwrap();
}

async fn spawn(
    device: &'static FaultDevice,
) -> (
    TaskIdentifier,
    &'static VirtualFileSystem,
    &'static task::Manager,
) {
    let time_manager = Box::leak(Box::new(time::Manager::unsynchronized()));
    set_clock(time_manager, 1_000);
    let task_manager = Box::leak(Box::new(task::Manager::new()));
    let users_manager = Box::leak(Box::new(users::Manager::new()));
    if !log::is_initialized() {
        log::initialize(&testing_support::logger::Logger).unwrap();
    }
    let task = task_manager.get_current_task_identifier().await;
    let file_system = little_fs::FileSystem::new(device, options()).unwrap();
    let virtual_file_system = Box::leak(Box::new(
        virtual_file_system::initialize_with_options(
            task_manager,
            users_manager,
            time_manager,
            file_system,
            MountOptions::default(),
        )
        .unwrap(),
    ));
    (task, virtual_file_system, task_manager)
}

enum CutState {
    Absent,
    Complete,
    AttributeLess,
}

/// Classify an entry after remount: absent, complete (owner, permissions, kind
/// as the VFS created them), or attribute-less (fail closed).
async fn classify(
    virtual_file_system: &'static VirtualFileSystem,
    path: &str,
    kind: file_system::Kind,
    permissions: Permissions,
) -> CutState {
    match virtual_file_system.get_statistics(&Path::new(path)).await {
        Err(Kind::NotFound) => CutState::Absent,
        Err(Kind::MissingAttribute) => CutState::AttributeLess,
        Ok(statistics) => {
            assert_eq!(statistics.kind, kind);
            assert_eq!(statistics.user, users::UserIdentifier::ROOT);
            assert_eq!(statistics.permissions, permissions);
            CutState::Complete
        }
        Err(error) => panic!("unexpected error for {path}: {error:?}"),
    }
}

fn exclusive_create_flags() -> Flags {
    Flags::new(
        AccessFlags::READ_WRITE,
        Some(CreateFlags::CREATE_EXCLUSIVE),
        None,
    )
}

#[task::test]
async fn power_cut_during_file_create_leaves_absent_complete_or_removable_entry() {
    // Program operations a VFS file create needs on a freshly mounted device.
    let probe = FaultDevice::new();
    little_fs::FileSystem::format(probe, options()).unwrap();
    let (task, virtual_file_system, _) = spawn(probe).await;
    probe.reset_progs();
    let file = File::open(
        virtual_file_system,
        task,
        "/probe",
        exclusive_create_flags(),
    )
    .await
    .unwrap();
    file.close(virtual_file_system).await.unwrap();
    let total = probe.progs();
    // One commit of the total reserves inodes.
    assert_eq!(total, 3);

    for cut in 0..=total {
        let device = FaultDevice::new();
        little_fs::FileSystem::format(device, options()).unwrap();
        let (task, virtual_file_system, _) = spawn(device).await;
        device.reset_progs();
        device.fail_after(cut);
        if let Ok(file) =
            File::open(virtual_file_system, task, "/cut", exclusive_create_flags()).await
        {
            let _ = file.close(virtual_file_system).await;
        }
        // Simulate the power loss: the leaked VFS is never dropped, so no
        // unmount runs and no further writes happen. The power comes back
        // for the remount.
        device.allow_all();

        let (task, virtual_file_system, _) = spawn(device).await;
        match classify(
            virtual_file_system,
            "/cut",
            file_system::Kind::File,
            Permissions::FILE_DEFAULT,
        )
        .await
        {
            CutState::Absent => {}
            CutState::Complete => {
                // An exclusive create over a complete entry still fails.
                assert_matches!(
                    File::open(virtual_file_system, task, "/cut", exclusive_create_flags()).await,
                    Err(Kind::AlreadyExists)
                );
            }
            CutState::AttributeLess => {
                // Removable through the VFS as root.
                virtual_file_system.remove(task, "/cut").await.unwrap();
                assert!(matches!(
                    classify(
                        virtual_file_system,
                        "/cut",
                        file_system::Kind::File,
                        Permissions::FILE_DEFAULT,
                    )
                    .await,
                    CutState::Absent
                ));
                // An exclusive re-create of the same name now succeeds and is
                // complete.
                let file = File::open(virtual_file_system, task, "/cut", exclusive_create_flags())
                    .await
                    .unwrap();
                file.close(virtual_file_system).await.unwrap();
                assert!(matches!(
                    classify(
                        virtual_file_system,
                        "/cut",
                        file_system::Kind::File,
                        Permissions::FILE_DEFAULT,
                    )
                    .await,
                    CutState::Complete
                ));
            }
        }
    }
}

#[task::test]
async fn power_cut_during_directory_create_leaves_absent_complete_or_removable_entry() {
    let probe = FaultDevice::new();
    little_fs::FileSystem::format(probe, options()).unwrap();
    let (task, virtual_file_system, _) = spawn(probe).await;
    probe.reset_progs();
    virtual_file_system
        .create_directory(task, &Path::new("/probe"))
        .await
        .unwrap();
    let total = probe.progs();

    for cut in 0..=total {
        let device = FaultDevice::new();
        little_fs::FileSystem::format(device, options()).unwrap();
        let (task, virtual_file_system, _) = spawn(device).await;
        device.reset_progs();
        device.fail_after(cut);
        let _ = virtual_file_system
            .create_directory(task, &Path::new("/cut"))
            .await;
        // Simulate the power loss: the leaked VFS is never dropped, so no
        // unmount runs and no further writes happen. The power comes back
        // for the remount.
        device.allow_all();

        let (task, virtual_file_system, _) = spawn(device).await;
        match classify(
            virtual_file_system,
            "/cut",
            file_system::Kind::Directory,
            Permissions::DIRECTORY_DEFAULT,
        )
        .await
        {
            CutState::Absent => {}
            CutState::Complete => {
                assert_eq!(
                    virtual_file_system
                        .create_directory(task, &Path::new("/cut"))
                        .await,
                    Err(Kind::AlreadyExists)
                );
            }
            CutState::AttributeLess => {
                // A mkdir of the same name replaces the attribute-less entry.
                virtual_file_system
                    .create_directory(task, &Path::new("/cut"))
                    .await
                    .unwrap();
                assert!(matches!(
                    classify(
                        virtual_file_system,
                        "/cut",
                        file_system::Kind::Directory,
                        Permissions::DIRECTORY_DEFAULT,
                    )
                    .await,
                    CutState::Complete
                ));
            }
        }
    }
}

#[task::test]
async fn exclusive_create_replaces_an_attribute_less_entry() {
    // The file create sweep removes an attribute-less entry and re-creates it.
    // This test covers the other path: an exclusive create of the same name
    // must replace the attribute-less entry directly, with no removal first.
    let probe = FaultDevice::new();
    little_fs::FileSystem::format(probe, options()).unwrap();
    let (task, virtual_file_system, _) = spawn(probe).await;
    probe.reset_progs();
    let file = File::open(
        virtual_file_system,
        task,
        "/probe",
        exclusive_create_flags(),
    )
    .await
    .unwrap();
    file.close(virtual_file_system).await.unwrap();
    let total = probe.progs();
    // One commit of the total reserves inodes.
    assert_eq!(total, 3);

    for cut in 0..=total {
        let device = FaultDevice::new();
        little_fs::FileSystem::format(device, options()).unwrap();
        let (task, virtual_file_system, _) = spawn(device).await;
        device.reset_progs();
        device.fail_after(cut);
        if let Ok(file) =
            File::open(virtual_file_system, task, "/cut", exclusive_create_flags()).await
        {
            let _ = file.close(virtual_file_system).await;
        }
        device.allow_all();

        let (task, virtual_file_system, _) = spawn(device).await;
        if !matches!(
            classify(
                virtual_file_system,
                "/cut",
                file_system::Kind::File,
                Permissions::FILE_DEFAULT,
            )
            .await,
            CutState::AttributeLess
        ) {
            continue;
        }

        // The attribute-less entry cannot be opened without create through the
        // VFS, but an exclusive create of the same name replaces it.
        assert_matches!(
            File::open(
                virtual_file_system,
                task,
                "/cut",
                Flags::new(AccessFlags::READ_WRITE, None, None),
            )
            .await,
            Err(Kind::MissingAttribute)
        );
        let file = File::open(virtual_file_system, task, "/cut", exclusive_create_flags())
            .await
            .unwrap();
        file.close(virtual_file_system).await.unwrap();
        assert!(matches!(
            classify(
                virtual_file_system,
                "/cut",
                file_system::Kind::File,
                Permissions::FILE_DEFAULT,
            )
            .await,
            CutState::Complete
        ));
        return;
    }
    panic!("no cut produced an attribute-less entry");
}

#[task::test]
async fn attribute_less_entry_is_removable_by_root_and_by_the_parent_owner() {
    let user = users::UserIdentifier::new(1000);
    let group = users::GroupIdentifier::new(1000);

    let probe = FaultDevice::new();
    little_fs::FileSystem::format(probe, options()).unwrap();
    let (task, virtual_file_system, _task_manager) = spawn(probe).await;
    probe.reset_progs();
    let file = File::open(
        virtual_file_system,
        task,
        "/probe",
        exclusive_create_flags(),
    )
    .await
    .unwrap();
    file.close(virtual_file_system).await.unwrap();
    let total = probe.progs();

    for cut in 0..=total {
        let device = FaultDevice::new();
        little_fs::FileSystem::format(device, options()).unwrap();
        let (task, virtual_file_system, _task_manager) = spawn(device).await;
        virtual_file_system
            .users_manager()
            .add_group(group, "owners", &[])
            .unwrap();
        virtual_file_system
            .users_manager()
            .add_user(user, "owner", group, "/users/owner")
            .unwrap();
        // A parent directory owned by the non-root user.
        virtual_file_system
            .create_directory(task, &Path::new("/sub"))
            .await
            .unwrap();
        virtual_file_system
            .set_ownership(task, &Path::new("/sub"), Some(user), Some(group))
            .await
            .unwrap();

        device.reset_progs();
        device.fail_after(cut);
        if let Ok(file) = File::open(
            virtual_file_system,
            task,
            "/sub/cut",
            exclusive_create_flags(),
        )
        .await
        {
            let _ = file.close(virtual_file_system).await;
        }
        // Simulate the power loss: the leaked VFS is never dropped, so no
        // unmount runs and no further writes happen. The power comes back
        // for the remount.
        device.allow_all();

        let (task, virtual_file_system, task_manager) = spawn(device).await;
        virtual_file_system
            .users_manager()
            .add_group(group, "owners", &[])
            .unwrap();
        virtual_file_system
            .users_manager()
            .add_user(user, "owner", group, "/users/owner")
            .unwrap();
        // A normal system has a searchable root directory.
        virtual_file_system
            .set_permissions(task, &Path::new("/"), Permissions::DIRECTORY_DEFAULT)
            .await
            .unwrap();
        if !matches!(
            classify(
                virtual_file_system,
                "/sub/cut",
                file_system::Kind::File,
                Permissions::FILE_DEFAULT,
            )
            .await,
            CutState::AttributeLess
        ) {
            continue;
        }

        // The owner of the parent directory (write permission on it) can
        // remove the attribute-less entry; root can too (covered by the file
        // create sweep above).
        task_manager.set_user(task, user).unwrap();
        virtual_file_system.remove(task, "/sub/cut").await.unwrap();
        assert!(matches!(
            classify(
                virtual_file_system,
                "/sub/cut",
                file_system::Kind::File,
                Permissions::FILE_DEFAULT,
            )
            .await,
            CutState::Absent
        ));
        return;
    }
    panic!("no cut produced an attribute-less entry");
}

/// A device with the file `path` that a power cut during its creation left
/// without attributes.
async fn device_with_cut_file(path: &str) -> &'static FaultDevice {
    for cut in 0..=2 {
        let device = FaultDevice::new();
        little_fs::FileSystem::format(device, options()).unwrap();
        let (task, virtual_file_system, _) = spawn(device).await;
        device.fail_after(cut);
        device.reset_progs();
        if let Ok(file) =
            File::open(virtual_file_system, task, path, exclusive_create_flags()).await
        {
            let _ = file.close(virtual_file_system).await;
        }
        device.allow_all();
        let (_, virtual_file_system, _) = spawn(device).await;
        if matches!(
            virtual_file_system.get_statistics(&Path::new(path)).await,
            Err(Kind::MissingAttribute)
        ) {
            return device;
        }
    }
    panic!("no cut produced an attribute-less entry");
}

#[task::test]
async fn create_replaces_an_attribute_less_file_after_a_power_cut() {
    let device = device_with_cut_file("/cut").await;
    let (task, virtual_file_system, _) = spawn(device).await;

    File::write_to_path(virtual_file_system, task, "/cut", b"new")
        .await
        .unwrap();

    let mut content = vec::Vec::new();
    File::read_from_path(virtual_file_system, task, "/cut", &mut content)
        .await
        .unwrap();
    assert_eq!(content, b"new");
    assert!(matches!(
        classify(
            virtual_file_system,
            "/cut",
            file_system::Kind::File,
            Permissions::FILE_DEFAULT,
        )
        .await,
        CutState::Complete
    ));
}

#[task::test]
async fn create_replaces_an_attribute_less_file_only_with_parent_write_permission() {
    let user = users::UserIdentifier::new(1000);
    let group = users::GroupIdentifier::new(1000);
    let device = device_with_cut_file("/cut").await;
    let (task, virtual_file_system, task_manager) = spawn(device).await;
    virtual_file_system
        .users_manager()
        .add_group(group, "owners", &[])
        .unwrap();
    virtual_file_system
        .users_manager()
        .add_user(user, "owner", group, "/users/owner")
        .unwrap();
    // Only root can write in the root directory, and all users can search it.
    virtual_file_system
        .set_permissions(task, &Path::new("/"), Permissions::DIRECTORY_DEFAULT)
        .await
        .unwrap();
    let flags = Flags::new(AccessFlags::Write, Some(CreateFlags::CREATE_TRUNCATE), None);

    task_manager.set_user(task, user).unwrap();
    assert_matches!(
        File::open(virtual_file_system, task, "/cut", flags).await,
        Err(Kind::PermissionDenied)
    );
    assert_matches!(
        virtual_file_system.get_statistics(&Path::new("/cut")).await,
        Err(Kind::MissingAttribute)
    );
}

#[task::test]
async fn create_without_truncate_does_not_give_the_content_of_an_attribute_less_file() {
    let user = users::UserIdentifier::new(1000);
    let group = users::GroupIdentifier::new(1000);
    let device = FaultDevice::new();
    little_fs::FileSystem::format(device, options()).unwrap();
    little_fs::FileSystem::new(device, options())
        .unwrap()
        .create_entry_without_attributes(Path::new("/old"), Some(b"secret"))
        .unwrap();
    let (task, virtual_file_system, task_manager) = spawn(device).await;
    virtual_file_system
        .users_manager()
        .add_group(group, "owners", &[])
        .unwrap();
    virtual_file_system
        .users_manager()
        .add_user(user, "owner", group, "/users/owner")
        .unwrap();
    // All users can create files in the root directory.
    virtual_file_system
        .set_permissions(
            task,
            &Path::new("/"),
            Permissions::from_octal(0o777).unwrap(),
        )
        .await
        .unwrap();
    task_manager.set_user(task, user).unwrap();

    let file = File::open(
        virtual_file_system,
        task,
        "/old",
        Flags::new(AccessFlags::READ_WRITE, Some(CreateFlags::Create), None),
    )
    .await
    .unwrap();
    file.close(virtual_file_system).await.unwrap();

    let statistics = virtual_file_system
        .get_statistics(&Path::new("/old"))
        .await
        .unwrap();
    assert_eq!(statistics.size, 0);
    assert_eq!(statistics.user, user);
}

#[task::test]
async fn create_keeps_an_attribute_less_directory() {
    let device = FaultDevice::new();
    little_fs::FileSystem::format(device, options()).unwrap();
    little_fs::FileSystem::new(device, options())
        .unwrap()
        .create_entry_without_attributes(Path::new("/directory"), None)
        .unwrap();
    let (task, virtual_file_system, _) = spawn(device).await;

    // The second open shows that the entry is still a directory.
    let create = Flags::new(AccessFlags::Write, Some(CreateFlags::CREATE_TRUNCATE), None);
    for flags in [create, AccessFlags::Read.into()] {
        assert_matches!(
            File::open(virtual_file_system, task, "/directory", flags).await,
            Err(Kind::IsADirectory)
        );
    }
}

#[task::test]
async fn failed_named_pipe_removal_keeps_its_registration() {
    let device = FaultDevice::new();
    little_fs::FileSystem::format(device, options()).unwrap();
    let (task, vfs, _) = spawn(device).await;
    let path = "/pipe";
    vfs.create_named_pipe(&path, 512, task).await.unwrap();

    device.fail_after(0);
    assert_eq!(vfs.remove(task, path).await, Err(Kind::InputOutput));
    device.allow_all();

    File::open(vfs, task, path, AccessFlags::Read.into())
        .await
        .unwrap()
        .close(vfs)
        .await
        .unwrap();
    vfs.remove(task, path).await.unwrap();
}

/// Device that counts its mount hooks. `mounted` follows the last hook that
/// succeeded, so a test sees whether the VFS undid or restored a mount.
struct HookDevice {
    mounted: AtomicBool,
    mounts: AtomicUsize,
    unmounts: AtomicUsize,
}

impl HookDevice {
    fn new() -> &'static Self {
        Box::leak(Box::new(Self {
            mounted: AtomicBool::new(false),
            mounts: AtomicUsize::new(0),
            unmounts: AtomicUsize::new(0),
        }))
    }
}

impl file_system::BaseOperations for HookDevice {
    fn read(
        &self,
        _: &mut file_system::Context,
        _: &mut core::task::Context<'_>,
        _: &mut [u8],
        _: Size,
    ) -> core::task::Poll<io_error::Result<usize>> {
        core::task::Poll::Ready(Ok(0))
    }

    fn write(
        &self,
        _: &mut file_system::Context,
        _: &mut core::task::Context<'_>,
        _: &[u8],
        _: Size,
    ) -> core::task::Poll<io_error::Result<usize>> {
        core::task::Poll::Ready(Err(Kind::Unsupported))
    }

    fn clone_context(&self, _: &file_system::Context) -> io_error::Result<file_system::Context> {
        Ok(file_system::Context::new_empty())
    }
}

impl MountOperations for HookDevice {
    fn mount(&self) -> io_error::Result<()> {
        self.mounts.fetch_add(1, Ordering::SeqCst);
        self.mounted.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn unmount(&self) -> io_error::Result<()> {
        self.unmounts.fetch_add(1, Ordering::SeqCst);
        self.mounted.store(false, Ordering::SeqCst);
        Ok(())
    }
}

impl file_system::BlockDevice for HookDevice {}
impl file_system::CharacterDevice for HookDevice {}

/// Both kinds of device node are created with `create_file`.
fn hook_item(block: bool, device: &'static HookDevice) -> ItemStatic {
    if block {
        ItemStatic::BlockDevice(device)
    } else {
        ItemStatic::CharacterDevice(device)
    }
}

#[task::test]
async fn failed_node_creation_undoes_the_mount_hook() {
    let device = FaultDevice::new();
    little_fs::FileSystem::format(device, options()).unwrap();
    let (task, vfs, _) = spawn(device).await;

    for (path, block) in [("/block", true), ("/character", false)] {
        let hook = HookDevice::new();
        device.fail_after(0);
        assert_eq!(
            vfs.mount_static(task, Path::new(path), hook_item(block, hook))
                .await,
            Err(Kind::InputOutput)
        );
        device.allow_all();

        assert_eq!(hook.mounts.load(Ordering::SeqCst), 1);
        assert_eq!(hook.unmounts.load(Ordering::SeqCst), 1);
        assert!(!hook.mounted.load(Ordering::SeqCst), "mount was not undone");
        assert_eq!(
            vfs.get_statistics(&Path::new(path)).await.unwrap_err(),
            Kind::NotFound
        );

        // The same device mounts again and takes the first inode.
        vfs.mount_static(task, Path::new(path), hook_item(block, hook))
            .await
            .unwrap();
        assert_eq!(vfs.get_statistics(&Path::new(path)).await.unwrap().inode, 1);
    }
}

#[task::test]
async fn failed_node_removal_restores_the_device_mount() {
    let device = FaultDevice::new();
    little_fs::FileSystem::format(device, options()).unwrap();
    let (task, vfs, _) = spawn(device).await;

    for (path, block) in [("/block", true), ("/character", false)] {
        let hook = HookDevice::new();
        vfs.mount_static(task, Path::new(path), hook_item(block, hook))
            .await
            .unwrap();
        assert!(hook.mounted.load(Ordering::SeqCst));

        device.fail_after(0);
        assert_eq!(
            vfs.unmount(Path::new(path), false).await,
            Err(Kind::InputOutput)
        );
        device.allow_all();

        assert_eq!(hook.unmounts.load(Ordering::SeqCst), 1);
        assert_eq!(hook.mounts.load(Ordering::SeqCst), 2);
        assert!(
            hook.mounted.load(Ordering::SeqCst),
            "mount was not restored"
        );
        File::open(vfs, task, path, AccessFlags::Read.into())
            .await
            .unwrap()
            .close(vfs)
            .await
            .unwrap();

        // With the storage back, the unmount completes.
        vfs.unmount(Path::new(path), false).await.unwrap();
        assert!(!hook.mounted.load(Ordering::SeqCst));
        assert_eq!(
            vfs.get_statistics(&Path::new(path)).await.unwrap_err(),
            Kind::NotFound
        );
    }
}

#[task::test]
async fn failed_named_pipe_mount_leaves_no_entry_or_registration() {
    let device = FaultDevice::new();
    little_fs::FileSystem::format(device, options()).unwrap();
    let (task, vfs, _) = spawn(device).await;
    let path = "/pipe";

    device.fail_after(0);
    assert_eq!(
        vfs.create_named_pipe(&path, 512, task).await,
        Err(Kind::InputOutput)
    );
    device.allow_all();
    assert_eq!(
        vfs.get_statistics(&Path::new(path)).await.unwrap_err(),
        Kind::NotFound
    );
    assert_matches!(
        File::open(vfs, task, path, AccessFlags::Read.into()).await,
        Err(Kind::NotFound)
    );

    // The failed attempt did not keep an inode: the retry takes the first one.
    vfs.create_named_pipe(&path, 512, task).await.unwrap();
    assert_eq!(vfs.get_statistics(&Path::new(path)).await.unwrap().inode, 1);
    File::open(vfs, task, path, AccessFlags::Read.into())
        .await
        .unwrap()
        .close(vfs)
        .await
        .unwrap();
}
