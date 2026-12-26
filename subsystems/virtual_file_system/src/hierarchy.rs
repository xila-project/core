use alloc::{borrow::ToOwned, vec::Vec};

use file_system::{Kind, Path, Permission, Permissions, Special};
use task::TaskIdentifier;
use users::{GroupIdentifier, ROOT_HOME, UserIdentifier};

use crate::{Directory, VirtualFileSystem};
use io_error::Result;

/// `clear_temporary` moves a directory up when its path is longer than this. The
/// paths of its entries then stay far below the limit of a path, and the list of
/// pending entries stays small.
const LONG_PATH_LENGTH: usize = 256;

/// `clear_temporary` stops to list entries when this number of paths waits for
/// removal. It lists the remaining entries in another pass.
const MAXIMUM_PENDING_PATHS: usize = 32;

pub fn ignore_already_exists_error<T>(result: Result<T>) -> Result<()> {
    match result {
        Ok(_) | Err(io_error::Kind::AlreadyExists) => Ok(()),
        Err(error) => Err(error),
    }
}

async fn set_permissions_if_different(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    path: &Path,
    permissions: Permissions,
) -> Result<()> {
    if virtual_file_system
        .get_statistics_for_task(task, &path)
        .await?
        .permissions
        != permissions
    {
        virtual_file_system
            .set_permissions(task, path, permissions)
            .await?;
    }

    Ok(())
}

/// Each directory of the default hierarchy, with its permissions when they differ
/// from the permissions of a new directory. A parent is before its children.
static DIRECTORIES: [(&Path, Option<Permissions>); 35] = {
    // Without per-application identities, global application state is
    // root-only; applications keep data in <home>/applications/.
    const PRIVATE: Option<Permissions> = Some(Permissions::USER_FULL);
    // Each user can create entries in these directories. Only the owner of an
    // entry can remove or rename it (decision record 0043).
    const SHARED: Option<Permissions> = Some(Permissions::SHARED_DIRECTORY);
    // Refuse the network devices to the services without the right `connect`.
    // The class of the group applies to them, also if the other users have more
    // permissions (decision record 0429).
    const NETWORK: Option<Permissions> = Some(Permissions::new(
        Permission::all(),
        Permission::empty(),
        Permission::READ_EXECUTE,
        Special::NONE,
    ));
    [
        (Path::SYSTEM, None),
        (Path::SYSTEM_ACCOUNTS, None),
        (Path::SYSTEM_ACCOUNT_USERS, None),
        (Path::SYSTEM_ACCOUNT_GROUPS, None),
        (Path::SYSTEM_EXECUTABLES, None),
        (Path::SYSTEM_LIBRARIES, None),
        (Path::SYSTEM_SERVICES, None),
        (Path::CONFIGURATION, None),
        (Path::SYSTEM_CONFIGURATION, None),
        (Path::PACKAGE_CONFIGURATION, None),
        (Path::APPLICATION_CONFIGURATION, PRIVATE),
        (Path::SHARED_CONFIGURATION, None),
        (Path::DEVICES, SHARED),
        (Path::AUDIO_DEVICES, None),
        (Path::COMPUTE_DEVICES, None),
        (Path::GRAPHICS_DEVICES, None),
        (Path::INPUT_DEVICES, None),
        (Path::NETWORK_DEVICES, NETWORK),
        (Path::RANDOM_DEVICES, None),
        (Path::STANDARD_IO_DEVICES, None),
        (Path::STORAGE_DEVICES, None),
        (Path::TIME_DEVICES, None),
        (Path::APPLICATIONS, None),
        (Path::APPLICATION_EXECUTABLES, None),
        (Path::APPLICATION_LIBRARIES, None),
        (Path::APPLICATION_BUNDLES, None),
        (Path::DATA, None),
        (Path::SYSTEM_DATA, None),
        (Path::SYSTEM_LOGS, None),
        (Path::APPLICATION_DATA, PRIVATE),
        (Path::SHARED_DATA, SHARED),
        (Path::USERS, None),
        (Path::TEMPORARY, SHARED),
        (Path::TEMPORARY_CACHE, SHARED),
        (Path::TEMPORARY_SESSIONS, None),
    ]
};

/// The firmware continues after a file that takes the place of a directory. An
/// error would stop it at each start.
fn log_file_conflict(path: &Path) {
    log::error!(
        "Cannot use {}: a file takes the place of a directory",
        path.as_str()
    );
}

/// Create the system-owned directory tree. Repeated calls preserve contents.
///
/// A file that takes the place of a directory stays, with its owner and its
/// permissions. The function writes an error to the log and creates the other
/// directories. An operation that needs the directory then fails: without the
/// account directories, nobody can log in or create an account.
///
/// An existing `/users/root` must be owned by root. Return `PermissionDenied`
/// for a different owner.
pub async fn create_default_hierarchy(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
) -> Result<()> {
    set_permissions_if_different(
        virtual_file_system,
        task,
        Path::ROOT,
        Permissions::DIRECTORY_DEFAULT,
    )
    .await?;

    for &(path, permissions) in &DIRECTORIES {
        match virtual_file_system.create_directory(task, &path).await {
            Ok(()) | Err(io_error::Kind::AlreadyExists) => {}
            Err(io_error::Kind::NotADirectory) => {
                log_file_conflict(path);
                continue;
            }
            Err(error) => return Err(error),
        }
        let statistics = virtual_file_system
            .get_statistics_for_task(task, &path)
            .await?;
        if statistics.kind != Kind::Directory {
            // Do not change the owner or the permissions of the file.
            log_file_conflict(path);
            continue;
        }
        if let Some(permissions) = permissions
            && statistics.permissions != permissions
        {
            virtual_file_system
                .set_permissions(task, path, permissions)
                .await?;
        }
        // After the permissions: a new directory gives write permission to its
        // group. The owner has all permissions, so it must be root.
        if path == Path::NETWORK_DEVICES
            && (statistics.user != UserIdentifier::ROOT
                || statistics.group != GroupIdentifier::OFFLINE_SERVICES)
        {
            virtual_file_system
                .set_ownership(
                    task,
                    path,
                    Some(UserIdentifier::ROOT),
                    Some(GroupIdentifier::OFFLINE_SERVICES),
                )
                .await?;
        }
    }

    // A power cut during the first start can leave this home empty and without
    // attributes. An error here would stop each later start.
    let root_home = Path::from_str(ROOT_HOME);
    match virtual_file_system
        .recover_user_home(task, root_home, UserIdentifier::ROOT, GroupIdentifier::ROOT)
        .await
    {
        Err(io_error::Kind::NotADirectory) => {
            log_file_conflict(root_home);
            Ok(())
        }
        result => result.map(|_| ()),
    }
}

/// Remove every entry below `/temporary`, preserving the directory itself and
/// the subdirectories of the default hierarchy.
///
/// Every user can write below `/temporary`, and the firmware stops when this
/// function fails. An entry that cannot be removed is kept with a warning. Only
/// a `/temporary` that cannot be opened is an error.
pub async fn clear_temporary(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
) -> Result<()> {
    // The directories `create_default_hierarchy` owns are emptied but kept:
    // removing them would recreate them, and write them, at every boot.
    clear_directory_contents(
        virtual_file_system,
        task,
        Path::TEMPORARY,
        &[
            Path::TEMPORARY_CACHE.as_str(),
            Path::TEMPORARY_SESSIONS.as_str(),
        ],
    )
    .await
}

/// Remove the entries below `path` in passes. Each pass lists a limited number of
/// entries. A power cut leaves a valid tree, and the next boot continues.
///
/// Limit: when the first `MAXIMUM_PENDING_PATHS` entries of a pass cannot be
/// removed, the entries after them stay until a boot can remove those entries.
/// In a subdirectory, fewer of them are enough, because the list also holds the
/// paths that wait in its parents.
async fn clear_directory_contents(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    path: &Path,
    kept: &[&str],
) -> Result<()> {
    // Post-order traversal: only keep pending siblings and ancestor removals,
    // not the entire tree or a chain of recursively polled futures.
    let mut pending = Vec::new();
    let mut moved = 0;
    let mut incomplete = true;
    let mut removed = true;

    loop {
        let Some((directory_path, remove)) = pending.pop() else {
            // A pass that removes and moves nothing ends the function: the listed
            // entries cannot be removed. No other program writes at boot.
            if !(incomplete && removed) {
                return Ok(());
            }
            incomplete = false;
            removed = false;
            pending.push((path.to_owned(), false));
            continue;
        };
        if remove {
            let result = virtual_file_system.remove(task, &directory_path).await;
            removed |= result.is_ok();
            // A directory with entries that wait for the next pass is not empty.
            if !(incomplete && result == Err(io_error::Kind::DirectoryNotEmpty)) {
                warn_if_not_cleared(result);
            }
            continue;
        }

        // A rename can make a tree deeper than a path can be long.
        if directory_path.get_length() > LONG_PATH_LENGTH {
            let result = loop {
                // A relative name can always follow the path.
                let target = path
                    .append(&alloc::format!("~{moved}"))
                    .ok_or(io_error::Kind::InvalidPath)?;
                moved += 1;
                match virtual_file_system
                    .rename_exclusive(task, &directory_path, &target)
                    .await
                {
                    // The name is taken. Try the next number.
                    Err(io_error::Kind::AlreadyExists) => {}
                    result => break result,
                }
            };
            if result.is_ok() {
                // The next pass lists it at its new path, without the parents
                // that wait for removal here.
                incomplete = true;
                removed = true;
                continue;
            }
            warn_if_not_cleared(result);
        }

        let is_root = directory_path.as_str() == path.as_str();
        if !is_root && !kept.contains(&directory_path.as_str()) {
            // This also removes an empty directory that cannot be opened.
            pending.push((directory_path.clone(), true));
        }
        let mut directory = match Directory::open(virtual_file_system, task, &directory_path).await
        {
            Ok(directory) => directory,
            Err(error) if is_root => return Err(error),
            Err(error) => {
                warn_if_not_cleared(Err(error));
                continue;
            }
        };
        loop {
            let entry = match directory.read().await {
                Ok(Some(entry)) => entry,
                // The end of the directory, or a read error.
                end => {
                    warn_if_not_cleared(end.map(drop));
                    break;
                }
            };
            // Following either entry would revisit directories or escape the root.
            if entry.name == "." || entry.name == ".." {
                continue;
            }
            if let Some(entry_path) = entry.join_path(&directory_path) {
                pending.push((entry_path, entry.kind != Kind::Directory));
                // Each directory adds an entry, so that each pass goes down to
                // an entry that it can remove.
                if pending.len() >= MAXIMUM_PENDING_PATHS {
                    incomplete = true;
                    break;
                }
            }
        }
        // Never mutate a directory while its entries are being enumerated.
        warn_if_not_cleared(directory.close(virtual_file_system).await);
    }
}

/// The log does not contain the path, because it can contain names of users.
fn warn_if_not_cleared(result: Result<()>) {
    if let Err(error) = result {
        log::warning!("Cannot clear a temporary entry: {error}");
    }
}

pub async fn clean_devices_in_directory(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    path: &Path,
) -> Result<()> {
    for entry in Directory::open(virtual_file_system, task, path).await? {
        if entry.kind != Kind::File {
            continue;
        }

        let entry_path = path
            .append(&entry.name)
            .ok_or(io_error::Kind::InvalidPath)?;
        let kind = virtual_file_system.get_statistics(&entry_path).await?.kind;

        if kind != Kind::CharacterDevice && kind != Kind::BlockDevice {
            continue;
        }

        match virtual_file_system.remove(task, &entry_path).await {
            // Main ignored `InvalidIdentifier` here: a device entry whose
            // registration is already gone. That condition is `BadDescriptor`
            // in the unified model. Removal opens no descriptor with an access
            // mode, so the mode violations that moved from `PermissionDenied`
            // to `BadDescriptor` cannot reach this arm.
            Ok(()) | Err(io_error::Kind::BadDescriptor) => {}
            Err(error) => return Err(error),
        }
    }

    Ok(())
}

pub async fn clean_devices(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
) -> Result<()> {
    clean_devices_in_directory(virtual_file_system, task, Path::DEVICES).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignore_already_exists_error_only_suppresses_existing_paths() {
        assert_eq!(
            ignore_already_exists_error::<()>(Err(io_error::Kind::AlreadyExists)),
            Ok(())
        );
        assert_eq!(
            ignore_already_exists_error::<()>(Err(io_error::Kind::PermissionDenied)),
            Err(io_error::Kind::PermissionDenied)
        );
    }
}
