//! Short, parent-owned modal dialogs.

use core::{
    cell::{Cell, RefCell},
    ffi::CStr,
    future::poll_fn,
    ptr::{self, NonNull},
    task::{Poll, Waker},
};

use embassy_sync::blocking_mutex::{Mutex, raw::CriticalSectionRawMutex};
use embedded_i18n::t;
use lvgl_rust::{Lvgl, functions::pct};
use portable_atomic::{AtomicU8, Ordering};
use portable_atomic_util::Arc;

use crate::{Error, Result, lvgl, modal_focus::ModalFocus, symbol};

const PENDING: u8 = 0;
const CANCELLED: u8 = 1;
const FIRST_BUTTON: u8 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DialogStatus {
    Pending,
    Cancelled,
    /// Zero-based index in the caller's button order.
    Button(u8),
}

pub struct DialogOptions<'a> {
    pub title: &'a CStr,
    pub message: &'a CStr,
    /// One to three labels. The last button is the main action.
    pub buttons: &'a [&'a CStr],
    /// Use the destructive variant for the main action.
    pub destructive: bool,
}

/// Translated labels for common dialog actions.
pub enum DefaultButton {
    Ok,
    Cancel,
    Yes,
    No,
}

impl DefaultButton {
    pub fn label(self) -> &'static CStr {
        match self {
            Self::Ok => t!(c"dialog.button.ok"),
            Self::Cancel => t!(c"dialog.button.cancel"),
            Self::Yes => t!(c"dialog.button.yes"),
            Self::No => t!(c"dialog.button.no"),
        }
    }
}

struct State {
    backdrop: Cell<*mut lvgl::lv_obj_t>,
    focus: RefCell<Option<ModalFocus>>,
    status: AtomicU8,
    /// A handler of [`Dialog::on_close`] waits for the event of the close.
    #[cfg(feature = "file_browser")]
    report_close: Cell<bool>,
    waker: Mutex<CriticalSectionRawMutex, Cell<Option<Waker>>>,
}

// SAFETY: only the atomic result and waker are accessible outside a graphics
// session. LVGL holds a reference until its delete callback clears the backdrop
// and drops the focus state under the lock.
unsafe impl Send for State {}
unsafe impl Sync for State {}

impl State {
    fn status(&self) -> DialogStatus {
        match self.status.load(Ordering::Acquire) {
            PENDING => DialogStatus::Pending,
            CANCELLED => DialogStatus::Cancelled,
            button => DialogStatus::Button(button - FIRST_BUTTON),
        }
    }

    fn complete(&self, result: u8) {
        self.status.store(result, Ordering::Release);
        if let Some(waker) = self.waker.lock(|slot| slot.take()) {
            waker.wake();
        }
    }

    fn release_focus(&self) {
        let focus = self.focus.take();
        drop(focus);
    }
}

/// A reference to a dialog owned by its LVGL parent.
///
/// The result persists until reset. Parent deletion cancels a pending dialog.
/// Use [`Self::delete`] to release the dialog before the parent is deleted.
/// Dropping the reference alone leaves the dialog with its parent.
#[must_use]
pub struct Dialog(Arc<State>);

impl Dialog {
    /// Create a dialog under `parent` and copy its title, message and labels.
    ///
    /// # Safety
    /// The caller must pass a live LVGL parent in the current graphics session.
    /// The dialog owns its backdrop and contents. Callers must not edit them.
    pub unsafe fn create(
        session: &mut Lvgl,
        parent: *mut lvgl::lv_obj_t,
        options: DialogOptions<'_>,
    ) -> Result<Self> {
        unsafe {
            let backdrop = NonNull::new(lvgl::lv_obj_class_create_obj(
                &raw const lvgl::lv_msgbox_backdrop_class,
                parent,
            ))
            .ok_or(Error::FailedToCreateObject)?
            .as_ptr();
            lvgl::lv_obj_class_init_obj(backdrop);
            lvgl::lv_obj_set_floating(backdrop, true);
            lvgl::lv_obj_set_scrollable(backdrop, false);
            lvgl::lv_obj_add_flag(backdrop, lvgl::lv_obj_flag_t_LV_OBJ_FLAG_HIDDEN);
            lvgl::lv_obj_add_flag(backdrop, lvgl::lv_obj_flag_t_LV_OBJ_FLAG_CLICKABLE);
            let state = Arc::new(State {
                backdrop: Cell::new(backdrop),
                focus: RefCell::new(None),
                status: AtomicU8::new(CANCELLED),
                #[cfg(feature = "file_browser")]
                report_close: Cell::new(false),
                waker: Mutex::new(Cell::new(None)),
            });
            let data = Arc::into_raw(state.clone()).cast_mut().cast();
            if lvgl::lv_obj_add_event_cb(
                backdrop,
                Some(backdrop_deleted),
                lvgl::lv_event_code_t_LV_EVENT_DELETE,
                data,
            )
            .is_null()
            {
                drop(Arc::from_raw(data.cast::<State>()));
                lvgl::lv_obj_delete(backdrop);
                return Err(Error::OutOfMemory);
            }

            let mut dialog = Self(state);
            if lvgl::lv_obj_add_event_cb(
                parent,
                Some(parent_resized),
                lvgl::lv_event_code_t_LV_EVENT_SIZE_CHANGED,
                backdrop.cast(),
            )
            .is_null()
            {
                dialog.delete(session);
                return Err(Error::OutOfMemory);
            }
            if let Err(error) = dialog.reset(session, options) {
                dialog.delete(session);
                return Err(error);
            }
            Ok(dialog)
        }
    }

    /// Return the current result.
    pub fn get_status(&self, _session: &Lvgl) -> DialogStatus {
        self.0.status()
    }

    /// Call `handler` with `data` on `VALUE_CHANGED` when the user closes the dialog. The
    /// handler must not delete the dialog during the call.
    #[cfg(feature = "file_browser")]
    pub(crate) fn on_close(
        &self,
        _session: &mut Lvgl,
        handler: unsafe extern "C" fn(*mut lvgl::lv_event_t),
        data: *mut core::ffi::c_void,
    ) -> Result<()> {
        let backdrop = NonNull::new(self.0.backdrop.get()).ok_or(Error::InvalidReference)?;
        // SAFETY: the session holds the lock and the backdrop is live.
        let descriptor = unsafe {
            lvgl::lv_obj_add_event_cb(
                backdrop.as_ptr(),
                Some(handler),
                lvgl::lv_event_code_t_LV_EVENT_VALUE_CHANGED,
                data,
            )
        };
        if descriptor.is_null() {
            return Err(Error::OutOfMemory);
        }
        self.0.report_close.set(true);
        Ok(())
    }

    /// Give the keypad and encoder focus back before the deletion of the dialog. An owner that
    /// closes its own focus group calls this first.
    ///
    /// # Safety
    /// The caller must hold the graphics lock.
    #[cfg(feature = "file_browser")]
    pub(crate) unsafe fn release_focus_locked(&self) {
        self.0.release_focus();
    }

    /// Replace the message of a pending dialog, for example with the progress of an operation.
    /// The buttons keep their focus and a press on them. A closed dialog does not change.
    pub fn set_message(&mut self, _session: &mut Lvgl, message: &CStr) {
        let backdrop = self.0.backdrop.get();
        if backdrop.is_null() || self.0.status() != DialogStatus::Pending {
            return;
        }
        // SAFETY: the session holds the lock. The backdrop of a pending dialog holds the message
        // box, and `lv_msgbox_add_text` made the first child of its content a label.
        unsafe {
            let content = lvgl::lv_msgbox_get_content(lvgl::lv_obj_get_child(backdrop, 0));
            lvgl::lv_label_set_text(lvgl::lv_obj_get_child(content, 0), message.as_ptr());
        }
    }

    /// Wait for one result. Call this outside the graphics lock.
    pub async fn wait(&mut self) -> DialogStatus {
        poll_fn(|context| {
            self.0.waker.lock(|slot| match self.0.status() {
                DialogStatus::Pending => {
                    slot.set(Some(context.waker().clone()));
                    Poll::Pending
                }
                result => Poll::Ready(result),
            })
        })
        .await
    }

    /// Start another dialog with the same parent. This replaces any pending dialog.
    ///
    /// If building the new dialog fails, the dialog remains closed.
    pub fn reset(&mut self, _session: &mut Lvgl, options: DialogOptions<'_>) -> Result<()> {
        if !(1..=3).contains(&options.buttons.len()) {
            return Err(Error::InvalidParameter);
        }
        let backdrop = NonNull::new(self.0.backdrop.get()).ok_or(Error::InvalidReference)?;
        // SAFETY: the session holds the lock and the backdrop is live.
        unsafe {
            let backdrop = backdrop.as_ptr();
            self.0.release_focus();
            lvgl::lv_obj_add_flag(backdrop, lvgl::lv_obj_flag_t_LV_OBJ_FLAG_HIDDEN);
            lvgl::lv_obj_clean(backdrop);
            self.0.complete(CANCELLED);
            let focus = ModalFocus::capture()?;
            if let Err(error) = build(backdrop, &self.0, focus.group(), options) {
                lvgl::lv_obj_clean(backdrop);
                return Err(error);
            }
            let group = focus.group();
            focus.activate();
            self.0.focus.replace(Some(focus));
            self.0.status.store(PENDING, Ordering::Release);
            let parent = lvgl::lv_obj_get_parent(backdrop);
            lvgl::lv_obj_update_layout(parent);
            fit_backdrop(backdrop, parent);
            lvgl::lv_obj_move_foreground(backdrop);
            lvgl::lv_obj_remove_flag(backdrop, lvgl::lv_obj_flag_t_LV_OBJ_FLAG_HIDDEN);
            lvgl::lv_obj_update_layout(backdrop);
            if lvgl::lv_group_get_focused(group).is_null() {
                lvgl::lv_group_focus_next(group);
            }
        }
        Ok(())
    }

    /// Delete the dialog in this graphics session. A deleted parent needs no cleanup.
    pub fn delete(self, _session: &mut Lvgl) {
        let backdrop = self.0.backdrop.get();
        if !backdrop.is_null() {
            // SAFETY: the live backdrop and its delete callback are protected by the session.
            unsafe { lvgl::lv_obj_delete(backdrop) };
        }
    }
}

unsafe fn fit_backdrop(backdrop: *mut lvgl::lv_obj_t, parent: *mut lvgl::lv_obj_t) {
    // Match the file browser and cover the whole parent, including its padding.
    unsafe {
        lvgl::lv_obj_align(
            backdrop,
            lvgl::lv_align_t_LV_ALIGN_TOP_LEFT,
            -lvgl::lv_obj_get_style_space_left(parent, 0),
            -lvgl::lv_obj_get_style_space_top(parent, 0),
        );
        lvgl::lv_obj_set_size(
            backdrop,
            lvgl::lv_obj_get_width(parent),
            lvgl::lv_obj_get_height(parent),
        );
    }
}

unsafe extern "C" fn parent_resized(event: *mut lvgl::lv_event_t) {
    unsafe {
        let parent = lvgl::lv_event_get_current_target_obj(event);
        if lvgl::lv_event_get_target_obj(event) == parent {
            let backdrop = lvgl::lv_event_get_user_data(event).cast();
            fit_backdrop(backdrop, parent);
        }
    }
}

unsafe fn build(
    backdrop: *mut lvgl::lv_obj_t,
    state: &State,
    group: *mut lvgl::lv_group_t,
    options: DialogOptions<'_>,
) -> Result<()> {
    unsafe {
        let message_box = lvgl::lv_msgbox_create(backdrop);
        if message_box.is_null()
            || lvgl::lv_msgbox_add_title(message_box, options.title.as_ptr()).is_null()
            || lvgl::lv_msgbox_add_text(message_box, options.message.as_ptr()).is_null()
        {
            return Err(Error::FailedToCreateObject);
        }
        lvgl::lv_obj_set_style_max_width(message_box, pct(100), 0);
        lvgl::lv_obj_set_style_max_height(message_box, pct(90), 0);
        if lvgl::lv_obj_add_event_cb(
            message_box,
            Some(limit_height),
            lvgl::lv_event_code_t_LV_EVENT_SIZE_CHANGED,
            ptr::null_mut(),
        )
        .is_null()
        {
            return Err(Error::OutOfMemory);
        }

        for (index, label) in options.buttons.iter().enumerate() {
            let button = lvgl::lv_msgbox_add_footer_button(message_box, label.as_ptr());
            if button.is_null() {
                return Err(Error::FailedToCreateObject);
            }
            let variant = if index + 1 < options.buttons.len() {
                lvgl::lv_theme_shadcn_variant_t_LV_THEME_SHADCN_VARIANT_OUTLINE
            } else if options.destructive {
                lvgl::lv_theme_shadcn_variant_t_LV_THEME_SHADCN_VARIANT_DESTRUCTIVE
            } else {
                lvgl::lv_theme_shadcn_variant_t_LV_THEME_SHADCN_VARIANT_DEFAULT
            };
            lvgl::lv_theme_shadcn_set_variant(button, variant);
            add_control(button, state, group)?;
        }

        let close = lvgl::lv_msgbox_add_header_button(message_box, symbol::CLOSE.as_ptr().cast());
        if close.is_null() {
            return Err(Error::FailedToCreateObject);
        }
        add_control(close, state, group)?;
        lvgl::lv_obj_set_flex_align(
            lvgl::lv_msgbox_get_footer(message_box),
            lvgl::lv_flex_align_t_LV_FLEX_ALIGN_END,
            lvgl::lv_flex_align_t_LV_FLEX_ALIGN_CENTER,
            lvgl::lv_flex_align_t_LV_FLEX_ALIGN_CENTER,
        );
        Ok(())
    }
}

unsafe fn add_control(
    button: *mut lvgl::lv_obj_t,
    state: &State,
    group: *mut lvgl::lv_group_t,
) -> Result<()> {
    unsafe {
        if lvgl::lv_obj_add_event_cb(
            button,
            Some(control_event),
            lvgl::lv_event_code_t_LV_EVENT_ALL,
            ptr::from_ref(state).cast_mut().cast(),
        )
        .is_null()
        {
            return Err(Error::OutOfMemory);
        }
        lvgl::lv_group_add_obj(group, button);
        Ok(())
    }
}

/// LVGL only gives the content room to scroll after the message box has a
/// fixed height. Enable that layout when the content reaches the height cap.
unsafe extern "C" fn limit_height(event: *mut lvgl::lv_event_t) {
    unsafe {
        let message_box = lvgl::lv_event_get_current_target_obj(event);
        let backdrop = lvgl::lv_obj_get_parent(message_box);
        let limit = lvgl::lv_obj_get_content_height(backdrop) * 90 / 100;
        if limit > 0
            && lvgl::lv_obj_get_height(message_box) >= limit
            && lvgl::lv_obj_get_style_height(message_box, 0) == lvgl::LV_SIZE_CONTENT
        {
            lvgl::lv_obj_set_height(message_box, pct(90));
            // The pixel height can stay the same, so the LVGL handler might
            // not receive a second size change.
            lvgl::lv_obj_set_flex_grow(lvgl::lv_msgbox_get_content(message_box), 1);
        }
    }
}

unsafe extern "C" fn control_event(event: *mut lvgl::lv_event_t) {
    unsafe {
        let target = lvgl::lv_event_get_current_target_obj(event);
        let result = match lvgl::lv_event_get_code(event) {
            lvgl::lv_event_code_t_LV_EVENT_CLICKED => {
                if lvgl::lv_obj_check_type(target, &raw const lvgl::lv_msgbox_footer_button_class) {
                    FIRST_BUTTON + lvgl::lv_obj_get_index(target) as u8
                } else {
                    CANCELLED
                }
            }
            lvgl::lv_event_code_t_LV_EVENT_KEY
                if matches!(
                    lvgl::lv_event_get_key(event),
                    lvgl::lv_key_t_LV_KEY_ESC | lvgl::lv_key_t_LV_KEY_BACKSPACE
                ) =>
            {
                CANCELLED
            }
            _ => return,
        };
        let state = &*lvgl::lv_event_get_user_data(event).cast::<State>();
        if state.status() == DialogStatus::Pending {
            let backdrop = state.backdrop.get();
            state.release_focus();
            lvgl::lv_obj_add_flag(backdrop, lvgl::lv_obj_flag_t_LV_OBJ_FLAG_HIDDEN);
            lvgl::lv_obj_clean(backdrop);
            state.complete(result);
            #[cfg(feature = "file_browser")]
            if state.report_close.get() {
                lvgl::lv_obj_send_event(
                    backdrop,
                    lvgl::lv_event_code_t_LV_EVENT_VALUE_CHANGED,
                    ptr::null_mut(),
                );
            }
        }
    }
}

unsafe extern "C" fn backdrop_deleted(event: *mut lvgl::lv_event_t) {
    // SAFETY: the delete descriptor holds one strong reference.
    let state = unsafe { Arc::from_raw(lvgl::lv_event_get_user_data(event).cast::<State>()) };
    let backdrop = state.backdrop.replace(ptr::null_mut());
    // LVGL dispatches this before detaching the backdrop from its parent.
    unsafe {
        lvgl::lv_obj_remove_event_cb_with_user_data(
            lvgl::lv_obj_get_parent(backdrop),
            Some(parent_resized),
            backdrop.cast(),
        );
    }
    state.release_focus();
    if state.status() == DialogStatus::Pending {
        state.complete(CANCELLED);
    }
}
