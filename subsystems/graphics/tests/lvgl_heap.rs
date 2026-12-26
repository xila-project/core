//! LVGL allocates from the allocator `include/lv_conf.h` selects: Xila's system
//! allocator on hosts, LVGL's fixed pool when built with
//! `LVGL_CFLAGS=XILA_LVGL_MEM_POOL=1` (run by `mise run test:graphics-pool`).
#![cfg(target_os = "linux")]

testing_support::instantiate_global_allocator!();

use graphics::lvgl;

const BLOCK: usize = 16 * 1024;

fn thread_allocated() -> testing_support::ThreadAllocations {
    testing_support::MemoryManager::thread_allocations()
}

fn monitor() -> lvgl::lv_mem_monitor_t {
    let mut monitor = lvgl::lv_mem_monitor_t::default();
    unsafe { lvgl::lv_mem_monitor(&mut monitor) };
    monitor
}

/// The pool size `lv_conf.h` was built with: bindgen cannot evaluate macros
/// passed on the command line, so read the same `LVGL_CFLAGS` the build used.
fn configured_pool_size() -> usize {
    std::env::var("LVGL_CFLAGS")
        .unwrap_or_default()
        .split(',')
        .find_map(|flag| flag.trim().strip_prefix("XILA_LVGL_MEM_SIZE="))
        .map_or(64 * 1024, |size| size.parse().unwrap())
}

#[test]
fn lvgl_allocations_come_from_the_selected_allocator() {
    let _lvgl = testing_support::lock_lvgl();
    unsafe { lvgl::lv_init() };

    let system_before = thread_allocated();
    let before = monitor();
    let block = unsafe { lvgl::lv_malloc(BLOCK) };
    assert!(!block.is_null());
    let system_growth = thread_allocated().since(system_before).allocated_bytes();
    let after = monitor();

    if cfg!(lvgl_system_heap) {
        assert!(
            system_growth >= BLOCK,
            "LVGL must allocate from the system heap, which grew by {system_growth}"
        );
    } else {
        assert!(
            before.free_size - after.free_size >= BLOCK,
            "lv_mem_monitor must account for the allocation"
        );
        assert!(
            system_growth < BLOCK,
            "LVGL's pool must not touch the system heap, which grew by {system_growth}"
        );
        assert_eq!(after.used_cnt, before.used_cnt + 1);
        assert!(after.max_used >= BLOCK);
        // Configured by `XILA_LVGL_MEM_SIZE` (64 KiB by default), minus allocator overhead.
        let configured = configured_pool_size();
        assert!(
            (configured - 4096..=configured).contains(&before.total_size),
            "pool of {} bytes does not match LV_MEM_SIZE {configured}",
            before.total_size
        );
        // The pool is bounded: an allocation larger than the pool fails instead
        // of spilling into the system heap.
        assert!(unsafe { lvgl::lv_malloc(configured) }.is_null());
        assert_eq!(
            unsafe { lvgl::lv_mem_test() },
            lvgl::lv_result_t_LV_RESULT_OK
        );
    }

    // Reallocation and string duplication must stay in the selected heap.
    unsafe { core::ptr::write_bytes(block, 0x5a, BLOCK) };
    let resized = unsafe { lvgl::lv_realloc(block, BLOCK + 1024) };
    assert!(!resized.is_null());
    assert!(
        unsafe { core::slice::from_raw_parts(resized.cast::<u8>(), BLOCK) }
            .iter()
            .all(|byte| *byte == 0x5a)
    );
    unsafe { lvgl::lv_free(resized) };
    let strings_system_before = thread_allocated();
    let before_strings = monitor();
    let duplicate = unsafe { lvgl::lv_strdup(c"graphics".as_ptr()) };
    let bounded = unsafe { lvgl::lv_strndup(c"graphics".as_ptr(), 5) };
    assert!(!duplicate.is_null() && !bounded.is_null());
    assert_eq!(unsafe { core::ffi::CStr::from_ptr(duplicate) }, c"graphics");
    assert_eq!(unsafe { core::ffi::CStr::from_ptr(bounded) }, c"graph");
    if cfg!(lvgl_system_heap) {
        let strings_growth = thread_allocated().since(strings_system_before).net_bytes();
        assert!(
            strings_growth > 0,
            "LVGL strings must allocate from the system heap, net bytes {strings_growth}"
        );
    } else {
        assert!(monitor().free_size < before_strings.free_size);
    }
    unsafe {
        lvgl::lv_free(duplicate.cast());
        lvgl::lv_free(bounded.cast());
    }

    if cfg!(lvgl_system_heap) {
        // On hosts, `lv_mem_monitor` reports the process-wide system heap, so
        // another thread of the test harness can change `free_size` during the
        // test. Compare this thread's net allocations instead.
        let system_net = thread_allocated().since(system_before).net_bytes();
        assert_eq!(
            system_net, 0,
            "LVGL allocations and frees must balance on this thread, net bytes {system_net}"
        );
    } else {
        let freed = monitor();
        assert_eq!(freed.free_size, before.free_size);
    }
}
