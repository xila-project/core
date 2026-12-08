use core::{cell::RefCell, time::Duration};

use embassy_sync::blocking_mutex::{Mutex, raw::CriticalSectionRawMutex};

use super::{Error, WatchdogController};

struct State {
    timeout: Option<Duration>,
    feeds: u32,
    stoppable: bool,
}

/// Simulated watchdog. It records the timeout and counts feeds so that tests
/// can observe what the supervisor requested. Share it by reference: the
/// controller is implemented for `&MockWatchdog`.
pub struct MockWatchdog {
    state: Mutex<CriticalSectionRawMutex, RefCell<State>>,
}

impl MockWatchdog {
    /// A stopped watchdog. `stoppable` selects whether [`WatchdogController::stop`]
    /// succeeds.
    pub const fn new(stoppable: bool) -> Self {
        Self {
            state: Mutex::new(RefCell::new(State {
                timeout: None,
                feeds: 0,
                stoppable,
            })),
        }
    }

    /// The timeout of the running watchdog, `None` while it is stopped.
    pub fn timeout(&self) -> Option<Duration> {
        self.state.lock(|state| state.borrow().timeout)
    }

    /// How many times the running watchdog was fed.
    pub fn feeds(&self) -> u32 {
        self.state.lock(|state| state.borrow().feeds)
    }
}

impl WatchdogController for &MockWatchdog {
    fn start(&mut self, timeout: Duration) -> Result<(), Error> {
        self.state.lock(|state| {
            let mut state = state.borrow_mut();
            if timeout.is_zero() {
                return Err(Error::InvalidTimeout);
            }
            if state.timeout.is_some() && !state.stoppable {
                return Err(Error::Unsupported);
            }
            state.timeout = Some(timeout);
            Ok(())
        })
    }

    fn feed(&mut self) {
        self.state.lock(|state| {
            let mut state = state.borrow_mut();
            if state.timeout.is_some() {
                state.feeds += 1;
            }
        });
    }

    fn stop(&mut self) -> Result<(), Error> {
        self.state.lock(|state| {
            let mut state = state.borrow_mut();
            if !state.stoppable {
                return Err(Error::Unsupported);
            }
            state.timeout = None;
            Ok(())
        })
    }

    fn can_stop(&self) -> bool {
        self.state.lock(|state| state.borrow().stoppable)
    }
}
