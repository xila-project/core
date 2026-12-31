//! Account record for a file system image, without a running kernel.
//!
//! A host tool writes this record into an image. Start-up then loads it
//! as it loads the record of [`crate::user::create_first_user`].
//! The Cargo feature `offline_records` gates this module.

use alloc::{string::String, vec::Vec};
use file_system::PathOwned;
use users::UserIdentifier;

use crate::{
    Error, Result,
    hash::{NewPassword, SALT_LENGTH, encode_salt, hash_password},
    user::{User, get_user_file_path, new_user_home},
};

/// The record of one account.
pub struct AccountRecord {
    /// Identifier of the account and of its private group.
    pub identifier: UserIdentifier,
    /// Path of the account record.
    pub path: PathOwned,
    /// Content of the account record.
    pub record: Vec<u8>,
    /// Home directory of the account.
    ///
    /// The first session creates it. An image that contains it must give it to
    /// the account.
    pub home: String,
}

/// Creates the record of the first account of an image.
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
/// The record contains the password hash. Give it to root, with no access for
/// other users.
///
/// # Errors
///
/// - `InvalidUserName` - The name does not satisfy [`users::names::is_valid_user_name`]
/// - `EmptyPassword` - `password` is empty
/// - `Users(DuplicateUserName)` - The name belongs to a built-in account
/// - `Users(DuplicateGroupName)` - The name is `sudo`
pub fn create_account_record(
    user_name: &str,
    password: &str,
    salt: [u8; SALT_LENGTH],
    sudo: bool,
) -> Result<AccountRecord> {
    let home = new_user_home(user_name)?;
    if password.is_empty() {
        return Err(Error::EmptyPassword);
    }
    let identifier = UserIdentifier::MINIMUM;
    // A new manager contains only the built-in accounts and groups.
    users::Manager::new()
        .check_new_user(identifier, user_name)
        .map_err(Error::Users)?;
    let salt = encode_salt(&salt);
    let hash = task::block_on(hash_password(password, &salt));
    let password = NewPassword { salt, hash };
    let user = User::new(identifier, user_name, &home, password, sudo);

    Ok(AccountRecord {
        identifier,
        path: get_user_file_path(identifier).into(),
        record: miniserde::json::to_string(&user).into_bytes(),
        home,
    })
}
