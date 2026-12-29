#![cfg(target_os = "linux")]
use core::assert_matches;

use authentication::{Context, Error};
use core::{
    future::{Future, poll_fn},
    ops::AsyncFn,
    pin::{Pin, pin},
    task::{Context as PollContext, Poll},
};
use file_system::{
    CharacterDevice, DirectBaseOperations, DirectCharacterDevice, DirectSynchronousOperations,
    Kind, MountOperations, Path, Permissions, Size,
};
use users::{GroupIdentifier, UserIdentifier};
use virtual_file_system::File;
testing_support::instantiate_global_allocator!();

#[path = "support/cut_device.rs"]
mod cut_device;
#[path = "support/mod.rs"]
mod support;
use cut_device::CutDevice;
use support::{
    PausingRandomDevice, assert_pending, exists, mount, random_password, read, reload, remount,
};

async fn fixture() -> Context<'static> {
    fixture_with_random(&testing_support::RandomDevice).await
}

async fn fixture_with_random(random: &'static dyn CharacterDevice) -> Context<'static> {
    let file_system = little_fs::FileSystem::new_format(
        file_system::MemoryDevice::<512>::new_static(512 * 1024),
        little_fs::Options::new(256),
    )
    .unwrap();
    let context = mount(file_system, random, true).await;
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
    let record = read(&context, "/system/accounts/users/alice").await;
    assert!(record.contains(r#""version":1"#), "{record}");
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
    assert!(!exists(&context, "/system/accounts/users/a").await);
    assert!(!exists(&context, "/system/accounts/users/root").await);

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
    // Lookups cannot escape the accounts directory either.
    assert_matches!(
        authentication::user::authenticate_user(&context, "../groups/people", &password).await,
        Err(Error::InvalidUserName)
    );
}

#[task::test]
async fn version_zero_records_fall_back_to_the_identifier_home_without_writing() {
    let context = fixture().await;
    let legacy = br#"{"identifier":42,"name":"bob","primary_group":1000,"hash":"saved-hash","salt":"saved-salt"}"#;
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        &"/system/accounts/users/bob",
        legacy,
    )
    .await
    .unwrap();
    let modification = context
        .virtual_file_system
        .get_statistics(&"/system/accounts/users/bob")
        .await
        .unwrap()
        .modification;

    let users_manager = reload(&context).await;
    let bob = UserIdentifier::new(42);
    assert_eq!(users_manager.get_user_name(bob).unwrap(), "bob");
    assert_eq!(users_manager.get_user_home(bob).unwrap(), "/users/42");
    // Loading is read-only: the record is untouched.
    assert_eq!(
        read(&context, "/system/accounts/users/bob")
            .await
            .as_bytes(),
        legacy
    );
    assert_eq!(
        context
            .virtual_file_system
            .get_statistics(&"/system/accounts/users/bob")
            .await
            .unwrap()
            .modification,
        modification
    );

    // Rewriting the record for another reason records the same home.
    let context = Context {
        users_manager,
        ..context
    };
    let password = random_password(&context).await;
    authentication::user::change_user_password(&context, "bob", &password)
        .await
        .unwrap();
    let record = read(&context, "/system/accounts/users/bob").await;
    assert!(record.contains(r#""version":1"#), "{record}");
    assert!(record.contains(r#""home":"/users/42""#), "{record}");
    assert_eq!(
        reload(&context).await.get_user_home(bob).unwrap(),
        "/users/42"
    );
    assert_eq!(
        authentication::user::authenticate_user(&context, "bob", &password)
            .await
            .unwrap(),
        bob
    );
}

#[task::test]
async fn unsupported_records_are_not_loaded() {
    let context = fixture().await;
    let password = random_password(&context).await;
    for (name, record) in [
        (
            "future",
            r#"{"version":2,"identifier":50,"name":"future","primary_group":1000,"home":"/users/future","hash":"h","salt":"s"}"#,
        ),
        (
            "escaped",
            r#"{"version":1,"identifier":51,"name":"escaped","primary_group":1000,"home":"/system","hash":"h","salt":"s"}"#,
        ),
    ] {
        File::write_to_path(
            context.virtual_file_system,
            context.task,
            &format!("/system/accounts/users/{name}").as_str(),
            record.as_bytes(),
        )
        .await
        .unwrap();
    }
    let users_manager = reload(&context).await;
    assert!(!users_manager.exists_user(UserIdentifier::new(50)).unwrap());
    assert!(!users_manager.exists_user(UserIdentifier::new(51)).unwrap());
    assert_matches!(
        authentication::user::authenticate_user(&context, "future", &password).await,
        Err(Error::UnsupportedUserRecordVersion)
    );
    assert_matches!(
        authentication::user::authenticate_user(&context, "escaped", &password).await,
        Err(Error::InvalidUserHome)
    );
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
    assert!(!exists(&context, "/system/accounts/users/alice").await);
    assert!(
        !exists(
            &context,
            &format!("/system/accounts/.user-{}.tmp", alice.as_u16())
        )
        .await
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

    // The renamed account still owns /users/alice, so the old name cannot be
    // given to a new account.
    assert_matches!(
        authentication::user::create_user(&context, "alice", &password, None).await,
        Err(Error::UserHomeAlreadyUsed)
    );

    let users_manager = reload(&context).await;
    assert_eq!(users_manager.get_user_name(alice).unwrap(), "alicia");
    assert_eq!(users_manager.get_user_home(alice).unwrap(), "/users/alice");
    assert_eq!(users_manager.get_user_home(bob).unwrap(), "/users/bob");
}

#[task::test]
async fn an_interrupted_rename_loads_under_the_new_name() {
    let context = fixture().await;

    let password = random_password(&context).await;
    let alice = authentication::user::create_user(&context, "alice", &password, None)
        .await
        .unwrap();
    // Power loss after the record file was moved but before it was rewritten.
    context
        .virtual_file_system
        .rename(
            context.task,
            &"/system/accounts/users/alice",
            &"/system/accounts/users/alicia",
        )
        .await
        .unwrap();
    let users_manager = reload(&context).await;
    assert_eq!(users_manager.get_user_name(alice).unwrap(), "alicia");
    assert_eq!(users_manager.get_user_home(alice).unwrap(), "/users/alice");
    let boot = Context {
        users_manager,
        ..context
    };
    assert_eq!(
        authentication::user::authenticate_user(&boot, "alicia", &password)
            .await
            .unwrap(),
        alice
    );
}

#[task::test]
async fn creating_an_account_preserves_an_existing_home() {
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
        authentication::user::create_user(&context, "carol", &password, Some(identifier))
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
    assert!(!exists(&context, "/system/accounts/users/carol").await);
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
async fn a_failed_rewrite_still_commits_the_rename() {
    let context = fixture().await;

    let password = random_password(&context).await;
    let alice = authentication::user::create_user(&context, "alice", &password, None)
        .await
        .unwrap();
    // A non-empty directory in place of the temporary record makes the
    // rewrite fail: removing it is refused.
    let vfs = context.virtual_file_system;
    let temporary = format!("/system/accounts/.user-{}.tmp", alice.as_u16());
    vfs.create_directory(context.task, &temporary.as_str())
        .await
        .unwrap();
    File::write_to_path(
        vfs,
        context.task,
        &format!("{temporary}/occupied").as_str(),
        b"blocked",
    )
    .await
    .unwrap();

    authentication::user::change_user_name(&context, "alice", "alicia")
        .await
        .unwrap();

    // The rewrite failed: the moved record still holds the old name.
    let record = read(&context, "/system/accounts/users/alicia").await;
    assert!(record.contains(r#""name":"alice""#), "{record}");
    // The registry follows the moved record, so the new name is not free.
    assert_eq!(
        context.users_manager.get_user_name(alice).unwrap(),
        "alicia"
    );
    assert_matches!(
        authentication::user::create_user(&context, "alicia", &password, None).await,
        Err(Error::Users(users::Error::DuplicateUserName))
    );
    assert_eq!(
        authentication::user::authenticate_user(&context, "alicia", &password)
            .await
            .unwrap(),
        alice
    );
    let users_manager = reload(&context).await;
    assert_eq!(users_manager.get_user_name(alice).unwrap(), "alicia");
}

#[task::test]
async fn an_existing_record_is_never_overwritten() {
    let context = fixture().await;
    let password = random_password(&context).await;
    // Written by newer firmware: skipped at load time, so not registered.
    let record = r#"{"version":2,"identifier":60,"name":"dave","primary_group":1000,"home":"/users/dave","hash":"h","salt":"s"}"#;
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        &"/system/accounts/users/dave",
        record.as_bytes(),
    )
    .await
    .unwrap();

    assert_matches!(
        authentication::user::create_user(&context, "dave", &password, None).await,
        Err(Error::Users(users::Error::DuplicateUserName))
    );
    assert_eq!(read(&context, "/system/accounts/users/dave").await, record);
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
    assert!(!exists(&context, "/system/accounts/users/carol").await);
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
async fn a_failed_record_save_leaves_the_home_available_for_retry() {
    for existing_home in [false, true] {
        let random = Box::leak(Box::<PausingRandomDevice>::default());
        let context = fixture_with_random(random).await;

        let password = random_password(&context).await;
        let vfs = context.virtual_file_system;
        let record = "/system/accounts/users/carol";
        let first_identifier = UserIdentifier::new(1500);
        let home = "/users/carol";
        if existing_home {
            vfs.create_directory(context.task, &home).await.unwrap();
            vfs.set_ownership(context.task, &home, Some(first_identifier), None)
                .await
                .unwrap();
        }

        // Install a conflicting record after the initial check, so the exclusive save fails.
        *random.0.lock().unwrap() = true;
        let mut create = pin!(authentication::user::create_user(
            &context,
            "carol",
            &password,
            Some(first_identifier)
        ));
        pause_at_random(random, create.as_mut()).await;
        assert!(!*random.0.lock().unwrap());
        File::write_to_path(vfs, context.task, &record, b"existing")
            .await
            .unwrap();

        assert_matches!(
            create.await,
            Err(Error::Users(users::Error::DuplicateUserName))
        );
        assert_eq!(read(&context, record).await, "existing");
        assert!(!context.users_manager.exists_user(first_identifier).unwrap());
        assert_eq!(exists(&context, home).await, existing_home);

        vfs.remove(context.task, record).await.unwrap();
        let retry_identifier = if existing_home {
            first_identifier
        } else {
            UserIdentifier::new(1501)
        };
        assert_eq!(
            authentication::user::create_user(&context, "carol", &password, Some(retry_identifier))
                .await
                .unwrap(),
            retry_identifier
        );
        assert_eq!(
            vfs.get_statistics(&home).await.unwrap().user,
            retry_identifier
        );
    }
}

#[task::test]
async fn an_explicit_version_zero_is_read_like_a_missing_version() {
    let context = fixture().await;
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        &"/system/accounts/users/frank",
        br#"{"version":0,"identifier":43,"name":"frank","primary_group":1000,"hash":"h","salt":"s"}"#,
    )
    .await
    .unwrap();
    let users_manager = reload(&context).await;
    assert_eq!(
        users_manager
            .get_user_home(UserIdentifier::new(43))
            .unwrap(),
        "/users/43"
    );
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
    for (name, path) in [
        ("alice", "/system/accounts/users/alice"),
        ("bob", "/system/accounts/users/bob"),
    ] {
        authentication::user::create_user(&context, name, &password, None)
            .await
            .unwrap();
        records.push(
            miniserde::json::from_str::<PasswordRecord>(&read(&context, path).await).unwrap(),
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
        authentication::user::create_user(&context, "alice", "password", None).await,
        Err(Error::FileSystem(io_error::Kind::InputOutput))
    );
    for path in [
        "/system/accounts/users/alice",
        "/system/accounts/groups/alice",
        "/users/alice",
    ] {
        assert!(!exists(&context, path).await, "{path}");
    }
    assert!(context.users_manager.get_user_identifier("alice").is_err());
    assert!(context.users_manager.get_group_identifier("alice").is_err());
}

#[task::test]
async fn legacy_passwords_cannot_open_a_session() {
    let context = fixture().await;
    let identifier = authentication::user::create_user(&context, "alice", "password", None)
        .await
        .unwrap();
    let user = authentication::user::User::new(
        identifier.as_u16(),
        "alice".into(),
        identifier.as_u16(),
        "/users/alice".into(),
        concat!(
            "7272eb26528a44af923af0078a1eea66f4de2e89a251dc495f2b2cbae0b2a9e64",
            "be3d74a0a35bf1b8b3221865ad15fc09e330d2009483923fb0d15c51984a787",
        )
        .into(),
        "abcdefghijklmnop".into(),
    );
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        &"/system/accounts/users/alice",
        miniserde::json::to_string(&user).as_bytes(),
    )
    .await
    .unwrap();

    let users_manager = reload(&context).await;
    let boot = Context {
        users_manager,
        ..context
    };
    assert_matches!(
        authentication::user::authenticate_user(&boot, "alice", "password").await,
        Err(Error::InvalidPassword)
    );
    assert_matches!(
        authentication::user::set_first_password(&boot, "alice", "replacement").await,
        Err(Error::PasswordAlreadySet)
    );
    assert_matches!(
        authentication::user::create_first_user(&boot, "bob", "password").await,
        Err(Error::AccountAlreadyExists)
    );
}

#[task::test]
async fn password_changes_take_turns_using_the_temporary_record() {
    let random = Box::leak(Box::<PausingRandomDevice>::default());
    let context = fixture_with_random(random).await;

    let original_password = random_password(&context).await;
    let first_password = random_password(&context).await;
    let second_password = random_password(&context).await;
    let user = authentication::user::create_user(&context, "alice", &original_password, None)
        .await
        .unwrap();
    let temporary = format!("/system/accounts/.user-{}.tmp", user.as_u16());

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
    assert!(!exists(&context, &temporary).await);
    assert_eq!(
        authentication::user::authenticate_user(&context, "alice", &first_password)
            .await
            .unwrap(),
        user
    );

    second.await.unwrap();
    assert!(!exists(&context, &temporary).await);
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

/// A caller sees the cause of a failed read, not the step that failed.
#[task::test]
async fn a_record_that_cannot_be_read_gives_the_cause() {
    let context = fixture().await;
    let password = random_password(&context).await;
    let mut buffer = Vec::new();
    for (name, content) in [("text", b"\xff" as &[u8]), ("syntax", b"{")] {
        for directory in ["users", "groups"] {
            File::write_to_path(
                context.virtual_file_system,
                context.task,
                format!("/system/accounts/{directory}/{name}").as_str(),
                content,
            )
            .await
            .unwrap();
        }
        assert_matches!(
            authentication::user::authenticate_user(&context, name, &password).await,
            Err(Error::InvalidRecord),
            "{name}"
        );
        assert_matches!(
            authentication::group::read_group_file(&context, &mut buffer, name).await,
            Err(Error::InvalidRecord),
            "{name}"
        );
    }
    assert_matches!(
        authentication::user::authenticate_user(&context, "absent", &password).await,
        Err(Error::FileSystem(io_error::Kind::NotFound))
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
    // A user and a group without a record, then a record that is not loaded.
    let manager = context.users_manager;
    manager
        .add_group(GroupIdentifier::new(2000), "registered", &[])
        .unwrap();
    let group = GroupIdentifier::new(1000);
    manager
        .add_user(UserIdentifier::new(2001), "present", group, "/users/2001")
        .unwrap();
    let unloaded = read(&context, "/system/accounts/users/alice")
        .await
        .replace("alice", "unloaded");
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/system/accounts/users/unloaded",
        unloaded.as_bytes(),
    )
    .await
    .unwrap();

    let sudo = UserIdentifier::new(SUDO.as_u16());
    for (name, identifier, expected) in [
        ("present", None, DuplicateUserName),
        // The name is checked before the identifier.
        ("present", Some(alice), DuplicateUserName),
        ("unloaded", None, DuplicateUserName),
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
        ("carol", Some(SUDO), InvalidGroupIdentifier),
        (
            "sudo",
            Some(GroupIdentifier::new(1500)),
            InvalidGroupIdentifier,
        ),
        // The users manager refuses this one after the record is written.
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
        ("alice", "unloaded", DuplicateUserName),
        ("unloaded", "carol", InvalidUserIdentifier),
    ] {
        assert_matches!(
            change_user_name(&context, name, new_name).await,
            Err(Error::Users(error)) if error == expected,
            "{name} to {new_name}"
        );
    }

    // No refusal leaves a record or changes the account.
    for name in ["present", "registered", "sudo", "carol"] {
        for directory in ["users", "groups"] {
            let path = format!("/system/accounts/{directory}/{name}");
            assert!(!exists(&context, &path).await, "{path}");
        }
    }
    assert_eq!(
        authenticate_user(&context, "alice", &password)
            .await
            .unwrap(),
        alice
    );
    let free = create_group(&context, "carol", None).await.unwrap();
    assert_eq!(manager.get_group_name(free).as_deref(), Ok("carol"));
}

/// A power cut can leave the private group of an account that was not created.
#[task::test]
async fn an_account_takes_its_unused_private_group() {
    let context = fixture().await;
    let password = random_password(&context).await;
    for name in ["carol", "dora"] {
        File::write_to_path(
            context.virtual_file_system,
            context.task,
            format!("/system/accounts/groups/{name}").as_str(),
            format!(r#"{{"identifier":1500,"name":"{name}","users":[],"private":true}}"#)
                .as_bytes(),
        )
        .await
        .unwrap();
    }
    let manager = context.users_manager;
    manager
        .add_group(GroupIdentifier::new(1600), "dora", &[])
        .unwrap();

    // Another group has the name.
    assert_matches!(
        authentication::user::create_user(&context, "dora", &password, None).await,
        Err(Error::Users(users::Error::DuplicateGroupName))
    );
    let carol = authentication::user::create_user(&context, "carol", &password, None)
        .await
        .unwrap();
    assert_eq!(carol, UserIdentifier::new(1500));
    assert!(manager.is_in_group(carol, GroupIdentifier::new(1500)));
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
    let (device, context, alice, password) = cut_disk().await;
    device.set_limit(0);
    assert_storage_error(&context, &password, io_error::Kind::InputOutput).await;
    device.set_limit(usize::MAX);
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

/// A rewritable disk with one account, snapshotted before the tested operation.
async fn cut_disk() -> (&'static CutDevice, Context<'static>, UserIdentifier, String) {
    let device = CutDevice::new();
    let file_system =
        little_fs::FileSystem::new_format(device, little_fs::Options::new(256)).unwrap();
    let context = mount(file_system, &testing_support::RandomDevice, true).await;
    let password = random_password(&context).await;
    let alice = authentication::user::create_user(&context, "alice", &password, None)
        .await
        .unwrap();
    (device, context, alice, password)
}

fn restore(device: &CutDevice, image: &[u8]) {
    assert_eq!(device.memory.write_sync(image, 0), Ok(CutDevice::CAPACITY));
}

fn snapshot(device: &CutDevice) -> Vec<u8> {
    let mut image = vec![0; CutDevice::CAPACITY];
    assert_eq!(
        device.memory.read_sync(&mut image, 0),
        Ok(CutDevice::CAPACITY)
    );
    image
}

/// Run `operation` once without a cut to count its device writes, then again
/// with the write cut at each count, retrying every cut. `retry` runs after a
/// reboot and must complete the operation.
async fn cut_at_each_write(
    device: &'static CutDevice,
    image: &[u8],
    operation: impl AsyncFn(&Context<'static>) -> authentication::Result<()> + Copy,
    retry: impl AsyncFn(&Context<'static>) -> authentication::Result<()> + Copy,
) {
    let boot = remount(device).await;
    device.set_limit(usize::MAX);
    operation(&boot).await.unwrap();
    let writes = device.state.lock().unwrap().writes;

    for cut in 0..=writes {
        restore(device, image);
        let context = remount(device).await;
        device.set_limit(cut);
        let _ = operation(&context).await;

        // Remount without flushing or unmounting the interrupted file system.
        device.set_limit(usize::MAX);
        let boot = remount(device).await;
        retry(&boot)
            .await
            .unwrap_or_else(|error| panic!("retry after write {cut}/{writes}: {error:?}"));
    }
    eprintln!("Verified {} LittleFS power-cut points", writes + 1);
}

#[task::test]
async fn a_password_change_recovers_after_each_write() {
    let (device, context, alice, password) = cut_disk().await;
    let replacement = random_password(&context).await;
    let image = snapshot(device);

    cut_at_each_write(
        device,
        &image,
        async |context| {
            authentication::user::change_user_password(context, "alice", &replacement).await
        },
        async |boot| {
            authentication::user::change_user_password(boot, "alice", &replacement).await?;
            assert_eq!(
                authentication::user::authenticate_user(boot, "alice", &replacement)
                    .await
                    .unwrap(),
                alice
            );
            assert_matches!(
                authentication::user::authenticate_user(boot, "alice", &password).await,
                Err(Error::InvalidPassword)
            );
            Ok(())
        },
    )
    .await;
}

#[task::test]
async fn a_first_password_recovers_after_each_write() {
    let (device, context, alice, _) = cut_disk().await;
    // An account without a password, as an older seed creates.
    let passwordless = authentication::user::User::new(
        alice.as_u16(),
        "alice".into(),
        alice.as_u16(),
        "/users/alice".into(),
        String::new(),
        String::new(),
    );
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/system/accounts/users/alice",
        miniserde::json::to_string(&passwordless).as_bytes(),
    )
    .await
    .unwrap();
    let password = random_password(&context).await;
    let image = snapshot(device);

    cut_at_each_write(
        device,
        &image,
        async |context| {
            authentication::user::set_first_password(context, "alice", &password)
                .await
                .map(|_| ())
        },
        async |boot| {
            if authentication::user::authenticate_user(boot, "alice", &password)
                .await
                .is_err()
            {
                // The cut happened before the new record was published.
                authentication::user::set_first_password(boot, "alice", &password).await?;
            }
            assert_eq!(
                authentication::user::authenticate_user(boot, "alice", &password)
                    .await
                    .unwrap(),
                alice
            );
            Ok(())
        },
    )
    .await;
}

#[task::test]
async fn a_renamed_account_recovers_after_each_write() {
    let (device, _context, alice, _password) = cut_disk().await;
    let image = snapshot(device);

    cut_at_each_write(
        device,
        &image,
        async |context| authentication::user::change_user_name(context, "alice", "alicia").await,
        async |boot| {
            // The interrupted rename moved the record or not: the account
            // loads under one of its two names.
            let name = if boot.users_manager.get_user_identifier("alicia").is_ok() {
                "alicia"
            } else {
                "alice"
            };
            // A later replacement of the same record must not be blocked by a
            // leftover temporary file.
            let replacement = random_password(boot).await;
            authentication::user::change_user_password(boot, name, &replacement).await?;
            assert_eq!(
                authentication::user::authenticate_user(boot, name, &replacement)
                    .await
                    .unwrap(),
                alice
            );
            authentication::user::change_user_name(boot, name, "roberta").await?;
            assert_eq!(
                authentication::user::authenticate_user(boot, "roberta", &replacement)
                    .await
                    .unwrap(),
                alice
            );
            Ok(())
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
    let temporary = format!("/system/accounts/.user-{}.tmp", alice.as_u16());

    authentication::user::verify_and_change_user_password(
        &context,
        alice,
        &original_password,
        &new_password,
    )
    .await
    .unwrap();

    assert!(!exists(&context, &temporary).await);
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
    let before = read(&context, "/system/accounts/users/alice").await;

    assert_matches!(
        authentication::user::verify_and_change_user_password(
            &context,
            alice,
            &original_password,
            &"a".repeat(0)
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
    assert!(!exists(&context, "/system/accounts/users/root").await);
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

    assert_eq!(read(&context, "/system/accounts/users/alice").await, before);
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
    assert!(!exists(&context, "/system/accounts/users/alice").await);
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
    let bob_record = read(&context, "/system/accounts/users/bob").await;
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/system/accounts/users/alice",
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
        Err(Error::Users(users::Error::InvalidUserIdentifier))
    );
    assert_eq!(
        read(&context, "/system/accounts/users/alice").await,
        bob_record
    );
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
