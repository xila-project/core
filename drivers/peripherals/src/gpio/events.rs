//! Edge events of a GPIO line node.
//!
//! The lower half latches edges and keeps one waker. The node always gives it a
//! waker that notifies the readiness hub. Each waiting descriptor and every
//! `poll` have their own registration in the hub, so one edge wakes all of them
//! and no waiter can replace the registration of another.

use core::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

use file_system::readiness::notify_readiness;
use io_error::{Kind, Result};
use peripherals::gpio::{EdgeInput, Edges, GpioController, PinState};

use super::{GpioHandle, LineInput, Pin};

/// Edge detection state of an input line.
#[derive(Default)]
pub(super) struct Watch {
    /// Level after a detected edge that no read returned yet.
    level: Option<PinState>,
}

/// Decodes `ConfigureAbi::edge`. Only an input line detects edges.
pub(super) fn edges(edge: u8, direction: u8) -> Result<Option<Edges>> {
    let edges = match edge {
        0 => return Ok(None),
        1 => Edges::Rising,
        2 => Edges::Falling,
        3 => Edges::Both,
        _ => return Err(Kind::InvalidArgument),
    };
    if direction == 0 {
        Ok(Some(edges))
    } else {
        Err(Kind::InvalidArgument)
    }
}

/// A waker that notifies the readiness hub. It holds no data, and the lower half
/// can call it from an interrupt handler.
fn readiness_waker() -> Waker {
    static TABLE: RawWakerVTable = RawWakerVTable::new(clone, wake, wake, discard);

    fn clone(data: *const ()) -> RawWaker {
        RawWaker::new(data, &TABLE)
    }
    fn wake(_: *const ()) {
        notify_readiness();
    }
    fn discard(_: *const ()) {}

    // SAFETY: the functions of the table never read the data pointer, and they
    // are safe to call from any thread.
    unsafe { Waker::from_raw(RawWaker::new(core::ptr::null(), &TABLE)) }
}

impl<C> GpioHandle<C>
where
    C: GpioController + Sync + 'static,
    C::Input<'static>: LineInput,
{
    /// Takes a latched edge from the lower half. Returns whether an edge is
    /// pending.
    pub(super) fn detect(&mut self) -> Result<bool> {
        let (Some(Pin::Input(pin)), Some(watch)) = (self.pin.as_mut(), self.watch.as_mut()) else {
            return Ok(false);
        };
        let waker = readiness_waker();
        if let Poll::Ready(level) = pin.poll_edge(&mut Context::from_waker(&waker)) {
            watch.level = Some(level.map_err(|_| Kind::InputOutput)?);
        }
        Ok(watch.level.is_some())
    }

    /// Returns the pending edge, or `WouldBlock` when there is none.
    pub(super) fn take_edge(&mut self) -> Result<PinState> {
        self.detect()?;
        self.watch
            .as_mut()
            .and_then(|watch| watch.level.take())
            .ok_or(Kind::WouldBlock)
    }
}
