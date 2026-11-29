//! First-install account setup for explicitly marked reference images.
use crate::{ACCOUNT_MUTATIONS, Context, Error, Result, load_account_records};
/// Marker for an explicitly provisioned reference image. Not application metadata.
pub const SEED_PENDING_PATH: &str = "/system/accounts/.seed-pending";
/// Exact bytes that authorize seed installation, including the final newline.
pub const SEED_PENDING_CONTENT: &[u8] = b"xila-seed-v1\n";
use alloc::{string::String, vec::Vec};
use file_system::AccessFlags;
use users::{GroupIdentifier, UserIdentifier, names::ADMINISTRATOR_GROUP_NAME};
use virtual_file_system::File;

/// Load saved users and finish an explicitly pending seed installation.
/// An unmarked disk never authorizes account creation or password replacement.
///
/// The seed creates the `administrator` account without a password
/// ([`crate::user::User::has_no_password`]). No session can start for it
/// until the first login sets a password with
/// [`crate::user::set_first_password`].
pub async fn initialize_seeded(context: &Context<'_>) -> Result<()> {
    let _mutation = ACCOUNT_MUTATIONS.lock().await;
    let vfs = context.virtual_file_system;
    let task = context.task;
    let pending = match File::open(vfs, task, SEED_PENDING_PATH, AccessFlags::Read.into()).await {
        Ok(mut file) => {
            let mut data = [0; 32];
            let mut length = 0;
            loop {
                if length == data.len() {
                    return Err(invalid());
                }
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
            if &data[..length] != SEED_PENDING_CONTENT {
                return Err(invalid());
            }
            true
        }
        Err(io_error::Kind::NotFound) => false,
        Err(error) => return Err(Error::FailedToReadUserFile(error)),
    };
    load_account_records(context).await?;
    if !pending {
        return Ok(());
    }

    let group_id = GroupIdentifier::new(1000);
    let user_id = UserIdentifier::new(1000);
    let mut buffer = Vec::new();
    if exists(context, "/system/accounts/groups/administrator").await? {
        let group =
            crate::group::read_group_file(context, &mut buffer, ADMINISTRATOR_GROUP_NAME).await?;
        if group.get_identifier() != group_id || group.get_name() != ADMINISTRATOR_GROUP_NAME {
            return Err(invalid());
        }
    } else {
        if context.users_manager.get_group_name(group_id).await.is_ok() {
            return Err(invalid());
        }
        let group = crate::group::Group::new(1000, ADMINISTRATOR_GROUP_NAME.into(), Vec::new());
        crate::atomic_write(
            context,
            "/system/accounts/.seed-group.tmp",
            "/system/accounts/groups/administrator",
            miniserde::json::to_string(&group).as_bytes(),
        )
        .await?;
        context
            .users_manager
            .add_group(group_id, ADMINISTRATOR_GROUP_NAME, &[])
            .await
            .map_err(Error::FailedToAddGroup)?;
    }
    let user_exists = exists(context, "/system/accounts/users/administrator").await?;
    let user = if user_exists {
        let user = crate::user::read_user_file(context, &mut buffer, "administrator").await?;
        if user.get_identifier() != user_id
            || user.get_primary_group() != group_id
            || context
                .users_manager
                .get_user_identifier("administrator")
                .await
                != Ok(user_id)
        {
            return Err(invalid());
        }
        user
    } else {
        if context.users_manager.get_user_name(user_id).await.is_ok() {
            return Err(invalid());
        }
        let home = crate::user::new_user_home("administrator")?;
        if context.users_manager.is_user_home(&home).await {
            return Err(Error::UserHomeAlreadyUsed);
        }
        // No password: login refuses the account until the first login sets
        // one with `set_first_password`.
        crate::user::User::new(
            1000,
            "administrator".into(),
            1000,
            home,
            String::new(),
            String::new(),
        )
    };
    crate::user::provision_user_home(context, &user).await?;
    if !user_exists {
        crate::atomic_write(
            context,
            "/system/accounts/.seed-user.tmp",
            "/system/accounts/users/administrator",
            miniserde::json::to_string(&user).as_bytes(),
        )
        .await?;
        context
            .users_manager
            .add_user(user_id, "administrator", group_id, user.get_home())
            .await
            .map_err(Error::FailedToAddUser)?;
    }
    vfs.remove(task, &SEED_PENDING_PATH)
        .await
        .map_err(Error::FailedToWriteUserFile)?;
    Ok(())
}

pub(crate) fn invalid() -> Error {
    Error::FailedToReadUserFile(io_error::Kind::CorruptData)
}
async fn exists(context: &Context<'_>, path: &str) -> Result<bool> {
    match context.virtual_file_system.get_statistics(&path).await {
        Ok(_) => Ok(true),
        Err(io_error::Kind::NotFound) => Ok(false),
        Err(error) => Err(Error::FailedToReadUserFile(error)),
    }
}
