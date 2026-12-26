#![cfg(target_os = "linux")]
//! Booting loads only real account records and logs only genuine failures.
use core::assert_matches;
use core::task::{Context as PollContext, Poll};

use authentication::{Context, Error, MAXIMUM_ACCOUNT_RECORD_SIZE};
use file_system::{DirectBaseOperations, DirectCharacterDevice, Kind, MountOperations, Size};
use log::LoggerTrait;
use std::fmt;
use std::sync::Mutex;
use users::{
    GroupIdentifier,
    names::{SUDO_GROUP_IDENTIFIER, SUDO_GROUP_NAME},
};
use virtual_file_system::{Directory, File, ItemStatic};
testing_support::instantiate_global_allocator!();

/// Collects every message written through the global logger.
struct Capture(Mutex<Vec<String>>);

impl LoggerTrait for Capture {
    fn enabled(&self, _: log::Level) -> bool {
        true
    }

    fn write(&self, arguments: fmt::Arguments) {
        self.0.lock().unwrap().push(arguments.to_string());
    }
}

static CAPTURE: Capture = Capture(Mutex::new(Vec::new()));

fn clear_messages() {
    CAPTURE.0.lock().unwrap().clear();
}

fn messages() -> Vec<String> {
    CAPTURE.0.lock().unwrap().clone()
}

async fn fixture() -> Context<'static> {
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
        virtual_file_system::initialize(task_manager, users_manager, time, fs, 1).unwrap(),
    ));
    let task = task_manager.get_current_task_identifier().await;
    virtual_file_system::hierarchy::create_default_hierarchy(vfs, task)
        .await
        .unwrap();
    vfs.mount_static(
        task,
        &"/devices/random/source",
        ItemStatic::CharacterDevice(&testing_support::RandomDevice),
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

async fn entries(context: &Context<'_>, path: &str) -> Vec<(String, Kind)> {
    Directory::open(context.virtual_file_system, context.task, path)
        .await
        .unwrap()
        .map(|entry| (entry.name, entry.kind))
        .collect()
}

/// Load every account into a fresh registry, as a boot does.
async fn load(context: &Context<'_>) -> &'static users::Manager {
    let users_manager: &'static users::Manager = Box::leak(Box::new(users::Manager::new()));
    authentication::load_all_users_and_groups(&Context {
        virtual_file_system: context.virtual_file_system,
        task_manager: context.task_manager,
        users_manager,
        task: context.task,
    })
    .await
    .unwrap();
    users_manager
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

#[derive(Default)]
struct RecordSource(Mutex<usize>);

impl DirectBaseOperations for RecordSource {
    fn read(
        &self,
        _: &mut PollContext<'_>,
        buffer: &mut [u8],
        _: Size,
    ) -> Poll<io_error::Result<usize>> {
        let mut read = self.0.lock().unwrap();
        let remaining = 2 * MAXIMUM_ACCOUNT_RECORD_SIZE - *read;
        let count = buffer.len().min(remaining);
        buffer[..count].fill(b' ');
        *read += count;
        Poll::Ready(Ok(count))
    }

    fn write(&self, _: &mut PollContext<'_>, _: &[u8], _: Size) -> Poll<io_error::Result<usize>> {
        Poll::Ready(Err(io_error::Kind::PermissionDenied))
    }
}

impl MountOperations for RecordSource {}
impl DirectCharacterDevice for RecordSource {}

#[task::test]
async fn record_readers_stop_at_one_byte_over_the_limit() {
    let context = fixture().await;
    let source = Box::leak(Box::new(RecordSource::default()));
    for path in [
        "/system/accounts/users/oversize",
        "/system/accounts/groups/oversize",
    ] {
        context
            .virtual_file_system
            .mount_static(context.task, &path, ItemStatic::CharacterDevice(source))
            .await
            .unwrap();
    }

    let mut buffer = Vec::new();
    assert_matches!(
        authentication::user::read_user_file(&context, &mut buffer, "oversize").await,
        Err(Error::FailedToReadUserFile(io_error::Kind::FileTooLarge))
    );
    assert_eq!(
        core::mem::take(&mut *source.0.lock().unwrap()),
        MAXIMUM_ACCOUNT_RECORD_SIZE + 1
    );
    assert_matches!(
        authentication::group::read_group_file(&context, &mut buffer, "oversize").await,
        Err(Error::FailedToReadGroupFile(io_error::Kind::FileTooLarge))
    );
    assert_eq!(*source.0.lock().unwrap(), MAXIMUM_ACCOUNT_RECORD_SIZE + 1);
}

#[task::test]
async fn boot_skips_an_oversize_group_and_accounts_that_cannot_load() {
    log::initialize(&CAPTURE).unwrap();
    let context = fixture().await;
    let virtual_file_system = context.virtual_file_system;
    let task = context.task;
    let group_path = "/system/accounts/groups/extra";
    let user_path = "/system/accounts/users/bad";

    let mut full = br#"{"identifier":1000,"name":"people","users":[1001]}"#.to_vec();
    full.resize(MAXIMUM_ACCOUNT_RECORD_SIZE, b' ');
    File::write_to_path(
        virtual_file_system,
        task,
        "/system/accounts/groups/people",
        &full,
    )
    .await
    .unwrap();
    let mut oversized = br#"{"identifier":1002,"name":"extra","users":[]}"#.to_vec();
    oversized.resize(MAXIMUM_ACCOUNT_RECORD_SIZE + 1, b' ');
    File::write_to_path(virtual_file_system, task, group_path, &oversized)
        .await
        .unwrap();
    let bad_user = br#"{"identifier":1003,"name":"bad","primary_group":1000,"hash":"","salt":"","unknown":[[]]}"#;
    File::write_to_path(virtual_file_system, task, user_path, bad_user)
        .await
        .unwrap();
    // Read before `good`: only root is a member of the root group.
    File::write_to_path(
        virtual_file_system,
        task,
        "/system/accounts/users/eve",
        br#"{"identifier":1004,"name":"eve","primary_group":0,"hash":"","salt":""}"#,
    )
    .await
    .unwrap();
    let good_user =
        br#"{"identifier":1001,"name":"good","primary_group":1000,"hash":"","salt":""}"#;
    File::write_to_path(
        virtual_file_system,
        task,
        "/system/accounts/users/good",
        good_user,
    )
    .await
    .unwrap();

    clear_messages();
    let loaded = load(&context).await;
    assert_eq!(
        loaded.get_group_identifier("people").unwrap(),
        GroupIdentifier::new(1000)
    );
    assert_eq!(
        loaded
            .get_user_name(users::UserIdentifier::new(1001))
            .unwrap(),
        "good"
    );
    assert_matches!(
        loaded.get_group_identifier("extra"),
        Err(users::Error::InvalidGroupIdentifier)
    );
    assert_matches!(
        loaded.get_user_name(users::UserIdentifier::new(1003)),
        Err(users::Error::InvalidUserIdentifier)
    );
    assert!(!loaded.is_in_group(users::UserIdentifier::new(1004), GroupIdentifier::ROOT));
    assert!(
        !loaded
            .exists_user(users::UserIdentifier::new(1004))
            .unwrap()
    );
    let logs = messages();
    assert!(
        logs.iter()
            .any(|message| message.contains("Skipped a group record")),
        "{logs:?}"
    );
    assert!(
        logs.iter()
            .any(|message| message.contains("Skipped an account record")),
        "{logs:?}"
    );
    assert!(
        logs.iter()
            .any(|message| message.contains("account record with an invalid group")),
        "{logs:?}"
    );

    let mut retained = Vec::new();
    File::read_from_path(virtual_file_system, task, group_path, &mut retained)
        .await
        .unwrap();
    assert_eq!(retained, oversized);
    File::read_from_path(virtual_file_system, task, user_path, &mut retained)
        .await
        .unwrap();
    assert_eq!(retained, bad_user);
}

#[task::test]
async fn loading_skips_special_entries_and_logs_only_real_failures() {
    log::initialize(&CAPTURE).unwrap();
    let context = fixture().await;
    authentication::group::create_group(&context, "people", Some(GroupIdentifier::new(1000)))
        .await
        .unwrap();
    let password = random_password(&context).await;
    let alice = authentication::user::create_user(&context, "alice", &password, None)
        .await
        .unwrap();

    // The directory iterator reports the directory itself and its parent.
    let users = entries(&context, "/system/accounts/users").await;
    assert!(users.contains(&(".".into(), Kind::Directory)), "{users:?}");
    assert!(users.contains(&("..".into(), Kind::Directory)), "{users:?}");

    // A clean disk loads without a single skipped record.
    clear_messages();
    let users_manager = load(&context).await;
    assert_eq!(users_manager.get_user_name(alice).unwrap(), "alice");
    assert_eq!(
        users_manager
            .get_group_name(GroupIdentifier::new(1000))
            .unwrap(),
        "people"
    );
    let skipped: Vec<_> = messages()
        .into_iter()
        .filter(|message| message.contains("Skipped an account record"))
        .collect();
    assert!(skipped.is_empty(), "{skipped:?}");

    // A stray directory is not a record and is ignored silently.
    virtual_file_system::Directory::create(
        context.virtual_file_system,
        context.task,
        "/system/accounts/users/stray",
    )
    .await
    .unwrap();
    clear_messages();
    load(&context).await;
    let skipped: Vec<_> = messages()
        .into_iter()
        .filter(|message| message.contains("Skipped"))
        .collect();
    assert!(skipped.is_empty(), "{skipped:?}");

    // Records that genuinely fail to load are still reported, once each.
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        &"/system/accounts/users/broken",
        b"not json",
    )
    .await
    .unwrap();
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        &"/system/accounts/groups/broken",
        b"not json",
    )
    .await
    .unwrap();
    // A record damaged into invalid UTF-8 is skipped too, not a panic.
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        &"/system/accounts/groups/garbled",
        b"\xff\xfe",
    )
    .await
    .unwrap();
    clear_messages();
    let users_manager = load(&context).await;
    assert_eq!(users_manager.get_user_name(alice).unwrap(), "alice");
    let skipped: Vec<_> = messages()
        .into_iter()
        .filter(|message| message.contains("Skipped"))
        .collect();
    assert_eq!(skipped.len(), 3, "{skipped:?}");
    assert!(
        skipped
            .iter()
            .any(|message| message.contains("Skipped a group record")),
        "{skipped:?}"
    );
    assert!(
        skipped
            .iter()
            .any(|message| message.contains("Skipped an account record")),
        "{skipped:?}"
    );

    // The duplicate has a working password from the first account. It must
    // never authenticate as that account, and the later account must load.
    let mut duplicate = Vec::new();
    File::read_from_path(
        context.virtual_file_system,
        context.task,
        &"/system/accounts/users/alice",
        &mut duplicate,
    )
    .await
    .unwrap();
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        &"/system/accounts/users/bob",
        &duplicate,
    )
    .await
    .unwrap();
    let carol = authentication::user::create_user(&context, "carol", &password, None)
        .await
        .unwrap();
    clear_messages();
    let users_manager = load(&context).await;
    let boot = Context {
        users_manager,
        ..context
    };
    assert_eq!(users_manager.get_user_name(alice).unwrap(), "alice");
    assert_eq!(users_manager.get_user_name(carol).unwrap(), "carol");
    assert_matches!(
        users_manager.get_user_identifier("bob"),
        Err(users::Error::InvalidUserIdentifier)
    );
    assert_eq!(
        authentication::user::authenticate_user(&boot, "alice", &password)
            .await
            .unwrap(),
        alice
    );
    assert_matches!(
        authentication::user::authenticate_user(&boot, "bob", &password).await,
        Err(authentication::Error::FailedToGetUserIdentifier(_))
    );
    let unset = authentication::user::User::new(
        alice.as_u16(),
        "bob".into(),
        1000,
        "/users/bob".into(),
        String::new(),
        String::new(),
    );
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        &"/system/accounts/users/bob",
        miniserde::json::to_string(&unset).as_bytes(),
    )
    .await
    .unwrap();
    assert_matches!(
        authentication::user::set_first_password(&boot, "bob", "new password").await,
        Err(authentication::Error::FailedToGetUserIdentifier(_))
    );
    let conflicts: Vec<_> = messages()
        .into_iter()
        .filter(|message| message.contains("duplicate user identifier"))
        .collect();
    assert_eq!(conflicts.len(), 1, "{conflicts:?}");
    assert!(conflicts[0].contains(&alice.as_u16().to_string()));

    // A record cannot attach credentials to the built-in root identity.
    let root = authentication::user::User::new(
        1500,
        "root".into(),
        1000,
        "/users/root-record".into(),
        String::new(),
        String::new(),
    );
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        &"/system/accounts/users/root",
        miniserde::json::to_string(&root).as_bytes(),
    )
    .await
    .unwrap();
    clear_messages();
    let root_boot = Context {
        users_manager: load(&context).await,
        ..context
    };
    let root_messages = messages();
    assert!(
        root_messages
            .iter()
            .any(|message| message.contains("duplicate user name for identifier 1500")),
        "{root_messages:?}"
    );
    assert!(
        root_messages
            .iter()
            .all(|message| !message.contains("root")),
        "{root_messages:?}"
    );
    assert_eq!(
        root_boot
            .users_manager
            .get_user_name(users::UserIdentifier::ROOT)
            .unwrap(),
        "root"
    );
    assert_matches!(
        root_boot
            .users_manager
            .get_user_name(users::UserIdentifier::new(1500)),
        Err(users::Error::InvalidUserIdentifier)
    );
    assert_matches!(
        authentication::user::set_first_password(&root_boot, "root", "new password").await,
        Err(authentication::Error::FailedToGetUserIdentifier(_))
    );
}

#[task::test]
async fn root_record_cannot_authenticate_or_change_password() {
    log::initialize(&CAPTURE).unwrap();
    let context = fixture().await;
    authentication::group::create_group(&context, "people", Some(GroupIdentifier::new(1000)))
        .await
        .unwrap();
    let password = random_password(&context).await;
    authentication::user::create_user(&context, "alice", &password, None)
        .await
        .unwrap();
    let mut buffer = Vec::new();
    let alice_record = authentication::user::read_user_file(&context, &mut buffer, "alice")
        .await
        .unwrap();
    let root = authentication::user::User::new(
        0,
        "root".into(),
        0,
        users::ROOT_HOME.into(),
        alice_record.get_hash().into(),
        alice_record.get_salt().into(),
    );
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        &"/system/accounts/users/root",
        miniserde::json::to_string(&root).as_bytes(),
    )
    .await
    .unwrap();

    clear_messages();
    let boot = Context {
        users_manager: load(&context).await,
        ..context
    };
    let log_messages = messages();
    assert!(
        log_messages
            .iter()
            .any(|message| message.contains("identifier 0")),
        "{log_messages:?}"
    );
    assert!(
        log_messages.iter().all(|message| !message.contains("root")),
        "{log_messages:?}"
    );
    for result in [
        authentication::user::authenticate_user(&boot, "root", &password)
            .await
            .map(|_| ()),
        authentication::user::set_first_password(&boot, "root", "replacement")
            .await
            .map(|_| ()),
        authentication::user::change_user_password(&boot, "root", "replacement")
            .await
            .map(|_| ()),
    ] {
        assert_matches!(
            result,
            Err(authentication::Error::FailedToGetUserIdentifier(_))
        );
    }
}

#[task::test]
async fn boot_skips_group_records_that_cannot_be_registered() {
    log::initialize(&CAPTURE).unwrap();
    let context = fixture().await;
    authentication::group::create_group(&context, SUDO_GROUP_NAME, Some(SUDO_GROUP_IDENTIFIER))
        .await
        .unwrap();
    let password = random_password(&context).await;
    let alice = authentication::user::create_first_user(&context, "alice", &password)
        .await
        .unwrap();
    let bob = authentication::user::create_user(&context, "bob", &password, None)
        .await
        .unwrap();

    // The primary group of `carol` is the identifier of a record that is skipped.
    let service = GroupIdentifier::NETWORK_CLIENTS.as_u16();
    let carol = format!(
        r#"{{"identifier":1500,"name":"carol","primary_group":{service},"hash":"","salt":""}}"#
    );
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/system/accounts/users/carol",
        carol.as_bytes(),
    )
    .await
    .unwrap();

    // Records are read in the order of their file names. A record is named after its
    // file, except in the copies.
    for (count, (file, identifier, name)) in [
        ("root", 0, "root"),
        ("service", service, "service"),
        ("admins", SUDO_GROUP_IDENTIFIER.as_u16(), "admins"),
        ("other", bob.as_u16(), "other"),
        ("a-copy", SUDO_GROUP_IDENTIFIER.as_u16(), SUDO_GROUP_NAME),
        ("zz-copy", 2000, "bob"),
    ]
    .into_iter()
    .enumerate()
    {
        let record = format!(r#"{{"identifier":{identifier},"name":"{name}","users":[]}}"#);
        File::write_to_path(
            context.virtual_file_system,
            context.task,
            format!("/system/accounts/groups/{file}").as_str(),
            record.as_bytes(),
        )
        .await
        .unwrap();

        clear_messages();
        let boot = Context {
            users_manager: load(&context).await,
            ..context
        };
        let logs = messages();
        let skipped = logs
            .iter()
            .filter(|message| message.contains("Skipped the group record"))
            .count();
        assert_eq!(skipped, count + 1, "{file}: {logs:?}");
        // `alice` is the administrator. The built-in root identity has no password.
        for (name, user) in [("alice", alice), ("bob", bob)] {
            assert_eq!(
                authentication::user::authenticate_user(&boot, name, &password)
                    .await
                    .unwrap(),
                user,
                "{file}"
            );
        }
        let manager = boot.users_manager;
        assert!(manager.is_in_group(alice, SUDO_GROUP_IDENTIFIER), "{file}");
        assert_eq!(
            manager.get_group_name(GroupIdentifier::ROOT).unwrap(),
            "root"
        );
        assert!(
            !manager
                .exists_user(users::UserIdentifier::new(1500))
                .unwrap()
        );
    }
}

#[task::test]
async fn a_lost_or_damaged_sudo_record_does_not_lock_out_an_administrator() {
    let context = fixture().await;
    let vfs = context.virtual_file_system;
    let task = context.task;
    File::write_to_path(
        vfs,
        task,
        authentication::seed::SEED_PENDING_PATH,
        authentication::seed::SEED_PENDING_CONTENT,
    )
    .await
    .unwrap();
    authentication::seed::initialize_seeded(&context)
        .await
        .unwrap();
    let password = random_password(&context).await;
    let identifier = authentication::user::create_first_user(&context, "chosen", &password)
        .await
        .unwrap();
    let path = "/system/accounts/groups/sudo";

    // The record is lost, then damaged in three ways.
    for damage in [
        None,
        Some((path, &b"{"[..])),
        Some((path, br#"{"identifier":1001,"name":"sudo","users":[]}"#)),
        Some((
            "/system/accounts/groups/admins",
            br#"{"identifier":27,"name":"admins","users":[]}"#,
        )),
    ] {
        vfs.remove(task, path).await.unwrap();
        if let Some((damaged, contents)) = damage {
            File::write_to_path(vfs, task, damaged, contents)
                .await
                .unwrap();
        }

        let loaded = load(&context).await;
        assert!(loaded.is_in_group(identifier, SUDO_GROUP_IDENTIFIER));
        let mut record = Vec::new();
        File::read_from_path(vfs, task, path, &mut record)
            .await
            .unwrap();
        assert!(record.starts_with(br#"{"identifier":27,"name":"sudo""#));
    }
}

#[task::test]
async fn a_copy_of_an_account_record_does_not_replace_the_original() {
    let context = fixture().await;
    authentication::group::create_group(&context, "people", Some(GroupIdentifier::new(1000)))
        .await
        .unwrap();
    let password = random_password(&context).await;
    let alice = authentication::user::create_user(&context, "alice", &password, None)
        .await
        .unwrap();
    let mut record = Vec::new();
    File::read_from_path(
        context.virtual_file_system,
        context.task,
        "/system/accounts/users/alice",
        &mut record,
    )
    .await
    .unwrap();
    // One copy is read before the original, and one after it.
    for copy in ["0-alice", "z-alice"] {
        File::write_to_path(
            context.virtual_file_system,
            context.task,
            format!("/system/accounts/users/{copy}").as_str(),
            &record,
        )
        .await
        .unwrap();
    }

    let boot = Context {
        users_manager: load(&context).await,
        ..context
    };
    assert_eq!(
        authentication::user::authenticate_user(&boot, "alice", &password)
            .await
            .unwrap(),
        alice
    );
    for copy in ["0-alice", "z-alice"] {
        assert!(boot.users_manager.get_user_identifier(copy).is_err());
    }
}

#[task::test]
async fn a_new_account_does_not_get_the_identifier_of_a_skipped_account() {
    let context = fixture().await;
    let password = random_password(&context).await;
    let alice = authentication::user::create_user(&context, "alice", &password, None)
        .await
        .unwrap();
    // The group record of `alice` is lost, so the account does not load.
    context
        .virtual_file_system
        .remove(context.task, &"/system/accounts/groups/alice")
        .await
        .unwrap();
    let boot = Context {
        users_manager: load(&context).await,
        ..context
    };
    assert!(!boot.users_manager.exists_user(alice).unwrap());

    let bob = authentication::user::create_user(&boot, "bob", &password, None)
        .await
        .unwrap();
    assert_ne!(bob, alice);
}
