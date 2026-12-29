//! Row actions, name entry and New Folder of an action-enabled file browser.
//!
//! A separate test binary, because one process holds only one graphics manager.
#![cfg(all(target_os = "linux", feature = "file_browser_actions"))]
extern crate alloc;
testing_support::instantiate_global_allocator!();

mod tests {
    use core::{
        ffi::CStr,
        ptr::{NonNull, null_mut},
        task::{Context, Poll},
    };
    use device::screen::{GET_RESOLUTION, Point, SET_DRAWING_AREA, WAS_RESIZED};
    use file_system::{
        AccessFlags, ControlCommand, CreateFlags, DirectBaseOperations, DirectCharacterDevice,
        Flags, MountOperations, Size,
    };
    use graphics::{
        EventKind, FileBrowser, FileBrowserMode, FileBrowserStatus, Manager, OwnedWindow,
        file_browser::BrowseAction, lvgl,
    };
    use lvgl_rust::Component;
    use portable_atomic::{AtomicBool, AtomicI32, Ordering};
    use shared::AnyByLayout;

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

    struct Fixture {
        manager: &'static Manager,
        window: OwnedWindow,
        browser: NonNull<FileBrowser>,
    }

    impl Fixture {
        /// Send `code` to a descendant of the browser root, found by child indices.
        fn send(&self, path: &[i32], code: lvgl::lv_event_code_t) {
            self.object(path, |object| {
                // SAFETY: the object is live and the graphics lock is held.
                unsafe { lvgl::lv_obj_send_event(object, code, null_mut()) };
            });
        }

        /// Send the key `key` to a descendant of the browser root.
        fn press(&self, path: &[i32], mut key: u32) {
            self.object(path, |object| {
                // SAFETY: the object is live, the graphics lock is held and `key` outlives the
                // event.
                unsafe {
                    lvgl::lv_obj_send_event(
                        object,
                        lvgl::lv_event_code_t_LV_EVENT_KEY,
                        (&raw mut key).cast(),
                    )
                };
            });
        }

        fn set_text(&self, path: &[i32], text: &CStr) {
            self.object(path, |object| {
                // SAFETY: the object is a live text area and the graphics lock is held.
                unsafe { lvgl::lv_textarea_set_text(object, text.as_ptr()) };
            });
        }

        fn text(&self, path: &[i32]) -> String {
            self.object(path, |object| {
                // SAFETY: the object is a live text area and the graphics lock is held.
                unsafe { CStr::from_ptr(lvgl::lv_textarea_get_text(object)) }
                    .to_string_lossy()
                    .into_owned()
            })
        }

        fn object<R>(&self, path: &[i32], access: impl FnOnce(*mut lvgl::lv_obj_t) -> R) -> R {
            self.manager
                .with_lvgl_sync(|lv| {
                    // SAFETY: the graphics lock is held and the browser is live.
                    let mut object = unsafe { self.browser.as_ref().root() }.get(lv)?.as_ptr();
                    for &index in path {
                        // SAFETY: as above.
                        object = unsafe { lvgl::lv_obj_get_child(object, index) };
                        assert!(!object.is_null());
                    }
                    Ok(access(object))
                })
                .unwrap()
        }

        /// Deliver the posted notification, then report whether the window got `READY`.
        fn ready(&mut self) -> bool {
            self.manager
                .with_lvgl_sync(|_| Ok(()))
                .expect("drain the posted notification");
            self.manager
                .with_lvgl_sync(|lv| {
                    let mut ready = false;
                    while let Some(event) = self.window.pop_event(lv) {
                        ready |= event.code == EventKind::Ready;
                    }
                    Ok(ready)
                })
                .unwrap()
        }

        fn action(&self) -> Option<BrowseAction> {
            self.manager
                .with_lvgl_sync(|lv| {
                    // SAFETY: the graphics lock is held and the browser is live.
                    Ok(unsafe { self.browser.as_ref() }.take_action(lv))
                })
                .unwrap()
        }

        fn request_name(&self, initial: &CStr) {
            self.manager
                .with_lvgl_sync(|lv| {
                    // SAFETY: the graphics lock is held and the browser is live.
                    unsafe { self.browser.as_ref() }.request_name(lv, initial, c"New name")
                })
                .unwrap();
        }

        fn directory(&self) -> String {
            self.manager
                .with_lvgl_sync(|_| {
                    // SAFETY: the graphics lock is held while the path is copied.
                    Ok(unsafe { self.browser.as_ref().directory() }
                        .map(String::from)
                        .unwrap_or_default())
                })
                .unwrap()
        }
    }

    /// Position and state that the next read of the pointer reports.
    static X: AtomicI32 = AtomicI32::new(0);
    static Y: AtomicI32 = AtomicI32::new(0);
    static TOUCHED: AtomicBool = AtomicBool::new(false);
    /// State that the next read of the keypad reports.
    static ENTER: AtomicBool = AtomicBool::new(false);

    fn state(pressed: &AtomicBool) -> lvgl::lv_indev_state_t {
        if pressed.load(Ordering::Relaxed) {
            lvgl::lv_indev_state_t_LV_INDEV_STATE_PRESSED
        } else {
            lvgl::lv_indev_state_t_LV_INDEV_STATE_RELEASED
        }
    }

    unsafe extern "C" fn read_pointer(_: *mut lvgl::lv_indev_t, data: *mut lvgl::lv_indev_data_t) {
        // SAFETY: LVGL passes a valid data structure to the read callback.
        unsafe {
            (*data).point.x = X.load(Ordering::Relaxed);
            (*data).point.y = Y.load(Ordering::Relaxed);
            (*data).state = state(&TOUCHED);
        }
    }

    unsafe extern "C" fn read_keypad(_: *mut lvgl::lv_indev_t, data: *mut lvgl::lv_indev_data_t) {
        // SAFETY: LVGL passes a valid data structure to the read callback.
        unsafe {
            (*data).key = lvgl::lv_key_t_LV_KEY_ENTER;
            (*data).state = state(&ENTER);
        }
    }

    /// Install an input device and return it. Install it before the browser, which gives its
    /// focus group to the keypad.
    fn install(
        manager: &'static Manager,
        kind: lvgl::lv_indev_type_t,
        read: unsafe extern "C" fn(*mut lvgl::lv_indev_t, *mut lvgl::lv_indev_data_t),
    ) -> *mut lvgl::lv_indev_t {
        let mut device = null_mut();
        manager
            .with_lvgl_sync(|_| {
                // SAFETY: the graphics lock is held.
                unsafe {
                    device = lvgl::lv_indev_create();
                    lvgl::lv_indev_set_type(device, kind);
                    lvgl::lv_indev_set_read_cb(device, Some(read));
                }
                Ok(())
            })
            .unwrap();
        device
    }

    impl Fixture {
        /// Let LVGL read `device`. A long press time of 0 makes a held press a long press.
        fn read(&self, device: *mut lvgl::lv_indev_t, long: bool) {
            self.manager
                .with_lvgl_sync(|_| {
                    // SAFETY: the graphics lock is held and the device is live.
                    unsafe {
                        lvgl::lv_indev_set_long_press_time(device, if long { 0 } else { u16::MAX });
                        lvgl::lv_indev_read(device);
                    }
                    Ok(())
                })
                .unwrap();
        }

        /// Touch the middle of a row, drag it up by `distance` pixels and release it.
        fn touch(&self, pointer: *mut lvgl::lv_indev_t, row: &[i32], long: bool, distance: i32) {
            self.object(row, |row| {
                let mut area = lvgl::lv_area_t {
                    x1: 0,
                    y1: 0,
                    x2: 0,
                    y2: 0,
                };
                // SAFETY: the row is live and the graphics lock is held.
                unsafe {
                    lvgl::lv_obj_update_layout(row);
                    lvgl::lv_obj_get_coords(row, &mut area);
                }
                X.store((area.x1 + area.x2) / 2, Ordering::Relaxed);
                Y.store((area.y1 + area.y2) / 2, Ordering::Relaxed);
            });
            TOUCHED.store(true, Ordering::Relaxed);
            self.read(pointer, long);
            for _ in 0..4 {
                Y.fetch_sub(distance / 4, Ordering::Relaxed);
                self.read(pointer, long);
            }
            TOUCHED.store(false, Ordering::Relaxed);
            self.read(pointer, long);
        }

        /// Focus a row, then press and release the select key.
        fn select(&self, keypad: *mut lvgl::lv_indev_t, row: &[i32], long: bool) {
            // SAFETY: the row is live and the graphics lock is held.
            self.object(row, |row| unsafe { lvgl::lv_group_focus_obj(row) });
            ENTER.store(true, Ordering::Relaxed);
            self.read(keypad, long);
            self.read(keypad, long);
            ENTER.store(false, Ordering::Relaxed);
            self.read(keypad, long);
        }

        fn reset(&mut self, mode: FileBrowserMode, directory: &str) {
            self.manager
                .with_lvgl_sync(|lv| {
                    // SAFETY: the graphics lock is held, and the browser and its parent are live.
                    unsafe { self.browser.as_ref().reset(lv, mode, directory) }
                })
                .unwrap();
        }
    }

    // Child 0 of the root is the toolbar, child 2 the list and child 3 the bar. Row 0 of the
    // list follows the top spacer. The toolbar without Home starts with Up, Refresh, path and
    // New Folder.
    const UP: [i32; 2] = [0, 0];
    const PATH: [i32; 2] = [0, 2];
    const NEW_FOLDER: [i32; 2] = [0, 3];
    const FIRST_ROW: [i32; 2] = [2, 1];
    const SECOND_ROW: [i32; 2] = [2, 2];
    const LIST: [i32; 1] = [2];
    const BAR: [i32; 1] = [3];
    const CANCEL: [i32; 2] = [3, 0];
    const CONFIRM: [i32; 2] = [3, 1];

    #[task::test]
    async fn long_press_and_name_entry_report_actions() {
        let time = Box::leak(Box::new(
            time::Manager::new(&testing_support::TimeDevice).unwrap(),
        ));
        let manager: &'static Manager = Box::leak(Box::new(
            graphics::initialize_with_input_devices(time, &Screen, &[], 1024, false).await,
        ));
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
        vfs.create_directory(caller, &"/files").await.unwrap();
        vfs.create_directory(caller, &"/files/folder")
            .await
            .unwrap();
        virtual_file_system::File::open(
            vfs,
            caller,
            "/files/item",
            Flags::new(AccessFlags::Write, Some(CreateFlags::Create), None),
        )
        .await
        .unwrap()
        .close(vfs)
        .await
        .unwrap();

        // A directory with more entries than the list shows, so that a drag scrolls it.
        vfs.create_directory(caller, &"/open").await.unwrap();
        vfs.create_directory(caller, &"/open/directory")
            .await
            .unwrap();
        for index in 0..10 {
            virtual_file_system::File::open(
                vfs,
                caller,
                format!("/open/file{index}").as_str(),
                Flags::new(AccessFlags::Write, Some(CreateFlags::Create), None),
            )
            .await
            .unwrap()
            .close(vfs)
            .await
            .unwrap();
        }
        let pointer = install(
            manager,
            lvgl::lv_indev_type_t_LV_INDEV_TYPE_POINTER,
            read_pointer,
        );
        let keypad = install(
            manager,
            lvgl::lv_indev_type_t_LV_INDEV_TYPE_KEYPAD,
            read_keypad,
        );

        let window = manager
            .with_lvgl_sync(|lv| manager.create_window(lv))
            .unwrap();
        let browser = manager
            .with_lvgl_sync(|lv| unsafe {
                FileBrowser::new(
                    lv,
                    window.as_object(),
                    vfs,
                    caller,
                    FileBrowserMode::Browse,
                    "/files",
                    None,
                )
            })
            .unwrap();
        let mut fixture = Fixture {
            manager,
            window,
            browser,
        };

        // Without actions, rows report nothing and a name request is refused.
        fixture.send(&FIRST_ROW, lvgl::lv_event_code_t_LV_EVENT_LONG_PRESSED);
        fixture.send(&SECOND_ROW, lvgl::lv_event_code_t_LV_EVENT_CLICKED);
        assert!(!fixture.ready());
        assert!(fixture.action().is_none());
        assert!(
            manager
                .with_lvgl_sync(|lv| {
                    // SAFETY: the graphics lock is held and the browser is live.
                    unsafe { fixture.browser.as_ref() }.request_name(lv, c"item", c"New name")
                })
                .is_err()
        );

        manager
            .with_lvgl_sync(|lv| {
                // SAFETY: the graphics lock is held and the browser is live.
                unsafe { fixture.browser.as_ref() }.enable_actions(lv);
                Ok(())
            })
            .unwrap();

        // A long press reports the entry. The click that ends it does not open the entry.
        fixture.send(&FIRST_ROW, lvgl::lv_event_code_t_LV_EVENT_LONG_PRESSED);
        fixture.send(&FIRST_ROW, lvgl::lv_event_code_t_LV_EVENT_CLICKED);
        assert!(fixture.ready());
        assert!(matches!(
            fixture.action(),
            Some(BrowseAction::Entry(path)) if path == "/files/folder"
        ));
        assert!(fixture.action().is_none());
        assert_eq!(fixture.directory(), "/files");

        // A long press while an action is pending keeps the first action and sends `READY`
        // again. The client can then receive a `READY` with no action, which it ignores.
        fixture.send(&FIRST_ROW, lvgl::lv_event_code_t_LV_EVENT_LONG_PRESSED);
        assert!(fixture.ready());
        fixture.send(&FIRST_ROW, lvgl::lv_event_code_t_LV_EVENT_LONG_PRESSED);
        assert!(fixture.ready());
        assert!(matches!(fixture.action(), Some(BrowseAction::Entry(_))));
        assert!(fixture.action().is_none());

        // A full post queue loses the signal. The next long press sends it again.
        manager
            .with_lvgl_sync(|lv| {
                // Fill the queue until it refuses a post, whatever its number of slots is.
                while lv.post(|_: &mut lvgl_rust::Lvgl, ()| {}, ()).is_ok() {}
                // SAFETY: the graphics lock is held and the browser is live.
                let root = unsafe { fixture.browser.as_ref().root() }.get(lv)?.as_ptr();
                // SAFETY: the root has a list with a first row, as `FIRST_ROW` describes.
                unsafe {
                    let row = lvgl::lv_obj_get_child(
                        lvgl::lv_obj_get_child(root, FIRST_ROW[0]),
                        FIRST_ROW[1],
                    );
                    lvgl::lv_obj_send_event(
                        row,
                        lvgl::lv_event_code_t_LV_EVENT_LONG_PRESSED,
                        null_mut(),
                    );
                }
                Ok(())
            })
            .unwrap();
        assert!(!fixture.ready());
        fixture.send(&FIRST_ROW, lvgl::lv_event_code_t_LV_EVENT_LONG_PRESSED);
        assert!(fixture.ready());
        assert!(matches!(fixture.action(), Some(BrowseAction::Entry(_))));

        // The confirm button and the keyboard of the field accept a name.
        for (object, code) in [
            (&CONFIRM, lvgl::lv_event_code_t_LV_EVENT_CLICKED),
            (&PATH, lvgl::lv_event_code_t_LV_EVENT_READY),
        ] {
            fixture.request_name(c"item");
            fixture.object(&BAR, |bar| {
                // SAFETY: the bar is live and the graphics lock is held.
                let hidden =
                    unsafe { lvgl::lv_obj_has_flag(bar, lvgl::lv_obj_flag_t_LV_OBJ_FLAG_HIDDEN) };
                assert!(!hidden);
            });
            // Navigation, rows and row keys do nothing during name entry.
            fixture.send(&UP, lvgl::lv_event_code_t_LV_EVENT_CLICKED);
            fixture.send(&PATH, lvgl::lv_event_code_t_LV_EVENT_CLICKED);
            for key in [
                lvgl::lv_key_t_LV_KEY_LEFT,
                lvgl::lv_key_t_LV_KEY_RIGHT,
                lvgl::lv_key_t_LV_KEY_BACKSPACE,
            ] {
                fixture.press(&FIRST_ROW, key);
            }
            fixture.send(&FIRST_ROW, lvgl::lv_event_code_t_LV_EVENT_CLICKED);
            fixture.send(&FIRST_ROW, lvgl::lv_event_code_t_LV_EVENT_SHORT_CLICKED);
            fixture.send(&FIRST_ROW, lvgl::lv_event_code_t_LV_EVENT_LONG_PRESSED);
            assert!(!fixture.ready());
            assert_eq!(fixture.directory(), "/files");

            fixture.send(object, code);
            assert!(fixture.ready());
            assert!(matches!(
                fixture.action(),
                Some(BrowseAction::Name(Some(name))) if name == "item"
            ));
        }

        fixture.request_name(c"item");
        fixture.send(&CANCEL, lvgl::lv_event_code_t_LV_EVENT_CLICKED);
        assert!(fixture.ready());
        assert!(matches!(fixture.action(), Some(BrowseAction::Name(None))));

        // Escape cancels name entry.
        fixture.request_name(c"item");
        fixture.press(&PATH, lvgl::lv_key_t_LV_KEY_ESC);
        assert!(fixture.ready());
        assert!(matches!(fixture.action(), Some(BrowseAction::Name(None))));
        assert_eq!(fixture.text(&PATH), "/files");

        // Escape leaves the New Folder entry. Rows report nothing during the entry.
        fixture.send(&NEW_FOLDER, lvgl::lv_event_code_t_LV_EVENT_CLICKED);
        assert_eq!(fixture.text(&PATH), "");
        fixture.send(&FIRST_ROW, lvgl::lv_event_code_t_LV_EVENT_LONG_PRESSED);
        fixture.send(&SECOND_ROW, lvgl::lv_event_code_t_LV_EVENT_SHORT_CLICKED);
        assert!(!fixture.ready());
        fixture.press(&PATH, lvgl::lv_key_t_LV_KEY_ESC);
        assert_eq!(fixture.text(&PATH), "/files");

        // The keyboard of the field creates the folder and ends the entry.
        fixture.send(&NEW_FOLDER, lvgl::lv_event_code_t_LV_EVENT_CLICKED);
        fixture.set_text(&PATH, c"new");
        fixture.send(&PATH, lvgl::lv_event_code_t_LV_EVENT_READY);
        assert_eq!(fixture.text(&PATH), "/files");
        assert!(matches!(
            vfs.create_directory(caller, &"/files/new").await,
            Err(io_error::Kind::AlreadyExists)
        ));

        // A short click still opens a directory.
        fixture.send(&FIRST_ROW, lvgl::lv_event_code_t_LV_EVENT_SHORT_CLICKED);
        assert_eq!(fixture.directory(), "/files/folder");

        // A refresh shows an entry that the client created.
        vfs.create_directory(caller, &"/files/folder/inside")
            .await
            .unwrap();
        manager
            .with_lvgl_sync(|lv| {
                // SAFETY: the graphics lock is held and the browser is live.
                unsafe { fixture.browser.as_ref() }.refresh(lv);
                Ok(())
            })
            .unwrap();
        fixture.send(&FIRST_ROW, lvgl::lv_event_code_t_LV_EVENT_SHORT_CLICKED);
        assert_eq!(fixture.directory(), "/files/folder/inside");

        // A tap and the select key on a file report that the client opens it.
        fixture.reset(FileBrowserMode::Browse, "/open");
        assert!(!fixture.ready());
        fixture.touch(pointer, &SECOND_ROW, false, 0);
        assert!(fixture.ready());
        assert!(matches!(
            fixture.action(),
            Some(BrowseAction::Open(path)) if path == "/open/file0"
        ));
        assert!(fixture.action().is_none());
        assert_eq!(fixture.text(&PATH), "/open/file0");
        fixture.select(keypad, &SECOND_ROW, false);
        assert!(fixture.ready());
        assert!(matches!(fixture.action(), Some(BrowseAction::Open(_))));

        // The release after a long press does not open the file.
        fixture.touch(pointer, &SECOND_ROW, true, 0);
        assert!(fixture.ready());
        assert!(matches!(fixture.action(), Some(BrowseAction::Entry(_))));
        assert!(fixture.action().is_none());
        fixture.select(keypad, &SECOND_ROW, true);
        assert!(fixture.ready());
        assert!(matches!(fixture.action(), Some(BrowseAction::Entry(_))));
        assert!(fixture.action().is_none());

        // A name request drops an action that the client did not take.
        fixture.touch(pointer, &SECOND_ROW, false, 0);
        fixture.request_name(c"item");
        assert!(fixture.ready());
        assert!(fixture.action().is_none());
        fixture.send(&CANCEL, lvgl::lv_event_code_t_LV_EVENT_CLICKED);
        assert!(fixture.ready());
        assert!(matches!(fixture.action(), Some(BrowseAction::Name(None))));

        // A drag scrolls the list and opens nothing.
        fixture.touch(pointer, &SECOND_ROW, false, 80);
        // SAFETY: the list is live and the graphics lock is held.
        assert!(fixture.object(&LIST, |list| unsafe { lvgl::lv_obj_get_scroll_y(list) }) > 0);
        assert!(!fixture.ready());
        assert!(fixture.action().is_none());

        // A tap on a directory opens it in the browser.
        fixture.reset(FileBrowserMode::Browse, "/open");
        fixture.touch(pointer, &FIRST_ROW, false, 0);
        assert_eq!(fixture.directory(), "/open/directory");
        assert!(!fixture.ready());
        assert!(fixture.action().is_none());

        // A picker selects the file and reports no action.
        fixture.reset(FileBrowserMode::OpenFile, "/open");
        fixture.touch(pointer, &SECOND_ROW, false, 0);
        assert_eq!(fixture.text(&PATH), "/open/file0");
        assert!(!fixture.ready());
        assert!(fixture.action().is_none());

        // An action-enabled picker reports its result with `READY`.
        manager
            .with_lvgl_sync(|lv| {
                // SAFETY: the graphics lock is held, and the browser and its parent are live.
                unsafe {
                    fixture
                        .browser
                        .as_mut()
                        .reset(lv, FileBrowserMode::OpenFile, "/files")
                }
            })
            .unwrap();
        fixture.send(&CANCEL, lvgl::lv_event_code_t_LV_EVENT_CLICKED);
        assert!(fixture.ready());
        // A picker reports its result in its status, not as an action.
        // SAFETY: the browser is live and no other thread changes it.
        assert_eq!(
            unsafe { fixture.browser.as_ref() }.status(),
            FileBrowserStatus::Cancelled
        );
        assert!(fixture.action().is_none());
    }
}
