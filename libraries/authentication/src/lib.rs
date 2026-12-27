//! # Authentication Module
//!
//! The Authentication module provides user and group management functionality for the Xila operating system.
//! It handles user authentication, password hashing, and secure storage of user/group information.
//!
//! ## Features
//!
//! - **User Management**: Create, authenticate, rename and manage user accounts
//! - **Group Management**: Create and manage user groups
//! - **Password Security**: Salted password derivation with PBKDF2-HMAC-SHA-256
//! - **File-based Storage**: Persistent storage of user and group data in JSON format
//! - **Async Operations**: All operations are asynchronous for better performance
//!
//! ## File Structure
//!
//! - Users are stored in `/system/accounts/users/`, one record per user, in a
//!   file named after the user
//! - Groups are stored in `/system/accounts/groups/`
//! - Random salt generation uses `/devices/random/source`
//!
//! ## User names
//!
//! New and renamed accounts must satisfy [`users::names::is_valid_user_name`]: an
//! ASCII letter followed by at most 31 ASCII letters, digits, `_` or `-`.
//! Existing accounts load whatever their name, but record lookups always
//! reject names that are not a single ordinary directory entry.
//!
//! ## Home directories
//!
//! Account creation records and provisions a home at `/users/<user name>`.
//! File system initialization provisions the built-in root account's home at
//! [`users::ROOT_HOME`].
//!
//! Renaming an account ([`user::change_user_name`]) keeps its recorded home, as Linux
//! `usermod --login` does without `--move-home`. Moving a home is a separate,
//! explicit operation that Xila does not perform implicitly.
//!
//! ## Accounts without a password
//!
//! An empty password never opens a session. [`user::authenticate_user`]
//! returns [`Error::PasswordNotSet`] for an account whose record has an empty
//! `hash`. The login asks for a new password and calls
//! [`user::set_first_password`], which works only for such an account.
//! Accounts with legacy SHA-512 credentials cannot log in. Reinstall the
//! storage image, or remove the account records with
//! `recovery::reset_accounts` (the `recovery` feature), then create the
//! accounts again.
//! [`user::create_user`] and [`user::create_first_user`] refuse an empty
//! password with [`Error::EmptyPassword`]. Decision record 0084
//! (`documentation/decisions/0084-seeded-administrator-without-password.md`)
//! gives the reasons.
//!
//! A record with the reserved hash [`user::LOGIN_DISABLED_HASH`] identifies a
//! service account. It can own files and run tasks started by the system.
//! Authentication and password changes return [`Error::LoginDisabled`].
//! The users manager records this state for callers that grant identities.
//!
//! ## Account record versions
//!
//! Records carry a `version` field ([`user::USER_RECORD_VERSION`]). Version 1 adds
//! the `home` field. Records without a `version` are version 0, written before
//! homes were recorded: their home is `/users/<identifier>`, the path they
//! already used. That fallback is applied in memory when the record is read,
//! so booting never writes to storage; a version 0 record is upgraded only when
//! it is rewritten anyway (password change or rename), and then records the
//! same `/users/<identifier>` home. Records of an unknown version, or version 1
//! records without a valid home, are rejected. Firmware older than version 1
//! ignores the new fields and falls back to `/users/<identifier>`.

#![warn(unreachable_pub, clippy::wildcard_imports)]
#![no_std]
#![warn(missing_docs)]

extern crate alloc;

embedded_i18n::i18n!("locales");

mod error;
#[cfg(feature = "fuzzing")]
#[doc(hidden)]
pub mod fuzzing;
pub mod group;
mod hash;
#[cfg(feature = "user_management")]
pub mod management;
#[cfg(feature = "offline_records")]
pub mod offline;
#[cfg(feature = "recovery")]
pub mod recovery;
pub mod seed;
pub mod user;

use alloc::vec::Vec;
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex};
pub use error::{Error, Result};
use file_system::{AccessFlags, CreateFlags, Entry, Flags, Kind, Path, Permissions};
use shared::future::{SingleCopy, single_copy};
use task::TaskIdentifier;
use users::{
    ROOT_HOME,
    names::{SERVICE_NAME_PREFIX, SUDO_GROUP_IDENTIFIER, SUDO_GROUP_NAME},
};
use virtual_file_system::{File, VirtualFileSystem};

// Keep the file system and users manager in step across asynchronous operations.
static ACCOUNT_MUTATIONS: Mutex<CriticalSectionRawMutex, ()> = Mutex::new(());

/// Maximum size of a stored user or group record in bytes (Core #987).
pub const MAXIMUM_ACCOUNT_RECORD_SIZE: usize = 4096;

/// Path to the users directory in the filesystem
const USERS_FOLDER_PATH: &str = "/system/accounts/users";

/// Path to the groups directory in the filesystem
const GROUP_FOLDER_PATH: &str = "/system/accounts/groups";

/// Path to the random device used for salt generation
const RANDOM_DEVICE_PATH: &str = "/devices/random/source";

/// The dependencies required by authentication operations.
pub struct Context<'a> {
    /// Virtual file system used to open account records and the random device.
    pub virtual_file_system: &'a VirtualFileSystem,
    /// Task manager supplied by the caller.
    pub task_manager: &'a task::Manager,
    /// Manager that holds the active users and groups in memory.
    pub users_manager: &'a users::Manager,
    /// Identifier of the task that opens account files and devices.
    pub task: TaskIdentifier,
}

/// Loads all users and groups from the filesystem into memory.
///
/// This function scans the `/system/accounts/groups` and
/// `/system/accounts/users` directories, reads all group and user files, and
/// adds them to the Users manager with their recorded homes. It only reads:
/// version 0 user records get their `/users/<identifier>` home in memory.
/// It should be called during system initialization.
///
/// # Returns
///
/// Returns `Ok(())` when the scan finishes, including when it skips records.
///
/// # Errors
///
/// This function can return errors in the following cases:
/// - Failed to read users or groups directory
/// - The Users manager fails for a reason that is not the record
///
/// The scan skips records that it cannot read or parse and logs a warning.
/// It also skips a group record that is not named after its file, that has only
/// one of the `sudo` name and identifier, or that has a reserved identifier or
/// the identifier or name of a group that it registered before.
/// For a duplicate user identifier, it keeps the registered account, logs
/// an error with the identifier, and continues the scan. It registers the
/// records that are named after their file before the others.
///
/// # Examples
///
/// ```rust
/// use authentication::load_all_users_and_groups;
///
/// async fn example(context: &authentication::Context<'_>) -> Result<(), authentication::Error> {
///     load_all_users_and_groups(context).await?;
///     Ok(())
/// }
/// ```
pub async fn load_all_users_and_groups(context: &Context<'_>) -> Result<()> {
    let _mutation = ACCOUNT_MUTATIONS.lock().await;
    let mut buffer = Vec::new();
    load_groups(context, &mut buffer).await?;
    load_users(context, &mut buffer).await
}

/// Returns whether the file system contains at least one account record.
///
/// Stop at the first regular file in the accounts directory without reading
/// its content. Damaged and unsupported records count as accounts, so they
/// never open first-account creation. A missing directory returns `false`.
/// Other storage errors are returned.
pub fn has_accounts(context: &Context<'_>) -> SingleCopy<impl Future<Output = Result<bool>>> {
    holds_account(context, USERS_FOLDER_PATH)
}

/// Whether the directory `path` holds an account record, a group record or, for
/// `/users`, the home of an account. A missing directory gives `false`.
#[inline(never)]
fn holds_account(
    context: &Context<'_>,
    path: &'static str,
) -> SingleCopy<impl Future<Output = Result<bool>>> {
    single_copy(holds_account_body(context, path))
}

async fn holds_account_body(context: &Context<'_>, path: &'static str) -> Result<bool> {
    use virtual_file_system::Directory;

    let mut directory = match Directory::open(context.virtual_file_system, context.task, path).await
    {
        Ok(directory) => directory,
        Err(io_error::Kind::NotFound) => return Ok(false),
        Err(error) => return Err(Error::FailedToReadUsersDirectory(error)),
    };

    let homes = path == Path::USERS.as_str();
    let result = loop {
        match directory.read().await {
            Ok(Some(entry)) if homes && is_account_home(&entry.name) => break Ok(true),
            Ok(Some(entry)) if !homes && is_record(&entry) => break Ok(true),
            Ok(Some(_)) => {}
            Ok(None) => break Ok(false),
            Err(error) => break Err(Error::FailedToReadUsersDirectory(error)),
        }
    };
    directory
        .close(context.virtual_file_system)
        .await
        .map_err(Error::FailedToCloseFile)?;
    result
}

/// Whether the entry `name` of `/users` can be the home of an account. The start
/// creates the home of root and the home of each service without an account.
fn is_account_home(name: &str) -> bool {
    !matches!(name, "." | "..")
        && ROOT_HOME.strip_prefix("/users/") != Some(name)
        && !name.starts_with(SERVICE_NAME_PREFIX)
}

// The caller must hold ACCOUNT_MUTATIONS.
async fn load_groups(context: &Context<'_>, buffer: &mut Vec<u8>) -> Result<()> {
    use virtual_file_system::Directory;
    let users_manager = context.users_manager;

    let groups_directory =
        Directory::open(context.virtual_file_system, context.task, GROUP_FOLDER_PATH)
            .await
            .map_err(Error::FailedToReadGroupDirectory)?;

    // Read all groups.
    for group_entry in groups_directory.filter(is_record) {
        let group = match group::read_group_file(context, buffer, &group_entry.name).await {
            Ok(group) => group,
            Err(error) => {
                log::warning!("Skipped a group record that cannot be loaded: {error}");
                continue;
            }
        };

        let identifier = group.get_identifier();
        // The writers name a record file after its group, and `create_group` keeps the
        // `sudo` name and identifier together. Another record, for example a copy, must
        // not take the place of the original.
        if group.get_name() != group_entry.name
            || (group.get_name() == SUDO_GROUP_NAME) != (identifier == SUDO_GROUP_IDENTIFIER)
        {
            log::warning!(
                "Skipped the group record of identifier {}: its name does not match",
                identifier.as_u16()
            );
            continue;
        }
        match users_manager.add_group(identifier, group.get_name(), group.get_users()) {
            Ok(()) => {}
            // An error here would stop the boot of the device. The name is not
            // logged: it can be personal data.
            Err(
                error @ (users::Error::DuplicateGroupIdentifier | users::Error::DuplicateGroupName),
            ) => log::warning!(
                "Skipped the group record of identifier {}: {error}",
                identifier.as_u16()
            ),
            Err(error) => return Err(Error::FailedToAddGroup(error)),
        }
    }

    Ok(())
}

// The caller must hold ACCOUNT_MUTATIONS and load the groups first.
async fn load_users(context: &Context<'_>, buffer: &mut Vec<u8>) -> Result<()> {
    use virtual_file_system::Directory;
    let users_manager = context.users_manager;

    let users_directory =
        Directory::open(context.virtual_file_system, context.task, USERS_FOLDER_PATH)
            .await
            .map_err(Error::FailedToReadUsersDirectory)?;

    // A record can hold another name than its file: a rename moves the record before
    // it writes the new name, and a copy keeps the name of the original. Register
    // those records last, so that a copy cannot take the identifier of the original.
    let mut records = users_directory
        .filter(is_record)
        .map(|entry| entry.name)
        .fuse();
    let mut renamed = Vec::new();
    let mut last = false;
    while let Some(name) = records.next().or_else(|| {
        last = true;
        renamed.pop()
    }) {
        let user = match user::read_user_record(context, buffer, &name).await {
            Ok((_, true)) if !last => {
                renamed.push(name);
                continue;
            }
            Ok((user, _)) => user,
            Err(error) => {
                // The name is not logged: it is personal data.
                log::warning!("Skipped an account record that cannot be loaded: {error}");
                continue;
            }
        };

        // The grant is in the account record. A lost or damaged `sudo` record
        // must not stop the accounts that have it from loading.
        if user.has_sudo_grant() && users_manager.get_group_identifier(SUDO_GROUP_NAME).is_err() {
            match seed::create_sudo_group(context).await {
                Ok(()) => log::warning!("Restored a missing or damaged sudo group record"),
                Err(error) => log::error!("Cannot restore the sudo group record: {error}"),
            }
        }

        let identifier = user.get_identifier();
        match user.register(users_manager).await {
            Ok(()) => {}
            Err(users::Error::DuplicateUserIdentifier) => {
                log::error!(
                    "Skipped an account record with duplicate user identifier {}",
                    identifier.as_u16()
                );
            }
            Err(users::Error::DuplicateUserName) => {
                log::error!(
                    "Skipped an account record with duplicate user name for identifier {}",
                    identifier.as_u16()
                );
            }
            Err(users::Error::InvalidGroupIdentifier) => {
                log::warning!("Skipped an account record with an invalid group");
            }
            Err(error) => return Err(Error::FailedToAddUser(error)),
        }
    }

    Ok(())
}

fn is_record_name(name: &str) -> bool {
    !name.is_empty()
        && !matches!(name, "." | "..")
        && !name
            .chars()
            .any(|character| character == '/' || character.is_control())
}

/// Whether a directory entry can be an account or group record: a regular
/// file. Directory iterators also report `.` and `..`, and a stray directory
/// is not a record either.
fn is_record(entry: &Entry) -> bool {
    entry.kind == Kind::File && !matches!(entry.name.as_str(), "." | "..")
}

// Grow from 256 bytes up to the record limit. The limit is a power of two.
async fn read_record(file: &mut File<'_>, buffer: &mut Vec<u8>) -> io_error::Result<()> {
    buffer.clear();
    buffer.resize(256, 0);
    let mut length = 0;
    while length < MAXIMUM_ACCOUNT_RECORD_SIZE {
        let count = file.read(&mut buffer[length..]).await?;
        if count == 0 {
            buffer.truncate(length);
            return Ok(());
        }
        length += count;
        if length == buffer.len() && length < MAXIMUM_ACCOUNT_RECORD_SIZE {
            buffer.resize(length * 2, 0);
        }
    }
    // Read one byte to distinguish a full record from a larger file.
    if file.read(&mut [0]).await? != 0 {
        return Err(io_error::Kind::FileTooLarge);
    }
    Ok(())
}

/// Publish a complete record without replacing an existing entry.
async fn create_record(
    context: &Context<'_>,
    path: &Path,
    contents: &[u8],
) -> core::result::Result<(), io_error::Kind> {
    if contents.len() > MAXIMUM_ACCOUNT_RECORD_SIZE {
        return Err(io_error::Kind::FileTooLarge);
    }
    // All account mutations hold the same lock. Discard any temporary record
    // left by a cut, including a file without attributes.
    const TEMPORARY: &str = "/system/accounts/.record-create.tmp";
    let virtual_file_system = context.virtual_file_system;
    let task = context.task;
    match virtual_file_system.remove(task, &TEMPORARY).await {
        Ok(()) | Err(io_error::Kind::NotFound) => {}
        Err(error) => return Err(error),
    }
    let mut file = File::open_with_permissions(
        virtual_file_system,
        task,
        TEMPORARY,
        Flags::new(
            AccessFlags::Write,
            Some(CreateFlags::CREATE_EXCLUSIVE),
            None,
        ),
        Permissions::USER_READ_WRITE,
    )
    .await?;

    let write = write_record(&mut file, contents).await;
    let close = file.close(virtual_file_system).await;
    let result = match write.and(close) {
        Ok(()) => {
            virtual_file_system
                .rename_exclusive(task, &TEMPORARY, &path)
                .await
        }
        Err(error) => Err(error),
    };
    if result.is_err() {
        remove_created_entry(context, Path::from_str(TEMPORARY)).await;
    }
    result
}

async fn remove_created_entry(context: &Context<'_>, path: &Path) {
    if let Err(error) = context
        .virtual_file_system
        .remove(context.task, &path)
        .await
    {
        log::warning!("Failed to remove an entry after creation failed: {error}");
    }
}

async fn write_record(
    file: &mut File<'_>,
    mut contents: &[u8],
) -> core::result::Result<(), io_error::Kind> {
    while !contents.is_empty() {
        let count = file.write(contents).await?;
        if count == 0 {
            return Err(io_error::Kind::WriteZero);
        }
        contents = &contents[count..];
    }
    file.flush().await
}

/// Write `contents` to `temporary`, then rename it over `destination`, so the
/// destination holds either its previous or its new contents.
#[inline(never)]
fn atomic_write(
    context: &Context<'_>,
    temporary: &str,
    destination: &str,
    contents: &[u8],
) -> SingleCopy<impl Future<Output = Result<()>>> {
    single_copy(atomic_write_body(context, temporary, destination, contents))
}

async fn atomic_write_body(
    context: &Context<'_>,
    temporary: &str,
    destination: &str,
    contents: &[u8],
) -> Result<()> {
    if contents.len() > MAXIMUM_ACCOUNT_RECORD_SIZE {
        return Err(Error::FailedToWriteUserFile(io_error::Kind::FileTooLarge));
    }
    let virtual_file_system = context.virtual_file_system;
    // A power cut can leave the temporary file without attributes, and such a
    // file cannot be opened again: discard it first, as `create_record` does.
    match virtual_file_system.remove(context.task, &temporary).await {
        Ok(()) | Err(io_error::Kind::NotFound) => {}
        Err(error) => return Err(Error::FailedToWriteUserFile(error)),
    }
    let mut file = File::open(
        virtual_file_system,
        context.task,
        temporary,
        Flags::new(AccessFlags::Write, Some(CreateFlags::CREATE_TRUNCATE), None),
    )
    .await
    .map_err(Error::FailedToWriteUserFile)?;

    let write = async {
        file.set_permissions(Permissions::USER_READ_WRITE).await?;
        write_record(&mut file, contents).await
    }
    .await;
    let close = file.close(virtual_file_system).await;
    write.map_err(Error::FailedToWriteUserFile)?;
    close.map_err(Error::FailedToCloseFile)?;
    virtual_file_system
        .rename(context.task, &temporary, &destination)
        .await
        .map_err(Error::FailedToWriteUserFile)
}
