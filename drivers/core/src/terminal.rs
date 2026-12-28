//! The line discipline of a terminal over two raw character devices.
//!
//! A serial console, a remote session and any other byte stream use the same
//! devices: [`TerminalInputDevice`] edits and echoes lines, and
//! [`TerminalOutputDevice`] ends each line with `\r\n`.

mod device;
#[cfg(feature = "terminal_interrupt")]
mod interrupt;
mod logic;
mod output;
mod ring_buffer;

pub use device::TerminalInputDevice;
#[cfg(feature = "terminal_interrupt")]
pub use interrupt::TerminalInterrupt;
pub use logic::{EchoBuffer, EchoSink, EscapeState, LineEditor, ProcessResult};
pub use output::TerminalOutputDevice;
pub use ring_buffer::RingBuffer;

#[cfg(test)]
mod tests;
