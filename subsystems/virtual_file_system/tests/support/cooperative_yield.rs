use core::assert_matches;

use super::*;
use file_system::{FileSystemOperations, StateFlags};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use virtual_file_system::Directory;

fn deterministic_byte(index: usize) -> u8 {
    ((index * 31 + 17) & 0xff) as u8
}

/// A waker that an executor could use: its data pointer is not null. The
/// virtual file system skips its yields for a null data pointer, which
/// `task::block_on` and `Waker::noop` use.
fn task_waker() -> core::task::Waker {
    use core::task::{RawWaker, RawWakerVTable};
    static VTABLE: RawWakerVTable =
        RawWakerVTable::new(|data| RawWaker::new(data, &VTABLE), |_| {}, |_| {}, |_| {});
    static DATA: u8 = 0;
    // SAFETY: every function of the table ignores the data pointer, which
    // points to a static.
    unsafe { core::task::Waker::from_raw(RawWaker::new((&raw const DATA).cast(), &VTABLE)) }
}

/// Poll `future` at most twice with [`task_waker`]. The first poll can take
/// the operation's own cooperative yield. A second `Poll::Pending` means that
/// the operation waits for something else, such as a lock.
fn ready_within_two_polls<F: Future>(future: F) -> Option<F::Output> {
    let mut future = core::pin::pin!(future);
    let waker = task_waker();
    let mut context = core::task::Context::from_waker(&waker);
    (0..2).find_map(|_| match future.as_mut().poll(&mut context) {
        core::task::Poll::Ready(output) => Some(output),
        core::task::Poll::Pending => None,
    })
}

fn initialize_single_executor_with_file_system<F: FileSystemOperations + 'static>(
    file_system: F,
) -> (
    &'static task::test_executor::Executor,
    &'static task::Manager,
    &'static VirtualFileSystem,
) {
    let executor = Box::leak(Box::new(task::test_executor::Executor::new()));
    let task_manager = Box::leak(Box::new(task::Manager::new()));
    let users_manager = Box::leak(Box::new(users::Manager::new()));
    let time_manager = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));

    if !log::is_initialized() {
        log::initialize(&testing_support::logger::Logger).unwrap();
    }

    let virtual_file_system = Box::leak(Box::new(
        virtual_file_system::initialize(task_manager, users_manager, time_manager, file_system)
            .unwrap(),
    ));

    (executor, task_manager, virtual_file_system)
}

fn initialize_single_executor_littlefs() -> (
    &'static task::test_executor::Executor,
    &'static task::Manager,
    &'static VirtualFileSystem,
) {
    let device = MemoryDevice::<512>::new_static(1024 * 512);
    let options = little_fs::Options::new(256);
    little_fs::FileSystem::format(device, options).unwrap();
    let file_system = little_fs::FileSystem::new(device, options).unwrap();
    initialize_single_executor_with_file_system(file_system)
}

#[::core::prelude::v1::test]
fn long_littlefs_copy_yields_to_peer_task_and_allows_concurrent_virtual_file_system_access() {
    const CHUNK_SIZE: usize = 512;
    const CHUNK_COUNT: usize = 64;
    const FILE_SIZE: usize = CHUNK_SIZE * CHUNK_COUNT;

    let (executor, task_manager, virtual_file_system) = initialize_single_executor_littlefs();
    let copy_active: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
    let finished: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
    let peer_runs_during_copy: &'static AtomicUsize = Box::leak(Box::new(AtomicUsize::new(0)));

    executor.run(|spawner, executor| {
        task_manager.register_spawner(spawner).unwrap();
        let root = task::Manager::ROOT_TASK_IDENTIFIER;
        let _ = task::block_on(
            task_manager.spawn(root, "copy_driver", None, move |driver| {
                async move {
                    let mut source = File::open(
                        virtual_file_system,
                        driver,
                        "/source",
                        Flags::new(AccessFlags::Write, Some(CreateFlags::CREATE_TRUNCATE), None),
                    )
                    .await
                    .unwrap();
                    let mut chunk = [0u8; CHUNK_SIZE];
                    for chunk_index in 0..CHUNK_COUNT {
                        for (offset, byte) in chunk.iter_mut().enumerate() {
                            *byte = deterministic_byte(chunk_index * CHUNK_SIZE + offset);
                        }
                        let written = source.write(&chunk).await.unwrap();
                        assert_eq!(written, CHUNK_SIZE);
                    }
                    source.close(virtual_file_system).await.unwrap();

                    let (peer, _) = task_manager
                        .spawn(
                            driver,
                            "peer_supervisor",
                            None,
                            move |peer_task| async move {
                                while !finished.load(Ordering::Acquire) {
                                    if copy_active.load(Ordering::Acquire) {
                                        peer_runs_during_copy.fetch_add(1, Ordering::AcqRel);
                                        // The copy task is suspended in a yield. If it
                                        // held the namespace lock, this would wait.
                                        let statistics = ready_within_two_polls(
                                            virtual_file_system
                                                .get_statistics_for_task(peer_task, &"/source"),
                                        )
                                        .expect("the copy yielded with a lock held")
                                        .unwrap();
                                        assert_eq!(statistics.size, FILE_SIZE as u64);
                                    }
                                    task::yield_now().await;
                                }
                            },
                        )
                        .await
                        .unwrap();

                    let mut input = File::open(
                        virtual_file_system,
                        driver,
                        "/source",
                        Flags::from(AccessFlags::Read),
                    )
                    .await
                    .unwrap();
                    let mut output = File::open(
                        virtual_file_system,
                        driver,
                        "/destination",
                        Flags::new(AccessFlags::Write, Some(CreateFlags::CREATE_TRUNCATE), None),
                    )
                    .await
                    .unwrap();

                    // Run a copy loop with no manual yields, matching the shell `cp` command.
                    copy_active.store(true, Ordering::Release);
                    loop {
                        let count = input.read(&mut chunk).await.unwrap();
                        if count == 0 {
                            break;
                        }
                        let mut written = 0;
                        while written < count {
                            let step = output.write(&chunk[written..count]).await.unwrap();
                            assert!(step > 0);
                            written += step;
                        }
                    }
                    copy_active.store(false, Ordering::Release);

                    input.close(virtual_file_system).await.unwrap();
                    output.close(virtual_file_system).await.unwrap();

                    finished.store(true, Ordering::Release);
                    peer.join().await;

                    // Verify the destination matches the source byte-for-byte.
                    let mut verify = File::open(
                        virtual_file_system,
                        driver,
                        "/destination",
                        Flags::from(AccessFlags::Read),
                    )
                    .await
                    .unwrap();
                    let mut total = 0usize;
                    loop {
                        let count = verify.read(&mut chunk).await.unwrap();
                        if count == 0 {
                            break;
                        }
                        for (offset, &byte) in chunk[..count].iter().enumerate() {
                            assert_eq!(byte, deterministic_byte(total + offset));
                        }
                        total += count;
                    }
                    assert_eq!(total, FILE_SIZE);
                    verify.close(virtual_file_system).await.unwrap();

                    executor.stop();
                }
            }),
        )
        .unwrap();
    });

    // 64 reads + 64 writes = 128 storage work units -> at least 15 cooperative yields.
    let runs = peer_runs_during_copy.load(Ordering::Acquire);
    assert!(
        runs >= 10,
        "peer task ran only {runs} times during a 64-chunk LittleFS copy"
    );
}

#[::core::prelude::v1::test]
fn large_write_to_path_on_littlefs_yields_to_counter_task() {
    const FILE_SIZE: usize = 128 * 1024;

    let (executor, task_manager, virtual_file_system) = initialize_single_executor_littlefs();
    let write_active: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
    let finished: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
    let counter: &'static AtomicUsize = Box::leak(Box::new(AtomicUsize::new(0)));

    executor.run(|spawner, executor| {
        task_manager.register_spawner(spawner).unwrap();
        let root = task::Manager::ROOT_TASK_IDENTIFIER;
        let _ = task::block_on(task_manager.spawn(
            root,
            "write_driver",
            None,
            move |driver| async move {
                let (peer, _) = task_manager
                    .spawn(driver, "counter", None, move |_| async move {
                        while !finished.load(Ordering::Acquire) {
                            if write_active.load(Ordering::Acquire) {
                                counter.fetch_add(1, Ordering::AcqRel);
                            }
                            task::yield_now().await;
                        }
                    })
                    .await
                    .unwrap();

                let payload: Vec<u8> = (0..FILE_SIZE).map(deterministic_byte).collect();
                write_active.store(true, Ordering::Release);
                File::write_to_path(virtual_file_system, driver, "/payload", &payload)
                    .await
                    .unwrap();
                write_active.store(false, Ordering::Release);

                finished.store(true, Ordering::Release);
                peer.join().await;

                let mut read_back = Vec::new();
                File::read_from_path(virtual_file_system, driver, "/payload", &mut read_back)
                    .await
                    .unwrap();
                assert_eq!(read_back, payload);

                executor.stop();
            },
        ))
        .unwrap();
    });

    // 128 KiB written in 32 KiB chunks. The first chunk follows the truncation
    // and is not charged. The other 3 are full-budget writes, so 3 yields. The
    // counter task can first run after the second yield.
    let runs = counter.load(Ordering::Acquire);
    assert!(
        runs >= 2,
        "counter task ran only {runs} times during a 128 KiB File::write_to_path"
    );
}

#[task::test]
async fn first_write_to_path_does_not_yield_after_truncation() {
    // One full budget would force a yield at every start value if charged.
    let payload = vec![0x5a; 32 * 1024];
    let waker = task_waker();
    let mut context = core::task::Context::from_waker(&waker);
    for start in 0..8 {
        let (_, task_manager, file_system) = initialize_single_executor_littlefs();
        let task = task_manager.get_current_task_identifier().await;
        task::block_on(File::write_to_path(file_system, task, "/file", b"old")).unwrap();

        // Start from a known boundary after setting up the file. Each statistics
        // operation charges one unit and the first yield reaches the boundary.
        let reached_boundary = (0..8).any(|_| {
            let mut statistics =
                core::pin::pin!(file_system.get_statistics_for_task(task, &"/file"));
            match statistics.as_mut().poll(&mut context) {
                core::task::Poll::Ready(result) => {
                    result.unwrap();
                    false
                }
                core::task::Poll::Pending => {
                    assert_matches!(
                        statistics.as_mut().poll(&mut context),
                        core::task::Poll::Ready(Ok(_))
                    );
                    true
                }
            }
        });
        assert!(reached_boundary, "no yield within one budget");
        for _ in 0..start {
            assert_matches!(
                core::pin::pin!(file_system.get_statistics_for_task(task, &"/file"))
                    .poll(&mut context),
                core::task::Poll::Ready(Ok(_))
            );
        }

        let mut write = core::pin::pin!(File::write_to_path(file_system, task, "/file", &payload));
        if start == 7 {
            // The open can yield before it truncates the file.
            assert!(write.as_mut().poll(&mut context).is_pending());
        }
        assert_eq!(
            write.as_mut().poll(&mut context),
            core::task::Poll::Ready(Ok(())),
            "the first write yielded after truncation at counter start {start}"
        );
    }
}

#[::core::prelude::v1::test]
fn directory_walk_and_removal_yield_to_peer_task() {
    const ENTRY_COUNT: usize = 40;

    let (executor, task_manager, virtual_file_system) = initialize_single_executor_littlefs();
    let walk_active: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
    let finished: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
    let peer_runs_during_walk: &'static AtomicUsize = Box::leak(Box::new(AtomicUsize::new(0)));

    executor.run(|spawner, executor| {
        task_manager.register_spawner(spawner).unwrap();
        let root = task::Manager::ROOT_TASK_IDENTIFIER;
        let _ = task::block_on(
            task_manager.spawn(root, "walk_driver", None, move |driver| {
                async move {
                    virtual_file_system
                        .create_directory(driver, &"/tree")
                        .await
                        .unwrap();
                    for index in 0..ENTRY_COUNT {
                        let path = alloc::format!("/tree/entry_{index:02}");
                        let file = File::open(
                            virtual_file_system,
                            driver,
                            path.as_str(),
                            Flags::new(AccessFlags::Write, Some(CreateFlags::Create), None),
                        )
                        .await
                        .unwrap();
                        file.close(virtual_file_system).await.unwrap();
                    }

                    let (peer, _) = task_manager
                        .spawn(
                            driver,
                            "peer_supervisor",
                            None,
                            move |peer_task| async move {
                                while !finished.load(Ordering::Acquire) {
                                    if walk_active.load(Ordering::Acquire) {
                                        peer_runs_during_walk.fetch_add(1, Ordering::AcqRel);
                                        let statistics = virtual_file_system
                                            .get_statistics_for_task(peer_task, &"/tree")
                                            .await
                                            .unwrap();
                                        assert_eq!(statistics.kind, file_system::Kind::Directory);
                                    }
                                    task::yield_now().await;
                                }
                            },
                        )
                        .await
                        .unwrap();

                    // Enumerate and remove every file with no manual yields, matching
                    // factory reset and temporary directory cleanup.
                    walk_active.store(true, Ordering::Release);
                    let mut names = alloc::vec::Vec::new();
                    let mut directory = Directory::open(virtual_file_system, driver, "/tree")
                        .await
                        .unwrap();
                    while let Some(entry) = directory.read().await.unwrap() {
                        if entry.name != "." && entry.name != ".." {
                            names.push(entry.name);
                        }
                    }
                    directory.close(virtual_file_system).await.unwrap();
                    assert_eq!(names.len(), ENTRY_COUNT);
                    for name in names {
                        let path = alloc::format!("/tree/{name}");
                        virtual_file_system
                            .remove(driver, path.as_str())
                            .await
                            .unwrap();
                    }
                    walk_active.store(false, Ordering::Release);

                    finished.store(true, Ordering::Release);
                    peer.join().await;

                    virtual_file_system.remove(driver, "/tree").await.unwrap();
                    executor.stop();
                }
            }),
        )
        .unwrap();
    });

    // 40+ directory reads + 40 removals -> at least 9 cooperative yields.
    let runs = peer_runs_during_walk.load(Ordering::Acquire);
    assert!(
        runs >= 5,
        "peer task ran only {runs} times during directory walk and removal"
    );
}

#[::core::prelude::v1::test]
fn memory_file_system_directory_walk_yields_to_counter_task() {
    const ENTRY_COUNT: usize = 40;

    let (executor, task_manager, virtual_file_system) =
        initialize_single_executor_with_file_system(memory_file_system::FileSystem::new());
    let walk_active: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
    let finished: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
    let counter: &'static AtomicUsize = Box::leak(Box::new(AtomicUsize::new(0)));

    executor.run(|spawner, executor| {
        task_manager.register_spawner(spawner).unwrap();
        let root = task::Manager::ROOT_TASK_IDENTIFIER;
        let _ = task::block_on(task_manager.spawn(
            root,
            "memory_walk",
            None,
            move |driver| async move {
                virtual_file_system
                    .create_directory(driver, &"/tree")
                    .await
                    .unwrap();
                for index in 0..ENTRY_COUNT {
                    let path = alloc::format!("/tree/entry_{index:02}");
                    virtual_file_system
                        .create_directory(driver, &path.as_str())
                        .await
                        .unwrap();
                }

                let (peer, _) = task_manager
                    .spawn(driver, "counter", None, move |_| async move {
                        while !finished.load(Ordering::Acquire) {
                            if walk_active.load(Ordering::Acquire) {
                                counter.fetch_add(1, Ordering::AcqRel);
                            }
                            task::yield_now().await;
                        }
                    })
                    .await
                    .unwrap();

                walk_active.store(true, Ordering::Release);
                let mut names = alloc::vec::Vec::new();
                let mut directory = Directory::open(virtual_file_system, driver, "/tree")
                    .await
                    .unwrap();
                while let Some(entry) = directory.read().await.unwrap() {
                    if entry.name != "." && entry.name != ".." {
                        names.push(entry.name);
                    }
                }
                directory.close(virtual_file_system).await.unwrap();
                assert_eq!(names.len(), ENTRY_COUNT);
                for name in names {
                    let path = alloc::format!("/tree/{name}");
                    virtual_file_system
                        .remove(driver, path.as_str())
                        .await
                        .unwrap();
                }
                walk_active.store(false, Ordering::Release);

                finished.store(true, Ordering::Release);
                peer.join().await;

                virtual_file_system.remove(driver, "/tree").await.unwrap();
                executor.stop();
            },
        ))
        .unwrap();
    });

    let runs = counter.load(Ordering::Acquire);
    assert!(
        runs >= 5,
        "counter task ran only {runs} times during a memory file system directory walk"
    );
}

#[::core::prelude::v1::test]
fn pipe_transfers_do_not_trigger_storage_cooperative_yields() {
    let file_system = memory_file_system::FileSystem::new();
    let (_executor, _task_manager, virtual_file_system) =
        initialize_single_executor_with_file_system(file_system);

    let (mut reader, mut writer) =
        task::block_on(virtual_file_system.create_unnamed_pipe(512, StateFlags::empty())).unwrap();

    let waker = task_waker();
    let mut context = core::task::Context::from_waker(&waker);
    let mut buffer = [0u8; 4];

    for step in 0..32u8 {
        let payload = [step; 4];
        let mut write_future = core::pin::pin!(writer.write(&payload));
        assert_eq!(
            write_future.as_mut().poll(&mut context),
            core::task::Poll::Ready(Ok(4)),
            "pipe write {step} should not yield on storage budget"
        );
        {
            let mut read_future = core::pin::pin!(reader.read(&mut buffer));
            assert_eq!(
                read_future.as_mut().poll(&mut context),
                core::task::Poll::Ready(Ok(4)),
                "pipe read {step} should not yield on storage budget"
            );
        }
        assert_eq!(buffer, payload);
    }
}

/// A loop body for [`longest_run_without_peer`].
#[derive(Clone, Copy, Debug)]
enum LoopBody {
    OpenClose,
    EmptyWriteToPath,
    ReadFromPath,
}

/// Run `body` in a loop on LittleFS with a counter task on the same executor.
/// Charge `shift` units first, so that the loop starts at another value of the
/// yield budget. Return the longest run of iterations during which the counter
/// task did not run.
fn longest_run_without_peer(body: LoopBody, shift: u8) -> usize {
    const ITERATIONS: usize = 64;

    let (executor, task_manager, virtual_file_system) = initialize_single_executor_littlefs();
    let finished: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
    let counter: &'static AtomicUsize = Box::leak(Box::new(AtomicUsize::new(0)));
    let longest: &'static AtomicUsize = Box::leak(Box::new(AtomicUsize::new(usize::MAX)));

    executor.run(|spawner, executor| {
        task_manager.register_spawner(spawner).unwrap();
        let root = task::Manager::ROOT_TASK_IDENTIFIER;
        let _ = task::block_on(task_manager.spawn(
            root,
            "loop_driver",
            None,
            move |driver| async move {
                File::write_to_path(virtual_file_system, driver, "/file", b"hello")
                    .await
                    .unwrap();
                let (peer, _) = task_manager
                    .spawn(driver, "counter", None, move |_| async move {
                        while !finished.load(Ordering::Acquire) {
                            counter.fetch_add(1, Ordering::AcqRel);
                            task::yield_now().await;
                        }
                    })
                    .await
                    .unwrap();

                for _ in 0..shift {
                    virtual_file_system
                        .get_statistics_for_task(driver, &"/file")
                        .await
                        .unwrap();
                }

                let mut last = counter.load(Ordering::Acquire);
                let (mut current, mut maximum) = (0, 0);
                let mut buffer = Vec::new();
                for _ in 0..ITERATIONS {
                    match body {
                        LoopBody::OpenClose => {
                            File::open(
                                virtual_file_system,
                                driver,
                                "/file",
                                Flags::from(AccessFlags::Read),
                            )
                            .await
                            .unwrap()
                            .close(virtual_file_system)
                            .await
                            .unwrap();
                        }
                        LoopBody::EmptyWriteToPath => {
                            File::write_to_path(virtual_file_system, driver, "/empty", &[])
                                .await
                                .unwrap();
                        }
                        LoopBody::ReadFromPath => {
                            File::read_from_path(virtual_file_system, driver, "/file", &mut buffer)
                                .await
                                .unwrap();
                            assert_eq!(buffer, b"hello");
                        }
                    }
                    let now = counter.load(Ordering::Acquire);
                    if now == last {
                        current += 1;
                        maximum = maximum.max(current);
                    } else {
                        (last, current) = (now, 0);
                    }
                }
                longest.store(maximum, Ordering::Release);

                finished.store(true, Ordering::Release);
                peer.join().await;
                executor.stop();
            },
        ))
        .unwrap();
    });

    longest.load(Ordering::Acquire)
}

/// Each iteration closes a file through `task::block_on`. A yield that falls
/// due there must not be lost: it moves to the next charged operation. Core
/// issue 1134 and decision 0360.
#[::core::prelude::v1::test]
fn loops_with_a_close_yield_at_every_budget_start_value() {
    const MAXIMUM_ITERATIONS_WITHOUT_PEER: usize = 8;

    for body in [
        LoopBody::OpenClose,
        LoopBody::EmptyWriteToPath,
        LoopBody::ReadFromPath,
    ] {
        for shift in 0..8 {
            let longest = longest_run_without_peer(body, shift);
            assert!(
                longest <= MAXIMUM_ITERATIONS_WITHOUT_PEER,
                "{body:?} with shift {shift}: the counter task did not run for {longest} iterations"
            );
        }
    }
}

/// A file operation that is dropped after its yield leaves no state: the
/// cursor does not move and no lock stays held.
#[::core::prelude::v1::test]
fn file_operation_dropped_after_its_yield_leaves_no_state() {
    let (executor, task_manager, virtual_file_system) = initialize_single_executor_littlefs();
    let checked: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));

    executor.run(|spawner, executor| {
        task_manager.register_spawner(spawner).unwrap();
        let root = task::Manager::ROOT_TASK_IDENTIFIER;
        let _ = task::block_on(task_manager.spawn(
            root,
            "drop_driver",
            None,
            move |driver| async move {
                let payload: Vec<u8> = (0..64).map(deterministic_byte).collect();
                File::write_to_path(virtual_file_system, driver, "/file", &payload)
                    .await
                    .unwrap();
                let mut file = File::open(
                    virtual_file_system,
                    driver,
                    "/file",
                    Flags::from(AccessFlags::Read),
                )
                .await
                .unwrap();

                let waker = task_waker();
                let mut context = core::task::Context::from_waker(&waker);
                let mut position = 0;
                let mut dropped = false;
                // One unit for each read: a yield falls due within 8 reads.
                for _ in 0..8 {
                    let mut byte = [0u8; 1];
                    let poll = core::pin::pin!(file.read(&mut byte)).poll(&mut context);
                    if poll.is_pending() {
                        dropped = true;
                        break;
                    }
                    assert_eq!(poll, core::task::Poll::Ready(Ok(1)));
                    assert_eq!(byte[0], deterministic_byte(position));
                    position += 1;
                }
                assert!(dropped, "no read yielded within 8 reads");

                // The namespace lock is free and the cursor did not move.
                ready_within_two_polls(
                    virtual_file_system.get_statistics_for_task(driver, &"/file"),
                )
                .expect("a lock stayed held after the drop")
                .unwrap();
                let mut byte = [0u8; 1];
                assert_eq!(file.read(&mut byte).await.unwrap(), 1);
                assert_eq!(byte[0], deterministic_byte(position));
                file.close(virtual_file_system).await.unwrap();

                checked.store(true, Ordering::Release);
                executor.stop();
            },
        ))
        .unwrap();
    });

    assert!(checked.load(Ordering::Acquire));
}

/// Run `write` with the writer of a 512-byte pipe. A second task of the same
/// executor reads the pipe until its end. Return the text that it received.
fn text_received_through_pipe<F: Future<Output = ()> + 'static>(
    write: impl FnOnce(&'static VirtualFileSystem, File<'static>) -> F + 'static,
) -> Vec<u8> {
    let (executor, task_manager, virtual_file_system) =
        initialize_single_executor_with_file_system(memory_file_system::FileSystem::new());
    let (sender, receiver) = std::sync::mpsc::channel();

    executor.run(|spawner, executor| {
        task_manager.register_spawner(spawner).unwrap();
        let root = task::Manager::ROOT_TASK_IDENTIFIER;
        let _ =
            task::block_on(
                task_manager.spawn(root, "writer", None, move |driver| async move {
                    let (mut reader, writer) = virtual_file_system
                        .create_unnamed_pipe(512, StateFlags::empty())
                        .await
                        .unwrap();
                    let (peer, _) = task_manager
                        .spawn(driver, "reader", None, move |_| async move {
                            let mut received = Vec::new();
                            reader.read_to_end(&mut received, 64).await.unwrap();
                            reader.close(virtual_file_system).await.unwrap();
                            sender.send(received).unwrap();
                        })
                        .await
                        .unwrap();

                    write(virtual_file_system, writer).await;
                    peer.join().await;
                    executor.stop();
                }),
            )
            .unwrap();
    });

    receiver.recv().unwrap()
}

/// A formatted write to a full pipe must return, because the reader is a task
/// of the same executor. Core issue 1344.
#[::core::prelude::v1::test]
fn formatted_write_to_a_full_pipe_does_not_stop_the_executor() {
    let text = "a".repeat(600);
    let expected = text.as_bytes()[..512].to_vec();

    let received = text_received_through_pipe(|virtual_file_system, mut writer| async move {
        use core::fmt::Write;
        assert_eq!(write!(writer, "{text}"), Err(core::fmt::Error));
        writer.close(virtual_file_system).await.unwrap();
    });

    assert_eq!(received, expected);
}

/// The asynchronous write waits for the reader and delivers the complete text.
#[::core::prelude::v1::test]
fn asynchronous_write_to_a_full_pipe_delivers_the_complete_text() {
    let text: Vec<u8> = (0..600).map(deterministic_byte).collect();
    let expected = text.clone();

    let received = text_received_through_pipe(|virtual_file_system, mut writer| async move {
        embedded_io_async::Write::write_all(&mut writer, &text)
            .await
            .unwrap();
        writer.close(virtual_file_system).await.unwrap();
    });

    assert_eq!(received, expected);
}
