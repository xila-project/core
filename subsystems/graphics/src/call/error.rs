//! Status codes returned to callers. They are part of the call ABI.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum Error {
    InvalidArgumentsCount = 1,
    InvalidMemory = 2,
    Unavailable = 3,
    Unsupported = 4,
    InvalidHandle = 5,
    /// A limit of the host stopped the call: a table that is full, or memory
    /// that is short (see `execute`). The call had no effect. Calls that
    /// release or read stay possible, so a caller can free memory and retry.
    ResourceLimit = 6,
    InvalidValue = 7,
    NativeFailure = 8,
    BufferTooSmall = 9,
    End = 10,
}

pub type Result<T> = core::result::Result<T, Error>;
