//! PWM device nodes under `/devices/pwm/<name>`.
//!
//! [`PwmHandle`] holds one opened channel of a `peripherals::pwm::PwmController`
//! and adapts it to [`PeripheralHandle`]. Plain `File` access carries the duty
//! cycle as a little-endian `u16` (2 bytes per write, 2 bytes per read); each
//! write applies the duty immediately. The period and percentage-style duty are
//! set through the control commands below, which are the only PWM-specific ABI.
//!
//! # Control commands (kind `b'p'`)
//!
//! | Number | Command            | Direction | Input              | Output        | Effect                                        |
//! |--------|--------------------|-----------|--------------------|---------------|-----------------------------------------------|
//! | `0x00` | `GET_INFO`         | Read      | `PwmVersionAbi`    | `PwmInfoAbi`  | Returns channel count, max duty and period.   |
//! | `0x01` | `SET_FREQUENCY`    | Write     | `PwmFrequencyAbi`  | `PwmInfoAbi`  | Sets the channel period in hertz.             |
//! | `0x02` | `SET_DUTY_PERMILLE`| Write     | `PwmDutyPermilleAbi`| `PwmInfoAbi` | Sets duty as 0..=1000 per mille of max duty.  |
//! | `0x03` | `GET_CAPABILITIES` | Read | `PwmVersionAbi` | `PwmCapabilitiesAbi` | Reports controls and timer sharing. |
//! | `0x04` | `SET_ENABLED` | Write | `PwmSwitchAbi` | `PwmVersionAbi` | Enables the output. Write only. |
//! | `0x05` | `SET_INVERTED` | Write | `PwmSwitchAbi` | `PwmVersionAbi` | Inverts polarity. Write only. |
//! | `0x06` | `APPLY` | Write | `PwmUpdateAbi` | `PwmInfoAbi` | Latches frequency and duty together. |
//!
//! Every struct starts with a `version` field equal to [`ABI_VERSION`] and
//! carries zeroed `reserved` fields. A wrong version, a non-zero reserved field
//! or an out-of-range value is `InvalidArgument`. A frequency the controller
//! cannot express, or a fixed-period controller, is `Unsupported`.

use embedded_hal::pwm::SetDutyCycle;
use file_system::{ControlCommand, ControlCommandIdentifier};
use io_error::{Kind, Result};
use peripherals::pwm::{ChannelId, Error as PwmError, PwmController};
use shared::AnyByLayout;

use crate::PeripheralHandle;

use device::pwm::{
    self, ABI_VERSION, APPLY, GET_CAPABILITIES, GET_INFO, PERMILLE_FULL_SCALE, PwmInfoAbi,
    PwmVersionAbi, SET_DUTY_PERMILLE, SET_ENABLED, SET_FREQUENCY, SET_INVERTED,
};

/// One opened PWM channel adapted to [`PeripheralHandle`].
///
/// The channel stays reserved for the life of the handle. `duty` records the
/// last value written through this handle, which is what plain reads return;
/// it starts at zero and the hardware is not touched when the handle is created.
pub struct PwmHandle<'a, C: PwmController> {
    controller: &'a C,
    id: ChannelId,
    channel: C::Channel<'a>,
    duty: u16,
    inverted: bool,
    disabled: bool,
}

impl<'a, C: PwmController> PwmHandle<'a, C> {
    /// Opens `id` on `controller`. Fails with `ResourceBusy` if the channel is
    /// already held and with `InvalidArgument` if it does not exist.
    pub fn new(controller: &'a C, id: ChannelId) -> Result<Self> {
        let channel = controller.open(id).map_err(map_error)?;
        Ok(Self {
            controller,
            id,
            channel,
            duty: 0,
            inverted: false,
            disabled: false,
        })
    }

    /// Validates `duty` against this channel's maximum and applies it.
    fn set_duty(&mut self, duty: u16) -> Result<()> {
        if duty > self.channel.max_duty_cycle() {
            return Err(Kind::InvalidArgument);
        }
        self.channel.set_duty_cycle(duty).map_err(map_error)?;
        self.duty = duty;
        Ok(())
    }

    fn info(&self) -> Result<PwmInfoAbi> {
        Ok(PwmInfoAbi {
            version: ABI_VERSION,
            channel_count: u16::from(self.controller.capabilities().channel_count),
            max_duty_cycle: self.channel.max_duty_cycle(),
            reserved: 0,
            frequency_hz: self.controller.frequency_hz(self.id).map_err(map_error)?,
        })
    }
}

impl<'a, C> PeripheralHandle for PwmHandle<'a, C>
where
    C: PwmController + Sync,
    C::Channel<'a>: Send,
{
    const HAS_SESSION_END: bool = true;

    fn end_session(&mut self) {
        // Retry failed cleanup before granting another opening.
        let _ = self.start_session();
    }

    /// Restores normal polarity without a change of the output level pattern.
    /// A disabled output keeps its enable state and its polarity, because the
    /// inactive level follows the polarity (decision record 0384).
    fn start_session(&mut self) -> Result<()> {
        if self.inverted && !self.disabled {
            // The complement drives the same levels with normal polarity.
            let duty = self.channel.max_duty_cycle().saturating_sub(self.duty);
            self.channel.set_duty_cycle(duty).map_err(map_error)?;
            if let Err(error) = self.controller.set_inverted(self.id, false) {
                // Best effort: the next opening tries the restore again.
                let _ = self.channel.set_duty_cycle(self.duty);
                return Err(map_error(error));
            }
            self.duty = duty;
            self.inverted = false;
        }
        Ok(())
    }

    /// Copies the last duty written through this handle as little-endian `u16`.
    /// The buffer must hold at least two bytes.
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        let bytes = buffer.get_mut(..2).ok_or(Kind::InvalidArgument)?;
        bytes.copy_from_slice(&self.duty.to_le_bytes());
        Ok(2)
    }

    /// Applies one little-endian `u16` duty. Partial writes are refused: the
    /// buffer must be exactly two bytes, so the returned count is always two.
    fn write(&mut self, buffer: &[u8]) -> Result<usize> {
        let bytes: [u8; 2] = buffer.try_into().map_err(|_| Kind::InvalidArgument)?;
        self.set_duty(u16::from_le_bytes(bytes))?;
        Ok(2)
    }

    fn control(
        &mut self,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Result<()> {
        if command == GET_INFO::IDENTIFIER {
            let request = GET_INFO::cast_input(input)?;
            check_header(request.version, request.reserved)?;
            *GET_INFO::cast_output(output)? = self.info()?;
        } else if command == GET_CAPABILITIES::IDENTIFIER {
            let request = GET_CAPABILITIES::cast_input(input)?;
            check_header(request.version, request.reserved)?;
            let limits = self.controller.capabilities();
            let controls = self.controller.channel_capabilities(self.id);
            let mut flags = 0;
            for (supported, flag) in [
                (controls.enable, pwm::ENABLE),
                (controls.polarity, pwm::POLARITY),
                (controls.atomic_update, pwm::ATOMIC_UPDATE),
                (controls.shared_timer.is_some(), pwm::SHARED_TIMER),
            ] {
                if supported {
                    flags |= flag;
                }
            }
            *GET_CAPABILITIES::cast_output(output)? = pwm::PwmCapabilitiesAbi {
                version: ABI_VERSION,
                flags,
                timer: controls.shared_timer.unwrap_or(0),
                minimum_frequency_hz: limits.min_frequency_hz,
                maximum_frequency_hz: limits.max_frequency_hz,
            };
        } else if command == SET_ENABLED::IDENTIFIER || command == SET_INVERTED::IDENTIFIER {
            let (request, response) = if command == SET_ENABLED::IDENTIFIER {
                (
                    SET_ENABLED::cast_input(input)?,
                    SET_ENABLED::cast_output(output)?,
                )
            } else {
                (
                    SET_INVERTED::cast_input(input)?,
                    SET_INVERTED::cast_output(output)?,
                )
            };
            check_header(request.version, request.reserved.into())?;
            if request.value > 1 {
                return Err(Kind::InvalidArgument);
            }
            if command == SET_ENABLED::IDENTIFIER {
                self.controller
                    .set_enabled(self.id, request.value == 1)
                    .map_err(map_error)?;
                self.disabled = request.value == 0;
            } else {
                self.controller
                    .set_inverted(self.id, request.value == 1)
                    .map_err(map_error)?;
                self.inverted = request.value == 1;
            }
            *response = PwmVersionAbi {
                version: ABI_VERSION,
                reserved: 0,
            };
        } else if command == APPLY::IDENTIFIER {
            let request = APPLY::cast_input(input)?;
            let response = APPLY::cast_output(output)?;
            if request.version != ABI_VERSION || request.frequency_hz == 0 {
                return Err(Kind::InvalidArgument);
            }
            self.controller
                .apply(self.id, request.frequency_hz, request.duty)
                .map_err(map_error)?;
            self.duty = request.duty;
            *response = self.info()?;
        } else if command == SET_FREQUENCY::IDENTIFIER {
            let request = SET_FREQUENCY::cast_input(input)?;
            check_header(request.version, request.reserved)?;
            self.controller
                .set_frequency(self.id, request.frequency_hz)
                .map_err(map_error)?;
            *SET_FREQUENCY::cast_output(output)? = self.info()?;
        } else if command == SET_DUTY_PERMILLE::IDENTIFIER {
            let request = SET_DUTY_PERMILLE::cast_input(input)?;
            if request.version != ABI_VERSION || request.permille > PERMILLE_FULL_SCALE {
                return Err(Kind::InvalidArgument);
            }
            let max = self.channel.max_duty_cycle();
            let duty =
                u32::from(request.permille) * u32::from(max) / u32::from(PERMILLE_FULL_SCALE);
            // The quotient is at most `max`, which is a `u16`.
            self.set_duty(duty as u16)?;
            *SET_DUTY_PERMILLE::cast_output(output)? = self.info()?;
        } else {
            return Err(Kind::Unsupported);
        }
        Ok(())
    }
}

fn check_header(version: u16, reserved: u16) -> Result<()> {
    if version == ABI_VERSION && reserved == 0 {
        Ok(())
    } else {
        Err(Kind::InvalidArgument)
    }
}

/// Maps a PWM error to the file system error seen by applications.
fn map_error(error: PwmError) -> Kind {
    match error {
        PwmError::InvalidChannel | PwmError::InvalidFrequency | PwmError::InvalidDuty => {
            Kind::InvalidArgument
        }
        PwmError::Busy => Kind::ResourceBusy,
        PwmError::Unsupported => Kind::Unsupported,
        PwmError::Other => Kind::InputOutput,
    }
}

/// Mounts `controller` channel `channel` at `/devices/pwm/<name>`, creating
/// `/devices` and `/devices/pwm` when they do not exist. `name` must be a single
/// path component such as `pwm0`. The channel is opened here, so a busy or
/// missing channel fails the mount.
#[cfg(feature = "vfs")]
pub async fn mount_pwm<C>(
    virtual_file_system: &virtual_file_system::VirtualFileSystem,
    task: task::TaskIdentifier,
    name: &str,
    controller: &'static C,
    channel: ChannelId,
) -> io_error::Result<()>
where
    C: PwmController + Sync + 'static,
    C::Channel<'static>: Send,
{
    use file_system::Path;

    let path = crate::mount::device_path(Path::PWM_DEVICES, name)?;
    let handle = PwmHandle::new(controller, channel)?;

    crate::mount::prepare_device_directory(virtual_file_system, task, Path::PWM_DEVICES).await?;

    crate::mount_peripheral(virtual_file_system, task, path, handle).await
}
