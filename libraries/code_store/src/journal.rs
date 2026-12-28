use super::{Backend, Digest, Error, GRANULE, Layout, Result, SLOTS};

const SEAL: u8 = 0xc2;
/// The version of a slot record. Zero is not a version. A reader refuses each other
/// version, so a new one also increases `xila_version::STORAGE_FORMAT`.
const VERSION: u8 = 1;

pub(super) struct Journal<'a> {
    pub backend: &'a mut dyn Backend,
    pub layout: Layout,
    pub sequence: u32,
    pub poisoned: bool,
    occupied: u32,
    pub checked: u32,
}

pub(super) struct Record {
    pub generation: u32,
    pub offset: u32,
    pub length: u32,
    pub retired: bool,
    pub digest: Digest,
}

impl Record {
    pub fn end(&self) -> u32 {
        // read() has checked both operations against the aligned partition end.
        self.offset + self.length.next_multiple_of(GRANULE)
    }

    fn encode(&self, sequence: u32, slot: usize) -> [u8; 64] {
        let mut bytes = [0; 64];
        bytes[..4].copy_from_slice(&self.generation.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.offset.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.length.to_le_bytes());
        bytes[12] = self.retired.into();
        bytes[13] = VERSION;
        self.digest.encode(&mut bytes[15..]);
        bytes[48..52].copy_from_slice(&sequence.to_le_bytes());
        bytes[52] = slot as u8;
        let check = checksum(&bytes[..60]);
        bytes[60..].copy_from_slice(&check.to_le_bytes());
        bytes
    }
}

// CRC-32 detects accidental damage. It cannot authenticate the record.
fn checksum(bytes: &[u8]) -> u32 {
    let mut value = !0u32;
    for &byte in bytes {
        value ^= u32::from(byte);
        for _ in 0..8 {
            value = (value >> 1) ^ (0xedb8_8320 & (value & 1).wrapping_neg());
        }
    }
    !value
}

fn word(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn location(bank: u32, slot: usize) -> u32 {
    bank + 32 + slot as u32 * 64
}

impl<'a> Journal<'a> {
    pub fn open(backend: &'a mut dyn Backend, layout: Layout) -> Result<Self> {
        if !layout.start.is_multiple_of(GRANULE)
            || !layout.end.is_multiple_of(GRANULE)
            || layout.end.saturating_sub(layout.start) < 3 * GRANULE
            || !GRANULE.is_multiple_of(backend.erase_size())
            || !16u32.is_multiple_of(backend.program_size())
            || backend.erase_size() < backend.program_size()
        {
            return Err(Error::Geometry);
        }
        let mut journal = Self {
            backend,
            layout,
            sequence: 0,
            occupied: 0,
            checked: 0,
            poisoned: false,
        };
        let mut newest = (0, 0);
        let mut damaged = false;
        for index in 0..2 {
            match journal.select(index) {
                Ok(()) => newest = newest.max((journal.sequence, journal.occupied)),
                Err(Error::Corrupt) => damaged = true,
                Err(error) => return Err(error),
            }
        }
        (journal.sequence, journal.occupied) = newest;
        if damaged && journal.sequence == 0 {
            return Err(Error::Corrupt);
        }
        Ok(journal)
    }

    /// Use one bank and check each of its records. A bank without a seal has sequence 0.
    fn select(&mut self, index: u32) -> Result<()> {
        let mut header = [0; 32];
        self.backend
            .read(self.layout.start + index * GRANULE, &mut header)?;
        (self.sequence, self.occupied) = (0, 0);
        let seal = &header[..self.backend.program_size() as usize];
        if seal.iter().any(|&byte| byte != SEAL) {
            // An unfinished erase or program leaves some bits of the seal at one, and
            // clears no other bit.
            return if seal.iter().all(|&byte| byte & SEAL == SEAL) {
                Ok(())
            } else {
                Err(Error::Corrupt)
            };
        }
        self.sequence = word(&header[20..]);
        self.occupied = word(&header[24..]);
        if word(&header[16..]) != self.layout.identifier
            || self.sequence == 0
            || self.sequence % 2 != index
            || word(&header[28..]) != checksum(&header[16..28])
        {
            return Err(Error::Corrupt);
        }
        for slot in 0..SLOTS {
            self.read(slot)?;
        }
        Ok(())
    }

    pub fn next(&self) -> Result<u32> {
        self.sequence.checked_add(1).ok_or(Error::Full)
    }

    pub fn erase(&mut self, offset: u32, size: u32) -> Result<()> {
        for block in (offset..offset + size).step_by(self.backend.erase_size() as usize) {
            self.backend.erase(block)?;
        }
        Ok(())
    }

    pub fn read(&mut self, slot: usize) -> Result<Option<Record>> {
        if self.occupied & (1 << slot) == 0 {
            return Ok(None);
        }
        let mut bytes = [0; 64];
        let bank = self.layout.start + self.sequence % 2 * GRANULE;
        self.backend.read(location(bank, slot), &mut bytes)?;
        let generation = word(&bytes);
        let offset = word(&bytes[4..]);
        let length = word(&bytes[8..]);
        if word(&bytes[60..]) != checksum(&bytes[..60])
            || word(&bytes[48..]) != self.sequence
            || bytes[52] != slot as u8
            || generation == 0
            || generation > self.sequence
            || bytes[12] > 1
            || bytes[13..15] != [VERSION, 0]
            || bytes[53..60] != [0; 7]
            || !offset.is_multiple_of(GRANULE)
            || offset < self.layout.start + 2 * GRANULE
            || length == 0
            || length > self.layout.end.saturating_sub(offset)
        {
            return Err(Error::Corrupt);
        }
        Ok(Some(Record {
            generation,
            offset,
            length,
            retired: bytes[12] != 0,
            digest: Digest::read(&bytes[15..])?,
        }))
    }

    pub fn find(&mut self, generation: u32) -> Result<(usize, Record)> {
        for slot in 0..SLOTS {
            if let Some(record) = self.read(slot)?
                && record.generation == generation
                && !record.retired
            {
                return Ok((slot, record));
            }
        }
        Err(Error::Missing)
    }

    pub fn commit(&mut self, slot: usize, record: Record) -> Result<()> {
        let sequence = self.next()?;
        let bank = self.layout.start + sequence % 2 * GRANULE;
        self.erase(bank, GRANULE)?;
        for index in 0..SLOTS {
            if index != slot
                && let Some(other) = self.read(index)?
            {
                self.backend
                    .program(location(bank, index), &other.encode(sequence, index))?;
            }
        }
        self.backend
            .program(location(bank, slot), &record.encode(sequence, slot))?;
        let occupied = self.occupied | (1 << slot);
        let mut header = [0; 16];
        header[..4].copy_from_slice(&self.layout.identifier.to_le_bytes());
        header[4..8].copy_from_slice(&sequence.to_le_bytes());
        header[8..12].copy_from_slice(&occupied.to_le_bytes());
        let check = checksum(&header[..12]);
        header[12..].copy_from_slice(&check.to_le_bytes());
        self.backend.program(bank + 16, &header)?;
        // A failed seal can still have reached flash. Block reuse until reopen.
        let unit = self.backend.program_size() as usize;
        if let Err(error) = self.backend.program(bank, &[SEAL; 16][..unit]) {
            self.poisoned = true;
            return Err(error);
        }
        self.sequence = sequence;
        self.occupied = occupied;
        Ok(())
    }
}
