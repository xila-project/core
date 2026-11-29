//! Allocation through the system memory manager, with the C allocator
//! contract LVGL and LittleFS expect (`malloc`-style pointers carrying their
//! own metadata header, `realloc` semantics, null on failure).
//!
//! # Safety
//!
//! The functions are unsafe: pointers must come from this module, must not
//! be used after being freed, and concurrent access must be synchronized.

use core::ptr::null_mut;
use core::{ffi::c_void, ptr::NonNull};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::mutex::Mutex;
use log::warning;
use memory::CapabilityFlags;
use task::block_on;

use crate::memory::Allocated;

/// Memory capability flags requested from the memory manager.
pub type MemoryCapabilities = u8;

/// Memory can be used for code execution.
pub const MEMORY_CAPABILITIES_EXECUTE: MemoryCapabilities =
    memory::CapabilityFlags::Executable.bits();

/// Memory is accessible by DMA controllers.
pub const MEMORY_CAPABILITIES_DIRECT_MEMORY_ACCESS: MemoryCapabilities =
    memory::CapabilityFlags::DirectMemoryAccess.bits();

/// Memory stays accessible when external flash caches are disabled.
pub const MEMORY_CAPABILITIES_ALWAYS_ACCESSIBLE: MemoryCapabilities =
    memory::CapabilityFlags::AlwaysAccessible.bits();

/// No special capabilities: standard memory.
pub const MEMORY_CAPABILITIES_NONE: MemoryCapabilities = 0;

static ALLOCATION_MUTEX: Mutex<CriticalSectionRawMutex, ()> = Mutex::new(());

/// Converts a function that returns an `Option<NonNull<P>>` into a raw C-compatible pointer.
///
/// This utility function is used internally to convert Rust's safe pointer types
/// into C-compatible raw pointers. Returns `null_mut()` if the function returns `None`.
///
/// # Type Parameters
///
/// * `F` - A function that returns `Option<NonNull<P>>`
/// * `P` - The pointer type being converted
///
/// # Parameters
///
/// * `Function` - The function to execute and convert the result
///
/// # Returns
///
/// A raw C-compatible pointer, or null if the function returns `None`
pub fn into_pointer<F, P>(function: F) -> *mut c_void
where
    F: FnOnce() -> Option<NonNull<P>>,
{
    match function() {
        Some(pointer) => pointer.as_ptr() as *mut c_void,
        None => null_mut(),
    }
}

/// Deallocates a previously allocated memory block.
///
/// This function frees memory that was previously allocated using `memory_allocate`
/// or `memory_reallocate`. It's safe to call this function with a null pointer.
///
/// # Safety
///
/// - The pointer must have been returned by a previous call to `memory_allocate`
///   or `memory_reallocate`
/// - The pointer must not be used after this function returns
///
/// # Parameters
///
/// * `Pointer` - Pointer to the memory block to deallocate, or null
///
/// # Examples
///
/// ```text
/// void* ptr = memory_allocate(NULL, 1024, 8, 0);
/// memory_deallocate(ptr); // Free the memory
/// memory_deallocate(NULL); // Safe - ignored
/// ```
pub unsafe fn memory_deallocate(pointer: *mut c_void) {
    let _lock = block_on(ALLOCATION_MUTEX.lock());

    let allocated = match unsafe { Allocated::from_user_pointer(pointer as *mut u8) } {
        Some(alloc) => alloc,
        None => {
            return;
        }
    };

    let layout = allocated.get_layout().unwrap();
    let base_pointer = allocated.get_base_pointer();

    unsafe {
        memory::global_manager().deallocate(base_pointer, layout);
    }
}

/// Reallocates a memory block to a new size.
///
/// This function changes the size of a previously allocated memory block. If the new size
/// is larger, the additional memory is uninitialized. If the new size is smaller, the
/// excess memory is freed. The original data is preserved up to the minimum of the old
/// and new sizes. The platform resizes the block in place when it can, and a shrink that keeps
/// the alignment and DMA constraints can stay in place. Growth follows the platform's placement
/// policy and always preserves the capability flags requested at allocation time. If no suitable
/// region can serve the new size and alignment, reallocation fails and the old block is unchanged.
///
/// # Safety
///
/// - If `Pointer` is not null, it must have been returned by a previous call to
///   `memory_allocate` or `memory_reallocate`
/// - Use the returned pointer after a successful resize
/// - A non-null original pointer remains valid only if a nonzero resize fails
///
/// # Parameters
///
/// * `Pointer` - Pointer to the memory block to reallocate, or null for new allocation
/// * `Size` - New size in bytes (0 is equivalent to deallocation). On 32-bit
///   targets a block, including its header and padding, is limited to 32 MiB.
///
/// # Returns
///
/// - Pointer to the reallocated memory block
/// - Null if allocation fails or if size is 0
/// - If `Pointer` is null and `Size` is nonzero, allocates with default alignment
///
/// # Examples
///
/// ```text
/// // Allocate initial memory
/// void* ptr = memory_reallocate(NULL, 1024);
///
/// // Expand the memory
/// ptr = memory_reallocate(ptr, 2048);
///
/// // Shrink the memory
/// ptr = memory_reallocate(ptr, 512);
///
/// // Free the memory
/// memory_reallocate(ptr, 0);
/// ```
pub unsafe fn memory_reallocate(pointer: *mut c_void, size: usize) -> *mut c_void {
    if size == 0 {
        // Deallocation takes the allocation mutex itself and accepts null.
        unsafe { memory_deallocate(pointer) };
        return null_mut();
    }

    let _lock = block_on(ALLOCATION_MUTEX.lock());

    unsafe {
        let pointer = pointer as *mut u8;

        let allocated = match Allocated::from_user_pointer(pointer) {
            Some(alloc) => alloc,
            None => {
                drop(_lock);
                //trace!("memory_reallocate called with null pointer, allocating new memory of size: {}", size);
                return memory_allocate_core(size);
            }
        };

        let old_layout = allocated.get_layout().unwrap();
        let Some(new_layout) = Allocated::get_layout_for_allocation(size, old_layout.align())
        else {
            return null_mut();
        };
        let capabilities = allocated.get_capabilities();

        let pointer = memory::global_manager().reallocate(
            capabilities,
            allocated.get_base_pointer(),
            old_layout,
            new_layout.size(),
        );

        let Some(allocated) = Allocated::from_layout(pointer, &new_layout, capabilities) else {
            return null_mut();
        };

        allocated.get_user_pointer() as *mut c_void
    }
}

/// Allocates a memory block with specified properties.
///
/// This function allocates a block of memory with the specified size, alignment,
/// and capabilities. The memory is uninitialized and must be properly initialized
/// before use.
///
/// # Safety
///
/// This function is unsafe because:
/// - The returned memory is uninitialized
/// - The caller must ensure proper deallocation
/// - The hint address, if provided, must be a valid memory address
///
/// # Parameters
///
/// * `Hint_address` - Preferred memory address (hint only, may be ignored), or null
/// * `Size` - Size of the memory block in bytes. On 32-bit targets a block,
///   including its header and padding, is limited to 32 MiB.
/// * `Alignment` - Required memory alignment in bytes (must be a power of 2)
/// * `Capabilities` - Memory capabilities flags (see `memory_capabilities_*` constants)
///
/// # Returns
///
/// - Pointer to the allocated memory block
/// - Null if allocation fails
///
/// # Errors
///
/// Returns null if:
/// - Insufficient memory available
/// - Invalid alignment (not a power of 2)
/// - Requested capabilities not supported
/// - Size is too large
///
/// # Examples
///
/// ```text
/// // Allocate 1024 bytes with 8-byte alignment
/// void* ptr = memory_allocate(NULL, 1024, 8, memory_capabilities_none);
///
/// // Allocate executable memory for code
/// void* code_ptr = memory_allocate(NULL, 4096, 4096, MEMORY_CAPABILITIES_EXECUTE);
///
/// // Allocate DMA-capable memory
/// void* dma_ptr = memory_allocate(NULL, 2048, 32, memory_capabilities_direct_memory_access);
/// ```
pub unsafe fn memory_allocate(
    _: *mut c_void,
    size: usize,
    alignment: usize,
    capabilities: MemoryCapabilities,
) -> *mut c_void {
    let _lock = block_on(ALLOCATION_MUTEX.lock());

    //trace!(
    //    "memory_allocate called with Size: {size}, Alignment: {alignment}, Capabilities: {capabilities:?}"
    //);

    let Some(layout) = Allocated::get_layout_for_allocation(size, alignment) else {
        return null_mut();
    };

    let capabilities = match CapabilityFlags::from_bits(capabilities) {
        Some(flags) => flags,
        None => {
            warning!(
                "memory_allocate called with invalid capabilities: {capabilities:?}, ignoring"
            );
            CapabilityFlags::empty()
        }
    };

    let pointer = unsafe { memory::global_manager().allocate(capabilities, layout) };

    let Some(allocated) = (unsafe { Allocated::from_layout(pointer, &layout, capabilities) })
    else {
        return null_mut();
    };

    allocated.get_user_pointer() as *mut c_void
}

/// Allocates a memory block with default properties.
///
/// # Safety
/// This function is unsafe because it dereferences raw pointers.
pub unsafe fn memory_allocate_core(size: usize) -> *mut c_void {
    //trace!("memory_allocate_core called with Size: {size}");
    unsafe {
        memory_allocate(
            null_mut(),
            size,
            align_of::<usize>(), // Use usize alignment for general-purpose allocations
            MEMORY_CAPABILITIES_NONE,
        )
    }
}

#[cfg(test)]
mod tests;
