//! Standard-speed 1-Wire bus contract.
//!
//! Use a hardware peripheral when available. [`UartBus`] is the portable
//! hardware backend. [`GpioBus`] is the fallback for other targets.

mod gpio;
mod uart;

#[cfg(feature = "mock")]
mod mock;

pub use gpio::GpioBus;
pub use one_wire_bus::crc::crc8;
pub use uart::{UartBus, UartPort};

#[cfg(feature = "mock")]
pub use mock::{MockBus, MockDevice};

/// Family byte, six serial number bytes, then the Maxim CRC8, in wire order.
pub type RomCode = [u8; 8];

const SEARCH_ROM: u8 = 0xF0;
const ALARM_SEARCH: u8 = 0xEC;
const MATCH_ROM: u8 = 0x55;
const SKIP_ROM: u8 = 0xCC;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The backend failed to drive or sample the bus.
    Bus,
    /// The backend did not complete an operation in time.
    Timeout,
    /// A ROM command requires a device, but no presence pulse was detected.
    NoPresence,
    /// The supplied ROM code has an invalid CRC.
    InvalidRom,
    /// A ROM code read from the bus has an invalid CRC.
    CrcMismatch,
    /// The devices stopped responding during a search.
    UnexpectedResponse,
}

impl core::fmt::Display for Error {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(match self {
            Self::Bus => "1-Wire bus error",
            Self::Timeout => "1-Wire operation timed out",
            Self::NoPresence => "no 1-Wire presence pulse",
            Self::InvalidRom => "invalid 1-Wire ROM code",
            Self::CrcMismatch => "1-Wire ROM CRC mismatch",
            Self::UnexpectedResponse => "unexpected 1-Wire search response",
        })
    }
}

impl core::error::Error for Error {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchMode {
    All,
    Alarm,
}

/// Position in a ROM search. Start a new search with [`Self::Start`].
/// Use the same bus and mode for each step of the search.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchState {
    #[default]
    Start,
    /// Repeat the previous path up to `discrepancy` and take its one branch.
    /// The discrepancy is a zero-based bit index in wire order.
    Branch {
        previous_rom: RomCode,
        discrepancy: u8,
    },
    Finished,
}

/// Exclusive access to a standard-speed bus. A backend can override the
/// default operations when its hardware implements them directly. Operations
/// are synchronous and must return after a bounded time.
pub trait Bus {
    /// Sends a reset pulse. Returns true if any device replied.
    fn reset(&mut self) -> Result<bool, Error>;

    /// Samples one read slot.
    fn read_bit(&mut self) -> Result<bool, Error>;

    /// Sends one write slot.
    fn write_bit(&mut self, bit: bool) -> Result<(), Error>;

    /// Reads one byte, least significant bit first.
    fn read_byte(&mut self) -> Result<u8, Error> {
        let mut byte = 0;
        for index in 0..8 {
            byte |= u8::from(self.read_bit()?) << index;
        }
        Ok(byte)
    }

    /// Writes one byte, least significant bit first.
    fn write_byte(&mut self, byte: u8) -> Result<(), Error> {
        for index in 0..8 {
            self.write_bit(byte & (1 << index) != 0)?;
        }
        Ok(())
    }

    /// Resets the bus and sends Match ROM. Presence confirms that at least
    /// one device answered the reset. Match ROM itself has no acknowledgement.
    fn match_rom(&mut self, rom: RomCode) -> Result<(), Error> {
        if crc8(&rom) != 0 {
            return Err(Error::InvalidRom);
        }
        if !self.reset()? {
            return Err(Error::NoPresence);
        }
        self.write_byte(MATCH_ROM)?;
        for byte in rom {
            self.write_byte(byte)?;
        }
        Ok(())
    }

    /// Resets the bus and sends Skip ROM to address all devices. Use this
    /// before a read only when a single device is on the bus.
    fn skip_rom(&mut self) -> Result<(), Error> {
        if !self.reset()? {
            return Err(Error::NoPresence);
        }
        self.write_byte(SKIP_ROM)
    }

    /// Returns the next ROM code, or `None` if the search is complete.
    /// Each step resets the bus and checks the ROM CRC. An error leaves
    /// `state` unchanged. The search does not select a device for data transfer.
    fn search_next(
        &mut self,
        mode: SearchMode,
        state: &mut SearchState,
    ) -> Result<Option<RomCode>, Error> {
        let (previous_rom, discrepancy) = match *state {
            SearchState::Start => ([0; 8], None),
            SearchState::Branch {
                previous_rom,
                discrepancy,
            } => (previous_rom, Some(discrepancy)),
            SearchState::Finished => return Ok(None),
        };
        if !self.reset()? {
            if discrepancy.is_some() {
                return Err(Error::NoPresence);
            }
            *state = SearchState::Finished;
            return Ok(None);
        }
        self.write_byte(match mode {
            SearchMode::All => SEARCH_ROM,
            SearchMode::Alarm => ALARM_SEARCH,
        })?;

        let mut rom = [0; 8];
        let mut last_zero = None;
        for index in 0..64 {
            let byte_index = usize::from(index / 8);
            let mask = 1 << (index % 8);
            // Follow the saved path, then take the branch we skipped.
            // At each new conflict, take zero first.
            let (preferred, on_saved_path) = match discrepancy {
                Some(previous) if index < previous => (previous_rom[byte_index] & mask != 0, true),
                Some(previous) if index == previous => (true, true),
                _ => (false, false),
            };
            let direction = match (self.read_bit()?, self.read_bit()?) {
                (true, true)
                    if index == 0 && discrepancy.is_none() && mode == SearchMode::Alarm =>
                {
                    *state = SearchState::Finished;
                    return Ok(None);
                }
                (true, true) => return Err(Error::UnexpectedResponse),
                (bit, complement) if bit != complement => {
                    if on_saved_path && bit != preferred {
                        return Err(Error::UnexpectedResponse);
                    }
                    bit
                }
                _ => {
                    if !preferred {
                        last_zero = Some(index);
                    }
                    preferred
                }
            };
            self.write_bit(direction)?;
            if direction {
                rom[byte_index] |= mask;
            }
        }

        if crc8(&rom) != 0 {
            return Err(Error::CrcMismatch);
        }
        *state = match last_zero {
            Some(discrepancy) => SearchState::Branch {
                previous_rom: rom,
                discrepancy,
            },
            None => SearchState::Finished,
        };
        Ok(Some(rom))
    }
}

#[cfg(all(test, feature = "mock"))]
mod tests;
