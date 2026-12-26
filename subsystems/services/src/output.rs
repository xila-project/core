//! The output of the services in the log (decision record 0444).

use crate::STANDARD_INPUT;
use alloc::format;
use device::log::{LOG_PATH, SET_SOURCE, SOURCE_CAPACITY};
use executable::{ExecutableContext, Standard};
use file_system::AccessFlags;
use io_error::Kind;
use task::TaskIdentifier;
use users::UserIdentifier;
use virtual_file_system::File;

/// Open the standard streams of a service of `user`, with the output and the
/// error output in the log. `console` gives the streams of a board that has no
/// log device, or a device without the write side.
pub(crate) async fn open(
    context: &'static ExecutableContext,
    task: TaskIdentifier,
    user: UserIdentifier,
    console: impl Future<Output = executable::Result<Standard<'static>>>,
) -> executable::Result<Standard<'static>> {
    let (output, error) = match open_logs(context, task, user).await {
        Ok(files) => files,
        Err(error) => {
            if !matches!(error, Kind::NotFound | Kind::Unsupported) {
                log::warning!("Services: the console replaces the log: {error}");
            }
            return console.await;
        }
    };
    let read = AccessFlags::Read.into();
    let input = File::open(context.virtual_file_system, task, STANDARD_INPUT, read).await?;
    Ok(Standard::new(context, input, output, error))
}

/// Open the log for the output and for the error output. A duplicate needs the
/// same memory, and the two streams would share one position.
async fn open_logs(
    context: &'static ExecutableContext,
    task: TaskIdentifier,
    user: UserIdentifier,
) -> io_error::Result<(File<'static>, File<'static>)> {
    let output = open_log(context, task, user).await?;
    Ok((output, open_log(context, task, user).await?))
}

/// Open the log for writing. The source of the records is `user`, and the
/// service cannot change it.
async fn open_log(
    context: &'static ExecutableContext,
    task: TaskIdentifier,
    user: UserIdentifier,
) -> io_error::Result<File<'static>> {
    let name = context.users_manager.get_user_name(user);
    let source = source(&name.unwrap_or_default(), user);
    let write = AccessFlags::Write.into();
    let mut file = File::open(context.virtual_file_system, task, LOG_PATH, write).await?;
    file.control(SET_SOURCE, &source).await?;
    Ok(file)
}

/// The name of the user, or `service.<user identifier>` if the name does not
/// fit. The start of a long name can be the same for two packages.
fn source(name: &str, user: UserIdentifier) -> [u8; SOURCE_CAPACITY] {
    let mut source = [0; SOURCE_CAPACITY];
    if let Some(start) = source.get_mut(..name.len())
        && !name.is_empty()
    {
        start.copy_from_slice(name.as_bytes());
    } else {
        let name = format!("service.{}", user.as_u16());
        source[..name.len()].copy_from_slice(name.as_bytes());
    }
    source
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_name_becomes_the_user_identifier() {
        let user = UserIdentifier::SERVICE_MINIMUM;
        let text = |name: &str| {
            let source = source(name, user);
            let length = source.iter().position(|&byte| byte == 0);
            format!(
                "{}",
                source[..length.unwrap_or(source.len())].escape_ascii()
            )
        };
        let longest = "a".repeat(SOURCE_CAPACITY);
        assert_eq!(text(&longest), longest);
        for name in ["", &(longest + "a")] {
            assert_eq!(text(name), "service.60001");
        }
    }
}
