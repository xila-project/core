//! I2C device nodes under `/devices/i2c/<name>`.
//!
//! Plain file I/O:
//! - The node has one selected target address. `SELECT_ADDRESS` sets it. Until
//!   an address is selected, `read` and `write` fail with `DeviceUnavailable`.
//! - `write` sends one write transfer containing the whole buffer to the
//!   selected address and returns `buffer.len()` on success.
//! - `read` receives `buffer.len()` bytes from the selected address.
//! - `read` and `write` with an empty buffer return `Ok(0)` and do not reach the
//!   controller, also when no address is selected.
//! - Each call is one non-blocking attempt. It opens the bus with the node's
//!   configured frequency, runs one transaction and drops the bus. A bus held
//!   by another handle returns `WouldBlock`; opening the node while it is open
//!   returns `ResourceBusy`.
//!
//! Control commands (kind `b'i'`), all with a `version` field first that must
//! equal [`ABI_VERSION`] and reserved fields that must be zero:
//! - `SELECT_ADDRESS` (write): 7-bit address, or 10-bit when the controller
//!   reports `ten_bit` support.
//! - `GET_FREQUENCY` (read): configured and maximum frequency.
//! - `SET_FREQUENCY` (write): new frequency, `0 < hz <= max_frequency_hz`. The
//!   controller must also accept the frequency: the handle opens the bus once with it and
//!   releases the bus again. A rejected request keeps the previous frequency. A
//!   controller that accepts only discrete frequencies makes the request fail with
//!   `Unsupported`.
//! - `WRITE_READ` (write): write then read in one transaction with repeated
//!   START, against the selected address. Lengths are at most
//!   [`MAX_TRANSFER_LENGTH`] and at least one of them must be non-zero.
//! - `TRANSACTION` (write): runs the selected address transaction described by
//!   [`TransactionInput`].
//!
//! Error mapping: `Busy` becomes `WouldBlock`, a NACK on the address becomes
//! `NotFound`, other bus failures become `InputOutput`, and `Unsupported`
//! becomes `Unsupported`.

use embedded_hal::i2c::{Operation, SevenBitAddress, TenBitAddress};
use file_system::{ControlCommand, ControlCommandIdentifier};
use io_error::{Kind, Result};
use peripherals::i2c::{Address, BusConfig, Error as BusError, I2cController, NoAcknowledge};
use shared::AnyByLayout;

use crate::PeripheralHandle;

#[cfg(feature = "vfs")]
use file_system::Path;
#[cfg(feature = "vfs")]
use task::TaskIdentifier;
#[cfg(feature = "vfs")]
use virtual_file_system::VirtualFileSystem;

use device::i2c::{
    ABI_VERSION, FrequencyOutput, GET_FREQUENCY, MAX_TRANSACTION_LENGTH, MAX_TRANSACTION_SEGMENTS,
    MAX_TRANSFER_LENGTH, SELECT_ADDRESS, SET_FREQUENCY, SelectAddressInput, SetFrequencyInput,
    TRANSACTION, TRANSACTION_READ, TRANSACTION_WRITE, TransactionInput, TransactionOutput,
    WRITE_READ, WriteReadInput, WriteReadOutput,
};

/// Handle that exposes an I2C controller through [`PeripheralHandle`].
///
/// The handle owns the controller. Bus reservation happens per call, so the
/// handle never keeps a borrow of the controller between calls.
pub struct I2cHandle<C> {
    controller: C,
    frequency_hz: u32,
    address: Option<Address>,
}

impl<C: I2cController> I2cHandle<C> {
    /// Creates a handle with `config` as its bus frequency. Fails with
    /// `InvalidArgument` for a zero frequency and `Unsupported` for a
    /// frequency above the controller's maximum.
    pub fn new(controller: C, config: BusConfig) -> Result<Self> {
        let frequency_hz = validate_frequency(&controller.capabilities(), config.frequency_hz)?;
        Ok(Self {
            controller,
            frequency_hz,
            address: None,
        })
    }

    /// Opens the bus, runs `operations` against the selected address as one
    /// transaction and releases the bus.
    fn transfer(&mut self, operations: &mut [Operation<'_>]) -> Result<()> {
        let address = self.address.ok_or(Kind::DeviceUnavailable)?;
        let mut bus = self
            .controller
            .open(BusConfig::new(self.frequency_hz))
            .map_err(map_error)?;

        let result = match address {
            Address::SevenBit(address) => embedded_hal::i2c::I2c::<SevenBitAddress>::transaction(
                &mut bus, address, operations,
            ),
            Address::TenBit(address) => {
                embedded_hal::i2c::I2c::<TenBitAddress>::transaction(&mut bus, address, operations)
            }
        };
        result.map_err(map_error)
    }

    fn select_address(&mut self, input: &SelectAddressInput) -> Result<()> {
        check_header(input.version, input.reserved as u16)?;
        let capabilities = self.controller.capabilities();
        let address = match input.ten_bit {
            0 => {
                let value = u8::try_from(input.address).map_err(|_| Kind::InvalidArgument)?;
                Address::seven_bit(value).ok_or(Kind::InvalidArgument)?
            }
            1 => {
                if !capabilities.ten_bit {
                    return Err(Kind::Unsupported);
                }
                Address::ten_bit(input.address).ok_or(Kind::InvalidArgument)?
            }
            _ => return Err(Kind::InvalidArgument),
        };
        if !capabilities.supports_address(address) {
            return Err(Kind::Unsupported);
        }
        self.address = Some(address);
        Ok(())
    }

    fn write_read(&mut self, input: &WriteReadInput, output: &mut WriteReadOutput) -> Result<()> {
        check_header(input.version, 0)?;
        let write_length = usize::from(input.write_length);
        let read_length = usize::from(input.read_length);
        if write_length > MAX_TRANSFER_LENGTH
            || read_length > MAX_TRANSFER_LENGTH
            || (write_length == 0 && read_length == 0)
        {
            return Err(Kind::InvalidArgument);
        }

        output.version = ABI_VERSION;
        output.read_length = 0;
        output.reserved = 0;

        let write = &input.write[..write_length];
        let read = &mut output.read[..read_length];
        match (write_length, read_length) {
            (_, 0) => self.transfer(&mut [Operation::Write(write)])?,
            (0, _) => self.transfer(&mut [Operation::Read(read)])?,
            _ => self.transfer(&mut [Operation::Write(write), Operation::Read(read)])?,
        }
        output.read_length = read_length as u8;
        Ok(())
    }

    fn transaction(
        &mut self,
        input: &TransactionInput,
        output: &mut TransactionOutput,
    ) -> Result<()> {
        check_header(input.version, u16::from(input.reserved))?;
        let count = usize::from(input.segment_count);
        let segments = input.segments.get(..count).ok_or(Kind::InvalidArgument)?;
        if segments.is_empty() {
            return Err(Kind::InvalidArgument);
        }

        *output = TransactionOutput::default();
        let mut operations = [const { Operation::Write(&[]) }; MAX_TRANSACTION_SEGMENTS];
        let mut write = &input.write[..];
        let mut read = &mut output.read[..];
        let mut remaining = MAX_TRANSACTION_LENGTH;
        for (operation, segment) in operations.iter_mut().zip(segments) {
            let length = usize::from(segment.length);
            if length == 0 && (count != 1 || segment.direction != TRANSACTION_WRITE) {
                return Err(Kind::InvalidArgument);
            }
            remaining = remaining.checked_sub(length).ok_or(Kind::InvalidArgument)?;
            *operation = match segment.direction {
                TRANSACTION_WRITE => {
                    let (data, rest) = write.split_at(length);
                    write = rest;
                    Operation::Write(data)
                }
                TRANSACTION_READ => {
                    let (data, rest) = read.split_at_mut(length);
                    read = rest;
                    Operation::Read(data)
                }
                _ => return Err(Kind::InvalidArgument),
            };
        }
        let read_length = MAX_TRANSACTION_LENGTH - read.len();

        self.transfer(&mut operations[..count])?;
        output.read_length = read_length as u8;
        Ok(())
    }

    fn set_frequency(&mut self, input: &SetFrequencyInput) -> Result<()> {
        check_header(input.version, input.reserved)?;
        let capabilities = self.controller.capabilities();
        let frequency_hz = validate_frequency(&capabilities, input.frequency_hz)?;
        // The capabilities give only the maximum. A controller can accept discrete
        // frequencies, so opening the bus is the only exact check. The bus handle
        // is dropped at once, which releases the bus.
        drop(
            self.controller
                .open(BusConfig::new(frequency_hz))
                .map_err(map_error)?,
        );
        self.frequency_hz = frequency_hz;
        Ok(())
    }
}

/// Rejects a version other than [`ABI_VERSION`] or a non-zero reserved field.
fn check_header(version: u16, reserved: u16) -> Result<()> {
    if version != ABI_VERSION || reserved != 0 {
        return Err(Kind::InvalidArgument);
    }
    Ok(())
}

/// Validates a frequency against the controller capabilities.
fn validate_frequency(
    capabilities: &peripherals::i2c::Capabilities,
    frequency_hz: u32,
) -> Result<u32> {
    if frequency_hz == 0 {
        return Err(Kind::InvalidArgument);
    }
    if !capabilities.supports_config(BusConfig::new(frequency_hz)) {
        return Err(Kind::Unsupported);
    }
    Ok(frequency_hz)
}

fn map_error(error: BusError) -> Kind {
    match error {
        // The bus is held by another handle; the caller may retry.
        BusError::Busy => Kind::WouldBlock,
        BusError::NoAcknowledge(NoAcknowledge::Address) => Kind::NotFound,
        BusError::NoAcknowledge(_)
        | BusError::ArbitrationLoss
        | BusError::Timeout
        | BusError::Bus => Kind::InputOutput,
        BusError::Unsupported => Kind::Unsupported,
        BusError::Other => Kind::InputOutput,
    }
}

impl<C> PeripheralHandle for I2cHandle<C>
where
    C: I2cController + Send,
{
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        let length = buffer.len();
        if length == 0 {
            return Ok(0);
        }
        self.transfer(&mut [Operation::Read(buffer)])?;
        Ok(length)
    }

    fn write(&mut self, buffer: &[u8]) -> Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        self.transfer(&mut [Operation::Write(buffer)])?;
        Ok(buffer.len())
    }

    fn control(
        &mut self,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Result<()> {
        match command {
            SELECT_ADDRESS::IDENTIFIER => {
                let input = SELECT_ADDRESS::cast_input(input)?;
                self.select_address(input)
            }
            GET_FREQUENCY::IDENTIFIER => {
                let output = GET_FREQUENCY::cast_output(output)?;
                let capabilities = self.controller.capabilities();
                *output = FrequencyOutput {
                    version: ABI_VERSION,
                    ten_bit_supported: u8::from(capabilities.ten_bit),
                    reserved: 0,
                    frequency_hz: self.frequency_hz,
                    max_frequency_hz: capabilities.max_frequency_hz,
                };
                Ok(())
            }
            SET_FREQUENCY::IDENTIFIER => {
                let input = SET_FREQUENCY::cast_input(input)?;
                self.set_frequency(input)
            }
            WRITE_READ::IDENTIFIER => {
                let (input, output) = WRITE_READ::cast(input, output)?;
                self.write_read(input, output)
            }
            TRANSACTION::IDENTIFIER => {
                let (input, output) = TRANSACTION::cast(input, output)?;
                self.transaction(input, output)
            }
            _ => Err(Kind::Unsupported),
        }
    }
}

/// Creates `/devices/i2c` if needed, then mounts `controller` at
/// `/devices/i2c/<name>` with `config` as its bus frequency.
///
/// `name` must be non-empty and use only ASCII letters, digits, `_` or `-`;
/// otherwise the call fails with `InvalidPath`. The caller chooses the
/// controller, so this helper adds no permission policy beyond the VFS
/// mount defaults.
#[cfg(feature = "vfs")]
pub async fn mount_i2c_device<C>(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    name: &str,
    controller: C,
    config: BusConfig,
) -> Result<()>
where
    C: I2cController + Send + 'static,
{
    let valid_name = !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-');
    if !valid_name {
        return Err(Kind::InvalidPath);
    }

    ensure_directory(virtual_file_system, task, Path::DEVICES).await?;
    ensure_directory(virtual_file_system, task, Path::I2C_DEVICES).await?;

    let path = Path::I2C_DEVICES.join(name).ok_or(Kind::InvalidPath)?;
    let handle = I2cHandle::new(controller, config)?;
    crate::mount_peripheral(virtual_file_system, task, path, handle).await
}

#[cfg(feature = "vfs")]
async fn ensure_directory(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    path: &Path,
) -> Result<()> {
    match virtual_file_system.create_directory(task, &path).await {
        Ok(()) => Ok(()),
        Err(Kind::AlreadyExists) => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contention_is_retryable() {
        assert_eq!(map_error(BusError::Busy), Kind::WouldBlock);
    }
}
