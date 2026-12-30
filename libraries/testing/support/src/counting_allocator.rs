//! Thread-local allocation counter over the system allocator for host tests.

use core::cell::Cell;
use std::alloc::{GlobalAlloc, Layout, System};

/// Thread-local allocation statistics recorded for the current thread.
#[derive(Clone, Copy)]
pub struct AllocationCounts {
    /// Number of successful `alloc`, `alloc_zeroed`, and `realloc` calls.
    pub allocations: usize,
    /// Bytes that this thread allocated, minus the bytes that it freed.
    pub live: isize,
}

impl AllocationCounts {
    /// Return `(allocations, live)` added since `before`.
    pub const fn since(self, before: Self) -> (usize, isize) {
        (
            self.allocations - before.allocations,
            self.live - before.live,
        )
    }
}

std::thread_local! {
    static COUNTS: Cell<AllocationCounts> = const {
        Cell::new(AllocationCounts {
            allocations: 0,
            live: 0,
        })
    };
}

/// Global allocator that forwards to [`System`] and records per-thread counts.
pub struct CountingAllocator;

impl CountingAllocator {
    /// Return the current thread's allocation statistics.
    pub fn counts() -> AllocationCounts {
        COUNTS.with(Cell::get)
    }

    /// Return the current thread's allocation count.
    pub fn allocations() -> usize {
        Self::counts().allocations
    }

    /// Return the current thread's live byte count.
    pub fn live() -> isize {
        Self::counts().live
    }
}

fn record(allocations: usize, change: isize) {
    let _ = COUNTS.try_with(|counts| {
        let mut value = counts.get();
        value.allocations += allocations;
        value.live += change;
        counts.set(value);
    });
}

// SAFETY: every call forwards to the system allocator with the same arguments.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            record(1, layout.size() as isize);
        }
        pointer
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc_zeroed(layout) };
        if !pointer.is_null() {
            record(1, layout.size() as isize);
        }
        pointer
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let next = unsafe { System.realloc(pointer, layout, size) };
        if !next.is_null() {
            record(1, size as isize - layout.size() as isize);
        }
        next
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        record(0, -(layout.size() as isize));
        unsafe { System.dealloc(pointer, layout) };
    }
}
