use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex};

use super::{Configuration, Error, LedStrip};

struct Inner<const CAPACITY: usize> {
    frame: [u8; CAPACITY],
    writes: usize,
    busy: bool,
    hold_busy: bool,
    next_error: Option<Error>,
    notify: Option<fn()>,
}

/// Shared observation and completion state for [`LedStripMock`].
pub struct LedStripMockState<const CAPACITY: usize>(
    Mutex<CriticalSectionRawMutex, Inner<CAPACITY>>,
);

impl<const CAPACITY: usize> Default for LedStripMockState<CAPACITY> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const CAPACITY: usize> LedStripMockState<CAPACITY> {
    pub const fn new() -> Self {
        Self(Mutex::new(Inner {
            frame: [0; CAPACITY],
            writes: 0,
            busy: false,
            hold_busy: false,
            next_error: None,
            notify: None,
        }))
    }
    pub fn last_frame(&self) -> [u8; CAPACITY] {
        self.0.try_lock().expect("locked").frame
    }
    pub fn writes(&self) -> usize {
        self.0.try_lock().expect("locked").writes
    }
    pub fn set_next_error(&self, error: Option<Error>) {
        self.0.try_lock().expect("locked").next_error = error;
    }
    pub fn set_hold_busy(&self, hold: bool) {
        self.0.try_lock().expect("locked").hold_busy = hold;
    }
    pub fn finish(&self) {
        let notify = {
            let mut inner = self.0.try_lock().expect("locked");
            inner.busy = false;
            inner.notify
        };
        if let Some(notify) = notify {
            notify();
        }
    }
}

/// Simulated addressable LED strip owning a single wire frame buffer.
pub struct LedStripMock<'a, const CAPACITY: usize> {
    configuration: Configuration,
    length: usize,
    frame: [u8; CAPACITY],
    state: &'a LedStripMockState<CAPACITY>,
}

impl<'a, const CAPACITY: usize> LedStripMock<'a, CAPACITY> {
    pub const fn new(configuration: Configuration, state: &'a LedStripMockState<CAPACITY>) -> Self {
        let Some(length) = configuration.byte_length() else {
            panic!("invalid LED strip mock configuration");
        };
        assert!(length <= CAPACITY, "LED strip mock frame exceeds CAPACITY");
        Self {
            configuration,
            length,
            frame: [0; CAPACITY],
            state,
        }
    }
}

impl<const CAPACITY: usize> LedStrip for LedStripMock<'_, CAPACITY> {
    fn configuration(&self) -> Configuration {
        self.configuration
    }
    fn ready(&self) -> bool {
        !self.state.0.try_lock().expect("locked").busy
    }
    fn set_readiness_callback(&mut self, notify: fn()) {
        self.state.0.try_lock().expect("locked").notify = Some(notify);
    }
    fn frame(&mut self) -> Result<&mut [u8], Error> {
        if !self.ready() {
            return Err(Error::Busy);
        }
        Ok(&mut self.frame[..self.length])
    }
    fn start(&mut self) -> Result<(), Error> {
        let mut inner = self.state.0.try_lock().expect("locked");
        if inner.busy {
            return Err(Error::Busy);
        }
        if let Some(error) = inner.next_error.take() {
            return Err(error);
        }
        inner.frame[..self.length].copy_from_slice(&self.frame[..self.length]);
        inner.writes += 1;
        inner.busy = inner.hold_busy;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::led_strip::{ChipType, ColorOrder, scale_channel};

    #[test]
    fn mock_borrows_frame_and_tracks_busy_state() {
        let state = LedStripMockState::<6>::new();
        let cfg = Configuration {
            led_count: 2,
            color_order: ColorOrder::Grb,
            chip_type: ChipType::Ws2812,
        };
        let mut strip = LedStripMock::new(cfg, &state);
        state.set_hold_busy(true);
        strip.frame().unwrap().copy_from_slice(&[1, 2, 3, 4, 5, 6]);
        strip.start().unwrap();
        assert!(!strip.ready());
        assert_eq!(strip.frame(), Err(Error::Busy));
        state.finish();
        assert!(strip.ready());
        assert_eq!(state.writes(), 1);
        assert_eq!(state.last_frame(), [1, 2, 3, 4, 5, 6]);
        assert_eq!((scale_channel(255, 0), scale_channel(255, 16)), (0, 16));
    }
}
