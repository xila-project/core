//! Hardware contract for one sensor. Motion axes follow the sensor frame.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quantity {
    Temperature,
    RelativeHumidity,
    Pressure,
    AccelerationX,
    AccelerationY,
    AccelerationZ,
    AngularVelocityX,
    AngularVelocityY,
    AngularVelocityZ,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SamplingLimits {
    /// Zero for a sensor that samples on demand.
    pub minimum_rate_millihertz: u32,
    /// Maximum rate of distinct samples. Must be positive and at least the minimum.
    pub maximum_rate_millihertz: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    /// Thousandths of a degree Celsius, percent relative humidity, pascal,
    /// metre per second squared or radian per second.
    pub value: i32,
    /// Monotonic time since boot at acquisition.
    pub timestamp_microseconds: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Busy,
    Disconnected,
    Other,
}

pub trait Sensor {
    /// Return stable limits for each supported quantity, or None if absent.
    fn limits(&self, quantity: Quantity) -> Option<SamplingLimits>;

    /// Try once without waiting or allocating. Return Busy if conversion is
    /// in progress and Disconnected if the sensor disappeared. The caller
    /// requests only quantities that have limits.
    fn sample(&mut self, quantity: Quantity) -> Result<Sample, Error>;
}

#[cfg(feature = "mock")]
mod mock;
#[cfg(feature = "mock")]
pub use mock::SensorMock;
