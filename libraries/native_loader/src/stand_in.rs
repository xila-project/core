//! 32-bit targets that the unit tests and the fuzz harnesses run on the host.
//!
//! The host is a 64-bit target, so these classes still compute addresses in a
//! 64-bit `usize`. Wrapping behaviour that only appears with a 32-bit `usize`
//! is not covered here.
use crate::elf::{Abi, Arch, arm_flags_supported, riscv_flags_supported};

/// RISC-V without an extension list: it skips the architecture check, so
/// fixtures without a `.riscv.attributes` section reach the later stages.
/// `FLOAT_ABI` uses the `EF_RISCV_FLOAT_ABI` encoding: 0 soft, 2 single.
pub(crate) struct Riscv32Target<const FLOAT_ABI: u32>;
/// RISC-V with the soft float ABI (`ilp32` / `riscv32imac`).
pub(crate) type Riscv32 = Riscv32Target<0>;
/// RISC-V with the single-precision float ABI (`ilp32f` / `riscv32imafc`).
#[cfg(test)]
pub(crate) type Riscv32SingleFloat = Riscv32Target<2>;
impl<const FLOAT_ABI: u32> Abi for Riscv32Target<FLOAT_ABI> {
    const WORD: usize = 4;
    const MACHINE: u16 = 243;
    const RELATIVE: u32 = 3;
    const ARCH: Arch = Arch::Riscv32;
    const RISCV_COMPRESSED: bool = true;
    const THUMB_ONLY: bool = false;
    fn flags_supported(flags: u32) -> bool {
        riscv_flags_supported(flags, true, FLOAT_ABI, false)
    }
}

/// RISC-V with an extension list. The loader requires a `.riscv.attributes`
/// section for it, as on a device.
pub(crate) struct Riscv32Attributes;
impl Abi for Riscv32Attributes {
    const WORD: usize = 4;
    const MACHINE: u16 = 243;
    const RELATIVE: u32 = 3;
    const ARCH: Arch = Arch::Riscv32;
    const RISCV_FEATURES: Option<&'static str> = Some("i,m,c,zca,zicsr,zifencei,zmmul");
    const RISCV_COMPRESSED: bool = true;
    const THUMB_ONLY: bool = false;
    fn flags_supported(flags: u32) -> bool {
        riscv_flags_supported(flags, true, 0, false)
    }
}

pub(crate) struct Arm32;
impl Abi for Arm32 {
    const WORD: usize = 4;
    const MACHINE: u16 = 40;
    const RELATIVE: u32 = 23;
    const ARCH: Arch = Arch::Arm;
    const THUMB_ONLY: bool = true;
    fn flags_supported(flags: u32) -> bool {
        arm_flags_supported(flags, true)
    }
}

/// Xtensa, with or without the configuration note check that devices run.
pub(crate) struct Xtensa32Target<const CHECK_CONFIGURATION: bool>;
/// Xtensa without the configuration note check, so fixtures without a
/// `.xtensa.info` section reach the later stages.
pub(crate) type Xtensa32 = Xtensa32Target<false>;
/// Xtensa with the configuration note check, as on a device.
pub(crate) type Xtensa32Configured = Xtensa32Target<true>;

impl<const CHECK_CONFIGURATION: bool> Abi for Xtensa32Target<CHECK_CONFIGURATION> {
    const WORD: usize = 4;
    const MACHINE: u16 = 94;
    const RELATIVE: u32 = 5;
    const ARCH: Arch = Arch::Xtensa;
    const THUMB_ONLY: bool = false;
    const XTENSA_CONFIGURATION: Option<[u8; 2]> = if CHECK_CONFIGURATION {
        Some(*b"00")
    } else {
        None
    };
    fn flags_supported(_flags: u32) -> bool {
        true
    }
}
