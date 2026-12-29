//! The mount of peripheral device nodes.

use alloc::boxed::Box;
use file_system::{CharacterDevice, Path, Permissions};
use io_error::{Kind, Result};
use task::TaskIdentifier;
use users::GroupIdentifier;
use virtual_file_system::{ItemStatic, VirtualFileSystem, hierarchy::ignore_already_exists_error};

use crate::{PeripheralDevice, PeripheralHandle};

/// Mounts `handle` as a character device at `path`, for example `/devices/watchdog`, with
/// the default device permissions. For a node of a peripheral class use
/// [`DeviceClass::mount`], which applies the access of the class.
///
/// The virtual file system owns the handle only after a successful mount. When the
/// mount fails, for example with `AlreadyExists` on an occupied path, the function
/// drops the handle before it returns the error.
pub async fn mount_peripheral<H: PeripheralHandle + 'static>(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    path: impl AsRef<Path>,
    handle: H,
) -> Result<()> {
    mount_character_device(
        virtual_file_system,
        task,
        path.as_ref(),
        Box::new(PeripheralDevice::new(handle)),
        None,
        Permissions::DEVICE_DEFAULT,
    )
    .await
}

/// Mounts `device` with `group`, or with the primary group of the mounting user.
///
/// Not generic: a firmware with several peripheral classes has one copy (Core #1333).
async fn mount_character_device(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    path: &Path,
    device: Box<dyn CharacterDevice>,
    group: Option<GroupIdentifier>,
    permissions: Permissions,
) -> Result<()> {
    let device = Box::into_raw(device);
    // SAFETY: `device` comes from `Box::into_raw` above and stays allocated until the
    // `Box::from_raw` call below. The mount hands the reference to the virtual file system
    // only when it succeeds.
    let result = virtual_file_system
        .mount_static_with_access(
            task,
            path,
            ItemStatic::CharacterDevice(unsafe { &*device }),
            group,
            permissions,
        )
        .await;
    if result.is_err() {
        // SAFETY: The virtual file system keeps no reference to the device when the mount
        // fails. It registers the device only after its checks pass and removes the
        // registration when the creation of the node fails. Callers use the default
        // mount operation, which cannot fail after registration (core#1087). Dropping the
        // box drops the handle, so a controller releases its hardware.
        drop(unsafe { Box::from_raw(device) });
    }
    result
}

/// Where the nodes of a peripheral class are mounted, and who can open them.
pub trait DeviceClass: PeripheralHandle + Sized + 'static {
    /// The directory of the class, for example `/devices/adc`.
    const DIRECTORY: &'static Path;
    /// The group of the nodes. `None` selects the primary group of the mounting user.
    const GROUP: Option<GroupIdentifier> = None;
    const PERMISSIONS: Permissions = Permissions::DEVICE_DEFAULT;

    /// Mounts the handle with the name `name` in the directory of the class, for example
    /// `/devices/adc/adc0`, always with the access of the class. Creates `/devices` and the
    /// directory of the class when they do not exist.
    ///
    /// `name` must be a single path component, otherwise the result is `InvalidPath`. When
    /// the mount fails, the handle is dropped before the error is returned.
    fn mount(
        self,
        virtual_file_system: &VirtualFileSystem,
        task: TaskIdentifier,
        name: &str,
    ) -> impl Future<Output = Result<()>> {
        mount_in_directory(
            virtual_file_system,
            task,
            (Self::DIRECTORY, name),
            Box::new(PeripheralDevice::new(self)),
            Self::GROUP,
            Self::PERMISSIONS,
        )
    }
}

/// Not generic: a firmware with several peripheral classes has one copy.
pub(crate) async fn mount_in_directory(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    (directory, name): (&Path, &str),
    device: Box<dyn CharacterDevice>,
    group: Option<GroupIdentifier>,
    permissions: Permissions,
) -> Result<()> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
        return Err(Kind::InvalidPath);
    }
    let path = directory.join(name).ok_or(Kind::InvalidPath)?;

    for directory in [Path::DEVICES, directory] {
        ignore_already_exists_error(virtual_file_system.create_directory(task, &directory).await)?;
    }
    mount_character_device(
        virtual_file_system,
        task,
        path.as_ref(),
        device,
        group,
        permissions,
    )
    .await
}
