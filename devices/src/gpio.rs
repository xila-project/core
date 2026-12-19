//! GPIO line control contract (`/devices/gpio/<name>`).
//!
//! # Control commands (kind `b'g'`)
//!
//! | Number | Command           | Direction | Input           | Output       | Effect                                              |
//! |--------|-------------------|-----------|-----------------|--------------|-----------------------------------------------------|
//! | `0x00` | `CONFIGURE`       | Write     | `ConfigureAbi`  | `VersionAbi` | Releases the line, then requests it as input/output. |
//! | `0x01` | `RELEASE`         | Write     | `VersionAbi`    | `VersionAbi` | Releases the line, returning it to high impedance.  |
//! | `0x02` | `GET_CAPABILITIES`| Read      | `VersionAbi`    | `CapabilitiesAbi` | Reports what the line supports.                  |
//! | `0x03` | `GET_LEVEL`       | Read      | `VersionAbi`    | `LevelAbi`        | Returns the line level without waiting.          |
//!
//! Every struct starts with a `version` field equal to [`ABI_VERSION`] and its
//! reserved fields must be zero; otherwise the command fails with
//! `InvalidArgument`. Field values outside their documented range are
//! `InvalidArgument`. A controller refusal to take the line (unsupported
//! option, line already in use) is reported as `InputOutput`.
//!
//! The configuration belongs to the opening: the line is released when the last
//! descriptor of the opening closes.
//!
//! # Edge events
//!
//! A system with edge events reports `edge = 1` in the capabilities of a line.
//! `CONFIGURE` with a non-zero `edge` starts the detection on an input line.
//! `read` then returns one byte for each detection: `1` after a rising edge and
//! `0` after a falling edge. A blocking `read` waits for an edge. A
//! non-blocking `read` fails with `WouldBlock` when no edge is pending. `poll`
//! reports the line readable when an edge is pending. The line keeps no queue:
//! edges that occur before the next `read` give one event, with the direction of
//! the newest edge. With both edges, the direction can be the level that the
//! line has when the system takes the event. An event has no timestamp. `GET_LEVEL` returns the level
//! without waiting.
//!
//! A system without edge events rejects a non-zero `edge` with
//! `InvalidArgument` and `GET_LEVEL` with `Unsupported`.

use file_system::define_command;

/// Version of every GPIO control ABI struct in this module.
pub const ABI_VERSION: u16 = 1;

shared::plain_data! {
    #[repr(C)]
    /// Carries only the ABI version. Used as input of commands without payload and
    /// as output of commands that report success.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct VersionAbi {
        pub version: u16,
        pub reserved: u16,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Requested configuration of the line.
    ///
    /// - `direction`: `0` input, `1` output.
    /// - `pull`: `0` none, `1` pull up, `2` pull down.
    /// - `drive_mode`: `0` push-pull, `1` open-drain. Outputs only.
    /// - `initial_level`: `0` low, `1` high. Outputs only.
    /// - `edge`: `0` none, `1` rising, `2` falling, `3` both. Inputs only.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct ConfigureAbi {
        pub version: u16,
        pub direction: u8,
        pub pull: u8,
        pub drive_mode: u8,
        pub initial_level: u8,
        pub edge: u8,
        pub reserved: u8,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Line capabilities; each flag is `0` or `1`.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct CapabilitiesAbi {
        pub version: u16,
        pub input: u8,
        pub output: u8,
        pub pull_up: u8,
        pub pull_down: u8,
        pub open_drain: u8,
        /// The line supports edge events.
        pub edge: u8,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Line level: `0` low, `1` high.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct LevelAbi {
        pub version: u16,
        pub level: u8,
        pub reserved: u8,
    }
}

define_command!(
    CONFIGURE,
    Write,
    crate::kind::GPIO,
    0x00,
    ConfigureAbi,
    VersionAbi
);
define_command!(
    RELEASE,
    Write,
    crate::kind::GPIO,
    0x01,
    VersionAbi,
    VersionAbi
);
define_command!(
    GET_CAPABILITIES,
    Read,
    crate::kind::GPIO,
    0x02,
    VersionAbi,
    CapabilitiesAbi
);
define_command!(
    GET_LEVEL,
    Read,
    crate::kind::GPIO,
    0x03,
    VersionAbi,
    LevelAbi
);
