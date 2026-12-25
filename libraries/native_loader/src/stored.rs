//! Images that run from the code store. See decision 0401.
use crate::{
    Error,
    elf::{Elf, Native},
    lifecycle::Lifecycle,
};
use code_store::{Check, Digest, Lease, Store};
use core::{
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

/// A checked image of the store. It holds no lease, so it does not delay the reuse of
/// a retired generation. Create it once after installation and once after each boot.
pub struct StoredImage {
    store: &'static Store<'static>,
    generation: u32,
    digest: Digest,
    address: usize,
    base: NonNull<u8>,
    entry: NonNull<u8>,
    arrays: [Range<usize>; 3],
}

/// What one process keeps until its code can no longer run.
pub(crate) struct StoredProgram {
    pub entry: NonNull<u8>,
    pub lifecycle: Lifecycle,
    _lease: Lease<'static>,
}

pub(crate) fn check_image(bytes: &[u8], execution: usize) -> Result<Elf<'_, Native>, Error> {
    let elf = Elf::<Native>::parse(bytes)?;
    elf.check_startup(startup_accessor as *const () as usize)?;
    elf.check_stored(bytes.as_ptr().addr(), execution)?;
    Ok(elf)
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
                let elf = check_image(bytes, address)?;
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
                })
            })
            .map_err(Error::Store)?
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
