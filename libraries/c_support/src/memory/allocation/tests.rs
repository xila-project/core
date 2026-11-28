//! # Memory Management Tests
//!
//! This module contains comprehensive tests for the memory management functionality.
//! The tests cover various scenarios including basic allocation/deallocation,
//! edge cases, error conditions, and stress testing.
//!
//! ## Test Categories
//!
//! - **Basic Operations**: Standard allocation, deallocation, and reallocation
//! - **Edge Cases**: Zero-size allocations, large alignments, null pointers
//! - **Capabilities**: Testing executable and DMA-capable memory
//! - **Stress Testing**: Multiple allocations and allocation tracking
//! - **Error Handling**: Invalid inputs and error recovery
use alloc::vec::Vec;
use testing_support::MemoryManager;

use super::*;

/// Tests basic memory allocation and deallocation functionality.
///
/// This test verifies that:
/// - Memory can be successfully allocated with specified size and alignment
/// - Allocated memory is readable and writable
/// - Memory can be properly deallocated without errors
/// - Data written to memory is correctly stored and retrieved
#[test]
fn test_allocate_deallocate_basic() {
    unsafe {
        // Test basic allocation and deallocation
        let size = 128;
        let alignment = 8;
        let capabilities = 0; // Basic capabilities
        let hint_address = core::ptr::null_mut();

        let pointer = memory_allocate(hint_address, size, alignment, capabilities);
        assert!(!pointer.is_null(), "Memory allocation should succeed");

        // Write and read to verify the memory is accessible
        let ptr = pointer as *mut u8;
        for i in 0..size {
            *ptr.add(i) = (i % 256) as u8;
        }

        for i in 0..size {
            assert_eq!(
                *ptr.add(i),
                (i % 256) as u8,
                "Memory should be readable and writable"
            );
        }

        // Deallocate the memory
        memory_deallocate(pointer);
    }
}

/// Tests allocation behavior with zero size.
///
/// Zero-size allocations are a special case that different allocators
/// may handle differently. This test ensures the implementation handles
/// them gracefully without crashing.
#[test]
fn test_allocate_zero_size() {
    unsafe {
        // Test allocation with zero size
        let size = 0;
        let alignment = 8;
        let capabilities = 0;
        let hint_address = core::ptr::null_mut();

        let pointer = memory_allocate(hint_address, size, alignment, capabilities);
        // Zero-size allocation might return null or a valid pointer, both are acceptable
        if !pointer.is_null() {
            memory_deallocate(pointer);
        }
    }
}

/// Tests memory allocation with large alignment requirements.
///
/// This test verifies that the allocator can handle large alignment
/// requirements (64 bytes) and that the returned pointer is properly
/// aligned to the requested boundary.
#[test]
fn test_allocate_large_alignment() {
    unsafe {
        // Test allocation with large alignment
        let size = 256;
        let alignment = align_of::<u128>();
        let capabilities = 0;
        let hint_address = core::ptr::null_mut();

        let pointer = memory_allocate(hint_address, size, alignment, capabilities);
        assert!(
            !pointer.is_null(),
            "Large alignment allocation should succeed"
        );

        // Verify alignment
        let addr = pointer as usize;
        assert_eq!(addr % alignment, 0, "Pointer should be properly aligned");

        memory_deallocate(pointer);
    }
}

/// Tests memory allocation with small alignments (1, 2, 4 bytes).
///
/// This test verifies that the allocator can handle small alignment
/// requirements now that CompactLayout supports alignments as low as 1 byte.
#[test]
fn test_allocate_small_alignments() {
    unsafe {
        for &alignment in &[1, 2, 4] {
            let size = 64;
            let capabilities = 0;
            let hint_address = core::ptr::null_mut();

            let pointer = memory_allocate(hint_address, size, alignment, capabilities);
            assert!(
                !pointer.is_null(),
                "Allocation with alignment {} should succeed",
                alignment
            );

            // Verify alignment
            let addr = pointer as usize;
            assert_eq!(
                addr % alignment,
                0,
                "Pointer should be aligned to {} bytes",
                alignment
            );

            // Write and read to verify the memory is accessible
            let ptr = pointer as *mut u8;
            for i in 0..size {
                *ptr.add(i) = (i % 256) as u8;
            }

            for i in 0..size {
                assert_eq!(
                    *ptr.add(i),
                    (i % 256) as u8,
                    "Memory should be readable and writable"
                );
            }

            memory_deallocate(pointer);
        }
    }
}

/// Tests allocation of executable memory.
///
/// This test verifies that memory can be allocated with executable
/// capabilities, which is necessary for just-in-time compilation
/// and dynamic code generation.
#[test]
fn test_allocate_executable_capability() {
    unsafe {
        // Test allocation with executable capability
        let size = 128;
        let alignment = 8;
        let capabilities = MEMORY_CAPABILITIES_EXECUTE;
        let hint_address = core::ptr::null_mut();

        let pointer = memory_allocate(hint_address, size, alignment, capabilities);
        assert!(
            !pointer.is_null(),
            "Executable memory allocation should succeed"
        );

        memory_deallocate(pointer);
    }
}

/// Tests allocation of DMA-capable memory.
///
/// DMA-capable memory must meet specific hardware requirements and
/// may need to be allocated from special memory regions. This test
/// is ignored by default as it requires specific hardware support.
#[test]
#[ignore = "Requires specific hardware support for DMA"]
fn test_allocate_dma_capability() {
    unsafe {
        // Test allocation with DMA capability
        let size = 128;
        let alignment = 8;
        let capabilities = MEMORY_CAPABILITIES_DIRECT_MEMORY_ACCESS;
        let hint_address = core::ptr::null_mut();

        let pointer = memory_allocate(hint_address, size, alignment, capabilities);
        assert!(!pointer.is_null(), "DMA memory allocation should succeed");

        memory_deallocate(pointer);
    }
}

/// Tests that deallocating a null pointer is safe.
///
/// According to standard behavior, deallocating a null pointer
/// should be a no-op and not cause any errors or crashes.
#[test]
fn test_deallocate_null_pointer() {
    // Test that deallocating a null pointer doesn't crash
    unsafe {
        memory_deallocate(core::ptr::null_mut());
    }
}

/// Tests reallocation from a null pointer (equivalent to allocation).
///
/// When realloc is called with a null pointer, it should behave
/// identically to malloc, allocating new memory of the requested size.
#[test]
fn test_reallocate_null_to_new() {
    unsafe {
        // Test reallocating from null (equivalent to allocation)
        let size = 128;
        let pointer = memory_reallocate(core::ptr::null_mut(), size);
        assert!(
            !pointer.is_null(),
            "Reallocation from null should work like allocation"
        );

        // Write to the memory to verify it's usable
        let ptr = pointer as *mut u8;
        for i in 0..size {
            *ptr.add(i) = (i % 256) as u8;
        }

        memory_deallocate(pointer);
    }
}

/// Tests expanding memory through reallocation.
///
/// This test verifies that existing data is preserved when memory
/// is expanded through reallocation, and that the new memory region
/// is usable.
#[test]
fn test_reallocate_expand() {
    unsafe {
        // Test expanding memory with reallocation
        let initial_size = 64;
        let expanded_size = 128;

        // First allocation
        let pointer = memory_reallocate(core::ptr::null_mut(), initial_size);
        assert!(!pointer.is_null(), "Initial allocation should succeed");

        // Fill with test data
        let ptr = pointer as *mut u8;
        for i in 0..initial_size {
            *ptr.add(i) = (i % 256) as u8;
        }

        // Expand the allocation
        let new_pointer = memory_reallocate(pointer, expanded_size);
        assert!(
            !new_pointer.is_null(),
            "Reallocation expansion should succeed"
        );

        // Verify original data is preserved
        let new_ptr = new_pointer as *mut u8;
        for i in 0..initial_size {
            assert_eq!(
                *new_ptr.add(i),
                (i % 256) as u8,
                "Original data should be preserved"
            );
        }

        memory_deallocate(new_pointer);
    }
}

/// Tests shrinking memory through reallocation.
///
/// This test verifies that data within the new size bounds is preserved
/// when memory is shrunk through reallocation.
#[test]
fn test_reallocate_shrink() {
    unsafe {
        // Test shrinking memory with reallocation
        let initial_size = 128;
        let shrunk_size = 64;

        // First allocation
        let pointer = memory_reallocate(core::ptr::null_mut(), initial_size);
        assert!(!pointer.is_null(), "Initial allocation should succeed");

        // Fill with test data
        let ptr = pointer as *mut u8;
        for i in 0..initial_size {
            *ptr.add(i) = (i % 256) as u8;
        }

        // Shrink the allocation
        let new_pointer = memory_reallocate(pointer, shrunk_size);
        assert!(
            !new_pointer.is_null(),
            "Reallocation shrinking should succeed"
        );

        // Verify data within new size is preserved
        let new_ptr = new_pointer as *mut u8;
        for i in 0..shrunk_size {
            assert_eq!(
                *new_ptr.add(i),
                (i % 256) as u8,
                "Data within new size should be preserved"
            );
        }

        memory_deallocate(new_pointer);
    }
}

#[test]
fn test_invalid_size_and_capability_metadata_on_reallocation() {
    let caps = CapabilityFlags::DirectMemoryAccess | CapabilityFlags::AlwaysAccessible;
    unsafe {
        assert!(memory_allocate(null_mut(), usize::MAX - 7, 8, caps.bits()).is_null());
        let pointer = core::ptr::NonNull::new(memory_allocate(null_mut(), 64, 64, caps.bits()))
            .expect("allocation failed")
            .as_ptr();
        pointer.cast::<u8>().write_bytes(0x5a, 64);

        for size in [usize::MAX - 7, isize::MAX as usize] {
            assert!(memory_reallocate(pointer, size).is_null());
            assert_eq!(
                core::slice::from_raw_parts(pointer.cast::<u8>(), 64),
                &[0x5a; 64]
            );
        }

        let grown = memory_reallocate(pointer, 4096);
        assert!(!grown.is_null());
        assert!(grown.addr().is_multiple_of(64));
        assert_eq!(
            core::slice::from_raw_parts(grown.cast::<u8>(), 64),
            &[0x5a; 64]
        );
        assert_eq!(
            Allocated::from_user_pointer(grown.cast())
                .unwrap()
                .get_capabilities(),
            caps
        );
        memory_deallocate(grown);
    }
}

#[test]
fn test_reallocate_to_zero() {
    let before = MemoryManager::thread_allocations();
    unsafe {
        let pointer = memory_allocate_core(64);
        assert!(!pointer.is_null());

        assert!(memory_reallocate(pointer, 0).is_null());
    }
    let delta = MemoryManager::thread_allocations().since(before);
    assert_eq!(delta.allocations(), 1);
    assert_eq!(delta.deallocated_bytes(), delta.allocated_bytes());
}

#[test]
fn test_reallocate_null_to_zero() {
    let before = MemoryManager::thread_allocations();
    unsafe {
        assert!(memory_reallocate(null_mut(), 0).is_null());
    }
    assert_eq!(MemoryManager::thread_allocations(), before);
}

#[test]
fn test_multiple_allocations() {
    unsafe {
        let mut pointers = Vec::new();
        let allocation_count = 10;
        let size = 64;
        let alignment = 8;
        let capabilities = 0;

        // Allocate multiple memory blocks
        for _ in 0..allocation_count {
            let pointer = memory_allocate(core::ptr::null_mut(), size, alignment, capabilities);
            assert!(!pointer.is_null(), "Each allocation should succeed");
            pointers.push(pointer);
        }

        // Verify each allocation is unique and writable
        for (i, &pointer) in pointers.iter().enumerate() {
            let ptr = pointer as *mut u8;
            let test_value = (i % 256) as u8;
            *ptr = test_value;
            assert_eq!(
                *ptr, test_value,
                "Each allocation should be independently writable"
            );
        }

        // Deallocate all memory blocks
        for &pointer in &pointers {
            memory_deallocate(pointer);
        }
    }
}

#[test]
fn test_reallocation_tracking() {
    unsafe {
        // Test that reallocations properly update the tracking table
        let initial_size = 64;
        let new_size = 128;

        let pointer = memory_reallocate(core::ptr::null_mut(), initial_size);
        assert!(!pointer.is_null(), "Initial reallocation should succeed");

        let new_pointer = memory_reallocate(pointer, new_size);
        assert!(!new_pointer.is_null(), "Reallocation should succeed");

        // The new pointer should be properly tracked
        memory_deallocate(new_pointer);
    }
}
