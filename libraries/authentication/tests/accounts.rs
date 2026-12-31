#![cfg(target_os = "linux")]
use core::assert_matches;

use authentication::{Context, Error};
use core::{
    future::{Future, poll_fn},
    pin::{Pin, pin},
    task::{Context as PollContext, Poll},
};
use file_system::{
    CharacterDevice, DirectBaseOperations, DirectCharacterDevice, Kind, MemoryDevice,
    MountOperations, Path, Permissions, Size,
};
use users::{GroupIdentifier, UserIdentifier};
use virtual_file_system::File;
testing_support::instantiate_global_allocator!();

#[path = "support/mod.rs"]
mod support;
use support::{
    PausingRandomDevice, assert_pending, check_each_cut, disk, exists, mount, new_password,
    random_password, read, record, record_path, reload, remount, write,
};

async fn fixture() -> Context<'static> {
    fixture_with_random(&testing_support::RandomDevice).await
}

async fn fixture_with_random(random: &'static dyn CharacterDevice) -> Context<'static> {
    let file_system = little_fs::FileSystem::new_format(
        MemoryDevice::<512>::new_static(512 * 1024),
        little_fs::Options::new(256),
    )
    .unwrap();
    let context = mount(file_system, random).await;
    authentication::load_all_users_and_groups(&context)
        .await
        .unwrap();
    authentication::group::create_group(&context, "people", Some(GroupIdentifier::new(1000)))
        .await
        .unwrap();
    context
}

struct FailingRandomDevice;

impl DirectBaseOperations for FailingRandomDevice {
    fn read(
        &self,
        _: &mut PollContext<'_>,
        _: &mut [u8],
        _: Size,
    ) -> Poll<io_error::Result<usize>> {
        Poll::Ready(Err(io_error::Kind::InputOutput))
    }

    fn write(&self, _: &mut PollContext<'_>, _: &[u8], _: Size) -> Poll<io_error::Result<usize>> {
        Poll::Ready(Err(io_error::Kind::InputOutput))
    }
}

impl MountOperations for FailingRandomDevice {}
impl DirectCharacterDevice for FailingRandomDevice {}

/// Advance `operation` through any cooperative virtual file system yields until
/// it pauses at `PausingRandomDevice::read`.
async fn pause_at_random<F: Future>(random: &PausingRandomDevice, mut operation: Pin<&mut F>) {
    for _ in 0..8 {
        assert_pending(operation.as_mut()).await;
        if !*random.0.lock().unwrap() {
            return;
        }
    }
    panic!("operation did not reach PausingRandomDevice::read");
}

#[task::test]
async fn creating_a_user_provisions_the_recorded_home() {
    let context = fixture().await;
    let password = random_password(&context).await;
    let alice = authentication::user::create_user(&context, "alice", &password, None)
        .await
        .unwrap();

    assert_eq!(
        context.users_manager.get_user_home(alice).unwrap(),
        "/users/alice"
    );
    let group = GroupIdentifier::new(alice.as_u16());
    assert_eq!(
        context.users_manager.get_user_primary_group(alice),
        Ok(group)
    );
    assert_eq!(
        context.users_manager.get_group_name(group).as_deref(),
        Ok("alice")
    );
    assert!(context.users_manager.is_in_group(alice, group));
    assert!(
        !context
            .users_manager
            .is_in_group(alice, users::names::SUDO_GROUP_IDENTIFIER)
    );
    let record = read(&context, &record_path(alice)).await;
    assert!(record.contains(r#""version":2"#), "{record}");
    assert!(record.contains(r#""home":"/users/alice""#), "{record}");

    let statistics = context
        .virtual_file_system
        .get_statistics(&"/users/alice")
        .await
        .unwrap();
    assert_eq!(statistics.kind, Kind::Directory);
    assert_eq!(statistics.user, alice);
    assert_eq!(statistics.group, group);
    assert_eq!(statistics.permissions, Permissions::USER_FULL);

    // The recorded home survives a reboot.
    let users_manager = reload(&context).await;
    assert_eq!(users_manager.get_user_home(alice).unwrap(), "/users/alice");
    assert_eq!(users_manager.get_group_name(group).as_deref(), Ok("alice"));
    assert!(users_manager.is_in_group(alice, group));
}

#[task::test]
async fn private_group_collisions_are_refused() {
    let context = fixture().await;
    let password = random_password(&context).await;
    assert_matches!(
        authentication::user::create_user(&context, "people", &password, None).await,
        Err(Error::Users(users::Error::DuplicateGroupName))
    );
    assert_matches!(
        authentication::user::create_user(
            &context,
            "alice",
            &password,
            Some(UserIdentifier::new(1000))
        )
        .await,
        Err(Error::Users(users::Error::DuplicateGroupIdentifier))
    );
    assert!(!authentication::has_accounts(&context).await.unwrap());
    assert!(!exists(&context, "/users/people").await);
    assert!(!exists(&context, "/users/alice").await);
}

#[task::test]
async fn invalid_user_names_are_rejected() {
    let context = fixture().await;

    let password = random_password(&context).await;
    for name in [
        "",
        ".",
        "..",
        "../root",
        "a/b",
        "a\0b",
        "a\nb",
        "with space",
        "1000",
        ".hidden",
        "thirty-three-characters-long-name",
    ] {
        assert_matches!(
            authentication::user::create_user(&context, name, &password, None).await,
            Err(Error::InvalidUserName),
            "{name:?}"
        );
    }
    assert!(!authentication::has_accounts(&context).await.unwrap());

    authentication::user::create_user(&context, "alice", &password, None)
        .await
        .unwrap();
    for name in ["", "..", "a/b", "1000"] {
        assert_matches!(
            authentication::user::change_user_name(&context, "alice", name).await,
            Err(Error::InvalidUserName),
            "{name:?}"
        );
    }
    assert_matches!(
        authentication::user::authenticate_user(&context, "../groups/people", &password).await,
        Err(Error::Users(users::Error::InvalidUserIdentifier))
    );
}

#[task::test]
async fn unsupported_records_are_not_loaded() {
    let context = fixture().await;
    for (identifier, contents) in [
        (
            50,
            record(50, "future").replace(r#""version":2"#, r#""version":3"#),
        ),
        (
            51,
            record(51, "escaped").replace("/users/escaped", "/system"),
        ),
        (52, record(52, "separator").replace("separator", "a/b")),
        (53, record(54, "copy")),
        (55, record(55, "state").replace("null", r#""unknown""#)),
        (56, "{".into()),
    ] {
        let identifier = UserIdentifier::new(identifier);
        write(&context, &record_path(identifier), &contents).await;
        let users_manager = reload(&context).await;
        assert!(!users_manager.has_persistent_accounts(), "{contents}");
        assert!(!users_manager.exists_user(identifier).unwrap());
    }
}

#[task::test]
async fn renaming_keeps_the_recorded_home() {
    let context = fixture().await;

    let password = random_password(&context).await;
    let alice = authentication::user::create_user(&context, "alice", &password, None)
        .await
        .unwrap();
    let bob = authentication::user::create_user(&context, "bob", &password, None)
        .await
        .unwrap();
    let vfs = context.virtual_file_system;
    let home = vfs.ensure_user_home(context.task, alice).await.unwrap();
    File::write_to_path(vfs, context.task, &"/users/alice/notes", b"kept")
        .await
        .unwrap();

    assert_matches!(
        authentication::user::change_user_name(&context, "alice", "bob").await,
        Err(Error::Users(users::Error::DuplicateUserName))
    );
    authentication::user::change_user_name(&context, "alice", "alicia")
        .await
        .unwrap();

    assert_eq!(
        context.users_manager.get_user_name(alice).unwrap(),
        "alicia"
    );
    assert_eq!(
        vfs.ensure_user_home(context.task, alice).await.unwrap(),
        home
    );
    assert_eq!(read(&context, "/users/alice/notes").await, "kept");
    let group = GroupIdentifier::new(alice.as_u16());
    assert_eq!(
        context.users_manager.get_group_name(group).unwrap(),
        "alicia"
    );
    assert!(!exists(&context, "/users/alicia").await);
    assert_eq!(
        authentication::user::authenticate_user(&context, "alicia", &password)
            .await
            .unwrap(),
        alice
    );
    assert!(
        authentication::user::authenticate_user(&context, "alice", &password)
            .await
            .is_err()
    );

    // The renamed account records /users/alice, so the old name cannot be given
    // to a new account, also when this home does not exist.
    let moved = "/users/moved";
    for (from, to) in [("/users/alice", moved), (moved, "/users/alice")] {
        assert_matches!(
            authentication::user::create_user(&context, "alice", &password, None).await,
            Err(Error::UserHomeAlreadyUsed)
        );
        vfs.rename(context.task, &from, &to).await.unwrap();
    }

    let users_manager = reload(&context).await;
    assert_eq!(users_manager.get_user_name(alice).unwrap(), "alicia");
    assert_eq!(users_manager.get_group_name(group).unwrap(), "alicia");
    assert_eq!(users_manager.get_user_home(alice).unwrap(), "/users/alice");
    assert_eq!(users_manager.get_user_home(bob).unwrap(), "/users/bob");
}

#[task::test]
async fn creating_an_account_preserves_an_existing_home() {
    // Without a requested identifier, the account gets the identifier of the owner.
    for requested in [Some(UserIdentifier::new(1500)), None] {
        preserve_an_existing_home(requested).await;
    }
}

async fn preserve_an_existing_home(requested: Option<UserIdentifier>) {
    let context = fixture().await;
    let identifier = UserIdentifier::new(1500);
    let group = GroupIdentifier::new(identifier.as_u16());
    let password = random_password(&context).await;
    let vfs = context.virtual_file_system;
    vfs.create_directory(context.task, &"/users/carol")
        .await
        .unwrap();
    File::write_to_path(vfs, context.task, &"/users/carol/notes", b"kept")
        .await
        .unwrap();
    vfs.set_ownership(context.task, &"/users/carol", Some(identifier), None)
        .await
        .unwrap();

    assert_eq!(
        authentication::user::create_user(&context, "carol", &password, requested)
            .await
            .unwrap(),
        identifier
    );

    let statistics = vfs.get_statistics(&"/users/carol").await.unwrap();
    assert_eq!(statistics.user, identifier);
    assert_eq!(statistics.group, group);
    assert_eq!(statistics.permissions, Permissions::USER_FULL);
    assert_eq!(read(&context, "/users/carol/notes").await, "kept");
}

#[task::test]
async fn a_missing_home_parent_prevents_account_creation() {
    let context = fixture().await;

    let identifier = UserIdentifier::new(1500);
    let password = random_password(&context).await;
    let vfs = context.virtual_file_system;
    vfs.remove(context.task, users::ROOT_HOME).await.unwrap();
    vfs.remove(context.task, "/users").await.unwrap();

    assert_matches!(
        authentication::user::create_user(&context, "carol", &password, Some(identifier)).await,
        Err(Error::FileSystem(io_error::Kind::NotFound))
    );
    assert!(!context.users_manager.exists_user(identifier).unwrap());
    assert!(!exists(&context, &record_path(identifier)).await);
    assert!(!exists(&context, "/users").await);
}

#[task::test]
async fn a_home_owned_by_someone_else_is_not_reused() {
    let context = fixture().await;
    let password = random_password(&context).await;
    let vfs = context.virtual_file_system;
    vfs.create_directory(context.task, &"/users/carol")
        .await
        .unwrap();
    vfs.set_ownership(
        context.task,
        &"/users/carol",
        Some(UserIdentifier::new(4000)),
        None,
    )
    .await
    .unwrap();
    assert_matches!(
        authentication::user::create_user(
            &context,
            "carol",
            &password,
            Some(UserIdentifier::new(1500))
        )
        .await,
        Err(Error::UserHomeAlreadyUsed)
    );
    assert!(
        !context
            .users_manager
            .exists_user(UserIdentifier::new(1500))
            .unwrap()
    );
}

#[task::test]
async fn the_record_of_a_skipped_account_keeps_its_identifier() {
    let context = fixture().await;
    let password = random_password(&context).await;
    // Written by newer firmware: skipped at load time, so not registered.
    let skipped = UserIdentifier::new(1500);
    let newer = record(1500, "dave").replace(r#""version":2"#, r#""version":3"#);
    write(&context, &record_path(skipped), &newer).await;

    assert_matches!(
        authentication::user::create_user(&context, "dave", &password, Some(skipped)).await,
        Err(Error::Users(users::Error::DuplicateUserIdentifier))
    );
    assert_eq!(read(&context, &record_path(skipped)).await, newer);
    assert!(!exists(&context, "/users/dave").await);
    assert_eq!(
        authentication::user::create_user(&context, "dave", &password, None)
            .await
            .unwrap(),
        UserIdentifier::new(1501)
    );
}

#[task::test]
async fn a_home_that_is_not_a_directory_is_not_used() {
    let context = fixture().await;
    let password = random_password(&context).await;
    let identifier = UserIdentifier::new(1600);
    let vfs = context.virtual_file_system;
    File::write_to_path(vfs, context.task, &"/users/erin", b"file")
        .await
        .unwrap();
    vfs.set_ownership(context.task, &"/users/erin", Some(identifier), None)
        .await
        .unwrap();

    assert_matches!(
        authentication::user::create_user(&context, "erin", &password, Some(identifier)).await,
        Err(Error::UserHomeAlreadyUsed)
    );
    assert!(!context.users_manager.exists_user(identifier).unwrap());
}

#[task::test]
async fn a_symbolic_link_is_not_used_as_a_home() {
    let context = fixture().await;
    let password = random_password(&context).await;
    let vfs = context.virtual_file_system;
    let identifier = UserIdentifier::new(1500);
    let home = Path::from_str("/users/carol");
    vfs.create_symlink(context.task, Path::SYSTEM, home)
        .await
        .unwrap();

    assert_matches!(
        authentication::user::create_user(&context, "carol", &password, Some(identifier)).await,
        Err(Error::UserHomeAlreadyUsed)
    );
    assert!(!context.users_manager.exists_user(identifier).unwrap());
    assert!(!exists(&context, &record_path(identifier)).await);
    let mut target = [0; 7];
    assert_eq!(
        vfs.read_symlink(context.task, home, &mut target)
            .await
            .unwrap(),
        7
    );
    assert_eq!(&target, b"/system");
}

#[task::test]
async fn a_failed_record_save_changes_no_home() {
    for existing_home in [false, true] {
        let random = Box::leak(Box::<PausingRandomDevice>::default());
        let context = fixture_with_random(random).await;

        let password = random_password(&context).await;
        let vfs = context.virtual_file_system;
        let identifier = UserIdentifier::new(1500);
        let record = record_path(identifier);
        let home = "/users/carol";
        if existing_home {
            vfs.create_directory(context.task, &home).await.unwrap();
            vfs.set_ownership(context.task, &home, Some(identifier), None)
                .await
                .unwrap();
        }

        // Install a conflicting record after the initial check, so the exclusive save fails.
        *random.0.lock().unwrap() = true;
        let create =
            || authentication::user::create_user(&context, "carol", &password, Some(identifier));
        let mut first = pin!(create());
        pause_at_random(random, first.as_mut()).await;
        write(&context, &record, "existing").await;

        assert_matches!(
            first.await,
            Err(Error::Users(users::Error::DuplicateUserIdentifier))
        );
        assert_eq!(read(&context, &record).await, "existing");
        assert!(!context.users_manager.exists_user(identifier).unwrap());
        assert_eq!(exists(&context, home).await, existing_home);

        vfs.remove(context.task, record.as_str()).await.unwrap();
        assert_eq!(create().await.unwrap(), identifier);
        assert_eq!(vfs.get_statistics(&home).await.unwrap().user, identifier);
    }
}

#[task::test]
async fn renaming_waits_for_a_creation_with_the_same_destination() {
    let random = Box::leak(Box::<PausingRandomDevice>::default());
    let context = fixture_with_random(random).await;
    let original_password = random_password(&context).await;
    let new_password = random_password(&context).await;
    let original = authentication::user::create_user(&context, "alice", &original_password, None)
        .await
        .unwrap();

    // Pause creation after the destination check, while it prepares the record.
    *random.0.lock().unwrap() = true;
    let mut create = pin!(authentication::user::create_user(
        &context,
        "alicia",
        &new_password,
        None
    ));
    pause_at_random(random, create.as_mut()).await;
    assert!(!*random.0.lock().unwrap());

    let mut rename = pin!(authentication::user::change_user_name(
        &context, "alice", "alicia"
    ));
    assert_pending(rename.as_mut()).await;

    let created = create.await.unwrap();
    assert_matches!(
        rename.await,
        Err(Error::Users(users::Error::DuplicateUserName))
    );
    assert_ne!(original, created);
    assert_eq!(
        authentication::user::authenticate_user(&context, "alice", &original_password)
            .await
            .unwrap(),
        original
    );
    assert_eq!(
        authentication::user::authenticate_user(&context, "alicia", &new_password)
            .await
            .unwrap(),
        created
    );

    let users_manager = reload(&context).await;
    assert_eq!(users_manager.get_user_name(original).unwrap(), "alice");
    assert_eq!(users_manager.get_user_name(created).unwrap(), "alicia");
}

#[task::test]
async fn accounts_with_the_same_password_use_distinct_salts_and_verifiers() {
    #[derive(miniserde::Deserialize)]
    struct PasswordRecord {
        salt: String,
        hash: String,
    }

    let context = fixture().await;
    let password = random_password(&context).await;
    let mut records = Vec::new();
    for name in ["alice", "bob"] {
        let user = authentication::user::create_user(&context, name, &password, None)
            .await
            .unwrap();
        records.push(
            miniserde::json::from_str::<PasswordRecord>(&read(&context, &record_path(user)).await)
                .unwrap(),
        );
    }
    assert_eq!(records[0].salt.len(), 32);
    assert_eq!(records[1].salt.len(), 32);
    assert_ne!(records[0].salt, records[1].salt);
    assert_ne!(records[0].hash, records[1].hash);
}

#[task::test]
async fn a_failed_random_read_leaves_no_account() {
    let context = fixture_with_random(&FailingRandomDevice).await;
    assert_matches!(
        authentication::user::create_user(&context, "alice", &new_password(), None).await,
        Err(Error::FileSystem(io_error::Kind::InputOutput))
    );
    assert!(!authentication::has_accounts(&context).await.unwrap());
    assert!(!exists(&context, "/users/alice").await);
    assert!(context.users_manager.get_user_identifier("alice").is_err());
    assert!(context.users_manager.get_group_identifier("alice").is_err());
}

#[task::test]
async fn legacy_passwords_cannot_open_a_session() {
    let context = fixture().await;
    // The password of the hash below. It is not a constant in the calls.
    write(&context, "/password", "password").await;
    let password = read(&context, "/password").await;
    let identifier = authentication::user::create_user(&context, "alice", &password, None)
        .await
        .unwrap();
    let hash = concat!(
        "7272eb26528a44af923af0078a1eea66f4de2e89a251dc495f2b2cbae0b2a9e64",
        "be3d74a0a35bf1b8b3221865ad15fc09e330d2009483923fb0d15c51984a787",
    );
    let old = record(identifier.as_u16(), "alice")
        .replace(r#""hash":"h""#, &format!(r#""hash":"{hash}""#))
        .replace(r#""salt":"s""#, r#""salt":"abcdefghijklmnop""#);
    write(&context, &record_path(identifier), &old).await;

    let users_manager = reload(&context).await;
    let boot = Context {
        users_manager,
        ..context
    };
    assert_matches!(
        authentication::user::authenticate_user(&boot, "alice", &password).await,
        Err(Error::InvalidPassword)
    );
    assert_matches!(
        authentication::user::set_first_password(&boot, "alice", &new_password()).await,
        Err(Error::PasswordAlreadySet)
    );
    assert_matches!(
        authentication::user::create_first_user(&boot, "bob", &password).await,
        Err(Error::AccountAlreadyExists)
    );
}

#[task::test]
async fn password_changes_take_turns() {
    let random = Box::leak(Box::<PausingRandomDevice>::default());
    let context = fixture_with_random(random).await;

    let original_password = random_password(&context).await;
    let first_password = random_password(&context).await;
    let second_password = random_password(&context).await;
    let user = authentication::user::create_user(&context, "alice", &original_password, None)
        .await
        .unwrap();

    *random.0.lock().unwrap() = true;
    let mut first = pin!(authentication::user::change_user_password(
        &context,
        "alice",
        &first_password
    ));
    pause_at_random(random, first.as_mut()).await;
    assert!(!*random.0.lock().unwrap());

    let mut second = pin!(authentication::user::change_user_password(
        &context,
        "alice",
        &second_password
    ));
    assert_pending(second.as_mut()).await;

    first.await.unwrap();
    assert_eq!(
        authentication::user::authenticate_user(&context, "alice", &first_password)
            .await
            .unwrap(),
        user
    );

    second.await.unwrap();
    assert_eq!(
        authentication::user::authenticate_user(&context, "alice", &second_password)
            .await
            .unwrap(),
        user
    );
    assert_matches!(
        authentication::user::authenticate_user(&context, "alice", &first_password).await,
        Err(Error::InvalidPassword)
    );
}

#[task::test]
async fn an_existing_group_record_is_never_overwritten() {
    let context = fixture().await;
    let path = "/system/accounts/groups/unloaded";
    let record = "unloadable group record";
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        path,
        record.as_bytes(),
    )
    .await
    .unwrap();

    let identifier = GroupIdentifier::new(1001);
    assert_matches!(
        authentication::group::create_group(&context, "unloaded", Some(identifier)).await,
        Err(Error::FileSystem(io_error::Kind::AlreadyExists))
    );
    assert_eq!(read(&context, path).await, record);
    assert!(!context.users_manager.exists_group(identifier).unwrap());
}

#[task::test]
async fn a_record_that_cannot_be_read_gives_the_cause() {
    let context = fixture().await;
    let password = random_password(&context).await;
    let alice = authentication::user::create_user(&context, "alice", &password, None)
        .await
        .unwrap();
    let path = record_path(alice);
    let mut buffer = Vec::new();
    for content in [b"\xff" as &[u8], b"{"] {
        for path in [path.as_str(), "/system/accounts/groups/damaged"] {
            File::write_to_path(context.virtual_file_system, context.task, path, content)
                .await
                .unwrap();
        }
        assert_matches!(
            authentication::user::authenticate_user(&context, "alice", &password).await,
            Err(Error::InvalidRecord)
        );
        assert_matches!(
            authentication::group::read_group_file(&context, &mut buffer, "damaged").await,
            Err(Error::InvalidRecord)
        );
    }
    let vfs = context.virtual_file_system;
    vfs.remove(context.task, path.as_str()).await.unwrap();
    assert_matches!(
        authentication::user::authenticate_user(&context, "alice", &password).await,
        Err(Error::FileSystem(io_error::Kind::NotFound))
    );
    assert_matches!(
        authentication::user::authenticate_user(&context, "absent", &password).await,
        Err(Error::Users(users::Error::InvalidUserIdentifier))
    );
    assert_matches!(
        authentication::group::read_group_file(&context, &mut buffer, "absent").await,
        Err(Error::FileSystem(io_error::Kind::NotFound))
    );
}

#[task::test]
async fn names_and_identifiers_in_use_or_reserved_are_refused() {
    use authentication::{
        group::create_group,
        user::{authenticate_user, change_user_name, create_user},
    };
    use users::{Error::*, names::SUDO_GROUP_IDENTIFIER as SUDO};

    let context = fixture().await;
    let password = random_password(&context).await;
    let alice = create_user(&context, "alice", &password, None)
        .await
        .unwrap();
    // A user and a group without a record.
    let manager = context.users_manager;
    manager
        .add_group(GroupIdentifier::new(2000), "registered", &[])
        .unwrap();
    let group = GroupIdentifier::new(1000);
    manager
        .add_user(UserIdentifier::new(2001), "present", group, "/users/2001")
        .unwrap();

    let sudo = UserIdentifier::new(SUDO.as_u16());
    for (name, identifier, expected) in [
        ("present", None, DuplicateUserName),
        ("sudo", None, DuplicateGroupName),
        ("registered", None, DuplicateGroupName),
        ("carol", Some(alice), DuplicateUserIdentifier),
        ("carol", Some(sudo), DuplicateGroupIdentifier),
    ] {
        assert_matches!(
            create_user(&context, name, &password, identifier).await,
            Err(Error::Users(error)) if error == expected,
            "user {name}"
        );
    }
    for (name, identifier, expected) in [
        ("registered", None, DuplicateGroupName),
        ("carol", Some(group), DuplicateGroupIdentifier),
        ("carol", Some(SUDO), DuplicateGroupIdentifier),
        ("sudo", Some(GroupIdentifier::new(1500)), DuplicateGroupName),
        (
            "carol",
            Some(GroupIdentifier::MAXIMUM),
            InvalidGroupIdentifier,
        ),
    ] {
        assert_matches!(
            create_group(&context, name, identifier).await,
            Err(Error::Users(error)) if error == expected,
            "group {name}"
        );
    }
    for (name, new_name, expected) in [
        ("alice", "present", DuplicateUserName),
        ("alice", "registered", DuplicateGroupName),
        ("alice", "sudo", DuplicateGroupName),
        ("absent", "carol", InvalidUserIdentifier),
    ] {
        assert_matches!(
            change_user_name(&context, name, new_name).await,
            Err(Error::Users(error)) if error == expected,
            "{name} to {new_name}"
        );
    }

    // No refusal leaves a record or changes the account.
    for name in ["present", "registered", "sudo", "carol"] {
        let path = format!("/system/accounts/groups/{name}");
        assert!(!exists(&context, &path).await, "{path}");
        assert!(!exists(&context, &format!("/users/{name}")).await);
    }
    let reloaded = reload(&context).await;
    assert_eq!(reloaded.get_user_name(alice).as_deref(), Ok("alice"));
    assert!(
        !reloaded
            .exists_user(UserIdentifier::new(alice.as_u16() + 1))
            .unwrap()
    );
    assert_eq!(
        authenticate_user(&context, "alice", &password)
            .await
            .unwrap(),
        alice
    );
    let free = create_group(&context, "carol", None).await.unwrap();
    assert_eq!(manager.get_group_name(free).as_deref(), Ok("carol"));
}

/// Each operation returns `expected`, the error of the storage.
async fn assert_storage_error(context: &Context<'_>, password: &str, expected: io_error::Kind) {
    use authentication::{group::create_group, user};
    type Operation<'a> = Pin<Box<dyn Future<Output = authentication::Result<()>> + 'a>>;
    let operations: [(&str, Operation<'_>); 4] = [
        (
            "create a group",
            Box::pin(async { create_group(context, "carol", None).await.map(|_| ()) }),
        ),
        (
            "create a user",
            Box::pin(async {
                user::create_user(context, "carol", password, None)
                    .await
                    .map(|_| ())
            }),
        ),
        (
            "change a password",
            Box::pin(user::change_user_password(context, "alice", password)),
        ),
        (
            "change a name",
            Box::pin(user::change_user_name(context, "alice", "carol")),
        ),
    ];
    for (name, operation) in operations {
        assert_matches!(
            operation.await,
            Err(Error::FileSystem(error)) if error == expected,
            "{name}"
        );
    }
    let manager = context.users_manager;
    assert!(manager.get_user_identifier("alice").is_ok());
    assert!(manager.get_user_identifier("carol").is_err());
    assert!(manager.get_group_identifier("carol").is_err());
}

#[task::test]
async fn a_storage_error_is_the_error_of_the_operation() {
    let (device, _, alice, password) = disk_with_an_account().await;
    let context = remount(device).await;
    device.cut_after(0, false);
    assert_storage_error(&context, &password, io_error::Kind::InputOutput).await;
    device.restore_power();
    let context = remount(device).await;
    assert_eq!(
        authentication::user::authenticate_user(&context, "alice", &password)
            .await
            .unwrap(),
        alice
    );

    // Files in the place of the two directories.
    let vfs = context.virtual_file_system;
    for directory in ["/system/accounts/users", "/system/accounts/groups"] {
        vfs.rename(
            context.task,
            &directory,
            &format!("{directory}.old").as_str(),
        )
        .await
        .unwrap();
        File::write_to_path(vfs, context.task, directory, b"file")
            .await
            .unwrap();
    }
    let expected = io_error::Kind::NotADirectory;
    assert_storage_error(&context, &password, expected).await;
    assert_matches!(
        authentication::has_accounts(&context).await,
        Err(Error::FileSystem(error)) if error == expected
    );
    assert_matches!(
        authentication::load_all_users_and_groups(&context).await,
        Err(Error::FileSystem(error)) if error == expected
    );
}

#[task::test]
async fn group_names_must_be_single_path_components() {
    let context = fixture().await;
    for name in [
        "",
        ".",
        "..",
        "../outside",
        "child/group",
        "/outside",
        "group\0name",
    ] {
        assert_matches!(
            authentication::group::create_group(&context, name, None).await,
            Err(Error::InvalidGroupName),
            "accepted group name {name:?}"
        );
    }

    let group = authentication::group::Group::new(500, "../outside".into(), Vec::new());
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/system/accounts/groups/invalid",
        miniserde::json::to_string(&group).as_bytes(),
    )
    .await
    .unwrap();
    assert_matches!(
        authentication::group::read_group_file(&context, &mut Vec::new(), "invalid").await,
        Err(Error::InvalidRecord)
    );
}

/// A disk with one account.
async fn disk_with_an_account() -> (
    &'static testing_support::PowerCutDevice,
    Context<'static>,
    UserIdentifier,
    String,
) {
    let (device, context) = disk().await;
    let password = random_password(&context).await;
    let alice = authentication::user::create_user(&context, "alice", &password, None)
        .await
        .unwrap();
    (device, context, alice, password)
}

/// After each cut, the storage holds the previous or the new account.
#[task::test]
async fn a_created_account_is_complete_after_each_power_cut() {
    let (device, context) = disk().await;
    let password = random_password(&context).await;
    check_each_cut(
        &device.image(),
        async |context| {
            authentication::user::create_user(context, "alice", &password, None)
                .await
                .map(drop)
        },
        async |boot, was_cut| {
            if !authentication::has_accounts(boot).await.unwrap() {
                assert!(was_cut);
                assert!(!exists(boot, "/users/alice").await);
                return;
            }
            let alice = authentication::user::authenticate_user(boot, "alice", &password)
                .await
                .unwrap();
            // The first session creates a home that is absent.
            let vfs = boot.virtual_file_system;
            assert!(was_cut || exists(boot, "/users/alice").await);
            vfs.ensure_user_home(boot.task, alice).await.unwrap();
            let home = vfs.get_statistics(&"/users/alice").await.unwrap();
            assert_eq!(home.user, alice);
        },
    )
    .await;
}

#[task::test]
async fn a_password_change_is_complete_after_each_power_cut() {
    let (device, context, alice, password) = disk_with_an_account().await;
    let replacement = format!("{password}-new");
    let before = read(&context, &record_path(alice)).await;
    check_each_cut(
        &device.image(),
        async |context| {
            authentication::user::change_user_password(context, "alice", &replacement).await
        },
        async |boot, was_cut| {
            let changed = read(boot, &record_path(alice)).await != before;
            assert!(changed || was_cut);
            let expected = if changed { &replacement } else { &password };
            assert_eq!(
                authentication::user::authenticate_user(boot, "alice", expected)
                    .await
                    .unwrap(),
                alice
            );
        },
    )
    .await;
}

#[task::test]
async fn an_account_without_a_password_gets_a_first_one() {
    let context = fixture().await;
    let alice = UserIdentifier::new(1500);
    let password = random_password(&context).await;
    // An image can hold such an account.
    let contents = record(1500, "alice").replace(r#""hash":"h""#, r#""hash":"""#);
    write(&context, &record_path(alice), &contents).await;
    let context = Context {
        users_manager: reload(&context).await,
        ..context
    };
    assert_matches!(
        authentication::user::authenticate_user(&context, "alice", &new_password()[..0]).await,
        Err(Error::PasswordNotSet)
    );
    assert_eq!(
        authentication::user::set_first_password(&context, "alice", &password)
            .await
            .unwrap(),
        alice
    );
    assert_eq!(
        authentication::user::authenticate_user(&context, "alice", &password)
            .await
            .unwrap(),
        alice
    );
}

#[task::test]
async fn a_renamed_account_is_complete_after_each_power_cut() {
    let (device, context, alice, _) = disk_with_an_account().await;
    let before = read(&context, &record_path(alice)).await;
    check_each_cut(
        &device.image(),
        async |context| authentication::user::change_user_name(context, "alice", "alicia").await,
        async |boot, was_cut| {
            let name = boot.users_manager.get_user_name(alice).unwrap();
            assert!(name == "alicia" || was_cut);
            assert_eq!(
                read(boot, &record_path(alice)).await,
                before.replace(r#""name":"alice""#, &format!(r#""name":"{name}""#))
            );
        },
    )
    .await;
}

#[task::test]
async fn verify_and_change_user_password_updates_the_password() {
    let context = fixture().await;
    let original_password = random_password(&context).await;
    let new_password = random_password(&context).await;
    let alice = authentication::user::create_user(&context, "alice", &original_password, None)
        .await
        .unwrap();

    authentication::user::verify_and_change_user_password(
        &context,
        alice,
        &original_password,
        &new_password,
    )
    .await
    .unwrap();

    assert_eq!(
        authentication::user::authenticate_user(&context, "alice", &new_password)
            .await
            .unwrap(),
        alice
    );
    assert_matches!(
        authentication::user::authenticate_user(&context, "alice", &original_password).await,
        Err(Error::InvalidPassword)
    );
}

#[task::test]
async fn verify_and_change_user_password_with_wrong_password_changes_nothing() {
    let context = fixture().await;
    let original_password = random_password(&context).await;
    let wrong_password = random_password(&context).await;
    let new_password = random_password(&context).await;
    let alice = authentication::user::create_user(&context, "alice", &original_password, None)
        .await
        .unwrap();
    let before = read(&context, &record_path(alice)).await;

    assert_matches!(
        authentication::user::verify_and_change_user_password(
            &context,
            alice,
            &original_password,
            &new_password[..0]
        )
        .await,
        Err(Error::EmptyPassword)
    );
    // The built-in root identity has no account record.
    assert!(
        authentication::user::verify_and_change_user_password(
            &context,
            users::UserIdentifier::ROOT,
            &original_password,
            &new_password
        )
        .await
        .is_err()
    );
    assert!(!exists(&context, &record_path(UserIdentifier::ROOT)).await);
    assert_matches!(
        authentication::user::verify_and_change_user_password(
            &context,
            alice,
            &wrong_password,
            &new_password
        )
        .await,
        Err(Error::InvalidPassword)
    );

    assert_eq!(read(&context, &record_path(alice)).await, before);
    assert_eq!(
        authentication::user::authenticate_user(&context, "alice", &original_password)
            .await
            .unwrap(),
        alice
    );
    assert_matches!(
        authentication::user::authenticate_user(&context, "alice", &new_password).await,
        Err(Error::InvalidPassword)
    );
}

#[task::test]
async fn verify_and_change_user_password_follows_identifier_after_rename() {
    let context = fixture().await;
    let password = random_password(&context).await;
    let new_password = random_password(&context).await;
    let alice = authentication::user::create_user(&context, "alice", &password, None)
        .await
        .unwrap();
    let bob = authentication::user::create_user(&context, "bob", &password, None)
        .await
        .unwrap();

    // Rename alice to alicia and give the name alice to bob. Both accounts share
    // the same password, so only resolving by identifier keeps bob unchanged.
    authentication::user::change_user_name(&context, "alice", "alicia")
        .await
        .unwrap();
    authentication::user::change_user_name(&context, "bob", "alice")
        .await
        .unwrap();

    authentication::user::verify_and_change_user_password(
        &context,
        alice,
        &password,
        &new_password,
    )
    .await
    .unwrap();

    assert_eq!(
        authentication::user::authenticate_user(&context, "alicia", &new_password)
            .await
            .unwrap(),
        alice
    );
    assert_matches!(
        authentication::user::authenticate_user(&context, "alicia", &password).await,
        Err(Error::InvalidPassword)
    );
    assert_eq!(
        authentication::user::authenticate_user(&context, "alice", &password)
            .await
            .unwrap(),
        bob
    );
    assert_matches!(
        authentication::user::authenticate_user(&context, "alice", &new_password).await,
        Err(Error::InvalidPassword)
    );
}

#[task::test]
async fn verify_and_change_user_password_keeps_other_changes_out_while_it_yields() {
    let context = fixture().await;
    let password = random_password(&context).await;
    let new_password = random_password(&context).await;
    let alice = authentication::user::create_user(&context, "alice", &password, None)
        .await
        .unwrap();

    let mut change = pin!(authentication::user::verify_and_change_user_password(
        &context,
        alice,
        &password,
        &new_password,
    ));
    let mut rename = pin!(authentication::user::change_user_name(
        &context, "alice", "alicia"
    ));
    // Try the rename at each point where the change yields.
    let mut yields = 0;
    poll_fn(|poll_context| {
        let result = change.as_mut().poll(poll_context);
        if result.is_pending() {
            yields += 1;
            assert!(rename.as_mut().poll(poll_context).is_pending());
        }
        result
    })
    .await
    .unwrap();
    // The check and the new hash each yield 31 times: 2,000 rounds in parts of 64.
    assert!(yields >= 62, "{yields}");

    // The rename starts after the change, so it keeps the new password.
    rename.await.unwrap();
    assert_eq!(
        authentication::user::authenticate_user(&context, "alicia", &new_password)
            .await
            .unwrap(),
        alice
    );
    assert_matches!(
        authentication::user::authenticate_user(&context, "alicia", &password).await,
        Err(Error::InvalidPassword)
    );
}

#[task::test]
async fn verify_and_change_user_password_refuses_a_record_of_another_identifier() {
    let context = fixture().await;
    let password = random_password(&context).await;
    let new_password = random_password(&context).await;
    let alice = authentication::user::create_user(&context, "alice", &password, None)
        .await
        .unwrap();
    let bob = authentication::user::create_user(&context, "bob", &password, None)
        .await
        .unwrap();

    // Place bob's record at alice's path while the registry maps alice to its identifier.
    let bob_record = read(&context, &record_path(bob)).await;
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        record_path(alice).as_str(),
        bob_record.as_bytes(),
    )
    .await
    .unwrap();

    assert_matches!(
        authentication::user::verify_and_change_user_password(
            &context,
            alice,
            &password,
            &new_password
        )
        .await,
        Err(Error::InvalidRecord)
    );
    assert_eq!(read(&context, &record_path(alice)).await, bob_record);
    assert_eq!(
        authentication::user::authenticate_user(&context, "bob", &password)
            .await
            .unwrap(),
        bob
    );
}

#[task::test]
async fn verify_and_change_user_password_fails_after_an_administrator_change() {
    let random = Box::leak(Box::<PausingRandomDevice>::default());
    let context = fixture_with_random(random).await;

    let original_password = random_password(&context).await;
    let administrator_password = random_password(&context).await;
    let user_password = random_password(&context).await;
    let alice = authentication::user::create_user(&context, "alice", &original_password, None)
        .await
        .unwrap();

    // Pause the administrator change after it reads the record, while it holds ACCOUNT_MUTATIONS.
    *random.0.lock().unwrap() = true;
    let mut administrator_change = pin!(authentication::user::change_user_password(
        &context,
        "alice",
        &administrator_password
    ));
    pause_at_random(random, administrator_change.as_mut()).await;
    assert!(!*random.0.lock().unwrap());

    let mut user_change = pin!(authentication::user::verify_and_change_user_password(
        &context,
        alice,
        &original_password,
        &user_password
    ));
    assert_pending(user_change.as_mut()).await;

    administrator_change.await.unwrap();
    assert_matches!(user_change.await, Err(Error::InvalidPassword));
    assert_eq!(
        authentication::user::authenticate_user(&context, "alice", &administrator_password)
            .await
            .unwrap(),
        alice
    );
    assert_matches!(
        authentication::user::authenticate_user(&context, "alice", &original_password).await,
        Err(Error::InvalidPassword)
    );
    assert_matches!(
        authentication::user::authenticate_user(&context, "alice", &user_password).await,
        Err(Error::InvalidPassword)
    );
}
