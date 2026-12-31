#![cfg(target_os = "linux")]
use core::assert_matches;

use authentication::{Context, Error, load_all_users_and_groups, offline::create_account_record};
use users::{GroupIdentifier, UserIdentifier, names::SUDO_GROUP_IDENTIFIER};
use virtual_file_system::File;

testing_support::instantiate_global_allocator!();

#[path = "support/mod.rs"]
mod support;
use support::{disk, random_password, read, write};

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

/// The salt that the system chose for an account record.
fn recorded_salt(record: &str) -> [u8; 16] {
    let (_, salt) = record.split_once(r#""salt":""#).unwrap();
    u128::from_str_radix(&salt[..32], 16).unwrap().to_be_bytes()
}

#[task::test]
async fn the_record_is_the_record_that_the_system_writes() {
    for sudo in [true, false] {
        let (_, context) = disk().await;
        let password = random_password(&context).await;
        let created = if sudo {
            authentication::user::create_first_user(&context, "owner", &password).await
        } else {
            authentication::user::create_user(&context, "owner", &password, None).await
        };
        let path = authentication::user::get_user_file_path(created.unwrap());
        let written = read(&context, &path).await;
        let account =
            create_account_record("owner", &password, recorded_salt(&written), sudo).unwrap();
        assert_eq!(account.path.as_str(), path);
        assert_eq!(account.record, written.as_bytes());
        assert_eq!(account.home, "/users/owner");
    }
}

#[task::test]
async fn start_up_loads_the_record_and_the_password_logs_in() {
    let (_, context) = disk().await;
    let password = random_password(&context).await;
    let account =
        create_account_record("owner", &password, random_bytes(&context).await, true).unwrap();
    write(&context, account.path.as_str(), &account.record).await;

    load_all_users_and_groups(&context).await.unwrap();

    let identifier = authentication::user::authenticate_user(&context, "owner", &password)
        .await
        .unwrap();
    assert_eq!(identifier, account.identifier);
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
    let error = |name, password| create_account_record(name, password, salt, true).err();
    assert_matches!(error("../owner", &password), Some(Error::InvalidUserName));
    assert_matches!(error("owner", &empty), Some(Error::EmptyPassword));
    assert_matches!(
        error("root", &password),
        Some(Error::Users(users::Error::DuplicateUserName))
    );
    assert_matches!(
        error("sudo", &password),
        Some(Error::Users(users::Error::DuplicateGroupName))
    );
}
