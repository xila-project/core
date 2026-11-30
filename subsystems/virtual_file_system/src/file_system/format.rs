use super::{MountOptions, VirtualFileSystem, utilities::InternalFileSystem};
use alloc::{borrow::ToOwned, boxed::Box};
use file_system::{
    AttributeFlags, Attributes, DirectBlockDevice, FileSystemOperations, Kind, Path, PathOwned,
};
use io_error::{Kind as ErrorKind, Result};
use task::TaskIdentifier;
use users::{UserIdentifier, names::ADMINISTRATOR_GROUP_NAME};

/// A format function that returns the new file system for the VFS to mount.
pub type FormatFunction =
    fn(&'static dyn DirectBlockDevice) -> Result<Box<dyn FileSystemOperations>>;

/// A device and file system kind that firmware permits users to format.
#[derive(Clone)]
pub struct FormatTarget {
    /// The canonical path of the mounted block device.
    pub device_path: PathOwned,
    /// The file system kind, for example `littlefs`.
    pub kind: &'static str,
    /// The canonical path of the existing directory for the new mount.
    pub mount_point: PathOwned,
    /// The registered block device. It must provide storage separate from the
    /// system volume and must not overlap storage used by another device.
    pub device: &'static dyn DirectBlockDevice,
    /// Formats the device and prepares the new file system, including its
    /// initial permissions. The function must not call back into the VFS.
    pub format: FormatFunction,
}

/// The file system kind and mount point after a successful format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatOutcome {
    pub kind: &'static str,
    pub mount_point: PathOwned,
}

impl VirtualFileSystem {
    /// Register a block device that firmware permits users to format.
    ///
    /// Both paths must be absolute, canonical and below the root. The kind
    /// cannot be empty. A device path and kind can be registered only once.
    pub async fn register_format_target(&self, target: FormatTarget) -> Result<()> {
        for path in [&target.device_path, &target.mount_point] {
            let path: &Path = path.as_ref();
            if !path.is_valid()
                || !path.is_absolute()
                || path.is_root()
                || path.as_str()[1..]
                    .split('/')
                    .any(|part| matches!(part, "" | "." | ".."))
            {
                return Err(ErrorKind::InvalidPath);
            }
        }
        if target.kind.is_empty() || target.mount_point == target.device_path {
            return Err(ErrorKind::InvalidArgument);
        }
        let mut targets = self.format_targets.write().await;
        if targets.iter().any(|registered| {
            registered.device_path == target.device_path && registered.kind == target.kind
        }) {
            return Err(ErrorKind::AlreadyExists);
        }
        targets.push(target);
        Ok(())
    }

    /// Format the registered device and mount the new file system.
    ///
    /// The caller must run as root or belong to the administrator group and
    /// must obtain confirmation before calling this destructive operation.
    /// The root volume, unrelated mounts, and live handles to the device,
    /// its file system or a detached mount prevent formatting. A format error
    /// leaves the volume unmounted if the previous mount was already detached.
    pub async fn format_block_device(
        &self,
        task: TaskIdentifier,
        device_path: impl AsRef<Path>,
        kind: &str,
    ) -> Result<FormatOutcome> {
        let device_path = device_path.as_ref();
        if !device_path.is_valid() || !device_path.is_absolute() || device_path.is_root() {
            return Err(ErrorKind::InvalidPath);
        }
        self.check_administrator(task).await?;

        let targets = self.format_targets.read().await;
        let target = targets
            .iter()
            .find(|target| {
                target.device_path.as_str() == device_path.as_str() && target.kind == kind
            })
            .ok_or(ErrorKind::NotFound)?;

        let mut file_systems = self.file_systems.write().await;
        if self.writes_frozen.load(portable_atomic::Ordering::Acquire) {
            return Err(ErrorKind::ResourceBusy);
        }
        self.settle_file_systems(&mut file_systems);

        let root = task::Manager::ROOT_TASK_IDENTIFIER;
        let (inode, device_mount) = {
            let mut resolved = self
                .resolve_path(
                    &file_systems,
                    device_path,
                    false,
                    false,
                    UserIdentifier::ROOT,
                    root,
                )
                .await?;
            let mut attributes =
                Attributes::new().set_mask(AttributeFlags::Kind | AttributeFlags::Inode);
            Self::target_attributes(&file_systems, &mut resolved, &mut attributes)?;
            if resolved.path.as_ref() != device_path
                || attributes.get_kind() != Some(&Kind::BlockDevice)
            {
                return Err(ErrorKind::Unsupported);
            }
            (
                *attributes.get_inode().ok_or(ErrorKind::StaleHandle)?,
                resolved.mount_index,
            )
        };

        let mount_point: &Path = target.mount_point.as_ref();
        let mut existing = None;
        for (index, mount) in file_systems.iter().enumerate() {
            if !mount.is_mounted {
                // Detached backends cannot report their backing device.
                if mount.reference_count > 1 {
                    return Err(ErrorKind::ResourceBusy);
                }
                continue;
            }
            let same_path = mount.mount_point.as_str() == mount_point.as_str();
            let same_device = mount.file_system.uses_block_device(target.device)?;
            if same_path || same_device {
                if !same_path
                    || !same_device
                    || index == device_mount
                    || mount.reference_count > 1
                    || Self::protects_mount(&file_systems, mount_point, false)
                {
                    return Err(ErrorKind::ResourceBusy);
                }
                existing = Some(index);
            }
        }
        if existing.is_none() {
            let mut resolved = self
                .resolve_path(
                    &file_systems,
                    mount_point,
                    false,
                    false,
                    UserIdentifier::ROOT,
                    root,
                )
                .await?;
            let mut attributes = Attributes::new().set_mask(AttributeFlags::Kind);
            Self::target_attributes(&file_systems, &mut resolved, &mut attributes)?;
            if resolved.path.as_ref() != mount_point
                || attributes.get_kind() != Some(&Kind::Directory)
            {
                return Err(ErrorKind::InvalidPath);
            }
        }

        let mut devices = self.block_device.write().await;
        self.settle_block_devices(&mut devices);
        let device = core::ptr::from_ref(target.device).cast::<()>();
        let registered = devices.get_mut(&inode).ok_or(ErrorKind::StaleHandle)?;
        if !core::ptr::eq(device, core::ptr::from_ref(registered.device).cast::<()>()) {
            return Err(ErrorKind::StaleHandle);
        }
        if devices.values_mut().any(|registered| {
            registered.reference_count > 1
                && core::ptr::eq(device, core::ptr::from_ref(registered.device).cast::<()>())
        }) {
            return Err(ErrorKind::ResourceBusy);
        }

        if let Some(index) = existing {
            let mount = &mut file_systems[index];
            mount.file_system.unmount()?;
            mount.is_mounted = false;
        }

        // Handles retain the backend address. Reclaim only format-created,
        // detached backends whose handles have all been released.
        file_systems.retain(|mount| {
            if mount.format_created && !mount.is_mounted && mount.reference_count == 1 {
                // The mount was allocated by Box::leak below. The namespace
                // lock excludes new handles and all previous handles are gone.
                let _ = unsafe { Box::from_raw(core::ptr::from_ref(mount.file_system).cast_mut()) };
                return false;
            }
            true
        });

        let file_system = (target.format)(target.device)?;
        file_system.mount()?;
        file_systems.push(InternalFileSystem {
            reference_count: 1,
            is_mounted: true,
            mount_point: mount_point.to_owned(),
            access_time_policy: MountOptions::default().access_time_policy,
            file_system: Box::leak(file_system),
            format_created: true,
        });

        Ok(FormatOutcome {
            kind: target.kind,
            mount_point: mount_point.to_owned(),
        })
    }

    /// Whether the task's user is root or a member of the administrator group.
    async fn check_administrator(&self, task: TaskIdentifier) -> Result<()> {
        let user = self
            .task_manager
            .get_user(task)
            .await
            .map_err(|_| ErrorKind::PermissionDenied)?;
        if user == UserIdentifier::ROOT {
            return Ok(());
        }
        let group = self
            .users_manager
            .get_group_identifier(ADMINISTRATOR_GROUP_NAME)
            .await
            .map_err(|_| ErrorKind::PermissionDenied)?;
        if self.users_manager.is_in_group(user, group).await {
            Ok(())
        } else {
            Err(ErrorKind::PermissionDenied)
        }
    }
}
