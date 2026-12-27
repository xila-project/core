//! One selection per console. The receive path does not need a pending read.

use core::{cell::Cell, task::Context};
use critical_section::Mutex;
use io_error::{Kind, Result};
use task::{ForegroundTask, Manager};

#[derive(Clone, Copy)]
struct State {
    manager: Option<&'static Manager>,
    foreground: Option<ForegroundTask>,
    raw: bool,
    pending: bool,
    cancelled: bool,
}

pub struct TerminalInterrupt(Mutex<Cell<State>>);

impl Default for TerminalInterrupt {
    fn default() -> Self {
        Self::new()
    }
}

impl TerminalInterrupt {
    pub const fn new() -> Self {
        Self(Mutex::new(Cell::new(State {
            manager: None,
            foreground: None,
            raw: false,
            pending: false,
            cancelled: false,
        })))
    }

    fn update<T>(&self, change: impl FnOnce(&mut State) -> T) -> T {
        critical_section::with(|section| {
            let cell = self.0.borrow(section);
            let mut state = cell.get();
            let result = change(&mut state);
            cell.set(state);
            result
        })
    }

    pub fn initialize(&self, manager: &'static Manager) {
        self.update(|state| state.manager = Some(manager));
    }

    pub fn select(&self, context: &Context<'_>, generation: u64) -> Result<()> {
        let manager = self
            .update(|state| state.manager)
            .ok_or(Kind::Unsupported)?;
        let foreground = if generation == 0 {
            None
        } else {
            Some(manager.foreground_task(context, generation)?)
        };
        self.update(|state| {
            state.foreground = foreground;
            state.pending = false;
            state.cancelled = false;
        });
        Ok(())
    }

    pub fn set_canonical(&self, canonical: bool) {
        self.update(|state| state.raw = !canonical);
    }

    pub fn selected(&self) -> bool {
        self.update(|state| state.foreground.is_some())
    }

    pub fn active(&self) -> bool {
        self.update(|state| !state.raw && state.foreground.is_some())
    }

    /// Cancel the unfinished line and return the bytes after the last interrupt.
    /// In an interrupt handler, wake the console task to call deliver.
    pub fn defer<'a>(&self, bytes: &'a [u8]) -> Option<&'a [u8]> {
        let last = bytes.iter().rposition(|byte| *byte == 3)?;
        self.update(|state| {
            if state.raw || state.foreground.is_none() {
                return None;
            }
            state.pending = true;
            state.cancelled = true;
            Some(&bytes[last + 1..])
        })
    }

    pub fn deliver(&self) {
        // Clearing the selection must wait until the last signal is sent.
        critical_section::with(|_| {
            let target = self.update(|state| {
                core::mem::take(&mut state.pending)
                    .then_some(state.foreground)
                    .flatten()
            });
            if let Some(target) = target {
                let _ = target.interrupt();
            }
        });
    }

    /// Use from a receive task. None keeps the entire input.
    pub fn receive<'a>(&self, bytes: &'a [u8]) -> Option<&'a [u8]> {
        let rest = self.defer(bytes)?;
        self.deliver();
        Some(rest)
    }

    pub fn take_cancelled(&self) -> bool {
        self.update(|state| core::mem::take(&mut state.cancelled))
    }
}
