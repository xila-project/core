//! Stackful, executor-affine native coroutines. See README.md for the safety contract.
#![warn(unreachable_pub, clippy::wildcard_imports)]
#![no_std]
#![cfg_attr(
    all(
        target_arch = "xtensa",
        any(stackful_fp_control, feature = "stack-high-water-mark")
    ),
    feature(asm_experimental_arch)
)]

extern crate alloc;
#[cfg(target_os = "linux")]
extern crate std;

#[cfg(target_arch = "wasm32")]
compile_error!("stackful: Wasm cannot switch native stacks");
#[cfg(not(any(
    target_arch = "x86_64",
    target_arch = "aarch64",
    target_arch = "arm",
    target_arch = "riscv32",
    target_arch = "xtensa",
    target_arch = "wasm32"
)))]
compile_error!("stackful: unsupported architecture");
#[cfg(all(not(target_os = "linux"), not(target_os = "none")))]
compile_error!("stackful: supported operating systems are Linux and bare metal");

#[cfg(all(
    any(
        target_arch = "x86_64",
        target_arch = "aarch64",
        target_arch = "arm",
        target_arch = "riscv32",
        target_arch = "xtensa"
    ),
    any(target_os = "linux", target_os = "none")
))]
mod runtime;
#[cfg(all(
    any(
        target_arch = "x86_64",
        target_arch = "aarch64",
        target_arch = "arm",
        target_arch = "riscv32",
        target_arch = "xtensa"
    ),
    any(target_os = "linux", target_os = "none")
))]
pub use runtime::{
    Cancelled, CoreIdProvider, Coroutine, DEFAULT_MIN_STACK_SIZE, JoinHandle, MAX_CORES,
    MIN_STACK_SIZE, Stack, StackAllocateFn, StackAllocator, StackDeallocateFn, TLS_SLOTS, TlsError,
    control_allocation_size, drive, exit, is_in_coroutine, native_context, set_core_id_provider,
    set_native_context, set_stack_allocator, spawn, spawn_with_driver, spawn_with_result,
    suspend_on, suspend_on_cancellable, tls_get, tls_set,
};

#[cfg(all(feature = "crash", target_arch = "xtensa", target_os = "none"))]
pub use runtime::{StackBounds, current_stack_bounds};
