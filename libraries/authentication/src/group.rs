//! Read and create group records.

// Group management functionality for the Authentication module.
//
// This module provides group management capabilities including:
// - Group creation and management
// - User group membership tracking
// - File-based persistent storage of group data
//
// A shared group has one JSON record in `/system/accounts/groups/`, in a file
// named after the group. The private group of an account and the `sudo` group
// have no record: the account record holds them.

use alloc::{
    borrow::ToOwned,
    string::{String, ToString},
    vec::Vec,
};
use file_system::{Path, PathOwned};
use miniserde::{Deserialize, Serialize};
use shared::future::{SingleCopy, single_copy};
use users::{GroupIdentifier, GroupIdentifierInner, UserIdentifier, UserIdentifierInner};
use virtual_file_system::{Directory, SaveMode, hierarchy::ignore_already_exists_error};

use crate::{
    Context, Error, GROUP_FOLDER_PATH, Result, lock_accounts, parse_record, read_record,
    save_record, user::reserved_identifiers,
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
        }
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
/// or [`Error::InvalidGroupName`] if the name cannot name a record.
pub fn get_group_file_path(group_name: &str) -> Result<PathOwned> {
    if !crate::is_record_name(group_name) {
        return Err(Error::InvalidGroupName);
    }
    Path::new(GROUP_FOLDER_PATH)
        .to_owned()
        .join(group_name)
        .ok_or(Error::InvalidGroupName)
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
    read_record(context, &get_group_file_path(file)?, buffer).await?;
    parse_group_record(buffer)
}

/// Parses a group record read from a group file.
pub(crate) fn parse_group_record(buffer: &[u8]) -> Result<Group> {
    let group: Group = parse_record(buffer)?;
    if !crate::is_record_name(group.get_name()) {
        return Err(Error::InvalidRecord);
    }
    Ok(group)
}

/// Save the record of `group`.
pub(crate) async fn save_group(context: &Context<'_>, group: &Group, mode: SaveMode) -> Result<()> {
    let path = get_group_file_path(group.get_name())?;
    let contents = miniserde::json::to_string(group);
    save_record(context, &path, contents.as_bytes(), mode).await?;
    Ok(())
}

/// Creates a new group with the specified parameters.
///
/// The group has no member. Without `group_identifier`, the function selects a
/// free identifier.
///
/// # Errors
///
/// - `InvalidGroupName` - The name cannot name a record
/// - `Users` - The name or the identifier is in use or reserved, or no
///   identifier is free. The identifier of an account that is not registered is
///   reserved for its private group.
/// - `FileSystem` - The record cannot be saved
pub async fn create_group(
    context: &Context<'_>,
    group_name: &str,
    group_identifier: Option<GroupIdentifier>,
) -> Result<GroupIdentifier> {
    let _mutation = lock_accounts(context).await?;
    create_group_locked(context, group_name, group_identifier).await
}

/// Create a group while the caller holds the account mutation lock.
pub(crate) async fn create_group_locked(
    context: &Context<'_>,
    group_name: &str,
    group_identifier: Option<GroupIdentifier>,
) -> Result<GroupIdentifier> {
    let users_manager = context.users_manager;
    get_group_file_path(group_name)?;
    let reserved = reserved_identifiers(context).await?;
    let identifier = match group_identifier {
        Some(identifier) => identifier,
        None => users_manager.get_new_group_identifier(&reserved)?,
    };
    users_manager.check_new_group(identifier, group_name)?;
    if reserved.contains(&UserIdentifier::new(identifier.as_u16())) {
        return Err(Error::Users(users::Error::DuplicateGroupIdentifier));
    }
    let group = Group::new(identifier.as_u16(), group_name.to_string(), Vec::new());
    ignore_already_exists_error(
        Directory::create(context.virtual_file_system, context.task, GROUP_FOLDER_PATH).await,
    )?;
    save_group(context, &group, SaveMode::CreateNew).await?;
    users_manager.add_group(identifier, group_name, &[])?;
    Ok(identifier)
}
