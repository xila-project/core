//! Eager binding of function calls. All metadata reads use the original file.
use super::{
    Abi, Arch, Elf, PT_NOTE, instruction, programs, section_header_size, sections, subrange, u32_at,
};
use crate::Error;

const INVALID: Error = Error::InvalidDynamic;
/// Offset of the size of the export table in a mapped library.
pub(crate) const EXPORTS_SIZE: usize = 28;
/// Offset of the export table. The SDK places the version and export notes first.
pub(crate) const EXPORTS: usize = 44;

fn word<A: Abi>(bytes: &[u8], offset: usize) -> Result<usize, Error> {
    A::word_at(bytes, offset).ok_or(INVALID)
}

pub(crate) fn identifier(name: &[u8]) -> u64 {
    name.iter()
        .chain(b"\x001")
        .fold(0xcbf29ce484222325, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
        })
}

/// Find `id` in an export table that [`Elf::exports`] accepted. Return its address
/// relative to the image.
pub(crate) fn lookup<A: Abi>(table: &[u8], id: u64) -> Option<usize> {
    let count = table.len() / (8 + A::WORD);
    let index = table
        .as_chunks::<8>()
        .0
        .get(..count)?
        .binary_search_by_key(&id, |key| u64::from_ne_bytes(*key))
        .ok()?;
    A::word_at(table, count * 8 + index * A::WORD)
}

impl<'a, A: Abi> Elf<'a, A> {
    pub(crate) fn linked(bytes: &'a [u8], library: bool) -> Result<Self, Error> {
        if A::ARCH == Arch::Xtensa {
            return Err(Error::WrongMachine);
        }
        Self::parse_image(bytes, bytes.len(), true, library)
    }

    fn values(&self, tag: usize) -> impl Iterator<Item = usize> + '_ {
        self.dynamic
            .chunks_exact(2 * A::WORD)
            .take_while(|entry| A::word_at(entry, 0) != Some(0))
            .filter(move |entry| A::word_at(entry, 0) == Some(tag))
            .filter_map(|entry| A::word_at(entry, A::WORD))
    }

    pub(crate) fn field(&self, tag: usize) -> Result<usize, Error> {
        let mut values = self.values(tag);
        let value = values.next().ok_or(INVALID)?;
        if values.next().is_some() {
            return Err(INVALID);
        }
        Ok(value)
    }

    fn string(&self, offset: usize) -> Result<&'a [u8], Error> {
        let bytes = self
            .file_range(self.field(5)?, self.field(10)?)
            .and_then(|table| table.get(offset..))
            .ok_or(INVALID)?;
        let end = bytes.iter().position(|byte| *byte == 0).ok_or(INVALID)?;
        if end == 0 {
            return Err(INVALID);
        }
        Ok(&bytes[..end])
    }

    pub(crate) fn needed(&self) -> impl Iterator<Item = Result<&'a str, Error>> + '_ {
        self.values(1)
            .map(|offset| core::str::from_utf8(self.string(offset)?).map_err(|_| INVALID))
    }

    /// Check the library `name` and its export table. Return the offset of the name
    /// in the mapped image.
    pub(crate) fn exports(&self, name: &str) -> Result<usize, Error> {
        let name_offset = self.field(14)?;
        if self.string(name_offset)? != name.as_bytes()
            || !self.rel.is_empty()
            || !self.rela.is_empty()
            || self.arrays.iter().any(|array| !array.is_empty())
            || self
                .loads()
                .any(|p| !matches!(p.flags, 4 | 5) || p.file_size != p.memory_size)
        {
            return Err(INVALID);
        }
        let mut notes = programs::<A>(self.headers).filter(|p| p.kind == PT_NOTE);
        let note = notes.next().ok_or(INVALID)?;
        let bytes = self.file_range(0, note.file_size).ok_or(INVALID)?;
        if notes.next().is_some()
            || note.address != 0
            || bytes.len() < EXPORTS
            || subrange(self.bytes, note.offset, note.file_size).map(<[u8]>::as_ptr)
                != Some(bytes.as_ptr())
            || u32_at(bytes, 8) != Some(1)
            || u32_at(bytes, 24) != Some(5)
            || u32_at(bytes, EXPORTS_SIZE).map(|n| n as usize) != Some(bytes.len() - EXPORTS)
            || u32_at(bytes, 32) != Some(3)
            || &bytes[36..41] != b"XILA\0"
        {
            return Err(INVALID);
        }
        let table = &bytes[EXPORTS..];
        if table.is_empty() || !table.len().is_multiple_of(8 + A::WORD) {
            return Err(INVALID);
        }
        let count = table.len() / (8 + A::WORD);
        let mut previous = None;
        for (index, key) in table.as_chunks::<8>().0[..count].iter().enumerate() {
            let current = u64::from_ne_bytes(*key);
            let (code, size) =
                instruction::<A>(word::<A>(table, count * 8 + index * A::WORD)?).ok_or(INVALID)?;
            if previous >= Some(current) || !self.executable_at(code, size) {
                return Err(INVALID);
            }
            previous = Some(current);
        }
        // The string lies in one segment and a library image starts at address 0.
        Ok(self.field(5)? + name_offset)
    }

    /// Bind only jump slots in the global offset table. Reject data imports.
    pub(crate) fn bind(
        &self,
        image: &mut [u8],
        resolve: impl Fn(u64) -> Result<usize, Error>,
    ) -> Result<(), Error> {
        if self.values(23).next().is_none() {
            return if self.values(2).chain(self.values(20)).next().is_none() {
                Ok(())
            } else {
                Err(INVALID)
            };
        }
        let symbol_size = if A::WORD == 8 { 24 } else { 16 };
        // An Arm import has no type. LLD emits a faulty tail call to a typed one (decision 0398).
        let (kind, stride, information) = match A::ARCH {
            Arch::X86_64 => (7, 3 * A::WORD, 0x12),
            Arch::Aarch64 => (1026, 3 * A::WORD, 0x12),
            Arch::Arm => (22, 2 * A::WORD, 0x10),
            Arch::Riscv32 => (5, 3 * A::WORD, 0x12),
            _ => return Err(INVALID),
        };
        let entries = self
            .file_range(self.field(23)?, self.field(2)?)
            .ok_or(INVALID)?;
        if self.field(20)? != if stride == 2 * A::WORD { 17 } else { 7 }
            || !entries.len().is_multiple_of(stride)
            || self.field(11)? != symbol_size
        {
            return Err(INVALID);
        }
        let sections = sections::<A>(self.bytes, self.bytes, 28 + 3 * A::WORD)?;
        let symbols = self.field(6)?;
        let table = sections
            .chunks_exact(section_header_size::<A>())
            .find(|s| u32_at(s, 4) == Some(11) && A::word_at(s, 8 + A::WORD) == Some(symbols))
            .ok_or(INVALID)?;
        let symbols = self
            .file_range(symbols, word::<A>(table, 8 + 3 * A::WORD)?)
            .ok_or(INVALID)?;
        let reserved = if A::ARCH == Arch::Riscv32 { 2 } else { 3 };
        let slots = self
            .field(3)?
            .checked_add(reserved * A::WORD)
            .ok_or(INVALID)?;
        for (index, entry) in entries.chunks_exact(stride).enumerate() {
            let target = word::<A>(entry, 0)?;
            let info = word::<A>(entry, A::WORD)?;
            let shift = if A::WORD == 8 { 32 } else { 8 };
            let symbol = (info >> shift).checked_mul(symbol_size).ok_or(INVALID)?;
            let symbol = subrange(symbols, symbol, symbol_size).ok_or(INVALID)?;
            let attributes = if A::WORD == 8 { 4 } else { 12 };
            if info & ((1 << shift) - 1) != kind
                || stride == 3 * A::WORD && word::<A>(entry, 2 * A::WORD)? != 0
                || symbol[attributes..attributes + 4] != [information, 0, 0, 0]
                || slots.checked_add(index * A::WORD) != Some(target)
                || !target.is_multiple_of(A::WORD)
                || !self
                    .loads()
                    .any(|p| p.flags & 1 == 0 && p.contains(target, A::WORD, p.file_size))
                || programs::<A>(self.headers).any(|p| {
                    p.kind == PT_NOTE && target < p.file_size && self.start == 0 && p.address == 0
                })
            {
                return Err(Error::InvalidRelocationTarget);
            }
            let name = self.string(u32_at(symbol, 0).ok_or(INVALID)? as usize)?;
            A::put_word(image, target - self.start, resolve(identifier(name))?).ok_or(INVALID)?;
        }
        Ok(())
    }
}
