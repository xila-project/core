use portable_atomic::{AtomicBool, Ordering};

use io_error::{Kind, Result};

use super::{Quantity, Sample, SamplingLimits, Sensor};

/// Simulated sensor with fixed values and a simulated clock. Each successful
/// sample advances the clock by one second. A test can disconnect the sensor.
pub struct SensorMock<'a> {
    channels: &'a [(Quantity, [i32; 3])],
    connected: &'a AtomicBool,
    timestamp_microseconds: u64,
}

impl<'a> SensorMock<'a> {
    /// Creates a sensor that supports the quantities in `channels`. `connected`
    /// stays with the caller, which can clear it to remove the sensor.
    pub const fn new(channels: &'a [(Quantity, [i32; 3])], connected: &'a AtomicBool) -> Self {
        Self {
            channels,
            connected,
            timestamp_microseconds: 0,
        }
    }

    fn values(&self, quantity: Quantity) -> Option<[i32; 3]> {
        self.channels
            .iter()
            .find(|(channel, _)| *channel == quantity)
            .map(|(_, values)| *values)
    }
}

impl Sensor for SensorMock<'_> {
    fn limits(&self, quantity: Quantity) -> Option<SamplingLimits> {
        self.values(quantity).map(|_| SamplingLimits {
            minimum_rate_millihertz: 0,
            maximum_rate_millihertz: 1000,
        })
    }

    fn sample(&mut self, quantity: Quantity) -> Result<Sample> {
        if !self.connected.load(Ordering::Relaxed) {
            return Err(Kind::DeviceUnavailable);
        }
        let values = self.values(quantity).ok_or(Kind::InputOutput)?;
        self.timestamp_microseconds += 1_000_000;
        Ok(Sample {
            values,
            timestamp_microseconds: self.timestamp_microseconds,
        })
    }

    fn sample_ready(&self, _: Quantity) -> bool {
        true
    }

    // The mock never has a conversion that runs, so it has nothing to report.
    fn set_readiness_callback(&mut self, _: fn()) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_stop_keeps_the_state_of_the_sensor() {
        const { assert!(!SensorMock::HAS_STOP) };
        let connected = AtomicBool::new(true);
        let channels = [(Quantity::Temperature, [21_500, 0, 0])];
        let mut sensor = SensorMock::new(&channels, &connected);

        sensor.sample(Quantity::Temperature).unwrap();
        sensor.stop();

        let sample = sensor.sample(Quantity::Temperature).unwrap();
        assert_eq!(sample.values, [21_500, 0, 0]);
        assert_eq!(sample.timestamp_microseconds, 2_000_000);
    }
}
