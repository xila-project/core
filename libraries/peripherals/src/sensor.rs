//! Hardware contract for one sensor. Motion axes follow the sensor frame.

use io_error::{Kind, Result};

/// No result is available yet. The caller can try again.
pub const BUSY: Kind = Kind::WouldBlock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Quantity {
    /// Degrees Celsius.
    Temperature,
    /// Percent.
    RelativeHumidity,
    /// Pascals.
    Pressure,
    /// Metres per second squared on the X, Y and Z axes.
    Acceleration,
    /// Radians per second about the X, Y and Z axes.
    AngularVelocity,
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
    /// Millionths of the unit for [`Quantity::Acceleration`] and
    /// [`Quantity::AngularVelocity`]: X, Y and Z from one conversion.
    /// Thousandths of the unit for other quantities, which use the first value
    /// only. Return [`Kind::InputOutput`] for a measurement outside `i32`.
    pub values: [i32; 3],
    /// Monotonic time since boot at acquisition.
    pub timestamp_microseconds: u64,
}

pub trait Sensor {
    /// Set to true when [`Self::stop`] does something, for example for a sensor
    /// with a continuous mode. The node does not call `stop` without it.
    const HAS_STOP: bool = false;

    /// Set to false for a sensor that cannot report the end of a conversion,
    /// for example a driver without a timer. The node then does not call
    /// [`Self::sample_ready`]: a `poll` reports the node as readable and lets
    /// other tasks run, also when the next read returns `WouldBlock`.
    const HAS_READINESS: bool = true;

    /// Return stable limits for each supported quantity, or None if absent.
    fn limits(&self, quantity: Quantity) -> Option<SamplingLimits>;

    /// Try once without waiting or allocating. When no result is available,
    /// start a conversion if none runs and return [`BUSY`]. The next
    /// successful call returns the result of that conversion. Without
    /// [`Self::HAS_STOP`], it can be older than this opening of the node.
    /// Return only a result of the
    /// requested quantity. When a conversion of another quantity runs, return
    /// [`BUSY`]. Return [`Kind::DeviceUnavailable`] when the sensor does not answer.
    /// The caller requests only quantities that have limits.
    fn sample(&mut self, quantity: Quantity) -> Result<Sample>;

    /// Return false only if a later change to true invokes the callback.
    /// Return true when no conversion runs, so that [`Self::sample`] can start
    /// one, and when [`Self::sample`] has an error to report. A conversion must
    /// end within a limited time, also when the sensor does not answer.
    /// [`Self::sample`] then reports the error.
    fn sample_ready(&self, quantity: Quantity) -> bool;

    /// Set the callback that reports a change of [`Self::sample_ready`].
    /// Invoke it from task context only. An interrupt handler must defer
    /// notification because the readiness hub can free waiter storage.
    fn set_readiness_callback(&mut self, notify: fn());

    /// Stop conversion after the last descriptor of the node closes, also when
    /// the program ended without a close. The node calls it only with
    /// [`Self::HAS_STOP`], from task context, and before the next opening. It
    /// can come after each opening, also when no conversion ran.
    ///
    /// Try once without waiting or allocating. Discard the running conversion
    /// and each result that was not read, so that the next [`Self::sample`]
    /// cannot return it. [`Self::sample_ready`] is then true: invoke the
    /// readiness callback if it was false.
    ///
    /// A close has no receiver for an error. A driver that cannot stop the
    /// sensor, for example because another device uses the shared bus, still
    /// discards the results. It stops the sensor at a later call, or
    /// [`Self::sample`] reports the error. The sensor uses power until then.
    fn stop(&mut self) {}
}

#[cfg(feature = "mock")]
mod mock;
#[cfg(feature = "mock")]
pub use mock::SensorMock;
