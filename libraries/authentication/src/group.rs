//! Read and create group records.

// Group management functionality for the Authentication module.
//
// This module provides group management capabilities including:
// - Group creation and management
// - User group membership tracking
// - File-based persistent storage of group data
//
// All group data is stored as JSON files in the `/System/Groups/` directory,
// with each group having their own file named after their group name.

use alloc::{
    borrow::ToOwned,
    string::{String, ToString},
    vec,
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
    ACCOUNT_MUTATIONS, Context, Error, GROUP_FOLDER_PATH, Result, create_record, read_record,
    remove_created_entry,
};

/// Represents a user group with associated metadata and member list.
///
/// This structure contains all the information needed to represent a group
/// in the system, including its unique identifier, name, and list of users
/// that belong to the group.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Group {
    /// Unique identifier for the group
    identifier: GroupIdentifierInner,
    /// Human-readable group name
    name: String,
    /// List of user identifiers that belong to this group
    users: Vec<UserIdentifierInner>,
    /// Set only for a group created as part of account creation.
    private: Option<bool>,
}

impl Group {
    /// Creates a new group instance with the provided information.
    ///
    /// # Arguments
    ///
    /// * `Identifier` - Unique numerical identifier for the group
    /// * `Name` - Human-readable group name
    /// * `Users` - List of user identifiers that belong to this group
    ///
    /// # Returns
    ///
    /// A new `Group_type` instance with the provided data.
    pub fn new(
        identifier: GroupIdentifierInner,
        name: String,
        users: Vec<UserIdentifierInner>,
    ) -> Self {
        Self {
            identifier,
            name,
            users,
            private: None,
        }
    }

    /// Creates the private group of an account.
    #[cfg(feature = "offline_records")]
    pub(crate) fn new_private(identifier: GroupIdentifierInner, name: String) -> Self {
        let mut group = Self::new(identifier, name, Vec::new());
        group.private = Some(true);
        group
    }

    /// Returns the group's unique identifier.
    ///
    /// # Returns
    ///
    /// A `GroupIdentifier` containing the group's unique ID.
    pub fn get_identifier(&self) -> GroupIdentifier {
        GroupIdentifier::new(self.identifier)
    }

    /// Returns the group's name as a string slice.
    ///
    /// # Returns
    ///
    /// A string slice containing the group name.
    pub fn get_name(&self) -> &str {
        &self.name
    }

    /// Return whether account creation created this group.
    #[cfg(feature = "user_management")]
    pub(crate) fn is_private(&self) -> bool {
        self.private == Some(true)
    }

    /// Return the member list stored in the record.
    #[cfg(feature = "user_management")]
    pub(crate) fn get_users_mut(&mut self) -> &mut Vec<UserIdentifierInner> {
        &mut self.users
    }

    /// Returns the list of users that belong to this group.
    ///
    /// This function uses unsafe transmutation to avoid copying the vector,
    /// since `UserIdentifier` is transparent to `User_identifier_inner_type`.
    ///
    /// # Returns
    ///
    /// A slice of `UserIdentifier` containing all group members.
    pub fn get_users(&self) -> &[UserIdentifier] {
        // Avoid to copy the vector since UserIdentifier is transparent to User_identifier_inner_type.
        unsafe { core::mem::transmute(self.users.as_slice()) }
    }
}

/// Constructs the file system path for a group's data file.
///
/// # Arguments
///
/// * `Group_name` - The group name to generate a path for
///
/// # Returns
///
/// Returns `Ok(Path_owned_type)` with the complete path to the group file,
/// or `Err(Error::Failed_to_get_group_file_path)` if path construction fails.
pub fn get_group_file_path(group_name: &str) -> Result<PathOwned> {
    if !crate::is_record_name(group_name) {
        return Err(Error::FailedToGetGroupFilePath);
    }
    Path::new(GROUP_FOLDER_PATH)
        .to_owned()
        .append(group_name)
        .ok_or(Error::FailedToGetGroupFilePath)
}

/// Reads and parses a group file from the filesystem.
///
/// This function is used internally to load group data from JSON files.
/// It reads the file contents into the provided buffer and deserializes
/// the JSON data into a `Group_type` structure.
///
/// # Arguments
///
/// * `Virtual_file_system` - Reference to the virtual file system
/// * `Buffer` - Mutable buffer to use for reading file contents
/// * `File` - Name of the group file to read
///
/// # Returns
///
/// Returns `Ok(Group_type)` with the parsed group data,
/// or an appropriate error if reading or parsing fails.
///
/// # Errors
///
/// - Path construction failures
/// - File system errors (opening, reading)
/// - JSON parsing errors
#[inline(never)]
pub fn read_group_file(
    context: &Context<'_>,
    buffer: &mut Vec<u8>,
    file: &str,
) -> SingleCopy<impl Future<Output = Result<Group>>> {
    single_copy(read_group_file_body(context, buffer, file))
}

async fn read_group_file_body(
    context: &Context<'_>,
    buffer: &mut Vec<u8>,
    file: &str,
) -> Result<Group> {
    let group_file_path = get_group_file_path(file)?;

    let virtual_file_system = context.virtual_file_system;
    let task = context.task;

    let mut group_file = File::open(
        virtual_file_system,
        task,
        group_file_path,
        AccessFlags::Read.into(),
    )
    .await
    .map_err(Error::FailedToOpenGroupFile)?;

    let read = read_record(&mut group_file, buffer).await;
    let close = group_file.close(virtual_file_system).await;
    read.map_err(Error::FailedToReadGroupFile)?;
    close.map_err(Error::FailedToCloseFile)?;

    parse_group_record(buffer)
}

/// Parses a group record read from a group file.
pub(crate) fn parse_group_record(buffer: &[u8]) -> Result<Group> {
    let text = core::str::from_utf8(buffer)
        .map_err(|_| Error::FailedToParseGroupFile(miniserde::Error))?;

    if !shared::json::has_supported_nesting(text) {
        return Err(Error::FailedToParseGroupFile(miniserde::Error));
    }
    let group: Group = miniserde::json::from_str(text).map_err(Error::FailedToParseGroupFile)?;
    if !crate::is_record_name(group.get_name()) {
        return Err(Error::FailedToParseGroupFile(miniserde::Error));
    }
    Ok(group)
}

/// Creates a new group with the specified parameters.
///
/// This function creates a new group in the system by:
/// 1. Generating a new group identifier (if not provided)
/// 2. Creating the group record
/// 3. Adding the group to the Users manager
///
/// The group is created with an empty user list initially.
///
/// # Arguments
///
/// * `Virtual_file_system` - Reference to the virtual file system
/// * `Group_name` - Name for the new group
/// * `Group_identifier` - Optional specific group identifier (auto-generated if None)
///
/// # Returns
///
/// Returns `Ok(GroupIdentifier)` with the new group's identifier,
/// or an appropriate error if creation fails.
///
/// # Errors
///
/// This function can fail for various reasons including:
/// - Group identifier generation or assignment failures
/// - File system operations (directory creation, file writing)
/// - Users manager operations (adding group)
pub async fn create_group(
    context: &Context<'_>,
    group_name: &str,
    group_identifier: Option<GroupIdentifier>,
) -> Result<GroupIdentifier> {
    let _mutation = ACCOUNT_MUTATIONS.lock().await;
    create_group_locked(context, group_name, group_identifier, false)
        .await
        .map(|(identifier, _)| identifier)
}

pub(crate) async fn create_group_locked(
    context: &Context<'_>,
    group_name: &str,
    group_identifier: Option<GroupIdentifier>,
    private: bool,
) -> Result<(GroupIdentifier, PathOwned)> {
    let group_file_path = get_group_file_path(group_name)?;
    let virtual_file_system = context.virtual_file_system;
    let users_manager = context.users_manager;

    // - New group identifier if not provided.
    let group_identifier = if let Some(group_identifier) = group_identifier {
        group_identifier
    } else {
        users_manager
            .get_new_group_identifier()
            .map_err(Error::FailedToGetNewGroupIdentifier)?
    };

    if (group_name == SUDO_GROUP_NAME) != (group_identifier == SUDO_GROUP_IDENTIFIER) {
        return Err(Error::FailedToAddGroup(
            users::Error::InvalidGroupIdentifier,
        ));
    }

    if users_manager
        .exists_group(group_identifier)
        .map_err(Error::FailedToAddGroup)?
    {
        return Err(Error::FailedToAddGroup(
            users::Error::DuplicateGroupIdentifier,
        ));
    }
    if users_manager.get_group_identifier(group_name).is_ok() {
        return Err(Error::FailedToAddGroup(users::Error::DuplicateGroupName));
    }

    let mut group = Group::new(group_identifier.as_u16(), group_name.to_string(), vec![]);
    group.private = private.then_some(true);

    let task = context.task;

    match Directory::create(virtual_file_system, task, GROUP_FOLDER_PATH).await {
        Ok(_) | Err(io_error::Kind::AlreadyExists) => {}
        Err(error) => Err(Error::FailedToCreateGroupsDirectory(error))?,
    };

    let group_json = miniserde::json::to_string(&group);

    create_record(context, &group_file_path, group_json.as_bytes())
        .await
        .map_err(Error::FailedToWriteGroupFile)?;

    if let Err(error) = users_manager.add_group(group_identifier, group_name, &[]) {
        remove_created_entry(context, &group_file_path).await;
        return Err(Error::FailedToAddGroup(error));
    }

    Ok((group_identifier, group_file_path))
}

/// Reuse a group published by an interrupted account creation.
pub(crate) async fn recover_private_group(
    context: &Context<'_>,
    name: &str,
    requested_user: Option<UserIdentifier>,
) -> Result<Option<GroupIdentifier>> {
    let group = match read_group_file(context, &mut Vec::new(), name).await {
        Ok(group) => group,
        Err(Error::FailedToOpenGroupFile(io_error::Kind::NotFound)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let identifier = group.get_identifier();
    let user = UserIdentifier::new(identifier.as_u16());
    let manager = context.users_manager;
    if group.private != Some(true)
        || group.get_name() != name
        || !group.get_users().is_empty()
        || matches!(
            identifier,
            GroupIdentifier::ROOT | SUDO_GROUP_IDENTIFIER | GroupIdentifier::MAXIMUM
        )
        || requested_user.is_some_and(|requested| requested != user)
        || manager
            .exists_user(user)
            .map_err(Error::FailedToCreateUser)?
    {
        return Err(Error::FailedToAddGroup(users::Error::DuplicateGroupName));
    }

    match manager.get_group_identifier(name) {
        Ok(registered)
            if registered == identifier
                && manager
                    .get_group_users(identifier)
                    .map_err(Error::FailedToAddGroup)?
                    .is_empty() => {}
        Err(users::Error::InvalidGroupIdentifier) => {
            manager
                .add_group(identifier, name, &[])
                .map_err(Error::FailedToAddGroup)?;
        }
        Ok(_) => return Err(Error::FailedToAddGroup(users::Error::DuplicateGroupName)),
        Err(error) => return Err(Error::FailedToAddGroup(error)),
    }
    Ok(Some(identifier))
}
