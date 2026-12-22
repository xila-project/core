//! ADC device node control contract (`/devices/adc/<name>`).
//!
//! # Control commands (kind `b'a'`)
//!
//! | Number | Command           | Direction | Input              | Output             | Effect                                        |
//! |--------|-------------------|-----------|--------------------|--------------------|-----------------------------------------------|
//! | `0x00` | `GET_INFO`        | Read      | `VersionAbi`       | `InfoAbi`          | Returns channels, resolution and reference.   |
//! | `0x01` | `SELECT_CHANNEL`  | Write     | `SelectChannelAbi` | `VersionAbi`       | Selects the channel used by plain reads.      |
//! | `0x02` | `READ_MILLIVOLTS` | Read      | `VersionAbi`       | `MillivoltsAbi`    | Converts the selected channel to millivolts.  |
//! | `0x03` | `GET_CAPABILITIES` | Read | `VersionAbi` | `CapabilitiesAbi` | Reports supported operations. |
//! | `0x04` | `CONFIGURE` | Write | `ConfigurationAbi` | `InfoAbi` | Changes settings until close. |
//! | `0x05` | `RESERVE_CHANNEL` | Write | `SelectChannelAbi` | `VersionAbi` | Selects and reserves a channel. |
//! | `0x06` | `RELEASE_CHANNEL` | Write | `VersionAbi` | `VersionAbi` | Releases the reservation. |
//! | `0x07` | `SET_SAMPLING` | Write | `SamplingAbi` | `VersionAbi` | Limits samples per read. |
//!
//! Every struct starts with a `version` field equal to [`ABI_VERSION`] and its
//! reserved fields must be zero; otherwise the command fails with
//! `InvalidArgument`. A channel outside `0..channels` is `InvalidArgument`,
//! and `READ_MILLIVOLTS` requires calibration or a fixed reference voltage.
//! Otherwise it returns `Unsupported`. `GET_CAPABILITIES` reports this through
//! the `MILLIVOLTS` flag.

use file_system::define_command;

/// Version of every ADC control ABI struct in this module.
pub const ABI_VERSION: u16 = 1;

shared::plain_data! {
    #[repr(C)]
    /// Carries only the ABI version. Used as input of queries and output of commands
    /// that have no other payload.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct VersionAbi {
        pub version: u16,
        pub reserved: u16,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Converter geometry. `reference_millivolts` is meaningful only when
    /// `reference_present` is 1.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct InfoAbi {
        pub version: u16,
        pub channels: u8,
        pub resolution_bits: u8,
        pub reference_millivolts: u32,
        pub reference_present: u8,
        pub reserved: [u8; 3],
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Selects the channel used by plain reads.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct SelectChannelAbi {
        pub version: u16,
        pub channel: u8,
        pub reserved: u8,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// One conversion in millivolts.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct MillivoltsAbi {
        pub version: u16,
        pub reserved: u16,
        pub millivolts: u32,
    }
}

define_command!(GET_INFO, Read, crate::kind::ADC, 0x00, VersionAbi, InfoAbi);
define_command!(
    SELECT_CHANNEL,
    Write,
    crate::kind::ADC,
    0x01,
    SelectChannelAbi,
    VersionAbi
);
define_command!(
    READ_MILLIVOLTS,
    Read,
    crate::kind::ADC,
    0x02,
    VersionAbi,
    MillivoltsAbi
);

// Capability bits in the `flags` that `GET_CAPABILITIES` returns.

/// `CONFIGURE` can change the resolution.
pub const RESOLUTION: u16 = 1;
/// `CONFIGURE` can change the reference voltage.
pub const REFERENCE: u16 = 2;
/// `CONFIGURE` can change the attenuation.
pub const ATTENUATION: u16 = 4;
/// `READ_MILLIVOLTS` works, because the controller has calibration or a fixed
/// reference voltage. The bit follows the current settings, so `CONFIGURE` can
/// change it. Without the bit, `READ_MILLIVOLTS` returns `Unsupported`.
pub const MILLIVOLTS: u16 = 8;
/// `RESERVE_CHANNEL` and `RELEASE_CHANNEL` work. The adapter always sets it.
pub const RESERVATION: u16 = 16;
/// `SET_SAMPLING` accepts more than one sample per read. The adapter sets it
/// when the `buffered-sampling` Cargo feature is on.
pub const BUFFERED_SAMPLING: u16 = 32;

/// Leave the attenuation unchanged. Zero selects zero decibels.
pub const KEEP_ATTENUATION: u8 = u8::MAX;
/// Upper bound on conversions per read. The default is one.
pub const MAXIMUM_SAMPLES: u8 = 16;

shared::plain_data! {
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct CapabilitiesAbi {
        pub version: u16,
        pub flags: u16,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Zero keeps the current resolution or reference. Use [`KEEP_ATTENUATION`]
    /// to keep the current attenuation. All changes apply together.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct ConfigurationAbi {
        pub version: u16,
        pub resolution_bits: u8,
        pub attenuation_tenths_decibel: u8,
        pub reference_millivolts: u32,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Read up to this many samples into the caller's buffer per read.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct SamplingAbi {
        pub version: u16,
        pub samples: u8,
        pub reserved: u8,
    }
}

define_command!(
    GET_CAPABILITIES,
    Read,
    crate::kind::ADC,
    3,
    VersionAbi,
    CapabilitiesAbi
);
define_command!(
    CONFIGURE,
    Write,
    crate::kind::ADC,
    4,
    ConfigurationAbi,
    InfoAbi
);
define_command!(
    RESERVE_CHANNEL,
    Write,
    crate::kind::ADC,
    5,
    SelectChannelAbi,
    VersionAbi
);
define_command!(
    RELEASE_CHANNEL,
    Write,
    crate::kind::ADC,
    6,
    VersionAbi,
    VersionAbi
);
define_command!(
    SET_SAMPLING,
    Write,
    crate::kind::ADC,
    7,
    SamplingAbi,
    VersionAbi
);
