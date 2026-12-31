//! Account and group management for administration interfaces.
//!
//! The operations follow the Linux tools `useradd`, `usermod`, `userdel`,
//! `passwd`, `groupadd`, `groupdel` and `gpasswd`. Every operation that
//! changes an account or a group, and [`list_accounts`], requires that the
//! task in [`Context::task`] runs as root. A member of the `sudo` group gets
//! root through `sudo`. An account changes its own password with
//! [`crate::user::change_user_password`], which does not need root.
//!
//! Every change holds the account mutation lock and saves or removes one record
//! in one step: a power cut leaves the previous or the new account. Only the
//! removal of an account has more steps. Its first step saves the started
//! removal in the account record. From then on, the account has no login and no
//! `sudo` grant, and its identifier stays reserved. [`delete_account`] and the
//! next change of an account or a group finish the removal.
//!
//! Xila has no root login. The operations refuse to remove the last `sudo`
//! member that can log in from `sudo`, to delete it, or to disable its login,
//! with [`Error::LastSudoMember`].

use alloc::{format, string::String, vec::Vec};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::MutexGuard};
use file_system::{Kind, Path, PathOwned, Permissions};
use users::{GroupIdentifier, UserIdentifier, names::SUDO_GROUP_IDENTIFIER};
use virtual_file_system::{RemovalMode, SaveMode};

use crate::{
    ACCOUNT_MUTATIONS, Context, Error, Result, check_registry,
    group::{Group, create_group_locked, get_group_file_path, read_group_file, save_group},
    lock_accounts,
    user::{Removal, User, get_user_file_path, read_user, save_new_password, save_user},
};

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
        error => Error::Task(error),
    })
}

/// Start a change: check the caller, take the account lock and finish the
/// removals that an interruption or an error stopped.
async fn begin_change(
    context: &Context<'_>,
) -> Result<MutexGuard<'static, CriticalSectionRawMutex, ()>> {
    require_root(context)?;
    let mutation = lock_accounts(context).await?;
    let manager = context.users_manager;
    for identifier in manager.get_users() {
        // A service has no login and no record.
        if identifier.is_service() || manager.is_login_disabled(identifier) != Ok(true) {
            continue;
        }
        if let Ok(user) = read_user(context, &mut Vec::new(), identifier).await
            && let Some(removal) = user.get_removal()
            && let Err(error) = finish_removal(context, &user, removal).await
        {
            log::warning!(
                "The removal of account {} is not complete: {error}",
                identifier.as_u16()
            );
        }
    }
    check_registry(context)?;
    Ok(mutation)
}

/// Read the record of a registered account. The caller holds ACCOUNT_MUTATIONS.
async fn read_stored_account(context: &Context<'_>, name: &str) -> Result<User> {
    let identifier = match context.users_manager.get_user_identifier(name) {
        Ok(identifier) if identifier != UserIdentifier::ROOT => identifier,
        _ => return Err(Error::UnknownAccount),
    };
    match read_user(context, &mut Vec::new(), identifier).await {
        Ok(user) if user.get_name() == name => Ok(user),
        Ok(_) | Err(Error::FileSystem(io_error::Kind::NotFound)) => Err(Error::UnknownAccount),
        Err(error) => Err(error),
    }
}

/// [`read_stored_account`] for an account that can change: its removal did not start.
async fn read_account(context: &Context<'_>, name: &str) -> Result<User> {
    let user = read_stored_account(context, name).await?;
    if user.get_removal().is_some() {
        return Err(Error::UnknownAccount);
    }
    Ok(user)
}

/// Find a registered group.
fn find_group(context: &Context<'_>, name: &str) -> Result<GroupIdentifier> {
    let identifier = context.users_manager.get_group_identifier(name);
    identifier.map_err(|_| Error::UnknownGroup)
}

/// Read the record of a shared group. The caller holds ACCOUNT_MUTATIONS.
async fn read_group(context: &Context<'_>, name: &str) -> Result<Group> {
    match read_group_file(context, &mut Vec::new(), name).await {
        Err(Error::FileSystem(io_error::Kind::NotFound)) => Err(Error::UnknownGroup),
        result => result,
    }
}

/// Whether the group is the private group of an account.
fn is_primary_group(context: &Context<'_>, group: GroupIdentifier) -> bool {
    let manager = context.users_manager;
    let mut users = manager.get_users().into_iter();
    users.any(|user| manager.get_user_primary_group(user) == Ok(group))
}

/// Return whether `identifier` is the only `sudo` member that can log in.
fn is_last_sudo_member(context: &Context<'_>, identifier: UserIdentifier) -> bool {
    let manager = context.users_manager;
    let mut members = manager
        .get_group_users(SUDO_GROUP_IDENTIFIER)
        .unwrap_or_default();
    members.retain(|member| manager.is_login_disabled(*member) == Ok(false));
    members == [identifier]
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
    for identifier in manager.get_users() {
        let Ok(name) = manager.get_user_name(identifier) else {
            continue;
        };
        let Ok(user) = read_stored_account(context, &name).await else {
            continue;
        };
        let primary_group = manager.get_user_primary_group(identifier)?;
        let mut supplementary_groups: Vec<GroupIdentifier> =
            manager.get_user_groups(identifier)?.into_iter().collect();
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
pub async fn create_account(
    context: &Context<'_>,
    name: &str,
    password: &str,
    identifier: Option<UserIdentifier>,
    sudo: bool,
) -> Result<UserIdentifier> {
    let _mutation = begin_change(context).await?;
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
    let _mutation = begin_change(context).await?;
    read_account(context, current_name).await?;
    crate::user::change_user_name_locked(context, current_name, new_name).await
}

/// Delete an account, like `userdel`, or `userdel --remove` when `remove_home` is set.
///
/// The operation first saves the start of the removal in the account record.
/// The account then has no login and no `sudo` grant. The operation removes the
/// account from each shared group, removes the home or gives it to root, and
/// removes the account record with its private group. A kept home goes to root
/// with mode `0700`, because a later account can get the same identifier. Files
/// elsewhere keep the user identifier as owner, and running tasks keep their
/// identity. When a path in the home is too long, the removal first moves a
/// directory to the top of the home.
///
/// After an error or a power cut, the account stays without a login. Call the
/// function again to finish the removal. The next change of an account or a
/// group also finishes it. The first call decides if the home stays. If the
/// removal of the home reaches its work limit, the function returns
/// `HomeRemovalIncomplete`: call it again. A new attempt does not help for each
/// error. For example, `FileSystem(ResourceBusy)` reports a mount point or a
/// directory that a task holds open.
///
/// # Errors
///
/// - `PermissionDenied` - The caller is not root
/// - `UnknownAccount` - No registered account has this name
/// - `LastSudoMember` - The account is the last `sudo` member that can log in
/// - `UserHomeAlreadyUsed` - `remove_home` is set and the home is not a
///   directory owned by the account. Nothing is changed.
/// - `HomeRemovalIncomplete` - The removal reached its work limit
/// - `FileSystem` - The home, an entry in it or a record cannot be removed or
///   written, or a kept home cannot go to root
pub async fn delete_account(context: &Context<'_>, name: &str, remove_home: bool) -> Result<()> {
    require_root(context)?;
    let _mutation = lock_accounts(context).await?;
    let mut user = read_stored_account(context, name).await?;
    let identifier = user.get_identifier();
    let removal = match user.get_removal() {
        Some(removal) => removal,
        None => {
            if is_last_sudo_member(context, identifier) {
                return Err(Error::LastSudoMember);
            }
            let removal = if remove_home {
                if !owns_home(context, &user).await?.unwrap_or(true) {
                    return Err(Error::UserHomeAlreadyUsed);
                }
                Removal::WithHome
            } else {
                Removal::KeepingHome
            };
            user.start_removal(removal);
            save_user(context, &user, SaveMode::Replace).await?;
            let manager = context.users_manager;
            manager.set_login_disabled(identifier, true)?;
            manager.remove_from_group(identifier, SUDO_GROUP_IDENTIFIER)?;
            removal
        }
    };
    finish_removal(context, &user, removal).await
}

/// Do the steps after the start of a removal. Each step can run again.
async fn finish_removal(context: &Context<'_>, user: &User, removal: Removal) -> Result<()> {
    let manager = context.users_manager;
    let identifier = user.get_identifier();
    for group_identifier in manager.get_user_groups(identifier)? {
        if group_identifier == user.get_primary_group() {
            continue;
        }
        match read_group(context, &manager.get_group_name(group_identifier)?).await {
            Ok(mut group) => {
                if remove_member(&mut group, identifier) {
                    save_group(context, &group, SaveMode::Replace).await?;
                }
            }
            // Without a record, only the memory has the member.
            Err(Error::UnknownGroup) => {}
            Err(error) => return Err(error),
        }
        manager.remove_from_group(identifier, group_identifier)?;
    }

    // Before the identifier is free for another account.
    if owns_home(context, user).await? == Some(true) {
        let home = Path::from_str(user.get_home());
        match removal {
            Removal::WithHome => remove_home_directory(context, home).await?,
            Removal::KeepingHome => keep_home_for_root(context, home).await?,
        }
    }
    let path = get_user_file_path(identifier);
    context
        .virtual_file_system
        .remove(context.task, &path.as_str())
        .await?;
    manager.remove_user(identifier).map_err(Error::Users)
}

/// Whether the recorded home is a directory of the account. `None`: no entry
/// has this path.
async fn owns_home(context: &Context<'_>, user: &User) -> Result<Option<bool>> {
    let home = Path::from_str(user.get_home());
    match context
        .virtual_file_system
        .get_link_statistics_for_task(context.task, &home)
        .await
    {
        Ok(statistics) => Ok(Some(
            statistics.kind == Kind::Directory && statistics.user == user.get_identifier(),
        )),
        Err(io_error::Kind::NotFound) => Ok(None),
        Err(error) => Err(Error::FileSystem(error)),
    }
}

fn remove_member(group: &mut Group, identifier: UserIdentifier) -> bool {
    let users = group.get_users_mut();
    let length = users.len();
    users.retain(|member| *member != identifier.as_u16());
    users.len() != length
}

/// Give a kept home to root. Without search permission on the home, nobody
/// else reaches the files in it, so the files keep their owners.
async fn keep_home_for_root(context: &Context<'_>, home: &Path) -> Result<()> {
    let virtual_file_system = context.virtual_file_system;
    let task = context.task;
    // The owner changes last, so that a retry does both changes again.
    virtual_file_system
        .set_permissions(task, home, Permissions::USER_FULL)
        .await?;
    virtual_file_system
        .set_ownership(
            task,
            home,
            Some(UserIdentifier::ROOT),
            Some(GroupIdentifier::ROOT),
        )
        .await
        .map_err(Error::FileSystem)
}

/// Remove a home directory and keep all descendant lookups beneath it.
async fn remove_home_directory(context: &Context<'_>, home: &Path) -> Result<()> {
    let virtual_file_system = context.virtual_file_system;
    let task = context.task;
    // Reopen after each removal because directory positions can change.
    // Keep only the current relative path and one open directory. The path is
    // empty for the home, so that it adds nothing to an absolute path.
    let mut directory = PathOwned::default();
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
        let entry = entry?;
        close?;
        match entry {
            None if directory.is_empty() => {
                let name = home
                    .strip_prefix(Path::USERS)
                    .ok_or(Error::InvalidUserHome)?;
                return virtual_file_system
                    .remove_beneath_with_mode(task, name, Path::USERS, RemovalMode::Directory)
                    .await
                    .map_err(Error::FileSystem);
            }
            None => {
                virtual_file_system
                    .remove_beneath_with_mode(task, &directory, home, RemovalMode::Directory)
                    .await?;
                directory.pop();
            }
            Some(entry) => {
                directory = directory
                    .join(&entry.name)
                    .ok_or(Error::FileSystem(io_error::Kind::InvalidPath))?;
                if entry.kind != Kind::Directory {
                    match virtual_file_system
                        .remove_beneath_with_mode(task, &directory, home, RemovalMode::NonDirectory)
                        .await
                    {
                        Ok(()) => {
                            directory.pop();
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
    entry.pop();
    // A short parent means that the error has another cause, for example an
    // invalid name. This also prevents a second move of the same directory.
    if !too_long || entry.get_length() <= SHORT_PATH_LENGTH {
        return Err(Error::FileSystem(error));
    }
    let short_name = format!("~{step}");
    match context
        .virtual_file_system
        .rename_beneath(context.task, entry, &short_name.as_str(), home, home)
        .await
    {
        Ok(()) => {
            *entry = PathOwned::default();
            Ok(())
        }
        // The name is taken. A later step uses another one.
        Err(
            io_error::Kind::AlreadyExists
            | io_error::Kind::NotADirectory
            | io_error::Kind::IsADirectory
            | io_error::Kind::DirectoryNotEmpty,
        ) => Ok(()),
        Err(error) => Err(Error::FileSystem(error)),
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
    let _mutation = begin_change(context).await?;
    let user = read_account(context, name).await?;
    let identifier = user.get_identifier();
    save_new_password(context, user, password).await?;
    context
        .users_manager
        .set_login_disabled(identifier, false)
        .map_err(Error::Users)
}

/// Disable the login of an account, like `usermod --lock`.
///
/// The account record gets the reserved [`crate::user::LOGIN_DISABLED_HASH`], so the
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
    let _mutation = begin_change(context).await?;
    let mut user = read_account(context, name).await?;
    if user.is_login_disabled() {
        return Ok(());
    }
    let identifier = user.get_identifier();
    if is_last_sudo_member(context, identifier) {
        return Err(Error::LastSudoMember);
    }
    user.disable_login();
    save_user(context, &user, SaveMode::Replace).await?;
    context
        .users_manager
        .set_login_disabled(identifier, true)
        .map_err(Error::Users)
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
    let _mutation = begin_change(context).await?;
    if !users::names::is_valid_user_name(name) {
        return Err(Error::InvalidGroupName);
    }
    create_group_locked(context, name, identifier).await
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
    let _mutation = begin_change(context).await?;
    let identifier = find_group(context, name)?;
    if matches!(identifier, GroupIdentifier::ROOT | SUDO_GROUP_IDENTIFIER) {
        return Err(Error::ReservedGroup);
    }
    if is_primary_group(context, identifier) {
        return Err(Error::PrimaryGroup);
    }
    let path = get_group_file_path(name)?;
    let removed = context
        .virtual_file_system
        .remove(context.task, &path)
        .await;
    match removed {
        Err(io_error::Kind::NotFound) => return Err(Error::UnknownGroup),
        result => result?,
    }
    let manager = context.users_manager;
    for member in manager.get_group_users(identifier).unwrap_or_default() {
        manager.remove_from_group(member, identifier)?;
    }
    manager.remove_group(identifier).map_err(Error::Users)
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
/// - `PrimaryGroup` - The group is the private group of another account
/// - File system errors
pub async fn add_group_member(
    context: &Context<'_>,
    group_name: &str,
    account_name: &str,
) -> Result<()> {
    let _mutation = begin_change(context).await?;
    let user = read_account(context, account_name).await?;
    let group = find_group(context, group_name)?;
    if group == GroupIdentifier::ROOT {
        return Err(Error::ReservedGroup);
    }
    if context
        .users_manager
        .is_in_group(user.get_identifier(), group)
    {
        return Ok(());
    }
    save_membership(context, user, group, group_name, true).await
}

/// Save that `user` is a member of `group`, or that it is not. For `sudo`, the
/// account record stores this. Another group lists its members in its record.
async fn save_membership(
    context: &Context<'_>,
    mut user: User,
    group: GroupIdentifier,
    group_name: &str,
    member: bool,
) -> Result<()> {
    let manager = context.users_manager;
    let identifier = user.get_identifier();
    if group == SUDO_GROUP_IDENTIFIER {
        user.set_sudo_grant(member);
        save_user(context, &user, SaveMode::Replace).await?;
    } else if is_primary_group(context, group) {
        return Err(Error::PrimaryGroup);
    } else {
        let mut record = read_group(context, group_name).await?;
        remove_member(&mut record, identifier);
        if member {
            record.get_users_mut().push(identifier.as_u16());
        }
        save_group(context, &record, SaveMode::Replace).await?;
    }
    if member {
        manager.add_to_group(identifier, group)?;
    } else {
        manager.remove_from_group(identifier, group)?;
    }
    Ok(())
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
    let _mutation = begin_change(context).await?;
    let user = read_account(context, account_name).await?;
    let group = find_group(context, group_name)?;
    let identifier = user.get_identifier();
    if group == user.get_primary_group() {
        return Err(Error::PrimaryGroup);
    }
    if !context.users_manager.is_in_group(identifier, group) {
        return Ok(());
    }
    if group == SUDO_GROUP_IDENTIFIER && is_last_sudo_member(context, identifier) {
        return Err(Error::LastSudoMember);
    }
    save_membership(context, user, group, group_name, false).await
}
