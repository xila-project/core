//! Identifiers of the values in [`Message::Property`](crate::Message::Property).
//!
//! Each value is text for a program and is never translated. The responder
//! leaves out a property that it does not have. A new property does not need a
//! new protocol version, because the host ignores an unknown identifier. The
//! meaning of an identifier never changes.

/// Identifier of the board, for example `wt32-sc01-plus`.
pub const BOARD: u8 = 1;
/// Xila version, for example `0.1.0`.
pub const VERSION: u8 = 2;
/// Short commit of the firmware. It ends with `-dirty` when the source had
/// changes.
pub const COMMIT: u8 = 3;
/// Build date of the firmware, `YYYY-MM-DD` in UTC.
pub const BUILD_DATE: u8 = 4;
/// Rust target of the firmware.
pub const TARGET: u8 = 5;
/// Digest of the flash layout of the firmware: the name of the algorithm, a
/// colon and the digest in lowercase hexadecimal digits, for example
/// `sha256:` and 64 digits.
pub const FLASH_LAYOUT: u8 = 6;
/// Locale of the firmware, for example `en`.
pub const LOCALE: u8 = 7;
/// Size of the system volume in bytes, a decimal number. Only in a session with the
/// state `Unprivileged` or `Privileged`.
pub const STORAGE_SIZE: u8 = 8;
/// Free space of the system volume in bytes, a decimal number. Only in the same
/// states as [`STORAGE_SIZE`].
pub const STORAGE_FREE: u8 = 9;
/// Number of the storage formats that the firmware reads and writes, a decimal number.
/// A firmware with another number cannot read the storage of this one. This value
/// belongs to the firmware and not to the volume, so it needs no sign-in.
pub const STORAGE_FORMAT: u8 = 10;
/// Name of the user of the session. Only after the sign-in, and not in the state
/// `Disabled`. A member of the group `sudo` who signed in with frames has a
/// session of `root`.
pub const USER_NAME: u8 = 11;
