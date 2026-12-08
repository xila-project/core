//! Operations for account management interfaces.

use alloc::vec::Vec;

use super::Manager;
use crate::{Error, GroupIdentifier, Result, UserIdentifier};

impl Manager {
    /// Return the identifiers of all users in ascending order, including root.
    pub async fn get_users(&self) -> Vec<UserIdentifier> {
        self.read(|inner| {
            inner
                .users
                .iter()
                .map(|(identifier, _)| *identifier)
                .collect()
        })
    }

    /// Return the identifiers of all groups in ascending order, including root.
    pub async fn get_groups(&self) -> Vec<GroupIdentifier> {
        self.read(|inner| {
            inner
                .groups
                .iter()
                .map(|(identifier, _)| *identifier)
                .collect()
        })
    }

    /// Remove a user and its membership in every group.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidUserIdentifier`] for root or an absent user.
    pub async fn remove_user(&self, identifier: UserIdentifier) -> Result<()> {
        if identifier == UserIdentifier::ROOT {
            return Err(Error::InvalidUserIdentifier);
        }
        // The removed record leaves the critical section before its memory is released.
        let removed = self.write(|inner| {
            let user = inner
                .users
                .remove(&identifier)
                .ok_or(Error::InvalidUserIdentifier)?;
            for group in inner.groups.values_mut() {
                group.users.remove(&identifier);
            }
            Ok(user)
        })?;
        drop(removed);
        Ok(())
    }

    /// Remove a user from a group. The call succeeds if the user is not a member.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidGroupIdentifier`] if the group does not exist.
    pub async fn remove_from_group(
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
    pub async fn set_login_disabled(
        &self,
        identifier: UserIdentifier,
        disabled: bool,
    ) -> Result<()> {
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

    #[task::test]
    async fn removal_and_login_state() {
        let manager = Manager::new();
        let user = UserIdentifier::new(1000);
        let private = GroupIdentifier::new(1000);
        let other = GroupIdentifier::new(1001);
        manager.add_group(private, "alice", &[]).await.unwrap();
        manager.add_group(other, "audio", &[]).await.unwrap();
        manager
            .add_user(user, "alice", private, "/users/alice")
            .await
            .unwrap();
        manager.add_to_group(user, other).await.unwrap();
        assert_eq!(
            manager.get_users().await,
            [UserIdentifier::ROOT, user].as_slice()
        );
        assert_eq!(
            manager.get_groups().await,
            [GroupIdentifier::ROOT, private, other].as_slice()
        );

        manager.set_login_disabled(user, true).await.unwrap();
        assert!(manager.is_login_disabled(user).await.unwrap());
        assert_eq!(
            manager
                .set_login_disabled(UserIdentifier::new(5), true)
                .await,
            Err(Error::InvalidUserIdentifier)
        );

        manager.remove_from_group(user, other).await.unwrap();
        manager.remove_from_group(user, other).await.unwrap();
        assert!(!manager.is_in_group(user, other));
        assert_eq!(
            manager
                .remove_from_group(user, GroupIdentifier::new(9))
                .await,
            Err(Error::InvalidGroupIdentifier)
        );

        manager.add_to_group(user, other).await.unwrap();
        manager.remove_user(user).await.unwrap();
        assert!(!manager.exists_user(user).await.unwrap());
        assert!(manager.get_group_users(private).await.unwrap().is_empty());
        assert!(manager.get_group_users(other).await.unwrap().is_empty());
        assert_eq!(
            manager.remove_user(user).await,
            Err(Error::InvalidUserIdentifier)
        );
        assert_eq!(
            manager.remove_user(UserIdentifier::ROOT).await,
            Err(Error::InvalidUserIdentifier)
        );
    }
}
