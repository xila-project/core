//! GPIO line nodes under `/devices/gpio/<name>`.
//!
//! [`GpioHandle`] adapts one line of a `peripherals::gpio::GpioController` to
//! [`PeripheralHandle`]. A plain read returns the line level as one byte, `0` or
//! `1`. A plain write sets the level of an output line from one byte, `0` or
//! `1`; writes to an input line are unsupported. Reads and writes before the
//! line is configured fail with `DeviceUnavailable`.
//!
//! With the `gpio-events` feature, `CONFIGURE` can select edges on an input line.
//! `read` then waits for an edge and returns the level that the edge led to, and
//! `poll` reports the line readable when an edge is pending. See
//! `device::gpio` for the event contract.
//!
//! The configuration belongs to the opening. The line returns to high impedance
//! when the last descriptor of the opening closes.
//!
//! # Control commands (kind `b'g'`)
//!
//! | Number | Command           | Direction | Input           | Output       | Effect                                              |
//! |--------|-------------------|-----------|-----------------|--------------|-----------------------------------------------------|
//! | `0x00` | `CONFIGURE`       | Write     | `ConfigureAbi`  | `VersionAbi` | Releases the line, then requests it as input/output. |
//! | `0x01` | `RELEASE`         | Write     | `VersionAbi`    | `VersionAbi` | Releases the line, returning it to high impedance.  |
//! | `0x02` | `GET_CAPABILITIES`| Read      | `VersionAbi`    | `CapabilitiesAbi` | Reports what the line supports.                  |
//! | `0x03` | `GET_LEVEL`       | Read      | `VersionAbi`    | `LevelAbi`        | Returns the level without waiting (`gpio-events`). |
//!
//! Every struct starts with a `version` field equal to [`ABI_VERSION`] and its
//! reserved fields must be zero; otherwise the command fails with
//! `InvalidArgument`. Field values outside their documented range are
//! `InvalidArgument`. A controller refusal to take the line (unsupported
//! option, line already in use) is reported as `InputOutput`.

use embedded_hal::digital::InputPin;
use file_system::{ControlCommand, ControlCommandIdentifier};
use io_error::{Kind, Result};
use peripherals::gpio::{
    DriveMode, GpioController, InputConfig, LineCapabilities, LineId, OutputConfig, PinState, Pull,
};
use shared::AnyByLayout;

#[cfg(feature = "gpio-events")]
use core::task::{Context, Poll};
#[cfg(feature = "gpio-events")]
use device::gpio::{GET_LEVEL, LevelAbi};
#[cfg(feature = "gpio-events")]
use file_system::ReadyEvents;

#[cfg(feature = "gpio-events")]
mod events;

use crate::PeripheralHandle;

use device::gpio::{
    ABI_VERSION, CONFIGURE, CapabilitiesAbi, ConfigureAbi, GET_CAPABILITIES, RELEASE, VersionAbi,
};

/// Bounds of the input handle of a line node. With the `gpio-events` feature the
/// handle must also detect edges.
#[cfg(not(feature = "gpio-events"))]
pub trait LineInput: InputPin + Send {}

#[cfg(not(feature = "gpio-events"))]
impl<T: InputPin + Send> LineInput for T {}

/// Bounds of the input handle of a line node. With the `gpio-events` feature the
/// handle must also detect edges.
#[cfg(feature = "gpio-events")]
pub trait LineInput: InputPin + Send + peripherals::gpio::EdgeInput {}

#[cfg(feature = "gpio-events")]
impl<T: peripherals::gpio::EdgeInput + Send> LineInput for T {}

/// Owned line handle. Dropping a configured handle releases the line through
/// the controller's own handle drop.
enum Pin<C: GpioController + 'static> {
    Input(C::Input<'static>),
    Output(C::Output<'static>),
}

/// Adapts one GPIO line to [`PeripheralHandle`]. The line starts unconfigured.
pub struct GpioHandle<C: GpioController + 'static> {
    controller: &'static C,
    line: LineId,
    pin: Option<Pin<C>>,
    /// Edge detection of the configured input line.
    #[cfg(feature = "gpio-events")]
    watch: Option<events::Watch>,
}

impl<C: GpioController + Sync + 'static> GpioHandle<C> {
    pub const fn new(controller: &'static C, line: LineId) -> Self {
        Self {
            controller,
            line,
            pin: None,
            #[cfg(feature = "gpio-events")]
            watch: None,
        }
    }

    /// Returns the line to high impedance.
    fn release(&mut self) {
        self.pin = None;
        #[cfg(feature = "gpio-events")]
        if self.watch.is_some() {
            // Wake a waiting read and `poll` to check the line again. Notify
            // before the drop, which removes the registration of the read.
            file_system::readiness::notify_readiness();
            self.watch = None;
        }
    }

    fn level(&mut self) -> Result<bool>
    where
        C::Input<'static>: LineInput,
    {
        use embedded_hal::digital::StatefulOutputPin;

        match self.pin.as_mut().ok_or(Kind::DeviceUnavailable)? {
            Pin::Input(pin) => pin.is_high().map_err(|_| Kind::InputOutput),
            Pin::Output(pin) => pin.is_set_high().map_err(|_| Kind::InputOutput),
        }
    }

    fn configure(&mut self, request: &ConfigureAbi) -> Result<()>
    where
        C::Input<'static>: LineInput,
    {
        // A system without edge events rejects `edge`.
        check_abi(
            request.version,
            request.reserved == 0 && (cfg!(feature = "gpio-events") || request.edge == 0),
        )?;
        #[cfg(feature = "gpio-events")]
        let edges = events::edges(request.edge, request.direction)?;

        let pull = match request.pull {
            0 => Pull::Disabled,
            1 => Pull::Up,
            2 => Pull::Down,
            _ => return Err(Kind::InvalidArgument),
        };

        // Release the current line before requesting it again, or the
        // controller would refuse the new request as already in use.
        self.release();

        self.pin = Some(match request.direction {
            0 => {
                #[cfg_attr(not(feature = "gpio-events"), allow(unused_mut))]
                let mut pin = self
                    .controller
                    .request_input(self.line, InputConfig::new(pull))
                    .map_err(|_| Kind::InputOutput)?;
                #[cfg(feature = "gpio-events")]
                if let Some(edges) = edges {
                    use peripherals::gpio::EdgeInput;

                    pin.listen(edges).map_err(|_| Kind::InputOutput)?;
                    self.watch = Some(events::Watch::new());
                }
                Pin::Input(pin)
            }
            1 => {
                let drive_mode = match request.drive_mode {
                    0 => DriveMode::PushPull,
                    1 => DriveMode::OpenDrain,
                    _ => return Err(Kind::InvalidArgument),
                };
                let initial_state = match request.initial_level {
                    0 => PinState::Low,
                    1 => PinState::High,
                    _ => return Err(Kind::InvalidArgument),
                };

                Pin::Output(
                    self.controller
                        .request_output(
                            self.line,
                            OutputConfig::new(pull, drive_mode, initial_state),
                        )
                        .map_err(|_| Kind::InputOutput)?,
                )
            }
            _ => return Err(Kind::InvalidArgument),
        });

        Ok(())
    }

    fn capabilities(&self) -> Result<CapabilitiesAbi> {
        let capabilities: LineCapabilities = self
            .controller
            .capabilities(self.line)
            .ok_or(Kind::NotFound)?;

        Ok(CapabilitiesAbi {
            version: ABI_VERSION,
            input: u8::from(capabilities.input),
            output: u8::from(capabilities.output),
            pull_up: u8::from(capabilities.pull_up),
            pull_down: u8::from(capabilities.pull_down),
            open_drain: u8::from(capabilities.open_drain),
            edge: u8::from(cfg!(feature = "gpio-events") && capabilities.input),
        })
    }
}

impl<C> PeripheralHandle for GpioHandle<C>
where
    C: GpioController + Sync + 'static,
    C::Input<'static>: LineInput,
    C::Output<'static>: Send,
{
    const HAS_SESSION_END: bool = true;
    #[cfg(feature = "gpio-events")]
    const HAS_READINESS: bool = true;

    fn end_session(&mut self) {
        self.release();
    }

    fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        let first = buffer.first_mut().ok_or(Kind::InvalidArgument)?;

        #[cfg(feature = "gpio-events")]
        if self.watch.is_some() {
            *first = u8::from(self.take_edge()?.is_high());
            return Ok(1);
        }

        *first = u8::from(self.level()?);

        Ok(1)
    }

    #[cfg(feature = "gpio-events")]
    fn poll_read(&mut self, context: &mut Context<'_>, buffer: &mut [u8]) -> Poll<Result<usize>> {
        // Register before the probe, so that no edge is lost between them.
        if let Some(watch) = &self.watch
            && let Err(error) = watch.register(context.waker())
        {
            return Poll::Ready(Err(error));
        }
        match self.read(buffer) {
            Err(Kind::WouldBlock) if self.watch.is_some() => Poll::Pending,
            result => Poll::Ready(result),
        }
    }

    #[cfg(feature = "gpio-events")]
    fn readiness(&mut self, interests: ReadyEvents) -> ReadyEvents {
        // Only a line with edge detection can make a read wait.
        if self.watch.is_none() {
            return interests;
        }
        match self.detect() {
            Ok(true) => interests & ReadyEvents::READ,
            Ok(false) => ReadyEvents::empty(),
            Err(_) => ReadyEvents::ERROR,
        }
    }

    fn write(&mut self, buffer: &[u8]) -> Result<usize> {
        use embedded_hal::digital::OutputPin;

        let level = match buffer.first().ok_or(Kind::InvalidArgument)? {
            0 => false,
            1 => true,
            _ => return Err(Kind::InvalidArgument),
        };

        match self.pin.as_mut().ok_or(Kind::DeviceUnavailable)? {
            Pin::Output(pin) => {
                let result = if level { pin.set_high() } else { pin.set_low() };
                result.map_err(|_| Kind::InputOutput)?;
                Ok(1)
            }
            Pin::Input(_) => Err(Kind::Unsupported),
        }
    }

    fn control(
        &mut self,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Result<()> {
        if command == CONFIGURE::IDENTIFIER {
            self.configure(CONFIGURE::cast_input(input)?)?;
            *CONFIGURE::cast_output(output)? = version_abi();
        } else if command == RELEASE::IDENTIFIER {
            check_version(RELEASE::cast_input(input)?)?;
            self.release();
            *RELEASE::cast_output(output)? = version_abi();
        } else if command == GET_CAPABILITIES::IDENTIFIER {
            check_version(GET_CAPABILITIES::cast_input(input)?)?;
            *GET_CAPABILITIES::cast_output(output)? = self.capabilities()?;
        } else {
            #[cfg(feature = "gpio-events")]
            if command == GET_LEVEL::IDENTIFIER {
                check_version(GET_LEVEL::cast_input(input)?)?;
                *GET_LEVEL::cast_output(output)? = LevelAbi {
                    version: ABI_VERSION,
                    level: u8::from(self.level()?),
                    reserved: 0,
                };
                return Ok(());
            }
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

/// Mounts `controller` line `line` at `/devices/gpio/<name>`, creating
/// `/devices` and `/devices/gpio` when they do not exist. `name` must be a single
/// path component such as `pin4`.
#[cfg(feature = "vfs")]
pub async fn mount_gpio<C>(
    virtual_file_system: &virtual_file_system::VirtualFileSystem,
    task: task::TaskIdentifier,
    name: &str,
    controller: &'static C,
    line: LineId,
) -> io_error::Result<()>
where
    C: GpioController + Sync + 'static,
    C::Input<'static>: LineInput,
    C::Output<'static>: Send,
{
    use file_system::Path;

    let path = crate::mount::device_path(Path::GPIO_DEVICES, name)?;
    let handle = GpioHandle::new(controller, line);

    crate::mount::prepare_device_directory(virtual_file_system, task, Path::GPIO_DEVICES).await?;

    crate::mount_peripheral(virtual_file_system, task, path, handle).await
}
