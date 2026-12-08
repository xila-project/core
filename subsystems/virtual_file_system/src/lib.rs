#![no_std]
#![warn(unreachable_pub, clippy::wildcard_imports)]

extern crate alloc;

mod cooperative;
mod cursor;
mod directory;
mod file;
mod file_system;
pub mod hierarchy;
mod home;
mod item;
mod r#macro;
mod operation;
mod pipe;
mod readiness;
mod synchronous_directory;
mod synchronous_file;

pub use cooperative::YieldSuppression;
pub use directory::Directory;
pub use file::{File, FileControlIterator};
pub use file_system::{
    AccessTimePolicy, DirectoryCapability, MountOptions, RemovalMode, VirtualFileSystem,
    initialize, initialize_with_options,
};
#[cfg(feature = "storage-format")]
pub use file_system::{FormatFunction, FormatOutcome, FormatTarget};
pub use item::ItemStatic;
pub use pipe::PIPE_BUF;
pub use readiness::FileReadiness;
pub use synchronous_directory::SynchronousDirectory;
pub use synchronous_file::SynchronousFile;

// The local `file_system` module hides the crate of the same name: use an absolute path.
use ::file_system::Flags;
use io_error::Result;

// Give the mount macros a concrete result type, including for an empty list.
#[doc(hidden)]
pub const fn mount_success() -> io_error::Result<()> {
    Ok(())
}

fn blocking_operation<O>(_flags: Flags, operation: impl FnOnce() -> Result<O>) -> Result<O> {
    operation()
}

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
use stackful::{suspend_on, suspend_on_cancellable};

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
use task::{block_on as suspend_on, block_on as suspend_on_cancellable};
