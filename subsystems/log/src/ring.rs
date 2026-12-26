//! A fixed-size ring buffer of the most recent log lines in RAM.
//!
//! The firmware owns the storage and chooses its size:
//!
//! ```
//! static RING: log::ring::RingBuffer<2048> = log::ring::RingBuffer::new();
//! log::ring::install(&RING, || core::time::Duration::ZERO);
//! ```
//!
//! Each record is one text line, `[12.345] warning target: message`, with the
//! time since boot in seconds. A line has at most [`LINE_CAPACITY`] bytes: a
//! longer message ends with `…`. ASCII control characters except the tab,
//! line feeds included, become spaces, so one record is always one line. The
//! C1 control characters (U+0080 to U+009F) stay as they are. When the ring is
//! full, the oldest whole lines go first.
//!
//! Writers take a critical section for the copy into the ring, so messages
//! from interrupt handlers and from a second core are safe. The formatting
//! happens before it, in a [`LINE_CAPACITY`] byte buffer on the stack.
//! [`snapshot_tail`](crate::snapshot_tail) takes no lock, so a panic handler
//! can call it.
//!
//! The ring stores bytes in atomics. A concurrent snapshot then reads stale or
//! mixed bytes, which the generation counter detects, and never causes a data
//! race.

use core::fmt::{self, Write};
use core::sync::atomic::{Ordering, fence};
use core::time::Duration;

use embassy_sync::once_lock::OnceLock;
use portable_atomic::{AtomicU8, AtomicU32};

use crate::Level;

/// The maximum number of bytes of one line in the ring, its line feed included.
pub const LINE_CAPACITY: usize = 192;

/// The positions of the ring. Offsets and sequence numbers count from the
/// installation of the ring and wrap.
struct State {
    /// Odd while a writer changes the ring.
    generation: AtomicU32,
    /// Offset of the oldest byte.
    start: AtomicU32,
    /// Offset after the newest byte.
    end: AtomicU32,
    /// Sequence number of the oldest line.
    first: AtomicU32,
    /// Sequence number of the next line.
    next: AtomicU32,
}

impl State {
    const fn new() -> Self {
        Self {
            generation: AtomicU32::new(0),
            start: AtomicU32::new(0),
            end: AtomicU32::new(0),
            first: AtomicU32::new(0),
            next: AtomicU32::new(0),
        }
    }
}

/// Static storage for the log ring.
///
/// `CAPACITY` is a power of two of at least 256 bytes.
pub struct RingBuffer<const CAPACITY: usize> {
    state: State,
    bytes: [AtomicU8; CAPACITY],
}

impl<const CAPACITY: usize> RingBuffer<CAPACITY> {
    /// An empty ring.
    pub const fn new() -> Self {
        const {
            assert!(
                CAPACITY.is_power_of_two() && CAPACITY >= 256,
                "The log ring capacity is a power of two of at least 256 bytes"
            );
        }
        Self {
            state: State::new(),
            bytes: [const { AtomicU8::new(0) }; CAPACITY],
        }
    }
}

impl<const CAPACITY: usize> Default for RingBuffer<CAPACITY> {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy)]
struct Ring {
    state: &'static State,
    /// The length is a power of two.
    bytes: &'static [AtomicU8],
    clock: fn() -> Duration,
}

static RING: OnceLock<Ring> = OnceLock::new();

/// Installs the ring. `clock` gives the time since boot. It must be callable
/// from every context that logs, interrupt handlers included.
///
/// Only the first call installs a ring. Returns whether this call did.
pub fn install<const CAPACITY: usize>(
    buffer: &'static RingBuffer<CAPACITY>,
    clock: fn() -> Duration,
) -> bool {
    let installed = RING
        .init(Ring {
            state: &buffer.state,
            bytes: &buffer.bytes,
            clock,
        })
        .is_ok();
    crate::levels::apply_ceiling();
    installed
}

/// The time since boot, from the clock of the ring. `None` without a ring.
pub fn now() -> Option<Duration> {
    RING.try_get().map(|ring| (ring.clock)())
}

pub(crate) fn is_installed() -> bool {
    RING.try_get().is_some()
}

/// A line under construction on the stack of the caller.
struct Line {
    bytes: [u8; LINE_CAPACITY],
    length: usize,
}

/// Bytes that stay free for the ellipsis and the line feed.
const RESERVED: usize = '…'.len_utf8() + 1;

impl Write for Line {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let taken = text.floor_char_boundary(LINE_CAPACITY - RESERVED - self.length);
        for (destination, &byte) in self.bytes[self.length..]
            .iter_mut()
            .zip(&text.as_bytes()[..taken])
        {
            *destination = if byte.is_ascii_control() && byte != b'\t' {
                b' '
            } else {
                byte
            };
        }
        self.length += taken;
        // An error stops the formatting of the rest of the message.
        if taken < text.len() {
            Err(fmt::Error)
        } else {
            Ok(())
        }
    }
}

impl Line {
    #[inline(never)]
    fn format(now: Duration, level: Level, target: &str, arguments: fmt::Arguments<'_>) -> Self {
        let mut line = Line {
            bytes: [0; LINE_CAPACITY],
            length: 0,
        };
        let complete = write!(
            line,
            "[{}.{:03}] {} {target}: {arguments}",
            now.as_secs() as u32,
            now.subsec_millis(),
            level.as_str(),
        )
        .is_ok();
        if !complete {
            line.push('…'.encode_utf8(&mut [0; 4]).as_bytes());
        }
        line.push(b"\n");
        line
    }

    fn push(&mut self, bytes: &[u8]) {
        self.bytes[self.length..self.length + bytes.len()].copy_from_slice(bytes);
        self.length += bytes.len();
    }
}

/// The bytes of the longest time, `[4294967295.999] `.
const TIME_CAPACITY: usize = 17;

/// The bytes of a message that always fit in one line of `level` and `target`,
/// for each time since boot. The ring cuts a longer message.
pub const fn message_capacity(level: Level, target: &str) -> usize {
    let source = level.as_str().len() + " ".len() + target.len() + ": ".len();
    (LINE_CAPACITY - RESERVED - TIME_CAPACITY).saturating_sub(source)
}

/// Appends one record. Does nothing without a ring.
pub(crate) fn record(level: Level, target: &str, arguments: fmt::Arguments<'_>) {
    let Some(ring) = RING.try_get() else {
        return;
    };
    let line = Line::format((ring.clock)(), level, target, arguments);
    critical_section::with(|_| ring.append(&line.bytes[..line.length]));
}

impl Ring {
    fn byte(&self, offset: u32) -> u8 {
        self.bytes[offset as usize & (self.bytes.len() - 1)].load(Ordering::Relaxed)
    }

    /// The offsets of the oldest byte and after the newest byte.
    fn bounds(&self) -> (u32, u32) {
        (
            self.state.start.load(Ordering::Relaxed),
            self.state.end.load(Ordering::Relaxed),
        )
    }

    /// Runs `change` with the generation odd. The caller holds the critical
    /// section, so it is the only writer.
    fn change(&self, change: impl FnOnce()) {
        let generation = self.state.generation.load(Ordering::Relaxed);
        self.state
            .generation
            .store(generation.wrapping_add(1), Ordering::Relaxed);
        fence(Ordering::Release);
        change();
        self.state
            .generation
            .store(generation.wrapping_add(2), Ordering::Release);
    }

    fn append(&self, line: &[u8]) {
        self.change(|| {
            let (mut start, mut end) = self.bounds();
            let mut first = self.state.first.load(Ordering::Relaxed);
            // The capacity is at least one line, so this stops.
            while end.wrapping_sub(start) as usize + line.len() > self.bytes.len() {
                while self.byte(start) != b'\n' {
                    start = start.wrapping_add(1);
                }
                start = start.wrapping_add(1);
                first = first.wrapping_add(1);
            }
            for &byte in line {
                self.bytes[end as usize & (self.bytes.len() - 1)].store(byte, Ordering::Relaxed);
                end = end.wrapping_add(1);
            }
            self.state.start.store(start, Ordering::Relaxed);
            self.state.end.store(end, Ordering::Relaxed);
            self.state.first.store(first, Ordering::Relaxed);
            let next = self.state.next.load(Ordering::Relaxed);
            self.state
                .next
                .store(next.wrapping_add(1), Ordering::Relaxed);
        });
    }
}

/// The position of one reader in the ring.
#[derive(Clone, Copy, Debug, Default)]
pub struct Reader {
    offset: u32,
    sequence: u32,
    /// Lines that the ring dropped before this reader read them.
    lost: u32,
    /// Bytes of the notice for `lost` that the reader already has.
    notice: u8,
    /// The last byte that the reader got was not a line feed.
    partial: bool,
}

/// A reader at the oldest line of the ring.
pub fn reader() -> Reader {
    let mut reader = Reader::default();
    if let Some(ring) = RING.try_get() {
        critical_section::with(|_| {
            reader.offset = ring.state.start.load(Ordering::Relaxed);
            reader.sequence = ring.state.first.load(Ordering::Relaxed);
        });
    }
    reader
}

/// Room for `(4294967295 log messages lost)` and two line feeds.
struct Notice {
    bytes: [u8; 40],
    length: usize,
}

impl Write for Notice {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let end = self.length + text.len();
        self.bytes
            .get_mut(self.length..end)
            .ok_or(fmt::Error)?
            .copy_from_slice(text.as_bytes());
        self.length = end;
        Ok(())
    }
}

/// Copies the next bytes of the ring into `buffer` and returns their count.
/// Zero means that the reader has every line.
///
/// The bytes end at a line feed unless the buffer is shorter than the line. If
/// the ring dropped lines that the reader did not read, the line
/// `(N log messages lost)` comes first. It starts on its own line, also after a
/// part of a dropped line.
pub fn read(reader: &mut Reader, buffer: &mut [u8]) -> usize {
    let Some(ring) = RING.try_get() else {
        return 0;
    };
    // One call copies at most one line capacity, to bound the time with
    // interrupts off.
    let length = buffer.len().min(LINE_CAPACITY);
    let buffer = &mut buffer[..length];
    let count = critical_section::with(|_| {
        let (start, end) = ring.bounds();
        // The offsets wrap. A reader is behind the oldest byte when it is
        // farther from the end than the ring holds, at any distance.
        if end.wrapping_sub(reader.offset) > end.wrapping_sub(start) {
            let first = ring.state.first.load(Ordering::Relaxed);
            reader.lost = reader
                .lost
                .wrapping_add(first.wrapping_sub(reader.sequence));
            reader.sequence = first;
            reader.offset = start;
            // A notice that the reader has in part starts again on a new line.
            reader.partial |= reader.notice != 0;
            reader.notice = 0;
        }
        if reader.lost != 0 {
            return None;
        }
        let available = (end.wrapping_sub(reader.offset) as usize).min(buffer.len());
        let mut count = 0;
        let mut whole = 0;
        let mut lines = 0;
        for (index, destination) in buffer[..available].iter_mut().enumerate() {
            *destination = ring.byte(reader.offset.wrapping_add(index as u32));
            count += 1;
            if *destination == b'\n' {
                whole = count;
                lines += 1;
            }
        }
        if whole != 0 {
            count = whole;
        }
        reader.partial = count != 0 && buffer[count - 1] != b'\n';
        reader.offset = reader.offset.wrapping_add(count as u32);
        reader.sequence = reader.sequence.wrapping_add(lines);
        Some(count)
    });
    count.unwrap_or_else(|| read_notice(reader, buffer))
}

fn read_notice(reader: &mut Reader, buffer: &mut [u8]) -> usize {
    let mut notice = Notice {
        bytes: [0; 40],
        length: 0,
    };
    // The buffer holds the longest notice, so this does not fail.
    let separator = if reader.partial { "\n" } else { "" };
    let _ = writeln!(notice, "{separator}({} log messages lost)", reader.lost);
    let rest = &notice.bytes[usize::from(reader.notice)..notice.length];
    let count = rest.len().min(buffer.len());
    buffer[..count].copy_from_slice(&rest[..count]);
    reader.notice += count as u8;
    if usize::from(reader.notice) == notice.length {
        reader.lost = 0;
        reader.notice = 0;
        reader.partial = false;
    }
    count
}

/// Removes every line.
pub fn clear() {
    if let Some(ring) = RING.try_get() {
        critical_section::with(|_| {
            ring.change(|| {
                let end = ring.state.end.load(Ordering::Relaxed);
                let next = ring.state.next.load(Ordering::Relaxed);
                ring.state.start.store(end, Ordering::Relaxed);
                ring.state.first.store(next, Ordering::Relaxed);
            });
        });
    }
}

/// Copies the newest whole lines that fit into `capacity` bytes, without a lock.
/// `None` means that a writer changed the ring at the same time.
///
/// # Safety
/// `output..output.add(capacity)` must be valid for writes.
pub(crate) unsafe fn snapshot(output: *mut u8, capacity: usize) -> Option<usize> {
    let Some(ring) = RING.try_get() else {
        return Some(0);
    };
    let generation = ring.state.generation.load(Ordering::Acquire);
    if generation & 1 != 0 {
        return None;
    }
    let (mut start, end) = ring.bounds();
    // A torn pair of offsets must not make the loops run for long.
    let mut length = (end.wrapping_sub(start) as usize).min(ring.bytes.len());
    if length > capacity {
        // Skip to the first line that starts inside the last `capacity` bytes.
        start = end.wrapping_sub(capacity as u32);
        length = capacity;
        let mut previous = ring.byte(start.wrapping_sub(1));
        while length != 0 && previous != b'\n' {
            previous = ring.byte(start);
            start = start.wrapping_add(1);
            length -= 1;
        }
    }
    for index in 0..length {
        // SAFETY: `index < capacity`, so the write is inside the output.
        unsafe {
            output
                .add(index)
                .write(ring.byte(start.wrapping_add(index as u32)))
        };
    }
    fence(Ordering::Acquire);
    (ring.state.generation.load(Ordering::Relaxed) == generation).then_some(length)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_of_the_capacity_is_not_cut() {
        let latest = Duration::new(u32::MAX.into(), 999_999_999);
        let level = Level::Information;
        let message = "x".repeat(message_capacity(level, "service.a"));
        let format = |text: &str| Line::format(latest, level, "service.a", format_args!("{text}"));
        let line = format(&message);
        assert!(line.bytes[..line.length].ends_with(b"x\n"));
        let line = format(&(message + "x"));
        assert!(line.bytes[..line.length].ends_with("x…\n".as_bytes()));
    }

    #[test]
    fn reader_more_than_two_gibibytes_behind_is_behind() {
        static BUFFER: RingBuffer<256> = RingBuffer::new();
        install(&BUFFER, || Duration::ZERO);
        record(Level::Error, "test", format_args!("kept"));
        let mut late = reader();
        // As if 3 GiB of lines, five of them counted here, came since its
        // last read.
        late.offset = late.offset.wrapping_sub(3 << 30);
        late.sequence = late.sequence.wrapping_sub(5);
        let mut buffer = [0; LINE_CAPACITY];
        let count = read(&mut late, &mut buffer);
        assert_eq!(&buffer[..count], b"(5 log messages lost)\n");
        let count = read(&mut late, &mut buffer);
        assert_eq!(&buffer[..count], b"[0.000] error test: kept\n");
    }
}
