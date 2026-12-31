#![cfg(target_os = "linux")]
//! The first installation of a device, and the first account.
use core::{assert_matches, pin::pin};

use authentication::{
    Context, Error, has_accounts, load_all_users_and_groups,
    seed::{SEED_PENDING_CONTENT, SEED_PENDING_PATH},
    user::{
        authenticate_user, change_user_password, create_first_user, create_user, read_user_file,
        set_first_password,
    },
};
use file_system::{MemoryDevice, Permissions};
use testing_support::{PowerCutDevice, check_each_power_cut};
use users::{GroupIdentifier, UserIdentifier, names::SUDO_GROUP_IDENTIFIER};
use virtual_file_system::{Directory, hierarchy::create_default_hierarchy};
testing_support::instantiate_global_allocator!();

#[path = "support/mod.rs"]
mod support;
use support::{
    PausingRandomDevice, assert_pending, check_each_cut, disk, exists, mount, names, new_password,
    open, random_password, read, record, record_path, reload, remount, remove, restart, write,
};

/// A device after its first start, with the seed marker of an image.
async fn fixture() -> Context<'static> {
    let (_, context) = disk().await;
    write(&context, SEED_PENDING_PATH, SEED_PENDING_CONTENT).await;
    load_all_users_and_groups(&context).await.unwrap();
    context
}

async fn create_directory(context: &Context<'_>, path: &str) {
    Directory::create(context.virtual_file_system, context.task, path)
        .await
        .unwrap();
}

#[task::test]
async fn an_account_with_a_disabled_login_cannot_log_in() {
    let context = fixture().await;
    let clock = UserIdentifier::new(1001);
    let password = random_password(&context).await;
    let disabled = record(1001, "clock").replace(r#""hash":"h""#, r#""hash":"!""#);
    write(&context, &record_path(clock), disabled).await;
    let boot = Context {
        users_manager: reload(&context).await,
        ..context
    };
    assert_eq!(boot.users_manager.get_user_identifier("clock"), Ok(clock));
    assert_eq!(boot.users_manager.is_login_disabled(clock), Ok(true));
    let stored = read_user_file(&boot, &mut Vec::new(), "clock")
        .await
        .unwrap();
    assert_eq!(stored.get_hash(), "!");
    for result in [
        authenticate_user(&boot, "clock", &new_password()[..0])
            .await
            .map(drop),
        authenticate_user(&boot, "clock", stored.get_hash())
            .await
            .map(drop),
        set_first_password(&boot, "clock", &password)
            .await
            .map(drop),
        change_user_password(&boot, "clock", &password).await,
    ] {
        assert_matches!(result, Err(Error::LoginDisabled));
    }
    assert_matches!(
        create_first_user(&boot, "chosen", &password).await,
        Err(Error::AccountAlreadyExists)
    );
}

#[task::test]
async fn hashes_near_the_disabled_marker_remain_login_enabled() {
    for hash in ["!!", " "] {
        let context = fixture().await;
        let clock = UserIdentifier::new(1001);
        let contents =
            record(1001, "clock").replace(r#""hash":"h""#, &format!(r#""hash":"{hash}""#));
        write(&context, &record_path(clock), contents).await;
        let boot = Context {
            users_manager: reload(&context).await,
            ..context
        };
        assert_eq!(boot.users_manager.is_login_disabled(clock), Ok(false));
        assert_matches!(
            authenticate_user(&boot, "clock", &new_password()).await,
            Err(Error::InvalidPassword)
        );
    }
}

/// A device without a marker and without a trace of an account is new.
#[task::test]
async fn the_first_start_recovers_after_each_power_cut() {
    const CAPACITY: usize = 64 * 1024;
    let device = PowerCutDevice::new(vec![0xFF; CAPACITY]);
    little_fs::FileSystem::new_format(device, little_fs::Options::new(256)).unwrap();
    let start = async |device: &'static PowerCutDevice| {
        let boot = restart(device).await;
        create_default_hierarchy(boot.virtual_file_system, boot.task).await?;
        load_all_users_and_groups(&boot).await?;
        Ok::<_, Error>(boot)
    };
    let operations = check_each_power_cut(
        &device.image(),
        async |device| drop(start(device).await),
        async |device, _| {
            let boot = start(device).await.unwrap();
            assert_eq!(
                boot.users_manager.get_group_users(SUDO_GROUP_IDENTIFIER),
                Ok(vec![])
            );
            assert!(names(&boot, "/system/accounts/groups").await.is_empty());
            assert!(!has_accounts(&boot).await.unwrap());
        },
    )
    .await;
    assert!(operations > 0);
}

#[task::test]
async fn the_first_account_is_complete_after_each_power_cut() {
    for marker in [false, true] {
        let (device, context) = disk().await;
        if marker {
            write(&context, SEED_PENDING_PATH, SEED_PENDING_CONTENT).await;
        }
        let password = random_password(&context).await;
        check_each_cut(
            &device.image(),
            async |context| {
                create_first_user(context, "chosen", &password)
                    .await
                    .map(drop)
            },
            async |boot, was_cut| {
                if !has_accounts(boot).await.unwrap() {
                    assert!(was_cut);
                    create_first_user(boot, "chosen", &password).await.unwrap();
                }
                let account = authenticate_user(boot, "chosen", &password).await.unwrap();
                assert!(
                    boot.users_manager
                        .is_in_group(account, SUDO_GROUP_IDENTIFIER)
                );
                assert_matches!(
                    create_first_user(boot, "other", &password).await,
                    Err(Error::AccountAlreadyExists)
                );
                // The start removes the marker when a cut left it.
                reload(boot).await;
                assert!(!exists(boot, SEED_PENDING_PATH).await);
            },
        )
        .await;
    }
}

/// Without UTC, the storage accepts no new file. The error says so, no part of
/// the account stays, and a later attempt with a clock succeeds.
#[task::test]
async fn a_first_account_without_a_clock_is_refused_with_its_cause() {
    let (device, context) = disk().await;
    let password = random_password(&context).await;
    let file_system = little_fs::FileSystem::new(device, little_fs::Options::new(256)).unwrap();
    let boot = open(file_system, time::Manager::unsynchronized()).await;
    load_all_users_and_groups(&boot).await.unwrap();
    assert_matches!(
        create_first_user(&boot, "chosen", &password).await,
        Err(Error::FileSystem(io_error::Kind::DeviceUnavailable))
    );
    assert!(!has_accounts(&boot).await.unwrap());
    assert!(!boot.users_manager.has_persistent_accounts());
    assert!(!exists(&boot, "/users/chosen").await);

    let boot = remount(device).await;
    create_first_user(&boot, "chosen", &password).await.unwrap();
}

#[task::test]
async fn first_account_has_a_private_group_and_persistent_sudo_membership() {
    let context = fixture().await;
    let password = random_password(&context).await;
    let identifier = create_first_user(&context, "chosen", &password)
        .await
        .unwrap();
    assert_eq!(identifier, UserIdentifier::MINIMUM);
    assert!(!exists(&context, SEED_PENDING_PATH).await);
    let group = GroupIdentifier::new(identifier.as_u16());
    for manager in [context.users_manager, reload(&context).await] {
        assert_eq!(manager.get_user_primary_group(identifier), Ok(group));
        assert_eq!(manager.get_group_name(group).as_deref(), Ok("chosen"));
        assert!(manager.is_in_group(identifier, SUDO_GROUP_IDENTIFIER));
    }
    // The records have a secret: nobody else than root can read them.
    let record = context.virtual_file_system;
    let record = record
        .get_statistics(&record_path(identifier).as_str())
        .await;
    let record = record.unwrap();
    assert_eq!(
        (record.user, record.group),
        (UserIdentifier::ROOT, GroupIdentifier::ROOT)
    );
    assert_eq!(record.permissions, Permissions::USER_READ_WRITE);
}

#[task::test]
async fn first_account_refuses_empty_password_and_existing_accounts() {
    let context = fixture().await;
    assert_matches!(
        create_first_user(&context, "chosen", &new_password()[..0]).await,
        Err(Error::EmptyPassword)
    );
    let password = random_password(&context).await;
    let identifier = create_first_user(&context, "chosen", &password)
        .await
        .unwrap();
    // The account in memory is sufficient, also without its record.
    for _ in 0..2 {
        assert_matches!(
            create_first_user(&context, "other", &password).await,
            Err(Error::AccountAlreadyExists)
        );
        if exists(&context, &record_path(identifier)).await {
            remove(&context, &record_path(identifier)).await;
        }
    }
}

#[task::test]
async fn an_unreadable_users_directory_is_a_storage_error() {
    let context = fixture().await;
    let password = random_password(&context).await;
    create_user(&context, "saved", &password, None)
        .await
        .unwrap();
    let reader = UserIdentifier::new(1001);
    let users = context.users_manager;
    users
        .add_user(reader, "reader", GroupIdentifier::ROOT, "/users/reader")
        .unwrap();
    let as_reader = async || {
        context.task_manager.set_user(context.task, reader).unwrap();
        let result = has_accounts(&context).await;
        let root = UserIdentifier::ROOT;
        context.task_manager.set_user(context.task, root).unwrap();
        result
    };
    // A record that the task cannot read still counts as an account.
    assert!(as_reader().await.unwrap());
    context
        .virtual_file_system
        .set_permissions(
            context.task,
            "/system/accounts/users",
            Permissions::USER_FULL,
        )
        .await
        .unwrap();
    assert_matches!(
        as_reader().await,
        Err(Error::FileSystem(io_error::Kind::PermissionDenied))
    );
}

#[task::test]
async fn a_first_password_is_refused_for_an_account_with_a_password() {
    let context = fixture().await;
    let password = random_password(&context).await;
    create_user(&context, "alice", &password, None)
        .await
        .unwrap();
    assert_matches!(
        set_first_password(&context, "alice", &new_password()).await,
        Err(Error::PasswordAlreadySet)
    );
    assert!(
        authenticate_user(&context, "alice", &password)
            .await
            .is_ok()
    );
}

#[task::test]
async fn two_first_logins_create_only_one_account() {
    let random = Box::leak(Box::<PausingRandomDevice>::default());
    let file_system = little_fs::FileSystem::new_format(
        MemoryDevice::<512>::new_static(512 * 1024),
        little_fs::Options::new(256),
    )
    .unwrap();
    let context = mount(file_system, random).await;
    load_all_users_and_groups(&context).await.unwrap();
    let password = random_password(&context).await;
    *random.0.lock().unwrap() = true;
    let mut first = pin!(create_first_user(&context, "first", &password));
    for _ in 0..8 {
        assert_pending(first.as_mut()).await;
        if !*random.0.lock().unwrap() {
            break;
        }
    }
    assert!(!*random.0.lock().unwrap());
    let mut second = pin!(create_first_user(&context, "second", &password));
    assert_pending(second.as_mut()).await;
    assert_eq!(first.await.unwrap(), UserIdentifier::new(1));
    assert_matches!(second.await, Err(Error::AccountAlreadyExists));
}

/// An older version could leave a home without attributes after a power cut.
#[task::test]
async fn first_login_recovers_a_home_without_attributes() {
    let (device, context) = disk().await;
    let password = random_password(&context).await;
    little_fs::FileSystem::new(device, little_fs::Options::new(256))
        .unwrap()
        .create_entry_without_attributes(file_system::Path::new("/users/chosen"), None)
        .unwrap();
    write(
        &restart(device).await,
        SEED_PENDING_PATH,
        SEED_PENDING_CONTENT,
    )
    .await;

    let boot = remount(device).await;
    let account = create_first_user(&boot, "chosen", &password).await.unwrap();
    let statistics = boot.virtual_file_system.get_statistics(&"/users/chosen");
    assert_eq!(statistics.await.unwrap().user, account);
}

/// Without a marker, each trace of an account keeps the first installation closed.
/// With a correct marker, only an account record does.
#[task::test]
async fn a_trace_of_an_account_prevents_a_first_installation() {
    let marker = Some(SEED_PENDING_CONTENT);
    let short = Some(&b"xila-"[..]);
    let wrong = Some(&b"wrong-version"[..]);
    let long = Some(&[b'x'; 5000][..]);
    for (trace, marker, permitted) in [
        (None, None, true),
        (None, short, true),
        (None, wrong, true),
        (None, long, true),
        (None, marker, true),
        // A service can start before the first account.
        (Some("/users/service.sensor"), None, true),
        (Some("/users/alice"), None, false),
        (Some("/users/alice"), short, false),
        (Some("/users/alice"), wrong, false),
        (Some("/users/alice"), long, false),
        (Some("/users/alice"), marker, true),
        (Some("/system/accounts/groups/alice"), None, false),
        (Some("/system/accounts/groups/alice"), marker, true),
        // The first start of an older version wrote this record without an account.
        (Some("/system/accounts/groups/sudo"), None, true),
    ] {
        let (device, context) = disk().await;
        if let Some(marker) = marker {
            write(&context, SEED_PENDING_PATH, marker).await;
        }
        match trace {
            Some(trace) if trace.starts_with("/users/") => create_directory(&context, trace).await,
            Some(trace) => write(&context, trace, "{").await,
            None => {}
        }
        let boot = remount(device).await;
        let password = random_password(&boot).await;
        let result = create_first_user(&boot, "first", &password).await;
        if permitted {
            assert!(result.is_ok(), "{trace:?} {marker:?} {result:?}");
        } else {
            assert_matches!(
                result,
                Err(Error::EarlierAccountFound),
                "{trace:?} {marker:?}"
            );
        }
    }
}

/// A damaged or unknown record is an account. The marker does not change that.
#[task::test]
async fn an_account_record_that_does_not_load_prevents_a_first_installation() {
    for (name, contents) in [
        ("1000.json", "{".into()),
        (
            "1000.json",
            record(1000, "future").replace(r#""version":2"#, r#""version":99"#),
        ),
        ("incomplete", "{".into()),
        // An older version named the record after the account.
        (
            "alice",
            record(1000, "alice").replace(r#""version":2"#, r#""version":1"#),
        ),
    ] {
        let (device, context) = disk().await;
        write(&context, SEED_PENDING_PATH, SEED_PENDING_CONTENT).await;
        write(
            &context,
            &format!("/system/accounts/users/{name}"),
            contents,
        )
        .await;
        let boot = remount(device).await;
        assert!(has_accounts(&boot).await.unwrap());
        let password = random_password(&boot).await;
        assert_matches!(
            create_first_user(&boot, "chosen", &password).await,
            Err(Error::AccountAlreadyExists)
        );
        assert_eq!(
            read(&boot, SEED_PENDING_PATH).await.as_bytes(),
            SEED_PENDING_CONTENT
        );
    }
}

#[task::test]
async fn missing_directories_of_the_records_allow_a_first_account() {
    let context = fixture().await;
    remove(&context, "/system/accounts/users").await;
    remove(&context, "/system/accounts/groups").await;
    let boot = Context {
        users_manager: reload(&context).await,
        ..context
    };
    assert!(!has_accounts(&boot).await.unwrap());
    let password = random_password(&boot).await;
    create_first_user(&boot, "chosen", &password).await.unwrap();
    assert!(has_accounts(&boot).await.unwrap());
}

#[task::test]
async fn a_seed_marker_that_cannot_be_read_is_a_storage_error() {
    let (_, context) = disk().await;
    // A directory takes the place of the marker file.
    create_directory(&context, SEED_PENDING_PATH).await;
    load_all_users_and_groups(&context).await.unwrap();
    let password = random_password(&context).await;
    assert_matches!(
        create_first_user(&context, "chosen", &password).await,
        Err(Error::FileSystem(_))
    );
}
