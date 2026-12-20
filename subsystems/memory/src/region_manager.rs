use core::{
    cell::RefCell,
    mem::MaybeUninit,
    ptr::{NonNull, copy_nonoverlapping},
};

use critical_section::Mutex;

use crate::{
    CapabilityFlags, Layout, ManagerTrait, RegionStatistics, Statistics,
    heap::{BLOCK_ALIGN, Heap, MIN_BLOCK, Resize},
};

/// Configuration metadata for a single static memory region managed by [`RegionManager`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegionDescriptor {
    /// Capabilities provided by allocations placed in this region.
    capabilities: CapabilityFlags,
    /// Minimum alignment (for both pointer address and allocation size) required when serving
    /// [`CapabilityFlags::DirectMemoryAccess`] allocations from this region.
    ///
    /// A value of `1` imposes no extra DMA cache-line alignment constraint beyond the caller's
    /// [`Layout`].
    dma_alignment_shift: u8,
}

impl RegionDescriptor {
    /// Creates a region descriptor with the given capability flags and no extra DMA alignment
    /// constraint (`dma_alignment = 1`).
    pub const fn new(capabilities: CapabilityFlags) -> Self {
        Self {
            capabilities,
            dma_alignment_shift: 0,
        }
    }

    /// Sets the minimum address and size alignment required when serving
    /// [`CapabilityFlags::DirectMemoryAccess`] allocations from this region.
    ///
    /// # Panics
    ///
    /// Panics if `dma_alignment` is not a power of two.
    pub const fn with_dma_alignment(mut self, dma_alignment: usize) -> Self {
        assert!(
            dma_alignment.is_power_of_two(),
            "DMA alignment must be a power of two"
        );
        self.dma_alignment_shift = dma_alignment.trailing_zeros() as u8;
        self
    }
}

struct Region {
    heap: Heap,
    descriptor: RegionDescriptor,
}

impl Region {
    const fn new(descriptor: RegionDescriptor) -> Self {
        Self {
            heap: Heap::empty(),
            descriptor,
        }
    }

    fn is_empty(&self) -> bool {
        self.heap.size() == 0
    }

    fn dma_alignment(&self) -> usize {
        1usize << self.descriptor.dma_alignment_shift
    }

    fn supports(&self, capabilities: CapabilityFlags, layout: Layout) -> bool {
        if self.is_empty() || !self.descriptor.capabilities.contains(capabilities) {
            return false;
        }

        if capabilities.contains(CapabilityFlags::DirectMemoryAccess) {
            let alignment = self.dma_alignment();
            return layout.align() >= alignment && layout.size().is_multiple_of(alignment);
        }

        true
    }

    fn contains(&self, pointer: NonNull<u8>, layout: Layout) -> bool {
        if self.is_empty() {
            return false;
        }

        let start = self.heap.bottom() as usize;
        let end = self.heap.top() as usize;
        let ptr = pointer.as_ptr() as usize;

        ptr >= start
            && ptr
                .checked_add(layout.size())
                .is_some_and(|ptr_end| ptr_end <= end)
    }

    fn statistics(&self) -> Option<RegionStatistics> {
        if self.is_empty() {
            return None;
        }

        Some(RegionStatistics {
            size: self.heap.size(),
            used: self.heap.used(),
            free: self.heap.free(),
        })
    }
}

#[cfg(feature = "Debug")]
struct InternalStats {
    max_usage: usize,
    total_allocated: usize,
    total_freed: usize,
}

#[cfg(feature = "Debug")]
impl InternalStats {
    const fn new() -> Self {
        Self {
            max_usage: 0,
            total_allocated: 0,
            total_freed: 0,
        }
    }
}

struct RegionManagerInner<const N: usize> {
    regions: [Region; N],
    large_allocation_threshold: usize,
    #[cfg(feature = "Debug")]
    stats: InternalStats,
}

impl<const N: usize> RegionManagerInner<N> {
    fn total_used(&self) -> usize {
        self.regions.iter().map(|region| region.heap.used()).sum()
    }

    fn allocate_from_region(
        region: &mut Region,
        capabilities: CapabilityFlags,
        layout: Layout,
    ) -> Option<NonNull<u8>> {
        if !region.supports(capabilities, layout) {
            return None;
        }
        region.heap.allocate(layout)
    }

    /// Index of the region that owns the live block `pointer` of `layout`.
    ///
    /// # Panics
    ///
    /// Panics if no region owns the block.
    fn region_index(&self, pointer: NonNull<u8>, layout: Layout) -> usize {
        self.regions
            .iter()
            .position(|region| region.contains(pointer, layout))
            .expect("Pointer does not belong to any managed memory region")
    }

    #[cfg(feature = "Debug")]
    fn record_usage_change(&mut self, used_before: usize) {
        let used_after = self.total_used();
        if used_after >= used_before {
            let delta = used_after - used_before;
            self.stats.total_allocated = self.stats.total_allocated.saturating_add(delta);
            if used_after > self.stats.max_usage {
                self.stats.max_usage = used_after;
            }
        } else {
            let delta = used_before - used_after;
            self.stats.total_freed = self.stats.total_freed.saturating_add(delta);
        }
    }

    fn allocate(&mut self, capabilities: CapabilityFlags, layout: Layout) -> Option<NonNull<u8>> {
        if layout.size() == 0 {
            return None;
        }

        #[cfg(feature = "Debug")]
        let used_before = self.total_used();

        let prefer_reverse = layout.size() >= self.large_allocation_threshold;

        let allocation = if prefer_reverse {
            self.regions
                .iter_mut()
                .rev()
                .find_map(|region| Self::allocate_from_region(region, capabilities, layout))
        } else {
            self.regions
                .iter_mut()
                .find_map(|region| Self::allocate_from_region(region, capabilities, layout))
        };

        #[cfg(feature = "Debug")]
        if allocation.is_some() {
            let used_after = self.total_used();
            let delta = used_after.saturating_sub(used_before);
            self.stats.total_allocated = self.stats.total_allocated.saturating_add(delta);
            if used_after > self.stats.max_usage {
                self.stats.max_usage = used_after;
            }
        }

        allocation
    }

    unsafe fn deallocate(&mut self, pointer: NonNull<u8>, layout: Layout) {
        if layout.size() == 0 {
            return;
        }

        #[cfg(feature = "Debug")]
        let used_before = self.total_used();

        let index = self.region_index(pointer, layout);

        unsafe { self.regions[index].heap.deallocate(pointer, layout) };

        #[cfg(feature = "Debug")]
        {
            let used_after = self.total_used();
            let delta = used_before.saturating_sub(used_after);
            self.stats.total_freed = self.stats.total_freed.saturating_add(delta);
        }
    }
}

/// Outcome of [`RegionManagerInner::reallocate`].
enum Reallocation {
    /// The block was resized where it is; the pointer carries the heap's provenance.
    InPlace(NonNull<u8>),
    /// A new block was allocated; the caller copies the data and frees the old block.
    Moved(NonNull<u8>),
}

impl<const N: usize> RegionManagerInner<N> {
    /// Resizes a live block of region `index` where it is, if it is aligned for `new_layout` and
    /// the region can do it.
    ///
    /// # Safety
    ///
    /// `pointer` must be a live block of `old_layout` in region `index`.
    unsafe fn resize_in_region(
        &mut self,
        index: usize,
        pointer: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
    ) -> Option<NonNull<u8>> {
        if !pointer.as_ptr().addr().is_multiple_of(new_layout.align()) {
            return None;
        }
        let heap = &mut self.regions[index].heap;
        if unsafe { heap.resize_in_place(pointer, old_layout, new_layout) } != Resize::Done {
            return None;
        }
        // The caller's pointer may only cover the old block: hand back one that covers the new.
        NonNull::new(heap.bottom().with_addr(pointer.as_ptr().addr()))
    }

    /// Decides where a reallocated block goes, and resizes or allocates accordingly.
    ///
    /// * A shrink in a compatible region returns the tail to that region.
    /// * Below the large-allocation threshold, a block stays in the region it is in while it
    ///   fits: the region resizes it in place when the memory right after the block is free,
    ///   otherwise a new block is taken in that region. Only when the region cannot hold it do the
    ///   other regions follow, in the ordinary order. Each candidate must satisfy the requested
    ///   capabilities, including DMA alignment.
    /// * At or above the threshold, the ordinary placement order applies, as for an allocation
    ///   (regions in reverse order), so that large buffers move to the large region instead of
    ///   filling the primary one. The region of the old block is tried in its turn, in place
    ///   first, so a block that already is in the preferred region does not move.
    ///
    /// # Safety
    ///
    /// If `old_layout` is not empty, `old_pointer` must be a live block from this manager with
    /// `old_layout` and `capabilities`.
    unsafe fn reallocate(
        &mut self,
        capabilities: CapabilityFlags,
        old_pointer: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
    ) -> Option<Reallocation> {
        #[cfg(feature = "Debug")]
        let used_before = self.total_used();

        let old_index = (old_layout.size() > 0).then(|| self.region_index(old_pointer, old_layout));
        let shrinks = new_layout.size() <= old_layout.size();

        let outcome = 'placed: {
            if let Some(index) = old_index
                && shrinks
                && self.regions[index].supports(capabilities, new_layout)
                && let Some(pointer) =
                    unsafe { self.resize_in_region(index, old_pointer, old_layout, new_layout) }
            {
                break 'placed Some(Reallocation::InPlace(pointer));
            }

            let large = new_layout.size() >= self.large_allocation_threshold;
            let first = old_index.filter(|_| !large);
            let order = first.into_iter().chain(
                (0..N)
                    .map(|step| if large { N - 1 - step } else { step })
                    .filter(|index| Some(*index) != first),
            );

            for index in order {
                if !self.regions[index].supports(capabilities, new_layout) {
                    continue;
                }
                if Some(index) == old_index
                    && let Some(pointer) =
                        unsafe { self.resize_in_region(index, old_pointer, old_layout, new_layout) }
                {
                    break 'placed Some(Reallocation::InPlace(pointer));
                }
                if let Some(pointer) = self.regions[index].heap.allocate(new_layout) {
                    break 'placed Some(Reallocation::Moved(pointer));
                }
            }
            None
        };

        #[cfg(feature = "Debug")]
        if outcome.is_some() {
            self.record_usage_change(used_before);
        }

        outcome
    }
}

fn is_valid_heap_range(start: *mut u8, size: usize) -> bool {
    if start.is_null() {
        return false;
    }

    // The heap rounds the start up and the end down to `BLOCK_ALIGN` and needs one hole.
    let addr = start as usize;

    let Some(aligned_start) = addr
        .checked_add(BLOCK_ALIGN - 1)
        .map(|v| v & !(BLOCK_ALIGN - 1))
    else {
        return false;
    };
    let Some(end) = addr.checked_add(size) else {
        return false;
    };
    let aligned_end = end & !(BLOCK_ALIGN - 1);

    aligned_end.saturating_sub(aligned_start) >= MIN_BLOCK
}

/// Static multi-region memory manager backed by an address-ordered first-fit free list per region.
///
/// Manages a fixed compile-time count `N` of non-overlapping memory regions without heap-allocated
/// bookkeeping or per-allocation headers. Regions are ordered from highest-priority / fastest
/// (`0`) to lowest-priority / largest (`N - 1`).
///
/// When `large_allocation_threshold` is `Some(threshold)`, allocations smaller than `threshold`
/// probe regions in forward order (`0..N`) and allocations `>= threshold` probe in reverse order
/// (`(0..N).rev()`), falling back across the remaining capable regions if the preferred region
/// is uninitialized, lacks a requested capability, violates DMA alignment, or is full.
///
/// Allocation, deallocation and heap statistics queries can access free lists in any
/// managed region. Perform those operations while all registered regions are accessible.
pub struct RegionManager<const N: usize> {
    inner: Mutex<RefCell<RegionManagerInner<N>>>,
}

impl<const N: usize> RegionManager<N> {
    /// Creates a new uninitialized multi-region manager from static descriptors.
    pub const fn new(
        descriptors: [RegionDescriptor; N],
        large_allocation_threshold: Option<usize>,
    ) -> Self {
        let mut regions =
            [const { Region::new(RegionDescriptor::new(CapabilityFlags::empty())) }; N];
        let mut i = 0;
        while i < N {
            regions[i] = Region::new(descriptors[i]);
            i += 1;
        }

        let threshold = match large_allocation_threshold {
            Some(threshold) => threshold,
            None => usize::MAX,
        };

        Self {
            inner: Mutex::new(RefCell::new(RegionManagerInner {
                regions,
                large_allocation_threshold: threshold,
                #[cfg(feature = "Debug")]
                stats: InternalStats::new(),
            })),
        }
    }

    /// Initializes region `index` with `[start, start + size)`.
    ///
    /// Returns `false` if `start` is null or `size` is too small for allocator metadata,
    /// leaving the region uninitialized.
    ///
    /// # Panics
    ///
    /// Panics if `index >= N` or if region `index` has already been initialized.
    ///
    /// # Safety
    ///
    /// For a non-null start, the caller must ensure that `[start, start + size)` is valid, unaliased, writable memory
    /// for `'static`, and does not overlap any other region managed by this instance.
    pub unsafe fn init_region(&self, index: usize, start: *mut u8, size: usize) -> bool {
        if !is_valid_heap_range(start, size) {
            return false;
        }

        critical_section::with(|cs| {
            let mut inner = self.inner.borrow_ref_mut(cs);
            let region = &mut inner.regions[index];
            assert!(region.is_empty(), "memory region already initialized");
            unsafe { region.heap.init(start, size) };
        });

        true
    }

    /// Initializes region `index` from a static mutable slice.
    ///
    /// # Panics
    ///
    /// Panics if `index >= N` or if region `index` has already been initialized.
    pub fn init_region_from_slice(
        &self,
        index: usize,
        slice: &'static mut [MaybeUninit<u8>],
    ) -> bool {
        let size = slice.len();
        let start = slice.as_mut_ptr().cast::<u8>();
        unsafe { self.init_region(index, start, size) }
    }

    /// Returns whether region `index` has been initialized.
    pub fn is_region_initialized(&self, index: usize) -> bool {
        critical_section::with(|cs| {
            let inner = self.inner.borrow_ref(cs);
            inner
                .regions
                .get(index)
                .is_some_and(|region| !region.is_empty())
        })
    }

    /// Returns whether `pointer` falls within initialized region `index`'s address range.
    pub fn region_contains(&self, index: usize, pointer: NonNull<u8>) -> bool {
        critical_section::with(|cs| {
            let inner = self.inner.borrow_ref(cs);
            let Some(region) = inner.regions.get(index) else {
                return false;
            };
            if region.is_empty() {
                return false;
            }
            let addr = pointer.as_ptr() as usize;
            let start = region.heap.bottom() as usize;
            let end = region.heap.top() as usize;
            addr >= start && addr < end
        })
    }

    /// Returns total free bytes across initialized regions advertising `capabilities`.
    ///
    /// This does not account for layout constraints or fragmentation.
    pub fn get_free_for_capabilities(&self, capabilities: CapabilityFlags) -> usize {
        critical_section::with(|cs| {
            let inner = self.inner.borrow_ref(cs);
            inner
                .regions
                .iter()
                .filter(|region| {
                    !region.is_empty() && region.descriptor.capabilities.contains(capabilities)
                })
                .map(|region| region.heap.free())
                .sum()
        })
    }

    /// Returns per-region and aggregate heap statistics.
    pub fn get_statistics(&self) -> Statistics<N> {
        critical_section::with(|cs| {
            let inner = self.inner.borrow_ref(cs);
            let mut region_stats = [const { None }; N];
            let mut size = 0usize;
            let mut current_usage = 0usize;

            for (slot, region) in region_stats.iter_mut().zip(inner.regions.iter()) {
                if let Some(stats) = region.statistics() {
                    size += stats.size;
                    current_usage += stats.used;
                    *slot = Some(stats);
                }
            }

            Statistics {
                region_stats,
                size,
                current_usage,
                #[cfg(feature = "Debug")]
                max_usage: inner.stats.max_usage,
                #[cfg(feature = "Debug")]
                total_allocated: inner.stats.total_allocated,
                #[cfg(feature = "Debug")]
                total_freed: inner.stats.total_freed,
            }
        })
    }
}

impl<const N: usize> ManagerTrait for RegionManager<N> {
    #[cfg(feature = "heap_statistics")]
    fn get_heap_region_statistics(
        &self,
        start_index: usize,
    ) -> Option<crate::HeapRegionStatistics> {
        critical_section::with(|cs| {
            let inner = self.inner.borrow_ref(cs);
            let (index, region) = inner
                .regions
                .iter()
                .enumerate()
                .skip(start_index)
                .find(|(_, region)| !region.is_empty())?;
            let (largest_free_block, free_block_count) = region.heap.free_blocks();
            Some(crate::HeapRegionStatistics {
                index,
                capabilities: region.descriptor.capabilities,
                dma_alignment: region.dma_alignment(),
                free_bytes: region.heap.free(),
                largest_free_block,
                free_block_count,
            })
        })
    }

    unsafe fn allocate(
        &self,
        capabilities: CapabilityFlags,
        layout: Layout,
    ) -> Option<NonNull<u8>> {
        critical_section::with(|cs| self.inner.borrow_ref_mut(cs).allocate(capabilities, layout))
    }

    unsafe fn deallocate(&self, pointer: NonNull<u8>, layout: Layout) {
        critical_section::with(|cs| unsafe {
            self.inner.borrow_ref_mut(cs).deallocate(pointer, layout);
        });
    }

    /// Resizes a block, in place when possible.
    ///
    /// A compatible shrink keeps the pointer and returns the freed tail to the region.
    /// Growth below the large-allocation threshold tries the original region first.
    /// At or above the threshold, regions are tried in reverse order, as for allocation.
    /// Each candidate must meet the original capabilities and the new layout, including any
    /// DMA requirements.
    ///
    /// The copy of a moved block runs outside the critical section.
    unsafe fn reallocate(
        &self,
        capabilities: CapabilityFlags,
        old_pointer: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
    ) -> Option<NonNull<u8>> {
        let old_size = old_layout.size();
        let new_size = new_layout.size();

        if new_size == 0 {
            return None;
        }
        if old_size > 0 && old_layout == new_layout {
            return Some(old_pointer);
        }

        let outcome = critical_section::with(|cs| unsafe {
            self.inner.borrow_ref_mut(cs).reallocate(
                capabilities,
                old_pointer,
                old_layout,
                new_layout,
            )
        })?;

        let new_pointer = match outcome {
            Reallocation::InPlace(pointer) => return Some(pointer),
            Reallocation::Moved(new_pointer) => new_pointer,
        };

        if old_size > 0 {
            let copy_size = core::cmp::min(old_size, new_size);
            unsafe {
                copy_nonoverlapping(old_pointer.as_ptr(), new_pointer.as_ptr(), copy_size);
            }
            unsafe { self.deallocate(old_pointer, old_layout) };
        }

        Some(new_pointer)
    }

    fn get_used(&self) -> usize {
        critical_section::with(|cs| self.inner.borrow_ref(cs).total_used())
    }

    fn get_free(&self) -> usize {
        critical_section::with(|cs| {
            self.inner
                .borrow_ref(cs)
                .regions
                .iter()
                .map(|region| region.heap.free())
                .sum()
        })
    }

    fn get_total_size(&self) -> usize {
        critical_section::with(|cs| {
            self.inner
                .borrow_ref(cs)
                .regions
                .iter()
                .map(|region| region.heap.size())
                .sum()
        })
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod stress_tests;
