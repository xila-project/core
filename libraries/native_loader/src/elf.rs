use crate::{ELF_MAGIC, Error, Region, Version};
use core::{alloc::Layout, marker::PhantomData, num::NonZeroU32, ops::Range};

#[cfg(shared_libraries)]
pub(crate) mod linking;
#[cfg(feature = "install_stored_image")]
pub(crate) mod stream;

const SHT_INIT_ARRAY: u32 = 14;
const SHT_FINI_ARRAY: u32 = 15;
const SHT_PREINIT_ARRAY: u32 = 16;
#[cfg(feature = "stored_image")]
const SHT_NOBITS: u32 = 8;
#[cfg(feature = "stored_image")]
const SHF_WRITE: usize = 1;
pub(crate) const SHF_ALLOC: usize = 2;
#[cfg(feature = "stored_image")]
const SHF_TLS: usize = 0x400;

const PREINITIALIZE: usize = 0;
const INITIALIZE: usize = 1;
const FINALIZE: usize = 2;

const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const PT_NOTE: u32 = 4;
const PF_X: u32 = 1;
const PF_W: u32 = 2;

/// First type of the Xila notes that a loader can ignore. An unknown type below it can
/// change how the host must start the program, so the loader refuses the image.
const FIRST_OPTIONAL_NOTE: u32 = 0x8000_0000;

/// What the Xila notes of an image tell the loader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Notes {
    /// Offset of the word that receives the startup accessor.
    pub startup_slot: Option<usize>,
    /// Usable stack bytes that the program declares.
    pub stack_size: Option<NonZeroU32>,
}

fn instruction<A: Abi>(address: usize) -> Option<(usize, usize)> {
    let thumb = A::ARCH == Arch::Arm && address & 1 != 0;
    let code = if thumb { address & !1 } else { address };
    let alignment = match A::ARCH {
        Arch::Arm if thumb => 2,
        Arch::Aarch64 | Arch::Arm => 4,
        Arch::Riscv32 if !A::RISCV_COMPRESSED => 4,
        Arch::Riscv32 => 2,
        _ => 1,
    };
    ((!A::THUMB_ONLY || thumb) && code.is_multiple_of(alignment)).then_some((code, alignment))
}
/// Largest accepted program header table. A Rust static PIE can carry 15. The
/// load compares each pair of `PT_LOAD` segments and scans the table for each
/// relocation, so the limit also bounds the work for a hostile file.
pub(crate) const MAX_PROGRAM_HEADERS: usize = 32;
/// Largest accepted segment alignment, a power of two. It bounds the padding
/// requested from the platform allocator when an image is linked with the
/// default (megabyte-sized) page alignment by mistake.
pub(crate) const MAX_ALIGNMENT: usize = 64 * 1024;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Arch {
    X86_64,
    Aarch64,
    Arm,
    Riscv32,
    Xtensa,
    Unsupported,
}

/// ELF class, machine and ABI constants of one target. [`Native`] describes the
/// running target; the tests instantiate the other class on the host.
pub(crate) trait Abi: 'static {
    /// Bytes per ELF word: 4 for ELF32, 8 for ELF64.
    const WORD: usize;
    const MACHINE: u16;
    /// The `R_*_RELATIVE` relocation type.
    const RELATIVE: u32;
    const ARCH: Arch;
    /// Bare-metal Arm cores run Thumb only, so the entry must select Thumb.
    const THUMB_ONLY: bool;
    const RISCV_COMPRESSED: bool = false;
    /// The extensions of the firmware, as a comma-separated list. An image must
    /// declare a `Tag_RISCV_arch` that this list covers. `None` skips the check;
    /// only the tests and the fuzz harness use it, for inputs without a
    /// `.riscv.attributes` section.
    #[cfg(any(target_arch = "riscv32", test, feature = "fuzzing"))]
    const RISCV_FEATURES: Option<&'static str> = None;
    #[cfg(any(target_arch = "xtensa", test, feature = "fuzzing"))]
    const XTENSA_CONFIGURATION: Option<[u8; 2]> = None;
    const HEADER: usize = if Self::WORD == 8 { 64 } else { 52 };
    const PROGRAM_HEADER: usize = if Self::WORD == 8 { 56 } else { 32 };

    /// Whether `e_flags` describes code this target can run.
    fn flags_supported(flags: u32) -> bool;

    /// The word at `offset`, or `None` if `bytes` ends before it.
    fn word_at(bytes: &[u8], offset: usize) -> Option<usize> {
        let bytes = bytes.get(offset..)?;
        Some(if Self::WORD == 8 {
            u64::from_ne_bytes(*bytes.first_chunk()?) as usize
        } else {
            u32::from_ne_bytes(*bytes.first_chunk()?) as usize
        })
    }

    /// Write `value` at `offset`, or return `None` if `bytes` ends before it.
    fn put_word(bytes: &mut [u8], offset: usize, value: usize) -> Option<()> {
        let bytes = bytes.get_mut(offset..)?;
        if Self::WORD == 8 {
            *bytes.first_chunk_mut()? = (value as u64).to_ne_bytes();
        } else {
            *bytes.first_chunk_mut()? = (value as u32).to_ne_bytes();
        }
        Some(())
    }
}

/// `e_flags` of an Arm EABI image: EABI version 5, little-endian code and a
/// float ABI the target can call. An image that sets neither float ABI flag
/// (for example one whose VFP-args attribute is "compatible") runs on both.
pub(crate) const fn arm_flags_supported(flags: u32, hard_float: bool) -> bool {
    const EF_ARM_BE8: u32 = 0x0080_0000;
    const EF_ARM_ABI_FLOAT_SOFT: u32 = 0x200;
    const EF_ARM_ABI_FLOAT_HARD: u32 = 0x400;
    let float = flags & (EF_ARM_ABI_FLOAT_SOFT | EF_ARM_ABI_FLOAT_HARD);
    flags >> 24 == 5
        && flags & EF_ARM_BE8 == 0
        && (float == 0
            || float
                == if hard_float {
                    EF_ARM_ABI_FLOAT_HARD
                } else {
                    EF_ARM_ABI_FLOAT_SOFT
                })
}

/// The `EF_RISCV_FLOAT_ABI` value of the running target, from the float ABI
/// that `build.rs` detects. `cfg!(target_feature = "f")` is false on stable
/// Rust even for `riscv32imafc`, so it cannot be used here.
const RISCV_FLOAT_ABI: u32 = if cfg!(native_loader_float_abi = "double") {
    4
} else if cfg!(native_loader_float_abi = "single") {
    2
} else {
    0
};

/// Rust targets whose `EF_RISCV_FLOAT_ABI` value is known: 0 soft, 2 single.
#[cfg(target_arch = "riscv32")]
const RISCV_TARGET_FLOAT_ABIS: &[(&str, u32)] = &[
    ("riscv32i-unknown-none-elf", 0),
    ("riscv32im-unknown-none-elf", 0),
    ("riscv32imc-unknown-none-elf", 0),
    ("riscv32ima-unknown-none-elf", 0),
    ("riscv32imac-unknown-none-elf", 0),
    ("riscv32imac-esp-espidf", 0),
    ("riscv32imc-esp-espidf", 0),
    ("riscv32imafc-unknown-none-elf", 2),
    ("riscv32imafc-esp-espidf", 2),
    ("riscv32e-unknown-none-elf", 0),
    ("riscv32em-unknown-none-elf", 0),
    ("riscv32emc-unknown-none-elf", 0),
];

/// The `EF_RISCV_FLOAT_ABI` value of the Rust target `target`, or `None` for a
/// target the table does not list.
#[cfg(target_arch = "riscv32")]
const fn riscv_target_float_abi(target: &str) -> Option<u32> {
    let mut index = 0;
    while index < RISCV_TARGET_FLOAT_ABIS.len() {
        let (name, abi) = RISCV_TARGET_FLOAT_ABIS[index];
        if str_eq(target, name) {
            return Some(abi);
        }
        index += 1;
    }
    None
}

#[cfg(target_arch = "riscv32")]
const fn str_eq(left: &str, right: &str) -> bool {
    let (left, right) = (left.as_bytes(), right.as_bytes());
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    while index < left.len() {
        if left[index] != right[index] {
            return false;
        }
        index += 1;
    }
    true
}

// Pin the detection of every known RISC-V target, so a wrong float ABI fails
// the build of that target instead of silently rejecting correct images.
#[cfg(target_arch = "riscv32")]
const _: () = {
    if let Some(expected) = riscv_target_float_abi(env!("NATIVE_LOADER_TARGET")) {
        assert!(
            RISCV_FLOAT_ABI == expected,
            "the detected RISC-V float ABI does not match the target"
        );
    }
};

/// Whether the target is RV32E. `rustc` reports it as `target_abi = "ilp32e"`,
/// while `cfg!(target_feature = "e")` is always false.
const RISCV_EMBEDDED: bool = cfg!(target_abi = "ilp32e");

/// `e_flags` of a RISC-V image. `float_abi` uses the `EF_RISCV_FLOAT_ABI`
/// encoding: 0 soft, 2 single, 4 double. Compressed code needs a target with
/// the C extension. RVE and TSO images do not run on a plain target.
pub(crate) const fn riscv_flags_supported(
    flags: u32,
    compressed: bool,
    float_abi: u32,
    embedded: bool,
) -> bool {
    const EF_RISCV_RVC: u32 = 0x1;
    const EF_RISCV_FLOAT_ABI: u32 = 0x6;
    const EF_RISCV_RVE: u32 = 0x8;
    flags & !(EF_RISCV_RVC | EF_RISCV_FLOAT_ABI | EF_RISCV_RVE) == 0
        && (compressed || flags & EF_RISCV_RVC == 0)
        && flags & EF_RISCV_FLOAT_ABI == float_abi
        && (flags & EF_RISCV_RVE != 0) == embedded
}

pub(crate) struct Native;

impl Abi for Native {
    const WORD: usize = size_of::<usize>();
    const MACHINE: u16 = if cfg!(target_arch = "x86_64") {
        62
    } else if cfg!(target_arch = "aarch64") {
        183
    } else if cfg!(target_arch = "arm") {
        40
    } else if cfg!(target_arch = "riscv32") {
        243
    } else if cfg!(target_arch = "xtensa") {
        94
    } else {
        0
    };
    const RELATIVE: u32 = if cfg!(target_arch = "x86_64") {
        8
    } else if cfg!(target_arch = "aarch64") {
        1027
    } else if cfg!(target_arch = "arm") {
        23
    } else if cfg!(target_arch = "riscv32") {
        3
    } else {
        5
    };
    const ARCH: Arch = if cfg!(target_arch = "x86_64") {
        Arch::X86_64
    } else if cfg!(target_arch = "aarch64") {
        Arch::Aarch64
    } else if cfg!(target_arch = "arm") {
        Arch::Arm
    } else if cfg!(target_arch = "riscv32") {
        Arch::Riscv32
    } else if cfg!(target_arch = "xtensa") {
        Arch::Xtensa
    } else {
        Arch::Unsupported
    };
    #[cfg(target_arch = "riscv32")]
    const RISCV_FEATURES: Option<&'static str> = Some(env!("NATIVE_LOADER_RISCV_FEATURES"));
    #[cfg(target_arch = "xtensa")]
    const XTENSA_CONFIGURATION: Option<[u8; 2]> = Some(
        *env!("NATIVE_LOADER_XTENSA_CONFIGURATION")
            .as_bytes()
            .first_chunk::<2>()
            .unwrap(),
    );
    const RISCV_COMPRESSED: bool = cfg!(any(target_feature = "c", target_feature = "zca"));
    const THUMB_ONLY: bool = cfg!(all(target_arch = "arm", target_os = "none"));

    fn flags_supported(flags: u32) -> bool {
        match Self::ARCH {
            Arch::Arm => arm_flags_supported(flags, cfg!(target_abi = "eabihf")),
            Arch::Riscv32 => riscv_flags_supported(
                flags,
                Self::RISCV_COMPRESSED,
                RISCV_FLOAT_ABI,
                RISCV_EMBEDDED,
            ),
            // Xtensa records the call ABI and literal mode in .xtensa.info.
            Arch::Xtensa => true,
            _ => flags == 0,
        }
    }
}

#[derive(Clone, Copy)]
struct Program {
    kind: u32,
    flags: u32,
    offset: usize,
    address: usize,
    file_size: usize,
    memory_size: usize,
    align: usize,
}

impl Program {
    fn read<A: Abi>(bytes: &[u8]) -> Option<Self> {
        let (flags, offset, address, file_size, memory_size, align) = if A::WORD == 8 {
            (4, 8, 16, 32, 40, 48)
        } else {
            (24, 4, 8, 16, 20, 28)
        };
        Some(Self {
            kind: u32_at(bytes, 0)?,
            flags: u32_at(bytes, flags)?,
            offset: A::word_at(bytes, offset)?,
            address: A::word_at(bytes, address)?,
            file_size: A::word_at(bytes, file_size)?,
            memory_size: A::word_at(bytes, memory_size)?,
            align: A::word_at(bytes, align)?,
        })
    }

    fn contains(self, address: usize, size: usize, limit: usize) -> bool {
        address
            .checked_sub(self.address)
            .and_then(|offset| offset.checked_add(size))
            .is_some_and(|end| end <= limit)
    }
}

pub(crate) struct Elf<'a, A: Abi> {
    bytes: &'a [u8],
    headers: &'a [u8],
    /// `DT_REL` and `DT_RELA` tables, empty when absent.
    rel: &'a [u8],
    rela: &'a [u8],
    pub(crate) start: usize,
    pub(crate) layout: Layout,
    pub(crate) entry_offset: usize,
    pub(crate) arrays: [Range<usize>; 3],
    #[cfg(shared_libraries)]
    dynamic: &'a [u8],
    abi: PhantomData<A>,
}

impl<'a, A: Abi> Elf<'a, A> {
    pub(crate) fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        Self::parse_image(bytes, bytes.len(), false, false)
    }

    #[cfg_attr(
        not(any(shared_libraries, feature = "install_stored_image")),
        inline(always)
    )]
    fn parse_image(
        bytes: &'a [u8],
        file_size: usize,
        linked: bool,
        library: bool,
    ) -> Result<Self, Error> {
        if !bytes.starts_with(ELF_MAGIC) {
            return Err(Error::InvalidHeader);
        }
        let ident = bytes.get(..16).ok_or(Error::Truncated)?;
        if ident[4] != if A::WORD == 8 { 2 } else { 1 } {
            return Err(Error::WrongClass);
        }
        if ident[5] != if cfg!(target_endian = "little") { 1 } else { 2 } {
            return Err(Error::WrongEndian);
        }
        let header = bytes.get(..A::HEADER).ok_or(Error::Truncated)?;
        // `header` holds `A::HEADER` bytes and every fixed offset below is
        // inside it, so these reads cannot return `None`.
        if ident[6] != 1
            || !matches!(ident[7], 0 | 3)
            || ident[8] != 0
            || u32_at(header, 20) != Some(1)
        {
            return Err(Error::InvalidHeader);
        }
        if u16_at(header, 16) != Some(3) {
            return Err(Error::NotPositionIndependent);
        }
        if A::MACHINE == 0 || u16_at(header, 18) != Some(A::MACHINE) {
            return Err(Error::WrongMachine);
        }
        let flags_offset = 24 + 3 * A::WORD;
        let flags = u32_at(header, flags_offset).ok_or(Error::Truncated)?;
        if !A::flags_supported(flags) {
            return Err(Error::IncompatibleFlags(flags));
        }
        let sizes = flags_offset + 4;
        let phoff = A::word_at(header, 24 + A::WORD).ok_or(Error::Truncated)?;
        let count = usize::from(u16_at(header, sizes + 4).ok_or(Error::Truncated)?);
        if u16_at(header, sizes).map(usize::from) != Some(A::HEADER)
            || u16_at(header, sizes + 2).map(usize::from) != Some(A::PROGRAM_HEADER)
            || phoff < A::HEADER
            || count == 0
            || count > MAX_PROGRAM_HEADERS
        {
            return Err(Error::InvalidHeader);
        }
        let headers = subrange(bytes, phoff, count * A::PROGRAM_HEADER).ok_or(Error::Truncated)?;
        let entry = A::word_at(header, 24).ok_or(Error::Truncated)?;
        let (code, instruction_alignment) = if library && entry == 0 {
            // Exported instructions still need an aligned mapping without an entry.
            (0, A::WORD)
        } else {
            instruction::<A>(entry).ok_or(Error::InvalidEntry)?
        };

        let mut start = usize::MAX;
        let mut end = 0;
        let mut align = instruction_alignment;
        let mut entry_found = false;
        let mut dynamic = None;
        for (index, program) in programs::<A>(headers).enumerate() {
            match program.kind {
                3 => return Err(Error::Interpreter),
                7 => return Err(Error::ThreadLocalStorage),
                PT_DYNAMIC => {
                    if dynamic.replace(program).is_some() {
                        return Err(Error::InvalidDynamic);
                    }
                }
                PT_LOAD => {
                    if program.align > 1
                        && (!program.align.is_power_of_two()
                            || program.align > MAX_ALIGNMENT
                            || program.offset % program.align != program.address % program.align)
                    {
                        return Err(Error::InvalidAlignment);
                    }
                    if program.file_size > program.memory_size
                        || program.offset > file_size
                        || program.file_size > file_size - program.offset
                    {
                        return Err(Error::InvalidSegment);
                    }
                    let limit = program
                        .address
                        .checked_add(program.memory_size)
                        .ok_or(Error::InvalidSegment)?;
                    if program.memory_size == 0 {
                        continue;
                    }
                    for other in programs::<A>(headers)
                        .take(index)
                        .filter(|other| other.kind == PT_LOAD && other.memory_size != 0)
                    {
                        if program.address < other.address + other.memory_size
                            && other.address < limit
                        {
                            return Err(Error::OverlappingSegments);
                        }
                    }
                    start = start.min(program.address);
                    end = end.max(limit);
                    align = align.max(program.align);
                    entry_found |= program.flags & PF_X != 0
                        && program.contains(code, instruction_alignment, program.file_size);
                }
                _ => {}
            }
        }
        if (library && (entry != 0 || start != 0 || entry_found)) || (!library && !entry_found) {
            return Err(Error::InvalidEntry);
        }
        // Preserve the congruence of every segment and Thumb entry after rebasing.
        start &= !(align - 1);
        let layout =
            Layout::from_size_align(end - start, align).map_err(|_| Error::InvalidSegment)?;
        let mut elf = Self {
            bytes,
            headers,
            rel: &[],
            rela: &[],
            start,
            layout,
            entry_offset: entry - start,
            arrays: [0..0, 0..0, 0..0],
            #[cfg(shared_libraries)]
            dynamic: &[],
            abi: PhantomData,
        };
        // A static PIE always has a dynamic section, even without relocations.
        let program = dynamic.ok_or(Error::InvalidDynamic)?;
        if program.file_size == 0 || program.file_size > program.memory_size {
            return Err(Error::InvalidDynamic);
        }
        let dynamic = elf
            .file_range(program.address, program.file_size)
            .ok_or(Error::InvalidDynamic)?;
        if subrange(bytes, program.offset, program.file_size).map(<[u8]>::as_ptr)
            != Some(dynamic.as_ptr())
        {
            return Err(Error::InvalidDynamic);
        }
        // The installer has only the file prefix. Check sections and attributes on
        // readback, before the caller can activate the generation.
        #[cfg(feature = "install_stored_image")]
        if bytes.len() < file_size {
            elf.read_dynamic(dynamic, None, false)?;
            return Ok(elf);
        }
        let sections = sections::<A>(bytes, header, sizes)?;
        elf.check_attributes(sections)?;
        #[cfg(any(target_arch = "xtensa", test, feature = "fuzzing"))]
        if let Some(configuration) = A::XTENSA_CONFIGURATION {
            let names_index = u16_at(header, sizes + 10).ok_or(Error::Truncated)?;
            crate::xtensa::check(bytes, sections, names_index, configuration)?;
        }
        #[cfg(shared_libraries)]
        {
            elf.dynamic = dynamic;
        }
        elf.read_dynamic(dynamic, Some(sections), linked)?;
        Ok(elf)
    }

    fn check_attributes(&self, sections: &[u8]) -> Result<(), Error> {
        #[cfg(any(target_arch = "riscv32", test, feature = "fuzzing"))]
        if let (Arch::Riscv32, Some(features)) = (A::ARCH, A::RISCV_FEATURES) {
            const SHT_RISCV_ATTRIBUTES: u32 = 0x7000_0003;
            // A missing section is an error: the ELF header flags do not give
            // the extensions that the code uses, for example atomics.
            let mut sections = sections
                .chunks_exact(section_header_size::<A>())
                .filter(|section| u32_at(section, 4) == Some(SHT_RISCV_ATTRIBUTES));
            let section = sections.next().ok_or(Error::MissingRiscvAttributes)?;
            if sections.next().is_some() {
                return Err(Error::InvalidRiscvAttributes);
            }
            let attributes = A::word_at(section, 16)
                .zip(A::word_at(section, 20))
                .and_then(|(offset, size)| subrange(self.bytes, offset, size))
                .ok_or(Error::InvalidRiscvAttributes)?;
            crate::riscv::check(attributes, features)?;
        }
        let _ = sections;
        Ok(())
    }

    /// Locate the relocation tables and reject everything the loader would
    /// otherwise silently skip, before any memory is allocated.
    fn read_dynamic(
        &mut self,
        dynamic: &'a [u8],
        sections: Option<&[u8]>,
        linked: bool,
    ) -> Result<(), Error> {
        let mut rel = Table::default();
        let mut rela = Table::default();
        let mut arrays: [Table; 3] = core::array::from_fn(|_| Table::default());
        let mut terminated = false;
        for entry in dynamic.chunks_exact(2 * A::WORD) {
            let tag = A::word_at(entry, 0).ok_or(Error::InvalidDynamic)?;
            let value = A::word_at(entry, A::WORD).ok_or(Error::InvalidDynamic)?;
            let field = match tag {
                0 => {
                    terminated = true;
                    break;
                }
                1 | 2 | 3 | 20 | 23 if linked => continue,
                1 => return Err(Error::DynamicDependency),
                7 => &mut rela.address,
                8 => &mut rela.size,
                9 => &mut rela.entry_size,
                17 => &mut rel.address,
                18 => &mut rel.size,
                19 => &mut rel.entry_size,
                12 | 13 if value != 0 => return Err(Error::Constructors),
                25 => &mut arrays[INITIALIZE].address,
                26 => &mut arrays[FINALIZE].address,
                27 => &mut arrays[INITIALIZE].size,
                28 => &mut arrays[FINALIZE].size,
                32 => &mut arrays[PREINITIALIZE].address,
                33 => &mut arrays[PREINITIALIZE].size,
                // Xtensa GNU ld emits DT_PLTGOT (pointing to .got even with no PLT) and the
                // processor-specific GOT-location metadata tags (DT_XTENSA_GOT_LOC_OFF / _SZ)
                // on `-pie --no-dynamic-linker` static PIEs.
                3 | 0x7000_0000 | 0x7000_0001 if A::ARCH == Arch::Xtensa => continue,
                // Hash/string/symbol metadata, version definitions, relative counts, flags,
                // the debugger rendezvous slot are not consumed.
                4..=6
                | 10..=16
                | 21
                | 22
                | 24
                | 29..=30
                | 0x6fff_fef5
                | 0x6fff_fff0
                | 0x6fff_fff9..=0x6fff_fffd => continue,
                _ => return Err(Error::UnsupportedDynamicTag(tag)),
            };
            if field.replace(value).is_some() {
                return Err(Error::InvalidDynamic);
            }
        }
        if !terminated || !dynamic.len().is_multiple_of(2 * A::WORD) {
            return Err(Error::InvalidDynamic);
        }
        self.rel = rel.bytes(self, 2 * A::WORD)?;
        self.rela = rela.bytes(self, 3 * A::WORD)?;
        sections.map_or(Ok(()), |sections| self.read_arrays(arrays, sections))
    }

    fn read_arrays(&mut self, arrays: [Table; 3], sections: &[u8]) -> Result<(), Error> {
        let mut locations = [None; 3];
        for section in sections.chunks_exact(section_header_size::<A>()) {
            let index = match u32_at(section, 4) {
                Some(SHT_PREINIT_ARRAY) => PREINITIALIZE,
                Some(SHT_INIT_ARRAY) => INITIALIZE,
                Some(SHT_FINI_ARRAY) => FINALIZE,
                _ => continue,
            };
            let word = |offset| A::word_at(section, offset).ok_or(Error::InvalidLifecycleArray);
            let offset = word(8 + 2 * A::WORD)?;
            let address = word(8 + A::WORD)?;
            let size = word(8 + 3 * A::WORD)?;
            if size == 0 {
                continue;
            }
            let data = self
                .file_range(address, size)
                .ok_or(Error::InvalidLifecycleArray)?;
            if word(8)? & SHF_ALLOC == 0
                || locations[index].replace((address, size)).is_some()
                || subrange(self.bytes, offset, size).map(<[u8]>::as_ptr) != Some(data.as_ptr())
            {
                return Err(Error::InvalidLifecycleArray);
            }
        }
        for (index, (table, section)) in arrays.into_iter().zip(locations).enumerate() {
            let dynamic = match (table.address, table.size) {
                (None, None | Some(0)) => None,
                (Some(address), Some(size)) => Some((address, size)),
                _ => return Err(Error::InvalidLifecycleArray),
            };
            if let (Some(dynamic), Some(section)) = (dynamic, section)
                && dynamic != section
            {
                return Err(Error::InvalidLifecycleArray);
            }
            if let Some((address, size)) = dynamic.or(section)
                && size != 0
            {
                if !address.is_multiple_of(A::WORD)
                    || !size.is_multiple_of(A::WORD)
                    || self.file_range(address, size).is_none()
                {
                    return Err(Error::InvalidLifecycleArray);
                }
                let offset = address - self.start;
                let range = offset..offset + size;
                if self.arrays[..index]
                    .iter()
                    .any(|other| range.start < other.end && other.start < range.end)
                {
                    return Err(Error::InvalidLifecycleArray);
                }
                self.arrays[index] = range;
            }
        }
        Ok(())
    }

    /// The relocated entries must point into file-backed executable code.
    pub(crate) fn check_array_entries(&self, image: &[u8], execution: usize) -> Result<(), Error> {
        self.check_arrays(|range| image.get(range), execution)
    }

    /// `bytes` returns the relocated bytes of a range relative to `start`.
    fn check_arrays<'b>(
        &self,
        bytes: impl Fn(Range<usize>) -> Option<&'b [u8]>,
        execution: usize,
    ) -> Result<(), Error> {
        // An empty array has no address, and `start` can lie outside each segment.
        for range in self.arrays.iter().filter(|range| !range.is_empty()) {
            let array = bytes(range.clone()).ok_or(Error::InvalidLifecycleArray)?;
            for entry in array.chunks_exact(A::WORD) {
                let (code, size) = A::word_at(entry, 0)
                    .filter(|pointer| *pointer != 0)
                    .and_then(instruction::<A>)
                    .ok_or(Error::InvalidLifecycleEntry)?;
                let address = code
                    .checked_sub(execution)
                    .and_then(|offset| self.start.checked_add(offset))
                    .ok_or(Error::InvalidLifecycleEntry)?;
                if !self.executable_at(address, size) {
                    return Err(Error::InvalidLifecycleEntry);
                }
            }
        }
        Ok(())
    }

    // Share the segment scan across the three arrays.
    #[inline(never)]
    fn executable_at(&self, address: usize, size: usize) -> bool {
        self.loads().any(|program| {
            program.flags & PF_X != 0 && program.contains(address, size, program.file_size)
        })
    }

    /// Check the Xila notes and the version that the image was built for.
    pub(crate) fn check_abi(&self) -> Result<Notes, Error> {
        let mut slot = None;
        let mut stack_size = None;
        let mut version = None;
        let mut lifecycle = false;
        for note in programs::<A>(self.headers).filter(|program| program.kind == PT_NOTE) {
            let mut bytes =
                subrange(self.bytes, note.offset, note.file_size).ok_or(Error::InvalidAbiNote)?;
            while !bytes.is_empty() {
                let (header, rest) = bytes
                    .split_first_chunk::<12>()
                    .ok_or(Error::InvalidAbiNote)?;
                let word = |offset| u32_at(header, offset).ok_or(Error::InvalidAbiNote);
                let name_size = word(0)? as usize;
                let desc_size = word(4)? as usize;
                let name_end = name_size
                    .checked_next_multiple_of(4)
                    .ok_or(Error::InvalidAbiNote)?;
                let desc_end = desc_size
                    .checked_next_multiple_of(4)
                    .ok_or(Error::InvalidAbiNote)?;
                let (name, rest) = rest
                    .split_at_checked(name_end)
                    .ok_or(Error::InvalidAbiNote)?;
                let (desc, rest) = rest
                    .split_at_checked(desc_end)
                    .ok_or(Error::InvalidAbiNote)?;
                if name_size == 5 && name.first_chunk() == Some(b"XILA\0") {
                    // A descriptor of 4 bytes has no padding, so `desc` is exactly 4 bytes.
                    match (word(8)?, desc.as_array()) {
                        (1, Some(descriptor)) if desc_size == 4 && version.is_none() => {
                            version = Some(u32::from_ne_bytes(*descriptor));
                        }
                        (1, _) => return Err(Error::InvalidAbiNote),
                        (2, _) => {
                            if desc_size != 0 || core::mem::replace(&mut lifecycle, true) {
                                return Err(Error::InvalidAbiNote);
                            }
                        }
                        (4, _) => {
                            // The descriptor must be the same bytes in a loadable segment.
                            let offset = note.file_size - rest.len() - desc.len();
                            let address = note
                                .address
                                .checked_add(offset)
                                .ok_or(Error::InvalidAbiNote)?;
                            if desc_size != 8
                                || slot.is_some()
                                || !address.is_multiple_of(A::WORD)
                                || self.file_range(address, 8).map(<[u8]>::as_ptr)
                                    != Some(desc.as_ptr())
                            {
                                return Err(Error::InvalidAbiNote);
                            }
                            slot = Some(address - self.start);
                        }
                        (5, Some(descriptor)) if desc_size == 4 && stack_size.is_none() => {
                            let size = NonZeroU32::new(u32::from_ne_bytes(*descriptor));
                            stack_size = Some(size.ok_or(Error::InvalidAbiNote)?);
                        }
                        (5, _) => return Err(Error::InvalidAbiNote),
                        // `exports` checks the export note of a library.
                        (3, _) => {}
                        (kind, _) if kind < FIRST_OPTIONAL_NOTE => {
                            return Err(Error::UnknownAbiNote(kind));
                        }
                        _ => {}
                    }
                }
                bytes = rest;
            }
        }
        // The descriptor is the Xila version the image was built for, packed as
        // `(major << 16) | minor`.
        let declared = Version::from_packed(version.ok_or(Error::MissingAbiNote)?);
        if !lifecycle && self.arrays.iter().any(|array| !array.is_empty()) {
            return Err(Error::MissingLifecycleNote);
        }
        let running = xila_version::RUNNING;
        if !xila_version::compatible(declared, running) {
            return Err(Error::IncompatibleXilaVersion { declared, running });
        }
        Ok(Notes {
            startup_slot: slot,
            stack_size,
        })
    }

    #[cfg(feature = "stored_image")]
    pub(crate) fn check_startup(&self, accessor: usize) -> Result<Notes, Error> {
        let notes = self.check_abi()?;
        if let Some(offset) = notes.startup_slot
            && self
                .file_range(self.start + offset, A::WORD)
                .and_then(|bytes| A::word_at(bytes, 0))
                != Some(accessor)
        {
            return Err(Error::StoredRelocation);
        }
        Ok(notes)
    }

    fn loads(&self) -> impl Iterator<Item = Program> + 'a {
        programs::<A>(self.headers)
            .filter(|program| program.kind == PT_LOAD && program.memory_size != 0)
    }

    fn file_range(&self, address: usize, size: usize) -> Option<&'a [u8]> {
        let program = self
            .loads()
            .find(|program| program.contains(address, size, program.file_size))?;
        subrange(
            self.bytes,
            program.offset + (address - program.address),
            size,
        )
    }

    pub(crate) fn regions(&self) -> impl Iterator<Item = Region> + 'a {
        let start = self.start;
        self.loads().map(move |program| Region {
            offset: program.address - start,
            size: program.memory_size,
            executable: program.flags & PF_X != 0,
            writable: program.flags & PF_W != 0,
        })
    }

    #[cfg(feature = "gdb-jit")]
    pub(crate) fn symbol_file_input(&self) -> Option<(&'a [u8], &'a [u8])> {
        let header = self.bytes.get(..A::HEADER)?;
        let sections = sections::<A>(self.bytes, header, 28 + 3 * A::WORD).ok()?;
        Some((self.bytes, sections))
    }

    #[cfg(feature = "stored_image")]
    fn check_segments(&self, data: usize, execution: usize) -> Result<usize, Error> {
        let split = data != execution;
        if split && A::ARCH != Arch::Xtensa {
            return Err(Error::UnsupportedSplitAddressSpace);
        }
        let displacement = if cfg!(feature = "install_stored_image") && self.start == 0 && !split {
            if !data.is_multiple_of(self.layout.align()) {
                return Err(Error::StoredPlacement);
            }
            data
        } else {
            0
        };
        for program in self.loads() {
            if program.flags & PF_W != 0 || program.file_size != program.memory_size {
                return Err(Error::WritableStorage);
            }
            let base = if program.flags & PF_X != 0 {
                execution
            } else {
                data
            };
            if (base - displacement).checked_add(program.offset) != Some(program.address) {
                return Err(Error::StoredPlacement);
            }
        }
        Ok(displacement)
    }

    /// Check an image that runs from its file bytes. The store maps them at `data`
    /// for reads and at `execution` for instruction fetch. Each word must already
    /// have the value that [`Self::relocate`] would write, because nothing can.
    #[cfg(feature = "stored_image")]
    pub(crate) fn check_stored(&self, data: usize, execution: usize) -> Result<(), Error> {
        let split = data != execution;
        let displacement = self.check_segments(data, execution)?;
        // A read-only segment can still hold a section that the program writes.
        for section in sections::<A>(self.bytes, self.bytes, 28 + 3 * A::WORD)?
            .chunks_exact(section_header_size::<A>())
        {
            let word = |offset| A::word_at(section, offset).ok_or(Error::InvalidSectionHeaders);
            let flags = word(8)?;
            if flags & SHF_ALLOC == 0 || word(8 + 3 * A::WORD)? == 0 {
                continue;
            }
            if flags & SHF_TLS != 0 {
                return Err(Error::ThreadLocalStorage);
            }
            let kind = u32_at(section, 4);
            if flags & SHF_WRITE != 0 || kind == Some(SHT_NOBITS) {
                return Err(Error::WritableStorage);
            }
            // A shortened dynamic table must not skip the last implicit addend.
            if displacement != 0 {
                const SHT_REL: u32 = 9;
                const SHT_RELA: u32 = 4;
                let table = match kind {
                    Some(SHT_REL) => self.rel,
                    Some(SHT_RELA) => self.rela,
                    _ => continue,
                };
                if word(8 + 3 * A::WORD)? != table.len()
                    || word(8 + 2 * A::WORD)? != table.as_ptr().addr() - self.bytes.as_ptr().addr()
                {
                    return Err(Error::InvalidRelocationTable);
                }
            }
        }
        self.check_relocations(displacement, split, false)?;
        self.check_arrays(
            |range| {
                let address = self.start + range.start;
                // The instruction bus cannot read the array on a split-bus target.
                if split && self.executable_at(address, range.len()) {
                    return None;
                }
                self.file_range(address, range.len())
            },
            self.start + displacement,
        )
    }

    #[cfg(feature = "stored_image")]
    fn check_relocations(
        &self,
        displacement: usize,
        split: bool,
        prefix: bool,
    ) -> Result<(), Error> {
        // A zero-based image keeps its link-time headers. Only the target words move.
        let mut next = self.bytes.len();
        self.each_relocation(|target, explicit| {
            if prefix {
                if target < next || !target.is_multiple_of(A::WORD) {
                    return Err(Error::InvalidRelocationTarget);
                }
                if explicit.is_some_and(|value| value > self.layout.size()) {
                    return Err(Error::InvalidRelocationAddend);
                }
                next = target + A::WORD;
                return Ok(());
            }
            let value = self
                .file_range(target, A::WORD)
                .and_then(|bytes| A::word_at(bytes, 0))
                .ok_or(Error::InvalidRelocationTarget)?;
            if split {
                self.split_bias_for(value, 0, 0)?;
            }
            let addend = value
                .checked_sub(displacement)
                .ok_or(Error::StoredRelocation)?;
            if (displacement != 0 && addend > self.layout.size())
                || explicit.is_some_and(|expected| expected != addend)
            {
                return Err(Error::StoredRelocation);
            }
            Ok(())
        })
    }

    pub(crate) fn copy_to(&self, image: &mut [u8]) -> Result<(), Error> {
        for program in self.loads() {
            let source = subrange(self.bytes, program.offset, program.file_size);
            let target = image.get_mut(program.address - self.start..);
            let Some((source, target)) = source.zip(target).and_then(|(source, target)| {
                // Size the target from the source, so the lengths always match.
                Some((source, target.get_mut(..source.len())?))
            }) else {
                return Err(Error::InvalidSegment);
            };
            target.copy_from_slice(source);
        }
        Ok(())
    }

    /// Choose the relocation bias for an ELF virtual address on a split-bus
    /// (Harvard) target: executable segments execute at `execution_bias`, while
    /// read-only and writable data segments are accessed at `data_bias`.
    fn split_bias_for(
        &self,
        address: usize,
        data_bias: usize,
        execution_bias: usize,
    ) -> Result<usize, Error> {
        if let Some(program) = self.loads().find(|program| {
            address >= program.address && address < program.address + program.memory_size
        }) {
            return Ok(if program.flags & PF_X != 0 {
                execution_bias
            } else {
                data_bias
            });
        }
        // Allow one-past-the-end pointers (e.g. `&array[len]` or `__bss_end`).
        if let Some(program) = self
            .loads()
            .find(|program| address == program.address + program.memory_size)
        {
            return Ok(if program.flags & PF_X != 0 {
                execution_bias
            } else {
                data_bias
            });
        }
        Err(Error::InvalidRelocationAddend)
    }

    pub(crate) fn relocate(
        &self,
        image: &mut [u8],
        data_bias: usize,
        execution_bias: usize,
    ) -> Result<(), Error> {
        let split = data_bias != execution_bias;
        if split {
            // Only Xtensa static PIEs address every cross-segment reference through
            // relocated literals (`.literal` in `PF_X`, `.rodata`/`.data`/`.bss` in
            // non-executable segments). Architectures that reach data PC-relatively
            // (`auipc`, `adrp`, `rip`) require one unified address space.
            if A::ARCH != Arch::Xtensa {
                return Err(Error::UnsupportedSplitAddressSpace);
            }
            if self
                .loads()
                .any(|program| program.flags & (PF_X | PF_W) == (PF_X | PF_W))
            {
                return Err(Error::InvalidSegment);
            }
        }
        self.each_relocation(|target, explicit| {
            let offset = target - self.start;
            let addend = explicit
                .or_else(|| A::word_at(image, offset))
                .ok_or(Error::InvalidRelocationTarget)?;
            let bias = if split {
                self.split_bias_for(addend, data_bias, execution_bias)?
            } else {
                data_bias
            };
            A::put_word(image, offset, bias.wrapping_add(addend))
                .ok_or(Error::InvalidRelocationTarget)
        })
    }

    /// Validate each relocation, then pass the virtual address of its target and its
    /// addend. An addend of `None` is the word at the target.
    fn each_relocation(
        &self,
        mut apply: impl FnMut(usize, Option<usize>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        for (table, explicit) in [(self.rel, false), (self.rela, true)] {
            let stride = if explicit { 3 * A::WORD } else { 2 * A::WORD };
            for entry in table.chunks_exact(stride) {
                let word = |offset| A::word_at(entry, offset).ok_or(Error::InvalidRelocationTable);
                let target = word(0)?;
                let info = word(A::WORD)?;
                let (symbol, kind) = if A::WORD == 8 {
                    (info >> (usize::BITS - 32), info as u32)
                } else {
                    (info >> 8, (info & 0xff) as u32)
                };
                if kind != A::RELATIVE {
                    return Err(Error::UnsupportedRelocation(kind));
                }
                if symbol != 0 {
                    return Err(Error::SymbolRelocation);
                }
                if !self
                    .loads()
                    .any(|program| program.contains(target, A::WORD, program.memory_size))
                {
                    return Err(Error::InvalidRelocationTarget);
                }
                let mut addend = None;
                if explicit {
                    let value = word(2 * A::WORD)?;
                    // Xtensa uses the literal's in-place addend even for RELA.
                    if A::ARCH != Arch::Xtensa {
                        addend = Some(value);
                    } else if value != 0 {
                        return Err(Error::InvalidRelocationAddend);
                    }
                }
                apply(target, addend)?;
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct Table {
    address: Option<usize>,
    size: Option<usize>,
    entry_size: Option<usize>,
}

impl Table {
    fn bytes<'a, A: Abi>(&self, elf: &Elf<'a, A>, stride: usize) -> Result<&'a [u8], Error> {
        match (self.address, self.size, self.entry_size) {
            (None, None, None) => Ok(&[]),
            (Some(address), Some(size), Some(entry_size))
                if entry_size == stride && size.is_multiple_of(stride) =>
            {
                if size == 0 {
                    return Ok(&[]);
                }
                elf.file_range(address, size)
                    .ok_or(Error::InvalidRelocationTable)
            }
            _ => Err(Error::InvalidRelocationTable),
        }
    }
}

fn programs<A: Abi>(headers: &[u8]) -> impl Iterator<Item = Program> {
    // Every chunk holds a full program header, so `read` never stops early.
    headers
        .chunks_exact(A::PROGRAM_HEADER)
        .map_while(Program::read::<A>)
}

pub(crate) const fn section_header_size<A: Abi>() -> usize {
    if A::WORD == 8 { 64 } else { 40 }
}

fn sections<'a, A: Abi>(bytes: &'a [u8], header: &[u8], sizes: usize) -> Result<&'a [u8], Error> {
    let offset = A::word_at(header, 24 + 2 * A::WORD).ok_or(Error::InvalidSectionHeaders)?;
    let count = usize::from(u16_at(header, sizes + 8).ok_or(Error::InvalidSectionHeaders)?);
    if offset == 0 && count == 0 {
        return Ok(&[]);
    }
    let stride = section_header_size::<A>();
    if offset < A::HEADER || u16_at(header, sizes + 6).map(usize::from) != Some(stride) {
        return Err(Error::InvalidSectionHeaders);
    }
    let count = if count == 0 {
        subrange(bytes, offset, stride)
            .and_then(|first| A::word_at(first, 8 + 3 * A::WORD))
            .ok_or(Error::InvalidSectionHeaders)?
    } else {
        count
    };
    let length = count
        .checked_mul(stride)
        .ok_or(Error::InvalidSectionHeaders)?;
    subrange(bytes, offset, length).ok_or(Error::InvalidSectionHeaders)
}

pub(crate) fn subrange(bytes: &[u8], offset: usize, size: usize) -> Option<&[u8]> {
    bytes.get(offset..offset.checked_add(size)?)
}

/// The `u16` at `offset`, or `None` if `bytes` ends before it.
pub(crate) fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_ne_bytes(*bytes.get(offset..)?.first_chunk()?))
}

/// The `u32` at `offset`, or `None` if `bytes` ends before it.
pub(crate) fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_ne_bytes(*bytes.get(offset..)?.first_chunk()?))
}
