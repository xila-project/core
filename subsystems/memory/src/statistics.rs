/// Free space in one initialized heap region.
#[cfg(feature = "heap_statistics")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeapRegionStatistics {
    /// Zero-based index of the region in the manager.
    pub index: usize,
    /// Capabilities that the region advertises.
    pub capabilities: crate::CapabilityFlags,
    /// Minimum address and size alignment for direct memory access, in bytes.
    /// Applies only if `capabilities` contains [`crate::CapabilityFlags::DirectMemoryAccess`].
    pub dma_alignment: usize,
    /// Total free bytes in this region.
    pub free_bytes: usize,
    /// Size of the largest contiguous free block, in bytes. Zero for a full region.
    ///
    /// This is a raw span size. An allocation can require more space for alignment or rounding.
    pub largest_free_block: usize,
    /// Number of contiguous free blocks. Zero for a full region.
    pub free_block_count: usize,
}

/// Heap usage for one initialized memory region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegionStatistics {
    /// Total usable size of the heap region in bytes.
    pub size: usize,

    /// Currently used size of the heap region in bytes.
    pub used: usize,

    /// Free size of the heap region in bytes.
    pub free: usize,
}

/// Heap usage across `N` configured memory regions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statistics<const N: usize = 3> {
    /// Usage for each configured region, in region order.
    /// An uninitialized region has a value of `None`.
    pub region_stats: [Option<RegionStatistics>; N],

    /// Total size of all combined heap regions in bytes.
    pub size: usize,

    /// Current usage of the heap across all configured regions in bytes.
    pub current_usage: usize,

    /// Estimation of the max used heap in bytes.
    #[cfg(feature = "Debug")]
    pub max_usage: usize,

    /// Estimation of the total allocated bytes since initialization.
    #[cfg(feature = "Debug")]
    pub total_allocated: usize,

    /// Estimation of the total freed bytes since initialization.
    #[cfg(feature = "Debug")]
    pub total_freed: usize,
}
