//! System power device node (`/devices/power`).
//!
//! [`PowerHandle`] adapts a `peripherals::power::PowerController` to
//! [`PeripheralHandle`]. Plain reads and writes are unsupported; the typed
//! commands of `device::power` are the whole interface. Mount the node so
//! that only privileged users can open it: the commands carry no caller
//! identity, so the VFS permission check at open time is the authorization.
//! The OS lifecycle opens this node as the last step of a shutdown.

use file_system::{ControlCommand, ControlCommandIdentifier};
use io_error::{Kind, Result};
use peripherals::power::{Error as PowerError, PowerController};
use shared::AnyByLayout;

use crate::PeripheralHandle;

use device::power::{GET_CAPABILITIES, POWER_OFF, RESTART, SLEEP};
#[cfg(feature = "power_management")]
use device::power::{
    GET_SLEEP_POLICY, GET_STATISTICS, GET_WAKE, SET_SLEEP_POLICY, SET_WAKE, Statistics, Wake,
};
#[cfg(feature = "power_management")]
use task::power::{self, Policy};

/// Adapts a power controller to [`PeripheralHandle`].
pub struct PowerHandle<C>(C);

impl<C: PowerController> PowerHandle<C> {
    pub const fn new(controller: C) -> Self {
        Self(controller)
    }
}

impl<C> PeripheralHandle for PowerHandle<C>
where
    C: PowerController + Send,
{
    fn read(&mut self, _buffer: &mut [u8]) -> Result<usize> {
        Err(Kind::Unsupported)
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
        match command {
            GET_CAPABILITIES::IDENTIFIER => {
                *GET_CAPABILITIES::cast_output(output)? = self.0.capabilities();
                Ok(())
            }
            POWER_OFF::IDENTIFIER => {
                let status = *POWER_OFF::cast_input(input)?;
                self.0.power_off(status).map_err(map_error)
            }
            RESTART::IDENTIFIER => {
                let status = *RESTART::cast_input(input)?;
                self.0.restart(status).map_err(map_error)
            }
            SLEEP::IDENTIFIER => self.0.sleep().map_err(map_error),
            #[cfg(feature = "power_management")]
            GET_SLEEP_POLICY::IDENTIFIER => {
                *GET_SLEEP_POLICY::cast_output(output)? = power::policy() as u8;
                Ok(())
            }
            #[cfg(feature = "power_management")]
            SET_SLEEP_POLICY::IDENTIFIER => {
                let policy = match *SET_SLEEP_POLICY::cast_input(input)? {
                    0 => Policy::Disabled,
                    1 => Policy::LightSleep,
                    _ => return Err(Kind::InvalidArgument),
                };
                power::set_policy(policy);
                Ok(())
            }
            #[cfg(feature = "power_management")]
            GET_STATISTICS::IDENTIFIER => {
                let statistics = power::statistics();
                *GET_STATISTICS::cast_output(output)? = Statistics::new(
                    statistics.light_sleeps,
                    statistics.light_sleep_milliseconds,
                    statistics.held_lock_classes,
                    statistics.last_wake_reason,
                );
                Ok(())
            }
            #[cfg(feature = "power_management")]
            GET_WAKE::IDENTIFIER => {
                let output = GET_WAKE::cast_output(output)?;
                let (timer_seconds, sources) = self.0.wake().map_err(map_error)?;
                *output = Wake {
                    timer_seconds,
                    sources,
                    reserved: [0; 3],
                };
                Ok(())
            }
            #[cfg(feature = "power_management")]
            SET_WAKE::IDENTIFIER => {
                let wake = SET_WAKE::cast_input(input)?;
                self.0
                    .set_wake(wake.timer_seconds, wake.sources)
                    .map_err(map_error)
            }
            _ => Err(Kind::Unsupported),
        }
    }
}

/// Maps a power controller error to the file system error seen by callers.
fn map_error(error: PowerError) -> Kind {
    match error {
        PowerError::Unsupported => Kind::Unsupported,
        PowerError::Other => Kind::InputOutput,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use device::power::{
        Capabilities, GET_SLEEP_POLICY, GET_STATISTICS, GET_WAKE, SET_SLEEP_POLICY, SET_WAKE,
        Statistics, Wake,
    };

    /// Restart-only controller recording the last request.
    #[derive(Default)]
    struct ResetOnly {
        restarted: Option<u8>,
    }

    impl PowerController for ResetOnly {
        fn capabilities(&self) -> u8 {
            Capabilities::RESTART.0
        }

        fn restart(&mut self, status: u8) -> core::result::Result<(), PowerError> {
            self.restarted = Some(status);
            Ok(())
        }
    }

    #[derive(Default)]
    struct WakeController {
        wake: (u32, u8),
    }

    impl PowerController for WakeController {
        fn capabilities(&self) -> u8 {
            Capabilities::LIGHT_SLEEP
                .union(Capabilities::WAKE_TIMER)
                .union(Capabilities::WAKE_PIN)
                .0
        }

        // Only the power management tests read the wake configuration.
        #[cfg(feature = "power_management")]
        fn set_wake(
            &mut self,
            timer_seconds: u32,
            sources: u8,
        ) -> core::result::Result<(), PowerError> {
            self.wake = (timer_seconds, sources);
            Ok(())
        }

        #[cfg(feature = "power_management")]
        fn wake(&self) -> core::result::Result<(u32, u8), PowerError> {
            Ok(self.wake)
        }
    }

    fn control<C: ControlCommand>(
        handle: &mut impl PeripheralHandle,
        input: &C::Input,
        output: &mut C::Output,
    ) -> Result<()> {
        handle.control(
            C::IDENTIFIER,
            AnyByLayout::from(input),
            AnyByLayout::from_mutable(output),
        )
    }

    #[test]
    fn typed_commands_reach_the_controller_and_unsupported_actions_fail() {
        let mut handle = PowerHandle::new(ResetOnly::default());
        let mut capabilities = 0;
        control::<GET_CAPABILITIES>(&mut handle, &(), &mut capabilities).unwrap();
        assert_eq!(capabilities, Capabilities::RESTART.0);

        assert_eq!(
            control::<POWER_OFF>(&mut handle, &0, &mut ()),
            Err(Kind::Unsupported)
        );
        assert_eq!(
            control::<SLEEP>(&mut handle, &(), &mut ()),
            Err(Kind::Unsupported)
        );
        control::<RESTART>(&mut handle, &7, &mut ()).unwrap();
        assert_eq!(handle.0.restarted, Some(7));
    }

    #[test]
    fn raw_bytes_cannot_trigger_an_action() {
        let mut handle = PowerHandle::new(ResetOnly::default());
        assert_eq!(handle.write(b"reboot"), Err(Kind::Unsupported));
        assert_eq!(handle.0.restarted, None);
    }

    #[test]
    fn capabilities_are_preserved() {
        let mut handle = PowerHandle::new(WakeController::default());
        let mut capabilities = 0;
        control::<GET_CAPABILITIES>(&mut handle, &(), &mut capabilities).unwrap();
        assert_eq!(capabilities, handle.0.capabilities());
    }

    #[cfg(feature = "power_management")]
    #[test]
    fn sleep_policy_reads_and_sets_the_task_policy() {
        let mut handle = PowerHandle::new(ResetOnly::default());
        control::<SET_SLEEP_POLICY>(&mut handle, &1, &mut ()).unwrap();
        assert_eq!(power::policy(), Policy::LightSleep);

        let mut policy = 0;
        control::<GET_SLEEP_POLICY>(&mut handle, &(), &mut policy).unwrap();
        assert_eq!(policy, 1);
        assert_eq!(
            control::<SET_SLEEP_POLICY>(&mut handle, &2, &mut ()),
            Err(Kind::InvalidArgument)
        );
        assert_eq!(power::policy(), Policy::LightSleep);

        control::<SET_SLEEP_POLICY>(&mut handle, &0, &mut ()).unwrap();
        assert_eq!(power::policy(), Policy::Disabled);
        control::<GET_SLEEP_POLICY>(&mut handle, &(), &mut policy).unwrap();
        assert_eq!(policy, 0);
    }

    #[cfg(feature = "power_management")]
    #[test]
    fn statistics_encode_task_counters_and_diagnostics() {
        let mut handle = PowerHandle::new(ResetOnly::default());
        let before = power::statistics();
        let _lock = power::SleepLock::acquire(power::LockClass::Peripheral);
        power::record_light_sleep(12_000, power::WakeReason::Pin);

        let mut statistics = Statistics {
            reserved: [u8::MAX; 2],
            ..Statistics::default()
        };
        control::<GET_STATISTICS>(&mut handle, &(), &mut statistics).unwrap();
        assert_eq!(
            statistics,
            Statistics {
                light_sleeps: before.light_sleeps + 1,
                light_sleep_milliseconds: before.light_sleep_milliseconds + 12,
                held_lock_classes: 1 << power::LockClass::Peripheral as u8,
                last_wake_reason: power::WakeReason::Pin as u8,
                reserved: [0; 2],
            }
        );
    }

    #[cfg(feature = "power_management")]
    #[test]
    fn wake_commands_forward_the_configuration() {
        let mut handle = PowerHandle::new(WakeController::default());
        let wake = Wake {
            timer_seconds: 30,
            sources: Wake::TIMER | Wake::PIN,
            reserved: [0; 3],
        };
        control::<SET_WAKE>(&mut handle, &wake, &mut ()).unwrap();
        assert_eq!(handle.0.wake, (30, Wake::TIMER | Wake::PIN));

        let mut selected = Wake {
            reserved: [u8::MAX; 3],
            ..Wake::default()
        };
        control::<GET_WAKE>(&mut handle, &(), &mut selected).unwrap();
        assert_eq!(selected, wake);
    }

    #[cfg(feature = "power_management")]
    #[test]
    fn wake_commands_propagate_unsupported_actions() {
        let mut handle = PowerHandle::new(ResetOnly::default());
        assert_eq!(
            control::<GET_WAKE>(&mut handle, &(), &mut Wake::default()),
            Err(Kind::Unsupported)
        );
        assert_eq!(
            control::<SET_WAKE>(&mut handle, &Wake::default(), &mut ()),
            Err(Kind::Unsupported)
        );
    }

    #[cfg(not(feature = "power_management"))]
    #[test]
    fn sleep_management_commands_are_unsupported() {
        let mut handle = PowerHandle::new(WakeController::default());
        let wake = Wake {
            timer_seconds: 30,
            sources: Wake::TIMER,
            reserved: [0; 3],
        };
        for result in [
            control::<GET_SLEEP_POLICY>(&mut handle, &(), &mut 0),
            control::<SET_SLEEP_POLICY>(&mut handle, &1, &mut ()),
            control::<GET_STATISTICS>(&mut handle, &(), &mut Statistics::default()),
            control::<GET_WAKE>(&mut handle, &(), &mut Wake::default()),
            control::<SET_WAKE>(&mut handle, &wake, &mut ()),
        ] {
            assert_eq!(result, Err(Kind::Unsupported));
        }
        assert_eq!(handle.0.wake, (0, 0));
    }
}
