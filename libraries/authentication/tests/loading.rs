#![cfg(target_os = "linux")]
//! The start loads only correct records and logs only real failures.
use core::assert_matches;
use core::task::{Context as PollContext, Poll};

use authentication::{
    Context, Error, MAXIMUM_ACCOUNT_RECORD_SIZE,
    group::create_group,
    user::{
        authenticate_user, change_user_password, create_first_user, create_user, set_first_password,
    },
};
use file_system::{DirectBaseOperations, DirectCharacterDevice, MountOperations, Size};
use log::LoggerTrait;
use std::{fmt, sync::Mutex};
use users::{GroupIdentifier, UserIdentifier, names::SUDO_GROUP_IDENTIFIER};
use virtual_file_system::{Directory, ItemStatic};
testing_support::instantiate_global_allocator!();

#[path = "support/mod.rs"]
mod support;
use support::{disk, random_password, read, record, record_path, reload, remove, write};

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

/// The accounts and the messages of a new start.
async fn restart(context: &Context<'static>) -> (Context<'static>, Vec<String>) {
    CAPTURE.0.lock().unwrap().clear();
    let users_manager = reload(context).await;
    let messages = CAPTURE.0.lock().unwrap().clone();
    (
        Context {
            users_manager,
            ..*context
        },
        messages,
    )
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
    let (_, context) = disk().await;
    let identifier = UserIdentifier::new(1000);
    context
        .users_manager
        .register_user(identifier, "oversize", "/users/oversize", false, false)
        .unwrap();
    let source = Box::leak(Box::new(RecordSource::default()));
    for path in [&record_path(identifier), "/system/accounts/groups/oversize"] {
        context
            .virtual_file_system
            .mount_static(context.task, &path, ItemStatic::CharacterDevice(source))
            .await
            .unwrap();
    }

    let mut buffer = Vec::new();
    assert_matches!(
        authentication::user::read_user_file(&context, &mut buffer, "oversize").await,
        Err(Error::FileSystem(io_error::Kind::FileTooLarge))
    );
    assert_eq!(
        core::mem::take(&mut *source.0.lock().unwrap()),
        MAXIMUM_ACCOUNT_RECORD_SIZE + 1
    );
    assert_matches!(
        authentication::group::read_group_file(&context, &mut buffer, "oversize").await,
        Err(Error::FileSystem(io_error::Kind::FileTooLarge))
    );
    assert_eq!(*source.0.lock().unwrap(), MAXIMUM_ACCOUNT_RECORD_SIZE + 1);
}

#[task::test]
async fn a_correct_storage_loads_without_a_message_or_a_write() {
    log::initialize(&CAPTURE).unwrap();
    let (device, context) = disk().await;
    let password = random_password(&context).await;
    let alice = create_first_user(&context, "alice", &password)
        .await
        .unwrap();
    // An older version wrote a record of `sudo`.
    let sudo = r#"{"identifier":27,"name":"sudo","users":[]}"#;
    write(&context, "/system/accounts/groups/sudo", sudo).await;
    let mut people = r#"{"identifier":2000,"name":"people","users":[1]}"#.to_string();
    people.extend(core::iter::repeat_n(
        ' ',
        MAXIMUM_ACCOUNT_RECORD_SIZE - people.len(),
    ));
    write(&context, "/system/accounts/groups/people", people).await;
    // A directory is not a record.
    for path in [
        "/system/accounts/users/stray",
        "/system/accounts/groups/stray",
    ] {
        Directory::create(context.virtual_file_system, context.task, path)
            .await
            .unwrap();
    }

    // The first read after a change can store a new access time.
    reload(&context).await;
    let image = device.image();
    let (boot, messages) = restart(&context).await;
    assert!(messages.is_empty(), "{messages:?}");
    assert!(device.image() == image);
    let manager = boot.users_manager;
    assert_eq!(manager.get_user_identifier("alice"), Ok(alice));
    for group in [SUDO_GROUP_IDENTIFIER, GroupIdentifier::new(2000)] {
        assert_eq!(manager.get_group_users(group), Ok(vec![alice]));
    }
}

#[task::test]
async fn the_start_skips_and_keeps_each_record_that_it_cannot_load() {
    log::initialize(&CAPTURE).unwrap();
    let (_, context) = disk().await;
    let password = random_password(&context).await;
    let alice = create_first_user(&context, "alice", &password)
        .await
        .unwrap();
    let original = read(&context, &record_path(alice)).await;
    let oversize = " ".repeat(MAXIMUM_ACCOUNT_RECORD_SIZE + 1);
    let service = GroupIdentifier::NETWORK_CLIENTS.as_u16();
    let group = |identifier: u16, name: &str| {
        format!(r#"{{"identifier":{identifier},"name":"{name}","users":[]}}"#)
    };
    let unknown = "Skipped a group record that cannot be loaded";
    let copy = "Skipped a group record with another name than its file";
    let old = "Skipped an account record of an older version";

    for (path, contents, message) in [
        ("users/1500.json", "not json".into(), "account record 1500"),
        ("users/1501.json", oversize.clone(), "account record 1501"),
        // A copy of an account keeps the identifier of the original.
        ("users/1502.json", original.clone(), "account record 1502"),
        (
            "users/1503.json",
            record(1503, "alice"),
            "account record 1503",
        ),
        (
            "users/1504.json",
            record(1504, "root"),
            "account record 1504",
        ),
        (
            "users/1505.json",
            record(1505, "sudo"),
            "account record 1505",
        ),
        ("users/0.json", record(0, "zero"), "account record 0"),
        ("users/27.json", record(27, "admin"), "account record 27"),
        (
            "users/1506.json",
            record(1506, "nested").replace("null", "null,\"unknown\":[[]]"),
            "account record 1506",
        ),
        (
            "users/1507.json",
            record(1507, "future").replace("\"version\":2", "\"version\":3"),
            "account record 1507",
        ),
        ("users/alice copy", original.clone(), old),
        ("users/damaged", "{".into(), old),
        ("groups/oversize", oversize.clone(), unknown),
        ("groups/broken", "not json".into(), unknown),
        (
            "groups/zero",
            group(0, "zero"),
            "group record of identifier 0",
        ),
        (
            "groups/admins",
            group(27, "admins"),
            "group record of identifier 27",
        ),
        (
            "groups/other",
            group(alice.as_u16(), "other"),
            "group record of identifier 1",
        ),
        (
            "groups/service",
            group(service, "service"),
            "Skipped the group record",
        ),
        ("groups/a-copy", group(27, "sudo"), copy),
        ("groups/copy", group(2000, "people"), copy),
    ] {
        let path = format!("/system/accounts/{path}");
        write(&context, &path, &contents).await;
        let (boot, messages) = restart(&context).await;
        assert_eq!(messages.len(), 1, "{path}: {messages:?}");
        assert!(messages[0].contains(message), "{path}: {messages:?}");
        // A name can be personal data.
        assert!(!messages[0].contains("alice"), "{messages:?}");
        assert_eq!(read(&context, &path).await, contents, "{path}");

        let manager = boot.users_manager;
        assert_eq!(manager.get_user_name(UserIdentifier::ROOT).unwrap(), "root");
        assert_eq!(manager.get_user_identifier("alice"), Ok(alice), "{path}");
        assert_eq!(
            manager.get_group_users(SUDO_GROUP_IDENTIFIER),
            Ok(vec![alice])
        );
        #[cfg(feature = "user_management")]
        assert_eq!(manager.get_groups().len(), 3, "{path}");
        assert_eq!(
            authenticate_user(&boot, "alice", &password).await.unwrap(),
            alice,
            "{path}"
        );
        remove(&context, &path).await;
    }

    // Invalid UTF-8 is not a panic.
    write(&context, "/system/accounts/groups/garbled", b"\xff\xfe").await;
    let (_, messages) = restart(&context).await;
    assert_eq!(messages.len(), 1);
    assert!(messages[0].contains(unknown));
}

#[task::test]
async fn a_record_of_root_gives_no_login() {
    let (_, context) = disk().await;
    let password = random_password(&context).await;
    let alice = create_user(&context, "alice", &password, None)
        .await
        .unwrap();
    let root = read(&context, &record_path(alice))
        .await
        .replace("alice", "root")
        .replace(r#""identifier":1,"#, r#""identifier":0,"#);
    write(&context, &record_path(UserIdentifier::ROOT), root).await;

    let boot = Context {
        users_manager: reload(&context).await,
        ..context
    };
    for result in [
        authenticate_user(&boot, "root", &password)
            .await
            .map(|_| ()),
        set_first_password(&boot, "root", &password)
            .await
            .map(|_| ()),
        change_user_password(&boot, "root", &password).await,
    ] {
        assert_matches!(result, Err(Error::Users(_)));
    }
}

/// The record alone, or the home alone, shows that the identifier is in use.
#[task::test]
async fn no_account_and_no_group_gets_the_identifier_of_a_skipped_account() {
    for lost_record in [false, true] {
        let (_, context) = disk().await;
        let password = random_password(&context).await;
        let alice = create_user(&context, "alice", &password, None)
            .await
            .unwrap();
        if lost_record {
            remove(&context, &record_path(alice)).await;
        } else {
            remove(&context, "/users/alice").await;
            write(&context, &record_path(alice), "damaged").await;
        }
        let boot = Context {
            users_manager: reload(&context).await,
            ..context
        };
        assert!(!boot.users_manager.exists_user(alice).unwrap());

        // A group could get the identifier of the private group.
        let group = GroupIdentifier::new(alice.as_u16());
        assert_matches!(
            create_group(&boot, "people", Some(group)).await,
            Err(Error::Users(users::Error::DuplicateGroupIdentifier))
        );
        let people = create_group(&boot, "people", None).await.unwrap();
        assert_ne!(people, group);
        assert_matches!(
            create_user(&boot, "bob", &password, Some(alice)).await,
            Err(Error::Users(users::Error::DuplicateUserIdentifier))
        );
        let bob = create_user(&boot, "bob", &password, None).await.unwrap();
        assert_ne!(bob, alice);
    }
}
