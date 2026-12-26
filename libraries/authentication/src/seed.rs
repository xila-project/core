//! First installation of a device: the `sudo` group for the first account.
use crate::{
    ACCOUNT_MUTATIONS, Context, Error, GROUP_FOLDER_PATH, Result, USERS_FOLDER_PATH, holds_account,
    load_groups, load_users,
};
/// Marker for an explicitly provisioned reference image. Not application metadata.
pub const SEED_PENDING_PATH: &str = "/system/accounts/.seed-pending";
/// Exact bytes that authorize seed installation, including the final newline.
pub const SEED_PENDING_CONTENT: &[u8] = b"xila-seed-v1\n";
use alloc::vec::Vec;
use file_system::{AccessFlags, Path};
use users::names::{SUDO_GROUP_IDENTIFIER, SUDO_GROUP_NAME};
use virtual_file_system::File;

/// Load saved users and finish a pending seed installation. The installation is
/// pending when the seed marker is present, or when the storage holds no trace
/// of an account (decision record 0445): no account record, no group record and
/// no home other than the home of root and the homes of services. A power cut at
/// the first start thus cannot leave a device without the `sudo` group.
///
/// The seed creates the `sudo` group. It does not create an account.
/// If the existing `sudo` group record is too large, cannot be parsed or has
/// another name or identifier, load the other records and leave the seed marker
/// for a later boot. An account with a `sudo` grant makes the load write the
/// `sudo` record again.
///
/// A marker with another content counts as no marker: log a warning and apply the
/// rule about the traces. A power cut can leave an incomplete marker. An error
/// that reads the marker or one of the directories is returned.
pub async fn initialize_seeded(context: &Context<'_>) -> Result<()> {
    let _mutation = ACCOUNT_MUTATIONS.lock().await;
    let vfs = context.virtual_file_system;
    let task = context.task;
    let marked = match File::open(vfs, task, SEED_PENDING_PATH, AccessFlags::Read.into()).await {
        Ok(mut file) => {
            let mut data = [0; 32];
            let mut length = 0;
            // A longer file fills `data`, so it is not equal to the content.
            while length < data.len() {
                let read = file
                    .read(&mut data[length..])
                    .await
                    .map_err(Error::FailedToReadUserFile)?;
                if read == 0 {
                    break;
                }
                length += read;
            }
            file.close(vfs).await.map_err(Error::FailedToCloseFile)?;
            // An error would stop the boot.
            let valid = &data[..length] == SEED_PENDING_CONTENT;
            if !valid {
                log::warning!("Ignored a seed marker with a wrong content");
            }
            valid
        }
        Err(io_error::Kind::NotFound) => false,
        Err(error) => return Err(Error::FailedToReadUserFile(error)),
    };
    let mut pending = true;
    if !marked {
        // LittleFS can lose the last changes of a directory after a flash fault,
        // without an error. These directories have separate metadata, so one such
        // fault does not make a device with accounts look new.
        for path in [USERS_FOLDER_PATH, GROUP_FOLDER_PATH, Path::USERS.as_str()] {
            if holds_account(context, path).await? {
                pending = false;
                break;
            }
        }
    }
    let mut buffer = Vec::new();
    load_groups(context, &mut buffer).await?;
    let seeded = pending && seed_sudo_group(context, &mut buffer).await?;
    load_users(context, &mut buffer).await?;
    if seeded {
        match vfs.remove(task, &SEED_PENDING_PATH).await {
            Ok(()) | Err(io_error::Kind::NotFound) => {}
            Err(error) => return Err(Error::FailedToWriteUserFile(error)),
        }
    }
    Ok(())
}

async fn seed_sudo_group(context: &Context<'_>, buffer: &mut Vec<u8>) -> Result<bool> {
    let group_id = SUDO_GROUP_IDENTIFIER;
    let group_path = crate::group::get_group_file_path(SUDO_GROUP_NAME)?;
    if exists(context, group_path.as_str()).await? {
        let group = match crate::group::read_group_file(context, buffer, SUDO_GROUP_NAME).await {
            Ok(group) => group,
            Err(
                error @ (Error::FailedToReadGroupFile(io_error::Kind::FileTooLarge)
                | Error::FailedToParseGroupFile(_)),
            ) => {
                log::warning!("Seed installation remains pending: {error}");
                return Ok(false);
            }
            Err(error) => return Err(error),
        };
        if group.get_identifier() != group_id || group.get_name() != SUDO_GROUP_NAME {
            log::warning!("Seed installation remains pending: the sudo record has a conflict");
            return Ok(false);
        }
    } else {
        create_sudo_group(context).await?;
    }
    Ok(true)
}

/// Register the `sudo` group and write its record. The record holds no member:
/// each account record stores its own grant.
///
/// The group stays registered when the write fails.
pub(crate) async fn create_sudo_group(context: &Context<'_>) -> Result<()> {
    let group_id = SUDO_GROUP_IDENTIFIER;
    context
        .users_manager
        .add_group(group_id, SUDO_GROUP_NAME, &[])
        .map_err(Error::FailedToAddGroup)?;
    let group = crate::group::Group::new(group_id.as_u16(), SUDO_GROUP_NAME.into(), Vec::new());
    let path = crate::group::get_group_file_path(SUDO_GROUP_NAME)?;
    crate::atomic_write(
        context,
        "/system/accounts/.seed-group.tmp",
        path.as_str(),
        miniserde::json::to_string(&group).as_bytes(),
    )
    .await
}

async fn exists(context: &Context<'_>, path: &str) -> Result<bool> {
    match context.virtual_file_system.get_statistics(&path).await {
        Ok(_) => Ok(true),
        Err(io_error::Kind::NotFound) => Ok(false),
        Err(error) => Err(Error::FailedToReadUserFile(error)),
    }
}
