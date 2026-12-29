#![no_main]

use std::sync::OnceLock;

use file_system::{
    AccessFlags, Attributes, BaseOperations, Context, CreateFlags, DirectSynchronousOperations,
    FileSystemOperations, Flags, MemoryDevice, Path, SynchronousOperations,
};
use libfuzzer_sys::fuzz_target;
use task::TaskIdentifier;
use virtual_file_system::VirtualFileSystem;

testing_support::instantiate_global_allocator!();

/// The directory that confines every guest operation of the harness.
const ROOT: &str = "/sandbox";
/// A file outside the confinement root and its content.
const SECRET: &str = "/secret/key";
const SECRET_CONTENT: &[u8] = b"secret-marker";
/// Operations per input.
const MAXIMUM_OPERATIONS: usize = 16;
/// Block size and size of the LittleFS device of the harness.
const BLOCK_SIZE: u32 = 512;
const DEVICE_SIZE: usize = 64 * BLOCK_SIZE as usize;
const OPTIONS: little_fs::Options = little_fs::Options::new(256);

struct Managers {
    task: &'static task::Manager,
    users: &'static users::Manager,
    time: &'static time::Manager<'static>,
    executor: task::SpawnerIdentifier,
    device: &'static MemoryDevice<BLOCK_SIZE>,
    /// The device image with the sandbox and the secret file, before any input.
    image: Vec<u8>,
}

/// Format the device and create the sandbox, a file in it, and the secret
/// file outside it. Return the device image.
fn create_image(device: &'static MemoryDevice<BLOCK_SIZE>) -> Vec<u8> {
    little_fs::FileSystem::format(device, OPTIONS).unwrap();
    {
        let file_system = little_fs::FileSystem::new(device, OPTIONS).unwrap();
        for directory in ["/sandbox", "/sandbox/directory", "/secret"] {
            file_system
                .create_directory(Path::new(directory), &Attributes::new())
                .unwrap();
        }
        for (path, content) in [
            (SECRET, SECRET_CONTENT),
            ("/sandbox/file", b"sandbox".as_slice()),
        ] {
            let path = Path::new(path);
            file_system.create_file(path, &Attributes::new()).unwrap();
            let mut context = Context::new_empty();
            file_system
                .lookup_file(&mut context, path, AccessFlags::Write.into())
                .unwrap();
            SynchronousOperations::write_sync(&file_system, &mut context, content, 0).unwrap();
            BaseOperations::close(&file_system, &mut context).unwrap();
        }
    }
    let mut image = vec![0; DEVICE_SIZE];
    DirectSynchronousOperations::read_sync(device, &mut image, 0).unwrap();
    image
}

fn managers() -> &'static Managers {
    static MANAGERS: OnceLock<Managers> = OnceLock::new();
    MANAGERS.get_or_init(|| {
        let manager: &'static task::Manager = Box::leak(Box::new(task::Manager::new()));
        let executor = task::block_on(task::test_executor::new_thread_executor(manager));
        // The first task becomes the root task. It stays alive, so that every
        // input runs in a child task with root credentials.
        manager
            .spawn_on_executor(
                task::Manager::ROOT_TASK_IDENTIFIER,
                "root",
                executor,
                async |_| core::future::pending::<()>().await,
            )
            .unwrap();
        let device = MemoryDevice::new_static(DEVICE_SIZE);
        Managers {
            device,
            image: create_image(device),
            task: manager,
            users: Box::leak(Box::new(users::Manager::new())),
            time: Box::leak(Box::new(
                time::Manager::new(&testing_support::TimeDevice).unwrap(),
            )),
            executor,
        }
    })
}

async fn read_file(
    file: virtual_file_system::File<'_>,
    file_system: &VirtualFileSystem,
) -> Vec<u8> {
    let mut file = file;
    let mut content = Vec::new();
    let _ = file.read_to_end(&mut content, 64).await;
    let _ = file.close(file_system).await;
    content
}

// Path resolution of the virtual file system on guest-supplied paths, through
// the confined `*_beneath` operations that the Wasm host uses for WASI
// `path_open` and the other path calls. Each input mounts a new LittleFS
// image with a sandbox directory and a secret file outside it as the root of
// a new virtual file system, then runs a sequence
// of operations. Each operation is one selector byte and two paths that end
// with a NUL byte. No operation may read, change or remove the secret file:
// that would be a confinement escape.
fuzz_target!(|data: &[u8]| {
    let managers = managers();
    let data = data.to_vec();
    let (handle, _) = managers
        .task
        .spawn_on_executor(
            task::Manager::ROOT_TASK_IDENTIFIER,
            "input",
            managers.executor,
            async move |task| run(managers, task, &data).await,
        )
        .unwrap();
    task::block_on(handle.join());
});

async fn run(managers: &'static Managers, task: TaskIdentifier, data: &[u8]) {
    {
        DirectSynchronousOperations::write_sync(managers.device, &managers.image, 0).unwrap();
        let file_system = virtual_file_system::initialize(
            managers.task,
            managers.users,
            managers.time,
            little_fs::FileSystem::new(managers.device, OPTIONS).unwrap(),
            1,
        )
        .unwrap();
        let root = Path::new(ROOT);

        let mut input = data;
        for _ in 0..MAXIMUM_OPERATIONS {
            let Some((&selector, rest)) = input.split_first() else {
                break;
            };
            let mut parts = rest.splitn(3, |&byte| byte == 0);
            let first = parts.next().unwrap_or_default();
            let second = parts.next().unwrap_or_default();
            input = parts.next().unwrap_or_default();
            let (Ok(first), Ok(second)) =
                (core::str::from_utf8(first), core::str::from_utf8(second))
            else {
                continue;
            };
            let (first, second) = (Path::new(first), Path::new(second));
            match selector % 8 {
                0 => {
                    let _ = file_system
                        .create_symlink_beneath(task, first, second, root)
                        .await;
                }
                1 | 2 => {
                    let flags = Flags::new(AccessFlags::Read, None, None);
                    let follow = selector & 8 == 0;
                    if let Ok(file) = file_system
                        .open_beneath_with_lookup(&first, flags, task, root, follow)
                        .await
                    {
                        let content = read_file(file, &file_system).await;
                        assert_ne!(content, SECRET_CONTENT, "{first:?} escaped the root");
                    }
                }
                3 => {
                    let _ = file_system
                        .create_directory_beneath(task, &first, root)
                        .await;
                }
                4 => {
                    let _ = file_system
                        .rename_beneath(task, &first, &second, root, root)
                        .await;
                }
                5 => {
                    let _ = file_system.remove_beneath(task, first, root).await;
                }
                6 => {
                    let mut buffer = [0; 256];
                    let _ = file_system
                        .read_symlink_beneath(task, first, &mut buffer, root)
                        .await;
                    let _ = file_system
                        .get_statistics_beneath(task, &first, selector & 8 == 0, root)
                        .await;
                }
                _ => {
                    let flags =
                        Flags::new(AccessFlags::READ_WRITE, Some(CreateFlags::Create), None);
                    if let Ok(mut file) = file_system.open_beneath(&first, flags, task, root).await
                    {
                        let _ = file.write(b"guest").await;
                        let _ = file.close(&file_system).await;
                    }
                }
            }
        }

        let flags = Flags::new(AccessFlags::Read, None, None);
        let secret = file_system
            .open(&Path::new(SECRET), flags, task)
            .await
            .expect("the secret file outside the root still exists");
        assert_eq!(
            read_file(secret, &file_system).await,
            SECRET_CONTENT,
            "a confined operation changed the secret file"
        );
        // SAFETY: the only mount is the root that the file system owns, and
        // each file of this iteration is closed or dropped.
        unsafe { file_system.uninitialize().await };
    }
}
