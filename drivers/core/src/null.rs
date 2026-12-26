use file_system::{CharacterDevice, DirectBaseOperations, MountOperations, Size};

pub struct NullDevice;

impl DirectBaseOperations for NullDevice {
    fn read(
        &self,
        _cx: &mut core::task::Context<'_>,
        _: &mut [u8],
        _: Size,
    ) -> core::task::Poll<io_error::Result<usize>> {
        file_system::ready(|| Ok(0))
    }

    fn write(
        &self,
        _cx: &mut core::task::Context<'_>,
        buffer: &[u8],
        _: Size,
    ) -> core::task::Poll<io_error::Result<usize>> {
        file_system::ready(|| Ok(buffer.len() as _))
    }
}

impl MountOperations for NullDevice {}

impl CharacterDevice for NullDevice {
    fn readiness(
        &self,
        _: &file_system::Context,
        interests: file_system::ReadyEvents,
    ) -> io_error::Result<Option<file_system::ReadyEvents>> {
        Ok(Some(interests))
    }
}
