//! Operations for account management interfaces.

use alloc::vec::Vec;

use super::Manager;
use crate::{Error, GroupIdentifier, Result, UserIdentifier};

impl Manager {
    /// Return the identifiers of all users in ascending order, including root.
    pub fn get_users(&self) -> Vec<UserIdentifier> {
        self.read(|inner| {
            inner
                .users
                .iter()
                .map(|(identifier, _)| *identifier)
                .collect()
        })
    }

    /// Return the identifiers of all groups in ascending order, including root.
    pub fn get_groups(&self) -> Vec<GroupIdentifier> {
        self.read(|inner| {
            inner
                .groups
                .iter()
                .map(|(identifier, _)| *identifier)
                .collect()
        })
    }

    /// Remove a user, its private group and its membership in every group.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidUserIdentifier`] for root or an absent user.
    pub fn remove_user(&self, identifier: UserIdentifier) -> Result<()> {
        if identifier == UserIdentifier::ROOT {
            return Err(Error::InvalidUserIdentifier);
        }
        // The removed record leaves the critical section before its memory is released.
        let removed = self.write(|inner| {
            let user = inner
                .users
                .remove(&identifier)
                .ok_or(Error::InvalidUserIdentifier)?;
            let group = GroupIdentifier::new(identifier.as_u16());
            let is_private = user.primary_group == group
                && inner
                    .groups
                    .get(&group)
                    .is_some_and(|group| group.name == user.name);
            let private = is_private.then(|| inner.groups.remove(&group));
            for group in inner.groups.values_mut() {
                group.users.remove(&identifier);
            }
            Ok((user, private))
        })?;
        drop(removed);
        Ok(())
    }

    /// Remove a user from a group. The call succeeds if the user is not a member.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidGroupIdentifier`] if the group does not exist.
    pub fn remove_from_group(
        &self,
        user_identifier: UserIdentifier,
        group_identifier: GroupIdentifier,
    ) -> Result<()> {
        self.write(|inner| {
            inner
                .groups
                .get_mut(&group_identifier)
                .ok_or(Error::InvalidGroupIdentifier)?
                .users
                .remove(&user_identifier);
            Ok(())
        })
    }

    /// Record whether the account accepts logins.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidUserIdentifier`] if the user does not exist.
    pub fn set_login_disabled(&self, identifier: UserIdentifier, disabled: bool) -> Result<()> {
        self.write(|inner| {
            inner
                .users
                .get_mut(&identifier)
                .ok_or(Error::InvalidUserIdentifier)?
                .login_disabled = disabled;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use crate::names::SUDO_GROUP_IDENTIFIER;

    #[task::test]
    async fn removal_and_login_state() {
        let manager = Manager::new();
        let user = UserIdentifier::new(1000);
        let private = GroupIdentifier::new(1000);
        let other = GroupIdentifier::new(1001);
        manager.add_group(private, "alice", &[]).unwrap();
        manager.add_group(other, "audio", &[]).unwrap();
        manager
            .add_user(user, "alice", private, "/users/alice")
            .unwrap();
        manager.add_to_group(user, other).unwrap();
        assert_eq!(manager.get_users(), [UserIdentifier::ROOT, user].as_slice());
        assert_eq!(
            manager.get_groups(),
            [GroupIdentifier::ROOT, SUDO_GROUP_IDENTIFIER, private, other].as_slice()
        );

        manager.set_login_disabled(user, true).unwrap();
        assert!(manager.is_login_disabled(user).unwrap());
        assert_eq!(
            manager.set_login_disabled(UserIdentifier::new(5), true),
            Err(Error::InvalidUserIdentifier)
        );

        manager.remove_from_group(user, other).unwrap();
        manager.remove_from_group(user, other).unwrap();
        assert!(!manager.is_in_group(user, other));
        assert_eq!(
            manager.remove_from_group(user, GroupIdentifier::new(9)),
            Err(Error::InvalidGroupIdentifier)
        );

        manager.add_to_group(user, other).unwrap();
        manager.remove_user(user).unwrap();
        assert!(!manager.exists_user(user).unwrap());
        assert!(!manager.exists_group(private).unwrap());
        assert!(manager.get_group_users(other).unwrap().is_empty());
        assert_eq!(manager.remove_user(user), Err(Error::InvalidUserIdentifier));
        assert_eq!(
            manager.remove_user(UserIdentifier::ROOT),
            Err(Error::InvalidUserIdentifier)
        );
    }
}
