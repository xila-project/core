//! I2S device nodes under `/devices/i2s/<name>`.
//!
//! [`I2sHandle`] adapts a `peripherals::i2s::I2sController` to
//! [`PeripheralHandle`]. A write copies whole frames from the caller straight
//! into the transmit buffer of the controller, and a read copies whole frames
//! straight from its receive buffer. No intermediate buffer is used. See
//! `device::i2s` for the byte stream and the control commands.
//!
//! The controller keeps its configuration across file opens. A new opening
//! starts with a stopped stream.

use device::i2s::{
    ABI_VERSION, CapabilitiesAbi, ConfigurationAbi, GET_CAPABILITIES, GET_CONFIGURATION,
    GET_STATUS, SET_CONFIGURATION, START, STOP, StatusAbi, VersionAbi,
};
use file_system::{ControlCommand, ControlCommandIdentifier, ReadyEvents};
use io_error::{Kind, Result};
use peripherals::i2s::{Configuration, Directions, Error, I2sController, Role, Standard};
use shared::AnyByLayout;

use crate::PeripheralHandle;

/// Adapts one owned I2S controller to a character device.
pub struct I2sHandle<C> {
    controller: C,
}

impl<C: I2sController> I2sHandle<C> {
    pub fn new(mut controller: C) -> Self {
        controller.set_readiness_callback(notify_readiness);
        Self { controller }
    }

    /// Bytes of the whole frames that fit in both the caller buffer and the
    /// controller buffer. Returns `InvalidArgument` when the caller buffer
    /// holds less than one frame.
    fn transfer_length(&self, buffer: usize, available: usize) -> Result<usize> {
        let frame = self.controller.configuration().frame_bytes();
        if buffer < frame {
            return Err(Kind::InvalidArgument);
        }
        let length = buffer.min(available);
        Ok(length - length % frame)
    }
}

impl<C: I2sController + Send> PeripheralHandle for I2sHandle<C> {
    const HAS_READINESS: bool = true;
    const HAS_SESSION_END: bool = true;

    fn start_session(&mut self) -> Result<()> {
        let _ = self.controller.stop();
        Ok(())
    }

    fn end_session(&mut self) {
        let _ = self.controller.stop();
    }

    fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        let length = self.transfer_length(buffer.len(), self.controller.readable())?;
        let mut copied = 0;
        let result = self.controller.read_with(&mut |region| {
            let count = region.len().min(length - copied);
            buffer[copied..copied + count].copy_from_slice(&region[..count]);
            copied += count;
            count
        });
        transferred(result)
    }

    fn write(&mut self, buffer: &[u8]) -> Result<usize> {
        let length = self.transfer_length(buffer.len(), self.controller.writable())?;
        let mut copied = 0;
        let result = self.controller.write_with(&mut |region| {
            let count = region.len().min(length - copied);
            region[..count].copy_from_slice(&buffer[copied..copied + count]);
            copied += count;
            count
        });
        transferred(result)
    }

    /// A stopped direction is ready: its transfer fails at once with
    /// `InvalidState`.
    fn readiness(&mut self, interests: ReadyEvents) -> ReadyEvents {
        let frame = self.controller.configuration().frame_bytes();
        let running = self.controller.status().running;
        let mut events = ReadyEvents::empty();
        events.set(
            ReadyEvents::WRITE,
            !running.contains(Directions::TRANSMIT) || self.controller.writable() >= frame,
        );
        events.set(
            ReadyEvents::READ,
            !running.contains(Directions::RECEIVE) || self.controller.readable() >= frame,
        );
        events & interests
    }

    fn control(
        &mut self,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Result<()> {
        match command {
            GET_CAPABILITIES::IDENTIFIER => {
                let (input, output) = GET_CAPABILITIES::cast(input, output)?;
                check_version(input)?;
                let capabilities = self.controller.capabilities();
                *output = CapabilitiesAbi {
                    version: ABI_VERSION,
                    standards: capabilities.standards,
                    roles: capabilities.roles,
                    minimum_sample_rate: capabilities.minimum_sample_rate,
                    maximum_sample_rate: capabilities.maximum_sample_rate,
                    sample_bits: capabilities.sample_bits,
                    maximum_channels: capabilities.maximum_channels,
                    directions: capabilities.directions.0,
                    reserved: 0,
                    transmit_buffer_bytes: capabilities.transmit_buffer_bytes,
                    receive_buffer_bytes: capabilities.receive_buffer_bytes,
                };
            }
            GET_CONFIGURATION::IDENTIFIER => {
                let (input, output) = GET_CONFIGURATION::cast(input, output)?;
                check_version(input)?;
                *output = encode_configuration(&self.controller.configuration());
            }
            SET_CONFIGURATION::IDENTIFIER => {
                let (input, output) = SET_CONFIGURATION::cast(input, output)?;
                let configuration = decode_configuration(input)?;
                self.controller
                    .configure(configuration)
                    .map_err(map_error)?;
                *output = version();
            }
            START::IDENTIFIER => {
                let (input, output) = START::cast(input, output)?;
                check_version(input)?;
                self.controller.start().map_err(map_error)?;
                *output = version();
            }
            STOP::IDENTIFIER => {
                let (input, output) = STOP::cast(input, output)?;
                check_version(input)?;
                self.controller.stop().map_err(map_error)?;
                *output = version();
            }
            GET_STATUS::IDENTIFIER => {
                let (input, output) = GET_STATUS::cast(input, output)?;
                check_version(input)?;
                let status = self.controller.status();
                *output = StatusAbi {
                    version: ABI_VERSION,
                    running: status.running.0,
                    reserved: 0,
                    underruns: status.underruns,
                    overruns: status.overruns,
                    writable: saturate(self.controller.writable()),
                    readable: saturate(self.controller.readable()),
                };
            }
            _ => return Err(Kind::Unsupported),
        }
        Ok(())
    }
}

/// Maps the result of a transfer. A transfer of zero bytes on a running
/// direction waits for the hardware: `WouldBlock`.
fn transferred(result: core::result::Result<usize, Error>) -> Result<usize> {
    match result {
        Ok(0) => Err(Kind::WouldBlock),
        Ok(count) => Ok(count),
        Err(error) => Err(map_error(error)),
    }
}

fn saturate(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn version() -> VersionAbi {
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

fn encode_configuration(configuration: &Configuration) -> ConfigurationAbi {
    ConfigurationAbi {
        version: ABI_VERSION,
        standard: configuration.standard as u8,
        role: configuration.role as u8,
        sample_rate: configuration.sample_rate,
        sample_bits: configuration.sample_bits,
        slot_bits: configuration.slot_bits,
        channels: configuration.channels,
        directions: configuration.directions.0,
    }
}

fn decode_configuration(abi: &ConfigurationAbi) -> Result<Configuration> {
    if abi.version != ABI_VERSION {
        return Err(Kind::InvalidArgument);
    }
    let standard = match abi.standard {
        0 => Standard::Philips,
        1 => Standard::LeftJustified,
        2 => Standard::PcmShort,
        3 => Standard::PcmLong,
        _ => return Err(Kind::InvalidArgument),
    };
    let role = match abi.role {
        0 => Role::Controller,
        1 => Role::Target,
        _ => return Err(Kind::InvalidArgument),
    };
    let configuration = Configuration {
        standard,
        role,
        sample_rate: abi.sample_rate,
        sample_bits: abi.sample_bits,
        slot_bits: if abi.slot_bits == 0 {
            abi.sample_bits
        } else {
            abi.slot_bits
        },
        channels: abi.channels,
        directions: Directions(abi.directions),
    };
    configuration.validate().map_err(map_error)?;
    Ok(configuration)
}

/// Maps an I2S error to the file system error seen by applications.
fn map_error(error: Error) -> Kind {
    match error {
        Error::InvalidArgument => Kind::InvalidArgument,
        Error::Unsupported => Kind::Unsupported,
        Error::Busy => Kind::ResourceBusy,
        Error::NotStarted => Kind::InvalidState,
        Error::OutOfMemory => Kind::OutOfMemory,
        Error::Other => Kind::InputOutput,
    }
}

fn notify_readiness() {
    file_system::readiness::notify_readiness();
}

/// Mounts `controller` at `/devices/i2s/<name>`, creating `/devices` and
/// `/devices/i2s` when they do not exist. `name` must be a single path
/// component such as `amplifier`.
#[cfg(feature = "vfs")]
pub async fn mount_i2s<C>(
    virtual_file_system: &virtual_file_system::VirtualFileSystem,
    task: task::TaskIdentifier,
    name: &str,
    controller: C,
) -> Result<()>
where
    C: I2sController + Send + 'static,
{
    use file_system::Path;

    let path = crate::mount::device_path(Path::I2S_DEVICES, name)?;
    crate::mount::prepare_device_directory(virtual_file_system, task, Path::I2S_DEVICES).await?;
    crate::mount_peripheral(virtual_file_system, task, path, I2sHandle::new(controller)).await
}
