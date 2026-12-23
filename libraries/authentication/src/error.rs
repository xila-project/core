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
    /// The group is reserved and cannot be deleted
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
    fn fmt(&self, formatter: &mut core::fmt::Formatter) -> core::fmt::Result {
        match self {
            Self::FailedToGetCurrentTaskIdentifier(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_get_current_task_identifier", arg0 = error)
                )
            }
            Self::FailedToReadUsersDirectory(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_read_users_directory", arg0 = error)
                )
            }
            Self::FailedToGetUserFilePath => {
                write!(formatter, "{}", t!("errors.failed_to_get_user_file_path"))
            }
            Self::FailedToReadUserFile(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_read_user_file", arg0 = error)
                )
            }
            Self::FailedToOpenUserFile(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_open_user_file", arg0 = error)
                )
            }
            Self::FailedToParseUserFile(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_parse_user_file", arg0 = error)
                )
            }
            Self::FailedToAddUser(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_add_user", arg0 = error)
                )
            }
            Self::FailedToProvisionUserHome(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_provision_user_home", arg0 = error)
                )
            }
            Self::FailedToCreateUsersDirectory(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_create_users_directory", arg0 = error)
                )
            }
            Self::FailedToReadGroupDirectory(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_read_group_directory", arg0 = error)
                )
            }
            Self::FailedToGetGroupFilePath => {
                write!(formatter, "{}", t!("errors.failed_to_get_group_file_path"))
            }
            Self::FailedToOpenGroupFile(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_open_group_file", arg0 = error)
                )
            }
            Self::FailedToReadGroupFile(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_read_group_file", arg0 = error)
                )
            }
            Self::FailedToParseGroupFile(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_parse_group_file", arg0 = error)
                )
            }
            Self::FailedToAddGroup(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_add_group", arg0 = error)
                )
            }
            Self::FailedToCreateGroupsDirectory(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_create_group_directory", arg0 = error)
                )
            }
            Self::InvalidPassword => {
                write!(formatter, "{}", t!("errors.invalid_password"))
            }
            Self::FailedToOpenRandomDevice(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_open_random_device", arg0 = error)
                )
            }
            Self::FailedToReadRandomDevice(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_read_random_device", arg0 = error)
                )
            }
            Self::FailedToCreateUser(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_create_user", arg0 = error)
                )
            }
            Self::FailedToGetNewUserIdentifier(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_get_new_user_identifier", arg0 = error)
                )
            }
            Self::FailedToWriteUserFile(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_write_user_file", arg0 = error)
                )
            }
            Self::FailedToGetNewGroupIdentifier(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_get_new_groupe_identifier", arg0 = error)
                )
            }
            Self::FailedToCreateGroup(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_create_group", arg0 = error)
                )
            }
            Self::FailedToWriteGroupFile(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_write_group_file", arg0 = error)
                )
            }
            Self::FailedToGetUserIdentifier(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_get_user_identifier", arg0 = error)
                )
            }
            Self::FailedToCloseFile(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_close_file", arg0 = error)
                )
            }
            Self::InvalidUserName => {
                write!(formatter, "{}", t!("errors.invalid_user_name"))
            }
            Self::InvalidUserHome => {
                write!(formatter, "{}", t!("errors.invalid_user_home"))
            }
            Self::InvalidUserRecord => {
                write!(formatter, "{}", t!("errors.invalid_user_record"))
            }
            Self::UnsupportedUserRecordVersion => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.unsupported_user_record_version")
                )
            }
            Self::UserHomeAlreadyUsed => {
                write!(formatter, "{}", t!("errors.user_home_already_used"))
            }
            Self::FailedToRenameUser(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_rename_user", arg0 = error)
                )
            }
            Self::PasswordNotSet => {
                write!(formatter, "{}", t!("errors.password_not_set"))
            }
            Self::EmptyPassword => {
                write!(formatter, "{}", t!("errors.empty_password"))
            }
            Self::AccountAlreadyExists => {
                write!(formatter, "{}", t!("errors.account_already_exists"))
            }
            Self::LoginDisabled => {
                write!(formatter, "{}", t!("errors.login_disabled"))
            }
            Self::PasswordAlreadySet => {
                write!(formatter, "{}", t!("errors.password_already_set"))
            }
            #[cfg(feature = "user_management")]
            Self::PermissionDenied => {
                write!(formatter, "{}", t!("errors.permission_denied"))
            }
            #[cfg(feature = "user_management")]
            Self::UnknownAccount => {
                write!(formatter, "{}", t!("errors.unknown_account"))
            }
            #[cfg(feature = "user_management")]
            Self::UnknownGroup => {
                write!(formatter, "{}", t!("errors.unknown_group"))
            }
            #[cfg(feature = "user_management")]
            Self::LastSudoMember => {
                write!(formatter, "{}", t!("errors.last_sudo_member"))
            }
            #[cfg(feature = "user_management")]
            Self::PrimaryGroup => {
                write!(formatter, "{}", t!("errors.primary_group"))
            }
            #[cfg(feature = "user_management")]
            Self::ReservedGroup => {
                write!(formatter, "{}", t!("errors.reserved_group"))
            }
            #[cfg(feature = "user_management")]
            Self::FailedToRemoveUser(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_remove_user", arg0 = error)
                )
            }
            #[cfg(feature = "user_management")]
            Self::FailedToRemoveGroup(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_remove_group", arg0 = error)
                )
            }
            #[cfg(feature = "user_management")]
            Self::FailedToRemoveGroupMember(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_remove_group_member", arg0 = error)
                )
            }
            #[cfg(feature = "user_management")]
            Self::InvalidGroupName => {
                write!(formatter, "{}", t!("errors.invalid_group_name"))
            }
            #[cfg(feature = "user_management")]
            Self::FailedToRemoveUserHome(error) => {
                write!(
                    formatter,
                    "{}",
                    t!("errors.failed_to_remove_user_home", arg0 = error)
                )
            }
            #[cfg(feature = "user_management")]
            Self::HomeRemovalIncomplete => {
                write!(formatter, "{}", t!("errors.home_removal_incomplete"))
            }
        }
    }
}

impl From<task::Error> for Error {
    fn from(error: task::Error) -> Self {
        Self::FailedToGetCurrentTaskIdentifier(error)
    }
}
