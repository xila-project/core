//! One sensor per node. Duplicates share the quantity of the opening.

use device::sensor::{self, ABI_VERSION, CapabilitiesAbi, GET_CAPABILITIES, SELECT_QUANTITY};
use file_system::{ControlCommand, ControlCommandIdentifier};
use io_error::{Kind, Result};
use peripherals::sensor::{Error, Quantity, Sensor};
use shared::AnyByLayout;

use crate::PeripheralHandle;

pub struct SensorHandle<C> {
    controller: C,
    selected: Option<(Quantity, u8)>,
}

impl<C: Sensor> SensorHandle<C> {
    pub const fn new(controller: C) -> Self {
        Self {
            controller,
            selected: None,
        }
    }
}

fn decode(identifier: u8) -> Result<(Quantity, u8)> {
    Ok(match identifier {
        sensor::TEMPERATURE => (Quantity::Temperature, sensor::DEGREE_CELSIUS),
        sensor::RELATIVE_HUMIDITY => (Quantity::RelativeHumidity, sensor::PERCENT),
        sensor::PRESSURE => (Quantity::Pressure, sensor::PASCAL),
        sensor::ACCELERATION_X => (Quantity::AccelerationX, sensor::METRE_PER_SECOND_SQUARED),
        sensor::ACCELERATION_Y => (Quantity::AccelerationY, sensor::METRE_PER_SECOND_SQUARED),
        sensor::ACCELERATION_Z => (Quantity::AccelerationZ, sensor::METRE_PER_SECOND_SQUARED),
        sensor::ANGULAR_VELOCITY_X => (Quantity::AngularVelocityX, sensor::RADIAN_PER_SECOND),
        sensor::ANGULAR_VELOCITY_Y => (Quantity::AngularVelocityY, sensor::RADIAN_PER_SECOND),
        sensor::ANGULAR_VELOCITY_Z => (Quantity::AngularVelocityZ, sensor::RADIAN_PER_SECOND),
        _ => return Err(Kind::InvalidArgument),
    })
}

impl<C: Sensor + Send> PeripheralHandle for SensorHandle<C> {
    fn start_session(&mut self) {
        self.selected = None;
    }

    fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        let record = buffer
            .first_chunk_mut::<{ sensor::READING_SIZE }>()
            .ok_or(Kind::InvalidArgument)?;
        let (quantity, identifier) = self.selected.ok_or(Kind::InvalidState)?;
        let sample = self.controller.sample(quantity).map_err(map_error)?;
        record[..2].copy_from_slice(&ABI_VERSION.to_le_bytes());
        record[2] = identifier;
        record[3] = 0;
        record[4..8].copy_from_slice(&sample.value.to_le_bytes());
        record[8..].copy_from_slice(&sample.timestamp_microseconds.to_le_bytes());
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
        let (quantity, unit) = decode(request.quantity)?;
        let limits = self.controller.limits(quantity).ok_or(Kind::Unsupported)?;
        if command == SELECT_QUANTITY::IDENTIFIER {
            self.selected = Some((quantity, request.quantity));
        }
        *response = CapabilitiesAbi {
            version: ABI_VERSION,
            quantity: request.quantity,
            unit,
            scale: sensor::SCALE,
            reserved: 0,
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
