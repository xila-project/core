#![cfg(all(feature = "native-dev", target_os = "linux", target_arch = "x86_64"))]

use core::task::{Context, Poll, Waker};
use portable_atomic::{AtomicBool, AtomicUsize, Ordering};
use std::{process::Command, sync::Mutex};

use abi_application::ProcessLaunch;
use executable::{
    Error, ExecutableContext, NativeFormat, RootDirectory, Standard, execute, execute_with,
};
use file_system::{
    AccessFlags, BaseOperations, CharacterDevice, Context as DeviceContext, CreateFlags,
    DirectBaseOperations, DirectCharacterDevice, Flags, MountOperations, Path, Permissions,
    Position, Size, Special,
};
use native_loader::{Error as LoaderError, LoadedImage, Startup};
use stackful::Stack;
use virtual_file_system::{File, VirtualFileSystem};

#[allow(
    clippy::mod_module_files,
    reason = "Cargo treats top-level Rust files in tests/ as integration test targets."
)]
mod common;

use common::{FixtureEntropy, MAPPINGS, Mmap};

testing_support::instantiate_global_allocator!();

// SAFETY: this test installs only the fixture it compiled locally, with a stack
// sized for the debug ABI call chain and on the test's single executor.
static LOADER: NativeFormat = unsafe { NativeFormat::new(&Mmap, 64 * 1024, 32 * 1024, 32 * 1024) };

#[derive(Default)]
struct ReadState {
    ready: AtomicBool,
    waker: Mutex<Option<Waker>>,
}

struct PendingDevice(&'static ReadState);
impl BaseOperations for PendingDevice {
    fn read(
        &self,
        _: &mut DeviceContext,
        cx: &mut Context<'_>,
        buffer: &mut [u8],
        _: Size,
    ) -> Poll<io_error::Result<usize>> {
        if self.0.ready.load(Ordering::Relaxed) {
            buffer.copy_from_slice(b"ok");
            return Poll::Ready(Ok(2));
        }
        assert!(
            self.0
                .waker
                .lock()
                .unwrap()
                .replace(cx.waker().clone())
                .is_none()
        );
        Poll::Pending
    }

    fn write(
        &self,
        _: &mut DeviceContext,
        _: &mut Context<'_>,
        _: &[u8],
        _: Size,
    ) -> Poll<io_error::Result<usize>> {
        Poll::Ready(Err(io_error::Kind::Unsupported))
    }

    fn clone_context(&self, _: &DeviceContext) -> io_error::Result<DeviceContext> {
        Ok(DeviceContext::new_empty())
    }
}
impl MountOperations for PendingDevice {}
impl CharacterDevice for PendingDevice {}

/// A sink that records its writes, to prove that finished processes released their streams.
static SINK: Mutex<Vec<u8>> = Mutex::new(Vec::new());

struct Sink;
impl DirectBaseOperations for Sink {
    fn read(&self, _: &mut Context<'_>, _: &mut [u8], _: Size) -> Poll<io_error::Result<usize>> {
        Poll::Ready(Err(io_error::Kind::Unsupported))
    }

    fn write(&self, _: &mut Context<'_>, buffer: &[u8], _: Size) -> Poll<io_error::Result<usize>> {
        SINK.lock().unwrap().extend_from_slice(buffer);
        Poll::Ready(Ok(buffer.len()))
    }
}
impl MountOperations for Sink {
    fn unmount(&self) -> io_error::Result<()> {
        Ok(())
    }
}
impl DirectCharacterDevice for Sink {}

fn build_fixture(name: &str, flags: &str) -> Vec<u8> {
    build_fixture_from("start.c", name, flags)
}

/// Builds a fixture into a path unique to this call, then reads it back: nextest runs
/// tests in parallel processes and several tests build the same fixture name, so a
/// fixed path would let one test read the ELF while another process rewrites it.
fn build_fixture_from(source: &str, name: &str, flags: &str) -> Vec<u8> {
    static BUILD_COUNTER: AtomicUsize = AtomicUsize::new(0);
    let output = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "{name}.{}.{}",
        std::process::id(),
        BUILD_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let recipe = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../native_loader/fixtures/build.sh"
    );
    assert!(
        Command::new("sh")
            .arg(recipe)
            .arg(&output)
            .env("XILA_FIXTURE_FLAGS", flags)
            .env("XILA_FIXTURE_SOURCE", source)
            .status()
            .unwrap()
            .success()
    );
    let bytes = std::fs::read(&output).unwrap();
    std::fs::remove_file(&output).unwrap();
    bytes
}

/// Compiler flags that link with lld. `-fuse-ld=lld` looks for `ld.lld` on `PATH`;
/// distributions often install it only in a versioned LLVM directory, which clang
/// knows, so that directory is added as a program search path (`-B`, which gcc and
/// clang both accept).
fn lld_flags() -> String {
    let on_path = std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|directory| directory.join("ld.lld").is_file())
    });
    if on_path {
        return "-fuse-ld=lld".into();
    }
    let candidate = Command::new("clang")
        .arg("-print-prog-name=ld.lld")
        .output()
        .ok()
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute() && path.is_file());
    let Some(directory) = candidate.as_deref().and_then(std::path::Path::parent) else {
        panic!("ld.lld not found on PATH or next to clang; install lld (LLVM's linker)");
    };
    format!("-fuse-ld=lld -B{}", directory.display())
}

/// The section names of a little-endian ELF64 image.
fn section_names(bytes: &[u8]) -> Vec<String> {
    let word = |offset: usize, size: usize| {
        let mut value = [0; 8];
        value[..size].copy_from_slice(&bytes[offset..offset + size]);
        u64::from_le_bytes(value) as usize
    };
    assert_eq!(
        &bytes[..6],
        b"\x7fELF\x02\x01",
        "a little-endian ELF64 image"
    );
    let (table, entry_size, count, names) =
        (word(0x28, 8), word(0x3a, 2), word(0x3c, 2), word(0x3e, 2));
    let header = |index: usize| table + index * entry_size;
    let strings = word(header(names) + 0x18, 8);
    (0..count)
        .map(|index| {
            let start = strings + word(header(index), 4);
            let end = start + bytes[start..].iter().position(|&byte| byte == 0).unwrap();
            String::from_utf8_lossy(&bytes[start..end]).into_owned()
        })
        .collect()
}

#[test]
fn rejects_lifecycle_arrays_without_entry_opt_in() {
    let bytes = build_fixture("xila-constructor.elf", "-DXILA_FIXTURE_CONSTRUCTOR");
    assert!(matches!(
        LoadedImage::load(&bytes, &Mmap, 32 * 1024),
        Err(LoaderError::MissingLifecycleNote)
    ));
}

#[task::test]
async fn executes_c_elf_from_vfs_with_host_services() {
    let bytes = build_fixture("xila-start.elf", "");

    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let tasks = task::test_manager();
    let users = Box::leak(Box::new(users::Manager::new()));
    let parent = tasks.get_current_task_identifier().await;
    let device = file_system::MemoryDevice::<512>::new_static(128 * 1024);
    let fs = little_fs::FileSystem::new_format(device, little_fs::Options::new(128)).unwrap();
    let vfs = Box::leak(Box::new(
        virtual_file_system::initialize(tasks, users, time, fs).unwrap(),
    ));
    let mut context = ExecutableContext::new(tasks, users, vfs, time);
    context.formats = const { &[LOADER.registration()] };
    let context = Box::leak(Box::new(context));

    let read_state = Box::leak(Box::new(ReadState::default()));
    vfs.mount_character_device(parent, "/pending", PendingDevice(read_state))
        .await
        .unwrap();
    let create = Flags::new(AccessFlags::READ_WRITE, Some(CreateFlags::Create), None);
    let mut program = File::open(vfs, parent, "/program", create).await.unwrap();
    assert_eq!(program.write(&bytes).await.unwrap(), bytes.len());
    program.close(vfs).await.unwrap();

    let mut output = File::open(vfs, parent, "/output", create).await.unwrap();
    let make_standard = async || {
        Standard::new(
            context,
            File::open(vfs, parent, "/pending", AccessFlags::Read.into())
                .await
                .unwrap(),
            output.duplicate().await.unwrap(),
            output.duplicate().await.unwrap(),
        )
    };

    vfs.set_permissions(
        parent,
        "/program",
        Permissions::EXECUTABLE.set_special(Special::NONE.set_set_user_identifier(true)),
    )
    .await
    .unwrap();
    assert!(matches!(
        execute(context, "/program", vec![], make_standard().await, None).await,
        Err(Error::PermissionDenied)
    ));
    assert_eq!(MAPPINGS.load(Ordering::Relaxed), 0);
    vfs.set_permissions(parent, "/program", Permissions::EXECUTABLE)
        .await
        .unwrap();

    // The process keeps the first virtual file system installed for random fills.
    // Run this test in its own process so no earlier launch installs another one.
    let without_entropy = execute(context, "/program", vec![], make_standard().await, None)
        .await
        .unwrap();
    assert_eq!(
        without_entropy.join().await,
        73,
        "ELF without an entropy device"
    );

    vfs.create_directory(parent, &"/devices").await.unwrap();
    vfs.create_directory(parent, &"/devices/random")
        .await
        .unwrap();
    vfs.mount_character_device(parent, "/devices/random/source", FixtureEntropy)
        .await
        .unwrap();
    // A fill sees the device at once, without a new launch.
    let mut buffer = [0_u8; 2];
    // SAFETY: the buffer is writable for its size.
    let status =
        unsafe { abi_application::xila_random_fill(buffer.as_mut_ptr().cast(), buffer.len()) };
    assert_eq!((status, buffer), (abi_application::Status::Ok, [0xa5; 2]));
    // An image can run as a service, which must traverse the root directory.
    vfs.set_permissions(parent, "/", Permissions::from_octal(0o755).unwrap())
        .await
        .unwrap();
    let service = users::UserIdentifier::SERVICE_MINIMUM;
    let group = users::GroupIdentifier::new(service.as_u16());
    users
        .register_service(service, "service.example", "/users/service.example")
        .unwrap();
    let launch = executable::Launch::default().with_identity(service, group);
    #[cfg(feature = "terminal_interrupt")]
    let launch = launch.with_parent_interrupts();
    let reader = execute_with(
        context,
        "/program",
        vec!["entropy".into()],
        make_standard().await,
        None,
        launch,
    )
    .await
    .unwrap();
    assert_eq!(MAPPINGS.load(Ordering::Relaxed), 1);

    // Wait for the actual ABI read to register a waker. This task is on the
    // same executor as the C program and can run only after it yields.
    let waker = loop {
        if reader.is_finished() {
            panic!("the ELF returned {} before suspending", reader.join().await);
        }
        if let Some(waker) = read_state.waker.lock().unwrap().take() {
            break waker;
        }
        task::yield_now().await;
    };
    // The root task is its own parent, so it is the first in its list of children.
    let [_, child] = tasks.get_children(parent).unwrap()[..] else {
        panic!("the ELF is not the only other child");
    };
    assert_eq!(tasks.get_user(child).unwrap(), service);
    assert_eq!(tasks.get_group(child).unwrap(), group);
    #[cfg(feature = "terminal_interrupt")]
    {
        let generation = tasks.authority(parent).unwrap().generation();
        let selection = core::future::poll_fn(|context| {
            Poll::Ready(tasks.foreground_task(context, generation))
        })
        .await
        .unwrap();
        let child = tasks.next_task(Some(parent)).unwrap().identifier();
        selection.interrupt().unwrap();
        assert!(tasks.take_interrupt(parent).unwrap());
        assert!(tasks.take_interrupt(child).unwrap());
    }
    read_state.ready.store(true, Ordering::Relaxed);
    waker.wake();

    assert_eq!(reader.join().await, 73);
    assert_eq!(MAPPINGS.load(Ordering::Relaxed), 0);

    // Replacing the source path with a file must never supply entropy.
    vfs.unmount("/devices/random/source", false).await.unwrap();
    let mut replacement = File::open(vfs, parent, "/devices/random/source", create)
        .await
        .unwrap();
    assert_eq!(replacement.write(&[0xa5; 8]).await.unwrap(), 8);
    replacement.close(vfs).await.unwrap();
    let with_replacement = execute(context, "/program", vec![], make_standard().await, None)
        .await
        .unwrap();
    assert_eq!(
        with_replacement.join().await,
        73,
        "ELF with a regular file in place of entropy"
    );

    // Each linker keeps the stack size note. The handler permits 64 KiB.
    for (linker, size, expected) in [
        ("", 48 * 1024, true),
        (lld_flags().as_str(), 64 * 1024 + 1, false),
    ] {
        let flags = format!("{linker} -DXILA_FIXTURE_STACK_SIZE={size}");
        let bytes = build_fixture("xila-stack-size.elf", &flags);
        let image = LoadedImage::load(&bytes, &Mmap, 32 * 1024).unwrap();
        assert_eq!(image.stack_size().unwrap().get(), size);
        drop(image);
        File::write_to_path(vfs, parent, "/program", &bytes)
            .await
            .unwrap();
        let started = execute(context, "/program", vec![], make_standard().await, None).await;
        match started {
            Ok(program) => {
                assert!(expected, "{size} started");
                assert_eq!(program.join().await, 73);
            }
            Err(error) => {
                assert!(!expected, "{size}: {error}");
                assert!(matches!(
                    error,
                    Error::Native(LoaderError::StackTooLarge {
                        declared: 65537,
                        maximum: 65536,
                    })
                ));
            }
        }
        assert_eq!(MAPPINGS.load(Ordering::Relaxed), 0);
    }

    output.set_position(&Position::Start(0)).await.unwrap();
    let mut received = [0; 2];
    assert_eq!(output.read(&mut received).await.unwrap(), 2);
    assert_eq!(&received, b"ok");

    // Reject an image built for another Xila minor version before allocating.
    let mut malformed = bytes;
    let note = malformed
        .windows(5)
        .position(|bytes| bytes == b"XILA\0")
        .unwrap();
    // The descriptor follows the padded name: its low byte is the low byte of the minor version.
    malformed[note + 8] ^= 0x80;
    let running = native_loader::Version::new(
        abi_application::XILA_VERSION_MAJOR as u16,
        abi_application::XILA_VERSION_MINOR as u16,
    );
    let declared = native_loader::Version::new(running.major, running.minor ^ 0x80);
    assert_eq!(
        LoadedImage::load(&malformed, &Mmap, 32 * 1024).err(),
        Some(LoaderError::IncompatibleXilaVersion { declared, running })
    );
    assert_eq!(MAPPINGS.load(Ordering::Relaxed), 0);

    // lld omits the empty relocation section in this fixture. Its dynamic
    // metadata must stay outside the ABI note segment.
    let bytes = build_fixture(
        "xila-no-relocations.elf",
        &format!("{} -DXILA_FIXTURE_NO_RELOCATIONS", lld_flags()),
    );
    let sections = section_names(&bytes);
    assert!(
        !sections
            .iter()
            .any(|name| name == ".rel.dyn" || name == ".rela.dyn"),
        "the fixture no longer covers an image without relocations: {sections:?}"
    );
    drop(LoadedImage::load(&bytes, &Mmap, 32 * 1024).unwrap());
    assert_eq!(MAPPINGS.load(Ordering::Relaxed), 0);

    // A note the linker script does not name must not join the ABI note segment.
    let bytes = build_fixture(
        "xila-custom-note.elf",
        &format!("{} -DXILA_FIXTURE_CUSTOM_NOTE", lld_flags()),
    );
    assert!(
        section_names(&bytes)
            .iter()
            .any(|name| name == ".note.other")
    );
    drop(LoadedImage::load(&bytes, &Mmap, 32 * 1024).unwrap());
    assert_eq!(MAPPINGS.load(Ordering::Relaxed), 0);
}

/// A native program spawns copies of itself through `xila_process_spawn`, which goes
/// through `executable::execute`, waits for them and collects their statuses.
#[task::test]
async fn native_process_spawns_waits_and_exits_through_the_host() {
    let bytes = build_fixture_from("process.c", "xila-process.elf", "");
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let tasks = task::test_manager();
    let users = Box::leak(Box::new(users::Manager::new()));
    let parent = tasks.get_current_task_identifier().await;
    let device = file_system::MemoryDevice::<512>::new_static(128 * 1024);
    let fs = little_fs::FileSystem::new_format(device, little_fs::Options::new(128)).unwrap();
    let vfs = Box::leak(Box::new(
        virtual_file_system::initialize(tasks, users, time, fs).unwrap(),
    ));
    let mut context = ExecutableContext::new(tasks, users, vfs, time);
    context.formats = const { &[LOADER.registration()] };
    let context = Box::leak(Box::new(context));

    let create = Flags::new(AccessFlags::READ_WRITE, Some(CreateFlags::Create), None);
    let write = async |path: &str, contents: &[u8], permissions: Permissions| {
        let mut file = File::open(vfs, parent, path, create).await.unwrap();
        assert_eq!(file.write(contents).await.unwrap(), contents.len());
        file.close(vfs).await.unwrap();
        vfs.set_permissions(parent, path, permissions)
            .await
            .unwrap();
    };
    write("/process.elf", &bytes, Permissions::EXECUTABLE).await;
    write("/noexec.elf", &bytes, Permissions::NONE).await;
    write("/bad.elf", b"\x7fELFnot an image", Permissions::EXECUTABLE).await;
    write("/stdin", b"", Permissions::ALL_READ_WRITE).await;
    vfs.mount_character_device(parent, "/sink", Sink)
        .await
        .unwrap();
    let sink = File::open(vfs, parent, "/sink", AccessFlags::Write.into())
        .await
        .unwrap();
    // The parent's task is the program's parent: its environment is copied at launch.
    tasks
        .set_environment_variable(parent, "FROM_HOST", "host")
        .unwrap();
    let tasks_before = tasks.get_task_count();

    let standard = Standard::new(
        context,
        File::open(vfs, parent, "/stdin", AccessFlags::Read.into())
            .await
            .unwrap(),
        sink.duplicate().await.unwrap(),
        sink.duplicate().await.unwrap(),
    );
    let launch = executable::Launch::default().with_root(RootDirectory {
        path: file_system::PathOwned::new("/".into()).unwrap(),
        rights: 3,
    });
    let handle = execute_with(
        context,
        "/process.elf",
        vec!["parent".into(), parent.to_string()],
        standard,
        None,
        launch,
    )
    .await
    .unwrap();
    // A nonzero status below 73 is the line of the failed check in process.c.
    assert_eq!(handle.join().await, 73);

    // Every image mapping and task is gone, and the exiting child's output was written.
    assert_eq!(MAPPINGS.load(Ordering::Relaxed), 0);
    assert_eq!(tasks.get_task_count(), tasks_before);
    assert_eq!(SINK.lock().unwrap().as_slice(), b"bye");
    // Each process, including the one that exited from a nested frame, closed its
    // duplicates of the sink: only this handle keeps the device busy.
    assert!(vfs.unmount("/sink", false).await.is_err());
    sink.close(vfs).await.unwrap();
    vfs.unmount("/sink", false).await.unwrap();
    // The explicit environment of a child never touched the parent's task.
    assert_eq!(
        tasks
            .get_environment_variable(parent, "FROM_HOST")
            .unwrap()
            .get_value(),
        "host"
    );
}

/// A launch without options gives the program the home of its user, as for a linked program.
#[task::test]
async fn native_program_gets_the_home_of_its_user() {
    let bytes = build_fixture_from("home.c", "xila-home.elf", "");
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let tasks = task::test_manager();
    let users = Box::leak(Box::new(users::Manager::new()));
    let parent = tasks.get_current_task_identifier().await;
    let device = file_system::MemoryDevice::<512>::new_static(128 * 1024);
    let fs = little_fs::FileSystem::new_format(device, little_fs::Options::new(128)).unwrap();
    let vfs = Box::leak(Box::new(
        virtual_file_system::initialize(tasks, users, time, fs).unwrap(),
    ));
    let mut context = ExecutableContext::new(tasks, users, vfs, time);
    context.formats = const { &[LOADER.registration()] };
    let context = Box::leak(Box::new(context));

    let create = Flags::new(AccessFlags::READ_WRITE, Some(CreateFlags::Create), None);
    let mut program = File::open(vfs, parent, "/home.elf", create).await.unwrap();
    assert_eq!(program.write(&bytes).await.unwrap(), bytes.len());
    program.close(vfs).await.unwrap();
    vfs.set_permissions(parent, "/home.elf", Permissions::EXECUTABLE)
        .await
        .unwrap();
    for directory in ["/users", users::ROOT_HOME] {
        vfs.create_directory(parent, &directory).await.unwrap();
    }

    let stream = async || File::open(vfs, parent, "/stream", create).await.unwrap();
    let standard = Standard::new(context, stream().await, stream().await, stream().await);
    let handle = execute(context, "/home.elf", vec![], standard, None)
        .await
        .unwrap();
    assert_eq!(handle.join().await, 0);
    let created = format!("{}/created", users::ROOT_HOME);
    vfs.get_statistics(&created.as_str()).await.unwrap();
}

/// A program that never starts must still release its arguments and startup streams
/// (#775): the host state sits in a `ManuallyDrop` the moment it is built, so only the
/// allocation's owner can drop it when the coroutine entry never ran. Here the spawn
/// future is dropped before its first poll, as when a caller gives up or a spawn is
/// refused. Exhausting the allocator at the allocation itself cannot be injected: that
/// path drops the same state, and is checked by inspection only.
#[test]
fn dropped_spawn_future_releases_the_startup_arguments() {
    // The other tests assert exact `MAPPINGS` counts; hold the same lock as
    // `#[task::test]` so this test's mapping never overlaps them.
    let _test_lock = task::test_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let manager: &'static task::Manager = Box::leak(Box::new(task::Manager::new()));
    let bytes = build_fixture("xila-unstarted.elf", "");
    let before = testing_support::MemoryManager::thread_allocations();
    let image = LoadedImage::load(&bytes, &Mmap, 32 * 1024).expect("load");
    let stack = stackful::Stack::new(16 * 1024);
    let arguments = vec![
        String::from_utf8(vec![b'a'; 4000]).unwrap(),
        String::from("second"),
    ];
    let spawned = unsafe {
        image.spawn(
            manager,
            task::Manager::ROOT_TASK_IDENTIFIER,
            "unstarted",
            stack,
            native_loader::Startup {
                arguments,
                ..Default::default()
            },
            |status| status,
        )
    }
    .expect("the process state allocates");
    // Never polled: the task never starts, and the future owns everything.
    drop(spawned);
    let net = testing_support::MemoryManager::thread_allocations()
        .since(before)
        .net_bytes();
    assert_eq!(net, 0, "dropping an unpolled spawn leaked {net} bytes");
}

/// A character device whose reads never finish, and that can be unmounted. It is not
/// zero-sized: the file system tells devices apart by address.
struct Blocked(#[allow(dead_code)] u8);
impl BaseOperations for Blocked {
    fn read(
        &self,
        _: &mut DeviceContext,
        _: &mut Context<'_>,
        _: &mut [u8],
        _: Size,
    ) -> Poll<io_error::Result<usize>> {
        Poll::Pending
    }

    fn write(
        &self,
        _: &mut DeviceContext,
        _: &mut Context<'_>,
        _: &[u8],
        _: Size,
    ) -> Poll<io_error::Result<usize>> {
        Poll::Ready(Err(io_error::Kind::Unsupported))
    }

    fn clone_context(&self, _: &DeviceContext) -> io_error::Result<DeviceContext> {
        Ok(DeviceContext::new_empty())
    }
}
impl MountOperations for Blocked {
    fn unmount(&self) -> io_error::Result<()> {
        Ok(())
    }
}
impl CharacterDevice for Blocked {}

/// A file system with a blocked device at `/blocked`, the context of a process running on
/// it, and a handle the test keeps on the device, to tell a closed handle from a leaked one
/// and from one closed twice: the device stays in use until the test closes its own.
async fn blocked_world() -> (
    &'static task::Manager,
    task::TaskIdentifier,
    &'static VirtualFileSystem,
    &'static ExecutableContext,
    File<'static>,
) {
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let tasks = task::test_manager();
    let users = Box::leak(Box::new(users::Manager::new()));
    let parent = tasks.get_current_task_identifier().await;
    let device = file_system::MemoryDevice::<512>::new_static(128 * 1024);
    let fs = little_fs::FileSystem::new_format(device, little_fs::Options::new(128)).unwrap();
    let vfs = Box::leak(Box::new(
        virtual_file_system::initialize(tasks, users, time, fs).unwrap(),
    ));
    let context = Box::leak(Box::new(ExecutableContext::new(tasks, users, vfs, time)));
    vfs.mount_character_device(parent, "/blocked", Blocked(0))
        .await
        .unwrap();
    let kept = File::open(vfs, parent, "/blocked", AccessFlags::Read.into())
        .await
        .unwrap();
    (tasks, parent, vfs, context, kept)
}

/// The startup of a process whose standard input is a handle on the blocked device.
async fn blocked_startup(
    vfs: &'static VirtualFileSystem,
    parent: task::TaskIdentifier,
    context: &'static ExecutableContext,
) -> Startup {
    let input = File::open(vfs, parent, "/blocked", AccessFlags::Read.into())
        .await
        .unwrap();
    Startup {
        arguments: vec!["blocked".into(), "x".repeat(3000)],
        standard_input: Some(abi_application::File::new(input.into_synchronous_file())),
        process: Some(ProcessLaunch {
            host: context,
            environment: None,
            root: None,
            network: 0,
        }),
        ..Default::default()
    }
}

/// The device is in use while the test's handle is open, and only then.
async fn only_the_test_holds(vfs: &'static VirtualFileSystem, kept: File<'static>) {
    assert!(
        vfs.unmount("/blocked", false).await.is_err(),
        "the test's own handle keeps the device in use: the program closed its own twice"
    );
    kept.close(vfs).await.unwrap();
    vfs.unmount("/blocked", false)
        .await
        .expect("the program's handle was closed");
}

/// A native program cancelled while it is suspended in a read: its task future is dropped,
/// the coroutine's frames are discarded, and the host closes its startup streams, frees its
/// stack, heap and state, and unmaps its image (#731).
#[task::test]
async fn cancelled_native_program_releases_its_streams_image_and_state() {
    let bytes = build_fixture_from("cancel.c", "xila-cancel.elf", "");
    let (_, parent, vfs, context, kept) = blocked_world().await;
    let before = testing_support::MemoryManager::thread_allocations();
    let startup = blocked_startup(vfs, parent, context).await;
    let image = LoadedImage::load(&bytes, &Mmap, 32 * 1024).unwrap();
    assert_eq!(MAPPINGS.load(Ordering::Relaxed), 1);
    let mut program = Box::pin(unsafe { image.start(Stack::new(64 * 1024), startup) }.unwrap());
    // The program blocks reading its standard input.
    let polled = core::future::poll_fn(|cx| Poll::Ready(program.as_mut().poll(cx))).await;
    assert!(polled.is_pending());
    assert!(vfs.unmount("/blocked", false).await.is_err());

    drop(program);
    assert_eq!(MAPPINGS.load(Ordering::Relaxed), 0, "the image is unmapped");
    let net = testing_support::MemoryManager::thread_allocations()
        .since(before)
        .net_bytes();
    assert_eq!(net, 0, "stack, heap, state and arguments are all freed");
    only_the_test_holds(vfs, kept).await;
}

/// The same program cancelled before it ran: nothing started, and the streams are still
/// released by the owner of the allocation.
#[task::test]
async fn native_program_cancelled_before_its_first_poll_releases_its_streams() {
    let bytes = build_fixture_from("cancel.c", "xila-cancel.elf", "");
    let (_, parent, vfs, context, kept) = blocked_world().await;
    let startup = blocked_startup(vfs, parent, context).await;
    let image = LoadedImage::load(&bytes, &Mmap, 32 * 1024).unwrap();
    let program = unsafe { image.start(Stack::new(64 * 1024), startup) }.unwrap();
    assert!(vfs.unmount("/blocked", false).await.is_err());
    drop(program);
    assert_eq!(MAPPINGS.load(Ordering::Relaxed), 0);
    only_the_test_holds(vfs, kept).await;
}

/// The task manager refuses the spawn: the spawn future resolves to an error, and the
/// streams and the image it took are released with it.
#[task::test]
async fn refused_spawn_releases_the_startup_streams_and_the_image() {
    let bytes = build_fixture_from("cancel.c", "xila-cancel.elf", "");
    let (tasks, parent, vfs, context, kept) = blocked_world().await;
    let startup = blocked_startup(vfs, parent, context).await;
    let image = LoadedImage::load(&bytes, &Mmap, 32 * 1024).unwrap();
    let unknown_parent = task::TaskIdentifier::new(task::TaskIdentifier::MAXIMUM);
    assert_ne!(unknown_parent, parent);
    let spawned = unsafe {
        image.spawn(
            tasks,
            unknown_parent,
            "refused",
            Stack::new(64 * 1024),
            startup,
            |status| status,
        )
    }
    .unwrap();
    assert!(spawned.await.is_err(), "the parent is not a task");
    assert_eq!(MAPPINGS.load(Ordering::Relaxed), 0);
    only_the_test_holds(vfs, kept).await;
}

/// Build the library chain once for each test: nextest runs the tests in parallel.
#[cfg(feature = "shared_libraries")]
fn build_libraries(test: &str) -> impl Fn(&str) -> Vec<u8> {
    let directory = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(test);
    assert!(
        Command::new("python3")
            .arg("../../tools/sdk/library_fixture.py")
            .arg(&directory)
            .status()
            .unwrap()
            .success()
    );
    move |path| std::fs::read(directory.join(path)).unwrap()
}

#[cfg(feature = "shared_libraries")]
fn replace(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut changed = bytes.to_vec();
    let start = bytes.windows(from.len()).position(|s| s == from).unwrap();
    changed[start..start + from.len()].copy_from_slice(to);
    changed
}

#[cfg(feature = "shared_libraries")]
async fn write_library(
    files: &'static VirtualFileSystem,
    parent: task::TaskIdentifier,
    path: &str,
    data: &[u8],
) {
    let flags = Flags::new(AccessFlags::READ_WRITE, Some(CreateFlags::Create), None);
    let mut file = File::open(files, parent, path, flags).await.unwrap();
    assert_eq!(file.write(data).await.unwrap(), data.len());
    file.set_permissions(Permissions::EXECUTABLE).await.unwrap();
    file.close(files).await.unwrap();
}

#[cfg(feature = "shared_libraries")]
fn library_store(
    files: &'static VirtualFileSystem,
    package: Option<&'static str>,
    limit: usize,
) -> &'static native_loader::LibraryStore {
    // SAFETY: each test controls every file and uses one store per generation.
    Box::leak(Box::new(unsafe {
        native_loader::LibraryStore::new(files, &Mmap, "/system", package, limit)
    }))
}

#[cfg(feature = "shared_libraries")]
#[task::test]
async fn shared_libraries() {
    use native_loader::LibraryFailure;
    let read = build_libraries("libraries");
    let program = read("program");
    let base = read("libbase.so.1");
    let middle = read("libmore.so.1");
    let (_, parent, files, context, kept) = blocked_world().await;
    let write = async |path: &str, data: &[u8]| write_library(files, parent, path, data).await;
    let store = |package| library_store(files, package, 65536);
    for name in ["/system", "/private", "/bad", "/cycle", "/short"] {
        files.create_directory(parent, &name).await.unwrap();
    }
    // A valid copy outside the search path must not satisfy the import.
    write("/libmore.so.1", &middle).await;
    write("/private/libmore.so.1", &middle).await;
    write("/system/libbase.so.1", &base).await;
    write(
        "/cycle/libmore.so.1",
        &replace(&middle, b"libbase.so.1", b"libmore.so.1"),
    )
    .await;
    write("/short/libmore.so.1", &middle[..40]).await;
    let mut broken = middle.clone();
    let note = broken.windows(5).position(|s| s == b"XILA\0").unwrap();
    broken[note + 40..note + 48].fill(0);
    write("/bad/libmore.so.1", &broken).await;
    let error = async |path: Option<&'static str>, bytes: &[u8]| {
        let error = store(path).load(bytes, parent, 65536).await.err().unwrap();
        assert_eq!(MAPPINGS.load(Ordering::Relaxed), 0);
        error
    };
    use LoaderError::Library;
    assert_eq!(
        error(None, &program).await,
        Library(LibraryFailure::MissingLibrary)
    );
    assert_eq!(
        error(Some("/bad"), &program).await,
        LoaderError::InvalidDynamic
    );
    assert_eq!(
        error(Some("/short"), &program).await,
        LoaderError::Truncated
    );
    assert_eq!(
        error(Some("/cycle"), &program).await,
        Library(LibraryFailure::Cycle)
    );
    assert_eq!(
        error(Some("/private"), &replace(&program, b"answer", b"absent")).await,
        Library(LibraryFailure::MissingSymbol)
    );
    assert_eq!(
        error(
            Some("/private"),
            &replace(&program, b"libmore.so.1", b"lib/../.so.1")
        )
        .await,
        Library(LibraryFailure::Untrusted)
    );
    let libraries = store(Some("/private"));
    let mut loading = Box::pin(libraries.load(&program, parent, 65536));
    loop {
        assert!(
            core::future::poll_fn(|cx| Poll::Ready(loading.as_mut().poll(cx)))
                .await
                .is_pending()
        );
        if MAPPINGS.load(Ordering::Relaxed) > 0 {
            break;
        }
        task::yield_now().await;
    }
    drop(loading);
    assert_eq!(MAPPINGS.load(Ordering::Relaxed), 0);
    #[expect(clippy::async_yields_async, reason = "the test starts two processes")]
    let start = async || {
        let image = libraries.load(&program, parent, 65536).await.unwrap();
        let startup = blocked_startup(files, parent, context).await;
        // SAFETY: the fixture obeys the ABI and runs on this executor.
        unsafe { image.start(Stack::new(64 * 1024), startup) }.unwrap()
    };
    let first = start().await;
    let second = start().await;
    assert_eq!(MAPPINGS.load(Ordering::Relaxed), 4);
    assert_eq!(first.await, 42);
    assert_eq!(MAPPINGS.load(Ordering::Relaxed), 3);
    assert_eq!(second.await, 42);
    assert_eq!(MAPPINGS.load(Ordering::Relaxed), 0);
    assert_eq!(start().await.await, 42);
    assert_eq!(MAPPINGS.load(Ordering::Relaxed), 0);
    files
        .set_permissions(
            parent,
            "/private/libmore.so.1",
            Permissions::from_octal(0o777).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        error(Some("/private"), &program).await,
        Library(LibraryFailure::Untrusted)
    );
    let owner = users::UserIdentifier::new(1001);
    files
        .users_manager()
        .add_user(owner, "owner", users::GroupIdentifier::ROOT, "/users/owner")
        .unwrap();
    files
        .set_permissions(parent, "/private/libmore.so.1", Permissions::EXECUTABLE)
        .await
        .unwrap();
    files
        .set_ownership(parent, "/private/libmore.so.1", Some(owner), None)
        .await
        .unwrap();
    assert_eq!(
        error(Some("/private"), &program).await,
        Library(LibraryFailure::Untrusted)
    );
    only_the_test_holds(files, kept).await;
}

#[cfg(feature = "shared_libraries")]
#[task::test]
async fn library_loads_reject_ambiguity_excess_and_foreign_directories() {
    use LoaderError::Library;
    use native_loader::LibraryFailure::{AmbiguousSymbol, Limit, MissingLibrary, Untrusted};
    let read = build_libraries("rejected");
    let (program, middle) = (read("program"), read("libmore.so.1"));
    let (_, parent, files, _, kept) = blocked_world().await;
    let write = async |path: &str, data: &[u8]| write_library(files, parent, path, data).await;
    for name in ["/system", "/private", "/deep", "/open"] {
        files.create_directory(parent, &name).await.unwrap();
    }
    write("/private/libmore.so.1", &middle).await;
    write("/private/libtwin.so.1", &read("libtwin.so.1")).await;
    write("/private/libbase.so.1", &read("libbase.so.1")).await;
    let name = |index: usize| format!("lib{index:04}.so.1");
    for index in 0..9 {
        let library = replace(&middle, b"libmore.so.1", name(index).as_bytes());
        let library = replace(&library, b"libbase.so.1", name(index + 1).as_bytes());
        write(&format!("/deep/{}", name(index)), &library).await;
    }
    files
        .create_symlink(parent, Path::new("/private"), Path::new("/link"))
        .await
        .unwrap();
    let error = async |package, limit, bytes: &[u8]| {
        let store = library_store(files, package, limit);
        let error = store.load(bytes, parent, 65536).await.err().unwrap();
        assert_eq!(MAPPINGS.load(Ordering::Relaxed), 0);
        error
    };
    let private = Some("/private");
    assert_eq!(
        error(private, 65536, &read("ambiguous")).await,
        Library(AmbiguousSymbol)
    );
    // The files need more bytes than the limit of one request.
    assert_eq!(error(private, middle.len(), &program).await, Library(Limit));
    let deep = replace(&program, b"libmore.so.1", name(0).as_bytes());
    assert_eq!(error(Some("/deep"), 1 << 20, &deep).await, Library(Limit));
    assert_eq!(
        error(Some("/link"), 65536, &program).await,
        Library(Untrusted)
    );
    // A system library cannot use a private library.
    write("/system/libmore.so.1", &middle).await;
    write("/open/libbase.so.1", &read("libbase.so.1")).await;
    assert_eq!(
        error(Some("/open"), 65536, &program).await,
        Library(MissingLibrary)
    );
    let writable = Permissions::from_octal(0o777).unwrap();
    files
        .set_permissions(parent, "/open", writable)
        .await
        .unwrap();
    assert_eq!(
        error(Some("/open"), 65536, &program).await,
        Library(Untrusted)
    );
    only_the_test_holds(files, kept).await;
}

/// Two launches load the same libraries at the same time. The first cached mapping stays,
/// and the cancellation of one launch does not release what the other one uses.
#[cfg(feature = "shared_libraries")]
#[task::test]
async fn concurrent_library_loads_share_one_mapping() {
    use common::ALLOCATIONS;
    let read = build_libraries("concurrent");
    let program = read("program");
    let (_, parent, files, _, kept) = blocked_world().await;
    files.create_directory(parent, &"/system").await.unwrap();
    for name in ["libmore.so.1", "libbase.so.1"] {
        write_library(files, parent, &format!("/system/{name}"), &read(name)).await;
    }
    let store = library_store(files, None, 65536);
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    let mut loads = [0, 1].map(|_| Some(Box::pin(store.load(&program, parent, 65536))));
    let mut images = Vec::new();
    core::future::poll_fn(|cx| {
        for slot in &mut loads {
            if let Some(load) = slot
                && let Poll::Ready(image) = load.as_mut().poll(cx)
            {
                images.push(image.unwrap());
                *slot = None;
            }
        }
        if loads.iter().all(Option::is_none) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
    // Both launches mapped both libraries. One of each pair was released.
    assert_eq!(ALLOCATIONS.load(Ordering::Relaxed) - before, 6);
    assert_eq!(MAPPINGS.load(Ordering::Relaxed), 4);
    images.clear();
    assert_eq!(MAPPINGS.load(Ordering::Relaxed), 0);

    let mut first = Box::pin(store.load(&program, parent, 65536));
    let mut second = Box::pin(store.load(&program, parent, 65536));
    core::future::poll_fn(|cx| {
        // Until both launches mapped libbase and the first one mapped libmore.
        while ALLOCATIONS.load(Ordering::Relaxed) - before < 9 {
            assert!(first.as_mut().poll(cx).is_pending());
            assert!(second.as_mut().poll(cx).is_pending());
        }
        Poll::Ready(())
    })
    .await;
    // The duplicate of libbase was released.
    assert_eq!(MAPPINGS.load(Ordering::Relaxed), 2);
    drop(first);
    assert_eq!(MAPPINGS.load(Ordering::Relaxed), 1);
    let image = second.await.unwrap();
    assert_eq!(MAPPINGS.load(Ordering::Relaxed), 3);
    drop(image);
    assert_eq!(MAPPINGS.load(Ordering::Relaxed), 0);
    only_the_test_holds(files, kept).await;
}
