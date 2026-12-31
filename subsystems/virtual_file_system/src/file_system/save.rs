use super::utilities::{OWNERSHIP, is_normal};
use super::{FileSystemsArray, VirtualFileSystem};
use ::file_system::{Permission, Permissions, Special};
use file_system::{AttributeFlags, Attributes, Kind, Path, Time};
use io_error::Result;
use shared::future::{SingleCopy, single_copy};
use task::TaskIdentifier;
use users::{GroupIdentifier, UserIdentifier};

/// What [`crate::File::save`] does with an existing file.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SaveMode {
    /// Create the file, or replace the existing one.
    Replace,
    /// Create the file. An existing entry gives `AlreadyExists`.
    CreateNew,
}

impl VirtualFileSystem {
    #[inline(never)]
    pub(crate) fn save_file(
        &self,
        task: TaskIdentifier,
        path: &Path,
        contents: &[u8],
        permissions: Permissions,
        mode: SaveMode,
    ) -> SingleCopy<impl Future<Output = Result<()>>> {
        single_copy(async move {
            // The checks and the save share the namespace lock.
            let file_systems = self.write_file_systems().await;
            self.save_file_locked(&file_systems, task, path, contents, permissions, mode)
        })
    }

    fn save_file_locked(
        &self,
        file_systems: &FileSystemsArray,
        task: TaskIdentifier,
        path: &Path,
        contents: &[u8],
        mut permissions: Permissions,
        mode: SaveMode,
    ) -> Result<()> {
        let user = self.task_manager.get_user(task)?;
        // A name with a separator at its end is a directory.
        if !is_normal(path) {
            return Err(io_error::Kind::InvalidPath);
        }
        let mut target = self.resolve_path(file_systems, path, false, true, user, task)?;
        let mut stored = Attributes::new().set_mask(AttributeFlags::Kind | OWNERSHIP);
        // An entry without attributes comes from an older volume. It counts as
        // missing, as in an open, and the save replaces it.
        let (exists, exclusive) =
            match Self::target_attributes(file_systems, &mut target, &mut stored) {
                Ok(()) => (true, false),
                Err(io_error::Kind::NotFound) => (false, mode == SaveMode::CreateNew),
                Err(io_error::Kind::MissingAttribute) => (false, false),
                Err(error) => return Err(error),
            };

        // Only root can store the set-user and set-group bits. A replacement by
        // another user clears them.
        let sticky = permissions.get_special() & Special::Sticky;
        if user != UserIdentifier::ROOT {
            permissions = permissions.set_special(sticky);
        }

        let time = self.get_time();
        let attributes = if exists {
            if mode == SaveMode::CreateNew {
                return Err(io_error::Kind::AlreadyExists);
            }
            match stored.get_kind() {
                Some(Kind::File) => {}
                Some(Kind::SymbolicLink) => return Err(io_error::Kind::SymlinkLoop),
                Some(Kind::Directory) => return Err(io_error::Kind::IsADirectory),
                _ => return Err(io_error::Kind::InvalidArgument),
            }
            // The lookup checked the search right on each directory of the path.
            self.check_attributes_permissions(&stored, Permission::Write, user)?;
            let previous = *stored
                .get_permissions()
                .ok_or(io_error::Kind::InputOutput)?;
            let kept = previous.set_special(previous.get_special() & Special::Sticky);
            let attributes = Attributes::new().set_permissions(permissions);
            if permissions != kept {
                let owner = *stored.get_user().ok_or(io_error::Kind::InputOutput)?;
                Self::authorize_metadata_change(user, owner, &attributes)?;
            }
            // Without UTC, the file keeps its times, as in an open.
            match time {
                Ok(time) => attributes.set_modification(time).set_status(time),
                Err(_) => attributes,
            }
        } else {
            self.check_target_parent_permissions(
                file_systems,
                &mut target,
                Permission::Write | Permission::Execute,
                user,
                task,
            )?;
            Self::new_file_attributes(
                user,
                self.users_manager.get_user_primary_group(user)?,
                time?,
                permissions,
            )
        };

        let entry = target.entry(file_systems)?;
        let mask = attributes
            .get_mask()
            .intersection(entry.file_system.writable_attributes());
        entry.save_file(&attributes.set_mask(mask), contents, exclusive)
    }

    /// The attributes of a file at its creation.
    pub(super) fn new_file_attributes(
        user: UserIdentifier,
        group: GroupIdentifier,
        time: Time,
        permissions: Permissions,
    ) -> Attributes {
        Attributes::new()
            .set_user(user)
            .set_group(group)
            .set_creation(time)
            .set_modification(time)
            .set_status(time)
            .set_access(time)
            .set_permissions(permissions)
            .set_kind(Kind::File)
    }
}
