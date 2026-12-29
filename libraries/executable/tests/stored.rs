//! Start installed programs from the code store, under the policy of released firmware.
#![cfg(all(
    feature = "native-stored-executables",
    not(feature = "native-dev"),
    target_os = "linux",
    target_arch = "x86_64"
))]

use code_store::{Error as StoreError, Layout, Store};
use executable::{
    Error, ExecutableContext, Launch, RootDirectory, Standard, StoredNativeFormat, execute,
    execute_with,
};
use file_system::{AccessFlags, PathOwned, Permissions, Special};
use native_loader::{Error as Loader, Installation, StoredRecord, prefix_size};
use task::{JoinHandle, TaskIdentifier};
use users::{GroupIdentifier, UserIdentifier};
use virtual_file_system::{File, VirtualFileSystem};

testing_support::instantiate_global_allocator!();

#[path = "../../native_loader/tests/common/flash.rs"]
mod flash;
use flash::{BLOCK, Flash, READ, SIZE, build, digest};

const FIRST: usize = 2 * BLOCK;
const STACK: usize = 64 * 1024;
const PROGRAM: &str = "/applications/bundles/example/executables/program";
const OTHER_USER: UserIdentifier = UserIdentifier::new(1001);
/// The exit status of the fixture with the argument `a`.
const STATUS: isize = 97;

struct Host {
    context: &'static ExecutableContext,
    files: &'static VirtualFileSystem,
    task: TaskIdentifier,
}

impl Host {
    async fn new(store: Option<&'static Store<'static>>) -> Self {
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
        // SAFETY: the test starts only its own fixture, on the thread of the store.
        let format = Box::leak(Box::new(unsafe { StoredNativeFormat::new(store, STACK) }));
        let mut context = ExecutableContext::new(tasks, users, files, time);
        context.formats = Box::leak(Box::new([format.registration()]));
        let context = Box::leak(Box::new(context));
        for directory in [
            "/media",
            "/applications",
            "/applications/bundles",
            "/applications/bundles/example",
            "/applications/bundles/example/executables",
            "/applications/bundles/.incoming-1",
            "/applications/bundles/.incoming-1/executables",
        ] {
            files.create_directory(task, &directory).await.unwrap();
        }
        File::write_to_path(files, task, "/console", b"")
            .await
            .unwrap();
        Self {
            context,
            files,
            task,
        }
    }

    async fn write(&self, path: &str, bytes: &[u8]) {
        let (files, task) = (self.files, self.task);
        File::write_to_path(files, task, path, bytes).await.unwrap();
        self.set_mode(path, Permissions::EXECUTABLE).await;
    }

    async fn set_mode(&self, path: &str, mode: Permissions) {
        let changed = self.files.set_permissions(self.task, path, mode).await;
        changed.unwrap();
    }

    async fn standard(&self) -> Standard<'static> {
        let console = async || {
            File::open(self.files, self.task, "/console", AccessFlags::Read.into())
                .await
                .unwrap()
        };
        Standard::new(
            self.context,
            console().await,
            console().await,
            console().await,
        )
    }

    async fn start(&self, path: &str) -> Result<JoinHandle<isize>, Error> {
        let standard = self.standard().await;
        execute(self.context, path, vec!["a".into()], standard, None).await
    }

    async fn error(&self, path: &str) -> Error {
        match self.start(path).await {
            Err(error) => error,
            Ok(_) => panic!("{path} started"),
        }
    }
}

struct Installed {
    store: &'static Store<'static>,
    record: StoredRecord,
    /// The signed ELF file, which the device does not keep.
    file: Vec<u8>,
    /// The first byte of the extent.
    extent: *mut u8,
}

/// Install the fixture in an empty store as the package installer does: link it at zero
/// and relocate it on the way to its extent.
fn installed() -> Installed {
    installed_with(&[])
}

fn installed_with(flags: &[&str]) -> Installed {
    let flash = Flash::new();
    // SAFETY: the extent is inside the mapping.
    let extent = unsafe { flash.write.add(FIRST) };
    let layout = Layout {
        identifier: 1,
        start: 0,
        end: SIZE as u32,
    };
    let store = Box::leak(Box::new(Store::open(flash, layout).unwrap()));
    let file = build(0, &[&["-DXILA_FIXTURE_SDK"][..], flags].concat());
    let mut image = file.clone();
    let (prefix, body) = image.split_at_mut(prefix_size(&file).unwrap());
    let mut installation = Installation::begin(store, file.len() as u32, prefix).unwrap();
    installation.write(body).unwrap();
    let (verified, digest) = installation.verify(digest(&file)).unwrap();
    let generation = verified.activate().unwrap();
    Installed {
        store,
        record: StoredRecord { generation, digest },
        file,
        extent,
    }
}

#[task::test]
async fn starts_an_installed_program_from_the_store() {
    let program = installed();
    let host = Host::new(Some(program.store)).await;
    host.write(PROGRAM, &program.record.encode()).await;

    // Nothing keeps the checked image, so each start hashes all of it. The launch also
    // reads the journal record of 64 bytes three times.
    for _ in 0..2 {
        READ.set(0);
        let running = host.start(PROGRAM).await.unwrap();
        assert_eq!(READ.get(), program.file.len() + 3 * 64);
        assert_eq!(running.join().await, STATUS);
    }

    // The new process holds the image during an update of the package.
    let running = host.start(PROGRAM).await.unwrap();
    let (store, record) = (program.store, program.record);
    store.retire(record.generation, record.digest).unwrap();
    let is_free = || {
        let writer = store.reserve(1).unwrap();
        writer.offset() == FIRST as u32
    };
    assert!(!is_free());
    assert!(matches!(
        host.error(PROGRAM).await,
        Error::StoredProgram(Loader::Store(StoreError::Missing))
    ));
    assert_eq!(running.join().await, STATUS);
    assert!(is_free());
}

#[task::test]
async fn uses_the_stack_size_that_a_program_declares() {
    for (flag, starts) in [
        ("-DXILA_FIXTURE_STACK_SIZE=49152", true),
        ("-DXILA_FIXTURE_STACK_SIZE=65537", false),
    ] {
        let program = installed_with(&[flag]);
        let host = Host::new(Some(program.store)).await;
        host.write(PROGRAM, &program.record.encode()).await;
        if starts {
            assert_eq!(host.start(PROGRAM).await.unwrap().join().await, STATUS);
        } else {
            assert!(matches!(
                host.error(PROGRAM).await,
                Error::Native(Loader::StackTooLarge {
                    declared: 65537,
                    maximum: 65536,
                })
            ));
        }
        // No process holds the image.
        let (store, record) = (program.store, program.record);
        store.retire(record.generation, record.digest).unwrap();
        assert_eq!(store.reserve(1).unwrap().offset(), FIRST as u32);
    }
}

#[task::test]
async fn runs_a_packaged_service_as_its_own_user() {
    let program = installed();
    let host = Host::new(Some(program.store)).await;
    host.write(PROGRAM, &program.record.encode()).await;
    let service = UserIdentifier::SERVICE_MINIMUM;
    let group = GroupIdentifier::new(service.as_u16());
    let context = host.context;
    context
        .users_manager
        .register_service(service, "service.example", "/users/service.example")
        .unwrap();
    let start = async |user, launch: Launch| {
        let launch = launch.with_identity(user, group);
        let standard = host.standard().await;
        execute_with(context, PROGRAM, vec!["a".into()], standard, None, launch).await
    };
    // The service cannot search the root directory, and the second user has no account
    // record. The default root does not stop a program.
    let unregistered = UserIdentifier::new(service.as_u16() + 1);
    for user in [service, unregistered] {
        let program = start(user, Launch::default()).await.unwrap();
        assert_eq!(program.join().await, STATUS);
    }
    // The program must not start outside the directory that confines it.
    let home = RootDirectory {
        path: PathOwned::new("/users/service.example".into()).unwrap(),
        rights: RootDirectory::READ_WRITE,
    };
    let program = start(service, Launch::default().with_root(home))
        .await
        .unwrap();
    assert_eq!(program.join().await, -1);
    assert!(matches!(
        start(OTHER_USER, Launch::default()).await,
        Err(Error::PermissionDenied)
    ));
}

#[task::test]
async fn applies_the_native_policy_to_a_record() {
    let program = installed();
    let host = Host::new(Some(program.store)).await;
    let record = program.record.encode();
    let denied = async |path: &str| matches!(host.error(path).await, Error::PermissionDenied);

    // Root owns these files and no other user can write them.
    for path in [
        "/media/program",
        "/applications/bundles/example/program",
        "/applications/bundles/.incoming-1/executables/program",
    ] {
        host.write(path, &record).await;
        assert!(denied(path).await, "{path}");
    }

    host.write(PROGRAM, &record).await;
    let special = Special::NONE.set_set_user_identifier(true);
    host.set_mode(PROGRAM, Permissions::EXECUTABLE.set_special(special))
        .await;
    assert!(denied(PROGRAM).await);
    host.set_mode(PROGRAM, Permissions::from_octal(0o444).unwrap())
        .await;
    assert!(denied(PROGRAM).await);
    host.set_mode(PROGRAM, Permissions::EXECUTABLE).await;

    // Another user can replace the record through its directory, or write it.
    let directory = "/applications/bundles/example";
    host.set_mode(directory, Permissions::from_octal(0o777).unwrap())
        .await;
    assert!(denied(PROGRAM).await);
    host.set_mode(directory, Permissions::from_octal(0o755).unwrap())
        .await;
    assert_eq!(host.start(PROGRAM).await.unwrap().join().await, STATUS);
    host.files
        .set_ownership(host.task, PROGRAM, Some(OTHER_USER), None)
        .await
        .unwrap();
    assert!(denied(PROGRAM).await);

    // This handler does not add the loader that copies ELF files to RAM.
    let elf = "/applications/bundles/example/executables/elf";
    host.write(elf, &program.file).await;
    assert!(denied(elf).await);
}

#[task::test]
async fn reports_a_damaged_installation() {
    let program = installed();
    let host = Host::new(Some(program.store)).await;
    let good = program.record.encode();

    let long = [&good[..], &[0]].concat();
    let mut version = good;
    version[4] = 2;
    let other_digest = StoredRecord {
        digest: digest(b"another image"),
        ..program.record
    };
    let other_generation = StoredRecord {
        generation: 2,
        ..program.record
    };
    for (bytes, expected) in [
        (&good[..good.len() - 1], Loader::Truncated),
        (&long[..], Loader::Truncated),
        (&version[..], Loader::InvalidHeader),
        (&other_digest.encode(), Loader::Store(StoreError::Digest)),
        (
            &other_generation.encode(),
            Loader::Store(StoreError::Missing),
        ),
    ] {
        host.write(PROGRAM, bytes).await;
        match host.error(PROGRAM).await {
            Error::StoredProgram(error) => assert_eq!(error, expected),
            error => panic!("{error:?}"),
        }
    }

    host.write(PROGRAM, &good).await;
    assert_eq!(host.start(PROGRAM).await.unwrap().join().await, STATUS);
    // SAFETY: the byte is inside the extent, and no process uses the image.
    unsafe { *program.extent.add(program.file.len() / 2) ^= 1 };
    let error = host.error(PROGRAM).await;
    assert!(matches!(
        error,
        Error::StoredProgram(Loader::Store(StoreError::Digest))
    ));
    assert!(error.to_string().contains("Install its package again"));
}

#[task::test]
async fn reports_a_store_that_did_not_open() {
    let host = Host::new(None).await;
    let record = StoredRecord {
        generation: 1,
        digest: digest(b"image"),
    };
    host.write(PROGRAM, &record.encode()).await;
    assert!(matches!(
        host.error(PROGRAM).await,
        Error::Native(Loader::Store(StoreError::Storage))
    ));
}
