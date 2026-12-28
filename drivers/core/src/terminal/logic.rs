//! Terminal line editor state machine (Layer 1).
//!
//! Provides POSIX cooked-mode (canonical mode) line editing over raw serial input
//! with a fixed-capacity buffer and no heap allocations.
//!
//! The editor follows [`TerminalAttributes`]:
//!
//! - Canonical mode (default) buffers and edits a line, then delivers it on
//!   Enter. With echo off, the line is still edited the same way, but the only
//!   bytes written back are the `\r\n` that end a line (on Enter, and on
//!   Ctrl-C, which discards the line). This matches POSIX with `ECHO` clear and
//!   `ECHONL` set: a password prompt moves to the next line on Enter without
//!   revealing the password, its length or the edits made to it.
//! - Raw (non-canonical) mode delivers every byte as soon as it arrives, with
//!   no editing or translation: `\r`, Ctrl-C, Ctrl-D, backspace and escape
//!   sequences reach the reader unchanged. With echo on, each byte is written
//!   back verbatim.
//!
//! A line that starts with the prefix of a console protocol frame has no echo
//! after the prefix, as if echo were off. No person reads a frame, and it can
//! have a password. See decision record 0469.
//!
//! Switching from canonical to raw mode releases the partially typed line to
//! the reader, as POSIX does when `ICANON` is cleared.

use file_system::character_device::TerminalAttributes;

use super::ring_buffer::RingBuffer;

/// Sink for receiving echo bytes emitted by the line editor.
pub trait EchoSink {
    /// Emit echo bytes to the sink.
    fn emit(&mut self, bytes: &[u8]);
}

impl<F: FnMut(&[u8])> EchoSink for F {
    fn emit(&mut self, bytes: &[u8]) {
        self(bytes);
    }
}

impl EchoSink for alloc::vec::Vec<u8> {
    fn emit(&mut self, bytes: &[u8]) {
        self.extend_from_slice(bytes);
    }
}

/// A fixed-capacity buffer for collecting echo output without heap allocation.
#[derive(Debug, Clone, Copy)]
pub struct EchoBuffer<const CAP: usize> {
    storage: [u8; CAP],
    len: usize,
}

impl<const CAP: usize> Default for EchoBuffer<CAP> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const CAP: usize> EchoBuffer<CAP> {
    /// Create a new, empty `EchoBuffer`.
    pub const fn new() -> Self {
        Self {
            storage: [0; CAP],
            len: 0,
        }
    }

    /// Return the populated bytes as a slice.
    pub fn as_bytes(&self) -> &[u8] {
        &self.storage[..self.len]
    }

    /// Clear the buffer.
    pub fn clear(&mut self) {
        self.len = 0;
    }

    /// Number of bytes currently stored.
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Whether the buffer is empty.
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl<const CAP: usize> EchoSink for EchoBuffer<CAP> {
    fn emit(&mut self, bytes: &[u8]) {
        let to_copy = bytes.len().min(CAP - self.len);
        self.storage[self.len..self.len + to_copy].copy_from_slice(&bytes[..to_copy]);
        self.len += to_copy;
    }
}

/// ANSI escape sequence state machine.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum EscapeState {
    #[default]
    None,
    Esc,
    Csi,
    Ss3,
}

/// Result returned after processing an input byte.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ProcessResult {
    /// A complete line (or EOF) is now available in the completed buffer.
    pub line_ready: bool,
    /// An end-of-input (Ctrl-D on empty line) was reported.
    pub eof: bool,
}

impl ProcessResult {
    /// Construct an empty result indicating no line is completed yet.
    pub const fn empty() -> Self {
        Self {
            line_ready: false,
            eof: false,
        }
    }
}

/// UTF-8 character length from its leading byte.
const fn utf8_char_len(first_byte: u8) -> Option<usize> {
    if first_byte < 0x80 {
        Some(1)
    } else if first_byte >= 0xC2 && first_byte <= 0xDF {
        Some(2)
    } else if first_byte >= 0xE0 && first_byte <= 0xEF {
        Some(3)
    } else if first_byte >= 0xF0 && first_byte <= 0xF4 {
        Some(4)
    } else {
        None
    }
}

/// Canonical mode line editor with fixed-capacity line and type-ahead buffers.
///
/// `N` is the capacity of a single line being edited (default 256 bytes).
/// `Q` is the capacity of the completed line FIFO queue (default 512 bytes).
#[derive(Debug)]
pub struct LineEditor<const N: usize = 256, const Q: usize = 512> {
    line_buf: [u8; N],
    line_len: usize,
    completed: RingBuffer<Q>,
    prev_was_cr: bool,
    escape_state: EscapeState,
    discard_continuation: usize,
    eof: bool,
    attributes: TerminalAttributes,
}

impl<const N: usize, const Q: usize> Default for LineEditor<N, Q> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize, const Q: usize> LineEditor<N, Q> {
    /// Create a new, empty `LineEditor`.
    pub const fn new() -> Self {
        Self {
            line_buf: [0; N],
            line_len: 0,
            completed: RingBuffer::new(),
            prev_was_cr: false,
            escape_state: EscapeState::None,
            discard_continuation: 0,
            eof: false,
            attributes: TerminalAttributes::INTERACTIVE,
        }
    }

    /// Empty the line and overwrite its bytes, because they can be a password.
    fn clear_line(&mut self) {
        self.line_buf = [0; N];
        self.line_len = 0;
    }

    #[cfg(feature = "terminal_interrupt")]
    pub(super) fn cancel_line(&mut self) {
        self.clear_line();
        self.completed.clear();
        self.prev_was_cr = false;
        self.escape_state = EscapeState::None;
        self.discard_continuation = 0;
        self.eof = false;
    }

    /// Current line discipline settings.
    pub const fn attributes(&self) -> TerminalAttributes {
        self.attributes
    }

    /// Apply new line discipline settings.
    ///
    /// Leaving canonical mode moves the partially typed line to the reader
    /// queue (without a line feed); like raw input, bytes that do not fit in
    /// the queue are dropped. Entering canonical mode starts a fresh line, and
    /// bytes already queued stay readable.
    pub fn set_attributes(&mut self, attributes: TerminalAttributes) {
        if self.attributes.is_canonical() != attributes.is_canonical() {
            if !attributes.is_canonical() {
                self.completed.push_slice(&self.line_buf[..self.line_len]);
            }
            self.clear_line();
            self.prev_was_cr = false;
            self.escape_state = EscapeState::None;
            self.discard_continuation = 0;
        }
        self.attributes = attributes;
    }

    /// Emit `bytes` only when echo is on and the line is not a frame.
    fn echo<E: EchoSink>(&self, echo: &mut E, bytes: &[u8]) {
        let is_frame = self.line_buf[..self.line_len].starts_with(console_protocol::FRAME_PREFIX);
        if self.attributes.is_echo_enabled() && !is_frame {
            echo.emit(bytes);
        }
    }

    /// Feed a single input byte into the line editor.
    ///
    /// Echo output is appended to `echo`.
    pub fn feed_byte<E: EchoSink>(&mut self, byte: u8, echo: &mut E) -> ProcessResult {
        if !self.attributes.is_canonical() {
            return self.feed_raw_byte(byte, echo);
        }

        // 1. Process escape sequences.
        match self.escape_state {
            EscapeState::Esc => {
                match byte {
                    b'[' => self.escape_state = EscapeState::Csi,
                    b'O' => self.escape_state = EscapeState::Ss3,
                    _ => self.escape_state = EscapeState::None,
                }
                return ProcessResult::empty();
            }
            EscapeState::Csi => {
                if (0x20..=0x3F).contains(&byte) {
                    // Parameter or intermediate byte; keep reading CSI sequence.
                } else if (0x40..=0x7E).contains(&byte) {
                    // Final byte completes the CSI sequence.
                    self.escape_state = EscapeState::None;
                } else if byte == 0x1B {
                    self.escape_state = EscapeState::Esc;
                } else {
                    self.escape_state = EscapeState::None;
                }
                return ProcessResult::empty();
            }
            EscapeState::Ss3 => {
                // Any single byte completes the SS3 sequence.
                self.escape_state = EscapeState::None;
                return ProcessResult::empty();
            }
            EscapeState::None => {}
        }

        // Start of escape sequence.
        if byte == 0x1B {
            self.escape_state = EscapeState::Esc;
            return ProcessResult::empty();
        }

        // 2. CR / LF pair handling:
        // A lone '\n' following a completed '\r' line is swallowed.
        if self.prev_was_cr {
            self.prev_was_cr = false;
            if byte == b'\n' {
                return ProcessResult::empty();
            }
        }

        // 3. Enter keys: '\r' or '\n'.
        if byte == b'\r' {
            self.prev_was_cr = true;
            return self.commit_line(echo);
        }
        if byte == b'\n' {
            return self.commit_line(echo);
        }

        // 4. Backspace: 0x08 (\b) or 0x7F (DEL).
        if byte == 0x08 || byte == 0x7F {
            if self.line_len > 0 {
                // Pop all continuation bytes of the last UTF-8 character.
                while self.line_len > 0 && (self.line_buf[self.line_len - 1] & 0xC0) == 0x80 {
                    self.line_len -= 1;
                }
                // Pop leading byte of the UTF-8 character.
                if self.line_len > 0 {
                    self.line_len -= 1;
                }
                self.echo(echo, b"\x08 \x08");
            }
            return ProcessResult::empty();
        }

        // 5. Ctrl-U (0x15): erase current line.
        if byte == 0x15 {
            let char_count = self.line_buf[..self.line_len]
                .iter()
                .filter(|&&b| (b & 0xC0) != 0x80)
                .count();
            self.clear_line();
            for _ in 0..char_count {
                self.echo(echo, b"\x08 \x08");
            }
            return ProcessResult::empty();
        }

        // 6. Ctrl-C (0x03): discard line, echo ^C\r\n (\r\n with echo off), make EMPTY line (\n) available.
        if byte == 0x03 {
            self.clear_line();
            // With echo off, only the line break is written (POSIX `ECHONL`).
            if self.attributes.is_echo_enabled() {
                echo.emit(b"^C\r\n");
            } else {
                echo.emit(b"\r\n");
            }
            if self.completed.available_space() >= 1 {
                self.completed.push_byte(b'\n');
            } else {
                // Make room for the empty line delimiter.
                self.completed.drop_oldest(1);
                self.completed.push_byte(b'\n');
            }
            return ProcessResult {
                line_ready: true,
                eof: false,
            };
        }

        // 7. Ctrl-D (0x04): end-of-input on empty line, ignored on non-empty line.
        if byte == 0x04 {
            if self.line_len == 0 {
                self.eof = true;
                return ProcessResult {
                    line_ready: true,
                    eof: true,
                };
            }
            return ProcessResult::empty();
        }

        // 8. Tab (0x09): stored and echoed as a single space.
        if byte == 0x09 {
            if self.line_len < N {
                self.line_buf[self.line_len] = b' ';
                self.line_len += 1;
                self.echo(echo, b" ");
            } else {
                self.echo(echo, b"\x07");
            }
            return ProcessResult::empty();
        }

        // 9. Other control bytes below 0x20: ignored.
        if byte < 0x20 {
            return ProcessResult::empty();
        }

        // 10. Discard continuation bytes of an oversized UTF-8 character.
        if self.discard_continuation > 0 {
            if (0x80..=0xBF).contains(&byte) {
                self.discard_continuation -= 1;
                return ProcessResult::empty();
            }
            self.discard_continuation = 0;
        }

        // 11. Printable ASCII (0x20..=0x7E).
        if byte <= 0x7E {
            if self.line_len < N {
                self.line_buf[self.line_len] = byte;
                self.line_len += 1;
                self.echo(echo, &[byte]);
            } else {
                self.echo(echo, b"\x07");
            }
            return ProcessResult::empty();
        }

        // 12. UTF-8 continuation byte (0x80..=0xBF) arriving as part of an accepted character.
        if (0x80..=0xBF).contains(&byte) {
            if self.line_len < N {
                self.line_buf[self.line_len] = byte;
                self.line_len += 1;
                self.echo(echo, &[byte]);
            } else {
                self.echo(echo, b"\x07");
            }
            return ProcessResult::empty();
        }

        // 13. Multi-byte UTF-8 leading byte (2 to 4 bytes).
        if let Some(char_len) = utf8_char_len(byte) {
            let remaining = N - self.line_len;
            if remaining >= char_len {
                self.line_buf[self.line_len] = byte;
                self.line_len += 1;
                self.echo(echo, &[byte]);
            } else {
                // Character cannot fit in full; discard leading byte and subsequent continuation bytes.
                self.discard_continuation = char_len - 1;
                self.echo(echo, b"\x07");
            }
        }

        ProcessResult::empty()
    }

    /// Queue one byte for the reader in raw mode, echoing it verbatim if echo is on.
    ///
    /// The byte is dropped when the reader queue is full.
    fn feed_raw_byte<E: EchoSink>(&mut self, byte: u8, echo: &mut E) -> ProcessResult {
        if !self.completed.push_byte(byte) {
            return ProcessResult::empty();
        }
        self.echo(echo, &[byte]);
        ProcessResult {
            line_ready: true,
            eof: false,
        }
    }

    /// Feed multiple input bytes from a slice into the line editor.
    pub fn feed_slice<E: EchoSink>(&mut self, bytes: &[u8], echo: &mut E) -> ProcessResult {
        let mut any_line_ready = false;
        let mut any_eof = false;
        for &b in bytes {
            let res = self.feed_byte(b, echo);
            any_line_ready |= res.line_ready;
            any_eof |= res.eof;
        }
        ProcessResult {
            line_ready: any_line_ready,
            eof: any_eof,
        }
    }

    /// Feed bytes from `bytes` up to the end of the first line, returning how many were consumed.
    ///
    /// In canonical mode, feeding stops right after the byte that ends a line
    /// (Enter, Ctrl-C) or reports the end of input (Ctrl-D), so the caller can
    /// keep the remaining bytes and feed them later: attribute changes made in
    /// between, such as turning echo off before reading a password, then apply
    /// to the following line. In raw mode, every byte is consumed.
    ///
    /// A line ended by `\r` and directly followed by `\n` consumes that `\n`
    /// too, as the second half of a `\r\n` Enter key. Otherwise it would stay
    /// behind and reach the reader as a stray byte if raw mode were turned on
    /// before the next read.
    pub fn feed_until_line_end<E: EchoSink>(&mut self, bytes: &[u8], echo: &mut E) -> usize {
        let canonical = self.attributes.is_canonical();
        for (index, &byte) in bytes.iter().enumerate() {
            let result = self.feed_byte(byte, echo);
            if canonical && (result.line_ready || result.eof) {
                let mut consumed = index + 1;
                if self.prev_was_cr && bytes.get(consumed) == Some(&b'\n') {
                    // Swallowed as the second half of the pair.
                    self.feed_byte(b'\n', echo);
                    consumed += 1;
                }
                return consumed;
            }
        }
        bytes.len()
    }

    /// Commit the current line buffer followed by '\n' to the completed queue.
    fn commit_line<E: EchoSink>(&mut self, echo: &mut E) -> ProcessResult {
        let needed = self.line_len + 1; // Content plus newline
        if self.completed.available_space() >= needed {
            self.completed.push_slice(&self.line_buf[..self.line_len]);
            self.completed.push_byte(b'\n');
            self.clear_line();
            // The line break is written even with echo off (POSIX `ECHONL`).
            echo.emit(b"\r\n");
            ProcessResult {
                line_ready: true,
                eof: false,
            }
        } else {
            // Completed queue is full; preserve current line in buffer and ring the bell.
            self.echo(echo, b"\x07");
            ProcessResult::empty()
        }
    }

    /// Pop completed line bytes into `buffer`.
    ///
    /// Returns the number of bytes read.
    pub fn pop_completed(&mut self, buffer: &mut [u8]) -> usize {
        self.completed.pop_slice(buffer)
    }

    /// Whether the reader has something to collect: completed bytes or an end of input.
    pub fn is_readable(&self) -> bool {
        self.has_completed_bytes() || self.eof
    }

    /// Whether there are bytes of a completed line ready to be read.
    pub fn has_completed_bytes(&self) -> bool {
        !self.completed.is_empty()
    }

    /// Whether an end-of-input (Ctrl-D on empty line) was reported.
    pub const fn has_eof(&self) -> bool {
        self.eof
    }

    /// Check and consume the EOF flag. Returns `true` exactly once per Ctrl-D.
    pub fn take_eof(&mut self) -> bool {
        let was_eof = self.eof;
        self.eof = false;
        was_eof
    }

    /// Current uncommitted line content.
    pub fn current_line(&self) -> &[u8] {
        &self.line_buf[..self.line_len]
    }

    /// Number of completed bytes queued for the reader.
    pub fn completed_len(&self) -> usize {
        self.completed.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoEcho;

    impl EchoSink for NoEcho {
        fn emit(&mut self, _: &[u8]) {}
    }

    #[test]
    fn an_empty_line_keeps_no_typed_byte() {
        // Enter, Control+U and Control+C.
        for end in [b'\r', 0x15, 0x03] {
            let mut editor: LineEditor<16, 16> = LineEditor::new();
            editor.feed_slice(b"password", &mut NoEcho);
            assert_eq!(editor.current_line(), b"password");
            editor.feed_byte(end, &mut NoEcho);
            assert_eq!(editor.line_buf, [0; 16], "after byte {end}");
        }
    }

    #[test]
    fn a_change_to_raw_mode_keeps_no_typed_byte_in_the_line() {
        let mut editor: LineEditor<16, 16> = LineEditor::new();
        editor.feed_slice(b"password", &mut NoEcho);
        editor.set_attributes(TerminalAttributes::RAW);
        assert_eq!(editor.line_buf, [0; 16]);
        assert_eq!(editor.completed_len(), 8);
    }
}
