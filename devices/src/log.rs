//! Log device contract (`/devices/log`, kind `b'l'`).
//!
//! A read gives the lines of the log ring buffer, from the oldest line that the
//! ring held at the open. Zero bytes mean that the reader has every line. A
//! later read on the same file gives the lines that came after, so a reader
//! follows the log with repeated reads. One read returns at most 192 bytes,
//! also with a larger buffer. If the ring dropped lines that the reader did not
//! read, the line `(N log messages lost)` comes first. `write` fails with
//! `Unsupported`.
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

use file_system::define_command;

/// Path of the log device node in the virtual file system.
pub const LOG_PATH: &str = "/devices/log";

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
