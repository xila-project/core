//! Fixed-capacity event ring owned by each window.
//!
//! The ring lives inline in the window object, so it never allocates, never
//! grows and never fragments a heap, however many events a burst produces.
//! Overflow is resolved by the policy documented on [`EventQueue`].

use crate::{Event, EventKind, event::Payload, input::Key, lvgl};
use core::ptr;

/// Regular event slots. A pending close request uses a separate slot.
pub const WINDOW_EVENT_QUEUE_CAPACITY: usize = 16;

// One extra slot belongs to the pending close request.
const RING_CAPACITY: usize = WINDOW_EVENT_QUEUE_CAPACITY + 1;

/// Slots kept for the rest of each accepted press. A short press ends with
/// `Released`, `ShortClicked`, one of `SingleClicked`, `DoubleClicked` or
/// `TripleClicked`, and `Clicked`; a long press sends `LongPressed`,
/// `Released` and `Clicked`; a lost press ends with `PressLost`.
const PRESS_END_RESERVATION: u8 = 4;

/// Input devices whose current press, accepted or rejected, the queue
/// follows at once.
const PRESS_TRACKING_CAPACITY: usize = 4;

/// Minimum time between two loss reports, in LVGL ticks (milliseconds).
pub(crate) const LOSS_REPORT_INTERVAL: u32 = 1000;

// Indices are stored as `u8`.
const _: () = assert!(WINDOW_EVENT_QUEUE_CAPACITY > 0 && RING_CAPACITY <= u8::MAX as usize);
// A pointer press and a keypad press fit with their whole ends, and room
// remains for other events.
const _: () = assert!(2 * (PRESS_END_RESERVATION as usize + 1) < WINDOW_EVENT_QUEUE_CAPACITY);

/// The LVGL input device that sent an event, compared by address only. Null
/// for events sent by code.
pub(crate) type InputDevice = *const lvgl::lv_indev_t;

/// What [`EventQueue::push`] did with an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PushOutcome {
    /// The event was appended.
    Queued,
    /// The event merged with a queued event.
    Coalesced,
    /// The event was appended after evicting the oldest evictable event.
    EvictedOldest,
    /// The event was rejected.
    Dropped,
}

impl PushOutcome {
    /// Whether an event was lost: evicted or rejected.
    pub(crate) const fn lost_an_event(self) -> bool {
        matches!(self, Self::EvictedOldest | Self::Dropped)
    }
}

/// Events lost since the previous report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LossReport {
    /// Events lost since the previous report.
    pub lost: u32,
    /// Events lost since the queue was created.
    pub total: u32,
}

/// How much an event may be sacrificed when the queue is full, from the
/// least to the most important. An arrival only evicts events of its own tier
/// or a less important one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Tier {
    /// Notifications no consumer depends on: evicted first.
    Low,
    /// Pointer moves and press repeats: coalescible, and soon superseded by
    /// the next move or by the end of the press.
    Transient,
    /// `Key` events of characters. A burst of typed text (a barcode reader,
    /// injected text) must not take the room of the press or the action that
    /// follows it, and the text widget keeps the text.
    Character,
    /// State changes: coalescible, and the latest one per target must reach
    /// the consumer, which reads the new state when it handles it.
    State,
    /// Input other than characters, focus and window lifecycle events: never
    /// evicted, never reordered.
    Lifecycle,
}

impl Tier {
    /// Whether a newer event replaces the queued one of the same kind and
    /// target ("latest wins").
    const fn coalesces(self) -> bool {
        matches!(self, Self::Transient | Self::State)
    }
}

const fn tier(kind: EventKind) -> Tier {
    match kind {
        EventKind::Scroll
        | EventKind::ScrollBegin
        | EventKind::ScrollThrowBegin
        | EventKind::ScrollEnd
        | EventKind::LayoutChanged
        | EventKind::GetSelfSize
        | EventKind::HoverOver
        | EventKind::HoverLeave
        | EventKind::HitTest
        | EventKind::CoverCheck
        | EventKind::RefreshExtDrawSize
        | EventKind::DrawMainBegin
        | EventKind::DrawMain
        | EventKind::DrawMainEnd
        | EventKind::DrawPostBegin
        | EventKind::DrawPost
        | EventKind::DrawPostEnd
        | EventKind::DrawTaskAdded
        | EventKind::InvalidateArea
        | EventKind::Refresh
        | EventKind::Create
        | EventKind::Insert
        | EventKind::Delete => Tier::Low,
        EventKind::Pressing | EventKind::LongPressedRepeat => Tier::Transient,
        EventKind::ValueChanged | EventKind::SizeChanged | EventKind::StyleChanged => Tier::State,
        _ => Tier::Lifecycle,
    }
}

/// The tier of a queued or arriving event: [`tier`] of its kind, except for
/// the `Key` event of a character.
const fn event_tier(event: &Event) -> Tier {
    match event.payload {
        Payload::Key(Key::Character(_)) => Tier::Character,
        _ => tier(event.code),
    }
}

/// Whether the window must tell which input device sent an event of `kind`:
/// it takes part in a press, or it reports that a device was reset.
pub(crate) const fn carries_input_device(kind: EventKind) -> bool {
    press_role(kind).is_some() || matches!(kind, EventKind::InputDeviceReset)
}

/// The part an event plays in a press, from `Pressed` to its last click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PressRole {
    Start,
    /// Movement and repeats: coalescible, so they need no reserved slot.
    Progress,
    LongPress,
    Release,
    Lost,
    Click,
    Final,
}

/// Whether `kind` starts or ends a press, or marks one of its steps: every
/// press event except the coalescible moves and repeats.
const fn is_press_boundary(kind: EventKind) -> bool {
    !matches!(press_role(kind), None | Some(PressRole::Progress))
}

const fn press_role(kind: EventKind) -> Option<PressRole> {
    match kind {
        EventKind::Pressed => Some(PressRole::Start),
        EventKind::Pressing | EventKind::LongPressedRepeat => Some(PressRole::Progress),
        EventKind::LongPressed => Some(PressRole::LongPress),
        EventKind::Released => Some(PressRole::Release),
        EventKind::PressLost => Some(PressRole::Lost),
        EventKind::ShortClicked
        | EventKind::SingleClicked
        | EventKind::DoubleClicked
        | EventKind::TripleClicked => Some(PressRole::Click),
        EventKind::Clicked => Some(PressRole::Final),
        _ => None,
    }
}

/// The current press of an input device, followed from its `Pressed` event
/// to its end.
#[derive(Debug, Clone, Copy)]
struct PressGroup {
    device: InputDevice,
    /// The pressed widget. A keypad may end the press on another one: the
    /// widget focused when the key is released.
    target: *mut lvgl::lv_obj_t,
    /// Whether `Pressed` was queued. The rest of a rejected press is dropped.
    accepted: bool,
    /// Whether `Released` arrived: only clicks can follow.
    released: bool,
    /// Slots still reserved for the end of an accepted press.
    reserved: u8,
}

impl PressGroup {
    const EMPTY: Self = Self {
        device: ptr::null(),
        target: ptr::null_mut(),
        accepted: false,
        released: false,
        reserved: 0,
    };
}

/// Bounded queue of window events in arrival order.
///
/// Regular events fall in five tiers, from the least to the most important:
///
/// - low: the scroll family, layout changes, hover, hit tests, drawing
///   notifications, `Insert` and `Delete`;
/// - transient: `Pressing` and `LongPressedRepeat`;
/// - character: `Key` events of characters;
/// - state: `ValueChanged`, `SizeChanged` and `StyleChanged`;
/// - lifecycle: everything else, such as presses, releases, clicks, named
///   keys (`Enter`, arrows), focus changes, `Ready` and `Cancel`.
///
/// One slot is reserved for `CloseRequested`. It keeps its place in arrival
/// order. Further close requests merge into the pending request until it is
/// popped.
///
/// Transient and state events are "latest wins": a newer one replaces the
/// queued event of the same kind and target and moves to the back, unless a
/// lifecycle event for that target lies between them. The input device does
/// not take part in the match: the moves and value changes that two devices
/// make on one widget merge into the latest one. Consumers read the widget's
/// current state, and events carry no device, which would cost a word per
/// slot. A newer event without a pointer position (a keypad
/// `Pressing`) keeps the position of the event it replaces.
///
/// When the queue is full, an arrival evicts the oldest low event, or else the
/// oldest transient event, or else the oldest character, or else the oldest
/// state event, but never an event more important than itself. A character
/// does not evict a character, so the queue keeps the first ones of a burst.
/// Lifecycle events are never evicted or reordered. An arrival that finds
/// nothing to evict is rejected.
///
/// Presses are followed per input device (press events sent by code, without
/// one, are queued by tier only). A `Pressed` event is accepted only
/// with room for the rest of its press (`LongPressed`, `Released` or
/// `PressLost`, then the clicks), which stays reserved until those events
/// arrive, the device presses again, is reset, or the window learns that it
/// was released or deleted ([`EventQueue::forget_ended_presses`]). Other
/// lifecycle events cannot take that room. When a `Pressed` event is
/// rejected, the rest of that press is dropped as well: the queue never drops
/// a `Pressed` event while keeping the end of its press.
///
/// Every evicted or rejected event is counted, and
/// [`EventQueue::take_loss_report`] summarizes the losses at most once per
/// [`LOSS_REPORT_INTERVAL`].
pub(crate) struct EventQueue {
    slots: [Option<Event>; RING_CAPACITY],
    head: u8,
    length: u8,
    close_requested: bool,
    /// Number of valid entries at the start of `presses`, oldest first.
    press_count: u8,
    presses: [PressGroup; PRESS_TRACKING_CAPACITY],
    dropped: u32,
    unreported: u32,
    last_report: Option<u32>,
}

impl EventQueue {
    pub(crate) const fn new() -> Self {
        Self {
            slots: [const { None }; RING_CAPACITY],
            head: 0,
            length: 0,
            close_requested: false,
            press_count: 0,
            presses: [PressGroup::EMPTY; PRESS_TRACKING_CAPACITY],
            dropped: 0,
            unreported: 0,
            last_report: None,
        }
    }

    pub(crate) const fn len(&self) -> usize {
        self.length as usize
    }

    pub(crate) const fn is_empty(&self) -> bool {
        self.length == 0
    }

    fn is_full(&self) -> bool {
        self.len() - usize::from(self.close_requested) == WINDOW_EVENT_QUEUE_CAPACITY
    }

    pub(crate) const fn has_close_request(&self) -> bool {
        self.close_requested
    }

    /// Whether a press is followed: its target must be forgotten when it dies.
    pub(crate) const fn follows_presses(&self) -> bool {
        self.press_count > 0
    }

    /// Number of events lost to overflow since creation, including rejections
    /// and evictions.
    pub(crate) const fn dropped(&self) -> u32 {
        self.dropped
    }

    /// Whether losses happened since the last report.
    pub(crate) const fn has_unreported_losses(&self) -> bool {
        self.unreported > 0
    }

    /// Summarize the losses since the last report, unless there were none or
    /// the last report is less than [`LOSS_REPORT_INTERVAL`] ticks old. `now`
    /// is the current LVGL tick.
    pub(crate) fn take_loss_report(&mut self, now: u32) -> Option<LossReport> {
        if self.unreported == 0 {
            return None;
        }
        if let Some(last) = self.last_report
            && now.wrapping_sub(last) < LOSS_REPORT_INTERVAL
        {
            return None;
        }
        self.last_report = Some(now);
        Some(LossReport {
            lost: core::mem::take(&mut self.unreported),
            total: self.dropped,
        })
    }

    /// Append an event that `device` sent, according to the queue's overflow
    /// policy. `device` only matters for press events and device resets (see
    /// [`carries_input_device`]). Press events sent by code, without a device,
    /// are queued by tier only: nothing ends such a press reliably.
    pub(crate) fn push(&mut self, event: Event, device: InputDevice) -> PushOutcome {
        if event.code == EventKind::CloseRequested {
            if self.close_requested {
                return PushOutcome::Coalesced;
            }
            self.append(event);
            self.close_requested = true;
            return PushOutcome::Queued;
        }
        if event.code == EventKind::InputDeviceReset && !device.is_null() {
            // LVGL forgot the widget the device pressed: it never ends that
            // press, and a new press starts if the device is still held.
            self.forget_presses(|group| group.device == device);
        }
        let Some(role) = press_role(event.code).filter(|_| !device.is_null()) else {
            return self.insert(event, false);
        };
        if role == PressRole::Start {
            return self.push_press(event, device);
        }
        // LVGL sends the rest of a press from the same device, possibly to
        // another widget: a keypad releases on the focused widget.
        let Some(index) = self.press_index(device) else {
            return self.insert(event, false);
        };

        let group = &mut self.presses[index];
        let accepted = group.accepted;
        let uses_reservation = accepted && role != PressRole::Progress && group.reserved > 0;
        if uses_reservation {
            group.reserved -= 1;
        }
        match role {
            PressRole::Release => group.released = true,
            PressRole::Lost | PressRole::Final => self.forget_press(index),
            _ => {}
        }

        if accepted {
            self.insert(event, uses_reservation)
        } else {
            self.lose()
        }
    }

    fn push_press(&mut self, event: Event, device: InputDevice) -> PushOutcome {
        // A device presses one widget at a time, so a new press ends its
        // previous one, even one LVGL never ended (an encoder long press that
        // leaves edit mode, or a widget disabled while pressed). LVGL also
        // sends a release and its clicks back to back, so a new press means
        // every released press has ended.
        self.forget_presses(|group| group.released || group.device == device);

        let accepted =
            self.lifecycle_count() + 1 + self.reserved() + PRESS_END_RESERVATION as usize
                <= WINDOW_EVENT_QUEUE_CAPACITY;
        self.follow_press(PressGroup {
            device,
            target: event.target,
            accepted,
            released: false,
            reserved: if accepted { PRESS_END_RESERVATION } else { 0 },
        });
        if accepted {
            self.insert(event, false)
        } else {
            self.lose()
        }
    }

    /// Queue `event` by its tier. `uses_reservation` means a slot reserved
    /// for the end of its press was just released for it.
    fn insert(&mut self, mut event: Event, uses_reservation: bool) -> PushOutcome {
        let tier = event_tier(&event);
        if tier.coalesces()
            && let Some(index) = self.superseded_by(&event)
        {
            // A keypad `Pressing` carries no position: it must not erase the
            // position of a pointer drag on the same widget.
            if event.payload == Payload::Empty
                && let Some(queued) = self.get(index)
            {
                event.payload = queued.payload;
            }
            self.remove(index);
            self.append(event);
            return PushOutcome::Coalesced;
        }
        // Lifecycle events never take the room reserved for press ends.
        if tier == Tier::Lifecycle
            && !uses_reservation
            && self.lifecycle_count() + self.reserved() >= WINDOW_EVENT_QUEUE_CAPACITY
        {
            return self.lose();
        }
        if !self.is_full() {
            self.append(event);
            return PushOutcome::Queued;
        }

        let victim = [Tier::Low, Tier::Transient, Tier::Character, Tier::State]
            .into_iter()
            .take_while(|candidate| {
                *candidate < tier || (*candidate == tier && tier != Tier::Character)
            })
            .find_map(|candidate| self.oldest(candidate));
        match victim {
            Some(index) => {
                self.remove(index);
                self.append(event);
                self.lose();
                PushOutcome::EvictedOldest
            }
            None => self.lose(),
        }
    }

    pub(crate) fn front(&self) -> Option<&Event> {
        self.get(0)
    }

    pub(crate) fn pop_front(&mut self) -> Option<Event> {
        if self.is_empty() {
            return None;
        }
        let event = self.slots[self.head as usize].take();
        self.head = self.physical(1) as u8;
        self.length -= 1;
        if event
            .as_ref()
            .is_some_and(|event| event.code == EventKind::CloseRequested)
        {
            self.close_requested = false;
        }
        event
    }

    /// Forget the press of every input device that `may_continue` rejects:
    /// LVGL will send nothing more for that press. The window rejects a device
    /// that is released or deleted, unless LVGL is reading it right now.
    /// Forgetting an accepted press gives its reservation back, and
    /// forgetting a rejected one is safe because its end was already sent.
    /// `may_continue` must only compare the address: the device may already
    /// be deleted.
    pub(crate) fn forget_ended_presses(
        &mut self,
        mut may_continue: impl FnMut(InputDevice) -> bool,
    ) {
        self.forget_presses(|group| !may_continue(group.device));
    }

    /// Remove every event aimed at `target`, preserving the order of the rest,
    /// and give up the reservation of an accepted press of `target`. Press
    /// boundaries and close requests keep a null target. This preserves the
    /// close request and keeps the start and end of a press paired when a
    /// keypad ends its press on another widget. This method only compares
    /// addresses.
    pub(crate) fn discard_target(&mut self, target: *mut lvgl::lv_obj_t) {
        let mut kept = 0;
        for index in 0..self.len() {
            let source = self.physical(index);
            let Some(mut event) = self.slots[source].take() else {
                continue;
            };
            let discarded = event.target == target;
            if discarded {
                event.target = ptr::null_mut();
            }
            if !discarded
                || is_press_boundary(event.code)
                || event.code == EventKind::CloseRequested
            {
                let destination = self.physical(kept);
                self.slots[destination] = Some(event);
                kept += 1;
            }
        }
        self.length = kept as u8;
        self.forget_accepted_presses(|pressed| pressed == target);
    }

    /// Keep every event but null the ones aimed at `target`, and give up the
    /// reservation of an accepted press of `target`.
    /// Only compares addresses; never dereferences `target`.
    pub(crate) fn clear_target(&mut self, target: *mut lvgl::lv_obj_t) {
        for event in self.slots.iter_mut().flatten() {
            if event.target == target {
                event.target = ptr::null_mut();
            }
        }
        self.forget_accepted_presses(|pressed| pressed == target);
    }

    /// Null the target of every event whose target `is_live` rejects, keep
    /// the events, and give up the reservations of accepted presses of
    /// rejected targets. `is_live` is called once per distinct run of targets
    /// and once per accepted press, and must only compare the address; the
    /// targets may already be deleted.
    pub(crate) fn clear_dead_targets(
        &mut self,
        mut is_live: impl FnMut(*mut lvgl::lv_obj_t) -> bool,
    ) {
        let mut last = (ptr::null_mut(), true);
        for event in self.slots.iter_mut().flatten() {
            if event.target.is_null() {
                continue;
            }
            if last.0 != event.target {
                last = (event.target, is_live(event.target));
            }
            if !last.1 {
                event.target = ptr::null_mut();
            }
        }
        self.forget_accepted_presses(|pressed| !is_live(pressed));
    }

    /// Forget the accepted presses whose widget `is_gone`. Forgetting one
    /// only gives up its reservation. A rejected press is kept: its device
    /// may still end it on another widget, and that end must be dropped.
    fn forget_accepted_presses(&mut self, mut is_gone: impl FnMut(*mut lvgl::lv_obj_t) -> bool) {
        self.forget_presses(|group| group.accepted && is_gone(group.target));
    }

    fn lose(&mut self) -> PushOutcome {
        self.dropped = self.dropped.saturating_add(1);
        self.unreported = self.unreported.saturating_add(1);
        PushOutcome::Dropped
    }

    /// The queued event that `event` supersedes: the newest one of the same
    /// kind and target, unless a lifecycle event for that target follows it.
    fn superseded_by(&self, event: &Event) -> Option<usize> {
        for index in (0..self.len()).rev() {
            let queued = self.get(index)?;
            if queued.target != event.target {
                continue;
            }
            if queued.code == event.code {
                return Some(index);
            }
            if event_tier(queued) == Tier::Lifecycle {
                return None;
            }
        }
        None
    }

    fn oldest(&self, wanted: Tier) -> Option<usize> {
        (0..self.len()).find(|&index| {
            self.get(index)
                .is_some_and(|event| event_tier(event) == wanted)
        })
    }

    fn lifecycle_count(&self) -> usize {
        (0..self.len())
            .filter(|&index| {
                self.get(index).is_some_and(|event| {
                    event.code != EventKind::CloseRequested && event_tier(event) == Tier::Lifecycle
                })
            })
            .count()
    }

    fn reserved(&self) -> usize {
        self.followed_presses()
            .iter()
            .map(|group| group.reserved as usize)
            .sum()
    }

    fn followed_presses(&self) -> &[PressGroup] {
        &self.presses[..self.press_count as usize]
    }

    fn press_index(&self, device: InputDevice) -> Option<usize> {
        self.followed_presses()
            .iter()
            .position(|group| group.device == device)
    }

    /// Start following a press. With more than [`PRESS_TRACKING_CAPACITY`]
    /// input devices pressing at once, this makes room by forgetting the
    /// oldest accepted press, or else the oldest press; only the latter can
    /// let the end of a rejected press through.
    fn follow_press(&mut self, group: PressGroup) {
        if self.press_count as usize == PRESS_TRACKING_CAPACITY {
            let index = self
                .followed_presses()
                .iter()
                .position(|group| group.accepted)
                .unwrap_or(0);
            self.forget_press(index);
        }
        self.presses[self.press_count as usize] = group;
        self.press_count += 1;
    }

    fn forget_press(&mut self, index: usize) {
        let count = self.press_count as usize;
        self.presses.copy_within(index + 1..count, index);
        self.presses[count - 1] = PressGroup::EMPTY;
        self.press_count -= 1;
    }

    fn forget_presses(&mut self, mut forget: impl FnMut(&PressGroup) -> bool) {
        let mut index = 0;
        while index < self.press_count as usize {
            if forget(&self.presses[index]) {
                self.forget_press(index);
            } else {
                index += 1;
            }
        }
    }

    fn physical(&self, index: usize) -> usize {
        (self.head as usize + index) % RING_CAPACITY
    }

    fn get(&self, index: usize) -> Option<&Event> {
        if index < self.len() {
            self.slots[self.physical(index)].as_ref()
        } else {
            None
        }
    }

    /// Append to the ring. The caller checks whether the event has room.
    fn append(&mut self, event: Event) {
        let slot = self.physical(self.len());
        self.slots[slot] = Some(event);
        self.length += 1;
    }

    /// Remove the event at logical `index`, shifting later events forward.
    fn remove(&mut self, index: usize) {
        if index == 0 {
            self.pop_front();
            return;
        }
        for position in index..self.len() - 1 {
            let (from, to) = (self.physical(position + 1), self.physical(position));
            self.slots[to] = self.slots[from].take();
        }
        let last = self.physical(self.len() - 1);
        self.slots[last] = None;
        self.length -= 1;
    }
}

impl Default for EventQueue {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
