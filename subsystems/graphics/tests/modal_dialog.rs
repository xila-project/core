#![cfg(all(target_os = "linux", feature = "modal_dialog"))]
#![allow(
    clippy::disallowed_types,
    reason = "The host Wake trait uses std::sync::Arc."
)]

testing_support::instantiate_global_allocator!();

use core::{
    ffi::CStr,
    future::Future,
    pin::pin,
    ptr,
    task::{Context, Poll, Waker},
};
use device::screen::{GET_RESOLUTION, Point, SET_DRAWING_AREA, WAS_RESIZED};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations, Size,
};
use graphics::modal_dialog::{Dialog, DialogOptions, DialogStatus};
use graphics::{Error, InputGroup, lvgl::*};
use portable_atomic::{AtomicBool, Ordering};
use shared::AnyByLayout;
use std::sync::Arc;
use std::task::Wake;

struct Notification(AtomicBool);
impl Wake for Notification {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::Relaxed);
    }
}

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

fn options(message: &CStr) -> DialogOptions<'_> {
    DialogOptions {
        title: c"Delete file",
        message,
        buttons: &[c"Cancel", c"Keep", c"Delete"],
        destructive: true,
    }
}

unsafe fn get_message_box(parent: *mut lv_obj_t) -> *mut lv_obj_t {
    unsafe { lv_obj_get_child(lv_obj_get_child(parent, -1), 0) }
}

unsafe fn click(button: *mut lv_obj_t) {
    unsafe { lv_obj_send_event(button, lv_event_code_t_LV_EVENT_CLICKED, ptr::null_mut()) };
}

#[cfg(feature = "input_injection")]
fn injected_escape_cancels_open_dialog(manager: &graphics::Manager) {
    let (dialog, parent) = manager
        .with_lvgl_sync(|session| {
            // SAFETY: the session protects the live screen and dialog parent.
            let (dialog, parent) = unsafe {
                let parent = lv_obj_create(manager.get_current_screen(session)?);
                let dialog = Dialog::create(session, parent, options(c"Delete this file?"))?;
                (dialog, parent)
            };
            assert_eq!(dialog.get_status(session), DialogStatus::Pending);
            Ok((dialog, parent))
        })
        .unwrap();

    task::block_on(manager.inject_key_press(graphics::input::Key::Escape)).unwrap();
    manager
        .with_lvgl_sync(|session| {
            // SAFETY: the session protects the live input list and dialog controls.
            unsafe {
                let mut device = lv_indev_get_next(ptr::null_mut());
                while !device.is_null()
                    && lv_indev_get_type(device) != lv_indev_type_t_LV_INDEV_TYPE_KEYPAD
                {
                    device = lv_indev_get_next(device);
                }
                // The manager initialized without physical input devices.
                assert!(!device.is_null());
                let footer = lv_msgbox_get_footer(get_message_box(parent));
                let button = lv_obj_get_child(footer, 0);
                assert_eq!(lv_indev_get_group(device), lv_obj_get_group(button).cast());
                lv_indev_read(device);
                assert_eq!(dialog.get_status(session), DialogStatus::Cancelled);
                dialog.delete(session);
                lv_obj_delete(parent);
            }
            Ok(())
        })
        .unwrap();
}

#[test]
fn results_focus_and_layout_follow_dialog_lifecycle() {
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let manager = task::block_on(graphics::initialize_with_input_devices(
        time,
        &Screen,
        &[],
        1024,
        false,
    ));
    #[cfg(feature = "input_injection")]
    injected_escape_cancels_open_dialog(&manager);

    let (mut dialog, parent, device, unrelated) = manager
        .with_lvgl_sync(|session| {
            // This graphics session serializes every raw LVGL call.
            unsafe {
                let parent = lv_obj_create(manager.get_current_screen(session)?);
                lv_obj_set_size(parent, 400, 260);
                let default = lv_group_get_default();
                let original = InputGroup::create(session)?;
                let device = lv_indev_create();
                lv_indev_set_type(device, lv_indev_type_t_LV_INDEV_TYPE_KEYPAD);
                lv_indev_set_group(device, original.as_ptr());

                let mut dialog = Dialog::create(session, parent, options(c"Delete this file?"))?;
                // A new message keeps the dialog and its buttons.
                let message_box = get_message_box(parent);
                let footer = lv_msgbox_get_footer(message_box);
                let button = lv_obj_get_child(footer, 0);
                let label = lv_obj_get_child(lv_msgbox_get_content(message_box), 0);
                dialog.set_message(session, c"3 files remain");
                assert_eq!(dialog.get_status(session), DialogStatus::Pending);
                assert_eq!(lv_obj_get_child(footer, 0), button);
                assert_eq!(CStr::from_ptr(lv_label_get_text(label)), c"3 files remain");

                for index in 0..3 {
                    assert_eq!(dialog.get_status(session), DialogStatus::Pending);
                    assert_ne!(lv_indev_get_group(device), original.as_ptr());
                    let message_box = get_message_box(parent);
                    let footer = lv_msgbox_get_footer(message_box);
                    let button = lv_obj_get_child(footer, index);
                    click(button);
                    assert_eq!(
                        dialog.get_status(session),
                        DialogStatus::Button(index as u8)
                    );
                    assert_eq!(lv_indev_get_group(device), original.as_ptr());
                    dialog.reset(session, options(c"Delete this file?"))?;
                }

                let close = lv_obj_get_child(lv_msgbox_get_header(get_message_box(parent)), -1);
                click(close);
                assert_eq!(dialog.get_status(session), DialogStatus::Cancelled);
                // A closed dialog has no message to change.
                dialog.set_message(session, c"Late");
                assert_eq!(dialog.get_status(session), DialogStatus::Cancelled);

                for mut key in [lv_key_t_LV_KEY_ESC, lv_key_t_LV_KEY_BACKSPACE] {
                    dialog.reset(session, options(c"Delete this file?"))?;
                    let focused = lv_group_get_focused(lv_indev_get_group(device));
                    lv_obj_send_event(focused, lv_event_code_t_LV_EVENT_KEY, (&raw mut key).cast());
                    assert_eq!(dialog.get_status(session), DialogStatus::Cancelled);
                }

                let long_message =
                    std::ffi::CString::new("This message must scroll. ".repeat(100)).unwrap();
                dialog.reset(session, options(&long_message))?;
                let message_box = get_message_box(parent);
                lv_obj_update_layout(parent);
                assert_eq!(lv_obj_get_height(message_box), 234);
                assert_eq!(
                    lv_obj_get_style_flex_grow(lv_msgbox_get_content(message_box), 0),
                    1
                );
                assert!(lv_obj_get_scroll_bottom(lv_msgbox_get_content(message_box)) > 0);
                lv_obj_set_height(parent, 180);
                lv_obj_update_layout(parent);
                assert_eq!(lv_obj_get_height(message_box), 162);

                original.delete(session);
                let replacement = InputGroup::create(session)?;
                let footer = lv_msgbox_get_footer(message_box);
                click(lv_obj_get_child(footer, 0));
                assert_eq!(lv_indev_get_group(device), default);
                replacement.delete(session);

                dialog.reset(session, options(c"Delete this file?"))?;
                lv_indev_delete(device);
                let device = lv_indev_create();
                lv_indev_set_type(device, lv_indev_type_t_LV_INDEV_TYPE_KEYPAD);
                let unrelated = lv_group_create();
                lv_indev_set_group(device, unrelated);
                lv_obj_delete(parent);
                assert_eq!(dialog.get_status(session), DialogStatus::Cancelled);
                assert_eq!(lv_indev_get_group(device), unrelated);

                let parent = lv_obj_create(manager.get_current_screen(session)?);
                let dialog = Dialog::create(session, parent, options(c"Delete this file?"))?;
                let close = lv_obj_get_child(lv_msgbox_get_header(get_message_box(parent)), -1);
                click(close);
                assert_eq!(lv_indev_get_group(device), default);
                let mut dialog = dialog;
                dialog.reset(session, options(c"Again?"))?;
                Ok((dialog, parent, device, unrelated))
            }
        })
        .unwrap();
    let notification = Arc::new(Notification(AtomicBool::new(false)));
    let waker = Waker::from(notification.clone());
    let mut context = Context::from_waker(&waker);
    {
        let mut waiting = pin!(dialog.wait());
        assert_eq!(waiting.as_mut().poll(&mut context), Poll::Pending);
        manager
            .with_lvgl_sync(|_| {
                // SAFETY: the session protects the live parent.
                unsafe { lv_obj_delete(parent) };
                Ok(())
            })
            .unwrap();
        assert!(notification.0.load(Ordering::Relaxed));
        assert_eq!(
            waiting.as_mut().poll(&mut context),
            Poll::Ready(DialogStatus::Cancelled)
        );
    }
    manager
        .with_lvgl_sync(|session| {
            assert_eq!(
                dialog.reset(session, options(c"Again?")),
                Err(Error::InvalidReference)
            );
            dialog.delete(session);
            // SAFETY: these are live and the session holds the graphics lock.
            unsafe {
                lv_indev_delete(device);
                lv_group_delete(unrelated);
            }
            Ok(())
        })
        .unwrap();
}
