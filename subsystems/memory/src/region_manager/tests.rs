use core::mem::size_of;

use super::*;

const THRESHOLD: usize = 4096;

#[repr(C, align(128))]
struct AlignedBacking<const SIZE: usize>([MaybeUninit<u8>; SIZE]);

impl<const SIZE: usize> AlignedBacking<SIZE> {
    const fn uninit() -> Self {
        Self([const { MaybeUninit::uninit() }; SIZE])
    }

    fn init_region<const N: usize>(
        &'static mut self,
        manager: &RegionManager<N>,
        index: usize,
    ) -> bool {
        manager.init_region_from_slice(index, &mut self.0)
    }

    fn leak() -> &'static mut Self {
        alloc::boxed::Box::leak(alloc::boxed::Box::new(Self::uninit()))
    }
}

fn make_esp32s3_like_manager(
    internal: &'static mut AlignedBacking<{ 16 * 1024 }>,
    psram: Option<&'static mut AlignedBacking<{ 64 * 1024 }>>,
) -> RegionManager<2> {
    let manager = RegionManager::new(
        [
            RegionDescriptor::new(
                CapabilityFlags::DirectMemoryAccess | CapabilityFlags::AlwaysAccessible,
            )
            .with_dma_alignment(4),
            RegionDescriptor::new(CapabilityFlags::DirectMemoryAccess).with_dma_alignment(64),
        ],
        Some(THRESHOLD),
    );

    assert!(internal.init_region(&manager, 0));
    if let Some(psram) = psram {
        assert!(psram.init_region(&manager, 1));
    }

    manager
}

#[cfg(feature = "heap_statistics")]
#[test]
fn snapshots_report_fragmented_regions_and_skip_uninitialized_slots() {
    let capabilities = CapabilityFlags::DirectMemoryAccess;
    let manager = RegionManager::new(
        [
            RegionDescriptor::new(CapabilityFlags::AlwaysAccessible),
            RegionDescriptor::new(CapabilityFlags::empty()),
            RegionDescriptor::new(capabilities).with_dma_alignment(64),
        ],
        None,
    );
    assert!(AlignedBacking::<128>::leak().init_region(&manager, 0));
    assert!(AlignedBacking::<512>::leak().init_region(&manager, 2));
    let global = crate::Manager::new(&manager);
    let layout = Layout::from_size_align(128, 64).unwrap();
    let blocks: [_; 4] =
        core::array::from_fn(|_| unsafe { manager.allocate(capabilities, layout) }.unwrap());

    let first = global.get_heap_region_statistics(0).unwrap();
    assert_eq!(first.index, 0);
    assert_eq!(first.free_bytes, 128);
    let full = global.get_heap_region_statistics(first.index + 1).unwrap();
    assert_eq!(full.index, 2);
    assert_eq!(full.capabilities, capabilities);
    assert_eq!(full.dma_alignment, 64);
    assert_eq!(
        (
            full.free_bytes,
            full.largest_free_block,
            full.free_block_count
        ),
        (0, 0, 0)
    );
    assert!(global.get_heap_region_statistics(3).is_none());
    assert!(global.get_heap_region_statistics(usize::MAX).is_none());

    for index in [0, 2] {
        unsafe { manager.deallocate(blocks[index], layout) };
    }
    let fragmented = global.get_heap_region_statistics(2).unwrap();
    assert_eq!(
        (
            fragmented.free_bytes,
            fragmented.largest_free_block,
            fragmented.free_block_count
        ),
        (256, 128, 2)
    );
    let large = Layout::from_size_align(256, 64).unwrap();
    assert!(unsafe { manager.allocate(capabilities, large) }.is_none());

    for index in [1, 3] {
        unsafe { manager.deallocate(blocks[index], layout) };
    }
    let coalesced = global.get_heap_region_statistics(2).unwrap();
    assert_eq!(
        (
            coalesced.free_bytes,
            coalesced.largest_free_block,
            coalesced.free_block_count
        ),
        (512, 512, 1)
    );
}

#[cfg(feature = "heap_statistics")]
#[test]
fn largest_free_block_can_be_between_smaller_blocks() {
    let capabilities = CapabilityFlags::empty();
    let manager = RegionManager::new([RegionDescriptor::new(capabilities)], None);
    assert!(AlignedBacking::<512>::leak().init_region(&manager, 0));
    let layout = Layout::from_size_align(64, 64).unwrap();
    let blocks: [_; 8] =
        core::array::from_fn(|_| unsafe { manager.allocate(capabilities, layout) }.unwrap());

    for index in [0, 2, 3, 4, 6] {
        unsafe { manager.deallocate(blocks[index], layout) };
    }
    let snapshot = manager.get_heap_region_statistics(0).unwrap();
    assert_eq!(snapshot.largest_free_block, 192);
    assert_eq!(snapshot.free_block_count, 3);
    assert_eq!(snapshot.free_bytes, 320);

    for index in [1, 5, 7] {
        unsafe { manager.deallocate(blocks[index], layout) };
    }
}

#[cfg(feature = "heap_statistics")]
#[test]
fn file_open_layouts_coalesce_after_each_close() {
    let manager = RegionManager::new([RegionDescriptor::new(CapabilityFlags::empty())], None);
    assert!(AlignedBacking::<2048>::leak().init_region(&manager, 0));
    let idle = manager.get_heap_region_statistics(0).unwrap();

    // Blocks retained by a file open in the 32-bit trace from Core issue 1316.
    let layouts = [160, 260, 28, 4].map(|size| Layout::from_size_align(size, 8).unwrap());
    for _ in 0..3 {
        let blocks = layouts
            .map(|layout| unsafe { manager.allocate(CapabilityFlags::empty(), layout) }.unwrap());
        assert!(manager.get_heap_region_statistics(0).unwrap().free_bytes < idle.free_bytes);
        for (block, layout) in blocks.into_iter().zip(layouts).rev() {
            unsafe { manager.deallocate(block, layout) };
        }
        assert_eq!(manager.get_heap_region_statistics(0), Some(idle));
    }
}

#[test]
fn placement_policy_small_internal_large_psram() {
    let internal = AlignedBacking::<{ 16 * 1024 }>::leak();
    let psram = AlignedBacking::<{ 64 * 1024 }>::leak();
    let manager = make_esp32s3_like_manager(internal, Some(psram));

    let small_layout = Layout::from_size_align(512, 8).unwrap();
    let large_layout = Layout::from_size_align(8192, 8).unwrap();

    let small_ptr = unsafe { manager.allocate(CapabilityFlags::empty(), small_layout) }.unwrap();
    let large_ptr = unsafe { manager.allocate(CapabilityFlags::empty(), large_layout) }.unwrap();

    assert!(manager.region_contains(0, small_ptr));
    assert!(!manager.region_contains(1, small_ptr));

    assert!(manager.region_contains(1, large_ptr));
    assert!(!manager.region_contains(0, large_ptr));

    unsafe {
        manager.deallocate(small_ptr, small_layout);
        manager.deallocate(large_ptr, large_layout);
    }

    assert_eq!(manager.get_used(), 0);
}

#[test]
fn fallback_when_preferred_region_is_full_or_absent() {
    let internal = AlignedBacking::<{ 16 * 1024 }>::leak();
    let psram = AlignedBacking::<{ 64 * 1024 }>::leak();

    // Without PSRAM initialized, large allocations fall back to internal SRAM.
    let internal_only = make_esp32s3_like_manager(internal, None);
    assert!(internal_only.is_region_initialized(0));
    assert!(!internal_only.is_region_initialized(1));

    let large_layout = Layout::from_size_align(8192, 8).unwrap();
    let ptr = unsafe { internal_only.allocate(CapabilityFlags::empty(), large_layout) }.unwrap();
    assert!(internal_only.region_contains(0, ptr));
    unsafe { internal_only.deallocate(ptr, large_layout) };

    // With both regions: exhausting internal falls back to PSRAM for small allocations.
    let internal = AlignedBacking::<{ 16 * 1024 }>::leak();
    let manager = make_esp32s3_like_manager(internal, Some(psram));
    let fill_layout = Layout::from_size_align(2048, 8).unwrap();
    let mut held = alloc::vec::Vec::new();

    loop {
        let p = unsafe { manager.allocate(CapabilityFlags::empty(), fill_layout) }.unwrap();
        let in_psram = manager.region_contains(1, p);
        held.push((p, fill_layout));
        if in_psram {
            break;
        }
        assert!(held.len() < 16);
    }

    // Exhaust PSRAM with a huge chunk and verify large allocations fall back to internal if free.
    for (p, l) in held.drain(..) {
        unsafe { manager.deallocate(p, l) };
    }
    assert_eq!(manager.get_used(), 0);

    let psram_fill = Layout::from_size_align(60 * 1024, 8).unwrap();
    let p_psram = unsafe { manager.allocate(CapabilityFlags::empty(), psram_fill) }.unwrap();
    assert!(manager.region_contains(1, p_psram));

    let large_fallback = Layout::from_size_align(8192, 8).unwrap();
    let p_fallback = unsafe { manager.allocate(CapabilityFlags::empty(), large_fallback) }.unwrap();
    assert!(manager.region_contains(0, p_fallback));

    unsafe {
        manager.deallocate(p_fallback, large_fallback);
        manager.deallocate(p_psram, psram_fill);
    }
    assert_eq!(manager.get_used(), 0);
}

#[test]
fn capability_filtering_and_dma_alignment() {
    let internal = AlignedBacking::<{ 16 * 1024 }>::leak();
    let psram = AlignedBacking::<{ 64 * 1024 }>::leak();
    let manager = make_esp32s3_like_manager(internal, Some(psram));

    // 1. AlwaysAccessible stays in internal SRAM even when >= threshold.
    let large_layout = Layout::from_size_align(8192, 64).unwrap();
    let always_acc =
        unsafe { manager.allocate(CapabilityFlags::AlwaysAccessible, large_layout) }.unwrap();
    assert!(manager.region_contains(0, always_acc));
    unsafe { manager.deallocate(always_acc, large_layout) };

    // 2. Executable is impossible on ESP32-like descriptors -> returns None.
    let small_layout = Layout::from_size_align(64, 8).unwrap();
    assert!(unsafe { manager.allocate(CapabilityFlags::Executable, small_layout) }.is_none());
    let invalid_dma = Layout::from_size_align(65, 64).unwrap();
    assert!(
        unsafe { manager.allocate(CapabilityFlags::DirectMemoryAccess, invalid_dma) }.is_none()
    );
    let invalid_dma = Layout::from_size_align(64, 2).unwrap();
    assert!(
        unsafe { manager.allocate(CapabilityFlags::DirectMemoryAccess, invalid_dma) }.is_none()
    );

    // 3. DMA alignment enforcement on PSRAM (64 B):
    //    - align=4, size=4096 -> PSRAM rejects (align < 64), internal accepts (align >= 4).
    let dma_unaligned = Layout::from_size_align(4096, 4).unwrap();
    let p1 =
        unsafe { manager.allocate(CapabilityFlags::DirectMemoryAccess, dma_unaligned) }.unwrap();
    assert!(manager.region_contains(0, p1));

    //    - align=64, size=4100 (not multiple of 64) -> PSRAM rejects, internal accepts.
    let dma_bad_size = Layout::from_size_align(4100, 64).unwrap();
    let p2 =
        unsafe { manager.allocate(CapabilityFlags::DirectMemoryAccess, dma_bad_size) }.unwrap();
    assert!(manager.region_contains(0, p2));

    //    - align=64, size=4096 -> PSRAM accepts and is preferred (>= threshold).
    let dma_aligned = Layout::from_size_align(4096, 64).unwrap();
    let p3 = unsafe { manager.allocate(CapabilityFlags::DirectMemoryAccess, dma_aligned) }.unwrap();
    assert!(manager.region_contains(1, p3));
    assert_eq!(p3.as_ptr() as usize % 64, 0);

    unsafe {
        manager.deallocate(p1, dma_unaligned);
        manager.deallocate(p2, dma_bad_size);
        manager.deallocate(p3, dma_aligned);
    }

    // 4. Original ESP32 model: PSRAM has empty() capabilities -> DMA never lands in PSRAM.
    let internal = AlignedBacking::<{ 16 * 1024 }>::leak();
    let psram = AlignedBacking::<{ 64 * 1024 }>::leak();
    let esp32_mgr = RegionManager::new(
        [
            RegionDescriptor::new(
                CapabilityFlags::DirectMemoryAccess | CapabilityFlags::AlwaysAccessible,
            )
            .with_dma_alignment(4),
            RegionDescriptor::new(CapabilityFlags::empty()),
        ],
        Some(THRESHOLD),
    );
    assert!(internal.init_region(&esp32_mgr, 0));
    assert!(psram.init_region(&esp32_mgr, 1));

    let dma_large = Layout::from_size_align(8192, 64).unwrap();
    let p_dma =
        unsafe { esp32_mgr.allocate(CapabilityFlags::DirectMemoryAccess, dma_large) }.unwrap();
    assert!(esp32_mgr.region_contains(0, p_dma));
    unsafe { esp32_mgr.deallocate(p_dma, dma_large) };
}

const WORD: usize = size_of::<usize>();

/// Bytes a block of `size` bytes occupies in a region.
fn footprint(size: usize) -> usize {
    size.max(2 * WORD).next_multiple_of(2 * WORD)
}

fn region_used<const N: usize>(manager: &RegionManager<N>, region: usize) -> usize {
    manager.get_statistics().region_stats[region]
        .as_ref()
        .unwrap()
        .used
}

/// Checks the free list invariants of every initialized region.
fn validate_regions<const N: usize>(manager: &RegionManager<N>) {
    critical_section::with(|cs| {
        for region in manager.inner.borrow_ref(cs).regions.iter() {
            if !region.is_empty() {
                region.heap.validate();
            }
        }
    });
}

fn stamp(pointer: NonNull<u8>, length: usize, seed: u8) {
    for i in 0..length {
        unsafe { pointer.as_ptr().add(i).write(seed.wrapping_add(i as u8)) };
    }
}

fn assert_stamp(pointer: NonNull<u8>, length: usize, seed: u8) {
    for i in 0..length {
        assert_eq!(
            unsafe { pointer.as_ptr().add(i).read() },
            seed.wrapping_add(i as u8),
            "byte {i} changed"
        );
    }
}

#[test]
fn reallocate_prefers_the_old_region_below_the_threshold_and_spills_when_it_is_full() {
    let internal = AlignedBacking::<{ 16 * 1024 }>::leak();
    let psram = AlignedBacking::<{ 64 * 1024 }>::leak();
    let manager = make_esp32s3_like_manager(internal, Some(psram));

    let small_layout = Layout::from_size_align(256, 8).unwrap();
    let medium_layout = Layout::from_size_align(THRESHOLD - 8, 8).unwrap();
    let large_layout = Layout::from_size_align(8192, 8).unwrap();

    // Start small -> internal SRAM.
    let p_small = unsafe { manager.allocate(CapabilityFlags::empty(), small_layout) }.unwrap();
    assert!(manager.region_contains(0, p_small));
    stamp(p_small, small_layout.size(), 1);

    // Same layout -> keeps exact pointer.
    let p_same = unsafe {
        manager.reallocate(
            CapabilityFlags::empty(),
            p_small,
            small_layout,
            small_layout,
        )
    }
    .unwrap();
    assert_eq!(p_same, p_small);

    // Growing below the threshold stays in the region that already holds the block.
    let p_medium = unsafe {
        manager.reallocate(
            CapabilityFlags::empty(),
            p_same,
            small_layout,
            medium_layout,
        )
    }
    .unwrap();
    assert!(manager.region_contains(0, p_medium));
    assert_stamp(p_medium, small_layout.size(), 1);
    assert_eq!(region_used(&manager, 1), 0);

    // Failed reallocations leave the old allocation intact.
    let too_large = Layout::from_size_align(128 * 1024, 128).unwrap();
    let zero = Layout::from_size_align(0, 8).unwrap();
    for layout in [too_large, zero] {
        assert!(
            unsafe {
                manager.reallocate(CapabilityFlags::empty(), p_medium, medium_layout, layout)
            }
            .is_none()
        );
    }
    assert_stamp(p_medium, small_layout.size(), 1);
    assert_eq!(region_used(&manager, 0), footprint(medium_layout.size()));

    // Growing to the threshold follows the ordinary placement policy: the large region.
    let p_large = unsafe {
        manager.reallocate(
            CapabilityFlags::empty(),
            p_medium,
            medium_layout,
            large_layout,
        )
    }
    .unwrap();
    assert!(manager.region_contains(1, p_large));
    assert_stamp(p_large, small_layout.size(), 1);
    assert_eq!(region_used(&manager, 0), 0);
    assert_eq!(region_used(&manager, 1), footprint(large_layout.size()));

    // Shrinking never moves the block, even across the threshold.
    let p_shrunk = unsafe {
        manager.reallocate(
            CapabilityFlags::empty(),
            p_large,
            large_layout,
            small_layout,
        )
    }
    .unwrap();
    assert_eq!(p_shrunk, p_large);
    assert_stamp(p_shrunk, small_layout.size(), 1);
    assert_eq!(region_used(&manager, 1), footprint(small_layout.size()));
    unsafe { manager.deallocate(p_shrunk, small_layout) };

    // Below the threshold, when the region cannot hold the grown block, it spills to the next
    // region.
    let p_small = unsafe { manager.allocate(CapabilityFlags::empty(), small_layout) }.unwrap();
    assert!(manager.region_contains(0, p_small));
    stamp(p_small, small_layout.size(), 2);
    let filler_layout = Layout::from_size_align(2048, 8).unwrap();
    let mut fillers = alloc::vec::Vec::new();
    while let Some(filler) =
        unsafe { manager.allocate(CapabilityFlags::AlwaysAccessible, filler_layout) }
    {
        fillers.push(filler);
    }
    assert!(!fillers.is_empty());
    let p_spilled = unsafe {
        manager.reallocate(
            CapabilityFlags::empty(),
            p_small,
            small_layout,
            medium_layout,
        )
    }
    .unwrap();
    assert!(manager.region_contains(1, p_spilled));
    assert_stamp(p_spilled, small_layout.size(), 2);
    assert_eq!(region_used(&manager, 1), footprint(medium_layout.size()));

    for filler in fillers {
        unsafe { manager.deallocate(filler, filler_layout) };
    }
    unsafe { manager.deallocate(p_spilled, medium_layout) };
    assert_eq!(manager.get_used(), 0);
    validate_regions(&manager);
}

/// A buffer that grows past the large-allocation threshold moves to the large region (PSRAM),
/// as an allocation of that size would, instead of filling the internal SRAM that
/// `AlwaysAccessible` and DMA requests depend on.
#[test]
fn growth_past_the_threshold_leaves_internal_ram_free() {
    let internal = AlignedBacking::<{ 16 * 1024 }>::leak();
    let psram = AlignedBacking::<{ 64 * 1024 }>::leak();
    let manager = make_esp32s3_like_manager(internal, Some(psram));

    // Growth in one step, and by doubling like a `Vec`.
    for doubling in [false, true] {
        let mut layout = Layout::from_size_align(64, 8).unwrap();
        let mut pointer = unsafe { manager.allocate(CapabilityFlags::empty(), layout) }.unwrap();
        assert!(manager.region_contains(0, pointer));
        stamp(pointer, 64, 4);
        while layout.size() < 16 * 1024 {
            let size = if doubling {
                layout.size() * 2
            } else {
                16 * 1024
            };
            let next = Layout::from_size_align(size, 8).unwrap();
            pointer =
                unsafe { manager.reallocate(CapabilityFlags::empty(), pointer, layout, next) }
                    .unwrap();
            layout = next;
            assert_eq!(
                manager.region_contains(1, pointer),
                layout.size() >= THRESHOLD,
                "{} bytes",
                layout.size()
            );
            assert_stamp(pointer, 64, 4);
        }
        assert_eq!(region_used(&manager, 0), 0);

        // Internal SRAM is still free for a large `AlwaysAccessible` request.
        let always_accessible = Layout::from_size_align(8192, 8).unwrap();
        let internal_block =
            unsafe { manager.allocate(CapabilityFlags::AlwaysAccessible, always_accessible) }
                .expect("internal SRAM was filled by a grown buffer");
        assert!(manager.region_contains(0, internal_block));
        unsafe {
            manager.deallocate(internal_block, always_accessible);
            manager.deallocate(pointer, layout);
        }
        assert_eq!(manager.get_used(), 0);
    }

    // A block already in the preferred region keeps growing in place, whatever the size.
    let layout = Layout::from_size_align(8192, 8).unwrap();
    let bigger = Layout::from_size_align(16384, 8).unwrap();
    let block = unsafe { manager.allocate(CapabilityFlags::empty(), layout) }.unwrap();
    assert!(manager.region_contains(1, block));
    let grown =
        unsafe { manager.reallocate(CapabilityFlags::empty(), block, layout, bigger) }.unwrap();
    assert_eq!(grown, block);
    unsafe { manager.deallocate(grown, bigger) };

    // With the large region full, a block grows where it can instead of failing: in place
    // in the internal SRAM.
    let psram_fill = Layout::from_size_align(60 * 1024, 8).unwrap();
    let psram_block = unsafe { manager.allocate(CapabilityFlags::empty(), psram_fill) }.unwrap();
    assert!(manager.region_contains(1, psram_block));
    let small = Layout::from_size_align(64, 8).unwrap();
    let block = unsafe { manager.allocate(CapabilityFlags::empty(), small) }.unwrap();
    let grown =
        unsafe { manager.reallocate(CapabilityFlags::empty(), block, small, bigger) }.unwrap();
    assert!(manager.region_contains(0, grown));
    assert_eq!(grown, block);
    unsafe {
        manager.deallocate(grown, bigger);
        manager.deallocate(psram_block, psram_fill);
    }
    assert_eq!(manager.get_used(), 0);
    validate_regions(&manager);
}

#[test]
fn shrink_keeps_the_pointer_and_frees_the_tail() {
    let internal = AlignedBacking::<{ 16 * 1024 }>::leak();
    let manager = make_esp32s3_like_manager(internal, None);

    let big = Layout::from_size_align(1024, 8).unwrap();
    let small = Layout::from_size_align(256, 8).unwrap();
    let guard = Layout::from_size_align(64, 8).unwrap();

    let block = unsafe { manager.allocate(CapabilityFlags::empty(), big) }.unwrap();
    let after = unsafe { manager.allocate(CapabilityFlags::empty(), guard) }.unwrap();
    stamp(block, small.size(), 7);
    let used = manager.get_used();
    let free = manager.get_free();

    let shrunk =
        unsafe { manager.reallocate(CapabilityFlags::empty(), block, big, small) }.unwrap();
    assert_eq!(shrunk, block);
    assert_stamp(shrunk, small.size(), 7);
    assert_eq!(manager.get_used(), used - (1024 - 256));
    assert_eq!(manager.get_free(), free + (1024 - 256));

    // The tail is a hole again: the next allocation that fits lands in it.
    let tail_layout = Layout::from_size_align(512, 8).unwrap();
    let in_tail = unsafe { manager.allocate(CapabilityFlags::empty(), tail_layout) }.unwrap();
    assert_eq!(in_tail.as_ptr(), unsafe { block.as_ptr().add(256) });
    validate_regions(&manager);

    unsafe {
        manager.deallocate(in_tail, tail_layout);
        manager.deallocate(shrunk, small);
        manager.deallocate(after, guard);
    }
    assert_eq!(manager.get_used(), 0);
    validate_regions(&manager);
}

#[test]
fn grow_in_place_when_the_next_block_is_free() {
    let internal = AlignedBacking::<{ 16 * 1024 }>::leak();
    let manager = make_esp32s3_like_manager(internal, None);

    let small = Layout::from_size_align(256, 8).unwrap();
    let big = Layout::from_size_align(1000, 8).unwrap();

    let block = unsafe { manager.allocate(CapabilityFlags::empty(), small) }.unwrap();
    stamp(block, small.size(), 3);
    let used = manager.get_used();

    let grown = unsafe { manager.reallocate(CapabilityFlags::empty(), block, small, big) }.unwrap();
    assert_eq!(grown, block);
    assert_stamp(grown, small.size(), 3);
    assert_eq!(manager.get_used(), used + footprint(1000) - footprint(256));
    validate_regions(&manager);

    // A neighbour that was freed is reclaimed too.
    let neighbour = unsafe { manager.allocate(CapabilityFlags::empty(), small) }.unwrap();
    assert_eq!(neighbour.as_ptr(), unsafe {
        block.as_ptr().add(footprint(1000))
    });
    let bigger = Layout::from_size_align(1200, 8).unwrap();
    let moved =
        unsafe { manager.reallocate(CapabilityFlags::empty(), grown, big, bigger) }.unwrap();
    assert_ne!(moved, grown);
    unsafe { manager.deallocate(neighbour, small) };
    let regrown = unsafe {
        manager.reallocate(
            CapabilityFlags::empty(),
            moved,
            bigger,
            Layout::from_size_align(2000, 8).unwrap(),
        )
    }
    .unwrap();
    assert_eq!(regrown, moved);

    unsafe { manager.deallocate(regrown, Layout::from_size_align(2000, 8).unwrap()) };
    assert_eq!(manager.get_used(), 0);
    validate_regions(&manager);
}

#[test]
fn grow_moves_when_the_next_block_is_busy() {
    let internal = AlignedBacking::<{ 16 * 1024 }>::leak();
    let manager = make_esp32s3_like_manager(internal, None);

    let small = Layout::from_size_align(256, 8).unwrap();
    let big = Layout::from_size_align(512, 8).unwrap();

    let block = unsafe { manager.allocate(CapabilityFlags::empty(), small) }.unwrap();
    let neighbour = unsafe { manager.allocate(CapabilityFlags::empty(), small) }.unwrap();
    stamp(block, small.size(), 11);
    stamp(neighbour, small.size(), 99);
    assert_eq!(neighbour.as_ptr(), unsafe { block.as_ptr().add(256) });

    let moved = unsafe { manager.reallocate(CapabilityFlags::empty(), block, small, big) }.unwrap();
    assert_ne!(moved, block);
    assert_stamp(moved, small.size(), 11);
    assert_stamp(neighbour, small.size(), 99);
    assert_eq!(manager.get_used(), footprint(512) + footprint(256));
    validate_regions(&manager);

    // The old block went back to the free list and is reused.
    let reused = unsafe { manager.allocate(CapabilityFlags::empty(), small) }.unwrap();
    assert_eq!(reused, block);

    unsafe {
        manager.deallocate(reused, small);
        manager.deallocate(moved, big);
        manager.deallocate(neighbour, small);
    }
    assert_eq!(manager.get_used(), 0);
}

#[test]
fn invalid_reallocation_leaves_the_block_untouched() {
    let manager = make_esp32s3_like_manager(AlignedBacking::leak(), None);
    let allocator = crate::Manager::new(&manager);
    let layout = Layout::from_size_align(128, 8).unwrap();
    let block = unsafe { manager.allocate(CapabilityFlags::empty(), layout) }.unwrap();
    stamp(block, layout.size(), 19);
    let used = manager.get_used();

    for size in [usize::MAX, isize::MAX as usize] {
        assert!(
            unsafe { allocator.reallocate(CapabilityFlags::empty(), block.as_ptr(), layout, size) }
                .is_null()
        );
        assert_eq!(manager.get_used(), used);
        assert_stamp(block, layout.size(), 19);
    }

    unsafe { manager.deallocate(block, layout) };
    assert_eq!(manager.get_used(), 0);
}

#[test]
fn reallocation_keeps_capabilities_and_alignment() {
    let internal = AlignedBacking::<{ 16 * 1024 }>::leak();
    let psram = AlignedBacking::<{ 64 * 1024 }>::leak();
    let manager = make_esp32s3_like_manager(internal, Some(psram));
    let blocker = Layout::from_size_align(64, 8).unwrap();

    // `AlwaysAccessible` data grown above the threshold stays in internal SRAM, whether the
    // block is resized in place or has to move.
    for move_it in [false, true] {
        let small = Layout::from_size_align(512, 8).unwrap();
        let large = Layout::from_size_align(THRESHOLD + 8, 8).unwrap();
        let block = unsafe { manager.allocate(CapabilityFlags::AlwaysAccessible, small) }.unwrap();
        let guard = move_it.then(|| unsafe {
            manager
                .allocate(CapabilityFlags::AlwaysAccessible, blocker)
                .unwrap()
        });
        stamp(block, small.size(), 5);

        let grown =
            unsafe { manager.reallocate(CapabilityFlags::AlwaysAccessible, block, small, large) }
                .unwrap();
        assert_eq!(grown == block, !move_it);
        assert!(manager.region_contains(0, grown));
        assert_stamp(grown, small.size(), 5);

        unsafe { manager.deallocate(grown, large) };
        if let Some(guard) = guard {
            unsafe { manager.deallocate(guard, blocker) };
        }
        assert_eq!(manager.get_used(), 0);
    }

    // 64-byte DMA data in PSRAM keeps its region and alignment. The guard is large enough to be
    // placed in PSRAM, right after the block.
    let psram_guard = Layout::from_size_align(THRESHOLD, 64).unwrap();
    for move_it in [false, true] {
        let small = Layout::from_size_align(4096, 64).unwrap();
        let large = Layout::from_size_align(8192, 64).unwrap();
        let block =
            unsafe { manager.allocate(CapabilityFlags::DirectMemoryAccess, small) }.unwrap();
        assert!(manager.region_contains(1, block));
        let guard = move_it.then(|| unsafe {
            manager
                .allocate(CapabilityFlags::DirectMemoryAccess, psram_guard)
                .unwrap()
        });
        stamp(block, small.size(), 9);

        let grown =
            unsafe { manager.reallocate(CapabilityFlags::DirectMemoryAccess, block, small, large) }
                .unwrap();
        assert_eq!(grown == block, !move_it);
        assert!(manager.region_contains(1, grown));
        assert_eq!(grown.as_ptr().addr() % 64, 0);
        assert_stamp(grown, small.size(), 9);

        // A DMA layout that no longer meets PSRAM's DMA alignment moves to the other
        // DMA-capable region, which applies its own alignment.
        let relaxed = Layout::from_size_align(16384, 8).unwrap();
        let regrown = unsafe {
            manager.reallocate(CapabilityFlags::DirectMemoryAccess, grown, large, relaxed)
        }
        .unwrap();
        assert!(manager.region_contains(0, regrown));
        assert_stamp(regrown, small.size(), 9);

        unsafe {
            manager.deallocate(regrown, relaxed);
            if let Some(guard) = guard {
                manager.deallocate(guard, psram_guard);
            }
        }
        assert_eq!(manager.get_used(), 0);
    }
    validate_regions(&manager);
}

#[test]
fn dma_growth_checks_destination_capability_and_alignment() {
    let caps = CapabilityFlags::DirectMemoryAccess;
    for (psram_caps, alignment, expected_region) in [
        (CapabilityFlags::empty(), 64, 0),
        (caps, 8, 0),
        (caps, 64, 1),
    ] {
        let manager = RegionManager::new(
            [
                RegionDescriptor::new(caps).with_dma_alignment(4),
                RegionDescriptor::new(psram_caps).with_dma_alignment(64),
            ],
            Some(THRESHOLD),
        );
        assert!(AlignedBacking::<{ 16 * 1024 }>::leak().init_region(&manager, 0));
        assert!(AlignedBacking::<{ 16 * 1024 }>::leak().init_region(&manager, 1));

        let small = Layout::from_size_align(512, alignment).unwrap();
        let large = Layout::from_size_align(THRESHOLD + 64, alignment).unwrap();
        let block = unsafe { manager.allocate(caps, small) }.unwrap();
        let guard = unsafe { manager.allocate(caps, small) }.unwrap();
        stamp(block, small.size(), 27);

        let grown = unsafe { manager.reallocate(caps, block, small, large) }.unwrap();
        assert_ne!(grown, block);
        assert!(manager.region_contains(expected_region, grown));
        assert_eq!(grown.as_ptr().addr() % alignment, 0);
        assert_stamp(grown, small.size(), 27);

        let invalid = Layout::from_size_align(large.size() + 1, alignment).unwrap();
        let used = manager.get_used();
        assert!(unsafe { manager.reallocate(caps, grown, large, invalid) }.is_none());
        assert_eq!(manager.get_used(), used);
        assert_stamp(grown, small.size(), 27);

        unsafe {
            manager.deallocate(grown, large);
            manager.deallocate(guard, small);
        }
        assert_eq!(manager.get_used(), 0);
        validate_regions(&manager);
    }
}

// Shrinking a DMA block to a size its region's DMA alignment does not
// divide moves it to a region that accepts the new size, so it never
// shares a cache line with another allocation.
#[test]
fn dma_shrink_moves_when_the_region_alignment_no_longer_divides() {
    let caps = CapabilityFlags::DirectMemoryAccess;
    let manager = RegionManager::new(
        [
            RegionDescriptor::new(caps).with_dma_alignment(4),
            RegionDescriptor::new(caps).with_dma_alignment(64),
        ],
        Some(THRESHOLD),
    );
    assert!(AlignedBacking::<{ 16 * 1024 }>::leak().init_region(&manager, 0));
    assert!(AlignedBacking::<{ 16 * 1024 }>::leak().init_region(&manager, 1));

    let large = Layout::from_size_align(THRESHOLD + 64, 64).unwrap();
    let block = unsafe { manager.allocate(caps, large) }.unwrap();
    assert!(manager.region_contains(1, block));
    stamp(block, 100, 31);

    let small = Layout::from_size_align(100, 64).unwrap();
    let shrunk = unsafe { manager.reallocate(caps, block, large, small) }.unwrap();
    assert!(manager.region_contains(0, shrunk));
    assert_eq!(shrunk.as_ptr().addr() % 64, 0);
    assert_stamp(shrunk, 100, 31);

    unsafe { manager.deallocate(shrunk, small) };
    assert_eq!(manager.get_used(), 0);
    validate_regions(&manager);
}

#[test]
fn dma_alignment_128_survives_reallocation() {
    let first = AlignedBacking::<{ 16 * 1024 }>::leak();
    let second = AlignedBacking::<{ 64 * 1024 }>::leak();
    let manager = RegionManager::new(
        [
            RegionDescriptor::new(CapabilityFlags::DirectMemoryAccess).with_dma_alignment(64),
            RegionDescriptor::new(CapabilityFlags::DirectMemoryAccess).with_dma_alignment(128),
        ],
        Some(THRESHOLD),
    );
    assert!(first.init_region(&manager, 0));
    assert!(second.init_region(&manager, 1));

    let dma = Layout::from_size_align(8192, 128).unwrap();
    let block = unsafe { manager.allocate(CapabilityFlags::DirectMemoryAccess, dma) }.unwrap();
    assert!(manager.region_contains(1, block));
    assert_eq!(block.as_ptr().addr() % 128, 0);

    // Grow and shrink repeatedly, with and without a neighbour in the way.
    let mut layout = dma;
    let mut pointer = block;
    let mut guards = alloc::vec::Vec::new();
    stamp(pointer, 256, 21);
    for (step, size) in [8320usize, 12288, 8192, 4096, 640, 128, 20480]
        .into_iter()
        .enumerate()
    {
        let next = Layout::from_size_align(size, 128).unwrap();
        pointer = unsafe {
            manager.reallocate(CapabilityFlags::DirectMemoryAccess, pointer, layout, next)
        }
        .unwrap();
        layout = next;
        assert!(
            manager.region_contains(1, pointer),
            "step {step} left the region"
        );
        assert_eq!(
            pointer.as_ptr().addr() % 128,
            0,
            "step {step} lost alignment"
        );
        assert_stamp(pointer, 128, 21);
        let guard_layout = Layout::from_size_align(128, 128).unwrap();
        guards.push(
            unsafe { manager.allocate(CapabilityFlags::DirectMemoryAccess, guard_layout) }.unwrap(),
        );
    }
    for guard in guards {
        unsafe { manager.deallocate(guard, Layout::from_size_align(128, 128).unwrap()) };
    }
    unsafe { manager.deallocate(pointer, layout) };
    assert_eq!(manager.get_used(), 0);
    validate_regions(&manager);
}

#[test]
fn per_region_statistics_and_edge_cases() {
    let internal = AlignedBacking::<{ 16 * 1024 }>::leak();
    let psram = AlignedBacking::<{ 64 * 1024 }>::leak();
    let manager = make_esp32s3_like_manager(internal, Some(psram));

    // Zero-sized allocation returns None.
    let zero = Layout::from_size_align(0, 1).unwrap();
    assert!(unsafe { manager.allocate(CapabilityFlags::empty(), zero) }.is_none());

    // Null / tiny init returns false without panicking.
    let uninit_mgr = RegionManager::new([RegionDescriptor::new(CapabilityFlags::empty())], None);
    assert!(unsafe { !uninit_mgr.init_region(0, core::ptr::null_mut(), 0) });
    let tiny = alloc::boxed::Box::leak(alloc::boxed::Box::<[u8]>::new_uninit_slice(4));
    assert!(!uninit_mgr.init_region_from_slice(0, tiny));

    let l1 = Layout::from_size_align(1024, 16).unwrap();
    let l2 = Layout::from_size_align(8192, 64).unwrap();
    let p1 = unsafe { manager.allocate(CapabilityFlags::empty(), l1) }.unwrap();
    let p2 = unsafe { manager.allocate(CapabilityFlags::empty(), l2) }.unwrap();

    let stats = manager.get_statistics();
    let r0 = stats.region_stats[0].as_ref().unwrap();
    let r1 = stats.region_stats[1].as_ref().unwrap();
    assert!(r0.used >= 1024);
    assert!(r1.used >= 8192);
    assert_eq!(p2.as_ptr().addr() % 64, 0);
    assert_eq!(r0.used + r0.free, r0.size);
    assert_eq!(r1.used + r1.free, r1.size);
    assert_eq!(stats.current_usage, r0.used + r1.used);
    assert_eq!(stats.size, r0.size + r1.size);
    assert_eq!(
        manager.get_free_for_capabilities(CapabilityFlags::AlwaysAccessible),
        r0.free
    );
    assert_eq!(
        manager.get_free_for_capabilities(CapabilityFlags::DirectMemoryAccess),
        r0.free + r1.free
    );

    unsafe {
        manager.deallocate(p1, l1);
        manager.deallocate(p2, l2);
    }

    let after = manager.get_statistics();
    assert_eq!(after.current_usage, 0);
    #[cfg(feature = "Debug")]
    {
        assert!(after.max_usage >= 1024 + 8192);
        assert_eq!(after.total_allocated, after.total_freed);
        assert!(after.total_allocated >= 1024 + 8192);
    }
}

#[test]
fn report_struct_sizes() {
    // Sanity bound: on 64-bit host, 2 heaps (48B each) + descriptors + mutex + optional Debug stats.
    assert!(size_of::<RegionManager<2>>() <= 160);
}
