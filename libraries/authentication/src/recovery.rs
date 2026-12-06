//! Factory reset and recovery of a lost password (Cargo feature `recovery`).
//!
//! Decision record 0346
//! (`documentation/decisions/0346-factory-reset-and-password-recovery.md`)
//! describes the security model. In short: physical access to the device gives
//! the power to remove the accounts. Nothing protects the user files from a
//! person with physical access unless the storage is encrypted, and Xila does
//! not encrypt storage yet.
//!
//! - [`reset_accounts`] removes every account record and keeps the groups and
//!   the homes. The next boot shows the first-account screen. A new account
//!   with the same name reuses its private group and its home, so the files
//!   stay accessible to it.
//! - [`factory_reset`] erases the personal data: the account records, the
//!   group records, the homes and the Wi-Fi configuration. It writes the seed
//!   marker, so the next boot creates the `sudo` group again, as at the first
//!   installation. Installed packages and the other system settings stay.
//! - [`wait_for_request`] and [`run_prompt`] give the boot-time recovery prompt
//!   on a console, for boards that select the serial trigger.
//!
//! Every operation needs the root user. Call them at boot, before
//! [`crate::seed::initialize_seeded`] or [`crate::load_all_users_and_groups`],
//! or restart the device right after a call: the users manager still holds the
//! removed accounts in memory.
//!
//! LittleFS removes a file by updating its metadata. The data blocks stay on
//! the flash memory until the file system reuses them.

use crate::{
    ACCOUNT_MUTATIONS, Context, Error, GROUP_FOLDER_PATH, Result, USERS_FOLDER_PATH,
    seed::{SEED_PENDING_CONTENT, SEED_PENDING_PATH},
};
use alloc::{string::String, vec::Vec};
use core::time::Duration;
use embassy_futures::select::{Either, select};
use file_system::{AccessFlags, CreateFlags, Flags, Kind, Path};
use io_error::Kind as ErrorKind;
use users::UserIdentifier;
use virtual_file_system::{Directory, File};

/// Directory that holds the home of every account.
const HOMES_PATH: &str = "/users";

/// Wi-Fi configuration of the Espressif driver. It holds network passwords.
pub const WIFI_CONFIGURATION_PATH: &str = "/configuration/system/wifi";

/// Line that requests the recovery prompt on the console during the boot
/// window of [`wait_for_request`].
pub const REQUEST_LINE: &str = "recovery";

/// Longest console line that the prompt reads. Longer input is discarded.
const LINE_CAPACITY: usize = 32;

/// What the person chose in [`run_prompt`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// Nothing changed. Continue the boot.
    Continue,
    /// [`reset_accounts`] completed.
    AccountsReset,
    /// [`factory_reset`] completed.
    FactoryReset,
}

/// Remove every account record. Keep the group records and the homes.
///
/// Returns the number of removed records.
///
/// # Errors
///
/// - [`Error::FailedToWriteUserFile`] with [`ErrorKind::PermissionDenied`]
///   when the task does not run as root.
/// - [`Error::FailedToReadUsersDirectory`] when the record directory cannot be read.
/// - [`Error::FailedToWriteUserFile`] when a record cannot be removed.
pub async fn reset_accounts(context: &Context<'_>) -> Result<usize> {
    require_root(context).await?;
    let _mutation = ACCOUNT_MUTATIONS.lock().await;
    remove_records(context, USERS_FOLDER_PATH, None)
        .await
        .map_err(|error| match error {
            Removal::Read(error) => Error::FailedToReadUsersDirectory(error),
            Removal::Remove(error) => Error::FailedToWriteUserFile(error),
        })
}

/// Erase the personal data and prepare a first installation.
///
/// The steps run in an order that keeps the device usable after an
/// interruption: the account records go first, then the seed marker is
/// written, then the group records, the homes and the Wi-Fi configuration
/// go. Run it again to finish an interrupted reset.
///
/// The home of the root account (`/users/root`) is emptied, not removed.
///
/// # Errors
///
/// - The errors of [`reset_accounts`].
/// - [`Error::FailedToWriteGroupFile`] when a group record cannot be removed.
/// - [`Error::FailedToWriteUserFile`] when the seed marker cannot be written,
///   or a home or the Wi-Fi configuration cannot be removed. A busy entry, for
///   example an open file or a mount point, stops the reset.
pub async fn factory_reset(context: &Context<'_>) -> Result<()> {
    require_root(context).await?;
    let _mutation = ACCOUNT_MUTATIONS.lock().await;
    remove_records(context, USERS_FOLDER_PATH, None)
        .await
        .map_err(|error| match error {
            Removal::Read(error) => Error::FailedToReadUsersDirectory(error),
            Removal::Remove(error) => Error::FailedToWriteUserFile(error),
        })?;
    write_seed_marker(context)
        .await
        .map_err(Error::FailedToWriteUserFile)?;
    remove_records(context, GROUP_FOLDER_PATH, None)
        .await
        .map_err(|error| match error {
            Removal::Read(error) => Error::FailedToReadGroupDirectory(error),
            Removal::Remove(error) => Error::FailedToWriteGroupFile(error),
        })?;
    let root_home = users::ROOT_HOME
        .strip_prefix("/users/")
        .unwrap_or(users::ROOT_HOME);
    remove_records(context, HOMES_PATH, Some(root_home))
        .await
        .map_err(Removal::into_error)?;
    remove_tree(context, users::ROOT_HOME, true)
        .await
        .map_err(Removal::into_error)?;
    match remove_tree(context, WIFI_CONFIGURATION_PATH, false).await {
        Ok(()) | Err(Removal::Read(ErrorKind::NotFound) | Removal::Remove(ErrorKind::NotFound)) => {
            Ok(())
        }
        Err(error) => Err(error.into_error()),
    }
}

/// Wait up to `window` for [`REQUEST_LINE`] on the console `input`.
///
/// Returns `true` when the line arrived in time. A console that cannot be
/// opened or read returns `false`, so the boot continues.
pub async fn wait_for_request(context: &Context<'_>, input: &str, window: Duration) -> bool {
    let Ok(mut file) = File::open(
        context.virtual_file_system,
        context.task,
        input,
        AccessFlags::Read.into(),
    )
    .await
    else {
        return false;
    };
    let requested = {
        let listen = async {
            let mut line = Line::new();
            loop {
                match read_line(&mut file, &mut line).await {
                    Ok(true) if line.as_str() == REQUEST_LINE => return true,
                    Ok(_) => line.clear(),
                    Err(_) => return false,
                }
            }
        };
        match select(listen, task::sleep(window)).await {
            Either::First(requested) => requested,
            Either::Second(()) => false,
        }
    };
    let _ = file.close(context.virtual_file_system).await;
    requested
}

/// Show the recovery prompt on a console and run the chosen operation.
///
/// The prompt offers [`reset_accounts`], [`factory_reset`] and a normal boot.
/// Each operation asks for the word `yes` before it starts. The prompt stays
/// open until the person continues the boot or an operation completes.
///
/// # Errors
///
/// - [`Error::FailedToOpenUserFile`] when the console cannot be opened.
/// - [`Error::FailedToReadUserFile`] or [`Error::FailedToWriteUserFile`] when
///   the console fails.
/// - The errors of the chosen operation are written to the console, and the
///   prompt asks again.
pub async fn run_prompt(context: &Context<'_>, input: &str, output: &str) -> Result<Choice> {
    let virtual_file_system = context.virtual_file_system;
    let mut input = File::open(
        virtual_file_system,
        context.task,
        input,
        AccessFlags::Read.into(),
    )
    .await
    .map_err(Error::FailedToOpenUserFile)?;
    let mut output = File::open(
        virtual_file_system,
        context.task,
        output,
        AccessFlags::Write.into(),
    )
    .await
    .map_err(Error::FailedToOpenUserFile)?;
    let result = prompt(context, &mut input, &mut output).await;
    let _ = input.close(virtual_file_system).await;
    let _ = output.close(virtual_file_system).await;
    result
}

async fn prompt(
    context: &Context<'_>,
    input: &mut File<'_>,
    output: &mut File<'_>,
) -> Result<Choice> {
    write(
        output,
        "\nXila recovery. Physical access to this device allows these operations.\n",
    )
    .await?;
    let mut line = Line::new();
    loop {
        write(
            output,
            "  1  Remove all accounts. Keep the user files.\n\
             \x20 2  Factory reset: erase all accounts, homes and Wi-Fi settings.\n\
             \x20 3  Continue the boot.\n\
             Choice: ",
        )
        .await?;
        read_line(input, &mut line)
            .await
            .map_err(Error::FailedToReadUserFile)?;
        let choice = match line.as_str() {
            "1" => Choice::AccountsReset,
            "2" => Choice::FactoryReset,
            "3" => return Ok(Choice::Continue),
            _ => continue,
        };
        write(output, "Type yes to confirm: ").await?;
        read_line(input, &mut line)
            .await
            .map_err(Error::FailedToReadUserFile)?;
        if line.as_str() != "yes" {
            write(output, "Cancelled.\n").await?;
            continue;
        }
        let result = match choice {
            Choice::AccountsReset => reset_accounts(context).await.map(|_| ()),
            _ => factory_reset(context).await,
        };
        match result {
            Ok(()) => {
                write(
                    output,
                    "Done. The boot continues to the first-account setup.\n",
                )
                .await?;
                return Ok(choice);
            }
            Err(error) => {
                let message = alloc::format!("Failed: {error}\n");
                write(output, &message).await?;
            }
        }
    }
}

async fn write(output: &mut File<'_>, text: &str) -> Result<()> {
    let mut remaining = text.as_bytes();
    while !remaining.is_empty() {
        let written = output
            .write(remaining)
            .await
            .map_err(Error::FailedToWriteUserFile)?;
        if written == 0 {
            return Err(Error::FailedToWriteUserFile(ErrorKind::WriteZero));
        }
        remaining = &remaining[written..];
    }
    Ok(())
}

/// One console line without its end of line, ASCII spaces trimmed.
struct Line {
    bytes: [u8; LINE_CAPACITY],
    length: usize,
    overflow: bool,
}

impl Line {
    const fn new() -> Self {
        Self {
            bytes: [0; LINE_CAPACITY],
            length: 0,
            overflow: false,
        }
    }

    fn clear(&mut self) {
        self.length = 0;
        self.overflow = false;
    }

    fn as_str(&self) -> &str {
        if self.overflow {
            return "";
        }
        core::str::from_utf8(&self.bytes[..self.length])
            .unwrap_or("")
            .trim()
    }
}

/// Read bytes until an end of line. Returns `Ok(false)` at the end of input.
async fn read_line(input: &mut File<'_>, line: &mut Line) -> io_error::Result<bool> {
    line.clear();
    let mut byte = [0; 1];
    loop {
        if input.read(&mut byte).await? == 0 {
            return Ok(false);
        }
        match byte[0] {
            b'\n' | b'\r' if line.length > 0 || line.overflow => return Ok(true),
            b'\n' | b'\r' => {}
            value if line.length < LINE_CAPACITY => {
                line.bytes[line.length] = value;
                line.length += 1;
            }
            _ => line.overflow = true,
        }
    }
}

async fn require_root(context: &Context<'_>) -> Result<()> {
    let user = context
        .task_manager
        .get_user(context.task)
        .await
        .map_err(|_| Error::FailedToWriteUserFile(ErrorKind::PermissionDenied))?;
    if user != UserIdentifier::ROOT {
        return Err(Error::FailedToWriteUserFile(ErrorKind::PermissionDenied));
    }
    Ok(())
}

async fn write_seed_marker(context: &Context<'_>) -> io_error::Result<()> {
    let virtual_file_system = context.virtual_file_system;
    let mut marker = File::open(
        virtual_file_system,
        context.task,
        SEED_PENDING_PATH,
        Flags::new(AccessFlags::Write, Some(CreateFlags::CREATE_TRUNCATE), None),
    )
    .await?;
    let written = marker.write(SEED_PENDING_CONTENT).await;
    let closed = marker.close(virtual_file_system).await;
    match written {
        Ok(length) if length == SEED_PENDING_CONTENT.len() => closed,
        Ok(_) => Err(ErrorKind::WriteZero),
        Err(error) => Err(error),
    }
}

enum Removal {
    Read(ErrorKind),
    Remove(ErrorKind),
}

impl Removal {
    fn into_error(self) -> Error {
        match self {
            Self::Read(error) | Self::Remove(error) => Error::FailedToWriteUserFile(error),
        }
    }
}

/// Remove every entry of `directory` except `keep`. Returns the number of
/// removed entries. Directories are removed with their contents.
async fn remove_records(
    context: &Context<'_>,
    directory: &str,
    keep: Option<&str>,
) -> core::result::Result<usize, Removal> {
    let mut removed = 0;
    loop {
        let Some((name, kind)) = first_entry(context, directory, keep).await? else {
            return Ok(removed);
        };
        let path = join(directory, &name);
        if kind == Kind::Directory {
            remove_tree(context, &path, false).await?;
        } else {
            context
                .virtual_file_system
                .remove(context.task, Path::from_str(&path))
                .await
                .map_err(Removal::Remove)?;
        }
        removed += 1;
    }
}

/// Remove `root` and everything below it. With `keep_root`, empty it instead.
/// Symbolic links are removed, never followed. The walk keeps one path per
/// directory level, so its memory use follows the depth, not the entry count.
async fn remove_tree(
    context: &Context<'_>,
    root: &str,
    keep_root: bool,
) -> core::result::Result<(), Removal> {
    let virtual_file_system = context.virtual_file_system;
    let statistics = virtual_file_system
        .get_statistics(&Path::from_str(root))
        .await
        .map_err(Removal::Read)?;
    if statistics.kind != Kind::Directory {
        return virtual_file_system
            .remove(context.task, Path::from_str(root))
            .await
            .map_err(Removal::Remove);
    }
    let mut stack: Vec<String> = alloc::vec![String::from(root)];
    while let Some(directory) = stack.last() {
        match first_entry(context, directory, None).await? {
            Some((name, Kind::Directory)) => {
                let path = join(directory, &name);
                stack.push(path);
            }
            Some((name, _)) => {
                let path = join(directory, &name);
                virtual_file_system
                    .remove(context.task, Path::from_str(&path))
                    .await
                    .map_err(Removal::Remove)?;
            }
            None => {
                let Some(directory) = stack.pop() else {
                    break;
                };
                if !stack.is_empty() || !keep_root {
                    virtual_file_system
                        .remove(context.task, Path::from_str(&directory))
                        .await
                        .map_err(Removal::Remove)?;
                }
            }
        }
    }
    Ok(())
}

/// The first entry of `directory` other than `.`, `..` and `keep`.
async fn first_entry(
    context: &Context<'_>,
    directory: &str,
    keep: Option<&str>,
) -> core::result::Result<Option<(String, Kind)>, Removal> {
    let virtual_file_system = context.virtual_file_system;
    let mut handle = match Directory::open(virtual_file_system, context.task, directory).await {
        Ok(handle) => handle,
        Err(ErrorKind::NotFound) => return Ok(None),
        Err(error) => return Err(Removal::Read(error)),
    };
    let found = loop {
        match handle.read().await {
            Ok(Some(entry)) => {
                if matches!(entry.name.as_str(), "." | "..") || Some(entry.name.as_str()) == keep {
                    continue;
                }
                break Ok(Some((entry.name, entry.kind)));
            }
            Ok(None) => break Ok(None),
            Err(error) => break Err(Removal::Read(error)),
        }
    };
    let closed = handle.close(virtual_file_system).await;
    let found = found?;
    closed.map_err(Removal::Read)?;
    Ok(found)
}

fn join(directory: &str, name: &str) -> String {
    let mut path = String::with_capacity(directory.len() + 1 + name.len());
    path.push_str(directory);
    if !directory.ends_with('/') {
        path.push('/');
    }
    path.push_str(name);
    path
}
