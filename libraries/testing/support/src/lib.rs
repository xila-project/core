//! Reusable conformance tests and host test helpers.
//!
//! The memory tests only need `core` and `alloc`, so they also work in browser tests.
//!
//! This crate must not depend on `little_fs`, `graphics` or on any other crate
//! that exports `#[no_mangle]` symbols. Crates in the `environment` dependency tree
//! use it instead of `xila-testing` in their own tests: otherwise their unit-test
//! binary links a second copy of those symbols and fails. The workspace link
//! check in `ci:host-tests` (with `xila-testing/graphics`) enforces this.

#![warn(unreachable_pub, clippy::wildcard_imports)]
#![cfg_attr(not(any(target_family = "unix", target_family = "windows")), no_std)]
#![allow(clippy::disallowed_types, reason = "test helpers use host types")]

extern crate alloc;

pub mod memory_tests;

#[cfg(any(target_family = "unix", target_family = "windows"))]
mod counting_allocator;
#[cfg(any(target_family = "unix", target_family = "windows"))]
mod devices;
#[cfg(any(target_family = "unix", target_family = "windows"))]
pub mod file_system_tests;
#[cfg(any(target_family = "unix", target_family = "windows"))]
pub mod logger;
#[cfg(any(target_family = "unix", target_family = "windows"))]
mod memory_manager;
#[cfg(any(target_family = "unix", target_family = "windows"))]
mod power_cut;

#[cfg(any(target_family = "unix", target_family = "windows"))]
pub use counting_allocator::{AllocationCounts, CountingAllocator};
#[cfg(any(target_family = "unix", target_family = "windows"))]
pub use devices::{ConsoleDevice, RandomDevice, TimeDevice};
#[cfg(any(target_family = "unix", target_family = "windows"))]
pub use memory_manager::{MemoryManager, ThreadAllocations};
#[cfg(any(target_family = "unix", target_family = "windows"))]
pub use power_cut::{PowerCutDevice, check_each_power_cut};

#[cfg(any(target_family = "unix", target_family = "windows"))]
mod graphics_tests {
    use std::sync::{Mutex, MutexGuard};

    static LVGL_TEST_LOCK: Mutex<()> = Mutex::new(());

    /// Serialize host tests that use LVGL process-global state.
    pub fn lock_lvgl() -> MutexGuard<'static, ()> {
        LVGL_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(any(target_family = "unix", target_family = "windows"))]
pub use graphics_tests::lock_lvgl;

#[cfg(any(target_family = "unix", target_family = "windows"))]
#[doc(hidden)]
pub use ::memory as memory_crate;
