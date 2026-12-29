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
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match self {
            Error::FileSystem(error) => write!(f, "{error}"),
            Error::Task(error) => write!(f, "{error}"),
            Error::FailedToGetMainFunction => f.write_str(t!("errors.failed_to_get_main_function")),
            Error::InvalidStackSize => f.write_str(t!("errors.invalid_stack_size")),
            #[cfg(feature = "native-executables")]
            Error::Native(error) => write!(f, "{} ({error:?})", t!("errors.native_load")),
            #[cfg(feature = "native-executables")]
            Error::NativeFileTooLarge => f.write_str(t!("errors.native_file_too_large")),
            #[cfg(feature = "native-stored-executables")]
            Error::StoredProgram(error) => {
                write!(f, "{} ({error:?})", t!("errors.stored_program"))
            }
            Error::PermissionDenied => f.write_str(t!("errors.permission_denied")),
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

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    #[test]
    fn each_error_has_its_own_text() {
        // These two give the text of their cause.
        let kind = io_error::Kind::NotFound;
        assert_eq!(Error::FileSystem(kind).to_string(), kind.to_string());
        let task = task::Error::NotInitialized;
        assert_eq!(Error::Task(task).to_string(), task.to_string());

        let texts = [
            (Error::FailedToGetMainFunction, ""),
            (Error::InvalidStackSize, ""),
            (Error::PermissionDenied, ""),
            #[cfg(feature = "native-executables")]
            (Error::NativeFileTooLarge, ""),
            #[cfg(feature = "native-executables")]
            (
                Error::Native(native_loader::Error::InvalidHeader),
                " (InvalidHeader)",
            ),
            #[cfg(feature = "native-stored-executables")]
            (
                Error::StoredProgram(native_loader::Error::InvalidHeader),
                " (InvalidHeader)",
            ),
        ]
        .map(|(error, cause)| error.to_string().strip_suffix(cause).unwrap().to_string());
        for (index, text) in texts.iter().enumerate() {
            assert!(!text.is_empty());
            assert!(!texts[..index].contains(text), "{text}");
        }
    }
}
