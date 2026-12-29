//! Bosch BME280 temperature, humidity and pressure sensor on an I2C bus.
//!
//! The chip converts continuously. A read copies the result of the last
//! conversion, so it never waits and never needs the readiness callback.

use bme280_multibus::i2c1::Bme280Bus as Bus;
use bme280_multibus::{
    Bme280, Bme280Bus, CHIP_ID, Config, CtrlMeas, Error as ChipError, Mode, Oversampling, Settings,
    Standby,
};
use embassy_time::Instant;
use embedded_hal::delay::DelayNs;
use embedded_hal::i2c::{ErrorKind, I2c};
use io_error::{Kind, Result};
use peripherals::sensor::{Quantity, Sample, SamplingLimits, Sensor};

pub use bme280_multibus::i2c1::Address;

/// The crate does not export the addresses of these registers.
const IDENTIFIER_REGISTER: u8 = 0xd0;
const RESET_REGISTER: u8 = 0xe0;
const RESET_COMMAND: u8 = 0xb6;
const STATUS_REGISTER: u8 = 0xf3;
/// `im_update`: the chip copies its calibration into the registers.
const IMAGE_UPDATE: u8 = 0x01;

/// The start time of the chip after a reset.
const START_MILLISECONDS: u32 = 2;

/// Reads of the status, 1 ms apart, before the copy counts as failed.
const COPY_ATTEMPTS: u32 = 6;

/// Longer than one conversion with one sample of each quantity (9.3 ms).
const CONVERSION_MILLISECONDS: u32 = 10;
const CONVERSION_MICROSECONDS: u32 = CONVERSION_MILLISECONDS * 1000;

/// One conversion each 1000 ms plus the conversion time.
const MAXIMUM_RATE_MILLIHERTZ: u32 = 990;

/// One BME280 on an I2C bus.
pub struct Bme280Sensor<I> {
    chip: Bme280<Bus<I>>,
    /// The time of the last configuration, which wraps after 71 minutes.
    configured_microseconds: u32,
}

impl<I: I2c> Bme280Sensor<I> {
    /// Resets and configures the chip at `address`. This waits with `delay`
    /// for at least 12 ms. A chip with another identifier gets no write and
    /// gives [`Kind::InputOutput`]. A chip that does not finish the copy of its
    /// calibration also gives [`Kind::InputOutput`].
    pub fn new(bus: I, address: Address, mut delay: impl DelayNs) -> Result<Self> {
        let mut bus = Bus::new(bus, address);
        let mut identifier = [0];
        bus.read_regs(IDENTIFIER_REGISTER, &mut identifier)
            .map_err(map_error)?;
        if identifier != [CHIP_ID] {
            return Err(Kind::InputOutput);
        }
        // A restart of the processor does not reset the chip.
        bus.write_reg(RESET_REGISTER, RESET_COMMAND)
            .map_err(map_error)?;
        delay.delay_ms(START_MILLISECONDS);
        wait_for_calibration(&mut bus, &mut delay)?;
        let mut sensor = Self {
            chip: Bme280::new(bus).map_err(map_error)?,
            configured_microseconds: 0,
        };
        sensor.configure()?;
        delay.delay_ms(CONVERSION_MILLISECONDS);
        Ok(sensor)
    }

    /// The chip can ignore its `config` register in normal mode. The first
    /// pass writes it in sleep mode, the second pass starts the conversions.
    fn configure(&mut self) -> Result<()> {
        for mode in [Mode::Sleep, Mode::Normal] {
            self.chip
                .settings(&Settings {
                    config: Config::RESET.set_standby_time(Standby::Millis1000),
                    ctrl_meas: CtrlMeas::RESET
                        .set_osrs_t(Oversampling::X1)
                        .set_osrs_p(Oversampling::X1)
                        .set_mode(mode),
                    ctrl_hum: Oversampling::X1,
                })
                .map_err(map_error)?;
        }
        self.configured_microseconds = microseconds();
        Ok(())
    }
}

impl<I: I2c> Sensor for Bme280Sensor<I> {
    fn limits(&self, quantity: Quantity) -> Option<SamplingLimits> {
        matches!(
            quantity,
            Quantity::Temperature | Quantity::RelativeHumidity | Quantity::Pressure
        )
        .then_some(SamplingLimits {
            minimum_rate_millihertz: 0,
            maximum_rate_millihertz: MAXIMUM_RATE_MILLIHERTZ,
        })
    }

    fn sample(&mut self, quantity: Quantity) -> Result<Sample> {
        let sample = match self.chip.sample() {
            Ok(sample) => sample,
            Err(ChipError::Bus(error)) => return Err(map_error(error)),
            // The chip has no result: it lost its configuration, for example
            // after a loss of power. A new write restarts the conversion, so
            // wait for one conversion before the next write. A running chip
            // can also measure the raw humidity that means "no result". The
            // next result is then correct.
            Err(ChipError::Sample) => {
                if microseconds().wrapping_sub(self.configured_microseconds)
                    >= CONVERSION_MICROSECONDS
                {
                    self.configure()?;
                }
                return Err(Kind::InputOutput);
            }
        };
        let timestamp_microseconds = Instant::now().as_micros();
        // The ranges are the operating ranges of the chip.
        let (value, range) = match quantity {
            Quantity::Temperature => (sample.temperature, -40_000..=85_000),
            Quantity::RelativeHumidity => (sample.humidity, 0..=100_000),
            Quantity::Pressure => (sample.pressure, 30_000_000..=110_000_000),
            _ => return Err(Kind::InputOutput),
        };
        let value = thousandths(value);
        if !range.contains(&value) {
            return Err(Kind::InputOutput);
        }
        Ok(Sample {
            values: [value, 0, 0],
            timestamp_microseconds,
        })
    }

    fn sample_ready(&self, _: Quantity) -> bool {
        true
    }

    // No read waits for a conversion, so there is nothing to report.
    fn set_readiness_callback(&mut self, _: fn()) {}
}

/// Waits until the calibration registers are complete. The start time of the
/// data sheet does not include the copy.
fn wait_for_calibration<I: I2c>(bus: &mut Bus<I>, delay: &mut impl DelayNs) -> Result<()> {
    for _ in 0..COPY_ATTEMPTS {
        let mut status = [0];
        bus.read_regs(STATUS_REGISTER, &mut status)
            .map_err(map_error)?;
        if status[0] & IMAGE_UPDATE == 0 {
            return Ok(());
        }
        delay.delay_ms(1);
    }
    Err(Kind::InputOutput)
}

/// The low 32 bits of the clock. A count in milliseconds needs a 64-bit
/// division.
fn microseconds() -> u32 {
    Instant::now().as_micros() as u32
}

/// Rounds to the nearest thousandth. `f32::round` needs the standard library.
/// The cast saturates, so a huge value stays outside each range. The crate
/// cannot give a value that is not a number.
fn thousandths(value: f32) -> i32 {
    let scaled = value * 1000.0;
    (scaled + if scaled < 0.0 { -0.5 } else { 0.5 }) as i32
}

fn map_error<E: embedded_hal::i2c::Error>(error: E) -> Kind {
    match error.kind() {
        ErrorKind::NoAcknowledge(_) => Kind::DeviceUnavailable,
        _ => Kind::InputOutput,
    }
}
