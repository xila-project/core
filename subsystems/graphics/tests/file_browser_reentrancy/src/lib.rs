//! A reduced model of the aliasing pattern of the file browser (`file_browser.rs` in
//! `xila-graphics`), small enough to run under Miri.
//!
//! `xila-graphics` links LVGL, which Miri cannot run. LVGL sends events to the handler of a
//! browser part before the call that caused them returns. The handler reaches the browser through
//! the object pointer that LVGL keeps, not through the reference of the function that made the
//! call. This model keeps that structure and replaces LVGL with [`Host`]:
//!
//! - [`Browser`] has an `object` that [`Host`] writes through its own pointer, a `state` that only
//!   [`Anchor::with`] borrows, and a `busy` flag outside the state.
//! - Every field of [`Browser`] is interior mutable, so a shared reference to the browser can
//!   stay alive while another pointer writes it. No method takes `&mut Browser`.
//! - A method sets the busy flag, copies what it needs out of the state, ends the borrow, calls
//!   [`Host::call`] and borrows again. The handler reads the busy flag first and returns when it
//!   is set, without a reference to the state.
//!
//! The tests run under `cargo miri test`, with Stacked Borrows and with Tree Borrows. With the
//! feature `unsound_examples`, the crate also holds models of the earlier patterns. Miri reports
//! undefined behaviour for each of them.

use std::{
    cell::{Cell, UnsafeCell},
    mem,
    ptr::NonNull,
};

/// Stands for `lv_obj_t`: bytes that [`Host`] writes through its own pointer.
pub type Object = u32;

/// The event handler. It gets the host and the object pointer that the host keeps.
pub type Handler = unsafe fn(&Host, *mut Object);

/// Stands for LVGL. It keeps the pointer of the object and the handler, and sends an event to the
/// handler before a call returns.
pub struct Host {
    object: Cell<*mut Object>,
    handler: Cell<Option<Handler>>,
    /// The number of events sent.
    pub events: Cell<u32>,
    /// The number of events that the handler ignored because the browser was busy.
    pub ignored: Cell<u32>,
}

impl Default for Host {
    fn default() -> Self {
        Self {
            object: Cell::new(std::ptr::null_mut()),
            handler: Cell::new(Some(handle as Handler)),
            events: Cell::new(0),
            ignored: Cell::new(0),
        }
    }
}

impl Host {
    /// Replace the handler.
    pub fn set_handler(&self, handler: Handler) {
        self.handler.set(Some(handler));
    }

    /// A call into LVGL: write the object through the pointer that the host keeps, then send an
    /// event to the handler.
    ///
    /// # Safety
    /// The browser must be live.
    pub unsafe fn call(&self) {
        // SAFETY: the host keeps the pointer from the creation of the browser.
        unsafe { *self.object.get() += 1 };
        self.events.set(self.events.get() + 1);
        if let Some(handler) = self.handler.get() {
            // SAFETY: the object is live.
            unsafe { handler(self, self.object.get()) };
        }
    }
}

/// The data that hangs on the object.
#[derive(Default)]
pub struct State {
    pub entries: Vec<u32>,
    pub first: usize,
    pub selected: Option<usize>,
    /// The number of events that the handler processed.
    pub handled: u32,
    /// Called when the state drops. It stands for the LVGL calls of `ModalFocus::release`.
    pub on_drop: Option<Box<dyn FnOnce()>>,
}

impl Drop for State {
    fn drop(&mut self) {
        if let Some(on_drop) = self.on_drop.take() {
            on_drop();
        }
    }
}

/// Stands for `FileBrowser`. Every field is interior mutable.
#[repr(C)]
pub struct Browser {
    object: UnsafeCell<Object>,
    state: UnsafeCell<Option<Box<State>>>,
    busy: Cell<bool>,
}

/// A pointer to one live browser. It creates no reference.
#[derive(Clone, Copy)]
pub struct Anchor(pub NonNull<Browser>);

/// Clears the busy flag when it drops.
pub struct Busy(Anchor);

impl Drop for Busy {
    fn drop(&mut self) {
        // SAFETY: the reference covers the `busy` field only and lasts for this call.
        unsafe { (*self.0.0.as_ptr()).busy.set(false) }
    }
}

impl Anchor {
    /// Lend the state to `access`, which must not call the host.
    pub fn with<R>(self, access: impl FnOnce(&mut State) -> R) -> Option<R> {
        // SAFETY: the slot is an `UnsafeCell` of a live browser. Only this function and the
        // accessors read or write it, and none runs while `access` runs, because `access` does
        // not call the host.
        let slot = unsafe { &mut *UnsafeCell::raw_get(&raw const (*self.0.as_ptr()).state) };
        slot.as_deref_mut().map(access)
    }

    /// Set the busy flag; `None` when it was set.
    pub fn enter(self) -> Option<Busy> {
        // SAFETY: the reference covers the `busy` field only and lasts for this call.
        let was_busy = unsafe { (*self.0.as_ptr()).busy.replace(true) };
        // The guard exists only when this call set the flag: a guard that is dropped clears it.
        if was_busy { None } else { Some(Busy(self)) }
    }

    /// Remove the state from the browser.
    pub fn take_state(self) -> Option<Box<State>> {
        // SAFETY: as in `with`; the reference lasts for this call.
        unsafe { (*UnsafeCell::raw_get(&raw const (*self.0.as_ptr()).state)).take() }
    }
}

/// The handler. It reads the busy flag first.
///
/// # Safety
/// `object` must be the pointer that the host keeps for a live browser.
unsafe fn handle(host: &Host, object: *mut Object) {
    let Some(browser) = NonNull::new(object.cast::<Browser>()) else {
        return;
    };
    let anchor = Anchor(browser);
    let Some(_busy) = anchor.enter() else {
        host.ignored.set(host.ignored.get() + 1);
        return;
    };
    let Some(selected) = anchor.with(|state| {
        state.handled += 1;
        state.selected
    }) else {
        return;
    };
    // SAFETY: the browser is live and no reference to its state exists.
    unsafe { host.call() };
    anchor.with(|state| state.selected = Some(selected.map_or(0, |index| index + 1)));
}

impl Browser {
    /// Create a browser on the heap and give its object pointer to `host`.
    pub fn create(host: &Host) -> NonNull<Self> {
        let browser = NonNull::from(Box::leak(Box::new(Self {
            object: UnsafeCell::new(0),
            state: UnsafeCell::new(None),
            busy: Cell::new(false),
        })));
        host.object.set(browser.as_ptr().cast());
        Anchor(browser).install(State::default());
        browser
    }

    /// Delete the browser, as `lv_obj_delete` does.
    ///
    /// # Safety
    /// `browser` must come from [`Browser::create`] and must not be used afterwards.
    pub unsafe fn delete(host: &Host, browser: NonNull<Self>) {
        // The state leaves the slot first: dropping it calls the host.
        drop(Anchor(browser).take_state());
        // SAFETY: the caller guarantees a live allocation from `create`.
        drop(unsafe { Box::from_raw(browser.as_ptr()) });
        host.object.set(std::ptr::null_mut());
    }

    /// The state, valid until the next call that changes the browser.
    pub fn state(&self) -> Option<&State> {
        // SAFETY: the state is borrowed mutably only inside `Anchor::with`.
        unsafe { (*self.state.get()).as_deref() }
    }

    /// Replace the entries. Mirrors `FileBrowser::reset`: the receiver is shared, the borrow of
    /// the state ends before the call and starts again after it.
    pub fn reset(&self, host: &Host, entries: u32) -> bool {
        let anchor = Anchor(NonNull::from(self));
        let Some(_busy) = anchor.enter() else {
            return false;
        };
        let Some(count) = anchor.with(|state| {
            state.entries = (0..entries).collect();
            state.first = 0;
            state.selected = None;
            state.entries.len()
        }) else {
            return false;
        };
        // SAFETY: the browser is live; no reference to its state exists.
        unsafe { host.call() };
        anchor.with(|state| state.first = count.min(1));
        true
    }

    /// Release what the state owns, as `finish` does: the value leaves the state before the host
    /// call, and the state keeps an empty value.
    pub fn finish(&self, host: &Host) {
        let anchor = Anchor(NonNull::from(self));
        let Some(_busy) = anchor.enter() else {
            return;
        };
        let Some(entries) = anchor.with(|state| mem::take(&mut state.entries)) else {
            return;
        };
        // SAFETY: as in `reset`.
        unsafe { host.call() };
        drop(entries);
        anchor.with(|state| state.selected = None);
    }
}

impl Anchor {
    fn install(self, state: State) {
        // SAFETY: as in `with`; the slot is written once, before any call.
        unsafe { *UnsafeCell::raw_get(&raw const (*self.0.as_ptr()).state) = Some(Box::new(state)) }
    }
}

/// Models of the earlier patterns. Miri reports undefined behaviour for each of them.
#[cfg(feature = "unsound_examples")]
pub mod unsound {
    use super::*;

    /// The earlier `reset`: `&mut self` for the whole call. The handler reads `busy` through the
    /// object pointer, which `&mut self` forbids while the call runs.
    pub fn reset_with_unique_receiver(browser: &mut Browser, host: &Host) {
        browser.busy.set(true);
        // SAFETY: none. This is the example of undefined behaviour.
        unsafe { host.call() };
        browser.busy.set(false);
    }

    /// The earlier handler path: a mutable reference to the state across the host call, while the
    /// handler creates a reference to the same state before it checks anything.
    pub fn state_borrow_across_call(browser: &Browser, host: &Host) {
        host.set_handler(handler_that_reads_the_state);
        let anchor = Anchor(NonNull::from(browser));
        // SAFETY: none. The reference lives across the host call.
        let state = unsafe { &mut *UnsafeCell::raw_get(&raw const (*anchor.0.as_ptr()).state) }
            .as_deref_mut()
            .unwrap();
        state.first = 1;
        // SAFETY: none. This is the example of undefined behaviour.
        unsafe { host.call() };
        state.first = 2;
    }

    unsafe fn handler_that_reads_the_state(_: &Host, object: *mut Object) {
        let anchor = Anchor(NonNull::new(object.cast::<Browser>()).unwrap());
        // The handler creates a reference to the state, even to return early.
        let _ = anchor.with(|state| state.first);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (Box<Host>, NonNull<Browser>) {
        let host = Box::<Host>::default();
        let browser = Browser::create(&host);
        (host, browser)
    }

    #[test]
    fn a_method_call_ignores_the_event_that_it_sends() {
        let (host, browser) = setup();
        let host = &*host;
        // SAFETY: the browser is live and every field is interior mutable.
        let this = unsafe { browser.as_ref() };
        assert!(this.reset(host, 20));
        assert_eq!((host.events.get(), host.ignored.get()), (1, 1));
        let state = this.state().unwrap();
        assert_eq!(
            (state.entries.len(), state.first, state.handled),
            (20, 1, 0)
        );
        // SAFETY: the browser came from `create`.
        unsafe { Browser::delete(host, browser) };
    }

    #[test]
    fn a_handler_that_runs_at_rest_ignores_the_event_that_it_sends() {
        let (host, browser) = setup();
        let host = &*host;
        // LVGL sends an event without a call of the browser.
        // SAFETY: the browser is live.
        unsafe { host.call() };
        // One event from outside, one from the handler. The second one is ignored.
        assert_eq!((host.events.get(), host.ignored.get()), (2, 1));
        // SAFETY: as above.
        let state = unsafe { browser.as_ref() }.state().unwrap();
        assert_eq!((state.handled, state.selected), (1, Some(0)));
        // SAFETY: the browser came from `create`.
        unsafe { Browser::delete(host, browser) };
    }

    #[test]
    fn methods_keep_the_state_between_calls() {
        let (host, browser) = setup();
        let host = &*host;
        // SAFETY: the browser is live.
        let this = unsafe { browser.as_ref() };
        for round in 1..=3 {
            assert!(this.reset(host, round * 4));
            unsafe { host.call() };
            this.finish(host);
            let state = this.state().unwrap();
            assert!(state.entries.is_empty());
            assert_eq!(state.selected, None);
        }
        // Per round: one event from `reset`, two from the call at rest and one from `finish`.
        assert_eq!((host.events.get(), host.ignored.get()), (12, 9));
        // SAFETY: the browser came from `create`.
        unsafe { Browser::delete(host, browser) };
    }

    #[test]
    fn a_nested_call_while_busy_returns_without_effect() {
        let (host, browser) = setup();
        let host = &*host;
        // SAFETY: the browser is live.
        let this = unsafe { browser.as_ref() };
        let anchor = Anchor(browser);
        let busy = anchor.enter().unwrap();
        assert!(!this.reset(host, 5));
        assert!(anchor.enter().is_none());
        drop(busy);
        assert!(this.reset(host, 5));
        // SAFETY: the browser came from `create`.
        unsafe { Browser::delete(host, browser) };
    }

    #[test]
    fn deleting_the_browser_sends_events_after_the_state_left_its_slot() {
        let (host, browser) = setup();
        let host = &*host;
        let host_pointer = host as *const Host;
        Anchor(browser).with(|state| {
            state.on_drop = Some(Box::new(move || {
                // The release of the modal calls the host while the state drops.
                // SAFETY: the host outlives the browser. Deletion frees the object after the
                // state drops.
                unsafe { (*host_pointer).call() };
            }));
        });
        // SAFETY: the browser came from `create`.
        unsafe { Browser::delete(host, browser) };
        // The handler found no state and did nothing.
        assert_eq!(host.events.get(), 1);
    }

    #[cfg(feature = "unsound_examples")]
    #[test]
    fn unsound_unique_receiver() {
        let (host, browser) = setup();
        let host = &*host;
        // SAFETY: none. Miri reports the violation.
        unsound::reset_with_unique_receiver(unsafe { &mut *browser.as_ptr() }, host);
    }

    #[cfg(feature = "unsound_examples")]
    #[test]
    fn unsound_state_borrow_across_call() {
        let (host, browser) = setup();
        let host = &*host;
        // SAFETY: none. Miri reports the violation.
        unsound::state_borrow_across_call(unsafe { browser.as_ref() }, host);
    }
}
