use super::VirtualFileSystem;
use super::utilities::LookupRoot;
use ::file_system::{Permission, Permissions, SynchronousOperations};
use alloc::borrow::ToOwned;
use file_system::BaseOperations;
use file_system::{AccessFlags, AttributeFlags, Attributes, Context, Flags, Kind, Path};
use io_error::Result;
use shared::future::{SingleCopy, single_copy};
use task::TaskIdentifier;

/// Maximum bytes stored in a symbolic-link target.
const MAX_SYMLINK_TARGET_LENGTH: usize = 4096;

impl VirtualFileSystem {
    /// Create a symbolic link at `link` whose target is interpreted in the
    /// caller's virtual namespace. The target may be dangling or cross mounts.
    ///
    /// Invalid caller input is reported as `InvalidPath` (unusable target or
    /// link path), `NameTooLong` (target over the link limit) and `NotFound`
    /// for an empty target, which is POSIX `symlink("")` failing with ENOENT.
    pub async fn create_symlink(
        &self,
        task: TaskIdentifier,
        target: &Path,
        link: &Path,
    ) -> Result<()> {
        self.create_symlink_with_root(task, target, link, None)
            .await
    }

    /// Resolve relative paths beneath the supplied root directory.
    pub async fn create_symlink_beneath(
        &self,
        task: TaskIdentifier,
        target: &Path,
        link: &Path,
        root: &Path,
    ) -> Result<()> {
        self.create_symlink_with_root(task, target, link, Some(LookupRoot::Path(root)))
            .await
    }

    #[inline(never)]
    fn create_symlink_with_root(
        &self,
        task: TaskIdentifier,
        target: &Path,
        link: &Path,
        root: Option<LookupRoot<'_>>,
    ) -> SingleCopy<impl Future<Output = Result<()>>> {
        single_copy(self.create_symlink_with_root_body(task, target, link, root))
    }

    async fn create_symlink_with_root_body(
        &self,
        task: TaskIdentifier,
        target: &Path,
        link: &Path,
        root: Option<LookupRoot<'_>>,
    ) -> Result<()> {
        // Caller input is validated first and reported with the kind that
        // describes the argument; `CorruptData` is reserved for stored link
        // targets that cannot be used.
        if target.is_empty() {
            // POSIX `symlink("", link)` fails with ENOENT.
            return Err(io_error::Kind::NotFound);
        }
        if target.get_length() > MAX_SYMLINK_TARGET_LENGTH {
            return Err(io_error::Kind::NameTooLong);
        }
        if !target.is_valid()
            || !link.is_valid()
            || (root.is_none() && !link.is_absolute())
            || link.is_root()
            || link.as_str().ends_with('/')
        {
            return Err(io_error::Kind::InvalidPath);
        }

        let user = self.task_manager.get_user(task)?;
        // Serialize staging and publication against other VFS namespace
        // mutations, so temporary entries are never opened through the VFS.
        let file_systems = self.write_file_systems().await;
        let mut resolved_link =
            self.resolve_path_with_root(&file_systems, link, false, true, user, task, root)?;
        if resolved_link.path.is_root() || resolved_link.relative_path(&file_systems)?.is_root() {
            return Err(io_error::Kind::InvalidPath);
        }
        if root.is_some_and(|root| resolved_link.path.as_str() == root.path().as_str()) {
            return Err(io_error::Kind::AlreadyExists);
        }
        self.check_target_parent_permissions(
            &file_systems,
            &mut resolved_link,
            Permission::Write | Permission::Execute,
            user,
            task,
        )?;

        let target_file_system = file_systems[resolved_link.mount_index].file_system;
        if target_file_system
            .persistent_attributes()
            .contains(AttributeFlags::Kind)
        {
            let mut existing = Attributes::new().set_mask(AttributeFlags::Kind);
            match Self::target_attributes(&file_systems, &mut resolved_link, &mut existing) {
                Ok(()) => return Err(io_error::Kind::AlreadyExists),
                Err(io_error::Kind::NotFound) => {}
                Err(error) => return Err(error),
            }

            let relative_link = resolved_link.relative_path(&file_systems)?;
            let stage_parent = relative_link
                .go_parent()
                .ok_or(io_error::Kind::InvalidPath)?;
            let (time, _, _) = self.get_time_user_group(task).await?;
            let attributes = Attributes::new()
                .set_kind(Kind::SymbolicLink)
                .set_user(user)
                .set_group(self.task_manager.get_group(task)?)
                .set_permissions(Permissions::ALL_FULL)
                .set_creation(time)
                .set_modification(time)
                .set_access(time)
                .set_status(time);

            let mut published = false;
            let mut last_error = io_error::Kind::AlreadyExists;
            for attempt in 0..64 {
                // The first candidates stay deterministic for simple
                // collision handling. Time-qualified candidates make stale
                // names left by interrupted boots unlikely to exhaust the
                // bounded retry set, without deleting an entry we did not
                // create.
                let stage_name = if attempt < 8 {
                    alloc::format!(".xila-link-stage-{attempt}")
                } else {
                    alloc::format!(".xila-link-stage-{}-{}", time.as_u64(), attempt - 8)
                };
                if let Some(parent) = resolved_link.parent_directory.as_ref() {
                    let entry_name = resolved_link.entry_name(&file_systems)?;
                    let stage_attributes = attributes.clone().set_mask(
                        attributes
                            .get_mask()
                            .intersection(target_file_system.writable_attributes()),
                    );
                    match target_file_system.create_file_entry(
                        parent.context(),
                        &stage_name,
                        &stage_attributes,
                    ) {
                        Ok(()) => {}
                        Err(io_error::Kind::AlreadyExists) => continue,
                        Err(error) => return Err(error),
                    }
                    let result = async {
                        let mut context = Context::new_empty();
                        target_file_system.lookup_file_entry(
                            parent.context(),
                            &stage_name,
                            &mut context,
                            Flags::from(AccessFlags::Write),
                        )?;
                        let write = target_file_system.write_sync(
                            &mut context,
                            target.as_str().as_bytes(),
                            0,
                        );
                        let flush = target_file_system.flush_sync(&mut context);
                        let close = BaseOperations::close(target_file_system, &mut context);
                        let written = write?;
                        flush?;
                        close?;
                        if written != target.get_length() {
                            return Err(io_error::Kind::InputOutput);
                        }
                        // The stage entry was created with the final attributes
                        // already persisted, so no second metadata commit here.
                        target_file_system.rename_entry(
                            parent.context(),
                            &stage_name,
                            parent.context(),
                            entry_name,
                        )
                    }
                    .await;
                    match result {
                        Ok(()) => {
                            published = true;
                            break;
                        }
                        Err(error) => {
                            last_error = error;
                            let _ = target_file_system.remove_entry(parent.context(), &stage_name);
                            break;
                        }
                    }
                } else {
                    let stage_path = stage_parent
                        .to_owned()
                        .join(Path::from_str(&stage_name))
                        .ok_or(io_error::Kind::InvalidPath)?;
                    let stage_attributes = attributes.clone().set_mask(
                        attributes
                            .get_mask()
                            .intersection(target_file_system.writable_attributes()),
                    );
                    match target_file_system.create_file(&stage_path, &stage_attributes) {
                        Ok(()) => {}
                        Err(io_error::Kind::AlreadyExists) => continue,
                        Err(error) => return Err(error),
                    }

                    let result = async {
                        let mut context = Context::new_empty();
                        target_file_system.lookup_file(
                            &mut context,
                            &stage_path,
                            Flags::from(AccessFlags::Write),
                        )?;
                        let write = target_file_system.write_sync(
                            &mut context,
                            target.as_str().as_bytes(),
                            0,
                        );
                        let flush = target_file_system.flush_sync(&mut context);
                        let close = BaseOperations::close(target_file_system, &mut context);
                        let written = write?;
                        flush?;
                        close?;
                        if written != target.get_length() {
                            return Err(io_error::Kind::InputOutput);
                        }

                        // The stage entry was created with the final attributes
                        // already persisted, so no second metadata commit here.
                        target_file_system.rename(&stage_path, relative_link)
                    }
                    .await;

                    match result {
                        Ok(()) => {
                            published = true;
                            break;
                        }
                        Err(error) => {
                            last_error = error;
                            let _ = target_file_system.remove(&stage_path);
                            break;
                        }
                    }
                }
            }
            if !published {
                return Err(last_error);
            }
        } else {
            // Native symlink support is an adapter detail for filesystems such
            // as HostFS that cannot persist Xila Kind metadata on ordinary files.
            let native_target_owned = if target.is_absolute() {
                let parent = resolved_link
                    .path
                    .go_parent()
                    .ok_or(io_error::Kind::InvalidPath)?;
                let parent_depth = parent
                    .get_components()
                    .filter(|component| matches!(component, file_system::Component::Normal(_)))
                    .count();
                let mut relative = alloc::string::String::with_capacity(
                    parent_depth.saturating_mul(3) + target.get_length(),
                );
                for _ in 0..parent_depth {
                    relative.push_str("../");
                }
                let target_text = target.as_str().trim_start_matches('/');
                if target_text.is_empty() && relative.is_empty() {
                    relative.push('.');
                } else {
                    relative.push_str(target_text);
                }
                Some(relative)
            } else {
                None
            };
            let native_target = native_target_owned
                .as_deref()
                .map(Path::from_str)
                .unwrap_or(target);
            let symlink_attributes = Attributes::new()
                .set_kind(Kind::SymbolicLink)
                .set_user(user)
                .set_group(self.task_manager.get_group(task)?)
                .set_permissions(Permissions::ALL_FULL)
                .set_mask(
                    AttributeFlags::Kind
                        | AttributeFlags::User
                        | AttributeFlags::Group
                        | AttributeFlags::Permissions,
                );
            if let Some(parent) = resolved_link.parent_directory.as_ref() {
                let entry_name = resolved_link.entry_name(&file_systems)?;
                target_file_system.create_symlink_entry(
                    native_target,
                    parent.context(),
                    entry_name,
                    &symlink_attributes,
                )?;
            } else {
                let relative_link = resolved_link.relative_path(&file_systems)?;
                target_file_system.create_symlink(
                    native_target,
                    relative_link,
                    &symlink_attributes,
                )?;
            }
        }
        Ok(())
    }

    /// Read a symbolic link target without following it into caller-owned,
    /// bounded storage. Returns the number of bytes written.
    pub async fn read_symlink(
        &self,
        task: TaskIdentifier,
        link: &Path,
        buffer: &mut [u8],
    ) -> Result<usize> {
        self.read_symlink_with_root(task, link, buffer, None).await
    }

    /// Resolve relative paths beneath the supplied root directory.
    pub async fn read_symlink_beneath(
        &self,
        task: TaskIdentifier,
        link: &Path,
        buffer: &mut [u8],
        root: &Path,
    ) -> Result<usize> {
        self.read_symlink_with_root(task, link, buffer, Some(LookupRoot::Path(root)))
            .await
    }

    #[inline(never)]
    fn read_symlink_with_root(
        &self,
        task: TaskIdentifier,
        link: &Path,
        buffer: &mut [u8],
        root: Option<LookupRoot<'_>>,
    ) -> SingleCopy<impl Future<Output = Result<usize>>> {
        single_copy(self.read_symlink_with_root_body(task, link, buffer, root))
    }

    async fn read_symlink_with_root_body(
        &self,
        task: TaskIdentifier,
        link: &Path,
        buffer: &mut [u8],
        root: Option<LookupRoot<'_>>,
    ) -> Result<usize> {
        if !link.is_valid() || (root.is_none() && !link.is_absolute()) || link.is_root() {
            return Err(io_error::Kind::InvalidPath);
        }

        let user = self.task_manager.get_user(task)?;
        let file_systems = self.read_file_systems().await;
        let mut resolved_link =
            self.resolve_path_with_root(&file_systems, link, false, false, user, task, root)?;
        if resolved_link.path.is_root() || resolved_link.relative_path(&file_systems)?.is_root() {
            return Err(io_error::Kind::InvalidArgument);
        }
        self.check_target_parent_permissions(
            &file_systems,
            &mut resolved_link,
            Permission::Execute,
            user,
            task,
        )?;
        let mut attributes =
            Attributes::new().set_mask(AttributeFlags::Kind | AttributeFlags::Size);
        Self::target_attributes(&file_systems, &mut resolved_link, &mut attributes)?;
        if attributes.get_kind() != Some(&Kind::SymbolicLink) {
            // POSIX `readlink` on something that is not a link: EINVAL.
            return Err(io_error::Kind::InvalidArgument);
        }
        let size = *attributes.get_size().ok_or(io_error::Kind::InputOutput)? as usize;
        if size > MAX_SYMLINK_TARGET_LENGTH || size > buffer.len() {
            return Err(io_error::Kind::NameTooLong);
        }
        let target_file_system = file_systems[resolved_link.mount_index].file_system;
        if let Some(parent) = resolved_link.parent_directory.as_ref() {
            let entry_name = resolved_link.entry_name(&file_systems)?;
            match target_file_system.read_symlink_entry(parent.context(), entry_name, buffer) {
                Ok(read) => Ok(read),
                Err(io_error::Kind::Unsupported) => {
                    let mut context = Context::new_empty();
                    target_file_system.lookup_file_entry(
                        parent.context(),
                        entry_name,
                        &mut context,
                        Flags::from(AccessFlags::Read),
                    )?;
                    let read = target_file_system.read_sync(&mut context, &mut buffer[..size], 0);
                    let close = BaseOperations::close(target_file_system, &mut context);
                    let read = read?;
                    close?;
                    if read != size {
                        return Err(io_error::Kind::CorruptData);
                    }
                    Ok(read)
                }
                Err(error) => Err(error),
            }
        } else {
            let relative_link = resolved_link.relative_path(&file_systems)?;
            match target_file_system.read_symlink(relative_link, buffer) {
                Ok(read) => Ok(read),
                Err(io_error::Kind::Unsupported) => {
                    let mut context = Context::new_empty();
                    target_file_system.lookup_file(
                        &mut context,
                        relative_link,
                        Flags::from(AccessFlags::Read),
                    )?;
                    let read = target_file_system.read_sync(&mut context, &mut buffer[..size], 0);
                    let close = BaseOperations::close(target_file_system, &mut context);
                    let read = read?;
                    close?;
                    if read != size {
                        return Err(io_error::Kind::CorruptData);
                    }
                    Ok(read)
                }
                Err(error) => Err(error),
            }
        }
    }

    /// Create `new_path` as a hard link to the non-directory object at `existing`.
    pub async fn link(
        &self,
        task: TaskIdentifier,
        existing: &impl AsRef<Path>,
        follow_existing: bool,
        new_path: &impl AsRef<Path>,
    ) -> Result<()> {
        self.link_with_root(
            task,
            existing.as_ref(),
            follow_existing,
            new_path.as_ref(),
            None,
            None,
        )
        .await
    }

    /// Resolve both paths beneath their supplied root directories.
    pub async fn link_beneath(
        &self,
        task: TaskIdentifier,
        existing: &impl AsRef<Path>,
        follow_existing: bool,
        new_path: &impl AsRef<Path>,
        existing_root: &Path,
        new_root: &Path,
    ) -> Result<()> {
        self.link_with_root(
            task,
            existing.as_ref(),
            follow_existing,
            new_path.as_ref(),
            Some(LookupRoot::Path(existing_root)),
            Some(LookupRoot::Path(new_root)),
        )
        .await
    }

    async fn link_with_root(
        &self,
        task: TaskIdentifier,
        existing: &Path,
        follow_existing: bool,
        new_path: &Path,
        existing_root: Option<LookupRoot<'_>>,
        new_root: Option<LookupRoot<'_>>,
    ) -> Result<()> {
        let file_systems = self.write_file_systems().await; // Serialize source/destination resolution with the link.
        let user = self.task_manager.get_user(task)?;
        let mut existing_resolved = self.resolve_path_with_root(
            &file_systems,
            existing,
            follow_existing,
            false,
            user,
            task,
            existing_root,
        )?;
        let mut new_resolved = self.resolve_path_with_root(
            &file_systems,
            new_path,
            false,
            true,
            user,
            task,
            new_root,
        )?;
        if Self::protects_mount(&file_systems, &new_resolved.path, true) {
            return Err(io_error::Kind::ResourceBusy);
        }

        if existing_resolved.mount_index != new_resolved.mount_index {
            return Err(io_error::Kind::CrossDevice);
        }

        let mut kind = Attributes::new().set_mask(AttributeFlags::Kind);
        Self::target_attributes(&file_systems, &mut existing_resolved, &mut kind)?;
        if kind.get_kind() == Some(&Kind::Directory) {
            return Err(io_error::Kind::IsADirectory);
        }
        let mut destination = Attributes::new().set_mask(AttributeFlags::Kind);
        match Self::target_attributes(&file_systems, &mut new_resolved, &mut destination) {
            Ok(()) => return Err(io_error::Kind::AlreadyExists),
            Err(io_error::Kind::NotFound) => {}
            Err(error) => return Err(error),
        }
        self.check_target_parent_permissions(
            &file_systems,
            &mut new_resolved,
            Permission::Write | Permission::Execute,
            user,
            task,
        )?;

        let target_file_system = file_systems[new_resolved.mount_index].file_system;
        if let (Some(existing_parent), Some(new_parent)) = (
            existing_resolved.parent_directory.as_ref(),
            new_resolved.parent_directory.as_ref(),
        ) {
            let existing_name = existing_resolved.entry_name(&file_systems)?;
            let new_name = new_resolved.entry_name(&file_systems)?;
            target_file_system.link_entry(
                existing_parent.context(),
                existing_name,
                new_parent.context(),
                new_name,
            )
        } else {
            let existing_relative = existing_resolved.relative_path(&file_systems)?;
            let new_relative = new_resolved.relative_path(&file_systems)?;
            target_file_system.link(existing_relative, new_relative)
        }
    }
}
