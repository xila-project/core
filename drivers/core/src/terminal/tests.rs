extern crate std;

use alloc::vec::Vec;
use core::task::{Context, Poll, Waker};
use file_system::{DirectBaseOperations, DirectCharacterDevice, MountOperations, Size};
use io_error::{Kind, Result};
use portable_atomic::Ordering;

use super::output::TerminalOutputDevice;

struct RecordingOutputDevice {
    output: std::sync::Mutex<Vec<u8>>,
}

impl RecordingOutputDevice {
    fn new() -> Self {
        Self {
            output: std::sync::Mutex::new(Vec::new()),
        }
    }

    fn recorded(&self) -> Vec<u8> {
        self.output.lock().unwrap().clone()
    }
}

impl DirectBaseOperations for RecordingOutputDevice {
    fn read(
        &self,
        _context: &mut Context<'_>,
        _buffer: &mut [u8],
        _absolute_position: Size,
    ) -> Poll<Result<usize>> {
        Poll::Ready(Err(Kind::Unsupported))
    }

    fn write(
        &self,
        _context: &mut Context<'_>,
        buffer: &[u8],
        _absolute_position: Size,
    ) -> Poll<Result<usize>> {
        self.output.lock().unwrap().extend_from_slice(buffer);
        Poll::Ready(Ok(buffer.len()))
    }
}

impl MountOperations for RecordingOutputDevice {}
impl DirectCharacterDevice for RecordingOutputDevice {}

struct StalledOutputDevice;

impl DirectBaseOperations for StalledOutputDevice {
    fn read(
        &self,
        _context: &mut Context<'_>,
        _buffer: &mut [u8],
        _absolute_position: Size,
    ) -> Poll<Result<usize>> {
        Poll::Ready(Err(Kind::Unsupported))
    }

    fn write(
        &self,
        _context: &mut Context<'_>,
        _buffer: &[u8],
        _absolute_position: Size,
    ) -> Poll<Result<usize>> {
        Poll::Pending
    }
}

impl MountOperations for StalledOutputDevice {}
impl DirectCharacterDevice for StalledOutputDevice {}

// -----------------------------------------------------------------------------
// Output translation: `\n` is written as `\r\n`
// -----------------------------------------------------------------------------

/// Accepts at most `limit` bytes per write, then reports itself full once.
struct LimitedOutputDevice {
    output: std::sync::Mutex<Vec<u8>>,
    limit: usize,
    full_once: portable_atomic::AtomicBool,
}

impl DirectBaseOperations for LimitedOutputDevice {
    fn read(
        &self,
        _context: &mut Context<'_>,
        _buffer: &mut [u8],
        _absolute_position: Size,
    ) -> Poll<Result<usize>> {
        Poll::Ready(Err(Kind::Unsupported))
    }

    fn write(
        &self,
        _context: &mut Context<'_>,
        buffer: &[u8],
        _absolute_position: Size,
    ) -> Poll<Result<usize>> {
        if self.full_once.swap(false, Ordering::SeqCst) {
            return Poll::Pending;
        }
        let count = buffer.len().min(self.limit);
        self.output
            .lock()
            .unwrap()
            .extend_from_slice(&buffer[..count]);
        if count < buffer.len() {
            self.full_once.store(true, Ordering::SeqCst);
        }
        Poll::Ready(Ok(count))
    }
}

impl MountOperations for LimitedOutputDevice {}
impl DirectCharacterDevice for LimitedOutputDevice {}

fn write_all<D: DirectBaseOperations>(device: &D, mut buffer: &[u8]) {
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);
    let mut attempts = 0;
    while !buffer.is_empty() {
        attempts += 1;
        assert!(attempts < 1000, "write made no progress");
        if let Poll::Ready(result) = device.write(&mut context, buffer, 0) {
            buffer = &buffer[result.unwrap()..];
        }
    }
}

#[test]
fn output_translates_line_feeds() {
    let terminal = TerminalOutputDevice::new(RecordingOutputDevice::new());
    write_all(&terminal, b"first\nsecond\n\nthird");
    assert_eq!(terminal.inner().recorded(), b"first\r\nsecond\r\n\r\nthird");
}

#[test]
fn output_without_line_feeds_is_unchanged() {
    let terminal = TerminalOutputDevice::new(RecordingOutputDevice::new());
    write_all(&terminal, b"\x1b[0;46m I \x1b[0m | text");
    assert_eq!(terminal.inner().recorded(), b"\x1b[0;46m I \x1b[0m | text");
}

#[test]
fn output_survives_partial_inner_writes() {
    let terminal = TerminalOutputDevice::new(LimitedOutputDevice {
        output: std::sync::Mutex::new(Vec::new()),
        limit: 3,
        full_once: portable_atomic::AtomicBool::new(false),
    });
    write_all(&terminal, b"ab\ncdef\n");
    let recorded = terminal.inner().output.lock().unwrap().clone();
    // A line feed split after its carriage return is sent again in full.
    let without_repeated_carriage_returns: Vec<u8> = recorded
        .windows(2)
        .filter(|pair| pair != b"\r\r")
        .map(|pair| pair[0])
        .chain(recorded.last().copied())
        .collect();
    assert_eq!(without_repeated_carriage_returns, b"ab\r\ncdef\r\n");
}

#[test]
fn output_is_pending_when_inner_is_pending_before_any_progress() {
    let terminal = TerminalOutputDevice::new(StalledOutputDevice);
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);
    assert_eq!(terminal.write(&mut context, b"text\n", 0), Poll::Pending);
}
