//! The host binds startup data to the process around every resume.
//! A linked application calls the host directly. A loaded application calls
//! the same function through a read-only word in its ABI note.
//! Linked applications use the firmware allocator and panic handler.

// Tests use only atomic loads and stores.
#![allow(clippy::disallowed_types)]
#[cfg(not(feature = "linked"))]
use core::alloc::{GlobalAlloc, Layout};
#[cfg(not(feature = "linked"))]
use core::ffi::c_void;
use core::mem::size_of;
#[cfg(any(test, not(feature = "linked")))]
use core::ptr;

use crate::{MemoryStatistics, Status, XilaStartup, XilaSystemTable};
#[cfg(not(feature = "linked"))]
use crate::{XILA_HEAP_ALIGNMENT, XILA_LIFECYCLE_FINALIZE};
use crate::{XILA_VERSION_MAJOR, XILA_VERSION_MINOR};

/// The Xila version this crate was generated for, packed as `(major << 16) | minor`.
const VERSION: u32 = (XILA_VERSION_MAJOR << 16) | XILA_VERSION_MINOR;
#[cfg(all(not(test), not(feature = "linked")))]
unsafe extern "C" {
    static __xila_startup_slot: unsafe extern "C" fn() -> *const XilaStartup;
}

// In a test build the crate may be compiled with `linked` (Cargo unifies features across the
// workspace), where the host symbol is absent: back it with a test-only variable instead.
// Each thread has its own value, because the tests run at the same time.
#[cfg(test)]
std::thread_local! {
    static TEST_STARTUP: core::cell::Cell<*const XilaStartup> =
        const { core::cell::Cell::new(ptr::null()) };
}

#[cfg(all(feature = "linked", not(test)))]
unsafe extern "C" {
    /// The startup data of the process that the calling coroutine runs, or null. Defined by
    /// the host (`xila-abi-application`), which installs it around every resume.
    fn __xila_current_startup() -> *const XilaStartup;
}

/// Test-only stand-in for the host's `__xila_current_startup`, so the crate's own unit tests
/// link and run when compiled with `linked`. It is strictly a `cfg(test)` item: a non-test
/// build never emits the symbol, because the host (`xila-abi-application`) provides it.
#[cfg(all(test, feature = "linked"))]
#[unsafe(no_mangle)]
extern "C" fn __xila_current_startup() -> *const XilaStartup {
    TEST_STARTUP.get()
}

/// The startup data of the running application, or null outside its entry.
#[inline]
fn current() -> *const XilaStartup {
    cfg_select! {
        test => TEST_STARTUP.get(),
        // SAFETY: the host function only reads a pointer it owns.
        feature = "linked" => unsafe { __xila_current_startup() },
        // SAFETY: the loader bound the accessor before starting the process.
        _ => unsafe { __xila_startup_slot() },
    }
}

/// ABI note consumed by the native ELF loader: an ELF note named `XILA` of type 1
/// whose four-byte descriptor is the Xila version the executable was built for,
/// packed as `(major << 16) | minor`. The loader runs the executable only when the
/// running Xila version is compatible with it.
#[doc(hidden)]
#[repr(C)]
pub struct AbiNote {
    name_size: u32,
    descriptor_size: u32,
    kind: u32,
    name: [u8; 8],
    version: u32,
}

#[doc(hidden)]
pub const ABI_NOTE: AbiNote = AbiNote {
    name_size: 5,
    descriptor_size: 4,
    kind: 1,
    name: *b"XILA\0\0\0\0",
    version: VERSION,
};

/// The note that [`stack_size!`](crate::stack_size) emits.
#[cfg(not(feature = "linked"))]
#[doc(hidden)]
pub const fn stack_size_note(bytes: u32) -> AbiNote {
    assert!(bytes != 0, "a stack size of zero is not valid");
    AbiNote {
        kind: 5,
        version: bytes,
        ..ABI_NOTE
    }
}

/// Declare the usable bytes of the stack of the main thread, for example
/// `xila_sys::stack_size!(6144);`. Invoke it one time for each program.
///
/// The board gives at least its minimum, and refuses a program above its maximum. A
/// program without this declaration gets the default stack of the board.
#[cfg(not(feature = "linked"))]
#[macro_export]
macro_rules! stack_size {
    ($bytes:expr) => {
        #[used]
        #[unsafe(link_section = ".note.xila.abi")]
        static XILA_STACK_SIZE_NOTE: $crate::runtime::AbiNote =
            $crate::runtime::stack_size_note($bytes);
    };
}

/// Declare the stack size of an application that is linked into the firmware. It defines
/// the constant `STACK_SIZE`, because no loader reads a note. The firmware must give this
/// value to its adapter, for example with `LinkedOptions::stack_size`.
#[cfg(feature = "linked")]
#[macro_export]
macro_rules! stack_size {
    ($bytes:expr) => {
        /// Usable bytes of the stack that this program needs.
        pub const STACK_SIZE: usize = {
            let bytes: u32 = $bytes;
            assert!(bytes != 0, "a stack size of zero is not valid");
            bytes as usize
        };
    };
}

#[cfg(not(feature = "linked"))]
#[doc(hidden)]
#[repr(C, align(4))]
pub struct LifecycleNote {
    pub name_size: u32,
    pub descriptor_size: u32,
    pub kind: u32,
    pub name: [u8; 8],
}

#[cfg(not(feature = "linked"))]
#[doc(hidden)]
pub const LIFECYCLE_NOTE: LifecycleNote = LifecycleNote {
    name_size: 5,
    descriptor_size: 0,
    kind: 2,
    name: *b"XILA\0\0\0\0",
};

/// Emit the image entry point and the required ELF ABI note. Invoke once with
/// a function of type `unsafe fn(*const XilaStartup) -> i32`. It receives the
/// host's borrowed startup data and returns the application's status.
#[cfg(not(feature = "linked"))]
#[macro_export]
macro_rules! entry {
    ($main:path) => {
        #[used]
        #[unsafe(link_section = ".note.xila.abi")]
        static XILA_ABI_NOTE: $crate::runtime::AbiNote = $crate::runtime::ABI_NOTE;

        #[used]
        #[unsafe(link_section = ".note.xila.abi.lifecycle")]
        static XILA_LIFECYCLE_NOTE: $crate::runtime::LifecycleNote =
            $crate::runtime::LIFECYCLE_NOTE;

        /// # Safety
        /// The host must supply the startup data described by Xila's native ABI
        /// and call this entry once per process.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn _xila_start(startup: *const $crate::XilaStartup) -> i32 {
            unsafe { $crate::runtime::start(startup, $main) }
        }
    };
}

/// Emit the entry of an application that is linked into the firmware: a C-ABI function
/// `xila_entry` of type `unsafe extern "C" fn(*const XilaStartup) -> i32`, which the
/// firmware passes to its linked-program adapter. Invoke it once per module with a function
/// of type `unsafe fn(*const XilaStartup) -> i32`.
///
/// `entry!(main, symbol = name)` names the function `name` and exports it with that unmangled
/// C symbol, for firmware that links the entry by name. Unlike the standalone entry, it emits
/// no ELF note and no `_xila_start`: there is no image for a loader to check.
#[cfg(feature = "linked")]
#[macro_export]
macro_rules! entry {
    ($main:path) => {
        /// # Safety
        /// The host must supply the startup data described by Xila's native ABI and call
        /// this entry once per running process.
        pub unsafe extern "C" fn xila_entry(startup: *const $crate::XilaStartup) -> i32 {
            unsafe { $crate::runtime::start(startup, $main) }
        }
    };
    ($main:path, symbol = $symbol:ident) => {
        /// # Safety
        /// The host must supply the startup data described by Xila's native ABI and call
        /// this entry once per running process.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $symbol(startup: *const $crate::XilaStartup) -> i32 {
            unsafe { $crate::runtime::start(startup, $main) }
        }
    };
}

/// # Safety
/// The loader calls this once per process. Non-null startup and table pointers
/// must be aligned and readable through their size fields and cover the bytes
/// they advertise. A table that passes validation must be immutable and valid
/// for the lifetime of the image. The host keeps startup and all granted
/// capabilities live until the process ends. The application must obey the native ABI,
/// including keeping calls on the process's cooperative executor.
#[doc(hidden)]
pub unsafe fn start(
    startup: *const XilaStartup,
    main: unsafe fn(*const XilaStartup) -> i32,
) -> i32 {
    // The runtime exposes a reference to the full startup structure.
    if startup.is_null() || (unsafe { (*startup).size } as usize) < size_of::<XilaStartup>() {
        return -1;
    }
    let system_table = unsafe { (*startup).system_table };
    if system_table.is_null()
        || !supports(
            unsafe { (*system_table).version },
            unsafe { (*system_table).size },
            cfg!(feature = "linked"),
        )
    {
        return -1;
    }

    #[cfg(test)]
    TEST_STARTUP.set(startup);
    #[cfg(not(feature = "linked"))]
    let lifecycle = unsafe { (*startup).lifecycle.as_ref() };
    #[cfg(not(feature = "linked"))]
    if let Some(lifecycle) = lifecycle {
        let _ = unsafe { (lifecycle.run)(lifecycle, 0) };
    }
    let result = unsafe { main(startup) };
    #[cfg(not(feature = "linked"))]
    if let Some(lifecycle) = lifecycle {
        let mut live = false;
        unsafe { ((*system_table).thread_has_workers)(&mut live) };
        if !live {
            let _ = unsafe { (lifecycle.run)(lifecycle, XILA_LIFECYCLE_FINALIZE) };
        }
    }
    #[cfg(test)]
    TEST_STARTUP.set(ptr::null());
    result
}

/// The rule of `xila_version::compatible` in Core, for packed versions.
const fn compatible(declared: u32, running: u32) -> bool {
    let (minor, running_minor) = (declared & 0xffff, running & 0xffff);
    declared >> 16 == running >> 16
        && if declared >> 16 == 0 {
            minor == running_minor
        } else {
            minor <= running_minor
        }
}

/// Whether the host has a supported version and the part of the system table that this
/// program needs. The loader decides which minor versions a loaded program runs on: a
/// check here would stay in the program, and no later firmware could change it. No
/// loader checks a linked program, and its crate can be older than the firmware.
const fn supports(version: u32, size: u32, linked: bool) -> bool {
    let supported = if linked {
        compatible(VERSION, version)
    } else {
        version >> 16 == XILA_VERSION_MAJOR
    };
    supported && size as usize >= size_of::<XilaSystemTable>()
}

/// Return the host's startup data during entry.
pub fn startup() -> Option<&'static XilaStartup> {
    // SAFETY: the host binds validated startup data for the duration of entry.
    unsafe { current().as_ref() }
}

/// Return the installed system table during entry.
pub fn system_table() -> Option<&'static XilaSystemTable> {
    // SAFETY: the host binds validated startup data for the duration of entry.
    // The host's immutable table remains valid for the lifetime of the image.
    let startup = unsafe { current().as_ref() }?;
    unsafe { startup.system_table.as_ref() }
}

/// Read the total and the free memory of the device, not only of this process.
///
/// The result is `Unavailable` outside entry.
pub fn memory_statistics() -> Result<MemoryStatistics, Status> {
    let system_table = system_table().ok_or(Status::Unavailable)?;
    let mut statistics = MemoryStatistics {
        size: size_of::<MemoryStatistics>() as u32,
        ..MemoryStatistics::default()
    };
    // SAFETY: the output is live and its size is set.
    match unsafe { (system_table.memory_statistics)(&mut statistics) } {
        Status::Ok => Ok(statistics),
        error => Err(error),
    }
}

/// Terminate the native process with status 134. Call from the application's
/// `#[panic_handler]` with `panic = "abort"`. The host reclaims the process
/// heap and image. Rust destructors do not run.
///
/// Not compiled with the `linked` feature: a linked application is part of the firmware and
/// its panics run the firmware's panic handler.
#[cfg(not(feature = "linked"))]
pub fn panic_abort() -> ! {
    if let Some(startup) = unsafe { current().as_ref() }
        && let Some(system_table) = unsafe { startup.system_table.as_ref() }
    {
        // The host grants this capability for native processes; built-in entries
        // may run without it. A successful process_exit never returns.
        unsafe {
            let message = b"panicked\n";
            if !startup.standard_error.is_null() {
                let mut written = 0;
                let _ = (system_table.file_write)(
                    startup.standard_error,
                    message.as_ptr().cast(),
                    message.len(),
                    &mut written,
                );
            }
            let _ = (system_table.process_exit)(startup.process, 134);
        }
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    unsafe {
        core::arch::asm!("ud2", options(noreturn, nostack));
    }
    #[cfg(target_arch = "arm")]
    unsafe {
        core::arch::asm!("udf #0", options(noreturn, nostack));
    }
    #[cfg(target_arch = "aarch64")]
    unsafe {
        core::arch::asm!("brk #0", options(noreturn, nostack));
    }
    #[cfg(any(target_arch = "riscv32", target_arch = "riscv64"))]
    unsafe {
        core::arch::asm!("unimp", options(noreturn, nostack));
    }
    #[cfg(target_arch = "wasm32")]
    core::arch::wasm32::unreachable();
    #[cfg(not(any(
        target_arch = "x86",
        target_arch = "x86_64",
        target_arch = "arm",
        target_arch = "aarch64",
        target_arch = "riscv32",
        target_arch = "riscv64",
        target_arch = "wasm32",
    )))]
    loop {
        core::hint::spin_loop();
    }
}

/// Optional `#[global_allocator]` for native applications using `alloc`.
/// Allocation is available during the entry call when the host grants a heap.
/// Over-aligned blocks store the original heap pointer immediately before
/// the aligned address. Reallocation uses the host heap directly when the
/// requested alignment is within the heap's guarantee.
///
/// Not compiled with the `linked` feature: a linked application is part of the firmware, so
/// `alloc` uses the firmware's global allocator. Installing this allocator there would make
/// every firmware allocation outside a process return null.
#[cfg(not(feature = "linked"))]
pub struct ProcessAllocator;

// SAFETY: the runtime installs a process heap for the duration of guest
// execution. Ordinary blocks use the heap's published alignment, and
// over-aligned blocks recover the original allocation when freed.
#[cfg(not(feature = "linked"))]
unsafe impl GlobalAlloc for ProcessAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let startup = current();
        if startup.is_null() {
            return ptr::null_mut();
        }

        let over_aligned = layout.align() > XILA_HEAP_ALIGNMENT;
        let size = if over_aligned {
            let Some(size) = layout.size().checked_add(layout.align()) else {
                return ptr::null_mut();
            };
            size
        } else {
            layout.size()
        };

        // SAFETY: the table and heap capability are live; the host rejects a null heap.
        let mut base = ptr::null_mut();
        let result =
            unsafe { ((*(*startup).system_table).heap_allocate)((*startup).heap, size, &mut base) };
        if result != Status::Ok {
            return ptr::null_mut();
        }
        let bytes = base.cast::<u8>();
        if !over_aligned {
            return bytes;
        }
        // SAFETY: the heap base and requested alignment are multiples of
        // XILA_HEAP_ALIGNMENT, which is at least a pointer wide. The next aligned
        // address strictly after the base is therefore at least a pointer and
        // at most layout.align() bytes away, leaving room for both header and data.
        unsafe {
            let after_header = bytes.add(size_of::<*mut c_void>());
            let aligned = after_header.add(after_header.align_offset(layout.align()));
            aligned.cast::<*mut c_void>().sub(1).write(base);
            aligned
        }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        let startup = current();
        if startup.is_null() {
            // The host reclaims any remaining blocks when the process exits.
            return;
        }
        unsafe {
            let base = if layout.align() > XILA_HEAP_ALIGNMENT {
                pointer.cast::<*mut c_void>().sub(1).read()
            } else {
                pointer.cast()
            };
            let _ = ((*(*startup).system_table).heap_free)((*startup).heap, base);
        }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if layout.align() > XILA_HEAP_ALIGNMENT {
            // SAFETY: GlobalAlloc::realloc requires new_size to fit this alignment.
            let new_layout = unsafe { Layout::from_size_align_unchecked(new_size, layout.align()) };
            let resized = unsafe { self.alloc(new_layout) };
            if !resized.is_null() {
                unsafe {
                    ptr::copy_nonoverlapping(pointer, resized, layout.size().min(new_size));
                    self.dealloc(pointer, layout);
                }
            }
            return resized;
        }

        let startup = current();
        if startup.is_null() {
            return ptr::null_mut();
        }
        let mut resized = ptr::null_mut();
        let result = unsafe {
            ((*(*startup).system_table).heap_reallocate)(
                (*startup).heap,
                pointer.cast(),
                new_size,
                &mut resized,
            )
        };
        if result != Status::Ok {
            return ptr::null_mut();
        }
        resized.cast()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The same cases as `xila_version` and `xila_package_manifest`.
    #[test]
    fn checks_compatibility_at_major_and_minor_boundaries() {
        let version = |major: u32, minor: u32| (major << 16) | minor;
        for (declared, running, expected) in [
            ((0, 1), (0, 1), true),
            ((0, 1), (0, 2), false),
            ((0, 2), (0, 1), false),
            ((1, 3), (1, 2), false),
            ((1, 3), (1, 3), true),
            ((1, 3), (1, 9), true),
            ((1, 3), (2, 0), false),
            ((0, 9), (1, 0), false),
            ((0, 0), (0, 0), true),
            ((0, 0), (0, 1), false),
            ((0, 1), (0, 0), false),
        ] {
            assert_eq!(
                compatible(
                    version(declared.0, declared.1),
                    version(running.0, running.1)
                ),
                expected,
                "{declared:?} on {running:?}"
            );
        }
    }

    #[test]
    fn only_a_linked_program_checks_the_minor_version() {
        let size = size_of::<XilaSystemTable>() as u32;
        for linked in [false, true] {
            assert!(supports(VERSION, size + 8, linked));
            assert!(!supports(VERSION, size - 1, linked));
            assert!(!supports(VERSION + (1 << 16), size, linked));
            assert_eq!(supports(VERSION + 1, size, linked), !linked);
        }
    }

    unsafe extern "C" fn report_memory(output: *mut MemoryStatistics) -> Status {
        // SAFETY: the caller gives a live output with its size.
        let output = unsafe { &mut *output };
        if output.size as usize != size_of::<MemoryStatistics>() {
            return Status::InvalidArgument;
        }
        output.total_size = 4096;
        output.free_size = 1024;
        Status::Ok
    }

    unsafe extern "C" fn refuse_memory(_: *mut MemoryStatistics) -> Status {
        Status::Unsupported
    }

    #[test]
    fn reads_the_memory_of_the_device_only_during_entry() {
        assert_eq!(memory_statistics(), Err(Status::Unavailable));

        // Each entry of the table is a pointer that is not null. The test calls only one.
        const WORDS: usize = size_of::<XilaSystemTable>() / size_of::<*const ()>();
        let mut table = [report_memory as *const (); WORDS];
        let table = table.as_mut_ptr().cast::<XilaSystemTable>();
        // SAFETY: each field of the startup data permits zero.
        let mut startup: XilaStartup = unsafe { core::mem::zeroed() };
        startup.system_table = table;
        TEST_STARTUP.set(&startup);

        // SAFETY: the table is live, and no reference to it exists between the calls.
        unsafe { (&raw mut (*table).memory_statistics).write(report_memory) };
        let memory = memory_statistics().unwrap();
        assert_eq!((memory.total_size, memory.free_size), (4096, 1024));
        // SAFETY: as above.
        unsafe { (&raw mut (*table).memory_statistics).write(refuse_memory) };
        assert_eq!(memory_statistics(), Err(Status::Unsupported));

        TEST_STARTUP.set(ptr::null());
    }
}
