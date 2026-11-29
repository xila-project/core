// - Dependencies
use crate::TaskIdentifier;

// - Submodules
mod lifecycle;
mod metadata;
mod metrics;
mod properties;
mod registration;
mod relationships;
mod signals;
mod spawner;
mod utilities;

#[cfg(test)]
mod tests;

// - Re-exports

pub(crate) use metadata::Metadata;
pub use metadata::TaskAuthority;
pub use spawner::SpawnerIdentifier;

// Manager module - core Manager structure and initialization

#[cfg(any(test, feature = "test_harness"))]
use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, rwlock::RwLock};

/// Backing storage for a task and its scheduler and timer queue links.
/// A platform can place these slots in RAM that supports atomic operations.
pub struct TaskSlot(embassy_executor::raw::TaskStorage<lifecycle::TaskFuture>);

impl Default for TaskSlot {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskSlot {
    /// Create an empty slot.
    pub const fn new() -> Self {
        Self(embassy_executor::raw::TaskStorage::new())
    }
}

pub(crate) struct Inner {
    next_generation: u64,
    root_established: bool,
    pub(crate) tasks: BTreeMap<TaskIdentifier, Metadata>,
    pub(crate) identifiers: BTreeMap<usize, TaskIdentifier>,
    slots: alloc::vec::Vec<&'static embassy_executor::raw::TaskStorage<lifecycle::TaskFuture>>,
    static_slots: &'static [TaskSlot],
    /// Poll counters of each slot, at the same index.
    #[cfg(feature = "metrics")]
    counters: alloc::vec::Vec<&'static crate::metrics::TaskCounters>,
    maximum_tasks: usize,
}

/// A manager for tasks.
pub struct Manager(
    pub(crate) RwLock<CriticalSectionRawMutex, Inner>,
    embassy_sync::blocking_mutex::Mutex<
        CriticalSectionRawMutex,
        core::cell::RefCell<BTreeMap<usize, spawner::SpawnerState>>,
    >,
);

#[cfg(any(test, feature = "test_harness"))]
static TEST_MANAGER: embassy_sync::once_lock::OnceLock<&'static Manager> =
    embassy_sync::once_lock::OnceLock::new();

#[cfg(any(test, feature = "test_harness"))]
static TEST_MANAGER_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(any(test, feature = "test_harness"))]
/// Return the lock that serializes tests that use the shared test manager.
pub fn test_lock() -> &'static std::sync::Mutex<()> {
    &TEST_MANAGER_LOCK
}

#[cfg(any(test, feature = "test_harness"))]
#[doc(hidden)]
pub fn test_manager() -> &'static Manager {
    TEST_MANAGER.get_or_init(|| Box::leak(Box::new(Manager::new())))
}

#[cfg(any(test, feature = "test_harness"))]
#[doc(hidden)]
pub fn reset_test_manager() -> &'static Manager {
    let manager = test_manager();
    let mut inner = embassy_futures::block_on(manager.0.write());
    inner.tasks.clear();
    inner.root_established = false;
    inner.identifiers.clear();
    manager.1.lock(|spawners| spawners.borrow_mut().clear());
    drop(inner);
    manager
}

#[cfg(any(test, feature = "test_harness"))]
/// Return the shared test manager. This function is the same as [`get_instance`].
pub fn initialize() -> &'static Manager {
    test_manager()
}

#[cfg(any(test, feature = "test_harness"))]
/// Return the shared test manager, which is created at the first call.
pub fn get_instance() -> &'static Manager {
    test_manager()
}

impl Default for Manager {
    fn default() -> Self {
        Self::new()
    }
}

impl Manager {
    /// Identifier of the root task. The value is 0.
    pub const ROOT_TASK_IDENTIFIER: TaskIdentifier = TaskIdentifier::new(0);

    /// Create a new task manager instance,
    /// create a root task and register current thread as the root task main thread.
    pub const fn new() -> Self {
        Self::with_maximum_tasks(256)
    }

    /// Bound retained Embassy storage by peak concurrency (including the root).
    pub const fn with_maximum_tasks(maximum_tasks: usize) -> Self {
        Self::with_slots(maximum_tasks, &[])
    }

    /// Use the platform's slots instead of allocating scheduler storage on
    /// the heap. The number of slots limits peak concurrency, including the
    /// root task. Use a distinct array for each manager.
    pub const fn with_static_slots(slots: &'static [TaskSlot]) -> Self {
        Self::with_slots(slots.len(), slots)
    }

    const fn with_slots(maximum_tasks: usize, static_slots: &'static [TaskSlot]) -> Self {
        Manager(
            RwLock::new(Inner {
                next_generation: 0,
                root_established: false,
                tasks: BTreeMap::new(),
                identifiers: BTreeMap::new(),
                slots: alloc::vec::Vec::new(),
                static_slots,
                #[cfg(feature = "metrics")]
                counters: alloc::vec::Vec::new(),
                maximum_tasks,
            }),
            embassy_sync::blocking_mutex::Mutex::new(core::cell::RefCell::new(BTreeMap::new())),
        )
    }
}
