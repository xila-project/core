//! Account and group management for administration interfaces.
//!
//! The operations follow the Linux tools `useradd`, `usermod`, `userdel`,
//! `passwd`, `groupadd`, `groupdel` and `gpasswd`. Every operation that
//! changes an account or a group, and [`list_accounts`], requires that the
//! task in [`Context::task`] runs as root. A member of the `sudo` group gets
//! root through `sudo`. An account changes its own password with
//! [`crate::user::change_user_password`], which does not need root.
//!
//! Every change holds the account mutation lock. A record is replaced
//! atomically: a power cut leaves the previous or the new record. An
//! operation that changes several records orders the writes so that an
//! interrupted operation leaves a valid state that a retry completes.
//!
//! Xila has no root login. The operations refuse to remove the last `sudo`
//! member that can log in from `sudo`, to delete it, or to disable its login,
//! with [`Error::LastSudoMember`].

use alloc::{borrow::ToOwned, format, string::String, vec::Vec};
use file_system::{Kind, Path, PathOwned, Permissions};
use users::{
    GroupIdentifier, UserIdentifier,
    names::{SUDO_GROUP_IDENTIFIER, SUDO_GROUP_NAME},
};
use virtual_file_system::RemovalMode;

use crate::{
    ACCOUNT_MUTATIONS, Context, Error, Result, atomic_write,
    group::{Group, get_group_file_path, read_group_file},
    hash::{generate_salt, hash_password},
    user::{LOGIN_DISABLED_HASH, User, get_user_file_path, read_user_file, temporary_record_path},
};

/// Temporary file used to replace a group record atomically.
const TEMPORARY_GROUP_RECORD_PATH: &str = "/system/accounts/.group-replace.tmp";

/// Maximum directory visits per home removal attempt.
const MAXIMUM_HOME_REMOVAL_STEPS: usize = 4096;

/// A directory path of this length, relative to a home, cannot hold an entry
/// with a path that is too long.
const SHORT_PATH_LENGTH: usize = 16;

/// Information about an account for an administration interface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    /// User identifier.
    pub identifier: UserIdentifier,
    /// Account name.
    pub name: String,
    /// Primary group, normally the private group of the account.
    pub primary_group: GroupIdentifier,
    /// Groups that the account belongs to, except its primary group.
    pub supplementary_groups: Vec<GroupIdentifier>,
    /// The account record disables login.
    pub login_disabled: bool,
    /// The account record has a password hash.
    pub password_set: bool,
}

/// Information about a group for an administration interface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupInformation {
    /// Group identifier.
    pub identifier: GroupIdentifier,
    /// Group name.
    pub name: String,
    /// Supplementary members. Accounts whose primary group it is are not listed.
    pub members: Vec<UserIdentifier>,
}

fn require_root(context: &Context<'_>) -> Result<()> {
    let result = context.task_manager.require_root(context.task);
    result.map_err(|error| match error {
        task::Error::OperationNotPermitted => Error::PermissionDenied,
        error => Error::FailedToGetCurrentTaskIdentifier(error),
    })
}

/// Read the record of a registered account. The caller holds ACCOUNT_MUTATIONS.
async fn read_account(context: &Context<'_>, name: &str) -> Result<(User, PathOwned)> {
    let path = get_user_file_path(name).map_err(|_| Error::UnknownAccount)?;
    let user = match read_user_file(context, &mut Vec::new(), name).await {
        Ok(user) => user,
        Err(Error::FailedToReadUserFile(io_error::Kind::NotFound)) => {
            return Err(Error::UnknownAccount);
        }
        Err(error) => return Err(error),
    };
    let identifier = user.get_identifier();
    if identifier == UserIdentifier::ROOT
        || context.users_manager.get_user_identifier(name) != Ok(identifier)
    {
        return Err(Error::UnknownAccount);
    }
    Ok((user, path))
}

/// Read the record of a registered group. The caller holds ACCOUNT_MUTATIONS.
async fn read_group(context: &Context<'_>, name: &str) -> Result<Group> {
    let group = match read_group_file(context, &mut Vec::new(), name).await {
        Ok(group) => group,
        Err(
            Error::FailedToGetGroupFilePath
            | Error::FailedToOpenGroupFile(io_error::Kind::NotFound),
        ) => return Err(Error::UnknownGroup),
        Err(error) => return Err(error),
    };
    if context.users_manager.get_group_identifier(name) != Ok(group.get_identifier()) {
        return Err(Error::UnknownGroup);
    }
    Ok(group)
}

/// Replace the record of `user` through its temporary file. `atomic_write`
/// removes a temporary file that a power cut left behind.
async fn write_user(context: &Context<'_>, user: &User, path: &Path) -> Result<()> {
    atomic_write(
        context,
        &temporary_record_path(user.get_identifier()),
        path.as_str(),
        miniserde::json::to_string(user).as_bytes(),
    )
    .await
}

async fn write_group(context: &Context<'_>, group: &Group) -> Result<()> {
    let path = get_group_file_path(group.get_name())?;
    atomic_write(
        context,
        TEMPORARY_GROUP_RECORD_PATH,
        path.as_str(),
        miniserde::json::to_string(group).as_bytes(),
    )
    .await
    .map_err(|error| match error {
        Error::FailedToWriteUserFile(error) => Error::FailedToWriteGroupFile(error),
        error => error,
    })
}

/// Return whether `identifier` is the only `sudo` member that can log in.
async fn is_last_sudo_member(context: &Context<'_>, identifier: UserIdentifier) -> bool {
    let manager = context.users_manager;
    let can_log_in = async |member: UserIdentifier| {
        member != UserIdentifier::ROOT && manager.is_login_disabled(member) == Ok(false)
    };
    if !manager.is_in_group(identifier, SUDO_GROUP_IDENTIFIER) || !can_log_in(identifier).await {
        return false;
    }
    for member in manager
        .get_group_users(SUDO_GROUP_IDENTIFIER)
        .unwrap_or_default()
    {
        if member != identifier && can_log_in(member).await {
            return false;
        }
    }
    true
}

/// List the registered accounts in ascending order of identifier.
///
/// Root is not listed: it has no account record. Listing requires root
/// because it reads the account records, like `passwd --status --all`.
/// Accounts with unreadable or invalid records are skipped.
///
/// # Errors
///
/// - `PermissionDenied` - The caller is not root
pub async fn list_accounts(context: &Context<'_>) -> Result<Vec<Account>> {
    require_root(context)?;
    let _mutation = ACCOUNT_MUTATIONS.lock().await;
    let manager = context.users_manager;
    let mut accounts = Vec::new();
    let mut buffer = Vec::new();
    for identifier in manager.get_users() {
        let Ok(name) = manager.get_user_name(identifier) else {
            continue;
        };
        if identifier == UserIdentifier::ROOT {
            continue;
        }
        let Ok(user) = read_user_file(context, &mut buffer, &name).await else {
            continue;
        };
        if user.get_identifier() != identifier {
            continue;
        }
        let primary_group = manager
            .get_user_primary_group(identifier)
            .map_err(Error::FailedToGetUserIdentifier)?;
        let mut supplementary_groups: Vec<GroupIdentifier> = manager
            .get_user_groups(identifier)
            .map_err(Error::FailedToGetUserIdentifier)?
            .into_iter()
            .collect();
        supplementary_groups.retain(|group| *group != primary_group);
        accounts.push(Account {
            identifier,
            name,
            primary_group,
            supplementary_groups,
            login_disabled: user.is_login_disabled(),
            password_set: !user.has_no_password() && !user.is_login_disabled(),
        });
    }
    Ok(accounts)
}

/// List the registered groups and their supplementary members in ascending
/// order of identifier. It reads only memory and does not require root.
pub async fn list_groups(context: &Context<'_>) -> Vec<GroupInformation> {
    let manager = context.users_manager;
    let mut groups = Vec::new();
    for identifier in manager.get_groups() {
        let (Ok(name), Ok(mut members)) = (
            manager.get_group_name(identifier),
            manager.get_group_users(identifier),
        ) else {
            continue;
        };
        let mut supplementary = Vec::with_capacity(members.len());
        for member in members.drain(..) {
            if manager.get_user_primary_group(member) != Ok(identifier) {
                supplementary.push(member);
            }
        }
        groups.push(GroupInformation {
            identifier,
            name,
            members: supplementary,
        });
    }
    groups
}

/// Create an account with a private primary group, like `useradd`.
///
/// With `sudo`, the account record grants supplementary `sudo` membership,
/// as for the first account. See [`crate::user::create_user`] for the other
/// rules and errors.
///
/// # Errors
///
/// - `PermissionDenied` - The caller is not root
/// - `UnknownGroup` - `sudo` is requested and the `sudo` group does not exist
pub async fn create_account(
    context: &Context<'_>,
    name: &str,
    password: &str,
    identifier: Option<UserIdentifier>,
    sudo: bool,
) -> Result<UserIdentifier> {
    require_root(context)?;
    let _mutation = ACCOUNT_MUTATIONS.lock().await;
    if sudo && read_group(context, SUDO_GROUP_NAME).await?.get_identifier() != SUDO_GROUP_IDENTIFIER
    {
        return Err(Error::UnknownGroup);
    }
    crate::user::create_user_locked(context, name, password, identifier, sudo).await
}

/// Rename an account and keep its home, like `usermod --login`.
///
/// See [`crate::user::change_user_name`] for the rules and errors.
///
/// # Errors
///
/// - `PermissionDenied` - The caller is not root
/// - `UnknownAccount` - No registered account has this name
pub async fn rename_account(
    context: &Context<'_>,
    current_name: &str,
    new_name: &str,
) -> Result<()> {
    require_root(context)?;
    let _mutation = ACCOUNT_MUTATIONS.lock().await;
    if !matches!(
        context.users_manager.get_user_identifier(current_name),
        Ok(identifier) if identifier != UserIdentifier::ROOT
    ) {
        return Err(Error::UnknownAccount);
    }
    crate::user::change_user_name_locked(context, current_name, new_name)
        .await
        .map_err(|error| match error {
            Error::FailedToReadUserFile(io_error::Kind::NotFound) => Error::UnknownAccount,
            error => error,
        })
}

/// Delete an account, like `userdel`, or `userdel --remove` when `remove_home` is set.
///
/// The operation removes the account from the member list of every group
/// record, then removes the account record, then the private group. A
/// private group is removed only when it has no other member. Like `userdel`,
/// the operation keeps a primary group that account creation did not create. The home is
/// kept unless `remove_home` is set. A kept home goes to root with mode `0700`,
/// because a later account can get the same identifier. Files elsewhere keep
/// the user identifier as owner, and running tasks keep their identity.
/// When a path in the home is too long, the removal first moves a directory to
/// the top of the home.
///
/// With `remove_home`, the home is removed first, while the account still
/// exists, so that an interrupted removal can be retried. If the removal
/// reaches its work limit, it returns `HomeRemovalIncomplete`: call the
/// function again. A retry does not help for another error. For example,
/// `FailedToRemoveUserHome(ResourceBusy)` reports a mount point or a directory
/// that a task holds open.
/// If a power cut happens after the account record is removed, the private
/// group stays. [`delete_group`] removes it, and [`create_account`] with the
/// same name reuses it after the kept home is moved. If a power cut happens
/// after the home goes to root and before the record is removed, call the
/// function again without `remove_home`.
///
/// # Errors
///
/// - `PermissionDenied` - The caller is not root
/// - `UnknownAccount` - No registered account has this name
/// - `LastSudoMember` - The account is the last `sudo` member that can log in
/// - `UserHomeAlreadyUsed` - `remove_home` is set and the home is not a
///   directory owned by the account. Nothing is changed.
/// - `FailedToRemoveUserHome` - The home or an entry in it cannot be removed
/// - `FailedToProvisionUserHome` - A kept home cannot go to root. The account
///   stays, without its supplementary groups. Call the function again.
/// - `HomeRemovalIncomplete` - The removal reached its work limit
/// - File system errors when records are written or removed
pub async fn delete_account(context: &Context<'_>, name: &str, remove_home: bool) -> Result<()> {
    require_root(context)?;
    let _mutation = ACCOUNT_MUTATIONS.lock().await;
    let (user, path) = read_account(context, name).await?;
    let identifier = user.get_identifier();
    if is_last_sudo_member(context, identifier).await {
        return Err(Error::LastSudoMember);
    }
    let manager = context.users_manager;
    let virtual_file_system = context.virtual_file_system;

    if remove_home {
        remove_home_directory(context, user.get_home(), identifier).await?;
    }

    let primary_group = user.get_primary_group();
    let groups = manager
        .get_user_groups(identifier)
        .map_err(Error::FailedToGetUserIdentifier)?;
    let mut buffer = Vec::new();
    for group_identifier in groups {
        if group_identifier == primary_group {
            continue;
        }
        let Ok(group_name) = manager.get_group_name(group_identifier) else {
            continue;
        };
        let mut group = match read_group_file(context, &mut buffer, &group_name).await {
            Ok(group) => group,
            // The membership comes from the account record or a group
            // registered without a record.
            Err(Error::FailedToOpenGroupFile(io_error::Kind::NotFound)) => continue,
            Err(error) => return Err(error),
        };
        if remove_member(&mut group, identifier) {
            write_group(context, &group).await?;
        }
        // The account record may still grant sudo. Removing the user
        // clears that membership after the record is gone.
        if group_identifier != SUDO_GROUP_IDENTIFIER || !user.has_sudo_grant() {
            manager
                .remove_from_group(identifier, group_identifier)
                .map_err(Error::FailedToRemoveGroupMember)?;
        }
    }

    // Before the identifier is free for another account.
    if !remove_home {
        keep_home_for_root(context, user.get_home(), identifier).await?;
    }
    virtual_file_system
        .remove(context.task, &path)
        .await
        .map_err(Error::FailedToWriteUserFile)?;
    manager
        .remove_user(identifier)
        .map_err(Error::FailedToRemoveUser)?;

    remove_private_group(context, primary_group, identifier).await
}

fn remove_member(group: &mut Group, identifier: UserIdentifier) -> bool {
    let users = group.get_users_mut();
    let length = users.len();
    users.retain(|member| *member != identifier.as_u16());
    users.len() != length
}

async fn remove_private_group(
    context: &Context<'_>,
    primary_group: GroupIdentifier,
    identifier: UserIdentifier,
) -> Result<()> {
    let manager = context.users_manager;
    let Ok(group_name) = manager.get_group_name(primary_group) else {
        return Ok(());
    };
    let group = match read_group_file(context, &mut Vec::new(), &group_name).await {
        Ok(group) => group,
        Err(Error::FailedToOpenGroupFile(io_error::Kind::NotFound)) => return Ok(()),
        Err(error) => return Err(error),
    };
    // Keep a shared primary group, and a private group with other members.
    if !group.is_private()
        || group.get_identifier().as_u16() != identifier.as_u16()
        || !group.get_users().is_empty()
        || !manager
            .get_group_users(primary_group)
            .unwrap_or_default()
            .is_empty()
    {
        return Ok(());
    }
    let path = get_group_file_path(&group_name)?;
    context
        .virtual_file_system
        .remove(context.task, &path)
        .await
        .map_err(Error::FailedToWriteGroupFile)?;
    manager
        .remove_group(primary_group)
        .map_err(Error::FailedToRemoveGroup)
}

/// Give a kept home to root. Without search permission on the home, nobody
/// else reaches the files in it, so the files keep their owners.
async fn keep_home_for_root(
    context: &Context<'_>,
    home: &str,
    identifier: UserIdentifier,
) -> Result<()> {
    let virtual_file_system = context.virtual_file_system;
    let task = context.task;
    let home = Path::from_str(home);
    match virtual_file_system
        .get_link_statistics_for_task(task, &home)
        .await
    {
        Ok(statistics) if statistics.kind == Kind::Directory && statistics.user == identifier => {}
        Ok(_) | Err(io_error::Kind::NotFound) => return Ok(()),
        Err(error) => return Err(Error::FailedToProvisionUserHome(error)),
    }
    // The owner changes last, so that a retry does both changes again.
    virtual_file_system
        .set_permissions(task, home, Permissions::USER_FULL)
        .await
        .map_err(Error::FailedToProvisionUserHome)?;
    virtual_file_system
        .set_ownership(
            task,
            home,
            Some(UserIdentifier::ROOT),
            Some(GroupIdentifier::ROOT),
        )
        .await
        .map_err(Error::FailedToProvisionUserHome)
}

/// Remove a home directory and keep all descendant lookups beneath it.
async fn remove_home_directory(
    context: &Context<'_>,
    home: &str,
    identifier: UserIdentifier,
) -> Result<()> {
    let virtual_file_system = context.virtual_file_system;
    let task = context.task;
    let home = Path::from_str(home);
    match virtual_file_system
        .get_link_statistics_for_task(task, &home)
        .await
    {
        Ok(statistics) if statistics.kind == Kind::Directory && statistics.user == identifier => {}
        Ok(_) => return Err(Error::UserHomeAlreadyUsed),
        Err(io_error::Kind::NotFound) => return Ok(()),
        Err(error) => return Err(Error::FailedToRemoveUserHome(error)),
    }

    // Reopen after each removal because directory positions can change.
    // Keep only the current relative path and one open directory. The path is
    // empty for the home, so that it adds nothing to an absolute path.
    let mut directory = Path::from_str("").to_owned();
    for step in 0..MAXIMUM_HOME_REMOVAL_STEPS {
        let mut handle = match virtual_file_system
            .open_directory_beneath_with_lookup(task, &directory, home, false)
            .await
        {
            Ok(handle) => handle,
            Err(error) => {
                shorten_path(context, home, &mut directory, step, error).await?;
                continue;
            }
        };
        let entry = loop {
            match handle.read().await {
                Ok(Some(entry)) if matches!(entry.name.as_str(), "." | "..") => {}
                Ok(entry) => break Ok(entry),
                Err(error) => break Err(error),
            }
        };
        let close = handle.close(virtual_file_system).await;
        let entry = entry.map_err(Error::FailedToRemoveUserHome)?;
        close.map_err(Error::FailedToRemoveUserHome)?;
        match entry {
            None if directory.is_empty() => {
                let name = home
                    .strip_prefix(Path::USERS)
                    .ok_or(Error::InvalidUserHome)?;
                return virtual_file_system
                    .remove_beneath_with_mode(task, name, Path::USERS, RemovalMode::Directory)
                    .await
                    .map_err(Error::FailedToRemoveUserHome);
            }
            None => {
                virtual_file_system
                    .remove_beneath_with_mode(task, &directory, home, RemovalMode::Directory)
                    .await
                    .map_err(Error::FailedToRemoveUserHome)?;
                directory.revert_parent_directory();
            }
            Some(entry) => {
                let parent_length = directory.get_length();
                directory = if parent_length == 0 {
                    Path::from_str(&entry.name).to_owned()
                } else {
                    directory
                        .append(&entry.name)
                        .ok_or(Error::FailedToRemoveUserHome(io_error::Kind::InvalidPath))?
                };
                if entry.kind != Kind::Directory {
                    match virtual_file_system
                        .remove_beneath_with_mode(task, &directory, home, RemovalMode::NonDirectory)
                        .await
                    {
                        Ok(()) => {
                            directory.truncate(parent_length);
                        }
                        Err(error) => {
                            shorten_path(context, home, &mut directory, step, error).await?;
                        }
                    }
                }
            }
        }
    }
    Err(Error::HomeRemovalIncomplete)
}

/// Handle the `error` of a lookup of `entry`. When the path is too long, move
/// the parent of `entry` to the top of the home. A rename of a parent directory
/// can make such a tree. `entry` then names the next directory to list.
async fn shorten_path(
    context: &Context<'_>,
    home: &Path,
    entry: &mut PathOwned,
    step: usize,
    error: io_error::Kind,
) -> Result<()> {
    let too_long = matches!(
        error,
        io_error::Kind::InvalidPath | io_error::Kind::NameTooLong
    );
    entry.revert_parent_directory();
    // A short parent means that the error has another cause, for example an
    // invalid name. This also prevents a second move of the same directory.
    if !too_long || entry.get_length() <= SHORT_PATH_LENGTH {
        return Err(Error::FailedToRemoveUserHome(error));
    }
    let short_name = format!("~{step}");
    match context
        .virtual_file_system
        .rename_beneath(context.task, entry, &short_name.as_str(), home, home)
        .await
    {
        Ok(()) => {
            *entry = Path::from_str("").to_owned();
            Ok(())
        }
        // The name is taken. A later step uses another one.
        Err(
            io_error::Kind::AlreadyExists
            | io_error::Kind::NotADirectory
            | io_error::Kind::IsADirectory
            | io_error::Kind::DirectoryNotEmpty,
        ) => Ok(()),
        Err(error) => Err(Error::FailedToRemoveUserHome(error)),
    }
}

/// Set the password of another account without its current password, like
/// `passwd <name>` run by root.
///
/// The operation also enables the login of an account with login disabled.
/// An account that changes its own password uses
/// [`crate::user::change_user_password`] instead.
///
/// # Errors
///
/// - `PermissionDenied` - The caller is not root
/// - `EmptyPassword` - `password` is empty
/// - `UnknownAccount` - No registered account has this name
/// - File system and salt generation errors
pub async fn set_password(context: &Context<'_>, name: &str, password: &str) -> Result<()> {
    require_root(context)?;
    if password.is_empty() {
        return Err(Error::EmptyPassword);
    }
    let _mutation = ACCOUNT_MUTATIONS.lock().await;
    let (mut user, path) = read_account(context, name).await?;
    let virtual_file_system = context.virtual_file_system;
    let salt = generate_salt(virtual_file_system, context.task).await?;
    let hash = hash_password(password, &salt).await;
    user.set_hash(hash);
    user.set_salt(salt);
    write_user(context, &user, &path).await?;
    context
        .users_manager
        .set_login_disabled(user.get_identifier(), false)
        .map_err(Error::FailedToGetUserIdentifier)
}

/// Disable the login of an account, like `usermod --lock`.
///
/// The account record gets the reserved [`LOGIN_DISABLED_HASH`], so the
/// password is discarded: [`set_password`] enables the login again with a
/// new password. The account keeps its files and its group membership.
///
/// # Errors
///
/// - `PermissionDenied` - The caller is not root
/// - `UnknownAccount` - No registered account has this name
/// - `LastSudoMember` - The account is the last `sudo` member that can log in
/// - File system errors
pub async fn disable_login(context: &Context<'_>, name: &str) -> Result<()> {
    require_root(context)?;
    let _mutation = ACCOUNT_MUTATIONS.lock().await;
    let (mut user, path) = read_account(context, name).await?;
    if user.is_login_disabled() {
        return Ok(());
    }
    let identifier = user.get_identifier();
    if is_last_sudo_member(context, identifier).await {
        return Err(Error::LastSudoMember);
    }
    user.set_hash(LOGIN_DISABLED_HASH.into());
    user.set_salt(String::new());
    write_user(context, &user, &path).await?;
    context
        .users_manager
        .set_login_disabled(identifier, true)
        .map_err(Error::FailedToGetUserIdentifier)
}

/// Create a group without members, like `groupadd`.
///
/// The name follows the rules of account names. See
/// [`crate::group::create_group`] for the other errors.
///
/// # Errors
///
/// - `PermissionDenied` - The caller is not root
/// - `InvalidGroupName` - The name does not satisfy [`users::names::is_valid_user_name`]
pub async fn create_group(
    context: &Context<'_>,
    name: &str,
    identifier: Option<GroupIdentifier>,
) -> Result<GroupIdentifier> {
    require_root(context)?;
    if !users::names::is_valid_user_name(name) {
        return Err(Error::InvalidGroupName);
    }
    crate::group::create_group(context, name, identifier).await
}

/// Delete a group, like `groupdel`. Its supplementary members lose the membership.
///
/// Files keep the group identifier as owner group.
///
/// # Errors
///
/// - `PermissionDenied` - The caller is not root
/// - `UnknownGroup` - No group record has this name
/// - `ReservedGroup` - The group is the root group or `sudo`
/// - `PrimaryGroup` - The group is the primary group of an account
/// - File system errors
pub async fn delete_group(context: &Context<'_>, name: &str) -> Result<()> {
    require_root(context)?;
    let _mutation = ACCOUNT_MUTATIONS.lock().await;
    let group = read_group(context, name).await?;
    let identifier = group.get_identifier();
    if matches!(identifier, GroupIdentifier::ROOT | SUDO_GROUP_IDENTIFIER) {
        return Err(Error::ReservedGroup);
    }
    let manager = context.users_manager;
    for user in manager.get_users() {
        if manager.get_user_primary_group(user) == Ok(identifier) {
            return Err(Error::PrimaryGroup);
        }
    }
    context
        .virtual_file_system
        .remove(context.task, &get_group_file_path(name)?)
        .await
        .map_err(Error::FailedToWriteGroupFile)?;
    for member in manager.get_group_users(identifier).unwrap_or_default() {
        manager
            .remove_from_group(member, identifier)
            .map_err(Error::FailedToRemoveGroupMember)?;
    }
    manager
        .remove_group(identifier)
        .map_err(Error::FailedToRemoveGroup)
}

/// Add an account to a group, like `gpasswd --add`.
///
/// For `sudo`, the account record stores the grant, as for the first account.
/// For another group, the group record lists the account. Adding a member
/// again, or adding an account to its primary group, changes nothing.
///
/// # Errors
///
/// - `PermissionDenied` - The caller is not root
/// - `UnknownAccount`, `UnknownGroup` - The account or the group does not exist
/// - `ReservedGroup` - The group is the root group
/// - File system errors
pub async fn add_group_member(
    context: &Context<'_>,
    group_name: &str,
    account_name: &str,
) -> Result<()> {
    require_root(context)?;
    let _mutation = ACCOUNT_MUTATIONS.lock().await;
    let (mut user, path) = read_account(context, account_name).await?;
    let mut group = read_group(context, group_name).await?;
    let identifier = user.get_identifier();
    let group_identifier = group.get_identifier();
    if group_identifier == GroupIdentifier::ROOT {
        return Err(Error::ReservedGroup);
    }
    if group_identifier == user.get_primary_group() {
        return Ok(());
    }
    if group_identifier == SUDO_GROUP_IDENTIFIER {
        if !user.has_sudo_grant() {
            user.set_sudo_grant(true);
            write_user(context, &user, &path).await?;
        }
    } else if !group.get_users().contains(&identifier) {
        group.get_users_mut().push(identifier.as_u16());
        write_group(context, &group).await?;
    }
    context
        .users_manager
        .add_to_group(identifier, group_identifier)
        .map_err(Error::FailedToAddGroup)
}

/// Remove an account from a group, like `gpasswd --delete`.
///
/// Removing an account that is not a member changes nothing.
///
/// # Errors
///
/// - `PermissionDenied` - The caller is not root
/// - `UnknownAccount`, `UnknownGroup` - The account or the group does not exist
/// - `PrimaryGroup` - The group is the primary group of the account
/// - `LastSudoMember` - The account is the last `sudo` member that can log in
/// - File system errors
pub async fn remove_group_member(
    context: &Context<'_>,
    group_name: &str,
    account_name: &str,
) -> Result<()> {
    require_root(context)?;
    let _mutation = ACCOUNT_MUTATIONS.lock().await;
    let (mut user, path) = read_account(context, account_name).await?;
    let mut group = read_group(context, group_name).await?;
    let identifier = user.get_identifier();
    let group_identifier = group.get_identifier();
    if group_identifier == user.get_primary_group() {
        return Err(Error::PrimaryGroup);
    }
    if group_identifier == SUDO_GROUP_IDENTIFIER {
        if is_last_sudo_member(context, identifier).await {
            return Err(Error::LastSudoMember);
        }
        if user.has_sudo_grant() {
            user.set_sudo_grant(false);
            write_user(context, &user, &path).await?;
        }
    }
    if remove_member(&mut group, identifier) {
        write_group(context, &group).await?;
    }
    context
        .users_manager
        .remove_from_group(identifier, group_identifier)
        .map_err(Error::FailedToRemoveGroupMember)
}
