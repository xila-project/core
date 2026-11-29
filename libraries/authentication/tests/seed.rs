#![cfg(target_os = "linux")]
use authentication::{Context, Error, seed::initialize_seeded};
use core::{
    future::{Future, poll_fn},
    pin::{Pin, pin},
    task::{Context as PollContext, Poll},
};
use file_system::{
    CharacterDevice, DirectBaseOperations, DirectCharacterDevice, MountOperations, Size,
};
use std::sync::Mutex;
use users::{GroupIdentifier, UserIdentifier};
use virtual_file_system::{File, ItemStatic};
testing_support::instantiate_global_allocator!();

async fn fixture() -> Context<'static> {
    fixture_with_random(&testing_support::RandomDevice).await
}

async fn fixture_with_random(random: &'static dyn CharacterDevice) -> Context<'static> {
    let task_manager = task::test_manager();
    let users_manager = Box::leak(Box::new(users::Manager::new()));
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let fs = little_fs::FileSystem::new_format(
        file_system::MemoryDevice::<512>::new_static(512 * 1024),
        little_fs::Options::new(256),
    )
    .unwrap();
    let vfs = Box::leak(Box::new(
        virtual_file_system::initialize(task_manager, users_manager, time, fs).unwrap(),
    ));
    let task = task_manager.get_current_task_identifier().await;
    virtual_file_system::hierarchy::create_default_hierarchy(vfs, task)
        .await
        .unwrap();
    vfs.mount_static(
        task,
        &"/devices/random/source",
        ItemStatic::CharacterDevice(random),
    )
    .await
    .unwrap();
    vfs.mount_static(
        task,
        &"/devices/compute/hasher",
        ItemStatic::CharacterDevice(&drivers_core::HashDevice),
    )
    .await
    .unwrap();
    File::write_to_path(
        vfs,
        task,
        "/system/accounts/.seed-pending",
        b"xila-seed-v1\n",
    )
    .await
    .unwrap();
    Context {
        virtual_file_system: vfs,
        task_manager,
        users_manager,
        task,
    }
}

#[task::test]
async fn a_seeded_service_account_keeps_its_identifier_but_cannot_log_in() {
    let context = fixture().await;
    authentication::group::create_group(&context, "clock", Some(GroupIdentifier::new(1001)))
        .await
        .unwrap();
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/system/accounts/users/clock",
        br#"{"version":1,"identifier":1001,"name":"clock","primary_group":1001,"home":"/users/clock","hash":"!","salt":""}"#,
    )
    .await
    .unwrap();

    let mut users_manager = users::Manager::new();
    for _ in 0..2 {
        let boot = Context {
            users_manager: &users_manager,
            ..context
        };
        initialize_seeded(&boot).await.unwrap();
        let identifier = UserIdentifier::new(1001);
        assert_eq!(
            users_manager.get_user_identifier("clock").await.unwrap(),
            identifier
        );
        assert!(users_manager.is_login_disabled(identifier).await.unwrap());
        for password in ["", "!", "another password"] {
            let result = authentication::user::authenticate_user(&boot, "clock", password).await;
            assert!(matches!(result, Err(Error::LoginDisabled)));
            let result =
                authentication::user::set_first_password(&boot, "clock", password, "new password")
                    .await;
            assert!(matches!(result, Err(Error::LoginDisabled)));
        }
        let result =
            authentication::user::change_user_password(&boot, "clock", "replacement").await;
        assert!(matches!(result, Err(Error::LoginDisabled)));
        assert!(matches!(
            authentication::user::authenticate_user(&boot, "administrator", "").await,
            Err(Error::PasswordNotSet)
        ));
        users_manager = users::Manager::new();
    }
}

#[task::test]
async fn hashes_near_the_disabled_marker_remain_login_enabled() {
    for hash in ["!!", " "] {
        let context = fixture().await;
        authentication::group::create_group(&context, "clock", Some(GroupIdentifier::new(1001)))
            .await
            .unwrap();
        let record = format!(
            r#"{{"version":1,"identifier":1001,"name":"clock","primary_group":1001,"home":"/users/clock","hash":"{hash}","salt":""}}"#
        );
        File::write_to_path(
            context.virtual_file_system,
            context.task,
            "/system/accounts/users/clock",
            record.as_bytes(),
        )
        .await
        .unwrap();
        let users_manager = users::Manager::new();
        let boot = Context {
            users_manager: &users_manager,
            ..context
        };
        initialize_seeded(&boot).await.unwrap();
        let identifier = UserIdentifier::new(1001);
        assert_eq!(users_manager.is_login_disabled(identifier).await, Ok(false));
        assert!(matches!(
            authentication::user::authenticate_user(&boot, "clock", "password").await,
            Err(Error::InvalidPassword)
        ));
    }
}

#[task::test]
async fn first_install_and_restarts_preserve_existing_credentials() {
    for interrupted_after_group in [false, true] {
        let context = fixture().await;
        if interrupted_after_group {
            authentication::group::create_group(
                &context,
                "administrator",
                Some(GroupIdentifier::new(1000)),
            )
            .await
            .unwrap();
            // The retry represents a new boot with an empty in-memory user registry.
        }
        let users = users::Manager::new();
        let boot = Context {
            users_manager: &users,
            ..context
        };
        initialize_seeded(&boot).await.unwrap();
        let empty = String::new();
        let keep = random_password(&boot).await;
        // The seeded account has no password: no input opens a session.
        for password in [&empty, &keep] {
            assert!(matches!(
                authentication::user::authenticate_user(&boot, "administrator", password).await,
                Err(Error::PasswordNotSet)
            ));
        }
        assert_eq!(
            users
                .get_user_home(UserIdentifier::new(1000))
                .await
                .unwrap(),
            "/users/administrator"
        );
        let statistics = boot
            .virtual_file_system
            .get_statistics(&"/users/administrator")
            .await
            .unwrap();
        assert_eq!(statistics.kind, file_system::Kind::Directory);
        assert_eq!(statistics.user, UserIdentifier::new(1000));
        assert_eq!(statistics.group, GroupIdentifier::new(1000));
        assert_eq!(statistics.permissions, file_system::Permissions::USER_FULL);

        assert_eq!(
            authentication::user::set_first_password(&boot, "administrator", &empty, &keep)
                .await
                .unwrap(),
            UserIdentifier::new(1000)
        );
        // Simulate loss of power after accounts were saved but before clearing pending state.
        File::write_to_path(
            boot.virtual_file_system,
            boot.task,
            "/system/accounts/.seed-pending",
            b"xila-seed-v1\n",
        )
        .await
        .unwrap();
        let users = users::Manager::new();
        let reboot = Context {
            users_manager: &users,
            ..boot
        };
        initialize_seeded(&reboot).await.unwrap();
        assert!(
            authentication::user::authenticate_user(&reboot, "administrator", &keep)
                .await
                .is_ok()
        );
        assert!(matches!(
            authentication::user::authenticate_user(&reboot, "administrator", &empty).await,
            Err(Error::InvalidPassword)
        ));
        assert!(matches!(
            reboot
                .virtual_file_system
                .get_statistics(&"/system/accounts/.seed-pending")
                .await,
            Err(io_error::Kind::NotFound)
        ));
        // A legacy/existing installation has no pending marker and still reloads its users.
        let users = users::Manager::new();
        let existing = Context {
            users_manager: &users,
            ..reboot
        };
        initialize_seeded(&existing).await.unwrap();
        assert!(
            authentication::user::authenticate_user(&existing, "administrator", &keep)
                .await
                .is_ok()
        );
    }
}

#[task::test]
async fn invalid_pending_state_and_conflicting_accounts_are_preserved() {
    let context = fixture().await;
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/system/accounts/.seed-pending",
        b"wrong-version",
    )
    .await
    .unwrap();
    assert!(matches!(
        initialize_seeded(&context).await,
        Err(Error::FailedToReadUserFile(io_error::Kind::CorruptData))
    ));
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/system/accounts/.seed-pending",
        b"xila-seed-v1\n",
    )
    .await
    .unwrap();
    authentication::group::create_group(
        &context,
        "administrator",
        Some(GroupIdentifier::new(1001)),
    )
    .await
    .unwrap();
    let users = users::Manager::new();
    let boot = Context {
        users_manager: &users,
        ..context
    };
    assert!(matches!(
        initialize_seeded(&boot).await,
        Err(Error::FailedToReadUserFile(io_error::Kind::CorruptData))
    ));
    let mut data = vec![];
    let group = authentication::group::read_group_file(&boot, &mut data, "administrator")
        .await
        .unwrap();
    assert_eq!(group.get_identifier(), GroupIdentifier::new(1001));
}

#[task::test]
async fn a_user_that_takes_the_seed_identifier_keeps_seed_pending() {
    let context = fixture().await;
    let conflicting_user = authentication::user::User::new(
        1000,
        "existing".into(),
        0,
        "/users/existing".into(),
        String::new(),
        String::new(),
    );
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/system/accounts/users/existing",
        miniserde::json::to_string(&conflicting_user).as_bytes(),
    )
    .await
    .unwrap();
    let users = users::Manager::new();
    let boot = Context {
        users_manager: &users,
        ..context
    };

    assert!(matches!(
        initialize_seeded(&boot).await,
        Err(Error::FailedToReadUserFile(io_error::Kind::CorruptData))
    ));
    assert!(
        boot.virtual_file_system
            .get_statistics(&"/system/accounts/.seed-pending")
            .await
            .is_ok()
    );
}

async fn read_record(context: &Context<'_>) -> String {
    let mut buffer = vec![];
    File::read_from_path(
        context.virtual_file_system,
        context.task,
        "/system/accounts/users/administrator",
        &mut buffer,
    )
    .await
    .unwrap();
    String::from_utf8(buffer).unwrap()
}

/// SHA-512 of the empty password followed by `salt`, as the hash device
/// computes it, in lowercase hexadecimal.
async fn empty_password_hash(context: &Context<'_>, salt: &str) -> String {
    use device::hash::{HashAlgorithm, SET_ALGORITHM};
    let mut file = File::open(
        context.virtual_file_system,
        context.task,
        "/devices/compute/hasher",
        file_system::AccessFlags::READ_WRITE.into(),
    )
    .await
    .unwrap();
    file.control(SET_ALGORITHM, &(HashAlgorithm::Sha512 as u8))
        .await
        .unwrap();
    file.write(salt.as_bytes()).await.unwrap();
    let mut hash = [0; 64];
    file.read(&mut hash).await.unwrap();
    file.close(context.virtual_file_system).await.unwrap();
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

async fn random_password(context: &Context<'_>) -> String {
    let mut bytes = [0; 16];
    File::read_slice_from_path(
        context.virtual_file_system,
        context.task,
        "/devices/random/source",
        &mut bytes,
    )
    .await
    .unwrap();
    format!("{:032x}", u128::from_ne_bytes(bytes))
}

#[task::test]
async fn the_seeded_record_has_no_password_until_the_first_login_sets_one() {
    let context = fixture().await;
    initialize_seeded(&context).await.unwrap();
    let record = read_record(&context).await;
    assert!(record.contains(r#""hash":"""#), "{record}");
    assert!(record.contains(r#""salt":"""#), "{record}");
    assert!(record.contains(r#""version":1"#), "{record}");
    let empty = String::new();
    let typed = random_password(&context).await;
    let chosen = random_password(&context).await;

    assert!(matches!(
        authentication::user::set_first_password(&context, "administrator", &typed, &empty).await,
        Err(Error::EmptyPassword)
    ));
    // A refused change keeps the account without a password.
    assert!(matches!(
        authentication::user::authenticate_user(&context, "administrator", &empty).await,
        Err(Error::PasswordNotSet)
    ));
    assert!(matches!(
        authentication::user::change_user_password(&context, "administrator", &empty).await,
        Err(Error::EmptyPassword)
    ));

    // Any typed password leads to the first password of a seeded record.
    authentication::user::set_first_password(&context, "administrator", &typed, &chosen)
        .await
        .unwrap();
    assert_eq!(
        authentication::user::authenticate_user(&context, "administrator", &chosen)
            .await
            .unwrap(),
        UserIdentifier::new(1000)
    );
    for password in [&empty, &typed] {
        assert!(matches!(
            authentication::user::authenticate_user(&context, "administrator", password).await,
            Err(Error::InvalidPassword)
        ));
    }
    // Once set, the password changes only through authentication.
    for current in [&empty, &chosen] {
        assert!(matches!(
            authentication::user::set_first_password(&context, "administrator", current, &typed)
                .await,
            Err(Error::PasswordAlreadySet)
        ));
    }
    assert!(
        authentication::user::authenticate_user(&context, "administrator", &chosen)
            .await
            .is_ok()
    );
}

#[task::test]
async fn a_record_saved_with_an_empty_password_must_set_a_password() {
    let context = fixture().await;
    initialize_seeded(&context).await.unwrap();
    // The record of an earlier seed: a hash of the empty password.
    let salt = random_password(&context).await;
    let hash = empty_password_hash(&context, &salt).await;
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/system/accounts/users/administrator",
        format!(
            r#"{{"version":1,"identifier":1000,"name":"administrator","primary_group":1000,"home":"/users/administrator","hash":"{hash}","salt":"{salt}"}}"#
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let empty = String::new();
    let guess = random_password(&context).await;
    let chosen = random_password(&context).await;

    assert!(matches!(
        authentication::user::authenticate_user(&context, "administrator", &empty).await,
        Err(Error::PasswordNotSet)
    ));
    assert!(matches!(
        authentication::user::authenticate_user(&context, "administrator", &guess).await,
        Err(Error::InvalidPassword)
    ));
    // Only the empty password, the one the login typed, proves the state.
    assert!(matches!(
        authentication::user::set_first_password(&context, "administrator", &guess, &chosen).await,
        Err(Error::PasswordAlreadySet)
    ));
    authentication::user::set_first_password(&context, "administrator", &empty, &chosen)
        .await
        .unwrap();
    assert!(
        authentication::user::authenticate_user(&context, "administrator", &chosen)
            .await
            .is_ok()
    );
    assert!(!read_record(&context).await.contains(&hash));
}

#[task::test]
async fn a_first_password_is_refused_for_an_account_with_a_password() {
    let context = fixture().await;
    initialize_seeded(&context).await.unwrap();
    let group = GroupIdentifier::new(1000);
    let secret = random_password(&context).await;
    let replacement = random_password(&context).await;
    let empty = String::new();
    authentication::user::create_user(&context, "alice", &secret, group, None)
        .await
        .unwrap();
    for current in [&secret, &empty] {
        assert!(matches!(
            authentication::user::set_first_password(&context, "alice", current, &replacement)
                .await,
            Err(Error::PasswordAlreadySet)
        ));
    }
    assert!(
        authentication::user::authenticate_user(&context, "alice", &secret)
            .await
            .is_ok()
    );
    assert!(matches!(
        authentication::user::create_user(&context, "bob", &empty, group, None).await,
        Err(Error::EmptyPassword)
    ));
    assert!(
        context
            .virtual_file_system
            .get_statistics(&"/system/accounts/users/bob")
            .await
            .is_err()
    );
}

/// Suspend the next salt read for one poll.
#[derive(Default)]
struct PausingRandomDevice(Mutex<bool>);

impl DirectBaseOperations for PausingRandomDevice {
    fn read(
        &self,
        context: &mut PollContext<'_>,
        buffer: &mut [u8],
        position: Size,
    ) -> Poll<io_error::Result<usize>> {
        if core::mem::take(&mut *self.0.lock().unwrap()) {
            context.waker().wake_by_ref();
            return Poll::Pending;
        }
        testing_support::RandomDevice.read(context, buffer, position)
    }

    fn write(
        &self,
        context: &mut PollContext<'_>,
        buffer: &[u8],
        position: Size,
    ) -> Poll<io_error::Result<usize>> {
        testing_support::RandomDevice.write(context, buffer, position)
    }
}

impl MountOperations for PausingRandomDevice {}
impl DirectCharacterDevice for PausingRandomDevice {}

async fn assert_pending<F: Future>(mut operation: Pin<&mut F>) {
    poll_fn(|context| {
        assert!(operation.as_mut().poll(context).is_pending());
        Poll::Ready(())
    })
    .await;
}

#[task::test]
async fn two_first_logins_cannot_both_set_a_password() {
    let random = Box::leak(Box::<PausingRandomDevice>::default());
    let context = fixture_with_random(random).await;
    initialize_seeded(&context).await.unwrap();
    let typed = random_password(&context).await;
    let first_password = random_password(&context).await;
    let second_password = random_password(&context).await;
    let temporary = "/system/accounts/.user-1000.tmp";

    // The first login stops in its salt generation, with the account lock held.
    *random.0.lock().unwrap() = true;
    let mut first = pin!(authentication::user::set_first_password(
        &context,
        "administrator",
        &typed,
        &first_password
    ));
    assert_pending(first.as_mut()).await;
    assert!(!*random.0.lock().unwrap());

    let mut second = pin!(authentication::user::set_first_password(
        &context,
        "administrator",
        &typed,
        &second_password
    ));
    assert_pending(second.as_mut()).await;

    assert_eq!(first.await.unwrap(), UserIdentifier::new(1000));
    assert!(matches!(second.await, Err(Error::PasswordAlreadySet)));
    assert!(
        context
            .virtual_file_system
            .get_statistics(&temporary)
            .await
            .is_err()
    );
    assert!(
        authentication::user::authenticate_user(&context, "administrator", &first_password)
            .await
            .is_ok()
    );
    assert!(matches!(
        authentication::user::authenticate_user(&context, "administrator", &second_password).await,
        Err(Error::InvalidPassword)
    ));
}
