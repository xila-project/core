//! Read-only USB device controller status node.

use device::usb_device::{ABI_VERSION, CONFIGURED, ENABLED, GET_STATUS, SUSPENDED, StatusAbi};
use file_system::{ControlCommand, ControlCommandIdentifier};
use io_error::{Kind, Result};
use peripherals::usb_device::BusState;
use shared::AnyByLayout;

use crate::PeripheralHandle;

/// Adapts the state of a running USB device to the VFS status command.
pub struct UsbDeviceHandle<'device>(&'device BusState);

impl<'device> UsbDeviceHandle<'device> {
    pub const fn new(state: &'device BusState) -> Self {
        Self(state)
    }
}

impl PeripheralHandle for UsbDeviceHandle<'_> {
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
        if command != GET_STATUS::IDENTIFIER {
            return Err(Kind::Unsupported);
        }

        let status = self.0.status();
        let mut flags = 0;
        if status.enabled {
            flags |= ENABLED;
        }
        if status.configured {
            flags |= CONFIGURED;
        }
        if status.suspended {
            flags |= SUSPENDED;
        }
        *GET_STATUS::cast_output(output)? = StatusAbi {
            version: ABI_VERSION,
            flags,
        };
        Ok(())
    }
}

#[cfg(feature = "vfs")]
impl crate::DeviceClass for UsbDeviceHandle<'static> {
    const DIRECTORY: &'static file_system::Path = device::usb_device::DIRECTORY;
}

#[cfg(test)]
mod tests {
    use peripherals::usb_device::Handler;

    use super::{
        ABI_VERSION, BusState, CONFIGURED, ENABLED, GET_STATUS, SUSPENDED, StatusAbi,
        UsbDeviceHandle,
    };
    use crate::PeripheralHandle;
    use file_system::ControlCommand;
    use io_error::Kind;
    use shared::AnyByLayout;

    fn flags(handle: &mut UsbDeviceHandle<'_>) -> u16 {
        let mut status = StatusAbi::default();
        handle
            .control(
                GET_STATUS::IDENTIFIER,
                AnyByLayout::from(&()),
                AnyByLayout::from_mutable(&mut status),
            )
            .unwrap();
        assert_eq!(status.version, ABI_VERSION);
        status.flags
    }

    #[test]
    fn bus_events_reach_the_read_only_status_node() {
        let state = BusState::new();
        let mut bus = state.handler();
        let mut node = UsbDeviceHandle::new(&state);

        assert_eq!(flags(&mut node), 0);
        bus.enabled(true);
        assert_eq!(flags(&mut node), ENABLED);
        bus.configured(true);
        assert_eq!(flags(&mut node), ENABLED | CONFIGURED);
        bus.suspended(true);
        assert_eq!(flags(&mut node), ENABLED | CONFIGURED | SUSPENDED);
        bus.suspended(false);
        assert_eq!(flags(&mut node), ENABLED | CONFIGURED);
        bus.configured(false);
        assert_eq!(flags(&mut node), ENABLED);
        bus.configured(true);
        bus.suspended(true);
        bus.reset();
        assert_eq!(flags(&mut node), ENABLED);
        bus.configured(true);
        bus.suspended(true);
        bus.enabled(false);
        assert_eq!(flags(&mut node), 0);
        assert_eq!(node.read(&mut [0]), Err(Kind::Unsupported));
        assert_eq!(node.write(&[0]), Err(Kind::Unsupported));
    }
}
