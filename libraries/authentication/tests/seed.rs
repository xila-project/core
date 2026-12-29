#![cfg(target_os = "linux")]
use core::assert_matches;

use authentication::{Context, Error, seed::initialize_seeded};
use core::{
    future::{Future, poll_fn},
    pin::{Pin, pin},
    task::{Context as PollContext, Poll},
};
use file_system::{
    CharacterDevice, DirectBaseOperations, DirectCharacterDevice, DirectSynchronousOperations,
    MemoryDevice, MountOperations, Size,
};
use std::sync::Mutex;
use users::{
    GroupIdentifier, UserIdentifier,
    names::{SUDO_GROUP_IDENTIFIER, SUDO_GROUP_NAME},
};
use virtual_file_system::{Directory, File, ItemStatic};
testing_support::instantiate_global_allocator!();

#[path = "support/cut_device.rs"]
mod cut_device;
use cut_device::CutDevice;

async fn fixture() -> Context<'static> {
    fixture_with_random(&testing_support::RandomDevice).await
}

async fn fixture_with_random(random: &'static dyn CharacterDevice) -> Context<'static> {
    let file_system = little_fs::FileSystem::new_format(
        MemoryDevice::<512>::new_static(512 * 1024),
        little_fs::Options::new(256),
    )
    .unwrap();
    let context = mount(file_system, random, true).await;
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        authentication::seed::SEED_PENDING_PATH,
        authentication::seed::SEED_PENDING_CONTENT,
    )
    .await
    .unwrap();
    context
}

async fn mount(
    file_system: little_fs::FileSystem,
    random: &'static dyn CharacterDevice,
    create_hierarchy: bool,
) -> Context<'static> {
    let task_manager = task::test_manager();
    let users_manager = Box::leak(Box::new(users::Manager::new()));
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let vfs = Box::leak(Box::new(
        virtual_file_system::initialize(task_manager, users_manager, time, file_system, 1).unwrap(),
    ));
    let task = task_manager.get_current_task_identifier().await;
    if create_hierarchy {
        virtual_file_system::hierarchy::create_default_hierarchy(vfs, task)
            .await
            .unwrap();
    } else {
        vfs.remove(task, &"/devices/random/source").await.unwrap();
    }
    vfs.mount_static(
        task,
        &"/devices/random/source",
        ItemStatic::CharacterDevice(random),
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
            users_manager.get_user_identifier("clock").unwrap(),
            identifier
        );
        assert!(users_manager.is_login_disabled(identifier).unwrap());
        let new_password = random_password(&boot).await;
        for password in ["", "!", "another password"] {
            let result = authentication::user::authenticate_user(&boot, "clock", password).await;
            assert_matches!(result, Err(Error::LoginDisabled));
            let result =
                authentication::user::set_first_password(&boot, "clock", &new_password).await;
            assert_matches!(result, Err(Error::LoginDisabled));
        }
        let result =
            authentication::user::change_user_password(&boot, "clock", &new_password).await;
        assert_matches!(result, Err(Error::LoginDisabled));
        assert!(authentication::has_accounts(&boot).await.unwrap());
        assert_matches!(
            authentication::user::create_first_user(&boot, "chosen", &new_password).await,
            Err(Error::AccountAlreadyExists)
        );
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
        assert_eq!(users_manager.is_login_disabled(identifier), Ok(false));
        assert_matches!(
            authentication::user::authenticate_user(&boot, "clock", "password").await,
            Err(Error::InvalidPassword)
        );
    }
}

#[task::test]
async fn first_install_creates_only_the_sudo_group() {
    let context = fixture().await;
    initialize_seeded(&context).await.unwrap();
    assert!(!authentication::has_accounts(&context).await.unwrap());
    assert_eq!(
        context.users_manager.get_group_identifier(SUDO_GROUP_NAME),
        Ok(SUDO_GROUP_IDENTIFIER)
    );
    let directory = Directory::open(
        context.virtual_file_system,
        context.task,
        "/system/accounts/groups",
    )
    .await
    .unwrap();
    let groups: Vec<_> = directory
        .filter(|entry| entry.kind == file_system::Kind::File)
        .map(|entry| entry.name)
        .collect();
    assert_eq!(groups, [SUDO_GROUP_NAME]);
    let group = authentication::group::read_group_file(&context, &mut Vec::new(), SUDO_GROUP_NAME)
        .await
        .unwrap();
    assert!(group.get_users().is_empty());
}

#[task::test]
async fn invalid_pending_state_and_conflicting_groups_are_preserved() {
    let context = fixture().await;
    // With a trace of an account, only a correct marker creates the group.
    Directory::create(context.virtual_file_system, context.task, "/users/saved")
        .await
        .unwrap();
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/system/accounts/.seed-pending",
        b"wrong-version",
    )
    .await
    .unwrap();
    initialize_seeded(&context).await.unwrap();
    assert!(
        !context
            .users_manager
            .exists_group(SUDO_GROUP_IDENTIFIER)
            .unwrap()
    );
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/system/accounts/.seed-pending",
        b"xila-seed-v1\n",
    )
    .await
    .unwrap();
    let group = authentication::group::Group::new(1001, SUDO_GROUP_NAME.into(), Vec::new());
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/system/accounts/groups/sudo",
        miniserde::json::to_string(&group).as_bytes(),
    )
    .await
    .unwrap();
    for (path, record) in [
        (
            "/system/accounts/groups/saved",
            br#"{"identifier":1000,"name":"saved","users":[]}"#.as_slice(),
        ),
        (
            "/system/accounts/users/saved",
            br#"{"identifier":1000,"name":"saved","primary_group":1000,"hash":"","salt":""}"#,
        ),
    ] {
        File::write_to_path(context.virtual_file_system, context.task, path, record)
            .await
            .unwrap();
    }
    let users = users::Manager::new();
    let boot = Context {
        users_manager: &users,
        ..context
    };
    // The conflict does not stop the accounts, and the seed stays pending.
    initialize_seeded(&boot).await.unwrap();
    assert_eq!(
        boot.users_manager.get_user_identifier("saved"),
        Ok(UserIdentifier::new(1000))
    );
    let mut data = vec![];
    File::read_from_path(
        boot.virtual_file_system,
        boot.task,
        authentication::seed::SEED_PENDING_PATH,
        &mut data,
    )
    .await
    .unwrap();
    assert_eq!(data, authentication::seed::SEED_PENDING_CONTENT);
    let group = authentication::group::read_group_file(&boot, &mut data, SUDO_GROUP_NAME)
        .await
        .unwrap();
    assert_eq!(group.get_identifier(), GroupIdentifier::new(1001));
}

#[task::test]
async fn rejected_sudo_record_does_not_stop_account_loading_during_seeding() {
    let mut oversize = br#"{"identifier":27,"name":"sudo","users":[]}"#.to_vec();
    oversize.resize(authentication::MAXIMUM_ACCOUNT_RECORD_SIZE + 1, b' ');
    for rejected_sudo in [
        oversize.as_slice(),
        br#"{"identifier":27,"name":"sudo","users":[],"unknown":[[]]}"#,
    ] {
        let context = fixture().await;
        let vfs = context.virtual_file_system;
        let task = context.task;
        let sudo_path = "/system/accounts/groups/sudo";
        File::write_to_path(vfs, task, sudo_path, rejected_sudo)
            .await
            .unwrap();
        File::write_to_path(
            vfs,
            task,
            "/system/accounts/groups/saved",
            br#"{"identifier":1000,"name":"saved","users":[]}"#,
        )
        .await
        .unwrap();
        File::write_to_path(
            vfs,
            task,
            "/system/accounts/users/saved",
            br#"{"identifier":1000,"name":"saved","primary_group":1000,"hash":"","salt":""}"#,
        )
        .await
        .unwrap();

        initialize_seeded(&context).await.unwrap();
        assert_eq!(
            context.users_manager.get_user_identifier("saved"),
            Ok(UserIdentifier::new(1000))
        );
        assert_matches!(
            context.users_manager.get_group_identifier(SUDO_GROUP_NAME),
            Err(users::Error::InvalidGroupIdentifier)
        );

        let mut contents = Vec::new();
        File::read_from_path(vfs, task, sudo_path, &mut contents)
            .await
            .unwrap();
        assert_eq!(contents, rejected_sudo);
        File::read_from_path(
            vfs,
            task,
            authentication::seed::SEED_PENDING_PATH,
            &mut contents,
        )
        .await
        .unwrap();
        assert_eq!(contents, authentication::seed::SEED_PENDING_CONTENT);
    }
}

#[task::test]
async fn an_existing_account_does_not_block_group_seeding() {
    let context = fixture().await;
    let existing = authentication::user::User::new(
        1000,
        "existing".into(),
        1000,
        "/users/existing".into(),
        String::new(),
        String::new(),
    );
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/system/accounts/groups/existing",
        br#"{"identifier":1000,"name":"existing","users":[]}"#,
    )
    .await
    .unwrap();
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/system/accounts/users/existing",
        miniserde::json::to_string(&existing).as_bytes(),
    )
    .await
    .unwrap();
    let users = users::Manager::new();
    let boot = Context {
        users_manager: &users,
        ..context
    };
    initialize_seeded(&boot).await.unwrap();
    assert!(
        boot.virtual_file_system
            .get_statistics(&"/system/accounts/.seed-pending")
            .await
            .is_err()
    );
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
async fn registered_account_blocks_first_setup_without_its_record() {
    let context = fixture().await;
    initialize_seeded(&context).await.unwrap();
    let password = random_password(&context).await;
    authentication::user::create_user(&context, "saved", &password, None)
        .await
        .unwrap();
    context
        .virtual_file_system
        .remove(context.task, "/system/accounts/users/saved")
        .await
        .unwrap();

    assert!(!authentication::has_accounts(&context).await.unwrap());
    assert_matches!(
        authentication::user::create_first_user(&context, "other", &password).await,
        Err(Error::AccountAlreadyExists)
    );
}

#[task::test]
async fn an_unreadable_users_directory_is_a_storage_error() {
    let context = fixture().await;
    initialize_seeded(&context).await.unwrap();
    let password = random_password(&context).await;
    authentication::user::create_user(&context, "saved", &password, None)
        .await
        .unwrap();
    let reader = UserIdentifier::new(1001);
    context
        .users_manager
        .add_user(reader, "reader", GroupIdentifier::ROOT, "/users/reader")
        .unwrap();
    context.task_manager.set_user(context.task, reader).unwrap();

    // An unreadable record file still counts as an account without reading it.
    assert!(authentication::has_accounts(&context).await.unwrap());

    context
        .task_manager
        .set_user(context.task, UserIdentifier::ROOT)
        .unwrap();
    context
        .virtual_file_system
        .set_permissions(
            context.task,
            "/system/accounts/users",
            file_system::Permissions::from_octal(0o700).unwrap(),
        )
        .await
        .unwrap();
    context.task_manager.set_user(context.task, reader).unwrap();

    let result = authentication::has_accounts(&context).await;
    context
        .task_manager
        .set_user(context.task, UserIdentifier::ROOT)
        .unwrap();
    assert_matches!(
        result,
        Err(Error::FailedToReadUsersDirectory(
            io_error::Kind::PermissionDenied
        ))
    );
}

#[task::test]
async fn first_seeded_boot_registers_a_provisioned_sudo_account() {
    let context = fixture().await;
    let password = random_password(&context).await;
    let identifier = authentication::user::create_user(&context, "chosen", &password, None)
        .await
        .unwrap();
    let path = "/system/accounts/users/chosen";
    let mut buffer = Vec::new();
    File::read_from_path(context.virtual_file_system, context.task, path, &mut buffer)
        .await
        .unwrap();
    let record = String::from_utf8(buffer)
        .unwrap()
        .replace(r#""sudo":false"#, r#""sudo":true"#);
    assert!(record.contains(r#""sudo":true"#));
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        path,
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

    assert!(authentication::has_accounts(&boot).await.unwrap());
    assert_eq!(users_manager.get_user_identifier("chosen"), Ok(identifier));
    assert!(users_manager.is_in_group(identifier, SUDO_GROUP_IDENTIFIER));
    assert_matches!(
        authentication::user::authenticate_user(&boot, "chosen", &password).await,
        Ok(authenticated) if authenticated == identifier
    );
}

#[task::test]
async fn first_account_has_a_private_group_and_persistent_sudo_membership() {
    let context = fixture().await;
    initialize_seeded(&context).await.unwrap();
    context
        .users_manager
        .add_user(
            UserIdentifier::new(1001),
            "service",
            GroupIdentifier::ROOT,
            "/users/service",
        )
        .unwrap();
    let password = random_password(&context).await;
    let identifier = authentication::user::create_first_user(&context, "chosen", &password)
        .await
        .unwrap();
    // A new account gets the identifier above the largest one in use.
    assert_eq!(identifier, UserIdentifier::new(1002));
    let private_group = GroupIdentifier::new(identifier.as_u16());
    let reloaded = users::Manager::new();
    authentication::load_all_users_and_groups(&Context {
        users_manager: &reloaded,
        ..context
    })
    .await
    .unwrap();
    for manager in [context.users_manager, &reloaded] {
        assert_eq!(
            manager.get_user_primary_group(identifier),
            Ok(private_group)
        );
        assert_eq!(
            manager.get_group_name(private_group).as_deref(),
            Ok("chosen")
        );
        assert!(manager.is_in_group(identifier, SUDO_GROUP_IDENTIFIER));
    }
    assert!(
        authentication::user::authenticate_user(&context, "chosen", &password)
            .await
            .is_ok()
    );
}

#[task::test]
async fn first_account_refuses_empty_password_and_existing_accounts() {
    let context = fixture().await;
    initialize_seeded(&context).await.unwrap();
    let empty = String::new();
    assert_matches!(
        authentication::user::create_first_user(&context, "chosen", &empty).await,
        Err(Error::EmptyPassword)
    );
    let password = random_password(&context).await;
    authentication::user::create_first_user(&context, "chosen", &password)
        .await
        .unwrap();
    assert_matches!(
        authentication::user::create_first_user(&context, "other", &password).await,
        Err(Error::AccountAlreadyExists)
    );
}

#[task::test]
async fn a_first_password_is_refused_for_an_account_with_a_password() {
    let context = fixture().await;
    initialize_seeded(&context).await.unwrap();

    let secret = random_password(&context).await;
    let replacement = random_password(&context).await;
    let empty = String::new();
    authentication::user::create_user(&context, "alice", &secret, None)
        .await
        .unwrap();
    assert_matches!(
        authentication::user::set_first_password(&context, "alice", &replacement).await,
        Err(Error::PasswordAlreadySet)
    );
    assert!(
        authentication::user::authenticate_user(&context, "alice", &secret)
            .await
            .is_ok()
    );
    assert_matches!(
        authentication::user::create_user(&context, "bob", &empty, None).await,
        Err(Error::EmptyPassword)
    );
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
async fn two_first_logins_create_only_one_account() {
    let random = Box::leak(Box::<PausingRandomDevice>::default());
    let context = fixture_with_random(random).await;
    initialize_seeded(&context).await.unwrap();
    let first_password = random_password(&context).await;
    let second_password = random_password(&context).await;
    *random.0.lock().unwrap() = true;
    let mut first = pin!(authentication::user::create_first_user(
        &context,
        "first",
        &first_password
    ));
    for _ in 0..8 {
        assert_pending(first.as_mut()).await;
        if !*random.0.lock().unwrap() {
            break;
        }
    }
    assert!(!*random.0.lock().unwrap());
    let mut second = pin!(authentication::user::create_first_user(
        &context,
        "second",
        &second_password
    ));
    assert_pending(second.as_mut()).await;
    assert_eq!(first.await.unwrap(), UserIdentifier::new(1));
    assert_matches!(second.await, Err(Error::AccountAlreadyExists));
    assert!(authentication::has_accounts(&context).await.unwrap());
}

/// Rewritable storage that stops accepting writes at the selected cut.
async fn seeded_disk() -> (&'static CutDevice, Context<'static>) {
    let device = CutDevice::new();
    let file_system =
        little_fs::FileSystem::new_format(device, little_fs::Options::new(256)).unwrap();
    let context = mount(file_system, &testing_support::RandomDevice, true).await;
    authentication::group::create_group(&context, SUDO_GROUP_NAME, Some(SUDO_GROUP_IDENTIFIER))
        .await
        .unwrap();
    (device, context)
}

async fn remount_seeded_disk(device: &'static CutDevice) -> Context<'static> {
    let disk = little_fs::FileSystem::new(device, little_fs::Options::new(256)).unwrap();
    let boot = mount(disk, &testing_support::RandomDevice, false).await;
    initialize_seeded(&boot).await.unwrap();
    boot
}

#[task::test]
async fn first_login_recovers_after_each_account_creation_write() {
    let (device, seed) = seeded_disk().await;
    let password = random_password(&seed).await;
    let mut image = vec![0; CutDevice::CAPACITY];
    assert_eq!(
        device.memory.read_sync(&mut image, 0),
        Ok(CutDevice::CAPACITY)
    );

    let context = remount_seeded_disk(device).await;
    device.set_limit(usize::MAX);
    authentication::user::create_first_user(&context, "chosen", &password)
        .await
        .unwrap();
    let writes = device.state.lock().unwrap().writes;

    let mut recovered_group = false;
    let mut published_account = false;
    for cut in 0..=writes {
        assert_eq!(device.memory.write_sync(&image, 0), Ok(CutDevice::CAPACITY));
        let context = remount_seeded_disk(device).await;
        device.set_limit(cut);
        let _ = authentication::user::create_first_user(&context, "chosen", &password).await;

        // Remount without flushing or unmounting the interrupted file system.
        device.set_limit(usize::MAX);
        let boot = remount_seeded_disk(device).await;
        if authentication::has_accounts(&boot).await.unwrap() {
            published_account = true;
        } else {
            let group = boot.users_manager.get_group_identifier("chosen");
            let home = boot
                .virtual_file_system
                .get_statistics(&"/users/chosen")
                .await;
            let identifier = authentication::user::create_first_user(&boot, "chosen", &password)
                .await
                .unwrap_or_else(|error| panic!("retry after write {cut}/{writes}: {error:?}"));
            if let Ok(group) = group {
                assert_eq!(identifier.as_u16(), group.as_u16());
                recovered_group = true;
            }
            // One commit creates the home with its attributes.
            assert_ne!(home, Err(io_error::Kind::MissingAttribute), "cut {cut}");
        }
        let account = authentication::user::authenticate_user(&boot, "chosen", &password)
            .await
            .unwrap_or_else(|error| panic!("login after write {cut}/{writes}: {error:?}"));
        assert!(
            boot.users_manager
                .is_in_group(account, SUDO_GROUP_IDENTIFIER)
        );
        assert_matches!(
            authentication::user::create_first_user(&boot, "other", &password).await,
            Err(Error::AccountAlreadyExists)
        );
    }
    assert!(recovered_group);
    assert!(published_account);
    eprintln!("Verified {} LittleFS power-cut points", writes + 1);
}

/// An older version could leave a home without attributes after a power cut.
#[task::test]
async fn first_login_recovers_a_home_without_attributes() {
    let (device, seed) = seeded_disk().await;
    let password = random_password(&seed).await;
    // The creation of an account first writes its private group.
    File::write_to_path(
        seed.virtual_file_system,
        seed.task,
        "/system/accounts/groups/chosen",
        br#"{"identifier":1,"name":"chosen","users":[],"private":true}"#,
    )
    .await
    .unwrap();
    little_fs::FileSystem::new(device, little_fs::Options::new(256))
        .unwrap()
        .create_entry_without_attributes(file_system::Path::new("/users/chosen"), None)
        .unwrap();

    let boot = remount_seeded_disk(device).await;
    let home = file_system::Path::new("/users/chosen");
    assert_eq!(
        boot.virtual_file_system.get_statistics(&home).await,
        Err(io_error::Kind::MissingAttribute)
    );
    let account = authentication::user::create_first_user(&boot, "chosen", &password)
        .await
        .unwrap();
    let statistics = boot
        .virtual_file_system
        .get_statistics(&home)
        .await
        .unwrap();
    assert_eq!(statistics.user, account);
}

#[task::test]
async fn damaged_account_records_block_first_login() {
    let context = fixture().await;
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/system/accounts/users/incomplete",
        b"{",
    )
    .await
    .unwrap();
    initialize_seeded(&context).await.unwrap();
    assert!(authentication::has_accounts(&context).await.unwrap());
    let password = random_password(&context).await;
    assert_matches!(
        authentication::user::create_first_user(&context, "chosen", &password).await,
        Err(Error::AccountAlreadyExists)
    );
}

#[task::test]
async fn unsupported_account_record_version_blocks_first_login() {
    let context = fixture().await;
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/system/accounts/users/future",
        br#"{"version":99,"identifier":1001,"name":"future","primary_group":1001,"home":"/users/future","hash":"!","salt":""}"#,
    )
    .await
    .unwrap();
    initialize_seeded(&context).await.unwrap();
    assert!(authentication::has_accounts(&context).await.unwrap());
    let password = random_password(&context).await;
    assert_matches!(
        authentication::user::create_first_user(&context, "chosen", &password).await,
        Err(Error::AccountAlreadyExists)
    );
}

#[task::test]
async fn temporary_account_file_does_not_block_first_login() {
    let context = fixture().await;
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/system/accounts/.record-create.tmp",
        b"{",
    )
    .await
    .unwrap();
    initialize_seeded(&context).await.unwrap();
    assert!(!authentication::has_accounts(&context).await.unwrap());
    let password = random_password(&context).await;
    authentication::user::create_first_user(&context, "chosen", &password)
        .await
        .unwrap();
    assert!(authentication::has_accounts(&context).await.unwrap());
}

#[task::test]
async fn empty_users_directory_allows_first_login() {
    let context = fixture().await;
    initialize_seeded(&context).await.unwrap();
    assert!(
        context
            .virtual_file_system
            .get_statistics(&"/system/accounts/users")
            .await
            .is_ok()
    );
    assert!(!authentication::has_accounts(&context).await.unwrap());
    let password = random_password(&context).await;
    authentication::user::create_first_user(&context, "chosen", &password)
        .await
        .unwrap();
    assert!(authentication::has_accounts(&context).await.unwrap());
}

#[task::test]
async fn missing_users_directory_allows_first_login() {
    let context = fixture().await;
    initialize_seeded(&context).await.unwrap();
    context
        .virtual_file_system
        .remove(context.task, &"/system/accounts/users")
        .await
        .unwrap();
    assert!(!authentication::has_accounts(&context).await.unwrap());
    let password = random_password(&context).await;
    authentication::user::create_first_user(&context, "chosen", &password)
        .await
        .unwrap();
    assert!(authentication::has_accounts(&context).await.unwrap());
}

/// Remount `device` without seeding it, as a boot that has not run the seed.
async fn remount_unseeded(device: &'static CutDevice) -> Context<'static> {
    let disk = little_fs::FileSystem::new(device, little_fs::Options::new(256)).unwrap();
    mount(disk, &testing_support::RandomDevice, false).await
}

#[task::test]
async fn the_seeded_sudo_group_recovers_after_each_write() {
    let device = CutDevice::new();
    let file_system =
        little_fs::FileSystem::new_format(device, little_fs::Options::new(256)).unwrap();
    let context = mount(file_system, &testing_support::RandomDevice, true).await;
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        authentication::seed::SEED_PENDING_PATH,
        authentication::seed::SEED_PENDING_CONTENT,
    )
    .await
    .unwrap();
    let mut image = vec![0; CutDevice::CAPACITY];
    assert_eq!(
        device.memory.read_sync(&mut image, 0),
        Ok(CutDevice::CAPACITY)
    );

    let boot = remount_unseeded(device).await;
    device.set_limit(usize::MAX);
    initialize_seeded(&boot).await.unwrap();
    let writes = device.state.lock().unwrap().writes;

    for cut in 0..=writes {
        assert_eq!(device.memory.write_sync(&image, 0), Ok(CutDevice::CAPACITY));
        let context = remount_unseeded(device).await;
        device.set_limit(cut);
        let _ = initialize_seeded(&context).await;

        // Remount without flushing or unmounting the interrupted file system,
        // then retry: a leftover temporary file must not block the seeding.
        device.set_limit(usize::MAX);
        let boot = remount_unseeded(device).await;
        initialize_seeded(&boot)
            .await
            .unwrap_or_else(|error| panic!("retry after write {cut}/{writes}: {error:?}"));
        assert_eq!(
            boot.users_manager.get_group_identifier(SUDO_GROUP_NAME),
            Ok(SUDO_GROUP_IDENTIFIER)
        );
        assert!(
            boot.virtual_file_system
                .get_statistics(&authentication::seed::SEED_PENDING_PATH)
                .await
                .is_err()
        );
        assert!(
            boot.virtual_file_system
                .get_statistics(&"/system/accounts/.seed-group.tmp")
                .await
                .is_err()
        );
    }
    eprintln!("Verified {} LittleFS power-cut points", writes + 1);
}

/// Start as the firmware does. An error of the hierarchy stops the start.
async fn start(device: &'static CutDevice) -> Result<Context<'static>, io_error::Kind> {
    let disk = little_fs::FileSystem::new(device, little_fs::Options::new(256)).unwrap();
    let task_manager = task::test_manager();
    let users_manager = Box::leak(Box::new(users::Manager::new()));
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let vfs = Box::leak(Box::new(
        virtual_file_system::initialize(task_manager, users_manager, time, disk, 1).unwrap(),
    ));
    let task = task_manager.get_current_task_identifier().await;
    virtual_file_system::hierarchy::create_default_hierarchy(vfs, task).await?;
    let context = Context {
        virtual_file_system: vfs,
        task_manager,
        users_manager,
        task,
    };
    let _ = initialize_seeded(&context).await;
    Ok(context)
}

/// The first start of a device: no marker, and the power can fail at each write
/// between the format and the `sudo` record (platforms#780).
#[task::test]
async fn the_first_start_recovers_after_each_write() {
    let device = CutDevice::new();
    little_fs::FileSystem::new_format(device, little_fs::Options::new(256)).unwrap();
    let mut image = vec![0; CutDevice::CAPACITY];
    assert_eq!(
        device.memory.read_sync(&mut image, 0),
        Ok(CutDevice::CAPACITY)
    );
    device.set_limit(usize::MAX);
    start(device).await.unwrap();
    let writes = device.state.lock().unwrap().writes;

    for cut in 0..=writes {
        assert_eq!(device.memory.write_sync(&image, 0), Ok(CutDevice::CAPACITY));
        device.set_limit(cut);
        let _ = start(device).await;

        device.set_limit(usize::MAX);
        let boot = start(device)
            .await
            .unwrap_or_else(|error| panic!("start after write {cut}/{writes}: {error:?}"));
        assert_eq!(
            boot.users_manager.get_group_identifier(SUDO_GROUP_NAME),
            Ok(SUDO_GROUP_IDENTIFIER),
            "write {cut}/{writes}"
        );
        assert!(!authentication::has_accounts(&boot).await.unwrap());
    }
    eprintln!("Verified {} LittleFS power-cut points", writes + 1);
}

/// A power cut can leave an incomplete marker, and a service can start before the
/// first account. Neither closes a new device.
#[task::test]
async fn an_incomplete_marker_and_the_home_of_a_service_allow_a_first_installation() {
    for marker in [None, Some(b"".as_slice()), Some(b"xila-")] {
        let context = fixture().await;
        let vfs = context.virtual_file_system;
        let task = context.task;
        let path = authentication::seed::SEED_PENDING_PATH;
        vfs.remove(task, &path).await.unwrap();
        if let Some(marker) = marker {
            File::write_to_path(vfs, task, path, marker).await.unwrap();
        }
        Directory::create(vfs, task, "/users/service.sensor")
            .await
            .unwrap();

        initialize_seeded(&context).await.unwrap();
        assert_eq!(
            vfs.get_statistics(&path).await.err(),
            Some(io_error::Kind::NotFound)
        );
        let password = random_password(&context).await;
        authentication::user::create_first_user(&context, "chosen", &password)
            .await
            .unwrap();
    }
}

/// Each trace of an account alone keeps a device without a marker closed.
#[task::test]
async fn a_trace_of_an_account_prevents_a_first_installation() {
    for trace in [
        "/system/accounts/users/damaged",
        "/system/accounts/groups/alice",
        "/users/alice",
    ] {
        let context = fixture().await;
        let vfs = context.virtual_file_system;
        let task = context.task;
        vfs.remove(task, &authentication::seed::SEED_PENDING_PATH)
            .await
            .unwrap();
        File::write_to_path(vfs, task, trace, b"{").await.unwrap();

        initialize_seeded(&context).await.unwrap();
        assert!(
            !context
                .users_manager
                .exists_group(SUDO_GROUP_IDENTIFIER)
                .unwrap(),
            "{trace}"
        );
        let password = random_password(&context).await;
        assert!(
            authentication::user::create_first_user(&context, "other", &password)
                .await
                .is_err(),
            "{trace}"
        );
    }
}

#[task::test]
async fn a_copy_of_the_sudo_record_gives_no_right() {
    // `backup` is read before `sudo`, and `zbackup` after it.
    for copy in ["backup", "zbackup"] {
        for sudo_exists in [false, true] {
            let context = fixture().await;
            let original = br#"{"identifier":27,"name":"sudo","users":[1001]}"#.as_slice();
            for (path, contents) in [
                (
                    authentication::seed::SEED_PENDING_PATH,
                    authentication::seed::SEED_PENDING_CONTENT,
                ),
                (
                    &format!("/system/accounts/groups/{copy}"),
                    br#"{"identifier":27,"name":"sudo","users":[1000]}"#,
                ),
                ("/system/accounts/groups/sudo", original),
            ] {
                if !sudo_exists && contents == original {
                    continue;
                }
                File::write_to_path(context.virtual_file_system, context.task, path, contents)
                    .await
                    .unwrap();
            }

            initialize_seeded(&context).await.unwrap();
            let members = context
                .users_manager
                .get_group_users(SUDO_GROUP_IDENTIFIER)
                .unwrap();
            let expected: &[_] = if sudo_exists {
                &[UserIdentifier::new(1001)]
            } else {
                &[]
            };
            assert_eq!(members, expected, "{copy} {sudo_exists}");
            // The seed completes: the marker is gone.
            assert!(
                context
                    .virtual_file_system
                    .get_statistics(&authentication::seed::SEED_PENDING_PATH)
                    .await
                    .is_err()
            );
        }
    }
}

#[task::test]
async fn a_wrong_seed_marker_does_not_open_a_device_with_a_trace_of_an_account() {
    for marker in [b"wrong-version".as_slice(), &[b'x'; 64]] {
        let context = fixture().await;
        let vfs = context.virtual_file_system;
        let task = context.task;
        File::write_to_path(vfs, task, authentication::seed::SEED_PENDING_PATH, marker)
            .await
            .unwrap();

        // The device gets no `sudo` group, so it accepts no first account.
        Directory::create(vfs, task, "/users/other").await.unwrap();
        initialize_seeded(&context).await.unwrap();
        let password = random_password(&context).await;
        assert_matches!(
            authentication::user::create_first_user(&context, "first", &password).await,
            Err(Error::FailedToCreateUser(
                users::Error::InvalidGroupIdentifier
            ))
        );

        // A device with accounts loads them.
        for (path, record) in [
            (
                "/system/accounts/groups/saved",
                br#"{"identifier":1000,"name":"saved","users":[]}"#.as_slice(),
            ),
            (
                "/system/accounts/users/saved",
                br#"{"identifier":1000,"name":"saved","primary_group":1000,"hash":"","salt":""}"#,
            ),
        ] {
            File::write_to_path(vfs, task, path, record).await.unwrap();
        }
        initialize_seeded(&context).await.unwrap();
        assert_eq!(
            context.users_manager.get_user_identifier("saved"),
            Ok(UserIdentifier::new(1000))
        );

        let mut contents = Vec::new();
        File::read_from_path(
            vfs,
            task,
            authentication::seed::SEED_PENDING_PATH,
            &mut contents,
        )
        .await
        .unwrap();
        assert_eq!(contents, marker);
    }
}

#[task::test]
async fn a_seed_marker_that_cannot_be_read_is_a_storage_error() {
    let context = fixture().await;
    // A directory takes the place of the marker file.
    context
        .virtual_file_system
        .remove(context.task, &authentication::seed::SEED_PENDING_PATH)
        .await
        .unwrap();
    Directory::create(
        context.virtual_file_system,
        context.task,
        authentication::seed::SEED_PENDING_PATH,
    )
    .await
    .unwrap();
    assert_matches!(
        initialize_seeded(&context).await,
        Err(Error::FailedToReadUserFile(_))
    );
}
