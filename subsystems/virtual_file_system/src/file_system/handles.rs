use super::VirtualFileSystem;
use super::utilities::{BlockDevicesMap, CharacterDevicesMap, FileSystemsArray, LookupRoot};
use crate::pipe::Pipe;
use crate::{File, ItemStatic};
use ::file_system::{CreateFlags, Permission, Permissions};
use alloc::boxed::Box;
use core::{future::Future, pin::Pin, ptr};
use file_system::{
    AccessFlags, AttributeFlags, Attributes, BaseOperations, Context, FileSystemOperations, Flags,
    Inode, Kind, Path, StateFlags, Statistics,
};
use io_error::Result;
use shared::future::{SingleCopy, single_copy};
use task::TaskIdentifier;

type OpenWithRootResult<'file> = Result<(File<'file>, Option<Statistics>)>;

/// One reference a close gave back without its lock: a file system by address, as
/// `ptr::eq` on the registered object compares it, or a device by the inode of the entry
/// its opening took the reference on (two mounted devices may share a pointer).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Owed {
    FileSystem(usize),
    BlockDevice(Inode),
    CharacterDevice(Inode),
}

impl Owed {
    /// What closing `item` gives back, if anything (a pipe owes nothing). A device needs
    /// the inode its opening took the reference on.
    fn of(item: &ItemStatic, device_inode: Option<Inode>) -> Result<Option<Self>> {
        Ok(match item {
            ItemStatic::File(file_system) | ItemStatic::Directory(file_system) => Some(
                Self::FileSystem(ptr::from_ref(*file_system).cast::<()>().addr()),
            ),
            ItemStatic::BlockDevice(_) => Some(Self::BlockDevice(
                device_inode.ok_or(io_error::Kind::BadDescriptor)?,
            )),
            ItemStatic::CharacterDevice(_) => Some(Self::CharacterDevice(
                device_inode.ok_or(io_error::Kind::BadDescriptor)?,
            )),
            ItemStatic::Pipe(_) => None,
            ItemStatic::FileSystem(_) => return Err(io_error::Kind::BadDescriptor),
        })
    }
}

/// Give back one reference to the file system at `address`. False if it is not mounted.
fn release_file_system(file_systems: &mut FileSystemsArray, address: usize) -> bool {
    file_systems
        .iter_mut()
        .find(|file_system| ptr::from_ref(file_system.file_system).cast::<()>().addr() == address)
        .map(|file_system| {
            file_system.reference_count = file_system.reference_count.saturating_sub(1)
        })
        .is_some()
}

// The node of a device holds one reference, and each open holds one. The entry
// goes with the last one. Its inode is then free for the next device.
fn release_block_device(devices: &mut BlockDevicesMap, inode: Inode) -> bool {
    let Some(device) = devices.get_mut(&inode) else {
        return false;
    };
    device.reference_count = device.reference_count.saturating_sub(1);
    if device.reference_count == 0 {
        devices.remove(&inode);
    }
    true
}

fn release_character_device(devices: &mut CharacterDevicesMap, inode: Inode) -> bool {
    let Some(device) = devices.get_mut(&inode) else {
        return false;
    };
    device.reference_count = device.reference_count.saturating_sub(1);
    if device.reference_count == 0 {
        devices.remove(&inode);
    }
    true
}

impl VirtualFileSystem {
    pub(super) fn settle_file_systems(&self, file_systems: &mut FileSystemsArray) {
        self.settle_kind(|entry| match entry {
            Owed::FileSystem(address) => Some(release_file_system(file_systems, address)),
            _ => None,
        });
    }

    pub(super) fn settle_block_devices(&self, devices: &mut BlockDevicesMap) {
        self.settle_kind(|entry| match entry {
            Owed::BlockDevice(address) => Some(release_block_device(devices, address)),
            _ => None,
        });
    }

    pub(super) fn settle_character_devices(&self, devices: &mut CharacterDevicesMap) {
        self.settle_kind(|entry| match entry {
            Owed::CharacterDevice(address) => Some(release_character_device(devices, address)),
            _ => None,
        });
    }

    /// Release the reference of a device node that left `file_system`. Does
    /// nothing for the other kinds, and for a file system that stores inodes.
    pub(super) async fn release_device_node(
        &self,
        file_system: &dyn FileSystemOperations,
        kind: Kind,
        inode: Inode,
    ) {
        // A stored node can be from an earlier start and have the inode of
        // another device.
        if file_system
            .persistent_attributes()
            .contains(AttributeFlags::Inode)
        {
            return;
        }
        match kind {
            Kind::BlockDevice => {
                let mut devices = self.block_device.write().await;
                self.settle_block_devices(&mut devices);
                #[cfg(feature = "storage-format")]
                if let Some(device) = devices.get_mut(&inode) {
                    device.node_removed = true;
                }
                release_block_device(&mut devices, inode);
            }
            Kind::CharacterDevice => {
                let mut devices = self.character_device.write().await;
                self.settle_character_devices(&mut devices);
                release_character_device(&mut devices, inode);
            }
            _ => {}
        }
    }

    /// Give back the owed references `release` handles (it returns `Some` for those), keep
    /// the others, and free the queue once it is empty.
    fn settle_kind(&self, mut release: impl FnMut(Owed) -> Option<bool>) {
        self.owed.lock(|owed| {
            let mut owed = owed.borrow_mut();
            if owed.is_empty() {
                return;
            }
            // A reference whose object was unmounted meanwhile has nothing left to give.
            owed.retain(|entry| release(*entry).is_none());
            if owed.is_empty() {
                *owed = alloc::vec::Vec::new();
            }
        });
    }

    /// Check the caller's parent-directory authorization for creating a file.
    /// Resolves paths exactly as a nonexclusive create would, without creating
    /// or opening a file. This is a UI preflight, not a reservation: the actual
    /// create must still enforce access when it executes.
    pub fn check_create_file_access<'a>(
        &'a self,
        task: TaskIdentifier,
        path: &'a impl AsRef<Path>,
    ) -> impl core::future::Future<Output = Result<()>> + 'a {
        self.check_create_file_access_inner(task, path.as_ref())
    }

    async fn check_create_file_access_inner(
        &self,
        task: TaskIdentifier,
        path: &Path,
    ) -> Result<()> {
        let user = self.task_manager.get_user(task)?;
        let file_systems = self.read_file_systems().await;
        let mut resolved = self.resolve_path(&file_systems, path, true, true, user, task)?;
        if resolved.path.is_root() {
            return Err(io_error::Kind::InvalidPath);
        }
        self.check_target_parent_permissions(
            &file_systems,
            &mut resolved,
            Permission::Write | Permission::Execute,
            user,
            task,
        )
    }

    pub fn open<'a>(
        &'a self,
        path: &impl AsRef<Path>,
        flags: Flags,
        task: TaskIdentifier,
    ) -> impl Future<Output = Result<File<'a>>> {
        self.open_path(path.as_ref(), flags, task, Permissions::FILE_DEFAULT)
    }

    /// Open a file; a file that the call creates gets `permissions` instead of
    /// `Permissions::FILE_DEFAULT`, from its creation on. An existing file
    /// keeps its permissions.
    pub fn open_with_permissions<'a>(
        &'a self,
        path: &impl AsRef<Path>,
        flags: Flags,
        task: TaskIdentifier,
        permissions: Permissions,
    ) -> impl Future<Output = Result<File<'a>>> {
        self.open_path(path.as_ref(), flags, task, permissions)
    }

    #[inline(never)]
    fn open_path<'a>(
        &'a self,
        path: &Path,
        flags: Flags,
        task: TaskIdentifier,
        permissions: Permissions,
    ) -> SingleCopy<impl Future<Output = Result<File<'a>>>> {
        single_copy(self.open_path_body(path, flags, task, permissions))
    }

    async fn open_path_body<'a>(
        &'a self,
        path: &Path,
        flags: Flags,
        task: TaskIdentifier,
        permissions: Permissions,
    ) -> Result<File<'a>> {
        self.open_with_root(path, flags, task, None, true, permissions, false)
            .await
            .map(|(file, _)| file)
    }

    /// Open a file, controlling whether a final symbolic link is followed.
    pub async fn open_with_lookup<'a>(
        &'a self,
        path: &impl AsRef<Path>,
        flags: Flags,
        task: TaskIdentifier,
        follow_final: bool,
    ) -> Result<File<'a>> {
        self.open_with_root(
            path.as_ref(),
            flags,
            task,
            None,
            follow_final,
            Permissions::FILE_DEFAULT,
            false,
        )
        .await
        .map(|(file, _)| file)
    }

    /// Resolve relative paths beneath the supplied root directory.
    pub async fn open_beneath<'a>(
        &'a self,
        path: &impl AsRef<Path>,
        flags: Flags,
        task: TaskIdentifier,
        root: &Path,
    ) -> Result<File<'a>> {
        self.open_with_root(
            path.as_ref(),
            flags,
            task,
            Some(LookupRoot::Path(root)),
            true,
            Permissions::FILE_DEFAULT,
            false,
        )
        .await
        .map(|(file, _)| file)
    }

    /// Resolve relative paths beneath the supplied root directory, atomically
    /// enforcing `follow_final` for the final component under the namespace lock.
    pub async fn open_beneath_with_lookup<'a>(
        &'a self,
        path: &impl AsRef<Path>,
        flags: Flags,
        task: TaskIdentifier,
        root: &Path,
        follow_final: bool,
    ) -> Result<File<'a>> {
        self.open_with_root(
            path.as_ref(),
            flags,
            task,
            Some(LookupRoot::Path(root)),
            follow_final,
            Permissions::FILE_DEFAULT,
            false,
        )
        .await
        .map(|(file, _)| file)
    }

    // Erase the future here so callers share one poll function.
    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    pub(super) fn open_with_root<'file, 'request>(
        &'file self,
        requested_path: &'request Path,
        flags: Flags,
        task: TaskIdentifier,
        root: Option<LookupRoot<'request>>,
        follow_final: bool,
        create_permissions: Permissions,
        include_statistics: bool,
    ) -> Pin<Box<dyn Future<Output = OpenWithRootResult<'file>> + Send + Sync + 'request>>
    where
        'file: 'request,
    {
        Box::pin(self.open_with_root_inner(
            requested_path,
            flags,
            task,
            root,
            follow_final,
            create_permissions,
            include_statistics,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    async fn open_with_root_inner<'a>(
        &'a self,
        requested_path: &Path,
        flags: Flags,
        task: TaskIdentifier,
        root: Option<LookupRoot<'_>>,
        follow_final: bool,
        create_permissions: Permissions,
        include_statistics: bool,
    ) -> OpenWithRootResult<'a> {
        let authority = self.task_manager.authority(task)?;

        let mut file_systems = self.write_file_systems().await;

        let user = self.task_manager.get_user(task)?;
        let group = self.users_manager.get_user_primary_group(user)?;
        let time = self.get_time();
        let (mode, open, _) = flags.split();

        if (open.contains(CreateFlags::Truncate) || flags.get_state().contains(StateFlags::Append))
            && !mode.contains(AccessFlags::Write)
        {
            return Err(io_error::Kind::InvalidFlags);
        }
        let exclusive_create =
            open.contains(CreateFlags::Create) && open.contains(CreateFlags::Exclusive);
        let mut resolved = self.resolve_path_with_root(
            &file_systems,
            requested_path,
            follow_final && !exclusive_create,
            open.contains(CreateFlags::Create),
            user,
            task,
            root,
        )?;

        let mut attributes = Attributes::new().set_mask(AttributeFlags::Kind);
        // An entry left without attributes by a power loss during creation is
        // replaced by a create, after the parent write permission check below,
        // instead of failing the name until somebody removes it.
        let mut replace_attribute_less = false;
        let mut exists =
            match Self::target_attributes(&file_systems, &mut resolved, &mut attributes) {
                Ok(()) => true,
                Err(io_error::Kind::NotFound) if open.contains(CreateFlags::Create) => false,
                Err(io_error::Kind::MissingAttribute) if open.contains(CreateFlags::Create) => {
                    replace_attribute_less = true;
                    false
                }
                Err(error) => return Err(error),
            };
        if exists && exclusive_create {
            // Distinguish a complete entry from an attribute-less one (whose
            // kind the backend can still report from the directory entry):
            // the former is reported as existing, the latter is replaced.
            let mut probe = Attributes::new().set_mask(AttributeFlags::User);
            match Self::target_attributes(&file_systems, &mut resolved, &mut probe) {
                Ok(()) => return Err(io_error::Kind::AlreadyExists),
                Err(io_error::Kind::MissingAttribute) => {
                    replace_attribute_less = true;
                    exists = false;
                }
                Err(error) => return Err(error),
            }
        }
        if exists {
            match attributes.get_kind() {
                Some(Kind::SymbolicLink) => return Err(io_error::Kind::SymlinkLoop),
                Some(Kind::Directory) => return Err(io_error::Kind::IsADirectory),
                _ => {}
            }
            match self.check_target_permissions_with_parent(
                &file_systems,
                &mut resolved,
                mode.into_permission(),
                Permission::Execute,
                user,
                task,
            ) {
                // The backend reports the kind of an attribute-less file, but
                // it has no owner to check. A create replaces it, also without
                // truncate: no caller gets the old content.
                Err(io_error::Kind::MissingAttribute)
                    if open.contains(CreateFlags::Create)
                        && attributes.get_kind() == Some(&Kind::File) =>
                {
                    replace_attribute_less = true;
                    exists = false;
                }
                result => result?,
            }
        }
        if !exists {
            if requested_path.as_str().len() > 1 && requested_path.as_str().ends_with('/') {
                return Err(io_error::Kind::NotADirectory);
            }
            // Authorize before mutating the filesystem, including failed redirections.
            self.check_target_parent_permissions(
                &file_systems,
                &mut resolved,
                Permission::Write | Permission::Execute,
                user,
                task,
            )?;
            if replace_attribute_less {
                if self.protects_pinned_path(&file_systems[resolved.mount_index], &resolved.path) {
                    return Err(io_error::Kind::ResourceBusy);
                }
                // Remove the attribute-less entry left by the interrupted
                // creation; the create below replaces it. The sticky-bit check
                // of a plain remove does not apply here: an attribute-less
                // entry has no readable owner, so on a sticky parent the
                // replace is allowed for anyone with write permission on the
                // parent, exactly like the remove path for root and the
                // parent owner.
                let target_file_system = file_systems[resolved.mount_index].file_system;
                if let Some(parent) = resolved.parent_directory.as_ref() {
                    let entry_name = resolved.entry_name(&file_systems)?;
                    target_file_system.remove_entry(parent.context(), entry_name)?;
                } else {
                    let relative_path = resolved.relative_path(&file_systems)?;
                    target_file_system.remove(relative_path)?;
                }
            }
            let time = time?;
            // The backend persists these attributes with the new entry itself
            // (LittleFS commits them atomically with the file), so no separate
            // metadata commit follows the creation.
            let attributes = Attributes::new()
                .set_user(user)
                .set_group(group)
                .set_creation(time)
                .set_modification(time)
                .set_status(time)
                .set_access(time)
                .set_permissions(create_permissions)
                .set_kind(Kind::File);
            let mask = attributes.get_mask().intersection(
                file_systems[resolved.mount_index]
                    .file_system
                    .writable_attributes(),
            );
            let attributes = attributes.set_mask(mask);
            if let Some(parent) = resolved.parent_directory.as_ref() {
                let entry_name = resolved.entry_name(&file_systems)?;
                let target_file_system = file_systems[resolved.mount_index].file_system;
                target_file_system.create_file_entry(parent.context(), entry_name, &attributes)?;
            } else {
                let target_file_system = file_systems[resolved.mount_index].file_system;
                let relative_path = resolved.relative_path(&file_systems)?;
                target_file_system.create_file(relative_path, &attributes)?;
            }
        }

        // Preserve previous timestamps while UTC is unavailable; never publish
        // uptime or wrap a signed epoch into unsigned filesystem metadata.
        // Opening for writing changes no time by itself: the modification and
        // status times follow the first write of more than zero bytes and any
        // truncate, and the access time follows reads per the mount policy.
        // Only read-only opens update the access time: reads through a
        // read-write handle that writes nothing keep the previous access time,
        // so an idle read-write open costs no metadata commit.
        if exists
            && !mode.contains(AccessFlags::Write)
            && let Ok(time) = time
        {
            Self::update_target_read_access_time(&file_systems, &mut resolved, time)?;
        }

        let mut attributes =
            Attributes::new().set_mask(AttributeFlags::Inode | AttributeFlags::Kind);
        Self::target_attributes(&file_systems, &mut resolved, &mut attributes)?;

        let kind = *attributes.get_kind().ok_or(io_error::Kind::InputOutput)?;
        let inode = *attributes.get_inode().ok_or(io_error::Kind::InputOutput)?;
        let mount = file_systems[resolved.mount_index].identifier;
        let statistics = if include_statistics && kind != Kind::File {
            // Mounted executables expose their metadata on the namespace entry.
            let mut attributes = Attributes::new().set_mask(AttributeFlags::all());
            Self::target_attributes(&file_systems, &mut resolved, &mut attributes)?;
            Some(
                Statistics::from_attributes(&attributes, mount)
                    .ok_or(io_error::Kind::InputOutput)?,
            )
        } else {
            None
        };

        let mut context = Context::new_empty();

        let file = match kind {
            Kind::CharacterDevice => {
                let mut devices = self.character_device.write().await;

                let device = devices.get_mut(&inode).ok_or(io_error::Kind::StaleHandle)?;

                #[cfg(feature = "device_opener")]
                device
                    .device
                    .open_for(&mut context, user, &|| self.get_program_name(task, user))?;
                #[cfg(not(feature = "device_opener"))]
                device.device.open(&mut context)?;
                device.reference_count += 1;

                File::new(
                    self,
                    ItemStatic::CharacterDevice(device.device),
                    flags,
                    context,
                )
                .with_device_inode(inode)
            }
            Kind::BlockDevice => {
                let mut devices = self.block_device.write().await;

                let device = devices.get_mut(&inode).ok_or(io_error::Kind::StaleHandle)?;

                device.device.open(&mut context)?;
                device.reference_count += 1;

                File::new(self, ItemStatic::BlockDevice(device.device), flags, context)
                    .with_device_inode(inode)
            }
            Kind::Pipe => {
                let mut pipes = self.pipes.write().await;
                let pipe = pipes.get_mut(&inode).ok_or(io_error::Kind::StaleHandle)?;

                context = pipe.pipe.open_context(flags.get_access())?;
                File::new(self, ItemStatic::Pipe(pipe.pipe.clone()), flags, context)
            }
            Kind::File => {
                // A file just created by this open is already empty: passing
                // Truncate again would only cost an extra commit on close.
                let truncate = flags.get_create().contains(CreateFlags::Truncate) && exists;
                let lookup_flags = Flags::new(
                    flags.get_access(),
                    Some(if truncate {
                        CreateFlags::Truncate
                    } else {
                        CreateFlags::from_bits_truncate(0)
                    }),
                    Some(flags.get_state()),
                );
                if let Some(parent) = resolved.parent_directory.as_ref() {
                    let entry_name = resolved.entry_name(&file_systems)?;
                    let target_file_system = file_systems[resolved.mount_index].file_system;
                    target_file_system.lookup_file_entry(
                        parent.context(),
                        entry_name,
                        &mut context,
                        lookup_flags,
                    )?;
                } else {
                    let target_file_system = file_systems[resolved.mount_index].file_system;
                    let relative_path = resolved.relative_path(&file_systems)?;
                    target_file_system.lookup_file(&mut context, relative_path, lookup_flags)?;
                }

                // O_TRUNC mutates the file: record the modification and status
                // times on the handle. The backend commits them atomically with
                // the truncation on sync or close.
                if truncate && mode.contains(AccessFlags::Write) {
                    let target_file_system = file_systems[resolved.mount_index].file_system;
                    if let Ok(time) = time
                        && let Err(error) =
                            Self::set_handle_times(target_file_system, &mut context, time)
                    {
                        // Close before the context drops: a backend can keep a
                        // pointer to the handle until then.
                        if let Err(close_error) =
                            BaseOperations::close(target_file_system, &mut context)
                        {
                            log::warning!("Failed to close a rejected open: {close_error}");
                        }
                        return Err(error);
                    }
                }

                let internal_file_system = &mut file_systems[resolved.mount_index];
                internal_file_system.reference_count += 1;

                File::new(
                    self,
                    ItemStatic::File(internal_file_system.file_system),
                    flags,
                    context,
                )
            }
            Kind::SymbolicLink => return Err(io_error::Kind::SymlinkLoop),
            _ => Err(io_error::Kind::Unsupported)?,
        };

        let mut file = file.with_authority(authority).with_mount(mount);
        let statistics = if include_statistics && kind == Kind::File {
            Some(file.get_statistics().await?)
        } else {
            statistics
        };
        Ok((file, statistics))
    }

    /// The package of a service, or else the name of the task: the file name of its
    /// program, or the package that a runtime verified.
    #[cfg(feature = "device_opener")]
    fn get_program_name(
        &self,
        task: TaskIdentifier,
        user: users::UserIdentifier,
    ) -> Result<alloc::string::String> {
        if !user.is_service() {
            return Ok(self.task_manager.get_name(task)?);
        }
        let name = self.users_manager.get_user_name(user)?;
        Ok(match name.strip_prefix(users::names::SERVICE_NAME_PREFIX) {
            Some(package) => [file_system::PACKAGE_NAME_PREFIX, package].concat(),
            None => name,
        })
    }

    pub async fn create_unnamed_pipe<'a>(
        &'a self,
        size: usize,
        status: StateFlags,
    ) -> Result<(File<'a>, File<'a>)> {
        if size == 0 {
            return Err(io_error::Kind::InvalidArgument);
        }
        let pipe = portable_atomic_util::Arc::new(Pipe::new(size));

        let writer = File::new(
            self,
            ItemStatic::Pipe(pipe.clone()),
            Flags::new(AccessFlags::Write, None, Some(status)),
            pipe.open_context(AccessFlags::Write)?,
        );

        let reader = File::new(
            self,
            ItemStatic::Pipe(pipe.clone()),
            Flags::new(AccessFlags::Read, None, Some(status)),
            pipe.open_context(AccessFlags::Read)?,
        );

        Ok((reader, writer))
    }

    /// Take one more reference on the entry `item` was opened on.
    ///
    /// `device_inode` is the inode a device opening took its reference on; it
    /// is required for devices, because two mounted devices may share a pointer.
    pub(crate) async fn retain(
        &self,
        item: &ItemStatic,
        device_inode: Option<Inode>,
    ) -> Result<()> {
        match item {
            ItemStatic::File(file_system) | ItemStatic::Directory(file_system) => {
                self.file_systems
                    .write()
                    .await
                    .iter_mut()
                    .find_map(|fs| {
                        if ptr::eq(fs.file_system, *file_system) {
                            fs.reference_count += 1;
                            Some(())
                        } else {
                            None
                        }
                    })
                    .ok_or(io_error::Kind::BadDescriptor)?;
            }
            ItemStatic::Pipe(_) => {}
            ItemStatic::BlockDevice(_) => {
                let inode = device_inode.ok_or(io_error::Kind::BadDescriptor)?;
                self.block_device
                    .write()
                    .await
                    .get_mut(&inode)
                    .ok_or(io_error::Kind::BadDescriptor)?
                    .reference_count += 1;
            }
            ItemStatic::CharacterDevice(_) => {
                let inode = device_inode.ok_or(io_error::Kind::BadDescriptor)?;
                self.character_device
                    .write()
                    .await
                    .get_mut(&inode)
                    .ok_or(io_error::Kind::BadDescriptor)?
                    .reference_count += 1;
            }
            _ => {
                return Err(io_error::Kind::BadDescriptor);
            }
        }

        Ok(())
    }

    /// Close the context before releasing its reference. The reference keeps
    /// its backend mounted until the close has completed.
    ///
    /// `device_inode` is the inode a device opening took its reference on.
    pub fn close<'a>(
        &'a self,
        item: &'a ItemStatic,
        device_inode: Option<Inode>,
        context: &'a mut Context,
    ) -> impl Future<Output = Result<()>> + 'a {
        self.close_with_reference(item, device_inode, context, true)
    }

    /// Close the context while its owner still holds the backend reference.
    pub(crate) fn close_retaining<'a>(
        &'a self,
        item: &'a ItemStatic,
        device_inode: Option<Inode>,
        context: &'a mut Context,
    ) -> impl Future<Output = Result<()>> + 'a {
        self.close_with_reference(item, device_inode, context, false)
    }

    #[inline(never)]
    fn close_with_reference(
        &self,
        item: &ItemStatic,
        device_inode: Option<Inode>,
        context: &mut Context,
        release: bool,
    ) -> SingleCopy<impl Future<Output = Result<()>>> {
        single_copy(self.close_with_reference_body(item, device_inode, context, release))
    }

    async fn close_with_reference_body(
        &self,
        item: &ItemStatic,
        device_inode: Option<Inode>,
        context: &mut Context,
        release: bool,
    ) -> Result<()> {
        let (released, result) = match Owed::of(item, device_inode)? {
            None => (true, Self::close_context(item, context)),
            Some(Owed::FileSystem(address)) => {
                let mut file_systems = self.write_file_systems().await;
                self.settle_file_systems(&mut file_systems);
                let result = Self::close_context(item, context);
                (
                    !release || release_file_system(&mut file_systems, address),
                    result,
                )
            }
            Some(Owed::BlockDevice(inode)) => {
                let mut devices = self.block_device.write().await;
                self.settle_block_devices(&mut devices);
                let result = Self::close_context(item, context);
                (
                    !release || release_block_device(&mut devices, inode),
                    result,
                )
            }
            Some(Owed::CharacterDevice(inode)) => {
                let mut devices = self.character_device.write().await;
                self.settle_character_devices(&mut devices);
                let result = Self::close_context(item, context);
                (
                    !release || release_character_device(&mut devices, inode),
                    result,
                )
            }
        };
        if !released {
            return Err(io_error::Kind::BadDescriptor);
        }
        result
    }

    /// Close like [`Self::close`], but without ever waiting, for a destructor: closing in a
    /// drop must not suspend, or a cancellation could abandon it halfway. The item's own
    /// context is closed at once. Its reference is given back at once if the lock it is
    /// counted under is free, and otherwise owed: whoever takes that lock next to look at
    /// the counts (a close, an unmount, the storage shutdown) gives it back first.
    pub fn close_without_waiting(
        &self,
        item: &ItemStatic,
        device_inode: Option<Inode>,
        context: &mut Context,
    ) -> Result<()> {
        self.drop_handle(item, device_inode, context, false)
    }

    pub(crate) fn drop_handle(
        &self,
        item: &ItemStatic,
        device_inode: Option<Inode>,
        context: &mut Context,
        closed: bool,
    ) -> Result<()> {
        let entry = Owed::of(item, device_inode)?;
        let result = if closed {
            Ok(())
        } else {
            Self::close_context(item, context)
        };
        // The destructor must not use the backend after returning its reference.
        if let Some(entry) = entry {
            let released = match entry {
                Owed::FileSystem(address) => self.file_systems.try_write().map(|mut locked| {
                    self.settle_file_systems(&mut locked);
                    release_file_system(&mut locked, address)
                }),
                Owed::BlockDevice(inode) => self.block_device.try_write().map(|mut locked| {
                    self.settle_block_devices(&mut locked);
                    release_block_device(&mut locked, inode)
                }),
                Owed::CharacterDevice(inode) => {
                    self.character_device.try_write().map(|mut locked| {
                        self.settle_character_devices(&mut locked);
                        release_character_device(&mut locked, inode)
                    })
                }
            };
            match released {
                Ok(true) => {}
                Ok(false) => return Err(io_error::Kind::BadDescriptor),
                Err(_) => {
                    let queued = self.owed.lock(|owed| {
                        let mut owed = owed.borrow_mut();
                        let reserved = owed.try_reserve(1).is_ok();
                        if reserved {
                            owed.push(entry);
                        }
                        reserved
                    });
                    if !queued {
                        log::warning!("Out of memory: a closed item stays counted as open");
                    }
                }
            }
        }
        result
    }

    /// Close the item's own context: the part of a close that never waits.
    fn close_context(item: &ItemStatic, context: &mut Context) -> Result<()> {
        if let Some(operations) = item.as_directory_operations() {
            operations.close(context)
        } else {
            item.as_base_operations()
                .ok_or(io_error::Kind::Unsupported)?
                .close(context)
        }
    }
}
