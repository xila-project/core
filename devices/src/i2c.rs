//! I2C device node control contract (`/devices/i2c/<name>`).
//!
//! Control commands (kind `b'i'`), all with a `version` field first that must
//! equal [`ABI_VERSION`] and reserved fields that must be zero:
//! - `SELECT_ADDRESS` (write): 7-bit address, or 10-bit when the controller
//!   reports `ten_bit` support.
//! - `GET_FREQUENCY` (read): configured and maximum frequency.
//! - `SET_FREQUENCY` (write): new frequency, `0 < hz <= max_frequency_hz`. The
//!   node opens the bus once with the new frequency. A failed request keeps the
//!   previous frequency. It returns `Unsupported` for a frequency that the
//!   controller rejects, `WouldBlock` when another handle holds the bus, and
//!   `InputOutput` when the bus does not open.
//! - `TRANSACTION` (write): send up to [`MAX_TRANSACTION_SEGMENTS`] segments
//!   and [`MAX_TRANSACTION_LENGTH`] total data bytes to the selected address.
//!   Adjacent segments in the same direction share an address phase. Each
//!   direction change sends a repeated START. One STOP ends the transaction.
//!   A single empty write probes the address when the controller supports it.
//!   A failed transaction can leave earlier bus operations in effect. Read
//!   data is valid only when the command succeeds.

use file_system::define_command;

/// Version carried in the first field of every command input and output.
pub const ABI_VERSION: u16 = 1;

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

// Command 3 was WRITE_READ. Keep its identifier unused.
define_command!(
    TRANSACTION,
    Write,
    crate::kind::I2C,
    4,
    TransactionInput,
    TransactionOutput
);

#[cfg(test)]
mod tests {
    use super::{
        ABI_VERSION, MAX_TRANSACTION_LENGTH, TransactionInput, TransactionOutput,
        TransactionSegment,
    };

    #[test]
    fn default_transaction_input_is_empty_and_versioned() {
        let input = TransactionInput::default();
        assert_eq!(input.version, ABI_VERSION);
        assert_eq!(input.segment_count, 0);
        assert_eq!(input.reserved, 0);
        assert!(
            input
                .segments
                .iter()
                .all(|segment| *segment == TransactionSegment::default())
        );
        assert_eq!(input.write, [0; MAX_TRANSACTION_LENGTH]);
    }

    #[test]
    fn default_transaction_output_is_empty_and_versioned() {
        let output = TransactionOutput::default();
        assert_eq!(output.version, ABI_VERSION);
        assert_eq!(output.read_length, 0);
        assert_eq!(output.reserved, 0);
        assert_eq!(output.read, [0; MAX_TRANSACTION_LENGTH]);
    }
}
