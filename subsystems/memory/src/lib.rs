//! Heap allocation for Xila.
//!
//! [`RegionManager`] allocates from fixed memory regions with different
//! capabilities. [`Manager`] adapts a memory manager to the Rust global
//! allocator interface.

#![no_std]
#![warn(missing_docs, unreachable_pub, clippy::wildcard_imports)]

extern crate alloc;

mod capability;
mod heap;
mod r#macro;
mod manager;
pub mod protection;
mod region_manager;
mod statistics;
mod r#trait;
/// Helpers for memory sizes.
pub mod utilities;

pub use capability::CapabilityFlags;
pub use manager::{Manager, global_manager};
pub use region_manager::{RegionDescriptor, RegionManager};
#[cfg(feature = "heap_statistics")]
pub use statistics::HeapRegionStatistics;
pub use statistics::{RegionStatistics, Statistics};
pub use r#trait::ManagerTrait;

/// Size and alignment requirements for a memory allocation.
pub type Layout = core::alloc::Layout;
