//! Log device contract (`/devices/log`, kind `b'l'`).
//!
//! A read gives the lines of the log ring buffer, from the oldest line that the
//! ring held at the open. Zero bytes mean that the reader has every line. A
//! later read on the same file gives the lines that came after, so a reader
//! follows the log with repeated reads. One read returns at most 192 bytes,
//! also with a larger buffer. If the ring dropped lines that the reader did not
//! read, the line `(N log messages lost)` comes first.
//!
//! `SET_SOURCE` changes an opening into a writer for one source, for example a
//! packaged service. The input is the name of the source in UTF-8, with zero
//! bytes after it. Each line that the opening then gets becomes a record of
//! this source with the level information, or two records if the line is longer
//! than one line of the ring. `…` marks a record that does not have the end of
//! the line. Text after two records is lost. A write takes at most one line and
//! returns its length, so write the rest again.
//!
//! An opening can write 8 lines at once, then one line each 10 seconds. The next
//! record gives the number of lines that were dropped. If no record comes after
//! them, the close writes this number and the end of the dropped text.
//!
//! A writer refuses every command, so its holder cannot change the source, a
//! level or the ring. `write` fails with `Unsupported` before `SET_SOURCE`, and
//! `SET_SOURCE` fails with `Unsupported` if the driver has no write side.
//!
//! A level is one byte: 0 is off, then 1 error, 2 warning, 3 information,
//! 4 debug and 5 trace.
//!
//! | Number | Command             | Direction | Input | Output         | Effect                          |
//! |--------|---------------------|-----------|-------|----------------|---------------------------------|
//! | `0x00` | `GET_LEVELS`        | Read      | `()`  | `LogLevelsAbi` | Returns the levels.             |
//! | `0x01` | `SET_CONSOLE_LEVEL` | Write     | `u8`  | `()`           | Sets the level of the console.  |
//! | `0x02` | `SET_RING_LEVEL`    | Write     | `u8`  | `()`           | Sets the level of the ring.     |
//! | `0x03` | `CLEAR`             | Write     | `()`  | `()`           | Removes every line of the ring. |
//! | `0x04` | `SET_SOURCE`        | Write     | name  | `()`           | Changes the opening to a writer.|

use file_system::define_command;

/// Path of the log device node in the virtual file system.
pub const LOG_PATH: &str = "/devices/log";

/// The largest number of bytes in the name of a source.
pub const SOURCE_CAPACITY: usize = 48;

shared::plain_data! {
    #[repr(C)]
    /// The run-time levels.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct LogLevelsAbi {
        /// Level of the console.
        pub console: u8,
        /// Level of the ring buffer.
        pub ring: u8,
    }
}

define_command!(GET_LEVELS, Read, crate::kind::LOG, 0, (), LogLevelsAbi);
define_command!(SET_CONSOLE_LEVEL, Write, crate::kind::LOG, 1, u8, ());
define_command!(SET_RING_LEVEL, Write, crate::kind::LOG, 2, u8, ());
define_command!(CLEAR, Write, crate::kind::LOG, 3, (), ());
define_command!(
    SET_SOURCE,
    Write,
    crate::kind::LOG,
    4,
    [u8; SOURCE_CAPACITY],
    ()
);
