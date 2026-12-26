//! The littlefs hooks that Xila implements: the CRC and the allocator.
//!
//! LittleFS also calls C library string functions (`strcpy`, `strchr`,
//! `strspn`, `strcspn`). On targets without a C library they come
//! from `c_support` (xila-project/core#1219), on hosted targets from the
//! system C library.

use core::{ffi::c_void, ptr::null_mut, slice};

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
            // The scan in steps uses the lookahead buffer as 16-bit counters.
            align_of::<u16>(),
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
