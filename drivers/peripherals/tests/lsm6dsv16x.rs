#![cfg(feature = "lsm6dsv16x-motion-sensor")]

#[path = "support/registers.rs"]
mod registers;

use drivers_peripherals::sensor::lsm6dsv16x::{I2CAddress, Lsm6dsv16xSensor};
use embedded_hal::i2c::ErrorKind;
use peripherals::sensor::{Error, Quantity, Sensor};
use registers::{Bus, NO_ANSWER, NoDelay, Registers};

const WHO_AM_I: u8 = 0x0f;
const CONTROL_ACCELEROMETER: u8 = 0x10;
const CONTROL_GYROSCOPE: u8 = 0x11;
const CONTROL_3: u8 = 0x12;
const CONTROL_4: u8 = 0x13;
const CONTROL_6: u8 = 0x15;
const CONTROL_8: u8 = 0x17;
const STATUS: u8 = 0x1e;
const GYROSCOPE_OUTPUT: u8 = 0x22;
const ACCELEROMETER_OUTPUT: u8 = 0x28;

fn chip() -> Registers {
    let registers = Registers::new();
    registers.set(WHO_AM_I, &[0x70]);
    registers
}

fn bytes(values: [i16; 3]) -> [u8; 6] {
    let mut bytes = [0; 6];
    for (bytes, value) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(values) {
        *bytes = value.to_le_bytes();
    }
    bytes
}

fn sensor(registers: &Registers) -> Lsm6dsv16xSensor<Bus<'_>, NoDelay> {
    Lsm6dsv16xSensor::new(Bus(registers), I2CAddress::I2cAddL, NoDelay).unwrap()
}

fn values<S: Sensor>(sensor: &mut S, quantity: Quantity) -> Result<[i32; 3], Error> {
    sensor.sample(quantity).map(|sample| sample.values)
}

#[test]
fn each_part_starts_at_its_first_read_and_stops_together() {
    let registers = chip();
    let mut sensor = sensor(&registers);
    registers.set(ACCELEROMETER_OUTPUT, &bytes([8197, -8197, 0]));
    registers.set(GYROSCOPE_OUTPUT, &bytes([10_000, -10_000, 1]));
    assert_eq!(
        values(&mut sensor, Quantity::Acceleration),
        Err(Error::Busy)
    );
    // Complete registers: 60 Hz, 4 g, and each reserved bit at 0.
    assert_eq!(registers.get(CONTROL_ACCELEROMETER), 0x05);
    assert_eq!(registers.get(CONTROL_GYROSCOPE), 0x00);
    assert_eq!(registers.get(CONTROL_3), 0x44);
    // The chip hides the data ready flag until its filters settle.
    assert_eq!(registers.get(CONTROL_4), 0x08);
    assert_eq!(registers.get(CONTROL_8), 0x01);
    // No result before the data ready flag.
    assert_eq!(
        values(&mut sensor, Quantity::Acceleration),
        Err(Error::Busy)
    );
    registers.set(STATUS, &[0x03]);
    assert_eq!(
        values(&mut sensor, Quantity::Acceleration),
        Ok([9_806_980, -9_806_980, 0])
    );
    // A later result needs no new flag.
    registers.set(STATUS, &[0]);
    assert!(values(&mut sensor, Quantity::Acceleration).is_ok());
    assert_eq!(
        values(&mut sensor, Quantity::AngularVelocity),
        Err(Error::Busy)
    );
    // 60 Hz and 500 degrees per second.
    assert_eq!(registers.get(CONTROL_GYROSCOPE), 0x05);
    assert_eq!(registers.get(CONTROL_6), 0x02);
    registers.set(STATUS, &[0x02]);
    assert_eq!(
        values(&mut sensor, Quantity::AngularVelocity),
        Ok([3_054_326, -3_054_326, 305])
    );
    sensor.stop();
    assert_eq!(registers.get(CONTROL_ACCELEROMETER) & 0x0f, 0);
    assert_eq!(registers.get(CONTROL_GYROSCOPE) & 0x0f, 0);
    assert_eq!(
        values(&mut sensor, Quantity::Acceleration),
        Err(Error::Busy)
    );
    assert_eq!(sensor.limits(Quantity::Temperature), None);
}

#[test]
fn a_value_at_the_end_of_the_range_is_an_error() {
    let registers = chip();
    let mut sensor = sensor(&registers);
    registers.set(STATUS, &[0x01]);
    let _ = values(&mut sensor, Quantity::Acceleration);
    for end in [i16::MIN, i16::MAX] {
        registers.set(ACCELEROMETER_OUTPUT, &bytes([0, end, 0]));
        assert_eq!(
            values(&mut sensor, Quantity::Acceleration),
            Err(Error::Other)
        );
    }
}

#[test]
fn a_bus_error_is_reported_and_the_part_starts_again() {
    let registers = chip();
    let mut sensor = sensor(&registers);
    registers.set(STATUS, &[0x01]);
    let _ = values(&mut sensor, Quantity::Acceleration);
    assert!(values(&mut sensor, Quantity::Acceleration).is_ok());
    registers.fault.set(Some(NO_ANSWER));
    assert_eq!(
        values(&mut sensor, Quantity::Acceleration),
        Err(Error::Disconnected)
    );
    registers.fault.set(Some(ErrorKind::Bus));
    assert_eq!(
        values(&mut sensor, Quantity::Acceleration),
        Err(Error::Other)
    );
    registers.fault.set(None);
    assert_eq!(
        values(&mut sensor, Quantity::Acceleration),
        Err(Error::Busy)
    );
}

#[test]
fn a_chip_that_restarts_during_a_start_gives_an_error() {
    let registers = chip();
    let mut sensor = sensor(&registers);
    assert_eq!(
        values(&mut sensor, Quantity::AngularVelocity),
        Err(Error::Busy)
    );
    // The restart switched the part off, so the flag stays clear.
    registers.set(CONTROL_GYROSCOPE, &[0]);
    std::thread::sleep(core::time::Duration::from_millis(260));
    assert_eq!(
        values(&mut sensor, Quantity::AngularVelocity),
        Err(Error::Other)
    );
    assert_eq!(
        values(&mut sensor, Quantity::AngularVelocity),
        Err(Error::Busy)
    );
    assert_eq!(registers.get(CONTROL_GYROSCOPE) & 0x0f, 0x05);
}

#[test]
fn a_chip_that_restarted_does_not_give_zeros() {
    let registers = chip();
    let mut sensor = sensor(&registers);
    registers.set(STATUS, &[0x01]);
    let _ = values(&mut sensor, Quantity::Acceleration);
    assert!(values(&mut sensor, Quantity::Acceleration).is_ok());
    // Zeros are a result while the part converts.
    assert_eq!(values(&mut sensor, Quantity::Acceleration), Ok([0; 3]));
    registers.set(CONTROL_ACCELEROMETER, &[0]);
    assert_eq!(
        values(&mut sensor, Quantity::Acceleration),
        Err(Error::Other)
    );
    assert_eq!(
        values(&mut sensor, Quantity::Acceleration),
        Err(Error::Busy)
    );
}

#[test]
fn a_stop_after_an_error_switches_the_part_off() {
    let registers = chip();
    let mut sensor = sensor(&registers);
    let _ = values(&mut sensor, Quantity::Acceleration);
    registers.fault.set(Some(NO_ANSWER));
    assert_eq!(
        values(&mut sensor, Quantity::Acceleration),
        Err(Error::Disconnected)
    );
    // This stop fails. The next stop writes again.
    sensor.stop();
    registers.fault.set(None);
    assert_eq!(registers.get(CONTROL_ACCELEROMETER) & 0x0f, 0x05);
    sensor.stop();
    assert_eq!(registers.get(CONTROL_ACCELEROMETER) & 0x0f, 0);
}

/// Without a readiness, a `poll` yields before the program reads again.
const _: () = assert!(!<Lsm6dsv16xSensor<Bus<'static>, NoDelay> as Sensor>::HAS_READINESS);

#[test]
fn another_chip_is_refused_without_a_write() {
    let registers = chip();
    registers.set(WHO_AM_I, &[0x6c]);
    let result = Lsm6dsv16xSensor::new(Bus(&registers), I2CAddress::I2cAddL, NoDelay);
    assert_eq!(result.err(), Some(Error::Other));
    assert!(registers.writes.borrow().is_empty());
}

/// `SensorHandle` needs a sensor that can move to another thread.
const fn _can_be_mounted<I, D>()
where
    I: embedded_hal::i2c::I2c + Send + 'static,
    D: embedded_hal::delay::DelayNs + Send + 'static,
{
    const fn sensor<S: Sensor + Send + 'static>() {}
    sensor::<Lsm6dsv16xSensor<I, D>>();
}
