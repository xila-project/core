use crate::{GET_KIND, InterfaceKind};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations,
};
use io_error::Kind;
use shared::AnyByLayout;
use smoltcp::phy::{Loopback, Medium};

pub struct LoopbackControllerDevice;

impl DirectBaseOperations for LoopbackControllerDevice {
    fn read(
        &self,
        _cx: &mut core::task::Context<'_>,
        _: &mut [u8],
        _: file_system::Size,
    ) -> core::task::Poll<io_error::Result<usize>> {
        file_system::ready(|| Err(Kind::Unsupported))
    }

    fn write(
        &self,
        _cx: &mut core::task::Context<'_>,
        _: &[u8],
        _: file_system::Size,
    ) -> core::task::Poll<io_error::Result<usize>> {
        file_system::ready(|| Err(Kind::Unsupported))
    }

    fn control(
        &self,
        _cx: &mut core::task::Context<'_>,
        command: ControlCommandIdentifier,
        _: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> core::task::Poll<io_error::Result<()>> {
        file_system::ready(|| match command {
            GET_KIND::IDENTIFIER => {
                let kind = GET_KIND::cast_output(output)?;
                // Not Ethernet: a loopback link has no DHCP server and no stored
                // configuration.
                *kind = InterfaceKind::Unknown as u8;
                Ok(())
            }
            _ => Err(Kind::Unsupported),
        })
    }
}

impl MountOperations for LoopbackControllerDevice {}

impl DirectCharacterDevice for LoopbackControllerDevice {}

pub fn create_loopback_device() -> (Loopback, LoopbackControllerDevice) {
    (Loopback::new(Medium::Ethernet), LoopbackControllerDevice)
}
