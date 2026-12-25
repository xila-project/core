//! Fundamental types and structures for file system operations.
//!
//! This module contains the core data types used throughout the file system,
//! including paths, sizes, positions, metadata, permissions, and other essential
//! building blocks for file system operations.

mod attributes;
mod control;
mod entry;
mod flags;
mod identifiers;
mod kind;
mod path;
mod permission;
mod position;
mod size;
mod statistics;
#[cfg(feature = "volume_statistics")]
mod volume_statistics;

pub use attributes::{AttributeFlags, Attributes};
pub use control::{ControlCommand, ControlCommandIdentifier, ControlDirectionFlags};
pub use entry::Entry;
pub use flags::{AccessFlags, CreateFlags, Flags, StateFlags};
pub use identifiers::{EntryIdentifier, Inode};
pub use kind::Kind;
pub use path::{Component, Components, EXTENSION_SEPARATOR, Path, PathOwned, SEPARATOR};
pub use permission::{Permission, Permissions, Special};
pub use position::Position;
pub use size::Size;
pub use statistics::Statistics;
#[cfg(feature = "volume_statistics")]
pub use volume_statistics::VolumeStatistics;

/// Standard block size representation for file system operations.
///
/// This type represents a 512-byte block, which is the standard sector size
/// for most storage devices. It's used throughout the file system for
/// block-aligned operations and buffer management.
///
/// # Examples
///
/// ```rust
/// # extern crate alloc;
/// use file_system::Block;
///
/// let block = Block::default();
/// assert_eq!(block.0.len(), 512);
/// ```
#[repr(transparent)]
pub struct Block(pub [u8; 512]);

impl Default for Block {
    fn default() -> Self {
        Block([0; 512])
    }
}
