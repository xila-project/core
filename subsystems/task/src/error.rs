use core::{fmt, num::NonZeroU32};
use embedded_i18n::t;

/// Result of a task operation. The error type is [`Error`].
pub type Result<T> = core::result::Result<T, Error>;

/// Failure of a task operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Error {
    /// No task has this identifier, or the registration ended.
    InvalidTaskIdentifier = 1,
    /// No spawner has this identifier.
    InvalidSpawnerIdentifier,
    /// The caller is not a registered task of the manager.
    ThreadNotRegistered,
    /// The thread is already registered. The manager does not return this error now.
    ThreadAlreadyRegistered,
    /// A thread could not be created. The manager does not return this error now.
    FailedToCreateThread,
    /// No thread exists for the task. The manager does not return this error now.
    NoThreadForTask,
    /// A thread could not be started. The manager does not return this error now.
    FailedToSpawnThread,
    /// No environment variable has this name.
    InvalidEnvironmentVariable,
    /// The manager reached its maximum number of tasks, or a task identifier counter overflowed.
    TooManyTasks,
    /// All spawner identifiers are in use.
    TooManySpawners,
    /// The manager already exists. The manager does not return this error now.
    AlreadyInitialized,
    /// A spawner still runs tasks, so the manager cannot remove it.
    AlreadySet,
    /// The manager does not exist yet. The manager does not return this error now.
    NotInitialized,
    /// The spawner does not exist, or no registered spawner can run the task.
    NoSpawnerAvailable,
    /// The caller is neither root nor the task owner.
    #[cfg(feature = "process_control")]
    OperationNotPermitted,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::InvalidTaskIdentifier => write!(f, "{}", t!("errors.invalid_task_identifier")),
            Error::InvalidSpawnerIdentifier => {
                write!(f, "{}", t!("errors.invalid_spawner_identifier"))
            }
            Error::ThreadNotRegistered => write!(f, "{}", t!("errors.thread_not_registered")),
            Error::ThreadAlreadyRegistered => {
                write!(f, "{}", t!("errors.thread_already_registered"))
            }
            Error::FailedToCreateThread => write!(f, "{}", t!("errors.failed_to_create_thread")),
            Error::NoThreadForTask => write!(f, "{}", t!("errors.no_thread_for_task")),
            Error::FailedToSpawnThread => write!(f, "{}", t!("errors.failed_to_spawn_thread")),
            Error::InvalidEnvironmentVariable => {
                write!(f, "{}", t!("errors.invalid_environment_variable"))
            }
            Error::TooManyTasks => write!(f, "{}", t!("errors.too_many_tasks")),
            Error::TooManySpawners => write!(f, "{}", t!("errors.too_many_spawners")),
            Error::AlreadyInitialized => write!(f, "{}", t!("errors.already_initialized")),
            Error::AlreadySet => write!(f, "{}", t!("errors.already_set")),
            Error::NotInitialized => write!(f, "{}", t!("errors.not_initialized")),
            Error::NoSpawnerAvailable => write!(f, "{}", t!("errors.no_spawner_available")),
            #[cfg(feature = "process_control")]
            Error::OperationNotPermitted => io_error::Kind::OperationNotPermitted.fmt(f),
        }
    }
}

impl core::error::Error for Error {}

impl From<Error> for NonZeroU32 {
    fn from(error: Error) -> Self {
        unsafe { NonZeroU32::new_unchecked(error as u32) }
    }
}

impl From<Error> for io_error::Kind {
    fn from(error: Error) -> Self {
        use Error::*;
        match error {
            InvalidTaskIdentifier | ThreadNotRegistered | NoThreadForTask => Self::NoSuchTask,
            InvalidSpawnerIdentifier | InvalidEnvironmentVariable => Self::InvalidArgument,
            ThreadAlreadyRegistered | AlreadyInitialized | AlreadySet => Self::InvalidState,
            FailedToCreateThread | FailedToSpawnThread | TooManyTasks | TooManySpawners => {
                Self::OutOfMemory
            }
            NotInitialized | NoSpawnerAvailable => Self::DeviceUnavailable,
            #[cfg(feature = "process_control")]
            OperationNotPermitted => Self::OperationNotPermitted,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::format;
    use std::string::{String, ToString};
    use std::vec;

    #[test]
    fn task_errors_keep_their_cause() {
        use Error::*;
        for (error, kind) in [
            (InvalidTaskIdentifier, io_error::Kind::NoSuchTask),
            (NoThreadForTask, io_error::Kind::NoSuchTask),
            (InvalidSpawnerIdentifier, io_error::Kind::InvalidArgument),
            (AlreadySet, io_error::Kind::InvalidState),
            (TooManyTasks, io_error::Kind::OutOfMemory),
            (NoSpawnerAvailable, io_error::Kind::DeviceUnavailable),
        ] {
            assert_eq!(io_error::Kind::from(error), kind);
        }
    }

    #[test]
    fn test_error_type_display() {
        let error = Error::InvalidTaskIdentifier;
        let display_string = format!("{error}");
        assert_eq!(display_string, t!("errors.invalid_task_identifier"));

        let error = Error::TooManyTasks;
        let display_string = format!("{error}");
        assert_eq!(display_string, t!("errors.too_many_tasks"));
    }

    #[test]
    fn test_error_type_debug() {
        let error = Error::InvalidSpawnerIdentifier;
        let debug_string = format!("{error:?}");
        assert_eq!(debug_string, "InvalidSpawnerIdentifier");

        let error = Error::ThreadNotRegistered;
        let debug_string = format!("{error:?}");
        assert_eq!(debug_string, "ThreadNotRegistered");
    }

    #[test]
    fn test_error_type_clone() {
        let error1 = Error::FailedToCreateThread;
        let error2 = error1;

        assert_eq!(format!("{error1:?}"), format!("{:?}", error2));
    }

    #[test]
    fn test_all_error_variants() {
        let errors = vec![
            Error::InvalidTaskIdentifier,
            Error::InvalidSpawnerIdentifier,
            Error::ThreadNotRegistered,
            Error::ThreadAlreadyRegistered,
            Error::FailedToCreateThread,
            Error::NoThreadForTask,
            Error::FailedToSpawnThread,
            Error::InvalidEnvironmentVariable,
            Error::TooManyTasks,
            Error::TooManySpawners,
            Error::AlreadyInitialized,
            Error::AlreadySet,
            Error::NotInitialized,
            Error::NoSpawnerAvailable,
        ];

        // Test that all variants can be created and formatted
        for error in errors {
            let debug_str = format!("{error:?}");
            let display_str = format!("{error}");

            assert!(!debug_str.is_empty());
            assert!(!display_str.is_empty());
        }
    }

    #[test]
    fn test_error_to_nonzero_u32_conversion() {
        let errors_and_expected_values = vec![
            (Error::InvalidTaskIdentifier, 1u32),
            (Error::InvalidSpawnerIdentifier, 2u32),
            (Error::ThreadNotRegistered, 3u32),
            (Error::ThreadAlreadyRegistered, 4u32),
            (Error::FailedToCreateThread, 5u32),
            (Error::NoThreadForTask, 6u32),
            (Error::FailedToSpawnThread, 7u32),
            (Error::InvalidEnvironmentVariable, 8u32),
            (Error::TooManyTasks, 9u32),
            (Error::TooManySpawners, 10u32),
            (Error::AlreadyInitialized, 11u32),
            (Error::AlreadySet, 12u32),
            (Error::NotInitialized, 13u32),
            (Error::NoSpawnerAvailable, 14u32),
        ];

        for (error, expected_value) in errors_and_expected_values {
            let non_zero: NonZeroU32 = error.into();
            assert_eq!(non_zero.get(), expected_value);
        }
    }

    #[test]
    fn test_result_type_ok() {
        let result: Result<i32> = Ok(42);
        assert!(result.is_ok());
        if let Ok(value) = result {
            assert_eq!(value, 42);
        }
    }

    #[test]
    fn test_result_type_err() {
        let result: Result<i32> = Err(Error::InvalidTaskIdentifier);
        assert!(result.is_err());

        if let Err(error) = result {
            assert_eq!(format!("{error:?}"), "InvalidTaskIdentifier");
        }
    }

    #[test]
    fn test_error_in_result_chain() {
        fn might_fail(should_fail: bool) -> Result<String> {
            if should_fail {
                Err(Error::TooManyTasks)
            } else {
                Ok("Success".to_string())
            }
        }

        let success_result = might_fail(false);
        assert!(success_result.is_ok());
        if let Ok(value) = success_result {
            assert_eq!(value, "Success");
        }

        let failure_result = might_fail(true);
        assert!(failure_result.is_err());

        if let Err(error) = failure_result {
            assert_eq!(format!("{error:?}"), "TooManyTasks");
        }
    }

    #[test]
    fn test_error_propagation() {
        fn inner_function() -> Result<i32> {
            Err(Error::NotInitialized)
        }

        fn outer_function() -> Result<String> {
            let _value = inner_function()?;
            Ok("This won't be reached".to_string())
        }

        let result = outer_function();
        assert!(result.is_err());

        if let Err(error) = result {
            assert_eq!(format!("{error:?}"), "NotInitialized");
        }
    }

    #[test]
    fn test_error_size() {
        // Ensure the error type has a reasonable size
        assert!(std::mem::size_of::<Error>() <= 8);
    }

    #[test]
    fn test_specific_error_scenarios() {
        // Test environment variable error specifically
        let env_error = Error::InvalidEnvironmentVariable;
        let display_str = format!("{env_error}");
        let non_zero: NonZeroU32 = env_error.into();
        assert_eq!(non_zero.get(), 8u32);
        assert_eq!(display_str, t!("errors.invalid_environment_variable"));

        // Test task-related errors
        let task_error = Error::InvalidTaskIdentifier;
        assert_eq!(
            format!("{task_error}"),
            t!("errors.invalid_task_identifier")
        );

        let spawner_error = Error::InvalidSpawnerIdentifier;
        assert_eq!(
            format!("{spawner_error}"),
            t!("errors.invalid_spawner_identifier")
        );
    }
}
