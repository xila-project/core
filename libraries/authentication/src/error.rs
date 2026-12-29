//! Error handling for the Authentication module.
//!
//! This module defines all possible errors that can occur during authentication operations,
//! including user and group management, file I/O, and password validation.

use core::fmt::Display;
use embedded_i18n::t;

/// Result type alias for authentication operations.
///
/// This is a convenience type that wraps `Result<T, Error>` for all
/// authentication-related operations.
pub type Result<T> = core::result::Result<T, Error>;

/// Comprehensive error enumeration for authentication operations.
///
/// This enum covers all possible error conditions that can occur during:
/// - User authentication and management
/// - Group management
/// - File system operations
/// - Password hashing and validation
/// - Random salt generation
#[derive(Debug, Clone)]
pub enum Error {
    /// Failed to get the current task identifier
    FailedToGetCurrentTaskIdentifier(task::Error),
    /// Failed to read the users directory from the filesystem
    FailedToReadUsersDirectory(io_error::Kind),
    /// Failed to construct a valid user file path
    FailedToGetUserFilePath,
    /// Failed to open a user file for reading or writing
    FailedToOpenUserFile(io_error::Kind),
    /// Failed to read the contents of a user file
    FailedToReadUserFile(io_error::Kind),
    /// Failed to parse JSON content from a user file
    FailedToParseUserFile(miniserde::Error),
    /// Failed to add a user to the Users manager
    FailedToAddUser(users::Error),
    /// Failed to generate a new unique user identifier
    FailedToGetNewUserIdentifier(users::Error),
    /// Failed to create a new user account
    FailedToCreateUser(users::Error),
    /// Failed to write user data to a file
    FailedToWriteUserFile(io_error::Kind),
    /// Failed to provision a home directory
    FailedToProvisionUserHome(io_error::Kind),
    /// Failed to create the users directory
    FailedToCreateUsersDirectory(io_error::Kind),
    /// Failed to read the groups directory from the filesystem
    FailedToReadGroupDirectory(io_error::Kind),
    /// Failed to construct a valid group file path
    FailedToGetGroupFilePath,
    /// Failed to open a group file for reading or writing
    FailedToOpenGroupFile(io_error::Kind),
    /// Failed to read the contents of a group file
    FailedToReadGroupFile(io_error::Kind),
    /// Failed to parse JSON content from a group file
    FailedToParseGroupFile(miniserde::Error),
    /// Failed to add a group to the Users manager
    FailedToAddGroup(users::Error),
    /// Failed to generate a new unique group identifier
    FailedToGetNewGroupIdentifier(users::Error),
    /// Failed to create a new group
    FailedToCreateGroup(users::Error),
    /// Failed to write group data to a file
    FailedToWriteGroupFile(io_error::Kind),
    /// Failed to create the groups directory
    FailedToCreateGroupsDirectory(io_error::Kind),
    /// The provided password is invalid or incorrect
    InvalidPassword,
    /// Failed to open the random device for salt generation
    FailedToOpenRandomDevice(io_error::Kind),
    /// Failed to read random data from the random device
    FailedToReadRandomDevice(io_error::Kind),
    /// Failed to get user identifier from the Users manager
    FailedToGetUserIdentifier(users::Error),
    /// Failed to close a file
    FailedToCloseFile(io_error::Kind),
    /// The user name is not accepted for a new or renamed account
    InvalidUserName,
    /// An account record has no valid recorded home
    InvalidUserHome,
    /// An account record is not valid UTF-8 text
    InvalidUserRecord,
    /// An account record uses a format version this firmware does not know
    UnsupportedUserRecordVersion,
    /// Another account already uses the home a new account would get
    UserHomeAlreadyUsed,
    /// Failed to rename a user in the Users manager
    FailedToRenameUser(users::Error),
    /// The account has no password, or an empty one: set a password first
    PasswordNotSet,
    /// An empty password is not accepted
    EmptyPassword,
    /// An account already exists, so the first account cannot be created
    AccountAlreadyExists,
    /// The account already has a password
    PasswordAlreadySet,
    /// The account does not permit login or password changes
    LoginDisabled,
    /// The calling task does not run as root
    #[cfg(feature = "user_management")]
    PermissionDenied,
    /// No registered account has this name
    #[cfg(feature = "user_management")]
    UnknownAccount,
    /// No group record has this name
    #[cfg(feature = "user_management")]
    UnknownGroup,
    /// The change would leave no `sudo` member that can log in
    #[cfg(feature = "user_management")]
    LastSudoMember,
    /// The group is the primary group of an account
    #[cfg(feature = "user_management")]
    PrimaryGroup,
    /// The group is reserved
    #[cfg(feature = "user_management")]
    ReservedGroup,
    /// Failed to remove a user from the users manager
    #[cfg(feature = "user_management")]
    FailedToRemoveUser(users::Error),
    /// Failed to remove a group from the users manager
    #[cfg(feature = "user_management")]
    FailedToRemoveGroup(users::Error),
    /// Failed to remove a member from a group in the users manager
    #[cfg(feature = "user_management")]
    FailedToRemoveGroupMember(users::Error),
    /// The group name is not accepted
    #[cfg(feature = "user_management")]
    InvalidGroupName,
    /// Failed to remove a home directory
    #[cfg(feature = "user_management")]
    FailedToRemoveUserHome(io_error::Kind),
    /// One attempt did not remove the complete home directory: try again
    #[cfg(feature = "user_management")]
    HomeRemovalIncomplete,
}

impl Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match self {
            Self::FailedToGetCurrentTaskIdentifier(error) => {
                t!("errors.failed_to_get_current_task_identifier", arg0 = error).fmt(f)
            }
            Self::FailedToReadUsersDirectory(error) => {
                t!("errors.failed_to_read_users_directory", arg0 = error).fmt(f)
            }
            Self::FailedToGetUserFilePath => f.write_str(t!("errors.failed_to_get_user_file_path")),
            Self::FailedToReadUserFile(error) => {
                t!("errors.failed_to_read_user_file", arg0 = error).fmt(f)
            }
            Self::FailedToOpenUserFile(error) => {
                t!("errors.failed_to_open_user_file", arg0 = error).fmt(f)
            }
            Self::FailedToParseUserFile(error) => {
                t!("errors.failed_to_parse_user_file", arg0 = error).fmt(f)
            }
            Self::FailedToAddUser(error) => t!("errors.failed_to_add_user", arg0 = error).fmt(f),
            Self::FailedToProvisionUserHome(error) => {
                t!("errors.failed_to_provision_user_home", arg0 = error).fmt(f)
            }
            Self::FailedToCreateUsersDirectory(error) => {
                t!("errors.failed_to_create_users_directory", arg0 = error).fmt(f)
            }
            Self::FailedToReadGroupDirectory(error) => {
                t!("errors.failed_to_read_group_directory", arg0 = error).fmt(f)
            }
            Self::FailedToGetGroupFilePath => {
                f.write_str(t!("errors.failed_to_get_group_file_path"))
            }
            Self::FailedToOpenGroupFile(error) => {
                t!("errors.failed_to_open_group_file", arg0 = error).fmt(f)
            }
            Self::FailedToReadGroupFile(error) => {
                t!("errors.failed_to_read_group_file", arg0 = error).fmt(f)
            }
            Self::FailedToParseGroupFile(error) => {
                t!("errors.failed_to_parse_group_file", arg0 = error).fmt(f)
            }
            Self::FailedToAddGroup(error) => t!("errors.failed_to_add_group", arg0 = error).fmt(f),
            Self::FailedToCreateGroupsDirectory(error) => {
                t!("errors.failed_to_create_group_directory", arg0 = error).fmt(f)
            }
            Self::InvalidPassword => f.write_str(t!("errors.invalid_password")),
            Self::FailedToOpenRandomDevice(error) => {
                t!("errors.failed_to_open_random_device", arg0 = error).fmt(f)
            }
            Self::FailedToReadRandomDevice(error) => {
                t!("errors.failed_to_read_random_device", arg0 = error).fmt(f)
            }
            Self::FailedToCreateUser(error) => {
                t!("errors.failed_to_create_user", arg0 = error).fmt(f)
            }
            Self::FailedToGetNewUserIdentifier(error) => {
                t!("errors.failed_to_get_new_user_identifier", arg0 = error).fmt(f)
            }
            Self::FailedToWriteUserFile(error) => {
                t!("errors.failed_to_write_user_file", arg0 = error).fmt(f)
            }
            Self::FailedToGetNewGroupIdentifier(error) => {
                t!("errors.failed_to_get_new_groupe_identifier", arg0 = error).fmt(f)
            }
            Self::FailedToCreateGroup(error) => {
                t!("errors.failed_to_create_group", arg0 = error).fmt(f)
            }
            Self::FailedToWriteGroupFile(error) => {
                t!("errors.failed_to_write_group_file", arg0 = error).fmt(f)
            }
            Self::FailedToGetUserIdentifier(error) => {
                t!("errors.failed_to_get_user_identifier", arg0 = error).fmt(f)
            }
            Self::FailedToCloseFile(error) => {
                t!("errors.failed_to_close_file", arg0 = error).fmt(f)
            }
            Self::InvalidUserName => f.write_str(t!("errors.invalid_user_name")),
            Self::InvalidUserHome => f.write_str(t!("errors.invalid_user_home")),
            Self::InvalidUserRecord => f.write_str(t!("errors.invalid_user_record")),
            Self::UnsupportedUserRecordVersion => {
                f.write_str(t!("errors.unsupported_user_record_version"))
            }
            Self::UserHomeAlreadyUsed => f.write_str(t!("errors.user_home_already_used")),
            Self::FailedToRenameUser(error) => {
                t!("errors.failed_to_rename_user", arg0 = error).fmt(f)
            }
            Self::PasswordNotSet => f.write_str(t!("errors.password_not_set")),
            Self::EmptyPassword => f.write_str(t!("errors.empty_password")),
            Self::AccountAlreadyExists => f.write_str(t!("errors.account_already_exists")),
            Self::LoginDisabled => f.write_str(t!("errors.login_disabled")),
            Self::PasswordAlreadySet => f.write_str(t!("errors.password_already_set")),
            #[cfg(feature = "user_management")]
            Self::PermissionDenied => f.write_str(t!("errors.permission_denied")),
            #[cfg(feature = "user_management")]
            Self::UnknownAccount => f.write_str(t!("errors.unknown_account")),
            #[cfg(feature = "user_management")]
            Self::UnknownGroup => f.write_str(t!("errors.unknown_group")),
            #[cfg(feature = "user_management")]
            Self::LastSudoMember => f.write_str(t!("errors.last_sudo_member")),
            #[cfg(feature = "user_management")]
            Self::PrimaryGroup => f.write_str(t!("errors.primary_group")),
            #[cfg(feature = "user_management")]
            Self::ReservedGroup => f.write_str(t!("errors.reserved_group")),
            #[cfg(feature = "user_management")]
            Self::FailedToRemoveUser(error) => {
                t!("errors.failed_to_remove_user", arg0 = error).fmt(f)
            }
            #[cfg(feature = "user_management")]
            Self::FailedToRemoveGroup(error) => {
                t!("errors.failed_to_remove_group", arg0 = error).fmt(f)
            }
            #[cfg(feature = "user_management")]
            Self::FailedToRemoveGroupMember(error) => {
                t!("errors.failed_to_remove_group_member", arg0 = error).fmt(f)
            }
            #[cfg(feature = "user_management")]
            Self::InvalidGroupName => f.write_str(t!("errors.invalid_group_name")),
            #[cfg(feature = "user_management")]
            Self::FailedToRemoveUserHome(error) => {
                t!("errors.failed_to_remove_user_home", arg0 = error).fmt(f)
            }
            #[cfg(feature = "user_management")]
            Self::HomeRemovalIncomplete => f.write_str(t!("errors.home_removal_incomplete")),
        }
    }
}

impl From<task::Error> for Error {
    fn from(error: task::Error) -> Self {
        Self::FailedToGetCurrentTaskIdentifier(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{
        string::{String, ToString},
        vec::Vec,
    };

    /// The text of an error that contains this value, without the value.
    fn without(error: Error, value: &impl Display) -> String {
        let (text, value) = (error.to_string(), value.to_string());
        assert!(text.contains(&value), "{text}");
        text.replace(&value, "")
    }

    #[test]
    fn each_error_has_its_own_text() {
        use Error::*;
        let kind = io_error::Kind::NotFound;
        let task = task::Error::NotInitialized;
        let user = users::Error::DuplicateUserName;
        let json = miniserde::json::from_str::<u8>("").unwrap_err();
        let mut texts = Vec::from(
            [
                FailedToGetUserFilePath,
                FailedToGetGroupFilePath,
                InvalidPassword,
                InvalidUserName,
                InvalidUserHome,
                InvalidUserRecord,
                UnsupportedUserRecordVersion,
                UserHomeAlreadyUsed,
                PasswordNotSet,
                EmptyPassword,
                AccountAlreadyExists,
                PasswordAlreadySet,
                LoginDisabled,
            ]
            .map(|error| error.to_string()),
        );
        texts.push(without(FailedToGetCurrentTaskIdentifier(task), &task));
        texts.push(without(FailedToParseUserFile(json), &json));
        texts.push(without(FailedToParseGroupFile(json), &json));
        texts.extend(
            [
                FailedToReadUsersDirectory,
                FailedToOpenUserFile,
                FailedToReadUserFile,
                FailedToWriteUserFile,
                FailedToProvisionUserHome,
                FailedToCreateUsersDirectory,
                FailedToReadGroupDirectory,
                FailedToOpenGroupFile,
                FailedToReadGroupFile,
                FailedToWriteGroupFile,
                FailedToCreateGroupsDirectory,
                FailedToOpenRandomDevice,
                FailedToReadRandomDevice,
                FailedToCloseFile,
            ]
            .map(|error: fn(_) -> _| without(error(kind), &kind)),
        );
        texts.extend(
            [
                FailedToAddUser,
                FailedToGetNewUserIdentifier,
                FailedToCreateUser,
                FailedToAddGroup,
                FailedToGetNewGroupIdentifier,
                FailedToCreateGroup,
                FailedToGetUserIdentifier,
                FailedToRenameUser,
            ]
            .map(|error: fn(_) -> _| without(error(user), &user)),
        );
        #[cfg(feature = "user_management")]
        {
            texts.extend(
                [
                    PermissionDenied,
                    UnknownAccount,
                    UnknownGroup,
                    LastSudoMember,
                    PrimaryGroup,
                    ReservedGroup,
                    InvalidGroupName,
                    HomeRemovalIncomplete,
                ]
                .map(|error| error.to_string()),
            );
            texts.push(without(FailedToRemoveUserHome(kind), &kind));
            texts.push(without(FailedToRemoveUser(user), &user));
            texts.push(without(FailedToRemoveGroup(user), &user));
            texts.push(without(FailedToRemoveGroupMember(user), &user));
        }
        for (index, text) in texts.iter().enumerate() {
            assert!(!text.is_empty());
            assert!(!texts[..index].contains(text), "{text}");
        }
    }
}
