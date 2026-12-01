//! File browser toolbar controls and view navigation.
//!
//! A separate test binary, because one process holds only one graphics manager.
#![cfg(target_os = "linux")]
extern crate alloc;
testing_support::instantiate_global_allocator!();

mod component_tests {
    use core::task::{Context, Poll};
    use device::screen::{GET_RESOLUTION, Point, SET_DRAWING_AREA, WAS_RESIZED};
    use file_system::{
        AccessFlags, ControlCommand, CreateFlags, DirectBaseOperations, DirectCharacterDevice,
        Flags, MountOperations, Size,
    };
    use graphics::{
        FileBrowser, FileBrowserMode, FileBrowserStatus, Manager,
        input::{InputData, InputKind, Key, State},
    };
    use lvgl_rust::Component;
    use shared::AnyByLayout;
    use std::{collections::VecDeque, sync::Mutex};

    struct Screen;
    impl MountOperations for Screen {}
    impl DirectCharacterDevice for Screen {}
    impl DirectBaseOperations for Screen {
        fn read(
            &self,
            _: &mut Context<'_>,
            _: &mut [u8],
            _: Size,
        ) -> Poll<io_error::Result<usize>> {
            Poll::Ready(Ok(0))
        }
        fn write(
            &self,
            _: &mut Context<'_>,
            bytes: &[u8],
            _: Size,
        ) -> Poll<io_error::Result<usize>> {
            Poll::Ready(Ok(bytes.len()))
        }
        fn control(
            &self,
            _: &mut Context<'_>,
            command: file_system::ControlCommandIdentifier,
            _: &AnyByLayout,
            output: &mut AnyByLayout,
        ) -> Poll<io_error::Result<()>> {
            Poll::Ready(match command {
                GET_RESOLUTION::IDENTIFIER => GET_RESOLUTION::cast_output(output)
                    .map(|resolution| *resolution = Point::new(320, 240)),
                WAS_RESIZED::IDENTIFIER => {
                    WAS_RESIZED::cast_output(output).map(|resized| *resized = 0)
                }
                SET_DRAWING_AREA::IDENTIFIER => Ok(()),
                _ => Err(io_error::Kind::Unsupported),
            })
        }
    }

    /// A keypad that gives the queued key events to LVGL.
    struct Keypad(Mutex<VecDeque<InputData>>);
    impl MountOperations for Keypad {}
    impl DirectCharacterDevice for Keypad {}
    impl DirectBaseOperations for Keypad {
        fn read(
            &self,
            _: &mut Context<'_>,
            buffer: &mut [u8],
            _: Size,
        ) -> Poll<io_error::Result<usize>> {
            let mut events = self.0.lock().unwrap();
            let Some(event) = events.pop_front() else {
                return Poll::Ready(Ok(0));
            };
            let data: &mut InputData = buffer.try_into().unwrap();
            *data = event;
            data.set_continue(!events.is_empty());
            Poll::Ready(Ok(buffer.len()))
        }
        fn write(&self, _: &mut Context<'_>, _: &[u8], _: Size) -> Poll<io_error::Result<usize>> {
            Poll::Ready(Err(io_error::Kind::Unsupported))
        }
    }
    static KEYPAD: Keypad = Keypad(Mutex::new(VecDeque::new()));

    /// Press and release `key`, then let LVGL read every input device.
    fn press(manager: &'static Manager, key: Key) {
        KEYPAD.0.lock().unwrap().extend(
            [State::Pressed, State::Released]
                .map(|state| InputData::new(Point::default(), state, key, false)),
        );
        manager
            .with_lvgl_sync(|_| {
                // SAFETY: the graphics lock is held; reading a device sends its events.
                unsafe {
                    let mut input = graphics::lvgl::lv_indev_get_next(core::ptr::null_mut());
                    while !input.is_null() {
                        graphics::lvgl::lv_indev_read(input);
                        input = graphics::lvgl::lv_indev_get_next(input);
                    }
                }
                Ok(())
            })
            .unwrap();
    }

    fn browser_state(
        manager: &'static Manager,
        browser: core::ptr::NonNull<FileBrowser>,
    ) -> (FileBrowserStatus, Option<String>, Option<String>) {
        manager
            .with_lvgl_sync(|_| {
                // SAFETY: the graphics lock is held and the browser is live.
                let browser = unsafe { browser.as_ref() };
                Ok((
                    browser.status(),
                    browser.selected_path().map(String::from),
                    browser.directory().map(String::from),
                ))
            })
            .unwrap()
    }

    /// Text of the visible entries, in display order.
    fn visible_rows(
        manager: &'static Manager,
        browser: core::ptr::NonNull<FileBrowser>,
    ) -> Vec<String> {
        use graphics::lvgl;
        // SAFETY: called with the graphics lock held, on live objects of the browser.
        unsafe fn entry_label(object: *mut lvgl::lv_obj_t, child: i32) -> Option<String> {
            unsafe {
                if lvgl::lv_obj_has_flag(object, lvgl::lv_obj_flag_t_LV_OBJ_FLAG_HIDDEN) {
                    return None;
                }
                let label = lvgl::lv_obj_get_child(object, child);
                if label.is_null() {
                    return None;
                }
                let text = std::ffi::CStr::from_ptr(lvgl::lv_label_get_text(label));
                Some(text.to_string_lossy().into_owned())
            }
        }
        manager
            .with_lvgl_sync(|access| {
                // SAFETY: the graphics lock is held and the browser is live.
                let root = unsafe { browser.as_ref().root() }.get(access)?.as_ptr();
                // SAFETY: as above; child 2 of the root is the list.
                Ok(unsafe {
                    let list = lvgl::lv_obj_get_child(root, 2);
                    let grid = lvgl::lv_obj_get_style_flex_flow(list, 0)
                        == lvgl::lv_flex_flow_t_LV_FLEX_FLOW_ROW_WRAP;
                    (0..lvgl::lv_obj_get_child_count(list))
                        .filter_map(|index| {
                            entry_label(lvgl::lv_obj_get_child(list, index as i32), i32::from(grid))
                        })
                        .collect()
                })
            })
            .unwrap()
    }

    /// Number of toolbar controls, and a click on toolbar control `index`.
    fn toolbar(
        manager: &'static Manager,
        browser: core::ptr::NonNull<FileBrowser>,
        click: Option<i32>,
    ) -> u32 {
        use graphics::lvgl;
        manager
            .with_lvgl_sync(|access| {
                // SAFETY: the graphics lock is held and the browser is live.
                let root = unsafe { browser.as_ref().root() }.get(access)?.as_ptr();
                // SAFETY: as above; child 0 of the root is the toolbar.
                Ok(unsafe {
                    let toolbar = lvgl::lv_obj_get_child(root, 0);
                    if let Some(index) = click {
                        lvgl::lv_obj_send_event(
                            lvgl::lv_obj_get_child(toolbar, index),
                            lvgl::lv_event_code_t_LV_EVENT_CLICKED,
                            core::ptr::null_mut(),
                        );
                    }
                    lvgl::lv_obj_get_child_count(toolbar)
                })
            })
            .unwrap()
    }

    #[cfg(feature = "file_browser_grid")]
    fn verify_grid(
        manager: &'static Manager,
        browser: core::ptr::NonNull<FileBrowser>,
        width: i32,
        height: i32,
    ) {
        use graphics::lvgl;
        manager
            .with_lvgl_sync(|access| {
                let root = unsafe { browser.as_ref().root() }.get(access)?.as_ptr();
                // SAFETY: the manager holds the graphics lock and the browser is live.
                unsafe {
                    lvgl::lv_obj_update_layout(root);
                    assert_eq!(lvgl::lv_obj_get_width(root), width);
                    assert_eq!(lvgl::lv_obj_get_height(root), height);
                    let toolbar = lvgl::lv_obj_get_child(root, 0);
                    let toggle = lvgl::lv_obj_get_child(toolbar, -1);
                    assert!(lvgl::lv_obj_get_x2(toggle) <= lvgl::lv_obj_get_x2(toolbar));
                    let list = lvgl::lv_obj_get_child(root, 2);
                    let first = lvgl::lv_obj_get_child(list, 1);
                    let second = lvgl::lv_obj_get_child(list, 2);
                    assert_eq!(lvgl::lv_obj_get_y(first), lvgl::lv_obj_get_y(second));
                    assert!(lvgl::lv_obj_get_x(first) < lvgl::lv_obj_get_x(second));
                    let icon = lvgl::lv_obj_get_child(first, 0);
                    let name = lvgl::lv_obj_get_child(first, 1);
                    assert!(lvgl::lv_obj_get_y(icon) < lvgl::lv_obj_get_y(name));
                    let item_height = lvgl::lv_obj_get_height(first);
                    let columns =
                        lvgl::lv_obj_get_content_width(list) / lvgl::lv_obj_get_width(first);
                    let visible =
                        (lvgl::lv_obj_get_content_height(list) + item_height - 1) / item_height;
                    assert_eq!(
                        browser.as_ref().row_count(),
                        (columns * (visible + 1).max(3)).min(16) as usize
                    );
                }
                Ok(())
            })
            .unwrap();
    }

    #[cfg(feature = "file_browser_grid")]
    fn scroll_to_page_edge(
        manager: &'static Manager,
        browser: core::ptr::NonNull<FileBrowser>,
        forward: bool,
    ) {
        use graphics::lvgl;
        manager
            .with_lvgl_sync(|access| {
                let root = unsafe { browser.as_ref().root() }.get(access)?.as_ptr();
                // SAFETY: the manager holds the graphics lock and the browser is live.
                unsafe {
                    let list = lvgl::lv_obj_get_child(root, 2);
                    lvgl::lv_obj_update_layout(list);
                    let maximum =
                        lvgl::lv_obj_get_scroll_y(list) + lvgl::lv_obj_get_scroll_bottom(list);
                    assert!(maximum > 0);
                    lvgl::lv_obj_scroll_to_y(list, if forward { maximum } else { 0 }, false);
                }
                Ok(())
            })
            .unwrap();
    }

    #[task::test]
    async fn home_and_refresh_controls() {
        const HOME: i32 = 1;
        const REFRESH: i32 = 2;
        let time = Box::leak(Box::new(
            time::Manager::new(&testing_support::TimeDevice).unwrap(),
        ));
        let manager: &'static Manager = Box::leak(Box::new(
            graphics::initialize_with_input_devices(
                time,
                &Screen,
                &[(&KEYPAD, InputKind::Keypad)],
                1024,
                false,
            )
            .await,
        ));
        let task_manager = task::test_manager();
        let caller = task_manager.get_current_task_identifier().await;
        let users = Box::leak(Box::new(users::Manager::new()));
        let device = file_system::MemoryDevice::<512>::new_static(1024 * 512);
        let options = little_fs::Options::new(256);
        little_fs::FileSystem::format(device, options).unwrap();
        let file_system = little_fs::FileSystem::new(device, options).unwrap();
        let vfs: &'static virtual_file_system::VirtualFileSystem = Box::leak(Box::new(
            virtual_file_system::initialize(task_manager, users, time, file_system).unwrap(),
        ));
        vfs.set_permissions(
            caller,
            "/",
            file_system::Permissions::from_octal(0o755).unwrap(),
        )
        .await
        .unwrap();
        let create = async |path: &str| {
            virtual_file_system::File::open(
                vfs,
                caller,
                path,
                Flags::new(AccessFlags::Write, Some(CreateFlags::Create), None),
            )
            .await
            .unwrap()
            .close(vfs)
            .await
            .unwrap();
        };
        vfs.create_directory(caller, &"/files").await.unwrap();
        vfs.create_directory(caller, &"/home").await.unwrap();
        for index in 0..40 {
            create(format!("/files/file{index:02}").as_str()).await;
        }
        create("/plain").await;
        let window = manager
            .with_lvgl_sync(|access| manager.create_window(access))
            .unwrap();
        let open = |home: Option<&str>| {
            manager
                .with_lvgl_sync(|access| unsafe {
                    FileBrowser::new(
                        access,
                        window.as_object(),
                        vfs,
                        caller,
                        FileBrowserMode::Browse,
                        "/files",
                        home,
                    )
                })
                .unwrap()
        };

        // Up, Home, Refresh, path, new folder and sort.
        let browser = open(Some("/home"));
        let toggle_count = u32::from(cfg!(feature = "file_browser_grid"));
        assert_eq!(toolbar(manager, browser, None), 6 + toggle_count);

        // Refresh shows an entry created after the browser opened.
        create("/files/a_new_file").await;
        assert!(
            !visible_rows(manager, browser)
                .iter()
                .any(|row| row.ends_with(" a_new_file"))
        );
        toolbar(manager, browser, Some(REFRESH));
        assert!(
            visible_rows(manager, browser)
                .iter()
                .any(|row| row.ends_with(" a_new_file"))
        );

        // Refresh keeps the visible rows of a scrolled page.
        for _ in 0..30 {
            press(manager, Key::Down);
        }
        let scrolled = visible_rows(manager, browser);
        assert!(!scrolled.iter().any(|row| row.ends_with(" a_new_file")));
        toolbar(manager, browser, Some(REFRESH));
        assert_eq!(visible_rows(manager, browser), scrolled);
        assert_eq!(browser_state(manager, browser).2.as_deref(), Some("/files"));

        // Home opens the home directory.
        toolbar(manager, browser, Some(HOME));
        assert_eq!(browser_state(manager, browser).2.as_deref(), Some("/home"));

        // A missing home and a home that is a file leave the browser where it is.
        for home in ["/missing", "/plain"] {
            let browser = open(Some(home));
            toolbar(manager, browser, Some(HOME));
            assert_eq!(browser_state(manager, browser).2.as_deref(), Some("/files"));
        }

        // Without a home directory, the toolbar has no Home control.
        assert_eq!(toolbar(manager, open(None), None), 5 + toggle_count);

        // A relative home is refused.
        assert!(
            manager
                .with_lvgl_sync(|access| unsafe {
                    FileBrowser::new(
                        access,
                        window.as_object(),
                        vfs,
                        caller,
                        FileBrowserMode::Browse,
                        "/files",
                        Some("home"),
                    )
                })
                .is_err()
        );
        #[cfg(feature = "file_browser_grid")]
        {
            let browser = open(Some("/home"));
            // Toggle via the real control and check that all entries share the same sort order.
            assert!(visible_rows(manager, browser)[0].ends_with(" a_new_file"));
            toolbar(manager, browser, Some(-1));
            assert_eq!(visible_rows(manager, browser)[0], "a_new_file");
            verify_grid(manager, browser, 320, 240);

            // Pointer scrolling advances to the next page and back without changing directories.
            scroll_to_page_edge(manager, browser, true);
            assert!(
                !visible_rows(manager, browser)
                    .iter()
                    .any(|name| name == "a_new_file")
            );
            scroll_to_page_edge(manager, browser, false);
            // The page change keeps the overlapping items in place. Scroll up to its start.
            scroll_to_page_edge(manager, browser, false);
            assert_eq!(visible_rows(manager, browser)[0], "a_new_file");

            // The keypad reaches entries beyond the first page in row order.
            for _ in 0..28 {
                press(manager, Key::Down);
            }
            assert!(
                visible_rows(manager, browser)
                    .iter()
                    .any(|name| name == "file29")
            );
            assert_eq!(browser_state(manager, browser).2.as_deref(), Some("/files"));

            // Every mode opens in the last chosen view and can toggle at compact sizes.
            use graphics::lvgl;
            manager
                .with_lvgl_sync(|_| {
                    // SAFETY: the manager holds the graphics lock and the window is live.
                    unsafe { lvgl::lv_obj_set_size(window.as_object(), 128, 120) };
                    Ok(())
                })
                .unwrap();
            for mode in [
                FileBrowserMode::OpenFile,
                FileBrowserMode::SaveFile,
                FileBrowserMode::Directory,
                FileBrowserMode::Browse,
            ] {
                let browser = manager
                    .with_lvgl_sync(|access| unsafe {
                        FileBrowser::new(
                            access,
                            window.as_object(),
                            vfs,
                            caller,
                            mode,
                            "/files",
                            Some("/home"),
                        )
                    })
                    .unwrap();
                assert_eq!(visible_rows(manager, browser)[0], "a_new_file");
                verify_grid(manager, browser, 128, 120);
                toolbar(manager, browser, Some(-1));
                assert!(visible_rows(manager, browser)[0].ends_with(" a_new_file"));
                toolbar(manager, browser, Some(-1));
                assert_eq!(visible_rows(manager, browser)[0], "a_new_file");
            }
        }
    }
}
