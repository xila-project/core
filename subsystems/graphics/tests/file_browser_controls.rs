//! File browser toolbar controls, view navigation and wheel input.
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

    /// An input device that gives queued events to LVGL.
    struct QueuedInput(Mutex<VecDeque<InputData>>);
    impl MountOperations for QueuedInput {}
    impl DirectCharacterDevice for QueuedInput {}
    impl DirectBaseOperations for QueuedInput {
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
    static KEYPAD: QueuedInput = QueuedInput(Mutex::new(VecDeque::new()));
    static POINTER: QueuedInput = QueuedInput(Mutex::new(VecDeque::new()));

    /// Press and release `key`, then let LVGL read every input device.
    fn press(manager: &'static Manager, key: Key) {
        KEYPAD.0.lock().unwrap().extend(
            [State::Pressed, State::Released]
                .map(|state| InputData::new(Point::default(), state, key, false)),
        );
        read_inputs(manager);
    }

    /// Press and release the pointer at `point`, then let LVGL read every input device.
    fn tap(manager: &'static Manager, point: Point) {
        for state in [State::Pressed, State::Released] {
            POINTER.0.lock().unwrap().push_back(InputData::new(
                point,
                state,
                Key::Character(0),
                false,
            ));
            read_inputs(manager);
        }
    }

    fn read_inputs(manager: &'static Manager) {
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
                // SAFETY: the graphics lock is held, the browser is live and no LVGL call
                // occurs while copying the paths.
                unsafe {
                    let browser = browser.as_ref();
                    Ok((
                        browser.status(),
                        browser.selected_path().map(String::from),
                        browser.directory().map(String::from),
                    ))
                }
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

    fn first_row_point(
        manager: &'static Manager,
        browser: core::ptr::NonNull<FileBrowser>,
    ) -> Point {
        use graphics::lvgl;
        manager
            .with_lvgl_sync(|access| {
                // SAFETY: the graphics lock protects the live browser and its list.
                let root = unsafe { browser.as_ref().root() }.get(access)?.as_ptr();
                let mut bounds = lvgl::lv_area_t::default();
                unsafe {
                    lvgl::lv_obj_update_layout(root);
                    let list = lvgl::lv_obj_get_child(root, 2);
                    // The top spacer comes before the first row.
                    let first = lvgl::lv_obj_get_child(list, 1);
                    lvgl::lv_obj_get_coords(first, &mut bounds);
                }
                Ok(Point::new(
                    i16::try_from((bounds.x1 + bounds.x2) / 2).unwrap(),
                    i16::try_from((bounds.y1 + bounds.y2) / 2).unwrap(),
                ))
            })
            .unwrap()
    }

    /// Return a point in the last entry of the first page. Leave two pixels of scroll range so
    /// the test can reach the last list row without loading the next page.
    fn last_entry_point(
        manager: &'static Manager,
        browser: core::ptr::NonNull<FileBrowser>,
    ) -> Point {
        use graphics::lvgl;
        manager
            .with_lvgl_sync(|access| {
                let root = unsafe { browser.as_ref().root() }.get(access)?.as_ptr();
                // SAFETY: the manager holds the graphics lock and the browser is live.
                unsafe {
                    let list = lvgl::lv_obj_get_child(root, 2);
                    lvgl::lv_obj_update_layout(list);
                    let grid = lvgl::lv_obj_get_style_flex_flow(list, 0)
                        == lvgl::lv_flex_flow_t_LV_FLEX_FLOW_ROW_WRAP;
                    if !grid {
                        let bottom = lvgl::lv_obj_get_scroll_bottom(list);
                        assert!(bottom > 2);
                        lvgl::lv_obj_scroll_to_y(list, bottom - 2, false);
                        lvgl::lv_obj_update_layout(list);
                    }
                    let row = (0..lvgl::lv_obj_get_child_count(list))
                        .map(|index| lvgl::lv_obj_get_child(list, index as i32))
                        .find(|row| {
                            if lvgl::lv_obj_has_flag(*row, lvgl::lv_obj_flag_t_LV_OBJ_FLAG_HIDDEN) {
                                return false;
                            }
                            let label = lvgl::lv_obj_get_child(*row, i32::from(grid));
                            if label.is_null() {
                                return false;
                            }
                            let name = std::ffi::CStr::from_ptr(lvgl::lv_label_get_text(label));
                            name.to_bytes().ends_with(b"file14")
                        })
                        .expect("file14 must stay bound after paging");
                    let mut row_bounds = lvgl::lv_area_t::default();
                    let mut list_bounds = lvgl::lv_area_t::default();
                    lvgl::lv_obj_get_coords(row, &mut row_bounds);
                    lvgl::lv_obj_get_coords(list, &mut list_bounds);
                    let x = (row_bounds.x1 + row_bounds.x2) / 2;
                    let top = row_bounds.y1.max(list_bounds.y1);
                    let bottom = row_bounds.y2.min(list_bounds.y2);
                    assert!(top < bottom);
                    Ok(Point::new(x as i16, ((top + bottom) / 2) as i16))
                }
            })
            .unwrap()
    }

    /// Tap the last entry of the first page.
    fn select_last_entry(manager: &'static Manager, browser: core::ptr::NonNull<FileBrowser>) {
        let point = last_entry_point(manager, browser);
        // An open-file picker selects on the first tap and confirms on the second.
        tap(manager, point);
        assert_eq!(
            browser_state(manager, browser).0,
            FileBrowserStatus::Pending
        );
        tap(manager, point);
        let (status, selected, _) = browser_state(manager, browser);
        assert_eq!(status, FileBrowserStatus::Selected);
        assert_eq!(selected.as_deref(), Some("/files/file14"));
    }

    fn turn_wheel_during_press(manager: &'static Manager, point: Point, wheel_delta: i16) {
        let pressed = InputData::new(point, State::Pressed, Key::Character(0), false);
        POINTER.0.lock().unwrap().extend([
            pressed,
            InputData {
                wheel_delta,
                ..pressed
            },
        ]);
        read_inputs(manager);
    }

    fn release_pointer(manager: &'static Manager, point: Point) {
        POINTER.0.lock().unwrap().push_back(InputData::new(
            point,
            State::Released,
            Key::Character(0),
            false,
        ));
        read_inputs(manager);
    }

    /// The name of entry `index` of `/files` in sort order, once `a_new_file` exists.
    fn entry_name(index: usize) -> String {
        if index == 0 {
            String::from("a_new_file")
        } else {
            format!("file{:02}", index - 1)
        }
    }

    /// Walk the keypad over three pages forward and back to the first entry. After each step the
    /// loaded page must show the entry that the focus reached.
    fn walk_with_keypad(manager: &'static Manager, browser: core::ptr::NonNull<FileBrowser>) {
        manager
            .with_lvgl_sync(|access| {
                // SAFETY: the graphics lock is held and the browser is live.
                unsafe {
                    browser
                        .as_ref()
                        .reset(access, FileBrowserMode::Browse, "/files")
                }
            })
            .unwrap();
        for index in 1..=35 {
            press(manager, Key::Down);
            assert!(
                visible_rows(manager, browser)
                    .iter()
                    .any(|row| row.ends_with(&entry_name(index))),
                "{} is bound after forward step {index}",
                entry_name(index)
            );
        }
        for index in (0..35).rev() {
            press(manager, Key::Up);
            assert!(
                visible_rows(manager, browser)
                    .iter()
                    .any(|row| row.ends_with(&entry_name(index))),
                "{} is bound after backward step {index}",
                entry_name(index)
            );
        }
        assert_eq!(browser_state(manager, browser).2.as_deref(), Some("/files"));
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

    /// Both scenarios share one graphics manager: it installs process-wide
    /// LVGL state, so a second initialization in the same test process fails.
    /// Test runners that put several tests in one process (for example the
    /// coverage run) would otherwise make the two scenarios race.
    #[task::test]
    async fn toolbar_wheel_and_view_controls() {
        let time = Box::leak(Box::new(
            time::Manager::new(&testing_support::TimeDevice).unwrap(),
        ));
        let manager: &'static Manager = Box::leak(Box::new(
            graphics::initialize_with_input_devices(
                time,
                &Screen,
                &[(&KEYPAD, InputKind::Keypad), (&POINTER, InputKind::Pointer)],
                1024,
                false,
            )
            .await,
        ));
        toolbar_and_wheel_controls(time, manager).await;
        toolbar_controls_and_view_navigation(time, manager).await;
    }

    async fn toolbar_and_wheel_controls(
        time: &'static time::Manager<'static>,
        manager: &'static Manager,
    ) {
        const HOME: i32 = 1;
        const REFRESH: i32 = 2;
        let task_manager = task::test_manager();
        let caller = task_manager.get_current_task_identifier().await;
        let users = Box::leak(Box::new(users::Manager::new()));
        let device = file_system::MemoryDevice::<512>::new_static(1024 * 512);
        let options = little_fs::Options::new(256);
        little_fs::FileSystem::format(device, options).unwrap();
        let file_system = little_fs::FileSystem::new(device, options).unwrap();
        let vfs: &'static virtual_file_system::VirtualFileSystem = Box::leak(Box::new(
            virtual_file_system::initialize(task_manager, users, time, file_system, 1).unwrap(),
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
        let open = |directory: &str, home: Option<&str>| {
            manager
                .with_lvgl_sync(|access| unsafe {
                    FileBrowser::new(
                        access,
                        window.as_object(),
                        vfs,
                        caller,
                        FileBrowserMode::Browse,
                        directory,
                        home,
                    )
                })
                .unwrap()
        };

        // Up, Home, Refresh, path, new folder, sort and the view toggle.
        let toggle_count = u32::from(cfg!(feature = "file_browser_grid"));
        let browser = open("/files", Some("/home"));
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
            let browser = open("/files", Some(home));
            toolbar(manager, browser, Some(HOME));
            assert_eq!(browser_state(manager, browser).2.as_deref(), Some("/files"));
        }

        // Without a home directory, the toolbar has no Home control.
        assert_eq!(
            toolbar(manager, open("/files", None), None),
            5 + toggle_count
        );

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

        vfs.create_directory(caller, &"/wheel").await.unwrap();
        for index in 0..16 {
            vfs.create_directory(caller, &format!("/wheel/folder{index:02}").as_str())
                .await
                .unwrap();
        }

        // At the top edge the wheel cannot move the list. The original row opens.
        let browser = open("/wheel", None);
        let point = first_row_point(manager, browser);
        turn_wheel_during_press(manager, point, 1);
        release_pointer(manager, point);
        assert_eq!(
            browser_state(manager, browser).2.as_deref(),
            Some("/wheel/folder00")
        );

        // Scrolling can bind the pressed row to a different directory before release.
        let browser = open("/wheel", None);
        let original = visible_rows(manager, browser);
        let point = first_row_point(manager, browser);
        turn_wheel_during_press(manager, point, -1);
        let scrolled = visible_rows(manager, browser);
        release_pointer(manager, point);
        let directory = browser_state(manager, browser).2;
        if cfg!(feature = "pointer_wheel") {
            assert_ne!(scrolled.first(), original.first());
            assert_eq!(directory.as_deref(), Some("/wheel"));
        } else {
            assert_eq!(scrolled, original);
            assert_eq!(directory.as_deref(), Some("/wheel/folder00"));
        }
    }

    async fn toolbar_controls_and_view_navigation(
        time: &'static time::Manager<'static>,
        manager: &'static Manager,
    ) {
        const HOME: i32 = 1;
        const REFRESH: i32 = 2;
        let task_manager = task::test_manager();
        let caller = task_manager.get_current_task_identifier().await;
        let users = Box::leak(Box::new(users::Manager::new()));
        let device = file_system::MemoryDevice::<512>::new_static(1024 * 512);
        let options = little_fs::Options::new(256);
        little_fs::FileSystem::format(device, options).unwrap();
        let file_system = little_fs::FileSystem::new(device, options).unwrap();
        let vfs: &'static virtual_file_system::VirtualFileSystem = Box::leak(Box::new(
            virtual_file_system::initialize(task_manager, users, time, file_system, 1).unwrap(),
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

        // Up, Home, Refresh, path, new folder, sort and the view toggle.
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
        // The keypad walks over several pages forward and backward in the list view.
        walk_with_keypad(manager, open(None));
        manager
            .with_lvgl_sync(|_| {
                // SAFETY: the manager holds the graphics lock and the window is live.
                unsafe { graphics::lvgl::lv_obj_set_size(window.as_object(), 320, 230) };
                Ok(())
            })
            .unwrap();
        let open_picker = || {
            manager
                .with_lvgl_sync(|access| unsafe {
                    FileBrowser::new(
                        access,
                        window.as_object(),
                        vfs,
                        caller,
                        FileBrowserMode::OpenFile,
                        "/files",
                        None,
                    )
                })
                .unwrap()
        };
        // A pointer press on the last bound entry must not send the first keypad step to the
        // toolbar. The step must load the overlapping next page and focus its next entry.
        let browser = open_picker();
        tap(manager, last_entry_point(manager, browser));
        press(manager, Key::Down);
        assert!(
            visible_rows(manager, browser)
                .iter()
                .any(|name| name.ends_with("file15"))
        );
        let keypad_group = || {
            use graphics::lvgl;
            manager
                .with_lvgl_sync(|_| {
                    // SAFETY: the session protects the live input list.
                    unsafe {
                        let mut device = lvgl::lv_indev_get_next(core::ptr::null_mut());
                        while !device.is_null() {
                            if lvgl::lv_indev_get_type(device)
                                == lvgl::lv_indev_type_t_LV_INDEV_TYPE_KEYPAD
                            {
                                return Ok(lvgl::lv_indev_get_group(device));
                            }
                            device = lvgl::lv_indev_get_next(device);
                        }
                    }
                    panic!("keypad must exist");
                })
                .unwrap()
        };
        let previous_group = keypad_group();
        let selection = open_picker();
        assert_ne!(keypad_group(), previous_group);
        select_last_entry(manager, selection);
        assert_eq!(keypad_group(), previous_group);
        #[cfg(feature = "file_browser_grid")]
        {
            let browser = open_picker();
            toolbar(manager, browser, Some(-1));
            tap(manager, last_entry_point(manager, browser));
            press(manager, Key::Down);
            assert!(
                visible_rows(manager, browser)
                    .iter()
                    .any(|name| name == "file15")
            );
            // Return to the list for the following checks.
            toolbar(manager, open_picker(), Some(-1));
        }
        manager
            .with_lvgl_sync(|_| {
                // SAFETY: the manager holds the graphics lock and the window is live.
                unsafe { graphics::lvgl::lv_obj_set_size(window.as_object(), 320, 240) };
                Ok(())
            })
            .unwrap();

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

            // The keypad walks over several pages forward and backward in the grid view.
            walk_with_keypad(manager, open(None));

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
