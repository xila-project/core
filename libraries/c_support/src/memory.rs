mod allocated;
mod allocation;
mod layout;
mod manipulation;

pub use allocated::Allocated;
pub use allocation::{
    MEMORY_CAPABILITIES_ALWAYS_ACCESSIBLE, MEMORY_CAPABILITIES_DIRECT_MEMORY_ACCESS,
    MEMORY_CAPABILITIES_EXECUTE, MEMORY_CAPABILITIES_NONE, MemoryCapabilities, into_pointer,
    memory_allocate, memory_allocate_core, memory_deallocate, memory_reallocate,
};
pub use layout::CompactLayout;
pub use manipulation::{memory_compare, memory_copy, memory_move, memory_set};
