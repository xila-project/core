#![no_std]
#![warn(unreachable_pub, clippy::wildcard_imports)]

extern crate alloc;

mod capability;
mod heap;
mod r#macro;
mod manager;
pub mod protection;
mod region_manager;
mod statistics;
mod r#trait;
pub mod utilities;

pub use capability::CapabilityFlags;
pub use manager::{Manager, global_manager};
pub use region_manager::{RegionDescriptor, RegionManager};
pub use statistics::{RegionStatistics, Statistics};
pub use r#trait::ManagerTrait;

pub type Layout = core::alloc::Layout;
