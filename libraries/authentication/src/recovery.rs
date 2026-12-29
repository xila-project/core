//! Factory reset and recovery of a lost password (Cargo feature `recovery`).
//!
//! Decision record 0348
//! (`documentation/decisions/0348-factory-reset-and-password-recovery.md`)
//! describes the security model. In short: physical access to the device gives
//! the power to remove the accounts. Nothing protects the user files from a
//! person with physical access unless the storage is encrypted, and Xila does
//! not encrypt storage yet.
//!
//! - [`reset_accounts`] removes every account record and keeps the groups and
//!   the homes. The next boot shows the first-account screen. A new account
//!   with the same name reuses its private group and its home, so the files
//!   stay accessible to it.
//! - [`factory_reset`] erases the personal data: the homes, the shared and
//!   application data, the application configuration, the system logs, the
//!   crash reports, the Wi-Fi and network configurations, the device transfer
//!   marker, the `owner-*` files of `/configuration/system`, the group records
//!   and the account records. It writes the seed marker, so the next boot
//!   creates the `sudo` group again, as at the first installation. Installed
//!   packages and the other system settings stay. Mounted file systems stay.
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
    ACCOUNT_MUTATIONS, Context, Error, GROUP_FOLDER_PATH, Result, USERS_FOLDER_PATH, atomic_write,
    seed::{SEED_PENDING_CONTENT, SEED_PENDING_PATH},
};
use alloc::{string::String, vec::Vec};
use core::time::Duration;
use embassy_futures::select::{Either, select};
use file_system::{AccessFlags, Kind, Path};
use io_error::Kind as ErrorKind;
use users::names::SUDO_GROUP_NAME;
use virtual_file_system::{Directory, File};

/// Directory that holds the home of every account.
const HOMES_PATH: &str = "/users";

/// Directory that holds the account records and their temporary files.
const ACCOUNTS_PATH: &str = "/system/accounts";

/// Directories outside the homes that hold personal data. A factory reset
/// empties them.
const PERSONAL_DATA_PATHS: [&Path; 5] = [
    Path::SHARED_DATA,
    Path::APPLICATION_DATA,
    Path::SYSTEM_LOGS,
    // A crash report holds stack memory, log lines and the panic message.
    Path::SYSTEM_CRASHES,
    Path::APPLICATION_CONFIGURATION,
];

/// Wi-Fi profile of the Espressif driver. It holds a network password.
pub const WIFI_CONFIGURATION_PATH: &str = "/configuration/system/wifi.json";

/// New Wi-Fi configuration that the Espressif driver did not publish yet.
const WIFI_TEMPORARY_PATH: &str = "/configuration/system/.wifi-new";

/// Temporary file of a transfer.
const WIFI_TRANSFER_PATH: &str = "/configuration/system/wifi.json.transfer";

/// Directory of the system configuration files.
const SYSTEM_CONFIGURATION_PATH: &str = "/configuration/system";

/// Whether a factory reset removes the system configuration file `name`.
///
/// - `owner-*`: a file that belongs to the present owner of the device, for
///   example a private key of the device or a marker that opens a service. A
///   program selects this rule with the file name (decision record 0348).
/// - `network-*.json`: a stored network configuration, which can hold a static
///   address (decision record 0421).
fn belongs_to_the_owner(name: &str) -> bool {
    name.starts_with("owner-")
        || (name.starts_with("network-")
            && (name.ends_with(".json") || name.ends_with(".json.new")))
}

/// Marker that lets the `transfer` executable accept a host (decision record
/// 0347). The next owner of the device must enable transfers again.
const DEVICE_TRANSFER_MARKER_PATH: &str = "/configuration/system/device_transfer_enabled";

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
/// - [`Error::FailedToWriteUserFile`] with [`ErrorKind::OperationNotPermitted`]
///   when the task does not run as root.
/// - [`Error::FailedToReadUsersDirectory`] when the record directory cannot be read.
/// - [`Error::FailedToWriteUserFile`] when a record cannot be removed.
pub async fn reset_accounts(context: &Context<'_>) -> Result<usize> {
    require_root(context)?;
    let _mutation = ACCOUNT_MUTATIONS.lock().await;
    remove_account_records(context).await
}

/// Erase the personal data and prepare a first installation.
///
/// The personal data goes first. The seed marker, the account records and the
/// group records go last. Thus, after an interruption, a new account cannot
/// get the identifier of a removed account while the files of that account
/// stay. Run it again to finish an interrupted reset.
///
/// The home of the root account (`/users/root`) is emptied, not removed. The
/// data directories are emptied, not removed. A mounted file system stays,
/// with its mount point and the parent directories of the mount point.
/// A file that takes the place of a directory that the reset empties is removed,
/// and the next boot creates the directory again. A file in the place of another
/// directory stays, for example at `/data`.
/// `/temporary` stays, because the boot clears it.
///
/// # Errors
///
/// - The errors of [`reset_accounts`].
/// - [`Error::FailedToReadGroupDirectory`] or [`Error::FailedToWriteGroupFile`]
///   when a group record cannot be removed.
/// - [`Error::FailedToWriteUserFile`] when personal data cannot be removed or
///   the seed marker cannot be written. A busy entry, for example an open file,
///   stops the reset.
pub async fn factory_reset(context: &Context<'_>) -> Result<()> {
    require_root(context)?;
    let _mutation = ACCOUNT_MUTATIONS.lock().await;
    erase_personal_data(context)
        .await
        .map_err(Removal::into_error)?;
    // An atomic replacement: a partial marker would authorize no seed.
    atomic_write(
        context,
        "/system/accounts/.seed-marker.tmp",
        SEED_PENDING_PATH,
        SEED_PENDING_CONTENT,
    )
    .await?;
    remove_account_records(context).await?;
    // The `sudo` record goes first. A remaining one could give its privileges
    // to a new account that gets the identifier of a former member.
    let group_error = |error| match error {
        Removal::Read(error) => Error::FailedToReadGroupDirectory(error),
        Removal::Remove(error) => Error::FailedToWriteGroupFile(error),
    };
    remove_file(context, &join(GROUP_FOLDER_PATH, SUDO_GROUP_NAME))
        .await
        .map_err(group_error)?;
    remove_entries(context, GROUP_FOLDER_PATH, &mut Vec::new(), |_| true)
        .await
        .map_err(group_error)?;
    Ok(())
}

// The caller must hold ACCOUNT_MUTATIONS.
async fn remove_account_records(context: &Context<'_>) -> Result<usize> {
    remove_entries(context, USERS_FOLDER_PATH, &mut Vec::new(), |_| true)
        .await
        .map_err(|error| match error {
            Removal::Read(error) => Error::FailedToReadUsersDirectory(error),
            Removal::Remove(error) => Error::FailedToWriteUserFile(error),
        })
}

/// Remove the personal data that is not an account or group record.
async fn erase_personal_data(context: &Context<'_>) -> core::result::Result<(), Removal> {
    // The root home stays, so it is emptied first, then kept.
    remove_entries(context, users::ROOT_HOME, &mut Vec::new(), |_| true).await?;
    let mut kept = alloc::vec![String::from(users::ROOT_HOME)];
    remove_entries(context, HOMES_PATH, &mut kept, |_| true).await?;
    for path in PERSONAL_DATA_PATHS {
        remove_entries(context, path.as_str(), &mut Vec::new(), |_| true).await?;
    }
    remove_file(context, WIFI_CONFIGURATION_PATH).await?;
    remove_file(context, WIFI_TEMPORARY_PATH).await?;
    remove_file(context, WIFI_TRANSFER_PATH).await?;
    remove_file(context, DEVICE_TRANSFER_MARKER_PATH).await?;
    remove_entries(
        context,
        SYSTEM_CONFIGURATION_PATH,
        &mut Vec::new(),
        belongs_to_the_owner,
    )
    .await?;
    // Interrupted record writes leave temporary files with password hashes.
    // The directories of `/system/accounts` stay.
    let mut kept = alloc::vec![
        String::from(USERS_FOLDER_PATH),
        String::from(GROUP_FOLDER_PATH),
        String::from(SEED_PENDING_PATH),
    ];
    remove_entries(context, ACCOUNTS_PATH, &mut kept, |_| true).await?;
    // The marker needs this directory. A file in its place is removed now.
    virtual_file_system::hierarchy::ignore_already_exists_error(
        context
            .virtual_file_system
            .create_directory(context.task, &ACCOUNTS_PATH)
            .await,
    )
    .map_err(Removal::Remove)
}

/// Wait up to `window` for [`REQUEST_LINE`] on the console `input`.
///
/// Returns `true` when the line arrived in time. A console that cannot be
/// opened or read, or that reaches the end of its input, returns `false`, so
/// the boot continues.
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
                    Ok(true) => {}
                    Ok(false) | Err(_) => return false,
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
/// open until the person continues the boot, an operation completes or the
/// console reaches the end of its input. The end of input continues the boot.
/// A line without an end of line is not a choice or a confirmation.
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
             \x20 2  Factory reset: erase accounts, user data and Wi-Fi. Keep mounted media.\n\
             \x20 3  Continue the boot.\n\
             Choice: ",
        )
        .await?;
        if !read_line(input, &mut line)
            .await
            .map_err(Error::FailedToReadUserFile)?
        {
            return Ok(Choice::Continue);
        }
        let choice = match line.as_str() {
            "1" => Choice::AccountsReset,
            "2" => Choice::FactoryReset,
            "3" => return Ok(Choice::Continue),
            _ => continue,
        };
        write(output, "Type yes to confirm: ").await?;
        if !read_line(input, &mut line)
            .await
            .map_err(Error::FailedToReadUserFile)?
        {
            return Ok(Choice::Continue);
        }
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
        // Input that is always ready must not stop the boot window.
        embassy_futures::yield_now().await;
    }
}

fn require_root(context: &Context<'_>) -> Result<()> {
    let result = context.task_manager.require_root(context.task);
    result.map_err(|error| Error::FailedToWriteUserFile(error.into()))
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

/// Remove one file. An absent file is not an error. A path below a file is
/// absent too.
async fn remove_file(context: &Context<'_>, path: &str) -> core::result::Result<(), Removal> {
    match context
        .virtual_file_system
        .remove(context.task, Path::from_str(path))
        .await
    {
        Ok(()) | Err(ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(()),
        Err(error) => Err(Removal::Remove(error)),
    }
}

/// Remove the entries of `root` whose name is `wanted`, with their content, and
/// keep `root`. Returns the number of removed entries. Remove `root` when it is
/// not a directory: the walk needs a directory, and a file can hold personal
/// data.
///
/// The paths in `kept` stay with their content. A mounted file system is not
/// entered. The walk adds to `kept` each mount point and each directory that
/// still holds a kept entry. Symbolic links are removed, never followed. The
/// walk keeps one path per directory level, so its memory use follows the
/// depth, not the entry count.
async fn remove_entries(
    context: &Context<'_>,
    root: &str,
    kept: &mut Vec<String>,
    wanted: fn(&str) -> bool,
) -> core::result::Result<usize, Removal> {
    let virtual_file_system = context.virtual_file_system;
    match virtual_file_system
        .get_link_statistics(&Path::from_str(root))
        .await
    {
        Ok(statistics) if statistics.kind == Kind::Directory => {}
        Ok(_) => {
            remove_file(context, root).await?;
            return Ok(1);
        }
        Err(ErrorKind::NotFound | ErrorKind::NotADirectory) => return Ok(0),
        Err(error) => return Err(Removal::Read(error)),
    }
    if is_mounted(context, root).await {
        return Ok(0);
    }
    let mut removed = 0;
    let mut stack: Vec<String> = alloc::vec![String::from(root)];
    while let Some(directory) = stack.last() {
        // The condition is for the entries of `root`, not for those below them.
        let wanted = if stack.len() == 1 {
            wanted
        } else {
            |_: &str| true
        };
        let path = match first_entry(context, directory, kept, wanted).await? {
            Some((name, Kind::Directory)) => {
                let path = join(directory, &name);
                if is_mounted(context, &path).await {
                    kept.push(path);
                } else {
                    stack.push(path);
                }
                continue;
            }
            Some((name, _)) => join(directory, &name),
            None => {
                let Some(directory) = stack.pop() else {
                    break;
                };
                if stack.is_empty() {
                    break;
                }
                if kept
                    .iter()
                    .any(|path| name_below(path, &directory).is_some())
                {
                    kept.push(directory);
                    continue;
                }
                directory
            }
        };
        virtual_file_system
            .remove(context.task, Path::from_str(&path))
            .await
            .map_err(Removal::Remove)?;
        removed += 1;
    }
    Ok(removed)
}

async fn is_mounted(context: &Context<'_>, path: &str) -> bool {
    let mounted = context
        .virtual_file_system
        .is_mount_point(Path::from_str(path))
        .await;
    if mounted {
        log::warning!("Kept a mounted file system");
    }
    mounted
}

/// The part of `path` below `directory`.
fn name_below<'a>(path: &'a str, directory: &str) -> Option<&'a str> {
    path.strip_prefix(directory)?.strip_prefix('/')
}

/// The first entry of `directory` other than `.`, `..` and the kept paths.
async fn first_entry(
    context: &Context<'_>,
    directory: &str,
    kept: &[String],
    wanted: fn(&str) -> bool,
) -> core::result::Result<Option<(String, Kind)>, Removal> {
    let virtual_file_system = context.virtual_file_system;
    let mut handle = match Directory::open(virtual_file_system, context.task, directory).await {
        Ok(handle) => handle,
        Err(ErrorKind::NotFound | ErrorKind::NotADirectory) => return Ok(None),
        Err(error) => return Err(Removal::Read(error)),
    };
    let found = loop {
        match handle.read().await {
            Ok(Some(entry)) => {
                let name = entry.name.as_str();
                if matches!(name, "." | "..")
                    || !wanted(name)
                    || kept
                        .iter()
                        .any(|path| name_below(path, directory) == Some(name))
                {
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
