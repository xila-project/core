//! Entry points for the fuzz harnesses in the repository `fuzz/` crate.
//!
//! The `fuzzing` feature enables this module. Firmware builds never enable it.

use crate::{Result, group::Group, user::User};

/// Parse the bytes of an account record.
pub fn parse_user_record(bytes: &[u8]) -> Result<User> {
    crate::user::parse_user_record(bytes)
}

/// Parse the bytes of a group record.
pub fn parse_group_record(bytes: &[u8]) -> Result<Group> {
    crate::group::parse_group_record(bytes)
}
