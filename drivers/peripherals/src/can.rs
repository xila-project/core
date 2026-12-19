//! CAN device nodes under `/devices/can/<name>`.
//!
//! The mounted controller keeps its configuration and receive queue across
//! file opens. Reads and writes make one non-blocking attempt per frame.

use device::can::{
    ABI_VERSION, BusStatusAbi, CapabilitiesAbi, ConfigurationAbi, FILTER_HARDWARE,
    FILTER_SOFTWARE_FALLBACK, FILTER_UNFILTERED, FRAME_BIT_RATE_SWITCH,
    FRAME_ERROR_STATE_INDICATOR, FRAME_EXTENDED, FRAME_FD, FRAME_FLAGS, FRAME_REMOTE, FRAME_SIZE,
    FilterAbi, FilteringAbi, FrameAbi, GET_BUS_STATUS, GET_CAPABILITIES, GET_CONFIGURATION,
    MAXIMUM_FILTERS, MODE_LISTEN_ONLY, MODE_LISTEN_ONLY_SUPPORTED, MODE_LOOPBACK,
    MODE_LOOPBACK_SUPPORTED, MODE_NORMAL, MODE_NORMAL_SUPPORTED, RECOVER_BUS_OFF,
    SET_CONFIGURATION, SET_FILTERS, SET_MODE, STATE_BUS_OFF, STATE_ERROR_ACTIVE,
    STATE_ERROR_PASSIVE, VersionAbi,
};
use file_system::{ControlCommand, ControlCommandIdentifier, ReadyEvents};
use io_error::{Kind, Result};
use peripherals::can::{
    AcceptanceFilter, BusConfiguration, BusState, CanController, Error, ErrorKind, ExtendedId,
    FdFlags, Filtering, Frame, Id, Mode, StandardId,
};
use shared::AnyByLayout;

use crate::PeripheralHandle;

/// Adapts one owned CAN controller to a character device.
pub struct CanHandle<C> {
    controller: C,
    configuration: BusConfiguration,
}

impl<C: CanController> CanHandle<C> {
    pub fn new(mut controller: C, configuration: BusConfiguration) -> Result<Self> {
        controller.open(configuration).map_err(map_error)?;
        controller.set_readiness_callback(notify_readiness);
        Ok(Self {
            controller,
            configuration,
        })
    }

    fn configure(&mut self, configuration: BusConfiguration) -> Result<()> {
        self.controller.open(configuration).map_err(map_error)?;
        self.configuration = configuration;
        Ok(())
    }

    fn capabilities(&self) -> CapabilitiesAbi {
        let capabilities = self.controller.capabilities();
        let mut modes = 0;
        if capabilities.normal {
            modes |= MODE_NORMAL_SUPPORTED;
        }
        if capabilities.listen_only {
            modes |= MODE_LISTEN_ONLY_SUPPORTED;
        }
        if capabilities.loopback {
            modes |= MODE_LOOPBACK_SUPPORTED;
        }
        CapabilitiesAbi {
            version: ABI_VERSION,
            classic: u8::from(capabilities.classic),
            fd: u8::from(capabilities.fd),
            maximum_nominal_bit_rate: capabilities.maximum_nominal_bit_rate,
            maximum_data_bit_rate: capabilities.maximum_data_bit_rate.unwrap_or(0),
            hardware_filters: capabilities.hardware_filters,
            software_filter_limit: capabilities.software_filter_limit,
            modes,
            hardware_filter_distinguishes_formats: u8::from(
                capabilities.hardware_filter_distinguishes_formats,
            ),
            reserved: [0; 2],
        }
    }

    fn bus_status(&self) -> Result<BusStatusAbi> {
        let status = self.controller.bus_status().map_err(map_error)?;
        Ok(BusStatusAbi {
            version: ABI_VERSION,
            state: match status.state {
                BusState::ErrorActive => STATE_ERROR_ACTIVE,
                BusState::ErrorPassive => STATE_ERROR_PASSIVE,
                BusState::BusOff => STATE_BUS_OFF,
            },
            reserved: 0,
            transmit_error_count: status.transmit_error_count,
            receive_error_count: status.receive_error_count,
        })
    }
}

impl<C: CanController + Send> PeripheralHandle for CanHandle<C> {
    const HAS_READINESS: bool = true;

    fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        let (bytes, _) = buffer
            .split_first_chunk_mut::<FRAME_SIZE>()
            .ok_or(Kind::InvalidArgument)?;
        let frame = self
            .controller
            .try_receive()
            .map_err(map_nonblocking_error)?;
        encode_frame(&self.controller, &frame)?.write_bytes(bytes);
        Ok(FRAME_SIZE)
    }

    fn write(&mut self, buffer: &[u8]) -> Result<usize> {
        let bytes = buffer.try_into().map_err(|_| Kind::InvalidArgument)?;
        let frame = decode_frame(
            &self.controller,
            FrameAbi::from_bytes(bytes),
            self.configuration.data_bit_rate.is_some(),
        )?;
        self.controller
            .try_transmit(&frame)
            .map_err(map_nonblocking_error)?;
        Ok(FRAME_SIZE)
    }

    fn readiness(&mut self, interests: ReadyEvents) -> ReadyEvents {
        let ready = self.controller.readiness();
        let mut events = ReadyEvents::empty();
        events.set(ReadyEvents::READ, ready.read);
        events.set(ReadyEvents::WRITE, ready.write);
        events &= interests;
        events.set(ReadyEvents::ERROR, ready.error);
        events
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
                check_header(input.version, input.reserved == 0)?;
                *output = self.capabilities();
            }
            GET_CONFIGURATION::IDENTIFIER => {
                let (input, output) = GET_CONFIGURATION::cast(input, output)?;
                check_header(input.version, input.reserved == 0)?;
                *output = configuration_to_abi(self.configuration);
            }
            SET_CONFIGURATION::IDENTIFIER => {
                let (input, output) = SET_CONFIGURATION::cast(input, output)?;
                check_header(input.version, input.reserved == 0)?;
                self.configure(BusConfiguration {
                    nominal_bit_rate: input.nominal_bit_rate,
                    data_bit_rate: (input.data_bit_rate != 0).then_some(input.data_bit_rate),
                    mode: decode_mode(input.mode)?,
                })?;
                *output = version();
            }
            SET_MODE::IDENTIFIER => {
                let (input, output) = SET_MODE::cast(input, output)?;
                check_header(input.version, input.reserved == 0)?;
                self.configure(BusConfiguration {
                    mode: decode_mode(input.mode)?,
                    ..self.configuration
                })?;
                *output = version();
            }
            SET_FILTERS::IDENTIFIER => {
                let (input, output) = SET_FILTERS::cast(input, output)?;
                check_header(input.version, input.reserved == 0)?;
                let count = usize::from(input.count);
                let source = input.filters.get(..count).ok_or(Kind::InvalidArgument)?;
                let mut filters = [AcceptanceFilter::Standard {
                    identifier: StandardId::ZERO,
                    mask: StandardId::ZERO,
                }; MAXIMUM_FILTERS];
                for (destination, source) in filters.iter_mut().zip(source) {
                    *destination = decode_filter(*source)?;
                }
                let filtering = self
                    .controller
                    .set_filters(&filters[..count])
                    .map_err(map_error)?;
                *output = FilteringAbi {
                    version: ABI_VERSION,
                    filtering: match filtering {
                        Filtering::Unfiltered => FILTER_UNFILTERED,
                        Filtering::Hardware => FILTER_HARDWARE,
                        Filtering::SoftwareFallback => FILTER_SOFTWARE_FALLBACK,
                    },
                    reserved: 0,
                };
            }
            GET_BUS_STATUS::IDENTIFIER => {
                let (input, output) = GET_BUS_STATUS::cast(input, output)?;
                check_header(input.version, input.reserved == 0)?;
                *output = self.bus_status()?;
            }
            RECOVER_BUS_OFF::IDENTIFIER => {
                let (input, output) = RECOVER_BUS_OFF::cast(input, output)?;
                check_header(input.version, input.reserved == 0)?;
                self.controller.recover_bus_off().map_err(map_error)?;
                *output = version();
            }
            _ => return Err(Kind::Unsupported),
        }
        Ok(())
    }
}

fn notify_readiness() {
    file_system::readiness::notify_readiness();
}

fn version() -> VersionAbi {
    VersionAbi {
        version: ABI_VERSION,
        reserved: 0,
    }
}

fn check_header(version: u16, reserved_is_zero: bool) -> Result<()> {
    if version != ABI_VERSION || !reserved_is_zero {
        return Err(Kind::InvalidArgument);
    }
    Ok(())
}

fn decode_mode(mode: u8) -> Result<Mode> {
    match mode {
        MODE_NORMAL => Ok(Mode::Normal),
        MODE_LISTEN_ONLY => Ok(Mode::ListenOnly),
        MODE_LOOPBACK => Ok(Mode::Loopback),
        _ => Err(Kind::InvalidArgument),
    }
}

fn configuration_to_abi(configuration: BusConfiguration) -> ConfigurationAbi {
    ConfigurationAbi {
        version: ABI_VERSION,
        mode: match configuration.mode {
            Mode::Normal => MODE_NORMAL,
            Mode::ListenOnly => MODE_LISTEN_ONLY,
            Mode::Loopback => MODE_LOOPBACK,
        },
        reserved: 0,
        nominal_bit_rate: configuration.nominal_bit_rate,
        data_bit_rate: configuration.data_bit_rate.unwrap_or(0),
    }
}

fn standard_id(raw: u32) -> Result<StandardId> {
    StandardId::new(u16::try_from(raw).map_err(|_| Kind::InvalidArgument)?)
        .ok_or(Kind::InvalidArgument)
}

fn extended_id(raw: u32) -> Result<ExtendedId> {
    ExtendedId::new(raw).ok_or(Kind::InvalidArgument)
}

fn decode_filter(filter: FilterAbi) -> Result<AcceptanceFilter> {
    if filter.reserved != [0; 3] {
        return Err(Kind::InvalidArgument);
    }
    let FilterAbi {
        identifier,
        mask,
        extended,
        ..
    } = filter;
    match extended {
        0 => Ok(AcceptanceFilter::Standard {
            identifier: standard_id(identifier)?,
            mask: standard_id(mask)?,
        }),
        1 => Ok(AcceptanceFilter::Extended {
            identifier: extended_id(identifier)?,
            mask: extended_id(mask)?,
        }),
        _ => Err(Kind::InvalidArgument),
    }
}

fn valid_fd_length(length: usize) -> bool {
    matches!(length, 0..=8 | 12 | 16 | 20 | 24 | 32 | 48 | 64)
}

fn decode_frame<C: CanController>(
    controller: &C,
    frame: FrameAbi,
    fd_enabled: bool,
) -> Result<C::Frame> {
    check_header(frame.version, frame.reserved == [0; 3])?;
    if frame.flags & !FRAME_FLAGS != 0 {
        return Err(Kind::InvalidArgument);
    }
    let identifier = if frame.flags & FRAME_EXTENDED != 0 {
        Id::Extended(extended_id(frame.identifier)?)
    } else {
        Id::Standard(standard_id(frame.identifier)?)
    };
    let length = usize::from(frame.length);
    let remote = frame.flags & FRAME_REMOTE != 0;
    let fd_flags = FdFlags {
        bit_rate_switch: frame.flags & FRAME_BIT_RATE_SWITCH != 0,
        error_state_indicator: frame.flags & FRAME_ERROR_STATE_INDICATOR != 0,
    };
    if frame.flags & FRAME_FD != 0 {
        if remote || !valid_fd_length(length) {
            return Err(Kind::InvalidArgument);
        }
        if !fd_enabled {
            return Err(Kind::Unsupported);
        }
        return controller
            .new_fd_frame(identifier, &frame.data[..length], fd_flags)
            .ok_or(Kind::InvalidArgument);
    }
    if length > 8 || fd_flags != FdFlags::default() {
        return Err(Kind::InvalidArgument);
    }
    if remote {
        C::Frame::new_remote(identifier, length)
    } else {
        C::Frame::new(identifier, &frame.data[..length])
    }
    .ok_or(Kind::InvalidArgument)
}

fn encode_frame<C: CanController>(controller: &C, frame: &C::Frame) -> Result<FrameAbi> {
    let (identifier, mut flags) = match frame.id() {
        Id::Standard(identifier) => (u32::from(identifier.as_raw()), 0),
        Id::Extended(identifier) => (identifier.as_raw(), FRAME_EXTENDED),
    };
    let remote = frame.is_remote_frame();
    let data = frame.data();
    let length = if remote { frame.dlc() } else { data.len() };
    if let Some(fd_flags) = controller.fd_flags(frame) {
        if remote || !valid_fd_length(length) {
            return Err(Kind::InvalidData);
        }
        flags |= FRAME_FD;
        if fd_flags.bit_rate_switch {
            flags |= FRAME_BIT_RATE_SWITCH;
        }
        if fd_flags.error_state_indicator {
            flags |= FRAME_ERROR_STATE_INDICATOR;
        }
    } else if length > 8 {
        return Err(Kind::InvalidData);
    }

    let mut abi = FrameAbi {
        version: ABI_VERSION,
        flags,
        identifier,
        length: length as u8,
        reserved: [0; 3],
        data: [0; 64],
    };
    if remote {
        abi.flags |= FRAME_REMOTE;
    } else {
        abi.data[..length].copy_from_slice(data);
    }
    Ok(abi)
}

fn map_nonblocking_error(error: nb::Error<Error>) -> Kind {
    match error {
        nb::Error::WouldBlock => Kind::WouldBlock,
        nb::Error::Other(error) => map_error(error),
    }
}

fn map_error(error: Error) -> Kind {
    match error {
        Error::InvalidArgument => Kind::InvalidArgument,
        Error::Unsupported => Kind::Unsupported,
        Error::Busy => Kind::ResourceBusy,
        Error::Closed | Error::BusOff => Kind::DeviceUnavailable,
        Error::Bus(ErrorKind::Overrun) => Kind::NoBuffers,
        Error::Bus(_) => Kind::InputOutput,
    }
}

/// Mounts a controller at `/devices/can/<name>` with the default device permissions.
#[cfg(feature = "vfs")]
pub async fn mount_can<C: CanController + Send + 'static>(
    virtual_file_system: &virtual_file_system::VirtualFileSystem,
    task: task::TaskIdentifier,
    name: &str,
    controller: C,
    configuration: BusConfiguration,
) -> Result<()> {
    use file_system::Path;

    let path = crate::mount::device_path(Path::CAN_DEVICES, name)?;
    let handle = CanHandle::new(controller, configuration)?;
    crate::mount::prepare_device_directory(virtual_file_system, task, Path::CAN_DEVICES).await?;
    crate::mount_peripheral(virtual_file_system, task, path, handle).await
}
