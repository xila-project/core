//! # File System Module
//!
//! This crate provides a comprehensive file system abstraction layer for the Xila operating system.
//! It includes support for various file system operations, device management, partition handling,
//! and Master Boot Record (MBR) operations.
//!
//! ## Overview
//!
//! The File System module is designed to provide a unified interface for:
//! - File and directory operations (create, read, write, delete, etc.)
//! - Device abstraction for block devices and memory devices
//! - Partition management and MBR (Master Boot Record) support
//! - File system metadata handling (permissions, timestamps, etc.)
//! - Cross-platform file system traits
//!
//! ## Key Components
//!
//! ### File System Traits
//! - [`FileSystemOperations`] - Core trait for implementing file systems
//! - Support for POSIX-like operations with task and user isolation
//!
//! ### Device Management
//! - [`CharacterDevice`] - Character device abstraction
//! - [`BlockDevice`] - Block device abstraction
//! - [`DirectCharacterDevice`] - Context-free direct character device operations
//! - [`DirectBlockDevice`] - Context-free direct block device operations
//! - [`MemoryDevice`] - In-memory device implementation for testing
//!
//! ### Partition Support
//! - [`PartitionDevice`] - Device representing a partition on a larger device
//! - [`mbr::PartitionEntry`] - MBR partition table entry
//! - [`mbr::PartitionKind`] - Enumeration of partition types
//!
//! ### MBR (Master Boot Record)
//! - [`mbr::Mbr`] - Complete MBR structure with partition table
//! - Utilities for creating, reading, and validating MBRs
//! - Support for creating partition devices from MBR entries
//!
//! ### Fundamental Types
//! - [`Path`] - File system path representation
//! - [`io_error::Kind`] - Common I/O error kind
//! - [`Size`] - Size and position types
//! - [`Time`] - Timestamp handling
//! - [`Flags`] - File operation flags
//!
//! ## Features
//!
//! - `std` - Enables standard library support for environments that have it
//! - Default is `no_std` for embedded systems
//!
//! ## Examples
//!
//! ### Basic Device Operations
//!
//! ```rust
//! # extern crate alloc;
//! # use file_system::{MemoryDevice, DirectBaseOperations};
//!
//! // Create an in-memory device for testing
//! let device = MemoryDevice::<512>::new(1024 * 1024);
//!
//! // Write some data
//! let data = b"Hello, File System!";
//! let mut cx = core::task::Context::from_waker(core::task::Waker::noop());
//! assert_eq!(device.write(&mut cx, data, 0), core::task::Poll::Ready(Ok(data.len())));
//! ```
//!
//! ### MBR Operations
//!
//! ```rust
//! extern crate alloc;
//! use file_system::{mbr::{Mbr, PartitionKind, create_partition_device}, MemoryDevice};
//!
//! // Create a device and format it with MBR
//! let device = MemoryDevice::<512>::new(4 * 1024 * 1024);
//!
//! // Format disk with a partition
//! let partition = Mbr::format_disk_with_signature_and_partition(
//!     &device,
//!     0x12345678,
//!     PartitionKind::Xila,
//! ).unwrap();
//! ```
//!
//! ## Safety and Concurrency
//!
//! This crate is designed to be thread-safe and supports concurrent access to file systems
//! and devices. All device implementations must be `Send + Sync` and should use appropriate
//! synchronization primitives to handle concurrent access.
//!
//! ## Error Handling
//!
//! Device I/O returns `Poll<Result<T>>`; synchronous operations return [`io_error::Result<T>`].
//! The [`io_error::Kind`] enum provides comprehensive error reporting for all file system operations.

#![no_std]
#![warn(unreachable_pub, clippy::wildcard_imports)]

extern crate alloc;

#[cfg(feature = "std")]
extern crate std;

mod context;
mod devices;
mod fundamentals;
pub mod mbr;
mod operations;
mod time;

#[doc(hidden)]
pub mod __private {
    pub use shared::PlainData;
}

pub use context::Context;

pub use devices::{DummyFileSystem, MemoryDevice, PartitionDevice};
#[cfg(feature = "volume_statistics")]
pub use fundamentals::VolumeStatistics;
pub use fundamentals::{
    AccessFlags, AttributeFlags, Attributes, Block, Component, Components, ControlCommand,
    ControlCommandIdentifier, ControlDirectionFlags, CreateFlags, EXTENSION_SEPARATOR, Entry,
    Flags, Inode, Kind, Path, PathOwned, Permission, Permissions, Position, SEPARATOR, Size,
    Special, StateFlags, Statistics,
};
pub use operations::{
    AttributeOperations, BaseOperations, BlockDevice, CharacterDevice, DirectBaseOperations,
    DirectBlockDevice, DirectCharacterDevice, DirectSynchronousOperations,
    DirectoryEntryOperations, DirectoryOperations, FileOperations, FileSystemOperations,
    MountOperations, OpenDirectory, Operation, PACKAGE_NAME_PREFIX, ReadyEvents,
    SynchronousOperations, WaitQueue, Waiter, is_synchronous_probe, ready,
};
pub use operations::{block_device, character_device, mount, readiness};
pub use time::Time;
