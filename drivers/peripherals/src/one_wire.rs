//! 1-Wire device nodes under `/devices/one_wire/<name>`.
//!
//! The handle owns the bus. Each opening has exclusive access. Select a
//! device before transferring raw bytes. Each read or write transfers up to
//! [`MAX_TRANSFER_BYTES`] bytes. A bus error ends the selection. If an error
//! occurs after one or more bytes, the transfer returns the completed count.

use device::one_wire::{
    ABI_VERSION, MAX_SEARCH_RESULTS, MAX_TRANSFER_BYTES, RESET, ResetAbi, SEARCH, SELECT_ROM,
    SKIP_ROM, SearchInputAbi, SearchOutputAbi, VersionAbi,
};
use file_system::{ControlCommand, ControlCommandIdentifier};
use io_error::{Kind, Result};
use peripherals::one_wire::{Bus, Error, SearchMode, SearchState};
use shared::AnyByLayout;

use crate::PeripheralHandle;

pub struct OneWireHandle<B> {
    bus: B,
    selected: bool,
    search: Option<(SearchMode, SearchState)>,
}

impl<B: Bus> OneWireHandle<B> {
    pub const fn new(bus: B) -> Self {
        Self {
            bus,
            selected: false,
            search: None,
        }
    }

    fn clear_session(&mut self) {
        self.selected = false;
        self.search = None;
    }

    fn search(&mut self, request: &SearchInputAbi) -> Result<SearchOutputAbi> {
        let capacity = usize::from(request.capacity);
        check_abi(request.version, request.reserved == [0; 3])?;
        if !(1..=MAX_SEARCH_RESULTS).contains(&capacity) {
            return Err(Kind::InvalidArgument);
        }
        let mode = match request.alarm_only {
            0 => SearchMode::All,
            1 => SearchMode::Alarm,
            _ => return Err(Kind::InvalidArgument),
        };
        let mut state = match (request.continuation, self.search) {
            (0, _) => SearchState::Start,
            (1, Some((previous_mode, state))) if previous_mode == mode => state,
            _ => return Err(Kind::InvalidArgument),
        };

        self.clear_session();
        let mut response = SearchOutputAbi {
            version: ABI_VERSION,
            ..SearchOutputAbi::default()
        };
        for rom in &mut response.roms[..capacity] {
            let Some(found) = self.bus.search_next(mode, &mut state).map_err(map_error)? else {
                break;
            };
            *rom = found;
            response.count += 1;
        }
        if state != SearchState::Finished {
            response.more = 1;
            self.search = Some((mode, state));
        }
        Ok(response)
    }

    fn transfer<T>(
        &mut self,
        bytes: impl IntoIterator<Item = T>,
        mut operation: impl FnMut(&mut B, T) -> core::result::Result<(), Error>,
    ) -> Result<usize> {
        if !self.selected {
            return Err(Kind::NotConnected);
        }
        let mut completed = 0;
        for byte in bytes.into_iter().take(MAX_TRANSFER_BYTES) {
            if let Err(error) = operation(&mut self.bus, byte) {
                self.selected = false;
                return if completed == 0 {
                    Err(map_error(error))
                } else {
                    Ok(completed)
                };
            }
            completed += 1;
        }
        Ok(completed)
    }
}

impl<B: Bus + Send> PeripheralHandle for OneWireHandle<B> {
    fn start_session(&mut self) -> Result<()> {
        self.clear_session();
        Ok(())
    }

    fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        self.transfer(buffer, |bus, byte| {
            *byte = bus.read_byte()?;
            Ok(())
        })
    }

    fn write(&mut self, buffer: &[u8]) -> Result<usize> {
        self.transfer(buffer, |bus, byte| bus.write_byte(*byte))
    }

    fn control(
        &mut self,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Result<()> {
        if command == RESET::IDENTIFIER {
            let (request, response) = RESET::cast(input, output)?;
            check_abi(request.version, request.reserved == 0)?;
            self.clear_session();
            *response = ResetAbi {
                version: ABI_VERSION,
                presence: u8::from(self.bus.reset().map_err(map_error)?),
                reserved: 0,
            };
        } else if command == SEARCH::IDENTIFIER {
            let (request, response) = SEARCH::cast(input, output)?;
            *response = self.search(request)?;
        } else if command == SELECT_ROM::IDENTIFIER {
            let (request, response) = SELECT_ROM::cast(input, output)?;
            check_abi(request.version, request.reserved == 0)?;
            self.clear_session();
            self.bus.match_rom(request.rom).map_err(map_error)?;
            self.selected = true;
            *response = version_abi();
        } else if command == SKIP_ROM::IDENTIFIER {
            let (request, response) = SKIP_ROM::cast(input, output)?;
            check_abi(request.version, request.reserved == 0)?;
            self.clear_session();
            self.bus.skip_rom().map_err(map_error)?;
            self.selected = true;
            *response = version_abi();
        } else {
            return Err(Kind::Unsupported);
        }
        Ok(())
    }
}

fn check_abi(version: u16, reserved_is_zero: bool) -> Result<()> {
    if version != ABI_VERSION || !reserved_is_zero {
        return Err(Kind::InvalidArgument);
    }
    Ok(())
}

fn version_abi() -> VersionAbi {
    VersionAbi {
        version: ABI_VERSION,
        reserved: 0,
    }
}

fn map_error(error: Error) -> Kind {
    match error {
        Error::Bus => Kind::InputOutput,
        Error::Timeout => Kind::TimedOut,
        Error::NoPresence => Kind::NotConnected,
        Error::InvalidRom => Kind::InvalidArgument,
        Error::CrcMismatch => Kind::CorruptData,
        Error::UnexpectedResponse => Kind::ProtocolError,
    }
}

/// Mounts the bus at `/devices/one_wire/<name>`. The name must be one path
/// component, such as `one_wire0`.
#[cfg(feature = "vfs")]
pub async fn mount_one_wire<B: Bus + Send + 'static>(
    virtual_file_system: &virtual_file_system::VirtualFileSystem,
    task: task::TaskIdentifier,
    name: &str,
    bus: B,
) -> Result<()> {
    use file_system::Path;

    let path = crate::mount::device_path(Path::ONE_WIRE_DEVICES, name)?;
    crate::mount::prepare_device_directory(virtual_file_system, task, Path::ONE_WIRE_DEVICES)
        .await?;
    crate::mount_peripheral(virtual_file_system, task, path, OneWireHandle::new(bus)).await
}
