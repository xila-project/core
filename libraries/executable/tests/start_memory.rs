//! The memory of a program start: what stays allocated, and a failed allocation.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use core::{
    alloc::{GlobalAlloc, Layout},
    assert_matches,
    ops::Range,
    ptr,
};

use executable::{
    Error, ExecutableContext, ExecutableTrait, MainFuture, Standard, execute, mount_executables,
};
use file_system::AccessFlags;
use portable_atomic::{AtomicBool, AtomicIsize, Ordering};
use virtual_file_system::File;

/// The size of the start state is in this range. No other allocation of a launch is: the
/// buffers of the file system and the task tables are larger, the others are smaller.
const START_STATE: Range<usize> = 400..600;

static HELD: AtomicIsize = AtomicIsize::new(0);
static FAIL_START_STATE: AtomicBool = AtomicBool::new(false);

static NATIVE: testing_support::MemoryManager = testing_support::MemoryManager::new();
/// LittleFS uses the allocator with this symbol.
#[unsafe(no_mangle)]
pub static __XILA_MEMORY_MANAGER: testing_support::memory_crate::Manager<'static> =
    testing_support::memory_crate::Manager::new(&NATIVE);

struct Allocator;

// SAFETY: each block comes from the memory manager and goes back to it with the same layout.
unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if START_STATE.contains(&layout.size()) && FAIL_START_STATE.swap(false, Ordering::Relaxed) {
            return ptr::null_mut();
        }
        HELD.fetch_add(layout.size() as isize, Ordering::Relaxed);
        unsafe { __XILA_MEMORY_MANAGER.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        HELD.fetch_sub(layout.size() as isize, Ordering::Relaxed);
        unsafe { __XILA_MEMORY_MANAGER.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Allocator = Allocator;

/// A program that drops its streams and waits until its task ends.
struct Wait;
impl ExecutableTrait for Wait {
    fn main(_: Standard<'static>, _: Vec<String>) -> MainFuture {
        Box::pin(core::future::pending())
    }
}

async fn launch(
    context: &'static ExecutableContext,
    null: &File<'static>,
) -> Result<task::JoinHandle<isize>, Error> {
    let standard = Standard::new(
        context,
        null.duplicate().await.unwrap(),
        null.duplicate().await.unwrap(),
        null.duplicate().await.unwrap(),
    );
    execute(context, "/wait", vec![], standard, None).await
}

#[task::test]
async fn a_start_frees_its_state_and_reports_a_failed_allocation() {
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let tasks = task::test_manager();
    let users = Box::leak(Box::new(users::Manager::new()));
    let task = tasks.get_current_task_identifier().await;
    let device = file_system::MemoryDevice::<512>::new_static(64 * 1024);
    let file_system =
        little_fs::FileSystem::new_format(device, little_fs::Options::new(64)).unwrap();
    let vfs = Box::leak(Box::new(
        virtual_file_system::initialize(tasks, users, time, file_system, 1).unwrap(),
    ));
    vfs.mount_character_device(task, "/null", drivers_core::NullDevice)
        .await
        .unwrap();
    let context: &'static ExecutableContext =
        Box::leak(Box::new(ExecutableContext::new(tasks, users, vfs, time)));
    mount_executables!(context, vfs, task, &[(&"/wait", Wait)])
        .await
        .unwrap();
    let null = File::open(vfs, task, "/null", AccessFlags::READ_WRITE.into())
        .await
        .unwrap();

    let tasks_before = tasks.get_task_count();
    FAIL_START_STATE.store(true, Ordering::Relaxed);
    assert_matches!(
        launch(context, &null).await.map(drop),
        Err(Error::FileSystem(io_error::Kind::OutOfMemory))
    );
    assert!(!FAIL_START_STATE.load(Ordering::Relaxed));
    assert_eq!(tasks.get_task_count(), tasks_before);

    // A launch can also grow a table that stays allocated, so take the smallest value.
    let mut held = isize::MAX;
    for _ in 0..4 {
        let before = HELD.load(Ordering::Relaxed);
        let _program = launch(context, &null).await.unwrap();
        task::yield_now().await;
        held = held.min(HELD.load(Ordering::Relaxed) - before);
    }
    assert!(held < START_STATE.start as isize, "{held} bytes");
}
