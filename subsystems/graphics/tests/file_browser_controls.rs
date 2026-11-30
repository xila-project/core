//! Toolbar controls of the file browser: Home and Refresh.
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

    /// Text of the visible rows (icon and name), in display order.
    fn visible_rows(
        manager: &'static Manager,
        browser: core::ptr::NonNull<FileBrowser>,
    ) -> Vec<String> {
        use graphics::lvgl;
        // SAFETY: called with the graphics lock held, on live objects of the browser.
        unsafe fn first_label(object: *mut lvgl::lv_obj_t) -> Option<String> {
            unsafe {
                if lvgl::lv_obj_has_flag(object, lvgl::lv_obj_flag_t_LV_OBJ_FLAG_HIDDEN) {
                    return None;
                }
                if lvgl::lv_obj_check_type(object, &raw const lvgl::lv_label_class) {
                    let text = std::ffi::CStr::from_ptr(lvgl::lv_label_get_text(object));
                    return Some(text.to_string_lossy().into_owned());
                }
                (0..lvgl::lv_obj_get_child_count(object))
                    .find_map(|index| first_label(lvgl::lv_obj_get_child(object, index as i32)))
            }
        }
        manager
            .with_lvgl_sync(|access| {
                // SAFETY: the graphics lock is held and the browser is live.
                let root = unsafe { browser.as_ref().root() }.get(access)?.as_ptr();
                // SAFETY: as above; child 2 of the root is the list.
                Ok(unsafe {
                    let list = lvgl::lv_obj_get_child(root, 2);
                    (0..lvgl::lv_obj_get_child_count(list))
                        .filter_map(|index| first_label(lvgl::lv_obj_get_child(list, index as i32)))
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
        assert_eq!(toolbar(manager, browser, None), 6);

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
        assert_eq!(toolbar(manager, open(None), None), 5);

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
    }
}
