#![cfg(feature = "bme280-environmental-sensor")]

#[path = "support/registers.rs"]
mod registers;

use drivers_peripherals::sensor::bme280::{Address, Bme280Sensor};
use embedded_hal::delay::DelayNs;
use embedded_hal::i2c::ErrorKind;
use io_error::Kind;
use peripherals::sensor::{Quantity, Sensor};
use registers::{Bus, NO_ANSWER, NoDelay, Registers};

/// The raw values are the example of the compensation formulas.
const PRESSURE_RAW: [u8; 3] = [0x65, 0x5a, 0xc0];
const TEMPERATURE_RAW: [u8; 3] = [0x7e, 0xed, 0x00];

fn chip() -> Registers {
    let registers = Registers::new();
    registers.set(0xd0, &[0x60]);
    let words: [i32; 12] = [
        27504, 26435, -1000, 36477, -10685, 3024, 2855, 140, -7, 15500, -14600, 6000,
    ];
    let mut calibration = [0; 26];
    for (bytes, word) in calibration.as_chunks_mut::<2>().0.iter_mut().zip(words) {
        *bytes = [word as u8, (word >> 8) as u8];
    }
    calibration[25] = 75;
    registers.set(0x88, &calibration);
    registers.set(0xe1, &[0x6d, 0x01, 0x00, 0x13, 0x0b, 0x00, 0x1e]);
    registers.set(0xf7, &PRESSURE_RAW);
    registers.set(0xfa, &TEMPERATURE_RAW);
    registers.set(0xfd, &[0x6e, 0x8c]);
    registers
}

fn sensor(registers: &Registers) -> Bme280Sensor<Bus<'_>> {
    Bme280Sensor::new(Bus(registers), Address::SdoGnd, NoDelay).unwrap()
}

fn value<S: Sensor>(sensor: &mut S, quantity: Quantity) -> io_error::Result<i32> {
    sensor.sample(quantity).map(|sample| sample.values[0])
}

#[test]
fn a_read_gives_each_quantity_in_thousandths() {
    let registers = chip();
    let mut sensor = sensor(&registers);
    // Normal mode with one sample of each quantity, then 1000 ms of standby.
    assert_eq!(registers.get(0xf2), 0x01);
    assert_eq!(registers.get(0xf4), 0x27);
    assert_eq!(registers.get(0xf5), 0b101 << 5);
    // A reset, then the configuration in sleep mode before the normal mode.
    let writes: Vec<_> = registers
        .writes
        .borrow()
        .iter()
        .copied()
        .filter(|&(register, _)| register != 0xf2)
        .collect();
    assert_eq!(
        writes[..5],
        [
            (0xe0, 0xb6),
            (0xf4, 0x24),
            (0xf5, 0xa0),
            (0xf4, 0x27),
            (0xf5, 0xa0)
        ]
    );
    assert_eq!(value(&mut sensor, Quantity::Temperature), Ok(25_080));
    let pressure = value(&mut sensor, Quantity::Pressure).unwrap();
    assert!(
        (100_653_000..=100_654_000).contains(&pressure),
        "{pressure}"
    );
    let humidity = value(&mut sensor, Quantity::RelativeHumidity).unwrap();
    assert!((0..=100_000).contains(&humidity), "{humidity}");
    assert_eq!(sensor.limits(Quantity::Acceleration), None);
    assert!(sensor.limits(Quantity::Pressure).is_some());
}

#[test]
fn a_temperature_can_be_negative() {
    let registers = chip();
    let mut sensor = sensor(&registers);
    registers.set(0xfa, &[0x5f, 0x00, 0x00]);
    let temperature = value(&mut sensor, Quantity::Temperature).unwrap();
    assert!((-40_000..0).contains(&temperature), "{temperature}");
}

#[test]
fn a_value_outside_the_range_is_an_error() {
    let registers = chip();
    let mut sensor = sensor(&registers);
    // About 135 degrees Celsius.
    registers.set(0xfa, &[0xe0, 0x00, 0x00]);
    assert_eq!(
        value(&mut sensor, Quantity::Temperature),
        Err(Kind::InputOutput)
    );
}

#[test]
fn a_chip_without_a_result_gets_its_configuration_again() {
    let registers = chip();
    let mut sensor = sensor(&registers);
    // The values after a reset of the chip.
    registers.set(0xf4, &[0]);
    registers.set(0xfd, &[0x80, 0x00]);
    // A conversion can still run, so an immediate read does not restart it.
    assert_eq!(
        value(&mut sensor, Quantity::Temperature),
        Err(Kind::InputOutput)
    );
    assert_eq!(registers.get(0xf4), 0);
    std::thread::sleep(core::time::Duration::from_millis(15));
    assert_eq!(
        value(&mut sensor, Quantity::Temperature),
        Err(Kind::InputOutput)
    );
    assert_eq!(registers.get(0xf4), 0x27);
}

/// The expected value is the result of `compensate_humidity` of the Bosch
/// sensor API for `dig_H4` = -50 and `dig_H5` = -30. Without the signs, the
/// result is 0 percent.
#[test]
fn a_humidity_coefficient_can_be_negative() {
    let registers = chip();
    registers.set(0xe1, &[0x6d, 0x01, 0x00, 0xfc, 0x2e, 0xfe, 0x1e]);
    registers.set(0xfd, &[0x20, 0x00]);
    let mut sensor = sensor(&registers);
    let humidity = value(&mut sensor, Quantity::RelativeHumidity).unwrap();
    assert!((64_824..=64_844).contains(&humidity), "{humidity}");
}

#[test]
fn a_bus_error_is_reported() {
    let registers = chip();
    let mut sensor = sensor(&registers);
    registers.fault.set(Some(NO_ANSWER));
    assert_eq!(
        value(&mut sensor, Quantity::Temperature),
        Err(Kind::DeviceUnavailable)
    );
    registers.fault.set(Some(ErrorKind::Bus));
    assert_eq!(
        value(&mut sensor, Quantity::Temperature),
        Err(Kind::InputOutput)
    );
}

#[test]
fn another_chip_is_refused_without_a_write() {
    let registers = chip();
    // The identifier of the BMP280.
    registers.set(0xd0, &[0x58]);
    let result = Bme280Sensor::new(Bus(&registers), Address::SdoGnd, NoDelay);
    assert_eq!(result.err(), Some(Kind::InputOutput));
    assert!(registers.writes.borrow().is_empty());
}

/// Ends the copy of the calibration after `milliseconds` of waits.
struct CopyEnds<'a> {
    registers: &'a Registers,
    calibration: [u8; 26],
    milliseconds: u32,
}

impl DelayNs for CopyEnds<'_> {
    fn delay_ns(&mut self, nanoseconds: u32) {
        self.milliseconds = self.milliseconds.saturating_sub(nanoseconds / 1_000_000);
        if self.milliseconds == 0 {
            self.registers.set(0x88, &self.calibration);
            self.registers.set(0xf3, &[0]);
        }
    }
}

#[test]
fn the_calibration_is_read_after_its_copy() {
    let registers = chip();
    let mut calibration = [0; 26];
    calibration.copy_from_slice(&registers.values.borrow()[0x88..0xa2]);
    registers.set(0x88, &[0; 26]);
    registers.set(0xf3, &[0x01]);
    // The start time, then two waits for the copy.
    let delay = CopyEnds {
        registers: &registers,
        calibration,
        milliseconds: 4,
    };
    let mut sensor = Bme280Sensor::new(Bus(&registers), Address::SdoGnd, delay).unwrap();
    assert_eq!(value(&mut sensor, Quantity::Temperature), Ok(25_080));
}

#[test]
fn a_copy_that_does_not_finish_is_an_error() {
    let registers = chip();
    registers.set(0xf3, &[0x01]);
    let result = Bme280Sensor::new(Bus(&registers), Address::SdoGnd, NoDelay);
    assert_eq!(result.err(), Some(Kind::InputOutput));
    // Only the reset.
    assert_eq!(*registers.writes.borrow(), [(0xe0, 0xb6)]);
}

/// `SensorHandle` needs a sensor that can move to another thread.
const fn _can_be_mounted<I>()
where
    I: embedded_hal::i2c::I2c + Send + 'static,
{
    const fn sensor<S: Sensor + Send + 'static>() {}
    sensor::<Bme280Sensor<I>>();
}
