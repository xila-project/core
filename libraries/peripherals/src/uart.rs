use core::task::{Context, Poll};

#[cfg(feature = "mock")]
mod mock;

#[cfg(feature = "mock")]
pub use mock::{AtResponder, LoopbackEndpoint, LoopbackUart};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataBits {
    Five,
    Six,
    Seven,
    Eight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopBits {
    One,
    Two,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parity {
    None,
    Even,
    Odd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowControl {
    None,
    RtsCts,
    XonXoff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub baud_rate: u32,
    pub data_bits: DataBits,
    pub stop_bits: StopBits,
    pub parity: Parity,
    pub flow_control: FlowControl,
}

impl Config {
    pub const fn new(
        baud_rate: u32,
        data_bits: DataBits,
        stop_bits: StopBits,
        parity: Parity,
        flow_control: FlowControl,
    ) -> Self {
        Self {
            baud_rate,
            data_bits,
            stop_bits,
            parity,
            flow_control,
        }
    }
}

impl Default for Config {
    /// 115200 baud, 8 data bits, 1 stop bit, no parity, no flow control.
    fn default() -> Self {
        Self::new(
            115_200,
            DataBits::Eight,
            StopBits::One,
            Parity::None,
            FlowControl::None,
        )
    }
}

/// Settings a UART driver can express. `StopBits::One`, `Parity::None` and
/// `FlowControl::None` are always supported; the flags below cover the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub min_baud_rate: u32,
    pub max_baud_rate: u32,
    pub data_five: bool,
    pub data_six: bool,
    pub data_seven: bool,
    pub data_eight: bool,
    pub stop_two: bool,
    pub parity_even: bool,
    pub parity_odd: bool,
    pub rts_cts: bool,
    pub xon_xoff: bool,
}

impl Capabilities {
    /// Returns the first setting in `config` that this UART cannot express.
    pub const fn check(&self, config: &Config) -> Result<(), Error> {
        if config.baud_rate < self.min_baud_rate || config.baud_rate > self.max_baud_rate {
            return Err(Error::UnsupportedBaudRate);
        }
        let data_supported = match config.data_bits {
            DataBits::Five => self.data_five,
            DataBits::Six => self.data_six,
            DataBits::Seven => self.data_seven,
            DataBits::Eight => self.data_eight,
        };
        if !data_supported {
            return Err(Error::UnsupportedDataBits);
        }
        let stop_supported = match config.stop_bits {
            StopBits::One => true,
            StopBits::Two => self.stop_two,
        };
        if !stop_supported {
            return Err(Error::UnsupportedStopBits);
        }
        let parity_supported = match config.parity {
            Parity::None => true,
            Parity::Even => self.parity_even,
            Parity::Odd => self.parity_odd,
        };
        if !parity_supported {
            return Err(Error::UnsupportedParity);
        }
        let flow_supported = match config.flow_control {
            FlowControl::None => true,
            FlowControl::RtsCts => self.rts_cts,
            FlowControl::XonXoff => self.xon_xoff,
        };
        if !flow_supported {
            return Err(Error::UnsupportedFlowControl);
        }
        Ok(())
    }
}

/// Errors are separated so that line-level faults (framing, parity, overrun)
/// can be told apart from device or transport failures (`Io`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Unsupported,
    UnsupportedBaudRate,
    UnsupportedDataBits,
    UnsupportedStopBits,
    UnsupportedParity,
    UnsupportedFlowControl,
    /// No data to read or no room to write, in non-blocking mode.
    WouldBlock,
    Framing,
    ParityError,
    Overrun,
    Io,
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Unsupported => "unsupported operation",
            Self::UnsupportedBaudRate => "unsupported baud rate",
            Self::UnsupportedDataBits => "unsupported data bits",
            Self::UnsupportedStopBits => "unsupported stop bits",
            Self::UnsupportedParity => "unsupported parity",
            Self::UnsupportedFlowControl => "unsupported flow control",
            Self::WouldBlock => "operation would block",
            Self::Framing => "framing error",
            Self::ParityError => "parity error",
            Self::Overrun => "receive overrun",
            Self::Io => "I/O error",
        })
    }
}

impl core::error::Error for Error {}

impl embedded_io::Error for Error {
    fn kind(&self) -> embedded_io::ErrorKind {
        use embedded_io::ErrorKind;
        match self {
            Self::Unsupported
            | Self::UnsupportedBaudRate
            | Self::UnsupportedDataBits
            | Self::UnsupportedStopBits
            | Self::UnsupportedParity
            | Self::UnsupportedFlowControl => ErrorKind::Unsupported,
            Self::Framing | Self::ParityError => ErrorKind::InvalidData,
            Self::WouldBlock | Self::Overrun | Self::Io => ErrorKind::Other,
        }
    }
}

/// Xila-owned control surface for a UART endpoint.
///
/// Device nodes use the polling methods. A driver returning `Pending` arranges
/// a wake on receive data or errors, transmit space, or transmission completion.
/// Check for progress again after registration, or use an equivalent protocol
/// that cannot miss an event. Keep no reference to caller buffers across polls.
/// Each endpoint allows one receive wait and one transmit wait. A write and a
/// drain share the transmit wait. The node cancels each wait after use.
pub trait UartControl: embedded_io::ErrorType<Error = Error> {
    /// Read at least one available byte into a nonempty buffer.
    /// The default makes one attempt on an endpoint set to non-blocking mode.
    fn poll_read(&mut self, _: &mut Context<'_>, buffer: &mut [u8]) -> Poll<Result<usize, Error>>
    where
        Self: embedded_io::Read,
    {
        Poll::Ready(self.read(buffer))
    }

    /// Accept at least one byte from a nonempty buffer.
    /// The default makes one attempt on an endpoint set to non-blocking mode.
    fn poll_write(&mut self, _: &mut Context<'_>, buffer: &[u8]) -> Poll<Result<usize, Error>>
    where
        Self: embedded_io::Write,
    {
        Poll::Ready(self.write(buffer))
    }

    /// Wait until the transmitter sends the last queued byte, including its
    /// stop bit. If output was discarded, wait until the transmitter stops.
    /// This operation has no timeout. Return `Unsupported` if the endpoint
    /// cannot report completion.
    fn poll_drain(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Error>> {
        Poll::Ready(Err(Error::Unsupported))
    }

    /// Detach the receive waker without consuming data.
    fn cancel_read(&mut self) {}

    /// Detach the transmit waker without discarding queued data.
    fn cancel_transmit(&mut self) {}

    fn capabilities(&self) -> Capabilities;

    /// Returns the last successfully configured settings.
    fn config(&self) -> Config;

    /// Rejects settings outside `capabilities()` and leaves the current
    /// configuration unchanged on error.
    fn configure(&mut self, config: Config) -> Result<(), Error>;

    fn is_nonblocking(&self) -> bool;

    fn set_nonblocking(&mut self, nonblocking: bool) -> Result<(), Error>;

    /// Discards buffered received data and pending receive errors.
    fn flush_rx(&mut self) -> Result<(), Error>;

    /// Discards queued output. Wake the pending transmit operation when it
    /// can make progress, including when a requested stop completes.
    fn flush_tx(&mut self) -> Result<(), Error>;
}
