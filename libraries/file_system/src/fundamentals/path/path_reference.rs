use core::borrow::Borrow;

use alloc::{borrow::ToOwned, string::String};

use super::PathOwned;

/// A borrowed path: UTF-8 text with `/` between its components.
///
/// The rules are those of `std::path::Path` on Unix, with these differences:
///
/// - Two paths are equal when their text is equal. A `.` component and a
///   repeated separator are part of the text; [`PathOwned::canonicalize`]
///   removes them.
/// - [`Self::join`] refuses an absolute path, so that the result is always
///   below `self`, except for `..` components.
#[derive(Debug, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct Path(str);

impl Path {
    pub const ROOT: &'static Path = Self::from_str("/");
    pub const EMPTY: &'static Path = Self::from_str("");

    /// Operating-system code and account records.
    pub const SYSTEM: &'static Path = Self::from_str("/system");
    pub const SYSTEM_ACCOUNTS: &'static Path = Self::from_str("/system/accounts");
    pub const SYSTEM_ACCOUNT_USERS: &'static Path = Self::from_str("/system/accounts/users");
    pub const SYSTEM_ACCOUNT_GROUPS: &'static Path = Self::from_str("/system/accounts/groups");
    pub const SYSTEM_EXECUTABLES: &'static Path = Self::from_str("/system/executables");
    pub const SYSTEM_LIBRARIES: &'static Path = Self::from_str("/system/libraries");
    pub const SYSTEM_SERVICES: &'static Path = Self::from_str("/system/services");

    /// Runtime device endpoints grouped by function.
    pub const DEVICES: &'static Path = Self::from_str("/devices");
    pub const NETWORK_DEVICES: &'static Path = Self::from_str("/devices/network");
    pub const BLUETOOTH_DEVICES: &'static Path = Self::from_str("/devices/bluetooth");
    pub const AUDIO_DEVICES: &'static Path = Self::from_str("/devices/audio");
    pub const COMPUTE_DEVICES: &'static Path = Self::from_str("/devices/compute");
    pub const GRAPHICS_DEVICES: &'static Path = Self::from_str("/devices/graphics");
    pub const NEURAL_NETWORK_DEVICES: &'static Path = Self::from_str("/devices/neural_network");
    pub const INPUT_DEVICES: &'static Path = Self::from_str("/devices/input");
    pub const RANDOM_DEVICES: &'static Path = Self::from_str("/devices/random");
    pub const STANDARD_IO_DEVICES: &'static Path = Self::from_str("/devices/standard_io");
    pub const STORAGE_DEVICES: &'static Path = Self::from_str("/devices/storage");
    pub const TIME_DEVICES: &'static Path = Self::from_str("/devices/time");
    /// Peripheral device nodes: `/devices/<class>/<name>`, e.g. `/devices/uart/uart0`.
    pub const UART_DEVICES: &'static Path = Self::from_str("/devices/uart");
    pub const CAN_DEVICES: &'static Path = Self::from_str("/devices/can");
    pub const I2C_DEVICES: &'static Path = Self::from_str("/devices/i2c");
    pub const I2S_DEVICES: &'static Path = Self::from_str("/devices/i2s");
    pub const LED_DEVICES: &'static Path = Self::from_str("/devices/led");
    pub const SENSOR_DEVICES: &'static Path = Self::from_str("/devices/sensors");
    pub const SPI_DEVICES: &'static Path = Self::from_str("/devices/spi");
    pub const ADC_DEVICES: &'static Path = Self::from_str("/devices/adc");
    pub const DAC_DEVICES: &'static Path = Self::from_str("/devices/dac");
    pub const GPIO_DEVICES: &'static Path = Self::from_str("/devices/gpio");
    pub const ONE_WIRE_DEVICES: &'static Path = Self::from_str("/devices/one_wire");
    pub const PWM_DEVICES: &'static Path = Self::from_str("/devices/pwm");
    pub const HUMAN_INTERFACE_DEVICES: &'static Path = Self::from_str("/devices/human_interface");
    /// Real-time clock node holding wall-clock time (UTC) across resets.
    pub const REAL_TIME_CLOCK: &'static Path = Self::from_str("/devices/time/real_time_clock");

    /// System and application configuration.
    pub const CONFIGURATION: &'static Path = Self::from_str("/configuration");
    pub const SYSTEM_CONFIGURATION: &'static Path = Self::from_str("/configuration/system");
    /// Package installation policy, such as the trusted repository key.
    pub const PACKAGE_CONFIGURATION: &'static Path =
        Self::from_str("/configuration/system/packages");
    pub const APPLICATION_CONFIGURATION: &'static Path =
        Self::from_str("/configuration/applications");
    pub const SHARED_CONFIGURATION: &'static Path = Self::from_str("/configuration/shared");

    /// Installed application code.
    pub const APPLICATIONS: &'static Path = Self::from_str("/applications");
    pub const APPLICATION_EXECUTABLES: &'static Path = Self::from_str("/applications/executables");
    pub const APPLICATION_LIBRARIES: &'static Path = Self::from_str("/applications/libraries");
    /// Installed self-contained application bundles: `/applications/bundles/<package-id>/`,
    /// each the extracted `.xpk` archive (`.xila/`, `executables/`, resources, `shortcut.json`).
    pub const APPLICATION_BUNDLES: &'static Path = Self::from_str("/applications/bundles");

    /// Mutable persistent state.
    pub const DATA: &'static Path = Self::from_str("/data");
    pub const SYSTEM_DATA: &'static Path = Self::from_str("/data/system");
    pub const SYSTEM_CRASHES: &'static Path = Self::from_str("/system/crashes");
    pub const SYSTEM_LOGS: &'static Path = Self::from_str("/data/system/logs");
    pub const APPLICATION_DATA: &'static Path = Self::from_str("/data/applications");
    pub const SHARED_DATA: &'static Path = Self::from_str("/data/shared");

    /// User homes.
    pub const USERS: &'static Path = Self::from_str("/users");

    /// Scratch storage cleared at boot.
    pub const TEMPORARY: &'static Path = Self::from_str("/temporary");
    pub const TEMPORARY_CACHE: &'static Path = Self::from_str("/temporary/cache");
    pub const TEMPORARY_SESSIONS: &'static Path = Self::from_str("/temporary/sessions");

    pub const fn from_str(path: &str) -> &Path {
        // SAFETY: `Path` is a transparent wrapper of `str`.
        unsafe { &*(path as *const str as *const Path) }
    }

    pub fn new<S: AsRef<str> + ?Sized>(path: &S) -> &Path {
        Self::from_str(path.as_ref())
    }

    /// Whether a file system can have this path. Only NUL is not permitted: it
    /// ends a string of C.
    pub fn is_valid(&self) -> bool {
        !self.0.contains('\0')
    }

    pub fn is_absolute(&self) -> bool {
        self.0.starts_with('/')
    }

    pub fn is_root(&self) -> bool {
        &self.0 == "/"
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The path without its last component. [`None`] for the root and for an
    /// empty path.
    pub fn go_parent(&self) -> Option<&Path> {
        let path = self.0.trim_end_matches('/');
        if path.is_empty() {
            return None;
        }
        Some(match path.rfind('/') {
            Some(index) => match path[..index].trim_end_matches('/') {
                "" => Self::ROOT,
                parent => Self::from_str(parent),
            },
            None => Self::EMPTY,
        })
    }

    /// The last component, if it is the name of an entry.
    pub fn get_file_name(&self) -> Option<&str> {
        let path = self.0.trim_end_matches('/');
        let name = path.rsplit('/').next()?;
        (!matches!(name, "" | "." | "..")).then_some(name)
    }

    /// The path below `prefix`, without a separator at its start. [`None`] when
    /// the first components of the path are not those of `prefix`: `/users2`
    /// is not below `/users`.
    pub fn strip_prefix<'a>(&'a self, prefix: &Path) -> Option<&'a Path> {
        if prefix.is_empty() {
            return Some(self);
        }
        let rest = self.0.strip_prefix(prefix.0.trim_end_matches('/'))?;
        let path = rest.trim_start_matches('/');
        let is_below = rest.len() != path.len() || (rest.is_empty() && !self.is_empty());
        is_below.then_some(Self::from_str(path))
    }

    /// Like [`Self::strip_prefix`] for absolute paths, with an absolute result:
    /// the path in the file system that is mounted at `prefix`. An empty prefix
    /// gives [`None`], because it is not an absolute path.
    pub fn strip_prefix_absolute<'a>(&'a self, prefix: &Path) -> Option<&'a Path> {
        let length = self.strip_prefix(prefix)?.get_length();
        if length == 0 {
            return Some(Self::ROOT);
        }
        // The separator before the result.
        let start = (self.get_length() - length).checked_sub(1)?;
        Some(Self::from_str(&self.0[start..]))
    }

    /// Add `path` below this path. [`None`] when `path` is absolute.
    pub fn join(&self, path: impl AsRef<Path>) -> Option<PathOwned> {
        self.join_path(path.as_ref())
    }

    // One copy of the code for all types of `join`.
    fn join_path(&self, path: &Path) -> Option<PathOwned> {
        if path.is_absolute() {
            return None;
        }
        let mut joined = String::with_capacity(self.get_length() + 1 + path.get_length());
        joined.push_str(&self.0);
        if !path.is_empty() {
            if !joined.is_empty() && !joined.ends_with('/') {
                joined.push('/');
            }
            joined.push_str(&path.0);
        }
        Some(joined.into())
    }

    pub fn get_length(&self) -> usize {
        self.0.len()
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(feature = "std")]
impl AsRef<std::path::Path> for Path {
    fn as_ref(&self) -> &std::path::Path {
        std::path::Path::new(&self.0)
    }
}

impl ToOwned for Path {
    type Owned = PathOwned;

    fn to_owned(&self) -> Self::Owned {
        PathOwned::from(&self.0)
    }
}

impl Borrow<Path> for PathOwned {
    fn borrow(&self) -> &Path {
        self
    }
}

impl AsRef<Path> for str {
    fn as_ref(&self) -> &Path {
        Path::from_str(self)
    }
}

impl AsRef<Path> for String {
    fn as_ref(&self) -> &Path {
        Path::from_str(self)
    }
}

impl AsRef<str> for &Path {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl AsRef<Path> for Path {
    fn as_ref(&self) -> &Path {
        self
    }
}
