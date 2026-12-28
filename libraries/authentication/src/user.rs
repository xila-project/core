//! User management functionality for the Authentication module.
//!
//! This module provides user account management including:
//! - User creation and authentication
//! - Password management with secure hashing
//! - User profile management (name, primary group, recorded home)
//! - File-based persistent storage of user data
//!
//! Each account is a JSON record in `/system/accounts/users/`, in a file
//! named after the user. See the crate documentation for the record format,
//! home directories and renaming.

use alloc::{
    borrow::ToOwned,
    format,
    string::{String, ToString},
    vec::Vec,
};
use file_system::{AccessFlags, Path, PathOwned};
use miniserde::{Deserialize, Serialize};
use shared::future::{SingleCopy, single_copy};
use users::{
    GroupIdentifier, GroupIdentifierInner, UserIdentifier, UserIdentifierInner,
    names::{SUDO_GROUP_IDENTIFIER, SUDO_GROUP_NAME},
};
use virtual_file_system::{Directory, File};

use crate::{
    ACCOUNT_MUTATIONS, Context, Error, Result, USERS_FOLDER_PATH, atomic_write, create_record,
    hash::{generate_salt, hash_password, password_matches},
    read_record, remove_created_entry,
};

/// Version written to every account record.
///
/// Version 1 records the account's home. Records without a `version` field
/// predate it and are read as version 0, whose home is `/users/<identifier>`.
pub const USER_RECORD_VERSION: u8 = 1;

/// Reserved account hash for an identity that cannot log in.
pub const LOGIN_DISABLED_HASH: &str = "!";

/// Temporary file used to replace an account record atomically.
///
/// Password changes and renames hold ACCOUNT_MUTATIONS until the replacement
/// is complete, so they can reuse this path.
pub(crate) fn temporary_record_path(identifier: UserIdentifier) -> String {
    format!("/system/accounts/.user-{}.tmp", identifier.as_u16())
}

/// Represents a user account with all associated metadata.
///
/// This structure contains all the information needed to represent a user
/// in the system, including their unique identifier, name, primary group,
/// recorded home and hashed password with salt for security.
#[derive(Clone, Debug, Serialize)]
pub struct User {
    /// Account record format, always [`USER_RECORD_VERSION`] once loaded
    version: u8,
    /// Unique identifier for the user
    identifier: UserIdentifierInner,
    /// Human-readable username
    name: String,
    /// Identifier of the user's primary group
    primary_group: GroupIdentifierInner,
    /// Whether this account record grants supplementary sudo membership.
    sudo: bool,
    /// Home directory recorded when the account was created
    home: String,
    /// Salted password hash, an empty string, or [`LOGIN_DISABLED_HASH`].
    hash: String,
    /// Random salt used for password hashing
    salt: String,
}

/// On-disk account record of any supported version.
#[derive(Deserialize)]
struct UserRecord {
    version: Option<u8>,
    identifier: UserIdentifierInner,
    name: String,
    primary_group: GroupIdentifierInner,
    home: Option<String>,
    sudo: Option<bool>,
    hash: String,
    salt: String,
}

impl UserRecord {
    fn into_user(self) -> Result<User> {
        let home = match (self.version, self.home) {
            // Version 0 never recorded a home: its home was derived from the
            // identifier. This fallback happens in memory only.
            (None | Some(0), None) => legacy_user_home(UserIdentifier::new(self.identifier)),
            (Some(USER_RECORD_VERSION), Some(home)) if users::is_valid_user_home(&home) => home,
            (None | Some(0), Some(_)) | (Some(USER_RECORD_VERSION), _) => {
                return Err(Error::InvalidUserHome);
            }
            (Some(_), _) => return Err(Error::UnsupportedUserRecordVersion),
        };
        Ok(User {
            version: USER_RECORD_VERSION,
            identifier: self.identifier,
            name: self.name,
            primary_group: self.primary_group,
            sudo: self.sudo.unwrap_or(false),
            home,
            hash: self.hash,
            salt: self.salt,
        })
    }
}

impl User {
    /// Creates a new user instance with the provided information.
    ///
    /// # Arguments
    ///
    /// * `identifier` - Unique numerical identifier for the user
    /// * `name` - Human-readable username
    /// * `primary_group` - Identifier of the user's primary group
    /// * `home` - Home directory recorded for the account
    /// * `hash` - Encoded password verifier or a reserved hash value
    /// * `salt` - Random salt used for password hashing
    pub fn new(
        identifier: UserIdentifierInner,
        name: String,
        primary_group: GroupIdentifierInner,
        home: String,
        hash: String,
        salt: String,
    ) -> Self {
        Self {
            version: USER_RECORD_VERSION,
            identifier,
            name,
            primary_group,
            sudo: false,
            home,
            hash,
            salt,
        }
    }

    /// Returns the user's unique identifier.
    pub fn get_identifier(&self) -> UserIdentifier {
        UserIdentifier::new(self.identifier)
    }

    /// Returns the user's primary group identifier.
    pub fn get_primary_group(&self) -> GroupIdentifier {
        GroupIdentifier::new(self.primary_group)
    }

    /// Returns the user's name as a string slice.
    pub fn get_name(&self) -> &str {
        &self.name
    }

    /// Returns the home directory recorded in the account.
    pub fn get_home(&self) -> &str {
        &self.home
    }

    /// Return whether the account record grants supplementary `sudo` membership.
    pub(crate) fn has_sudo_grant(&self) -> bool {
        self.sudo
    }

    /// Set whether the account record grants supplementary `sudo` membership.
    #[cfg(any(feature = "user_management", feature = "offline_records"))]
    pub(crate) fn set_sudo_grant(&mut self, sudo: bool) {
        self.sudo = sudo;
    }

    /// Register the information from this account record, including supplementary membership.
    pub(crate) async fn register(&self, manager: &users::Manager) -> users::Result<()> {
        manager.register_user(
            self.get_identifier(),
            self.get_name(),
            self.get_primary_group(),
            self.get_home(),
            self.is_login_disabled(),
            self.sudo,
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

    /// Updates the user's password hash.
    pub fn set_hash(&mut self, hash: String) {
        self.hash = hash;
    }

    /// Updates the user's salt.
    pub fn set_salt(&mut self, salt: String) {
        self.salt = salt;
    }

    /// Updates the user's primary group.
    pub fn set_primary_group(&mut self, primary_group: GroupIdentifierInner) {
        self.primary_group = primary_group;
    }

    /// Updates the user's name. The recorded home is not changed.
    pub fn set_name(&mut self, name: String) {
        self.name = name;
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

/// Home of an account record saved before homes were recorded.
fn legacy_user_home(identifier: UserIdentifier) -> String {
    format!("{}/{}", Path::USERS.as_str(), identifier.as_u16())
}

/// Parses an account record read from the file named `file_name`.
///
/// The file name is authoritative for the user name: a rename moves the record
/// file first, so an interrupted rename leaves the previous name inside it.
/// The flag is `true` when the record holds another name than `file_name`.
pub(crate) fn parse_user_record(buffer: &[u8], file_name: &str) -> Result<(User, bool)> {
    let text = core::str::from_utf8(buffer).map_err(|_| Error::InvalidUserRecord)?;
    if !shared::json::has_supported_nesting(text) {
        return Err(Error::FailedToParseUserFile(miniserde::Error));
    }
    let mut user = miniserde::json::from_str::<UserRecord>(text)
        .map_err(Error::FailedToParseUserFile)?
        .into_user()?;
    let renamed = user.name != file_name;
    if renamed {
        user.name = file_name.to_string();
    }
    Ok((user, renamed))
}

/// Constructs the file system path for a user's data file.
///
/// Lookups accept any name that is a single, ordinary directory entry, so
/// accounts created before [`users::names::is_valid_user_name`] still resolve, while
/// `/`, `.`, `..`, NUL and control characters can never leave the accounts
/// directory.
///
/// # Errors
///
/// Returns [`Error::FailedToGetUserFilePath`] for an unusable name.
pub fn get_user_file_path(user_name: &str) -> Result<PathOwned> {
    if !crate::is_record_name(user_name) {
        return Err(Error::FailedToGetUserFilePath);
    }
    Path::new(USERS_FOLDER_PATH)
        .to_owned()
        .append(user_name)
        .ok_or(Error::FailedToGetUserFilePath)
}

// Only a registered record can grant access to its identifier.
async fn check_login(context: &Context<'_>, user: &User) -> Result<()> {
    let identifier = user.get_identifier();
    // The built-in root identity has no account record.
    if identifier == UserIdentifier::ROOT
        || context.users_manager.get_user_identifier(user.get_name()) != Ok(identifier)
    {
        return Err(Error::FailedToGetUserIdentifier(
            users::Error::InvalidUserIdentifier,
        ));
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
/// - `FailedToGetUserFilePath` - Invalid username or path construction failure
/// - `FailedToOpenUserFile` - User file doesn't exist or permission denied
/// - `FailedToReadUserFile` - I/O error reading user file
/// - `FailedToParseUserFile` - Invalid JSON format in user file
/// - `InvalidPassword` - Password doesn't match stored hash
/// - `FailedToGetUserIdentifier` - The record does not match a registered account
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
    let path = get_user_file_path(user_name)?;

    let (user, _) = read_user_file_for_login(context, &mut Vec::new(), &path, user_name).await?;
    check_login(context, &user).await?;
    verify_password(&user, password).await?;
    let identifier = user.get_identifier();

    // Other tasks run during the derivation, and this function does not hold
    // ACCOUNT_MUTATIONS. Refuse an account that one of them deleted, renamed or
    // disabled. Only `user_management` can delete or disable an account.
    #[cfg(feature = "user_management")]
    {
        check_login(context, &user).await?;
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

async fn replace_user_password(
    context: &Context<'_>,
    mut user: User,
    user_file_path: &Path,
    new_password: &str,
) -> Result<()> {
    let salt = generate_salt(context.virtual_file_system, context.task).await?;
    let hash = hash_password(new_password, &salt).await;

    user.set_hash(hash);
    user.set_salt(salt);

    // Replaced atomically: a power loss leaves the old or the new password,
    // never a truncated record.
    atomic_write(
        context,
        &temporary_record_path(user.get_identifier()),
        user_file_path.as_str(),
        miniserde::json::to_string(&user).as_bytes(),
    )
    .await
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
/// - `FailedToGetUserIdentifier` - The record does not match a registered account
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
    let _mutation = ACCOUNT_MUTATIONS.lock().await;
    let virtual_file_system = context.virtual_file_system;
    let task = context.task;

    let user_file_path = get_user_file_path(user_name)?;
    let (mut user, _) =
        read_user_file_at_path(context, &mut Vec::new(), &user_file_path, user_name).await?;
    check_login(context, &user).await?;

    // Checked while ACCOUNT_MUTATIONS is held, so two first logins cannot
    // both set a password.
    if !user.has_no_password() {
        return Err(Error::PasswordAlreadySet);
    }

    let salt = generate_salt(virtual_file_system, task).await?;
    let hash = hash_password(new_password, &salt).await;
    user.set_hash(hash);
    user.set_salt(salt);

    atomic_write(
        context,
        &temporary_record_path(user.get_identifier()),
        user_file_path.as_str(),
        miniserde::json::to_string(&user).as_bytes(),
    )
    .await?;
    Ok(user.get_identifier())
}

/// Creates a new user account with the specified parameters.
///
/// The primary group has the same name and identifier as the account.
/// This operation provisions the home at `/users/<user_name>` before it saves
/// the account record. If creation fails, it attempts to remove the private
/// group and any new home directory.
///
/// # Errors
///
/// - `InvalidUserName` - The name does not satisfy [`users::names::is_valid_user_name`]
/// - `EmptyPassword` - `password` is empty
/// - `UserHomeAlreadyUsed` - Another account records that home (for example a
///   renamed account that kept it), or it exists and is not a directory owned
///   by the new account
/// - `FailedToCreateUser(DuplicateUserName)` - An account record with that
///   name already exists, even one this firmware could not load
/// - `FailedToAddGroup` - The private group name or identifier is in use or reserved
/// - User identifier generation or assignment failures
/// - File system operations (directory creation, file writing)
/// - Random salt generation failures
pub async fn create_user(
    context: &Context<'_>,
    user_name: &str,
    password: &str,
    user_identifier: Option<UserIdentifier>,
) -> Result<UserIdentifier> {
    let _mutation = ACCOUNT_MUTATIONS.lock().await;
    create_user_locked(context, user_name, password, user_identifier, false).await
}

/// Creates the first account with a private primary group and adds it to `sudo`.
///
/// This operation checks and creates the account while holding the account
/// mutation lock, so concurrent first-login requests cannot create two
/// accounts.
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
    let _mutation = ACCOUNT_MUTATIONS.lock().await;
    if context.users_manager.has_persistent_accounts() || crate::has_accounts(context).await? {
        return Err(Error::AccountAlreadyExists);
    }
    if context.users_manager.get_group_identifier(SUDO_GROUP_NAME) != Ok(SUDO_GROUP_IDENTIFIER) {
        return Err(Error::FailedToCreateUser(
            users::Error::InvalidGroupIdentifier,
        ));
    }
    create_user_locked(context, user_name, password, None, true).await
}

/// Create an account. The caller holds [`ACCOUNT_MUTATIONS`].
///
/// The first account and [`crate::management::create_account`] share one copy of
/// this code.
#[inline(never)]
pub(crate) fn create_user_locked(
    context: &Context<'_>,
    user_name: &str,
    password: &str,
    user_identifier: Option<UserIdentifier>,
    sudo: bool,
) -> SingleCopy<impl Future<Output = Result<UserIdentifier>>> {
    single_copy(create_user_locked_body(
        context,
        user_name,
        password,
        user_identifier,
        sudo,
    ))
}

async fn create_user_locked_body(
    context: &Context<'_>,
    user_name: &str,
    password: &str,
    user_identifier: Option<UserIdentifier>,
    sudo: bool,
) -> Result<UserIdentifier> {
    let virtual_file_system = context.virtual_file_system;
    let users_manager = context.users_manager;

    let home = new_user_home(user_name)?;
    if password.is_empty() {
        return Err(Error::EmptyPassword);
    }
    // - Never hand an existing home to a different account.
    if users_manager.is_user_home(&home) {
        return Err(Error::UserHomeAlreadyUsed);
    }

    // - Never overwrite an existing record, including one that was skipped
    //   at load time (unsupported version, invalid home).
    let user_file_path = get_user_file_path(user_name)?;
    match virtual_file_system.get_statistics(&user_file_path).await {
        Ok(_) => {
            return Err(Error::FailedToCreateUser(users::Error::DuplicateUserName));
        }
        Err(io_error::Kind::NotFound) => {}
        Err(error) => return Err(Error::FailedToReadUserFile(error)),
    }

    if user_name == SUDO_GROUP_NAME {
        return Err(Error::FailedToAddGroup(users::Error::DuplicateGroupName));
    }
    let recovered_group =
        crate::group::recover_private_group(context, user_name, user_identifier).await?;
    let user_identifier = match (recovered_group, user_identifier) {
        (Some(group), _) => UserIdentifier::new(group.as_u16()),
        (None, Some(identifier)) => identifier,
        (None, None) => users_manager
            .get_new_private_user_identifier(&home_owners(context).await?)
            .map_err(Error::FailedToGetNewUserIdentifier)?,
    };

    if users_manager
        .exists_user(user_identifier)
        .map_err(Error::FailedToCreateUser)?
    {
        return Err(Error::FailedToCreateUser(
            users::Error::DuplicateUserIdentifier,
        ));
    }
    if users_manager.get_user_identifier(user_name).is_ok() {
        return Err(Error::FailedToCreateUser(users::Error::DuplicateUserName));
    }
    let primary_group = GroupIdentifier::new(user_identifier.as_u16());
    if primary_group == SUDO_GROUP_IDENTIFIER {
        return Err(Error::FailedToAddGroup(
            users::Error::DuplicateGroupIdentifier,
        ));
    }

    // - Hash password.
    let task = context.task;

    let salt = generate_salt(virtual_file_system, task).await?;

    let hash = hash_password(password, &salt).await;

    let mut user = User::new(
        user_identifier.as_u16(),
        user_name.to_string(),
        primary_group.as_u16(),
        home,
        hash,
        salt,
    );
    user.sudo = sudo;

    match Directory::create(virtual_file_system, task, USERS_FOLDER_PATH).await {
        Ok(_) | Err(io_error::Kind::AlreadyExists) => {}
        Err(error) => Err(Error::FailedToCreateUsersDirectory(error))?,
    }

    let created_group_file = if recovered_group.is_none() {
        let (_, path) =
            crate::group::create_group_locked(context, user_name, Some(primary_group), true)
                .await?;
        Some(path)
    } else {
        None
    };
    let result = save_new_user(context, &user, &user_file_path, recovered_group.is_some()).await;
    if result.is_err()
        && let Some(path) = created_group_file
    {
        match users_manager.remove_group(primary_group) {
            Ok(()) => remove_created_entry(context, &path).await,
            Err(error) => log::warning!(
                "Failed to remove a private group after account creation failed: {error}"
            ),
        }
    }
    result.map(|()| user_identifier)
}

/// The users that own an entry in `/users`.
///
/// An account that did not load is not in the users manager. A new account must
/// not get its identifier: it would own the files of that account.
async fn home_owners(context: &Context<'_>) -> Result<Vec<UserIdentifier>> {
    let virtual_file_system = context.virtual_file_system;
    let task = context.task;
    let mut directory = Directory::open(virtual_file_system, task, Path::USERS)
        .await
        .map_err(Error::FailedToProvisionUserHome)?;
    let mut owners = Vec::new();
    let result = async {
        while let Some(entry) = directory.read().await? {
            let path = entry
                .join_path(Path::USERS)
                .ok_or(io_error::Kind::InvalidPath)?;
            match virtual_file_system
                .get_link_statistics_for_task(task, &path)
                .await
            {
                Ok(statistics) => owners.push(statistics.user),
                // An entry without attributes has no owner.
                Err(io_error::Kind::MissingAttribute) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
    .await;
    let closed = directory.close(virtual_file_system).await;
    result
        .and(closed)
        .map_err(Error::FailedToProvisionUserHome)?;
    Ok(owners)
}

async fn save_new_user(
    context: &Context<'_>,
    user: &User,
    user_file_path: &Path,
    recover_home: bool,
) -> Result<()> {
    let created_home = provision_user_home(context, user, recover_home).await?;
    let record = {
        let user_json = miniserde::json::to_string(&user);
        create_record(context, user_file_path, user_json.as_bytes()).await
    };

    let result = match record {
        Ok(()) => {
            let registration = user.register(context.users_manager).await;
            if registration.is_err() {
                remove_created_entry(context, user_file_path).await;
            }
            registration.map_err(Error::FailedToCreateUser)
        }
        Err(io_error::Kind::AlreadyExists) => {
            Err(Error::FailedToCreateUser(users::Error::DuplicateUserName))
        }
        Err(error) => Err(Error::FailedToWriteUserFile(error)),
    };
    if result.is_err() && created_home {
        remove_created_entry(context, Path::from_str(user.get_home())).await;
    }
    result
}

async fn provision_user_home(context: &Context<'_>, user: &User, recover: bool) -> Result<bool> {
    let file_system = context.virtual_file_system;
    let home = Path::from_str(user.get_home());
    let identifier = user.get_identifier();
    let group = user.get_primary_group();
    let result = if recover {
        file_system
            .recover_user_home(context.task, home, identifier, group)
            .await
    } else {
        file_system
            .provision_user_home(context.task, home, identifier, group)
            .await
    };
    result.map_err(|error| match error {
        io_error::Kind::NotADirectory | io_error::Kind::PermissionDenied => {
            Error::UserHomeAlreadyUsed
        }
        error => Error::FailedToProvisionUserHome(error),
    })
}

/// Changes a user's password by generating a new salt and hash.
///
/// The record is rewritten in the current format: a version 0 record is
/// upgraded to version 1 and records the home it already used
/// (`/users/<identifier>`), so its home does not move.
///
/// # Errors
///
/// - `FailedToGetUserIdentifier` - The record does not match a registered account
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
    let _mutation = ACCOUNT_MUTATIONS.lock().await;

    let user_file_path = get_user_file_path(user_name)?;

    let (user, _) =
        read_user_file_at_path(context, &mut Vec::new(), &user_file_path, user_name).await?;
    check_login(context, &user).await?;

    replace_user_password(context, user, &user_file_path, new_password).await
}

/// Checks the current password of an account and sets a new password under
/// one account mutation lock.
///
/// The function resolves the account name from `user_identifier` after it
/// acquires the lock, so a rename or a replacement cannot redirect the change
/// to another account. It refuses a record that does not belong to
/// `user_identifier`. It replaces the record atomically, so an error or a
/// power cut leaves the previous password or the new password, never a
/// partial record.
///
/// This function does not limit repeated attempts. Callers must limit the
/// attempts, as `xila-shell-authentication` does.
///
/// # Errors
///
/// - `EmptyPassword` - `new_password` is empty
/// - `FailedToGetUserIdentifier` - `user_identifier` is not registered, or
///   does not match the stored record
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
    let _mutation = ACCOUNT_MUTATIONS.lock().await;

    let user_name = context
        .users_manager
        .get_user_name(user_identifier)
        .map_err(Error::FailedToGetUserIdentifier)?;
    let user_file_path = get_user_file_path(&user_name)?;
    let (user, _) =
        read_user_file_at_path(context, &mut Vec::new(), &user_file_path, &user_name).await?;
    // The record has the name of `user_identifier`, and this check needs the
    // identifier of that name. So the record belongs to `user_identifier`.
    check_login(context, &user).await?;
    verify_password(&user, current_password).await?;

    replace_user_password(context, user, &user_file_path, new_password).await
}

/// Renames a user account.
///
/// Like Linux `usermod --login` without `--move-home`, renaming keeps the
/// recorded home: `alice` renamed to `alicia` keeps `/users/alice`, and its
/// contents are neither moved nor lost. Because that home stays recorded, the
/// name `alice` cannot be given to a new account: `create_user` refuses it
/// with `UserHomeAlreadyUsed`.
///
/// The record file is moved to its new name before the registry is updated.
/// If the registry update fails, the function attempts to move the file back.
/// After a successful update, the function replaces the record's contents
/// atomically. This saves the new name and upgrades version 0 records to
/// version 1 with their `/users/<identifier>` home. That rewrite is
/// best effort: the record's file name is authoritative, so if it fails, or
/// power is lost before it, the account still loads under its new name. A
/// failed rewrite is logged and the rename still succeeds.
///
/// # Errors
///
/// - `InvalidUserName` - The new name does not satisfy [`users::names::is_valid_user_name`]
/// - `FailedToRenameUser` - The new name is already used, or the account is
///   not registered
/// - File system errors (reading, moving, writing user file)
/// - JSON parsing errors
pub async fn change_user_name(
    context: &Context<'_>,
    current_name: &str,
    new_name: &str,
) -> Result<()> {
    let _mutation = ACCOUNT_MUTATIONS.lock().await;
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

    let virtual_file_system = context.virtual_file_system;
    let task = context.task;
    let users_manager = context.users_manager;
    let current_path = get_user_file_path(current_name)?;
    let new_path = get_user_file_path(new_name)?;

    let (mut user, _) =
        read_user_file_at_path(context, &mut Vec::new(), &current_path, current_name).await?;
    let identifier = user.get_identifier();

    if users_manager.get_user_name(identifier).as_deref() != Ok(current_name) {
        return Err(Error::FailedToRenameUser(
            users::Error::InvalidUserIdentifier,
        ));
    }
    if users_manager.get_user_identifier(new_name).is_ok() {
        return Err(Error::FailedToRenameUser(users::Error::DuplicateUserName));
    }
    match virtual_file_system
        .get_statistics_for_task(task, &new_path)
        .await
    {
        Ok(_) => {
            return Err(Error::FailedToRenameUser(users::Error::DuplicateUserName));
        }
        Err(io_error::Kind::NotFound) => {}
        Err(error) => return Err(Error::FailedToReadUserFile(error)),
    }

    virtual_file_system
        .rename(task, &current_path, &new_path)
        .await
        .map_err(Error::FailedToWriteUserFile)?;

    if let Err(error) = users_manager.rename_user(identifier, new_name) {
        if let Err(rollback_error) = virtual_file_system
            .rename(task, &new_path, &current_path)
            .await
        {
            log::warning!(
                "Failed to move an account record back after a rename failed: {rollback_error}"
            );
        }
        return Err(Error::FailedToRenameUser(error));
    }

    user.set_name(new_name.to_string());

    if let Err(error) = atomic_write(
        context,
        &temporary_record_path(identifier),
        new_path.as_str(),
        miniserde::json::to_string(&user).as_bytes(),
    )
    .await
    {
        log::warning!(
            "Account {} renamed, but its record could not be rewritten: {error}",
            identifier.as_u16()
        );
    }

    Ok(())
}

/// Reads and parses a user file from the filesystem.
///
/// Version 0 records get their `/users/<identifier>` home in memory; nothing
/// is written back.
///
/// # Errors
///
/// - Path construction failures
/// - File system errors, including a record larger than the size limit
/// - JSON parsing errors, invalid recorded homes and unsupported versions
pub async fn read_user_file(
    context: &Context<'_>,
    buffer: &mut Vec<u8>,
    file: &str,
) -> Result<User> {
    read_user_record(context, buffer, file)
        .await
        .map(|(user, _)| user)
}

/// [`read_user_file`] with the flag of [`parse_user_record`].
pub(crate) async fn read_user_record(
    context: &Context<'_>,
    buffer: &mut Vec<u8>,
    file: &str,
) -> Result<(User, bool)> {
    let path = get_user_file_path(file)?;
    read_user_file_at_path(context, buffer, &path, file).await
}

async fn read_user_file_at_path(
    context: &Context<'_>,
    buffer: &mut Vec<u8>,
    path: &Path,
    name: &str,
) -> Result<(User, bool)> {
    read_user_file_for_login(context, buffer, path, name)
        .await
        .map_err(|error| match error {
            Error::FailedToOpenUserFile(kind) | Error::FailedToCloseFile(kind) => {
                Error::FailedToReadUserFile(kind)
            }
            error => error,
        })
}

// Login reports open and close errors separately.
#[inline(never)]
fn read_user_file_for_login(
    context: &Context<'_>,
    buffer: &mut Vec<u8>,
    path: &Path,
    name: &str,
) -> SingleCopy<impl Future<Output = Result<(User, bool)>>> {
    single_copy(read_user_file_for_login_body(context, buffer, path, name))
}

async fn read_user_file_for_login_body(
    context: &Context<'_>,
    buffer: &mut Vec<u8>,
    path: &Path,
    name: &str,
) -> Result<(User, bool)> {
    let virtual_file_system = context.virtual_file_system;
    let mut file = File::open(
        virtual_file_system,
        context.task,
        path,
        AccessFlags::Read.into(),
    )
    .await
    .map_err(Error::FailedToOpenUserFile)?;
    let read = read_record(&mut file, buffer).await;
    let close = file.close(virtual_file_system).await;
    read.map_err(Error::FailedToReadUserFile)?;
    close.map_err(Error::FailedToCloseFile)?;
    parse_user_record(buffer, name)
}

#[cfg(test)]
mod tests {
    use core::assert_matches;

    extern crate std;

    use super::*;

    fn parse(json: &str) -> Result<User> {
        parse_user_record(json.as_bytes(), "bob").map(|(user, _)| user)
    }

    #[test]
    fn version_zero_records_fall_back_to_the_identifier_home() {
        let user =
            parse(r#"{"identifier":42,"name":"bob","primary_group":1000,"hash":"h","salt":"s"}"#)
                .unwrap();
        assert_eq!(user.get_home(), "/users/42");
        assert_eq!(user.get_name(), "bob");
        // Rewriting a version 0 record records the home it already used.
        let written = miniserde::json::to_string(&user);
        assert!(written.contains(r#""version":1"#), "{written}");
        assert!(written.contains(r#""home":"/users/42""#), "{written}");
        assert_eq!(parse(&written).unwrap().get_home(), "/users/42");
    }

    #[test]
    fn version_one_records_keep_their_recorded_home() {
        let user = parse(
            r#"{"version":1,"identifier":42,"name":"bob","primary_group":1000,"home":"/users/robert","hash":"h","salt":"s"}"#,
        )
        .unwrap();
        assert_eq!(user.get_home(), "/users/robert");
    }

    #[test]
    fn malformed_or_future_records_are_rejected() {
        for (json, expected) in [
            (
                r#"{"version":1,"identifier":42,"name":"bob","primary_group":1000,"hash":"h","salt":"s"}"#,
                "home",
            ),
            (
                r#"{"version":1,"identifier":42,"name":"bob","primary_group":1000,"home":"/system","hash":"h","salt":"s"}"#,
                "home",
            ),
            (
                r#"{"version":1,"identifier":42,"name":"bob","primary_group":1000,"home":"/users/../system","hash":"h","salt":"s"}"#,
                "home",
            ),
            (
                r#"{"identifier":42,"name":"bob","primary_group":1000,"home":"/users/bob","hash":"h","salt":"s"}"#,
                "home",
            ),
            (
                r#"{"version":2,"identifier":42,"name":"bob","primary_group":1000,"home":"/users/bob","hash":"h","salt":"s"}"#,
                "version",
            ),
        ] {
            match (parse(json), expected) {
                (Err(Error::InvalidUserHome), "home")
                | (Err(Error::UnsupportedUserRecordVersion), "version") => {}
                (result, _) => panic!("{json}: {result:?}"),
            }
        }
    }

    #[test]
    fn the_record_file_name_is_authoritative() {
        let (user, renamed) = parse_user_record(
            br#"{"version":1,"identifier":42,"name":"alice","primary_group":1000,"home":"/users/alice","hash":"h","salt":"s"}"#,
            "alicia",
        )
        .unwrap();
        assert!(renamed);
        assert_eq!(user.get_name(), "alicia");
        assert_eq!(user.get_home(), "/users/alice");
    }

    #[test]
    fn new_homes_are_named_after_valid_user_names() {
        assert_eq!(new_user_home("alice").unwrap(), "/users/alice");
        for name in ["", ".", "..", "a/b", "../root", "a\0", "1000", "with space"] {
            assert_matches!(new_user_home(name), Err(Error::InvalidUserName), "{name:?}");
        }
    }

    #[test]
    fn record_paths_stay_inside_the_accounts_directory() {
        assert_eq!(
            get_user_file_path("alice").unwrap().as_str(),
            "/system/accounts/users/alice"
        );
        for name in ["", ".", "..", "../groups/administrator", "a/b", "a\0"] {
            assert!(get_user_file_path(name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn login_disabled_hash_requires_an_exact_match() {
        for (hash, disabled) in [("!", true), ("!!", false), (" ", false)] {
            let user = parse(&format!(
                r#"{{"version":1,"identifier":42,"name":"bob","primary_group":1000,"home":"/users/bob","hash":"{hash}","salt":""}}"#
            ))
            .unwrap();
            assert_eq!(user.is_login_disabled(), disabled, "{hash:?}");
        }
    }
}
