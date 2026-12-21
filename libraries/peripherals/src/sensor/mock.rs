use portable_atomic::{AtomicBool, Ordering};

use super::{Error, Quantity, Sample, SamplingLimits, Sensor};

/// Simulated sensor with fixed values and a simulated clock. Each successful
/// sample advances the clock by one second. A test can disconnect the sensor.
pub struct SensorMock<'a> {
    channels: &'a [(Quantity, i32)],
    connected: &'a AtomicBool,
    timestamp_microseconds: u64,
}

impl<'a> SensorMock<'a> {
    /// Creates a sensor that supports the quantities in `channels`. `connected`
    /// stays with the caller, which can clear it to remove the sensor.
    pub const fn new(channels: &'a [(Quantity, i32)], connected: &'a AtomicBool) -> Self {
        Self {
            channels,
            connected,
            timestamp_microseconds: 0,
        }
    }

    fn value(&self, quantity: Quantity) -> Option<i32> {
        self.channels
            .iter()
            .find(|(channel, _)| *channel == quantity)
            .map(|(_, value)| *value)
    }
}

impl Sensor for SensorMock<'_> {
    fn limits(&self, quantity: Quantity) -> Option<SamplingLimits> {
        self.value(quantity).map(|_| SamplingLimits {
            minimum_rate_millihertz: 0,
            maximum_rate_millihertz: 1000,
        })
    }

    fn sample(&mut self, quantity: Quantity) -> Result<Sample, Error> {
        if !self.connected.load(Ordering::Relaxed) {
            return Err(Error::Disconnected);
        }
        let value = self.value(quantity).ok_or(Error::Other)?;
        self.timestamp_microseconds += 1_000_000;
        Ok(Sample {
            value,
            timestamp_microseconds: self.timestamp_microseconds,
        })
    }
}
