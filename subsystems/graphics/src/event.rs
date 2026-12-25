use crate::{input::Key, lvgl};
use core::{ffi::c_void, ptr::NonNull};

/// An event a window queued for one of its objects.
///
/// The target may have been deleted, by safe code too, between the moment the
/// window queued the event and the moment it is read. The target is therefore
/// private: [`Event::is_target`] compares addresses, and
/// [`Event::find_target_in`] gives a pointer only once it has found the target
/// in a live object tree.
///
/// ```compile_fail,E0616
/// fn target(event: &graphics::Event) -> *mut graphics::lvgl::lv_obj_t {
///     event.target
/// }
/// ```
#[derive(Debug, Clone)]
pub struct Event {
    pub code: EventKind,
    pub(super) target: *mut lvgl::lv_obj_t,
    pub(super) payload: Payload,
}

/// The data of an event. An event of a key has no pointer position, so one
/// field holds both and each slot of the window queue stays small.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Payload {
    Empty,
    Key(Key),
    Pointer([i16; 4]),
}

impl Event {
    /// Compare the queued address with a candidate widget. The event carries
    /// no lifetime guarantee, and LVGL may reuse an address after deletion.
    /// A window clears the targets of events aimed at its descendants as soon
    /// as LVGL reports their deletion, so a queued event never matches a
    /// widget created later at the same address; the event itself is kept,
    /// with no target, and a cleared target matches nothing, not even a null
    /// candidate.
    pub fn is_target(&self, candidate: *const lvgl::lv_obj_t) -> bool {
        !self.target.is_null() && core::ptr::eq(self.target, candidate)
    }

    /// The target, if it is `root` or one of its descendants.
    ///
    /// Walks `root`'s live subtree and compares addresses, so a deleted target
    /// is never dereferenced, and the object returned is live while the
    /// graphics lock stays held. Unlike the window's own clearing (see
    /// [`Event::is_target`]), this holds whatever ran between the deletion
    /// and the read.
    ///
    /// # Safety
    ///
    /// `root` must be a live LVGL object, and the caller must hold the
    /// graphics lock.
    pub unsafe fn find_target_in(
        &self,
        root: *mut lvgl::lv_obj_t,
    ) -> Option<NonNull<lvgl::lv_obj_t>> {
        unsafe extern "C" fn visit(
            object: *mut lvgl::lv_obj_t,
            search: *mut c_void,
        ) -> lvgl::lv_obj_tree_walk_res_t {
            // SAFETY: `search` is the `Search` the walk below was given.
            let search = unsafe { &mut *search.cast::<Search>() };
            if object == search.target {
                search.found = true;
                lvgl::lv_obj_tree_walk_res_t_LV_OBJ_TREE_WALK_END
            } else {
                lvgl::lv_obj_tree_walk_res_t_LV_OBJ_TREE_WALK_NEXT
            }
        }

        struct Search {
            target: *mut lvgl::lv_obj_t,
            found: bool,
        }

        let target = NonNull::new(self.target)?;
        if root.is_null() {
            return None;
        }
        let mut search = Search {
            target: target.as_ptr(),
            found: false,
        };
        // SAFETY: the caller guarantees that `root` is live and that it holds
        // the graphics lock; `search` outlives the walk.
        unsafe {
            lvgl::lv_obj_tree_walk(root, Some(visit), (&raw mut search).cast());
        }
        search.found.then_some(target)
    }

    pub fn new(code: EventKind, target: *mut lvgl::lv_obj_t, key: Option<Key>) -> Self {
        Self {
            code,
            target,
            payload: match key {
                Some(key) => Payload::Key(key),
                None => Payload::Empty,
            },
        }
    }

    /// The key of a key event.
    pub fn key(&self) -> Option<Key> {
        match self.payload {
            Payload::Key(key) => Some(key),
            _ => None,
        }
    }

    /// Pointer position relative to the target content, plus content width and
    /// height, captured at event time rather than when a consumer drains the
    /// queue. Each value is limited to the range of `i16`.
    pub fn pointer(&self) -> Option<[i32; 4]> {
        match self.payload {
            Payload::Pointer(values) => Some(values.map(i32::from)),
            _ => None,
        }
    }

    /// Replaces the data of the event with a pointer position.
    pub(super) fn set_pointer(&mut self, values: [i32; 4]) {
        let limit = |value: i32| value.clamp(i16::MIN.into(), i16::MAX.into()) as i16;
        self.payload = Payload::Pointer(values.map(limit));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum EventKind {
    All = lvgl::lv_event_code_t_LV_EVENT_ALL as u16,
    Pressed = lvgl::lv_event_code_t_LV_EVENT_PRESSED as u16,
    Pressing = lvgl::lv_event_code_t_LV_EVENT_PRESSING as u16,
    PressLost = lvgl::lv_event_code_t_LV_EVENT_PRESS_LOST as u16,
    ShortClicked = lvgl::lv_event_code_t_LV_EVENT_SHORT_CLICKED as u16,
    SingleClicked = lvgl::lv_event_code_t_LV_EVENT_SINGLE_CLICKED as u16,
    DoubleClicked = lvgl::lv_event_code_t_LV_EVENT_DOUBLE_CLICKED as u16,
    TripleClicked = lvgl::lv_event_code_t_LV_EVENT_TRIPLE_CLICKED as u16,
    LongPressed = lvgl::lv_event_code_t_LV_EVENT_LONG_PRESSED as u16,
    LongPressedRepeat = lvgl::lv_event_code_t_LV_EVENT_LONG_PRESSED_REPEAT as u16,
    Clicked = lvgl::lv_event_code_t_LV_EVENT_CLICKED as u16,
    Released = lvgl::lv_event_code_t_LV_EVENT_RELEASED as u16,
    ScrollBegin = lvgl::lv_event_code_t_LV_EVENT_SCROLL_BEGIN as u16,
    ScrollThrowBegin = lvgl::lv_event_code_t_LV_EVENT_SCROLL_THROW_BEGIN as u16,
    ScrollEnd = lvgl::lv_event_code_t_LV_EVENT_SCROLL_END as u16,
    Scroll = lvgl::lv_event_code_t_LV_EVENT_SCROLL as u16,
    Gesture = lvgl::lv_event_code_t_LV_EVENT_GESTURE as u16,
    Key = lvgl::lv_event_code_t_LV_EVENT_KEY as u16,
    Rotary = lvgl::lv_event_code_t_LV_EVENT_ROTARY as u16,
    Focused = lvgl::lv_event_code_t_LV_EVENT_FOCUSED as u16,
    Defocused = lvgl::lv_event_code_t_LV_EVENT_DEFOCUSED as u16,
    Leave = lvgl::lv_event_code_t_LV_EVENT_LEAVE as u16,
    HitTest = lvgl::lv_event_code_t_LV_EVENT_HIT_TEST as u16,
    InputDeviceReset = lvgl::lv_event_code_t_LV_EVENT_INDEV_RESET as u16,
    HoverOver = lvgl::lv_event_code_t_LV_EVENT_HOVER_OVER as u16,
    HoverLeave = lvgl::lv_event_code_t_LV_EVENT_HOVER_LEAVE as u16,
    CoverCheck = lvgl::lv_event_code_t_LV_EVENT_COVER_CHECK as u16,
    RefreshExtDrawSize = lvgl::lv_event_code_t_LV_EVENT_REFR_EXT_DRAW_SIZE as u16,
    DrawMainBegin = lvgl::lv_event_code_t_LV_EVENT_DRAW_MAIN_BEGIN as u16,
    DrawMain = lvgl::lv_event_code_t_LV_EVENT_DRAW_MAIN as u16,
    DrawMainEnd = lvgl::lv_event_code_t_LV_EVENT_DRAW_MAIN_END as u16,
    DrawPostBegin = lvgl::lv_event_code_t_LV_EVENT_DRAW_POST_BEGIN as u16,
    DrawPost = lvgl::lv_event_code_t_LV_EVENT_DRAW_POST as u16,
    DrawPostEnd = lvgl::lv_event_code_t_LV_EVENT_DRAW_POST_END as u16,
    DrawTaskAdded = lvgl::lv_event_code_t_LV_EVENT_DRAW_TASK_ADDED as u16,
    ValueChanged = lvgl::lv_event_code_t_LV_EVENT_VALUE_CHANGED as u16,
    Insert = lvgl::lv_event_code_t_LV_EVENT_INSERT as u16,
    Refresh = lvgl::lv_event_code_t_LV_EVENT_REFRESH as u16,
    Ready = lvgl::lv_event_code_t_LV_EVENT_READY as u16,
    Cancel = lvgl::lv_event_code_t_LV_EVENT_CANCEL as u16,
    Create = lvgl::lv_event_code_t_LV_EVENT_CREATE as u16,
    Delete = lvgl::lv_event_code_t_LV_EVENT_DELETE as u16,
    ChildChanged = lvgl::lv_event_code_t_LV_EVENT_CHILD_CHANGED as u16,
    ChildCreated = lvgl::lv_event_code_t_LV_EVENT_CHILD_CREATED as u16,
    ChildDeleted = lvgl::lv_event_code_t_LV_EVENT_CHILD_DELETED as u16,
    ScreenUnloadStart = lvgl::lv_event_code_t_LV_EVENT_SCREEN_UNLOAD_START as u16,
    ScreenLoadStart = lvgl::lv_event_code_t_LV_EVENT_SCREEN_LOAD_START as u16,
    ScreenLoaded = lvgl::lv_event_code_t_LV_EVENT_SCREEN_LOADED as u16,
    ScreenUnloaded = lvgl::lv_event_code_t_LV_EVENT_SCREEN_UNLOADED as u16,
    SizeChanged = lvgl::lv_event_code_t_LV_EVENT_SIZE_CHANGED as u16,
    StyleChanged = lvgl::lv_event_code_t_LV_EVENT_STYLE_CHANGED as u16,
    LayoutChanged = lvgl::lv_event_code_t_LV_EVENT_LAYOUT_CHANGED as u16,
    GetSelfSize = lvgl::lv_event_code_t_LV_EVENT_GET_SELF_SIZE as u16,
    InvalidateArea = lvgl::lv_event_code_t_LV_EVENT_INVALIDATE_AREA as u16,
    ResolutionChanged = lvgl::lv_event_code_t_LV_EVENT_RESOLUTION_CHANGED as u16,
    ColorFormatChanged = lvgl::lv_event_code_t_LV_EVENT_COLOR_FORMAT_CHANGED as u16,
    RefreshRequest = lvgl::lv_event_code_t_LV_EVENT_REFR_REQUEST as u16,
    RefreshStart = lvgl::lv_event_code_t_LV_EVENT_REFR_START as u16,
    RefreshReady = lvgl::lv_event_code_t_LV_EVENT_REFR_READY as u16,
    RenderStart = lvgl::lv_event_code_t_LV_EVENT_RENDER_START as u16,
    RenderReady = lvgl::lv_event_code_t_LV_EVENT_RENDER_READY as u16,
    FlushStart = lvgl::lv_event_code_t_LV_EVENT_FLUSH_START as u16,
    FlushFinish = lvgl::lv_event_code_t_LV_EVENT_FLUSH_FINISH as u16,
    FlushWaitStart = lvgl::lv_event_code_t_LV_EVENT_FLUSH_WAIT_START as u16,
    FlushWaitFinish = lvgl::lv_event_code_t_LV_EVENT_FLUSH_WAIT_FINISH as u16,
    VerticalSynchronization = lvgl::lv_event_code_t_LV_EVENT_VSYNC as u16,
    Last = lvgl::lv_event_code_t_LV_EVENT_LAST as u16,
    Custom1 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 1,
    Custom2 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 2,
    CloseRequested = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 3,
    Custom4 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 4,
    Custom5 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 5,
    Custom6 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 6,
    Custom7 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 7,
    Custom8 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 8,
    Custom9 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 9,
    Custom10 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 10,
    Custom11 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 11,
    Custom12 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 12,
    Custom13 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 13,
    Custom14 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 14,
    Custom15 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 15,
    Custom16 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 16,
    Custom17 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 17,
    Custom18 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 18,
    Custom19 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 19,
    Custom20 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 20,
    Custom21 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 21,
    Custom22 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 22,
    Custom23 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 23,
    Custom24 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 24,
    Custom25 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 25,
    Custom26 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 26,
    Custom27 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 27,
    Custom28 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 28,
    Custom29 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 29,
    Custom30 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 30,
    Custom31 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 31,
    Custom32 = lvgl::lv_event_code_t_LV_EVENT_LAST as u16 + 32,
    Preprocess = 0x8000,
}

impl EventKind {
    pub const fn into_lvgl_code(self) -> lvgl::lv_event_code_t {
        self as lvgl::lv_event_code_t
    }

    pub const fn from_lvgl_code(code: lvgl::lv_event_code_t) -> Self {
        match code {
            lvgl::lv_event_code_t_LV_EVENT_ALL => Self::All,
            lvgl::lv_event_code_t_LV_EVENT_PRESSED => Self::Pressed,
            lvgl::lv_event_code_t_LV_EVENT_PRESSING => Self::Pressing,
            lvgl::lv_event_code_t_LV_EVENT_PRESS_LOST => Self::PressLost,
            lvgl::lv_event_code_t_LV_EVENT_SHORT_CLICKED => Self::ShortClicked,
            lvgl::lv_event_code_t_LV_EVENT_SINGLE_CLICKED => Self::SingleClicked,
            lvgl::lv_event_code_t_LV_EVENT_DOUBLE_CLICKED => Self::DoubleClicked,
            lvgl::lv_event_code_t_LV_EVENT_TRIPLE_CLICKED => Self::TripleClicked,
            lvgl::lv_event_code_t_LV_EVENT_LONG_PRESSED => Self::LongPressed,
            lvgl::lv_event_code_t_LV_EVENT_LONG_PRESSED_REPEAT => Self::LongPressedRepeat,
            lvgl::lv_event_code_t_LV_EVENT_CLICKED => Self::Clicked,
            lvgl::lv_event_code_t_LV_EVENT_RELEASED => Self::Released,
            lvgl::lv_event_code_t_LV_EVENT_SCROLL_BEGIN => Self::ScrollBegin,
            lvgl::lv_event_code_t_LV_EVENT_SCROLL_THROW_BEGIN => Self::ScrollThrowBegin,
            lvgl::lv_event_code_t_LV_EVENT_SCROLL_END => Self::ScrollEnd,
            lvgl::lv_event_code_t_LV_EVENT_SCROLL => Self::Scroll,
            lvgl::lv_event_code_t_LV_EVENT_GESTURE => Self::Gesture,
            lvgl::lv_event_code_t_LV_EVENT_KEY => Self::Key,
            lvgl::lv_event_code_t_LV_EVENT_ROTARY => Self::Rotary,
            lvgl::lv_event_code_t_LV_EVENT_FOCUSED => Self::Focused,
            lvgl::lv_event_code_t_LV_EVENT_DEFOCUSED => Self::Defocused,
            lvgl::lv_event_code_t_LV_EVENT_LEAVE => Self::Leave,
            lvgl::lv_event_code_t_LV_EVENT_HIT_TEST => Self::HitTest,
            lvgl::lv_event_code_t_LV_EVENT_INDEV_RESET => Self::InputDeviceReset,
            lvgl::lv_event_code_t_LV_EVENT_HOVER_OVER => Self::HoverOver,
            lvgl::lv_event_code_t_LV_EVENT_HOVER_LEAVE => Self::HoverLeave,
            lvgl::lv_event_code_t_LV_EVENT_COVER_CHECK => Self::CoverCheck,
            lvgl::lv_event_code_t_LV_EVENT_REFR_EXT_DRAW_SIZE => Self::RefreshExtDrawSize,
            lvgl::lv_event_code_t_LV_EVENT_DRAW_MAIN_BEGIN => Self::DrawMainBegin,
            lvgl::lv_event_code_t_LV_EVENT_DRAW_MAIN => Self::DrawMain,
            lvgl::lv_event_code_t_LV_EVENT_DRAW_MAIN_END => Self::DrawMainEnd,
            lvgl::lv_event_code_t_LV_EVENT_DRAW_POST_BEGIN => Self::DrawPostBegin,
            lvgl::lv_event_code_t_LV_EVENT_DRAW_POST => Self::DrawPost,
            lvgl::lv_event_code_t_LV_EVENT_DRAW_POST_END => Self::DrawPostEnd,
            lvgl::lv_event_code_t_LV_EVENT_DRAW_TASK_ADDED => Self::DrawTaskAdded,
            lvgl::lv_event_code_t_LV_EVENT_VALUE_CHANGED => Self::ValueChanged,
            lvgl::lv_event_code_t_LV_EVENT_INSERT => Self::Insert,
            lvgl::lv_event_code_t_LV_EVENT_REFRESH => Self::Refresh,
            lvgl::lv_event_code_t_LV_EVENT_READY => Self::Ready,
            lvgl::lv_event_code_t_LV_EVENT_CANCEL => Self::Cancel,
            lvgl::lv_event_code_t_LV_EVENT_CREATE => Self::Create,
            lvgl::lv_event_code_t_LV_EVENT_DELETE => Self::Delete,
            lvgl::lv_event_code_t_LV_EVENT_CHILD_CHANGED => Self::ChildChanged,
            lvgl::lv_event_code_t_LV_EVENT_CHILD_CREATED => Self::ChildCreated,
            lvgl::lv_event_code_t_LV_EVENT_CHILD_DELETED => Self::ChildDeleted,
            lvgl::lv_event_code_t_LV_EVENT_SCREEN_UNLOAD_START => Self::ScreenUnloadStart,
            lvgl::lv_event_code_t_LV_EVENT_SCREEN_LOAD_START => Self::ScreenLoadStart,
            lvgl::lv_event_code_t_LV_EVENT_SCREEN_LOADED => Self::ScreenLoaded,
            lvgl::lv_event_code_t_LV_EVENT_SCREEN_UNLOADED => Self::ScreenUnloaded,
            lvgl::lv_event_code_t_LV_EVENT_SIZE_CHANGED => Self::SizeChanged,
            lvgl::lv_event_code_t_LV_EVENT_STYLE_CHANGED => Self::StyleChanged,
            lvgl::lv_event_code_t_LV_EVENT_LAYOUT_CHANGED => Self::LayoutChanged,
            lvgl::lv_event_code_t_LV_EVENT_GET_SELF_SIZE => Self::GetSelfSize,
            lvgl::lv_event_code_t_LV_EVENT_INVALIDATE_AREA => Self::InvalidateArea,
            lvgl::lv_event_code_t_LV_EVENT_RESOLUTION_CHANGED => Self::ResolutionChanged,
            lvgl::lv_event_code_t_LV_EVENT_COLOR_FORMAT_CHANGED => Self::ColorFormatChanged,
            lvgl::lv_event_code_t_LV_EVENT_REFR_REQUEST => Self::RefreshRequest,
            lvgl::lv_event_code_t_LV_EVENT_REFR_START => Self::RefreshStart,
            lvgl::lv_event_code_t_LV_EVENT_REFR_READY => Self::RefreshReady,
            lvgl::lv_event_code_t_LV_EVENT_RENDER_START => Self::RenderStart,
            lvgl::lv_event_code_t_LV_EVENT_RENDER_READY => Self::RenderReady,
            lvgl::lv_event_code_t_LV_EVENT_FLUSH_START => Self::FlushStart,
            lvgl::lv_event_code_t_LV_EVENT_FLUSH_FINISH => Self::FlushFinish,
            lvgl::lv_event_code_t_LV_EVENT_FLUSH_WAIT_START => Self::FlushWaitStart,
            lvgl::lv_event_code_t_LV_EVENT_FLUSH_WAIT_FINISH => Self::FlushWaitFinish,
            lvgl::lv_event_code_t_LV_EVENT_VSYNC => Self::VerticalSynchronization,
            lvgl::lv_event_code_t_LV_EVENT_LAST => Self::Last,
            lvgl::lv_event_code_t_LV_EVENT_PREPROCESS => Self::Preprocess,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 1 => Self::Custom1,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 2 => Self::Custom2,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 3 => Self::CloseRequested,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 4 => Self::Custom4,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 5 => Self::Custom5,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 6 => Self::Custom6,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 7 => Self::Custom7,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 8 => Self::Custom8,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 9 => Self::Custom9,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 10 => Self::Custom10,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 11 => Self::Custom11,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 12 => Self::Custom12,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 13 => Self::Custom13,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 14 => Self::Custom14,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 15 => Self::Custom15,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 16 => Self::Custom16,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 17 => Self::Custom17,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 18 => Self::Custom18,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 19 => Self::Custom19,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 20 => Self::Custom20,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 21 => Self::Custom21,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 22 => Self::Custom22,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 23 => Self::Custom23,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 24 => Self::Custom24,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 25 => Self::Custom25,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 26 => Self::Custom26,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 27 => Self::Custom27,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 28 => Self::Custom28,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 29 => Self::Custom29,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 30 => Self::Custom30,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 31 => Self::Custom31,
            code if code == lvgl::lv_event_code_t_LV_EVENT_LAST + 32 => Self::Custom32,
            _ => Self::Last,
        }
    }
}

impl From<EventKind> for lvgl::lv_event_code_t {
    fn from(code: EventKind) -> Self {
        code.into_lvgl_code()
    }
}

impl From<lvgl::lv_event_code_t> for EventKind {
    fn from(code: lvgl::lv_event_code_t) -> Self {
        EventKind::from_lvgl_code(code)
    }
}

#[cfg(test)]
mod tests {
    use super::{Event, EventKind};
    use core::{mem::size_of, ptr};

    #[test]
    fn a_queue_slot_holds_one_payload() {
        // 16 bytes on a 32-bit target, 24 bytes on a 64-bit target.
        assert!(size_of::<Option<Event>>() <= size_of::<usize>() + 16);
    }

    #[test]
    fn a_pointer_position_is_limited_to_its_range() {
        let mut event = Event::new(EventKind::Pressed, ptr::null_mut(), None);
        event.set_pointer([-40_000, 40_000, 320, 240]);
        assert_eq!(event.pointer(), Some([-32_768, 32_767, 320, 240]));
        assert_eq!(event.key(), None);
    }

    #[test]
    fn a_cleared_target_matches_no_candidate() {
        let cleared = Event::new(EventKind::Pressed, ptr::null_mut(), None);
        assert!(!cleared.is_target(ptr::null()));

        let mut object = 0u8;
        let address = (&raw mut object).cast();
        assert!(!cleared.is_target(address));
        assert!(Event::new(EventKind::Pressed, address, None).is_target(address));
        // A cleared target is never searched for, even in an invalid tree.
        assert_eq!(unsafe { cleared.find_target_in(address) }, None);
    }
}
