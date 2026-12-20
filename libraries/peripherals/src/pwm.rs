//! Xila PWM contract on top of `embedded-hal`.
//!
//! Drivers use `embedded_hal::pwm::SetDutyCycle` on an opened channel. Xila owns
//! what embedded-hal lacks: naming channels, bounding the period (frequency),
//! reserving a channel for one holder at a time, and the error vocabulary.

#[cfg(feature = "mock")]
mod mock;

#[cfg(feature = "mock")]
pub use mock::{MockPwmChannel, PwmMock};

/// Index of a PWM channel on a controller.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ChannelId(u8);

impl ChannelId {
    pub const fn new(index: u8) -> Self {
        Self(index)
    }

    pub const fn index(self) -> u8 {
        self.0
    }
}

/// Limits a controller can express. `max_duty_cycle` is fixed for the lifetime
/// of the controller, so duty values keep their meaning across period changes.
/// `min_frequency_hz == max_frequency_hz` describes a fixed-period controller,
/// which rejects `set_frequency` with [`Error::Unsupported`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub channel_count: u8,
    pub min_frequency_hz: u32,
    pub max_frequency_hz: u32,
    pub max_duty_cycle: u16,
}

/// Errors seen by PWM users. embedded-hal 1.0 names only `ErrorKind::Other` for
/// PWM, so every variant reports that kind; the variants keep the Xila meaning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The channel index does not exist on this controller.
    InvalidChannel,
    /// The frequency is zero or outside the controller's bounds.
    InvalidFrequency,
    /// The duty is above the channel's `max_duty_cycle`.
    InvalidDuty,
    /// The channel is already held by another handle.
    Busy,
    /// The controller cannot perform the operation (for example, a fixed period).
    Unsupported,
    Other,
}

impl embedded_hal::pwm::Error for Error {
    fn kind(&self) -> embedded_hal::pwm::ErrorKind {
        embedded_hal::pwm::ErrorKind::Other
    }
}

/// Optional operations for one output. Equal timer numbers within a
/// controller identify outputs that share their frequency. None means independent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChannelCapabilities {
    pub enable: bool,
    pub polarity: bool,
    pub atomic_update: bool,
    pub shared_timer: Option<u8>,
}

/// Controller that owns a set of channels and hands out exclusive channel handles.
///
/// A channel handle reserves its channel until it is dropped. The period is per
/// channel, and `set_frequency` may be called while a handle is open.
pub trait PwmController {
    type Channel<'a>: embedded_hal::pwm::SetDutyCycle<Error = Error>
    where
        Self: 'a;

    fn capabilities(&self) -> Capabilities;

    /// Reserves `channel` until the returned handle is dropped. Fails with
    /// [`Error::InvalidChannel`] or [`Error::Busy`].
    fn open(&self, channel: ChannelId) -> Result<Self::Channel<'_>, Error>;

    fn channel_capabilities(&self, _channel: ChannelId) -> ChannelCapabilities {
        ChannelCapabilities::default()
    }

    /// Drive the inactive level when disabled. Preserve the requested duty.
    fn set_enabled(&self, _channel: ChannelId, _enabled: bool) -> Result<(), Error> {
        Err(Error::Unsupported)
    }

    /// Select active-low output when inverted.
    fn set_inverted(&self, _channel: ChannelId, _inverted: bool) -> Result<(), Error> {
        Err(Error::Unsupported)
    }

    /// Latch both values at the same period boundary or change neither.
    /// Check duty against the maximum at `_frequency_hz` before changing either
    /// value. Return [`Error::InvalidDuty`] if the duty exceeds that limit.
    /// Two successive register writes do not satisfy this contract.
    fn apply(&self, _channel: ChannelId, _frequency_hz: u32, _duty: u16) -> Result<(), Error> {
        Err(Error::Unsupported)
    }

    /// Sets the period of `channel` in hertz.
    fn set_frequency(&self, channel: ChannelId, frequency_hz: u32) -> Result<(), Error>;

    /// Returns the current period of `channel` in hertz.
    fn frequency_hz(&self, channel: ChannelId) -> Result<u32, Error>;
}

#[cfg(test)]
mod tests {
    use embedded_hal::pwm::{ErrorType, SetDutyCycle};

    use super::{Capabilities, ChannelCapabilities, ChannelId, Error, PwmController};

    struct StubChannel;

    impl ErrorType for StubChannel {
        type Error = Error;
    }

    impl SetDutyCycle for StubChannel {
        fn max_duty_cycle(&self) -> u16 {
            100
        }

        fn set_duty_cycle(&mut self, _duty: u16) -> Result<(), Error> {
            Ok(())
        }
    }

    /// Controller that overrides only the mandatory operations.
    struct Stub;

    impl PwmController for Stub {
        type Channel<'a>
            = StubChannel
        where
            Self: 'a;

        fn capabilities(&self) -> Capabilities {
            Capabilities {
                channel_count: 1,
                min_frequency_hz: 1,
                max_frequency_hz: 1,
                max_duty_cycle: 100,
            }
        }

        fn open(&self, channel: ChannelId) -> Result<Self::Channel<'_>, Error> {
            if channel.index() == 0 {
                Ok(StubChannel)
            } else {
                Err(Error::InvalidChannel)
            }
        }

        fn set_frequency(&self, _channel: ChannelId, _frequency_hz: u32) -> Result<(), Error> {
            Ok(())
        }

        fn frequency_hz(&self, _channel: ChannelId) -> Result<u32, Error> {
            Ok(1)
        }
    }

    #[test]
    fn default_optional_operations_report_no_support() {
        let stub = Stub;
        let channel = ChannelId::new(0);
        assert_eq!(
            stub.channel_capabilities(channel),
            ChannelCapabilities::default()
        );
        assert_eq!(stub.set_enabled(channel, true), Err(Error::Unsupported));
        assert_eq!(stub.set_enabled(channel, false), Err(Error::Unsupported));
        assert_eq!(stub.set_inverted(channel, true), Err(Error::Unsupported));
        assert_eq!(stub.apply(channel, 1_000, 50), Err(Error::Unsupported));
        // The mandatory operations still work on the same controller.
        assert_eq!(stub.capabilities().channel_count, 1);
        assert!(stub.open(channel).is_ok());
        assert!(matches!(
            stub.open(ChannelId::new(1)),
            Err(Error::InvalidChannel)
        ));
        assert_eq!(stub.set_frequency(channel, 1), Ok(()));
        assert_eq!(stub.frequency_hz(channel), Ok(1));
        let mut handle = stub.open(channel).unwrap();
        assert_eq!(handle.max_duty_cycle(), 100);
        assert_eq!(handle.set_duty_cycle(50), Ok(()));
    }
}
