use embedded_io::{ErrorKind, Read, Write};
use io_error::{Kind, Result};

use super::Bus;

const RESET_BAUD_RATE: u32 = 9_600;
const SLOT_BAUD_RATE: u32 = 115_200;
const RESET_BYTE: u8 = 0xF0;
const RELEASE_BYTE: u8 = 0xFF;
const LOW_BYTE: u8 = 0x00;

/// Serial port dedicated to 1-Wire. Use eight data bits, one stop bit, no
/// parity and no flow control. Reads and writes must have a finite timeout.
pub trait UartPort: Read + Write {
    /// Changes the baud rate while the line is idle. Discard stale received
    /// data from a previous failed exchange. Leave the line released.
    fn set_baud_rate(&mut self, baud_rate: u32) -> core::result::Result<(), Self::Error>;

    /// Sends one byte and returns the byte sampled on the bus during that
    /// frame, after the stop bit. The default requires an enabled receiver
    /// with room for at least one byte. Override this method on peripherals
    /// that must start the receive transfer before transmitting.
    fn exchange(&mut self, byte: u8) -> Result<u8> {
        self.write_all(&[byte]).map_err(map_error)?;
        self.flush().map_err(map_error)?;

        let mut received = [0];
        let count = self.read(&mut received).map_err(map_error)?;
        if count == 0 {
            return Err(Kind::InputOutput);
        }
        Ok(received[0])
    }
}

/// Hardware UART backend. The UART generates the slot timing without masking
/// interrupts. Connect RX directly to the bus. Connect TX as an open-drain
/// output or through a diode with its anode on the bus and its cathode at TX.
/// Use a common ground and pull the bus up to a voltage safe for RX. A diode
/// circuit must pull the bus below the low-level threshold of the devices.
/// The bus pull-up supplies the idle level so devices can pull it low during
/// a read slot. Power the devices externally when they require a strong pull-up.
pub struct UartBus<Port> {
    port: Port,
    baud_rate: Option<u32>,
}

impl<Port: UartPort> UartBus<Port> {
    pub const fn new(port: Port) -> Self {
        Self {
            port,
            baud_rate: None,
        }
    }

    pub fn into_inner(self) -> Port {
        self.port
    }

    fn exchange(&mut self, baud_rate: u32, byte: u8) -> Result<u8> {
        if self.baud_rate != Some(baud_rate) {
            self.baud_rate = None;
            self.port.set_baud_rate(baud_rate).map_err(map_error)?;
            self.baud_rate = Some(baud_rate);
        }
        let result = self.port.exchange(byte);
        if result.is_err() {
            self.baud_rate = None;
        }
        result
    }
}

impl<Port: UartPort> Bus for UartBus<Port> {
    fn reset(&mut self) -> Result<bool> {
        let received = self.exchange(RESET_BAUD_RATE, RESET_BYTE)?;
        if received == LOW_BYTE || received & !RESET_BYTE != 0 {
            return Err(Kind::InputOutput);
        }
        Ok(received != RESET_BYTE)
    }

    fn read_bit(&mut self) -> Result<bool> {
        Ok(self.exchange(SLOT_BAUD_RATE, RELEASE_BYTE)? == RELEASE_BYTE)
    }

    fn write_bit(&mut self, bit: bool) -> Result<()> {
        let byte = if bit { RELEASE_BYTE } else { LOW_BYTE };
        if self.exchange(SLOT_BAUD_RATE, byte)? != byte {
            return Err(Kind::InputOutput);
        }
        Ok(())
    }
}

fn map_error(error: impl embedded_io::Error) -> Kind {
    match error.kind() {
        ErrorKind::TimedOut => Kind::TimedOut,
        _ => Kind::InputOutput,
    }
}
