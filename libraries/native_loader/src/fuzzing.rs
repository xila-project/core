//! Entry point for the fuzz harnesses in the repository `fuzz/` crate.
//!
//! The `fuzzing` feature enables this module. Firmware builds never enable it.
//! It runs every check that [`crate::LoadedImage::load`] runs on untrusted
//! bytes, for the native class and for the 32-bit device classes, without an
//! executable memory allocator.
extern crate alloc;

use crate::{
    Error,
    elf::{Abi, Elf, Native},
    stand_in::{Arm32, Riscv32, Riscv32Attributes, Xtensa32, Xtensa32Configured},
};

/// The ELF class and machine to parse the bytes as.
#[derive(Clone, Copy, Debug)]
pub enum Class {
    Native,
    Arm32,
    /// RISC-V with the `.riscv.attributes` check of a device.
    Riscv32,
    /// RISC-V without the attribute check, so the later stages see more inputs.
    Riscv32WithoutAttributes,
    /// Xtensa with the `.xtensa.info` configuration note check of a device.
    Xtensa32,
    /// Xtensa without the note check, so the later stages see more inputs.
    Xtensa32WithoutConfiguration,
}

/// Data and execution bias of a unified address space, as in the unit tests.
const DATA_BIAS: usize = 0x5000;
/// Execution bias of a split-bus (Harvard) address space, as on ESP32-S3.
const SPLIT_EXECUTION_BIAS: usize = 0x4037_8000;

/// Parse, check, copy and relocate `bytes` for `class`. Reject images whose
/// virtual span is larger than `max_image_size`, as `LoadedImage::load` does.
/// With `split`, relocate with separate data and execution biases.
///
/// Returns the image size on success.
pub fn load(
    class: Class,
    bytes: &[u8],
    max_image_size: usize,
    split: bool,
) -> Result<usize, Error> {
    match class {
        Class::Native => load_as::<Native>(bytes, max_image_size, split),
        Class::Arm32 => load_as::<Arm32>(bytes, max_image_size, split),
        Class::Riscv32 => load_as::<Riscv32Attributes>(bytes, max_image_size, split),
        Class::Riscv32WithoutAttributes => load_as::<Riscv32>(bytes, max_image_size, split),
        Class::Xtensa32 => load_as::<Xtensa32Configured>(bytes, max_image_size, split),
        Class::Xtensa32WithoutConfiguration => load_as::<Xtensa32>(bytes, max_image_size, split),
    }
}

fn load_as<A: Abi>(bytes: &[u8], max_image_size: usize, split: bool) -> Result<usize, Error> {
    let elf = Elf::<A>::parse(bytes)?;
    // Continue after an ABI error, so the later stages see more inputs.
    let abi = elf.check_abi();
    if elf.layout.size() > max_image_size {
        return Err(Error::ImageTooLarge);
    }
    let mut image = alloc::vec![0; elf.layout.size()];
    elf.copy_to(&mut image)?;
    let execution_bias = if split {
        SPLIT_EXECUTION_BIAS
    } else {
        DATA_BIAS
    };
    elf.relocate(&mut image, DATA_BIAS, execution_bias)?;
    elf.check_array_entries(&image, execution_bias)?;
    let _ = elf.regions().count();
    abi.map(|()| image.len())
}
