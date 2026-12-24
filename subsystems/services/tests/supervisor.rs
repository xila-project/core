//! The supervisor starts the services of `/system/services` by policy.
#![allow(clippy::disallowed_types, reason = "host-only test uses std atomics")]

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use executable::{ExecutableContext, ExecutableTrait, MainFuture, Standard, mount_executables};
use file_system::{AccessFlags, CreateFlags, Flags, Path, Permissions};
use services::{MAXIMUM_BACK_OFF, MAXIMUM_RESTARTS, MAXIMUM_SERVICES, Service};
use task::{TaskIdentifier, signal::Signal};
use users::{GroupIdentifier, UserIdentifier};
use virtual_file_system::{File, VirtualFileSystem};

testing_support::instantiate_global_allocator!();

/// The back-off unit. A failing service runs for less than `STABLE_RUN_TIME`
/// units (1.2 seconds) even on a slow machine, so its restarts are counted.
const UNIT: Duration = Duration::from_millis(20);

static FAILING_RUNS: AtomicUsize = AtomicUsize::new(0);
static SUCCEEDING_RUNS: AtomicUsize = AtomicUsize::new(0);
static REFUSED_RUNS: AtomicUsize = AtomicUsize::new(0);
static FOREIGN_RUNS: AtomicUsize = AtomicUsize::new(0);
static LIMITED_RUNS: AtomicUsize = AtomicUsize::new(0);
static LINKED_RUNS: AtomicUsize = AtomicUsize::new(0);
static CRASHING_RUNS: AtomicUsize = AtomicUsize::new(0);
static ENDING_RUNS: AtomicUsize = AtomicUsize::new(0);
static WAITING_RUNS: AtomicUsize = AtomicUsize::new(0);
static WAITING_ENDED: AtomicBool = AtomicBool::new(false);
static SUPERVISOR: Mutex<Option<(&task::Manager, TaskIdentifier)>> = Mutex::new(None);

/// The messages about the services that did not start.
static FAILED_STARTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The warnings that the console replaces the log.
#[cfg(feature = "log_output")]
static REPLACED_LOGS: AtomicUsize = AtomicUsize::new(0);

/// Records the failed starts. Sends a termination to the supervisor when
/// `/vanished` did not start.
struct Recorder;
impl log::LoggerTrait for Recorder {
    fn enabled(&self, _: log::Level) -> bool {
        true
    }
    fn write(&self, arguments: core::fmt::Arguments) {
        let message = arguments.to_string();
        #[cfg(feature = "log_output")]
        if message.contains("the console replaces the log") {
            REPLACED_LOGS.fetch_add(1, Ordering::Relaxed);
        }
        if message.contains(" did not start") {
            FAILED_STARTS.lock().unwrap().push(message.clone());
        }
        if message.contains("/vanished did not start")
            && let Some((manager, task)) = SUPERVISOR.lock().unwrap().take()
        {
            manager.send_signal(task, Signal::Hangup).unwrap();
            manager.send_signal(task, Signal::Termination).unwrap();
        }
    }
}

/// An executable that counts its runs and ends with `$status`.
macro_rules! counted {
    ($name:ident, $runs:ident, $status:expr) => {
        struct $name;
        impl ExecutableTrait for $name {
            fn main(_: Standard<'static>, _: Vec<String>) -> MainFuture {
                Box::pin(async move {
                    $runs.fetch_add(1, Ordering::Relaxed);
                    $status
                })
            }
        }
    };
}

counted!(
    Failing,
    FAILING_RUNS,
    Err(core::num::NonZeroUsize::new(1).unwrap())
);
counted!(Succeeding, SUCCEEDING_RUNS, Ok(()));
counted!(Refused, REFUSED_RUNS, Ok(()));
counted!(Foreign, FOREIGN_RUNS, Ok(()));
counted!(Limited, LIMITED_RUNS, Ok(()));
counted!(Linked, LINKED_RUNS, Ok(()));
counted!(
    Crashing,
    CRASHING_RUNS,
    Err(core::num::NonZeroUsize::new(1).unwrap())
);
counted!(Ending, ENDING_RUNS, Ok(()));

/// A monotonic clock, in milliseconds, that only the test advances.
struct TestClock(AtomicU64);
impl time::MonotonicClock for TestClock {
    fn now(&self) -> Duration {
        Duration::from_millis(self.0.load(Ordering::Acquire))
    }
}

/// What each run of [`Identify`] saw: its user, whether it is a network client,
/// and whether it has the mark of a granted identity.
static IDENTITIES: Mutex<Vec<(UserIdentifier, bool, bool)>> = Mutex::new(Vec::new());

/// A device that each user can open, such as the HTTP client.
const NETWORK_DEVICE: &str = "/devices/network/open_client";

/// Checks the files that it can reach, then records its identity.
struct Identify;
impl ExecutableTrait for Identify {
    fn main(standard: Standard<'static>, _: Vec<String>) -> MainFuture {
        Box::pin(async move {
            let context = standard.context;
            let (manager, vfs) = (context.task_manager, context.virtual_file_system);
            let task = manager.get_current_task_identifier().await;
            let user = manager.get_user(task).unwrap();
            let create = Flags::new(AccessFlags::Write, Some(CreateFlags::Create), None);
            let home = context.users_manager.get_user_home(user).unwrap();
            let data = format!("{home}/data");
            let mut file = File::open(vfs, task, data.as_str(), create).await.unwrap();
            file.write(b"1").await.unwrap();
            file.close(vfs).await.unwrap();
            assert_eq!(vfs.get_statistics(&data.as_str()).await.unwrap().user, user);
            for path in ["/system/services/new.json", "/users/new", "/users/root/new"] {
                let denied = File::open(vfs, task, path, create).await;
                assert_eq!(denied.err(), Some(io_error::Kind::PermissionDenied));
            }

            let clients = GroupIdentifier::NETWORK_CLIENTS;
            let client = context.users_manager.is_in_group(user, clients);
            match File::open(vfs, task, NETWORK_DEVICE, AccessFlags::Read.into()).await {
                Ok(device) if client => device.close(vfs).await.unwrap(),
                Err(io_error::Kind::PermissionDenied) if !client => {}
                result => panic!("client {client}: {:?}", result.err()),
            }
            let granted = manager.is_identity_granted(task).unwrap();
            IDENTITIES.lock().unwrap().push((user, client, granted));
            Ok(())
        })
    }
}

/// Runs until it is asked to terminate.
struct Waiting;
impl ExecutableTrait for Waiting {
    fn main(standard: Standard<'static>, _: Vec<String>) -> MainFuture {
        Box::pin(async move {
            WAITING_RUNS.fetch_add(1, Ordering::Relaxed);
            let manager = standard.context.task_manager;
            let task = manager.get_current_task_identifier().await;
            while !lifecycle::tasks::termination_requested(manager, task).await {
                task::Manager::sleep(Duration::from_millis(2)).await;
            }
            WAITING_ENDED.store(true, Ordering::Release);
            Ok(())
        })
    }
}

async fn environment() -> (
    &'static ExecutableContext,
    &'static VirtualFileSystem,
    TaskIdentifier,
) {
    environment_with_clock(&time::EmbassyClock).await
}

async fn environment_with_clock(
    clock: &'static dyn time::MonotonicClock,
) -> (
    &'static ExecutableContext,
    &'static VirtualFileSystem,
    TaskIdentifier,
) {
    // The tests of one process share the logger.
    if !log::is_initialized() {
        log::initialize(&Recorder).unwrap();
    }
    let time = Box::leak(Box::new(
        time::Manager::with_monotonic_clock(&testing_support::TimeDevice, clock).unwrap(),
    ));
    let tasks = task::test_manager();
    let users = Box::leak(Box::new(users::Manager::new()));
    let task = tasks.get_current_task_identifier().await;
    let device = file_system::MemoryDevice::<512>::new_static(128 * 1024);
    let file_system =
        little_fs::FileSystem::new_format(device, little_fs::Options::new(64)).unwrap();
    let vfs = Box::leak(Box::new(
        virtual_file_system::initialize(tasks, users, time, file_system, 1).unwrap(),
    ));
    virtual_file_system::hierarchy::create_default_hierarchy(vfs, task)
        .await
        .unwrap();
    for path in [
        services::STANDARD_INPUT,
        services::STANDARD_OUTPUT,
        services::STANDARD_ERROR,
        NETWORK_DEVICE,
    ] {
        vfs.mount_character_device(task, path, drivers_core::NullDevice)
            .await
            .unwrap();
    }
    let context: &'static ExecutableContext =
        Box::leak(Box::new(ExecutableContext::new(tasks, users, vfs, time)));
    mount_executables!(
        context,
        vfs,
        task,
        &[
            (&"/system/executables/failing", Failing),
            (&"/system/executables/succeeding", Succeeding),
            (&"/system/executables/waiting", Waiting),
            (&"/system/executables/refused", Refused),
            (&"/system/executables/limited", Limited),
            (&"/system/executables/identify", Identify),
        ]
    )
    .await
    .unwrap();
    (context, vfs, task)
}

/// Write each `(name, contents)` file in `/system/services`.
async fn write(vfs: &VirtualFileSystem, task: TaskIdentifier, files: &[(&str, &str)]) {
    let create = Flags::new(
        AccessFlags::Write,
        Some(CreateFlags::Create | CreateFlags::Truncate),
        None,
    );
    for (name, contents) in files {
        let path = format!("/system/services/{name}");
        let mut file = File::open(vfs, task, path.as_str(), create).await.unwrap();
        file.write(contents.as_bytes()).await.unwrap();
        file.close(vfs).await.unwrap();
    }
}

/// Run the supervisor in a child task of `task` until it returns.
async fn supervise(context: &'static ExecutableContext, task: TaskIdentifier, unit: Duration) {
    let (supervisor, _) = context
        .task_manager
        .spawn(task, "Services", None, async move |task| {
            *SUPERVISOR.lock().unwrap() = Some((context.task_manager, task));
            services::run(context, task, unit).await
        })
        .await
        .unwrap();
    supervisor.join().await;
}

#[task::test]
async fn services_start_at_boot_and_restart_by_policy() {
    let (context, vfs, task) = environment().await;
    // A program in a directory that other users may write.
    vfs.create_directory(task, &"/open").await.unwrap();
    vfs.set_permissions(task, "/open", Permissions::from_octal(0o777).unwrap())
        .await
        .unwrap();
    // And a program that another user owns.
    let foreign = "/system/executables/foreign";
    mount_executables!(
        context,
        vfs,
        task,
        &[(&"/open/refused", Refused), (&foreign, Foreign)]
    )
    .await
    .unwrap();
    let other_user = users::UserIdentifier::new(1001);
    vfs.set_ownership(task, foreign, Some(other_user), None)
        .await
        .unwrap();
    // The service user may execute it, so only the owner can refuse it.
    let statistics = vfs.get_statistics(&foreign).await.unwrap();
    let others = statistics.permissions.get_others();
    assert!(others.contains(file_system::Permission::Execute));
    write(
        vfs,
        task,
        &[
            (
                "failing.json",
                r#"{"executable":"/system/executables/failing"}"#,
            ),
            (
                "succeeding.json",
                r#"{"executable":"/system/executables/succeeding"}"#,
            ),
            // Ignored: other users may write the file.
            (
                "writable.json",
                r#"{"executable":"/system/executables/succeeding"}"#,
            ),
            // Ignored: not a service file.
            ("notes.txt", "{}"),
            // Not started: other users may write the program.
            (
                "writable_program.json",
                r#"{"executable":"/system/executables/refused"}"#,
            ),
            // Not started: other users may replace the program.
            (
                "writable_directory.json",
                r#"{"executable":"/open/refused"}"#,
            ),
            // Not started: another user owns the program.
            (
                "foreign.json",
                r#"{"executable":"/system/executables/foreign"}"#,
            ),
            // Not started: the program does not exist. The failed starts
            // count toward the limit, so the supervisor still returns.
            (
                "missing.json",
                r#"{"executable":"/system/executables/missing"}"#,
            ),
        ],
    )
    .await;
    for (path, mode) in [
        ("/system/services/writable.json", 0o666),
        ("/system/executables/refused", 0o757),
    ] {
        vfs.set_permissions(task, path, Permissions::from_octal(mode).unwrap())
            .await
            .unwrap();
    }

    supervise(context, task, UNIT).await;

    // The failing service starts one time and is restarted a bounded number of
    // times; the succeeding one starts one time.
    assert_eq!(
        FAILING_RUNS.load(Ordering::Relaxed),
        1 + usize::from(MAXIMUM_RESTARTS)
    );
    assert_eq!(SUCCEEDING_RUNS.load(Ordering::Relaxed), 1);
    assert_eq!(FOREIGN_RUNS.load(Ordering::Relaxed), 0);
    assert_eq!(REFUSED_RUNS.load(Ordering::Relaxed), 0);
    // The message gives the reason of the refusal.
    let refusal = format!(
        "{foreign} did not start: {}",
        executable::Error::PermissionDenied
    );
    let failed_starts = FAILED_STARTS.lock().unwrap();
    assert!(
        failed_starts
            .iter()
            .any(|message| message.contains(&refusal)),
        "{failed_starts:?}"
    );
}

#[task::test]
async fn at_most_eight_services_are_read() {
    let (context, vfs, task) = environment().await;
    let names: Vec<String> = (0..=MAXIMUM_SERVICES)
        .map(|index| format!("limited_{index}.json"))
        .collect();
    let contents = r#"{"executable":"/system/executables/limited","restart":"never"}"#;
    let files: Vec<(&str, &str)> = names.iter().map(|name| (&**name, contents)).collect();
    write(vfs, task, &files).await;
    supervise(context, task, UNIT).await;
    assert_eq!(LIMITED_RUNS.load(Ordering::Relaxed), MAXIMUM_SERVICES);
}

#[task::test]
async fn a_termination_stops_the_services_without_a_restart() {
    let (context, vfs, task) = environment().await;
    let waiting = r#"{"executable":"/system/executables/waiting","restart":"always"}"#;
    write(vfs, task, &[("waiting.json", waiting)]).await;
    let manager = context.task_manager;
    let (parent, parent_identifier) = manager
        .spawn(task, "Parent", None, async move |parent| {
            services::start(context, parent).await.unwrap().join().await
        })
        .await
        .unwrap();
    while WAITING_RUNS.load(Ordering::Relaxed) == 0 {
        task::Manager::sleep(Duration::from_millis(2)).await;
    }

    // The shutdown pipeline stops every descendant of the parent.
    let start = Instant::now();
    lifecycle::tasks::stop(
        manager,
        parent_identifier,
        &[],
        move || start.elapsed(),
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    parent.join().await;
    assert!(WAITING_ENDED.load(Ordering::Acquire));
    assert_eq!(WAITING_RUNS.load(Ordering::Relaxed), 1);
}

#[task::test]
async fn a_service_file_is_read_with_its_checks() {
    let (_, vfs, task) = environment().await;
    let large = format!(
        r#"{{"executable":"/a","arguments":["{}"]}}"#,
        "x".repeat(services::MAXIMUM_FILE_SIZE)
    );
    write(vfs, task, &[("large.json", &large), ("invalid.json", "{")]).await;
    for (path, error) in [
        ("/system/services/large.json", io_error::Kind::FileTooLarge),
        ("/system/services/invalid.json", io_error::Kind::InvalidData),
    ] {
        assert_eq!(Service::read(vfs, task, path.as_ref()).await, Err(error));
    }
}

#[task::test]
async fn a_stop_during_a_start_ends_the_back_off() {
    let (context, vfs, task) = environment().await;
    let vanished = r#"{"executable":"/vanished"}"#;
    write(vfs, task, &[("vanished.json", vanished)]).await;
    let start = Instant::now();
    supervise(context, task, Duration::from_secs(10)).await;
    assert!(start.elapsed() < Duration::from_secs(5)); // Not the back-off of 10 seconds.
}

#[task::test]
async fn a_symbolic_link_in_the_program_path_is_refused() {
    let (context, vfs, task) = environment().await;
    let program = "/system/executables/linked";
    mount_executables!(context, vfs, task, &[(&program, Linked)])
        .await
        .unwrap();
    for (target, link) in [
        (program, "/system/program"),
        ("/system/executables", "/system/directory"),
    ] {
        vfs.create_symlink(task, Path::from_str(target), Path::from_str(link))
            .await
            .unwrap();
    }
    write(
        vfs,
        task,
        &[
            // Started: the reference run.
            (
                "direct.json",
                r#"{"executable":"/system/executables/linked","restart":"never"}"#,
            ),
            // Not started: the program is a symbolic link.
            (
                "program.json",
                r#"{"executable":"/system/program","restart":"never"}"#,
            ),
            // Not started: a directory of the path is a symbolic link.
            (
                "directory.json",
                r#"{"executable":"/system/directory/linked","restart":"never"}"#,
            ),
        ],
    )
    .await;
    supervise(context, task, UNIT).await;
    assert_eq!(LINKED_RUNS.load(Ordering::Relaxed), 1);
}

/// Wait until `runs` reaches `expected`, then let the supervisor see the end of
/// that run. Fail after two seconds.
async fn wait_for_runs(runs: &AtomicUsize, expected: usize) {
    let start = Instant::now();
    while runs.load(Ordering::Relaxed) < expected {
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "no run {expected}"
        );
        task::Manager::sleep(Duration::from_millis(1)).await;
    }
    task::Manager::sleep(Duration::from_millis(5)).await;
}

#[task::test]
async fn an_always_service_restarts_without_a_limit_at_most_each_back_off() {
    static CLOCK: TestClock = TestClock(AtomicU64::new(0));
    let (context, vfs, task) = environment_with_clock(&CLOCK).await;
    let program = "/system/executables/crashing";
    mount_executables!(context, vfs, task, &[(&program, Crashing)])
        .await
        .unwrap();
    let crashing = r#"{"executable":"/system/executables/crashing","restart":"always"}"#;
    write(vfs, task, &[("crashing.json", crashing)]).await;
    let manager = context.task_manager;
    // One millisecond of the test clock is one time unit.
    let (supervisor, identifier) = manager
        .spawn(task, "Services", None, async move |task| {
            services::run(context, task, Duration::from_millis(1)).await
        })
        .await
        .unwrap();

    let advance = |units: u32| CLOCK.0.fetch_add(units.into(), Ordering::Release);
    // Enough restarts to reach the largest back-off.
    let runs = 12;
    assert!(runs > usize::from(MAXIMUM_RESTARTS) + 1);
    for run in 1..runs {
        wait_for_runs(&CRASHING_RUNS, run).await;
        advance(MAXIMUM_BACK_OFF);
    }
    wait_for_runs(&CRASHING_RUNS, runs).await;

    // The supervisor sleeps for the back-off, then reads the clock again.
    advance(MAXIMUM_BACK_OFF - 1);
    let back_off = Duration::from_millis(u64::from(MAXIMUM_BACK_OFF));
    task::Manager::sleep(back_off + Duration::from_millis(50)).await;
    assert_eq!(CRASHING_RUNS.load(Ordering::Relaxed), runs);
    advance(1);
    wait_for_runs(&CRASHING_RUNS, runs + 1).await;

    manager
        .send_signal(identifier, Signal::Termination)
        .unwrap();
    supervisor.join().await;
}

#[task::test]
async fn a_stop_during_a_back_off_ends_the_supervisor() {
    let (context, vfs, task) = environment().await;
    let program = "/system/executables/ending";
    mount_executables!(context, vfs, task, &[(&program, Ending)])
        .await
        .unwrap();
    let ending = r#"{"executable":"/system/executables/ending","restart":"always"}"#;
    write(vfs, task, &[("ending.json", ending)]).await;
    let manager = context.task_manager;
    let (supervisor, identifier) = manager
        .spawn(task, "Services", None, async move |task| {
            services::run(context, task, Duration::from_secs(100)).await
        })
        .await
        .unwrap();
    wait_for_runs(&ENDING_RUNS, 1).await;

    let start = Instant::now();
    manager
        .send_signal(identifier, Signal::Termination)
        .unwrap();
    supervisor.join().await;
    assert!(start.elapsed() < Duration::from_secs(5)); // Not the back-off of 100 seconds.
    assert_eq!(ENDING_RUNS.load(Ordering::Relaxed), 1);
}

#[task::test]
async fn a_package_keeps_its_user_while_its_home_exists() {
    let (context, vfs, task) = environment().await;
    let service = r#"{"executable":"/system/executables/identify"}"#;
    let client = r#"{"executable":"/system/executables/identify","network":["connect"]}"#;
    write(vfs, task, &[("dev.example.a.one.json", client)]).await;
    supervise(context, task, UNIT).await;

    // At the next start, a new package gets another user. A home that root made
    // for something else gives no user.
    vfs.create_directory(task, &"/users/service.taken")
        .await
        .unwrap();
    let others = [
        ("dev.example.a.two.json", service),
        ("dev.example.b.one.json", service),
        ("taken.json", service),
    ];
    write(vfs, task, &others).await;
    supervise(context, task, UNIT).await;

    let mut seen = std::mem::take(&mut *IDENTITIES.lock().unwrap());
    seen.sort();
    let user = UserIdentifier::SERVICE_MINIMUM;
    let package = (user, true, false);
    assert_eq!(seen, [package, package, package, (user + 1, false, false)]);

    // A person keeps the network devices.
    let (person, group) = (UserIdentifier::new(1000), GroupIdentifier::new(1000));
    let users = context.users_manager;
    users.add_group(group, "person", &[]).unwrap();
    users
        .add_user(person, "person", group, "/users/person")
        .unwrap();
    context.task_manager.set_user(task, person).unwrap();
    let device = File::open(vfs, task, NETWORK_DEVICE, AccessFlags::Read.into())
        .await
        .unwrap();
    device.close(vfs).await.unwrap();
}

#[cfg(feature = "log_output")]
mod log_output {
    use super::*;
    use device::log::{LOG_PATH, SET_SOURCE};
    use file_system::{
        ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
        MountOperations, Size, ready,
    };
    use io_error::Kind;

    /// Writes one line on its output and one on its error output.
    struct Speaking;
    impl ExecutableTrait for Speaking {
        fn main(mut standard: Standard<'static>, _: Vec<String>) -> MainFuture {
            Box::pin(async move {
                standard.out().write(b"output\n").await.unwrap();
                standard.error().write(b"error\n").await.unwrap();
                Ok(())
            })
        }
    }

    /// Keeps the text that it gets. `refusal` is the answer to `SET_SOURCE`.
    struct Collector {
        text: &'static Mutex<String>,
        refusal: Option<Kind>,
    }
    impl DirectBaseOperations for Collector {
        fn read(
            &self,
            _: &mut core::task::Context<'_>,
            _: &mut [u8],
            _: Size,
        ) -> core::task::Poll<io_error::Result<usize>> {
            ready(|| Ok(0))
        }
        fn write(
            &self,
            _: &mut core::task::Context<'_>,
            buffer: &[u8],
            _: Size,
        ) -> core::task::Poll<io_error::Result<usize>> {
            *self.text.lock().unwrap() += core::str::from_utf8(buffer).unwrap();
            ready(|| Ok(buffer.len()))
        }
        fn control(
            &self,
            _: &mut core::task::Context<'_>,
            command: ControlCommandIdentifier,
            input: &shared::AnyByLayout,
            _: &mut shared::AnyByLayout,
        ) -> core::task::Poll<io_error::Result<()>> {
            ready(|| {
                assert!(command == SET_SOURCE::IDENTIFIER);
                if let Some(refusal) = self.refusal {
                    return Err(refusal);
                }
                let source = core::str::from_utf8(SET_SOURCE::cast_input(input)?).unwrap();
                *self.text.lock().unwrap() += &format!("[{}]", source.trim_end_matches('\0'));
                Ok(())
            })
        }
    }
    impl MountOperations for Collector {}
    impl DirectCharacterDevice for Collector {}

    #[task::test]
    async fn the_messages_go_to_the_log_if_it_has_a_write_side() {
        static CONSOLE: Mutex<String> = Mutex::new(String::new());
        static LOG: Mutex<String> = Mutex::new(String::new());
        let (context, vfs, task) = environment().await;
        let program = "/system/executables/speaking";
        mount_executables!(context, vfs, task, &[(&program, Speaking)])
            .await
            .unwrap();
        let service = r#"{"executable":"/system/executables/speaking"}"#;
        write(vfs, task, &[("dev.example.a.one.json", service)]).await;
        for path in [services::STANDARD_OUTPUT, services::STANDARD_ERROR] {
            let console = Collector {
                text: &CONSOLE,
                refusal: None,
            };
            vfs.remove(task, path).await.unwrap();
            vfs.mount_character_device(task, path, console)
                .await
                .unwrap();
        }

        let messages = "output\nerror\n";
        let from_source = format!("{0}{0}{messages}", "[service.dev.example.a]");
        for (refusal, in_console, in_log, warnings) in [
            (Some(Kind::Unsupported), messages, "", 0),
            (Some(Kind::ResourceBusy), messages, "", 1),
            (None, "", from_source.as_str(), 0),
        ] {
            let log = Collector {
                text: &LOG,
                refusal,
            };
            vfs.mount_character_device(task, LOG_PATH, log)
                .await
                .unwrap();
            supervise(context, task, UNIT).await;
            vfs.remove(task, LOG_PATH).await.unwrap();
            assert_eq!(std::mem::take(&mut *CONSOLE.lock().unwrap()), in_console);
            assert_eq!(std::mem::take(&mut *LOG.lock().unwrap()), in_log);
            assert_eq!(REPLACED_LOGS.swap(0, Ordering::Relaxed), warnings);
        }
    }
}
