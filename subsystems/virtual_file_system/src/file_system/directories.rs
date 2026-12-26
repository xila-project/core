use super::RemovalMode;
use super::utilities::{FileSystemsArray, InternalFileSystem, LookupRoot, ResolvedTarget};
use super::{
    AccessTimePolicy, CapabilityRoot, DirectoryCapability, DirectoryPathPin, PinnedDirectory,
    VirtualFileSystem,
};
use crate::{Directory, File};
use ::file_system::{Permission, Permissions};
use alloc::borrow::ToOwned;
use alloc::vec::Vec;
use core::ptr;
use file_system::{
    AccessFlags, AttributeFlags, Attributes, Context, Flags, Kind, Path, PathOwned, Statistics,
};
use io_error::Result;
use portable_atomic_util::Arc;
use shared::future::{SingleCopy, single_copy};
use task::TaskIdentifier;
use users::UserIdentifier;

impl<'a> DirectoryCapability<'a> {
    /// The root of the namespace, with each mount below it.
    ///
    /// It gives the access of an absolute path: a lookup follows absolute symbolic
    /// links and keeps `..` at the root. The file permissions of the task are its only
    /// limit. Use [`VirtualFileSystem::pin_directory`] to confine lookups.
    #[cfg(feature = "namespace_capability")]
    pub const fn namespace(virtual_file_system: &'a VirtualFileSystem) -> Self {
        Self(CapabilityRoot::Namespace(virtual_file_system))
    }

    pub(super) fn virtual_file_system(&self) -> &'a VirtualFileSystem {
        match &self.0 {
            #[cfg(feature = "namespace_capability")]
            CapabilityRoot::Namespace(virtual_file_system) => virtual_file_system,
            CapabilityRoot::Pinned(directory) => directory.virtual_file_system,
        }
    }

    pub(super) fn lookup_root(&self) -> LookupRoot<'_> {
        match &self.0 {
            #[cfg(feature = "namespace_capability")]
            CapabilityRoot::Namespace(virtual_file_system) => {
                LookupRoot::Namespace(virtual_file_system)
            }
            CapabilityRoot::Pinned(directory) => LookupRoot::Pinned(directory),
        }
    }

    /// Open a child directory and make it the root of a new capability.
    pub async fn pin_directory(
        &self,
        task: TaskIdentifier,
        path: &Path,
        follow_final: bool,
    ) -> Result<Self> {
        self.virtual_file_system()
            .pin_directory_with_root(task, path, Some(self.lookup_root()), follow_final)
            .await
    }

    /// List a directory reached through this capability.
    pub async fn open_directory(
        &self,
        task: TaskIdentifier,
        path: &Path,
    ) -> Result<crate::SynchronousDirectory<'a>> {
        self.virtual_file_system()
            .open_directory_with_root(task, path, Some(self.lookup_root()), true)
            .await
            .map(Directory::into_blocking_directory)
    }

    /// Open a file reached through this capability.
    pub async fn open_file(
        &self,
        task: TaskIdentifier,
        path: &Path,
        flags: Flags,
        follow_final: bool,
    ) -> Result<File<'a>> {
        self.virtual_file_system()
            .open_with_root(
                path,
                flags,
                task,
                Some(self.lookup_root()),
                follow_final,
                Permissions::FILE_DEFAULT,
                false,
            )
            .await
            .map(|(file, _)| file)
    }

    /// Open an executable for reading and return metadata from the same lookup.
    pub async fn open_executable(
        &self,
        task: TaskIdentifier,
        path: &Path,
    ) -> Result<(File<'a>, Statistics)> {
        let (file, statistics) = self
            .virtual_file_system()
            .open_with_root(
                path,
                AccessFlags::Read.into(),
                task,
                Some(self.lookup_root()),
                true,
                Permissions::FILE_DEFAULT,
                true,
            )
            .await?;
        Ok((file, statistics.ok_or(io_error::Kind::InputOutput)?))
    }

    pub async fn create_directory(&self, task: TaskIdentifier, path: &Path) -> Result<()> {
        self.virtual_file_system()
            .create_directory_with_root(
                task,
                path,
                Some(self.lookup_root()),
                Permissions::DIRECTORY_DEFAULT,
                None,
            )
            .await
            .map(|_| ())
    }

    pub async fn remove(&self, task: TaskIdentifier, path: &Path, mode: RemovalMode) -> Result<()> {
        self.virtual_file_system()
            .remove_with_root(task, path, Some(self.lookup_root()), mode)
            .await
    }

    pub async fn rename(
        &self,
        task: TaskIdentifier,
        from: &Path,
        to: &Self,
        destination: &Path,
    ) -> Result<()> {
        self.virtual_file_system()
            .rename_with_root(
                task,
                from,
                destination,
                Some(self.lookup_root()),
                Some(to.lookup_root()),
                false,
            )
            .await
    }

    pub async fn get_statistics(
        &self,
        task: TaskIdentifier,
        path: &Path,
        follow_final: bool,
    ) -> Result<Statistics> {
        self.virtual_file_system()
            .get_statistics_for_task_with_follow_with_root(
                task,
                path,
                follow_final,
                Some(self.lookup_root()),
            )
            .await
    }
}

impl Drop for PinnedDirectory<'_> {
    fn drop(&mut self) {
        if self.pins_path {
            self.virtual_file_system.path_pins.lock(|pins| {
                let mut pins = pins.borrow_mut();
                pins.retain(|pin| !Arc::ptr_eq(&pin.path, &self.path));
                if pins.is_empty() {
                    *pins = Vec::new();
                }
            });
        }
    }
}

impl VirtualFileSystem {
    /// Resolve a directory path once, following symbolic links and verifying
    /// that it names an accessible directory on a mount with confined namespace
    /// guarantees.
    ///
    /// Callers can keep the returned canonical path as the `root` argument to
    /// `*_beneath` operations; subsequent revalidation of that `root` does not
    /// follow symbolic links.
    pub async fn resolve_directory_root(
        &self,
        task: TaskIdentifier,
        path: impl AsRef<Path>,
    ) -> Result<PathOwned> {
        let file_systems = self.read_file_systems().await;
        let user = self.task_manager.get_user(task)?;
        let mut resolved =
            self.resolve_path(&file_systems, path.as_ref(), true, false, user, task)?;
        self.check_capability_root(&file_systems, &mut resolved, user, Permission::Execute)?;
        self.validate_confined_root(&file_systems, &resolved.path, user, task)?;
        Ok(resolved.path.as_ref().to_owned())
    }

    /// Grant an absolute directory and pin it for later relative lookups.
    pub async fn pin_directory<'a>(
        &'a self,
        task: TaskIdentifier,
        path: &Path,
    ) -> Result<DirectoryCapability<'a>> {
        self.pin_directory_with_root(task, path, None, true).await
    }

    async fn pin_directory_with_root<'a>(
        &'a self,
        task: TaskIdentifier,
        path: &Path,
        root: Option<LookupRoot<'_>>,
        follow_final: bool,
    ) -> Result<DirectoryCapability<'a>> {
        let mut file_systems = self.write_file_systems().await;
        let user = self.task_manager.get_user(task)?;
        let mut resolved = self.resolve_path_with_root(
            &file_systems,
            path,
            follow_final,
            false,
            user,
            task,
            root,
        )?;
        self.check_capability_root(
            &file_systems,
            &mut resolved,
            user,
            Permission::Read | Permission::Execute,
        )?;
        let path = Arc::new(resolved.path.as_ref().to_owned());
        let context = Self::open_resolved_directory_context(&file_systems, &mut resolved)?;
        let mount = &mut file_systems[resolved.mount_index];
        let pins_path = !mount.file_system.supports_directory_entry_operations();
        if pins_path {
            self.path_pins.lock(|pins| {
                pins.borrow_mut().push(DirectoryPathPin {
                    file_system: mount.file_system,
                    path: path.clone(),
                });
            });
        }
        Ok(DirectoryCapability(CapabilityRoot::Pinned(
            PinnedDirectory {
                virtual_file_system: self,
                path,
                directory: self
                    .directory_from_context(mount, context)
                    .into_synchronous_directory(),
                pins_path,
            },
        )))
    }

    pub(super) fn protects_pinned_path(&self, mount: &InternalFileSystem, path: &Path) -> bool {
        let path = path.as_str().trim_end_matches('/');
        self.path_pins.lock(|pins| {
            pins.borrow().iter().any(|pin| {
                ptr::eq(pin.file_system, mount.file_system)
                    && pin
                        .path
                        .as_str()
                        .strip_prefix(path)
                        .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with('/'))
            })
        })
    }

    fn check_capability_root(
        &self,
        file_systems: &FileSystemsArray,
        resolved: &mut ResolvedTarget<'_>,
        user: UserIdentifier,
        permission: Permission,
    ) -> Result<()> {
        if !file_systems[resolved.mount_index]
            .file_system
            .supports_confined_namespace()
        {
            return Err(io_error::Kind::PathEscapesRoot);
        }
        let mut attributes = Attributes::new().set_mask(
            AttributeFlags::Kind
                | AttributeFlags::User
                | AttributeFlags::Group
                | AttributeFlags::Permissions,
        );
        Self::target_attributes(file_systems, resolved, &mut attributes)?;
        match attributes.get_kind() {
            Some(Kind::Directory) => {}
            Some(Kind::SymbolicLink) => return Err(io_error::Kind::SymlinkLoop),
            _ => return Err(io_error::Kind::NotADirectory),
        }
        self.check_attributes_permissions(&attributes, permission, user)
    }

    pub async fn open_directory<'a>(
        &'a self,
        task: TaskIdentifier,
        path: &impl AsRef<Path>,
    ) -> Result<Directory<'a>> {
        self.open_directory_with_root(task, path.as_ref(), None, true)
            .await
    }

    /// Open a directory, controlling whether a final symbolic link is followed.
    pub async fn open_directory_with_lookup<'a>(
        &'a self,
        task: TaskIdentifier,
        path: &impl AsRef<Path>,
        follow_final: bool,
    ) -> Result<Directory<'a>> {
        self.open_directory_with_root(task, path.as_ref(), None, follow_final)
            .await
    }

    /// Resolve relative paths beneath the supplied root directory.
    pub async fn open_directory_beneath<'a>(
        &'a self,
        task: TaskIdentifier,
        path: &impl AsRef<Path>,
        root: &Path,
    ) -> Result<Directory<'a>> {
        self.open_directory_with_root(task, path.as_ref(), Some(LookupRoot::Path(root)), true)
            .await
    }

    /// Resolve relative paths beneath the supplied root directory, controlling
    /// whether a final symbolic link is followed.
    pub async fn open_directory_beneath_with_lookup<'a>(
        &'a self,
        task: TaskIdentifier,
        path: &impl AsRef<Path>,
        root: &Path,
        follow_final: bool,
    ) -> Result<Directory<'a>> {
        self.open_directory_with_root(
            task,
            path.as_ref(),
            Some(LookupRoot::Path(root)),
            follow_final,
        )
        .await
    }

    #[inline(never)]
    fn open_directory_with_root<'a>(
        &'a self,
        task: TaskIdentifier,
        path: &Path,
        root: Option<LookupRoot<'_>>,
        follow_final: bool,
    ) -> SingleCopy<impl Future<Output = Result<Directory<'a>>>> {
        single_copy(self.open_directory_with_root_body(task, path, root, follow_final))
    }

    async fn open_directory_with_root_body<'a>(
        &'a self,
        task: TaskIdentifier,
        path: &Path,
        root: Option<LookupRoot<'_>>,
        follow_final: bool,
    ) -> Result<Directory<'a>> {
        let mut file_systems = self.write_file_systems().await;

        let user = self.task_manager.get_user(task)?;
        let mut resolved = self.resolve_path_with_root(
            &file_systems,
            path,
            follow_final,
            false,
            user,
            task,
            root,
        )?;

        let mut attributes = Attributes::new().set_mask(
            AttributeFlags::Kind
                | AttributeFlags::User
                | AttributeFlags::Group
                | AttributeFlags::Permissions,
        );
        Self::target_attributes(&file_systems, &mut resolved, &mut attributes)?;
        let kind = *attributes.get_kind().ok_or(io_error::Kind::InputOutput)?;

        if kind == Kind::SymbolicLink {
            return Err(io_error::Kind::SymlinkLoop);
        }
        if kind != Kind::Directory {
            return Err(io_error::Kind::NotADirectory);
        }

        if !resolved.path.is_root()
            && !matches!(root, Some(LookupRoot::Pinned(root))
                if resolved.path.as_str() == root.path.as_str())
        {
            self.check_target_parent_permissions(
                &file_systems,
                &mut resolved,
                Permission::Execute,
                user,
                task,
            )?;
        }
        self.check_attributes_permissions(&attributes, Permission::Read, user)?;

        if file_systems[resolved.mount_index].access_time_policy == AccessTimePolicy::Always {
            // An unsynchronized or unrepresentable UTC must not prevent reading
            // existing storage. Keep its previous access timestamp in that case.
            if let Ok(time) = self.get_time() {
                let attributes = Attributes::new().set_access(time);
                let mask = attributes.get_mask().intersection(
                    file_systems[resolved.mount_index]
                        .file_system
                        .writable_attributes(),
                );
                Self::set_target_attributes(
                    &file_systems,
                    &mut resolved,
                    &attributes.set_mask(mask),
                )?;
            }
        }

        let context = Self::open_resolved_directory_context(&file_systems, &mut resolved)?;
        Ok(self.directory_from_context(&mut file_systems[resolved.mount_index], context))
    }

    fn open_resolved_directory_context(
        file_systems: &FileSystemsArray,
        resolved: &mut ResolvedTarget<'_>,
    ) -> Result<Context> {
        let backend = file_systems[resolved.mount_index].file_system;
        if let Some(directory_handle) = resolved.current_directory.take() {
            return Ok(directory_handle.into_context());
        }
        let mut context = Context::new_empty();
        if let Some(parent) = resolved.parent_directory.as_ref() {
            let entry_name = resolved.entry_name(file_systems)?;
            backend.lookup_directory_entry(parent.context(), entry_name, &mut context)?;
        } else {
            let relative_path = resolved.relative_path(file_systems)?;
            backend.lookup_directory(&mut context, relative_path)?;
        }
        Ok(context)
    }

    fn directory_from_context<'a>(
        &'a self,
        mount: &mut InternalFileSystem,
        context: Context,
    ) -> Directory<'a> {
        mount.reference_count += 1;
        Directory::new(
            self,
            mount.file_system,
            Flags::new(AccessFlags::Read, None, None),
            context,
            mount.identifier,
        )
    }
}
