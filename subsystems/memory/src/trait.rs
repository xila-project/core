use core::ptr::NonNull;

use crate::{CapabilityFlags, Layout};

/// Trait that defines the interface for memory allocators in the Xila system.
///
/// Implementors of this trait can be used to manage memory allocation and deallocation
/// operations with specific capabilities. The trait provides the foundation for
/// custom memory allocation strategies.
///
/// # Safety
///
/// All methods in this trait are unsafe because they deal with raw memory and can
/// cause undefined behavior if used incorrectly, such as:
/// - Deallocating memory that wasn't allocated with the same allocator
/// - Using memory after it has been deallocated
/// - Deallocating the same memory multiple times
pub trait ManagerTrait: Send + Sync {
    /// Allocates memory with the specified capabilities and layout.
    ///
    /// # Parameters
    /// * `Capabilities` - Specific requirements for the allocation
    /// * `Layout` - Size and alignment requirements for the allocation
    ///
    /// # Returns
    /// A pointer to the allocated memory, where the protection is set to [`crate::protection::Protection::READ`], or a null pointer if allocation failed.
    ///
    /// # Safety
    /// This function is unsafe because the caller must ensure that:
    /// - The returned memory is properly initialized before use
    /// - The memory is properly deallocated when no longer needed
    unsafe fn allocate(&self, capabilities: CapabilityFlags, layout: Layout)
    -> Option<NonNull<u8>>;

    /// Deallocates memory previously allocated by this allocator.
    ///
    /// # Parameters
    /// * `Pointer` - Pointer to the memory to deallocate
    /// * `Layout` - The layout that was used to allocate the memory
    ///
    /// # Safety
    /// This function is unsafe because the caller must ensure that:
    /// - The pointer was allocated by this allocator
    /// - The layout matches the one used for allocation
    /// - The memory is not used after deallocation
    /// - The memory is not deallocated multiple times
    unsafe fn deallocate(&self, pointer: NonNull<u8>, layout: Layout);

    /// Changes the size or alignment of a previously allocated memory block.
    ///
    /// On success, the contents are preserved up to the smaller of the two sizes.
    /// On failure, the original allocation remains valid.
    ///
    /// The allocator may move the block according to its ordinary placement policy,
    /// subject to the original capability requirements.
    ///
    /// # Safety
    ///
    /// - `old_pointer` must refer to a live allocation from this manager with `old_layout`
    ///   and the original `capabilities`.
    /// - On success, access the allocation through the returned pointer and `new_layout`.
    unsafe fn reallocate(
        &self,
        capabilities: CapabilityFlags,
        old_pointer: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
    ) -> Option<NonNull<u8>> {
        if new_layout.size() == 0 {
            return None;
        }
        let new_pointer = unsafe { self.allocate(capabilities, new_layout) }?;

        // Copy the old data to the new memory

        let old_size = old_layout.size();
        let new_size = new_layout.size();
        if old_size > 0 && new_size > 0 {
            let old_ptr = old_pointer.as_ptr();
            let new_ptr = new_pointer.as_ptr();
            let copy_size = core::cmp::min(old_size, new_size);

            // Check if memory regions overlap
            let old_end = old_ptr.wrapping_add(old_size);
            let new_end = new_ptr.wrapping_add(new_size);
            let overlaps = (old_ptr < new_end) && (new_ptr < old_end);

            if overlaps {
                // Use copy for overlapping regions (handles overlap correctly)
                unsafe { core::ptr::copy(old_ptr, new_ptr, copy_size) };
            } else {
                // Use copy_nonoverlapping for non-overlapping regions (faster)
                unsafe { core::ptr::copy_nonoverlapping(old_ptr, new_ptr, copy_size) };
            }
        }
        // Deallocate the old memory
        unsafe { self.deallocate(old_pointer, old_layout) };

        Some(new_pointer)
    }

    /// Returns the amount of memory currently used in this allocator.
    ///
    /// # Returns
    /// The number of bytes currently allocated.
    fn get_used(&self) -> usize;

    /// Returns the amount of memory currently available in this allocator.
    ///
    /// # Returns
    /// The number of bytes available for allocation.
    fn get_free(&self) -> usize;

    /// Returns the total size of the memory managed by this allocator.
    ///
    /// # Returns
    /// The total number of bytes managed by the allocator.
    fn get_total_size(&self) -> usize {
        self.get_used() + self.get_free()
    }

    /// Returns statistics for the first initialized region at or after `start_index`.
    ///
    /// Start at zero and pass the returned index plus one to get the next region.
    /// Returns `None` if no region remains or the allocator does not support this query.
    /// Each call takes a separate snapshot.
    ///
    /// An implementation can hold a critical section while it visits each free block in the
    /// selected region. The time in the critical section can grow with the free block count.
    #[cfg(feature = "heap_statistics")]
    fn get_heap_region_statistics(
        &self,
        _start_index: usize,
    ) -> Option<crate::HeapRegionStatistics> {
        None
    }

    /// Flushes the instruction cache for a specific memory region.
    ///
    /// This method ensures that any cached instructions in the specified memory
    /// region are synchronized with main memory. This is particularly important
    /// on architectures with separate instruction and data caches when code
    /// has been modified at runtime.
    ///
    /// # Parameters
    /// * `Address` - Pointer to the start of the memory region to flush
    /// * `Size` - Size in bytes of the memory region to flush
    ///
    /// # Note
    /// The default implementation does nothing and can be overridden by specific
    /// allocators that need to handle instruction cache management.
    fn flush_instruction_cache(&self, _address: NonNull<u8>, _size: usize) {
        // Default implementation does nothing, can be overridden by specific allocators
    }

    /// Flushes the data cache to ensure memory coherency.
    ///
    /// This method ensures that any cached data is written back to main memory
    /// and that the cache is synchronized. This is important for maintaining
    /// memory coherency, especially in multi-core systems or when dealing with
    /// memory-mapped I/O operations.
    ///
    /// # Note
    /// The default implementation does nothing and can be overridden by specific
    /// allocators that need to handle data cache management.
    fn flush_data_cache(&self) {
        // Default implementation does nothing, can be overridden by specific allocators
    }

    /// Returns the page size used by this memory allocator.
    ///
    /// The page size is the smallest unit of memory that can be allocated
    /// by the underlying memory management system. This information is useful
    /// for optimizing memory allocation patterns and understanding alignment
    /// requirements.
    ///
    /// # Returns
    /// The page size in bytes used by this allocator.
    ///
    /// # Note
    /// The default implementation returns 4096 bytes (4 KiB), which is a common
    /// page size on many architectures. Specific allocators can override this
    /// to return the actual page size of their underlying memory management system.
    fn get_page_size(&self) -> usize {
        // Default implementation returns a common page size, can be overridden by specific allocators
        4096 // 4 KiB is a common page size
    }
}
