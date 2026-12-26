//! Shared file browser: the open file, save file and choose folder pickers, and the file explorer.
//!
//! One model (`model::Model`) holds the directory cursor, the loaded page, the sort order and
//! the result. A virtual list or optional grid shows the page with a pool sized for the visible
//! rows plus one, so RAM does not grow with the directory size. The view loads the next or the
//! previous page when it scrolls to an end of the page, or when
//! the focus moves past one.
//!
//! In the save mode, an existing file needs an answer of the user in a
//! [`modal_dialog`](crate::modal_dialog) before the browser selects it.
//!
//! The parts are built through the `lvgl_rust` safe layer and kept as typed handles: a deleted
//! part reports [`lvgl_rust::Error::Dead`] instead of a dangling pointer. The root object has its
//! own LVGL class, which the safe layer cannot type yet, and the event handlers get shared access
//! only: the calls that need more are in the private `raw` module, each with its safety reason.
//!
//! All VFS calls use the captured caller, never the graphics task.
//!
//! # Aliasing
//!
//! LVGL calls event handlers synchronously. A function of the browser that calls LVGL can
//! therefore run `dispatch` again before the call returns. `dispatch` reaches the browser through
//! the object pointer that LVGL keeps, not through the reference that the calling function used.
//! Rust allows this only when no reference in the calling function can claim that other pointers
//! do not read or write the same bytes. Three rules keep it so:
//!
//! 1. Every field of [`FileBrowser`] is interior mutable. LVGL writes `object`, `dispatch` reads
//!    `busy` and the functions below replace `state`, all while a shared reference to the browser
//!    exists. Functions that call LVGL do not take `&mut FileBrowser`.
//! 2. The busy flag is a `Cell` outside the state. `dispatch` is the first code that reads it: it
//!    sets the flag with a pointer to that field only, and returns at once when the flag was set.
//!    A handler that returns on the flag has created no reference to the state or to the browser.
//!    The code before the flag check reads LVGL objects only: the event code, the target and the
//!    parents of the part.
//! 3. The state is mutated only inside `Anchor::with`, and its closure calls no
//!    LVGL function that can send events. A function that must call LVGL copies what the call
//!    needs (handles, numbers, strings), ends the borrow, calls LVGL and borrows again to store
//!    the result. The path accessors require callers to stop using the returned strings before
//!    another LVGL call.
//!
//! The events that reach `dispatch` while a call runs are therefore safe even if the browser is
//! not the object that LVGL sends them to. LVGL calls that can send events to the browser parts,
//! and the functions that make them:
//!
//! | LVGL calls | Events that they can send | Call sites |
//! | --- | --- | --- |
//! | `lv_group_focus_obj`, `lv_group_focus_next`, `lv_group_focus_prev`, `lv_group_add_obj`, `lv_group_remove_all_objs`, `lv_group_delete`, `lv_indev_set_group` | `FOCUSED`, `DEFOCUSED` | `raw::focus`, `modal_focus::step_focus`, `modal_focus::set_controls`, `ModalFocus::activate`, `ModalFocus::release`, `ModalFocus::capture` |
//! | `lv_obj_scroll_to_y`, `lv_obj_update_layout` | `SCROLL_BEGIN`, `SCROLL`, `SCROLL_END`, `SIZE_CHANGED`, `LAYOUT_CHANGED` | `raw::scroll_to`, `raw::set_text`, `layout_pool`, `apply_layout` |
//! | Hidden, state, size, style, theme and flex setters | `STATE_CHANGED`, `STYLE_CHANGED`, `SIZE_CHANGED`, and `FOCUSED` when hiding moves the focus | `raw::set_hidden`, `raw::set_checked`, `raw::set_height`, `raw::set_variant`, `raw::set_text_role`, `container`, `button`, `text_field`, `build`, `add_row`, `size_control`, `size_field`, `apply_layout`, `layout_pool`, `layout_item`, `FileBrowser::create_root`, `FileBrowser::reset` |
//! | `lv_textarea_set_text`, `lv_textarea_set_cursor_pos`, `lv_keyboard_set_textarea` | `VALUE_CHANGED` | `raw::set_text`, `raw::attach` |
//! | Object creation and deletion, parent changes and child reordering | `CHILD_CREATED`, `CHILD_CHANGED`, `CHILD_DELETED`, `DELETE`, `DEFOCUSED` | `FileBrowser::create_root`, `FileBrowser::new` (failure), `build`, `container`, `button`, `text_field`, `add_row`, `apply_layout`, `layout_pool`, `FileBrowser::reset` |
//! | Label text and text area placeholder setters | `SIZE_CHANGED`, `LAYOUT_CHANGED` | `button`, `build`, `apply_layout`, `layout_pool`, `Item::show`, `set_message`, `start_new_folder`, `stop_new_folder` |
//!
//! Every function in the third column follows rule 3. `dispatch` follows rule 2 for all of them.
//! The model calls (`navigate`, `page_after` and the others) read the file system through the
//! caller task and never call LVGL, so they run inside `Anchor::with`.
mod layout;
mod model;

use crate::{
    Error, Result, fonts, lvgl,
    modal_dialog::{DefaultButton, Dialog, DialogOptions, DialogStatus},
    modal_focus::{self, ModalFocus},
    symbol,
};
use alloc::{borrow::Cow, boxed::Box, ffi::CString, format, string::String, vec, vec::Vec};
use core::{
    cell::{Cell, UnsafeCell},
    ffi::{CStr, c_void},
    mem, ptr,
    ptr::NonNull,
};
use embassy_sync::once_lock::OnceLock;
use embedded_i18n::t;
use layout::Metrics;
use lvgl_rust::{
    Component, Event, Font, Handle, HandleCell, Lvgl, Obj, WidgetExt,
    enums::{Dir, EventCode, FlexAlign, FlexFlow, LabelLongMode, ScrollbarMode},
    functions::pct,
    widgets::{Button, Keyboard, Label, TextArea},
};
pub use model::Sort as FileBrowserSort;
use model::{Browser, MAX_PATH, Model, PAGE_SIZE, Sort};
use task::TaskIdentifier;
use virtual_file_system::VirtualFileSystem;

#[cfg(feature = "file_browser_grid")]
use portable_atomic::{AtomicBool, Ordering};
#[cfg(feature = "file_browser_grid")]
static LAST_GRID_VIEW: AtomicBool = AtomicBool::new(false);
#[cfg(feature = "file_browser_grid")]
const GRID_SYMBOL: &CStr = c"\xef\x80\x89";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum FileBrowserMode {
    OpenFile = 0,
    SaveFile = 1,
    Directory = 2,
    /// Explore directories without selecting a path.
    Browse = 3,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum FileBrowserStatus {
    Pending = 0,
    Selected = 1,
    Cancelled = 2,
}

/// An input from an action-enabled browser.
#[cfg(feature = "file_browser_actions")]
pub enum BrowseAction {
    /// The absolute path of a row that received a long press.
    Entry(String),
    /// The absolute path of a file that received a short click or the select key.
    Open(String),
    /// The accepted name, or cancellation of the name field.
    Name(Option<String>),
}

/// The part of the browser that an event handler belongs to, carried as the handler data.
mod part {
    pub(super) const ROOT: u32 = 0;
    pub(super) const UP: u32 = 1;
    pub(super) const HOME: u32 = 2;
    pub(super) const REFRESH: u32 = 3;
    pub(super) const PATH: u32 = 4;
    pub(super) const NEW_FOLDER: u32 = 5;
    pub(super) const SORT: u32 = 6;
    pub(super) const LIST: u32 = 7;
    pub(super) const NAME: u32 = 8;
    pub(super) const CANCEL: u32 = 9;
    pub(super) const CONFIRM: u32 = 10;
    pub(super) const KEYBOARD: u32 = 11;
    #[cfg(feature = "file_browser_grid")]
    pub(super) const TOGGLE_VIEW: u32 = 12;
    /// Row `index` of the pool is `ROW + index`.
    pub(super) const ROW: u32 = 0x100;
}

/// LVGL calls that the safe layer does not offer, or offers only with the exclusive access that
/// event handlers do not get. Each function acts on a live view of a browser part: the view
/// proves that the graphics lock is held. The browser is busy while it calls them, so the events
/// that they send to its own parts are ignored.
mod raw {
    use super::FileBrowser;
    use crate::lvgl;
    use core::ptr::NonNull;
    use lvgl_rust::Obj;

    /// Show or hide a part (`lv_obj_set_hidden` needs exclusive access).
    pub(super) fn set_hidden(object: &Obj, hidden: bool) {
        // SAFETY: a live view under the graphics lock; hiding the focused object moves the focus
        // in the browser group only.
        unsafe { lvgl::lv_obj_set_hidden(object.as_ptr(), hidden) }
    }

    /// Mark a row as the selected entry.
    pub(super) fn set_checked(object: &Obj, checked: bool) {
        // SAFETY: as in `set_hidden`; a state change only restyles the object.
        unsafe { lvgl::lv_obj_set_state(object.as_ptr(), lvgl::LV_STATE_CHECKED, checked) }
    }

    /// Whether a part is hidden.
    pub(super) fn is_hidden(object: &Obj) -> bool {
        // SAFETY: reads a flag of a live view under the graphics lock.
        unsafe { lvgl::lv_obj_has_flag(object.as_ptr(), lvgl::lv_obj_flag_t_LV_OBJ_FLAG_HIDDEN) }
    }

    /// Set the height of a list spacer.
    pub(super) fn set_height(object: &Obj, height: i32) {
        // SAFETY: as in `set_hidden`; spacers have no handlers.
        unsafe { lvgl::lv_obj_set_height(object.as_ptr(), height) }
    }

    /// Scroll the list without animation, after its layout is up to date.
    pub(super) fn scroll_to(object: &Obj, y: i32) {
        // SAFETY: as in `set_hidden`; the list and its rows are browser parts.
        unsafe {
            lvgl::lv_obj_update_layout(object.as_ptr());
            lvgl::lv_obj_scroll_to_y(object.as_ptr(), y, false);
        }
    }

    /// Focus a part in the browser group.
    pub(super) fn focus(object: &Obj) {
        // SAFETY: as in `set_hidden`.
        unsafe { lvgl::lv_group_focus_obj(object.as_ptr()) }
    }

    /// Replace the text of a text field and show its end: a long path shows its last
    /// directories.
    pub(super) fn set_text(object: &Obj, text: &core::ffi::CStr) {
        // SAFETY: as in `set_hidden`; LVGL copies the text. The cursor scrolls the text only
        // after the layout gives the field its width.
        unsafe {
            lvgl::lv_textarea_set_text(object.as_ptr(), text.as_ptr());
            lvgl::lv_obj_update_layout(object.as_ptr());
            // Setting the position that the cursor already has does not scroll.
            lvgl::lv_textarea_set_cursor_pos(object.as_ptr(), 0);
            lvgl::lv_textarea_set_cursor_pos(object.as_ptr(), lvgl::LV_TEXTAREA_CURSOR_LAST as i32);
        }
    }

    /// Attach the private keyboard to a text field, or detach it.
    pub(super) fn attach(keyboard: &Obj, field: Option<&Obj>) {
        // SAFETY: as in `set_hidden`; `field` is a text area of the same browser.
        unsafe {
            lvgl::lv_keyboard_set_textarea(
                keyboard.as_ptr(),
                field.map_or(core::ptr::null_mut(), Obj::as_ptr),
            )
        }
    }

    /// Remove the flags that the browser handles itself: LVGL must not scroll the list when a
    /// row gets the focus, and bars must not scroll.
    pub(super) fn remove_flags(object: &Obj, flags: lvgl::lv_obj_flag_t) {
        // SAFETY: as in `set_hidden`; these flags do not send events.
        unsafe { lvgl::lv_obj_remove_flag(object.as_ptr(), flags) }
    }

    /// Whether the input device that sends the current event is a pointer.
    pub(super) fn pointer_active() -> bool {
        // SAFETY: reads the active device during an event, under the graphics lock.
        unsafe {
            let input = lvgl::lv_indev_active();
            !input.is_null()
                && lvgl::lv_indev_get_type(input) == lvgl::lv_indev_type_t_LV_INDEV_TYPE_POINTER
        }
    }

    /// Ignore each input device until its release, so that the press or key that opens or
    /// closes a question does not also act on what comes under it.
    pub(super) fn wait_release(_lv: &lvgl_rust::Lvgl) {
        // SAFETY: the access proves that the graphics lock protects the input device list.
        unsafe {
            let mut input = lvgl::lv_indev_get_next(core::ptr::null_mut());
            while !input.is_null() {
                lvgl::lv_indev_wait_release(input);
                input = lvgl::lv_indev_get_next(input);
            }
        }
    }

    /// Apply a shadcn theme button variant.
    pub(super) fn set_variant(object: &Obj, variant: lvgl::lv_theme_shadcn_variant_t) {
        // SAFETY: as in `set_hidden`; the theme only changes styles.
        unsafe { lvgl::lv_theme_shadcn_set_variant(object.as_ptr(), variant) }
    }

    /// Apply a shadcn theme text role.
    pub(super) fn set_text_role(object: &Obj, role: lvgl::lv_theme_shadcn_text_t) {
        // SAFETY: as in `set_variant`.
        unsafe { lvgl::lv_theme_shadcn_set_text_role(object.as_ptr(), role) }
    }

    /// The browser that owns `object`, when `object` is a browser root.
    pub(super) fn browser(object: &Obj) -> Option<NonNull<FileBrowser>> {
        // SAFETY: reads the class of a live object. Objects of the browser class are
        // `FileBrowser` values (the class instance size), so the cast is valid.
        unsafe {
            core::ptr::eq(
                lvgl::lv_obj_get_class(object.as_ptr()),
                super::get_file_browser_class(),
            )
            .then(|| NonNull::new(object.as_ptr().cast()))
            .flatten()
        }
    }
}

/// One pool item. In the grid, the detail label holds the icon above the name.
#[derive(Clone, Copy)]
struct Row {
    button: Handle<Button>,
    name: Handle<Label>,
    detail: Handle<Label>,
}

/// The handles of the parts that exist for the whole life of the browser.
///
/// The handles are plain values: a function copies them out of the state, ends its borrow of the
/// state and then calls LVGL with the copy.
#[derive(Clone, Copy)]
struct Parts {
    root: Handle<Obj>,
    toolbar: Handle<Obj>,
    up: Handle<Button>,
    home: Option<Handle<Button>>,
    refresh: Handle<Button>,
    path: Handle<TextArea>,
    new_folder: Handle<Button>,
    sort: Handle<Button>,
    #[cfg(feature = "file_browser_grid")]
    toggle: (Handle<Button>, Handle<Label>),
    message: Handle<Label>,
    list: Handle<Obj>,
    top: Handle<Obj>,
    bottom: Handle<Obj>,
    bar: Handle<Obj>,
    /// File name field, created for the save mode only.
    name: Option<Handle<TextArea>>,
    cancel: Handle<Button>,
    cancel_label: Handle<Label>,
    confirm: Handle<Button>,
    confirm_label: Handle<Label>,
    /// The browser keyboard, when no system on-screen keyboard serves the display.
    keyboard: Option<Handle<Keyboard>>,
}

/// What the path field holds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Input {
    Path,
    NewFolder,
    #[cfg(feature = "file_browser_actions")]
    Name,
}

/// The data of one browser. [`Anchor::with`] limits mutable borrows to code that does not call LVGL.
struct State {
    modal: ModalFocus,
    /// The open question about an existing file.
    question: Option<Dialog>,
    vfs: &'static VirtualFileSystem,
    model: Model,
    parts: Parts,
    /// The row pool, in screen order.
    rows: Vec<Row>,
    metrics: Metrics,
    #[cfg(feature = "file_browser_grid")]
    grid: bool,
    size: (i32, i32),
    /// Page index of the entry in the first pool row.
    first: usize,
    /// Page index of the selected file.
    selected: Option<usize>,
    input: Input,
    #[cfg(feature = "file_browser_actions")]
    actions_enabled: bool,
    #[cfg(feature = "file_browser_actions")]
    action: Option<BrowseAction>,
    /// Directory that the Home control opens. The Home control exists only when it is set.
    home: Option<String>,
}

/// The LVGL object of a browser and the Rust data that hangs on it.
///
/// Every byte of this type is interior mutable (`UnsafeCell`, `Cell` or an atomic). LVGL writes
/// `object` through its own pointers, a nested event handler reads `busy` through the object
/// pointer and a method of the browser swaps `state`, all while a shared reference to the browser
/// may exist. No reference to the whole browser can then claim that other pointers do not write
/// it. `Anchor::with` controls mutable access to the state. See "Aliasing" in the module
/// documentation.
#[repr(C)]
pub struct FileBrowser {
    object: UnsafeCell<lvgl::lv_obj_t>,
    state: UnsafeCell<Option<Box<State>>>,
    root: HandleCell<Obj>,
    /// Set while the browser runs an event handler or changes its parts: the events that these
    /// changes send are ignored. The handler reads it before it reads anything else, through a
    /// pointer to this field only, and returns when it is set.
    busy: Cell<bool>,
}
struct Class(lvgl::lv_obj_class_t);
// SAFETY: LVGL reads this immutable class descriptor under the graphics lock.
unsafe impl Send for Class {}
// SAFETY: LVGL reads this immutable class descriptor under the graphics lock.
unsafe impl Sync for Class {}
static CLASS: OnceLock<Class> = OnceLock::new();
pub fn get_file_browser_class() -> &'static lvgl::lv_obj_class_t {
    &CLASS
        .get_or_init(|| {
            // SAFETY: the class is initialized once before any browser object is created.
            let mut class = lvgl::lv_obj_class_t {
                base_class: unsafe { &lvgl::lv_obj_class },
                constructor_cb: Some(construct),
                destructor_cb: Some(destruct),
                event_cb: Some(browser_event),
                width_def: unsafe { lvgl::lv_pct(100) },
                height_def: unsafe { lvgl::lv_pct(100) },
                name: c"file_browser".as_ptr(),
                ..Default::default()
            };
            class.set_instance_size(size_of::<FileBrowser>() as _);
            Class(class)
        })
        .0
}

/// Whether `class` is the browser class, without creating it (for the class policy of the safe
/// layer, which must not call LVGL).
pub(crate) fn is_file_browser_class(class: *const lvgl::lv_obj_class_t) -> bool {
    CLASS
        .try_get()
        .is_some_and(|browser| ptr::eq(&browser.0, class))
}

unsafe extern "C" fn construct(_: *const lvgl::lv_obj_class_t, object: *mut lvgl::lv_obj_t) {
    // SAFETY: LVGL passes the allocated object storage for this class.
    unsafe {
        let browser = object.cast::<FileBrowser>();
        ptr::write(&raw mut (*browser).state, UnsafeCell::new(None));
        ptr::write(&raw mut (*browser).root, HandleCell::new());
        ptr::write(&raw mut (*browser).busy, Cell::new(false));
    }
}
unsafe extern "C" fn destruct(_: *const lvgl::lv_obj_class_t, object: *mut lvgl::lv_obj_t) {
    // SAFETY: LVGL calls the destructor for a live object of this class, inside `lv_obj_delete`
    // under the graphics lock.
    unsafe {
        let anchor = Anchor(NonNull::new_unchecked(object.cast::<FileBrowser>()));
        if let Some(root) = anchor.root() {
            remove_parent_handler(object, root);
        }
        // Dropping the state calls LVGL, which can send events to the parts that remain. The
        // slot is empty and no reference to it exists then.
        let state = anchor.take_state();
        drop(state);
    }
}

/// A pointer to one live browser, the only way that the code below reaches it.
///
/// An anchor is a plain copy of a pointer: it creates no reference. It gives three operations:
/// - [`Anchor::enter`] sets the busy flag, which only reads and writes one `Cell`;
/// - [`Anchor::with`] lends the state to a closure that calls no LVGL function;
/// - [`Anchor::root`] reads the root handle, an atomic.
///
/// Every function that calls LVGL holds an anchor, never a reference to the state. It copies out
/// what the call needs, ends the borrow and calls LVGL. It borrows again to store the result.
#[derive(Clone, Copy)]
struct Anchor(NonNull<FileBrowser>);

impl Anchor {
    /// Run `access` on the state if construction has installed it and deletion has not taken it.
    ///
    /// The closure must not call an LVGL function that can send events, must not call
    /// [`Anchor::with`] again and must return owned or `Copy` data. Reading a handle with
    /// `Handle::get` is allowed: it consults the handle table only.
    fn with<R>(self, access: impl FnOnce(&mut State) -> R) -> Option<R> {
        // SAFETY: the slot is an `UnsafeCell` of a live browser. The only code that reads or
        // writes it runs under the graphics lock and outside LVGL calls: this function, the
        // accessors of `FileBrowser` and `destruct`. None of them runs while `access` runs,
        // because `access` calls no LVGL function and no nested `with`. So this is the only
        // reference to the slot and to the state for as long as it lives.
        let slot = unsafe { &mut *UnsafeCell::raw_get(&raw const (*self.0.as_ptr()).state) };
        slot.as_deref_mut().map(access)
    }

    /// Set the busy flag; `None` when it was already set. The flag is cleared when the guard
    /// drops.
    fn enter(self) -> Option<Busy> {
        // SAFETY: `busy` is a `Cell` of a live browser. The reference exists for this call only
        // and covers this field only.
        let was_busy = unsafe { (*self.0.as_ptr()).busy.replace(true) };
        // The guard exists only when this call set the flag: a guard that is dropped clears it.
        if was_busy { None } else { Some(Busy(self)) }
    }

    fn root(self) -> Option<Handle<Obj>> {
        // SAFETY: `root` is an atomic of a live browser; the reference covers this field only.
        unsafe { (*self.0.as_ptr()).root.get() }
    }

    fn set_root(self, root: Handle<Obj>) {
        // SAFETY: as in `root`.
        unsafe { (*self.0.as_ptr()).root.set(Some(root)) }
    }

    /// Store the state of a browser that has none.
    fn install(self, state: Box<State>) {
        // SAFETY: as in `with`. The slot is empty, so nothing is dropped.
        unsafe { *UnsafeCell::raw_get(&raw const (*self.0.as_ptr()).state) = Some(state) }
    }

    /// Remove the state from the browser and give it to the caller.
    fn take_state(self) -> Option<Box<State>> {
        // SAFETY: as in `with`; the reference lasts for this call only.
        unsafe { (*UnsafeCell::raw_get(&raw const (*self.0.as_ptr()).state)).take() }
    }
}

/// Clears the busy flag when it drops.
struct Busy(Anchor);

impl Drop for Busy {
    fn drop(&mut self) {
        // SAFETY: as in `Anchor::enter`.
        unsafe { (*self.0.0.as_ptr()).busy.set(false) }
    }
}

unsafe extern "C" fn browser_event(
    class: *const lvgl::lv_obj_class_t,
    event: *mut lvgl::lv_event_t,
) {
    // SAFETY: LVGL calls the class handler with a live event and object under the graphics lock.
    let anchor = unsafe {
        if lvgl::lv_obj_event_base(class, event) != lvgl::lv_result_t_LV_RESULT_OK
            || lvgl::lv_event_get_code(event) != lvgl::lv_event_code_t_LV_EVENT_DELETE
        {
            return;
        }
        let browser = lvgl::lv_event_get_current_target(event).cast::<FileBrowser>();
        if lvgl::lv_event_get_target(event) != browser.cast() {
            return;
        }
        Anchor(NonNull::new_unchecked(browser))
    };
    // Release the group before LVGL deletes the children. A child dialog can then recognize that
    // its saved group is gone and restore the default group. The busy flag stays set, so the
    // browser ignores the events of the deletion.
    mem::forget(anchor.enter());
    // The question releases its focus first: the keypad then goes back through the browser group
    // to the group that it had before the browser.
    if let Some(question) = anchor.with(|state| state.question.take()).flatten() {
        // SAFETY: LVGL deletes the browser under the graphics lock.
        unsafe { question.release_focus_locked() };
    }
    release_modal(anchor);
}

/// A font of the graphics crate as a safe-layer font.
fn font(font: &'static lvgl::lv_font_t) -> &'static Font {
    // SAFETY: the generated fonts are static data that nothing writes.
    unsafe { Font::from_raw(font) }
}

fn icon(kind: file_system::Kind) -> &'static CStr {
    if kind == file_system::Kind::Directory {
        symbol::DIRECTORY
    } else {
        symbol::FILE
    }
}

/// A file size with a decimal prefix (`shared::unit`), for example `1.24 kB`.
fn size_text(size: u64) -> String {
    use shared::unit::{IntegerUnit, PrefixTuple};

    const PREFIXES: &[PrefixTuple] = &[(9, "giga", "G"), (6, "mega", "M"), (3, "kilo", "k")];

    format!("{}", IntegerUnit::with_prefixes(size, PREFIXES, "B"))
}

/// A modification date as `YYYY-MM-DD`, or nothing when the date is unknown.
fn date_text(time: file_system::Time) -> String {
    if time.as_u64() == 0 {
        return String::new();
    }
    let (year, month, day, ..) = shared::decompose_unix_timestamp(time.as_u64() as i64);
    format!("{year:04}-{month:02}-{day:02}")
}

fn c_string(text: &str) -> CString {
    CString::new(text).unwrap_or_default()
}

/// A transparent flex container without padding or scrolling.
fn container(lv: &mut Lvgl, parent: Handle<Obj>, flow: FlexFlow) -> Result<Handle<Obj>> {
    let mut parent = parent.get_mut(lv)?;
    let object = Obj::create(&mut parent)?;
    object.set_scroll_dir(Dir::NONE);
    let object = object.handle()?;
    let mut edit = object.get_mut(lv)?;
    edit.set_style_bg_opa(0, lvgl_rust::Selector::DEFAULT);
    edit.set_style_border_width(0, lvgl_rust::Selector::DEFAULT);
    edit.set_style_radius(0, lvgl_rust::Selector::DEFAULT);
    edit.set_style_pad_all(0, lvgl_rust::Selector::DEFAULT);
    edit.set_flex_flow(flow);
    Ok(object)
}

/// A ghost button with one label.
fn button(
    lv: &mut Lvgl,
    parent: Handle<Obj>,
    text: &CStr,
    identifier: u32,
    variant: lvgl::lv_theme_shadcn_variant_t,
) -> Result<(Handle<Button>, Handle<Label>)> {
    let mut parent = parent.get_mut(lv)?;
    let button = Button::create(&mut parent)?;
    raw::set_variant(button, variant);
    button.on_with(EventCode::ALL, identifier, dispatch)?;
    let button = button.handle()?;
    let mut edit = button.get_mut(lv)?;
    let label = Label::create(&mut edit)?;
    label.set_text(Some(text));
    let label = label.handle()?;
    Ok((button, label))
}

/// A one-line text field.
fn text_field(lv: &mut Lvgl, parent: Handle<Obj>, identifier: u32) -> Result<Handle<TextArea>> {
    let mut parent = parent.get_mut(lv)?;
    let field = TextArea::create(&mut parent)?;
    field.set_max_length(MAX_PATH as u32);
    field.set_scrollbar_mode(ScrollbarMode::OFF);
    field.on_with(EventCode::ALL, identifier, dispatch)?;
    let field = field.handle()?;
    let mut edit = field.get_mut(lv)?;
    edit.set_one_line(true);
    edit.set_flex_grow(1);
    Ok(field)
}

fn build(
    lv: &mut Lvgl,
    root: Handle<Obj>,
    private_keyboard: bool,
    has_home: bool,
) -> Result<Parts> {
    let ghost = lvgl::lv_theme_shadcn_variant_t_LV_THEME_SHADCN_VARIANT_GHOST;
    let toolbar = container(lv, root, FlexFlow::ROW)?;
    toolbar
        .get_mut(lv)?
        .set_flex_align(FlexAlign::START, FlexAlign::CENTER, FlexAlign::CENTER);
    let (up, _) = button(lv, toolbar, symbol::UP, part::UP, ghost)?;
    let home = has_home
        .then(|| button(lv, toolbar, symbol::HOME, part::HOME, ghost))
        .transpose()?
        .map(|(button, _)| button);
    let (refresh, _) = button(lv, toolbar, symbol::REFRESH, part::REFRESH, ghost)?;
    let path = text_field(lv, toolbar, part::PATH)?;
    let (new_folder, _) = button(lv, toolbar, symbol::PLUS, part::NEW_FOLDER, ghost)?;
    let (sort, _) = button(lv, toolbar, symbol::LIST, part::SORT, ghost)?;
    #[cfg(feature = "file_browser_grid")]
    let toggle = button(lv, toolbar, GRID_SYMBOL, part::TOGGLE_VIEW, ghost)?;

    let message = {
        let mut root = root.get_mut(lv)?;
        let message = Label::create(&mut root)?;
        message.set_long_mode(LabelLongMode::DOTS);
        raw::set_text_role(
            message,
            lvgl::lv_theme_shadcn_text_t_LV_THEME_SHADCN_TEXT_DEFAULT,
        );
        message.handle()?
    };
    {
        let mut edit = message.get_mut(lv)?;
        edit.set_width(pct(100));
        edit.set_hidden(true);
    }

    let list = container(lv, root, FlexFlow::COLUMN)?;
    {
        let view = list.get(lv)?;
        view.set_scroll_dir(Dir::VER);
        view.set_scrollbar_mode(ScrollbarMode::AUTO);
        view.on_with(EventCode::ALL, part::LIST, dispatch)?;
        let mut edit = list.get_mut(lv)?;
        edit.set_width(pct(100));
        edit.set_flex_grow(1);
        // The virtual list needs rows exactly `row_height` apart.
        edit.set_style_pad_row(0, lvgl_rust::Selector::DEFAULT);
    }
    let top = container(lv, list, FlexFlow::ROW)?;
    let bottom = container(lv, list, FlexFlow::ROW)?;
    for spacer in [top, bottom] {
        let mut edit = spacer.get_mut(lv)?;
        edit.set_size(pct(100), 0);
    }

    let bar = container(lv, root, FlexFlow::ROW)?;
    {
        let mut edit = bar.get_mut(lv)?;
        edit.set_width(pct(100));
        edit.set_height(lvgl::LV_SIZE_CONTENT);
        edit.set_flex_align(FlexAlign::END, FlexAlign::CENTER, FlexAlign::CENTER);
    }
    let (cancel, cancel_label) = button(
        lv,
        bar,
        t!(c"file_browser.cancel"),
        part::CANCEL,
        lvgl::lv_theme_shadcn_variant_t_LV_THEME_SHADCN_VARIANT_OUTLINE,
    )?;
    let (confirm, confirm_label) = button(
        lv,
        bar,
        t!(c"file_browser.open"),
        part::CONFIRM,
        lvgl::lv_theme_shadcn_variant_t_LV_THEME_SHADCN_VARIANT_DEFAULT,
    )?;

    let keyboard = if private_keyboard {
        let mut root = root.get_mut(lv)?;
        let keyboard = Keyboard::create(&mut root)?;
        keyboard.on_with(EventCode::ALL, part::KEYBOARD, dispatch)?;
        let keyboard = keyboard.handle()?;
        let mut edit = keyboard.get_mut(lv)?;
        edit.set_size(pct(100), pct(45));
        edit.set_hidden(true);
        Some(keyboard)
    } else {
        None
    };
    {
        let mut edit = toolbar.get_mut(lv)?;
        edit.set_size(pct(100), lvgl::LV_SIZE_CONTENT);
    }
    Ok(Parts {
        root,
        toolbar,
        up,
        home,
        refresh,
        path,
        new_folder,
        sort,
        #[cfg(feature = "file_browser_grid")]
        toggle,
        message,
        list,
        top,
        bottom,
        bar,
        name: None,
        cancel,
        cancel_label,
        confirm,
        confirm_label,
        keyboard,
    })
}

/// Add a pool row at the end of the list, above the bottom spacer.
fn add_row(lv: &mut Lvgl, list: Handle<Obj>, index: usize) -> Result<Row> {
    let mut list = list.get_mut(lv)?;
    let button = Button::create(&mut list)?;
    raw::set_variant(
        button,
        lvgl::lv_theme_shadcn_variant_t_LV_THEME_SHADCN_VARIANT_GHOST,
    );
    raw::remove_flags(button, lvgl::lv_obj_flag_t_LV_OBJ_FLAG_SCROLL_ON_FOCUS);
    button.set_scroll_dir(Dir::NONE);
    button.on_with(EventCode::ALL, part::ROW + index as u32, dispatch)?;
    let button = button.handle()?;
    let mut edit = button.get_mut(lv)?;
    // The rows sit between the spacers: index 0 is the top spacer.
    edit.move_to_index(index as i32 + 1)?;
    edit.set_width(pct(100));
    edit.set_style_radius(0, lvgl_rust::Selector::DEFAULT);
    edit.set_style_border_width(1, lvgl_rust::Selector::DEFAULT);
    edit.set_style_border_side(
        lvgl_rust::enums::BorderSide::BOTTOM,
        lvgl_rust::Selector::DEFAULT,
    );
    edit.set_style_min_height(0, lvgl_rust::Selector::DEFAULT);
    edit.set_style_pad_ver(0, lvgl_rust::Selector::DEFAULT);
    edit.set_flex_align(FlexAlign::START, FlexAlign::CENTER, FlexAlign::CENTER);
    let name = Label::create(&mut edit)?;
    name.set_long_mode(LabelLongMode::DOTS);
    let name = name.handle()?;
    let detail = Label::create(&mut edit)?;
    raw::set_text_role(
        detail,
        lvgl::lv_theme_shadcn_text_t_LV_THEME_SHADCN_TEXT_MUTED,
    );
    let detail = detail.handle()?;
    name.get_mut(lv)?.set_flex_grow(1);
    Ok(Row {
        button,
        name,
        detail,
    })
}

/// Size a bar control: an icon button in both layouts, or a text button in the regular one.
fn size_control(
    lv: &mut Lvgl,
    control: Handle<Button>,
    metrics: &Metrics,
    icon: bool,
) -> Result<()> {
    let mut edit = control.get_mut(lv)?;
    edit.set_style_min_height(0, lvgl_rust::Selector::DEFAULT);
    if icon {
        edit.set_size(metrics.control, metrics.control);
        edit.set_style_pad_all(0, lvgl_rust::Selector::DEFAULT);
    } else {
        edit.set_size(lvgl::LV_SIZE_CONTENT, metrics.control);
        edit.set_style_pad_ver(0, lvgl_rust::Selector::DEFAULT);
        edit.set_style_pad_hor(metrics.row_padding * 2, lvgl_rust::Selector::DEFAULT);
    }
    let text = if metrics.compact {
        font(fonts::get_font_small())
    } else {
        font(fonts::get_font_medium())
    };
    edit.set_style_text_font(text, lvgl_rust::Selector::DEFAULT);
    Ok(())
}

/// The font of the layout, and its line height.
fn layout_font(metrics: &Metrics) -> (&'static Font, i32) {
    let font_data = if metrics.compact {
        fonts::get_font_small()
    } else {
        fonts::get_font_medium()
    };
    (font(font_data), font_data.line_height)
}

fn size_field(lv: &mut Lvgl, field: Handle<TextArea>, metrics: &Metrics) -> Result<()> {
    let mut edit = field.get_mut(lv)?;
    let (text, line_height) = layout_font(metrics);
    edit.set_style_text_font(text, lvgl_rust::Selector::DEFAULT);
    edit.set_style_min_height(0, lvgl_rust::Selector::DEFAULT);
    edit.set_height(metrics.control);
    // Center the text line: the field has a border of one pixel.
    edit.set_style_pad_ver(
        ((metrics.control - line_height) / 2 - 1).max(0),
        lvgl_rust::Selector::DEFAULT,
    );
    edit.set_style_pad_hor(metrics.row_padding, lvgl_rust::Selector::DEFAULT);
    edit.set_flex_grow(1);
    Ok(())
}

/// Lay the browser out for its current size: compact or regular metrics, the place of the file
/// name field, the bar of the mode and the row pool. Runs at creation, on `reset` and after a size
/// change (posted by the handler, which needs exclusive access).
fn apply_layout(lv: &mut Lvgl, anchor: Anchor) -> Result<()> {
    let (mode, mut parts) = anchor
        .with(|state| (state.model.mode, state.parts))
        .ok_or(Error::InvalidReference)?;
    let root = parts.root;
    // Cover the whole parent, its padding included: the browser replaces the content of the
    // window while it is open, and small screens need every pixel.
    let (width, height, left, top) = {
        let view = root.get(lv)?;
        let parent = view.parent().ok_or(Error::InvalidReference)?;
        (
            parent.get_width(),
            parent.get_height(),
            parent.get_style_pad_left(lvgl_rust::enums::Part::MAIN),
            parent.get_style_pad_top(lvgl_rust::enums::Part::MAIN),
        )
    };
    {
        let mut edit = root.get_mut(lv)?;
        edit.set_align(lvgl_rust::enums::Align::TOP_LEFT);
        edit.set_pos(-left, -top);
        edit.set_size(width, height);
        edit.update_layout();
    }
    let metrics = Metrics::new(
        width,
        height,
        fonts::get_font_medium().line_height,
        fonts::get_font_small().line_height,
    );
    anchor.with(|state| {
        state.size = (width, height);
        state.metrics = metrics;
    });
    {
        let mut edit = root.get_mut(lv)?;
        edit.set_style_pad_all(metrics.padding, lvgl_rust::Selector::DEFAULT);
        edit.set_style_pad_row(metrics.padding, lvgl_rust::Selector::DEFAULT);
    }
    for bar in [parts.toolbar, parts.bar] {
        bar.get_mut(lv)?
            .set_style_pad_column(metrics.gap, lvgl_rust::Selector::DEFAULT);
    }
    #[cfg(feature = "file_browser_grid")]
    let toolbar_metrics = {
        let mut toolbar = metrics;
        if metrics.compact {
            let buttons = 5 + i32::from(parts.home.is_some());
            let line = layout_font(&metrics).1;
            // Keep space for the text field when the toggle takes the last icon slot.
            let field = 2 * (line + metrics.row_padding);
            let controls = width - 2 * metrics.padding - buttons * metrics.gap - field;
            toolbar.control = (controls / buttons).clamp(line, metrics.control);
        }
        toolbar
    };
    #[cfg(not(feature = "file_browser_grid"))]
    let toolbar_metrics = metrics;
    for control in [
        Some(parts.up),
        parts.home,
        Some(parts.refresh),
        Some(parts.new_folder),
        Some(parts.sort),
        #[cfg(feature = "file_browser_grid")]
        Some(parts.toggle.0),
    ]
    .into_iter()
    .flatten()
    {
        size_control(lv, control, &toolbar_metrics, true)?;
    }
    size_field(lv, parts.path, &metrics)?;
    {
        let mut edit = parts.message.get_mut(lv)?;
        edit.set_style_pad_hor(metrics.row_padding, lvgl_rust::Selector::DEFAULT);
        edit.set_style_text_font(layout_font(&metrics).0, lvgl_rust::Selector::DEFAULT);
    }

    // The file name field: in the bottom bar of the regular layout, in place of the path in the
    // compact one.
    if mode == FileBrowserMode::SaveFile && parts.name.is_none() {
        let name = text_field(lv, parts.bar, part::NAME)?;
        name.get(lv)?
            .set_placeholder_text(Some(t!(c"file_browser.file_name")));
        parts.name = Some(name);
        anchor.with(|state| state.parts.name = Some(name));
    }
    if let Some(name) = parts.name {
        let save = mode == FileBrowserMode::SaveFile;
        let (parent, index) = if metrics.compact {
            (parts.toolbar, 1)
        } else {
            (parts.bar, 0)
        };
        let mut edit = name.get_mut(lv)?;
        edit.set_parent(parent)?;
        edit.move_to_index(index)?;
        edit.set_hidden(!save);
        size_field(lv, name, &metrics)?;
        parts.path.get_mut(lv)?.set_hidden(save && metrics.compact);
    } else {
        parts.path.get_mut(lv)?.set_hidden(false);
    }

    // The bar of the mode.
    parts
        .bar
        .get_mut(lv)?
        .set_hidden(mode == FileBrowserMode::Browse && !naming(anchor));
    let confirm_text = if metrics.compact {
        symbol::OK
    } else {
        match mode {
            FileBrowserMode::SaveFile => t!(c"file_browser.save"),
            FileBrowserMode::Directory => t!(c"file_browser.select_directory"),
            // The bar shows in this mode only while the user types a new name.
            #[cfg(feature = "file_browser_actions")]
            FileBrowserMode::Browse => symbol::OK,
            _ => t!(c"file_browser.open"),
        }
    };
    let cancel_text = if metrics.compact {
        symbol::CLOSE
    } else {
        t!(c"file_browser.cancel")
    };
    parts.confirm_label.get(lv)?.set_text(Some(confirm_text));
    parts.cancel_label.get(lv)?.set_text(Some(cancel_text));
    for control in [parts.cancel, parts.confirm] {
        size_control(lv, control, &metrics, metrics.compact)?;
    }

    layout_pool(lv, anchor)?;
    anchor.with(|state| {
        state.first = state.metrics.first(
            state.metrics.position(state.first),
            state.model.page.entries.len(),
            state.rows.len(),
        );
    });
    show_page(lv, anchor, Some(0))
}

/// Size the visible pool and put its controls in screen order.
fn layout_pool(lv: &mut Lvgl, anchor: Anchor) -> Result<()> {
    let parts = anchor
        .with(|state| state.parts)
        .ok_or(Error::InvalidReference)?;
    parts.root.get_mut(lv)?.update_layout();
    let list_height = parts.list.get(lv)?.get_content_height();
    #[cfg(feature = "file_browser_grid")]
    let (grid, tile_width) = {
        let width = parts.list.get(lv)?.get_content_width();
        let (grid, width, flow, symbol) = anchor
            .with(|state| {
                if state.grid {
                    let width = state.metrics.grid(
                        width,
                        grid_icon_font(&state.metrics).line_height,
                        layout_font(&state.metrics).1,
                    );
                    (true, width, FlexFlow::ROW_WRAP, symbol::BARS)
                } else {
                    let (width, height) = state.size;
                    state.metrics = Metrics::new(
                        width,
                        height,
                        fonts::get_font_medium().line_height,
                        fonts::get_font_small().line_height,
                    );
                    (false, pct(100), FlexFlow::COLUMN, GRID_SYMBOL)
                }
            })
            .ok_or(Error::InvalidReference)?;
        parts.toggle.1.get(lv)?.set_text(Some(symbol));
        let mut edit = parts.list.get_mut(lv)?;
        edit.set_flex_flow(flow);
        edit.set_style_pad_column(0, lvgl_rust::Selector::DEFAULT);
        (grid, width)
    };
    let metrics = anchor
        .with(|state| state.metrics)
        .ok_or(Error::InvalidReference)?;
    let pool = metrics.pool(list_height);
    // Deleting a row can move the focus and send events: the row leaves the state first.
    while let Some(row) = anchor
        .with(|state| {
            if state.rows.len() > pool {
                state.rows.pop()
            } else {
                None
            }
        })
        .flatten()
    {
        row.button.get_mut(lv)?.delete()?;
    }
    while let Some(index) = anchor
        .with(|state| state.rows.len())
        .filter(|length| *length < pool)
    {
        let row = add_row(lv, parts.list, index)?;
        anchor.with(|state| state.rows.push(row));
    }
    let (row_font, row_line_height) = layout_font(&metrics);
    for index in 0..pool {
        let Some(row) = anchor
            .with(|state| state.rows.get(index).copied())
            .flatten()
        else {
            break;
        };
        #[cfg(feature = "file_browser_grid")]
        layout_item(lv, &row, &metrics, grid, tile_width)?;
        let mut edit = row.button.get_mut(lv)?;
        edit.set_height(metrics.row_height);
        edit.set_style_pad_hor(metrics.row_padding, lvgl_rust::Selector::DEFAULT);
        edit.set_style_pad_column(metrics.row_padding, lvgl_rust::Selector::DEFAULT);
        // One line: the name ends with dots instead of wrapping.
        let mut edit = row.name.get_mut(lv)?;
        edit.set_style_text_font(row_font, lvgl_rust::Selector::DEFAULT);
        edit.set_height(row_line_height);
        #[cfg(feature = "file_browser_grid")]
        let hide_detail = metrics.compact && !grid;
        #[cfg(not(feature = "file_browser_grid"))]
        let hide_detail = metrics.compact;
        row.detail.get_mut(lv)?.set_hidden(hide_detail);
    }

    // The focus order follows the screen order.
    let mut controls: Vec<&Obj> = Vec::with_capacity(pool + 8);
    controls.push(parts.up.get(lv)?);
    if let Some(home) = parts.home {
        controls.push(home.get(lv)?);
    }
    controls.push(parts.refresh.get(lv)?);
    if metrics.compact
        && let Some(name) = parts.name
    {
        controls.push(name.get(lv)?);
    }
    controls.push(parts.path.get(lv)?);
    controls.push(parts.new_folder.get(lv)?);
    controls.push(parts.sort.get(lv)?);
    #[cfg(feature = "file_browser_grid")]
    controls.push(parts.toggle.0.get(lv)?);
    for index in 0..pool {
        if let Some(row) = anchor
            .with(|state| state.rows.get(index).copied())
            .flatten()
        {
            controls.push(row.button.get(lv)?);
        }
    }
    if !metrics.compact
        && let Some(name) = parts.name
    {
        controls.push(name.get(lv)?);
    }
    controls.push(parts.cancel.get(lv)?);
    controls.push(parts.confirm.get(lv)?);
    if let Some(keyboard) = parts.keyboard {
        controls.push(keyboard.get(lv)?);
    }
    // SAFETY: the browser owns the group and the caller holds the graphics lock.
    unsafe { modal_focus::set_controls(modal_group(anchor), &controls) };
    Ok(())
}

#[cfg(feature = "file_browser_grid")]
fn grid_icon_font(metrics: &Metrics) -> &'static lvgl::lv_font_t {
    if metrics.compact {
        fonts::get_font_medium()
    } else {
        fonts::get_font_extra_large()
    }
}

#[cfg(feature = "file_browser_grid")]
#[inline(always)]
fn layout_item(lv: &mut Lvgl, row: &Row, metrics: &Metrics, grid: bool, width: i32) -> Result<()> {
    use lvgl_rust::{
        Selector,
        enums::{BorderSide, TextAlign},
    };
    let mut button = row.button.get_mut(lv)?;
    button.set_width(width);
    if grid {
        button.set_flex_flow(FlexFlow::COLUMN);
        button.set_flex_align(FlexAlign::CENTER, FlexAlign::CENTER, FlexAlign::CENTER);
        button.set_style_border_side(BorderSide::NONE, Selector::DEFAULT);
        button.set_style_pad_row(0, Selector::DEFAULT);
        let mut icon = row.detail.get_mut(lv)?;
        icon.move_to_index(0)?;
        icon.set_style_text_font(font(grid_icon_font(metrics)), Selector::DEFAULT);
        let mut name = row.name.get_mut(lv)?;
        name.set_flex_grow(0);
        name.set_width(pct(100));
        name.set_style_text_align(TextAlign::CENTER, Selector::DEFAULT);
    } else {
        button.set_flex_flow(FlexFlow::ROW);
        button.set_flex_align(FlexAlign::START, FlexAlign::CENTER, FlexAlign::CENTER);
        button.set_style_border_side(BorderSide::BOTTOM, Selector::DEFAULT);
        let mut icon = row.detail.get_mut(lv)?;
        icon.move_to_index(1)?;
        icon.remove_local_style_prop(
            lvgl::_lv_style_id_t_LV_STYLE_TEXT_FONT as _,
            Selector::DEFAULT,
        )?;
        let mut name = row.name.get_mut(lv)?;
        name.set_flex_grow(1);
        name.set_width(lvgl::LV_SIZE_CONTENT);
        name.remove_local_style_prop(
            lvgl::_lv_style_id_t_LV_STYLE_TEXT_ALIGN as _,
            Selector::DEFAULT,
        )?;
    }
    Ok(())
}

/// The user data of the parent handler: the raw root handle, which identifies this browser.
fn parent_handler_data(root: Handle<Obj>) -> *mut c_void {
    root.into_raw() as usize as *mut c_void
}

/// Run `work` on the browser of the handler data after the current dispatch, with the exclusive
/// access that event handlers do not get.
///
/// # Safety
/// `event` must be a live event whose user data is the result of [`parent_handler_data`].
unsafe fn post_to_browser(
    event: *mut lvgl::lv_event_t,
    // A function item: `post` takes no function pointer.
    work: impl Fn(&mut Lvgl, Handle<Obj>) + Send + 'static,
) {
    // SAFETY: LVGL runs event handlers inside a call of the graphics lock holder, and the guard
    // stays in this function.
    let Some(guard) = (unsafe { Lvgl::enter_callback() }) else {
        return;
    };
    // SAFETY: LVGL passes a live event during its dispatch.
    let data = unsafe { lvgl::lv_event_get_user_data(event) };
    let Some(root) = Handle::<Obj>::from_raw(data as usize as u32) else {
        return;
    };
    let lv = guard.lv();
    if root.get(lv).is_ok() {
        let _ = lv.post(work, root);
    }
}

/// The `SIZE_CHANGED` handler of the parent: lay the browser out again when the parent size
/// changes. It is a raw LVGL handler, so that `destruct` can remove it without exclusive access.
unsafe extern "C" fn parent_resized(event: *mut lvgl::lv_event_t) {
    // SAFETY: `add_parent_handler` gave the user data.
    unsafe { post_to_browser(event, relayout) }
}

/// The handler of the question: the user closed it.
unsafe extern "C" fn question_closed(event: *mut lvgl::lv_event_t) {
    // SAFETY: LVGL runs event handlers inside a call of the graphics lock holder, and the guard
    // stays in this block.
    if let Some(guard) = unsafe { Lvgl::enter_callback() } {
        // The browser has the keypad again. A held Escape or Backspace must not repeat in it.
        // The posted work is too late: one timer call can read more than one input event.
        raw::wait_release(guard.lv());
    }
    // SAFETY: `show_question` gave the user data.
    unsafe { post_to_browser(event, answer_replace) }
}

/// Create the question about the file `name` above the browser `root`.
fn show_question(lv: &mut Lvgl, root: Handle<Obj>, name: &CStr) -> Result<Dialog> {
    let parent = root.get(lv)?.as_ptr();
    // SAFETY: the parent is live and `lv` is the access of the graphics lock holder.
    let dialog = unsafe {
        Dialog::create(
            lv,
            parent,
            DialogOptions {
                title: t!(c"file_browser.replace_question"),
                message: name,
                // The first button has the focus.
                buttons: &[DefaultButton::Cancel.label(), t!(c"file_browser.replace")],
                destructive: true,
            },
        )?
    };
    if let Err(error) = dialog.on_close(lv, question_closed, parent_handler_data(root)) {
        dialog.delete(lv);
        return Err(error);
    }
    Ok(dialog)
}

/// Delete the question, if the browser has one. The focus returns to the browser.
fn close_question(lv: &mut Lvgl, anchor: Anchor) {
    if let Some(dialog) = anchor.with(|state| state.question.take()).flatten() {
        dialog.delete(lv);
    }
}

/// Ask whether the file of the save mode may replace the existing one.
fn ask_replace(lv: &mut Lvgl, root: Handle<Obj>) {
    let Some(browser) = root.get(lv).ok().and_then(raw::browser) else {
        return;
    };
    let anchor = Anchor(browser);
    let Some(_busy) = anchor.enter() else {
        return;
    };
    let Some(name) = anchor
        .with(|state| {
            let path = state.model.replace.as_deref()?;
            Some(c_string(path.rsplit('/').next().unwrap_or(path)))
        })
        .flatten()
    else {
        return;
    };
    close_question(lv, anchor);
    hide_keyboard(lv, anchor);
    match show_question(lv, root, &name) {
        Ok(dialog) => {
            anchor.with(|state| state.question = Some(dialog));
        }
        Err(_) => show_result(lv, anchor, Err(io_error::Kind::OutOfMemory)),
    }
}

/// Select the file when the user agreed to replace it, else stay in the browser.
fn answer_replace(lv: &mut Lvgl, root: Handle<Obj>) {
    let Some(browser) = root.get(lv).ok().and_then(raw::browser) else {
        return;
    };
    let anchor = Anchor(browser);
    let Some(_busy) = anchor.enter() else {
        return;
    };
    let Some(replace) = anchor
        .with(|state| {
            let status = state.question.as_ref()?.get_status(lv);
            Some(status == DialogStatus::Button(1))
        })
        .flatten()
    else {
        return;
    };
    close_question(lv, anchor);
    anchor.with(|state| state.model.answer(replace));
    finish_when_done(lv, anchor);
}

/// Add the size handler of the browser `root` to `parent`.
fn add_parent_handler(parent: &Obj, root: Handle<Obj>) -> Result<()> {
    // SAFETY: `parent` is a live object and `&Obj` proves that the graphics lock is held. The
    // handler is a function and its data a value, so both stay valid. `FileBrowser::new` has
    // exclusive access: LVGL is not sending an event to `parent`.
    let descriptor = unsafe {
        lvgl::lv_obj_add_event_cb(
            parent.as_ptr(),
            Some(parent_resized),
            lvgl::lv_event_code_t_LV_EVENT_SIZE_CHANGED,
            parent_handler_data(root),
        )
    };
    if descriptor.is_null() {
        return Err(Error::OutOfMemory);
    }
    Ok(())
}

/// Remove the size handler of the browser `root` from the parent of `object`.
///
/// # Safety
/// `object` must be the browser object in its destructor, under the graphics lock.
unsafe fn remove_parent_handler(object: *mut lvgl::lv_obj_t, root: Handle<Obj>) {
    // SAFETY: LVGL deletes the children of an object before the object itself, and removes a
    // deleted object from its parent only after its destructor. So the parent is still allocated
    // here. The removal compares the callback and the data with each descriptor, which LVGL owns.
    // When LVGL is sending an event to the parent, it only marks the descriptor and frees it
    // after the dispatch. When the parent is being deleted, its handlers are already removed and
    // nothing matches. A browser moved to another parent leaves its handler on the first parent,
    // where the dead root handle makes it do nothing.
    unsafe {
        let parent = lvgl::lv_obj_get_parent(object);
        if !parent.is_null() {
            lvgl::lv_obj_remove_event_cb_with_user_data(
                parent,
                Some(parent_resized),
                parent_handler_data(root),
            );
        }
    }
}

/// Lay the browser out again after a size change, with the exclusive access that it needs.
fn relayout(lv: &mut Lvgl, root: Handle<Obj>) {
    let Some(browser) = root.get(lv).ok().and_then(raw::browser) else {
        return;
    };
    let anchor = Anchor(browser);
    let Some(_busy) = anchor.enter() else {
        return;
    };
    let Some(size) = anchor.with(|state| state.size) else {
        return;
    };
    let Some(parent) = root.get(lv).ok().and_then(Obj::parent) else {
        return;
    };
    if (parent.get_width(), parent.get_height()) == size {
        return;
    }
    let _ = apply_layout(lv, anchor);
}

/// Switch views with exclusive access. Keep the page, selection and toolbar focus.
#[cfg(feature = "file_browser_grid")]
fn toggle_view(lv: &mut Lvgl, root: Handle<Obj>) {
    let Some(browser) = root.get(lv).ok().and_then(raw::browser) else {
        return;
    };
    let anchor = Anchor(browser);
    // Nested events find the browser busy and return before they borrow its state.
    let Some(_busy) = anchor.enter() else {
        return;
    };
    let Some(grid) = anchor
        .with(|state| {
            (state.model.status == FileBrowserStatus::Pending).then(|| {
                state.grid = !state.grid;
                state.grid
            })
        })
        .flatten()
    else {
        return;
    };
    if layout_pool(lv, anchor).is_ok() {
        LAST_GRID_VIEW.store(grid, Ordering::Relaxed);
    } else {
        anchor.with(|state| state.grid = !grid);
        let _ = layout_pool(lv, anchor);
    }
    let Some((list, selected, first, metrics, count, pool)) = anchor.with(|state| {
        (
            state.parts.list,
            state.selected,
            state.first,
            state.metrics,
            state.model.page.entries.len(),
            state.rows.len(),
        )
    }) else {
        return;
    };
    if let Ok(view) = list.get(lv) {
        let height = view.get_content_height();
        let scroll = metrics.scroll_to(
            selected.unwrap_or(first),
            metrics.position(first),
            height,
            count,
            pool,
        );
        anchor.with(|state| state.first = metrics.first(scroll, count, pool));
        bind(lv, anchor);
        raw::scroll_to(view, scroll);
    }
    if let Some(toggle) = anchor.with(|state| state.parts.toggle.0)
        && let Ok(toggle) = toggle.get(lv)
    {
        raw::focus(toggle);
    }
}

/// Leave a scroll range when the grid fits but the directory has another page.
#[cfg(feature = "file_browser_grid")]
fn paging_space(lv: &Lvgl, anchor: Anchor) -> i32 {
    let Some((list, wanted)) = anchor.with(|state| {
        (
            state.parts.list,
            state.grid && (state.model.page.more || state.model.page.offset != 0),
        )
    }) else {
        return 0;
    };
    if !wanted {
        return 0;
    }
    let Ok(list) = list.get(lv) else {
        return 0;
    };
    let height = list.get_content_height();
    anchor
        .with(|state| {
            let total = state.metrics.height(state.model.page.entries.len());
            if total <= height {
                height - total + state.metrics.row_height
            } else {
                0
            }
        })
        .unwrap_or(0)
}

/// The text of one bound pool item, built while the state is borrowed.
struct Content {
    checked: bool,
    name: CString,
    detail: Option<Cow<'static, CStr>>,
}

/// One pool item and what it shows: nothing when no entry is bound to it.
struct Item {
    row: Row,
    content: Option<Content>,
}

impl Item {
    /// Read pool item `index`. Copies the handles and builds the texts, so that the borrow of
    /// the state ends before LVGL is called.
    fn read(state: &State, index: usize) -> Option<Self> {
        let row = *state.rows.get(index)?;
        let entry_index = state.first + index;
        let Some(entry) = state.model.page.entries.get(entry_index) else {
            return Some(Self { row, content: None });
        };
        let checked = state.selected == Some(entry_index);
        #[cfg(feature = "file_browser_grid")]
        if state.grid {
            return Some(Self {
                row,
                content: Some(Content {
                    checked,
                    name: c_string(&entry.name),
                    detail: Some(Cow::Borrowed(icon(entry.kind))),
                }),
            });
        }
        let name = c_string(&format!(
            "{}  {}",
            icon(entry.kind).to_str().unwrap_or_default(),
            entry.name,
        ));
        let detail = (!state.metrics.compact).then(|| {
            let text = if state.model.sort == Sort::Modification {
                date_text(entry.modification)
            } else if entry.kind == file_system::Kind::Directory {
                String::new()
            } else {
                size_text(entry.size)
            };
            Cow::Owned(c_string(&text))
        });
        Some(Self {
            row,
            content: Some(Content {
                checked,
                name,
                detail,
            }),
        })
    }

    /// Show the item. Calls LVGL.
    fn show(&self, lv: &Lvgl) {
        let Ok(button) = self.row.button.get(lv) else {
            return;
        };
        let Some(content) = &self.content else {
            raw::set_hidden(button, true);
            return;
        };
        raw::set_hidden(button, false);
        raw::set_checked(button, content.checked);
        if let Ok(name) = self.row.name.get(lv) {
            name.set_text(Some(&content.name));
        }
        if let Some(detail) = &content.detail
            && let Ok(label) = self.row.detail.get(lv)
        {
            label.set_text(Some(detail));
        }
    }
}

/// Bind the pool rows to the entries from `first`, and size the spacers.
fn bind(lv: &Lvgl, anchor: Anchor) {
    let extra = cfg_select! { feature = "file_browser_grid" => paging_space(lv, anchor), _ => 0 };
    let Some((top, bottom, above, below, pool)) = anchor.with(|state| {
        let pool = state.rows.len();
        let count = state.model.page.entries.len();
        let (above, below) = state.metrics.spacers(state.first, count, pool);
        (
            state.parts.top,
            state.parts.bottom,
            above,
            below + extra,
            pool,
        )
    }) else {
        return;
    };
    if let Ok(top) = top.get(lv) {
        raw::set_height(top, above);
    }
    if let Ok(bottom) = bottom.get(lv) {
        raw::set_height(bottom, below);
    }
    for index in 0..pool {
        if let Some(item) = anchor.with(|state| Item::read(state, index)).flatten() {
            item.show(lv);
        }
    }
}

fn set_message(lv: &Lvgl, anchor: Anchor, message: Option<&str>) {
    let Some(label) = anchor.with(|state| state.parts.message) else {
        return;
    };
    let Ok(label) = label.get(lv) else {
        return;
    };
    match message {
        Some(message) => {
            label.set_text(Some(&c_string(message)));
            raw::set_hidden(label, false);
        }
        None => raw::set_hidden(label, true),
    }
}

/// Show the result of a model operation: the error, the empty folder notice, or nothing.
fn show_result(lv: &Lvgl, anchor: Anchor, result: io_error::Result<()>) {
    match result {
        Err(error) => set_message(
            lv,
            anchor,
            Some(&format!("{}: {}", t!("file_browser.error"), error)),
        ),
        Ok(())
            if anchor
                .with(|state| state.model.page.entries.is_empty() && state.model.page.offset == 0)
                .unwrap_or(false) =>
        {
            set_message(lv, anchor, Some(t!("file_browser.empty")))
        }
        Ok(()) => set_message(lv, anchor, None),
    }
}

/// Show the loaded page from its first entry, and focus the entry `focus` when it is given.
fn show_page(lv: &Lvgl, anchor: Anchor, focus: Option<usize>) -> Result<()> {
    if let Some((path, directory)) = anchor
        .with(|state| {
            (state.input == Input::Path)
                .then(|| (state.parts.path, c_string(&state.model.directory)))
        })
        .flatten()
        && let Ok(path) = path.get(lv)
    {
        raw::set_text(path, &directory);
    }
    bind(lv, anchor);
    let (list, position) = anchor
        .with(|state| (state.parts.list, state.metrics.position(state.first)))
        .ok_or(Error::InvalidReference)?;
    raw::scroll_to(list.get(lv)?, position);
    show_result(lv, anchor, Ok(()));
    if let Some(entry) = focus
        && let Some(button) = anchor
            .with(|state| {
                if entry < state.model.page.entries.len() {
                    let index = entry.saturating_sub(state.first);
                    state.rows.get(index).map(|row| row.button)
                } else {
                    None
                }
            })
            .flatten()
        && let Ok(button) = button.get(lv)
    {
        raw::focus(button);
    }
    Ok(())
}

/// Open `directory` at its first page.
fn open(lv: &Lvgl, anchor: Anchor, directory: &str) {
    let focus_list = is_row_focused(lv, anchor);
    let Some(result) = anchor.with(|state| state.model.navigate(state.vfs, directory)) else {
        return;
    };
    if result.is_ok() {
        reset_position(anchor);
        let _ = show_page(lv, anchor, focus_list.then_some(0));
    }
    if result.is_err() {
        show_result(lv, anchor, result);
    }
}

/// Select the first page position and clear the selection.
fn reset_position(anchor: Anchor) {
    anchor.with(|state| {
        state.first = 0;
        state.selected = None;
    });
}

/// The focus group of the browser, or null once the browser has released it.
fn modal_group(anchor: Anchor) -> *mut lvgl::lv_group_t {
    anchor
        .with(|state| state.modal.group())
        .unwrap_or(ptr::null_mut())
}

/// The focused object of the browser group. Reads LVGL only.
fn focused_object(anchor: Anchor) -> *mut lvgl::lv_obj_t {
    // SAFETY: the browser owns the group and the caller holds the graphics lock.
    unsafe { modal_focus::focused_control(modal_group(anchor)) }
}

fn is_row_focused(lv: &Lvgl, anchor: Anchor) -> bool {
    row_of(lv, anchor, focused_object(anchor)).is_some()
}

/// The pool index of the row whose button is `object`.
fn row_of(lv: &Lvgl, anchor: Anchor, object: *mut lvgl::lv_obj_t) -> Option<usize> {
    anchor
        .with(|state| {
            state.rows.iter().position(|row| {
                row.button
                    .get(lv)
                    .is_ok_and(|button| button.as_ptr() == object)
            })
        })
        .flatten()
}

/// Load the page that continues the current one forward or backward, keeping the entries in view
/// at the same place on the screen. Returns the shift of the page indexes.
fn slide(lv: &Lvgl, anchor: Anchor, forward: bool) -> Option<isize> {
    let outcome = anchor.with(|state| -> io_error::Result<Option<isize>> {
        let pool = state.rows.len();
        let count = state.model.page.entries.len();
        let offset = state.model.page.offset;
        if forward {
            if !state.model.page.more || count == 0 {
                return Ok(None);
            }
            let step = state.metrics.page_step(count, pool);
            state.model.page_after(state.vfs, step - 1)?;
        } else {
            if offset == 0 {
                return Ok(None);
            }
            let step = offset.min(state.metrics.page_step(PAGE_SIZE, pool));
            state
                .model
                .page_before(state.vfs, (PAGE_SIZE - step).min(count))?;
        }
        let shift = offset as isize - state.model.page.offset as isize;
        state.selected = state
            .selected
            .and_then(|selected| selected.checked_add_signed(shift))
            .filter(|selected| *selected < state.model.page.entries.len());
        Ok(Some(shift))
    })?;
    match outcome {
        Ok(shift) => shift,
        Err(error) => {
            show_result(lv, anchor, Err(error));
            None
        }
    }
}

/// Rebind the rows when the scroll position shows other entries.
fn on_scroll(lv: &Lvgl, anchor: Anchor) {
    let Some(list) = anchor.with(|state| state.parts.list) else {
        return;
    };
    let Ok(list) = list.get(lv) else {
        return;
    };
    let scroll = list.get_scroll_y();
    let changed = anchor.with(|state| {
        let first = state
            .metrics
            .first(scroll, state.model.page.entries.len(), state.rows.len());
        let changed = first != state.first;
        state.first = first;
        changed
    });
    if changed == Some(true) {
        bind(lv, anchor);
    }
}

/// Load the next or the previous page when a scroll ends at an end of the page.
fn on_scroll_end(lv: &Lvgl, anchor: Anchor) {
    let Some(list) = anchor.with(|state| state.parts.list) else {
        return;
    };
    let Ok(view) = list.get(lv) else {
        return;
    };
    let scroll = view.get_scroll_y();
    let height = view.get_content_height();
    let extra = cfg_select! { feature = "file_browser_grid" => paging_space(lv, anchor), _ => 0 };
    let Some(forward) = anchor
        .with(|state| {
            let total = state.metrics.height(state.model.page.entries.len()) + extra;
            if scroll + height >= total - 1 && state.model.page.more {
                Some(true)
            } else if scroll <= 0 && state.model.page.offset > 0 {
                Some(false)
            } else {
                None
            }
        })
        .flatten()
    else {
        return;
    };
    let Some(shift) = slide(lv, anchor, forward) else {
        return;
    };
    let Some(scroll) = anchor.with(|state| {
        let scroll = (scroll + state.metrics.shift(shift)).max(0);
        let count = state.model.page.entries.len();
        state.first = state.metrics.first(scroll, count, state.rows.len());
        scroll
    }) else {
        return;
    };
    bind(lv, anchor);
    if let Ok(view) = list.get(lv) {
        raw::scroll_to(view, scroll);
    }
}

/// Keep the focused row in view with a neighbour row on each side, and load the next or the
/// previous page when the focus reaches an end of the page.
fn focus_row(lv: &Lvgl, anchor: Anchor, index: usize) {
    let Some((list, mut entry, count)) = anchor
        .with(|state| {
            let entry = state.first.checked_add(index)?;
            let count = state.model.page.entries.len();
            (entry < count).then_some((state.parts.list, entry, count))
        })
        .flatten()
    else {
        return;
    };
    let Ok(list) = list.get(lv) else {
        return;
    };
    let mut scroll = list.get_scroll_y();
    let shift = if entry + 1 == count {
        slide(lv, anchor, true)
    } else if entry == 0 {
        slide(lv, anchor, false)
    } else {
        None
    };
    if let Some(shift) = shift {
        entry = entry.saturating_add_signed(shift);
        scroll += anchor
            .with(|state| state.metrics.shift(shift))
            .unwrap_or_default();
    }
    focus_entry(lv, anchor, entry, scroll);
}

/// Focus an entry after a page shift and keep it visible.
fn focus_entry(lv: &Lvgl, anchor: Anchor, entry: usize, scroll: i32) {
    let Some((list, count, pool)) = anchor.with(|state| {
        (
            state.parts.list,
            state.model.page.entries.len(),
            state.rows.len(),
        )
    }) else {
        return;
    };
    let Ok(list) = list.get(lv) else {
        return;
    };
    if entry >= count {
        return;
    }
    let height = list.get_content_height();
    let Some(scroll) = anchor.with(|state| {
        let scroll = state.metrics.scroll_to(entry, scroll, height, count, pool);
        state.first = state.metrics.first(scroll, count, pool);
        scroll
    }) else {
        return;
    };
    bind(lv, anchor);
    raw::scroll_to(list, scroll);
    if let Some(button) = anchor
        .with(|state| {
            let index = entry.checked_sub(state.first)?;
            state.rows.get(index).map(|row| row.button)
        })
        .flatten()
        && let Ok(button) = button.get(lv)
    {
        raw::focus(button);
    }
}

fn move_focus(lv: &Lvgl, anchor: Anchor, next: bool) {
    // A pointer press can focus the last bound row while the pointer guard keeps that row from
    // paging. Handle the first keypad or encoder step explicitly before LVGL moves focus to the
    // toolbar.
    if let Some(index) = row_of(lv, anchor, focused_object(anchor)) {
        let Some((entry, at_boundary, list)) = anchor.with(|state| {
            let entry = state.first + index;
            let at_boundary = if next {
                entry + 1 == state.model.page.entries.len() && state.model.page.more
            } else {
                entry == 0 && state.model.page.offset > 0
            };
            (entry, at_boundary, state.parts.list)
        }) else {
            return;
        };
        if at_boundary {
            let Ok(list) = list.get(lv) else {
                return;
            };
            let scroll = list.get_scroll_y();
            let Some(shift) = slide(lv, anchor, next) else {
                return;
            };
            let target = if next {
                (entry as isize + shift).checked_add(1)
            } else {
                (entry as isize + shift).checked_sub(1)
            }
            .and_then(|entry| usize::try_from(entry).ok());
            if let Some(target) = target {
                let shift = anchor
                    .with(|state| state.metrics.shift(shift))
                    .unwrap_or_default();
                focus_entry(lv, anchor, target, scroll + shift);
            }
            return;
        }
    }
    // LVGL sends the focus events of this step to the browser, which ignores them while busy.
    // SAFETY: the browser owns the group and the caller holds the graphics lock.
    let focused = unsafe { modal_focus::step_focus(modal_group(anchor), next) };
    if let Some(index) = row_of(lv, anchor, focused) {
        focus_row(lv, anchor, index);
    }
}

fn field_text(lv: &Lvgl, field: Handle<TextArea>) -> Option<String> {
    let mut buffer = vec![0u8; MAX_PATH + 1];
    let text = field.get(lv).ok()?.get_text_into(&mut buffer).ok()??;
    text.to_str().ok().map(String::from)
}

fn show_keyboard(lv: &Lvgl, anchor: Anchor, field: Handle<TextArea>) {
    if let Some(keyboard) = anchor.with(|state| state.parts.keyboard).flatten()
        && let Ok(keyboard) = keyboard.get(lv)
        && let Ok(field) = field.get(lv)
    {
        raw::attach(keyboard, Some(field));
        raw::set_hidden(keyboard, false);
    }
}

/// Hide the browser keyboard; returns whether it was visible.
fn hide_keyboard(lv: &Lvgl, anchor: Anchor) -> bool {
    if let Some(keyboard) = anchor.with(|state| state.parts.keyboard).flatten()
        && let Ok(keyboard) = keyboard.get(lv)
        && !raw::is_hidden(keyboard)
    {
        raw::set_hidden(keyboard, true);
        return true;
    }
    false
}

fn start_new_folder(lv: &Lvgl, anchor: Anchor) {
    let Some(path) = anchor.with(|state| {
        state.input = Input::NewFolder;
        state.parts.path
    }) else {
        return;
    };
    enter_name(lv, anchor, path, c"", t!(c"file_browser.folder_name"));
}

fn enter_name(
    lv: &Lvgl,
    anchor: Anchor,
    path: Handle<TextArea>,
    initial: &CStr,
    placeholder: &CStr,
) {
    if let Ok(view) = path.get(lv) {
        raw::set_text(view, initial);
        view.set_placeholder_text(Some(placeholder));
        raw::set_hidden(view, false);
        raw::focus(view);
    }
    if raw::pointer_active() {
        show_keyboard(lv, anchor, path);
    }
}

fn stop_name_input(lv: &Lvgl, anchor: Anchor) {
    let Some((path, directory, compact_save)) = anchor.with(|state| {
        state.input = Input::Path;
        (
            state.parts.path,
            c_string(&state.model.directory),
            state.metrics.compact && state.model.mode == FileBrowserMode::SaveFile,
        )
    }) else {
        return;
    };
    hide_keyboard(lv, anchor);
    if let Ok(path) = path.get(lv) {
        path.set_placeholder_text(None);
        raw::set_text(path, &directory);
        raw::set_hidden(path, compact_save);
    }
}

/// Confirm the selection of a picker; enter a directory when the path names one.
fn confirm(lv: &Lvgl, anchor: Anchor) {
    let Some((mode, name, path)) =
        anchor.with(|state| (state.model.mode, state.parts.name, state.parts.path))
    else {
        return;
    };
    let name = name
        .and_then(|name| field_text(lv, name))
        .filter(|name| !name.is_empty());
    let path = match (mode, name) {
        (FileBrowserMode::SaveFile, Some(name)) => anchor
            .with(|state| model::join(&state.model.directory, &name))
            .unwrap_or_default(),
        _ => field_text(lv, path).unwrap_or_default(),
    };
    activate_path(lv, anchor, &path);
}

fn activate_path(lv: &Lvgl, anchor: Anchor, path: &str) {
    let Some(browse) = anchor.with(|state| state.model.mode == FileBrowserMode::Browse) else {
        return;
    };
    if browse {
        open(lv, anchor, path);
        return;
    }
    let Some(result) = anchor.with(|state| state.model.activate(state.vfs, path)) else {
        return;
    };
    match result {
        Ok(true) => {
            reset_position(anchor);
            let _ = show_page(lv, anchor, None);
        }
        Ok(false) => {
            // The question needs exclusive access: open it after this dispatch.
            if let Some((true, root)) =
                anchor.with(|state| (state.model.replace.is_some(), state.parts.root))
            {
                raw::wait_release(lv);
                let _ = lv.post(ask_replace, root);
            }
        }
        Err(error) => show_result(lv, anchor, Err(error)),
    }
}

/// What a click on a pool row acts on, read in one borrow of the state.
enum Target {
    Failed(io_error::Kind),
    Directory(String),
    File {
        path: String,
        name: CString,
        again: bool,
        mode: FileBrowserMode,
        fields: (Option<Handle<TextArea>>, Handle<TextArea>),
    },
}

/// Open a directory row, or select a file row. A keypad, an encoder or a second click on the
/// selected file confirms the selection of a picker.
fn activate_row(lv: &Lvgl, anchor: Anchor, index: usize, pointer: bool) {
    let Some(target) = anchor
        .with(|state| {
            let entry_index = state.first + index;
            let entry = state.model.page.entries.get(entry_index)?;
            // A path longer than the limit must not reach the fields: it would name another entry
            // once LVGL truncates it.
            let path = match model::normalize(&model::join(&state.model.directory, &entry.name)) {
                Ok(path) => path,
                Err(error) => return Some(Target::Failed(error)),
            };
            if entry.kind == file_system::Kind::Directory {
                return Some(Target::Directory(path));
            }
            let again = state.selected == Some(entry_index);
            let name = c_string(&entry.name);
            state.selected = Some(entry_index);
            Some(Target::File {
                path,
                name,
                again,
                mode: state.model.mode,
                fields: (state.parts.name, state.parts.path),
            })
        })
        .flatten()
    else {
        return;
    };
    let (path, name, again, mode, fields) = match target {
        Target::Failed(error) => {
            show_result(lv, anchor, Err(error));
            return;
        }
        Target::Directory(path) => {
            open(lv, anchor, &path);
            return;
        }
        Target::File {
            path,
            name,
            again,
            mode,
            fields,
        } => (path, name, again, mode, fields),
    };
    bind(lv, anchor);
    match mode {
        FileBrowserMode::SaveFile => {
            if let Some(field) = fields.0.and_then(|name| name.get(lv).ok()) {
                raw::set_text(field, &name);
            }
            if !pointer || again {
                confirm(lv, anchor);
            }
        }
        FileBrowserMode::OpenFile => {
            if let Ok(field) = fields.1.get(lv) {
                raw::set_text(field, &c_string(&path));
            }
            if !pointer || again {
                activate_path(lv, anchor, &path);
            }
        }
        FileBrowserMode::Browse => {
            if let Ok(field) = fields.1.get(lv) {
                raw::set_text(field, &c_string(&path));
            }
            #[cfg(feature = "file_browser_actions")]
            report(lv, anchor, BrowseAction::Open(path));
        }
        FileBrowserMode::Directory => {}
    }
}

fn go_home(lv: &Lvgl, anchor: Anchor) {
    let Some(home) = anchor.with(|state| state.home.clone()).flatten() else {
        return;
    };
    open(lv, anchor, &home);
}

fn refresh(lv: &Lvgl, anchor: Anchor) {
    let Some((result, selected)) = anchor.with(|state| {
        let selected_name = state
            .selected
            .and_then(|index| state.model.page.entries.get(index))
            .map(|entry| entry.name.clone());
        let result = state.model.reload(state.vfs);
        if result.is_ok() {
            // Keep the visible rows when the page still has enough entries below them.
            state.first = state.metrics.first(
                state.metrics.position(state.first),
                state.model.page.entries.len(),
                state.rows.len(),
            );
            state.selected = selected_name.and_then(|name| {
                state
                    .model
                    .page
                    .entries
                    .iter()
                    .position(|entry| entry.name == name)
            });
        }
        (result, state.selected)
    }) else {
        return;
    };
    if result.is_ok() {
        let _ = show_page(lv, anchor, selected);
    }
    if result.is_err() {
        show_result(lv, anchor, result);
    }
}

fn go_up(lv: &Lvgl, anchor: Anchor) {
    let Some(parent) = anchor.with(|state| String::from(model::parent(&state.model.directory)))
    else {
        return;
    };
    open(lv, anchor, &parent);
}

/// Escape leaves the folder name entry, closes the keyboard, goes up one directory, and at the
/// root cancels a picker.
fn escape(lv: &Lvgl, anchor: Anchor) {
    #[cfg(feature = "file_browser_actions")]
    if naming(anchor) {
        finish_name(lv, anchor, None);
        return;
    }
    let Some(new_folder) = anchor.with(|state| state.input == Input::NewFolder) else {
        return;
    };
    if new_folder {
        stop_name_input(lv, anchor);
        return;
    }
    if hide_keyboard(lv, anchor) {
        return;
    }
    let Some((at_root, mode)) =
        anchor.with(|state| (state.model.directory == "/", state.model.mode))
    else {
        return;
    };
    if !at_root {
        go_up(lv, anchor);
    } else if mode != FileBrowserMode::Browse {
        anchor.with(|state| state.model.cancel());
    }
}

fn on_key(lv: &Lvgl, anchor: Anchor, identifier: u32, key: u32) {
    let row = identifier
        .checked_sub(part::ROW)
        .map(|index| index as usize);
    let field = matches!(identifier, part::PATH | part::NAME);
    // A row key must not leave the directory while the user types a new name.
    #[cfg(feature = "file_browser_actions")]
    if row.is_some()
        && naming(anchor)
        && matches!(
            key,
            lvgl::lv_key_t_LV_KEY_LEFT
                | lvgl::lv_key_t_LV_KEY_RIGHT
                | lvgl::lv_key_t_LV_KEY_BACKSPACE
        )
    {
        return;
    }
    match key {
        lvgl::lv_key_t_LV_KEY_ESC => escape(lv, anchor),
        lvgl::lv_key_t_LV_KEY_UP => move_focus(lv, anchor, false),
        lvgl::lv_key_t_LV_KEY_DOWN => move_focus(lv, anchor, true),
        lvgl::lv_key_t_LV_KEY_LEFT | lvgl::lv_key_t_LV_KEY_BACKSPACE if row.is_some() => {
            go_up(lv, anchor)
        }
        lvgl::lv_key_t_LV_KEY_RIGHT if row.is_some() => {
            let index = row.unwrap_or_default();
            let directory = anchor
                .with(|state| {
                    state
                        .model
                        .page
                        .entries
                        .get(state.first + index)
                        .is_some_and(|entry| entry.kind == file_system::Kind::Directory)
                })
                .unwrap_or(false);
            if directory {
                activate_row(lv, anchor, index, false);
            }
        }
        lvgl::lv_key_t_LV_KEY_LEFT if !field => move_focus(lv, anchor, false),
        lvgl::lv_key_t_LV_KEY_RIGHT if !field => move_focus(lv, anchor, true),
        _ => {}
    }
}

fn on_click(lv: &Lvgl, anchor: Anchor, identifier: u32) {
    match identifier {
        part::UP => go_up(lv, anchor),
        part::HOME => go_home(lv, anchor),
        part::REFRESH => refresh(lv, anchor),
        #[cfg(feature = "file_browser_grid")]
        part::TOGGLE_VIEW => {
            if let Some(root) = anchor.with(|state| state.parts.root) {
                let _ = lv.post(toggle_view, root);
            }
        }
        part::NEW_FOLDER => start_new_folder(lv, anchor),
        part::SORT => {
            let Some(result) = anchor.with(|state| {
                let sort = match state.model.sort {
                    Sort::Name => Sort::Size,
                    Sort::Size => Sort::Modification,
                    Sort::Modification => Sort::Name,
                };
                let result = state.model.set_sort(state.vfs, sort);
                state.first = 0;
                state.selected = None;
                result
            }) else {
                return;
            };
            let _ = show_page(lv, anchor, None);
            if result.is_err() {
                show_result(lv, anchor, result);
            }
        }
        part::CANCEL => {
            anchor.with(|state| state.model.cancel());
        }
        part::CONFIRM => confirm(lv, anchor),
        part::PATH if raw::pointer_active() => {
            if let Some(path) = anchor.with(|state| state.parts.path) {
                show_keyboard(lv, anchor, path);
            }
        }
        part::NAME if raw::pointer_active() => {
            if let Some(name) = anchor.with(|state| state.parts.name).flatten() {
                show_keyboard(lv, anchor, name);
            }
        }
        identifier if identifier >= part::ROW => {
            let pointer = raw::pointer_active();
            activate_row(lv, anchor, (identifier - part::ROW) as usize, pointer);
        }
        _ => {}
    }
}

fn on_ready(lv: &Lvgl, anchor: Anchor, identifier: u32) {
    hide_keyboard(lv, anchor);
    let Some((input, path)) = anchor.with(|state| (state.input, state.parts.path)) else {
        return;
    };
    match (identifier, input) {
        (part::PATH, Input::NewFolder) => {
            let name = field_text(lv, path).unwrap_or_default();
            let Some(result) = anchor.with(|state| state.model.new_folder(state.vfs, &name)) else {
                return;
            };
            if result.is_ok() {
                stop_name_input(lv, anchor);
                reset_position(anchor);
                let _ = show_page(lv, anchor, None);
            } else {
                show_result(lv, anchor, result);
            }
        }
        #[cfg(feature = "file_browser_actions")]
        (part::PATH, Input::Name) => finish_name(lv, anchor, field_text(lv, path)),
        (part::PATH, Input::Path) => {
            let path = field_text(lv, path).unwrap_or_default();
            activate_path(lv, anchor, &path);
        }
        (part::NAME, _) => confirm(lv, anchor),
        _ => {}
    }
}

/// Release the focus group of the browser, if it still has its state.
fn release_modal(anchor: Anchor) {
    // Releasing the modal calls LVGL: the modal leaves the state first and the state keeps the
    // released value, which owns nothing. Dropping the modal releases it.
    drop(anchor.with(|state| mem::take(&mut state.modal)));
}

/// Release the focus group and hide the browser after a selection or a cancellation.
fn finish(lv: &Lvgl, anchor: Anchor) {
    release_modal(anchor);
    hide_keyboard(lv, anchor);
    if let Some(root) = anchor.with(|state| state.parts.root)
        && let Ok(root) = root.get(lv)
    {
        raw::set_hidden(root, true);
    }
}

/// Whether the user types a new name for an entry.
#[cfg(feature = "file_browser_actions")]
fn naming(anchor: Anchor) -> bool {
    anchor.with(|state| state.input == Input::Name) == Some(true)
}

#[cfg(not(feature = "file_browser_actions"))]
fn naming(_: Anchor) -> bool {
    false
}

/// Send `READY` to the parent after this dispatch, so that a parent handler may change or
/// delete the browser.
#[cfg(feature = "file_browser_actions")]
fn notify_parent(lv: &Lvgl, anchor: Anchor) {
    if let Some(root) = anchor.with(|state| state.parts.root) {
        // A full queue loses the signal. The action stays, and the next row action sends it again.
        let _ = lv.post(send_ready, root);
    }
}

#[cfg(feature = "file_browser_actions")]
fn send_ready(lv: &mut Lvgl, root: Handle<Obj>) {
    if let Ok(root) = root.get(lv)
        && let Some(parent) = root.parent()
    {
        // SAFETY: the parent is live and the drain holds the graphics lock.
        unsafe {
            lvgl::lv_obj_send_event(
                parent.as_ptr(),
                lvgl::lv_event_code_t_LV_EVENT_READY,
                ptr::null_mut(),
            );
        }
    }
}

/// Store a row action for the client and send `READY`. A pending action stays, and `READY` goes
/// out again. A browser without actions, or with a name field, reports nothing.
#[cfg(feature = "file_browser_actions")]
fn report(lv: &Lvgl, anchor: Anchor, action: BrowseAction) {
    if anchor.with(|state| {
        let enabled = state.actions_enabled && state.input == Input::Path;
        if enabled && state.action.is_none() {
            state.action = Some(action);
        }
        enabled
    }) == Some(true)
    {
        notify_parent(lv, anchor);
    }
}

#[cfg(feature = "file_browser_actions")]
fn finish_name(lv: &Lvgl, anchor: Anchor, name: Option<String>) {
    stop_name_input(lv, anchor);
    if let Some(bar) = anchor.with(|state| {
        state.action = Some(BrowseAction::Name(name));
        state.parts.bar
    }) && let Ok(bar) = bar.get(lv)
    {
        raw::set_hidden(bar, true);
    }
    notify_parent(lv, anchor);
}

#[cfg(feature = "file_browser_actions")]
fn dispatch_action(lv: &Lvgl, anchor: Anchor, code: EventCode, identifier: u32) -> bool {
    if naming(anchor) && code == EventCode::CLICKED {
        match identifier {
            part::CANCEL => finish_name(lv, anchor, None),
            part::CONFIRM => on_ready(lv, anchor, part::PATH),
            part::PATH => on_click(lv, anchor, identifier),
            _ => {}
        }
        return true;
    }
    let Some(row) = identifier.checked_sub(part::ROW) else {
        return false;
    };
    if anchor.with(|state| state.actions_enabled && state.model.mode == FileBrowserMode::Browse)
        != Some(true)
    {
        return false;
    }
    match code {
        EventCode::LONG_PRESSED => {
            let path = anchor.with(|state| {
                let entry = state.model.page.entries.get(state.first + row as usize)?;
                model::normalize(&model::join(&state.model.directory, &entry.name)).ok()
            });
            if let Some(path) = path.flatten() {
                report(lv, anchor, BrowseAction::Entry(path));
            }
            true
        }
        EventCode::SHORT_CLICKED => {
            if !naming(anchor) {
                on_click(lv, anchor, identifier);
            }
            true
        }
        // LVGL sends CLICKED after a long press too, but SHORT_CLICKED only without a long press
        // or a scroll.
        EventCode::CLICKED => true,
        _ => false,
    }
}

/// The handler of every browser part.
fn dispatch(event: &Event<'_>, identifier: u32) {
    let lv = event.lv();
    let code = event.code();
    #[cfg(feature = "file_browser_actions")]
    let action_event = matches!(code, EventCode::SHORT_CLICKED | EventCode::LONG_PRESSED)
        && identifier >= part::ROW;
    #[cfg(not(feature = "file_browser_actions"))]
    let action_event = false;
    if !action_event
        && !matches!(
            code,
            EventCode::CLICKED
                | EventCode::KEY
                | EventCode::FOCUSED
                | EventCode::READY
                | EventCode::CANCEL
                | EventCode::SCROLL
                | EventCode::SCROLL_END
        )
    {
        return;
    }
    // Handle each event at its target only. Stop key events there: LVGL would also scroll the
    // list with the arrow keys.
    let (Some(target), Some(current)) = (event.target(), event.current_target()) else {
        return;
    };
    if target.as_ptr() != current.as_ptr() {
        return;
    }
    if code == EventCode::KEY {
        event.stop_bubbling();
    }
    let mut object = Some(current);
    let browser = loop {
        match object {
            Some(current) => match raw::browser(current) {
                Some(browser) => break browser,
                None => object = current.parent(),
            },
            None => return,
        }
    };
    // The busy flag comes first. A handler that finds it set returns here: it has read one `Cell`
    // through a pointer to that field and has made no reference to the state or to the browser.
    let anchor = Anchor(browser);
    let Some(_busy) = anchor.enter() else {
        return;
    };
    // The state is absent while `destruct` drops it.
    if anchor.with(|state| state.model.status) != Some(FileBrowserStatus::Pending) {
        return;
    }
    #[cfg(feature = "file_browser_actions")]
    if dispatch_action(lv, anchor, code, identifier) {
        return;
    }
    let row = identifier
        .checked_sub(part::ROW)
        .map(|index| index as usize);
    match code {
        EventCode::SCROLL if identifier == part::LIST => on_scroll(lv, anchor),
        EventCode::SCROLL_END if identifier == part::LIST => on_scroll_end(lv, anchor),
        // The pointer focuses an item on press. Keep it bound to the
        // same entry until LVGL sends the click on release.
        EventCode::FOCUSED if row.is_some() && !raw::pointer_active() => {
            focus_row(lv, anchor, row.unwrap_or_default());
        }
        EventCode::KEY => {
            if let Some(key) = event.key() {
                on_key(lv, anchor, identifier, key);
            }
        }
        EventCode::CLICKED => on_click(lv, anchor, identifier),
        EventCode::READY if matches!(identifier, part::PATH | part::NAME) => {
            on_ready(lv, anchor, identifier)
        }
        EventCode::READY | EventCode::CANCEL if identifier == part::KEYBOARD => {
            hide_keyboard(lv, anchor);
        }
        _ => {}
    }
    finish_when_done(lv, anchor);
}

/// Close the browser once it has a selection or a cancellation.
fn finish_when_done(lv: &Lvgl, anchor: Anchor) {
    if anchor.with(|state| state.model.status) != Some(FileBrowserStatus::Pending) {
        finish(lv, anchor);
        #[cfg(feature = "file_browser_actions")]
        if anchor.with(|state| state.actions_enabled) == Some(true) {
            notify_parent(lv, anchor);
        }
    }
}

impl FileBrowser {
    /// Create a browser under `parent`; deleting its LVGL parent also drops all Rust state.
    ///
    /// `home` is the directory that the Home control opens. Without it, the toolbar has no Home
    /// control. A `home` that is not an absolute path, is longer than 1023 bytes or contains a NUL
    /// byte gives `InvalidParameter`. The browser checks that the directory exists only when the
    /// user selects Home.
    ///
    /// # Safety
    /// `parent` must be a live LVGL object and `lv` the access of the graphics lock holder.
    pub unsafe fn new(
        lv: &mut Lvgl,
        parent: *mut lvgl::lv_obj_t,
        vfs: &'static VirtualFileSystem,
        caller: TaskIdentifier,
        mode: FileBrowserMode,
        initial: &str,
        home: Option<&str>,
    ) -> Result<NonNull<Self>> {
        let initial = model::normalize(initial).map_err(|_| Error::InvalidParameter)?;
        let home = home
            .map(model::normalize)
            .transpose()
            .map_err(|_| Error::InvalidParameter)?;
        // SAFETY: the caller holds the graphics lock and LVGL input devices are live.
        let modal = unsafe { ModalFocus::capture()? };
        // SAFETY: `parent` is live and the graphics lock is held (caller contract).
        let browser = unsafe { Self::create_root(parent)? };
        let anchor = Anchor(browser);
        // The browser is new, so it is not busy. While it is, the events of its own parts are
        // ignored.
        let busy = anchor.enter();
        let result = (|| {
            let root = unsafe { Obj::from_raw(lv, browser.cast()) }.handle()?;
            anchor.set_root(root);
            let private_keyboard =
                // SAFETY: the browser has just been created on a live display.
                !unsafe { crate::on_screen_keyboard::enabled_for(browser.as_ptr().cast()) };
            let parts = build(lv, root, private_keyboard, home.is_some())?;
            // Keys sent to the root, such as Escape, act as on any part.
            root.get(lv)?
                .on_with(EventCode::KEY, part::ROOT, dispatch)?;
            let parent = root.get(lv)?.parent().ok_or(Error::InvalidReference)?;
            add_parent_handler(parent, root)?;
            anchor.install(Box::new(State {
                modal,
                question: None,
                vfs,
                model: Model::new(caller, mode),
                parts,
                rows: Vec::new(),
                metrics: Metrics::new(0, 0, 0, 0),
                #[cfg(feature = "file_browser_grid")]
                grid: false,
                size: (0, 0),
                first: 0,
                selected: None,
                input: Input::Path,
                #[cfg(feature = "file_browser_actions")]
                actions_enabled: false,
                #[cfg(feature = "file_browser_actions")]
                action: None,
                home,
            }));
            Ok::<_, Error>(())
        })();
        drop(busy);
        if let Err(error) = result {
            // SAFETY: the root is live; deleting it drops the parts and the state.
            unsafe { lvgl::lv_obj_delete(browser.as_ptr().cast()) };
            return Err(error);
        }
        // SAFETY: the browser is live and every field of it is interior mutable.
        if let Err(error) = unsafe { browser.as_ref().reset(lv, mode, &initial) } {
            unsafe { lvgl::lv_obj_delete(browser.as_ptr().cast()) };
            return Err(error);
        }
        Ok(browser)
    }

    /// Create the root object of the browser class: an overlay above the content of `parent`,
    /// outside its layout. `apply_layout` gives it the size of `parent`.
    ///
    /// # Safety
    /// `parent` must be a live LVGL object and the graphics lock must be held.
    unsafe fn create_root(parent: *mut lvgl::lv_obj_t) -> Result<NonNull<Self>> {
        // SAFETY: the caller guarantees a live parent and holds the graphics lock.
        unsafe {
            let object = lvgl::lv_obj_class_create_obj(get_file_browser_class(), parent);
            let browser = NonNull::new(object.cast::<Self>()).ok_or(Error::FailedToCreateObject)?;
            lvgl::lv_obj_class_init_obj(object);
            // Floating: outside the layout and the scroll area of `parent`, which the browser
            // covers up to its border.
            lvgl::lv_obj_add_flag(object, lvgl::lv_obj_flag_t_LV_OBJ_FLAG_FLOATING);
            lvgl::lv_obj_remove_flag(
                object,
                lvgl::lv_obj_flag_t_LV_OBJ_FLAG_EVENT_BUBBLE
                    | lvgl::lv_obj_flag_t_LV_OBJ_FLAG_SCROLLABLE,
            );
            lvgl::lv_obj_move_foreground(object);
            crate::theme::set_surface(object, crate::theme::Surface::Background);
            lvgl::lv_obj_set_style_bg_opa(object, lvgl::LV_OPA_COVER as _, 0);
            lvgl::lv_obj_set_style_radius(object, 0, 0);
            lvgl::lv_obj_set_style_border_width(object, 0, 0);
            lvgl::lv_obj_set_flex_flow(object, lvgl::lv_flex_flow_t_LV_FLEX_FLOW_COLUMN);
            Ok(browser)
        }
    }

    /// Reuse this browser and its guest handle for another selection session.
    /// Clears the previous result while preserving the original VFS and caller.
    ///
    /// The receiver is a shared reference on purpose: LVGL events that this call sends reach the
    /// browser through the object pointer, and a unique reference would forbid that. See
    /// "Aliasing" in the module documentation.
    ///
    /// # Safety
    /// Hold the graphics lock. Use a shared reference from the live LVGL object pointer. Keep
    /// mutable references to the browser out of this call.
    pub unsafe fn reset(&self, lv: &mut Lvgl, mode: FileBrowserMode, initial: &str) -> Result<()> {
        let initial = model::normalize(initial).map_err(|_| Error::InvalidParameter)?;
        let anchor = Anchor(NonNull::from(self));
        let Some(_busy) = anchor.enter() else {
            return Ok(());
        };
        // A question belongs to the session that ends here.
        close_question(lv, anchor);
        if anchor
            .with(|state| state.modal.group().is_null())
            .ok_or(Error::InvalidReference)?
        {
            // SAFETY: reset runs under the graphics lock and the input devices are live.
            let modal = unsafe { ModalFocus::capture()? };
            // The replaced value owns nothing: it is dropped after the borrow ends.
            let released = anchor.with(|state| mem::replace(&mut state.modal, modal));
            drop(released);
        }
        let (name, navigation) = anchor
            .with(|state| {
                let caller = state.model.caller;
                state.model = Model::new(caller, mode);
                state.input = Input::Path;
                #[cfg(feature = "file_browser_actions")]
                {
                    state.action = None;
                }
                #[cfg(feature = "file_browser_grid")]
                {
                    state.grid = LAST_GRID_VIEW.load(Ordering::Relaxed);
                }
                state.first = 0;
                state.selected = None;
                let directory = match state.vfs.kind(caller, &initial) {
                    Ok(file_system::Kind::Directory) => initial.as_str(),
                    _ => model::parent(&initial),
                };
                let navigation = state.model.navigate(state.vfs, directory);
                (state.parts.name, navigation)
            })
            .ok_or(Error::InvalidReference)?;
        if let Some(name) = name
            && let Ok(field) = name.get(lv)
        {
            raw::set_text(field, c"");
        }
        // Activating the modal calls LVGL: the modal leaves the state for the call.
        if let Some(modal) = anchor.with(|state| mem::take(&mut state.modal)) {
            // SAFETY: the graphics lock is held during reset.
            unsafe { modal.activate() };
            let placeholder = anchor.with(|state| mem::replace(&mut state.modal, modal));
            drop(placeholder);
        }
        hide_keyboard(lv, anchor);
        let root = anchor
            .with(|state| state.parts.root)
            .ok_or(Error::InvalidReference)?;
        let mut edit = root.get_mut(lv)?;
        edit.set_hidden(false);
        // SAFETY: the root is live under the graphics lock.
        unsafe { lvgl::lv_obj_move_foreground(anchor.0.as_ptr().cast()) };
        apply_layout(lv, anchor)?;
        if let Some(path) = anchor.with(|state| state.parts.path)
            && let Ok(path) = path.get(lv)
        {
            raw::set_text(path, &c_string(&initial));
        }
        show_result(lv, anchor, navigation);
        Ok(())
    }

    /// The state, for the accessors below.
    ///
    /// The returned reference is valid until the next call that changes the browser: `reset`,
    /// `set_sort`, `new_folder`, an event or the deletion of the root. Callers copy what they
    /// need at once.
    fn state(&self) -> Option<&State> {
        // SAFETY: a shared read of the slot. The state is borrowed mutably only inside
        // `Anchor::with`, which runs no caller code, so no mutable borrow is live here.
        unsafe { (*self.state.get()).as_deref() }
    }

    pub fn status(&self) -> FileBrowserStatus {
        self.state()
            .map_or(FileBrowserStatus::Pending, |state| state.model.status)
    }

    /// The selected path.
    ///
    /// # Safety
    /// Hold the graphics lock during this call and while using the result. Stop using the
    /// result before a browser mutation, deletion or an LVGL call that can send events.
    pub unsafe fn selected_path(&self) -> Option<&str> {
        self.state()?.model.selected.as_deref()
    }

    /// The directory that the browser shows.
    ///
    /// # Safety
    /// The requirements of [`Self::selected_path`] apply.
    pub unsafe fn directory(&self) -> Option<&str> {
        Some(self.state()?.model.directory.as_str())
    }

    /// The number of pool items, including the extra row used while scrolling.
    pub fn row_count(&self) -> usize {
        self.state().map_or(0, |state| state.rows.len())
    }

    /// Change the sort order and show the first page in the new order.
    ///
    /// # Safety
    /// The requirements of [`Self::reset`] apply.
    pub unsafe fn set_sort(&self, lv: &mut Lvgl, sort: Sort) -> Result<()> {
        let anchor = Anchor(NonNull::from(self));
        let Some(_busy) = anchor.enter() else {
            return Ok(());
        };
        let result = anchor
            .with(|state| {
                let result = state.model.set_sort(state.vfs, sort);
                state.first = 0;
                state.selected = None;
                result
            })
            .ok_or(Error::InvalidReference)?;
        show_page(lv, anchor, None)?;
        if result.is_err() {
            show_result(lv, anchor, result);
        }
        Ok(())
    }

    /// Create a directory in the current location and show the page again.
    ///
    /// # Safety
    /// The requirements of [`Self::reset`] apply.
    pub unsafe fn new_folder(&self, lv: &mut Lvgl, name: &str) -> Result<()> {
        let anchor = Anchor(NonNull::from(self));
        let Some(_busy) = anchor.enter() else {
            return Ok(());
        };
        let result = anchor
            .with(|state| {
                let result = state.model.new_folder(state.vfs, name);
                state.first = 0;
                state.selected = None;
                result
            })
            .ok_or(Error::InvalidReference)?;
        show_page(lv, anchor, None)?;
        if result.is_err() {
            show_result(lv, anchor, result);
        }
        Ok(())
    }

    /// Enable row actions in Browse mode: a long press on a row, and a short click or the select
    /// key on a file. The parent receives `READY` after an action, a name or a picker result is
    /// ready. It can receive a `READY` when [`take_action`](Self::take_action) returns `None`. The
    /// parent must ignore it.
    #[cfg(feature = "file_browser_actions")]
    pub fn enable_actions(&self, _lv: &Lvgl) {
        Anchor(NonNull::from(self)).with(|state| state.actions_enabled = true);
    }

    /// Take one pending action under the graphics lock.
    #[cfg(feature = "file_browser_actions")]
    pub fn take_action(&self, _lv: &Lvgl) -> Option<BrowseAction> {
        Anchor(NonNull::from(self))
            .with(|state| state.action.take())
            .flatten()
    }

    /// Read a name with the browser's text field and keyboard. Call this
    /// after enabling actions in Browse mode. It drops a pending action, which
    /// is not the answer to this request.
    #[cfg(feature = "file_browser_actions")]
    pub fn request_name(&self, lv: &Lvgl, initial: &CStr, placeholder: &CStr) -> Result<()> {
        let anchor = Anchor(NonNull::from(self));
        let _busy = anchor.enter().ok_or(Error::InvalidReference)?;
        let (path, bar) = anchor
            .with(|state| {
                if !state.actions_enabled || state.model.mode != FileBrowserMode::Browse {
                    return Err(Error::InvalidParameter);
                }
                state.input = Input::Name;
                state.action = None;
                Ok((state.parts.path, state.parts.bar))
            })
            .ok_or(Error::InvalidReference)??;
        raw::set_hidden(bar.get(lv)?, false);
        enter_name(lv, anchor, path, initial, placeholder);
        Ok(())
    }

    /// Reload the current directory after the caller changes it.
    #[cfg(feature = "file_browser_actions")]
    pub fn refresh(&self, lv: &Lvgl) {
        let anchor = Anchor(NonNull::from(self));
        if let Some(_busy) = anchor.enter() {
            refresh(lv, anchor);
        }
    }

    pub fn as_object_mutable(&mut self) -> &mut lvgl::lv_obj_t {
        self.object.get_mut()
    }
}

impl Component for FileBrowser {
    type Root = Obj;

    fn root(&self) -> Handle<Self::Root> {
        self.root
            .get()
            .expect("FileBrowser root handle is initialized")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_use_decimal_prefixes() {
        assert_eq!(size_text(220), "220 B");
        assert_eq!(size_text(1_240), "1.24 kB");
        assert_eq!(size_text(48_000), "48 kB");
        assert_eq!(size_text(3_500_000), "3.50 MB");
    }

    #[test]
    fn dates_use_the_iso_format() {
        assert_eq!(date_text(file_system::Time::new(0)), "");
        assert_eq!(
            date_text(file_system::Time::new(1_700_000_000)),
            "2023-11-14"
        );
    }
}
