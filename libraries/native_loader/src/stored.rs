//! Images that run from the code store. See decision 0401.
use crate::{
    Error,
    elf::{Elf, Native, Notes},
    lifecycle::Lifecycle,
};
use code_store::{Check, Digest, Lease, Store};
use core::{
    num::NonZeroU32,
    ops::Range,
    ptr::{self, NonNull},
};

/// The accessor of stored SDK programs: a jump to `__xila_current_startup`.
///
/// A stored program holds this address, so it must be the same in each firmware of a
/// board. The jump is alone in the section `xila_startup_accessor`. The linker script of
/// the board gives the section a fixed address. See decision 0411.
#[unsafe(link_section = "xila_startup_accessor")]
pub extern "C" fn startup_accessor() -> *const abi_application::XilaStartup {
    abi_application::__xila_current_startup()
}

/// The file that an installed program has in its bundle, in place of the ELF file. It
/// selects one image of the store. See decision 0427 for the format.
///
/// The record holds the only trusted digest of the image, so only root may write it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoredRecord {
    pub generation: u32,
    pub digest: Digest,
}

impl StoredRecord {
    pub const MAGIC: [u8; 4] = *b"\x7fXCS";
    pub const SIZE: usize = 42;
    const VERSION: u8 = 1;

    pub fn decode(bytes: &[u8; Self::SIZE]) -> Result<Self, Error> {
        let [m0, m1, m2, m3, version, g0, g1, g2, g3, suite, digest @ ..] = bytes;
        if [*m0, *m1, *m2, *m3] != Self::MAGIC || *version != Self::VERSION {
            return Err(Error::InvalidHeader);
        }
        Ok(Self {
            generation: u32::from_le_bytes([*g0, *g1, *g2, *g3]),
            digest: Digest::decode(*suite, digest).map_err(Error::Store)?,
        })
    }

    #[cfg(feature = "install_stored_image")]
    pub fn encode(&self) -> [u8; Self::SIZE] {
        let (suite, digest) = self.digest.fields();
        let mut bytes = [0; Self::SIZE];
        bytes[..4].copy_from_slice(&Self::MAGIC);
        bytes[4] = Self::VERSION;
        bytes[5..9].copy_from_slice(&self.generation.to_le_bytes());
        bytes[9] = suite;
        bytes[10..].copy_from_slice(digest);
        bytes
    }
}

/// A checked image of the store. It holds no lease, so it does not delay the reuse of
/// a retired generation. Keep it for many launches, or create it for each launch and pay
/// the complete hash each time, as the handler of installed programs does.
pub struct StoredImage {
    store: &'static Store<'static>,
    generation: u32,
    digest: Digest,
    address: usize,
    base: NonNull<u8>,
    entry: NonNull<u8>,
    arrays: [Range<usize>; 3],
    stack_size: Option<NonZeroU32>,
}

/// What one process keeps until its code can no longer run.
pub(crate) struct StoredProgram {
    pub entry: NonNull<u8>,
    pub lifecycle: Lifecycle,
    _lease: Lease<'static>,
}

pub(crate) fn check_image(
    bytes: &[u8],
    execution: usize,
) -> Result<(Elf<'_, Native>, Notes), Error> {
    let elf = Elf::<Native>::parse(bytes)?;
    let notes = elf.check_startup(startup_accessor as *const () as usize)?;
    elf.check_stored(bytes.as_ptr().addr(), execution)?;
    Ok((elf, notes))
}

impl StoredImage {
    /// Check the digest and the ELF rules of the image. Launches do not repeat the ELF
    /// checks. Get the generation and the digest from authenticated metadata.
    pub fn open(
        store: &'static Store<'static>,
        generation: u32,
        digest: Digest,
    ) -> Result<Self, Error> {
        store
            .inspect(generation, digest, |bytes, address| {
                let (elf, notes) = check_image(bytes, address)?;
                let start = if elf.start == 0 { address } else { elf.start };
                let base = NonNull::new(ptr::with_exposed_provenance_mut::<u8>(start))
                    .ok_or(Error::StoredPlacement)?;
                Ok(Self {
                    store,
                    generation,
                    digest,
                    address,
                    base,
                    entry: base.map_addr(|start| start.saturating_add(elf.entry_offset)),
                    arrays: elf.arrays,
                    stack_size: notes.stack_size,
                })
            })
            .map_err(Error::Store)?
    }

    /// Usable stack bytes that the program declares, or `None` for the default of the
    /// board. See decision 0454.
    pub fn stack_size(&self) -> Option<NonZeroU32> {
        self.stack_size
    }

    pub(crate) fn acquire(&self) -> Result<StoredProgram, Error> {
        let lease = self
            .store
            .acquire(self.generation, self.digest, Check::FirstUse)
            .map_err(Error::Store)?;
        if lease.address != self.address {
            return Err(Error::StoredPlacement);
        }
        Ok(StoredProgram {
            entry: self.entry,
            lifecycle: Lifecycle::new(self.base, &self.arrays),
            _lease: lease,
        })
    }
}
