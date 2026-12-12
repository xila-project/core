//! Internal libc-style helpers for the C libraries linked into Xila.
//!
//! LVGL, LittleFS and WAMR expect a C library (`malloc`, `memcpy`, `strlen`,
//! `vsnprintf`, ...). Their Rust glue (`graphics`' LVGL hooks and
//! `little_fs`' stubs) forwards to the functions of this crate, which allocate
//! through the system `memory` manager and implement the memory and string
//! primitives.
//!
//! On targets without a C library, the crate also exports C library functions
//! by their C names (see [`c_library`] and [`format`]). It ships no header
//! and is not an application ABI. The public native ABI is
//! `xila-abi-application`.

#![warn(unreachable_pub, clippy::wildcard_imports)]
#![no_std]

extern crate alloc;

pub mod c_library;
pub mod format;
pub mod memory;
pub mod string;

#[cfg(test)]
mod tests {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    testing_support::instantiate_global_allocator!();
}
