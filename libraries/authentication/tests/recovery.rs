#![cfg(target_os = "linux")]
use core::assert_matches;

use authentication::{
    Context, Error,
    recovery::{self, Choice},
    seed::{SEED_PENDING_CONTENT, SEED_PENDING_PATH, initialize_seeded},
};
use core::{
    task::{Context as PollContext, Poll},
    time::Duration,
};
use file_system::{
    DirectBaseOperations, DirectCharacterDevice, DirectSynchronousOperations, MountOperations, Size,
};
use std::sync::Mutex;
use users::{
    GroupIdentifier, UserIdentifier,
    names::{SUDO_GROUP_IDENTIFIER, SUDO_GROUP_NAME},
};
use virtual_file_system::{File, ItemStatic};
testing_support::instantiate_global_allocator!();

#[path = "support/cut_device.rs"]
mod cut_device;
use cut_device::CutDevice;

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
    let context = mount(file_system, true).await;
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        SEED_PENDING_PATH,
        SEED_PENDING_CONTENT,
    )
    .await
    .unwrap();
    initialize_seeded(&context).await.unwrap();
    context
}

async fn mount(file_system: little_fs::FileSystem, create_hierarchy: bool) -> Context<'static> {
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
        // The device entries of the previous mount stay on the disk.
        vfs.remove(task, &"/devices/random/source").await.unwrap();
    }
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

/// A fresh users manager on the same storage, as after a restart.
fn restarted(context: &Context<'static>) -> Context<'static> {
    Context {
        users_manager: Box::leak(Box::new(users::Manager::new())),
        ..*context
    }
}

async fn exists(context: &Context<'_>, path: &str) -> bool {
    context
        .virtual_file_system
        .get_statistics(&path)
        .await
        .is_ok()
}

async fn create_first_account_with_files(context: &Context<'_>) -> UserIdentifier {
    let password = random_password(context).await;
    create_account_with_files(context, &password).await
}

async fn create_account_with_files(context: &Context<'_>, password: &str) -> UserIdentifier {
    let alice = authentication::user::create_first_user(context, "alice", password)
        .await
        .unwrap();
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
    initialize_seeded(&context).await.unwrap();
    assert!(!authentication::has_accounts(&context).await.unwrap());
    assert!(exists(&context, "/users/alice/notes/list").await);

    // The same name gets its private group, its identifier and its files back.
    let again = authentication::user::create_first_user(&context, "alice", &password)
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

    // The next boot seeds the `sudo` group again and asks for a first account.
    let context = restarted(&context);
    initialize_seeded(&context).await.unwrap();
    assert!(!exists(&context, SEED_PENDING_PATH).await);
    assert!(
        exists(
            &context,
            &format!("/system/accounts/groups/{SUDO_GROUP_NAME}")
        )
        .await
    );
    assert!(!authentication::has_accounts(&context).await.unwrap());
    let password = random_password(&context).await;
    authentication::user::create_first_user(&context, "bob", &password)
        .await
        .unwrap();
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
        let names: Vec<_> =
            virtual_file_system::Directory::open(context.virtual_file_system, context.task, path)
                .await
                .unwrap()
                .filter(|entry| entry.kind == file_system::Kind::File)
                .map(|entry| entry.name)
                .collect();
        for name in names {
            context
                .virtual_file_system
                .remove(context.task, &format!("{path}/{name}").as_str())
                .await
                .unwrap();
        }
        context
            .virtual_file_system
            .remove(context.task, &path)
            .await
            .unwrap();
        write_files(&context, &[path]).await;

        let boot = restarted(&context);
        virtual_file_system::hierarchy::create_default_hierarchy(
            boot.virtual_file_system,
            boot.task,
        )
        .await
        .unwrap();
        assert!(initialize_seeded(&boot).await.is_err(), "{path}");
        assert!(
            authentication::user::authenticate_user(&boot, "alice", &password)
                .await
                .is_err(),
            "{path}"
        );
        assert!(
            authentication::user::create_first_user(&boot, "other", &password)
                .await
                .is_err(),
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
        initialize_seeded(&boot).await.unwrap();
        assert!(!exists(&boot, "/users/alice").await, "{path}");
        authentication::user::create_first_user(&boot, "bob", &password)
            .await
            .unwrap();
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
        initialize_seeded(&boot).await.unwrap();
        let password = random_password(&boot).await;
        authentication::user::create_first_user(&boot, "bob", &password)
            .await
            .unwrap();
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
        assert_matches!(
            result,
            Err(Error::FailedToWriteUserFile(
                io_error::Kind::OperationNotPermitted
            ))
        );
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
    let device = CutDevice::new();
    let file_system =
        little_fs::FileSystem::new_format(device, little_fs::Options::new(256)).unwrap();
    let context = mount(file_system, true).await;
    authentication::group::create_group(&context, SUDO_GROUP_NAME, Some(SUDO_GROUP_IDENTIFIER))
        .await
        .unwrap();
    let password = random_password(&context).await;
    let alice = create_account_with_files(&context, &password).await;
    let personal_files = [
        "/data/shared/photo",
        "/configuration/system/owner-service_key",
        "/configuration/system/owner-service_key.new",
    ];
    write_files(&context, &personal_files).await;
    let mut image = vec![0; CutDevice::CAPACITY];
    assert_eq!(
        device.memory.read_sync(&mut image, 0),
        Ok(CutDevice::CAPACITY)
    );

    let remount = async || {
        let disk = little_fs::FileSystem::new(device, little_fs::Options::new(256)).unwrap();
        let boot = mount(disk, false).await;
        initialize_seeded(&boot).await.unwrap();
        boot
    };
    let context = remount().await;
    device.set_limit(usize::MAX);
    recovery::factory_reset(&context).await.unwrap();
    let writes = device.state.lock().unwrap().writes;

    for cut in 0..=writes {
        assert_eq!(device.memory.write_sync(&image, 0), Ok(CutDevice::CAPACITY));
        let context = remount().await;
        device.set_limit(cut);
        let _ = recovery::factory_reset(&context).await;

        device.set_limit(usize::MAX);
        let boot = remount().await;
        if !authentication::has_accounts(&boot).await.unwrap() {
            for path in personal_files.into_iter().chain(["/users/alice"]) {
                assert!(!exists(&boot, path).await, "{path}, write {cut}/{writes}");
            }
        } else {
            assert_eq!(
                boot.users_manager.get_user_identifier("alice"),
                Ok(alice),
                "write {cut}/{writes}"
            );
        }

        // A second run completes the reset.
        recovery::factory_reset(&boot)
            .await
            .unwrap_or_else(|error| panic!("retry after write {cut}/{writes}: {error:?}"));
        assert!(!authentication::has_accounts(&boot).await.unwrap());
        assert!(!exists(&boot, "/users/alice").await);
    }
    // The last disk accepts a new first account.
    let boot = remount().await;
    authentication::user::create_first_user(&boot, "bob", &password)
        .await
        .unwrap();
    eprintln!("Verified {} LittleFS power-cut points", writes + 1);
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
