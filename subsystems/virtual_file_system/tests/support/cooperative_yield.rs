use super::*;
use file_system::{FileSystemOperations, StateFlags};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use virtual_file_system::Directory;

fn deterministic_byte(index: usize) -> u8 {
    ((index * 31 + 17) & 0xff) as u8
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
    let peer_virtual_file_system_checks_during_copy: &'static AtomicUsize =
        Box::leak(Box::new(AtomicUsize::new(0)));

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
                                        let statistics = virtual_file_system
                                            .get_statistics_for_task(peer_task, &"/source")
                                            .await
                                            .unwrap();
                                        assert_eq!(statistics.size, FILE_SIZE as u64);
                                        peer_virtual_file_system_checks_during_copy
                                            .fetch_add(1, Ordering::AcqRel);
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
    let checks = peer_virtual_file_system_checks_during_copy.load(Ordering::Acquire);
    assert!(
        runs >= 10,
        "peer task ran only {runs} times during a 64-chunk LittleFS copy"
    );
    assert_eq!(
        checks, runs,
        "peer task could not access the virtual file system during every yield"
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

    // 128 KiB written in 32 KiB chunks -> 4 full-budget writes -> at least 4 yields.
    let runs = counter.load(Ordering::Acquire);
    assert!(
        runs >= 3,
        "counter task ran only {runs} times during a 128 KiB File::write_to_path"
    );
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

    let waker = core::task::Waker::noop();
    let mut context = core::task::Context::from_waker(waker);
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
