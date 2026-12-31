#![cfg(all(target_os = "linux", feature = "user_management"))]
use core::assert_matches;

use authentication::{
    Context, Error, Result, load_all_users_and_groups,
    management::{
        Account, GroupInformation, add_group_member, create_account, create_group, delete_account,
        delete_group, disable_login, list_accounts, list_groups, remove_group_member,
        rename_account, set_password,
    },
    user::authenticate_user,
};
use core::{
    future::{Future, poll_fn},
    pin::{Pin, pin},
    task::Poll,
};
use file_system::{MemoryDevice, Path, Permissions};
use testing_support::PowerCutDevice;
use users::{
    GroupIdentifier, UserIdentifier,
    names::{SUDO_GROUP_IDENTIFIER, SUDO_GROUP_NAME},
};
use virtual_file_system::{Directory, File};
testing_support::instantiate_global_allocator!();

#[path = "support/mod.rs"]
mod support;
use support::{
    FailingDevice, Failure, check_each_cut, disk, mount, new_password, random_password, read,
    record, record_path, remount, remove, write,
};

async fn link_exists(context: &Context<'_>, path: &str) -> bool {
    context
        .virtual_file_system
        .get_link_statistics(&path)
        .await
        .is_ok()
}

/// A disk with the `sudo` group, an `alice` account in `sudo` and a `bob` account.
async fn fixture() -> (Context<'static>, UserIdentifier, UserIdentifier, String) {
    fixture_with_capacity(512 * 1024).await
}

async fn fixture_with_capacity(
    capacity: usize,
) -> (Context<'static>, UserIdentifier, UserIdentifier, String) {
    let file_system = little_fs::FileSystem::new_format(
        MemoryDevice::<512>::new_static(capacity),
        little_fs::Options::new(256),
    )
    .unwrap();
    let context = mount(file_system, &testing_support::RandomDevice).await;
    let password = random_password(&context).await;
    let (alice, bob) = populate(&context, &password).await;
    (context, alice, bob, password)
}

async fn populate(context: &Context<'static>, password: &str) -> (UserIdentifier, UserIdentifier) {
    load_all_users_and_groups(context).await.unwrap();
    let alice = create_account(context, "alice", password, None, true)
        .await
        .unwrap();
    let bob = create_account(context, "bob", password, None, false)
        .await
        .unwrap();
    (alice, bob)
}

fn copy(context: &Context<'static>) -> Context<'static> {
    Context {
        virtual_file_system: context.virtual_file_system,
        task_manager: context.task_manager,
        users_manager: context.users_manager,
        task: context.task,
    }
}

/// Reload every account into a fresh registry, as a reboot does.
async fn reload(context: &Context<'static>) -> Context<'static> {
    Context {
        users_manager: support::reload(context).await,
        ..copy(context)
    }
}

async fn group(context: &Context<'_>, name: &str) -> GroupIdentifier {
    context.users_manager.get_group_identifier(name).unwrap()
}

#[task::test]
async fn accounts_and_groups_are_listed() {
    let (context, alice, bob, _) = fixture().await;
    let audio = create_group(&context, "audio", None).await.unwrap();
    add_group_member(&context, "audio", "bob").await.unwrap();
    disable_login(&context, "bob").await.unwrap();

    assert_eq!(
        list_accounts(&context).await.unwrap(),
        [
            Account {
                identifier: alice,
                name: "alice".into(),
                primary_group: GroupIdentifier::new(alice.as_u16()),
                supplementary_groups: vec![SUDO_GROUP_IDENTIFIER],
                login_disabled: false,
                password_set: true,
            },
            Account {
                identifier: bob,
                name: "bob".into(),
                primary_group: GroupIdentifier::new(bob.as_u16()),
                supplementary_groups: vec![audio],
                login_disabled: true,
                password_set: false,
            },
        ]
    );
    let groups = list_groups(&context).await;
    let mut names: Vec<_> = groups.iter().map(|group| group.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["alice", "audio", "bob", "root", "sudo"]);
    assert!(groups.contains(&GroupInformation {
        identifier: GroupIdentifier::new(alice.as_u16()),
        name: "alice".into(),
        members: vec![],
    }));
    assert!(groups.contains(&GroupInformation {
        identifier: SUDO_GROUP_IDENTIFIER,
        name: SUDO_GROUP_NAME.into(),
        members: vec![alice],
    }));
    assert!(groups.contains(&GroupInformation {
        identifier: audio,
        name: "audio".into(),
        members: vec![bob],
    }));
}

#[task::test]
async fn account_listing_skips_invalid_records() {
    let (context, alice, bob, _) = fixture().await;
    write(&context, &record_path(bob), "").await;

    let accounts = list_accounts(&context).await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].identifier, alice);
}

#[task::test]
async fn created_accounts_keep_their_sudo_membership_after_a_reload() {
    let (context, alice, bob, password) = fixture().await;
    let boot = reload(&context).await;
    assert!(boot.users_manager.is_in_group(alice, SUDO_GROUP_IDENTIFIER));
    assert!(!boot.users_manager.is_in_group(bob, SUDO_GROUP_IDENTIFIER));
    assert_eq!(
        authenticate_user(&boot, "bob", &password).await.unwrap(),
        bob
    );
}

#[task::test]
async fn deleting_an_account_keeps_its_home_by_default() {
    let (context, _, bob, _) = fixture().await;
    create_group(&context, "audio", None).await.unwrap();
    add_group_member(&context, "audio", "bob").await.unwrap();
    add_group_member(&context, "sudo", "bob").await.unwrap();

    delete_account(&context, "bob", false).await.unwrap();

    assert!(!link_exists(&context, &record_path(bob)).await);
    assert!(link_exists(&context, "/users/bob").await);
    assert!(
        read(&context, "/system/accounts/groups/audio")
            .await
            .contains(r#""users":[]"#)
    );
    let manager = context.users_manager;
    assert!(!manager.exists_user(bob).unwrap());
    assert!(
        !manager
            .exists_group(GroupIdentifier::new(bob.as_u16()))
            .unwrap()
    );
    assert!(!manager.is_in_group(bob, SUDO_GROUP_IDENTIFIER));
    let boot = reload(&context).await;
    assert!(!boot.users_manager.exists_user(bob).unwrap());
    assert!(
        boot.users_manager
            .get_group_users(group(&boot, "audio").await)
            .unwrap()
            .is_empty()
    );
    assert_matches!(
        delete_account(&context, "bob", false).await,
        Err(Error::UnknownAccount)
    );
}

#[task::test]
async fn a_kept_home_goes_to_root() {
    let (context, _, _, password) = fixture().await;
    context
        .virtual_file_system
        .set_permissions(
            context.task,
            "/users/bob",
            Permissions::from_octal(0o755).unwrap(),
        )
        .await
        .unwrap();

    delete_account(&context, "bob", false).await.unwrap();

    let home = context
        .virtual_file_system
        .get_statistics(&"/users/bob")
        .await
        .unwrap();
    assert_eq!(home.user, UserIdentifier::ROOT);
    assert_eq!(home.group, GroupIdentifier::ROOT);
    assert_eq!(home.permissions, Permissions::USER_FULL);
    // The identifier is free again, so only the owner keeps the home closed.
    assert_matches!(
        create_account(&context, "bob", &password, None, false).await,
        Err(Error::UserHomeAlreadyUsed)
    );
}

#[task::test]
async fn deleting_an_account_can_remove_its_home() {
    let (context, _, _, _) = fixture().await;
    let vfs = context.virtual_file_system;
    let task = context.task;
    for path in ["/users/bob/documents", "/users/bob/documents/notes"] {
        Directory::create(vfs, task, path).await.unwrap();
    }
    for path in [
        "/users/bob/readme.md",
        "/users/bob/documents/a.txt",
        "/users/bob/documents/notes/b.txt",
    ] {
        File::write_to_path(vfs, task, path, b"data").await.unwrap();
    }

    let target = "/users/alice/example.txt";
    File::write_to_path(vfs, task, target, b"saved")
        .await
        .unwrap();
    vfs.create_symlink(
        task,
        Path::from_str("/users/alice"),
        Path::from_str("/users/bob/documents/link"),
    )
    .await
    .unwrap();

    delete_account(&context, "bob", true).await.unwrap();
    assert!(!link_exists(&context, "/users/bob").await);
    assert_eq!(read(&context, target).await, "saved");
}

#[task::test]
async fn a_large_home_is_removed_by_a_second_attempt() {
    let (context, _, _, _) = fixture_with_capacity(4 * 1024 * 1024).await;
    let vfs = context.virtual_file_system;
    let task = context.task;
    // More entries than one attempt visits. Small directories keep the test fast.
    for directory in 0..41 {
        let directory = std::format!("/users/bob/{directory}");
        Directory::create(vfs, task, directory.as_str())
            .await
            .unwrap();
        for file in 0..100 {
            let path = std::format!("{directory}/{file}");
            File::write_to_path(vfs, task, path.as_str(), b"")
                .await
                .unwrap();
        }
    }

    assert_matches!(
        delete_account(&context, "bob", true).await,
        Err(Error::HomeRemovalIncomplete)
    );
    assert!(link_exists(&context, "/users/bob").await);
    delete_account(&context, "bob", true).await.unwrap();
    assert!(!link_exists(&context, "/users/bob").await);
}

/// Make nested directories under `top` and one file whose path has the largest
/// length that the file system accepts.
async fn fill_to_the_path_limit(context: &Context<'_>, top: &str) {
    const MAXIMUM_PATH_LENGTH: usize = 4096;
    let vfs = context.virtual_file_system;
    let task = context.task;
    let name = "n".repeat(50);
    let mut path = std::string::String::from(top);
    Directory::create(vfs, task, path.as_str()).await.unwrap();
    while path.len() + 2 * (name.len() + 1) <= MAXIMUM_PATH_LENGTH {
        path = std::format!("{path}/{name}");
        Directory::create(vfs, task, path.as_str()).await.unwrap();
    }
    let file = "f".repeat(MAXIMUM_PATH_LENGTH - path.len() - 1);
    path = std::format!("{path}/{file}");
    File::write_to_path(vfs, task, path.as_str(), b"")
        .await
        .unwrap();
}

#[task::test]
async fn a_home_with_long_paths_is_removed() {
    let (context, _, _, _) = fixture_with_capacity(4 * 1024 * 1024).await;
    let vfs = context.virtual_file_system;
    // A path at the limit.
    fill_to_the_path_limit(&context, "/users/bob/at").await;
    // A tree that a rename of its parent made too long.
    fill_to_the_path_limit(&context, "/users/bob/over").await;
    vfs.rename(
        context.task,
        &"/users/bob/over",
        &std::format!("/users/bob/{}", "o".repeat(100)).as_str(),
    )
    .await
    .unwrap();

    delete_account(&context, "bob", true).await.unwrap();
    assert!(!link_exists(&context, "/users/bob").await);
}

#[task::test]
async fn a_home_owned_by_another_account_is_not_removed() {
    let (context, _, bob, _) = fixture().await;
    let alice_home = context
        .virtual_file_system
        .get_statistics(&"/users/alice")
        .await
        .unwrap();
    context
        .virtual_file_system
        .set_ownership(context.task, "/users/bob", Some(alice_home.user), None)
        .await
        .unwrap();
    assert_matches!(
        delete_account(&context, "bob", true).await,
        Err(Error::UserHomeAlreadyUsed)
    );
    assert!(link_exists(&context, &record_path(bob)).await);
    assert!(link_exists(&context, "/users/bob").await);
}

#[task::test]
async fn the_last_sudo_member_that_can_log_in_is_kept() {
    let (context, _, _, password) = fixture().await;
    for result in [
        delete_account(&context, "alice", false).await,
        disable_login(&context, "alice").await,
        remove_group_member(&context, SUDO_GROUP_NAME, "alice").await,
    ] {
        assert_matches!(result, Err(Error::LastSudoMember));
    }

    // A sudo member with login disabled does not count.
    add_group_member(&context, SUDO_GROUP_NAME, "bob")
        .await
        .unwrap();
    disable_login(&context, "bob").await.unwrap();
    assert_matches!(
        disable_login(&context, "alice").await,
        Err(Error::LastSudoMember)
    );

    // A second sudo member that can log in permits the change.
    set_password(&context, "bob", &password).await.unwrap();
    remove_group_member(&context, SUDO_GROUP_NAME, "alice")
        .await
        .unwrap();
    assert_matches!(
        delete_account(&context, "bob", false).await,
        Err(Error::LastSudoMember)
    );
    let boot = reload(&context).await;
    let alice = boot.users_manager.get_user_identifier("alice").unwrap();
    assert!(!boot.users_manager.is_in_group(alice, SUDO_GROUP_IDENTIFIER));
}

#[task::test]
async fn renaming_an_account() {
    let (context, alice, _, password) = fixture().await;
    rename_account(&context, "alice", "alicia").await.unwrap();
    assert_eq!(
        authenticate_user(&context, "alicia", &password)
            .await
            .unwrap(),
        alice
    );
    assert_matches!(
        rename_account(&context, "alicia", "bob").await,
        Err(Error::Users(users::Error::DuplicateUserName))
    );
}

#[task::test]
async fn an_account_without_a_record_is_not_renamed() {
    let (context, alice, _, _) = fixture().await;
    remove(&context, &record_path(alice)).await;
    assert_matches!(
        rename_account(&context, "alice", "alicia").await,
        Err(Error::UnknownAccount)
    );
    let users = context.users_manager;
    assert_eq!(users.get_user_identifier("alice"), Ok(alice));
    assert!(users.get_user_identifier("alicia").is_err());
}

#[task::test]
async fn root_sets_a_password_without_the_old_one() {
    let (context, _, bob, password) = fixture().await;
    let replacement = random_password(&context).await;
    set_password(&context, "bob", &replacement).await.unwrap();
    assert_matches!(
        authenticate_user(&context, "bob", &password).await,
        Err(Error::InvalidPassword)
    );
    assert_eq!(
        authenticate_user(&context, "bob", &replacement)
            .await
            .unwrap(),
        bob
    );
    let empty = String::new();
    assert_matches!(
        set_password(&context, "bob", &empty).await,
        Err(Error::EmptyPassword)
    );
}

#[task::test]
async fn login_can_be_disabled_and_enabled() {
    let (context, _, bob, password) = fixture().await;
    disable_login(&context, "bob").await.unwrap();
    disable_login(&context, "bob").await.unwrap();
    assert!(context.users_manager.is_login_disabled(bob).unwrap());
    assert_matches!(
        authenticate_user(&context, "bob", &password).await,
        Err(Error::LoginDisabled)
    );
    let boot = reload(&context).await;
    assert!(boot.users_manager.is_login_disabled(bob).unwrap());

    let replacement = random_password(&context).await;
    set_password(&context, "bob", &replacement).await.unwrap();
    assert!(!context.users_manager.is_login_disabled(bob).unwrap());
    assert_eq!(
        authenticate_user(&context, "bob", &replacement)
            .await
            .unwrap(),
        bob
    );
}

#[task::test]
async fn a_login_disabled_during_the_password_check_is_refused() {
    let (context, _, _, password) = fixture().await;
    let mut login = pin!(authenticate_user(&context, "bob", &password));
    // The derivation yields 31 times. The record read before it yields less
    // than 20 times.
    for _ in 0..20 {
        poll_fn(|poll_context| {
            assert!(login.as_mut().poll(poll_context).is_pending());
            Poll::Ready(())
        })
        .await;
    }
    disable_login(&context, "bob").await.unwrap();
    assert_matches!(login.await, Err(Error::LoginDisabled));
}

#[task::test]
async fn groups_are_created_and_deleted() {
    let (context, _, bob, _) = fixture().await;
    let audio = create_group(&context, "audio", Some(GroupIdentifier::new(2000)))
        .await
        .unwrap();
    assert_eq!(audio, GroupIdentifier::new(2000));
    assert_matches!(
        create_group(&context, "../audio", None).await,
        Err(Error::InvalidGroupName)
    );
    assert_matches!(
        create_group(&context, "audio", None).await,
        Err(Error::Users(users::Error::DuplicateGroupName))
    );
    add_group_member(&context, "audio", "bob").await.unwrap();

    delete_group(&context, "audio").await.unwrap();
    assert!(!link_exists(&context, "/system/accounts/groups/audio").await);
    assert!(!context.users_manager.exists_group(audio).unwrap());
    assert!(!context.users_manager.is_in_group(bob, audio));

    for (name, expected) in [
        ("audio", "unknown"),
        ("missing", "unknown"),
        ("root", "reserved"),
        (SUDO_GROUP_NAME, "reserved"),
        ("bob", "primary"),
    ] {
        match (delete_group(&context, name).await, expected) {
            (Err(Error::UnknownGroup), "unknown")
            | (Err(Error::ReservedGroup), "reserved")
            | (Err(Error::PrimaryGroup), "primary") => {}
            _ => panic!("Unexpected group removal result for {name}"),
        }
    }
}

#[task::test]
async fn group_members_are_added_and_removed() {
    let (context, alice, bob, _) = fixture().await;
    let audio = create_group(&context, "audio", None).await.unwrap();
    add_group_member(&context, "audio", "bob").await.unwrap();
    add_group_member(&context, "audio", "bob").await.unwrap();
    add_group_member(&context, "bob", "bob").await.unwrap();
    add_group_member(&context, SUDO_GROUP_NAME, "bob")
        .await
        .unwrap();
    assert!(
        read(&context, &record_path(bob))
            .await
            .contains(r#""sudo":true"#)
    );

    let boot = reload(&context).await;
    assert_eq!(boot.users_manager.get_group_users(audio).unwrap(), [bob]);
    assert!(boot.users_manager.is_in_group(bob, SUDO_GROUP_IDENTIFIER));

    remove_group_member(&context, "audio", "bob").await.unwrap();
    remove_group_member(&context, "audio", "bob").await.unwrap();
    remove_group_member(&context, SUDO_GROUP_NAME, "bob")
        .await
        .unwrap();
    assert_matches!(
        remove_group_member(&context, "bob", "bob").await,
        Err(Error::PrimaryGroup)
    );
    let boot = reload(&context).await;
    assert!(!boot.users_manager.is_in_group(bob, audio));
    assert!(!boot.users_manager.is_in_group(bob, SUDO_GROUP_IDENTIFIER));
    assert!(boot.users_manager.is_in_group(alice, SUDO_GROUP_IDENTIFIER));
}

#[task::test]
async fn unknown_accounts_and_groups_are_refused() {
    let (context, _, _, password) = fixture().await;
    for result in [
        delete_account(&context, "carol", false).await,
        delete_account(&context, "../groups/bob", false).await,
        delete_account(&context, "root", false).await,
        rename_account(&context, "carol", "caroline").await,
        rename_account(&context, "carol", "carol").await,
        disable_login(&context, "carol").await,
        set_password(&context, "carol", &password).await,
        add_group_member(&context, "bob", "carol").await,
        remove_group_member(&context, "bob", "carol").await,
    ] {
        assert_matches!(result, Err(Error::UnknownAccount));
    }
    for result in [
        add_group_member(&context, "missing", "bob").await,
        remove_group_member(&context, "missing", "bob").await,
        delete_group(&context, "missing").await,
    ] {
        assert_matches!(result, Err(Error::UnknownGroup));
    }
}

#[task::test]
async fn only_root_manages_accounts_and_groups() {
    let (context, alice, bob, password) = fixture().await;
    context.task_manager.set_user(context.task, alice).unwrap();
    let results = [
        list_accounts(&context).await.map(|_| ()),
        create_account(&context, "carol", &password, None, false)
            .await
            .map(|_| ()),
        delete_account(&context, "bob", false).await,
        rename_account(&context, "bob", "robert").await,
        set_password(&context, "bob", &password).await,
        disable_login(&context, "bob").await,
        create_group(&context, "audio", None).await.map(|_| ()),
        delete_group(&context, "bob").await,
        add_group_member(&context, SUDO_GROUP_NAME, "bob").await,
        remove_group_member(&context, SUDO_GROUP_NAME, "alice").await,
    ];
    context
        .task_manager
        .set_user(context.task, UserIdentifier::ROOT)
        .unwrap();
    for result in results {
        assert_matches!(result, Err(Error::PermissionDenied));
    }
    // Listing groups reads only memory and is available to every account.
    assert_eq!(list_groups(&context).await.len(), 4);
    assert!(link_exists(&context, &record_path(bob)).await);
    assert!(!link_exists(&context, "/users/carol").await);
}

/// A disk of 64 KiB with `alice`, `bob` and the group `audio` with `bob`.
async fn small_disk() -> (Vec<u8>, UserIdentifier, UserIdentifier, String) {
    let (device, context) = disk().await;
    let password = random_password(&context).await;
    let (alice, bob) = populate(&context, &password).await;
    create_group(&context, "audio", None).await.unwrap();
    add_group_member(&context, "audio", "bob").await.unwrap();
    write(&context, "/users/bob/notes.txt", "data").await;
    (device.image(), alice, bob, password)
}

/// After the first step, the account has no login and no right. The next change
/// of an account or a group, or a second call, finishes the removal.
#[task::test]
async fn account_deletion_recovers_after_each_power_cut() {
    let (image, alice, bob, _) = small_disk().await;
    let device = PowerCutDevice::new(image);
    let context = remount(device).await;
    add_group_member(&context, SUDO_GROUP_NAME, "bob")
        .await
        .unwrap();
    let record = read(&context, &record_path(bob)).await;
    for remove_home in [false, true] {
        for second_call in [false, true] {
            check_each_cut(
                &device.image(),
                async |context| {
                    let result = delete_account(context, "bob", remove_home).await;
                    let manager = context.users_manager;
                    // An account without a login has no `sudo` membership.
                    if manager.exists_user(bob).unwrap() {
                        assert_ne!(
                            manager.is_in_group(bob, SUDO_GROUP_IDENTIFIER),
                            manager.is_login_disabled(bob).unwrap()
                        );
                    }
                    result
                },
                async |boot, was_cut| {
                    let manager = boot.users_manager;
                    let audio = group(boot, "audio").await;
                    if manager.is_login_disabled(bob) == Ok(false) {
                        assert!(was_cut);
                        assert_eq!(read(boot, &record_path(bob)).await, record);
                        assert!(manager.is_in_group(bob, SUDO_GROUP_IDENTIFIER));
                        assert!(manager.is_in_group(bob, audio));
                        assert_eq!(read(boot, "/users/bob/notes.txt").await, "data");
                        return;
                    }
                    if manager.exists_user(bob).unwrap() {
                        assert!(was_cut);
                        assert!(!manager.is_in_group(bob, SUDO_GROUP_IDENTIFIER));
                    }
                    let boot = reload(boot).await;
                    if boot.users_manager.exists_user(bob).unwrap() {
                        // The first call decided if the home stays.
                        if second_call {
                            delete_account(&boot, "bob", !remove_home).await.unwrap();
                        } else {
                            create_group(&boot, "video", None).await.unwrap();
                        }
                    }
                    for boot in [&boot, &reload(&boot).await] {
                        let manager = boot.users_manager;
                        assert!(!manager.exists_user(bob).unwrap());
                        assert!(manager.get_group_identifier("bob").is_err());
                        assert_eq!(manager.get_group_users(audio), Ok(vec![]));
                    }
                    assert!(!link_exists(&boot, &record_path(bob)).await);
                    assert_eq!(link_exists(&boot, "/users/bob").await, !remove_home);
                    if !remove_home {
                        let home = boot.virtual_file_system.get_statistics(&"/users/bob").await;
                        let home = home.unwrap();
                        assert_eq!(home.user, UserIdentifier::ROOT);
                        assert_eq!(home.permissions, Permissions::USER_FULL);
                    }
                    assert_eq!(boot.users_manager.is_login_disabled(alice), Ok(false));
                },
            )
            .await;
        }
    }
}

/// A mounted card in the home stops the removal. The account stays closed.
#[task::test]
async fn an_account_with_a_started_removal_does_not_change() {
    let (context, _, bob, password) = fixture().await;
    let vfs = context.virtual_file_system;
    let card = "/users/bob/card";
    Directory::create(vfs, context.task, card).await.unwrap();
    let device = MemoryDevice::<512>::new_static(64 * 1024);
    let file_system =
        little_fs::FileSystem::new_format(device, little_fs::Options::new(256)).unwrap();
    vfs.mount_file_system(file_system, card, context.task)
        .await
        .unwrap();
    assert_matches!(
        delete_account(&context, "bob", true).await,
        Err(Error::FileSystem(io_error::Kind::ResourceBusy))
    );
    for result in [
        set_password(&context, "bob", &password).await,
        add_group_member(&context, SUDO_GROUP_NAME, "bob").await,
        rename_account(&context, "bob", "robert").await,
    ] {
        assert_matches!(result, Err(Error::UnknownAccount));
    }
    assert!(context.users_manager.is_login_disabled(bob).unwrap());

    vfs.unmount(card, false).await.unwrap();
    delete_account(&context, "bob", true).await.unwrap();
    assert!(!context.users_manager.exists_user(bob).unwrap());
}

type Change = for<'a> fn(&'a Context<'static>) -> Pin<Box<dyn Future<Output = Result<()>> + 'a>>;

/// Each other change saves one record, so a cut leaves the state before or after it.
#[task::test]
async fn each_other_change_is_complete_after_each_power_cut() {
    type Check = fn(&users::Manager, UserIdentifier) -> bool;
    let changes: [(_, Change, Check); 7] = [
        (
            "grant of sudo",
            |context| Box::pin(add_group_member(context, "sudo", "bob")),
            |manager, bob| manager.is_in_group(bob, SUDO_GROUP_IDENTIFIER),
        ),
        (
            "removal of sudo",
            |context| Box::pin(remove_group_member(context, "sudo", "carol")),
            |manager, _| {
                manager
                    .get_group_users(SUDO_GROUP_IDENTIFIER)
                    .unwrap()
                    .len()
                    == 1
            },
        ),
        (
            "removal of a member",
            |context| Box::pin(remove_group_member(context, "audio", "bob")),
            |manager, _| {
                let audio = manager.get_group_identifier("audio").unwrap();
                manager.get_group_users(audio).unwrap().is_empty()
            },
        ),
        (
            "new member",
            |context| Box::pin(add_group_member(context, "audio", "alice")),
            |manager, _| {
                let audio = manager.get_group_identifier("audio").unwrap();
                manager.get_group_users(audio).unwrap().len() == 2
            },
        ),
        (
            "new group",
            |context| Box::pin(async { create_group(context, "video", None).await.map(drop) }),
            |manager, _| manager.get_group_identifier("video").is_ok(),
        ),
        (
            "removed group",
            |context| Box::pin(delete_group(context, "audio")),
            |manager, _| manager.get_group_identifier("audio").is_err(),
        ),
        (
            "disabled login",
            |context| Box::pin(disable_login(context, "bob")),
            |manager, bob| manager.is_login_disabled(bob).unwrap(),
        ),
    ];
    let (image, alice, bob, password) = small_disk().await;
    let device = PowerCutDevice::new(image);
    create_account(&remount(device).await, "carol", &password, None, true)
        .await
        .unwrap();
    for (name, change, is_changed) in changes {
        let manager = remount(device).await.users_manager;
        assert!(!is_changed(manager, bob), "{name}");
        check_each_cut(
            &device.image(),
            async |context| change(context).await,
            async |boot, was_cut| {
                let manager = boot.users_manager;
                assert!(was_cut || is_changed(manager, bob), "{name}");
                for (user, account) in [("alice", alice), ("bob", bob)] {
                    assert_eq!(manager.get_user_identifier(user), Ok(account), "{name}");
                }
            },
        )
        .await;
    }
}

#[task::test]
async fn the_groups_of_accounts_and_of_root_accept_no_other_member() {
    let (context, _, bob, _) = fixture().await;
    assert_matches!(
        add_group_member(&context, "root", "bob").await,
        Err(Error::ReservedGroup)
    );
    assert_matches!(
        add_group_member(&context, "alice", "bob").await,
        Err(Error::PrimaryGroup)
    );
    let groups = context.users_manager.get_user_groups(bob).unwrap();
    assert_eq!(groups.len(), 1);
}

/// The accounts, the groups and the disabled logins in memory.
fn state(manager: &users::Manager) -> String {
    let accounts = manager.get_users().into_iter().map(|user| {
        let name = manager.get_user_name(user).unwrap();
        let groups = manager.get_user_groups(user).unwrap();
        format!("{name} {:?} {groups:?}", manager.is_login_disabled(user))
    });
    let groups = manager.get_groups().into_iter();
    let groups = groups.map(|group| manager.get_group_name(group).unwrap());
    accounts.chain(groups).collect::<Vec<_>>().join(", ")
}

/// The memory follows the storage after an error of the device. When the file
/// system cannot tell which record it holds, only a start permits a change.
#[task::test]
async fn an_unknown_record_stops_the_changes_until_the_next_start() {
    let changes: [(_, Change); 8] = [
        ("create", |context| {
            Box::pin(async {
                create_account(context, "carol", &new_password(), None, true)
                    .await
                    .map(drop)
            })
        }),
        ("rename", |context| {
            Box::pin(rename_account(context, "bob", "robert"))
        }),
        ("disable", |context| Box::pin(disable_login(context, "bob"))),
        ("password", |context| {
            Box::pin(async { set_password(context, "bob", &new_password()).await })
        }),
        ("delete", |context| {
            Box::pin(delete_account(context, "bob", false))
        }),
        ("revoke", |context| {
            Box::pin(remove_group_member(context, "sudo", "bob"))
        }),
        ("member", |context| {
            Box::pin(add_group_member(context, "audio", "alice"))
        }),
        ("group", |context| {
            Box::pin(async { create_group(context, "video", None).await.map(drop) })
        }),
    ];
    let (image, alice, _, password) = small_disk().await;
    let device = PowerCutDevice::new(image);
    add_group_member(&remount(device).await, "sudo", "bob")
        .await
        .unwrap();
    for (name, change) in changes {
        let check = async |device: &'static FailingDevice,
                           context: &Context<'static>,
                           result: Result<()>| {
            if !context.users_manager.is_outdated() {
                let stored = reload(context).await;
                assert_eq!(
                    state(context.users_manager),
                    state(stored.users_manager),
                    "{name} {result:?}"
                );
                return;
            }
            for (later, change) in changes {
                assert!(is_unknown(&change(context).await), "{name} {later}");
            }
            assert!(is_unknown(&delete_group(context, "audio").await));
            authenticate_user(context, "alice", &password)
                .await
                .unwrap();
            // The start permits the changes again.
            let boot = remount(device).await;
            assert_eq!(boot.users_manager.is_login_disabled(alice), Ok(false));
            create_group(&boot, "other", None).await.unwrap();
        };
        check_each_error(&device.image(), change, check).await;
    }
}

/// A change first finishes a started removal. It stops when a record of that
/// removal is not known.
#[task::test]
async fn an_unknown_record_of_a_removal_stops_the_next_change() {
    let (image, _, bob, _) = small_disk().await;
    let device = PowerCutDevice::new(image);
    let context = remount(device).await;
    let started = record(bob.as_u16(), "bob")
        .replace(r#""hash":"h""#, r#""hash":"!""#)
        .replace(r#""state":null"#, r#""state":"removing_keeping_home""#);
    write(&context, &record_path(bob), started).await;
    check_each_error(
        &device.image(),
        |context| Box::pin(async { create_group(context, "video", None).await.map(drop) }),
        async |_, context, result| {
            if context.users_manager.is_outdated() {
                assert!(is_unknown(&result));
                assert!(context.users_manager.get_group_identifier("video").is_err());
                #[cfg(feature = "recovery")]
                {
                    use authentication::recovery::{factory_reset, reset_accounts};
                    reset_accounts(context).await.unwrap();
                    assert!(!authentication::has_accounts(context).await.unwrap());
                    factory_reset(context).await.unwrap();
                }
            }
        },
    )
    .await;
}

/// Let the device fail for a short time at each operation of `change`, then
/// call `check`. The state of a record must be unknown at least one time.
async fn check_each_error(
    image: &[u8],
    change: Change,
    check: impl AsyncFn(&'static FailingDevice, &Context<'static>, Result<()>),
) {
    let mut unknown = 0;
    for (stores, operations, reads) in (0..48).map(|case| (case / 24 == 1, case / 4 % 6, case % 4))
    {
        let device: &'static FailingDevice = Box::leak(Box::new(FailingDevice {
            memory: MemoryDevice::from_vec(image.to_vec()),
            failure: Default::default(),
        }));
        let context = remount(device).await;
        *device.failure.lock().unwrap() = Failure {
            operations: Some(operations),
            stores,
            reads,
        };
        let result = change(&context).await;
        *device.failure.lock().unwrap() = Failure::default();
        unknown += usize::from(context.users_manager.is_outdated());
        check(device, &context, result).await;
    }
    assert!(unknown > 0);
}

fn is_unknown(result: &Result<()>) -> bool {
    matches!(result, Err(Error::FileSystem(io_error::Kind::InvalidState)))
}
