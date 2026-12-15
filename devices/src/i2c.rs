//! I2C device node control contract (`/devices/i2c/<name>`).
//!
//! Control commands (kind `b'i'`), all with a `version` field first that must
//! equal [`ABI_VERSION`] and reserved fields that must be zero:
//! - `SELECT_ADDRESS` (write): 7-bit address, or 10-bit when the controller
//!   reports `ten_bit` support.
//! - `GET_FREQUENCY` (read): configured and maximum frequency.
//! - `SET_FREQUENCY` (write): new frequency, `0 < hz <= max_frequency_hz`. The
//!   controller must accept the frequency, otherwise the request fails with
//!   `Unsupported` and the previous frequency stays.
//! - `WRITE_READ` (write): write then read in one transaction with repeated
//!   START, against the selected address. Lengths are at most
//!   [`MAX_TRANSFER_LENGTH`] and at least one of them must be non-zero.
//! - `TRANSACTION` (write): send up to [`MAX_TRANSACTION_SEGMENTS`] segments
//!   against the selected address. Adjacent segments in the same direction
//!   share one address phase. Each direction change sends a repeated START.
//!   The controller sends one STOP at the end.

use file_system::define_command;

/// Version carried in the first field of every command input and output.
pub const ABI_VERSION: u16 = 1;

/// Largest write or read length of one `WRITE_READ` transfer.
pub const MAX_TRANSFER_LENGTH: usize = 64;

/// Maximum number of segments in one `TRANSACTION`.
pub const MAX_TRANSACTION_SEGMENTS: usize = 8;

/// Maximum total number of data bytes sent and received in one `TRANSACTION`.
pub const MAX_TRANSACTION_LENGTH: usize = 128;

/// Direction value for a write segment.
pub const TRANSACTION_WRITE: u8 = 0;

/// Direction value for a read segment.
pub const TRANSACTION_READ: u8 = 1;

shared::plain_data! {
    #[repr(C)]
    /// Input of `SELECT_ADDRESS`.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct SelectAddressInput {
        pub version: u16,
        /// `0` selects a 7-bit address, `1` a 10-bit address.
        pub ten_bit: u8,
        pub reserved: u8,
        pub address: u16,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Output of `GET_FREQUENCY`.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct FrequencyOutput {
        pub version: u16,
        /// `1` when the controller supports 10-bit addresses.
        pub ten_bit_supported: u8,
        pub reserved: u8,
        pub frequency_hz: u32,
        pub max_frequency_hz: u32,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Input of `SET_FREQUENCY`.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct SetFrequencyInput {
        pub version: u16,
        pub reserved: u16,
        pub frequency_hz: u32,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Input of `WRITE_READ`. Only the first `write_length` bytes of `write` are sent.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct WriteReadInput {
        pub version: u16,
        pub write_length: u8,
        pub read_length: u8,
        pub write: [u8; MAX_TRANSFER_LENGTH],
    }
}

impl Default for WriteReadInput {
    fn default() -> Self {
        Self {
            version: ABI_VERSION,
            write_length: 0,
            read_length: 0,
            write: [0; MAX_TRANSFER_LENGTH],
        }
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Output of `WRITE_READ`. The first `read_length` bytes of `read` are valid.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct WriteReadOutput {
        pub version: u16,
        pub read_length: u8,
        pub reserved: u8,
        pub read: [u8; MAX_TRANSFER_LENGTH],
    }
}

impl Default for WriteReadOutput {
    fn default() -> Self {
        Self {
            version: ABI_VERSION,
            read_length: 0,
            reserved: 0,
            read: [0; MAX_TRANSFER_LENGTH],
        }
    }
}

define_command!(
    SELECT_ADDRESS,
    Write,
    crate::kind::I2C,
    0,
    SelectAddressInput,
    ()
);
define_command!(
    GET_FREQUENCY,
    Read,
    crate::kind::I2C,
    1,
    (),
    FrequencyOutput
);
define_command!(
    SET_FREQUENCY,
    Write,
    crate::kind::I2C,
    2,
    SetFrequencyInput,
    ()
);
define_command!(
    WRITE_READ,
    Write,
    crate::kind::I2C,
    3,
    WriteReadInput,
    WriteReadOutput
);

shared::plain_data! {
    #[repr(C)]
    /// One segment in a transaction.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct TransactionSegment {
        /// [`TRANSACTION_WRITE`] or [`TRANSACTION_READ`].
        pub direction: u8,
        /// Number of bytes in this segment. A single zero-length write
        /// probes the selected address, if the controller supports probing.
        pub length: u8,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Input of `TRANSACTION`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct TransactionInput {
        pub version: u16,
        /// Number of entries used in `segments`. Must be at least one.
        pub segment_count: u8,
        pub reserved: u8,
        pub segments: [TransactionSegment; MAX_TRANSACTION_SEGMENTS],
        /// Write data packed in segment order, without space for read segments.
        pub write: [u8; MAX_TRANSACTION_LENGTH],
    }
}

impl Default for TransactionInput {
    fn default() -> Self {
        Self {
            version: ABI_VERSION,
            segment_count: 0,
            reserved: 0,
            segments: [TransactionSegment::default(); MAX_TRANSACTION_SEGMENTS],
            write: [0; MAX_TRANSACTION_LENGTH],
        }
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Output of `TRANSACTION`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct TransactionOutput {
        pub version: u16,
        pub read_length: u8,
        pub reserved: u8,
        /// The first `read_length` bytes contain read data in segment order.
        pub read: [u8; MAX_TRANSACTION_LENGTH],
    }
}

impl Default for TransactionOutput {
    fn default() -> Self {
        Self {
            version: ABI_VERSION,
            read_length: 0,
            reserved: 0,
            read: [0; MAX_TRANSACTION_LENGTH],
        }
    }
}

define_command!(
    TRANSACTION,
    Write,
    crate::kind::I2C,
    4,
    TransactionInput,
    TransactionOutput
);
