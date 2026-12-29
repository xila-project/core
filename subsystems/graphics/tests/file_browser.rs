#![cfg(target_os = "linux")]
use core::assert_matches;

extern crate alloc;
testing_support::instantiate_global_allocator!();
use graphics::file_browser::{FileBrowserMode, FileBrowserStatus};
#[path = "../src/file_browser/model.rs"]
mod model;

#[task::test]
async fn privileged_worker_cannot_browse_or_select_for_unprivileged_caller() {
    use file_system::{AccessFlags, CreateFlags, Flags, MemoryDevice, Permissions};
    use io_error::Kind;
    use model::{Browser, Model, Sort};
    use virtual_file_system::{File, VirtualFileSystem};
    let manager = task::test_manager();
    let caller = manager.get_current_task_identifier().await;
    let users = Box::leak(Box::new(users::Manager::new()));
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let device = MemoryDevice::<512>::new_static(1024 * 512);
    let options = little_fs::Options::new(256);
    little_fs::FileSystem::format(device, options).unwrap();
    let fs = little_fs::FileSystem::new(device, options).unwrap();
    let vfs: &'static VirtualFileSystem = Box::leak(Box::new(
        virtual_file_system::initialize(manager, users, time, fs, 1).unwrap(),
    ));
    vfs.set_permissions(caller, "/", Permissions::from_octal(0o755).unwrap())
        .await
        .unwrap();
    vfs.create_directory(caller, &"/private").await.unwrap();
    File::open(
        vfs,
        caller,
        "/private/file",
        Flags::new(AccessFlags::Write, Some(CreateFlags::Create), None),
    )
    .await
    .unwrap()
    .close(vfs)
    .await
    .unwrap();
    vfs.set_permissions(caller, "/private", Permissions::from_octal(0o700).unwrap())
        .await
        .unwrap();
    let mut retained = File::open(
        vfs,
        caller,
        "/retained",
        Flags::new(AccessFlags::READ_WRITE, Some(CreateFlags::Create), None),
    )
    .await
    .unwrap();
    retained.write(b"preserve me").await.unwrap();
    retained.close(vfs).await.unwrap();
    vfs.set_permissions(caller, "/retained", Permissions::from_octal(0o666).unwrap())
        .await
        .unwrap();
    File::open(
        vfs,
        caller,
        "/restricted",
        Flags::new(AccessFlags::Write, Some(CreateFlags::Create), None),
    )
    .await
    .unwrap()
    .close(vfs)
    .await
    .unwrap();
    vfs.set_permissions(
        caller,
        "/restricted",
        Permissions::from_octal(0o000).unwrap(),
    )
    .await
    .unwrap();
    vfs.create_directory(caller, &"/writable").await.unwrap();
    vfs.set_permissions(caller, "/writable", Permissions::from_octal(0o777).unwrap())
        .await
        .unwrap();
    for path in ["/target", "/target/child"] {
        vfs.create_directory(caller, &path).await.unwrap();
        vfs.set_permissions(caller, path, Permissions::from_octal(0o755).unwrap())
            .await
            .unwrap();
    }
    File::open(
        vfs,
        caller,
        "/target/file",
        Flags::new(AccessFlags::Write, Some(CreateFlags::Create), None),
    )
    .await
    .unwrap()
    .close(vfs)
    .await
    .unwrap();
    vfs.set_permissions(
        caller,
        "/target/file",
        Permissions::from_octal(0o644).unwrap(),
    )
    .await
    .unwrap();
    vfs.create_symlink(
        caller,
        file_system::Path::from_str("/target/child"),
        file_system::Path::from_str("/link"),
    )
    .await
    .unwrap();
    for (link, target) in [
        ("/dangling", "/writable/new-link-target"),
        ("/denied-link", "/private/new-link-target"),
    ] {
        vfs.create_symlink(
            caller,
            file_system::Path::from_str(target),
            file_system::Path::from_str(link),
        )
        .await
        .unwrap();
    }
    let group = users::GroupIdentifier::new(1000);
    let user = users::UserIdentifier::new(1000);
    users.add_group(group, "picker-user", &[]).unwrap();
    users
        .add_user(user, "picker-user", group, "/users/picker-user")
        .unwrap();
    let spawner = manager.get_spawner(caller).unwrap();
    manager.set_user(caller, user).unwrap();
    manager
        .spawn(
            caller,
            "privileged graphics worker",
            Some(spawner),
            async move |worker| {
                manager
                    .set_user(worker, users::UserIdentifier::ROOT)
                    .unwrap();
                assert_ne!(worker, caller);
                assert!(
                    model::read_page(
                        vfs,
                        worker,
                        "/private",
                        Sort::Name,
                        model::Anchor::From(core::ops::Bound::Unbounded)
                    )
                    .is_ok(),
                    "worker itself has permission"
                );
                let mut model = Model::new(caller, FileBrowserMode::OpenFile);
                model.navigate(vfs, "/").unwrap();
                assert_eq!(model.navigate(vfs, "/private"), Err(Kind::PermissionDenied));
                assert_eq!(model.directory, "/");
                assert_eq!(
                    model.confirm(vfs, "/private/file"),
                    Err(Kind::PermissionDenied)
                );
                assert_eq!(model.status, FileBrowserStatus::Pending);
                assert!(model.selected.is_none());
                assert_eq!(
                    vfs.kind(caller, "/restricted").unwrap(),
                    file_system::Kind::File,
                    "metadata alone does not prove file access"
                );
                assert_eq!(
                    model.confirm(vfs, "/restricted"),
                    Err(Kind::PermissionDenied)
                );
                for path in ["/target/file/.", "/target/file/"] {
                    let mut invalid = Model::new(caller, FileBrowserMode::OpenFile);
                    assert!(
                        invalid.confirm(vfs, path).is_err(),
                        "must preserve VFS directory requirement: {path}"
                    );
                    assert!(invalid.selected.is_none());
                }
                let mut via_link = Model::new(caller, FileBrowserMode::OpenFile);
                via_link.confirm(vfs, "/link/../file").unwrap();
                assert_eq!(via_link.selected.as_deref(), Some("/link/../file"));
                let mut directory = Model::new(caller, FileBrowserMode::Directory);
                assert_eq!(
                    directory.confirm(vfs, "/private"),
                    Err(Kind::PermissionDenied)
                );
                let mut save = Model::new(caller, FileBrowserMode::SaveFile);
                assert_eq!(
                    save.confirm(vfs, "/restricted"),
                    Err(Kind::PermissionDenied)
                );
                assert_eq!(
                    save.confirm(vfs, "/private/new"),
                    Err(Kind::PermissionDenied)
                );
                assert_matches!(
                    vfs.kind(worker, "/private/new"),
                    Err(io_error::Kind::NotFound)
                );
                let mut save = Model::new(caller, FileBrowserMode::SaveFile);
                assert_eq!(save.confirm(vfs, "/new"), Err(Kind::PermissionDenied));
                assert_eq!(save.status, FileBrowserStatus::Pending);
                assert!(save.selected.is_none());
                assert_matches!(vfs.kind(worker, "/new"), Err(io_error::Kind::NotFound));
                save.confirm(vfs, "/writable/new").unwrap();
                assert_eq!(save.selected.as_deref(), Some("/writable/new"));
                assert_matches!(
                    vfs.kind(worker, "/writable/new"),
                    Err(io_error::Kind::NotFound)
                );
                let mut linked_save = Model::new(caller, FileBrowserMode::SaveFile);
                linked_save.confirm(vfs, "/dangling").unwrap();
                assert_eq!(linked_save.selected.as_deref(), Some("/dangling"));
                assert_matches!(
                    vfs.kind(worker, "/writable/new-link-target"),
                    Err(io_error::Kind::NotFound)
                );
                let mut denied_save = Model::new(caller, FileBrowserMode::SaveFile);
                assert_eq!(
                    denied_save.confirm(vfs, "/denied-link"),
                    Err(Kind::PermissionDenied)
                );
                assert_matches!(
                    vfs.kind(worker, "/private/new-link-target"),
                    Err(io_error::Kind::NotFound)
                );
                let mut save = Model::new(caller, FileBrowserMode::SaveFile);
                save.confirm(vfs, "/retained").unwrap();
                // An existing file waits for the answer of the user, and stays as it is.
                assert_eq!(save.replace.as_deref(), Some("/retained"));
                assert!(save.selected.is_none());
                save.answer(true);
                assert_eq!(save.selected.as_deref(), Some("/retained"));
                let mut retained = File::open(vfs, worker, "/retained", AccessFlags::Read.into())
                    .await
                    .unwrap();
                let mut bytes = [0; 11];
                assert_eq!(retained.read(&mut bytes).await.unwrap(), 11);
                assert_eq!(&bytes, b"preserve me");
                retained.close(vfs).await.unwrap();
            },
        )
        .await
        .unwrap()
        .0
        .join()
        .await;
    manager
        .set_user(caller, users::UserIdentifier::ROOT)
        .unwrap();
}

/// Size and date pages on the real file system: files created in another order than their
/// names, with equal sizes, reach every entry once forward and backward.
#[task::test]
async fn virtual_file_system_pages_reach_every_entry_once() {
    use core::ops::ControlFlow;
    use file_system::{AccessFlags, CreateFlags, Flags, MemoryDevice, Permissions};
    use model::{Browser, Model, Sort};
    use virtual_file_system::{File, VirtualFileSystem};
    let manager = task::test_manager();
    let caller = manager.get_current_task_identifier().await;
    let users = Box::leak(Box::new(users::Manager::new()));
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let device = MemoryDevice::<512>::new_static(1024 * 1024);
    let options = little_fs::Options::new(256);
    little_fs::FileSystem::format(device, options).unwrap();
    let fs = little_fs::FileSystem::new(device, options).unwrap();
    let vfs: &'static VirtualFileSystem = Box::leak(Box::new(
        virtual_file_system::initialize(manager, users, time, fs, 1).unwrap(),
    ));
    vfs.set_permissions(caller, "/", Permissions::from_octal(0o755).unwrap())
        .await
        .unwrap();
    vfs.create_directory(caller, &"/directory").await.unwrap();
    let count = 40;
    for position in 0..count {
        let index = (position * 37) % count;
        let mut file = File::open(
            vfs,
            caller,
            format!("/directory/file_{index:02}").as_str(),
            Flags::new(AccessFlags::Write, Some(CreateFlags::Create), None),
        )
        .await
        .unwrap();
        file.write(&vec![b'x'; (index * 11) % 23]).await.unwrap();
        file.close(vfs).await.unwrap();
    }
    for sort in [Sort::Size, Sort::Modification] {
        let mut expected = Vec::new();
        vfs.scan(caller, "/directory", &mut |entry| {
            if !entry.name.starts_with('.') {
                expected.push(entry);
            }
            ControlFlow::Continue(())
        })
        .unwrap();
        expected.sort_by(|left, right| model::order(left, right, sort));
        let expected: Vec<String> = expected.into_iter().map(|entry| entry.name).collect();
        let names = |model: &Model| -> Vec<String> {
            model
                .page
                .entries
                .iter()
                .map(|entry| entry.name.clone())
                .collect()
        };
        let mut model = Model::new(caller, FileBrowserMode::Browse);
        model.navigate(vfs, "/directory").unwrap();
        model.set_sort(vfs, sort).unwrap();
        let mut forward = names(&model);
        let mut pages = 1;
        while model.page.more {
            model.page_after(vfs, model.page.entries.len() - 1).unwrap();
            forward.extend(names(&model));
            pages += 1;
        }
        assert_eq!(pages, 3);
        assert_eq!(forward, expected, "{sort:?} forward");
        let mut backward = names(&model);
        while model.page.offset > 0 {
            model.page_before(vfs, 0).unwrap();
            let mut page = names(&model);
            page.extend(backward);
            backward = page;
        }
        assert_eq!(backward, expected, "{sort:?} backward");
    }
}

#[cfg(target_os = "linux")]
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

    #[task::test]
    async fn file_browser_works_with_a_keypad_and_reports_dead_roots() {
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
        let fs = little_fs::FileSystem::new(device, options).unwrap();
        let vfs: &'static virtual_file_system::VirtualFileSystem = Box::leak(Box::new(
            virtual_file_system::initialize(task_manager, users, time, fs, 1).unwrap(),
        ));
        vfs.set_permissions(
            caller,
            "/",
            file_system::Permissions::from_octal(0o755).unwrap(),
        )
        .await
        .unwrap();
        vfs.create_directory(caller, &"/files").await.unwrap();
        // More entries than one page (16), so the keypad crosses page boundaries.
        for index in 0..40 {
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

        // The pool holds the visible rows plus one, not a fixed page of rows.
        let browser = manager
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
            .unwrap();
        let rows = manager
            .with_lvgl_sync(|_| Ok(unsafe { browser.as_ref() }.row_count()))
            .unwrap();
        assert!((3..16).contains(&rows), "{rows} rows at 320x240");

        // The first row has the focus. Down moves through the pages, Enter opens the file.
        for _ in 0..30 {
            press(manager, Key::Down);
        }
        press(manager, Key::Enter);
        assert_eq!(
            browser_state(manager, browser),
            (
                FileBrowserStatus::Selected,
                Some(String::from("/files/file30")),
                Some(String::from("/files")),
            )
        );

        // Up goes back over the page boundary.
        manager
            .with_lvgl_sync(|access| unsafe {
                browser
                    .as_ref()
                    .reset(access, FileBrowserMode::OpenFile, "/files")
            })
            .unwrap();
        for _ in 0..20 {
            press(manager, Key::Down);
        }
        for _ in 0..18 {
            press(manager, Key::Up);
        }
        press(manager, Key::Enter);
        assert_eq!(
            browser_state(manager, browser).1.as_deref(),
            Some("/files/file02")
        );

        // Escape goes up one directory, then cancels the picker at the root.
        manager
            .with_lvgl_sync(|access| unsafe {
                browser
                    .as_ref()
                    .reset(access, FileBrowserMode::Directory, "/files")
            })
            .unwrap();
        press(manager, Key::Escape);
        assert_eq!(
            browser_state(manager, browser),
            (FileBrowserStatus::Pending, None, Some(String::from("/")))
        );
        // A key sent to the root acts as on a part.
        manager
            .with_lvgl_sync(|_| {
                let mut key = graphics::lvgl::lv_key_t_LV_KEY_ESC;
                // SAFETY: the graphics lock is held and the root is live.
                unsafe {
                    graphics::lvgl::lv_obj_send_event(
                        browser.as_ptr().cast(),
                        graphics::lvgl::lv_event_code_t_LV_EVENT_KEY,
                        (&raw mut key).cast(),
                    )
                };
                Ok(())
            })
            .unwrap();
        assert_eq!(
            browser_state(manager, browser).0,
            FileBrowserStatus::Cancelled
        );

        // Enter on a folder row opens it.
        manager
            .with_lvgl_sync(|access| unsafe {
                browser.as_ref().reset(access, FileBrowserMode::Browse, "/")
            })
            .unwrap();
        press(manager, Key::Enter);
        assert_eq!(
            browser_state(manager, browser),
            (
                FileBrowserStatus::Pending,
                None,
                Some(String::from("/files"))
            )
        );

        // Deleting the root deletes the parts; the root handle reports it.
        let root = unsafe { browser.as_ref().root() };
        manager
            .with_lvgl_sync(|access| {
                let object = root.get(access)?.as_ptr();
                // SAFETY: the graphics lock holds the live browser root.
                unsafe { graphics::lvgl::lv_obj_delete(object) };
                Ok(())
            })
            .unwrap();
        manager
            .with_lvgl_sync(|access| {
                assert!(matches!(root.get(access), Err(lvgl_rust::Error::Dead)));
                Ok(())
            })
            .unwrap();
        manager
            .with_lvgl_sync(|access| {
                window.delete(access);
                Ok(())
            })
            .unwrap();
    }
}
