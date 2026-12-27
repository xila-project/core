#![no_main]

use libfuzzer_sys::fuzz_target;
use native_loader::fuzzing::{Class, load};

// The system table of the native interface refers to the memory manager.
testing_support::instantiate_global_allocator!();

/// Image budget of the harness. It bounds the image buffer per input.
const MAX_IMAGE_SIZE: usize = 1 << 20;

// The native ELF loader on untrusted bytes: header, program headers, section
// headers, dynamic table, relocations, ABI notes, the Xtensa configuration
// note and lifecycle arrays, for the native class and the 32-bit device
// classes (Arm, RISC-V, Xtensa). Every class parses the same bytes, since the
// class field rejects most of them early. Both Xtensa classes also relocate
// with a split address space, as on ESP32-S3.
fuzz_target!(|data: &[u8]| {
    for class in [
        Class::Native,
        Class::Arm32,
        Class::Riscv32,
        Class::Riscv32WithoutAttributes,
    ] {
        let _ = load(class, data, MAX_IMAGE_SIZE, false);
    }
    for class in [Class::Xtensa32, Class::Xtensa32WithoutConfiguration] {
        for split in [false, true] {
            let _ = load(class, data, MAX_IMAGE_SIZE, split);
        }
    }
});
