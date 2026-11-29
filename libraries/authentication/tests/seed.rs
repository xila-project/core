#![cfg(target_os = "linux")]
use authentication::{Context, seed::initialize_seeded};
use users::{GroupIdentifier, UserIdentifier};
use virtual_file_system::{File, ItemStatic};
testing_support::instantiate_global_allocator!();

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
        virtual_file_system::initialize(task_manager, users_manager, time, fs).unwrap(),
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
        assert_eq!(
            authentication::user::authenticate_user(&boot, "administrator", "")
                .await
                .unwrap(),
            UserIdentifier::new(1000)
        );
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

        authentication::user::change_user_password(&boot, "administrator", "keep-me")
            .await
            .unwrap();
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
            authentication::user::authenticate_user(&reboot, "administrator", "keep-me")
                .await
                .is_ok()
        );
        assert!(
            authentication::user::authenticate_user(&reboot, "administrator", "")
                .await
                .is_err()
        );
        assert!(
            reboot
                .virtual_file_system
                .get_statistics(&"/system/accounts/.seed-pending")
                .await
                .is_err()
        );
        // A legacy/existing installation has no pending marker and still reloads its users.
        let users = users::Manager::new();
        let existing = Context {
            users_manager: &users,
            ..reboot
        };
        initialize_seeded(&existing).await.unwrap();
        assert!(
            authentication::user::authenticate_user(&existing, "administrator", "keep-me")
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
    assert!(initialize_seeded(&context).await.is_err());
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
    assert!(initialize_seeded(&boot).await.is_err());
    let mut data = vec![];
    let group = authentication::group::read_group_file(&boot, &mut data, "administrator")
        .await
        .unwrap();
    assert_eq!(group.get_identifier(), GroupIdentifier::new(1001));
}
