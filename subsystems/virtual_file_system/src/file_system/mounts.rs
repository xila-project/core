use super::utilities::{
    InternalBlockDevice, InternalCharacterDevice, InternalFileSystem, InternalPipe,
};
use super::{MountOptions, VirtualFileSystem};
use crate::ItemStatic;
use crate::pipe::Pipe;
use ::file_system::{BlockDevice, CharacterDevice, Permission, Permissions};
use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use file_system::{AttributeFlags, Attributes, FileSystemOperations, Kind, MountOperations, Path};
use io_error::Result;
use shared::future::{SingleCopy, single_copy};
use task::TaskIdentifier;

impl VirtualFileSystem {
    /// Free each mounted file system. This does not flush the backing devices:
    /// for a system shutdown, use [`Self::shutdown_storage`].
    ///
    /// No file system stays mounted, so a later path operation panics.
    ///
    /// # Safety
    ///
    /// Each mounted file system must own its memory: mounted with
    /// [`Self::new`], [`Self::mount_file_system`] or
    /// [`Self::mount_file_system_with_options`], not with a static reference.
    /// No file and no directory of these file systems can be open, and none
    /// can be used after this call.
    pub async unsafe fn uninitialize(&self) {
        let mut file_systems = self.file_systems.write().await;

        for internal_file_system in file_systems.drain(..) {
            // SAFETY: the caller keeps the contract above.
            let _: Box<dyn FileSystemOperations> =
                unsafe { Box::from_raw(internal_file_system.file_system as *const _ as *mut _) };
        }
    }

    /// Commit and unmount every mounted filesystem for a system shutdown.
    ///
    /// Requires quiescence: if any filesystem still has an open file or
    /// directory, nothing changes and `ResourceBusy` is returned. Otherwise
    /// new writes are frozen for good, then mounts are unmounted deepest first
    /// with the root last; each filesystem flushes its backing device. The
    /// first failure is returned and the remaining mounts stay mounted (and
    /// readable) for diagnosis. Nothing is deallocated: tasks that still hold
    /// static references keep valid memory.
    pub async fn shutdown_storage(&self) -> Result<()> {
        let mut file_systems = self.file_systems.write().await;
        self.settle_file_systems(&mut file_systems);
        if file_systems
            .iter()
            .any(|file_system| file_system.reference_count > 1)
        {
            return Err(io_error::Kind::ResourceBusy);
        }
        self.writes_frozen
            .store(true, portable_atomic::Ordering::Release);
        // A nested mount point is always longer than the mount containing it.
        // Each pass unmounts the mounted entry with the longest mount point.
        // The first entry wins for equal lengths, so a failure leaves the same
        // mounts readable. The mount table is small: a selection loop avoids
        // an index vector and the slice sort code.
        loop {
            let mut deepest: Option<(usize, usize)> = None;
            for (index, file_system) in file_systems.iter().enumerate() {
                let length = file_system.mount_point.as_str().len();
                if file_system.is_mounted && deepest.is_none_or(|(_, longest)| length > longest) {
                    deepest = Some((index, length));
                }
            }
            let Some((index, _)) = deepest else {
                return Ok(());
            };
            let file_system = &mut file_systems[index];
            file_system.file_system.unmount()?;
            file_system.is_mounted = false;
        }
    }

    /// Whether a file system is mounted at `path`, an absolute path without
    /// symbolic links. Recursive removals use it to stay on one file system.
    pub async fn is_mount_point(&self, path: &Path) -> bool {
        self.file_systems.read().await.iter().any(|file_system| {
            let mount_point: &Path = file_system.mount_point.as_ref();
            file_system.is_mounted && mount_point == path
        })
    }

    /// Mount a file system at a given mount point.
    pub async fn mount_file_system(
        &'static self,
        file_system: impl FileSystemOperations + 'static,
        path: impl AsRef<Path>,
        task: TaskIdentifier,
    ) -> Result<()> {
        self.mount_file_system_with_options(file_system, path, task, MountOptions::default())
            .await
    }

    /// Mount a file system at a given mount point with explicit mount options.
    pub async fn mount_file_system_with_options(
        &self,
        file_system: impl FileSystemOperations + 'static,
        path: impl AsRef<Path>,
        task: TaskIdentifier,
        options: MountOptions,
    ) -> Result<()> {
        let item = ItemStatic::FileSystem(Box::leak(Box::new(file_system)));
        self.mount_static_with_permissions_and_options(
            task,
            path.as_ref(),
            item,
            Permissions::DEVICE_DEFAULT,
            options,
        )
        .await
    }

    pub async fn unmount(&self, path: impl AsRef<Path>, force: bool) -> Result<()> {
        self.unmount_inner(path.as_ref(), force).await
    }

    async fn unmount_inner(&self, path: &Path, force: bool) -> Result<()> {
        if !path.is_valid() || !path.is_absolute() || path.is_root() {
            return Err(io_error::Kind::InvalidPath);
        }

        let mut file_systems = self.write_file_systems().await;
        self.settle_file_systems(&mut file_systems);

        if Self::protects_mount(&file_systems, path, false) {
            return Err(io_error::Kind::ResourceBusy);
        }

        let parent_path = path.go_parent().ok_or(io_error::Kind::InvalidPath)?;

        let (underlying_file_system, _, _) =
            Self::get_file_system_from_path(&file_systems, parent_path)?; // Get the file system identifier and the relative path
        let relative_path = path
            .strip_prefix_absolute(&underlying_file_system.mount_point)
            .ok_or(io_error::Kind::InvalidPath)?;

        let mut attributes =
            Attributes::new().set_mask(AttributeFlags::Kind | AttributeFlags::Inode);
        Self::get_attributes(
            underlying_file_system.file_system,
            relative_path,
            &mut attributes,
        )?;

        let kind = attributes.get_kind().ok_or(io_error::Kind::InputOutput)?;
        let inode = *attributes.get_inode().ok_or(io_error::Kind::InputOutput)?;

        match kind {
            Kind::Directory => {
                let mountpoint_index = file_systems
                    .iter()
                    .position(|file_system| {
                        let mount_point: &Path = file_system.mount_point.as_ref();
                        file_system.is_mounted && mount_point == path
                    })
                    .ok_or(io_error::Kind::InvalidPath)?;
                let file_system = &file_systems[mountpoint_index];

                if file_system.reference_count > 1 && !force {
                    return Err(io_error::Kind::ResourceBusy);
                }

                // Unmount only removes the overlay; the original directory
                // (including hidden contents) belongs to the underlying namespace.
                file_system.file_system.unmount()?;
                file_systems[mountpoint_index].is_mounted = false;
            }
            Kind::BlockDevice => {
                let mut block_devices = self.block_device.write().await;
                self.settle_block_devices(&mut block_devices);
                let device = block_devices
                    .get_mut(&inode)
                    .ok_or(io_error::Kind::StaleHandle)?;

                if device.reference_count > 1 && !force {
                    return Err(io_error::Kind::ResourceBusy);
                }

                Self::unmount_device(
                    device.device,
                    underlying_file_system.file_system,
                    relative_path,
                )?;
                drop(block_devices);
                self.release_device_node(
                    underlying_file_system.file_system,
                    Kind::BlockDevice,
                    inode,
                )
                .await;
            }
            Kind::CharacterDevice => {
                let mut character_devices = self.character_device.write().await;
                self.settle_character_devices(&mut character_devices);
                let device = character_devices
                    .get_mut(&inode)
                    .ok_or(io_error::Kind::StaleHandle)?;

                if device.reference_count > 1 && !force {
                    return Err(io_error::Kind::ResourceBusy);
                }

                Self::unmount_device(
                    device.device,
                    underlying_file_system.file_system,
                    relative_path,
                )?;
                drop(character_devices);
                self.release_device_node(
                    underlying_file_system.file_system,
                    Kind::CharacterDevice,
                    inode,
                )
                .await;
            }
            _ => {
                return Err(io_error::Kind::Unsupported);
            }
        }

        Ok(())
    }

    fn unmount_device(
        device: &dyn MountOperations,
        parent: &dyn FileSystemOperations,
        path: &Path,
    ) -> Result<()> {
        device.unmount()?;
        if let Err(error) = parent.remove(path) {
            if let Err(restore_error) = device.mount() {
                log::error!("Cannot restore device mount at {path:?}: {restore_error:?}");
            }
            return Err(error);
        }
        Ok(())
    }

    pub async fn mount_static(
        &self,
        task: TaskIdentifier,
        path: impl AsRef<Path>,
        item: ItemStatic,
    ) -> Result<()> {
        self.mount_static_with_permissions(task, path, item, Permissions::DEVICE_DEFAULT)
            .await
    }

    /// Publish a mount with its final permissions under the namespace lock.
    /// Sensitive devices must not become briefly accessible with default modes.
    pub async fn mount_static_with_permissions(
        &self,
        task: TaskIdentifier,
        path: impl AsRef<Path>,
        item: ItemStatic,
        permissions: Permissions,
    ) -> Result<()> {
        self.mount_static_with_permissions_and_options(
            task,
            path.as_ref(),
            item,
            permissions,
            MountOptions::default(),
        )
        .await
    }

    #[inline(never)]
    fn mount_static_with_permissions_and_options(
        &self,
        task: TaskIdentifier,
        path: &Path,
        item: ItemStatic,
        permissions: Permissions,
        options: MountOptions,
    ) -> SingleCopy<impl Future<Output = Result<()>>> {
        single_copy(self.mount_static_with_permissions_and_options_body(
            task,
            path,
            item,
            permissions,
            options,
        ))
    }

    async fn mount_static_with_permissions_and_options_body(
        &self,
        task: TaskIdentifier,
        path: &Path,
        item: ItemStatic,
        permissions: Permissions,
        options: MountOptions,
    ) -> Result<()> {
        if !path.is_valid() || !path.is_absolute() || path.is_root() {
            return Err(io_error::Kind::InvalidPath);
        }

        let mut file_systems = self.write_file_systems().await; // Get the file systems

        if file_systems.iter().any(|file_system| {
            let mount_point: &Path = file_system.mount_point.as_ref();
            file_system.is_mounted && mount_point == path
        }) {
            return Err(io_error::Kind::AlreadyExists);
        }

        let (parent_file_system, relative_path, _) =
            Self::get_mutable_file_system_from_path(&mut file_systems, path)?; // Get the file system identifier and the relative path

        let (time, user, group) = self.get_time_user_group(task).await?;

        self.check_permissions(
            parent_file_system.file_system,
            relative_path
                .go_parent()
                .ok_or(io_error::Kind::InvalidPath)?,
            Permission::Write,
            user,
            task,
        )?;

        let operations = item
            .as_mount_operations()
            .ok_or(io_error::Kind::BadDescriptor)?;
        let parent = parent_file_system.file_system;
        let mut existing_attributes = Attributes::new().set_mask(AttributeFlags::Kind);
        let create_entry =
            match Self::get_attributes(parent, relative_path, &mut existing_attributes) {
                Ok(())
                    if matches!(item, ItemStatic::FileSystem(_))
                        && existing_attributes.get_kind() == Some(&Kind::Directory) =>
                {
                    false
                }
                Ok(()) => return Err(io_error::Kind::AlreadyExists),
                Err(io_error::Kind::NotFound) => true,
                Err(error) => return Err(error),
            };

        // Take the device or pipe lock before the mount hook. Publication
        // then has no suspension point between the hook, node and registration.
        let mount = |kind, inode| -> Result<()> {
            operations.mount()?;
            if !create_entry {
                return Ok(());
            }

            let attributes = Attributes::new()
                .set_user(user)
                .set_group(group)
                .set_creation(time)
                .set_modification(time)
                .set_access(time)
                .set_status(time)
                .set_kind(kind)
                .set_permissions(permissions)
                .set_inode(inode);
            let mask = attributes
                .get_mask()
                .intersection(parent.writable_attributes());
            let attributes = attributes.set_mask(mask);
            let result = if kind == Kind::Directory {
                parent.create_directory(relative_path, &attributes)
            } else {
                parent.create_file(relative_path, &attributes)
            };
            if result.is_err() {
                // Node creation can fail after a successful mount hook.
                // Restore the backend if it supports unmounting.
                match operations.unmount() {
                    Ok(()) | Err(io_error::Kind::Unsupported) => {}
                    Err(error) => log::error!("Cannot undo mount at {path:?}: {error:?}"),
                }
            }
            result
        };

        match item {
            ItemStatic::BlockDevice(device) => {
                let mut devices = self.block_device.write().await;
                self.settle_block_devices(&mut devices);
                let inode = devices.allocate_inode().ok_or(io_error::Kind::NoSpace)?;
                mount(Kind::BlockDevice, inode)?;
                devices.insert(
                    inode,
                    InternalBlockDevice {
                        reference_count: 1,
                        device,
                        #[cfg(feature = "storage-format")]
                        node_removed: false,
                    },
                );
            }
            ItemStatic::CharacterDevice(device) => {
                let mut devices = self.character_device.write().await;
                self.settle_character_devices(&mut devices);
                let inode = devices.allocate_inode().ok_or(io_error::Kind::NoSpace)?;
                mount(Kind::CharacterDevice, inode)?;
                devices.insert(
                    inode,
                    InternalCharacterDevice {
                        reference_count: 1,
                        device,
                    },
                );
            }
            ItemStatic::FileSystem(file_system) => {
                mount(Kind::Directory, 0)?;
                file_systems.push(InternalFileSystem {
                    reference_count: 1,
                    is_mounted: true,
                    mount_point: path.to_owned(),
                    #[cfg(feature = "storage-format")]
                    format_created: false,
                    access_time_policy: options.access_time_policy,
                    file_system,
                });
            }
            ItemStatic::Pipe(ref pipe) => {
                let mut pipes = self.pipes.write().await;
                let inode = pipes.allocate_inode().ok_or(io_error::Kind::NoSpace)?;
                mount(Kind::Pipe, inode)?;
                pipes.insert(inode, InternalPipe { pipe: pipe.clone() });
            }
            _ => return Err(io_error::Kind::BadDescriptor),
        }

        Ok(())
    }

    pub async fn mount_block_device(
        &self,
        task: TaskIdentifier,
        path: impl AsRef<Path>,
        device: impl BlockDevice + 'static,
    ) -> Result<()> {
        self.mount_static(
            task,
            path,
            ItemStatic::BlockDevice(Box::leak(Box::new(device))),
        )
        .await
    }

    pub async fn mount_character_device(
        &self,
        task: TaskIdentifier,
        path: impl AsRef<Path>,
        device: impl CharacterDevice + 'static,
    ) -> Result<()> {
        self.mount_static(
            task,
            path,
            ItemStatic::CharacterDevice(Box::leak(Box::new(device))),
        )
        .await
    }

    pub async fn create_named_pipe(
        &self,
        path: &impl AsRef<Path>,
        size: usize,
        task: TaskIdentifier,
    ) -> Result<()> {
        self.create_named_pipe_inner(path.as_ref(), size, task)
            .await
    }

    async fn create_named_pipe_inner(
        &self,
        path: &Path,
        size: usize,
        task: TaskIdentifier,
    ) -> Result<()> {
        if size == 0 {
            return Err(io_error::Kind::InvalidArgument);
        }
        self.mount_static(
            task,
            path,
            ItemStatic::Pipe(portable_atomic_util::Arc::new(Pipe::new(size))),
        )
        .await
    }
}
