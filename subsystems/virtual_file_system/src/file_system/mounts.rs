use super::utilities::{
    InternalBlockDevice, InternalCharacterDevice, InternalFileSystem, InternalPipe, OWNERSHIP,
    attributes_equal, free_mount_identifier, is_normal,
};
use super::{MountOptions, VirtualFileSystem};
use crate::ItemStatic;
use crate::pipe::Pipe;
use ::file_system::{CharacterDevice, Permission, Permissions};
use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use file_system::{
    AttributeFlags, Attributes, FileSystemOperations, Inode, Kind, MountOperations, Path,
};
use io_error::Result;
use shared::future::{SingleCopy, single_copy};
use task::TaskIdentifier;
use users::{GroupIdentifier, UserIdentifier};

/// The access to the node of a mount.
struct NodeAccess {
    /// The primary group of the user of the task if absent.
    group: Option<GroupIdentifier>,
    permissions: Permissions,
    /// Use the node that an earlier mount left at the path.
    reuse_node: bool,
}

impl NodeAccess {
    const fn new(permissions: Permissions) -> Self {
        Self {
            group: None,
            permissions,
            reuse_node: false,
        }
    }
}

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
        self.mount_static_with_access_and_options(
            task,
            path.as_ref(),
            item,
            NodeAccess::new(Permissions::DEVICE_DEFAULT),
            options,
        )
        .await
    }

    pub async fn unmount(&self, path: impl AsRef<Path>, force: bool) -> Result<()> {
        self.unmount_inner(path.as_ref(), force).await
    }

    async fn unmount_inner(&self, path: &Path, force: bool) -> Result<()> {
        if !is_normal(path) || !path.is_absolute() || path.is_root() {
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
                self.release_device_node(Kind::BlockDevice, inode).await;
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
                self.release_device_node(Kind::CharacterDevice, inode).await;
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
        self.mount_static_with_access_and_options(
            task,
            path.as_ref(),
            item,
            NodeAccess::new(permissions),
            MountOptions::default(),
        )
        .await
    }

    /// Publish a mount with its final group and permissions, as
    /// [`Self::mount_static_with_permissions`] does for the permissions. Without
    /// `group`, the node has the primary group of the user of `task`.
    ///
    /// # Errors
    ///
    /// [`io_error::Kind::PermissionDenied`] if `group` is present and the user
    /// of `task` is not root, as in [`Self::set_ownership`].
    pub async fn mount_static_with_access(
        &self,
        task: TaskIdentifier,
        path: impl AsRef<Path>,
        item: ItemStatic,
        group: Option<GroupIdentifier>,
        permissions: Permissions,
    ) -> Result<()> {
        self.mount_static_with_access_and_options(
            task,
            path.as_ref(),
            item,
            NodeAccess {
                group,
                ..NodeAccess::new(permissions)
            },
            MountOptions::default(),
        )
        .await
    }

    /// Mount a character device and use again the node that an earlier mount
    /// left at the path.
    ///
    /// The node stays on a persistent file system after a restart. This method
    /// writes it only if its inode, owner, group or permissions change, so an
    /// unchanged start writes nothing to the storage. If the path has no node,
    /// this method creates one. For root, it also replaces an empty file, which
    /// holds no data.
    ///
    /// # Errors
    ///
    /// [`io_error::Kind::AlreadyExists`] if the path has a mount point or
    /// another entry: a directory, a link or a file with data or of unknown
    /// size. The entry does not change.
    /// [`io_error::Kind::PermissionDenied`] if the node belongs to another user
    /// and the user of `task` is not root.
    pub async fn mount_character_device_over_node(
        &self,
        task: TaskIdentifier,
        path: &Path,
        device: &'static dyn CharacterDevice,
        permissions: Permissions,
    ) -> Result<()> {
        self.mount_static_with_access_and_options(
            task,
            path,
            ItemStatic::CharacterDevice(device),
            NodeAccess {
                reuse_node: true,
                ..NodeAccess::new(permissions)
            },
            MountOptions::default(),
        )
        .await
    }

    /// Do as [`Self::mount_character_device_over_node`] does, with a `group` as in
    /// [`Self::mount_static_with_access`].
    ///
    /// # Errors
    ///
    /// The errors of these two methods.
    pub async fn mount_character_device_over_node_with_access(
        &self,
        task: TaskIdentifier,
        path: &Path,
        device: &'static dyn CharacterDevice,
        group: Option<GroupIdentifier>,
        permissions: Permissions,
    ) -> Result<()> {
        self.mount_static_with_access_and_options(
            task,
            path,
            ItemStatic::CharacterDevice(device),
            NodeAccess {
                group,
                permissions,
                reuse_node: true,
            },
            MountOptions::default(),
        )
        .await
    }

    #[inline(never)]
    fn mount_static_with_access_and_options(
        &self,
        task: TaskIdentifier,
        path: &Path,
        item: ItemStatic,
        access: NodeAccess,
        options: MountOptions,
    ) -> SingleCopy<impl Future<Output = Result<()>>> {
        single_copy(
            self.mount_static_with_access_and_options_body(task, path, item, access, options),
        )
    }

    async fn mount_static_with_access_and_options_body(
        &self,
        task: TaskIdentifier,
        path: &Path,
        item: ItemStatic,
        access: NodeAccess,
        options: MountOptions,
    ) -> Result<()> {
        if !is_normal(path) || !path.is_absolute() || path.is_root() {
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

        let NodeAccess {
            group: node_group,
            permissions,
            reuse_node,
        } = access;
        let (time, user, mut group) = self.get_time_user_group(task).await?;
        if let Some(node_group) = node_group {
            group = node_group;
            Self::authorize_metadata_change(user, user, &Attributes::new().set_group(group))?;
        }

        let mut ownership = Attributes::new().set_mask(OWNERSHIP);
        Self::get_attributes(
            parent_file_system.file_system,
            relative_path
                .go_parent()
                .ok_or(io_error::Kind::InvalidPath)?,
            &mut ownership,
        )?;
        self.check_attributes_permissions(&ownership, Permission::Write, user)?;

        let operations = item
            .as_mount_operations()
            .ok_or(io_error::Kind::BadDescriptor)?;
        let parent = parent_file_system.file_system;
        // Ask only for what an entry without stored attributes can also answer.
        let mask = if reuse_node {
            AttributeFlags::Kind | AttributeFlags::Size
        } else {
            AttributeFlags::Kind
        };
        let mut existing_attributes = Attributes::new().set_mask(mask);
        // The attributes of a node that this mount uses again.
        let mut node = None;
        let create_entry =
            match Self::get_attributes(parent, relative_path, &mut existing_attributes) {
                Ok(())
                    if matches!(item, ItemStatic::FileSystem(_))
                        && existing_attributes.get_kind() == Some(&Kind::Directory) =>
                {
                    false
                }
                Ok(())
                    if reuse_node
                        && existing_attributes.get_kind() == Some(&Kind::CharacterDevice) =>
                {
                    let mask = AttributeFlags::Inode
                        | AttributeFlags::User
                        | AttributeFlags::Group
                        | AttributeFlags::Permissions;
                    let mut attributes =
                        Attributes::new().set_mask(mask.intersection(parent.writable_attributes()));
                    Self::get_attributes(parent, relative_path, &mut attributes)?;
                    if user != UserIdentifier::ROOT && attributes.get_user() != Some(&user) {
                        return Err(io_error::Kind::PermissionDenied);
                    }
                    node = Some(attributes);
                    false
                }
                // An empty file holds no data. Only root replaces it, because
                // its owner can be unknown.
                Ok(())
                    if reuse_node
                        && user == UserIdentifier::ROOT
                        && existing_attributes.get_kind() == Some(&Kind::File)
                        && existing_attributes.get_size() == Some(&0) =>
                {
                    parent.remove(relative_path)?;
                    true
                }
                Ok(()) => return Err(io_error::Kind::AlreadyExists),
                Err(io_error::Kind::NotFound) => true,
                Err(error) => return Err(error),
            };

        // Take the device or pipe lock before the mount hook. Publication
        // then has no suspension point between the hook, node and registration.
        let mount = |kind, inode| -> Result<()> {
            operations.mount()?;
            if let Some(node) = &node {
                let attributes = Attributes::new()
                    .set_user(user)
                    .set_group(group)
                    .set_permissions(permissions)
                    .set_inode(inode)
                    .set_mask(node.get_mask());
                // No write to the storage if the node is already correct.
                if attributes_equal(node, &attributes) {
                    return Ok(());
                }
                let result =
                    FileSystemOperations::set_attributes(parent, relative_path, &attributes);
                if result.is_err() {
                    undo_mount(operations, path);
                }
                return result;
            }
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
                undo_mount(operations, path);
            }
            result
        };

        match item {
            ItemStatic::BlockDevice(device) => {
                let mut devices = self.block_device.write().await;
                self.settle_block_devices(&mut devices);
                let inode = devices
                    .allocate_inode(self.inode_base())
                    .ok_or(io_error::Kind::NoSpace)?;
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
                let previous = node.as_ref().and_then(|node| node.get_inode().copied());
                // Keep the inode of the node, if no other device has it. An
                // inode without a generation can be on more than one old node.
                let inode = previous
                    .filter(|inode| {
                        *inode > Inode::from(u32::MAX) && devices.get_mut(inode).is_none()
                    })
                    .or_else(|| devices.allocate_inode(self.inode_base()))
                    .ok_or(io_error::Kind::NoSpace)?;
                mount(Kind::CharacterDevice, inode)?;
                devices.insert(
                    inode,
                    InternalCharacterDevice {
                        reference_count: 1,
                        device,
                    },
                );
                drop(devices);
                // The node now names this device and no longer the previous one.
                if let Some(previous) = previous.filter(|previous| *previous != inode) {
                    self.release_device_node(Kind::CharacterDevice, previous)
                        .await;
                }
            }
            ItemStatic::FileSystem(file_system) => {
                let identifier = free_mount_identifier(&file_systems)?;
                mount(Kind::Directory, 0)?;
                file_systems.push(InternalFileSystem {
                    reference_count: 1,
                    is_mounted: true,
                    identifier,
                    mount_point: path.to_owned(),
                    #[cfg(feature = "storage-format")]
                    format_created: false,
                    access_time_policy: options.access_time_policy,
                    file_system,
                });
            }
            ItemStatic::Pipe(ref pipe) => {
                let mut pipes = self.pipes.write().await;
                let inode = pipes
                    .allocate_inode(self.inode_base())
                    .ok_or(io_error::Kind::NoSpace)?;
                mount(Kind::Pipe, inode)?;
                pipes.insert(inode, InternalPipe { pipe: pipe.clone() });
            }
            _ => return Err(io_error::Kind::BadDescriptor),
        }

        Ok(())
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

/// Restore the backend after a mount whose node cannot be written.
fn undo_mount(operations: &dyn MountOperations, path: &Path) {
    match operations.unmount() {
        Ok(()) | Err(io_error::Kind::Unsupported) => {}
        Err(error) => log::error!("Cannot undo mount at {path:?}: {error:?}"),
    }
}
