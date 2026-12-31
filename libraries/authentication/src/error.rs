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

/// Why an account or group operation failed.
///
/// `FileSystem`, `Users` and `Task` hold the error of the layer below, and
/// their text is the text of that error.
#[derive(Debug, Clone)]
pub enum Error {
    /// The storage, the random device or the console failed
    FileSystem(io_error::Kind),
    /// The users manager refused the change, or does not know the account or group
    Users(users::Error),
    /// The task manager refused the calling task
    Task(task::Error),
    /// An account or group record is damaged
    InvalidRecord,
    /// The provided password is invalid or incorrect
    InvalidPassword,
    /// The user name is not accepted for a new or renamed account
    InvalidUserName,
    /// An account record has no valid recorded home
    InvalidUserHome,
    /// An account record uses a format version this firmware does not know
    UnsupportedUserRecordVersion,
    /// Another account already uses the home a new account would get
    UserHomeAlreadyUsed,
    /// The account has no password, or an empty one: set a password first
    PasswordNotSet,
    /// An empty password is not accepted
    EmptyPassword,
    /// An account already exists, so the first account cannot be created
    AccountAlreadyExists,
    /// No account exists, but the storage holds files of an earlier account.
    /// A reset of the accounts permits a new first account
    EarlierAccountFound,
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
    /// The group name is not accepted
    InvalidGroupName,
    /// One attempt did not remove the complete home directory: try again
    #[cfg(feature = "user_management")]
    HomeRemovalIncomplete,
}

impl Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match self {
            Self::FileSystem(error) => error.fmt(f),
            Self::Users(error) => error.fmt(f),
            Self::Task(error) => error.fmt(f),
            Self::InvalidRecord => f.write_str(t!("errors.invalid_record")),
            Self::InvalidPassword => f.write_str(t!("errors.invalid_password")),
            Self::InvalidUserName => f.write_str(t!("errors.invalid_user_name")),
            Self::InvalidUserHome => f.write_str(t!("errors.invalid_user_home")),
            Self::UnsupportedUserRecordVersion => {
                f.write_str(t!("errors.unsupported_user_record_version"))
            }
            Self::UserHomeAlreadyUsed => f.write_str(t!("errors.user_home_already_used")),
            Self::PasswordNotSet => f.write_str(t!("errors.password_not_set")),
            Self::EmptyPassword => f.write_str(t!("errors.empty_password")),
            Self::AccountAlreadyExists => f.write_str(t!("errors.account_already_exists")),
            Self::EarlierAccountFound => f.write_str(t!("errors.earlier_account_found")),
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
            Self::InvalidGroupName => f.write_str(t!("errors.invalid_group_name")),
            #[cfg(feature = "user_management")]
            Self::HomeRemovalIncomplete => f.write_str(t!("errors.home_removal_incomplete")),
        }
    }
}

impl From<io_error::Kind> for Error {
    fn from(error: io_error::Kind) -> Self {
        Self::FileSystem(error)
    }
}

impl From<users::Error> for Error {
    fn from(error: users::Error) -> Self {
        Self::Users(error)
    }
}

impl From<task::Error> for Error {
    fn from(error: task::Error) -> Self {
        Self::Task(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{string::ToString, vec::Vec};
    use core::assert_matches;

    #[test]
    fn a_cause_keeps_the_kind_and_the_text_of_its_layer() {
        use io_error::Kind;
        fn check<E: Copy + Display + Into<Error> + Into<Kind>>(cause: E, expected: Kind) -> Error {
            let (error, kind): (Error, Kind) = (cause.into(), cause.into());
            assert_eq!(error.to_string(), cause.to_string());
            assert_eq!(kind, expected);
            error
        }
        for kind in [Kind::NotFound, Kind::NoSpace] {
            assert_matches!(check(kind, kind), Error::FileSystem(held) if held == kind);
        }
        for (cause, kind) in [
            (users::Error::DuplicateUserName, Kind::AlreadyExists),
            (users::Error::InvalidUserIdentifier, Kind::InputOutput),
            (users::Error::TooManyUsers, Kind::NoSpace),
        ] {
            assert_matches!(check(cause, kind), Error::Users(held) if held == cause);
        }
        let cause = task::Error::OperationNotPermitted;
        assert_matches!(
            check(cause, Kind::OperationNotPermitted),
            Error::Task(held) if held == cause
        );
    }

    #[test]
    fn each_error_has_its_own_text() {
        use Error::*;
        let mut errors = Vec::new();
        errors.extend([
            FileSystem(io_error::Kind::NotFound),
            Users(users::Error::DuplicateUserName),
            Task(task::Error::NotInitialized),
            InvalidRecord,
            InvalidPassword,
            InvalidUserName,
            InvalidUserHome,
            UnsupportedUserRecordVersion,
            UserHomeAlreadyUsed,
            PasswordNotSet,
            EmptyPassword,
            AccountAlreadyExists,
            EarlierAccountFound,
            PasswordAlreadySet,
            LoginDisabled,
            InvalidGroupName,
        ]);
        #[cfg(feature = "user_management")]
        errors.extend([
            PermissionDenied,
            UnknownAccount,
            UnknownGroup,
            LastSudoMember,
            PrimaryGroup,
            ReservedGroup,
            HomeRemovalIncomplete,
        ]);
        let texts: Vec<_> = errors.iter().map(ToString::to_string).collect();
        for (index, text) in texts.iter().enumerate() {
            assert!(!text.is_empty());
            assert!(!texts[..index].contains(text), "{text}");
        }
    }
}
