use alloc::string::ToString;
extern crate std;

use super::*;
use crate::names::{SUDO_GROUP_IDENTIFIER, SUDO_GROUP_NAME};

use task::test;

#[test]
async fn create_user() {
    let manager = Manager::new();
    let user_name = "Alice";
    let identifier = UserIdentifier::new(1000);
    manager
        .add_user(identifier, user_name, GroupIdentifier::ROOT, "/users/test")
        .await
        .unwrap();
    assert!(manager.exists_user(identifier).await.unwrap());
}

#[test]
async fn create_user_with_login_state() {
    let manager = Manager::new();
    let identifier = UserIdentifier::new(1000);
    manager
        .add_user_with_login_state(
            identifier,
            "service",
            GroupIdentifier::ROOT,
            "/users/service",
            true,
        )
        .await
        .unwrap();
    assert_eq!(manager.is_login_disabled(identifier).await, Ok(true));
}

#[test]
async fn create_user_with_restored_primary_group_membership() {
    let manager = Manager::new();
    let user = UserIdentifier::new(42);
    let group = GroupIdentifier::new(1000);
    manager.add_group(group, "saved", &[user]).await.unwrap();
    assert_eq!(
        manager.add_user(user, "bob", group, "/users/bob").await,
        Ok(())
    );
    assert_eq!(manager.get_user_name(user).await.unwrap(), "bob");
    assert_eq!(manager.get_group_users(group).await.unwrap(), [user]);
    assert_eq!(
        manager.add_user(user, "bob", group, "/users/bob").await,
        Err(Error::DuplicateUserIdentifier)
    );
}

#[test]
async fn create_user_duplicate() {
    let user_name_1 = "Alice";
    let user_name_2 = "Bob";

    let identifier_1 = UserIdentifier::new(1000);
    let identifier_2 = UserIdentifier::new(1001);

    // Same identifier
    let manager = Manager::new();

    manager
        .add_user(
            identifier_1,
            user_name_1,
            GroupIdentifier::ROOT,
            "/users/test",
        )
        .await
        .unwrap();

    let result = manager
        .add_user(
            identifier_1,
            user_name_2,
            GroupIdentifier::ROOT,
            "/users/test",
        )
        .await;
    assert_eq!(result, Err(Error::DuplicateUserIdentifier));

    // Same name
    let manager = Manager::new();

    manager
        .add_user(
            identifier_1,
            user_name_1,
            GroupIdentifier::ROOT,
            "/users/test",
        )
        .await
        .unwrap();

    let result = manager
        .add_user(
            identifier_2,
            user_name_1,
            GroupIdentifier::ROOT,
            "/users/test",
        )
        .await;
    assert_eq!(result, Err(Error::DuplicateUserName));

    // Same name and identifier
    let manager = Manager::new();

    manager
        .add_user(
            identifier_1,
            user_name_1,
            GroupIdentifier::ROOT,
            "/users/test",
        )
        .await
        .unwrap();

    manager
        .add_user(
            identifier_1,
            user_name_1,
            GroupIdentifier::ROOT,
            "/users/test",
        )
        .await
        .unwrap_err();
}

#[test]
async fn create_group() {
    let manager = Manager::new();
    let group_name = "Developers";
    let group_id = GroupIdentifier::new(1000);
    let result = manager.add_group(group_id, group_name, &[]).await;
    assert!(result.is_ok());
    assert!(manager.exists_group(group_id).await.unwrap());
}

#[test]
async fn create_group_duplicate() {
    let group_name_1 = "Developers";
    let group_name_2 = "Testers";

    let group_id_1 = GroupIdentifier::new(1000);
    let group_id_2 = GroupIdentifier::new(1001);

    // Same identifier
    let manager = Manager::new();

    manager
        .add_group(group_id_1, group_name_1, &[])
        .await
        .unwrap();

    let result = manager.add_group(group_id_1, group_name_2, &[]).await;
    assert_eq!(result, Err(Error::DuplicateGroupIdentifier));

    // Same name
    let manager = Manager::new();

    manager
        .add_group(group_id_1, group_name_1, &[])
        .await
        .unwrap();

    let result = manager.add_group(group_id_2, group_name_1, &[]).await;
    assert_eq!(result, Err(Error::DuplicateGroupName));

    // Same name and identifier
    let manager = Manager::new();

    manager
        .add_group(group_id_1, group_name_1, &[])
        .await
        .unwrap();

    manager
        .add_group(group_id_1, group_name_1, &[])
        .await
        .unwrap_err();
}

#[test]
async fn is_root() {
    let root_id = UserIdentifier::ROOT;
    assert!(Manager::is_root(root_id));
    assert!(!Manager::is_root(UserIdentifier::new(1000)));
    assert_eq!(
        Manager::new().is_login_disabled(UserIdentifier::ROOT).await,
        Ok(false)
    );
}

#[test]
async fn login_state_for_unknown_user_is_rejected() {
    assert_eq!(
        Manager::new()
            .is_login_disabled(UserIdentifier::new(1000))
            .await,
        Err(Error::InvalidUserIdentifier)
    );
}

#[test]
async fn is_in_group() {
    let manager = Manager::new();
    let user_name = "Bob";
    let identifier = UserIdentifier::new(1000);
    manager
        .add_user(identifier, user_name, GroupIdentifier::ROOT, "/users/test")
        .await
        .unwrap();
    let group_name = "Admins";
    let group_id = GroupIdentifier::new(1000);

    manager.add_group(group_id, group_name, &[]).await.unwrap();
    manager.add_to_group(identifier, group_id).await.unwrap();
    assert!(manager.is_in_group(identifier, group_id));
}

#[test]
async fn get_group_identifier() {
    let manager = Manager::new();
    let group_id = SUDO_GROUP_IDENTIFIER;
    manager
        .add_group(group_id, SUDO_GROUP_NAME, &[])
        .await
        .unwrap();
    assert_eq!(
        manager.get_group_identifier(SUDO_GROUP_NAME).await,
        Ok(group_id)
    );
    assert_eq!(
        manager.get_group_identifier("root").await,
        Ok(GroupIdentifier::ROOT)
    );
    assert_eq!(
        manager.get_group_identifier("missing").await,
        Err(Error::InvalidGroupIdentifier)
    );
}

#[test]
async fn private_group_allocation_skips_existing_and_reserved_identifiers() {
    let manager = Manager::new();
    for identifier in 1..SUDO_GROUP_IDENTIFIER.as_u16() {
        manager
            .add_group(
                GroupIdentifier::new(identifier),
                &identifier.to_string(),
                &[],
            )
            .await
            .unwrap();
    }
    let available = SUDO_GROUP_IDENTIFIER.as_u16() + 1;
    assert_eq!(
        manager.get_new_private_user_identifier().await,
        Ok(UserIdentifier::new(available))
    );
    assert_eq!(
        manager.get_new_group_identifier().await,
        Ok(GroupIdentifier::new(available))
    );
}

#[test]
async fn get_user_groups() {
    let manager = Manager::new();

    let user_name = "Charlie";
    let identifier = UserIdentifier::new(1000);
    manager
        .add_user(identifier, user_name, GroupIdentifier::ROOT, "/users/test")
        .await
        .unwrap();
    let group_name1 = "TeamA";
    let group_id1 = GroupIdentifier::new(1000);

    manager
        .add_group(group_id1, group_name1, &[])
        .await
        .unwrap();
    let group_name2 = "TeamB";
    let group_id2 = GroupIdentifier::new(1001);

    manager
        .add_group(group_id2, group_name2, &[])
        .await
        .unwrap();
    manager.add_to_group(identifier, group_id1).await.unwrap();
    manager.add_to_group(identifier, group_id2).await.unwrap();
    let groups = manager.get_user_groups(identifier).await.unwrap();

    assert_eq!(groups.len(), 3);
    assert!(
        groups.contains(&group_id1)
            && groups.contains(&group_id2)
            && groups.contains(&GroupIdentifier::ROOT)
    );
}

#[test]
async fn get_group_name() {
    let manager = Manager::new();
    let group_name = "QA";
    let group_id = GroupIdentifier::new(1000);
    manager.add_group(group_id, group_name, &[]).await.unwrap();
    let retrieved_name = manager.get_group_name(group_id).await.unwrap();
    assert_eq!(group_name, retrieved_name);
}

#[test]
async fn get_group_users() {
    let manager = Manager::new();
    let user_name = "Dave";
    let identifier = UserIdentifier::new(1000);
    manager
        .add_user(identifier, user_name, GroupIdentifier::ROOT, "/users/test")
        .await
        .unwrap();
    let group_name = "Engineers";
    let group_id = GroupIdentifier::new(1000);
    manager.add_group(group_id, group_name, &[]).await.unwrap();
    manager.add_to_group(identifier, group_id).await.unwrap();
    let users = manager.get_group_users(group_id).await.unwrap();
    assert_eq!(users.len(), 1);
    assert!(users.contains(&identifier));
}

#[test]
async fn get_user_name() {
    let manager = Manager::new();
    let user_name = "Eve";
    let identifier = UserIdentifier::new(1000);
    manager
        .add_user(identifier, user_name, GroupIdentifier::ROOT, "/users/test")
        .await
        .unwrap();
    let retrieved_name = manager.get_user_name(identifier).await.unwrap();
    assert_eq!(user_name, retrieved_name);
}

#[test]
async fn homes_are_recorded_and_kept_across_renames() {
    let manager = Manager::new();
    assert_eq!(
        manager.get_user_home(UserIdentifier::ROOT).await.unwrap(),
        ROOT_HOME
    );
    let alice = UserIdentifier::new(1000);
    let bob = UserIdentifier::new(1001);
    manager
        .add_user(alice, "alice", GroupIdentifier::ROOT, "/users/alice")
        .await
        .unwrap();
    manager
        .add_user(bob, "bob", GroupIdentifier::ROOT, "/users/1001")
        .await
        .unwrap();
    assert_eq!(manager.get_user_home(bob).await.unwrap(), "/users/1001");
    assert!(manager.is_user_home("/users/alice").await);
    assert!(!manager.is_user_home("/users/alicia").await);

    assert_eq!(
        manager.rename_user(alice, "bob").await,
        Err(Error::DuplicateUserName)
    );
    manager.rename_user(alice, "alicia").await.unwrap();
    assert_eq!(manager.get_user_name(alice).await.unwrap(), "alicia");
    assert_eq!(manager.get_user_identifier("alicia").await, Ok(alice));
    assert!(manager.get_user_identifier("alice").await.is_err());
    assert_eq!(manager.get_user_home(alice).await.unwrap(), "/users/alice");
    // Renaming to the current name is a no-op rather than a duplicate.
    manager.rename_user(alice, "alicia").await.unwrap();
    assert_eq!(
        manager
            .rename_user(UserIdentifier::new(4242), "nobody")
            .await,
        Err(Error::InvalidUserIdentifier)
    );
}

#[test]
async fn add_user_with_a_missing_primary_group_does_not_register_the_user() {
    let manager = Manager::new();
    let user = UserIdentifier::new(1000);
    let missing_group = GroupIdentifier::new(2000);

    assert_eq!(
        manager
            .add_user(user, "alice", missing_group, "/users/alice")
            .await,
        Err(Error::InvalidGroupIdentifier)
    );
    assert!(!manager.exists_user(user).await.unwrap());
    assert_eq!(
        manager.get_user_identifier("alice").await,
        Err(Error::InvalidUserIdentifier)
    );

    // The same identifier and name work once the group exists.
    manager
        .add_group(missing_group, "staff", &[])
        .await
        .unwrap();
    assert_eq!(
        manager
            .add_user(user, "alice", missing_group, "/users/alice")
            .await,
        Ok(())
    );
    assert!(manager.is_in_group(user, missing_group));
}

#[test]
async fn add_to_group_is_idempotent_for_a_member() {
    let manager = Manager::new();
    let user = UserIdentifier::new(1000);
    let group = GroupIdentifier::new(2000);
    manager.add_group(group, "staff", &[]).await.unwrap();
    manager
        .add_user(user, "alice", GroupIdentifier::ROOT, "/users/alice")
        .await
        .unwrap();

    assert_eq!(manager.add_to_group(user, group).await, Ok(()));
    assert_eq!(manager.add_to_group(user, group).await, Ok(()));
    assert_eq!(manager.get_group_users(group).await.unwrap(), [user]);

    // The primary group membership is also a membership.
    assert_eq!(
        manager.add_to_group(user, GroupIdentifier::ROOT).await,
        Ok(())
    );
}

#[test]
async fn add_to_group_rejects_a_missing_group() {
    let manager = Manager::new();
    assert_eq!(
        manager
            .add_to_group(UserIdentifier::new(1000), GroupIdentifier::new(2000))
            .await,
        Err(Error::InvalidGroupIdentifier)
    );
}

#[test]
async fn identifier_allocation_never_returns_the_maximum_identifier() {
    // 65535 is reserved: it is the `(uid_t)-1` "no identifier" value of POSIX.
    let manager = Manager::new();
    assert_eq!(
        manager.get_new_user_identifier().await,
        Ok(UserIdentifier::MINIMUM)
    );

    manager.write(|inner| {
        for identifier in UserIdentifier::MINIMUM.as_u16()..UserIdentifier::MAXIMUM.as_u16() {
            inner.users.insert(
                UserIdentifier::new(identifier),
                InternalUser {
                    name: String::new(),
                    primary_group: GroupIdentifier::ROOT,
                    login_disabled: false,
                    home: String::new(),
                },
            );
        }
        for identifier in GroupIdentifier::MINIMUM.as_u16()..GroupIdentifier::MAXIMUM.as_u16() {
            inner.groups.insert(
                GroupIdentifier::new(identifier),
                InternalGroup {
                    name: String::new(),
                    users: Set::new(),
                },
            );
        }
    });

    assert_eq!(
        manager.get_new_user_identifier().await,
        Err(Error::TooManyUsers)
    );
    assert_eq!(
        manager.get_new_group_identifier().await,
        Err(Error::TooManyGroups)
    );
}

#[test]
async fn membership_lookup_reports_only_recorded_members() {
    let manager = Manager::new();
    let staff = GroupIdentifier::new(2000);
    let guests = GroupIdentifier::new(2001);
    let member = UserIdentifier::new(1000);
    let primary_member = UserIdentifier::new(1001);
    let stranger = UserIdentifier::new(1002);
    manager.add_group(staff, "staff", &[]).await.unwrap();
    manager.add_group(guests, "guests", &[]).await.unwrap();
    manager
        .add_user(member, "member", guests, "/users/member")
        .await
        .unwrap();
    manager
        .add_user(primary_member, "primary", staff, "/users/primary")
        .await
        .unwrap();
    manager
        .add_user(stranger, "stranger", guests, "/users/stranger")
        .await
        .unwrap();

    // A user is a member of its primary group and of no other group.
    assert!(manager.is_in_group(primary_member, staff));
    assert!(!manager.is_in_group(primary_member, guests));
    assert!(!manager.is_in_group(member, staff));

    // A later addition counts from the next lookup.
    manager.add_to_group(member, staff).await.unwrap();
    assert!(manager.is_in_group(member, staff));
    assert!(manager.is_in_group(member, guests));
    assert!(!manager.is_in_group(stranger, staff));

    // The root user has no recorded membership, not even in the root group, and
    // an absent group has no members.
    assert!(!manager.is_in_group(UserIdentifier::ROOT, GroupIdentifier::ROOT));
    assert!(!manager.is_in_group(UserIdentifier::ROOT, staff));
    assert!(!manager.is_in_group(member, GroupIdentifier::new(4242)));

    assert_eq!(manager.get_user_primary_group(member), Ok(guests));
    assert_eq!(manager.get_user_primary_group(primary_member), Ok(staff));
    assert_eq!(
        manager.get_user_primary_group(UserIdentifier::new(4242)),
        Err(Error::InvalidUserIdentifier)
    );
}

/// A lookup that runs while another thread changes the registry still gives the
/// recorded answer. A lookup that reports "not a member" when the lock is busy
/// would select the wrong permission class in the virtual file system.
#[core::prelude::v1::test]
fn membership_lookup_is_exact_while_another_thread_changes_the_registry() {
    let manager = Manager::new();
    let staff = GroupIdentifier::new(2000);
    let member = UserIdentifier::new(1000);
    let stranger = UserIdentifier::new(1001);
    task::block_on(async {
        manager.add_group(staff, "staff", &[member]).await.unwrap();
        manager
            .add_user(member, "member", staff, "/users/member")
            .await
            .unwrap();
    });

    std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            for round in 0..2_000_u16 {
                let group = GroupIdentifier::new(3000 + round % 8);
                task::block_on(async {
                    manager.add_group(group, "temporary", &[]).await.unwrap();
                    manager
                        .rename_user(member, if round % 2 == 0 { "first" } else { "second" })
                        .await
                        .unwrap();
                    manager.remove_group(group).await.unwrap();
                });
            }
        });
        let mut lookups = 0_u32;
        while !writer.is_finished() || lookups < 1_000 {
            assert!(manager.is_in_group(member, staff));
            assert!(!manager.is_in_group(stranger, staff));
            assert_eq!(manager.get_user_primary_group(member), Ok(staff));
            lookups += 1;
        }
    });
}

#[test]
async fn group_members_are_sorted_and_unique() {
    let manager = Manager::new();
    let group = GroupIdentifier::new(1000);
    let members = [
        UserIdentifier::new(1003),
        UserIdentifier::new(1001),
        UserIdentifier::new(1003),
        UserIdentifier::new(1002),
    ];
    manager
        .add_group(group, "unsorted", &members)
        .await
        .unwrap();
    manager
        .add_to_group(UserIdentifier::new(1000), group)
        .await
        .unwrap();
    manager
        .add_to_group(UserIdentifier::new(1002), group)
        .await
        .unwrap();

    assert_eq!(
        manager.get_group_users(group).await.unwrap(),
        [1000, 1001, 1002, 1003].map(UserIdentifier::new)
    );
    assert!(manager.is_in_group(UserIdentifier::new(1001), group));
    assert!(!manager.is_in_group(UserIdentifier::new(1004), group));
}

#[test]
async fn tables_keep_identifier_order_after_insertions_and_removals() {
    let manager = Manager::new();
    let user = UserIdentifier::new(1000);
    for identifier in [1003, 1001, 1002] {
        manager
            .add_group(
                GroupIdentifier::new(identifier),
                &alloc::format!("group{identifier}"),
                &[user],
            )
            .await
            .unwrap();
    }
    manager
        .remove_group(GroupIdentifier::new(1002))
        .await
        .unwrap_err();
    manager
        .add_group(GroupIdentifier::new(1004), "empty", &[])
        .await
        .unwrap();
    manager
        .remove_group(GroupIdentifier::new(1004))
        .await
        .unwrap();

    let groups: alloc::vec::Vec<_> = manager
        .get_user_groups(user)
        .await
        .unwrap()
        .into_iter()
        .collect();
    assert_eq!(groups, [1001, 1002, 1003].map(GroupIdentifier::new));
    assert!(
        !manager
            .exists_group(GroupIdentifier::new(1004))
            .await
            .unwrap()
    );

    for (identifier, name) in [(2, "b"), (1, "a")] {
        manager
            .add_user(
                UserIdentifier::new(identifier),
                name,
                GroupIdentifier::ROOT,
                "/users/test",
            )
            .await
            .unwrap();
    }
    assert_eq!(
        manager.get_user_identifier("a").await.unwrap(),
        UserIdentifier::new(1)
    );
    assert_eq!(
        manager.get_new_user_identifier().await.unwrap(),
        UserIdentifier::new(3)
    );
}
