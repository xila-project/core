//! The graphics guard suppresses cooperative file system yields.
#![cfg(target_os = "linux")]

testing_support::instantiate_global_allocator!();

use core::{
    future::{Future, poll_fn},
    pin::pin,
    task::{Context, Poll},
};
#[path = "support/mod.rs"]
mod support;

use device::screen::Point;
use file_system::{AccessFlags, CreateFlags, Flags, MemoryDevice};
use virtual_file_system::File;

#[task::test]
async fn file_writes_do_not_yield_while_the_graphics_guard_is_held() {
    let (time, manager) = support::initialize_owned_headless(Point::new(320, 240), &[], 1024).await;

    let task_manager = task::test_manager();
    let caller = task_manager.get_current_task_identifier().await;
    let users = Box::leak(Box::new(users::Manager::new()));
    let device = MemoryDevice::<512>::new_static(1024 * 512);
    let options = little_fs::Options::new(256);
    little_fs::FileSystem::format(device, options).unwrap();
    let storage = little_fs::FileSystem::new(device, options).unwrap();
    let file_system =
        virtual_file_system::initialize(task_manager, users, time, storage, 1).unwrap();
    let mut file = File::open(
        &file_system,
        caller,
        "/file",
        Flags::new(AccessFlags::Write, Some(CreateFlags::Create), None),
    )
    .await
    .unwrap();

    let waker = poll_fn(|context| Poll::Ready(context.waker().clone())).await;
    assert!(!waker.data().is_null());
    let mut context = Context::from_waker(&waker);
    let guard = manager.lock().await;
    // Eight one-unit writes exhaust the budget at any start value.
    for index in 0..8 {
        assert_eq!(
            pin!(file.write(b"x")).poll(&mut context),
            Poll::Ready(Ok(1)),
            "write {index} yielded while the graphics guard was held"
        );
    }
    drop(guard);

    // Releasing the guard lets the next write take the yield that fell due.
    {
        let mut write = pin!(file.write(b"x"));
        assert_eq!(write.as_mut().poll(&mut context), Poll::Pending);
        assert_eq!(write.as_mut().poll(&mut context), Poll::Ready(Ok(1)));
    }
    file.close(&file_system).await.unwrap();
}
