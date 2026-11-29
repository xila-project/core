use core::fmt::Display;
use embedded_i18n::t;

/// Result of a user or group operation. The error type is [`Error`].
pub type Result<T> = core::result::Result<T, Error>;

/// Failure of a user or group operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub enum Error {
    /// A group with the same identifier exists.
    DuplicateGroupIdentifier,
    /// A group with the same name exists.
    DuplicateGroupName,
    /// A user with the same identifier exists.
    DuplicateUserIdentifier,
    /// A user with the same name exists.
    DuplicateUserName,
    /// No group has this identifier or name.
    InvalidGroupIdentifier,
    /// No user has this identifier or name.
    InvalidUserIdentifier,
    /// All group identifiers are in use.
    TooManyGroups,
    /// All user identifiers are in use.
    TooManyUsers,
    /// A lock was poisoned. The manager does not return this error now.
    PoisonedLock,
    /// The manager does not exist yet. The manager in this crate does not return this error now.
    NotInitialized,
    /// The manager already exists. The manager in this crate does not return this error now.
    AlreadyInitialized,
}

impl Display for Error {
    fn fmt(&self, formatter: &mut core::fmt::Formatter) -> core::fmt::Result {
        match self {
            Self::DuplicateGroupIdentifier => {
                write!(formatter, "{}", t!("errors.duplicate_group_identifier"))
            }
            Self::DuplicateGroupName => {
                write!(formatter, "{}", t!("errors.duplicate_group_name"))
            }
            Self::DuplicateUserIdentifier => {
                write!(formatter, "{}", t!("errors.duplicate_user_identifier"))
            }
            Self::DuplicateUserName => {
                write!(formatter, "{}", t!("errors.duplicate_user_name"))
            }
            Self::InvalidGroupIdentifier => {
                write!(formatter, "{}", t!("errors.invalid_group_identifier"))
            }
            Self::InvalidUserIdentifier => {
                write!(formatter, "{}", t!("errors.invalid_user_identifier"))
            }
            Self::TooManyGroups => {
                write!(formatter, "{}", t!("errors.too_many_groups"))
            }
            Self::TooManyUsers => {
                write!(formatter, "{}", t!("errors.too_many_users"))
            }
            Self::PoisonedLock => {
                write!(formatter, "{}", t!("errors.poisoned_lock"))
            }
            Self::NotInitialized => {
                write!(formatter, "{}", t!("errors.not_initialized"))
            }
            Self::AlreadyInitialized => {
                write!(formatter, "{}", t!("errors.already_initialized"))
            }
        }
    }
}

impl From<Error> for io_error::Kind {
    fn from(error: Error) -> Self {
        use Error::*;
        match error {
            DuplicateGroupIdentifier
            | DuplicateGroupName
            | DuplicateUserIdentifier
            | DuplicateUserName => Self::AlreadyExists,
            // A stale owner or group is a broken invariant, not a caller mistake.
            InvalidGroupIdentifier | InvalidUserIdentifier | PoisonedLock => Self::InputOutput,
            TooManyGroups | TooManyUsers => Self::NoSpace,
            NotInitialized => Self::DeviceUnavailable,
            AlreadyInitialized => Self::InvalidState,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Error;

    #[test]
    fn users_errors_keep_their_cause() {
        use Error::*;
        for (error, kind) in [
            (DuplicateUserName, io_error::Kind::AlreadyExists),
            (InvalidUserIdentifier, io_error::Kind::InputOutput),
            (PoisonedLock, io_error::Kind::InputOutput),
            (TooManyUsers, io_error::Kind::NoSpace),
            (NotInitialized, io_error::Kind::DeviceUnavailable),
            (AlreadyInitialized, io_error::Kind::InvalidState),
        ] {
            assert_eq!(io_error::Kind::from(error), kind);
        }
    }
}
