//! The parts of a terminal over raw character devices.
//!
//! [`LineEditor`] edits and echoes lines. [`TerminalOutputDevice`] ends each
//! line with `\r\n`. [`RingBuffer`] stores bytes without an allocation.

mod logic;
mod output;
mod ring_buffer;

pub use logic::{EchoBuffer, EchoSink, EscapeState, LineEditor, ProcessResult};
pub use output::TerminalOutputDevice;
pub use ring_buffer::RingBuffer;

#[cfg(test)]
mod tests;
