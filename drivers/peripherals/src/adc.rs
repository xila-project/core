//! ADC device nodes under `/devices/adc/<name>`.
//!
//! [`AdcHandle`] adapts a `peripherals::adc::AdcController` to
//! [`PeripheralHandle`]. Reads return little-endian `u16` samples of the selected
//! channel. Each read returns one sample unless the caller selects a batch.
//! Writes are unsupported.
//!
//! # Control commands (kind `b'a'`)
//!
//! | Number | Command           | Direction | Input              | Output             | Effect                                        |
//! |--------|-------------------|-----------|--------------------|--------------------|-----------------------------------------------|
//! | `0x00` | `GET_INFO`        | Read      | `VersionAbi`       | `InfoAbi`          | Returns channels, resolution and reference.   |
//! | `0x01` | `SELECT_CHANNEL`  | Write     | `SelectChannelAbi` | `VersionAbi`       | Selects the channel used by plain reads.      |
//! | `0x02` | `READ_MILLIVOLTS` | Read      | `VersionAbi`       | `MillivoltsAbi`    | Converts the selected channel to millivolts.  |
//! | `0x03` | `GET_CAPABILITIES` | Read | `VersionAbi` | `CapabilitiesAbi` | Reports supported operations. |
//! | `0x04` | `CONFIGURE` | Write | `ConfigurationAbi` | `InfoAbi` | Changes settings until close. |
//! | `0x05` | `RESERVE_CHANNEL` | Write | `SelectChannelAbi` | `VersionAbi` | Selects and reserves a channel. |
//! | `0x06` | `RELEASE_CHANNEL` | Write | `VersionAbi` | `VersionAbi` | Releases the reservation. |
//! | `0x07` | `SET_SAMPLING` | Write | `SamplingAbi` | `VersionAbi` | Limits samples per read. |
//!
//! Every struct starts with a `version` field equal to [`ABI_VERSION`] and its
//! reserved fields must be zero; otherwise the command fails with
//! `InvalidArgument`. A channel outside `0..channels` is `InvalidArgument`,
//! and `READ_MILLIVOLTS` requires calibration or a fixed reference voltage.
//! Otherwise it returns `Unsupported`. `GET_CAPABILITIES` reports this through
//! the `MILLIVOLTS` flag.

use file_system::{ControlCommand, ControlCommandIdentifier};
use io_error::{Kind, Result};
use peripherals::adc::{AdcController, Error as AdcError};
use shared::AnyByLayout;

use crate::PeripheralHandle;

use device::adc::{
    self, ABI_VERSION, CONFIGURE, GET_CAPABILITIES, GET_INFO, InfoAbi, MillivoltsAbi,
    READ_MILLIVOLTS, RELEASE_CHANNEL, RESERVE_CHANNEL, SELECT_CHANNEL, VersionAbi,
};

/// Adapts an ADC converter to [`PeripheralHandle`]. The selected channel starts at 0.
pub struct AdcHandle<C> {
    controller: C,
    channel: u8,
    reserved: bool,
    #[cfg(feature = "buffered-sampling")]
    samples: u8,
    #[cfg(feature = "buffered-sampling")]
    pending: Option<AdcError>,
}

impl<C: AdcController> AdcHandle<C> {
    /// Drops a conversion error stored for the previous channel.
    fn clear_pending(&mut self) {
        #[cfg(feature = "buffered-sampling")]
        {
            self.pending = None;
        }
    }

    pub fn new(mut controller: C) -> Self {
        controller.set_readiness_callback(|| {
            file_system::readiness::notify_readiness();
        });
        Self {
            controller,
            channel: 0,
            reserved: false,
            #[cfg(feature = "buffered-sampling")]
            samples: 1,
            #[cfg(feature = "buffered-sampling")]
            pending: None,
        }
    }

    fn capabilities(&self) -> adc::CapabilitiesAbi {
        let supported = self.controller.capabilities();
        let mut flags = adc::RESERVATION;
        for (available, flag) in [
            (supported.resolution, adc::RESOLUTION),
            (supported.reference, adc::REFERENCE),
            (supported.attenuation, adc::ATTENUATION),
            (
                supported.calibrated_voltage || self.controller.reference_millivolts().is_some(),
                adc::MILLIVOLTS,
            ),
            (cfg!(feature = "buffered-sampling"), adc::BUFFERED_SAMPLING),
        ] {
            if available {
                flags |= flag;
            }
        }
        adc::CapabilitiesAbi {
            version: ABI_VERSION,
            flags,
        }
    }

    fn release(&mut self) {
        if self.reserved {
            self.controller.release(self.channel);
            self.reserved = false;
        }
    }

    fn info(&self) -> InfoAbi {
        let reference = self.controller.reference_millivolts();
        InfoAbi {
            version: ABI_VERSION,
            channels: self.controller.channel_count(),
            resolution_bits: self.controller.resolution_bits(),
            reference_millivolts: reference.unwrap_or(0),
            reference_present: u8::from(reference.is_some()),
            reserved: [0; 3],
        }
    }
}

impl<C> PeripheralHandle for AdcHandle<C>
where
    C: AdcController + Send,
{
    const HAS_READINESS: bool = true;
    fn changes_readiness(command: ControlCommandIdentifier) -> bool {
        matches!(
            command,
            SELECT_CHANNEL::IDENTIFIER
                | RESERVE_CHANNEL::IDENTIFIER
                | RELEASE_CHANNEL::IDENTIFIER
                | CONFIGURE::IDENTIFIER
        )
    }
    const HAS_SESSION_END: bool = true;

    fn end_session(&mut self) {
        self.controller.reset_configuration();
        self.release();
        self.channel = 0;
        self.clear_pending();
        #[cfg(feature = "buffered-sampling")]
        {
            self.samples = 1;
        }
    }

    fn readiness(&mut self, interests: file_system::ReadyEvents) -> file_system::ReadyEvents {
        use file_system::ReadyEvents;
        let mut ready = ReadyEvents::WRITE;
        #[cfg(feature = "buffered-sampling")]
        if self.pending.is_some() {
            ready |= ReadyEvents::READ;
        }
        if self.controller.sample_ready(self.channel) {
            ready |= ReadyEvents::READ;
        }
        interests & ready
    }

    fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        if buffer.len() < 2 {
            return Err(Kind::InvalidArgument);
        }
        #[cfg(feature = "buffered-sampling")]
        if let Some(error) = self.pending.take() {
            return Err(map_error(error));
        }
        #[cfg(feature = "buffered-sampling")]
        let count = usize::from(self.samples);
        #[cfg(not(feature = "buffered-sampling"))]
        let count = 1;
        let mut written = 0;
        for bytes in buffer.as_chunks_mut::<2>().0.iter_mut().take(count) {
            match self.controller.read_raw(self.channel) {
                Ok(raw) => bytes.copy_from_slice(&raw.to_le_bytes()),
                #[cfg(feature = "buffered-sampling")]
                Err(error) if written != 0 => {
                    // An empty queue ends the batch without a conversion failure.
                    self.pending = (error != AdcError::Busy).then_some(error);
                    break;
                }
                Err(error) => return Err(map_error(error)),
            }
            written += 2;
        }
        Ok(written)
    }

    fn write(&mut self, _buffer: &[u8]) -> Result<usize> {
        Err(Kind::Unsupported)
    }

    fn control(
        &mut self,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Result<()> {
        if command == GET_INFO::IDENTIFIER {
            check_version(GET_INFO::cast_input(input)?)?;
            *GET_INFO::cast_output(output)? = self.info();
        } else if command == GET_CAPABILITIES::IDENTIFIER {
            check_version(GET_CAPABILITIES::cast_input(input)?)?;
            *GET_CAPABILITIES::cast_output(output)? = self.capabilities();
        } else if command == CONFIGURE::IDENTIFIER {
            let request = CONFIGURE::cast_input(input)?;
            check_abi(request.version, request.resolution_bits <= 16)?;
            let response = CONFIGURE::cast_output(output)?;
            let attenuation = request.attenuation_tenths_decibel;
            let configuration = peripherals::adc::Configuration {
                resolution_bits: (request.resolution_bits != 0).then_some(request.resolution_bits),
                reference_millivolts: (request.reference_millivolts != 0)
                    .then_some(request.reference_millivolts),
                attenuation_tenths_decibel: (attenuation != adc::KEEP_ATTENUATION)
                    .then_some(attenuation),
            };
            self.controller
                .configure(configuration)
                .map_err(map_error)?;
            *response = self.info();
        } else if command == RESERVE_CHANNEL::IDENTIFIER {
            let request = RESERVE_CHANNEL::cast_input(input)?;
            check_abi(
                request.version,
                request.reserved == 0 && request.channel < self.controller.channel_count(),
            )?;
            let response = RESERVE_CHANNEL::cast_output(output)?;
            if self.reserved {
                return Err(Kind::ResourceBusy);
            }
            self.controller.reserve(request.channel).map_err(|error| {
                if error == AdcError::Busy {
                    Kind::ResourceBusy
                } else {
                    map_error(error)
                }
            })?;
            self.channel = request.channel;
            self.reserved = true;
            self.clear_pending();
            *response = version_abi();
        } else if command == RELEASE_CHANNEL::IDENTIFIER {
            check_version(RELEASE_CHANNEL::cast_input(input)?)?;
            let response = RELEASE_CHANNEL::cast_output(output)?;
            self.release();
            *response = version_abi();
        } else if command == adc::SET_SAMPLING::IDENTIFIER {
            #[cfg(not(feature = "buffered-sampling"))]
            return Err(Kind::Unsupported);
            #[cfg(feature = "buffered-sampling")]
            {
                let request = adc::SET_SAMPLING::cast_input(input)?;
                check_abi(
                    request.version,
                    request.reserved == 0 && (1..=adc::MAXIMUM_SAMPLES).contains(&request.samples),
                )?;
                *adc::SET_SAMPLING::cast_output(output)? = version_abi();
                self.samples = request.samples;
            }
        } else if command == SELECT_CHANNEL::IDENTIFIER {
            let request = SELECT_CHANNEL::cast_input(input)?;
            check_abi(request.version, request.reserved == 0)?;
            if request.channel >= self.controller.channel_count() {
                return Err(Kind::InvalidArgument);
            }
            if self.reserved && request.channel != self.channel {
                return Err(Kind::ResourceBusy);
            }
            *SELECT_CHANNEL::cast_output(output)? = version_abi();
            self.channel = request.channel;
            self.clear_pending();
        } else if command == READ_MILLIVOLTS::IDENTIFIER {
            check_version(READ_MILLIVOLTS::cast_input(input)?)?;
            let millivolts = self
                .controller
                .read_millivolts(self.channel)
                .map_err(map_error)?;
            *READ_MILLIVOLTS::cast_output(output)? = MillivoltsAbi {
                version: ABI_VERSION,
                reserved: 0,
                millivolts,
            };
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
    check_abi(request.version, request.reserved == 0)
}

fn check_abi(version: u16, reserved_is_zero: bool) -> Result<()> {
    if version == ABI_VERSION && reserved_is_zero {
        Ok(())
    } else {
        Err(Kind::InvalidArgument)
    }
}

/// Maps an ADC error to the file system error seen by applications.
fn map_error(error: AdcError) -> Kind {
    match error {
        AdcError::InvalidChannel => Kind::InvalidArgument,
        // A conversion cannot start now; the caller may retry.
        AdcError::Busy => Kind::WouldBlock,
        AdcError::Unsupported => Kind::Unsupported,
        AdcError::Other => Kind::InputOutput,
    }
}

/// Mounts `controller` at `/devices/adc/<name>`, creating `/devices` and
/// `/devices/adc` when they do not exist. `name` must be a single path
/// component such as `adc0`.
#[cfg(feature = "vfs")]
pub async fn mount_adc<C>(
    virtual_file_system: &virtual_file_system::VirtualFileSystem,
    task: task::TaskIdentifier,
    name: &str,
    controller: C,
) -> io_error::Result<()>
where
    C: AdcController + Send + 'static,
{
    use file_system::Path;

    let path = crate::mount::device_path(Path::ADC_DEVICES, name)?;
    let handle = AdcHandle::new(controller);

    crate::mount::prepare_device_directory(virtual_file_system, task, Path::ADC_DEVICES).await?;

    crate::mount_peripheral(virtual_file_system, task, path, handle).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contention_is_retryable() {
        assert_eq!(map_error(AdcError::Busy), Kind::WouldBlock);
    }
}
