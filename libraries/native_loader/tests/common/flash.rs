//! A code store in a file, for the tests of this crate and of `xila-executable`.
use code_store::{Backend, Digest, Result};
use portable_atomic::{AtomicUsize, Ordering};
use sha2::{Digest as _, Sha256};
use std::{cell::Cell, process::Command, ptr};

pub const BLOCK: usize = 4096;
pub const SIZE: usize = 8 * BLOCK;

std::thread_local! {
    /// The bytes that this thread read through a backend, without the mapped reads.
    pub static READ: Cell<usize> = const { Cell::new(0) };
}

/// Two mappings of one file: the tests write through the first, and programs run from the
/// second without a copy.
pub struct Flash {
    pub write: *mut u8,
    pub execute: *mut u8,
}

impl Flash {
    pub fn new() -> &'static mut Self {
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
        READ.set(READ.get() + bytes.len());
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
pub fn build(address: usize, flags: &[&str]) -> Vec<u8> {
    let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/../native_loader/fixtures");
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

pub fn digest(bytes: &[u8]) -> Digest {
    Digest::decode(1, &Sha256::digest(bytes)).unwrap()
}
