//! C symbols that the littlefs C library calls and that no linked C library
//! provides on bare-metal targets.
//!
//! On hosted targets the C library provides `strcpy`. Exporting it here would
//! make the executable's definition take precedence over the C library one
//! for the whole process through ELF symbol interposition, so the stub is
//! only compiled for targets without an operating system.

use core::{ffi::c_void, ptr::null_mut, slice};

#[cfg(target_os = "none")]
use core::ffi::c_char;

/// Continues the CRC-32 of `size` bytes at `data` from `crc`.
///
/// Called by the littlefs C library through the `lfs_crc` declaration in
/// `little_fs_config.h`.
///
/// # Safety
///
/// `data` must be valid for reads of `size` bytes, or null, in which case
/// `crc` is returned unchanged.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn lfs_crc(mut crc: u32, data: *const c_void, size: usize) -> u32 {
    const RTABLE: [u32; 16] = [
        0x00000000, 0x1db71064, 0x3b6e20c8, 0x26d930ac, 0x76dc4190, 0x6b6b51f4, 0x4db26158,
        0x5005713c, 0xedb88320, 0xf00f9344, 0xd6d6a3e8, 0xcb61b38c, 0x9b64c2b0, 0x86d3d2d4,
        0xa00ae278, 0xbdbdf21c,
    ];

    if data.is_null() {
        return crc;
    }

    let data = unsafe { slice::from_raw_parts(data as *const u8, size) };

    for &byte in data {
        let byte = byte as u32;
        crc = (crc >> 4) ^ RTABLE[((crc ^ byte) & 0xf) as usize];
        crc = (crc >> 4) ^ RTABLE[((crc ^ (byte >> 4)) & 0xf) as usize];
    }

    crc
}

/// Copies the null-terminated string at `source` to `destination`, including
/// the null terminator, and returns `destination`.
///
/// Only exported on bare-metal targets without a C library. Every CI target
/// that links this crate (Xtensa `xtensa-esp32*-none-elf`, RISC-V
/// `riscv32imc/imac/imafc-unknown-none-elf`, Cortex-M `thumbv7em-none-eabi(hf)`
/// and `thumbv8m.main-none-eabihf`) has `target_os = "none"` and provides no
/// C library `strcpy`: `littlefs2-sys` only compiles its `tinyrlibc` support
/// with `strlen`, `strchr`, `strspn` and `strcspn`, and the Xtensa builds use
/// `-Zbuild-std=core,alloc` without newlib. On hosted targets the C library
/// provides `strcpy`, so the symbol is left to it.
///
/// # Safety
///
/// - `destination` must be valid for writes of the whole copied string,
///   including the null terminator.
/// - `source` must point to a readable null-terminated string.
/// - The two buffers must not overlap.
/// - The pointed-to memory must not be accessed from other threads for the
///   duration of the call.
#[cfg(target_os = "none")]
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn strcpy(
    destination: *mut c_char,
    source: *const c_char,
) -> *mut c_char {
    if destination.is_null() || source.is_null() {
        return destination;
    }

    let mut dst_ptr = destination;
    let mut src_ptr = source;

    unsafe {
        // Copy characters until null terminator
        while *src_ptr != 0 {
            *dst_ptr = *src_ptr;
            dst_ptr = dst_ptr.add(1);
            src_ptr = src_ptr.add(1);
        }

        // Null-terminate the destination string
        *dst_ptr = 0;
    }

    destination
}

/// Allocates memory of the given size.
///
/// # Safety
///
/// The caller must ensure that the allocated memory is properly freed
/// using `lfs_free` to avoid memory leaks.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn lfs_malloc(size: usize) -> *mut c_void {
    unsafe {
        c_support::memory::memory_allocate(
            null_mut(),
            size,
            1,
            c_support::memory::MEMORY_CAPABILITIES_NONE,
        )
    }
}

/// Frees memory allocated with lfs_malloc
///
/// # Safety
///
/// The caller must ensure that the pointer was allocated with lfs_malloc
/// and has not already been freed.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn lfs_free(p: *mut c_void) {
    unsafe {
        c_support::memory::memory_deallocate(p);
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use file_system::{MemoryDevice, Path};

    use crate::{Directory, FileSystem, Options};

    /// On hosted targets `strcpy` comes from the C library. LittleFS calls it
    /// when listing a directory to fill the "." and ".." pseudo-entry names,
    /// so a listing must still return them.
    #[test]
    fn directory_listing_works_with_c_library_strcpy_on_hosted_targets() {
        let device = MemoryDevice::<512>::new_static(512 * 128);
        let file_system = FileSystem::new_format(device, Options::new(256)).unwrap();

        file_system
            .operation(|native| {
                let mut directory = Directory::lookup(native, Path::ROOT)?;
                let mut names = Vec::new();
                while let Some(entry) = directory.read(native)? {
                    names.push(entry.name);
                }
                assert_eq!(names.as_slice(), [".", ".."]);
                directory.close(native)
            })
            .unwrap();
    }
}
