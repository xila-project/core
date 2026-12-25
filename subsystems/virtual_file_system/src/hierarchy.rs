use alloc::{borrow::ToOwned, vec::Vec};

use ::file_system::Permissions;
use file_system::{Kind, Path};
use task::TaskIdentifier;
use users::{GroupIdentifier, ROOT_HOME, UserIdentifier};

use crate::{Directory, VirtualFileSystem};
use io_error::Result;

/// `clear_temporary` moves a directory up when its path is longer than this. The
/// paths of its entries then stay far below the limit of a path, and the list of
/// pending entries stays small.
const LONG_PATH_LENGTH: usize = 256;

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

/// Create the system-owned directory tree. Repeated calls preserve contents.
///
/// An existing `/users/root` must be a directory owned by root. Return
/// `NotADirectory` for other entry types or `PermissionDenied` for a different owner.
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

    let paths = [
        Path::SYSTEM,
        Path::SYSTEM_ACCOUNTS,
        Path::SYSTEM_ACCOUNT_USERS,
        Path::SYSTEM_ACCOUNT_GROUPS,
        Path::SYSTEM_EXECUTABLES,
        Path::SYSTEM_LIBRARIES,
        Path::SYSTEM_SERVICES,
        Path::CONFIGURATION,
        Path::SYSTEM_CONFIGURATION,
        Path::PACKAGE_CONFIGURATION,
        Path::APPLICATION_CONFIGURATION,
        Path::SHARED_CONFIGURATION,
        Path::DEVICES,
        Path::AUDIO_DEVICES,
        Path::COMPUTE_DEVICES,
        Path::GRAPHICS_DEVICES,
        Path::INPUT_DEVICES,
        Path::NETWORK_DEVICES,
        Path::RANDOM_DEVICES,
        Path::STANDARD_IO_DEVICES,
        Path::STORAGE_DEVICES,
        Path::TIME_DEVICES,
        Path::APPLICATIONS,
        Path::APPLICATION_EXECUTABLES,
        Path::APPLICATION_LIBRARIES,
        Path::APPLICATION_BUNDLES,
        Path::DATA,
        Path::SYSTEM_DATA,
        Path::SYSTEM_LOGS,
        Path::APPLICATION_DATA,
        Path::SHARED_DATA,
        Path::USERS,
        Path::TEMPORARY,
        Path::TEMPORARY_CACHE,
        Path::TEMPORARY_SESSIONS,
    ];

    for path in paths {
        match virtual_file_system.create_directory(task, &path).await {
            Ok(()) => {}
            Err(io_error::Kind::AlreadyExists) => {
                if virtual_file_system
                    .get_statistics_for_task(task, &path)
                    .await?
                    .kind
                    != Kind::Directory
                {
                    return Err(io_error::Kind::NotADirectory);
                }
            }
            Err(error) => return Err(error),
        }
    }

    set_permissions_if_different(
        virtual_file_system,
        task,
        Path::DEVICES,
        Permissions::ALL_FULL,
    )
    .await?;

    // Without per-application identities, global application state is
    // root-only; applications keep data in <home>/applications/.
    for path in [Path::APPLICATION_DATA, Path::APPLICATION_CONFIGURATION] {
        set_permissions_if_different(virtual_file_system, task, path, Permissions::USER_FULL)
            .await?;
    }

    for path in [Path::SHARED_DATA, Path::TEMPORARY, Path::TEMPORARY_CACHE] {
        set_permissions_if_different(
            virtual_file_system,
            task,
            path,
            Permissions::SHARED_DIRECTORY,
        )
        .await?;
    }

    virtual_file_system
        .provision_user_home(
            task,
            Path::from_str(ROOT_HOME),
            UserIdentifier::ROOT,
            GroupIdentifier::ROOT,
        )
        .await
        .map(|_| ())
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

async fn clear_directory_contents(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    path: &Path,
    kept: &[&str],
) -> Result<()> {
    // Post-order traversal: only keep pending siblings and ancestor removals,
    // not the entire tree or a chain of recursively polled futures.
    let mut pending = Vec::new();
    pending.push((path.to_owned(), false));
    let mut moved = 0;

    while let Some((mut directory_path, remove)) = pending.pop() {
        if remove {
            warn_if_not_cleared(virtual_file_system.remove(task, &directory_path).await);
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
                    Ok(()) => {
                        directory_path = target;
                        break Ok(());
                    }
                    // The name is taken. Try the next number.
                    Err(io_error::Kind::AlreadyExists) => {}
                    Err(error) => break Err(error),
                }
            };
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
            }
        }
        // Never mutate a directory while its entries are being enumerated.
        warn_if_not_cleared(directory.close(virtual_file_system).await);
    }

    Ok(())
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
