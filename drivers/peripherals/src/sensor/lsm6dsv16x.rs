//! STMicroelectronics LSM6DSV16X accelerometer and gyroscope on an I2C bus.
//!
//! A part of the chip is off until the first read of its quantity. It then
//! converts continuously until the node calls [`Sensor::stop`].

use embassy_time::Instant;
use embedded_hal::delay::DelayNs;
use embedded_hal::i2c::{ErrorKind, I2c};
use lsm6dsv16x_rs::blocking::{Error as ChipError, ID, Lsm6dsv16x, prelude::MainBank};
use peripherals::sensor::{Error, Quantity, Sample, SamplingLimits, Sensor};
use st_mems_bus::blocking::SensorOperation;
use st_mems_bus::blocking::i2c::I2cBus;

pub use lsm6dsv16x_rs::blocking::I2CAddress;

// Each write sets a complete register, so it needs no read before it. Each
// value keeps the reserved bits at 0 (data sheet DS13510 Rev 4).
/// Accelerometer mode and data rate (page 65).
const CTRL1: u8 = 0x10;
/// Gyroscope mode and data rate (page 66).
const CTRL2: u8 = 0x11;
/// Block data update and address increment (page 67).
const CTRL3: u8 = 0x12;
/// Data ready mask (page 68).
const CTRL4: u8 = 0x13;
/// Gyroscope scale (page 69).
const CTRL6: u8 = 0x15;
/// Accelerometer scale (page 71).
const CTRL8: u8 = 0x17;

/// For `CTRL1` and `CTRL2`: off, in high-performance mode.
const POWER_DOWN: u8 = 0x00;
/// For `CTRL1` and `CTRL2`: 60 Hz, in high-performance mode.
const RATE_60_HERTZ: u8 = 0x05;
const DATA_RATE_FIELD: u8 = 0x0f;
/// `BDU`, and `IF_INC`, which is set after a reset.
const BLOCK_DATA_UPDATE: u8 = 0x44;
/// `DRDY_MASK`.
const DATA_READY_MASK: u8 = 0x08;
const SCALE_500_DEGREES_PER_SECOND: u8 = 0x02;
const SCALE_4_G: u8 = 0x01;

/// The output data rate of both parts.
const RATE_MILLIHERTZ: u32 = 60_000;

/// The longest start of a part. The data sheet gives 70 ms for the gyroscope,
/// then the chip hides the first results (AN5763).
const START_LIMIT_MICROSECONDS: u32 = 250_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Off,
    /// The part converts since this time and has no result yet.
    Starting(u32),
    Running,
}

#[derive(Clone, Copy)]
enum Part {
    Accelerometer,
    Gyroscope,
}

/// One LSM6DSV16X on an I2C bus.
pub struct Lsm6dsv16xSensor<I: I2c, D: DelayNs> {
    chip: Lsm6dsv16x<I2cBus<I>, D, MainBank>,
    states: [State; 2],
}

impl<I: I2c, D: DelayNs> Lsm6dsv16xSensor<I, D> {
    /// Stops both parts of the chip at `address`. A chip with another
    /// identifier gets no write and gives [`Error::Other`].
    pub fn new(bus: I, address: I2CAddress, delay: D) -> Result<Self, Error> {
        let mut chip = Lsm6dsv16x::new_i2c(bus, address, delay);
        if chip.device_id_get().map_err(map_error)? != ID {
            return Err(Error::Other);
        }
        // A restart of the processor does not reset the chip.
        let mut sensor = Self {
            chip,
            states: [State::Off; 2],
        };
        sensor.write(CTRL1, POWER_DOWN)?;
        sensor.write(CTRL2, POWER_DOWN)?;
        Ok(sensor)
    }

    fn write(&mut self, register: u8, value: u8) -> Result<(), Error> {
        self.chip
            .write_to_register(register, &[value])
            .map_err(map_error)
    }

    fn read_raw(&mut self, part: Part) -> Result<[i16; 3], Error> {
        match part {
            Part::Accelerometer => self.chip.acceleration_raw_get(),
            Part::Gyroscope => self.chip.angular_rate_raw_get(),
        }
        .map_err(map_error)
    }

    /// Writes the settings again, because a loss of power loses them.
    fn start(&mut self, part: Part) -> Result<(), Error> {
        // The read clears the data ready flag of an earlier conversion.
        self.read_raw(part)?;
        self.write(CTRL3, BLOCK_DATA_UPDATE)?;
        // The chip then hides the data ready flag until its filters settle.
        self.write(CTRL4, DATA_READY_MASK)?;
        let (scale_register, scale, rate_register) = match part {
            Part::Accelerometer => (CTRL8, SCALE_4_G, CTRL1),
            Part::Gyroscope => (CTRL6, SCALE_500_DEGREES_PER_SECOND, CTRL2),
        };
        self.write(scale_register, scale)?;
        self.write(rate_register, RATE_60_HERTZ)
    }

    /// A chip that restarted has both parts off and reads constant values.
    fn is_off(&mut self, part: Part) -> Result<bool, Error> {
        let register = match part {
            Part::Accelerometer => CTRL1,
            Part::Gyroscope => CTRL2,
        };
        let mut control = [0];
        self.chip
            .read_from_register(register, &mut control)
            .map_err(map_error)?;
        Ok(control[0] & DATA_RATE_FIELD == 0)
    }

    /// Returns the raw values of `part`, or [`Error::Busy`] during its start.
    fn convert(&mut self, part: Part) -> Result<[i16; 3], Error> {
        match self.states[part as usize] {
            State::Off => {
                self.start(part)?;
                self.states[part as usize] = State::Starting(microseconds());
                Err(Error::Busy)
            }
            State::Starting(since) => {
                let ready = self.chip.flag_data_ready_get().map_err(map_error)?;
                let ready = match part {
                    Part::Accelerometer => ready.drdy_xl,
                    Part::Gyroscope => ready.drdy_gy,
                };
                if ready == 0 {
                    // A chip that restarted never sets the flag.
                    return Err(
                        if microseconds().wrapping_sub(since) > START_LIMIT_MICROSECONDS {
                            Error::Other
                        } else {
                            Error::Busy
                        },
                    );
                }
                let values = self.read_raw(part)?;
                self.states[part as usize] = State::Running;
                Ok(values)
            }
            State::Running => {
                let values = self.read_raw(part)?;
                // Only look at the data rate for values that are suspect.
                if values == [0; 3] && self.is_off(part)? {
                    return Err(Error::Other);
                }
                Ok(values)
            }
        }
    }
}

impl<I: I2c, D: DelayNs> Sensor for Lsm6dsv16xSensor<I, D> {
    const HAS_STOP: bool = true;
    // The driver has no timer to report the end of a start. A `poll` then
    // yields, so that a program that reads again does not stop other tasks.
    const HAS_READINESS: bool = false;

    fn limits(&self, quantity: Quantity) -> Option<SamplingLimits> {
        matches!(quantity, Quantity::Acceleration | Quantity::AngularVelocity).then_some(
            SamplingLimits {
                minimum_rate_millihertz: 0,
                maximum_rate_millihertz: RATE_MILLIHERTZ,
            },
        )
    }

    fn sample(&mut self, quantity: Quantity) -> Result<Sample, Error> {
        let part = match quantity {
            Quantity::Acceleration => Part::Accelerometer,
            Quantity::AngularVelocity => Part::Gyroscope,
            _ => return Err(Error::Other),
        };
        let raw = self.convert(part).inspect_err(|&error| {
            // After a bus error, the next read configures the part again.
            if error != Error::Busy {
                self.states[part as usize] = State::Off;
            }
        })?;
        // The chip clips at the ends of its range.
        if raw
            .iter()
            .any(|&value| matches!(value, i16::MIN | i16::MAX))
        {
            return Err(Error::Other);
        }
        Ok(Sample {
            values: raw.map(|value| millionths(part, value)),
            timestamp_microseconds: Instant::now().as_micros(),
        })
    }

    fn sample_ready(&self, _: Quantity) -> bool {
        true
    }

    fn set_readiness_callback(&mut self, _: fn()) {}

    fn stop(&mut self) {
        // Write to both parts without a look at the state: after an error, or
        // after a stop that failed, a part can still convert. A close has no
        // receiver for an error, and the next close tries again.
        let _ = self.write(CTRL1, POWER_DOWN);
        let _ = self.write(CTRL2, POWER_DOWN);
        self.states = [State::Off; 2];
    }
}

/// The low 32 bits of the clock, which wrap after 71 minutes. A count in
/// milliseconds needs a 64-bit division, which costs 1 KB of flash memory.
fn microseconds() -> u32 {
    Instant::now().as_micros() as u32
}

/// Converts with integers that fit in `i32`, without a 64-bit division.
///
/// At 4 g, one step is 0.122 mg, which is 1196.411 micrometres per second
/// squared. At 500 degrees per second, one step is 17.5 millidegrees per
/// second, which is 305.4326 microradians per second.
fn millionths(part: Part, raw: i16) -> i32 {
    let raw = i32::from(raw);
    match part {
        Part::Accelerometer => raw * 1196 + raw * 411 / 1000,
        Part::Gyroscope => raw * 305 + raw * 4326 / 10_000,
    }
}

fn map_error<E: embedded_hal::i2c::Error>(error: ChipError<E>) -> Error {
    match error {
        ChipError::Bus(error) if matches!(error.kind(), ErrorKind::NoAcknowledge(_)) => {
            Error::Disconnected
        }
        _ => Error::Other,
    }
}
