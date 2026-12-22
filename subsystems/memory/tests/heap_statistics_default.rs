//! The default `ManagerTrait::get_heap_region_statistics` reports no region.
#![cfg(feature = "heap_statistics")]

use core::ptr::NonNull;
use memory::{CapabilityFlags, Layout, ManagerTrait};

/// A manager that implements only the required methods and owns no memory.
struct EmptyManager;

impl ManagerTrait for EmptyManager {
    unsafe fn allocate(&self, _: CapabilityFlags, _: Layout) -> Option<NonNull<u8>> {
        None
    }

    unsafe fn deallocate(&self, _: NonNull<u8>, _: Layout) {}

    fn get_used(&self) -> usize {
        0
    }

    fn get_free(&self) -> usize {
        0
    }
}

#[test]
fn a_manager_without_heap_statistics_reports_no_region() {
    let manager = EmptyManager;

    assert!(manager.get_heap_region_statistics(0).is_none());
    assert!(manager.get_heap_region_statistics(1).is_none());
}
