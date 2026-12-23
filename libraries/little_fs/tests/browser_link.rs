//! Debug link check of LittleFS for the browser target.
//!
//! LittleFS calls C library functions, for example `strcpy`. `wasm32-unknown-unknown` has no C
//! library, so `xila-c-support` supplies them. A release build can hide a missing function,
//! because Clang removes copies of literal strings. Build this test with `--no-run` in the
//! debug profile. Only the link matters.

#![cfg(all(target_arch = "wasm32", target_os = "unknown"))]

use core::{alloc::Layout, ptr::NonNull};
use std::alloc::{GlobalAlloc, System};

use file_system::{Context, DirectoryOperations, FileSystemOperations, MemoryDevice, Path};
use little_fs::{FileSystem, Options};
use memory::{CapabilityFlags, ManagerTrait};

/// The browser firmware supplies the memory manager. The link needs one.
struct SystemManager;

impl ManagerTrait for SystemManager {
    unsafe fn allocate(&self, _: CapabilityFlags, layout: Layout) -> Option<NonNull<u8>> {
        // SAFETY: the caller keeps the contract of `GlobalAlloc::alloc`.
        NonNull::new(unsafe { System.alloc(layout) })
    }

    unsafe fn deallocate(&self, pointer: NonNull<u8>, layout: Layout) {
        // SAFETY: `allocate` returned this pointer for this layout.
        unsafe { System.dealloc(pointer.as_ptr(), layout) }
    }

    fn get_used(&self) -> usize {
        0
    }

    fn get_free(&self) -> usize {
        0
    }
}

memory::instantiate_global_allocator!(&SystemManager);

#[test]
fn little_fs_links() {
    let device = Box::leak(Box::new(MemoryDevice::<512>::new(16 * 512)));
    let file_system = FileSystem::get_or_format(device, Options::new(256)).unwrap();
    let mut context = Context::new_empty();
    file_system
        .lookup_directory(&mut context, Path::new("/"))
        .unwrap();
    // LittleFS copies the names "." and ".." with `strcpy`.
    DirectoryOperations::read(&file_system, &mut context).unwrap();
}
