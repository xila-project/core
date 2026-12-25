//! Run a C program from a store that the host maps at the linked address.
#![cfg(all(feature = "stored_image", target_os = "linux", target_arch = "x86_64"))]

use abi_application::{ProcessHost, ProcessLaunch, SpawnFuture, SpawnRequest, Status};
use code_store::{Backend, Digest, Error as StoreError, Layout, Result, Store};
use native_loader::{Error, Startup, StoredImage};
use portable_atomic::{AtomicUsize, Ordering};
use sha2::{Digest as _, Sha256};
use stackful::Stack;
use std::{
    pin::Pin,
    process::Command,
    ptr,
    task::{Context, Poll, Waker},
};

testing_support::instantiate_global_allocator!();

const BLOCK: usize = 4096;
const SIZE: usize = 8 * BLOCK;
/// The first extent, after the two banks of the journal.
const FIRST: usize = 2 * BLOCK;

/// Two mappings of one file: the tests write through the first, and programs run from the
/// second without a copy.
struct Flash {
    write: *mut u8,
    execute: *mut u8,
}

impl Flash {
    fn new() -> &'static mut Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0x10_0000_0000);
        let address = NEXT.fetch_add(1 << 24, Ordering::Relaxed);
        // SAFETY: the file has the size of both mappings, and MAP_FIXED_NOREPLACE does not
        // replace a mapping of the process.
        let map = |file, address, protection, flags| unsafe {
            let pointer = libc::mmap(
                ptr::with_exposed_provenance_mut(address),
                SIZE,
                protection,
                libc::MAP_SHARED | flags,
                file,
                0,
            );
            assert_ne!(pointer, libc::MAP_FAILED);
            pointer.cast::<u8>()
        };
        // SAFETY: the name is a C string. The mappings keep the file after `close`.
        let flash = unsafe {
            let file = libc::memfd_create(c"store".as_ptr(), 0);
            assert_eq!(libc::ftruncate(file, SIZE as i64), 0);
            let write = map(file, 0, libc::PROT_READ | libc::PROT_WRITE, 0);
            let read = libc::PROT_READ | libc::PROT_EXEC;
            let execute = map(file, address, read, libc::MAP_FIXED_NOREPLACE);
            assert_eq!(execute.expose_provenance(), address);
            libc::close(file);
            write.write_bytes(0xff, SIZE);
            Self { write, execute }
        };
        Box::leak(Box::new(flash))
    }

    fn bytes(&mut self, offset: u32, length: usize) -> &mut [u8] {
        assert!(offset as usize + length <= SIZE);
        // SAFETY: the range is inside the mapping. The borrow of `self` excludes the
        // slices of `mapped`, and the store does not write an extent that a program uses.
        unsafe { std::slice::from_raw_parts_mut(self.write.add(offset as usize), length) }
    }
}

impl Backend for Flash {
    fn erase_size(&self) -> u32 {
        BLOCK as u32
    }
    fn program_size(&self) -> u32 {
        16
    }
    fn erase(&mut self, offset: u32) -> Result<()> {
        self.bytes(offset, BLOCK).fill(0xff);
        Ok(())
    }
    fn program(&mut self, offset: u32, bytes: &[u8]) -> Result<()> {
        self.bytes(offset, bytes.len()).copy_from_slice(bytes);
        Ok(())
    }
    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<()> {
        bytes.copy_from_slice(self.bytes(offset, bytes.len()));
        Ok(())
    }
    fn mapped(&self, offset: u32, length: u32) -> Result<&[u8]> {
        let (offset, length) = (offset as usize, length as usize);
        assert!(offset + length <= SIZE);
        // SAFETY: the range is inside the mapping, and the borrow of `self` excludes writes.
        Ok(unsafe { std::slice::from_raw_parts(self.execute.add(offset), length) })
    }
    fn execution_address(&self, offset: u32) -> Result<usize> {
        Ok(self.execute.addr() + offset as usize)
    }
}

/// Link the fixture for the address of an extent.
fn build(address: usize, flags: &[&str]) -> Vec<u8> {
    let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures");
    // Each store has its own addresses.
    let name = format!(
        "stored.{}.{:?}.{address:x}",
        std::process::id(),
        std::thread::current().id()
    );
    let output = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let mut compiler = Command::new("cc");
    if flags.contains(&"-DXILA_FIXTURE_SDK") {
        let sdk = std::path::Path::new(fixtures).join("../../abi/application");
        let address = native_loader::startup_accessor as *const () as usize;
        compiler
            .arg(format!("-Wl,--defsym=XILA_CURRENT_STARTUP={address}"))
            .args([
                "-ffunction-sections",
                "-fdata-sections",
                "-Wl,--gc-sections",
            ])
            .arg("-I")
            .arg(sdk.join("include/xila"))
            .arg("-I")
            .arg(sdk.join("sdk"))
            .arg(sdk.join("sdk/crt0.c"))
            .arg(sdk.join("sdk/stubs.c"));
    }
    let status = compiler
        .args("-std=c11 -Wall -Wextra -Werror -O2 -fPIC -ffreestanding -nostdlib".split(' '))
        .args("-shared -fvisibility=hidden -fno-stack-protector -Wl,-z,notext".split(' '))
        .arg("-Wl,-Bsymbolic,--no-dynamic-linker,--build-id=none,-z,max-page-size=16")
        .arg(format!("-Wl,--defsym=EXECUTION_BASE={address}"))
        .arg(format!("-Wl,--defsym=DATA_BASE={address}"))
        .args(["-T", &format!("{fixtures}/stored.ld")])
        .args(["-I", &format!("{fixtures}/../../abi/application/include")])
        .args(flags)
        .arg(format!("{fixtures}/stored.c"))
        .arg("-o")
        .arg(&output)
        .status()
        .unwrap();
    assert!(status.success());
    let bytes = std::fs::read(&output).unwrap();
    std::fs::remove_file(&output).unwrap();
    bytes
}

fn digest(bytes: &[u8]) -> Digest {
    Digest::decode(1, &Sha256::digest(bytes)).unwrap()
}

struct Host {
    store: &'static Store<'static>,
    /// The mapping for writes and the address of the first extent.
    write: *mut u8,
    address: usize,
}

impl Host {
    fn new() -> Self {
        let flash = Flash::new();
        let (write, address) = (flash.write, flash.execute.addr() + FIRST);
        let layout = Layout {
            identifier: 1,
            start: 0,
            end: SIZE as u32,
        };
        Self {
            store: Box::leak(Box::new(Store::open(flash, layout).unwrap())),
            write,
            address,
        }
    }

    fn install(&self, bytes: &[u8]) -> u32 {
        let mut writer = self.store.reserve(bytes.len() as u32).unwrap();
        writer.write(bytes).unwrap();
        writer.verify(digest(bytes)).unwrap().activate().unwrap()
    }

    fn open(&self, bytes: &[u8]) -> std::result::Result<StoredImage, Error> {
        StoredImage::open(self.store, self.install(bytes), digest(bytes))
    }

    /// Install the fixture as generation 1.
    fn program(&self) -> StoredImage {
        self.open(&build(self.address, &[])).unwrap()
    }

    fn retire_program(&self) {
        let digest = digest(&build(self.address, &[]));
        self.store.retire(1, digest).unwrap();
    }

    /// Whether a new image can use the first extent.
    fn is_free(&self) -> bool {
        self.store
            .reserve(1)
            .is_ok_and(|writer| writer.offset() == FIRST as u32)
    }
}

/// A board gives the section a fixed address, so the jump must be first and alone in it.
#[test]
fn the_startup_accessor_is_alone_in_its_section() {
    unsafe extern "C" {
        static __start_xila_startup_accessor: u8;
        static __stop_xila_startup_accessor: u8;
    }
    let start = (&raw const __start_xila_startup_accessor).addr();
    let end = (&raw const __stop_xila_startup_accessor).addr();
    assert_eq!(native_loader::startup_accessor as *const () as usize, start);
    // A build with coverage adds counters to the jump.
    assert!(end - start <= 64);
}

type Program = Pin<Box<dyn Future<Output = i32>>>;

fn start(
    image: &StoredImage,
    arguments: &[&str],
    process: Option<ProcessLaunch>,
) -> std::result::Result<Program, Error> {
    let startup = Startup {
        arguments: arguments.iter().map(|&argument| argument.into()).collect(),
        process,
        ..Default::default()
    };
    // SAFETY: the test built the image, which obeys the startup rules, and polls it on
    // one thread. The mappings of the store stay until the test process ends.
    unsafe { image.start(Stack::new(64 * 1024), startup) }.map(|program| Box::pin(program) as _)
}

fn poll(program: &mut Program) -> Poll<i32> {
    let mut context = Context::from_waker(Waker::noop());
    program.as_mut().poll(&mut context)
}

#[test]
fn two_processes_of_one_image_have_separate_state() {
    let host = Host::new();
    let image = host
        .open(&build(host.address, &["-DXILA_FIXTURE_SDK"]))
        .unwrap();
    let mut first = start(&image, &["a"], None).unwrap();
    let mut second = start(&image, &["b", "opposite"], None).unwrap();
    assert!(poll(&mut first).is_pending());
    assert!(poll(&mut second).is_pending());
    assert_eq!(poll(&mut first), Poll::Ready(i32::from(b'a')));
    assert_eq!(poll(&mut second), Poll::Ready(-i32::from(b'b')));
}

#[test]
fn a_process_runs_the_lifecycle_arrays_of_the_image() {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let host = Host::new();
    let counter = format!("-DXILA_FIXTURE_COUNTER={}", COUNTER.as_ptr().addr());
    let image = host.open(&build(host.address, &[&counter])).unwrap();
    let mut program = start(&image, &["a"], None).unwrap();
    assert!(poll(&mut program).is_pending());
    assert_eq!(COUNTER.load(Ordering::Relaxed), 1);
    assert_eq!(poll(&mut program), Poll::Ready(i32::from(b'a')));
    assert_eq!(COUNTER.load(Ordering::Relaxed), 17);
}

#[test]
fn a_program_starts_during_an_installation() {
    let host = Host::new();
    let bytes = build(host.address, &[]);
    let image = host.open(&bytes).unwrap();
    let mut writer = host.store.reserve(bytes.len() as u32).unwrap();
    writer.write(&bytes[..256]).unwrap();
    let mut program = start(&image, &["a"], None).unwrap();
    assert!(poll(&mut program).is_pending());
    StoredImage::open(host.store, 1, digest(&bytes)).unwrap();
    writer.write(&bytes[256..]).unwrap();
    let generation = writer.verify(digest(&bytes)).unwrap().activate();
    assert_eq!(generation, Ok(2));
    assert_eq!(poll(&mut program), Poll::Ready(i32::from(b'a')));
}

#[test]
fn a_running_process_keeps_a_retired_image() {
    let host = Host::new();
    let image = host.program();
    let mut program = start(&image, &["a"], None).unwrap();
    assert!(poll(&mut program).is_pending());
    host.retire_program();
    assert!(!host.is_free());
    let missing = Some(Error::Store(StoreError::Missing));
    assert_eq!(start(&image, &["b"], None).err(), missing);
    assert_eq!(poll(&mut program), Poll::Ready(i32::from(b'a')));
    assert!(host.is_free());
}

#[test]
fn a_cancelled_launch_releases_the_image() {
    for polls in 0..2 {
        let host = Host::new();
        let image = host.program();
        let allocations = testing_support::MemoryManager::thread_allocations;
        let before = allocations();
        let mut program = start(&image, &["a"], None).unwrap();
        for _ in 0..polls {
            assert!(poll(&mut program).is_pending());
        }
        host.retire_program();
        assert!(!host.is_free());
        drop(program);
        assert!(host.is_free());
        assert_eq!(allocations().since(before).net_bytes(), 0);
    }
}

struct WorkerHost(&'static task::Manager);
impl ProcessHost for WorkerHost {
    fn task_manager(&self) -> &'static task::Manager {
        self.0
    }
    fn virtual_file_system(&self) -> &'static virtual_file_system::VirtualFileSystem {
        unreachable!("the process has no home directory")
    }
    fn spawn(&'static self, _: SpawnRequest) -> SpawnFuture {
        Box::pin(async { Err(Status::Unsupported) })
    }
}

/// Cancel the process while its first coroutine and a worker are suspended.
#[task::test]
async fn a_suspended_worker_keeps_the_image_until_it_stops() {
    let host = Host::new();
    let image = host.program();
    let process = ProcessLaunch {
        host: Box::leak(Box::new(WorkerHost(task::test_manager()))),
        environment: None,
        home: None,
        network: 0,
    };
    let mut program = start(&image, &["a"], Some(process)).unwrap();
    for _ in 0..8 {
        let poll = std::future::poll_fn(|context| Poll::Ready(program.as_mut().poll(context)));
        assert!(poll.await.is_pending());
    }
    host.retire_program();
    assert!(!host.is_free());
    drop(program);
    assert!(host.is_free());
}

#[test]
fn an_sdk_image_for_another_firmware_is_refused() {
    let host = Host::new();
    let mut bytes = build(host.address, &["-DXILA_FIXTURE_SDK"]);
    let header = b"\x05\0\0\0\x08\0\0\0\x04\0\0\0XILA\0\0\0\0";
    let note = bytes
        .windows(header.len())
        .position(|window| window == header)
        .unwrap();
    bytes[note + header.len()] ^= 4;
    assert_eq!(host.open(&bytes).err(), Some(Error::StoredRelocation));
}

#[test]
fn an_image_with_a_writable_section_is_refused() {
    let host = Host::new();
    let bytes = build(host.address, &["-DXILA_FIXTURE_WRITABLE"]);
    assert_eq!(host.open(&bytes).err(), Some(Error::WritableStorage));
}

#[test]
fn an_image_for_another_address_is_refused() {
    let host = Host::new();
    let bytes = build(host.address + BLOCK, &[]);
    assert_eq!(host.open(&bytes).err(), Some(Error::StoredPlacement));
}

#[test]
fn a_damaged_image_is_refused() {
    let host = Host::new();
    let mut bytes = build(host.address, &[]);
    let generation = host.install(&bytes);
    // SAFETY: the byte is inside the mapping, and nothing borrows the store.
    unsafe { *host.write.add(FIRST + bytes.len() / 2) ^= 1 };
    assert_eq!(
        StoredImage::open(host.store, generation, digest(&bytes)).err(),
        Some(Error::Store(StoreError::Digest))
    );

    // The digest matches, and the ELF rules refuse the image.
    bytes.truncate(bytes.len() / 4);
    let host = Host::new();
    assert!(!matches!(host.open(&bytes), Ok(_) | Err(Error::Store(_))));
}

#[task::test]
async fn workers_of_three_processes_keep_their_state() {
    let host = Host::new();
    let flags = ["-DXILA_FIXTURE_SDK", "-DXILA_FIXTURE_WORKERS"];
    let image = host.open(&build(host.address, &flags)).unwrap();
    let mut programs = ["a", "b", "c"].map(|name| {
        let launch = ProcessLaunch {
            host: Box::leak(Box::new(WorkerHost(task::test_manager()))),
            environment: None,
            home: None,
            network: 0,
        };
        Some(start(&image, &[name], Some(launch)).unwrap())
    });
    let mut results = [None; 3];
    for round in 0..400 {
        for (index, program) in programs.iter_mut().enumerate() {
            // Cancel the third process in the middle of the run of the others.
            if index == 2 && round == 10 {
                *program = None;
            }
            let Some(running) = program else { continue };
            let poll = std::future::poll_fn(|c| Poll::Ready(running.as_mut().poll(c))).await;
            if let Poll::Ready(status) = poll {
                results[index] = Some(status);
                *program = None;
            }
        }
    }
    assert_eq!(results, [Some(97), Some(98), None]);
}

#[cfg(feature = "install_stored_image")]
mod installation {
    use super::*;
    use native_loader::{Installation, prefix_size};

    fn install(
        host: &Host,
        mut file: Vec<u8>,
        expected: Digest,
    ) -> std::result::Result<(u32, Digest), Error> {
        let size = file.len() as u32;
        let count = prefix_size(&file[..256])?;
        let (prefix, image) = file.split_at_mut(count);
        let mut installation = Installation::begin(host.store, size, prefix)?;
        for chunk in image.chunks_mut(256) {
            installation.write(chunk)?;
        }
        let (verified, stored) = installation.verify(expected)?;
        let generation = verified.generation();
        assert_eq!(verified.activate().unwrap(), generation);
        Ok((generation, stored))
    }

    #[test]
    fn refuses_a_wrong_machine_before_erasing_and_checks_the_signed_digest() {
        let host = Host::new();
        let mut file = build(0, &[]);
        let expected = digest(&file);
        // SAFETY: the first block is unused. No store operation holds a mapping.
        unsafe { host.write.add(FIRST).write(0) };
        file[18] ^= 1;
        assert_eq!(
            install(&host, file.clone(), expected),
            Err(Error::WrongMachine)
        );
        // SAFETY: the failed installation released its reservation.
        assert_eq!(unsafe { host.write.add(FIRST).read() }, 0);
        file[18] ^= 1;
        file[9] ^= 1;
        assert_eq!(install(&host, file, expected), Err(Error::SourceDigest));
        assert!(host.is_free());
    }

    #[test]
    fn distinguishes_flash_damage_from_a_wrong_source_digest() {
        let host = Host::new();
        let mut file = build(0, &[]);
        let expected = digest(&file);
        let size = file.len() as u32;
        let count = prefix_size(&file).unwrap();
        let (prefix, body) = file.split_at_mut(count);
        let mut installation = Installation::begin(host.store, size, prefix).unwrap();
        installation.write(body).unwrap();
        // SAFETY: the writer has released the mapping between operations.
        unsafe { *host.write.add(FIRST) ^= 1 };
        assert_eq!(
            installation.verify(expected).err(),
            Some(Error::Store(StoreError::Digest))
        );
        assert!(host.is_free());
    }

    #[test]
    fn upgrade_while_running_then_reopen_the_store() {
        let host = Host::new();
        let first = build(0, &[]);
        let (old, digest_one) = install(&host, first.clone(), digest(&first)).unwrap();
        let image = StoredImage::open(host.store, old, digest_one).unwrap();
        let mut running = start(&image, &["a"], None).unwrap();
        assert!(poll(&mut running).is_pending());

        let second = build(0, &["-DXILA_FIXTURE_UPGRADE"]);
        let (new, digest_two) = install(&host, second.clone(), digest(&second)).unwrap();
        assert_eq!(new, 2);
        let lease = host
            .store
            .acquire(new, digest_two, code_store::Check::Always)
            .unwrap();
        assert_ne!(lease.address, host.address);
        drop(lease);
        assert_eq!(poll(&mut running), Poll::Ready(97));
        drop(running);

        // Keep the first generation for rollback through the trial boot.
        // No subsequent operation uses the original store.
        let flash = Flash {
            write: host.write,
            execute: ptr::with_exposed_provenance_mut(host.address - FIRST),
        };
        let layout = Layout {
            identifier: 1,
            start: 0,
            end: SIZE as u32,
        };
        let store = Box::leak(Box::new(
            Store::open(Box::leak(Box::new(flash)), layout).unwrap(),
        ));
        StoredImage::open(store, old, digest_one).unwrap();
        let image = StoredImage::open(store, new, digest_two).unwrap();
        let mut running = start(&image, &["a"], None).unwrap();
        assert!(poll(&mut running).is_pending());
        assert_eq!(poll(&mut running), Poll::Ready(98));
        assert_eq!(store.retire(old, digest(&first)), Err(StoreError::Digest));
        store.retire(old, digest_one).unwrap();
        assert_eq!(store.reserve(1).unwrap().offset(), FIRST as u32);
    }
}
