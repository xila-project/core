use super::VirtualFileSystem;
use super::utilities::LookupRoot;
use ::file_system::{Permission, Permissions};
use file_system::{AttributeFlags, Attributes, Kind, Path};
use io_error::Result;
use shared::future::{SingleCopy, single_copy};
use task::TaskIdentifier;
use users::{GroupIdentifier, UserIdentifier};

/// Entry kinds accepted by a removal operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemovalMode {
    Any,
    NonDirectory,
    Directory,
}

impl VirtualFileSystem {
    pub async fn remove(&self, task: TaskIdentifier, path: impl AsRef<Path>) -> Result<()> {
        self.remove_with_root(task, path.as_ref(), None, RemovalMode::Any)
            .await
    }

    /// Resolve relative paths beneath the supplied root directory.
    pub async fn remove_beneath(
        &self,
        task: TaskIdentifier,
        path: impl AsRef<Path>,
        root: &Path,
    ) -> Result<()> {
        self.remove_beneath_with_mode(task, path, root, RemovalMode::Any)
            .await
    }

    /// Remove an entry of the specified kind beneath the supplied root.
    /// The namespace write lock protects the kind check and the removal.
    pub async fn remove_beneath_with_mode(
        &self,
        task: TaskIdentifier,
        path: impl AsRef<Path>,
        root: &Path,
        mode: RemovalMode,
    ) -> Result<()> {
        self.remove_with_root(task, path.as_ref(), Some(LookupRoot::Path(root)), mode)
            .await
    }

    #[inline(never)]
    pub(super) fn remove_with_root(
        &self,
        task: TaskIdentifier,
        path: &Path,
        root: Option<LookupRoot<'_>>,
        mode: RemovalMode,
    ) -> SingleCopy<impl Future<Output = Result<()>>> {
        single_copy(self.remove_with_root_body(task, path, root, mode))
    }

    async fn remove_with_root_body(
        &self,
        task: TaskIdentifier,
        path: &Path,
        root: Option<LookupRoot<'_>>,
        mode: RemovalMode,
    ) -> Result<()> {
        let file_systems = self.write_file_systems().await; // Serialize path resolution with removal.
        let user = self.task_manager.get_user(task)?;
        let mut resolved =
            self.resolve_path_with_root(&file_systems, path, false, false, user, task, root)?;
        // Protect the mount table conservatively if an open directory has moved.
        if root.is_some_and(|root| resolved.path.as_str() == root.path().as_str())
            || Self::protects_mount(&file_systems, &resolved.path, true)
        {
            return Err(io_error::Kind::ResourceBusy);
        }

        self.check_target_parent_permissions(
            &file_systems,
            &mut resolved,
            Permission::Write | Permission::Execute,
            user,
            task,
        )?;

        self.check_target_sticky_permissions(&file_systems, &mut resolved, user)?;

        let mut attributes =
            Attributes::new().set_mask(AttributeFlags::Kind | AttributeFlags::Inode);
        // An entry left without attributes by a power loss during creation is
        // not a pipe (those are VFS-created and always carry attributes), so
        // removal proceeds with a regular-file kind and inode 0. Backends that
        // report the kind from the directory entry itself (LittleFS) answer
        // this request directly.
        let (inode, kind) =
            match Self::target_attributes(&file_systems, &mut resolved, &mut attributes) {
                Ok(()) => (
                    *attributes.get_inode().ok_or(io_error::Kind::InputOutput)?,
                    *attributes.get_kind().ok_or(io_error::Kind::InputOutput)?,
                ),
                Err(io_error::Kind::MissingAttribute) => (0, Kind::File),
                Err(error) => return Err(error),
            };

        match (mode, kind) {
            (RemovalMode::NonDirectory, Kind::Directory) => {
                return Err(io_error::Kind::IsADirectory);
            }
            (RemovalMode::Directory, kind) if kind != Kind::Directory => {
                return Err(io_error::Kind::NotADirectory);
            }
            _ => {}
        }
        if self.protects_pinned_path(&file_systems[resolved.mount_index], &resolved.path) {
            return Err(io_error::Kind::ResourceBusy);
        }

        let mut named_pipes = if kind == Kind::Pipe {
            Some(self.pipes.write().await)
        } else {
            None
        };

        let target_file_system = file_systems[resolved.mount_index].file_system;
        if let Some(parent) = resolved.parent_directory.as_ref() {
            let entry_name = resolved.entry_name(&file_systems)?;
            target_file_system.remove_entry(parent.context(), entry_name)?;
        } else {
            let relative_path = resolved.relative_path(&file_systems)?;
            target_file_system.remove(relative_path)?;
        }
        if let Some(pipes) = named_pipes.as_mut() {
            pipes.remove(&inode);
        }
        self.release_device_node(target_file_system, kind, inode)
            .await;

        Ok(())
    }

    pub fn create_directory<'a>(
        &'a self,
        task: TaskIdentifier,
        path: &'a impl AsRef<Path>,
    ) -> impl core::future::Future<Output = Result<()>> + 'a {
        self.create_directory_with_permissions(task, path, Permissions::DIRECTORY_DEFAULT)
    }

    /// Create a directory with the specified permissions from the start.
    pub fn create_directory_with_permissions(
        &self,
        task: TaskIdentifier,
        path: &impl AsRef<Path>,
        permissions: Permissions,
    ) -> impl Future<Output = Result<()>> {
        self.create_directory_path(task, path.as_ref(), permissions)
    }

    #[inline(never)]
    fn create_directory_path(
        &self,
        task: TaskIdentifier,
        path: &Path,
        permissions: Permissions,
    ) -> SingleCopy<impl Future<Output = Result<()>>> {
        single_copy(self.create_directory_path_body(task, path, permissions))
    }

    async fn create_directory_path_body(
        &self,
        task: TaskIdentifier,
        path: &Path,
        permissions: Permissions,
    ) -> Result<()> {
        let file_systems = self.write_file_systems().await; // Serialize path resolution with creation.
        self.create_directory_locked(&file_systems, task, path, None, permissions, None)
            .map(|_| ())
    }

    /// Resolve relative paths beneath the supplied root directory.
    pub async fn create_directory_beneath(
        &self,
        task: TaskIdentifier,
        path: &impl AsRef<Path>,
        root: &Path,
    ) -> Result<()> {
        self.create_directory_with_root(
            task,
            path.as_ref(),
            Some(LookupRoot::Path(root)),
            Permissions::DIRECTORY_DEFAULT,
            None,
        )
        .await
        .map(|_| ())
    }

    /// Provision a recorded home before registering an account.
    ///
    /// The parent directory must exist. An existing home must belong to the
    /// account. This operation preserves its contents and sets its group and
    /// permissions. Return true if this operation created the directory.
    pub fn provision_user_home(
        &self,
        task: TaskIdentifier,
        path: &Path,
        user: UserIdentifier,
        group: GroupIdentifier,
    ) -> impl Future<Output = Result<bool>> {
        self.provision_user_home_with_recovery(task, path, user, group, false)
    }

    /// Provision a home for an account whose private group survived an interruption.
    ///
    /// Root can replace an empty directory that has no stored attributes.
    /// Existing homes with ownership attributes follow the usual ownership check.
    pub fn recover_user_home(
        &self,
        task: TaskIdentifier,
        path: &Path,
        user: UserIdentifier,
        group: GroupIdentifier,
    ) -> impl Future<Output = Result<bool>> {
        self.provision_user_home_with_recovery(task, path, user, group, true)
    }

    #[inline(never)]
    fn provision_user_home_with_recovery(
        &self,
        task: TaskIdentifier,
        path: &Path,
        user: UserIdentifier,
        group: GroupIdentifier,
        recover: bool,
    ) -> SingleCopy<impl Future<Output = Result<bool>>> {
        single_copy(self.provision_user_home_with_recovery_body(task, path, user, group, recover))
    }

    async fn provision_user_home_with_recovery_body(
        &self,
        task: TaskIdentifier,
        path: &Path,
        user: UserIdentifier,
        group: GroupIdentifier,
        recover: bool,
    ) -> Result<bool> {
        if !users::is_valid_user_home(path.as_str()) {
            return Err(io_error::Kind::InvalidPath);
        }
        self.create_directory_with_root(
            task,
            path,
            None,
            Permissions::USER_FULL,
            Some((user, group, recover)),
        )
        .await
    }

    pub(super) async fn create_directory_with_root(
        &self,
        task: TaskIdentifier,
        path: &Path,
        root: Option<LookupRoot<'_>>,
        permissions: Permissions,
        home_owner: Option<(UserIdentifier, GroupIdentifier, bool)>,
    ) -> Result<bool> {
        let file_systems = self.write_file_systems().await; // Serialize path resolution with creation.
        self.create_directory_locked(&file_systems, task, path, root, permissions, home_owner)
    }

    fn create_directory_locked(
        &self,
        file_systems: &super::FileSystemsArray,
        task: TaskIdentifier,
        path: &Path,
        root: Option<LookupRoot<'_>>,
        permissions: Permissions,
        home_owner: Option<(UserIdentifier, GroupIdentifier, bool)>,
    ) -> Result<bool> {
        let user = self.task_manager.get_user(task)?;
        let (owner, group) = if let Some((owner, group, _)) = home_owner
            && user == UserIdentifier::ROOT
        {
            (owner, group)
        } else {
            let ownership = (user, self.users_manager.get_user_primary_group(user)?);
            if home_owner.is_some_and(|(owner, group, _)| (owner, group) != ownership) {
                return Err(io_error::Kind::PermissionDenied);
            }
            ownership
        };
        let mut resolved =
            self.resolve_path_with_root(file_systems, path, false, true, user, task, root)?;

        // A mount point or confinement root always exists.
        if home_owner.is_none()
            && (resolved.path.is_root()
                || root.is_some_and(|root| resolved.path.as_str() == root.path().as_str())
                || resolved.relative_path(file_systems)?.is_root())
        {
            return Err(io_error::Kind::AlreadyExists);
        }

        // Like POSIX mkdir, an existing entry is reported before the parent
        // write check: resolution already required search permission on the
        // parent, so this reveals nothing a lookup would not. An entry left
        // without attributes by a power loss during creation is replaced
        // after the parent write check instead of failing the name.
        // Request the owner with the kind to detect such entries.
        let mask = if home_owner.is_some() {
            AttributeFlags::Kind
                | AttributeFlags::User
                | AttributeFlags::Group
                | AttributeFlags::Permissions
        } else {
            AttributeFlags::Kind | AttributeFlags::User
        };
        let mut attributes = Attributes::new().set_mask(mask);
        let mut replace_attribute_less = false;
        match Self::target_attributes(file_systems, &mut resolved, &mut attributes) {
            Ok(()) => {
                if home_owner.is_some() {
                    if attributes.get_kind() != Some(&Kind::Directory) {
                        return Err(io_error::Kind::NotADirectory);
                    }
                    if attributes.get_user() != Some(&owner) {
                        return Err(io_error::Kind::PermissionDenied);
                    }
                    let mut changes = Attributes::new();
                    if attributes.get_group() != Some(&group) {
                        changes = changes.set_group(group);
                    }
                    if attributes.get_permissions() != Some(&permissions) {
                        changes = changes.set_permissions(permissions);
                    }
                    Self::authorize_metadata_change(user, owner, &changes)?;
                    Self::set_target_attributes(file_systems, &mut resolved, &changes)?;
                    return Ok(false);
                }
                return Err(io_error::Kind::AlreadyExists);
            }
            Err(io_error::Kind::NotFound) => {}
            Err(io_error::Kind::MissingAttribute) => replace_attribute_less = true,
            Err(error) => return Err(error),
        }

        self.check_target_parent_permissions(
            file_systems,
            &mut resolved,
            Permission::Write | Permission::Execute,
            user,
            task,
        )?;

        let time = self.get_time()?;
        if replace_attribute_less {
            // Allow recovery only for a directory. Removal fails if it contains data.
            if let Some((_, _, recover)) = home_owner {
                if !recover || user != UserIdentifier::ROOT {
                    return Err(io_error::Kind::MissingAttribute);
                }
                attributes = Attributes::new().set_mask(AttributeFlags::Kind);
                Self::target_attributes(file_systems, &mut resolved, &mut attributes)?;
                if attributes.get_kind() != Some(&Kind::Directory) {
                    return Err(io_error::Kind::NotADirectory);
                }
            }
            if self.protects_pinned_path(&file_systems[resolved.mount_index], &resolved.path) {
                return Err(io_error::Kind::ResourceBusy);
            }
            // Remove the attribute-less entry left by the interrupted
            // creation; the create below replaces it. The sticky-bit check of
            // a plain remove does not apply here: an attribute-less entry has
            // no readable owner, so on a sticky parent the replace is allowed
            // for anyone with write permission on the parent, exactly like
            // the remove path for root and the parent owner.
            let target_file_system = file_systems[resolved.mount_index].file_system;
            if let Some(parent) = resolved.parent_directory.as_ref() {
                let entry_name = resolved.entry_name(file_systems)?;
                target_file_system.remove_entry(parent.context(), entry_name)?;
            } else {
                let relative_path = resolved.relative_path(file_systems)?;
                target_file_system.remove(relative_path)?;
            }
        }

        let target_file_system = file_systems[resolved.mount_index].file_system;
        // The backend persists these attributes with the new directory entry
        // itself, so no separate metadata commit follows the creation.
        let attributes = Attributes::new()
            .set_inode(0)
            .set_links(1)
            .set_user(owner)
            .set_group(group)
            .set_creation(time)
            .set_modification(time)
            .set_access(time)
            .set_status(time)
            .set_kind(Kind::Directory)
            .set_permissions(permissions);
        let mask = attributes
            .get_mask()
            .intersection(target_file_system.writable_attributes());
        let attributes = attributes.set_mask(mask);

        if let Some(parent) = resolved.parent_directory.as_ref() {
            let entry_name = resolved.entry_name(file_systems)?;
            target_file_system.create_directory_entry(parent.context(), entry_name, &attributes)?;
        } else {
            let relative_path = resolved.relative_path(file_systems)?;
            target_file_system.create_directory(relative_path, &attributes)?;
        }

        Ok(true)
    }

    pub async fn rename(
        &self,
        task: TaskIdentifier,
        old_path: &impl AsRef<Path>,
        new_path: &impl AsRef<Path>,
    ) -> Result<()> {
        self.rename_with_root(
            task,
            old_path.as_ref(),
            new_path.as_ref(),
            None,
            None,
            false,
        )
        .await
    }

    /// Rename an entry without replacing an existing destination.
    ///
    /// The destination check and rename share the namespace write lock.
    pub async fn rename_exclusive(
        &self,
        task: TaskIdentifier,
        old_path: &impl AsRef<Path>,
        new_path: &impl AsRef<Path>,
    ) -> Result<()> {
        self.rename_with_root(task, old_path.as_ref(), new_path.as_ref(), None, None, true)
            .await
    }

    /// Resolve relative paths beneath the supplied root directory.
    pub async fn rename_beneath(
        &self,
        task: TaskIdentifier,
        old_path: &impl AsRef<Path>,
        new_path: &impl AsRef<Path>,
        old_root: &Path,
        new_root: &Path,
    ) -> Result<()> {
        self.rename_with_root(
            task,
            old_path.as_ref(),
            new_path.as_ref(),
            Some(LookupRoot::Path(old_root)),
            Some(LookupRoot::Path(new_root)),
            false,
        )
        .await
    }

    #[inline(never)]
    pub(super) fn rename_with_root(
        &self,
        task: TaskIdentifier,
        old_path: &Path,
        new_path: &Path,
        old_root: Option<LookupRoot<'_>>,
        new_root: Option<LookupRoot<'_>>,
        exclusive: bool,
    ) -> SingleCopy<impl Future<Output = Result<()>>> {
        single_copy(
            self.rename_with_root_body(task, old_path, new_path, old_root, new_root, exclusive),
        )
    }

    async fn rename_with_root_body(
        &self,
        task: TaskIdentifier,
        old_path: &Path,
        new_path: &Path,
        old_root: Option<LookupRoot<'_>>,
        new_root: Option<LookupRoot<'_>>,
        exclusive: bool,
    ) -> Result<()> {
        let file_systems = self.write_file_systems().await; // Serialize source/destination resolution with rename.
        let user = self.task_manager.get_user(task)?;
        let mut old_resolved = self.resolve_path_with_root(
            &file_systems,
            old_path,
            false,
            false,
            user,
            task,
            old_root,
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
        // Protect the mount table conservatively if an open directory has moved.
        if old_root.is_some_and(|root| old_resolved.path.as_str() == root.path().as_str())
            || new_root.is_some_and(|root| new_resolved.path.as_str() == root.path().as_str())
            || Self::protects_mount(&file_systems, &old_resolved.path, true)
            || Self::protects_mount(&file_systems, &new_resolved.path, true)
        {
            return Err(io_error::Kind::ResourceBusy);
        }
        // The backend checks actual ancestry for an open directory that can move.
        // Path-based backends such as LittleFS need the VFS check.
        if !old_root.is_some_and(LookupRoot::is_handle_relative)
            && !new_root.is_some_and(LookupRoot::is_handle_relative)
        {
            let source = old_resolved.path.as_str().trim_end_matches('/');
            if new_resolved.path.as_str().len() > source.len()
                && new_resolved.path.as_str().starts_with(source)
                && new_resolved.path.as_str().as_bytes()[source.len()] == b'/'
            {
                return Err(io_error::Kind::InvalidArgument);
            }
        }

        if old_resolved.mount_index != new_resolved.mount_index {
            return Err(io_error::Kind::CrossDevice);
        }

        self.check_target_parent_permissions(
            &file_systems,
            &mut old_resolved,
            Permission::Write | Permission::Execute,
            user,
            task,
        )?;
        self.check_target_parent_permissions(
            &file_systems,
            &mut new_resolved,
            Permission::Write | Permission::Execute,
            user,
            task,
        )?;

        self.check_target_sticky_permissions(&file_systems, &mut old_resolved, user)?;

        match self.check_target_sticky_permissions(&file_systems, &mut new_resolved, user) {
            Ok(()) | Err(io_error::Kind::NotFound) => {}
            Err(error) => return Err(error),
        }

        if exclusive {
            let mut attributes = Attributes::new().set_mask(AttributeFlags::Kind);
            match Self::target_attributes(&file_systems, &mut new_resolved, &mut attributes) {
                Err(io_error::Kind::NotFound) => {}
                Ok(()) | Err(io_error::Kind::MissingAttribute) => {
                    return Err(io_error::Kind::AlreadyExists);
                }
                Err(error) => return Err(error),
            }
        }

        // A rename can replace a device node.
        let mask = AttributeFlags::Kind | AttributeFlags::Inode;
        let mut replaced = Attributes::new().set_mask(mask);
        match Self::target_attributes(&file_systems, &mut new_resolved, &mut replaced) {
            Ok(()) | Err(io_error::Kind::NotFound | io_error::Kind::MissingAttribute) => {}
            Err(error) => return Err(error),
        }
        let replaced = match (replaced.get_kind(), replaced.get_inode()) {
            (Some(&kind @ (Kind::BlockDevice | Kind::CharacterDevice)), Some(&inode)) => {
                let mut source = Attributes::new().set_mask(mask);
                Self::target_attributes(&file_systems, &mut old_resolved, &mut source)?;
                // A rename of a node to its own path removes nothing.
                (source.get_kind() != Some(&kind) || source.get_inode() != Some(&inode))
                    .then_some((kind, inode))
            }
            _ => None,
        };

        let mount = &file_systems[old_resolved.mount_index];
        if old_resolved.path.as_str() != new_resolved.path.as_str()
            && (self.protects_pinned_path(mount, &old_resolved.path)
                || self.protects_pinned_path(mount, &new_resolved.path))
        {
            return Err(io_error::Kind::ResourceBusy);
        }
        let target_file_system = mount.file_system;
        if let (Some(old_parent), Some(new_parent)) = (
            old_resolved.parent_directory.as_ref(),
            new_resolved.parent_directory.as_ref(),
        ) {
            let old_name = old_resolved.entry_name(&file_systems)?;
            let new_name = new_resolved.entry_name(&file_systems)?;
            target_file_system.rename_entry(
                old_parent.context(),
                old_name,
                new_parent.context(),
                new_name,
            )?;
        } else {
            let old_relative = old_resolved.relative_path(&file_systems)?;
            let new_relative = new_resolved.relative_path(&file_systems)?;
            target_file_system.rename(old_relative, new_relative)?;
        }
        if let Some((kind, inode)) = replaced {
            self.release_device_node(target_file_system, kind, inode)
                .await;
        }

        Ok(())
    }
}
