//! The write side of `/devices/log`: an opening after `SET_SOURCE`.

use alloc::vec::Vec;
use core::fmt::{self, Write};
use io_error::{Kind, Result};
use log::{Level, ring};
use portable_atomic_util::Arc;

/// The lines that an opening can write at once.
const BURST: u8 = 8;

/// The seconds until an opening can write one more line.
const REFILL_SECONDS: u32 = 10;

/// The bytes of the longest count, `(4294967295 lines dropped) `.
const COUNT_CAPACITY: usize = 27;

/// Each line that the opening gets becomes one record of `source`, or two if
/// one line of the ring is too short for it.
///
/// Many programs give one line in several writes: `eprintln!` of Rust makes
/// one write for each part of the text. `line` keeps the parts, and it has
/// memory only while a line is not complete.
pub(super) struct Writer {
    source: Arc<str>,
    /// The start of a line that is not complete. It has one byte more than two
    /// records if the line is longer.
    line: Vec<u8>,
    /// The end of the dropped text, at most one record. It has memory only while
    /// `dropped` is not zero.
    tail: Vec<u8>,
    /// Lines that the limit dropped since the last record.
    dropped: u32,
    /// The time of the last refill, in seconds since boot.
    refilled: u32,
    /// The lines that the opening can write now.
    available: u8,
}

impl Writer {
    /// `source` ends at its first zero byte.
    pub(super) fn new(source: &[u8]) -> Result<Self> {
        let length = source.iter().position(|&byte| byte == 0);
        let source = &source[..length.unwrap_or(source.len())];
        let source = core::str::from_utf8(source).map_err(|_| Kind::InvalidArgument)?;
        if source.is_empty() || source.contains(char::is_control) {
            return Err(Kind::InvalidArgument);
        }
        Ok(Self {
            source: source.into(),
            line: Vec::new(),
            tail: Vec::new(),
            dropped: 0,
            refilled: ring::now().map_or(0, |now| now.as_secs() as u32),
            available: BURST,
        })
    }

    /// The writer of a duplicate. Its limit starts with the same rest of the
    /// burst. After that, the two limits are independent.
    pub(super) fn duplicate(&self) -> Self {
        Self {
            source: self.source.clone(),
            line: Vec::new(),
            tail: Vec::new(),
            dropped: 0,
            ..*self
        }
    }

    /// The bytes of a message that fit in one record.
    fn capacity(&self) -> usize {
        ring::message_capacity(Level::Information, &self.source)
    }

    /// Take the bytes up to the first line feed and return their count. One
    /// call takes at most one line, so a large buffer needs several calls.
    pub(super) fn write(&mut self, bytes: &[u8]) -> usize {
        let end = bytes.iter().position(|&byte| byte == b'\n');
        let text = &bytes[..end.unwrap_or(bytes.len())];
        let count = text.len() + usize::from(end.is_some());
        if end.is_some() && self.line.is_empty() {
            self.record(text);
            return count;
        }
        let room = 2 * self.capacity() + 1 - self.line.len();
        let kept = &text[..text.len().min(room)];
        if self.line.try_reserve_exact(kept.len()).is_err() {
            self.end_line();
            self.record(text);
            return count;
        }
        self.line.extend_from_slice(kept);
        if end.is_some() {
            self.end_line();
        }
        count
    }

    /// Write the line that has no line feed. If the limit dropped lines since the
    /// last record, also write their count and the end of their text, which often
    /// is the reason why the program ends. This does not need the limit.
    pub(super) fn close(mut self) {
        self.end_line();
        if self.dropped != 0 {
            self.print(self.dropped, &self.tail);
        }
    }

    fn end_line(&mut self) {
        let line = core::mem::take(&mut self.line);
        self.record(&line);
    }

    fn record(&mut self, text: &[u8]) {
        let text = text.strip_suffix(b"\r").unwrap_or(text);
        if text.trim_ascii().is_empty() {
            return;
        }
        if !self.is_admitted() {
            self.dropped = self.dropped.saturating_add(1);
            self.keep(text);
            return;
        }
        self.print(self.dropped, text);
        self.dropped = 0;
        self.tail = Vec::new();
    }

    /// Add dropped text to `tail`, and remove the oldest text.
    fn keep(&mut self, text: &[u8]) {
        let capacity = self.capacity();
        let additional = capacity - self.tail.len();
        if self.tail.try_reserve_exact(additional).is_err() {
            return;
        }
        let text = &text[text.len().saturating_sub(capacity)..];
        let excess = (self.tail.len() + 1 + text.len()).saturating_sub(capacity);
        self.tail.drain(..excess.min(self.tail.len()));
        if !self.tail.is_empty() {
            self.tail.push(b' ');
        }
        self.tail.extend_from_slice(text);
    }

    /// Write `text` in one record, or in two. The rest is lost.
    fn print(&self, dropped: u32, text: &[u8]) {
        let capacity = self.capacity();
        let count = if dropped == 0 { 0 } else { COUNT_CAPACITY };
        let (first, rest) = split(text, capacity - count);
        let (second, lost) = split(rest, capacity);
        self.print_part(dropped, first, !rest.is_empty());
        if !rest.is_empty() {
            self.print_part(0, second, !lost.is_empty());
        }
    }

    #[inline(never)]
    fn print_part(&self, dropped: u32, text: &[u8], is_cut: bool) {
        let part = Part {
            dropped,
            text,
            is_cut,
        };
        log::information!(target: &*self.source, "{part}");
    }

    /// Whether the limit admits one more line. There is no limit without a
    /// ring, which has the clock.
    fn is_admitted(&mut self) -> bool {
        let Some(now) = ring::now() else {
            return true;
        };
        let refills = (now.as_secs() as u32).wrapping_sub(self.refilled) / REFILL_SECONDS;
        self.refilled = self.refilled.wrapping_add(refills * REFILL_SECONDS);
        self.available = refills
            .saturating_add(self.available.into())
            .min(BURST.into()) as u8;
        if self.available == 0 {
            return false;
        }
        self.available -= 1;
        true
    }
}

/// Split `text` after at most `limit` bytes, but not inside a character, which
/// has at most 3 continuation bytes.
fn split(text: &[u8], limit: usize) -> (&[u8], &[u8]) {
    if text.len() <= limit {
        return (text, &[]);
    }
    let mut end = limit;
    while end > limit - 3 && text[end] & 0xC0 == 0x80 {
        end -= 1;
    }
    text.split_at(end)
}

/// The text of one record. A program selects the bytes, so the text has no
/// control character except the tab, and no invalid UTF-8. The replacements are
/// not longer than the bytes, so the text still fits in the record.
struct Part<'a> {
    dropped: u32,
    text: &'a [u8],
    /// The line continues in the next record, or its rest is lost.
    is_cut: bool,
}

impl fmt::Display for Part<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.dropped != 0 {
            write!(formatter, "({} lines dropped) ", self.dropped)?;
        }
        for chunk in self.text.utf8_chunks() {
            for character in chunk.valid().chars() {
                let is_unsafe = character.is_control() && character != '\t';
                formatter.write_char(if is_unsafe { ' ' } else { character })?;
            }
            if !chunk.invalid().is_empty() {
                formatter.write_char('?')?;
            }
        }
        if self.is_cut {
            formatter.write_char('…')?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{format, string::ToString};

    #[test]
    fn a_record_is_safe_text() {
        let mut part = Part {
            dropped: 0,
            text: b"\x1b[31ma\tb\0\xc2\x9b\xff\xe2\x82",
            is_cut: false,
        };
        assert_eq!(part.to_string(), " [31ma\tb  ??");
        (part.dropped, part.is_cut) = (u32::MAX, true);
        assert_eq!(
            part.to_string(),
            "(4294967295 lines dropped)  [31ma\tb  ??…"
        );
        part.text = b"";
        part.is_cut = false;
        assert_eq!(part.to_string().len(), COUNT_CAPACITY);
    }

    #[test]
    fn a_split_does_not_cut_a_character() {
        assert_eq!(split(b"12345", 5), (&b"12345"[..], &b""[..]));
        for (character, before) in [("x", 5), ("é", 4), ("€", 3), ("🦀", 2)] {
            let start = "x".repeat(before);
            let rest = format!("{character}y");
            let text = format!("{start}{rest}");
            assert_eq!(
                split(text.as_bytes(), 5),
                (start.as_bytes(), rest.as_bytes())
            );
        }
    }

    #[test]
    fn the_tail_keeps_the_end_of_the_dropped_text() {
        let mut writer = Writer::new(b"service.a").unwrap();
        let capacity = writer.capacity();
        writer.keep(b"first");
        writer.keep(b"second");
        assert_eq!(writer.tail, b"first second");
        let last = [b'x'; 100];
        writer.keep(&last);
        writer.keep(&last);
        assert_eq!(writer.tail.len(), capacity);
        assert!(writer.tail.ends_with(&[b" ", &last[..]].concat()));
        writer.keep(&[b'y'; 1000]);
        assert_eq!(writer.tail, b"y".repeat(capacity));
        assert_eq!(writer.tail.capacity(), capacity);
    }

    #[test]
    fn a_source_is_a_name() {
        for source in [&b""[..], b"\0name", b"a\nb", b"\xff"] {
            assert_eq!(Writer::new(source).err(), Some(Kind::InvalidArgument));
        }
        assert_eq!(&*Writer::new(b"service.a\0\0").unwrap().source, "service.a");
    }
}
