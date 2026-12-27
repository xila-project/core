use super::write_output;
use core::{
    ffi::c_void,
    ptr, slice,
    sync::atomic::{AtomicU8, Ordering},
};
use xila_sys::{Status, XilaStartup, runtime};

xila_sys::stack_size!(48 * 1024);

pub(super) static INITIALIZED: AtomicU8 = AtomicU8::new(0);

#[used]
#[unsafe(link_section = ".preinit_array")]
static PREINITIALIZER: extern "C" fn() = preinitialize;
#[used]
#[unsafe(link_section = ".init_array")]
static INITIALIZER: extern "C" fn() = initialize;
#[used]
#[unsafe(link_section = ".fini_array")]
static FINALIZER: extern "C" fn() = finalize;

extern "C" fn preinitialize() {
    if write_output(b"Rust preinit\n") {
        INITIALIZED.store(1, Ordering::Relaxed);
    }
}

extern "C" fn initialize() {
    if INITIALIZED.load(Ordering::Relaxed) == 1 && write_output(b"Rust init\n") {
        INITIALIZED.store(2, Ordering::Relaxed);
    }
}

extern "C" fn finalize() {
    write_output(b"Rust fini\n");
}

/// Whether the host reports the memory of the device.
///
/// This check is only in the test image. In the example, it changes the inlining of
/// `ProcessAllocator::realloc`, which then calls `memcpy` through a second relocation.
pub(super) fn reports_memory() -> bool {
    runtime::memory_statistics()
        .is_ok_and(|memory| 0 < memory.free_size && memory.free_size <= memory.total_size)
}

pub(super) unsafe fn worker_requested(startup: *const XilaStartup) -> bool {
    let startup = unsafe { &*startup };
    if startup.argument_count != 1 {
        return false;
    }
    let argument = unsafe { &*startup.arguments };
    const WORKERS: &[u8] = b"workers";
    argument.length == WORKERS.len()
        && unsafe { slice::from_raw_parts(argument.data.cast::<u8>(), argument.length) } == WORKERS
}

pub(super) fn start_worker() -> bool {
    let (Some(system_table), Some(startup)) = (runtime::system_table(), runtime::startup()) else {
        return false;
    };
    let mut thread = 0;
    let mut live = false;
    unsafe {
        (system_table.thread_spawn)(
            startup.process,
            0,
            Some(worker),
            ptr::null_mut(),
            &mut thread,
        ) == Status::Ok
            && (system_table.thread_has_workers)(&mut live) == Status::Ok
            && live
    }
}

unsafe extern "C" fn worker(argument: *mut c_void) -> *mut c_void {
    argument
}
