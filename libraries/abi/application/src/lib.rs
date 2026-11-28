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
pub use network::*;
pub use network_types::*;
mod random;
mod status;
mod threads;

#[allow(dead_code)]
mod guest_bindings {
    include!(concat!(env!("OUT_DIR"), "/bindings.rs"));
}
mod time;
mod version;
pub use threads::*;

pub use directory::*;
pub use file::*;
#[cfg(feature = "graphics")]
pub use graphics::xila_graphics_call;
pub use iterator::*;
pub use metadata::*;
pub use poll::*;
pub use process::*;
pub use random::*;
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
pub use runner::*;
pub use startup::*;
pub use status::*;
pub use time::*;
pub use version::*;

mod api;
mod heap;
pub use api::{XILA_API, XilaApi};
pub use heap::*;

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
