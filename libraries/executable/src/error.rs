use core::fmt::Display;
use embedded_i18n::t;

pub type Result<T> = core::result::Result<T, Error>;

#[derive(Debug, Clone)]
pub enum Error {
    FileSystem(io_error::Kind),
    Task(task::Error),
    FailedToGetMainFunction,
    InvalidStackSize,
    PermissionDenied,
    #[cfg(feature = "native-executables")]
    Native(native_loader::Error),
    #[cfg(feature = "native-executables")]
    NativeFileTooLarge,
    /// The record of an installed program, or its image in the code store, is missing or
    /// damaged. A new installation of the package corrects this.
    #[cfg(feature = "native-stored-executables")]
    StoredProgram(native_loader::Error),
}

impl Display for Error {
    fn fmt(&self, formatter: &mut core::fmt::Formatter) -> core::fmt::Result {
        match self {
            Error::FileSystem(error) => write!(formatter, "{error}"),
            Error::Task(error) => write!(formatter, "{error}"),
            Error::FailedToGetMainFunction => {
                write!(formatter, "{}", t!("errors.failed_to_get_main_function"))
            }
            Error::InvalidStackSize => write!(formatter, "{}", t!("errors.invalid_stack_size")),
            #[cfg(feature = "native-executables")]
            Error::Native(error) => write!(formatter, "{} ({error:?})", t!("errors.native_load")),
            #[cfg(feature = "native-executables")]
            Error::NativeFileTooLarge => {
                write!(formatter, "{}", t!("errors.native_file_too_large"))
            }
            #[cfg(feature = "native-stored-executables")]
            Error::StoredProgram(error) => {
                write!(formatter, "{} ({error:?})", t!("errors.stored_program"))
            }
            Error::PermissionDenied => write!(formatter, "{}", t!("errors.permission_denied")),
        }
    }
}

impl From<io_error::Kind> for Error {
    fn from(error: io_error::Kind) -> Self {
        Error::FileSystem(error)
    }
}

impl From<task::Error> for Error {
    fn from(error: task::Error) -> Self {
        Error::Task(error)
    }
}
