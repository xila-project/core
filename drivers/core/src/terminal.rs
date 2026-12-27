//! The parts of a terminal over raw character devices.
//!
//! [`TerminalOutputDevice`] ends each line with `\r\n`. [`RingBuffer`] stores
//! bytes without an allocation.

mod output;
mod ring_buffer;

pub use output::TerminalOutputDevice;
pub use ring_buffer::RingBuffer;

#[cfg(test)]
mod tests;
