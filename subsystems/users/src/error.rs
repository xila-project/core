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
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match self {
            Self::DuplicateGroupIdentifier => f.write_str(t!("errors.duplicate_group_identifier")),
            Self::DuplicateGroupName => f.write_str(t!("errors.duplicate_group_name")),
            Self::DuplicateUserIdentifier => f.write_str(t!("errors.duplicate_user_identifier")),
            Self::DuplicateUserName => f.write_str(t!("errors.duplicate_user_name")),
            Self::InvalidGroupIdentifier => f.write_str(t!("errors.invalid_group_identifier")),
            Self::InvalidUserIdentifier => f.write_str(t!("errors.invalid_user_identifier")),
            Self::TooManyGroups => f.write_str(t!("errors.too_many_groups")),
            Self::TooManyUsers => f.write_str(t!("errors.too_many_users")),
            Self::PoisonedLock => f.write_str(t!("errors.poisoned_lock")),
            Self::NotInitialized => f.write_str(t!("errors.not_initialized")),
            Self::AlreadyInitialized => f.write_str(t!("errors.already_initialized")),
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
    use alloc::string::ToString;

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

    #[test]
    fn each_error_has_its_own_text() {
        use Error::*;
        let texts = [
            DuplicateGroupIdentifier,
            DuplicateGroupName,
            DuplicateUserIdentifier,
            DuplicateUserName,
            InvalidGroupIdentifier,
            InvalidUserIdentifier,
            TooManyGroups,
            TooManyUsers,
            PoisonedLock,
            NotInitialized,
            AlreadyInitialized,
        ]
        .map(|error| error.to_string());
        for (index, text) in texts.iter().enumerate() {
            assert!(!text.is_empty());
            assert!(!texts[..index].contains(text), "{text}");
        }
    }
}
