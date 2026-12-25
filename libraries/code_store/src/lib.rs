//! Immutable images in a bounded flash region. See decision 0400.
#![no_std]
#![forbid(unsafe_code)]

mod digest;
mod journal;
use core::cell::{Cell, RefCell, RefMut};
pub use digest::Digest;
#[cfg(feature = "prepare_image")]
pub use digest::ImageHash;
use journal::{Journal, Record};
use portable_atomic::{AtomicU8, Ordering};

const GRANULE: u32 = 4096;
const SLOTS: usize = u32::BITS as usize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Geometry,
    Corrupt,
    Digest,
    Storage,
    Busy,
    Full,
    Missing,
    Length,
}
pub type Result<T> = core::result::Result<T, Error>;

/// Exclusive partition access with the rules of NOR flash. Each operation completes
/// before it returns.
///
/// - `erase` changes one block. An erased byte reads `0xff`.
/// - `program` writes aligned multiples of the program size and only clears bits. The
///   store programs each unit once after an erase.
/// - The source of `program` can be in mapped flash, as the seal of the journal is. A
///   backend that stops flash reads during a program must first copy it to internal RAM.
pub trait Backend {
    fn erase_size(&self) -> u32;
    fn program_size(&self) -> u32;
    fn erase(&mut self, offset: u32) -> Result<()>;
    fn program(&mut self, offset: u32, bytes: &[u8]) -> Result<()>;
    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<()>;
    /// The bytes that `read` returns, at their address for data access. The mapping
    /// stays for the life of the store and shows each completed erase and program.
    /// A backend that cannot map its storage returns an error.
    fn mapped(&self, offset: u32, length: u32) -> Result<&[u8]>;
    /// The address of the same bytes for instruction fetch, constant for the life of
    /// the store.
    fn execution_address(&self, offset: u32) -> Result<usize>;
}

/// Trusted board geometry. All offsets are relative to the partition.
#[derive(Clone, Copy)]
pub struct Layout {
    pub identifier: u32,
    pub start: u32,
    pub end: u32,
}

pub enum Check {
    FirstUse,
    Always,
}

pub struct Store<'a> {
    journal: RefCell<Journal<'a>>,
    /// A writer exists. It borrows the journal only for each call, so that programs of
    /// other generations can start between two calls.
    writing: Cell<bool>,
    readers: [AtomicU8; SLOTS],
}

impl<'a> Store<'a> {
    /// Open the journal before the package manager reconciles generations.
    pub fn open(backend: &'a mut dyn Backend, layout: Layout) -> Result<Self> {
        Ok(Self {
            journal: RefCell::new(Journal::open(backend, layout)?),
            writing: Cell::new(false),
            readers: [const { AtomicU8::new(0) }; SLOTS],
        })
    }

    fn lock(&self) -> Result<RefMut<'_, Journal<'a>>> {
        let journal = self.journal.try_borrow_mut().map_err(|_| Error::Busy)?;
        if journal.poisoned {
            return Err(Error::Storage);
        }
        Ok(journal)
    }

    /// Exclude a writer, which relies on the sequence number and on its free slot.
    fn lock_unreserved(&self) -> Result<RefMut<'_, Journal<'a>>> {
        if self.writing.get() {
            return Err(Error::Busy);
        }
        self.lock()
    }

    /// Hold the only write reservation until activation or drop. Images can be acquired
    /// in the meantime, but not retired. This changes no flash.
    pub fn reserve(&self, length: u32) -> Result<Writer<'_, 'a>> {
        let mut journal = self.lock_unreserved()?;
        let generation = journal.next()?;
        let size = length
            .checked_next_multiple_of(GRANULE)
            .filter(|_| length != 0)
            .ok_or(Error::Length)?;
        let mut offset = journal.layout.start + 2 * GRANULE;
        let mut free = None;
        // Slots stay at fixed indices while readers exist. Restart the scan
        // when an extent moves the candidate past a slot already checked.
        loop {
            let before = offset;
            for (slot, readers) in self.readers.iter().enumerate() {
                let Some(record) = journal.read(slot)? else {
                    free.get_or_insert(slot);
                    continue;
                };
                if record.retired && readers.load(Ordering::Acquire) == 0 {
                    free.get_or_insert(slot);
                } else if record.offset < offset.saturating_add(size) && offset < record.end() {
                    offset = record.end();
                }
            }
            if offset == before {
                break;
            }
        }
        let slot = free.ok_or(Error::Full)?;
        if size > journal.layout.end - offset {
            return Err(Error::Full);
        }
        self.writing.set(true);
        Ok(Writer {
            store: self,
            generation,
            slot,
            offset,
            length,
            written: 0,
        })
    }

    /// Compare against the caller's trusted digest. This grants no permission to execute.
    #[inline(never)]
    pub fn acquire(&self, generation: u32, expected: Digest, check: Check) -> Result<Lease<'_>> {
        let mut journal = self.lock()?;
        let (slot, record) = journal.find(generation)?;
        if record.digest != expected {
            return Err(Error::Digest);
        }
        let bit = 1 << slot;
        if matches!(check, Check::Always) || journal.checked & bit == 0 {
            journal.checked &= !bit;
            expected.check(journal.backend, record.offset, record.length)?;
            journal.checked |= bit;
        }
        let address = journal.backend.execution_address(record.offset)?;
        address
            .checked_add(record.length as usize)
            .ok_or(Error::Geometry)?;
        let readers = &self.readers[slot];
        // Only this thread can acquire. Other threads can release leases.
        if readers.load(Ordering::Relaxed) == u8::MAX {
            return Err(Error::Busy);
        }
        readers.fetch_add(1, Ordering::Relaxed);
        Ok(Lease {
            readers,
            address,
            length: record.length,
        })
    }

    /// Check a generation completely, then pass its mapped bytes and its address for
    /// instruction fetch to `inspect`.
    pub fn inspect<T>(
        &self,
        generation: u32,
        expected: Digest,
        inspect: impl FnOnce(&[u8], usize) -> T,
    ) -> Result<T> {
        let lease = self.acquire(generation, expected, Check::Always)?;
        let mut journal = self.lock()?;
        let (_, record) = journal.find(generation)?;
        let bytes = journal.backend.mapped(record.offset, record.length)?;
        if bytes.len() != lease.length as usize {
            return Err(Error::Length);
        }
        Ok(inspect(bytes, lease.address))
    }

    /// The active image with the lowest generation above `after`, and its recorded
    /// digest. Start with 0. The only owner of a store can thus retire each image that
    /// its own records do not name.
    pub fn next_active(&self, after: u32) -> Result<Option<(u32, Digest)>> {
        let mut journal = self.lock()?;
        let mut next: Option<(u32, Digest)> = None;
        for slot in 0..SLOTS {
            if let Some(record) = journal.read(slot)?
                && !record.retired
                && record.generation > after
                && next.is_none_or(|(generation, _)| record.generation < generation)
            {
                next = Some((record.generation, record.digest));
            }
        }
        Ok(next)
    }

    /// Stop new acquisitions. Existing leases still exclude this extent.
    ///
    /// Compare only the recorded digest, so that a damaged image can also give its
    /// extent back. The number alone does not identify an image: after a lost
    /// activation, another one can use it.
    pub fn retire(&self, generation: u32, expected: Digest) -> Result<()> {
        let mut journal = self.lock_unreserved()?;
        let (slot, mut record) = journal.find(generation)?;
        if record.digest != expected {
            return Err(Error::Digest);
        }
        record.retired = true;
        // Only retired or unused slots can be reserved, and nothing can acquire them
        // until activation, so the bit stays clear through reuse.
        journal.checked &= !(1 << slot);
        journal.commit(slot, record)
    }
}

/// A mapping owner must keep this guard until the last use of the address.
pub struct Lease<'a> {
    readers: &'a AtomicU8,
    pub address: usize,
    pub length: u32,
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        self.readers.fetch_sub(1, Ordering::Release);
    }
}

pub struct Writer<'s, 'a> {
    store: &'s Store<'a>,
    generation: u32,
    slot: usize,
    offset: u32,
    length: u32,
    written: u32,
}

impl Drop for Writer<'_, '_> {
    fn drop(&mut self) {
        self.store.writing.set(false);
    }
}

impl<'s, 'a> Writer<'s, 'a> {
    pub fn offset(&self) -> u32 {
        self.offset
    }

    /// Inspect the reserved extent without keeping a mapping across a write.
    /// Before the first write only the addresses are useful. The bytes are untrusted.
    #[cfg(feature = "prepare_image")]
    pub fn inspect<T>(&self, inspect: impl FnOnce(&[u8], usize) -> T) -> Result<T> {
        let journal = self.store.lock()?;
        let (bytes, address) = self.mapping(&journal)?;
        Ok(inspect(bytes, address))
    }

    // Share the geometry checks between reservation and verification.
    #[cfg(feature = "prepare_image")]
    #[inline(never)]
    fn mapping<'b>(&self, journal: &'b Journal<'_>) -> Result<(&'b [u8], usize)> {
        let backend = &journal.backend;
        let address = backend.execution_address(self.offset)?;
        address
            .checked_add(self.length as usize)
            .ok_or(Error::Geometry)?;
        let bytes = backend.mapped(self.offset, self.length)?;
        if bytes.len() != self.length as usize {
            return Err(Error::Length);
        }
        Ok((bytes, address))
    }

    /// Supply whole program units except in the last chunk. Drop the writer after an error.
    ///
    /// Each block is erased when its first byte arrives. A chunk of at most one erase
    /// block causes at most one erase, so the caller can yield before the next one.
    pub fn write(&mut self, bytes: &[u8]) -> Result<()> {
        let count = u32::try_from(bytes.len()).map_err(|_| Error::Length)?;
        let remaining = self.length - self.written;
        let mut journal = self.store.lock()?;
        let unit = journal.backend.program_size() as usize;
        let tail = bytes.len() % unit;
        if count > remaining || (tail != 0 && count != remaining) {
            return Err(Error::Length);
        }
        let (whole, last) = bytes.split_at(bytes.len() - tail);
        let offset = self.offset + self.written;
        // The erase size divides 4096, so it is a power of two.
        let mask = journal.backend.erase_size() - 1;
        let mut block = (offset + mask) & !mask;
        while block < offset + count {
            journal.backend.erase(block)?;
            block += mask + 1;
        }
        if !whole.is_empty() {
            journal.backend.program(offset, whole)?;
        }
        if tail != 0 {
            let mut padded = [0xff; 16];
            padded[..tail].copy_from_slice(last);
            journal
                .backend
                .program(offset + whole.len() as u32, &padded[..unit])?;
        }
        self.written += count;
        Ok(())
    }

    pub fn verify(self, expected: Digest) -> Result<Verified<'s, 'a>> {
        if self.written != self.length {
            return Err(Error::Length);
        }
        expected.check(self.store.lock()?.backend, self.offset, self.length)?;
        Ok(Verified(self, expected))
    }
}

/// Dropping this guard discards the staged generation.
pub struct Verified<'s, 'a>(Writer<'s, 'a>, Digest);

impl Verified<'_, '_> {
    /// Check the mapped image before publishing its record.
    #[cfg(feature = "prepare_image")]
    pub fn inspect<T>(&self, inspect: impl FnOnce(&[u8], usize) -> T) -> Result<T> {
        self.0.inspect(inspect)
    }

    /// Save this identifier in the package journal before activation.
    pub fn generation(&self) -> u32 {
        // The writer excludes other commits since the reservation.
        self.0.generation
    }

    /// Keep previous generations until the caller explicitly retires them.
    pub fn activate(self) -> Result<u32> {
        let Self(writer, digest) = self;
        let generation = writer.generation;
        let record = Record {
            generation,
            offset: writer.offset,
            length: writer.length,
            retired: false,
            digest,
        };
        writer.store.lock()?.commit(writer.slot, record)?;
        Ok(generation)
    }
}
