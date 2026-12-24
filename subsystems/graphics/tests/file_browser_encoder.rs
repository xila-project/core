//! File browser traversal with an encoder as the only physical input device.
//!
//! The encoder turns into focus changes in LVGL. The browser receives them as focus events, not as
//! key events, and loads the neighbour page when the focus reaches an end of the page. The test
//! walks over three pages forward and then backward, in the list view and in the grid view.
//!
//! A separate test binary, because one process holds only one graphics manager.
#![cfg(target_os = "linux")]
extern crate alloc;
testing_support::instantiate_global_allocator!();

mod encoder_tests {
    use core::{
        ptr::NonNull,
        task::{Context, Poll},
    };
    use device::screen::{GET_RESOLUTION, Point, SET_DRAWING_AREA, WAS_RESIZED};
    use file_system::{
        AccessFlags, ControlCommand, CreateFlags, DirectBaseOperations, DirectCharacterDevice,
        Flags, MountOperations, Size,
    };
    use graphics::{
        FileBrowser, FileBrowserMode, FileBrowserSort, FileBrowserStatus, Manager, lvgl,
    };
    use portable_atomic::{AtomicI32, Ordering};
    use shared::AnyByLayout;

    /// Entries in the test directory: three pages of 16 entries overlap to cover them.
    const ENTRIES: usize = 40;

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

    /// Rotation steps that the next read of the encoder reports.
    static STEPS: AtomicI32 = AtomicI32::new(0);

    unsafe extern "C" fn read_encoder(_: *mut lvgl::lv_indev_t, data: *mut lvgl::lv_indev_data_t) {
        // SAFETY: LVGL passes a valid data structure to the read callback.
        unsafe {
            (*data).enc_diff = STEPS.swap(0, Ordering::Relaxed) as i16;
            (*data).state = lvgl::lv_indev_state_t_LV_INDEV_STATE_RELEASED;
            (*data).continue_reading = false;
        }
    }

    /// Install the encoder and return it.
    fn install_encoder(manager: &'static Manager) -> usize {
        manager
            .with_lvgl_sync(|_| {
                // SAFETY: the graphics lock is held.
                unsafe {
                    let encoder = lvgl::lv_indev_create();
                    lvgl::lv_indev_set_type(encoder, lvgl::lv_indev_type_t_LV_INDEV_TYPE_ENCODER);
                    lvgl::lv_indev_set_read_cb(encoder, Some(read_encoder));
                    Ok(encoder as usize)
                }
            })
            .unwrap()
    }

    /// Turn the encoder by one step and let LVGL read it.
    fn turn(manager: &'static Manager, encoder: usize, forward: bool) {
        manager
            .with_lvgl_sync(|_| {
                STEPS.store(if forward { 1 } else { -1 }, Ordering::Relaxed);
                // SAFETY: the graphics lock is held and the encoder is live.
                unsafe { lvgl::lv_indev_read(encoder as *mut lvgl::lv_indev_t) };
                Ok(())
            })
            .unwrap();
    }

    /// The text of the focused entry, with its icon.
    fn focused(manager: &'static Manager, encoder: usize) -> Option<String> {
        manager
            .with_lvgl_sync(|_| {
                // SAFETY: the graphics lock is held, and the focused object is a pool row.
                unsafe {
                    let group = lvgl::lv_indev_get_group(encoder as *mut lvgl::lv_indev_t);
                    if group.is_null() {
                        return Ok(None);
                    }
                    let row = lvgl::lv_group_get_focused(group);
                    if row.is_null() || lvgl::lv_obj_get_child_count(row) != 2 {
                        return Ok(None);
                    }
                    let list = lvgl::lv_obj_get_parent(row);
                    let grid = lvgl::lv_obj_get_style_flex_flow(list, 0)
                        == lvgl::lv_flex_flow_t_LV_FLEX_FLOW_ROW_WRAP;
                    let label = lvgl::lv_obj_get_child(row, i32::from(grid));
                    let text = std::ffi::CStr::from_ptr(lvgl::lv_label_get_text(label));
                    Ok(Some(text.to_string_lossy().into_owned()))
                }
            })
            .unwrap()
    }

    /// Text of the visible entries, in display order.
    fn visible_rows(manager: &'static Manager, browser: NonNull<FileBrowser>) -> Vec<String> {
        use lvgl_rust::Component;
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
                            let row = lvgl::lv_obj_get_child(list, index as i32);
                            if lvgl::lv_obj_has_flag(row, lvgl::lv_obj_flag_t_LV_OBJ_FLAG_HIDDEN)
                                || lvgl::lv_obj_get_child_count(row) != 2
                            {
                                return None;
                            }
                            let label = lvgl::lv_obj_get_child(row, i32::from(grid));
                            let text = std::ffi::CStr::from_ptr(lvgl::lv_label_get_text(label));
                            Some(text.to_string_lossy().into_owned())
                        })
                        .collect()
                })
            })
            .unwrap()
    }

    /// Click the view toggle, the last control of the toolbar.
    #[cfg(feature = "file_browser_grid")]
    fn toggle_view(manager: &'static Manager, browser: NonNull<FileBrowser>) {
        use lvgl_rust::Component;
        manager
            .with_lvgl_sync(|access| {
                // SAFETY: the graphics lock is held and the browser is live.
                let root = unsafe { browser.as_ref().root() }.get(access)?.as_ptr();
                // SAFETY: as above; child 0 of the root is the toolbar.
                unsafe {
                    let toolbar = lvgl::lv_obj_get_child(root, 0);
                    lvgl::lv_obj_send_event(
                        lvgl::lv_obj_get_child(toolbar, -1),
                        lvgl::lv_event_code_t_LV_EVENT_CLICKED,
                        core::ptr::null_mut(),
                    );
                }
                Ok(())
            })
            .unwrap();
    }

    /// The entry name at the end of a row text, which has an icon before it in the list.
    fn name_of(text: &str) -> &str {
        text.rsplit(' ').next().unwrap_or(text)
    }

    /// Turn the encoder forward over every entry and backward over every entry again. After each
    /// step the focus must be on the next or previous entry in sort order, and the loaded page
    /// must show it.
    fn traverse(manager: &'static Manager, encoder: usize, browser: NonNull<FileBrowser>) {
        assert_eq!(
            name_of(&focused(manager, encoder).expect("the first entry has the focus")),
            "file00"
        );
        for index in 1..ENTRIES {
            turn(manager, encoder, true);
            let expected = format!("file{index:02}");
            let focus = focused(manager, encoder).expect("a row has the focus");
            assert_eq!(name_of(&focus), expected, "forward step {index}");
            assert!(
                visible_rows(manager, browser)
                    .iter()
                    .any(|row| name_of(row) == expected),
                "{expected} is bound after the forward step {index}"
            );
        }
        for index in (0..ENTRIES - 1).rev() {
            turn(manager, encoder, false);
            let expected = format!("file{index:02}");
            let focus = focused(manager, encoder).expect("a row has the focus");
            assert_eq!(name_of(&focus), expected, "backward step {index}");
            assert!(
                visible_rows(manager, browser)
                    .iter()
                    .any(|row| name_of(row) == expected),
                "{expected} is bound after the backward step {index}"
            );
        }
    }

    #[task::test]
    async fn the_encoder_reaches_every_entry_in_both_directions() {
        let time = Box::leak(Box::new(
            time::Manager::new(&testing_support::TimeDevice).unwrap(),
        ));
        let manager: &'static Manager = Box::leak(Box::new(
            graphics::initialize_with_input_devices(time, &Screen, &[], 1024, false).await,
        ));
        let encoder = install_encoder(manager);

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
        vfs.create_directory(caller, &"/files").await.unwrap();
        for index in 0..ENTRIES {
            virtual_file_system::File::open(
                vfs,
                caller,
                format!("/files/file{index:02}").as_str(),
                Flags::new(AccessFlags::Write, Some(CreateFlags::Create), None),
            )
            .await
            .unwrap()
            .close(vfs)
            .await
            .unwrap();
        }
        let window = manager
            .with_lvgl_sync(|access| manager.create_window(access))
            .unwrap();
        let browser = manager
            .with_lvgl_sync(|access| unsafe {
                FileBrowser::new(
                    access,
                    window.as_object(),
                    vfs,
                    caller,
                    FileBrowserMode::Browse,
                    "/files",
                    None,
                )
            })
            .unwrap();
        traverse(manager, encoder, browser);
        assert_eq!(
            manager
                .with_lvgl_sync(|_| Ok(unsafe { browser.as_ref() }.status()))
                .unwrap(),
            FileBrowserStatus::Pending
        );

        // The grid view keeps the same order and reaches the same entries.
        #[cfg(feature = "file_browser_grid")]
        {
            toggle_view(manager, browser);
            // Grid labels contain the name alone. The toggle keeps toolbar focus.
            assert_eq!(visible_rows(manager, browser)[0], "file00");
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
            traverse(manager, encoder, browser);
        }

        manager
            .with_lvgl_sync(|access| {
                // SAFETY: the browser is live and the graphics lock is held.
                unsafe {
                    let browser = browser.as_ref();
                    browser.new_folder(access, "a_folder")?;
                    browser.set_sort(access, FileBrowserSort::Name)
                }
            })
            .unwrap();
        assert_eq!(name_of(&visible_rows(manager, browser)[0]), "a_folder");
    }
}
