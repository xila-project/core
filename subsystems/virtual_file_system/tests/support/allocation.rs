//! Count Rust allocator requests only on the measuring test's thread, preserving
//! the Xila allocator symbol used by the ABI and LittleFS.
#[cfg(feature = "storage-format")]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{
    alloc::{GlobalAlloc, Layout},
    cell::Cell,
};

static NATIVE: testing_support::MemoryManager = testing_support::MemoryManager::new();
#[unsafe(no_mangle)]
pub static __XILA_MEMORY_MANAGER: testing_support::memory_crate::Manager<'static> =
    testing_support::memory_crate::Manager::new(&NATIVE);

std::thread_local! { static REQUESTS: Cell<Option<usize>> = const { Cell::new(None) }; }
// Zero means no address is watched. The allocator marks a release with usize::MAX.
#[cfg(feature = "storage-format")]
pub static WATCHED_BACKEND: AtomicUsize = AtomicUsize::new(0);
std::thread_local! { static LIVE: Cell<(isize, isize)> = const { Cell::new((0, 0)) }; }
/// Measure the largest number of bytes that this thread holds from now on.
#[cfg(target_os = "linux")]
pub fn start_peak() {
    LIVE.set((0, 0));
}
#[cfg(target_os = "linux")]
pub fn peak() -> isize {
    LIVE.get().1
}
fn hold(change: isize) {
    let _ = LIVE.try_with(|live| {
        let (bytes, peak) = live.get();
        live.set((bytes + change, peak.max(bytes + change)));
    });
}
struct Tracking;
#[global_allocator]
static ALLOCATOR: Tracking = Tracking;
fn record() {
    let _ = REQUESTS.try_with(|requests| {
        if let Some(count) = requests.get() {
            requests.set(Some(count + 1));
        }
    });
}
unsafe impl GlobalAlloc for Tracking {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record();
        hold(layout.size() as isize);
        unsafe { __XILA_MEMORY_MANAGER.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record();
        hold(layout.size() as isize);
        unsafe { __XILA_MEMORY_MANAGER.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        record();
        hold(size as isize - layout.size() as isize);
        unsafe { __XILA_MEMORY_MANAGER.realloc(ptr, layout, size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        #[cfg(feature = "storage-format")]
        let _ = WATCHED_BACKEND.compare_exchange(
            ptr as usize,
            usize::MAX,
            Ordering::Relaxed,
            Ordering::Relaxed,
        );
        hold(-(layout.size() as isize));
        unsafe { __XILA_MEMORY_MANAGER.dealloc(ptr, layout) }
    }
}
pub fn measure(operation: impl FnOnce()) -> usize {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            REQUESTS.with(|requests| requests.set(None));
        }
    }
    REQUESTS.with(|requests| {
        assert!(requests.get().is_none());
        requests.set(Some(0));
    });
    let reset = Reset;
    operation();
    let result = REQUESTS.with(|requests| requests.get().unwrap());
    drop(reset);
    result
}
