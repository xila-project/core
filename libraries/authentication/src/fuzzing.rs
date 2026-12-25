//! Entry points for the fuzz harnesses in the repository `fuzz/` crate.
//!
//! The `fuzzing` feature enables this module. Firmware builds never enable it.

use crate::{Result, group::Group, user::User};

/// Parse the bytes of an account record read from the file `file_name`.
pub fn parse_user_record(bytes: &[u8], file_name: &str) -> Result<User> {
    crate::user::parse_user_record(bytes, file_name).map(|(user, _)| user)
}

/// Parse the bytes of a group record.
pub fn parse_group_record(bytes: &[u8]) -> Result<Group> {
    crate::group::parse_group_record(bytes)
}
