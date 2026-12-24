//! The question of the save mode before it selects an existing file.
//!
//! A separate test binary, because one process holds only one graphics manager.
#![cfg(target_os = "linux")]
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
        ControlCommand, DirectBaseOperations, DirectCharacterDevice, MountOperations, Size,
    };
    use graphics::{FileBrowser, FileBrowserMode, FileBrowserStatus, Manager, lvgl::*};
    use lvgl_rust::Component;
    use portable_atomic::{AtomicBool, AtomicU32, Ordering};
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

    /// Key and state that the next read of the keypad reports.
    static KEY: AtomicU32 = AtomicU32::new(lv_key_t_LV_KEY_ENTER);
    static PRESSED: AtomicBool = AtomicBool::new(false);

    unsafe extern "C" fn read_keypad(_: *mut lv_indev_t, data: *mut lv_indev_data_t) {
        // SAFETY: LVGL passes a valid data structure to the read callback.
        unsafe {
            (*data).key = KEY.load(Ordering::Relaxed);
            (*data).state = if PRESSED.load(Ordering::Relaxed) {
                lv_indev_state_t_LV_INDEV_STATE_PRESSED
            } else {
                lv_indev_state_t_LV_INDEV_STATE_RELEASED
            };
        }
    }

    /// Run `access` under the graphics lock. Posted work runs before and after it.
    fn locked<R>(manager: &'static Manager, access: impl FnOnce() -> R) -> R {
        manager.with_lvgl_sync(|_| Ok(access())).unwrap()
    }

    struct Picker {
        manager: &'static Manager,
        browser: NonNull<FileBrowser>,
        root: *mut lv_obj_t,
        keypad: *mut lv_indev_t,
    }

    impl Picker {
        fn reset(&self, initial: &str) {
            self.manager
                .with_lvgl_sync(|lv| {
                    // SAFETY: the graphics lock is held and the browser is live.
                    unsafe {
                        self.browser
                            .as_ref()
                            .reset(lv, FileBrowserMode::SaveFile, initial)
                    }
                })
                .unwrap();
        }

        fn status(&self) -> (FileBrowserStatus, Option<String>) {
            locked(self.manager, || {
                // SAFETY: the graphics lock is held and the browser is live.
                let browser = unsafe { self.browser.as_ref() };
                // SAFETY: as above; the path is copied at once.
                let path = unsafe { browser.selected_path() }.map(String::from);
                (browser.status(), path)
            })
        }

        /// Click the confirm button, the last control of the bottom bar.
        fn confirm(&self) {
            locked(self.manager, || {
                // SAFETY: the graphics lock is held and the browser is live.
                unsafe {
                    let confirm = lv_obj_get_child(lv_obj_get_child(self.root, 3), -1);
                    lv_obj_send_event(confirm, lv_event_code_t_LV_EVENT_CLICKED, null_mut());
                }
            });
        }

        /// The footer of the open question.
        fn footer(&self) -> Option<*mut lv_obj_t> {
            locked(self.manager, || {
                // SAFETY: the graphics lock is held and the browser is live.
                unsafe {
                    let last = lv_obj_get_child(self.root, -1);
                    core::ptr::eq(lv_obj_get_class(last), &lv_msgbox_backdrop_class)
                        .then(|| lv_msgbox_get_footer(lv_obj_get_child(last, 0)))
                }
            })
        }

        /// Click the button `index` of the question.
        fn answer(&self, index: i32) {
            let footer = self.footer().expect("an open question");
            locked(self.manager, || {
                // SAFETY: the graphics lock is held and the question is open.
                unsafe {
                    let button = lv_obj_get_child(footer, index);
                    lv_obj_send_event(button, lv_event_code_t_LV_EVENT_CLICKED, null_mut());
                }
            });
        }

        /// The focused object of the keypad.
        fn focused(&self) -> *mut lv_obj_t {
            locked(self.manager, || {
                // SAFETY: the graphics lock is held and the device is live.
                unsafe { lv_group_get_focused(lv_indev_get_group(self.keypad)) }
            })
        }

        /// The text field of the file name.
        fn name(&self) -> *mut lv_obj_t {
            unsafe fn find(object: *mut lv_obj_t) -> Option<*mut lv_obj_t> {
                // SAFETY: the caller holds the graphics lock and `object` is live.
                unsafe {
                    if core::ptr::eq(lv_obj_get_class(object), &lv_textarea_class)
                        && CStr::from_ptr(lv_textarea_get_placeholder_text(object)) == c"File name"
                    {
                        return Some(object);
                    }
                    (0..lv_obj_get_child_count(object))
                        .find_map(|index| find(lv_obj_get_child(object, index as i32)))
                }
            }
            // SAFETY: the graphics lock is held and the browser is live.
            locked(self.manager, || unsafe { find(self.root) }).expect("a name field")
        }
    }

    #[task::test]
    async fn saving_over_a_file_needs_an_answer() {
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
        vfs.set_permissions(
            caller,
            "/",
            file_system::Permissions::from_octal(0o755).unwrap(),
        )
        .await
        .unwrap();
        virtual_file_system::File::write_to_path(vfs, caller, "/old.txt", b"old")
            .await
            .unwrap();

        let (window, keypad) = manager
            .with_lvgl_sync(|lv| {
                // SAFETY: the graphics lock is held.
                let keypad = unsafe {
                    let keypad = lv_indev_create();
                    lv_indev_set_type(keypad, lv_indev_type_t_LV_INDEV_TYPE_KEYPAD);
                    lv_indev_set_read_cb(keypad, Some(read_keypad));
                    keypad
                };
                Ok((manager.create_window(lv)?, keypad))
            })
            .unwrap();
        // SAFETY: the graphics lock is held and the device is live.
        let original = locked(manager, || unsafe { lv_indev_get_group(keypad) });
        let (browser, root) = manager
            .with_lvgl_sync(|lv| {
                // SAFETY: the graphics lock is held and the window is live.
                unsafe {
                    let browser = FileBrowser::new(
                        lv,
                        window.as_object(),
                        vfs,
                        caller,
                        FileBrowserMode::SaveFile,
                        "/old.txt",
                        None,
                    )?;
                    let root = browser.as_ref().root().get(lv)?.as_ptr();
                    Ok((browser, root))
                }
            })
            .unwrap();
        let picker = Picker {
            manager,
            browser,
            root,
            keypad,
        };
        let pending = (FileBrowserStatus::Pending, None);

        // A new name has no question.
        let name = picker.name();
        // SAFETY: the graphics lock is held and the field is live.
        locked(manager, || unsafe {
            lv_textarea_set_text(name, c"new.txt".as_ptr())
        });
        picker.confirm();
        assert!(picker.footer().is_none());
        assert_eq!(
            picker.status(),
            (FileBrowserStatus::Selected, Some("/new.txt".into()))
        );

        // An existing file has one, and its safe answer has the focus. Cancel keeps the browser
        // and the typed name.
        picker.reset("/old.txt");
        // `reset` makes a new browser group. Read it now: the group of the first session is gone.
        // SAFETY: as above; `reset` keeps the field.
        let group = locked(manager, || unsafe {
            lv_textarea_set_text(name, c"old.txt".as_ptr());
            lv_group_focus_obj(name);
            lv_indev_get_group(keypad)
        });
        picker.confirm();
        let footer = picker.footer().expect("a question about an existing file");
        assert_eq!(picker.status(), pending);
        // SAFETY: the graphics lock is held and the question is open.
        let cancel = locked(manager, || unsafe { lv_obj_get_child(footer, 0) });
        assert_eq!(picker.focused(), cancel);
        picker.answer(0);
        assert!(picker.footer().is_none());
        assert_eq!(picker.status(), pending);
        // SAFETY: the graphics lock is held.
        assert_eq!(
            locked(manager, || unsafe { lv_indev_get_group(keypad) }),
            group
        );
        // The focus is on the control that had it before the question.
        assert_eq!(picker.focused(), name);
        // SAFETY: as above; the field is live.
        let typed = locked(manager, || unsafe {
            CStr::from_ptr(lv_textarea_get_text(name)).to_owned()
        });
        assert_eq!(typed.as_c_str(), c"old.txt");

        // The second button gives the path.
        picker.confirm();
        picker.answer(1);
        assert_eq!(
            picker.status(),
            (FileBrowserStatus::Selected, Some("/old.txt".into()))
        );

        // The key that opens the question does not also answer it.
        picker.reset("/old.txt");
        let read = || {
            // SAFETY: the graphics lock is held and the device is live.
            locked(manager, || unsafe { lv_indev_read(keypad) });
        };
        // SAFETY: the graphics lock is held and the field is live.
        locked(manager, || unsafe {
            lv_group_focus_obj(name);
        });
        // The release of the earlier clicks, as the read timer sees it.
        read();
        PRESSED.store(true, Ordering::Relaxed);
        read();
        PRESSED.store(false, Ordering::Relaxed);
        read();
        assert!(picker.footer().is_some());
        assert_eq!(picker.status(), pending);

        // A held Escape or Backspace closes the question only. It does not repeat in the browser,
        // where Escape at the root cancels the picker and Backspace deletes the typed name.
        picker.answer(0);
        // SAFETY: the graphics lock is held and the device and the field are live.
        locked(manager, || unsafe {
            lv_indev_set_long_press_time(keypad, 0);
            lv_indev_set_long_press_repeat_time(keypad, 0);
            lv_textarea_set_text(name, c"old.txt".as_ptr());
        });
        for key in [lv_key_t_LV_KEY_ESC, lv_key_t_LV_KEY_BACKSPACE] {
            // SAFETY: the graphics lock is held and the field is live.
            locked(manager, || unsafe { lv_group_focus_obj(name) });
            picker.confirm();
            assert!(picker.footer().is_some());
            read();
            KEY.store(key, Ordering::Relaxed);
            PRESSED.store(true, Ordering::Relaxed);
            for _ in 0..3 {
                read();
            }
            PRESSED.store(false, Ordering::Relaxed);
            read();
            assert!(picker.footer().is_none());
            assert_eq!(picker.status(), pending);
            // SAFETY: as above.
            let typed = locked(manager, || unsafe {
                CStr::from_ptr(lv_textarea_get_text(name)).to_owned()
            });
            assert_eq!(typed.as_c_str(), c"old.txt");
        }

        // `reset` closes an open question.
        picker.confirm();
        assert!(picker.footer().is_some());
        picker.reset("/old.txt");
        assert!(picker.footer().is_none());
        // SAFETY: the graphics lock is held.
        assert!(!locked(manager, || unsafe { lv_indev_get_group(keypad) }).is_null());

        // The window can close while the question is open.
        picker.confirm();
        assert!(picker.footer().is_some());
        manager
            .with_lvgl_sync(|lv| {
                window.delete(lv);
                Ok(())
            })
            .unwrap();
        // The keypad has its group of before the browser again.
        // SAFETY: the graphics lock is held.
        assert_eq!(
            locked(manager, || unsafe { lv_indev_get_group(keypad) }),
            original
        );
        // SAFETY: the graphics lock is held; the read sends no event to a deleted object.
        locked(manager, || unsafe { lv_indev_read(keypad) });
    }
}
