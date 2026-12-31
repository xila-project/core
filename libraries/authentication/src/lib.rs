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
//! - `/system/accounts/users/<identifier>.json` holds one account: its
//!   password verifier, its home, its private group and its `sudo` grant
//! - `/system/accounts/groups/<name>` holds one shared group and its members
//! - Random salt generation uses `/devices/random/source`
//!
//! ## User names
//!
//! New and renamed accounts must satisfy [`users::names::is_valid_user_name`]: an
//! ASCII letter followed by at most 31 ASCII letters, digits, `_` or `-`.
//! Existing accounts load with each name that is a single ordinary directory
//! entry.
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
//! [`user::create_user`] and [`user::create_first_user`] refuse an empty
//! password with [`Error::EmptyPassword`]. Decision record 0084
//! (superseded by 0340; see `documentation/decisions/README.md`)
//! gives the reasons.
//!
//! A record with the reserved hash [`user::LOGIN_DISABLED_HASH`] identifies a
//! service account. It can own files and run tasks started by the system.
//! Authentication and password changes return [`Error::LoginDisabled`].
//! The users manager records this state for callers that grant identities.
//!
//! ## Changes of the records
//!
//! Each change saves or removes one record in one step (decision record 0456).
//! After a power cut, the storage holds the previous or the new account. The
//! registry in memory changes after the storage.
//!
//! When the device fails, the file system can be unable to tell which record it
//! holds. The change then returns `FileSystem(InvalidState)`, and so does each
//! later change of an account or a group until the next start. The login of the
//! other accounts, the factory reset and the reset of the accounts continue to
//! work.
//!
//! The home is the only part outside the record.
//! `VirtualFileSystem::ensure_user_home` creates it when a session starts, if a
//! power cut stopped the creation of the account before that.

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

use alloc::{string::String, vec::Vec};
use embassy_sync::{
    blocking_mutex::raw::CriticalSectionRawMutex,
    mutex::{Mutex, MutexGuard},
};
pub use error::{Error, Result};
use file_system::{AccessFlags, Entry, Kind, MAXIMUM_SAVE_SIZE, Path, Permissions};
pub use hash::derive_for_nothing;
use shared::future::{SingleCopy, single_copy};
use task::TaskIdentifier;
use users::{
    ROOT_HOME,
    names::{SERVICE_NAME_PREFIX, SUDO_GROUP_NAME},
};
use virtual_file_system::{Directory, File, SaveMode, VirtualFileSystem};

// Keep the file system and users manager in step across asynchronous operations.
static ACCOUNT_MUTATIONS: Mutex<CriticalSectionRawMutex, ()> = Mutex::new(());

/// Take the lock for a change of an account or a group.
async fn lock_accounts(
    context: &Context<'_>,
) -> Result<MutexGuard<'static, CriticalSectionRawMutex, ()>> {
    let mutation = ACCOUNT_MUTATIONS.lock().await;
    check_registry(context)?;
    Ok(mutation)
}

/// Refuse a change when the storage can hold other accounts than the memory. The
/// rules of a change use the memory, for example the one of the last administrator.
fn check_registry(context: &Context<'_>) -> Result<()> {
    if context.users_manager.is_outdated() {
        return Err(Error::FileSystem(io_error::Kind::InvalidState));
    }
    Ok(())
}

/// Refuse each later change until the next start loads the storage.
fn stop_changes(context: &Context<'_>) {
    log::error!("The state of an account record is not known. Restart the device");
    context.users_manager.mark_outdated();
}

/// Maximum size of a stored user or group record in bytes (Core #987).
pub const MAXIMUM_ACCOUNT_RECORD_SIZE: usize = MAXIMUM_SAVE_SIZE;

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

/// Load the accounts and the groups from the storage into the users manager.
///
/// Call this function one time at the start of the system.
///
/// It skips a record that it cannot read, decode or register, and logs a
/// message. Such a record stays, and an account record keeps its identifier
/// reserved. The function writes only to remove the seed marker when an account
/// exists.
///
/// # Errors
///
/// A directory of records cannot be read, or the seed marker cannot be removed.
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
    load_users(context, &mut buffer).await?;
    load_groups(context, &mut buffer).await?;
    if context.users_manager.has_persistent_accounts() {
        remove_if_exists(context, seed::SEED_PENDING_PATH).await?;
    }
    Ok(())
}

/// Returns whether the file system contains at least one account record.
///
/// Damaged and unsupported records count as accounts, so they never open
/// first-account creation. A missing directory returns `false`. Other storage
/// errors are returned.
pub async fn has_accounts(context: &Context<'_>) -> Result<bool> {
    Ok(!read_names(context, USERS_FOLDER_PATH, is_record)
        .await?
        .is_empty())
}

/// The names of the entries of the directory `path` that `wanted` accepts. A
/// missing directory has none.
#[inline(never)]
fn read_names(
    context: &Context<'_>,
    path: &'static str,
    wanted: fn(&Entry) -> bool,
) -> SingleCopy<impl Future<Output = Result<Vec<String>>>> {
    single_copy(read_names_body(context, path, wanted))
}

async fn read_names_body(
    context: &Context<'_>,
    path: &'static str,
    wanted: fn(&Entry) -> bool,
) -> Result<Vec<String>> {
    let virtual_file_system = context.virtual_file_system;
    let mut names = Vec::new();
    let mut directory = match Directory::open(virtual_file_system, context.task, path).await {
        Err(io_error::Kind::NotFound) => return Ok(names),
        directory => directory?,
    };
    let result = loop {
        match directory.read().await {
            Ok(Some(entry)) if wanted(&entry) => names.push(entry.name),
            Ok(Some(_)) => {}
            end => break end,
        }
    };
    directory.close(virtual_file_system).await?;
    result?;
    Ok(names)
}

/// Whether an entry of `/users` can be the home of an account. The start
/// creates the home of root and the home of each service without an account.
fn is_account_home(entry: &Entry) -> bool {
    let name = entry.name.as_str();
    !matches!(name, "." | "..")
        && ROOT_HOME.strip_prefix("/users/") != Some(name)
        && !name.starts_with(SERVICE_NAME_PREFIX)
}

// The caller must hold ACCOUNT_MUTATIONS.
async fn load_users(context: &Context<'_>, buffer: &mut Vec<u8>) -> Result<()> {
    for name in read_names(context, USERS_FOLDER_PATH, is_record).await? {
        let Some(identifier) = user::parse_record_name(&name) else {
            log::error!(
                "Skipped an account record of an older version. Write the storage image again"
            );
            continue;
        };
        let result = match user::read_user(context, buffer, identifier).await {
            Ok(user) => user.register(context.users_manager).map_err(Error::Users),
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            log::error!(
                "Skipped the account record {}: {error}",
                identifier.as_u16()
            );
        }
    }
    Ok(())
}

// The caller must hold ACCOUNT_MUTATIONS.
async fn load_groups(context: &Context<'_>, buffer: &mut Vec<u8>) -> Result<()> {
    for name in read_names(context, GROUP_FOLDER_PATH, is_group_record).await? {
        let group = match group::read_group_file(context, buffer, &name).await {
            // The writers name a record file after its group. A copy must not take the
            // place of the original.
            Ok(group) if group.get_name() == name => group,
            Ok(_) => {
                log::warning!("Skipped a group record with another name than its file");
                continue;
            }
            Err(error) => {
                log::warning!("Skipped a group record that cannot be loaded: {error}");
                continue;
            }
        };
        let identifier = group.get_identifier();
        if let Err(error) =
            context
                .users_manager
                .add_group(identifier, group.get_name(), group.get_users())
        {
            // The name is not logged: it can be personal data.
            log::warning!(
                "Skipped the group record of identifier {}: {error}",
                identifier.as_u16()
            );
        }
    }
    Ok(())
}

/// Remove `path`. An absent entry is not an error.
async fn remove_if_exists(context: &Context<'_>, path: &str) -> io_error::Result<()> {
    match context
        .virtual_file_system
        .remove(context.task, &path)
        .await
    {
        Err(io_error::Kind::NotFound) => Ok(()),
        result => result,
    }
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

/// Whether a directory entry can be a group record. `sudo` has none. An older
/// version wrote one at its first start, also without an account.
fn is_group_record(entry: &Entry) -> bool {
    is_record(entry) && entry.name != SUDO_GROUP_NAME
}

/// Read the record at `path` into `buffer`.
#[inline(never)]
fn read_record(
    context: &Context<'_>,
    path: &Path,
    buffer: &mut Vec<u8>,
) -> SingleCopy<impl Future<Output = io_error::Result<()>>> {
    single_copy(read_record_body(context, path, buffer))
}

async fn read_record_body(
    context: &Context<'_>,
    path: &Path,
    buffer: &mut Vec<u8>,
) -> io_error::Result<()> {
    let virtual_file_system = context.virtual_file_system;
    let flags = AccessFlags::Read.into();
    let mut file = File::open(virtual_file_system, context.task, path, flags).await?;
    let read = read_contents(&mut file, buffer).await;
    let close = file.close(virtual_file_system).await;
    read.and(close)
}

// Grow from 256 bytes up to the record limit. The limit is a power of two.
async fn read_contents(file: &mut File<'_>, buffer: &mut Vec<u8>) -> io_error::Result<()> {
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

/// Decode the JSON of an account or group record.
fn parse_record<T: miniserde::Deserialize>(buffer: &[u8]) -> Result<T> {
    let text = core::str::from_utf8(buffer).map_err(|_| Error::InvalidRecord)?;
    if !shared::json::has_supported_nesting(text) {
        return Err(Error::InvalidRecord);
    }
    miniserde::json::from_str(text).map_err(|_| Error::InvalidRecord)
}

/// Save a record in one step. After an error, the storage holds the previous
/// record, except after `InvalidState`: the device failed, and the file system
/// could not read which record it holds.
#[inline(never)]
fn save_record(
    context: &Context<'_>,
    path: &Path,
    contents: &[u8],
    mode: SaveMode,
) -> SingleCopy<impl Future<Output = io_error::Result<()>>> {
    single_copy(async move {
        let result = File::save(
            context.virtual_file_system,
            context.task,
            &path,
            contents,
            Permissions::USER_READ_WRITE,
            mode,
        )
        .await;
        if result == Err(io_error::Kind::InvalidState) {
            stop_changes(context);
        }
        result
    })
}
