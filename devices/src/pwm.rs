//! PWM device node control contract (`/devices/pwm/<name>`).
//!
//! # Control commands (kind `b'p'`)
//!
//! | Number | Command            | Direction | Input              | Output        | Effect                                        |
//! |--------|--------------------|-----------|--------------------|---------------|-----------------------------------------------|
//! | `0x00` | `GET_INFO`         | Read      | `PwmVersionAbi`    | `PwmInfoAbi`  | Returns channel count, max duty and period.   |
//! | `0x01` | `SET_FREQUENCY`    | Write     | `PwmFrequencyAbi`  | `PwmInfoAbi`  | Sets the channel period in hertz.             |
//! | `0x02` | `SET_DUTY_PERMILLE`| Write     | `PwmDutyPermilleAbi`| `PwmInfoAbi` | Sets duty as 0..=1000 per mille of max duty.  |
//! | `0x03` | `GET_CAPABILITIES` | Read | `PwmVersionAbi` | `PwmCapabilitiesAbi` | Reports controls and timer sharing. |
//! | `0x04` | `SET_ENABLED` | Write | `PwmSwitchAbi` | `PwmVersionAbi` | Enables the output. Write only. |
//! | `0x05` | `SET_INVERTED` | Write | `PwmSwitchAbi` | `PwmVersionAbi` | Inverts polarity. Write only. |
//! | `0x06` | `APPLY` | Write | `PwmUpdateAbi` | `PwmInfoAbi` | Latches frequency and duty together. |
//!
//! Every struct starts with a `version` field equal to [`ABI_VERSION`] and
//! carries zeroed `reserved` fields. A wrong version, a non-zero reserved field
//! or an out-of-range value is `InvalidArgument`. A frequency the controller
//! cannot express, or a fixed-period controller, is `Unsupported`.

use file_system::define_command;

/// Version of every PWM control ABI struct in this module.
pub const ABI_VERSION: u16 = 1;

/// Largest value accepted by [`SET_DUTY_PERMILLE`].
pub const PERMILLE_FULL_SCALE: u16 = 1_000;

shared::plain_data! {
    #[repr(C)]
    /// Carries only the ABI version and a reserved field. Input of [`GET_INFO`].
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct PwmVersionAbi {
        pub version: u16,
        pub reserved: u16,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Channel description returned by queries and duty or frequency changes.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct PwmInfoAbi {
        pub version: u16,
        /// Number of channels on the controller.
        pub channel_count: u16,
        /// Duty value that means 100 percent on this channel.
        pub max_duty_cycle: u16,
        pub reserved: u16,
        /// Current period of this channel in hertz.
        pub frequency_hz: u32,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Input of [`SET_FREQUENCY`].
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct PwmFrequencyAbi {
        pub version: u16,
        pub reserved: u16,
        pub frequency_hz: u32,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Input of [`SET_DUTY_PERMILLE`]. `permille` is 0..=[`PERMILLE_FULL_SCALE`].
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct PwmDutyPermilleAbi {
        pub version: u16,
        pub permille: u16,
    }
}

define_command!(
    GET_INFO,
    Read,
    crate::kind::PWM,
    0x00,
    PwmVersionAbi,
    PwmInfoAbi
);
define_command!(
    SET_FREQUENCY,
    Write,
    crate::kind::PWM,
    0x01,
    PwmFrequencyAbi,
    PwmInfoAbi
);
define_command!(
    SET_DUTY_PERMILLE,
    Write,
    crate::kind::PWM,
    0x02,
    PwmDutyPermilleAbi,
    PwmInfoAbi
);

pub const ENABLE: u8 = 1;
pub const POLARITY: u8 = 2;
pub const ATOMIC_UPDATE: u8 = 4;
pub const SHARED_TIMER: u8 = 8;

shared::plain_data! {
    #[repr(C)]
    /// Timer numbers are local to the controller and valid only with [`SHARED_TIMER`].
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct PwmCapabilitiesAbi {
        pub version: u16,
        pub flags: u8,
        pub timer: u8,
        pub minimum_frequency_hz: u32,
        pub maximum_frequency_hz: u32,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// One enables the channel or selects active-low polarity. Zero reverses it.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct PwmSwitchAbi {
        pub version: u16,
        pub value: u8,
        pub reserved: u8,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Latch frequency and raw duty together at a period boundary.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct PwmUpdateAbi {
        pub version: u16,
        pub duty: u16,
        pub frequency_hz: u32,
    }
}

define_command!(
    GET_CAPABILITIES,
    Read,
    crate::kind::PWM,
    3,
    PwmVersionAbi,
    PwmCapabilitiesAbi
);
define_command!(
    SET_ENABLED,
    Write,
    crate::kind::PWM,
    4,
    PwmSwitchAbi,
    PwmVersionAbi
);
define_command!(
    SET_INVERTED,
    Write,
    crate::kind::PWM,
    5,
    PwmSwitchAbi,
    PwmVersionAbi
);
define_command!(APPLY, Write, crate::kind::PWM, 6, PwmUpdateAbi, PwmInfoAbi);
