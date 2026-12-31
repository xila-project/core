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
        .unwrap();
    assert!(manager.exists_user(identifier).unwrap());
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
        .unwrap();
    assert_eq!(manager.is_login_disabled(identifier), Ok(true));
}

#[test]
async fn create_user_with_restored_primary_group_membership() {
    let manager = Manager::new();
    let user = UserIdentifier::new(42);
    let group = GroupIdentifier::new(1000);
    manager.add_group(group, "saved", &[user]).unwrap();
    assert_eq!(manager.add_user(user, "bob", group, "/users/bob"), Ok(()));
    assert_eq!(manager.get_user_name(user).unwrap(), "bob");
    assert_eq!(manager.get_group_users(group).unwrap(), [user]);
    assert_eq!(
        manager.add_user(user, "bob", group, "/users/bob"),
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
        .unwrap();

    let result = manager.add_user(
        identifier_1,
        user_name_2,
        GroupIdentifier::ROOT,
        "/users/test",
    );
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
        .unwrap();

    let result = manager.add_user(
        identifier_2,
        user_name_1,
        GroupIdentifier::ROOT,
        "/users/test",
    );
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
        .unwrap();

    manager
        .add_user(
            identifier_1,
            user_name_1,
            GroupIdentifier::ROOT,
            "/users/test",
        )
        .unwrap_err();
}

#[test]
async fn create_group() {
    let manager = Manager::new();
    let group_name = "Developers";
    let group_id = GroupIdentifier::new(1000);
    let result = manager.add_group(group_id, group_name, &[]);
    assert!(result.is_ok());
    assert!(manager.exists_group(group_id).unwrap());
}

#[test]
async fn create_group_duplicate() {
    let group_name_1 = "Developers";
    let group_name_2 = "Testers";

    let group_id_1 = GroupIdentifier::new(1000);
    let group_id_2 = GroupIdentifier::new(1001);

    // Same identifier
    let manager = Manager::new();

    manager.add_group(group_id_1, group_name_1, &[]).unwrap();

    let result = manager.add_group(group_id_1, group_name_2, &[]);
    assert_eq!(result, Err(Error::DuplicateGroupIdentifier));

    // Same name
    let manager = Manager::new();

    manager.add_group(group_id_1, group_name_1, &[]).unwrap();

    let result = manager.add_group(group_id_2, group_name_1, &[]);
    assert_eq!(result, Err(Error::DuplicateGroupName));

    // Same name and identifier
    let manager = Manager::new();

    manager.add_group(group_id_1, group_name_1, &[]).unwrap();

    manager
        .add_group(group_id_1, group_name_1, &[])
        .unwrap_err();
}

#[test]
async fn is_root() {
    let root_id = UserIdentifier::ROOT;
    assert!(Manager::is_root(root_id));
    assert!(!Manager::is_root(UserIdentifier::new(1000)));
    assert_eq!(
        Manager::new().is_login_disabled(UserIdentifier::ROOT),
        Ok(false)
    );
}

#[test]
async fn administrators_are_root_and_the_members_of_sudo() {
    let user = UserIdentifier::new(1000);
    let manager = Manager::new();
    assert!(manager.is_administrator(UserIdentifier::ROOT));
    assert!(!manager.is_administrator(user));

    manager
        .add_group(GroupIdentifier::new(1001), "audio", &[user])
        .unwrap();
    assert!(!manager.is_administrator(user));
    manager.add_to_group(user, SUDO_GROUP_IDENTIFIER).unwrap();
    assert!(manager.is_administrator(user));
}

#[test]
async fn login_state_for_unknown_user_is_rejected() {
    assert_eq!(
        Manager::new().is_login_disabled(UserIdentifier::new(1000)),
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
        .unwrap();
    let group_name = "Admins";
    let group_id = GroupIdentifier::new(1000);

    manager.add_group(group_id, group_name, &[]).unwrap();
    manager.add_to_group(identifier, group_id).unwrap();
    assert!(manager.is_in_group(identifier, group_id));
}

#[test]
async fn get_group_identifier() {
    let manager = Manager::new();
    assert_eq!(
        manager.get_group_identifier(SUDO_GROUP_NAME),
        Ok(SUDO_GROUP_IDENTIFIER)
    );
    assert_eq!(
        manager.get_group_identifier("root"),
        Ok(GroupIdentifier::ROOT)
    );
    assert_eq!(
        manager.get_group_identifier("missing"),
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
            .unwrap();
    }
    let available = SUDO_GROUP_IDENTIFIER.as_u16() + 1;
    assert_eq!(
        manager.get_new_private_user_identifier(&[]),
        Ok(UserIdentifier::new(available))
    );
    for (reserved, expected) in [(500, available), (available, available + 1)] {
        assert_eq!(
            manager.get_new_group_identifier(&[UserIdentifier::new(reserved)]),
            Ok(GroupIdentifier::new(expected))
        );
    }
}

#[test]
async fn get_user_groups() {
    let manager = Manager::new();

    let user_name = "Charlie";
    let identifier = UserIdentifier::new(1000);
    manager
        .add_user(identifier, user_name, GroupIdentifier::ROOT, "/users/test")
        .unwrap();
    let group_name1 = "TeamA";
    let group_id1 = GroupIdentifier::new(1000);

    manager.add_group(group_id1, group_name1, &[]).unwrap();
    let group_name2 = "TeamB";
    let group_id2 = GroupIdentifier::new(1001);

    manager.add_group(group_id2, group_name2, &[]).unwrap();
    manager.add_to_group(identifier, group_id1).unwrap();
    manager.add_to_group(identifier, group_id2).unwrap();
    let groups = manager.get_user_groups(identifier).unwrap();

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
    manager.add_group(group_id, group_name, &[]).unwrap();
    let retrieved_name = manager.get_group_name(group_id).unwrap();
    assert_eq!(group_name, retrieved_name);
}

#[test]
async fn get_group_users() {
    let manager = Manager::new();
    let user_name = "Dave";
    let identifier = UserIdentifier::new(1000);
    manager
        .add_user(identifier, user_name, GroupIdentifier::ROOT, "/users/test")
        .unwrap();
    let group_name = "Engineers";
    let group_id = GroupIdentifier::new(1000);
    manager.add_group(group_id, group_name, &[]).unwrap();
    manager.add_to_group(identifier, group_id).unwrap();
    let users = manager.get_group_users(group_id).unwrap();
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
        .unwrap();
    let retrieved_name = manager.get_user_name(identifier).unwrap();
    assert_eq!(user_name, retrieved_name);
}

#[test]
async fn homes_are_recorded_and_kept_across_renames() {
    let manager = Manager::new();
    assert_eq!(
        manager.get_user_home(UserIdentifier::ROOT).unwrap(),
        ROOT_HOME
    );
    let alice = UserIdentifier::new(1000);
    let bob = UserIdentifier::new(1001);
    manager
        .add_user(alice, "alice", GroupIdentifier::ROOT, "/users/alice")
        .unwrap();
    manager
        .add_user(bob, "bob", GroupIdentifier::ROOT, "/users/1001")
        .unwrap();
    assert_eq!(manager.get_user_home(bob).unwrap(), "/users/1001");
    assert!(manager.is_user_home("/users/alice"));
    assert!(!manager.is_user_home("/users/alicia"));

    assert_eq!(
        manager.rename_user(alice, "bob"),
        Err(Error::DuplicateUserName)
    );
    manager.rename_user(alice, "alicia").unwrap();
    assert_eq!(manager.get_user_name(alice).unwrap(), "alicia");
    assert_eq!(manager.get_user_identifier("alicia"), Ok(alice));
    assert!(manager.get_user_identifier("alice").is_err());
    assert_eq!(manager.get_user_home(alice).unwrap(), "/users/alice");
    // Renaming to the current name is a no-op rather than a duplicate.
    manager.rename_user(alice, "alicia").unwrap();
    assert_eq!(
        manager.rename_user(UserIdentifier::new(4242), "nobody"),
        Err(Error::InvalidUserIdentifier)
    );
}

#[test]
async fn add_user_with_a_missing_primary_group_does_not_register_the_user() {
    let manager = Manager::new();
    let user = UserIdentifier::new(1000);
    let missing_group = GroupIdentifier::new(2000);

    assert_eq!(
        manager.add_user(user, "alice", missing_group, "/users/alice"),
        Err(Error::InvalidGroupIdentifier)
    );
    assert!(!manager.exists_user(user).unwrap());
    assert_eq!(
        manager.get_user_identifier("alice"),
        Err(Error::InvalidUserIdentifier)
    );

    // The same identifier and name work once the group exists.
    manager.add_group(missing_group, "staff", &[]).unwrap();
    assert_eq!(
        manager.add_user(user, "alice", missing_group, "/users/alice"),
        Ok(())
    );
    assert!(manager.is_in_group(user, missing_group));
}

#[test]
async fn add_to_group_is_idempotent_for_a_member() {
    let manager = Manager::new();
    let user = UserIdentifier::new(1000);
    let group = GroupIdentifier::new(2000);
    manager.add_group(group, "staff", &[]).unwrap();
    manager
        .add_user(user, "alice", GroupIdentifier::ROOT, "/users/alice")
        .unwrap();

    assert_eq!(manager.add_to_group(user, group), Ok(()));
    assert_eq!(manager.add_to_group(user, group), Ok(()));
    assert_eq!(manager.get_group_users(group).unwrap(), [user]);

    // The primary group membership is also a membership.
    assert_eq!(manager.add_to_group(user, GroupIdentifier::ROOT), Ok(()));
}

#[test]
async fn a_service_has_a_reserved_user_and_group() {
    let manager = Manager::new();
    let user = UserIdentifier::SERVICE_MINIMUM;
    let group = GroupIdentifier::new(user.as_u16());
    let (name, home) = ("service.example", "/users/service.example");

    // No account or group record gets a reserved identifier.
    assert_eq!(
        manager.register_user(user, "alice", "/users/alice", false, false),
        Err(Error::DuplicateUserIdentifier)
    );
    let offline = GroupIdentifier::OFFLINE_SERVICES;
    for reserved in [group, GroupIdentifier::NETWORK_CLIENTS, offline] {
        assert_eq!(
            manager.add_group(reserved, "staff", &[]),
            Err(Error::DuplicateGroupIdentifier)
        );
    }
    // A service gets no other identifier.
    assert_eq!(
        manager.register_service(UserIdentifier::new(1000), name, home),
        Err(Error::InvalidUserIdentifier)
    );

    manager.register_service(user, name, home).unwrap();
    assert!(manager.is_in_group(user, offline));
    for _ in 0..2 {
        manager.register_service(user, name, home).unwrap();
        manager.add_network_client(user).unwrap();
    }
    assert!(!manager.is_in_group(user, offline));
    assert!(!manager.is_in_group(UserIdentifier::new(1000), offline));
    assert_eq!(manager.get_user_primary_group(user), Ok(group));
    assert_eq!(manager.is_login_disabled(user), Ok(true));
    assert!(manager.is_in_group(user, GroupIdentifier::NETWORK_CLIENTS));

    // Two packages never share an identifier.
    assert_eq!(
        manager.register_service(user, "service.other", "/users/service.other"),
        Err(Error::DuplicateGroupIdentifier)
    );
}

#[test]
async fn add_to_group_rejects_a_missing_group() {
    let manager = Manager::new();
    assert_eq!(
        manager.add_to_group(UserIdentifier::new(1000), GroupIdentifier::new(2000)),
        Err(Error::InvalidGroupIdentifier)
    );
}

#[test]
async fn identifier_allocation_never_returns_the_maximum_identifier() {
    // 65535 is reserved: it is the `(uid_t)-1` "no identifier" value of POSIX.
    let manager = Manager::new();
    assert_eq!(
        manager.get_new_user_identifier(),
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

    assert_eq!(manager.get_new_user_identifier(), Err(Error::TooManyUsers));
    assert_eq!(
        manager.get_new_group_identifier(&[]),
        Err(Error::TooManyGroups)
    );
}

#[test]
async fn maximum_identifier_is_refused_for_users_and_groups() {
    let manager = Manager::new();
    let group = GroupIdentifier::new(1000);
    manager.add_group(group, "staff", &[]).unwrap();

    assert_eq!(
        manager.add_user(
            UserIdentifier::MAXIMUM,
            "alice",
            GroupIdentifier::ROOT,
            "/users/alice"
        ),
        Err(Error::InvalidUserIdentifier)
    );
    assert_eq!(
        manager.add_user_with_login_state(
            UserIdentifier::MAXIMUM,
            "alice",
            GroupIdentifier::ROOT,
            "/users/alice",
            true
        ),
        Err(Error::InvalidUserIdentifier)
    );
    assert_eq!(
        manager.register_user(
            UserIdentifier::MAXIMUM,
            "alice",
            "/users/alice",
            false,
            false
        ),
        Err(Error::InvalidUserIdentifier)
    );
    assert!(!manager.exists_user(UserIdentifier::MAXIMUM).unwrap());
    assert_eq!(
        manager.get_user_identifier("alice"),
        Err(Error::InvalidUserIdentifier)
    );
    assert!(!manager.has_persistent_accounts());

    assert_eq!(
        manager.add_group(GroupIdentifier::MAXIMUM, "guests", &[]),
        Err(Error::InvalidGroupIdentifier)
    );
    assert!(!manager.exists_group(GroupIdentifier::MAXIMUM).unwrap());
    assert_eq!(
        manager.get_group_identifier("guests"),
        Err(Error::InvalidGroupIdentifier)
    );
}

#[test]
async fn new_user_identifier_follows_the_largest_in_use_after_deletion() {
    let manager = Manager::new();
    for (identifier, name) in [(1, "alice"), (2, "bob"), (3, "charlie")] {
        manager
            .add_user(
                UserIdentifier::new(identifier),
                name,
                GroupIdentifier::ROOT,
                "/users/test",
            )
            .unwrap();
    }
    manager.write(|inner| {
        inner.users.remove(&UserIdentifier::new(2));
    });

    assert_eq!(
        manager.get_new_user_identifier(),
        Ok(UserIdentifier::new(4))
    );
    assert_eq!(
        manager.get_new_private_user_identifier(&[]),
        Ok(UserIdentifier::new(4))
    );
    assert_eq!(
        manager.get_new_private_user_identifier(&[UserIdentifier::new(10)]),
        Ok(UserIdentifier::new(11))
    );

    // Deleting the largest identifier allows the next account to reuse it. Only
    // the identifier 1 stays in use.
    manager.write(|inner| {
        inner.users.remove(&UserIdentifier::new(3));
    });
    assert_eq!(
        manager.get_new_user_identifier(),
        Ok(UserIdentifier::new(2))
    );
}

#[test]
async fn new_user_identifier_ignores_service_and_sudo_identifiers() {
    let manager = Manager::new();
    assert_eq!(
        manager.get_new_private_user_identifier(&[]),
        Ok(UserIdentifier::MINIMUM)
    );

    manager
        .add_user(
            UserIdentifier::new(2),
            "bob",
            GroupIdentifier::ROOT,
            "/users/bob",
        )
        .unwrap();
    manager
        .register_service(
            UserIdentifier::SERVICE_MINIMUM,
            "service.first",
            "/users/service.first",
        )
        .unwrap();
    manager
        .register_service(
            UserIdentifier::SERVICE_MAXIMUM,
            "service.last",
            "/users/service.last",
        )
        .unwrap();
    manager
        .add_network_client(UserIdentifier::SERVICE_MINIMUM)
        .unwrap();

    assert_eq!(
        manager.get_new_user_identifier(),
        Ok(UserIdentifier::new(3))
    );
    assert_eq!(
        manager.get_new_private_user_identifier(&[]),
        Ok(UserIdentifier::new(3))
    );
    assert_eq!(
        manager.get_new_private_user_identifier(&[UserIdentifier::SERVICE_MINIMUM]),
        Ok(UserIdentifier::new(3))
    );
}

#[test]
async fn new_user_identifier_falls_back_to_smallest_free_at_service_boundary() {
    let service_start = GroupIdentifier::NETWORK_CLIENTS.as_u16();
    let manager = Manager::new();
    manager
        .add_user(
            UserIdentifier::new(1),
            "alice",
            GroupIdentifier::ROOT,
            "/users/alice",
        )
        .unwrap();
    manager
        .add_user(
            UserIdentifier::new(service_start - 1),
            "last",
            GroupIdentifier::ROOT,
            "/users/last",
        )
        .unwrap();
    assert_eq!(
        manager.get_new_user_identifier(),
        Ok(UserIdentifier::new(2))
    );

    let private_manager = Manager::new();
    private_manager
        .add_user(
            UserIdentifier::new(1),
            "alice",
            GroupIdentifier::ROOT,
            "/users/alice",
        )
        .unwrap();
    private_manager
        .add_group(GroupIdentifier::new(service_start - 1), "last", &[])
        .unwrap();
    assert_eq!(
        private_manager.get_new_private_user_identifier(&[]),
        Ok(UserIdentifier::new(2))
    );

    manager.write(|inner| {
        for identifier in 1..service_start {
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
    });
    assert_eq!(
        manager.get_new_user_identifier(),
        Ok(UserIdentifier::new(
            GroupIdentifier::OFFLINE_SERVICES.as_u16() + 1
        ))
    );

    manager.write(|inner| {
        for identifier in
            (GroupIdentifier::OFFLINE_SERVICES.as_u16() + 1)..UserIdentifier::MAXIMUM.as_u16()
        {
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
    });
    assert_eq!(manager.get_new_user_identifier(), Err(Error::TooManyUsers));
}

#[test]
async fn membership_lookup_reports_only_recorded_members() {
    let manager = Manager::new();
    let staff = GroupIdentifier::new(2000);
    let guests = GroupIdentifier::new(2001);
    let member = UserIdentifier::new(1000);
    let primary_member = UserIdentifier::new(1001);
    let stranger = UserIdentifier::new(1002);
    manager.add_group(staff, "staff", &[]).unwrap();
    manager.add_group(guests, "guests", &[]).unwrap();
    manager
        .add_user(member, "member", guests, "/users/member")
        .unwrap();
    manager
        .add_user(primary_member, "primary", staff, "/users/primary")
        .unwrap();
    manager
        .add_user(stranger, "stranger", guests, "/users/stranger")
        .unwrap();

    // A user is a member of its primary group and of no other group.
    assert!(manager.is_in_group(primary_member, staff));
    assert!(!manager.is_in_group(primary_member, guests));
    assert!(!manager.is_in_group(member, staff));

    // A later addition counts from the next lookup.
    manager.add_to_group(member, staff).unwrap();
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
        manager.add_group(staff, "staff", &[member]).unwrap();
        manager
            .add_user(member, "member", staff, "/users/member")
            .unwrap();
    });

    std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            for round in 0..2_000_u16 {
                let group = GroupIdentifier::new(3000 + round % 8);
                task::block_on(async {
                    manager.add_group(group, "temporary", &[]).unwrap();
                    manager
                        .rename_user(member, if round % 2 == 0 { "first" } else { "second" })
                        .unwrap();
                    manager.remove_group(group).unwrap();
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
    manager.add_group(group, "unsorted", &members).unwrap();
    manager
        .add_to_group(UserIdentifier::new(1000), group)
        .unwrap();
    manager
        .add_to_group(UserIdentifier::new(1002), group)
        .unwrap();

    assert_eq!(
        manager.get_group_users(group).unwrap(),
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
            .unwrap();
    }
    manager
        .remove_group(GroupIdentifier::new(1002))
        .unwrap_err();
    manager
        .add_group(GroupIdentifier::new(1004), "empty", &[])
        .unwrap();
    manager.remove_group(GroupIdentifier::new(1004)).unwrap();

    let groups: alloc::vec::Vec<_> = manager.get_user_groups(user).unwrap().into_iter().collect();
    assert_eq!(groups, [1001, 1002, 1003].map(GroupIdentifier::new));
    assert!(!manager.exists_group(GroupIdentifier::new(1004)).unwrap());

    for (identifier, name) in [(2, "b"), (1, "a")] {
        manager
            .add_user(
                UserIdentifier::new(identifier),
                name,
                GroupIdentifier::ROOT,
                "/users/test",
            )
            .unwrap();
    }
    assert_eq!(
        manager.get_user_identifier("a").unwrap(),
        UserIdentifier::new(1)
    );
    assert_eq!(
        manager.get_new_user_identifier().unwrap(),
        UserIdentifier::new(3)
    );
}

#[test]
async fn an_account_is_registered_with_its_private_group() {
    let manager = Manager::new();
    let user = UserIdentifier::new(1000);
    let group = GroupIdentifier::new(1000);
    let register = |identifier: u16, name, sudo| {
        let identifier = UserIdentifier::new(identifier);
        manager.register_user(identifier, name, "/users/alice", false, sudo)
    };

    // An error changes nothing.
    assert_eq!(register(1000, "sudo", true), Err(Error::DuplicateGroupName));
    assert!(!manager.exists_user(user).unwrap());
    assert!(!manager.exists_group(group).unwrap());
    assert!(!manager.is_administrator(user));
    assert!(!manager.has_persistent_accounts());

    manager
        .add_group(GroupIdentifier::new(5), "staff", &[])
        .unwrap();
    register(1000, "alice", true).unwrap();
    assert!(manager.has_persistent_accounts());
    assert!(manager.is_administrator(user));
    assert_eq!(manager.get_user_primary_group(user), Ok(group));
    assert_eq!(manager.get_group_name(group).unwrap(), "alice");
    assert_eq!(manager.get_group_users(group).unwrap(), [user]);

    for (identifier, name, expected) in [
        (0, "bob", Error::DuplicateUserIdentifier),
        (1000, "bob", Error::DuplicateUserIdentifier),
        (5, "bob", Error::DuplicateGroupIdentifier),
        (
            SUDO_GROUP_IDENTIFIER.as_u16(),
            "bob",
            Error::DuplicateGroupIdentifier,
        ),
        (1001, "alice", Error::DuplicateUserName),
        (1001, "staff", Error::DuplicateGroupName),
    ] {
        assert_eq!(
            manager.check_new_user(UserIdentifier::new(identifier), name),
            Err(expected)
        );
        assert_eq!(register(identifier, name, false), Err(expected));
    }

    // The private group has the name of the account.
    assert_eq!(
        manager.rename_user(user, "staff"),
        Err(Error::DuplicateGroupName)
    );
    assert_eq!(manager.get_user_name(user).unwrap(), "alice");
    manager.rename_user(user, "alicia").unwrap();
    assert_eq!(manager.get_group_name(group).unwrap(), "alicia");
}

#[test]
async fn a_new_account_does_not_get_the_membership_of_a_lost_account() {
    let manager = Manager::new();
    let lost = UserIdentifier::new(1);
    manager
        .add_group(GroupIdentifier::new(100), "staff", &[lost])
        .unwrap();
    manager
        .add_group(
            GroupIdentifier::new(101),
            "other",
            &[UserIdentifier::new(102)],
        )
        .unwrap();
    assert_eq!(
        manager.get_new_private_user_identifier(&[]),
        Ok(UserIdentifier::new(103))
    );
}
