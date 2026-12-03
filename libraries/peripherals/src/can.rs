//! Controller Area Network (CAN) contract for hardware drivers and test doubles.

pub use embedded_can::{ErrorKind, ExtendedId, Frame, Id, StandardId};

#[cfg(feature = "mock")]
mod mock;
#[cfg(feature = "mock")]
pub use mock::{ClassicFrame, MockCanBus, MockCanController};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FdFlags {
    pub bit_rate_switch: bool,
    pub error_state_indicator: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Normal,
    ListenOnly,
    /// Receives its own frames. A controller can also drive the physical bus in this mode.
    Loopback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BusConfiguration {
    pub nominal_bit_rate: u32,
    /// `None` selects classic CAN. Use the nominal rate here for FD at one bit rate.
    pub data_bit_rate: Option<u32>,
    pub mode: Mode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    /// All controllers must support classic CAN.
    pub classic: bool,
    pub fd: bool,
    pub maximum_nominal_bit_rate: u32,
    pub maximum_data_bit_rate: Option<u32>,
    pub hardware_filters: u16,
    /// Whether hardware can exclude frames of the other identifier format.
    /// This field is false when there are no hardware filters.
    pub hardware_filter_distinguishes_formats: bool,
    /// Maximum total filter count with software fallback. Zero means no fallback.
    pub software_filter_limit: u16,
    pub normal: bool,
    pub listen_only: bool,
    pub loopback: bool,
}

impl Capabilities {
    /// Checks the reported limits. A controller can reject bit rates that its
    /// clock and timing registers cannot produce.
    pub fn check_configuration(self, configuration: BusConfiguration) -> Result<(), Error> {
        if configuration.nominal_bit_rate == 0 || configuration.data_bit_rate == Some(0) {
            return Err(Error::InvalidArgument);
        }

        let mode_supported = match configuration.mode {
            Mode::Normal => self.normal,
            Mode::ListenOnly => self.listen_only,
            Mode::Loopback => self.loopback,
        };
        let rates_supported = configuration.nominal_bit_rate <= self.maximum_nominal_bit_rate
            && configuration.data_bit_rate.is_none_or(|rate| {
                self.fd
                    && self
                        .maximum_data_bit_rate
                        .is_some_and(|maximum| rate <= maximum)
            });
        if mode_supported && rates_supported {
            Ok(())
        } else {
            Err(Error::Unsupported)
        }
    }
}

/// A filter compares bits set in its mask. Hardware that cannot distinguish
/// identifier formats can also accept identifiers of the other format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AcceptanceFilter {
    Standard {
        identifier: StandardId,
        mask: StandardId,
    },
    Extended {
        identifier: ExtendedId,
        mask: ExtendedId,
    },
}

impl AcceptanceFilter {
    /// Checks the identifier format and the masked bits.
    pub fn matches(self, candidate: Id) -> bool {
        match (self, candidate) {
            (Self::Standard { identifier, mask }, Id::Standard(candidate)) => {
                (identifier.as_raw() ^ candidate.as_raw()) & mask.as_raw() == 0
            }
            (Self::Extended { identifier, mask }, Id::Extended(candidate)) => {
                (identifier.as_raw() ^ candidate.as_raw()) & mask.as_raw() == 0
            }
            _ => false,
        }
    }
}

/// Indicates where the current acceptance filter list runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filtering {
    Unfiltered,
    Hardware,
    SoftwareFallback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BusState {
    ErrorActive,
    ErrorPassive,
    BusOff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BusStatus {
    pub state: BusState,
    pub transmit_error_count: u16,
    pub receive_error_count: u16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Readiness {
    pub read: bool,
    pub write: bool,
    pub error: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidArgument,
    Unsupported,
    Busy,
    Closed,
    BusOff,
    Bus(ErrorKind),
}

impl embedded_can::Error for Error {
    fn kind(&self) -> ErrorKind {
        match self {
            Self::Bus(kind) => *kind,
            _ => ErrorKind::Other,
        }
    }
}

/// An owned CAN controller. All operations except [`Self::transmit`] and
/// [`Self::receive`] must return promptly. The controller owns its receive
/// queue across calls.
pub trait CanController {
    /// The vendor frame type can be used directly if it implements [`Frame`].
    type Frame: Frame;

    /// Constructs an FD frame. The default supports classic CAN only.
    fn new_fd_frame(&self, _identifier: Id, _data: &[u8], _flags: FdFlags) -> Option<Self::Frame> {
        None
    }

    /// Returns FD flags for an FD frame, or `None` for a classic frame.
    fn fd_flags(&self, _frame: &Self::Frame) -> Option<FdFlags> {
        None
    }

    fn capabilities(&self) -> Capabilities;

    /// Starts the controller or changes its configuration. Reject unsupported
    /// bit rates and modes before changing the controller. Preserve the active
    /// filter list across a successful change. On error, retain the previous
    /// configuration and filter list. A successful change may discard queued frames.
    fn open(&mut self, configuration: BusConfiguration) -> Result<(), Error>;

    /// Queues one frame without replacing a previously queued frame.
    /// Listen-only mode rejects transmission with [`Error::Unsupported`].
    fn try_transmit(&mut self, frame: &Self::Frame) -> nb::Result<(), Error>;

    /// Receives one frame. A pending queue overrun reports `Bus(Overrun)`.
    fn try_receive(&mut self) -> nb::Result<Self::Frame, Error>;

    /// Waits for transmit space. The default retries the non-blocking operation.
    fn transmit(&mut self, frame: &Self::Frame) -> Result<(), Error> {
        nb::block!(self.try_transmit(frame))
    }

    /// Waits for a frame or receive error. The default retries the non-blocking operation.
    fn receive(&mut self) -> Result<Self::Frame, Error> {
        nb::block!(self.try_receive())
    }

    /// Probes readiness without consuming frames or errors.
    fn readiness(&self) -> Readiness;

    /// Sets a callback for changes that can make an event ready. Call it after
    /// releasing controller state locks. It must also work for changes caused
    /// by hardware interrupts or another node on the bus. Keep the callback
    /// installed across configuration and filter changes.
    fn set_readiness_callback(&mut self, callback: fn());

    /// Replaces the complete filter list. A frame passes if any filter matches.
    /// An empty list accepts all frames. Use hardware for lists within the
    /// hardware limit. Use software fallback only above that limit and at or
    /// below the software limit. On error, retain the previous list.
    /// A successful replacement may discard queued frames.
    fn set_filters(&mut self, filters: &[AcceptanceFilter]) -> Result<Filtering, Error>;

    fn bus_status(&self) -> Result<BusStatus, Error>;

    /// Requests bus-off recovery. Query [`Self::bus_status`] to check completion.
    /// A controller outside bus-off can return success without taking action.
    fn recover_bus_off(&mut self) -> Result<(), Error>;
}
