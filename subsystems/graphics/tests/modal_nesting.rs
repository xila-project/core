//! Focus restoration when a dialog and its file picker close.
//!
//! A separate test binary, because one process holds only one graphics manager.
#![cfg(all(
    target_os = "linux",
    feature = "file_browser",
    feature = "modal_dialog"
))]
testing_support::instantiate_global_allocator!();

use core::task::{Context, Poll};
use device::screen::{GET_RESOLUTION, Point, SET_DRAWING_AREA, WAS_RESIZED};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations, Size,
};
use graphics::modal_dialog::{Dialog, DialogOptions};
use graphics::{FileBrowser, FileBrowserMode, InputGroup, Manager, lvgl::*};
use shared::AnyByLayout;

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
            GET_RESOLUTION::IDENTIFIER => {
                GET_RESOLUTION::cast_output(output).map(|size| *size = Point::new(480, 320))
            }
            WAS_RESIZED::IDENTIFIER => WAS_RESIZED::cast_output(output).map(|resized| *resized = 0),
            SET_DRAWING_AREA::IDENTIFIER => Ok(()),
            _ => Err(io_error::Kind::Unsupported),
        })
    }
}

fn options() -> DialogOptions<'static> {
    DialogOptions {
        title: c"Replace file",
        message: c"Replace this file?",
        buttons: &[c"Cancel", c"Replace"],
        destructive: true,
    }
}

/// Which object is the parent of the dialog.
#[derive(Clone, Copy, Debug)]
enum DialogParent {
    PickerRoot,
    PickerParent,
}

fn check_restoration(
    manager: &'static Manager,
    vfs: &'static virtual_file_system::VirtualFileSystem,
    caller: task::TaskIdentifier,
    parent: DialogParent,
    dialog_first: bool,
    assigned: bool,
) {
    manager
        .with_lvgl_sync(|session| {
            // SAFETY: this session holds the graphics lock. Each object and input device is
            // live while it is used.
            unsafe {
                let window = manager.create_window(session)?;
                let default = lv_group_get_default();
                let original = InputGroup::create(session)?;
                let device = lv_indev_create();
                assert!(!device.is_null());
                lv_indev_set_type(device, lv_indev_type_t_LV_INDEV_TYPE_KEYPAD);
                let initial = if assigned {
                    original.as_ptr()
                } else {
                    core::ptr::null_mut()
                };
                lv_indev_set_group(device, initial);

                let picker = FileBrowser::new(
                    session,
                    window.as_object(),
                    vfs,
                    caller,
                    FileBrowserMode::Browse,
                    "/",
                    None,
                )?;
                let picker_root = picker.as_ptr().cast::<lv_obj_t>();
                let picker_group = lv_indev_get_group(device);
                assert!(!picker_group.is_null());
                assert_ne!(picker_group, initial);

                let dialog_parent = match parent {
                    DialogParent::PickerRoot => picker_root,
                    DialogParent::PickerParent => window.as_object(),
                };
                let dialog = Dialog::create(session, dialog_parent, options())?;
                let dialog_group = lv_indev_get_group(device);
                assert!(!dialog_group.is_null());
                assert_ne!(dialog_group, picker_group);

                if dialog_first {
                    dialog.delete(session);
                    assert_eq!(lv_indev_get_group(device), picker_group);
                    lv_obj_delete(picker_root);
                } else {
                    lv_obj_delete(picker_root);
                    if matches!(parent, DialogParent::PickerParent) {
                        assert_eq!(lv_indev_get_group(device), dialog_group);
                    }
                    dialog.delete(session);
                }

                // Closing the picker first removes the group saved by the dialog.
                let expected = if dialog_first { initial } else { default };
                assert!(!default.is_null());
                assert_eq!(
                    lv_indev_get_group(device),
                    expected,
                    "{parent:?} dialog_first={dialog_first} assigned={assigned}"
                );
                lv_indev_delete(device);
                original.delete(session);
                window.delete(session);
                Ok(())
            }
        })
        .unwrap();
}

#[task::test]
async fn closing_a_dialog_over_the_picker_restores_focus() {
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
    for parent in [DialogParent::PickerRoot, DialogParent::PickerParent] {
        for dialog_first in [false, true] {
            for assigned in [true, false] {
                check_restoration(manager, vfs, caller, parent, dialog_first, assigned);
            }
        }
    }
}
