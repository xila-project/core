//! The stored linker script puts the notes and relocation table before all targets.
use super::{Abi, Arch, Elf, Native, PT_DYNAMIC, Program};
use crate::Error;

/// Length of the first buffer, including padding to a program unit. Supply the
/// ELF header and the first three program headers (256 bytes suffice).
pub fn prefix_size(header: &[u8]) -> Result<usize, Error> {
    prefix::<Native>(header)
}

pub(crate) fn prefix<A: Abi>(header: &[u8]) -> Result<usize, Error> {
    // The third program header of stored.ld describes the last table in the prefix.
    let dynamic = header
        .get(A::HEADER + 2 * A::PROGRAM_HEADER..)
        .and_then(Program::read::<A>)
        .ok_or(Error::Truncated)?;
    if dynamic.kind != PT_DYNAMIC {
        return Err(Error::InvalidDynamic);
    }
    dynamic
        .offset
        .checked_add(dynamic.file_size)
        .and_then(|end| end.checked_next_multiple_of(16))
        .filter(|&end| (A::HEADER + 3 * A::PROGRAM_HEADER..=4096).contains(&end))
        .ok_or(Error::InvalidDynamic)
}

/// Only the table is needed after the first write.
pub(crate) struct Relocations<'a> {
    entries: &'a [u8],
    explicit: bool,
    position: usize,
    address: usize,
    span: usize,
}

impl<'a> Relocations<'a> {
    pub(crate) fn prepare<A: Abi>(
        bytes: &'a mut [u8],
        length: usize,
        address: usize,
        accessor: usize,
    ) -> Result<(&'a [u8], Self), Error> {
        if A::ARCH == Arch::Xtensa || bytes.len() != prefix::<A>(bytes)? || bytes.len() >= length {
            return Err(Error::InvalidHeader);
        }
        let elf = Elf::<A>::parse_image(bytes, length, false, false)?;
        // A missing section table hides writable storage and truncated relocations.
        if A::word_at(bytes, 24 + 2 * A::WORD) == Some(0)
            || super::u16_at(bytes, A::HEADER - 4) == Some(0)
        {
            return Err(Error::InvalidSectionHeaders);
        }
        if elf.start != 0 || address == 0 {
            return Err(Error::StoredPlacement);
        }
        elf.check_segments(address, address)?;
        let slot = elf.check_abi()?.startup_slot;
        let span = elf.layout.size();
        let explicit = !elf.rela.is_empty();
        if explicit && !elf.rel.is_empty() {
            return Err(Error::InvalidRelocationTable);
        }
        let table = if explicit { elf.rela } else { elf.rel };
        let start = if table.is_empty() {
            0
        } else {
            table.as_ptr().addr() - bytes.as_ptr().addr()
        };
        let end = start + table.len();
        elf.check_relocations(address, false, true)?;
        // Never allow the change of the startup slot to change the table we checked.
        if let Some(slot) = slot {
            if slot < end && start < slot + A::WORD {
                return Err(Error::InvalidAbiNote);
            }
            A::put_word(bytes, slot, accessor).ok_or(Error::InvalidAbiNote)?;
        }
        Ok((
            bytes,
            Self {
                entries: &bytes[start..end],
                explicit,
                position: bytes.len(),
                address,
                span,
            },
        ))
    }

    pub(crate) fn apply<A: Abi>(&mut self, bytes: &mut [u8]) -> Result<(), Error> {
        let stride = (if self.explicit { 3 } else { 2 }) * A::WORD;
        while !self.entries.is_empty() {
            let at =
                A::word_at(self.entries, 0).ok_or(Error::InvalidRelocationTable)? - self.position;
            if at >= bytes.len() {
                break;
            }
            let value = if self.explicit {
                A::word_at(self.entries, 2 * A::WORD)
            } else {
                A::word_at(bytes, at)
            }
            .ok_or(Error::InvalidRelocationTarget)?;
            if value > self.span {
                return Err(Error::InvalidRelocationAddend);
            }
            A::put_word(bytes, at, self.address + value).ok_or(Error::InvalidRelocationTarget)?;
            self.entries = &self.entries[stride..];
        }
        self.position = self
            .position
            .checked_add(bytes.len())
            .ok_or(Error::ImageTooLarge)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stand_in::Arm32;

    #[test]
    fn refuses_a_partial_word_or_an_addend_outside_the_image() {
        let entries = [16, 0, 0, 0, 23, 0, 0, 0];
        let mut table = Relocations {
            entries: &entries,
            explicit: false,
            position: 16,
            address: 0x4201_0000,
            span: 32,
        };
        assert_eq!(
            table.apply::<Arm32>(&mut [0; 3]),
            Err(Error::InvalidRelocationTarget)
        );
        assert_eq!(
            table.apply::<Arm32>(&mut 33u32.to_le_bytes()),
            Err(Error::InvalidRelocationAddend)
        );
    }
}
