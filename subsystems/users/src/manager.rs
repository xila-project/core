use alloc::{
    collections::BTreeSet,
    string::{String, ToString},
    vec::Vec,
};
use core::cell::RefCell;
use embassy_sync::blocking_mutex::{Mutex, raw::CriticalSectionRawMutex};

use crate::{
    Error, GroupIdentifier, ROOT_HOME, Result, UserIdentifier,
    names::{SUDO_GROUP_IDENTIFIER, SUDO_GROUP_NAME},
};

mod table;

use table::{Set, Table};

struct InternalUser {
    name: String,
    primary_group: GroupIdentifier,
    login_disabled: bool,
    /// Home recorded in the account, never derived from the current name.
    home: String,
}

struct InternalGroup {
    name: String,
    users: Set<UserIdentifier>,
}

struct InternalManager {
    users: Table<UserIdentifier, InternalUser>,
    groups: Table<GroupIdentifier, InternalGroup>,
    has_persistent_accounts: bool,
    is_outdated: bool,
}

/// In-memory database of users and groups.
///
/// The manager keeps all data in RAM. It does not save or load data. A new manager contains the
/// user `root` and the group `root`, both with identifier 0, and the group `sudo` with
/// [`SUDO_GROUP_IDENTIFIER`]. These two groups always exist.
///
/// A blocking mutex guards the data: each method runs its lookup or its change in one critical
/// section and never waits. This lets the virtual file system check group membership from plain
/// functions (see decision record 0352). The methods that are still `async` do not suspend.
///
/// Keep the work inside the critical section small: no input or output, no logging, and no
/// allocation or release of memory that can be done before or after it.
pub struct Manager(Mutex<CriticalSectionRawMutex, RefCell<InternalManager>>);

impl Default for Manager {
    fn default() -> Self {
        Self::new()
    }
}

impl Manager {
    /// Create a manager that contains only the root user and the groups `root` and `sudo`.
    pub fn new() -> Self {
        let mut groups = Table::new();
        for (identifier, name) in [
            (GroupIdentifier::ROOT, "root"),
            (SUDO_GROUP_IDENTIFIER, SUDO_GROUP_NAME),
        ] {
            let name = name.to_string();
            let users = Set::new();
            groups.insert(identifier, InternalGroup { name, users });
        }

        let mut users = Table::new();
        users.insert(
            UserIdentifier::ROOT,
            InternalUser {
                name: "root".to_string(),
                primary_group: GroupIdentifier::ROOT,
                login_disabled: false,
                home: ROOT_HOME.to_string(),
            },
        );

        Self(Mutex::new(RefCell::new(InternalManager {
            users,
            groups,
            has_persistent_accounts: false,
            is_outdated: false,
        })))
    }

    /// Run `operation` on the data in one critical section.
    fn read<R>(&self, operation: impl FnOnce(&InternalManager) -> R) -> R {
        self.0.lock(|inner| operation(&inner.borrow()))
    }

    /// Run `operation` on the mutable data in one critical section.
    fn write<R>(&self, operation: impl FnOnce(&mut InternalManager) -> R) -> R {
        self.0.lock(|inner| operation(&mut inner.borrow_mut()))
    }

    /// Return the smallest available group identifier that is not in `reserved`.
    ///
    /// # Errors
    ///
    /// Return [`Error::TooManyGroups`] if the search reaches the identifier 65535. The search never
    /// returns 65535.
    pub fn get_new_group_identifier(&self, reserved: &[UserIdentifier]) -> Result<GroupIdentifier> {
        self.read(|inner| {
            let mut identifier = GroupIdentifier::MINIMUM;

            while inner.groups.contains_key(&identifier)
                || reserved.contains(&UserIdentifier::new(identifier.as_u16()))
            {
                identifier += 1;

                // The maximum identifier is reserved: it is the POSIX "no identifier" value.
                if identifier == GroupIdentifier::MAXIMUM {
                    return Err(Error::TooManyGroups);
                }
            }

            Ok(identifier)
        })
    }

    /// Return a free user identifier above the largest one in use below the service range
    /// (`60000`). Service identifiers (`60000` to `65000`) and `65535` are ignored. When no
    /// identifier is free below `60000`, return the smallest free identifier.
    ///
    /// Limit: when the deleted account had the largest identifier, the next account still gets it.
    ///
    /// # Errors
    ///
    /// Return [`Error::TooManyUsers`] if no identifier below 65535 is available. The search never
    /// returns 65535.
    pub fn get_new_user_identifier(&self) -> Result<UserIdentifier> {
        self.find_user_identifier(false, &[])
    }

    /// Return a free user identifier that can also identify a private group, above the largest
    /// identifier in use below the service range (`60000`). It ignores the `sudo` group (`27`),
    /// service identifiers (`60000` to `65000`) and `65535`, and it is not one of the identifiers
    /// in `reserved`. It also ignores each identifier that a group lists as a member: the record of
    /// that account can be lost, and a new account must not get its membership. When no identifier
    /// is free below `60000`, return the smallest free one.
    ///
    /// Limit: when the deleted account had the largest identifier, the next account still gets it.
    ///
    /// Return [`Error::TooManyUsers`] if no identifier is available.
    pub fn get_new_private_user_identifier(
        &self,
        reserved: &[UserIdentifier],
    ) -> Result<UserIdentifier> {
        self.find_user_identifier(true, reserved)
    }

    fn find_user_identifier(
        &self,
        private_group: bool,
        reserved: &[UserIdentifier],
    ) -> Result<UserIdentifier> {
        self.read(|inner| {
            let service_start = GroupIdentifier::NETWORK_CLIENTS.as_u16();
            let service_end = GroupIdentifier::OFFLINE_SERVICES.as_u16();
            let is_taken = |identifier: UserIdentifier| {
                let value = identifier.as_u16();
                (service_start..=service_end).contains(&value)
                    || inner.users.contains_key(&identifier)
                    || reserved.contains(&identifier)
                    || (private_group && {
                        inner.groups.contains_key(&GroupIdentifier::new(value))
                            || inner
                                .groups
                                .values()
                                .any(|group| group.users.contains(&identifier))
                    })
            };

            let mut largest = 0u16;
            for &identifier in inner.users.iter().map(|(id, _)| id).chain(reserved.iter()) {
                let value = identifier.as_u16();
                if value < service_start && value > largest {
                    largest = value;
                }
            }
            if private_group {
                for (&group, _) in inner.groups.iter() {
                    let value = group.as_u16();
                    if group != SUDO_GROUP_IDENTIFIER && value < service_start && value > largest {
                        largest = value;
                    }
                }
            }

            let mut identifier = if largest + 1 < service_start {
                UserIdentifier::new(largest + 1)
            } else {
                UserIdentifier::MINIMUM
            };
            while is_taken(identifier) {
                identifier += 1;

                // The maximum identifier is reserved: it is the POSIX "no identifier" value.
                if identifier == UserIdentifier::MAXIMUM {
                    return Err(Error::TooManyUsers);
                }
            }

            Ok(identifier)
        })
    }

    /// Register an account with the home recorded for it.
    ///
    /// Names are not validated here, so accounts saved before
    /// [`crate::names::is_valid_user_name`] existed still load; account stores validate
    /// names when they create or rename accounts.
    ///
    /// # Errors
    ///
    /// Return [`Error::DuplicateUserIdentifier`] or [`Error::DuplicateUserName`] if a user
    /// already uses the identifier or the name. Return [`Error::InvalidUserIdentifier`] if the
    /// identifier is 65535 (the POSIX "no identifier" value). Return [`Error::InvalidGroupIdentifier`]
    /// if the primary group does not exist. The function checks the identifier and the group before
    /// it changes any state, so an error leaves the manager unchanged.
    pub fn add_user(
        &self,
        identifier: UserIdentifier,
        name: &str,
        primary_group: GroupIdentifier,
        home: &str,
    ) -> Result<()> {
        self.add_user_with_login_state(identifier, name, primary_group, home, false)
    }

    /// Register an account and record whether it accepts logins.
    ///
    /// A disabled account can still own files and run tasks started by the
    /// system. See [`Self::add_user`] for registration errors.
    pub fn add_user_with_login_state(
        &self,
        identifier: UserIdentifier,
        name: &str,
        primary_group: GroupIdentifier,
        home: &str,
        login_disabled: bool,
    ) -> Result<()> {
        self.add_user_inner(identifier, name, primary_group, home, login_disabled)
    }

    /// Check that an account and its private group can have `identifier` and `name`.
    ///
    /// Return [`Error::DuplicateUserIdentifier`] or [`Error::DuplicateGroupIdentifier`] if the
    /// identifier is in use or reserved, and [`Error::DuplicateUserName`] or
    /// [`Error::DuplicateGroupName`] if the name is in use. Return
    /// [`Error::InvalidUserIdentifier`] for the identifier 65535 (the POSIX "no identifier" value).
    pub fn check_new_user(&self, identifier: UserIdentifier, name: &str) -> Result<()> {
        self.read(|inner| Self::check_account(inner, identifier, name))
    }

    fn check_account(
        inner: &InternalManager,
        identifier: UserIdentifier,
        name: &str,
    ) -> Result<()> {
        if identifier == UserIdentifier::MAXIMUM {
            return Err(Error::InvalidUserIdentifier);
        }
        if identifier.is_service() || inner.users.contains_key(&identifier) {
            return Err(Error::DuplicateUserIdentifier);
        }
        let group = GroupIdentifier::new(identifier.as_u16());
        if inner.groups.contains_key(&group) {
            return Err(Error::DuplicateGroupIdentifier);
        }
        Self::check_name(inner, identifier, name)
    }

    /// Check that no other user and no group other than the private group of `identifier` has `name`.
    fn check_name(inner: &InternalManager, identifier: UserIdentifier, name: &str) -> Result<()> {
        if inner
            .users
            .iter()
            .any(|(other, user)| *other != identifier && user.name == name)
        {
            return Err(Error::DuplicateUserName);
        }
        if inner.groups.iter().any(|(group, information)| {
            group.as_u16() != identifier.as_u16() && information.name == name
        }) {
            return Err(Error::DuplicateGroupName);
        }
        Ok(())
    }

    /// Register a persistent account and its private group, which has the same identifier and the
    /// same name. If requested, add the account to the fixed sudo group.
    ///
    /// See [`Self::check_new_user`] for the errors. An error leaves the manager unchanged.
    pub fn register_user(
        &self,
        identifier: UserIdentifier,
        name: &str,
        home: &str,
        login_disabled: bool,
        sudo: bool,
    ) -> Result<()> {
        let primary_group = GroupIdentifier::new(identifier.as_u16());
        // Allocate the records before the critical section, as in `add_user_inner`.
        let mut records = Some((
            InternalUser {
                name: name.to_string(),
                primary_group,
                login_disabled,
                home: home.to_string(),
            },
            InternalGroup {
                name: name.to_string(),
                users: Set::from_slice(&[identifier]),
            },
        ));
        self.write(|inner| {
            Self::check_account(inner, identifier, name)?;
            if sudo && let Some(group) = inner.groups.get_mut(&SUDO_GROUP_IDENTIFIER) {
                group.users.insert(identifier);
            }
            if let Some((user, group)) = records.take() {
                inner.users.insert(identifier, user);
                inner.groups.insert(primary_group, group);
            }
            inner.has_persistent_accounts = true;
            Ok(())
        })
    }

    /// Register the user of a packaged service, with a private group of the same
    /// name and identifier. Logins are disabled. A second call with the same name
    /// and identifier changes nothing.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidUserIdentifier`] if the identifier is not reserved for
    /// services. See [`Self::add_user`] and [`Self::add_group`] for the other errors.
    pub fn register_service(
        &self,
        identifier: UserIdentifier,
        name: &str,
        home: &str,
    ) -> Result<()> {
        if !identifier.is_service() {
            return Err(Error::InvalidUserIdentifier);
        }
        if self.get_user_identifier(name) == Ok(identifier) {
            return Ok(());
        }
        let group = GroupIdentifier::new(identifier.as_u16());
        self.insert_group(group, name, &[])?;
        self.add_user_with_login_state(identifier, name, group, home, true)
    }

    /// Add a registered service to [`GroupIdentifier::NETWORK_CLIENTS`]. The first
    /// call creates the group.
    pub fn add_network_client(&self, identifier: UserIdentifier) -> Result<()> {
        let group = GroupIdentifier::NETWORK_CLIENTS;
        if !self.exists_group(group)? {
            // The period keeps the name apart from the names of accounts.
            self.insert_group(group, "network.clients", &[])?;
        }
        self.add_to_group(identifier, group)
    }

    /// Return whether a persistent account has been registered in this manager.
    pub fn has_persistent_accounts(&self) -> bool {
        self.read(|inner| inner.has_persistent_accounts)
    }

    /// Note that the storage can hold other accounts than this manager. Only a new manager, which
    /// loads the storage again, removes this state.
    pub fn mark_outdated(&self) {
        self.write(|inner| inner.is_outdated = true);
    }

    /// Return whether [`Self::mark_outdated`] was called.
    pub fn is_outdated(&self) -> bool {
        self.read(|inner| inner.is_outdated)
    }

    fn add_user_inner(
        &self,
        identifier: UserIdentifier,
        name: &str,
        primary_group: GroupIdentifier,
        home: &str,
        login_disabled: bool,
    ) -> Result<()> {
        // The maximum identifier is reserved: it is the POSIX "no identifier" value.
        if identifier == UserIdentifier::MAXIMUM {
            return Err(Error::InvalidUserIdentifier);
        }
        // Allocate the record before the critical section. A failed registration leaves
        // it here, so it is also released after the critical section.
        let mut user = Some(InternalUser {
            name: name.to_string(),
            primary_group,
            login_disabled,
            home: home.to_string(),
        });
        let replaced = self.write(|inner| {
            // - Check if user identifier is unique
            if inner.users.contains_key(&identifier) {
                return Err(Error::DuplicateUserIdentifier);
            }

            // - Check if user name is unique
            if inner.users.values().any(|user| user.name == name) {
                return Err(Error::DuplicateUserName);
            }

            // - Check that the primary group exists before any state changes.
            if primary_group == SUDO_GROUP_IDENTIFIER {
                return Err(Error::InvalidGroupIdentifier);
            }
            inner
                .groups
                .get_mut(&primary_group)
                .ok_or(Error::InvalidGroupIdentifier)?
                .users
                .insert(identifier);

            Ok(user
                .take()
                .and_then(|user| inner.users.insert(identifier, user)))
        })?;
        drop(replaced);
        Ok(())
    }

    /// Register a group with the given members.
    ///
    /// The function does not check that the members exist.
    ///
    /// # Errors
    ///
    /// The errors of [`Self::check_new_group`].
    pub fn add_group(
        &self,
        identifier: GroupIdentifier,
        name: &str,
        users: &[UserIdentifier],
    ) -> Result<()> {
        self.check_new_group(identifier, name)?;
        self.insert_group(identifier, name, users)
    }

    /// Check that a group can have `identifier` and `name`.
    ///
    /// Return [`Error::DuplicateGroupIdentifier`] or [`Error::DuplicateGroupName`] if a group
    /// already uses the identifier or the name, or if the identifier is reserved for services.
    /// Return [`Error::InvalidGroupIdentifier`] if the identifier is 65535 (the POSIX
    /// "no identifier" value).
    pub fn check_new_group(&self, identifier: GroupIdentifier, name: &str) -> Result<()> {
        if identifier == GroupIdentifier::MAXIMUM {
            return Err(Error::InvalidGroupIdentifier);
        }
        if identifier.is_service() {
            return Err(Error::DuplicateGroupIdentifier);
        }
        self.read(|inner| Self::check_group(inner, identifier, name))
    }

    fn check_group(inner: &InternalManager, identifier: GroupIdentifier, name: &str) -> Result<()> {
        if inner.groups.contains_key(&identifier) {
            return Err(Error::DuplicateGroupIdentifier);
        }
        if inner.groups.values().any(|group| group.name == name) {
            return Err(Error::DuplicateGroupName);
        }
        Ok(())
    }

    fn insert_group(
        &self,
        identifier: GroupIdentifier,
        name: &str,
        users: &[UserIdentifier],
    ) -> Result<()> {
        // Allocate the record before the critical section, as for a user.
        let mut group = Some(InternalGroup {
            name: name.to_string(),
            users: Set::from_slice(users),
        });
        self.write(|inner| {
            Self::check_group(inner, identifier, name)?;
            if let Some(group) = group.take() {
                inner.groups.insert(identifier, group);
            }
            Ok(())
        })
    }

    /// Return `true` if `identifier` is the root user.
    pub fn is_root(identifier: UserIdentifier) -> bool {
        UserIdentifier::ROOT == identifier
    }

    /// Return `true` if the user is root or a member of the group `sudo`.
    pub fn is_administrator(&self, identifier: UserIdentifier) -> bool {
        Self::is_root(identifier) || self.is_in_group(identifier, SUDO_GROUP_IDENTIFIER)
    }

    /// Return `true` if the user is a member of the group. Return `false` if the group does not
    /// exist.
    ///
    /// The function never waits, so permission checks can call it from plain functions.
    pub fn is_in_group(
        &self,
        user_identifier: UserIdentifier,
        group_identifier: GroupIdentifier,
    ) -> bool {
        self.read(|inner| {
            let contains = |group| {
                inner
                    .groups
                    .get(&group)
                    .is_some_and(|group| group.users.contains(&user_identifier))
            };
            if group_identifier == GroupIdentifier::OFFLINE_SERVICES {
                user_identifier.is_service() && !contains(GroupIdentifier::NETWORK_CLIENTS)
            } else {
                contains(group_identifier)
            }
        })
    }

    /// Return the identifiers of all groups that contain the user.
    ///
    /// The set is empty if the user is in no group. The function does not check that the user
    /// exists.
    pub fn get_user_groups(&self, identifier: UserIdentifier) -> Result<BTreeSet<GroupIdentifier>> {
        Ok(self.read(|inner| {
            let mut groups = BTreeSet::new();
            for (group_identifier, group) in inner.groups.iter() {
                if group.users.contains(&identifier) {
                    groups.insert(*group_identifier);
                }
            }
            groups
        }))
    }

    /// Return `true` if a group has this identifier.
    pub fn exists_group(&self, identifier: GroupIdentifier) -> Result<bool> {
        Ok(self.read(|inner| inner.groups.contains_key(&identifier)))
    }

    /// Return `true` if a user has this identifier.
    pub fn exists_user(&self, identifier: UserIdentifier) -> Result<bool> {
        Ok(self.read(|inner| inner.users.contains_key(&identifier)))
    }

    /// Add a user to a group.
    ///
    /// The call succeeds if the user is already a member. The function does not check that the
    /// user exists.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidGroupIdentifier`] if the group does not exist.
    pub fn add_to_group(
        &self,
        user_identifier: UserIdentifier,
        group_identifier: GroupIdentifier,
    ) -> Result<()> {
        self.write(|inner| {
            // A user that is already a member stays a member: the call succeeds.
            inner
                .groups
                .get_mut(&group_identifier)
                .ok_or(Error::InvalidGroupIdentifier)?
                .users
                .insert(user_identifier);
            Ok(())
        })
    }

    /// Remove an empty group.
    ///
    /// Return [`Error::InvalidGroupIdentifier`] if the group is reserved, absent, or has members.
    pub fn remove_group(&self, identifier: GroupIdentifier) -> Result<()> {
        if matches!(identifier, GroupIdentifier::ROOT | SUDO_GROUP_IDENTIFIER) {
            return Err(Error::InvalidGroupIdentifier);
        }
        // The removed record leaves the critical section before its memory is released.
        let removed = self.write(|inner| {
            let group = inner
                .groups
                .get(&identifier)
                .ok_or(Error::InvalidGroupIdentifier)?;
            if !group.users.is_empty() {
                return Err(Error::InvalidGroupIdentifier);
            }
            Ok(inner.groups.remove(&identifier))
        })?;
        drop(removed);
        Ok(())
    }

    /// Return the name of a group.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidGroupIdentifier`] if the group does not exist.
    pub fn get_group_name(&self, identifier: GroupIdentifier) -> Result<String> {
        self.read(|inner| {
            Ok(inner
                .groups
                .get(&identifier)
                .ok_or(Error::InvalidGroupIdentifier)?
                .name
                .clone())
        })
    }

    /// Return the identifier of the user with this name.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidUserIdentifier`] if no user has this name.
    pub fn get_user_identifier(&self, name: &str) -> Result<UserIdentifier> {
        self.read(|inner| {
            Ok(*inner
                .users
                .iter()
                .find(|(_, user)| user.name == name)
                .ok_or(Error::InvalidUserIdentifier)?
                .0)
        })
    }

    /// Return the identifier of the group with this name.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidGroupIdentifier`] if no group has this name.
    pub fn get_group_identifier(&self, name: &str) -> Result<GroupIdentifier> {
        self.read(|inner| {
            Ok(*inner
                .groups
                .iter()
                .find(|(_, group)| group.name == name)
                .ok_or(Error::InvalidGroupIdentifier)?
                .0)
        })
    }

    /// Return the members of a group in ascending order of identifier.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidGroupIdentifier`] if the group does not exist.
    pub fn get_group_users(&self, identifier: GroupIdentifier) -> Result<Vec<UserIdentifier>> {
        self.read(|inner| {
            Ok(inner
                .groups
                .get(&identifier)
                .ok_or(Error::InvalidGroupIdentifier)?
                .users
                .clone()
                .into_vec())
        })
    }

    /// Return the name of a user.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidUserIdentifier`] if the user does not exist.
    pub fn get_user_name(&self, identifier: UserIdentifier) -> Result<String> {
        self.read(|inner| {
            Ok(inner
                .users
                .get(&identifier)
                .ok_or(Error::InvalidUserIdentifier)?
                .name
                .clone())
        })
    }

    /// Return whether the account is disabled for logins and elevation.
    ///
    /// Return [`Error::InvalidUserIdentifier`] if the user does not exist.
    pub fn is_login_disabled(&self, identifier: UserIdentifier) -> Result<bool> {
        self.read(|inner| {
            Ok(inner
                .users
                .get(&identifier)
                .ok_or(Error::InvalidUserIdentifier)?
                .login_disabled)
        })
    }

    /// Return the primary group of a user.
    ///
    /// The function never waits, so permission checks can call it from plain functions.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidUserIdentifier`] if the user does not exist.
    pub fn get_user_primary_group(&self, identifier: UserIdentifier) -> Result<GroupIdentifier> {
        self.read(|inner| {
            Ok(inner
                .users
                .get(&identifier)
                .ok_or(Error::InvalidUserIdentifier)?
                .primary_group)
        })
    }

    /// The home recorded in the user's account.
    pub fn get_user_home(&self, identifier: UserIdentifier) -> Result<String> {
        self.read(|inner| {
            Ok(inner
                .users
                .get(&identifier)
                .ok_or(Error::InvalidUserIdentifier)?
                .home
                .clone())
        })
    }

    /// Whether a registered account already records `home` as its home.
    pub fn is_user_home(&self, home: &str) -> bool {
        self.read(|inner| inner.users.values().any(|user| user.home == home))
    }

    /// Change a user's name, and the name of its private group. The recorded home is kept unchanged.
    ///
    /// # Errors
    ///
    /// Return [`Error::DuplicateUserName`] or [`Error::DuplicateGroupName`] if the name is in use,
    /// and [`Error::InvalidUserIdentifier`] if the user does not exist.
    pub fn rename_user(&self, identifier: UserIdentifier, name: &str) -> Result<()> {
        // Allocate the new names before the critical section. The swaps leave the old
        // names here, so their memory is released after the critical section.
        let mut user_name = name.to_string();
        let mut group_name = name.to_string();
        self.write(|inner| {
            Self::check_name(inner, identifier, name)?;
            let user = inner
                .users
                .get_mut(&identifier)
                .ok_or(Error::InvalidUserIdentifier)?;
            let group = GroupIdentifier::new(identifier.as_u16());
            if user.primary_group == group
                && let Some(group) = inner.groups.get_mut(&group)
                && group.name == user.name
            {
                core::mem::swap(&mut group.name, &mut group_name);
            }
            core::mem::swap(&mut user.name, &mut user_name);
            Ok(())
        })
    }

    /// Check that [`Self::rename_user`] can give `name` to the user.
    pub fn check_new_name(&self, identifier: UserIdentifier, name: &str) -> Result<()> {
        self.read(|inner| Self::check_name(inner, identifier, name))
    }
}

#[cfg(feature = "user_management")]
mod management;
#[cfg(test)]
mod tests;
