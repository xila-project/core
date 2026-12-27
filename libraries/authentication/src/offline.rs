//! Account records for a file system image, without a running kernel.
//!
//! A host tool writes these records into an image. Start-up then loads them
//! as it loads the records of [`crate::user::create_first_user`].
//! The Cargo feature `offline_records` gates this module.

use alloc::{string::String, vec::Vec};
use file_system::PathOwned;
use users::{GroupIdentifier, UserIdentifier, names::SUDO_GROUP_NAME};

use crate::{
    Error, Result,
    group::{Group, get_group_file_path},
    hash::{SALT_LENGTH, encode_salt, hash_password},
    user::{User, get_user_file_path, new_user_home},
};

/// The records of one account and of its private group.
pub struct AccountRecords {
    /// Identifier of the account and of its private group.
    pub identifier: UserIdentifier,
    /// Path of the account record.
    pub user_path: PathOwned,
    /// Content of the account record.
    pub user_record: Vec<u8>,
    /// Path of the private group record.
    pub group_path: PathOwned,
    /// Content of the private group record.
    pub group_record: Vec<u8>,
    /// Home directory of the account.
    ///
    /// The image must contain this directory and the account must own it.
    /// Start-up does not create it.
    pub home: String,
}

/// Creates the records of the first account of an image.
///
/// The account and its private group get the first identifier. Call this
/// function for only one account of an image, and only for an image without
/// other account records.
///
/// `salt` must come from a cryptographically secure random source.
///
/// The password derivation blocks the calling thread. Do not call this function
/// in a browser: the derivation yields there, and a blocked thread cannot resume.
///
/// The image must also contain:
///
/// - The [`home`](AccountRecords::home) directory.
/// - For an account with `sudo` set, the `sudo` group or the marker
///   [`SEED_PENDING_PATH`](crate::seed::SEED_PENDING_PATH). Without the group,
///   start-up skips the account.
///
/// The record contains the password hash. Give both records to root, with no
/// access for other users.
///
/// # Errors
///
/// - `InvalidUserName` - The name does not satisfy [`users::names::is_valid_user_name`]
/// - `EmptyPassword` - `password` is empty
/// - `FailedToCreateUser(DuplicateUserName)` - The name belongs to a built-in account
/// - `FailedToAddGroup(DuplicateGroupName)` - The name is `sudo`
pub fn create_account_records(
    user_name: &str,
    password: &str,
    salt: [u8; SALT_LENGTH],
    sudo: bool,
) -> Result<AccountRecords> {
    let home = new_user_home(user_name)?;
    if password.is_empty() {
        return Err(Error::EmptyPassword);
    }
    if user_name == SUDO_GROUP_NAME {
        return Err(Error::FailedToAddGroup(users::Error::DuplicateGroupName));
    }
    // A new manager contains only the built-in accounts.
    if users::Manager::new().get_user_identifier(user_name).is_ok() {
        return Err(Error::FailedToCreateUser(users::Error::DuplicateUserName));
    }

    let identifier = UserIdentifier::MINIMUM;
    let group_identifier = GroupIdentifier::new(identifier.as_u16());
    let salt = encode_salt(&salt);
    let hash = task::block_on(hash_password(password, &salt));
    let mut user = User::new(
        identifier.as_u16(),
        user_name.into(),
        group_identifier.as_u16(),
        home.clone(),
        hash,
        salt,
    );
    user.set_sudo_grant(sudo);
    let group = Group::new_private(group_identifier.as_u16(), user_name.into());

    Ok(AccountRecords {
        identifier,
        user_path: get_user_file_path(user_name)?,
        user_record: miniserde::json::to_string(&user).into_bytes(),
        group_path: get_group_file_path(user_name)?,
        group_record: miniserde::json::to_string(&group).into_bytes(),
        home,
    })
}
