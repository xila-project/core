//! Cooperative threads and synchronization in native processes.

use core::ffi::{c_char, c_void};

/// A native worker entry. Null is rejected.
pub type ThreadEntry = Option<unsafe extern "C" fn(*mut c_void) -> *mut c_void>;

pub const XILA_THREAD_STACK_MIN: usize = 2048;
pub const XILA_THREAD_STACK_MAX: usize = 64 * 1024;
pub const XILA_THREAD_KEYS_MAX: usize = 8;
pub const XILA_MUTEX_RECURSIVE: u32 = 1;
pub const XILA_MUTEX_TRY: u32 = 1;

/// SDK-reserved coroutine-local libc state. Other applications should use TLS keys.
#[repr(C)]
pub struct ThreadLibc {
    error: i32,
    strtok_next: *mut c_char,
    random_state: u64,
}

/// Process-local mutex. Zero initialize for a plain mutex, or use mutex_init.
/// Keep its address fixed from first use through destruction. The fields are private
/// to the host; copying a used mutex or sharing it across processes is invalid.
#[repr(C)]
pub struct Mutex {
    owner: usize,
    depth: u32,
    recursive: bool,
    waiters: *mut c_void,
}

/// Process-local condition variable. Zero initialize or use condition_init.
/// Keep its address fixed from first use through destruction. The fields are private
/// to the host; copying a used condition or sharing it across processes is invalid.
#[repr(C)]
pub struct Condition {
    waiters: *mut c_void,
}

// Compare the guest ABI on every target, including the private thread record fields.
include!(concat!(env!("OUT_DIR"), "/rust_layout.rs"));

#[cfg(any(
    all(
        any(target_arch = "x86_64", target_arch = "aarch64"),
        target_os = "linux"
    ),
    all(
        any(
            target_arch = "x86_64",
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "riscv32",
            target_arch = "xtensa"
        ),
        target_os = "none"
    )
))]
mod runtime;
#[cfg(any(
    all(
        any(target_arch = "x86_64", target_arch = "aarch64"),
        target_os = "linux"
    ),
    all(
        any(
            target_arch = "x86_64",
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "riscv32",
            target_arch = "xtensa"
        ),
        target_os = "none"
    )
))]
pub(crate) use runtime::{
    bind_process, bind_registry, bind_startup, current_startup, prepare_exit, registry,
    stop_workers,
};
#[cfg(any(
    all(
        any(target_arch = "x86_64", target_arch = "aarch64"),
        target_os = "linux"
    ),
    all(
        any(
            target_arch = "x86_64",
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "riscv32",
            target_arch = "xtensa"
        ),
        target_os = "none"
    )
))]
pub use runtime::{
    drive_process, xila_condition_destroy, xila_condition_init, xila_condition_notify,
    xila_condition_wait, xila_mutex_destroy, xila_mutex_init, xila_mutex_lock, xila_mutex_unlock,
    xila_thread_current, xila_thread_detach, xila_thread_exit, xila_thread_has_workers,
    xila_thread_join, xila_thread_key_create, xila_thread_key_delete, xila_thread_libc,
    xila_thread_spawn, xila_thread_stop_others, xila_thread_tls_get, xila_thread_tls_set,
    xila_thread_yield,
};

#[cfg(not(any(
    all(
        any(target_arch = "x86_64", target_arch = "aarch64"),
        target_os = "linux"
    ),
    all(
        any(
            target_arch = "x86_64",
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "riscv32",
            target_arch = "xtensa"
        ),
        target_os = "none"
    )
)))]
mod unsupported {
    use super::{Condition, Mutex, ThreadEntry, ThreadLibc, c_void};
    use crate::{Process, Status};
    use portable_atomic::{AtomicPtr, Ordering};
    include!(concat!(env!("OUT_DIR"), "/disabled_threads.rs"));

    pub(crate) fn bind_process(_: *const Process) {}
    pub(crate) fn bind_registry(_: *const crate::registry::Registry) {}

    /// Without stack switching a program runs to completion on its task, so one slot is
    /// enough: [`bind_startup`] saves what it replaces and the caller restores it.
    static STARTUP: AtomicPtr<crate::XilaStartup> = AtomicPtr::new(core::ptr::null_mut());

    /// Install `startup` and return the previous value, to restore when the entry ends.
    pub(crate) fn bind_startup(startup: *const crate::XilaStartup) -> *const crate::XilaStartup {
        STARTUP.swap(startup.cast_mut(), Ordering::AcqRel)
    }
    pub(crate) fn current_startup() -> *const crate::XilaStartup {
        STARTUP.load(Ordering::Acquire)
    }
    pub(crate) fn stop_workers() {}
    pub(crate) fn prepare_exit(_: *const Process) -> Result<(), Status> {
        Ok(())
    }
}
#[cfg(not(any(
    all(
        any(target_arch = "x86_64", target_arch = "aarch64"),
        target_os = "linux"
    ),
    all(
        any(
            target_arch = "x86_64",
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "riscv32",
            target_arch = "xtensa"
        ),
        target_os = "none"
    )
)))]
pub(crate) use unsupported::{
    bind_process, bind_registry, bind_startup, current_startup, prepare_exit, stop_workers,
};
#[cfg(not(any(
    all(
        any(target_arch = "x86_64", target_arch = "aarch64"),
        target_os = "linux"
    ),
    all(
        any(
            target_arch = "x86_64",
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "riscv32",
            target_arch = "xtensa"
        ),
        target_os = "none"
    )
)))]
pub use unsupported::{
    xila_condition_destroy, xila_condition_init, xila_condition_notify, xila_condition_wait,
    xila_mutex_destroy, xila_mutex_init, xila_mutex_lock, xila_mutex_unlock, xila_thread_current,
    xila_thread_detach, xila_thread_exit, xila_thread_has_workers, xila_thread_join,
    xila_thread_key_create, xila_thread_key_delete, xila_thread_libc, xila_thread_spawn,
    xila_thread_stop_others, xila_thread_tls_get, xila_thread_tls_set, xila_thread_yield,
};
