use embedded_hal::{
    delay::DelayNs,
    digital::{InputPin, OutputPin},
};
use one_wire_bus::OneWire;

use super::{Bus, Error};

/// GPIO fallback for targets without a suitable hardware peripheral.
///
/// Configure the pin for open-drain output with input enabled. Connect a
/// pull-up resistor from the bus to the supply, and use a common ground.
/// Use a delay provider that can run with interrupts masked. Each bit masks
/// interrupts for approximately 70 microseconds. The reset pulse and presence
/// sample mask interrupts for approximately 550 microseconds. Reset recovery
/// runs with interrupts enabled.
pub struct GpioBus<Pin, Delay> {
    wire: OneWire<Pin>,
    delay: Delay,
}

impl<Pin: InputPin + OutputPin, Delay: DelayNs> GpioBus<Pin, Delay> {
    /// Releases the bus before the first transaction.
    pub fn new(pin: Pin, delay: Delay) -> Result<Self, Error> {
        let wire = OneWire::new(pin).map_err(|_| Error::Bus)?;
        Ok(Self { wire, delay })
    }

    pub fn into_inner(self) -> (Pin, Delay) {
        (self.wire.into_inner(), self.delay)
    }
}

impl<Pin: InputPin + OutputPin, Delay: DelayNs> Bus for GpioBus<Pin, Delay> {
    fn reset(&mut self) -> Result<bool, Error> {
        if self.wire.is_bus_low().map_err(|_| Error::Bus)? {
            return Err(Error::Bus);
        }

        let presence = critical_section::with(|_| {
            self.wire.set_bus_low()?;
            self.delay.delay_us(480);
            self.wire.release_bus()?;
            self.delay.delay_us(70);
            self.wire.is_bus_low()
        });

        // Leave time for the presence pulse to end before the next slot.
        self.delay.delay_us(410);
        if self.wire.is_bus_low().map_err(|_| Error::Bus)? {
            return Err(Error::Bus);
        }
        presence.map_err(|_| Error::Bus)
    }

    fn read_bit(&mut self) -> Result<bool, Error> {
        critical_section::with(|_| self.wire.read_bit(&mut self.delay)).map_err(|_| Error::Bus)
    }

    fn write_bit(&mut self, bit: bool) -> Result<(), Error> {
        critical_section::with(|_| self.wire.write_bit(bit, &mut self.delay))
            .map_err(|_| Error::Bus)
    }
}
