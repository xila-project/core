//! Host implementation of the native application C ABI.
//!
//! Core's native ELF handler installs the time manager from its executable
//! context and discovers the entropy character device at
//! `/devices/random/source` before launch. The first successful installation of
//! each service is retained for the system. Native applications can run
//! without an entropy device, in which case nonempty random fills return
//! [`Status::Unavailable`].
//!
//! A native process is the Core task that runs a native entry on a stackful
//! coroutine. The `XilaStartup.process` capability gives it its identity, its
//! environment (the task's own), spawn and wait for children, and exit, with
//! no table of its own: see [`Process`] and the crate README.

#![warn(unreachable_pub, clippy::wildcard_imports)]
#![no_std]
#![deny(clippy::unwrap_used, clippy::expect_used)]

extern crate alloc;

mod directory;
mod file;
#[cfg(feature = "graphics")]
mod graphics;
mod iterator;
mod metadata;
#[cfg(feature = "network")]
mod network;
mod network_types;
mod poll;
mod process;
mod registry;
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
mod runner;
mod startup;
#[cfg(feature = "network")]
pub use network::{
    xila_network_close, xila_network_resolve, xila_tcp_accept, xila_tcp_close, xila_tcp_connect,
    xila_tcp_listen, xila_tcp_listener_close, xila_tcp_local_address, xila_tcp_peer_address,
    xila_tcp_receive, xila_tcp_send, xila_tcp_shutdown, xila_udp_bind, xila_udp_close,
    xila_udp_receive_from, xila_udp_send_to,
};
pub use network_types::{
    Network, NetworkAddress, Tcp, TcpListener, Udp, XILA_ADDRESS_IPV4, XILA_ADDRESS_IPV6,
    XILA_NETWORK_CONNECT, XILA_NETWORK_LISTEN, XILA_NETWORK_RESOLVE, XILA_SHUTDOWN_WRITE,
};
mod random;
mod status;
mod threads;

#[allow(
    dead_code,
    unreachable_pub,
    reason = "generated guest ABI layout checks"
)]
mod guest_bindings {
    include!(concat!(env!("OUT_DIR"), "/bindings.rs"));
}
mod time;
mod version;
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
pub use threads::drive_process;
pub use threads::{
    Condition, Mutex, ThreadEntry, ThreadLibc, XILA_MUTEX_RECURSIVE, XILA_MUTEX_TRY,
    XILA_THREAD_KEYS_MAX, XILA_THREAD_STACK_MAX, XILA_THREAD_STACK_MIN, xila_condition_destroy,
    xila_condition_init, xila_condition_notify, xila_condition_wait, xila_mutex_destroy,
    xila_mutex_init, xila_mutex_lock, xila_mutex_unlock, xila_thread_current, xila_thread_detach,
    xila_thread_exit, xila_thread_has_workers, xila_thread_join, xila_thread_key_create,
    xila_thread_key_delete, xila_thread_libc, xila_thread_spawn, xila_thread_stop_others,
    xila_thread_tls_get, xila_thread_tls_set, xila_thread_yield,
};

pub use directory::{
    Directory, XILA_DIRECTORY_NO_FOLLOW, XILA_REMOVE_DIRECTORY, XILA_REMOVE_DIRECTORY_ONLY,
    XILA_RIGHT_READ, XILA_RIGHT_WRITE, xila_directory_close, xila_directory_create,
    xila_directory_open, xila_directory_remove, xila_directory_rename,
};
pub use file::{
    File, XILA_CONTROL_BYTES_AVAILABLE, XILA_CONTROL_GET_FILE_FLAGS, XILA_CONTROL_SET_FILE_FLAGS,
    XILA_OPEN_APPEND, XILA_OPEN_CREATE, XILA_OPEN_EXCLUSIVE, XILA_OPEN_NO_FOLLOW,
    XILA_OPEN_NON_BLOCKING, XILA_OPEN_READ, XILA_OPEN_TRUNCATE, XILA_OPEN_WRITE,
    XILA_PIPE_CAPACITY, XILA_SEEK_CURRENT, XILA_SEEK_END, XILA_SEEK_START, xila_file_close,
    xila_file_control, xila_file_duplicate, xila_file_flush, xila_file_is_terminal, xila_file_open,
    xila_file_read, xila_file_read_at, xila_file_seek, xila_file_set_size, xila_file_write,
    xila_file_write_at, xila_pipe_create,
};
#[cfg(feature = "graphics")]
pub use graphics::xila_graphics_call;
pub use iterator::{
    DirectoryIterator, xila_directory_iterator_close, xila_directory_iterator_next,
    xila_directory_iterator_open, xila_directory_iterator_rewind,
};
pub use metadata::{
    Statistics, XILA_KIND_BLOCK_DEVICE, XILA_KIND_CHARACTER_DEVICE, XILA_KIND_DIRECTORY,
    XILA_KIND_FILE, XILA_KIND_PIPE, XILA_KIND_SOCKET, XILA_KIND_SYMLINK, XILA_STATISTICS_NO_FOLLOW,
    xila_directory_get_statistics, xila_file_get_statistics,
};
pub use poll::{
    PollEntry, XILA_POLL_DIRECTORY, XILA_POLL_ERR, XILA_POLL_FILE, XILA_POLL_HUP, XILA_POLL_IGNORE,
    XILA_POLL_IN, XILA_POLL_NVAL, XILA_POLL_OUT, XILA_POLL_TCP, XILA_POLL_TCP_LISTENER,
    XILA_POLL_UDP, xila_poll_wait,
};
pub use process::{
    Child, HomeGrant, Process, ProcessHost, ProcessLaunch, Spawn, SpawnFuture, SpawnRequest,
    XILA_SPAWN_NETWORK_CONNECT, XILA_SPAWN_NETWORK_LISTEN, XILA_SPAWN_NETWORK_RESOLVE,
    XILA_WAIT_NO_HANG, xila_env_entry, xila_env_get, xila_env_remove, xila_env_set,
    xila_process_child_close, xila_process_child_id, xila_process_exit, xila_process_id,
    xila_process_parent_id, xila_process_spawn, xila_process_wait,
};
pub use random::{initialize_random, xila_random_fill};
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
pub use runner::{AnyProcessOwner, NativeEntry, ProcessOwner, drive_owned, start_process};
pub use startup::{
    __xila_current_startup, HostState, XilaLifecycle, XilaStartup, XilaString, run_main,
};
pub use status::Status;
pub use time::{
    XILA_CLOCK_MONOTONIC, XILA_CLOCK_REALTIME, initialize, xila_time_monotonic, xila_time_realtime,
    xila_time_resolution, xila_time_sleep,
};
pub use version::{XILA_VERSION_MAJOR, XILA_VERSION_MINOR};

mod api;
mod heap;
pub use api::{XILA_API, XilaApi};
pub use heap::{
    Heap, XILA_HEAP_ALIGNMENT, xila_heap_allocate, xila_heap_free, xila_heap_reallocate,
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
use stackful::{is_in_coroutine, suspend_on, suspend_on_cancellable};

/// End the running coroutine with an exit status. Callers have checked
/// `is_in_coroutine`.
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
fn exit_coroutine(status: i32) -> ! {
    // SAFETY: `xila_process_exit` released everything the process owns on this stack.
    unsafe { stackful::exit(status) }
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
use task::block_on as suspend_on;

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
use task::block_on as suspend_on_cancellable;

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
const fn is_in_coroutine() -> bool {
    false
}

/// Targets without stack switching never reach this: they are never in a coroutine.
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
fn exit_coroutine(_: i32) -> ! {
    unreachable!("exit outside a coroutine")
}

/// The one shared, non-generic `suspend_on` instantiation for unit-output futures.
/// Sleep and random fill both go through it so the generic code exists once.
#[inline(never)]
fn suspend_dynamic(future: core::pin::Pin<&mut dyn core::future::Future<Output = ()>>) {
    suspend_on(future)
}

/// Give every other ready task on the executor one turn, then resume.
///
/// Shared by `xila_thread_yield` and fallback-only polls. It reuses the non-generic
/// [`suspend_dynamic`] so a yield adds no new copy of the suspension machinery.
#[inline(never)]
fn yield_once() {
    let mut yielded = false;
    suspend_dynamic(core::pin::pin!(core::future::poll_fn(|cx| {
        if core::mem::replace(&mut yielded, true) {
            core::task::Poll::Ready(())
        } else {
            cx.waker().wake_by_ref();
            core::task::Poll::Pending
        }
    })));
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // Fixture setup may report errors through Debug.
mod tests;
