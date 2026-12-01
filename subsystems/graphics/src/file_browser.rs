//! Shared file browser: the open file, save file and choose folder pickers, and the file explorer.
//!
//! One model (`model::Model`) holds the directory cursor, the loaded page, the sort order and
//! the result. A virtual list or optional grid shows the page with a pool sized for the visible
//! rows plus one, so RAM does not grow with the directory size. The view loads the next or the
//! previous page when it scrolls to an end of the page, or when
//! the focus moves past one.
//!
//! The parts are built through the `lvgl_rust` safe layer and kept as typed handles: a deleted
//! part reports [`lvgl_rust::Error::Dead`] instead of a dangling pointer. The root object has its
//! own LVGL class, which the safe layer cannot type yet, and the event handlers get shared access
//! only: the calls that need more are in the private `raw` module, each with its safety reason.
//!
//! All VFS calls use the captured caller, never the graphics task.
mod layout;
mod model;

use crate::{Error, Result, fonts, lvgl, symbol};
use alloc::{boxed::Box, ffi::CString, format, string::String, vec, vec::Vec};
use core::{
    cell::Cell,
    ffi::{CStr, c_void},
    ptr,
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

const MAX_INPUTS: usize = 8;

/// A private focus group for the keypad and encoder devices while the browser is open.
struct ModalFocus {
    group: *mut lvgl::lv_group_t,
    inputs: [(*mut lvgl::lv_indev_t, *mut lvgl::lv_group_t); MAX_INPUTS],
    count: usize,
}
impl ModalFocus {
    // SAFETY: the graphics lock is held by every caller and LVGL returns live input objects.
    unsafe fn capture() -> Result<Self> {
        unsafe {
            let mut modal = Self {
                group: ptr::null_mut(),
                inputs: [(ptr::null_mut(), ptr::null_mut()); MAX_INPUTS],
                count: 0,
            };
            let mut input = lvgl::lv_indev_get_next(ptr::null_mut());
            while !input.is_null() {
                if matches!(
                    lvgl::lv_indev_get_type(input),
                    lvgl::lv_indev_type_t_LV_INDEV_TYPE_KEYPAD
                        | lvgl::lv_indev_type_t_LV_INDEV_TYPE_ENCODER
                ) {
                    if modal.count == MAX_INPUTS {
                        return Err(Error::NotAvailable);
                    }
                    modal.inputs[modal.count] = (input, lvgl::lv_indev_get_group(input));
                    modal.count += 1;
                }
                input = lvgl::lv_indev_get_next(input);
            }
            modal.group = lvgl::lv_group_create();
            if modal.group.is_null() {
                return Err(Error::OutOfMemory);
            }
            Ok(modal)
        }
    }
    // SAFETY: the captured input devices and group remain live until release.
    unsafe fn activate(&self) {
        for (input, _) in &self.inputs[..self.count] {
            unsafe {
                lvgl::lv_indev_set_group(*input, self.group);
            }
        }
    }
    /// Put `controls` in the group, in this focus order.
    fn set(&self, controls: &[&Obj]) {
        if self.group.is_null() {
            return;
        }
        // SAFETY: the group belongs to this browser and the views prove that the graphics lock is
        // held. Adding the first object focuses it; the browser ignores that event while busy.
        unsafe {
            lvgl::lv_group_remove_all_objs(self.group);
            for control in controls {
                lvgl::lv_group_add_obj(self.group, control.as_ptr());
            }
        }
    }
    /// Move the focus to the next or the previous control and return the focused object.
    fn step(&self, next: bool) -> *mut lvgl::lv_obj_t {
        if self.group.is_null() {
            return ptr::null_mut();
        }
        // SAFETY: as in `set`; the caller holds a view of a browser part, so the lock is held.
        unsafe {
            if next {
                lvgl::lv_group_focus_next(self.group);
            } else {
                lvgl::lv_group_focus_prev(self.group);
            }
            lvgl::lv_group_get_focused(self.group)
        }
    }
    fn focused(&self) -> *mut lvgl::lv_obj_t {
        if self.group.is_null() {
            return ptr::null_mut();
        }
        // SAFETY: as in `set`.
        unsafe { lvgl::lv_group_get_focused(self.group) }
    }
    fn release(&mut self) {
        // SAFETY: the graphics lock is held and the saved input pointers were captured by LVGL.
        unsafe {
            if self.group.is_null() {
                return;
            }
            for (saved_input, saved_group) in &self.inputs[..self.count] {
                let mut input = lvgl::lv_indev_get_next(ptr::null_mut());
                while !input.is_null() {
                    if input == *saved_input && lvgl::lv_indev_get_group(input) == self.group {
                        let mut group = if saved_group.is_null() {
                            ptr::null_mut()
                        } else {
                            lvgl::lv_group_get_default()
                        };
                        for index in 0..lvgl::lv_group_get_count() {
                            if lvgl::lv_group_by_index(index) == *saved_group {
                                group = *saved_group;
                                break;
                            }
                        }
                        lvgl::lv_indev_set_group(input, group);
                        break;
                    }
                    input = lvgl::lv_indev_get_next(input);
                }
            }
            lvgl::lv_group_delete(self.group);
            self.group = ptr::null_mut();
        }
    }
}
impl Drop for ModalFocus {
    fn drop(&mut self) {
        self.release();
    }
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
struct Row {
    button: Handle<Button>,
    name: Handle<Label>,
    detail: Handle<Label>,
}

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
    rows: Vec<Row>,
}

/// What the path field holds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Input {
    Path,
    NewFolder,
}

struct State {
    modal: ModalFocus,
    vfs: &'static VirtualFileSystem,
    model: Model,
    parts: Parts,
    metrics: Metrics,
    #[cfg(feature = "file_browser_grid")]
    grid: bool,
    size: (i32, i32),
    /// Page index of the entry in the first pool row.
    first: usize,
    /// Page index of the selected file.
    selected: Option<usize>,
    input: Input,
    /// Directory that the Home control opens. The Home control exists only when it is set.
    home: Option<String>,
}

#[repr(C)]
pub struct FileBrowser {
    object: lvgl::lv_obj_t,
    state: Option<Box<State>>,
    root: HandleCell<Obj>,
    /// Set while the browser changes its parts: the events that these changes send are ignored.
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
        ptr::write(&raw mut (*browser).state, None);
        ptr::write(&raw mut (*browser).root, HandleCell::new());
        ptr::write(&raw mut (*browser).busy, Cell::new(false));
    }
}
unsafe extern "C" fn destruct(_: *const lvgl::lv_obj_class_t, object: *mut lvgl::lv_obj_t) {
    // SAFETY: LVGL calls the destructor for a live object of this class, inside `lv_obj_delete`
    // under the graphics lock.
    unsafe {
        let browser = &mut *(object as *mut FileBrowser);
        if let Some(root) = browser.root.get() {
            remove_parent_handler(object, root);
        }
        let state = browser.state.take();
        drop(state);
    }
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
    let prefix = match size {
        1_000_000_000.. => (9, "giga", "G"),
        1_000_000.. => (6, "mega", "M"),
        1_000.. => (3, "kilo", "k"),
        _ => (0, "", ""),
    };
    format!(
        "{}",
        shared::unit::Unit::with_custom_prefix(size as f64, prefix, "B")
    )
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
        rows: Vec::new(),
    })
}

/// Add a pool row at the end of the list, above the bottom spacer.
fn add_row(lv: &mut Lvgl, parts: &Parts, index: usize) -> Result<Row> {
    let mut list = parts.list.get_mut(lv)?;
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
fn apply_layout(lv: &mut Lvgl, browser: NonNull<FileBrowser>) -> Result<()> {
    // SAFETY: the caller has exclusive access to LVGL and the browser is busy, so no handler
    // creates another reference to the state.
    let state =
        unsafe { (*browser.as_ptr()).state.as_deref_mut() }.ok_or(Error::InvalidReference)?;
    let mode = state.model.mode;
    let root = state.parts.root;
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
    state.size = (width, height);
    state.metrics = metrics;
    {
        let mut edit = root.get_mut(lv)?;
        edit.set_style_pad_all(metrics.padding, lvgl_rust::Selector::DEFAULT);
        edit.set_style_pad_row(metrics.padding, lvgl_rust::Selector::DEFAULT);
    }
    for bar in [state.parts.toolbar, state.parts.bar] {
        bar.get_mut(lv)?
            .set_style_pad_column(metrics.gap, lvgl_rust::Selector::DEFAULT);
    }
    #[cfg(feature = "file_browser_grid")]
    let toolbar_metrics = {
        let mut toolbar = metrics;
        if metrics.compact {
            let buttons = 5 + i32::from(state.parts.home.is_some());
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
        Some(state.parts.up),
        state.parts.home,
        Some(state.parts.refresh),
        Some(state.parts.new_folder),
        Some(state.parts.sort),
        #[cfg(feature = "file_browser_grid")]
        Some(state.parts.toggle.0),
    ]
    .into_iter()
    .flatten()
    {
        size_control(lv, control, &toolbar_metrics, true)?;
    }
    size_field(lv, state.parts.path, &metrics)?;
    {
        let mut edit = state.parts.message.get_mut(lv)?;
        edit.set_style_pad_hor(metrics.row_padding, lvgl_rust::Selector::DEFAULT);
        edit.set_style_text_font(layout_font(&metrics).0, lvgl_rust::Selector::DEFAULT);
    }

    // The file name field: in the bottom bar of the regular layout, in place of the path in the
    // compact one.
    if mode == FileBrowserMode::SaveFile && state.parts.name.is_none() {
        let name = text_field(lv, state.parts.bar, part::NAME)?;
        name.get(lv)?
            .set_placeholder_text(Some(t!(c"file_browser.file_name")));
        state.parts.name = Some(name);
    }
    if let Some(name) = state.parts.name {
        let save = mode == FileBrowserMode::SaveFile;
        let (parent, index) = if metrics.compact {
            (state.parts.toolbar, 1)
        } else {
            (state.parts.bar, 0)
        };
        let mut edit = name.get_mut(lv)?;
        edit.set_parent(parent)?;
        edit.move_to_index(index)?;
        edit.set_hidden(!save);
        size_field(lv, name, &metrics)?;
        state
            .parts
            .path
            .get_mut(lv)?
            .set_hidden(save && metrics.compact);
    } else {
        state.parts.path.get_mut(lv)?.set_hidden(false);
    }

    // The bar of the mode.
    state
        .parts
        .bar
        .get_mut(lv)?
        .set_hidden(mode == FileBrowserMode::Browse);
    let confirm_text = if metrics.compact {
        symbol::OK
    } else {
        match mode {
            FileBrowserMode::SaveFile => t!(c"file_browser.save"),
            FileBrowserMode::Directory => t!(c"file_browser.select_directory"),
            FileBrowserMode::OpenFile | FileBrowserMode::Browse => t!(c"file_browser.open"),
        }
    };
    let cancel_text = if metrics.compact {
        symbol::CLOSE
    } else {
        t!(c"file_browser.cancel")
    };
    state
        .parts
        .confirm_label
        .get(lv)?
        .set_text(Some(confirm_text));
    state
        .parts
        .cancel_label
        .get(lv)?
        .set_text(Some(cancel_text));
    for control in [state.parts.cancel, state.parts.confirm] {
        size_control(lv, control, &metrics, metrics.compact)?;
    }

    layout_pool(lv, state)?;
    state.first = state.metrics.first(
        state.metrics.position(state.first),
        state.model.page.entries.len(),
        state.parts.rows.len(),
    );
    show_page(lv, state, Some(0))
}

/// Size the visible pool and put its controls in screen order.
fn layout_pool(lv: &mut Lvgl, state: &mut State) -> Result<()> {
    state.parts.root.get_mut(lv)?.update_layout();
    let list_height = state.parts.list.get(lv)?.get_content_height();
    #[cfg(feature = "file_browser_grid")]
    let tile_width = {
        let list = state.parts.list.get(lv)?;
        let width = list.get_content_width();
        let (width, flow, symbol) = if state.grid {
            let width = state.metrics.grid(
                width,
                grid_icon_font(&state.metrics).line_height,
                layout_font(&state.metrics).1,
            );
            (width, FlexFlow::ROW_WRAP, symbol::BARS)
        } else {
            let (width, height) = state.size;
            state.metrics = Metrics::new(
                width,
                height,
                fonts::get_font_medium().line_height,
                fonts::get_font_small().line_height,
            );
            (pct(100), FlexFlow::COLUMN, GRID_SYMBOL)
        };
        state.parts.toggle.1.get(lv)?.set_text(Some(symbol));
        let mut edit = state.parts.list.get_mut(lv)?;
        edit.set_flex_flow(flow);
        edit.set_style_pad_column(0, lvgl_rust::Selector::DEFAULT);
        width
    };
    let metrics = state.metrics;
    let pool = metrics.pool(list_height);
    while state.parts.rows.len() > pool {
        if let Some(row) = state.parts.rows.pop() {
            row.button.get_mut(lv)?.delete()?;
        }
    }
    while state.parts.rows.len() < pool {
        let row = add_row(lv, &state.parts, state.parts.rows.len())?;
        state.parts.rows.push(row);
    }
    let (row_font, row_line_height) = layout_font(&metrics);
    for row in &state.parts.rows {
        #[cfg(feature = "file_browser_grid")]
        layout_item(lv, row, &metrics, state.grid, tile_width)?;
        let mut edit = row.button.get_mut(lv)?;
        edit.set_height(metrics.row_height);
        edit.set_style_pad_hor(metrics.row_padding, lvgl_rust::Selector::DEFAULT);
        edit.set_style_pad_column(metrics.row_padding, lvgl_rust::Selector::DEFAULT);
        // One line: the name ends with dots instead of wrapping.
        let mut edit = row.name.get_mut(lv)?;
        edit.set_style_text_font(row_font, lvgl_rust::Selector::DEFAULT);
        edit.set_height(row_line_height);
        #[cfg(feature = "file_browser_grid")]
        let hide_detail = metrics.compact && !state.grid;
        #[cfg(not(feature = "file_browser_grid"))]
        let hide_detail = metrics.compact;
        row.detail.get_mut(lv)?.set_hidden(hide_detail);
    }

    // The focus order follows the screen order.
    let mut controls: Vec<&Obj> = Vec::with_capacity(pool + 8);
    let parts = &state.parts;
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
    for row in &parts.rows {
        controls.push(row.button.get(lv)?);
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
    state.modal.set(&controls);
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

/// The `SIZE_CHANGED` handler of the parent: lay the browser out again when the parent size
/// changes. It is a raw LVGL handler, so that `destruct` can remove it without exclusive access.
unsafe extern "C" fn parent_resized(event: *mut lvgl::lv_event_t) {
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
        let _ = lv.post(relayout, root);
    }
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
    // SAFETY: the root of a browser is a live `FileBrowser`.
    let this = unsafe { browser.as_ref() };
    let Some(state) = this.state.as_deref() else {
        return;
    };
    let Some(parent) = root.get(lv).ok().and_then(Obj::parent) else {
        return;
    };
    if (parent.get_width(), parent.get_height()) == state.size {
        return;
    }
    this.busy.set(true);
    let _ = apply_layout(lv, browser);
    this.busy.set(false);
}

/// Switch views with exclusive access. Keep the page, selection and toolbar focus.
#[cfg(feature = "file_browser_grid")]
fn toggle_view(lv: &mut Lvgl, root: Handle<Obj>) {
    let Some(browser) = root.get(lv).ok().and_then(raw::browser) else {
        return;
    };
    let browser = browser.as_ptr();
    // SAFETY: the live root owns the state and the graphics lock is held.
    // Nested events can inspect the root but return before borrowing its state.
    if unsafe { (*browser).busy.replace(true) } {
        return;
    }
    if let Some(state) = unsafe { (*browser).state.as_deref_mut() }
        && state.model.status == FileBrowserStatus::Pending
    {
        state.grid = !state.grid;
        if layout_pool(lv, state).is_ok() {
            LAST_GRID_VIEW.store(state.grid, Ordering::Relaxed);
        } else {
            state.grid = !state.grid;
            let _ = layout_pool(lv, state);
        }
        if let Ok(view) = state.parts.list.get(lv) {
            let height = view.get_content_height();
            let count = state.model.page.entries.len();
            let pool = state.parts.rows.len();
            let scroll = state.metrics.scroll_to(
                state.selected.unwrap_or(state.first),
                state.metrics.position(state.first),
                height,
                count,
                pool,
            );
            state.first = state.metrics.first(scroll, count, pool);
            bind(lv, state);
            raw::scroll_to(view, scroll);
        }
        if let Ok(toggle) = state.parts.toggle.0.get(lv) {
            raw::focus(toggle);
        }
    }
    unsafe { (*browser).busy.set(false) };
}

/// Leave a scroll range when the grid fits but the directory has another page.
#[cfg(feature = "file_browser_grid")]
fn paging_space(lv: &Lvgl, state: &State) -> i32 {
    if !state.grid || (!state.model.page.more && state.model.page.offset == 0) {
        return 0;
    }
    let Ok(list) = state.parts.list.get(lv) else {
        return 0;
    };
    let height = list.get_content_height();
    let total = state.metrics.height(state.model.page.entries.len());
    if total <= height {
        height - total + state.metrics.row_height
    } else {
        0
    }
}

/// Bind the pool rows to the entries from `state.first`, and size the spacers.
fn bind(lv: &Lvgl, state: &State) {
    let pool = state.parts.rows.len();
    let count = state.model.page.entries.len();
    let (above, below) = state.metrics.spacers(state.first, count, pool);
    #[cfg(feature = "file_browser_grid")]
    let below = below + paging_space(lv, state);
    if let Ok(top) = state.parts.top.get(lv) {
        raw::set_height(top, above);
    }
    if let Ok(bottom) = state.parts.bottom.get(lv) {
        raw::set_height(bottom, below);
    }
    let by_date = state.model.sort == Sort::Modification;
    for (index, row) in state.parts.rows.iter().enumerate() {
        let Ok(button) = row.button.get(lv) else {
            continue;
        };
        let entry_index = state.first + index;
        let Some(entry) = state.model.page.entries.get(entry_index) else {
            raw::set_hidden(button, true);
            continue;
        };
        raw::set_hidden(button, false);
        raw::set_checked(button, state.selected == Some(entry_index));
        #[cfg(feature = "file_browser_grid")]
        if state.grid {
            if let Ok(name) = row.name.get(lv) {
                name.set_text(Some(&c_string(&entry.name)));
            }
            if let Ok(detail) = row.detail.get(lv) {
                detail.set_text(Some(icon(entry.kind)));
            }
            continue;
        }
        if let Ok(name) = row.name.get(lv) {
            let text = c_string(&format!(
                "{}  {}",
                icon(entry.kind).to_str().unwrap_or_default(),
                entry.name,
            ));
            name.set_text(Some(&text));
        }
        if !state.metrics.compact
            && let Ok(detail) = row.detail.get(lv)
        {
            let text = if by_date {
                date_text(entry.modification)
            } else if entry.kind == file_system::Kind::Directory {
                String::new()
            } else {
                size_text(entry.size)
            };
            detail.set_text(Some(&c_string(&text)));
        }
    }
}

fn set_message(lv: &Lvgl, state: &State, message: Option<&str>) {
    let Ok(label) = state.parts.message.get(lv) else {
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
fn show_result(lv: &Lvgl, state: &State, result: io_error::Result<()>) {
    match result {
        Err(error) => set_message(
            lv,
            state,
            Some(&format!("{}: {}", t!("file_browser.error"), error)),
        ),
        Ok(()) if state.model.page.entries.is_empty() && state.model.page.offset == 0 => {
            set_message(lv, state, Some(t!("file_browser.empty")))
        }
        Ok(()) => set_message(lv, state, None),
    }
}

/// Show the loaded page from its first entry, and focus the entry `focus` when it is given.
fn show_page(lv: &Lvgl, state: &mut State, focus: Option<usize>) -> Result<()> {
    if state.input == Input::Path
        && let Ok(path) = state.parts.path.get(lv)
    {
        raw::set_text(path, &c_string(&state.model.directory));
    }
    bind(lv, state);
    let list = state.parts.list.get(lv)?;
    raw::scroll_to(list, state.metrics.position(state.first));
    show_result(lv, state, Ok(()));
    if let Some(entry) = focus
        && entry < state.model.page.entries.len()
    {
        let index = entry.saturating_sub(state.first);
        if let Some(row) = state.parts.rows.get(index)
            && let Ok(button) = row.button.get(lv)
        {
            raw::focus(button);
        }
    }
    Ok(())
}

/// Open `directory` at its first page.
fn open(lv: &Lvgl, state: &mut State, directory: &str) {
    let focus_list = is_row_focused(lv, state);
    let result = state.model.navigate(state.vfs, directory);
    if result.is_ok() {
        state.first = 0;
        state.selected = None;
        let _ = show_page(lv, state, focus_list.then_some(0));
    }
    if result.is_err() {
        show_result(lv, state, result);
    }
}

fn is_row_focused(lv: &Lvgl, state: &State) -> bool {
    let focused = state.modal.focused();
    state.parts.rows.iter().any(|row| {
        row.button
            .get(lv)
            .is_ok_and(|button| button.as_ptr() == focused)
    })
}

fn row_of(lv: &Lvgl, state: &State, object: *mut lvgl::lv_obj_t) -> Option<usize> {
    state.parts.rows.iter().position(|row| {
        row.button
            .get(lv)
            .is_ok_and(|button| button.as_ptr() == object)
    })
}

/// Load the page that continues the current one forward or backward, keeping the entries in view
/// at the same place on the screen. Returns the shift of the page indexes.
fn slide(lv: &Lvgl, state: &mut State, forward: bool) -> Option<isize> {
    let pool = state.parts.rows.len();
    let count = state.model.page.entries.len();
    let offset = state.model.page.offset;
    let result = if forward {
        if !state.model.page.more || count == 0 {
            return None;
        }
        let step = state.metrics.page_step(count, pool);
        state.model.page_after(state.vfs, step - 1)
    } else {
        if offset == 0 {
            return None;
        }
        let step = offset.min(state.metrics.page_step(PAGE_SIZE, pool));
        state
            .model
            .page_before(state.vfs, (PAGE_SIZE - step).min(count))
    };
    if let Err(error) = result {
        show_result(lv, state, Err(error));
        return None;
    }
    let shift = offset as isize - state.model.page.offset as isize;
    state.selected = state
        .selected
        .and_then(|selected| selected.checked_add_signed(shift))
        .filter(|selected| *selected < state.model.page.entries.len());
    Some(shift)
}

/// Rebind the rows when the scroll position shows other entries.
fn on_scroll(lv: &Lvgl, state: &mut State) {
    let Ok(list) = state.parts.list.get(lv) else {
        return;
    };
    let first = state.metrics.first(
        list.get_scroll_y(),
        state.model.page.entries.len(),
        state.parts.rows.len(),
    );
    if first != state.first {
        state.first = first;
        bind(lv, state);
    }
}

/// Load the next or the previous page when a scroll ends at an end of the page.
fn on_scroll_end(lv: &Lvgl, state: &mut State) {
    let Ok(list) = state.parts.list.get(lv) else {
        return;
    };
    let scroll = list.get_scroll_y();
    let height = list.get_content_height();
    let total = state.metrics.height(state.model.page.entries.len());
    #[cfg(feature = "file_browser_grid")]
    let total = total + paging_space(lv, state);
    let forward = if scroll + height >= total - 1 && state.model.page.more {
        true
    } else if scroll <= 0 && state.model.page.offset > 0 {
        false
    } else {
        return;
    };
    let Some(shift) = slide(lv, state, forward) else {
        return;
    };
    let scroll = (scroll + state.metrics.shift(shift)).max(0);
    let count = state.model.page.entries.len();
    state.first = state.metrics.first(scroll, count, state.parts.rows.len());
    bind(lv, state);
    if let Ok(list) = state.parts.list.get(lv) {
        raw::scroll_to(list, scroll);
    }
}

/// Keep the focused row in view with a neighbour row on each side, and load the next or the
/// previous page when the focus reaches an end of the page.
fn focus_row(lv: &Lvgl, state: &mut State, index: usize) {
    let Some(mut entry) = state.first.checked_add(index) else {
        return;
    };
    if entry >= state.model.page.entries.len() {
        return;
    }
    let Ok(list) = state.parts.list.get(lv) else {
        return;
    };
    let mut scroll = list.get_scroll_y();
    let count = state.model.page.entries.len();
    let shift = if entry + 1 == count {
        slide(lv, state, true)
    } else if entry == 0 {
        slide(lv, state, false)
    } else {
        None
    };
    if let Some(shift) = shift {
        entry = entry.saturating_add_signed(shift);
        scroll += state.metrics.shift(shift);
    }
    focus_entry(lv, state, entry, scroll);
}

/// Focus an entry after a page shift and keep it visible.
fn focus_entry(lv: &Lvgl, state: &mut State, entry: usize, scroll: i32) {
    let count = state.model.page.entries.len();
    let pool = state.parts.rows.len();
    let Ok(list) = state.parts.list.get(lv) else {
        return;
    };
    if entry >= count {
        return;
    }
    let height = list.get_content_height();
    let scroll = state.metrics.scroll_to(entry, scroll, height, count, pool);
    state.first = state.metrics.first(scroll, count, pool);
    bind(lv, state);
    raw::scroll_to(list, scroll);
    if let Some(row) = state.parts.rows.get(entry - state.first)
        && let Ok(button) = row.button.get(lv)
    {
        raw::focus(button);
    }
}

fn move_focus(lv: &Lvgl, state: &mut State, next: bool) {
    // A pointer press can focus the last bound row while the pointer guard keeps that row from
    // paging. Handle the first keypad or encoder step explicitly before LVGL moves focus to the
    // toolbar.
    let focused = state.modal.focused();
    if let Some(index) = row_of(lv, state, focused) {
        let entry = state.first + index;
        let at_boundary = if next {
            entry + 1 == state.model.page.entries.len() && state.model.page.more
        } else {
            entry == 0 && state.model.page.offset > 0
        };
        if at_boundary {
            let Ok(list) = state.parts.list.get(lv) else {
                return;
            };
            let scroll = list.get_scroll_y();
            let Some(shift) = slide(lv, state, next) else {
                return;
            };
            let target = if next {
                (entry as isize + shift).checked_add(1)
            } else {
                (entry as isize + shift).checked_sub(1)
            }
            .and_then(|entry| usize::try_from(entry).ok());
            if let Some(target) = target {
                focus_entry(lv, state, target, scroll + state.metrics.shift(shift));
            }
            return;
        }
    }
    let focused = state.modal.step(next);
    if let Some(index) = row_of(lv, state, focused) {
        focus_row(lv, state, index);
    }
}

fn field_text(lv: &Lvgl, field: Handle<TextArea>) -> Option<String> {
    let mut buffer = vec![0u8; MAX_PATH + 1];
    let text = field.get(lv).ok()?.get_text_into(&mut buffer).ok()??;
    text.to_str().ok().map(String::from)
}

fn show_keyboard(lv: &Lvgl, state: &State, field: Handle<TextArea>) {
    if let Some(keyboard) = state.parts.keyboard
        && let Ok(keyboard) = keyboard.get(lv)
        && let Ok(field) = field.get(lv)
    {
        raw::attach(keyboard, Some(field));
        raw::set_hidden(keyboard, false);
    }
}

/// Hide the browser keyboard; returns whether it was visible.
fn hide_keyboard(lv: &Lvgl, state: &State) -> bool {
    if let Some(keyboard) = state.parts.keyboard
        && let Ok(keyboard) = keyboard.get(lv)
        && !raw::is_hidden(keyboard)
    {
        raw::set_hidden(keyboard, true);
        return true;
    }
    false
}

fn start_new_folder(lv: &Lvgl, state: &mut State) {
    state.input = Input::NewFolder;
    if let Ok(path) = state.parts.path.get(lv) {
        raw::set_text(path, c"");
        path.set_placeholder_text(Some(t!(c"file_browser.folder_name")));
        raw::set_hidden(path, false);
        raw::focus(path);
    }
    if raw::pointer_active() {
        show_keyboard(lv, state, state.parts.path);
    }
}

fn stop_new_folder(lv: &Lvgl, state: &mut State) {
    state.input = Input::Path;
    hide_keyboard(lv, state);
    if let Ok(path) = state.parts.path.get(lv) {
        path.set_placeholder_text(None);
        raw::set_text(path, &c_string(&state.model.directory));
        let compact_save = state.metrics.compact && state.model.mode == FileBrowserMode::SaveFile;
        raw::set_hidden(path, compact_save);
    }
}

/// Confirm the selection of a picker; enter a directory when the path names one.
fn confirm(lv: &Lvgl, state: &mut State) {
    let name = state
        .parts
        .name
        .and_then(|name| field_text(lv, name))
        .filter(|name| !name.is_empty());
    let path = match (state.model.mode, name) {
        (FileBrowserMode::SaveFile, Some(name)) => model::join(&state.model.directory, &name),
        _ => field_text(lv, state.parts.path).unwrap_or_default(),
    };
    activate_path(lv, state, &path);
}

fn activate_path(lv: &Lvgl, state: &mut State, path: &str) {
    if state.model.mode == FileBrowserMode::Browse {
        open(lv, state, path);
        return;
    }
    match state.model.activate(state.vfs, path) {
        Ok(true) => {
            state.first = 0;
            state.selected = None;
            let _ = show_page(lv, state, None);
        }
        Ok(false) => {}
        Err(error) => show_result(lv, state, Err(error)),
    }
}

/// Open a directory row, or select a file row. A keypad, an encoder or a second click on the
/// selected file confirms the selection of a picker.
fn activate_row(lv: &Lvgl, state: &mut State, index: usize, pointer: bool) {
    let entry_index = state.first + index;
    let Some(entry) = state.model.page.entries.get(entry_index) else {
        return;
    };
    // A path longer than the limit must not reach the fields: it would name another entry
    // once LVGL truncates it.
    let path = match model::normalize(&model::join(&state.model.directory, &entry.name)) {
        Ok(path) => path,
        Err(error) => {
            show_result(lv, state, Err(error));
            return;
        }
    };
    if entry.kind == file_system::Kind::Directory {
        open(lv, state, &path);
        return;
    }
    let again = state.selected == Some(entry_index);
    let name = c_string(&entry.name);
    state.selected = Some(entry_index);
    bind(lv, state);
    match state.model.mode {
        FileBrowserMode::SaveFile => {
            if let Some(field) = state.parts.name.and_then(|name| name.get(lv).ok()) {
                raw::set_text(field, &name);
            }
            if !pointer || again {
                confirm(lv, state);
            }
        }
        FileBrowserMode::OpenFile => {
            if let Ok(field) = state.parts.path.get(lv) {
                raw::set_text(field, &c_string(&path));
            }
            if !pointer || again {
                activate_path(lv, state, &path);
            }
        }
        FileBrowserMode::Browse => {
            if let Ok(field) = state.parts.path.get(lv) {
                raw::set_text(field, &c_string(&path));
            }
        }
        FileBrowserMode::Directory => {}
    }
}

fn go_home(lv: &Lvgl, state: &mut State) {
    let Some(home) = state.home.clone() else {
        return;
    };
    open(lv, state, &home);
}

fn refresh(lv: &Lvgl, state: &mut State) {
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
            state.parts.rows.len(),
        );
        state.selected = selected_name.and_then(|name| {
            state
                .model
                .page
                .entries
                .iter()
                .position(|entry| entry.name == name)
        });
        let _ = show_page(lv, state, state.selected);
    }
    if result.is_err() {
        show_result(lv, state, result);
    }
}

fn go_up(lv: &Lvgl, state: &mut State) {
    let parent = String::from(model::parent(&state.model.directory));
    open(lv, state, &parent);
}

/// Escape leaves the folder name entry, closes the keyboard, goes up one directory, and at the
/// root cancels a picker.
fn escape(lv: &Lvgl, state: &mut State) {
    if state.input == Input::NewFolder {
        stop_new_folder(lv, state);
        return;
    }
    if hide_keyboard(lv, state) {
        return;
    }
    if state.model.directory != "/" {
        go_up(lv, state);
    } else if state.model.mode != FileBrowserMode::Browse {
        state.model.cancel();
    }
}

fn on_key(lv: &Lvgl, state: &mut State, identifier: u32, key: u32) {
    let row = identifier
        .checked_sub(part::ROW)
        .map(|index| index as usize);
    let field = matches!(identifier, part::PATH | part::NAME);
    match key {
        lvgl::lv_key_t_LV_KEY_ESC => escape(lv, state),
        lvgl::lv_key_t_LV_KEY_UP => move_focus(lv, state, false),
        lvgl::lv_key_t_LV_KEY_DOWN => move_focus(lv, state, true),
        lvgl::lv_key_t_LV_KEY_LEFT | lvgl::lv_key_t_LV_KEY_BACKSPACE if row.is_some() => {
            go_up(lv, state)
        }
        lvgl::lv_key_t_LV_KEY_RIGHT if row.is_some() => {
            let index = row.unwrap_or_default();
            let directory = state
                .model
                .page
                .entries
                .get(state.first + index)
                .is_some_and(|entry| entry.kind == file_system::Kind::Directory);
            if directory {
                activate_row(lv, state, index, false);
            }
        }
        lvgl::lv_key_t_LV_KEY_LEFT if !field => move_focus(lv, state, false),
        lvgl::lv_key_t_LV_KEY_RIGHT if !field => move_focus(lv, state, true),
        _ => {}
    }
}

fn on_click(lv: &Lvgl, state: &mut State, identifier: u32) {
    match identifier {
        part::UP => go_up(lv, state),
        part::HOME => go_home(lv, state),
        part::REFRESH => refresh(lv, state),
        #[cfg(feature = "file_browser_grid")]
        part::TOGGLE_VIEW => {
            let _ = lv.post(toggle_view, state.parts.root);
        }
        part::NEW_FOLDER => start_new_folder(lv, state),
        part::SORT => {
            let sort = match state.model.sort {
                Sort::Name => Sort::Size,
                Sort::Size => Sort::Modification,
                Sort::Modification => Sort::Name,
            };
            let result = state.model.set_sort(state.vfs, sort);
            state.first = 0;
            state.selected = None;
            let _ = show_page(lv, state, None);
            if result.is_err() {
                show_result(lv, state, result);
            }
        }
        part::CANCEL => state.model.cancel(),
        part::CONFIRM => confirm(lv, state),
        part::PATH if raw::pointer_active() => show_keyboard(lv, state, state.parts.path),
        part::NAME if raw::pointer_active() => {
            if let Some(name) = state.parts.name {
                show_keyboard(lv, state, name);
            }
        }
        identifier if identifier >= part::ROW => {
            let pointer = raw::pointer_active();
            activate_row(lv, state, (identifier - part::ROW) as usize, pointer);
        }
        _ => {}
    }
}

fn on_ready(lv: &Lvgl, state: &mut State, identifier: u32) {
    hide_keyboard(lv, state);
    match (identifier, state.input) {
        (part::PATH, Input::NewFolder) => {
            let name = field_text(lv, state.parts.path).unwrap_or_default();
            let result = state.model.new_folder(state.vfs, &name);
            if result.is_ok() {
                stop_new_folder(lv, state);
                state.first = 0;
                state.selected = None;
                let _ = show_page(lv, state, None);
            } else {
                show_result(lv, state, result);
            }
        }
        (part::PATH, Input::Path) => {
            let path = field_text(lv, state.parts.path).unwrap_or_default();
            activate_path(lv, state, &path);
        }
        (part::NAME, _) => confirm(lv, state),
        _ => {}
    }
}

/// The handler of every browser part.
fn dispatch(event: &Event<'_>, identifier: u32) {
    let lv = event.lv();
    let code = event.code();
    if !matches!(
        code,
        EventCode::CLICKED
            | EventCode::KEY
            | EventCode::FOCUSED
            | EventCode::READY
            | EventCode::CANCEL
            | EventCode::SCROLL
            | EventCode::SCROLL_END
    ) {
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
    // SAFETY: `browser` is the live root of this part; LVGL objects stay in place.
    if unsafe { (*browser.as_ptr()).busy.get() } {
        return;
    }
    unsafe { (*browser.as_ptr()).busy.set(true) };
    // SAFETY: the busy flag keeps nested events of this browser from creating a second reference.
    if let Some(state) = unsafe { (*browser.as_ptr()).state.as_deref_mut() }
        && state.model.status == FileBrowserStatus::Pending
    {
        let row = identifier
            .checked_sub(part::ROW)
            .map(|index| index as usize);
        match code {
            EventCode::SCROLL if identifier == part::LIST => on_scroll(lv, state),
            EventCode::SCROLL_END if identifier == part::LIST => on_scroll_end(lv, state),
            // The pointer focuses an item on press. Keep it bound to the
            // same entry until LVGL sends the click on release.
            EventCode::FOCUSED if row.is_some() && !raw::pointer_active() => {
                focus_row(lv, state, row.unwrap_or_default());
            }
            EventCode::KEY => {
                if let Some(key) = event.key() {
                    on_key(lv, state, identifier, key);
                }
            }
            EventCode::CLICKED => on_click(lv, state, identifier),
            EventCode::READY if matches!(identifier, part::PATH | part::NAME) => {
                on_ready(lv, state, identifier)
            }
            EventCode::READY | EventCode::CANCEL if identifier == part::KEYBOARD => {
                hide_keyboard(lv, state);
            }
            _ => {}
        }
        if state.model.status != FileBrowserStatus::Pending {
            // SAFETY: as above; `finish` only reads the state and hides the root.
            unsafe { FileBrowser::finish(browser, lv) };
        }
    }
    unsafe { (*browser.as_ptr()).busy.set(false) };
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
        // SAFETY: as above; the root is a live object of the browser class.
        let this = unsafe { browser.as_ref() };
        this.busy.set(true);
        let result = (|| {
            let root = unsafe { Obj::from_raw(lv, browser.cast()) }.handle()?;
            this.root.set(Some(root));
            let private_keyboard =
                // SAFETY: the browser has just been created on a live display.
                !unsafe { crate::on_screen_keyboard::enabled_for(browser.as_ptr().cast()) };
            let parts = build(lv, root, private_keyboard, home.is_some())?;
            // Keys sent to the root, such as Escape, act as on any part.
            root.get(lv)?
                .on_with(EventCode::KEY, part::ROOT, dispatch)?;
            let parent = root.get(lv)?.parent().ok_or(Error::InvalidReference)?;
            add_parent_handler(parent, root)?;
            let state = Box::new(State {
                modal,
                vfs,
                model: Model::new(caller, mode),
                parts,
                metrics: Metrics::new(0, 0, 0, 0),
                #[cfg(feature = "file_browser_grid")]
                grid: false,
                size: (0, 0),
                first: 0,
                selected: None,
                input: Input::Path,
                home,
            });
            // SAFETY: the browser is busy: no handler reads the state while it is written.
            unsafe {
                (*browser.as_ptr()).state = Some(state);
            }
            Ok::<_, Error>(())
        })();
        this.busy.set(false);
        if let Err(error) = result {
            // SAFETY: the root is live; deleting it drops the parts and the state.
            unsafe { lvgl::lv_obj_delete(browser.as_ptr().cast()) };
            return Err(error);
        }
        let mut browser = browser;
        // SAFETY: the browser is live and no other reference to it exists yet.
        if let Err(error) = unsafe { browser.as_mut().reset(lv, mode, &initial) } {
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
    /// # Safety
    /// `lv` must be the access of the graphics lock holder and this must be a live LVGL browser.
    pub unsafe fn reset(
        &mut self,
        lv: &mut Lvgl,
        mode: FileBrowserMode,
        initial: &str,
    ) -> Result<()> {
        let initial = model::normalize(initial).map_err(|_| Error::InvalidParameter)?;
        let browser = NonNull::from(&mut *self);
        // Keep the receiver borrow out of LVGL calls. Those calls can synchronously dispatch an
        // event through the browser user data.
        if unsafe { (*browser.as_ptr()).busy.replace(true) } {
            return Ok(());
        }
        let result = (|| {
            let state = unsafe { (*browser.as_ptr()).state.as_deref_mut() }
                .ok_or(Error::InvalidReference)?;
            if state.modal.group.is_null() {
                // SAFETY: reset runs under the graphics lock and the input devices are live.
                state.modal = unsafe { ModalFocus::capture()? };
            }
            let caller = state.model.caller;
            state.model = Model::new(caller, mode);
            state.input = Input::Path;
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
            if let Some(name) = state.parts.name
                && let Ok(field) = name.get(lv)
            {
                raw::set_text(field, c"");
            }
            // SAFETY: the captured input devices and group remain live until release.
            unsafe { state.modal.activate() };
            hide_keyboard(lv, state);
            let root = state.parts.root;
            let mut edit = root.get_mut(lv)?;
            edit.set_hidden(false);
            // SAFETY: the root is live under the graphics lock.
            unsafe { lvgl::lv_obj_move_foreground(browser.as_ptr().cast()) };
            apply_layout(lv, browser)?;
            let state = unsafe { (*browser.as_ptr()).state.as_deref_mut() }
                .ok_or(Error::InvalidReference)?;
            if let Ok(path) = state.parts.path.get(lv) {
                raw::set_text(path, &c_string(&initial));
            }
            show_result(lv, state, navigation);
            Ok(())
        })();
        unsafe { (*browser.as_ptr()).busy.set(false) };
        result
    }

    pub fn status(&self) -> FileBrowserStatus {
        self.state
            .as_ref()
            .map_or(FileBrowserStatus::Pending, |s| s.model.status)
    }

    pub fn selected_path(&self) -> Option<&str> {
        self.state.as_ref()?.model.selected.as_deref()
    }

    /// The directory that the browser shows.
    pub fn directory(&self) -> Option<&str> {
        Some(self.state.as_ref()?.model.directory.as_str())
    }

    /// The number of pool items, including the extra row used while scrolling.
    pub fn row_count(&self) -> usize {
        self.state
            .as_ref()
            .map_or(0, |state| state.parts.rows.len())
    }

    /// Change the sort order and show the first page in the new order.
    ///
    /// # Safety
    /// `lv` must be the access of the graphics lock holder and this must be a live LVGL browser.
    pub unsafe fn set_sort(&mut self, lv: &mut Lvgl, sort: Sort) -> Result<()> {
        let browser = NonNull::from(&mut *self);
        if unsafe { (*browser.as_ptr()).busy.replace(true) } {
            return Ok(());
        }
        let result = (|| {
            let state = unsafe { (*browser.as_ptr()).state.as_deref_mut() }
                .ok_or(Error::InvalidReference)?;
            let result = state.model.set_sort(state.vfs, sort);
            state.first = 0;
            state.selected = None;
            show_page(lv, state, None)?;
            if result.is_err() {
                show_result(lv, state, result);
            }
            Ok(())
        })();
        unsafe { (*browser.as_ptr()).busy.set(false) };
        result
    }

    /// Create a directory in the current location and show the page again.
    ///
    /// # Safety
    /// `lv` must be the access of the graphics lock holder and this must be a live LVGL browser.
    pub unsafe fn new_folder(&mut self, lv: &mut Lvgl, name: &str) -> Result<()> {
        let browser = NonNull::from(&mut *self);
        if unsafe { (*browser.as_ptr()).busy.replace(true) } {
            return Ok(());
        }
        let result = (|| {
            let state = unsafe { (*browser.as_ptr()).state.as_deref_mut() }
                .ok_or(Error::InvalidReference)?;
            let result = state.model.new_folder(state.vfs, name);
            state.first = 0;
            state.selected = None;
            show_page(lv, state, None)?;
            if result.is_err() {
                show_result(lv, state, result);
            }
            Ok(())
        })();
        unsafe { (*browser.as_ptr()).busy.set(false) };
        result
    }

    pub fn as_object_mutable(&mut self) -> &mut lvgl::lv_obj_t {
        &mut self.object
    }

    /// Release the focus group and hide the browser after a selection or a cancellation.
    unsafe fn finish(mut browser: NonNull<FileBrowser>, lv: &Lvgl) {
        // SAFETY: the caller owns the live browser root and no reference to it remains in use.
        // `NonNull` makes the null check unnecessary.
        let this = unsafe { browser.as_mut() };
        if let Some(state) = this.state.as_deref_mut() {
            state.modal.release();
            hide_keyboard(lv, state);
            if let Ok(root) = state.parts.root.get(lv) {
                raw::set_hidden(root, true);
            }
        }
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
