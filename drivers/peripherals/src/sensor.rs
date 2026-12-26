//! One sensor per node. Duplicates share the quantity of the opening. `poll`
//! reports a read as ready when the sensor has no conversion to wait for.

#[cfg(feature = "bme280-environmental-sensor")]
pub mod bme280;
#[cfg(feature = "lsm6dsv16x-motion-sensor")]
pub mod lsm6dsv16x;

use device::sensor::{self, ABI_VERSION, CapabilitiesAbi, GET_CAPABILITIES, SELECT_QUANTITY};
use file_system::{ControlCommand, ControlCommandIdentifier, ReadyEvents};
use io_error::{Kind, Result};
use peripherals::sensor::{Error, Quantity, Sensor};
use shared::AnyByLayout;

use crate::PeripheralHandle;

/// What the identifier of a quantity stands for.
#[derive(Clone, Copy)]
struct Channel {
    quantity: Quantity,
    identifier: u8,
    unit: u8,
    exponent: i8,
}

pub struct SensorHandle<C> {
    controller: C,
    selected: Option<Channel>,
}

impl<C: Sensor> SensorHandle<C> {
    pub fn new(mut controller: C) -> Self {
        controller.set_readiness_callback(|| {
            file_system::readiness::notify_readiness();
        });
        Self {
            controller,
            selected: None,
        }
    }
}

fn decode(identifier: u8) -> Result<Channel> {
    let (quantity, unit, exponent) = match identifier {
        sensor::TEMPERATURE => (Quantity::Temperature, sensor::DEGREE_CELSIUS, -3),
        sensor::RELATIVE_HUMIDITY => (Quantity::RelativeHumidity, sensor::PERCENT, -3),
        sensor::PRESSURE => (Quantity::Pressure, sensor::PASCAL, -3),
        sensor::ACCELERATION => (Quantity::Acceleration, sensor::METRE_PER_SECOND_SQUARED, -6),
        sensor::ANGULAR_VELOCITY => (Quantity::AngularVelocity, sensor::RADIAN_PER_SECOND, -6),
        _ => return Err(Kind::Unsupported),
    };
    Ok(Channel {
        quantity,
        identifier,
        unit,
        exponent,
    })
}

impl<C: Sensor + Send> PeripheralHandle for SensorHandle<C> {
    const HAS_READINESS: bool = C::HAS_READINESS;

    fn changes_readiness(command: ControlCommandIdentifier) -> bool {
        command == SELECT_QUANTITY::IDENTIFIER
    }

    // The code that ends a session costs about 340 bytes of flash. A sensor
    // without `stop` does not pay for it.
    const HAS_SESSION_END: bool = C::HAS_STOP;

    fn end_session(&mut self) {
        self.controller.stop();
    }

    fn start_session(&mut self) {
        self.selected = None;
    }

    fn readiness(&mut self, interests: ReadyEvents) -> ReadyEvents {
        let mut ready = ReadyEvents::WRITE;
        // Without a selection, a read fails at once.
        if self
            .selected
            .is_none_or(|channel| self.controller.sample_ready(channel.quantity))
        {
            ready |= ReadyEvents::READ;
        }
        interests & ready
    }

    fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        let record = buffer
            .first_chunk_mut::<{ sensor::READING_SIZE }>()
            .ok_or(Kind::InvalidArgument)?;
        let channel = self.selected.ok_or(Kind::InvalidState)?;
        let sample = self
            .controller
            .sample(channel.quantity)
            .map_err(map_error)?;
        let mut values = sample.values;
        // A scalar quantity has one value. The others are zero in the record.
        if !matches!(
            channel.quantity,
            Quantity::Acceleration | Quantity::AngularVelocity
        ) {
            values[1..].fill(0);
        }
        record[..2].copy_from_slice(&ABI_VERSION.to_le_bytes());
        record[2] = channel.identifier;
        record[3] = channel.exponent.cast_unsigned();
        for (bytes, value) in record[4..16].as_chunks_mut::<4>().0.iter_mut().zip(values) {
            *bytes = value.to_le_bytes();
        }
        record[16..].copy_from_slice(&sample.timestamp_microseconds.to_le_bytes());
        Ok(record.len())
    }

    fn write(&mut self, _: &[u8]) -> Result<usize> {
        Err(Kind::Unsupported)
    }

    fn control(
        &mut self,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Result<()> {
        let (request, response) = match command {
            GET_CAPABILITIES::IDENTIFIER => GET_CAPABILITIES::cast(input, output)?,
            SELECT_QUANTITY::IDENTIFIER => SELECT_QUANTITY::cast(input, output)?,
            _ => return Err(Kind::Unsupported),
        };
        if request.version != ABI_VERSION || request.reserved != 0 {
            return Err(Kind::InvalidArgument);
        }
        let channel = decode(request.quantity)?;
        let limits = self
            .controller
            .limits(channel.quantity)
            .ok_or(Kind::Unsupported)?;
        if command == SELECT_QUANTITY::IDENTIFIER {
            self.selected = Some(channel);
        }
        *response = CapabilitiesAbi {
            version: ABI_VERSION,
            quantity: channel.identifier,
            unit: channel.unit,
            exponent: channel.exponent,
            reserved: [0; 3],
            minimum_rate_millihertz: limits.minimum_rate_millihertz,
            maximum_rate_millihertz: limits.maximum_rate_millihertz,
        };
        Ok(())
    }
}

/// Maps a sensor error to the file system error seen by applications.
fn map_error(error: Error) -> Kind {
    match error {
        Error::Busy => Kind::WouldBlock,
        Error::Disconnected => Kind::DeviceUnavailable,
        Error::Other => Kind::InputOutput,
    }
}

/// Mount one sensor at `/devices/sensors/<name>`.
#[cfg(feature = "vfs")]
pub async fn mount_sensor<C: Sensor + Send + 'static>(
    virtual_file_system: &virtual_file_system::VirtualFileSystem,
    task: task::TaskIdentifier,
    name: &str,
    controller: C,
) -> Result<()> {
    use file_system::Path;

    let path = crate::mount::device_path(Path::SENSOR_DEVICES, name)?;
    crate::mount::prepare_device_directory(virtual_file_system, task, Path::SENSOR_DEVICES).await?;
    crate::mount_peripheral(
        virtual_file_system,
        task,
        path,
        SensorHandle::new(controller),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensor_errors_map_to_file_system_kinds() {
        assert_eq!(map_error(Error::Busy), Kind::WouldBlock);
        assert_eq!(map_error(Error::Disconnected), Kind::DeviceUnavailable);
        assert_eq!(map_error(Error::Other), Kind::InputOutput);
    }
}
