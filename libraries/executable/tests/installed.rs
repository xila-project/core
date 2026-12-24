//! Without `native-dev`, only the native programs of installed packages start.
#![cfg(all(
    feature = "native-executables",
    not(feature = "native-dev"),
    target_os = "linux"
))]

use executable::{
    Error, ExecutableContext, ExecutableFormat, FormatHandler, FormatLaunch, FormatRequest,
    Standard, execute,
};
use file_system::{AccessFlags, CreateFlags, Flags, Permissions};
use users::{GroupIdentifier, UserIdentifier};
use virtual_file_system::File;

testing_support::instantiate_global_allocator!();

const OTHER_USER: UserIdentifier = UserIdentifier::new(1001);
const PROGRAM: &str = "/applications/bundles/example/executables/program";

/// Stands in for the native loader. Its error shows that the launch reached it.
struct Reached;
impl FormatHandler for Reached {
    fn launch(&self, _: FormatRequest) -> FormatLaunch<'_> {
        Box::pin(async { Err(io_error::Kind::Unsupported.into()) })
    }
}

#[task::test]
async fn only_the_programs_of_installed_packages_start() {
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let tasks = task::test_manager();
    let users = Box::leak(Box::new(users::Manager::new()));
    let task = tasks.get_current_task_identifier().await;
    let device = file_system::MemoryDevice::<512>::new_static(256 * 1024);
    let root = little_fs::FileSystem::new_format(device, little_fs::Options::new(128)).unwrap();
    let files = Box::leak(Box::new(
        virtual_file_system::initialize(tasks, users, time, root, 1).unwrap(),
    ));
    files
        .users_manager()
        .add_user(OTHER_USER, "other", GroupIdentifier::ROOT, "/users/other")
        .unwrap();
    let mut context = ExecutableContext::new(tasks, users, files, time);
    context.formats = const { &[ExecutableFormat::new(*b"\x7fELF", &Reached)] };
    let context = Box::leak(Box::new(context));

    for directory in [
        "/media",
        "/applications",
        "/applications/bundles",
        "/applications/bundles/example",
        "/applications/bundles/example/executables",
        "/applications/bundles/example/resources",
        "/applications/bundles/.staging",
        "/applications/bundles/.staging/executables",
    ] {
        files.create_directory(task, &directory).await.unwrap();
    }
    let elsewhere = [
        "/media/program",
        "/applications/bundles/program",
        "/applications/bundles/example/resources/program",
        "/applications/bundles/.staging/executables/program",
    ];
    let create = Flags::new(AccessFlags::READ_WRITE, Some(CreateFlags::Create), None);
    for path in elsewhere.into_iter().chain([PROGRAM, "/console"]) {
        let mut file = File::open(files, task, path, create).await.unwrap();
        file.write(b"\x7fELF").await.unwrap();
        file.set_permissions(Permissions::EXECUTABLE).await.unwrap();
        file.close(files).await.unwrap();
    }

    let start = async |path: &str| {
        let console = async || {
            File::open(files, task, "/console", AccessFlags::Read.into())
                .await
                .unwrap()
        };
        let standard = Standard::new(context, console().await, console().await, console().await);
        match execute(context, path, vec![], standard, None).await {
            Err(Error::FileSystem(io_error::Kind::Unsupported)) => true,
            Err(Error::PermissionDenied) => false,
            Err(error) => panic!("{path}: {error}"),
            Ok(_) => unreachable!("the handler starts nothing"),
        }
    };

    assert!(start(PROGRAM).await);
    // Root owns these files and no other user can write them.
    for path in elsewhere {
        assert!(!start(path).await, "{path}");
    }
    assert!(!start("/applications/bundles/../../media/program").await);

    // Another user can replace the program through its directory.
    let directory = "/applications/bundles/example";
    let mode = |mode| Permissions::from_octal(mode).unwrap();
    files
        .set_permissions(task, directory, mode(0o777))
        .await
        .unwrap();
    assert!(!start(PROGRAM).await);
    files
        .set_permissions(task, directory, mode(0o755))
        .await
        .unwrap();
    assert!(start(PROGRAM).await);

    // Another user can write the program.
    files
        .set_ownership(task, PROGRAM, Some(OTHER_USER), None)
        .await
        .unwrap();
    assert!(!start(PROGRAM).await);
}
