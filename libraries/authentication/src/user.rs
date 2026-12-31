//! User management functionality for the Authentication module.
//!
//! This module provides user account management including:
//! - User creation and authentication
//! - Password management with secure hashing
//! - User profile management (name, primary group, recorded home)
//! - File-based persistent storage of user data
//!
//! Each account is a JSON record in `/system/accounts/users/`, in a file
//! named after the identifier. See the crate documentation for home
//! directories and renaming.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
use file_system::{Kind, Path};
use miniserde::{Deserialize, Serialize};
use shared::future::{SingleCopy, single_copy};
use users::{GroupIdentifier, UserIdentifier, UserIdentifierInner};
use virtual_file_system::{Directory, SaveMode, hierarchy::ignore_already_exists_error};

use crate::{
    Context, Error, Result, USERS_FOLDER_PATH,
    hash::{NewPassword, hash_new_password, password_matches},
    is_record, lock_accounts, parse_record, read_names, read_record, remove_if_exists, save_record,
    seed::{SEED_PENDING_PATH, permits_first_account},
    stop_changes,
};

/// Version written to every account record. If an older or a newer firmware then cannot
/// read the record, also increase `xila_version::STORAGE_FORMAT`.
pub const USER_RECORD_VERSION: u8 = 2;

/// Reserved account hash for an identity that cannot log in.
pub const LOGIN_DISABLED_HASH: &str = "!";

/// What a started removal does with the home of the account.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub(crate) enum Removal {
    /// The home is removed.
    #[serde(rename = "removing_with_home")]
    WithHome,
    /// The home stays and goes to root.
    #[serde(rename = "removing_keeping_home")]
    KeepingHome,
}

/// One account, as its record stores it.
///
/// The private group of the account has the same identifier and the same name,
/// so the record does not repeat them.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct User {
    /// Account record format, always [`USER_RECORD_VERSION`] once loaded
    version: u8,
    /// Unique identifier for the user
    identifier: UserIdentifierInner,
    /// Human-readable username
    name: String,
    /// Whether this account record grants supplementary sudo membership.
    sudo: Option<bool>,
    /// Home directory recorded when the account was created
    home: String,
    /// Salted password hash, an empty string, or [`LOGIN_DISABLED_HASH`].
    hash: String,
    /// Random salt used for password hashing
    salt: String,
    /// Set when the removal of the account started. The record then disables
    /// the login, and it reserves the identifier until the removal ends.
    state: Option<Removal>,
}

impl User {
    /// A new account. Its private group has the same name and identifier.
    pub(crate) fn new(
        identifier: UserIdentifier,
        name: &str,
        home: &str,
        password: NewPassword,
        sudo: bool,
    ) -> Self {
        Self {
            version: USER_RECORD_VERSION,
            identifier: identifier.as_u16(),
            name: name.to_string(),
            sudo: Some(sudo),
            home: home.to_string(),
            hash: password.hash,
            salt: password.salt,
            state: None,
        }
    }

    /// Returns the user's unique identifier.
    pub fn get_identifier(&self) -> UserIdentifier {
        UserIdentifier::new(self.identifier)
    }

    /// Returns the identifier of the private group, the primary group of the account.
    pub fn get_primary_group(&self) -> GroupIdentifier {
        GroupIdentifier::new(self.identifier)
    }

    /// Returns the user's name as a string slice.
    pub fn get_name(&self) -> &str {
        &self.name
    }

    /// Returns the home directory recorded in the account.
    pub fn get_home(&self) -> &str {
        &self.home
    }

    /// Set whether the account record grants supplementary `sudo` membership.
    #[cfg(feature = "user_management")]
    pub(crate) fn set_sudo_grant(&mut self, sudo: bool) {
        self.sudo = Some(sudo);
    }

    /// Disable the login and discard the password.
    #[cfg(feature = "user_management")]
    pub(crate) fn disable_login(&mut self) {
        self.hash = LOGIN_DISABLED_HASH.into();
        self.salt = String::new();
    }

    /// Start the removal of the account: no login and no `sudo` grant.
    #[cfg(feature = "user_management")]
    pub(crate) fn start_removal(&mut self, removal: Removal) {
        self.disable_login();
        self.sudo = None;
        self.state = Some(removal);
    }

    /// The removal that started for this account.
    #[cfg(feature = "user_management")]
    pub(crate) fn get_removal(&self) -> Option<Removal> {
        self.state
    }

    /// Register the account, its private group and its `sudo` membership.
    pub(crate) fn register(&self, manager: &users::Manager) -> users::Result<()> {
        manager.register_user(
            self.get_identifier(),
            self.get_name(),
            self.get_home(),
            self.is_login_disabled(),
            self.sudo == Some(true),
        )
    }

    /// Returns the user's password hash as a string slice.
    pub fn get_hash(&self) -> &str {
        &self.hash
    }

    /// Returns the user's salt as a string slice.
    pub fn get_salt(&self) -> &str {
        &self.salt
    }

    /// Returns `true` when the record has no password: its hash is empty.
    ///
    /// Older seeds created an account with an empty hash. No password matches
    /// an empty hash, so [`authenticate_user`] refuses the account until
    /// [`set_first_password`] gives it one.
    pub fn has_no_password(&self) -> bool {
        self.hash.is_empty()
    }

    /// Return whether the account record disables login.
    pub fn is_login_disabled(&self) -> bool {
        self.hash == LOGIN_DISABLED_HASH
    }
}

/// Home recorded for a new account: `/users/<user name>`.
///
/// Returns [`Error::InvalidUserName`] unless `user_name` satisfies
/// [`users::names::is_valid_user_name`].
pub fn new_user_home(user_name: &str) -> Result<String> {
    if !users::names::is_valid_user_name(user_name) {
        return Err(Error::InvalidUserName);
    }
    Ok(format!("{}/{user_name}", Path::USERS.as_str()))
}

/// Parse an account record.
pub(crate) fn parse_user_record(buffer: &[u8]) -> Result<User> {
    let user: User = parse_record(buffer)?;
    if user.version != USER_RECORD_VERSION {
        return Err(Error::UnsupportedUserRecordVersion);
    }
    if !crate::is_record_name(&user.name) {
        return Err(Error::InvalidRecord);
    }
    if !users::is_valid_user_home(&user.home) {
        return Err(Error::InvalidUserHome);
    }
    Ok(user)
}

/// Path of the record of an account.
pub fn get_user_file_path(identifier: UserIdentifier) -> String {
    format!("{USERS_FOLDER_PATH}/{}.json", identifier.as_u16())
}

/// The identifier in the name of a record file.
pub(crate) fn parse_record_name(name: &str) -> Option<UserIdentifier> {
    let identifier = name.strip_suffix(".json")?.parse().ok()?;
    Some(UserIdentifier::new(identifier))
}

/// Read the record of an account that accepts logins.
///
/// Only a registered account can grant access to its identifier.
async fn read_login(context: &Context<'_>, identifier: UserIdentifier) -> Result<User> {
    let user = read_user(context, &mut Vec::new(), identifier).await?;
    check_login(context, &user)?;
    Ok(user)
}

fn check_login(context: &Context<'_>, user: &User) -> Result<()> {
    let identifier = user.get_identifier();
    // The built-in root identity has no account record.
    if identifier == UserIdentifier::ROOT
        || context.users_manager.get_user_identifier(user.get_name()) != Ok(identifier)
    {
        return Err(Error::Users(users::Error::InvalidUserIdentifier));
    }
    if user.is_login_disabled() {
        return Err(Error::LoginDisabled);
    }
    Ok(())
}

/// Authenticates a user with their username and password.
///
/// This function reads the user's file from the filesystem, compares the
/// provided password hash with the stored hash, and returns the user's
/// identifier if authentication succeeds.
///
/// # Errors
///
/// - `Users` - No registered account has this name, or its record does not
///   match it
/// - `FileSystem` - The account record cannot be read
/// - `InvalidRecord` - The account record is damaged
/// - `InvalidPassword` - Password doesn't match stored hash
/// - `LoginDisabled` - The account does not permit logins
/// - `PasswordNotSet` - The account has no password. The caller must ask for
///   a new password and call [`set_first_password`].
#[inline(never)]
pub fn authenticate_user(
    context: &Context<'_>,
    user_name: &str,
    password: &str,
) -> SingleCopy<impl Future<Output = Result<UserIdentifier>>> {
    single_copy(authenticate_user_body(context, user_name, password))
}

async fn authenticate_user_body(
    context: &Context<'_>,
    user_name: &str,
    password: &str,
) -> Result<UserIdentifier> {
    let identifier = context.users_manager.get_user_identifier(user_name)?;
    let user = read_login(context, identifier).await?;
    verify_password(&user, password).await?;

    // Other tasks run during the derivation, and this function does not hold
    // ACCOUNT_MUTATIONS. Refuse an account that one of them deleted, renamed or
    // disabled. Only `user_management` can delete or disable an account.
    #[cfg(feature = "user_management")]
    {
        check_login(context, &user)?;
        if context.users_manager.is_login_disabled(identifier) != Ok(false) {
            return Err(Error::LoginDisabled);
        }
    }
    Ok(identifier)
}

async fn verify_password(user: &User, password: &str) -> Result<()> {
    // A seeded account has no password: no input can match it.
    if user.has_no_password() {
        return Err(Error::PasswordNotSet);
    }

    if password.is_empty() || !password_matches(password, user.get_salt(), user.get_hash()).await {
        return Err(Error::InvalidPassword);
    }
    Ok(())
}

/// Save the record of `user` with a new password. It also enables the login.
/// The caller holds ACCOUNT_MUTATIONS.
#[inline(never)]
pub(crate) fn save_new_password(
    context: &Context<'_>,
    user: User,
    password: &str,
) -> SingleCopy<impl Future<Output = Result<()>>> {
    single_copy(save_new_password_body(context, user, password))
}

async fn save_new_password_body(
    context: &Context<'_>,
    mut user: User,
    password: &str,
) -> Result<()> {
    let new = hash_new_password(context.virtual_file_system, context.task, password).await?;
    user.hash = new.hash;
    user.salt = new.salt;
    save_user(context, &user, SaveMode::Replace).await
}

/// Save the record of `user` in one step. The caller holds ACCOUNT_MUTATIONS.
pub(crate) async fn save_user(context: &Context<'_>, user: &User, mode: SaveMode) -> Result<()> {
    let path = get_user_file_path(user.get_identifier());
    let contents = miniserde::json::to_string(user);
    save_record(context, Path::from_str(&path), contents.as_bytes(), mode).await?;
    Ok(())
}

/// Sets the first password of an account that has no password, and returns
/// the account identifier so that the caller can start the session.
///
/// An account has no password when its record has an empty `hash`.
/// [`authenticate_user`] returns [`Error::PasswordNotSet`] for such an account.
///
/// # Errors
///
/// - `EmptyPassword` - `new_password` is empty
/// - `Users` - The record does not match a registered account
/// - `LoginDisabled` - The account does not permit logins
/// - `PasswordAlreadySet` - The account has a password: use
///   [`authenticate_user`] and [`change_user_password`] instead
/// - File system errors (reading, writing user file)
/// - Salt generation failures
/// - JSON parsing errors
#[inline(never)]
pub fn set_first_password(
    context: &Context<'_>,
    user_name: &str,
    new_password: &str,
) -> SingleCopy<impl Future<Output = Result<UserIdentifier>>> {
    single_copy(set_first_password_body(context, user_name, new_password))
}

async fn set_first_password_body(
    context: &Context<'_>,
    user_name: &str,
    new_password: &str,
) -> Result<UserIdentifier> {
    if new_password.is_empty() {
        return Err(Error::EmptyPassword);
    }
    let _mutation = lock_accounts(context).await?;
    let identifier = context.users_manager.get_user_identifier(user_name)?;
    let user = read_login(context, identifier).await?;

    // Checked while ACCOUNT_MUTATIONS is held, so two first logins cannot
    // both set a password.
    if !user.has_no_password() {
        return Err(Error::PasswordAlreadySet);
    }
    save_new_password(context, user, new_password).await?;
    Ok(identifier)
}

/// Creates a new user account with the specified parameters.
///
/// The primary group has the same name and identifier as the account.
/// The function saves the record, then creates the home at
/// `/users/<user_name>`. When this home exists, the account gets the
/// identifier of its owner, if that identifier is free. An account thus gets
/// its files back after `recovery::reset_accounts`.
///
/// # Errors
///
/// - `InvalidUserName` - The name does not satisfy [`users::names::is_valid_user_name`]
/// - `EmptyPassword` - `password` is empty
/// - `UserHomeAlreadyUsed` - Another account records that home (for example a
///   renamed account that kept it), or it exists and is not a directory that
///   the new account can own
/// - `Users` - The name or the identifier is in use or reserved, or no
///   identifier is free
/// - `FileSystem` - The record or the home cannot be saved, or the random
///   device failed. No account is created.
pub async fn create_user(
    context: &Context<'_>,
    user_name: &str,
    password: &str,
    user_identifier: Option<UserIdentifier>,
) -> Result<UserIdentifier> {
    let _mutation = lock_accounts(context).await?;
    create_user_locked(context, user_name, password, user_identifier, false).await
}

/// Creates the first account with a private primary group and adds it to `sudo`.
///
/// This operation checks and creates the account while holding the account
/// mutation lock, so concurrent first-login requests cannot create two
/// accounts.
///
/// # Errors
///
/// - `AccountAlreadyExists` - An account record exists
/// - `EarlierAccountFound` - No account record exists, but the storage holds
///   files of an account and no seed marker
/// - The errors of [`create_user`]
#[inline(never)]
pub fn create_first_user(
    context: &Context<'_>,
    user_name: &str,
    password: &str,
) -> SingleCopy<impl Future<Output = Result<UserIdentifier>>> {
    single_copy(create_first_user_body(context, user_name, password))
}

async fn create_first_user_body(
    context: &Context<'_>,
    user_name: &str,
    password: &str,
) -> Result<UserIdentifier> {
    new_user_home(user_name)?;
    if password.is_empty() {
        return Err(Error::EmptyPassword);
    }
    let _mutation = lock_accounts(context).await?;
    if context.users_manager.has_persistent_accounts() || crate::has_accounts(context).await? {
        return Err(Error::AccountAlreadyExists);
    }
    if !permits_first_account(context).await? {
        return Err(Error::EarlierAccountFound);
    }
    let identifier = create_user_locked(context, user_name, password, None, true).await?;
    // The next start also removes it, for example after a power cut.
    if let Err(error) = remove_if_exists(context, SEED_PENDING_PATH).await {
        log::warning!("Failed to remove the seed marker: {error}");
    }
    Ok(identifier)
}

pub(crate) async fn create_user_locked(
    context: &Context<'_>,
    user_name: &str,
    password: &str,
    user_identifier: Option<UserIdentifier>,
    sudo: bool,
) -> Result<UserIdentifier> {
    let virtual_file_system = context.virtual_file_system;
    let task = context.task;
    let users_manager = context.users_manager;

    let home = new_user_home(user_name)?;
    if password.is_empty() {
        return Err(Error::EmptyPassword);
    }
    // - Never hand an existing home to a different account.
    if users_manager.is_user_home(&home) {
        return Err(Error::UserHomeAlreadyUsed);
    }
    let home_path = Path::from_str(&home);
    let owner = match virtual_file_system
        .get_link_statistics_for_task(task, &home_path)
        .await
    {
        Ok(statistics) if statistics.kind == Kind::Directory => Some(statistics.user),
        Ok(_) => return Err(Error::UserHomeAlreadyUsed),
        // An older version could leave a home without attributes.
        Err(io_error::Kind::NotFound | io_error::Kind::MissingAttribute) => None,
        Err(error) => return Err(error.into()),
    };
    let reserved = reserved_identifiers(context).await?;
    let identifier = match user_identifier.or(owner) {
        Some(identifier) => identifier,
        None => users_manager.get_new_private_user_identifier(&reserved)?,
    };
    let check = users_manager.check_new_user(identifier, user_name);
    if owner.is_some_and(|owner| {
        owner != identifier || check == Err(users::Error::DuplicateUserIdentifier)
    }) {
        return Err(Error::UserHomeAlreadyUsed);
    }
    check?;
    if owner.is_none() && reserved.contains(&identifier) {
        return Err(Error::Users(users::Error::DuplicateUserIdentifier));
    }

    let password = hash_new_password(virtual_file_system, task, password).await?;
    let user = User::new(identifier, user_name, &home, password, sudo);
    ignore_already_exists_error(
        Directory::create(virtual_file_system, task, USERS_FOLDER_PATH).await,
    )?;

    // - The record of a skipped account keeps its identifier.
    save_user(context, &user, SaveMode::CreateNew)
        .await
        .map_err(|error| match error {
            Error::FileSystem(io_error::Kind::AlreadyExists) => {
                Error::Users(users::Error::DuplicateUserIdentifier)
            }
            error => error,
        })?;
    // The account exists now. After a power cut, its first session creates the home.
    if let Err(error) = virtual_file_system
        .recover_user_home(task, home_path, identifier, user.get_primary_group())
        .await
    {
        let path = get_user_file_path(identifier);
        if remove_if_exists(context, &path).await.is_err() {
            stop_changes(context);
        }
        return Err(error.into());
    }
    user.register(users_manager)?;
    Ok(identifier)
}

/// The identifiers of the account records and of the owners in `/users`.
///
/// An account that is not registered can come back with its files: its record
/// does not load, or a reset removed the record. No other account and no group
/// gets its identifier.
pub(crate) async fn reserved_identifiers(context: &Context<'_>) -> Result<Vec<UserIdentifier>> {
    let records = read_names(context, USERS_FOLDER_PATH, is_record).await?;
    let mut identifiers: Vec<_> = records
        .iter()
        .filter_map(|name| parse_record_name(name))
        .collect();
    for name in read_names(context, Path::USERS.as_str(), |_| true).await? {
        let path = format!("{}/{name}", Path::USERS.as_str());
        match context
            .virtual_file_system
            .get_link_statistics_for_task(context.task, &path.as_str())
            .await
        {
            Ok(statistics) => identifiers.push(statistics.user),
            // An entry without attributes has no owner.
            Err(io_error::Kind::MissingAttribute) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(identifiers)
}

/// Changes a user's password by generating a new salt and hash.
///
/// # Errors
///
/// - `Users` - The record does not match a registered account
/// - `LoginDisabled` - The account does not permit password changes
/// - `EmptyPassword` - `new_password` is empty
/// - File system errors (opening, reading, writing user file)
/// - Salt generation failures
/// - JSON parsing errors
pub async fn change_user_password(
    context: &Context<'_>,
    user_name: &str,
    new_password: &str,
) -> Result<()> {
    if new_password.is_empty() {
        return Err(Error::EmptyPassword);
    }
    let _mutation = lock_accounts(context).await?;
    let identifier = context.users_manager.get_user_identifier(user_name)?;
    let user = read_login(context, identifier).await?;
    save_new_password(context, user, new_password).await
}

/// Checks the current password of an account and sets a new password under
/// one account mutation lock.
///
/// The identifier selects the account, so a rename cannot redirect the change
/// to another account.
///
/// This function does not limit repeated attempts. Callers must limit the
/// attempts, as `xila-shell-authentication` does.
///
/// # Errors
///
/// - `EmptyPassword` - `new_password` is empty
/// - `Users` - `user_identifier` is not registered, or does not match the
///   stored record
/// - `LoginDisabled` - The account does not permit password changes
/// - `PasswordNotSet` - The account has no password
/// - `InvalidPassword` - `current_password` is empty or does not match
/// - File system errors (opening, reading, writing user file)
/// - Salt generation failures
/// - JSON parsing errors
pub async fn verify_and_change_user_password(
    context: &Context<'_>,
    user_identifier: UserIdentifier,
    current_password: &str,
    new_password: &str,
) -> Result<()> {
    if new_password.is_empty() {
        return Err(Error::EmptyPassword);
    }
    let _mutation = lock_accounts(context).await?;

    let user = read_login(context, user_identifier).await?;
    verify_password(&user, current_password).await?;
    save_new_password(context, user, new_password).await
}

/// Renames a user account.
///
/// Like Linux `usermod --login` without `--move-home`, renaming keeps the
/// recorded home: `alice` renamed to `alicia` keeps `/users/alice`, and its
/// contents are neither moved nor lost. Because that home stays recorded, the
/// name `alice` cannot be given to a new account: `create_user` refuses it
/// with `UserHomeAlreadyUsed`.
///
/// The private group gets the new name too.
///
/// # Errors
///
/// - `InvalidUserName` - The new name does not satisfy [`users::names::is_valid_user_name`]
/// - `Users` - An account or a group uses the new name, or the account is not
///   registered
/// - File system errors (reading, writing user file)
/// - JSON parsing errors
pub async fn change_user_name(
    context: &Context<'_>,
    current_name: &str,
    new_name: &str,
) -> Result<()> {
    let _mutation = lock_accounts(context).await?;
    change_user_name_locked(context, current_name, new_name).await
}

/// Rename a user while the caller holds the account mutation lock.
pub(crate) async fn change_user_name_locked(
    context: &Context<'_>,
    current_name: &str,
    new_name: &str,
) -> Result<()> {
    if !users::names::is_valid_user_name(new_name) {
        return Err(Error::InvalidUserName);
    }
    if current_name == new_name {
        return Ok(());
    }

    let users_manager = context.users_manager;
    let identifier = users_manager.get_user_identifier(current_name)?;
    let mut user = read_user(context, &mut Vec::new(), identifier).await?;
    users_manager.check_new_name(identifier, new_name)?;
    user.name = new_name.to_string();
    save_user(context, &user, SaveMode::Replace).await?;
    users_manager.rename_user(identifier, new_name)?;
    Ok(())
}

/// Read the record of the registered account `user_name`.
///
/// # Errors
///
/// - `Users` - No registered account has this name
/// - File system errors, including a record larger than the size limit
/// - JSON parsing errors, invalid recorded homes and unsupported versions
pub async fn read_user_file(
    context: &Context<'_>,
    buffer: &mut Vec<u8>,
    user_name: &str,
) -> Result<User> {
    let identifier = context.users_manager.get_user_identifier(user_name)?;
    read_user(context, buffer, identifier).await
}

/// Read the record of an account.
pub(crate) async fn read_user(
    context: &Context<'_>,
    buffer: &mut Vec<u8>,
    identifier: UserIdentifier,
) -> Result<User> {
    let path = get_user_file_path(identifier);
    read_record(context, Path::from_str(&path), buffer).await?;
    let user = parse_user_record(buffer)?;
    // A copy has the identifier of the original.
    if user.get_identifier() != identifier {
        return Err(Error::InvalidRecord);
    }
    Ok(user)
}

#[cfg(test)]
mod tests {
    use core::assert_matches;

    use super::*;

    fn parse(json: &str) -> Result<User> {
        parse_user_record(json.as_bytes())
    }

    #[test]
    fn a_record_keeps_each_field() {
        let password = NewPassword {
            salt: "salt".into(),
            hash: "hash".into(),
        };
        let user = User::new(
            UserIdentifier::new(1000),
            "bob",
            "/users/bob",
            password,
            true,
        );
        let written = miniserde::json::to_string(&user);
        let read = parse(&written).unwrap();
        assert_eq!(miniserde::json::to_string(&read), written);
        assert_eq!((read.get_name(), read.get_home()), ("bob", "/users/bob"));
        assert_eq!((read.get_hash(), read.get_salt()), ("hash", "salt"));
        assert_eq!(read.get_primary_group(), GroupIdentifier::new(1000));
        assert_eq!((read.sudo, read.state), (Some(true), None));
    }

    #[test]
    fn malformed_or_other_records_are_rejected() {
        for (version, name, home, expected) in [
            ("2", "bob", r#","home":"/system""#, Error::InvalidUserHome),
            (
                "2",
                "bob",
                r#","home":"/users/../system""#,
                Error::InvalidUserHome,
            ),
            ("2", "bob", "", Error::InvalidRecord),
            ("2", "a/b", r#","home":"/users/bob""#, Error::InvalidRecord),
            (
                "1",
                "bob",
                r#","home":"/users/bob""#,
                Error::UnsupportedUserRecordVersion,
            ),
            (
                "3",
                "bob",
                r#","home":"/users/bob""#,
                Error::UnsupportedUserRecordVersion,
            ),
        ] {
            let json = format!(
                r#"{{"version":{version},"identifier":1000,"name":"{name}"{home},"hash":"h","salt":"s"}}"#
            );
            assert_eq!(
                parse(&json).unwrap_err().to_string(),
                expected.to_string(),
                "{json}"
            );
        }
    }

    #[test]
    fn new_homes_are_named_after_valid_user_names() {
        assert_eq!(new_user_home("alice").unwrap(), "/users/alice");
        for name in ["", ".", "..", "a/b", "../root", "a\0", "1000", "with space"] {
            assert_matches!(new_user_home(name), Err(Error::InvalidUserName), "{name:?}");
        }
    }

    #[test]
    fn a_record_file_is_named_after_the_identifier() {
        let identifier = UserIdentifier::new(1000);
        assert_eq!(
            get_user_file_path(identifier),
            "/system/accounts/users/1000.json"
        );
        assert_eq!(parse_record_name("1000.json"), Some(identifier));
        for name in ["1000", "bob", "bob.json", ".json", "65536.json", "-1.json"] {
            assert_eq!(parse_record_name(name), None, "{name:?}");
        }
    }

    #[test]
    fn login_disabled_hash_requires_an_exact_match() {
        for (hash, disabled) in [("!", true), ("!!", false), (" ", false)] {
            let user = parse(&format!(
                r#"{{"version":2,"identifier":1000,"name":"bob","home":"/users/bob","hash":"{hash}","salt":""}}"#
            ))
            .unwrap();
            assert_eq!(user.is_login_disabled(), disabled, "{hash:?}");
        }
    }
}
