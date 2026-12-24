//! Bind libraries that the SDK linker built for each supported ELF class.
use super::*;
use crate::elf::linking::{EXPORTS, EXPORTS_SIZE, identifier, lookup};
extern crate std;
use core::cell::Cell;
use std::{format, process::Command, vec, vec::Vec};

const BIAS: usize = 0x5000;
const ADDRESS: usize = 0x1_2345;

struct Files {
    base: Vec<u8>,
    middle: Vec<u8>,
    program: Vec<u8>,
}

fn build(target: &str) -> Files {
    let directory =
        std::env::temp_dir().join(format!("xila-linking-{}-{target}", std::process::id()));
    let recipe = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/sdk/library_fixture.py"
    );
    let status = Command::new("python3")
        .args(["-B", recipe])
        .arg(&directory)
        .arg(target)
        .status()
        .unwrap();
    assert!(status.success());
    let read = |name: &str| std::fs::read(directory.join(name)).unwrap();
    let files = Files {
        base: read("libbase.so.1"),
        middle: read("libmore.so.1"),
        program: read("program"),
    };
    std::fs::remove_dir_all(directory).unwrap();
    files
}

/// Bind every import to [`ADDRESS`]. Return the image and the last identifier.
fn bind<A: Abi>(bytes: &[u8], library: bool) -> Result<(Vec<u8>, u64), Error> {
    let elf = Elf::<A>::linked(bytes, library)?;
    let mut image = vec![0; elf.layout.size().min(1 << 20)];
    elf.copy_to(&mut image)?;
    elf.relocate(&mut image, BIAS, BIAS)?;
    let last = Cell::new(0);
    elf.bind(&mut image, |id| {
        last.set(id);
        Ok(ADDRESS)
    })?;
    Ok((image, last.get()))
}

fn exports<A: Abi>(bytes: &[u8], name: &str) -> Result<usize, Error> {
    Elf::<A>::linked(bytes, true)?.exports(name)
}

fn binds_libraries<A: Abi>(target: &str) {
    let files = build(target);
    let (image, _) = bind::<A>(&files.base, true).unwrap();
    let name = exports::<A>(&files.base, "libbase.so.1").unwrap();
    assert!(image[name..].starts_with(b"libbase.so.1\0"));
    let size = crate::elf::u32_at(&image, EXPORTS_SIZE).unwrap() as usize;
    let table = &image[EXPORTS..EXPORTS + size];
    let address = lookup::<A>(table, identifier(b"value")).unwrap();
    // A Thumb function keeps the state bit.
    assert_eq!(address & 1 != 0, A::ARCH == Arch::Arm);
    assert_eq!(lookup::<A>(table, identifier(b"absent")), None);

    for (bytes, library, import) in [
        (&files.middle, true, &b"value"[..]),
        (&files.program, false, b"answer"),
    ] {
        let elf = Elf::<A>::linked(bytes, library).unwrap();
        let needed: Vec<_> = elf.needed().map(Result::unwrap).collect();
        let provider = if library {
            "libbase.so.1"
        } else {
            "libmore.so.1"
        };
        assert_eq!(needed, [provider]);
        let mut plain = vec![0; elf.layout.size()];
        elf.copy_to(&mut plain).unwrap();
        elf.relocate(&mut plain, BIAS, BIAS).unwrap();
        let missing = Error::InvalidAbiNote;
        assert_eq!(elf.bind(&mut plain, |_| Err(missing)), Err(missing));
        // Binding writes the address to one word and changes nothing else.
        let (image, id) = bind::<A>(bytes, library).unwrap();
        assert_eq!(id, identifier(import));
        let changed: Vec<_> = image
            .chunks_exact(A::WORD)
            .zip(plain.chunks_exact(A::WORD))
            .filter(|(new, old)| new != old)
            .map(|(new, _)| A::word_at(new, 0))
            .collect();
        assert_eq!(changed, [Some(ADDRESS)]);
        // The static loader accepts neither file.
        assert!(Elf::<A>::parse(bytes).is_err());
    }
    // An import with the wrong type or a weak binding. LLD emits a faulty tail
    // call to a typed Arm import.
    let elf = Elf::<A>::linked(&files.middle, true).unwrap();
    let (image, _) = bind::<A>(&files.middle, true).unwrap();
    let position = |bytes: &[u8]| bytes.windows(7).position(|w| w == b"\0value\0").unwrap();
    // The import follows the null symbol. Its information byte is at 24 + 4 in the
    // 64-bit table and at 16 + 12 in the 32-bit table.
    let symbol = elf.field(6).unwrap() + position(&files.middle) - position(&image) + 28;
    let expected = if A::ARCH == Arch::Arm { 0x10 } else { 0x12 };
    assert_eq!(files.middle[symbol], expected);
    for information in [expected ^ 2, 0x20 | expected & 15, 0x11] {
        let mut changed = files.middle.clone();
        changed[symbol] = information;
        assert_eq!(
            bind::<A>(&changed, true).err(),
            Some(Error::InvalidRelocationTarget)
        );
    }
    // Another name, unsorted identifiers and an address outside the code.
    let rejected = Err(Error::InvalidDynamic);
    assert_eq!(exports::<A>(&files.middle, "libbase.so.1"), rejected);
    let table = files
        .middle
        .windows(8)
        .position(|w| w == b"XILA\0\0\0\0")
        .unwrap()
        + 32;
    for (offset, bytes) in [(0, &[0xff; 8]), (16, &[0xff; 8]), (16, &[0; 8])] {
        let mut changed = files.middle.clone();
        changed[table + offset..table + offset + 8].copy_from_slice(bytes);
        assert_eq!(exports::<A>(&changed, "libmore.so.1"), rejected);
    }
    // Damaged files return an error or a bounded image, never a panic.
    for index in 0..files.middle.len() {
        assert!(index > 0x200 || Elf::<A>::linked(&files.middle[..index], true).is_err());
        for byte in [0, 0x55, 0xff] {
            let mut mutated = files.middle.clone();
            mutated[index] = byte;
            let _ = exports::<A>(&mutated, "libmore.so.1");
            let _ = bind::<A>(&mutated, true);
        }
    }
}

#[test]
fn binds_x86_64_libraries() {
    binds_libraries::<Native>("x86_64-unknown-linux-gnu");
}

#[test]
fn binds_cortex_m_libraries() {
    binds_libraries::<Arm32>("thumbv7em-none-eabihf");
}

#[test]
fn binds_riscv_libraries() {
    binds_libraries::<Riscv32>("riscv32imac-unknown-none-elf");
}
