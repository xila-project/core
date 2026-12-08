//! Watchdog device node (`/devices/watchdog`).
//!
//! [`WatchdogHandle`] reports [`task::watchdog::status`] through the
//! `device::watchdog` contract. The node owns no controller: the supervisor
//! task owns the hardware, and the node cannot feed, stop or reconfigure it.
//! Plain reads and writes are unsupported. Mounting the node is optional:
//! supervision runs without it.

use file_system::{ControlCommand, ControlCommandIdentifier};
use io_error::{Kind, Result};
use shared::AnyByLayout;
use task::watchdog::Status;

use crate::PeripheralHandle;

use device::watchdog::{ABI_VERSION, CAN_STOP, GET_STATUS, RUNNING, STARVED, WatchdogStatusAbi};

/// Read-only status node of the supervised watchdog.
#[derive(Default)]
pub struct WatchdogHandle;

impl WatchdogHandle {
    pub const fn new() -> Self {
        Self
    }
}

/// Encodes a supervisor status as the contract payload.
fn payload(status: Status) -> WatchdogStatusAbi {
    let mut flags = 0;
    if status.timeout.is_some() {
        flags |= RUNNING;
    }
    if status.can_stop {
        flags |= CAN_STOP;
    }
    if status.starved {
        flags |= STARVED;
    }
    WatchdogStatusAbi {
        version: ABI_VERSION,
        flags,
        timeout_milliseconds: status.timeout.map_or(0, |timeout| {
            u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX)
        }),
        feeds: status.feeds,
        executors: u32::try_from(status.executors).unwrap_or(u32::MAX),
    }
}

impl PeripheralHandle for WatchdogHandle {
    fn read(&mut self, _buffer: &mut [u8]) -> Result<usize> {
        Err(Kind::Unsupported)
    }

    fn write(&mut self, _buffer: &[u8]) -> Result<usize> {
        Err(Kind::Unsupported)
    }

    fn control(
        &mut self,
        command: ControlCommandIdentifier,
        _input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Result<()> {
        if command == GET_STATUS::IDENTIFIER {
            *GET_STATUS::cast_output(output)? = payload(task::watchdog::status());
            Ok(())
        } else {
            Err(Kind::Unsupported)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::time::Duration;

    #[test]
    fn status_reaches_the_payload() {
        let status = Status {
            timeout: Some(Duration::from_millis(8_000)),
            can_stop: true,
            starved: true,
            feeds: 7,
            executors: 2,
        };
        assert_eq!(
            payload(status),
            WatchdogStatusAbi {
                version: ABI_VERSION,
                flags: RUNNING | CAN_STOP | STARVED,
                timeout_milliseconds: 8_000,
                feeds: 7,
                executors: 2,
            }
        );
        let stopped = Status {
            timeout: None,
            can_stop: false,
            starved: false,
            feeds: 0,
            executors: 0,
        };
        assert_eq!(payload(stopped).flags, 0);
        assert_eq!(payload(stopped).timeout_milliseconds, 0);
    }

    #[test]
    fn the_node_is_read_only() {
        let mut handle = WatchdogHandle::new();
        let mut output = WatchdogStatusAbi::default();
        handle
            .control(
                GET_STATUS::IDENTIFIER,
                AnyByLayout::from(&()),
                AnyByLayout::from_mutable(&mut output),
            )
            .unwrap();
        assert_eq!(output.version, ABI_VERSION);
        assert_eq!(handle.write(b"feed"), Err(Kind::Unsupported));
        assert_eq!(handle.read(&mut [0; 4]), Err(Kind::Unsupported));
    }
}
