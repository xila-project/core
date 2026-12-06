#![cfg(target_os = "linux")]
use authentication::{
    Context, Error,
    recovery::{self, Choice},
    seed::{SEED_PENDING_CONTENT, SEED_PENDING_PATH, initialize_seeded},
};
use core::{
    task::{Context as PollContext, Poll},
    time::Duration,
};
use file_system::{DirectBaseOperations, DirectCharacterDevice, MountOperations, Size};
use std::sync::Mutex;
use users::{GroupIdentifier, UserIdentifier, names::SUDO_GROUP_NAME};
use virtual_file_system::{File, ItemStatic};
testing_support::instantiate_global_allocator!();

const PASSWORD: &str = "a long recovery test password";

/// Console input that returns its bytes once, then waits for ever.
struct ScriptedInput(Mutex<&'static [u8]>);

impl DirectBaseOperations for ScriptedInput {
    fn read(
        &self,
        _: &mut PollContext<'_>,
        buffer: &mut [u8],
        _: Size,
    ) -> Poll<io_error::Result<usize>> {
        let mut remaining = self.0.lock().unwrap();
        if remaining.is_empty() || buffer.is_empty() {
            // Nothing wakes this read: only the boot window can end it.
            return Poll::Pending;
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
    for (path, device) in [
        (
            "/devices/random/source",
            ItemStatic::CharacterDevice(&testing_support::RandomDevice),
        ),
        (
            "/devices/compute/hasher",
            ItemStatic::CharacterDevice(&drivers_core::HashDevice),
        ),
    ] {
        vfs.mount_static(task, &path, device).await.unwrap();
    }
    let context = Context {
        virtual_file_system: vfs,
        task_manager,
        users_manager,
        task,
    };
    File::write_to_path(vfs, task, SEED_PENDING_PATH, SEED_PENDING_CONTENT)
        .await
        .unwrap();
    initialize_seeded(&context).await.unwrap();
    context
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
    let alice = authentication::user::create_first_user(context, "alice", PASSWORD)
        .await
        .unwrap();
    context
        .task_manager
        .set_user(context.task, alice)
        .await
        .unwrap();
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
        .await
        .unwrap();
    alice
}

#[task::test]
async fn resetting_the_accounts_keeps_the_user_files() {
    let context = fixture().await;
    let alice = create_first_account_with_files(&context).await;

    assert_eq!(recovery::reset_accounts(&context).await.unwrap(), 1);

    let context = restarted(&context);
    initialize_seeded(&context).await.unwrap();
    assert!(!authentication::has_accounts(&context).await.unwrap());
    assert!(exists(&context, "/users/alice/notes/list").await);

    // The same name gets its private group, its identifier and its files back.
    let again = authentication::user::create_first_user(&context, "alice", PASSWORD)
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
        authentication::user::authenticate_user(&context, "alice", PASSWORD)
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
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/users/root/history",
        b"secret",
    )
    .await
    .unwrap();
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        recovery::WIFI_CONFIGURATION_PATH,
        b"network password",
    )
    .await
    .unwrap();
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/configuration/system/time_zone",
        b"Europe/Paris",
    )
    .await
    .unwrap();

    recovery::factory_reset(&context).await.unwrap();
    // A second run finds nothing left and succeeds.
    recovery::factory_reset(&context).await.unwrap();

    assert!(!exists(&context, "/users/alice").await);
    assert!(exists(&context, "/users/root").await);
    assert!(!exists(&context, "/users/root/history").await);
    assert!(!exists(&context, recovery::WIFI_CONFIGURATION_PATH).await);
    assert!(!exists(&context, "/system/accounts/groups/people").await);
    assert!(exists(&context, "/configuration/system/time_zone").await);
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
    authentication::user::create_first_user(&context, "bob", PASSWORD)
        .await
        .unwrap();
}

#[task::test]
async fn only_root_can_reset() {
    let context = fixture().await;
    let alice = create_first_account_with_files(&context).await;
    context
        .task_manager
        .set_user(context.task, alice)
        .await
        .unwrap();
    let accounts = recovery::reset_accounts(&context).await;
    let factory = recovery::factory_reset(&context).await;
    context
        .task_manager
        .set_user(context.task, UserIdentifier::ROOT)
        .await
        .unwrap();
    for result in [accounts.map(|_| ()), factory] {
        assert!(matches!(
            result,
            Err(Error::FailedToWriteUserFile(
                io_error::Kind::PermissionDenied
            ))
        ));
    }
    assert!(authentication::has_accounts(&context).await.unwrap());
}

async fn mount_console(context: &Context<'_>, input: &'static [u8]) -> &'static RecordedOutput {
    let input = Box::leak(Box::new(ScriptedInput(Mutex::new(input))));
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
