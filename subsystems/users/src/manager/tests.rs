extern crate std;

use super::*;
use crate::names::ADMINISTRATOR_GROUP_NAME;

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
    assert!(manager.is_in_group(identifier, group_id).await);
}

#[test]
async fn get_group_identifier() {
    let manager = Manager::new();
    let group_id = GroupIdentifier::new(1000);
    manager
        .add_group(group_id, ADMINISTRATOR_GROUP_NAME, &[])
        .await
        .unwrap();
    assert_eq!(
        manager.get_group_identifier(ADMINISTRATOR_GROUP_NAME).await,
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
async fn check_credentials() {
    let manager = Manager::new();
    let user_name = "Frank";
    let password = "password123";
    assert!(manager.check_credentials(user_name, password));
}
