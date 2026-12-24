#![cfg(target_os = "linux")]
use core::assert_matches;

use authentication::{
    Context, Error,
    offline::{AccountRecords, create_account_records},
    seed::{SEED_PENDING_CONTENT, SEED_PENDING_PATH, initialize_seeded},
};
use file_system::{AccessFlags, MemoryDevice, Path};
use users::{GroupIdentifier, UserIdentifier, names::SUDO_GROUP_IDENTIFIER};
use virtual_file_system::{Directory, File, ItemStatic};

testing_support::instantiate_global_allocator!();

/// A system with a seeded image that has no account yet.
async fn fixture() -> Context<'static> {
    let file_system = little_fs::FileSystem::new_format(
        MemoryDevice::<512>::new_static(512 * 1024),
        little_fs::Options::new(256),
    )
    .unwrap();
    let task_manager = task::test_manager();
    let users_manager = Box::leak(Box::new(users::Manager::new()));
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let vfs = Box::leak(Box::new(
        virtual_file_system::initialize(task_manager, users_manager, time, file_system, 1).unwrap(),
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
    File::write_to_path(vfs, task, SEED_PENDING_PATH, SEED_PENDING_CONTENT)
        .await
        .unwrap();
    Context {
        virtual_file_system: vfs,
        task_manager,
        users_manager,
        task,
    }
}

async fn random_bytes(context: &Context<'_>) -> [u8; 16] {
    // Generated buffer: `read_slice_from_path` overwrites every byte from the random device.
    let mut bytes: [u8; 16] = core::array::from_fn(|index| index as u8);
    File::read_slice_from_path(
        context.virtual_file_system,
        context.task,
        "/devices/random/source",
        &mut bytes,
    )
    .await
    .unwrap();
    bytes
}

async fn random_password(context: &Context<'_>) -> String {
    format!("{:032x}", u128::from_ne_bytes(random_bytes(context).await))
}

async fn read(context: &Context<'_>, path: &Path) -> Vec<u8> {
    let mut file = File::open(
        context.virtual_file_system,
        context.task,
        path,
        AccessFlags::Read.into(),
    )
    .await
    .unwrap();
    let mut buffer = [0; 1024];
    let length = file.read(&mut buffer).await.unwrap();
    file.close(context.virtual_file_system).await.unwrap();
    buffer[..length].to_vec()
}

/// The salt that the system chose for an account record.
fn recorded_salt(record: &[u8]) -> [u8; 16] {
    let record = core::str::from_utf8(record).unwrap();
    let (_, salt) = record.split_once(r#""salt":""#).unwrap();
    u128::from_str_radix(&salt[..32], 16).unwrap().to_be_bytes()
}

async fn assert_same_as_system(context: &Context<'_>, name: &str, password: &str, sudo: bool) {
    let user_path = authentication::user::get_user_file_path(name).unwrap();
    let user = read(context, &user_path).await;
    let records = create_account_records(name, password, recorded_salt(&user), sudo).unwrap();
    assert_eq!(records.user_path, user_path);
    assert_eq!(records.user_record, user);
    let group_path = authentication::group::get_group_file_path(name).unwrap();
    assert_eq!(records.group_path, group_path);
    assert_eq!(records.group_record, read(context, &group_path).await);
    assert_eq!(
        context.users_manager.get_user_identifier(name),
        Ok(records.identifier)
    );
    assert_eq!(records.home, format!("/users/{name}"));
}

#[task::test]
async fn the_records_are_the_records_of_a_first_user() {
    let context = fixture().await;
    initialize_seeded(&context).await.unwrap();
    let password = random_password(&context).await;
    authentication::user::create_first_user(&context, "owner", &password)
        .await
        .unwrap();
    assert_same_as_system(&context, "owner", &password, true).await;
}

#[task::test]
async fn the_records_are_the_records_of_an_ordinary_user() {
    let context = fixture().await;
    initialize_seeded(&context).await.unwrap();
    let password = random_password(&context).await;
    authentication::user::create_user(&context, "owner", &password, None)
        .await
        .unwrap();
    assert_same_as_system(&context, "owner", &password, false).await;
}

async fn install(context: &Context<'_>, records: &AccountRecords) {
    for directory in ["/system/accounts/users", "/system/accounts/groups"] {
        match Directory::create(context.virtual_file_system, context.task, directory).await {
            Ok(_) | Err(io_error::Kind::AlreadyExists) => {}
            Err(error) => panic!("{error}"),
        }
    }
    for (path, record) in [
        (&records.user_path, &records.user_record),
        (&records.group_path, &records.group_record),
    ] {
        File::write_to_path(context.virtual_file_system, context.task, path, record)
            .await
            .unwrap();
    }
}

#[task::test]
async fn start_up_loads_the_records_and_the_password_logs_in() {
    let context = fixture().await;
    let password = random_password(&context).await;
    let records =
        create_account_records("owner", &password, random_bytes(&context).await, true).unwrap();
    install(&context, &records).await;

    initialize_seeded(&context).await.unwrap();

    let identifier = authentication::user::authenticate_user(&context, "owner", &password)
        .await
        .unwrap();
    assert_eq!(identifier, records.identifier);
    assert_eq!(identifier, UserIdentifier::MINIMUM);
    let manager = context.users_manager;
    assert!(manager.is_in_group(identifier, SUDO_GROUP_IDENTIFIER));
    assert_eq!(
        manager.get_user_primary_group(identifier),
        Ok(GroupIdentifier::new(identifier.as_u16()))
    );
}

#[test]
fn refuses_what_account_creation_refuses() {
    let salt: [u8; 16] = core::array::from_fn(|index| index as u8);
    let password = "a".repeat(8);
    let empty = String::new();
    let error = |name, password| create_account_records(name, password, salt, true).err();
    assert_matches!(error("../owner", &password), Some(Error::InvalidUserName));
    assert_matches!(error("owner", &empty), Some(Error::EmptyPassword));
    assert_matches!(
        error("root", &password),
        Some(Error::FailedToCreateUser(users::Error::DuplicateUserName))
    );
    assert_matches!(
        error("sudo", &password),
        Some(Error::FailedToAddGroup(users::Error::DuplicateGroupName))
    );
}
