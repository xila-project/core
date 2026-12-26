//! An I2C device with 256 registers, for the tests of the chip drivers.

use core::cell::{Cell, RefCell};

use embedded_hal::delay::DelayNs;
use embedded_hal::i2c::{ErrorKind, ErrorType, I2c, NoAcknowledgeSource, Operation};

pub struct Registers {
    pub values: RefCell<[u8; 256]>,
    /// Each access fails with this error.
    pub fault: Cell<Option<ErrorKind>>,
    /// The register and the value of each write of one byte.
    pub writes: RefCell<Vec<(u8, u8)>>,
}

pub const NO_ANSWER: ErrorKind = ErrorKind::NoAcknowledge(NoAcknowledgeSource::Address);

impl Registers {
    pub fn new() -> Self {
        Self {
            values: RefCell::new([0; 256]),
            fault: Cell::new(None),
            writes: RefCell::new(Vec::new()),
        }
    }

    pub fn set(&self, register: u8, bytes: &[u8]) {
        let first = usize::from(register);
        self.values.borrow_mut()[first..first + bytes.len()].copy_from_slice(bytes);
    }

    pub fn get(&self, register: u8) -> u8 {
        self.values.borrow()[usize::from(register)]
    }
}

pub struct Bus<'a>(pub &'a Registers);

impl ErrorType for Bus<'_> {
    type Error = ErrorKind;
}

impl I2c for Bus<'_> {
    fn transaction(&mut self, _: u8, operations: &mut [Operation<'_>]) -> Result<(), ErrorKind> {
        if let Some(error) = self.0.fault.get() {
            return Err(error);
        }
        let mut register = 0_u8;
        let mut selected = false;
        for operation in operations {
            match operation {
                Operation::Write(bytes) => {
                    for &byte in bytes.iter() {
                        if selected {
                            self.0.set(register, &[byte]);
                            self.0.writes.borrow_mut().push((register, byte));
                            register = register.wrapping_add(1);
                        } else {
                            register = byte;
                            selected = true;
                        }
                    }
                }
                Operation::Read(buffer) => {
                    for byte in buffer.iter_mut() {
                        *byte = self.0.get(register);
                        register = register.wrapping_add(1);
                    }
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct NoDelay;

impl DelayNs for NoDelay {
    fn delay_ns(&mut self, _: u32) {}
}
