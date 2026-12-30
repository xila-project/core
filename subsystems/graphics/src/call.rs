//! The graphics call executor: one service behind every way a program reaches
//! the UI.
//!
//! A caller names a call by its catalog ID and passes up to
//! [`MAX_ARGUMENTS`] words. [`execute`] checks the call,
//! takes the graphics lock, resolves object handles through the caller's
//! [`State`], runs the call on LVGL and writes the result back. Whatever
//! differs between callers is behind [`Transport`]: how a pointer, string or
//! buffer word becomes memory. Wasm guests pass offsets into linear memory
//! ([`LinearMemory`]); native code passes host pointers.
//!
//! The executor owns what every caller needs and none should reimplement:
//!
//! * the graphics lock, held for exactly one call;
//! * the per-process object identity table in [`State`], deleted with the
//!   process;
//! * the event queue behind `window_pop_event`;
//! * the Xila extension calls (IDs from `0xf000`).
//!
//! The call table (the [`Function`] enum and its dispatch) is generated at
//! build time from the same catalog that generates guest bindings.

mod canvas;
mod error;
mod event_code;
mod events;
mod handlers;
mod keyboard;
mod marshal;
mod state;
pub(crate) mod transport;

pub use error::{Error, Result};
pub use event_code::{EVENT_CLOSE_REQUESTED, EventCode};
pub use state::State;
pub use transport::{LinearMemory, Transport, Word};

use crate::lvgl;
use state::Kind;
pub(crate) use state::drain_retired_states;

/// One call. `arguments` beyond the function's count are ignored but must be
/// present; `count` must equal the function's argument count.
#[derive(Debug, Clone, Copy)]
pub struct Call {
    pub function: u32,
    pub arguments: [Word; MAX_ARGUMENTS],
    pub count: u32,
    pub result: Word,
}

include!(concat!(env!("OUT_DIR"), "/call_table.rs"));

/// Run one call for the process that owns `state`, blocking the thread while
/// another holder has the graphics lock. A caller on a cooperative executor
/// takes the lock itself and uses [`execute_locked`].
///
/// The result address is validated before anything runs, so a call never has
/// effects it cannot report.
pub fn execute(state: &mut State, transport: &mut dyn Transport, call: &Call) -> Result<()> {
    let Some(prepared) = prepare(transport, call)? else {
        return Ok(());
    };
    let manager = state.manager.ok_or(Error::Unavailable)?;
    execute_in_session(&mut manager.synchronous_lock(), state, transport, prepared)
}

/// A call that [`prepare`] accepted. Only `prepare` makes one, so a call is
/// checked once and never runs without the check.
#[derive(Debug, Clone, Copy)]
pub struct Prepared<'call> {
    call: &'call Call,
    function: Function,
}

impl Prepared<'_> {
    pub fn function(&self) -> Function {
        self.function
    }
}

/// Run a prepared call after the caller has acquired the graphics lock. Give
/// the transport that [`prepare`] checked the call with.
pub fn execute_locked(
    guard: &mut crate::GraphicsGuard<'_>,
    state: &mut State,
    transport: &mut dyn Transport,
    prepared: Prepared<'_>,
) -> Result<()> {
    state.manager.ok_or(Error::Unavailable)?;
    execute_in_session(guard, state, transport, prepared)
}

/// The `window_wait_event` timeout that waits without a time limit.
pub const WAIT_WITHOUT_TIME_LIMIT: u32 = u32::MAX;

/// Run one step of a `window_wait_event` call that the caller suspends.
///
/// Return `Ok(true)` when the window has a queued event. Otherwise register
/// `waker`, which the window wakes when it queues its next event, and return
/// `Ok(false)`. The caller then suspends until the next wake-up or the end of
/// the call's timeout (its second argument, in milliseconds), and calls this
/// function again. Check the call with [`prepare`] first.
///
/// The check and the registration happen in one session. A producer queues
/// its event and wakes the window in a session too, so no wake-up is lost.
pub fn register_event_waker(
    guard: &mut crate::GraphicsGuard<'_>,
    state: &State,
    call: &Call,
    waker: &core::task::Waker,
) -> Result<bool> {
    if call.function != Function::WindowWaitEvent.id() {
        return Err(Error::Unsupported);
    }
    state.manager.ok_or(Error::Unavailable)?;
    guard
        .with_lvgl(|_| {
            let pointer = state.object(call.arguments[0], Some(Kind::Window))?;
            // SAFETY: the session holds the lock and the handle resolved a
            // live window of this process.
            unsafe {
                let window = crate::Window::from_raw(pointer).ok_or(Error::InvalidHandle)?;
                if crate::Window::peek_event(window).is_some() {
                    return Ok(true);
                }
                crate::Window::register_waker(window, waker);
            }
            Ok(false)
        })
        .map_err(|_| Error::NativeFailure)?
}

/// The most memory, in bytes, that LVGL keeps free for rendering and for the
/// rest of the system. See [`memory_is_available`].
const RESERVED_BYTES: usize = 16 * 1024;

/// Whether a call or a screen capture that may allocate can start. It cannot
/// when the free memory is below the reserve: the smaller of [`RESERVED_BYTES`]
/// and an eighth of the memory LVGL manages (its fixed pool, or the system
/// heap).
///
/// LVGL cannot recover from a failed allocation. Its assertion runs before its
/// own NULL checks, and most of its call sites use the block without a check
/// (xila-project/core#1136). A failed allocation therefore ends in the panic
/// of `xila_lvgl_assertion_failed`, which reports it but loses the state.
/// This check makes that failure rare: a call from a program stops with
/// [`Error::ResourceLimit`] before LVGL runs, so programs cannot take the
/// memory that rendering needs. It is not a guarantee. Another task can take
/// the memory during the call, and one call can need more than the reserve.
///
/// With both allocators the free memory is a total, not the biggest block, so
/// fragmentation can make a call fail below the limit of this check. With the
/// fixed pool, `lv_mem_monitor` walks every block of the pool on each call (see
/// record 0364); LVGL has no cheaper way to read the free size.
pub(crate) fn memory_is_available() -> bool {
    let mut monitor = lvgl::lv_mem_monitor_t::default();
    // SAFETY: the caller holds the graphics lock and `monitor` is writable.
    unsafe { lvgl::lv_mem_monitor(&mut monitor) };
    monitor.free_size >= (monitor.total_size / 8).min(RESERVED_BYTES)
}

fn execute_in_session(
    guard: &mut crate::GraphicsGuard<'_>,
    state: &mut State,
    transport: &mut dyn Transport,
    Prepared { call, function }: Prepared<'_>,
) -> Result<()> {
    guard
        .with_lvgl(|access| {
            if function.may_allocate() && !memory_is_available() {
                return Err(Error::ResourceLimit);
            }
            if function == Function::WindowCreate {
                state.initialize(access)?;
            }
            run(state, transport, call, function, access)
        })
        .map_err(|_| Error::NativeFailure)?
}

/// Size of the first `AbiInformation`. Later fields are appended and never change it.
const ABI_INFORMATION_FIRST_SIZE: usize = 16;

/// Validate the call before looking up a display or waiting for the lock.
/// The ABI information call completes here and returns `None`.
pub fn prepare<'call>(
    transport: &mut dyn Transport,
    call: &'call Call,
) -> Result<Option<Prepared<'call>>> {
    let (function, _index, metadata) = lookup(call.function).ok_or(Error::Unsupported)?;
    if u32::from(metadata & 0x0f) != call.count {
        return Err(Error::InvalidArgumentsCount);
    }
    #[cfg(target_pointer_width = "64")]
    {
        let mut scalars = SCALARS[_index];
        let bits = transport.word_bits();
        for word in call.arguments {
            match scalars & 3 {
                1 => {
                    u32::try_from(word).map_err(|_| Error::InvalidValue)?;
                }
                2 => {
                    handlers::signed_word(word, bits)?;
                }
                _ => (),
            }
            scalars >>= 2;
        }
    }
    if metadata & 0x10 != 0 {
        transport.check_output(call.result, 4)?;
    }
    if function == Function::AbiInformation {
        let [buffer, capacity, required, ..] = call.arguments;
        let output = transport::SizedOutput::new(transport, buffer, capacity, required)?;
        const FEATURES: u64 = 1 | ((cfg!(feature = "file_browser") as u64) << 1);
        const SIZE: u8 = 16;
        let mut information = [0; SIZE as usize];
        information[..8].copy_from_slice(&[SIZE, 0, 0, 0, ABI_MAJOR as u8, 0, ABI_MINOR as u8, 0]);
        information[8..].copy_from_slice(&FEATURES.to_le_bytes());
        output.record(transport, ABI_INFORMATION_FIRST_SIZE, &information)?;
        return Ok(None);
    }
    Ok(Some(Prepared { call, function }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checked(transport: &mut dyn Transport, call: &Call) -> Result<Option<Function>> {
        prepare(transport, call).map(|prepared| prepared.map(|prepared| prepared.function()))
    }

    #[test]
    fn abi_information_uses_full_capacity_and_fixed_result_widths() {
        for bits in [32, usize::BITS] {
            for capacity in 0..=24 {
                let mut bytes = [0xa5; 40];
                let mut memory = LinearMemory::new(&mut bytes, bits);
                let mut call = Call {
                    function: Function::AbiInformation.id(),
                    arguments: [16, capacity, 4, 0, 0, 0, 0],
                    count: 3,
                    result: 0,
                };
                let expected = if capacity < 16 {
                    Err(Error::BufferTooSmall)
                } else {
                    Ok(None)
                };
                assert_eq!(checked(&mut memory, &call), expected);
                assert_eq!(
                    memory.bytes(4, 8).unwrap(),
                    &[16, 0, 0, 0, 0xa5, 0xa5, 0xa5, 0xa5]
                );
                if capacity < 16 {
                    assert_eq!(memory.bytes(16, 24).unwrap(), &[0xa5; 24]);
                } else {
                    assert_eq!(
                        memory.bytes(16, 16).unwrap(),
                        &[
                            16,
                            0,
                            0,
                            0,
                            ABI_MAJOR as u8,
                            0,
                            ABI_MINOR as u8,
                            0,
                            1 | (u8::from(cfg!(feature = "file_browser")) << 1),
                            0,
                            0,
                            0,
                            0,
                            0,
                            0,
                            0
                        ]
                    );
                    assert_eq!(memory.bytes(32, 8).unwrap(), &[0xa5; 8]);
                }
                call.arguments[1] = 25;
                call.arguments[2] = 8;
                assert_eq!(checked(&mut memory, &call), Err(Error::InvalidMemory));
                assert_eq!(memory.bytes(8, 4).unwrap(), &[0xa5; 4]);
            }
        }
    }

    #[test]
    fn unknown_identifiers_leave_output_unchanged() {
        let mut bytes = [0xa5; 32];
        let mut memory = LinearMemory::new(&mut bytes, 32);
        for id in (0x1_0000..=0x1_0100).chain([1041, 1036, 0xf002, u32::MAX]) {
            let call = Call {
                function: id,
                arguments: [0; 7],
                count: 7,
                result: 4,
            };
            assert_eq!(checked(&mut memory, &call), Err(Error::Unsupported));
        }
        #[cfg(not(feature = "file_browser"))]
        {
            let call = Call {
                function: Function::FilePickerCreate.id(),
                arguments: [0; 7],
                count: 3,
                result: 4,
            };
            assert_eq!(checked(&mut memory, &call), Err(Error::Unsupported));
        }
        assert_eq!(memory.bytes(1, 31).unwrap(), &[0xa5; 31]);
    }

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn wider_words_cannot_truncate_scalars() {
        let mut bytes = [0xa5; 32];
        let mut memory = LinearMemory::new(&mut bytes, 64);
        for value in [1 << 32, (1 << 32) + 1, usize::MAX] {
            let call = Call {
                function: Function::AbiInformation.id(),
                arguments: [0, value, 4, 0, 0, 0, 0],
                count: 3,
                result: 0,
            };
            assert_eq!(checked(&mut memory, &call), Err(Error::InvalidValue));
            let call = Call {
                function: Function::ObjectGetWidth.id(),
                arguments: [value, 0, 0, 0, 0, 0, 0],
                count: 1,
                result: 4,
            };
            assert_eq!(checked(&mut memory, &call), Err(Error::InvalidValue));
        }
        let call = Call {
            function: Function::Percentage.id(),
            arguments: [u32::MAX as usize, 0, 0, 0, 0, 0, 0],
            count: 1,
            result: 4,
        };
        assert_eq!(checked(&mut memory, &call), Err(Error::InvalidValue));
        assert_eq!(memory.bytes(1, 31).unwrap(), &[0xa5; 31]);
    }
}
