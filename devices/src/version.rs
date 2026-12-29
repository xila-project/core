//! The version header of the control messages of the peripheral nodes.

use io_error::{Kind, Result};

shared::plain_data! {
    #[repr(C)]
    /// Carries only the version of the interface of a class. Input of the queries, and
    /// output of the commands that have no other payload.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct VersionAbi {
        pub version: u16,
        pub reserved: u16,
    }
}

impl VersionAbi {
    pub const fn new(version: u16) -> Self {
        Self {
            version,
            reserved: 0,
        }
    }

    /// Refuses another version than `version`, and a reserved field that is not zero.
    pub fn check(&self, version: u16) -> Result<()> {
        check_request(*self == Self::new(version))
    }
}

/// Refuses a request that is not `valid` with `InvalidArgument`: it has another version, a
/// reserved field that is not zero, or a value out of range.
pub const fn check_request(valid: bool) -> Result<()> {
    if valid {
        Ok(())
    } else {
        Err(Kind::InvalidArgument)
    }
}
