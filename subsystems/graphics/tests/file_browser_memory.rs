//! RAM held by an open file browser for directories of 10, 128 and 500 entries.
#![cfg(target_os = "linux")]
extern crate alloc;
testing_support::instantiate_global_allocator!();

use core::task::{Context, Poll};
use device::screen::{GET_RESOLUTION, Point, SET_DRAWING_AREA, WAS_RESIZED};
use file_system::{
    AccessFlags, ControlCommand, ControlCommandIdentifier, CreateFlags, DirectBaseOperations,
    DirectCharacterDevice, Flags, MountOperations, Permissions, Size,
};
use graphics::{FileBrowser, FileBrowserMode, Manager};
use shared::AnyByLayout;
use testing_support::MemoryManager;

struct Screen;
impl MountOperations for Screen {}
impl DirectCharacterDevice for Screen {}
impl DirectBaseOperations for Screen {
    fn read(&self, _: &mut Context<'_>, _: &mut [u8], _: Size) -> Poll<io_error::Result<usize>> {
        Poll::Ready(Ok(0))
    }
    fn write(&self, _: &mut Context<'_>, bytes: &[u8], _: Size) -> Poll<io_error::Result<usize>> {
        Poll::Ready(Ok(bytes.len()))
    }
    fn control(
        &self,
        _: &mut Context<'_>,
        command: ControlCommandIdentifier,
        _: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<io_error::Result<()>> {
        Poll::Ready(match command {
            GET_RESOLUTION::IDENTIFIER => GET_RESOLUTION::cast_output(output)
                .map(|resolution| *resolution = Point::new(480, 320)),
            WAS_RESIZED::IDENTIFIER => WAS_RESIZED::cast_output(output).map(|resized| *resized = 0),
            SET_DRAWING_AREA::IDENTIFIER => Ok(()),
            _ => Err(io_error::Kind::Unsupported),
        })
    }
}

#[task::test]
async fn browser_memory_does_not_grow_with_the_directory_size() {
    task::test_executor::raise_poll_limit(
        core::time::Duration::from_secs(1),
        "one browser scans a directory of 500 entries under the graphics lock (core#1603)",
    );
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let manager: &'static Manager = Box::leak(Box::new(
        graphics::initialize_with_input_devices(time, &Screen, &[], 1024, false).await,
    ));
    let task_manager = task::test_manager();
    let caller = task_manager.get_current_task_identifier().await;
    let users = Box::leak(Box::new(users::Manager::new()));
    let device = file_system::MemoryDevice::<512>::new_static(4 * 1024 * 1024);
    let options = little_fs::Options::new(256);
    little_fs::FileSystem::format(device, options).unwrap();
    let fs = little_fs::FileSystem::new(device, options).unwrap();
    let vfs: &'static virtual_file_system::VirtualFileSystem = Box::leak(Box::new(
        virtual_file_system::initialize(task_manager, users, time, fs).unwrap(),
    ));
    vfs.set_permissions(caller, "/", Permissions::from_octal(0o755).unwrap())
        .await
        .unwrap();

    let counts = [10, 128, 500];
    for count in counts {
        let directory = format!("/directory_{count}");
        vfs.create_directory(caller, &directory.as_str())
            .await
            .unwrap();
        for index in 0..count {
            virtual_file_system::File::open(
                vfs,
                caller,
                format!("{directory}/file_with_a_typical_name_{index:03}.txt").as_str(),
                Flags::new(AccessFlags::Write, Some(CreateFlags::Create), None),
            )
            .await
            .unwrap()
            .close(vfs)
            .await
            .unwrap();
        }
    }

    let open = |access: &mut lvgl_rust::Lvgl, parent, directory: &str| {
        // SAFETY: the manager holds the graphics lock and the caller supplies a live window.
        unsafe {
            FileBrowser::new(
                access,
                parent,
                vfs,
                caller,
                FileBrowserMode::OpenFile,
                directory,
                None,
            )
        }
    };
    let views = [
        "list",
        #[cfg(feature = "file_browser_grid")]
        "grid",
    ];
    for view in views {
        #[cfg(feature = "file_browser_grid")]
        if view == "grid" {
            manager
                .with_lvgl_sync(|access| {
                    use graphics::lvgl;
                    let window = manager.create_window(access)?;
                    let browser = open(access, window.as_object(), "/directory_10")?;
                    // SAFETY: the manager holds the graphics lock and the browser is live.
                    unsafe {
                        let toolbar = lvgl::lv_obj_get_child(browser.as_ptr().cast(), 0);
                        let toggle = lvgl::lv_obj_get_child(toolbar, -1);
                        lvgl::lv_obj_send_event(
                            toggle,
                            lvgl::lv_event_code_t_LV_EVENT_CLICKED,
                            core::ptr::null_mut(),
                        );
                    }
                    access.timer_handler();
                    window.delete(access);
                    Ok(())
                })
                .unwrap();
            task::yield_now().await;
        }

        let mut held = [0; 3];
        let mut pools = [0; 3];
        for (index, count) in counts.into_iter().enumerate() {
            let directory = format!("/directory_{count}");
            let window = manager
                .with_lvgl_sync(|access| manager.create_window(access))
                .unwrap();
            let before = MemoryManager::thread_allocations();
            let browser = manager
                .with_lvgl_sync(|access| open(access, window.as_object(), &directory))
                .unwrap();
            manager
                .with_lvgl_sync(|access| Ok(access.timer_handler()))
                .unwrap();
            let bytes = MemoryManager::thread_allocations()
                .since(before)
                .net_bytes();
            let items = manager
                .with_lvgl_sync(|_| Ok(unsafe { browser.as_ref() }.row_count()))
                .unwrap();
            println!(
                "File browser in {view} view: {count} entries, {items} pool items, {bytes} bytes held"
            );
            held[index] = bytes;
            pools[index] = items;
            manager
                .with_lvgl_sync(|access| {
                    window.delete(access);
                    Ok(())
                })
                .unwrap();
            // Each browser has its own poll. The poll limit applies to one browser.
            task::yield_now().await;
        }

        assert_eq!(
            pools, [pools[0]; 3],
            "{view} pool depends on the directory size"
        );
        let smallest = held.iter().min().unwrap();
        let largest = held.iter().max().unwrap();
        assert!(
            largest - smallest < 4096,
            "{view} memory grows with the directory size: {held:?}"
        );
    }

    // Create and delete the browser under one live window: the browser must remove its handler
    // from the window, or each cycle leaves about 40 bytes there.
    let window = manager
        .with_lvgl_sync(|access| manager.create_window(access))
        .unwrap();
    let cycle = || {
        let browser = manager
            .with_lvgl_sync(|access| unsafe {
                FileBrowser::new(
                    access,
                    window.as_object(),
                    vfs,
                    caller,
                    FileBrowserMode::OpenFile,
                    "/directory_10",
                    None,
                )
            })
            .unwrap();
        manager
            .with_lvgl_sync(|access| Ok(lvgl_rust::Lvgl::timer_handler(access)))
            .unwrap();
        manager
            .with_lvgl_sync(|_| {
                // SAFETY: the browser is live and the graphics lock is held.
                unsafe { graphics::lvgl::lv_obj_delete(browser.as_ptr().cast()) };
                Ok(())
            })
            .unwrap();
        manager
            .with_lvgl_sync(|access| Ok(lvgl_rust::Lvgl::timer_handler(access)))
            .unwrap();
    };
    // The first cycle fills the caches that LVGL and the handle registry keep.
    cycle();
    task::yield_now().await;
    let before = MemoryManager::thread_allocations();
    for _ in 0..50 {
        cycle();
        task::yield_now().await;
    }
    let net = MemoryManager::thread_allocations()
        .since(before)
        .net_bytes();
    manager
        .with_lvgl_sync(|access| {
            window.delete(access);
            Ok(())
        })
        .unwrap();
    assert_eq!(net, 0, "50 browser cycles under one window");
}
