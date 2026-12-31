mod attributes;
mod directories;
mod entry;
#[cfg(feature = "storage-format")]
mod format;
mod handles;
mod links;
mod mounts;
mod namespace;
mod save;
mod utilities;
#[cfg(feature = "volume_statistics")]
mod volume_statistics;

#[cfg(feature = "storage-format")]
pub use format::{FormatFunction, FormatOutcome, FormatTarget};
pub use namespace::RemovalMode;
pub use save::SaveMode;

use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::future::Future;
use embassy_sync::blocking_mutex::Mutex as BlockingMutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::rwlock::{RwLock, RwLockReadGuard, RwLockWriteGuard};
use file_system::{FileSystemOperations, Path, PathOwned};
use handles::Owed;
use io_error::Result;
use portable_atomic_util::Arc;
use utilities::{
    BlockDevicesMap, CharacterDevicesMap, FileSystemsArray, InodeMap, InternalFileSystem, PipeMap,
};

/// Policy controlling when read operations update a mounted file system's access time.
///
/// The policy applies to read-only opens: reads through a read-write handle
/// do not update the access time, so a read-write open that writes nothing
/// costs no metadata commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AccessTimePolicy {
    /// Never update the access time on read. Writes update the modification
    /// and status times on the first write of more than zero bytes after an
    /// open or a flush.
    Never,
    /// Update the access time on read only when it is older than the modification or status time, or older than 24 hours.
    #[default]
    Relative,
    /// Always update the access time on read, including directory opens.
    Always,
}

/// Mount-time options for a file system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MountOptions {
    pub access_time_policy: AccessTimePolicy,
}

impl MountOptions {
    pub const fn new() -> Self {
        Self {
            access_time_policy: AccessTimePolicy::Relative,
        }
    }

    pub const fn with_access_time_policy(mut self, access_time_policy: AccessTimePolicy) -> Self {
        self.access_time_policy = access_time_policy;
        self
    }
}

/// Create the virtual file system over `root_file_system`.
///
/// `node_generation` is the upper 32 bits of each device and pipe inode of this
/// start. A device node or a pipe node on a persistent file system stays after
/// a restart. The number makes sure that such a node does not name a device or
/// a pipe of this start. 0 becomes 1, because an inode with the upper half 0
/// comes from a system without this number.
///
/// The number must be different at each start. It does not have to be secret,
/// so a pseudorandom number is enough. With a constant, the removal of an old
/// node, or a mount over it, can free the entry of a device of this start. If
/// the read of the source fails, do not continue without a message.
pub fn initialize(
    task_manager: &'static task::Manager,
    users_manager: &'static users::Manager,
    time_manager: &'static time::Manager<'static>,
    root_file_system: impl FileSystemOperations + 'static,
    node_generation: u32,
) -> Result<VirtualFileSystem> {
    initialize_with_options(
        task_manager,
        users_manager,
        time_manager,
        root_file_system,
        node_generation,
        MountOptions::default(),
    )
}

/// [`initialize`] with mount options for the root file system.
pub fn initialize_with_options(
    task_manager: &'static task::Manager,
    users_manager: &'static users::Manager,
    time_manager: &'static time::Manager<'static>,
    root_file_system: impl FileSystemOperations + 'static,
    node_generation: u32,
    options: MountOptions,
) -> Result<VirtualFileSystem> {
    Ok(VirtualFileSystem::new_with_options(
        task_manager,
        users_manager,
        time_manager,
        root_file_system,
        node_generation,
        options,
    ))
}

/// The virtual file system.
///
pub struct VirtualFileSystem {
    task_manager: &'static task::Manager,
    users_manager: &'static users::Manager,
    time_manager: &'static time::Manager<'static>,
    /// Mounted file systems.
    file_systems: RwLock<CriticalSectionRawMutex, FileSystemsArray>,
    /// Roots on backends that use paths. The namespace lock serializes registration
    /// with mutations. The blocking lock also lets a dropped capability release its pin.
    path_pins: BlockingMutex<CriticalSectionRawMutex, RefCell<Vec<DirectoryPathPin>>>,
    /// Character devices.
    character_device: RwLock<CriticalSectionRawMutex, CharacterDevicesMap>,
    /// Block devices.
    block_device: RwLock<CriticalSectionRawMutex, BlockDevicesMap>,
    /// Pipes.
    pipes: RwLock<CriticalSectionRawMutex, PipeMap>,
    /// Set by [`Self::shutdown_storage`]; never cleared.
    writes_frozen: portable_atomic::AtomicBool,
    /// The upper half of each new device and pipe inode, never 0 (see
    /// [`initialize`]).
    node_generation: u32,
    /// Storage work charged by asynchronous operations that yield to the
    /// executor (see [`crate::cooperative`]). One byte, in the padding after
    /// `writes_frozen`.
    yield_budget: crate::cooperative::YieldBudget,
    /// References that closes which could not wait for their lock still owe (see
    /// [`Self::close_without_waiting`]). Given back by whoever takes that lock next to
    /// look at the counts. The mutex is never held across a wait.
    owed: BlockingMutex<CriticalSectionRawMutex, RefCell<alloc::vec::Vec<Owed>>>,
    /// Formattable block devices registered with
    /// [`Self::register_format_target`]. Empty unless the `storage-format`
    /// feature is enabled.
    #[cfg(feature = "storage-format")]
    format_targets: RwLock<CriticalSectionRawMutex, alloc::vec::Vec<format::FormatTarget>>,
}

struct DirectoryPathPin {
    file_system: &'static dyn FileSystemOperations,
    path: Arc<PathOwned>,
}

/// A directory used as the root of path lookups.
///
/// An open directory confines each lookup. With the `namespace_capability` feature,
/// the capability can also be the root of the namespace. That root needs no open
/// directory: it cannot move, and each path and each mount is below it.
pub struct DirectoryCapability<'a>(CapabilityRoot<'a>);

enum CapabilityRoot<'a> {
    #[cfg(feature = "namespace_capability")]
    Namespace(&'a VirtualFileSystem),
    Pinned(PinnedDirectory<'a>),
}

/// An open directory used as the root of confined path lookups.
struct PinnedDirectory<'a> {
    virtual_file_system: &'a VirtualFileSystem,
    path: Arc<PathOwned>,
    directory: crate::SynchronousDirectory<'a>,
    pins_path: bool,
}

impl VirtualFileSystem {
    pub fn task_manager(&self) -> &'static task::Manager {
        self.task_manager
    }

    pub fn users_manager(&self) -> &'static users::Manager {
        self.users_manager
    }

    /// New device and pipe inodes are above this number.
    fn inode_base(&self) -> ::file_system::Inode {
        ::file_system::Inode::from(self.node_generation) << 32
    }

    /// The cooperative yield budget (see [`crate::cooperative`]).
    pub(crate) fn yield_budget(&self) -> &crate::cooperative::YieldBudget {
        &self.yield_budget
    }

    /// Take the read lock of the mounted file systems for a path operation.
    /// Any due yield completes before the lock is polled, so the task holds
    /// no lock while it yields.
    #[inline(never)]
    fn read_file_systems(
        &self,
    ) -> impl Future<Output = RwLockReadGuard<'_, CriticalSectionRawMutex, FileSystemsArray>> {
        self.yield_budget.yield_then(1, self.file_systems.read())
    }

    /// Take the write lock of the mounted file systems for a path operation.
    /// Any due yield completes before the lock is polled, so the task holds
    /// no lock while it yields.
    #[inline(never)]
    fn write_file_systems(
        &self,
    ) -> impl Future<Output = RwLockWriteGuard<'_, CriticalSectionRawMutex, FileSystemsArray>> {
        self.yield_budget.yield_then(1, self.file_systems.write())
    }

    /// Create the virtual file system. See [`initialize`] for `node_generation`.
    pub fn new(
        task_manager: &'static task::Manager,
        users_manager: &'static users::Manager,
        time_manager: &'static time::Manager<'static>,
        root_file_system: impl FileSystemOperations + 'static,
        node_generation: u32,
    ) -> Self {
        Self::new_with_options(
            task_manager,
            users_manager,
            time_manager,
            root_file_system,
            node_generation,
            MountOptions::default(),
        )
    }

    /// [`Self::new`] with mount options for the root file system.
    pub fn new_with_options(
        task_manager: &'static task::Manager,
        users_manager: &'static users::Manager,
        time_manager: &'static time::Manager<'static>,
        root_file_system: impl FileSystemOperations + 'static,
        node_generation: u32,
        options: MountOptions,
    ) -> Self {
        let file_systems = vec![InternalFileSystem {
            reference_count: 1,
            is_mounted: true,
            identifier: utilities::ROOT_MOUNT_IDENTIFIER,
            mount_point: Path::ROOT.to_owned(),
            #[cfg(feature = "storage-format")]
            format_created: false,
            access_time_policy: options.access_time_policy,
            file_system: Box::leak(Box::new(root_file_system)),
        }];

        Self {
            task_manager,
            users_manager,
            time_manager,
            file_systems: RwLock::new(file_systems),
            path_pins: BlockingMutex::new(RefCell::new(Vec::new())),
            character_device: RwLock::new(InodeMap::new()),
            block_device: RwLock::new(InodeMap::new()),
            pipes: RwLock::new(InodeMap::new()),
            writes_frozen: portable_atomic::AtomicBool::new(false),
            node_generation: node_generation.max(1),
            yield_budget: crate::cooperative::YieldBudget::new(),
            owed: BlockingMutex::new(RefCell::new(alloc::vec::Vec::new())),
            #[cfg(feature = "storage-format")]
            format_targets: RwLock::new(alloc::vec::Vec::new()),
        }
    }

    /// Hold the namespace lock, the one path-based calls take, until `release` completes,
    /// and return its output. Tests use it to suspend a task with the lock held, as an open
    /// does while it waits for the task or user managers.
    #[cfg(feature = "test_harness")]
    pub async fn hold_namespace_lock<F: core::future::Future>(&self, release: F) -> F::Output {
        let _file_systems = self.file_systems.write().await;
        release.await
    }

    /// Hold the character device lock until `release` completes, and return its output.
    /// An open of a character device takes it while it holds the namespace lock, so tests
    /// use it to suspend a real open with the namespace lock held.
    #[cfg(feature = "test_harness")]
    pub async fn hold_character_device_lock<F: core::future::Future>(
        &self,
        release: F,
    ) -> F::Output {
        let _character_devices = self.character_device.write().await;
        release.await
    }
}
