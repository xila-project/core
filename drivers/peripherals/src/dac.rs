//! DAC output nodes under `/devices/dac/<name>`.
//!
//! A plain write sets one raw output code as a little-endian `u16`. A write
//! must be exactly two bytes: other lengths fail with `InvalidArgument`. The
//! code must fit the controller resolution. Reads are unsupported. [`DISABLE`]
//! disables the output channel.

use file_system::{ControlCommand, ControlCommandIdentifier};
use io_error::{Kind, Result};
use peripherals::dac::{DacController, Error as DacError, maximum_value};
use shared::AnyByLayout;

use crate::PeripheralHandle;

use device::dac::{ABI_VERSION, DISABLE, GET_INFO, InfoAbi, VersionAbi};

/// Adapts one DAC output channel to [`PeripheralHandle`].
pub struct DacHandle<C> {
    controller: C,
}

impl<C: DacController> DacHandle<C> {
    pub const fn new(controller: C) -> Self {
        Self { controller }
    }
}

impl<C: DacController + Send> PeripheralHandle for DacHandle<C> {
    fn read(&mut self, _buffer: &mut [u8]) -> Result<usize> {
        Err(Kind::Unsupported)
    }

    fn write(&mut self, buffer: &[u8]) -> Result<usize> {
        let bytes: [u8; 2] = buffer.try_into().map_err(|_| Kind::InvalidArgument)?;
        let value = u16::from_le_bytes(bytes);
        if value > maximum_value(self.controller.resolution_bits()) {
            return Err(Kind::InvalidArgument);
        }
        self.controller.set_value(value).map_err(map_error)?;
        Ok(2)
    }

    fn control(
        &mut self,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Result<()> {
        if command == GET_INFO::IDENTIFIER {
            check_version(GET_INFO::cast_input(input)?)?;
            *GET_INFO::cast_output(output)? = InfoAbi {
                version: ABI_VERSION,
                resolution_bits: self.controller.resolution_bits(),
                reserved: 0,
            };
        } else if command == DISABLE::IDENTIFIER {
            check_version(DISABLE::cast_input(input)?)?;
            self.controller.disable().map_err(map_error)?;
            *DISABLE::cast_output(output)? = version_abi();
        } else {
            return Err(Kind::Unsupported);
        }
        Ok(())
    }
}

fn version_abi() -> VersionAbi {
    VersionAbi {
        version: ABI_VERSION,
        reserved: 0,
    }
}

fn check_version(request: &VersionAbi) -> Result<()> {
    if request.version == ABI_VERSION && request.reserved == 0 {
        Ok(())
    } else {
        Err(Kind::InvalidArgument)
    }
}

/// Maps a DAC error to the file system error seen by applications.
fn map_error(error: DacError) -> Kind {
    match error {
        DacError::InvalidValue => Kind::InvalidArgument,
        DacError::Unsupported => Kind::Unsupported,
        DacError::Other => Kind::InputOutput,
    }
}

/// Mounts `controller` at `/devices/dac/<name>`, creating `/devices` and
/// `/devices/dac` when they do not exist. `name` must be one path component.
#[cfg(feature = "vfs")]
pub async fn mount_dac<C>(
    virtual_file_system: &virtual_file_system::VirtualFileSystem,
    task: task::TaskIdentifier,
    name: &str,
    controller: C,
) -> io_error::Result<()>
where
    C: DacController + Send + 'static,
{
    use file_system::Path;

    let path = crate::mount::device_path(Path::DAC_DEVICES, name)?;
    let handle = DacHandle::new(controller);

    crate::mount::prepare_device_directory(virtual_file_system, task, Path::DAC_DEVICES).await?;

    crate::mount_peripheral(virtual_file_system, task, path, handle).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controller_errors_map_to_file_system_kinds() {
        assert_eq!(map_error(DacError::InvalidValue), Kind::InvalidArgument);
        assert_eq!(map_error(DacError::Unsupported), Kind::Unsupported);
        assert_eq!(map_error(DacError::Other), Kind::InputOutput);
    }
}
