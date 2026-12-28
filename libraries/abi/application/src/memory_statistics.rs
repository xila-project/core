use crate::Status;
use crate::metadata::{validate_output, write_output};
use core::mem::size_of;

/// Total and free bytes of the memory that all tasks of the device allocate from.
///
/// The free bytes can be in several blocks, so a smaller allocation can fail. Another
/// task can allocate immediately after the call. Handle XILA_STATUS_OUT_OF_MEMORY.
/// Versioned output: initialize size to sizeof(XilaMemoryStatistics) before each call.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemoryStatistics {
    pub size: u32,
    /// Bytes of all the memory regions, for example the internal and the external memory.
    pub total_size: usize,
    pub free_size: usize,
}

/// Size of the first version. It never changes: later fields are appended.
const FIRST_SIZE: u32 = 3 * size_of::<usize>() as u32;

/// Read the total and the free memory of the device. No capability is necessary.
/// # Safety
/// A non-null output must be aligned, initialized with size and writable for it.
pub(crate) unsafe extern "C" fn xila_memory_statistics(output: *mut MemoryStatistics) -> Status {
    // SAFETY: the caller initialized the size of a non-null output.
    if let Err(error) = unsafe { validate_output(output, FIRST_SIZE) } {
        return error;
    }
    let manager = memory::global_manager();
    let value = MemoryStatistics {
        size: size_of::<MemoryStatistics>() as u32,
        total_size: manager.get_total_size(),
        free_size: manager.get_free(),
    };
    // SAFETY: the output is valid, and the caller guarantees its declared size.
    unsafe { write_output(output, &value) };
    Status::Ok
}
