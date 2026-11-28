// This suite is an integration test on purpose. `testing_support` depends on the
// `memory` library, so a unit test in `src/` would see a second `memory` crate
// whose `RegionManager` does not implement the `ManagerTrait` of the suite.
use memory::{CapabilityFlags, RegionDescriptor, RegionManager};

fn build_test_manager() -> RegionManager<2> {
    let internal = Box::leak(Box::<[u8]>::new_uninit_slice(2 * 1024 * 1024));
    let external = Box::leak(Box::<[u8]>::new_uninit_slice(2 * 1024 * 1024));

    let manager = RegionManager::new(
        [
            RegionDescriptor::new(
                CapabilityFlags::DirectMemoryAccess | CapabilityFlags::AlwaysAccessible,
            ),
            RegionDescriptor::new(CapabilityFlags::Executable),
        ],
        Some(4096),
    );
    assert!(manager.init_region_from_slice(0, internal));
    assert!(manager.init_region_from_slice(1, external));
    manager
}

testing_support::implement_memory_manager_tests!(
    [#[test]], build_test_manager(),
    capabilities = CapabilityFlags::all()
);
