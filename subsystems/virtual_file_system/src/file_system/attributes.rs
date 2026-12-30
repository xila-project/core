use super::VirtualFileSystem;
use super::utilities::{LookupRoot, attributes_equal};
use crate::ItemStatic;
use ::file_system::Permissions;
use file_system::AttributeOperations;
use file_system::{
    AttributeFlags, Attributes, Context, FileSystemOperations, Kind, Path, Statistics,
};
use io_error::Result;
use shared::future::{SingleCopy, single_copy};
use task::TaskIdentifier;
use users::{GroupIdentifier, UserIdentifier};

impl VirtualFileSystem {
    pub fn get_statistics(
        &self,
        path: &impl AsRef<Path>,
    ) -> impl Future<Output = Result<Statistics>> {
        self.get_statistics_path(path.as_ref(), true)
    }

    /// Read path metadata for an explicit task, including from synchronous adapters
    /// whose polling context does not carry an Embassy task waker.
    pub fn get_statistics_for_task<'a>(
        &'a self,
        task: TaskIdentifier,
        path: &'a impl AsRef<Path>,
    ) -> impl core::future::Future<Output = Result<Statistics>> + 'a {
        self.get_statistics_for_task_with_follow_with_root(task, path.as_ref(), true, None)
    }

    /// Read metadata for the directory entry itself without following its final link.
    pub fn get_link_statistics_for_task<'a>(
        &'a self,
        task: TaskIdentifier,
        path: &'a impl AsRef<Path>,
    ) -> impl core::future::Future<Output = Result<Statistics>> + 'a {
        self.get_statistics_for_task_with_follow_with_root(task, path.as_ref(), false, None)
    }

    /// Whether only root can change what `path` names: root alone can write each
    /// directory of the path and the entry itself, and none is a symbolic link.
    ///
    /// Supply an absolute path without `.` and `..`. The answer stays valid for
    /// other users, so a caller can resolve the path again.
    pub async fn is_controlled_by_root(&self, task: TaskIdentifier, path: &Path) -> Result<bool> {
        let text = path.as_str();
        // "/", then each directory of the path, then the entry.
        let ends = text
            .match_indices('/')
            .map(|(index, _)| index.max(1))
            .chain([text.len()]);
        for end in ends {
            let statistics = self
                .get_link_statistics_for_task(task, &Path::new(&text[..end]))
                .await?;
            if statistics.kind == Kind::SymbolicLink || !statistics.is_written_by_root_only() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Return metadata for the directory entry itself without following a final symbolic link.
    pub fn get_link_statistics(
        &self,
        path: &impl AsRef<Path>,
    ) -> impl Future<Output = Result<Statistics>> {
        self.get_statistics_path(path.as_ref(), false)
    }

    #[inline(never)]
    fn get_statistics_path(
        &self,
        path: &Path,
        follow_final: bool,
    ) -> SingleCopy<impl Future<Output = Result<Statistics>>> {
        single_copy(async move {
            let task = self.task_manager.try_get_current_task_identifier().await?;
            self.get_statistics_for_task_with_follow_with_root(task, path, follow_final, None)
                .await
        })
    }

    /// Resolve relative paths beneath the supplied root directory.
    pub fn get_statistics_beneath(
        &self,
        task: TaskIdentifier,
        path: &impl AsRef<Path>,
        follow_final: bool,
        root: &Path,
    ) -> impl Future<Output = Result<Statistics>> {
        self.get_statistics_for_task_with_follow_with_root(
            task,
            path.as_ref(),
            follow_final,
            Some(LookupRoot::Path(root)),
        )
    }

    #[inline(never)]
    pub(super) fn get_statistics_for_task_with_follow_with_root(
        &self,
        task: TaskIdentifier,
        path: &Path,
        follow_final: bool,
        root: Option<LookupRoot<'_>>,
    ) -> SingleCopy<impl Future<Output = Result<Statistics>>> {
        single_copy(self.get_statistics_for_task_with_follow_with_root_body(
            task,
            path,
            follow_final,
            root,
        ))
    }

    async fn get_statistics_for_task_with_follow_with_root_body(
        &self,
        task: TaskIdentifier,
        path: &Path,
        follow_final: bool,
        root: Option<LookupRoot<'_>>,
    ) -> Result<Statistics> {
        let file_systems = self.read_file_systems().await;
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

        let mut attributes = Attributes::new().set_mask(AttributeFlags::all());
        Self::target_attributes(&file_systems, &mut resolved, &mut attributes)?;
        let mount = file_systems[resolved.mount_index].identifier;
        Statistics::from_attributes(&attributes, mount).ok_or(io_error::Kind::InputOutput)
    }

    /// Record a mutation timestamp (modification and status change time) on an
    /// open file handle.
    ///
    /// The backend stores the times in the handle's pending metadata, so they
    /// are committed atomically with the file data on the next sync or close
    /// of the handle instead of costing a separate metadata commit. A backend
    /// that cannot persist times reports `Unsupported`, which is not an error
    /// here.
    pub(crate) fn set_handle_times(
        file_system: &dyn FileSystemOperations,
        context: &mut Context,
        time: file_system::Time,
    ) -> Result<()> {
        let attributes = Attributes::new().set_modification(time).set_status(time);
        let mask = attributes
            .get_mask()
            .intersection(file_system.writable_attributes());
        if mask.is_empty() {
            return Ok(());
        }
        match AttributeOperations::set_attributes(file_system, context, &attributes.set_mask(mask))
        {
            Err(io_error::Kind::Unsupported) => Ok(()),
            result => result.map(|_| ()),
        }
    }

    /// Current UTC time when the clock is synchronized.
    pub(crate) fn current_time(&self) -> Result<file_system::Time> {
        self.get_time()
    }

    /// Record a mutation timestamp on an open handle of a regular file, using
    /// the current UTC time. When UTC is unavailable the previous timestamps
    /// are kept, as on open.
    pub(crate) fn touch_handle_modification_time(
        &self,
        item: &ItemStatic,
        context: &mut Context,
    ) -> Result<()> {
        let ItemStatic::File(file_system) = item else {
            return Ok(());
        };
        let Ok(time) = self.get_time() else {
            return Ok(());
        };
        Self::set_handle_times(*file_system, context, time)
    }

    /// Single-attempt metadata adapter: never block an executor waiting for a
    /// namespace guard held by another task. Path mutations use the same guard.
    pub(crate) fn set_handle_attributes(
        &self,
        authority: &task::TaskAuthority<'_>,
        item: &ItemStatic,
        context: &mut Context,
        attributes: &Attributes,
    ) -> Result<()> {
        if attributes.get_mask().is_empty() {
            return Ok(());
        }
        let _namespace = self
            .file_systems
            .try_write()
            .map_err(|_| io_error::Kind::WouldBlock)?;
        let user = authority.user()?;
        let operations = item
            .as_attributes_operations()
            .ok_or(io_error::Kind::Unsupported)?;
        let mut current = Attributes::new().set_mask(attributes.get_mask() | AttributeFlags::User);
        operations.get_attributes(context, &mut current)?;
        Self::authorize_metadata_change(
            user,
            *current.get_user().ok_or(io_error::Kind::InputOutput)?,
            attributes,
        )?;
        if attributes
            .get_mask()
            .intersects(AttributeFlags::User | AttributeFlags::Group)
        {
            return Err(io_error::Kind::Unsupported);
        }
        let current_mask = current.get_mask().intersection(attributes.get_mask());
        let current_for_mask = current.set_mask(current_mask);
        if attributes_equal(&current_for_mask, attributes) {
            return Ok(());
        }
        operations.set_attributes(context, attributes)?;
        Ok(())
    }

    /// Update timestamps after resolving beneath an immutable preopen authority.
    pub async fn set_times_beneath(
        &self,
        task: TaskIdentifier,
        path: &impl AsRef<Path>,
        follow_final: bool,
        root: &Path,
        access: Option<file_system::Time>,
        modification: Option<file_system::Time>,
    ) -> Result<()> {
        self.set_times_beneath_inner(
            task,
            path.as_ref(),
            follow_final,
            root,
            access,
            modification,
        )
        .await
    }

    async fn set_times_beneath_inner(
        &self,
        task: TaskIdentifier,
        path: &Path,
        follow_final: bool,
        root: &Path,
        access: Option<file_system::Time>,
        modification: Option<file_system::Time>,
    ) -> Result<()> {
        let file_systems = self.write_file_systems().await;
        let user = self.task_manager.get_user(task)?;
        let mut resolved = self.resolve_path_with_root(
            &file_systems,
            path,
            follow_final,
            false,
            user,
            task,
            Some(LookupRoot::Path(root)),
        )?;
        let mut attributes = Attributes::new();
        if let Some(time) = access {
            attributes = attributes.set_access(time);
        }
        if let Some(time) = modification {
            attributes = attributes.set_modification(time);
        }
        let mut owner = Attributes::new().set_mask(AttributeFlags::User);
        Self::target_attributes(&file_systems, &mut resolved, &mut owner)?;
        Self::authorize_metadata_change(
            user,
            *owner.get_user().ok_or(io_error::Kind::InputOutput)?,
            &attributes,
        )?;
        Self::set_target_attributes(&file_systems, &mut resolved, &attributes)
    }

    pub async fn set_ownership(
        &self,
        task: TaskIdentifier,
        path: impl AsRef<Path>,
        user: Option<UserIdentifier>,
        group: Option<GroupIdentifier>,
    ) -> Result<()> {
        self.set_ownership_inner(task, path.as_ref(), user, group)
            .await
    }

    async fn set_ownership_inner(
        &self,
        task: TaskIdentifier,
        path: &Path,
        user: Option<UserIdentifier>,
        group: Option<GroupIdentifier>,
    ) -> Result<()> {
        let file_systems = self.write_file_systems().await; // Serialize metadata authority with mutation.
        let current_user = self.task_manager.get_user(task)?;
        let mut resolved =
            self.resolve_path(&file_systems, path, true, false, current_user, task)?;

        let mut attributes = Attributes::new();
        if let Some(user) = user {
            attributes = attributes.set_user(user);
        }
        if let Some(group) = group {
            attributes = attributes.set_group(group);
        }
        let mut owner = Attributes::new().set_mask(AttributeFlags::User);
        Self::target_attributes(&file_systems, &mut resolved, &mut owner)?;
        Self::authorize_metadata_change(
            current_user,
            *owner.get_user().ok_or(io_error::Kind::InputOutput)?,
            &attributes,
        )?;
        Self::set_target_attributes(&file_systems, &mut resolved, &attributes)
    }

    pub async fn set_permissions(
        &self,
        task: TaskIdentifier,
        path: impl AsRef<Path>,
        permissions: Permissions,
    ) -> Result<()> {
        self.set_permissions_inner(task, path.as_ref(), permissions)
            .await
    }

    #[inline(never)]
    fn set_permissions_inner(
        &self,
        task: TaskIdentifier,
        path: &Path,
        permissions: Permissions,
    ) -> SingleCopy<impl Future<Output = Result<()>>> {
        single_copy(self.set_permissions_inner_body(task, path, permissions))
    }

    async fn set_permissions_inner_body(
        &self,
        task: TaskIdentifier,
        path: &Path,
        permissions: Permissions,
    ) -> Result<()> {
        let file_systems = self.write_file_systems().await; // Get the file systems
        let current_user = self.task_manager.get_user(task)?;
        let mut resolved =
            self.resolve_path(&file_systems, path, true, false, current_user, task)?;

        let attributes = Attributes::new().set_permissions(permissions);
        let mut owner = Attributes::new().set_mask(AttributeFlags::User);
        Self::target_attributes(&file_systems, &mut resolved, &mut owner)?;
        Self::authorize_metadata_change(
            current_user,
            *owner.get_user().ok_or(io_error::Kind::InputOutput)?,
            &attributes,
        )?;
        Self::set_target_attributes(&file_systems, &mut resolved, &attributes)
    }
}
