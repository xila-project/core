//! Mount helper for peripheral device nodes.

use alloc::boxed::Box;
use file_system::{CharacterDevice, Path, Permissions};
use io_error::Result;
use task::TaskIdentifier;
use users::GroupIdentifier;
use virtual_file_system::{ItemStatic, VirtualFileSystem};

use crate::{PeripheralDevice, PeripheralHandle};

/// Mounts `handle` as a character device at `path`, for example
/// `/devices/uart/uart0`, with the default device permissions. The caller
/// chooses the class directory; this helper adds no permission policy beyond
/// the VFS mount defaults.
pub async fn mount_peripheral<H: PeripheralHandle + 'static>(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    path: impl AsRef<Path>,
    handle: H,
) -> Result<()> {
    mount_peripheral_with_permissions(
        virtual_file_system,
        task,
        path,
        handle,
        Permissions::DEVICE_DEFAULT,
    )
    .await
}

/// Mounts `handle` as a character device at `path` with explicit `permissions`,
/// for device classes whose writes are reserved to the mounting user (for
/// example the real-time clock with [`Permissions::PRIVILEGED_DEVICE`]).
///
/// The virtual file system owns the handle only after a successful mount. When the
/// mount fails, for example with `AlreadyExists` on an occupied path, the function
/// drops the handle before it returns the error.
pub async fn mount_peripheral_with_permissions<H: PeripheralHandle + 'static>(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    path: impl AsRef<Path>,
    handle: H,
    permissions: Permissions,
) -> Result<()> {
    mount_character_device(
        virtual_file_system,
        task,
        path.as_ref(),
        Box::new(PeripheralDevice::new(handle)),
        None,
        permissions,
    )
    .await
}

/// Mounts `device` with `group`, or with the primary group of the mounting user.
///
/// Not generic: a firmware with several peripheral classes has one copy (Core #1333).
pub(crate) async fn mount_character_device(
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

#[cfg(any(
    feature = "adc",
    feature = "can",
    feature = "dac",
    feature = "gpio",
    feature = "human-interface",
    feature = "i2s",
    feature = "led-strip",
    feature = "one_wire",
    feature = "pwm",
    feature = "sensor",
    feature = "uart",
    feature = "usb-device",
))]
pub(crate) fn device_path(directory: &Path, name: &str) -> Result<file_system::PathOwned> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
        return Err(io_error::Kind::InvalidPath);
    }

    directory.join(name).ok_or(io_error::Kind::InvalidPath)
}

#[cfg(any(
    feature = "adc",
    feature = "can",
    feature = "dac",
    feature = "gpio",
    feature = "human-interface",
    feature = "i2s",
    feature = "led-strip",
    feature = "one_wire",
    feature = "pwm",
    feature = "real-time-clock",
    feature = "sensor",
    feature = "uart",
    feature = "usb-device",
))]
pub(crate) async fn prepare_device_directory(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    directory: &Path,
) -> Result<()> {
    use virtual_file_system::hierarchy::ignore_already_exists_error;

    ignore_already_exists_error(
        virtual_file_system
            .create_directory(task, &Path::DEVICES)
            .await,
    )?;
    ignore_already_exists_error(virtual_file_system.create_directory(task, &directory).await)
}
