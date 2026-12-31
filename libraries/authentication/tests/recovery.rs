#![cfg(target_os = "linux")]
use core::assert_matches;

use authentication::{
    Context, Error, load_all_users_and_groups,
    recovery::{self, Choice, factory_reset, reset_accounts},
    seed::{SEED_PENDING_CONTENT, SEED_PENDING_PATH},
    user::{create_first_user, create_user},
};
use core::{
    task::{Context as PollContext, Poll},
    time::Duration,
};
use file_system::{DirectBaseOperations, DirectCharacterDevice, MountOperations, Size};
use std::sync::Mutex;
use users::{GroupIdentifier, UserIdentifier};
use virtual_file_system::{File, ItemStatic};
testing_support::instantiate_global_allocator!();

#[path = "support/mod.rs"]
mod support;
use support::{check_each_cut, disk, exists, mount, names, random_password, remount, remove};

/// Personal data that a factory reset removes, with the files of the accounts.
const PERSONAL_FILES: [&str; 17] = [
    "/data/shared/photo",
    "/data/applications/state",
    "/data/system/logs/boot",
    "/system/crashes/1-kernel.xcr",
    "/system/crashes/.sequence",
    "/configuration/applications/token",
    recovery::WIFI_CONFIGURATION_PATH,
    "/configuration/system/.wifi-new",
    "/configuration/system/wifi.json.transfer",
    "/configuration/system/network-wlan0.json",
    "/configuration/system/network-wlan0.json.new",
    "/configuration/system/device_transfer_enabled",
    // A private key of the device, its unpublished copy and a marker that
    // opens a service.
    "/configuration/system/owner-service_key",
    "/configuration/system/owner-service_key.new",
    "/configuration/system/owner-service_enabled",
    "/system/accounts/.record-create.tmp",
    "/system/accounts/.user-1000.tmp",
];

async fn write_files(context: &Context<'_>, paths: &[&str]) {
    for path in paths {
        File::write_to_path(context.virtual_file_system, context.task, *path, b"secret")
            .await
            .unwrap();
    }
}

/// What the console input does after its bytes.
#[derive(Clone, Copy)]
enum Afterwards {
    /// Wait for ever, like an idle serial port.
    Wait,
    /// Report the end of input, like a host standard input.
    End,
    /// Return noise for ever, without an end of line.
    Noise,
}

/// Console input that returns its bytes once.
struct ScriptedInput(Mutex<&'static [u8]>, Afterwards);

impl DirectBaseOperations for ScriptedInput {
    fn read(
        &self,
        _: &mut PollContext<'_>,
        buffer: &mut [u8],
        _: Size,
    ) -> Poll<io_error::Result<usize>> {
        let mut remaining = self.0.lock().unwrap();
        if remaining.is_empty() || buffer.is_empty() {
            return match self.1 {
                // Nothing wakes this read: only the boot window can end it.
                Afterwards::Wait => Poll::Pending,
                Afterwards::End => Poll::Ready(Ok(0)),
                Afterwards::Noise => {
                    buffer.fill(b'x');
                    Poll::Ready(Ok(buffer.len()))
                }
            };
        }
        let count = buffer.len().min(remaining.len());
        buffer[..count].copy_from_slice(&remaining[..count]);
        *remaining = &remaining[count..];
        Poll::Ready(Ok(count))
    }

    fn write(&self, _: &mut PollContext<'_>, _: &[u8], _: Size) -> Poll<io_error::Result<usize>> {
        Poll::Ready(Err(io_error::Kind::Unsupported))
    }
}

impl MountOperations for ScriptedInput {}
impl DirectCharacterDevice for ScriptedInput {}

/// Console output that keeps what the prompt writes.
#[derive(Default)]
struct RecordedOutput(Mutex<Vec<u8>>);

impl DirectBaseOperations for RecordedOutput {
    fn read(
        &self,
        _: &mut PollContext<'_>,
        _: &mut [u8],
        _: Size,
    ) -> Poll<io_error::Result<usize>> {
        Poll::Ready(Err(io_error::Kind::Unsupported))
    }

    fn write(
        &self,
        _: &mut PollContext<'_>,
        buffer: &[u8],
        _: Size,
    ) -> Poll<io_error::Result<usize>> {
        self.0.lock().unwrap().extend_from_slice(buffer);
        Poll::Ready(Ok(buffer.len()))
    }
}

impl MountOperations for RecordedOutput {}
impl DirectCharacterDevice for RecordedOutput {}

async fn fixture() -> Context<'static> {
    let file_system = little_fs::FileSystem::new_format(
        file_system::MemoryDevice::<512>::new_static(512 * 1024),
        little_fs::Options::new(256),
    )
    .unwrap();
    let context = mount(file_system, &testing_support::RandomDevice).await;
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        SEED_PENDING_PATH,
        SEED_PENDING_CONTENT,
    )
    .await
    .unwrap();
    load_all_users_and_groups(&context).await.unwrap();
    context
}

/// A fresh users manager on the same storage, as after a restart.
fn restarted(context: &Context<'static>) -> Context<'static> {
    Context {
        users_manager: Box::leak(Box::new(users::Manager::new())),
        ..*context
    }
}

async fn create_first_account_with_files(context: &Context<'_>) -> UserIdentifier {
    let password = random_password(context).await;
    create_account_with_files(context, &password).await
}

async fn create_account_with_files(context: &Context<'_>, password: &str) -> UserIdentifier {
    let alice = create_first_user(context, "alice", password).await.unwrap();
    context.task_manager.set_user(context.task, alice).unwrap();
    context
        .virtual_file_system
        .create_directory(context.task, &"/users/alice/notes")
        .await
        .unwrap();
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/users/alice/notes/list",
        b"milk",
    )
    .await
    .unwrap();
    context
        .task_manager
        .set_user(context.task, UserIdentifier::ROOT)
        .unwrap();
    alice
}

#[task::test]
async fn resetting_the_accounts_keeps_the_user_files() {
    let context = fixture().await;
    let password = random_password(&context).await;
    let alice = create_account_with_files(&context, &password).await;

    assert_eq!(recovery::reset_accounts(&context).await.unwrap(), 1);

    let context = restarted(&context);
    load_all_users_and_groups(&context).await.unwrap();
    assert!(!authentication::has_accounts(&context).await.unwrap());
    assert!(exists(&context, "/users/alice/notes/list").await);

    // The same name gets its private group, its identifier and its files back.
    let again = create_first_user(&context, "alice", &password)
        .await
        .unwrap();
    assert_eq!(again, alice);
    let statistics = context
        .virtual_file_system
        .get_statistics(&"/users/alice/notes/list")
        .await
        .unwrap();
    assert_eq!(statistics.user, alice);
    assert_eq!(
        authentication::user::authenticate_user(&context, "alice", &password)
            .await
            .unwrap(),
        alice
    );
}

#[task::test]
async fn a_factory_reset_erases_personal_data_and_reseeds() {
    let context = fixture().await;
    create_first_account_with_files(&context).await;
    authentication::group::create_group(&context, "people", Some(GroupIdentifier::new(2000)))
        .await
        .unwrap();
    // The first crash report creates its directory.
    for path in [
        "/data/shared/album",
        "/data/applications/dev.xila.clock",
        "/system/crashes",
        "/configuration/system/owner-keys",
        "/configuration/system/owner-keys/old",
    ] {
        context
            .virtual_file_system
            .create_directory(context.task, &path)
            .await
            .unwrap();
    }
    write_files(&context, &PERSONAL_FILES).await;
    write_files(
        &context,
        &[
            "/users/root/history",
            "/data/shared/album/photo",
            "/data/applications/dev.xila.clock/alarms",
            "/configuration/system/owner-keys/time_zone",
            "/configuration/system/owner-keys/old/key",
        ],
    )
    .await;
    // The prefix of the owner files includes the hyphen.
    let kept = [
        "/configuration/system/time_zone",
        "/configuration/system/ownership",
    ];
    write_files(&context, &kept).await;

    recovery::factory_reset(&context).await.unwrap();
    // A second run finds nothing left and succeeds.
    recovery::factory_reset(&context).await.unwrap();

    assert!(!exists(&context, "/users/alice").await);
    assert!(exists(&context, "/users/root").await);
    assert!(!exists(&context, "/users/root/history").await);
    for path in PERSONAL_FILES {
        assert!(!exists(&context, path).await, "{path}");
    }
    for path in [
        "/data/shared/album",
        "/data/applications/dev.xila.clock",
        "/configuration/system/owner-keys",
    ] {
        assert!(!exists(&context, path).await, "{path}");
    }
    for path in [
        "/data/shared",
        "/data/applications",
        "/data/system/logs",
        "/system/crashes",
        "/configuration/applications",
    ] {
        assert!(exists(&context, path).await, "{path}");
    }
    assert!(!exists(&context, "/system/accounts/groups/people").await);
    for path in kept {
        assert!(exists(&context, path).await, "{path}");
    }
    assert!(exists(&context, SEED_PENDING_PATH).await);

    // The next start asks for a first account.
    let context = restarted(&context);
    load_all_users_and_groups(&context).await.unwrap();
    assert!(!authentication::has_accounts(&context).await.unwrap());
    let password = random_password(&context).await;
    create_first_user(&context, "bob", &password).await.unwrap();
}

/// A file in the place of an account directory closes the login. The factory
/// reset at the device removes the file (platforms#770).
#[task::test]
async fn a_factory_reset_repairs_a_file_in_place_of_an_account_directory() {
    for path in ["/system/accounts/groups", "/system/accounts/users"] {
        let context = fixture().await;
        let password = random_password(&context).await;
        create_account_with_files(&context, &password).await;
        // Empty the directory, then replace it with a file.
        for name in names(&context, path).await {
            remove(&context, &format!("{path}/{name}")).await;
        }
        remove(&context, path).await;
        write_files(&context, &[path]).await;

        let boot = restarted(&context);
        virtual_file_system::hierarchy::create_default_hierarchy(
            boot.virtual_file_system,
            boot.task,
        )
        .await
        .unwrap();
        assert!(load_all_users_and_groups(&boot).await.is_err(), "{path}");
        // The account record alone permits the login.
        assert_eq!(
            authentication::user::authenticate_user(&boot, "alice", &password)
                .await
                .is_ok(),
            path == "/system/accounts/groups"
        );
        assert!(
            create_first_user(&boot, "other", &password).await.is_err(),
            "{path}"
        );

        recovery::factory_reset(&boot).await.unwrap();
        let boot = restarted(&boot);
        virtual_file_system::hierarchy::create_default_hierarchy(
            boot.virtual_file_system,
            boot.task,
        )
        .await
        .unwrap();
        load_all_users_and_groups(&boot).await.unwrap();
        assert!(!exists(&boot, "/users/alice").await, "{path}");
        create_first_user(&boot, "bob", &password).await.unwrap();
    }
}

/// The reset removes the file. The marker needs `/system/accounts`, so the reset
/// creates it again. The next boot creates the other directories.
#[task::test]
async fn a_factory_reset_continues_after_a_file_in_place_of_a_parent_directory() {
    for path in ["/system/accounts", "/configuration/system"] {
        let context = fixture().await;
        context
            .virtual_file_system
            .rename(context.task, &path, &"/data/aside")
            .await
            .unwrap();
        write_files(&context, &[path]).await;

        for _ in 0..2 {
            let boot = restarted(&context);
            virtual_file_system::hierarchy::create_default_hierarchy(
                boot.virtual_file_system,
                boot.task,
            )
            .await
            .unwrap();
            recovery::factory_reset(&boot)
                .await
                .unwrap_or_else(|error| panic!("{path}: {error:?}"));
            let statistics = boot.virtual_file_system.get_statistics(&path).await;
            assert!(
                !statistics.is_ok_and(|statistics| statistics.kind == file_system::Kind::File),
                "{path}"
            );
        }

        let boot = restarted(&context);
        load_all_users_and_groups(&boot).await.unwrap();
        let password = random_password(&boot).await;
        create_first_user(&boot, "bob", &password).await.unwrap();
    }
}

/// No group gets the identifier of an account that a reset removed.
#[task::test]
async fn an_account_that_comes_back_after_a_reset_gets_its_identifier() {
    let (device, context) = disk().await;
    let password = random_password(&context).await;
    let alice = create_first_user(&context, "alice", &password)
        .await
        .unwrap();
    let bob = create_user(&context, "bob", &password, None).await.unwrap();
    reset_accounts(&context).await.unwrap();

    let boot = remount(device).await;
    let first = create_first_user(&boot, "alice", &password).await;
    assert_eq!(first.unwrap(), alice);
    let group = GroupIdentifier::new(bob.as_u16());
    let people = authentication::group::create_group(&boot, "people", None).await;
    assert_ne!(people.unwrap(), group);
    let back = create_user(&boot, "bob", &password, None).await;
    assert_eq!(back.unwrap(), bob);
}

#[task::test]
async fn a_reset_works_when_another_user_owns_the_directories() {
    for path in [
        "/system/accounts",
        "/system/accounts/users",
        "/system/accounts/groups",
    ] {
        for factory in [false, true] {
            let (device, context) = disk().await;
            let password = random_password(&context).await;
            let alice = create_first_user(&context, "alice", &password)
                .await
                .unwrap();
            context
                .virtual_file_system
                .set_ownership(context.task, path, Some(alice), None)
                .await
                .unwrap();
            if factory {
                factory_reset(&context).await.unwrap();
            } else {
                reset_accounts(&context).await.unwrap();
            }
            let boot = remount(device).await;
            assert!(!authentication::has_accounts(&boot).await.unwrap());
            create_first_user(&boot, "alice", &password).await.unwrap();
        }
    }
}

#[task::test]
async fn only_root_can_reset() {
    let context = fixture().await;
    let alice = create_first_account_with_files(&context).await;
    context.task_manager.set_user(context.task, alice).unwrap();
    let accounts = recovery::reset_accounts(&context).await;
    let factory = recovery::factory_reset(&context).await;
    context
        .task_manager
        .set_user(context.task, UserIdentifier::ROOT)
        .unwrap();
    for result in [accounts.map(|_| ()), factory] {
        assert_matches!(result, Err(Error::Task(task::Error::OperationNotPermitted)));
    }
    assert!(authentication::has_accounts(&context).await.unwrap());
}

#[task::test]
async fn a_factory_reset_keeps_mounted_file_systems() {
    let context = fixture().await;
    create_first_account_with_files(&context).await;
    let virtual_file_system = context.virtual_file_system;
    let card = little_fs::FileSystem::new_format(
        file_system::MemoryDevice::<512>::new_static(64 * 1024),
        little_fs::Options::new(256),
    )
    .unwrap();
    virtual_file_system
        .mount_file_system(card, "/users/alice/notes/card", context.task)
        .await
        .unwrap();
    write_files(&context, &["/users/alice/notes/card/film"]).await;

    recovery::factory_reset(&context).await.unwrap();

    assert!(exists(&context, "/users/alice/notes/card/film").await);
    assert!(!exists(&context, "/users/alice/notes/list").await);
    assert!(!authentication::has_accounts(&context).await.unwrap());
}

#[task::test]
async fn no_power_cut_leaves_old_files_without_their_account() {
    let (device, context) = disk().await;
    let password = random_password(&context).await;
    let alice = create_account_with_files(&context, &password).await;
    let personal_files = [
        "/data/shared/photo",
        "/configuration/system/owner-service_key",
        "/configuration/system/owner-service_key.new",
    ];
    write_files(&context, &personal_files).await;
    check_each_cut(
        &device.image(),
        async |context| recovery::factory_reset(context).await,
        async |boot, was_cut| {
            if authentication::has_accounts(boot).await.unwrap() {
                assert!(was_cut);
                assert_eq!(boot.users_manager.get_user_identifier("alice"), Ok(alice));
            } else {
                for path in personal_files.into_iter().chain(["/users/alice"]) {
                    assert!(!exists(boot, path).await, "{path}");
                }
            }
            // A second run completes the reset. The device accepts a new first account.
            recovery::factory_reset(boot).await.unwrap();
            assert!(!exists(boot, "/users/alice").await);
            let boot = restarted(boot);
            load_all_users_and_groups(&boot).await.unwrap();
            create_first_user(&boot, "bob", &password).await.unwrap();
        },
    )
    .await;
}

/// The homes stay, so only the marker permits a new first account.
#[task::test]
async fn a_reset_of_the_accounts_is_complete_after_each_power_cut() {
    let (device, context) = disk().await;
    let password = random_password(&context).await;
    let alice = create_account_with_files(&context, &password).await;
    check_each_cut(
        &device.image(),
        async |context| recovery::reset_accounts(context).await.map(drop),
        async |boot, was_cut| {
            if authentication::has_accounts(boot).await.unwrap() {
                assert!(was_cut);
                let login = authentication::user::authenticate_user(boot, "alice", &password);
                assert_eq!(login.await.unwrap(), alice);
            } else {
                let again = create_first_user(boot, "alice", &password).await.unwrap();
                assert_eq!(again, alice);
            }
        },
    )
    .await;
}

async fn mount_console(context: &Context<'_>, input: &'static [u8]) -> &'static RecordedOutput {
    mount_console_ending(context, input, Afterwards::Wait).await
}

async fn mount_console_ending(
    context: &Context<'_>,
    input: &'static [u8],
    afterwards: Afterwards,
) -> &'static RecordedOutput {
    let input = Box::leak(Box::new(ScriptedInput(Mutex::new(input), afterwards)));
    let output: &'static RecordedOutput = Box::leak(Box::default());
    for (path, device) in [
        ("/devices/test_input", ItemStatic::CharacterDevice(input)),
        ("/devices/test_output", ItemStatic::CharacterDevice(output)),
    ] {
        context
            .virtual_file_system
            .mount_static(context.task, &path, device)
            .await
            .unwrap();
    }
    output
}

#[task::test]
async fn the_request_line_opens_the_prompt_within_the_window() {
    let context = fixture().await;
    mount_console(&context, b"noise\r\nrecovery\r\n").await;
    assert!(
        recovery::wait_for_request(&context, "/devices/test_input", Duration::from_secs(5)).await
    );
}

#[task::test]
async fn the_boot_continues_when_the_window_ends() {
    let context = fixture().await;
    mount_console(&context, b"recover").await;
    assert!(
        !recovery::wait_for_request(&context, "/devices/test_input", Duration::from_millis(50))
            .await
    );
}

#[task::test]
async fn the_boot_continues_at_the_end_of_input() {
    let context = fixture().await;
    mount_console_ending(&context, b"noise\nrecovery", Afterwards::End).await;
    assert!(
        !recovery::wait_for_request(&context, "/devices/test_input", Duration::from_secs(3600))
            .await
    );
}

#[task::test]
async fn endless_input_does_not_extend_the_window() {
    let context = fixture().await;
    mount_console_ending(&context, b"", Afterwards::Noise).await;
    assert!(
        !recovery::wait_for_request(&context, "/devices/test_input", Duration::from_millis(50))
            .await
    );
}

async fn prompt_until_end_of_input(input: &'static [u8]) {
    let context = fixture().await;
    create_first_account_with_files(&context).await;
    mount_console_ending(&context, input, Afterwards::End).await;

    let choice = recovery::run_prompt(&context, "/devices/test_input", "/devices/test_output")
        .await
        .unwrap();

    assert_eq!(choice, Choice::Continue);
    assert!(authentication::has_accounts(&context).await.unwrap());
}

#[task::test]
async fn the_prompt_continues_at_the_end_of_input() {
    prompt_until_end_of_input(b"").await;
}

#[task::test]
async fn the_confirmation_continues_at_the_end_of_input() {
    prompt_until_end_of_input(b"1\n").await;
}

#[task::test]
async fn a_confirmation_needs_an_end_of_line() {
    prompt_until_end_of_input(b"2\nyes").await;
}

#[task::test]
async fn an_overflowing_confirmation_cancels() {
    let context = fixture().await;
    create_first_account_with_files(&context).await;
    let output = mount_console(&context, b"2\nyes                                \n3\n").await;

    let choice = recovery::run_prompt(&context, "/devices/test_input", "/devices/test_output")
        .await
        .unwrap();

    assert_eq!(choice, Choice::Continue);
    let text = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
    assert!(text.contains("Cancelled."), "{text}");
    assert!(authentication::has_accounts(&context).await.unwrap());
}

#[task::test]
async fn the_prompt_asks_for_confirmation_before_a_reset() {
    let context = fixture().await;
    create_first_account_with_files(&context).await;
    let output = mount_console(&context, b"1\nno\n9\n1\nyes\n").await;

    let choice = recovery::run_prompt(&context, "/devices/test_input", "/devices/test_output")
        .await
        .unwrap();

    assert_eq!(choice, Choice::AccountsReset);
    let text = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
    assert!(text.contains("Cancelled."), "{text}");
    assert!(text.contains("Done."), "{text}");
    assert!(!authentication::has_accounts(&context).await.unwrap());
    assert!(exists(&context, "/users/alice/notes/list").await);
}

#[task::test]
async fn the_prompt_can_continue_the_boot() {
    let context = fixture().await;
    create_first_account_with_files(&context).await;
    mount_console(&context, b"3\n").await;

    let choice = recovery::run_prompt(&context, "/devices/test_input", "/devices/test_output")
        .await
        .unwrap();

    assert_eq!(choice, Choice::Continue);
    assert!(authentication::has_accounts(&context).await.unwrap());
}
