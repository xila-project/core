//! Load trusted, statically linked position-independent native applications.
#![no_std]

#[cfg(any(feature = "gdb-jit", shared_libraries))]
extern crate alloc;
#[cfg(shared_libraries)]
mod library;
#[cfg(shared_libraries)]
pub use library::{Failure as LibraryFailure, LibraryStore};

mod elf;
#[cfg(feature = "install_stored_image")]
mod installation;
#[cfg(feature = "install_stored_image")]
pub use installation::{Installation, prefix_size};
#[cfg(feature = "fuzzing")]
#[doc(hidden)]
pub mod fuzzing;
#[cfg(feature = "gdb-jit")]
mod gdb_jit;
mod lifecycle;
#[cfg(feature = "stored_image")]
mod stored;
#[cfg(feature = "stored_image")]
pub use stored::{StoredImage, StoredRecord, startup_accessor};
#[cfg(any(target_arch = "riscv32", test, feature = "fuzzing"))]
mod riscv;
#[cfg(any(test, feature = "fuzzing"))]
mod stand_in;
#[cfg(any(target_arch = "xtensa", test, feature = "fuzzing"))]
mod xtensa;

use core::{alloc::Layout, num::NonZeroU32, ptr::NonNull};
use elf::{Elf, Native};
pub use xila_version::Version;

pub const ELF_MAGIC: &[u8; 4] = b"\x7fELF";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidHeader,
    Truncated,
    WrongClass,
    WrongEndian,
    WrongMachine,
    NotPositionIndependent,
    Interpreter,
    ThreadLocalStorage,
    InvalidAlignment,
    /// `e_flags` the target cannot run: Arm EABI version or float ABI, RISC-V float ABI or RVC.
    IncompatibleFlags(u32),
    InvalidSegment,
    OverlappingSegments,
    InvalidEntry,
    InvalidAbiNote,
    /// The image has a `XILA` note of this type, which the loader does not know and must
    /// not ignore.
    UnknownAbiNote(u32),
    MissingAbiNote,
    /// The image was built for a Xila version that the running one does not run
    /// (see [`xila_version::compatible`]).
    IncompatibleXilaVersion {
        declared: Version,
        running: Version,
    },
    InvalidDynamic,
    InvalidSectionHeaders,
    /// A RISC-V image has no `.riscv.attributes` section, so its extensions are unknown.
    MissingRiscvAttributes,
    InvalidRiscvAttributes,
    IncompatibleRiscvArchitecture,
    InvalidLifecycleArray,
    InvalidLifecycleEntry,
    MissingLifecycleNote,
    /// Legacy DT_INIT or DT_FINI function.
    Constructors,
    DynamicDependency,
    #[cfg(shared_libraries)]
    Library(library::Failure),
    UnsupportedDynamicTag(usize),
    InvalidRelocationTable,
    InvalidRelocationTarget,
    InvalidRelocationAddend,
    UnsupportedRelocation(u32),
    UnsupportedSplitAddressSpace,
    SymbolRelocation,
    ImageTooLarge,
    AllocationFailed,
    FinalizationFailed,
    /// An Xtensa image has no named `.xtensa.info` section.
    MissingXtensaInfo,
    /// The Xtensa configuration section or note has an invalid format.
    InvalidXtensaInfo,
    /// The Xtensa call ABI or literal mode differs from the firmware.
    IncompatibleXtensaConfiguration,
    /// The program declares more stack than the board permits.
    StackTooLarge {
        declared: u32,
        maximum: u32,
    },
    /// The input file differs from its authenticated digest.
    #[cfg(feature = "install_stored_image")]
    SourceDigest,
    #[cfg(feature = "stored_image")]
    Store(code_store::Error),
    /// A stored image is not linked at the address where the store maps it.
    #[cfg(feature = "stored_image")]
    StoredPlacement,
    /// A stored image needs RAM for writable or zero-initialized static storage.
    #[cfg(feature = "stored_image")]
    WritableStorage,
    /// A word of a stored image does not hold its relocated value yet.
    #[cfg(feature = "stored_image")]
    StoredRelocation,
}

/// A loadable region, relative to the beginning of the allocated image.
#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub offset: usize,
    pub size: usize,
    pub executable: bool,
    pub writable: bool,
}

/// Platform-specific executable RAM or PSRAM.
///
/// # Safety
/// Successful allocations supply an exclusive writable allocation of the given
/// layout. On unified-address platforms, the same virtual addresses are used
/// for data access and execution ([`Self::execution_base`] returns
/// `allocation`). On split-bus (Harvard) platforms where instruction fetch
/// uses a separate address alias of the same physical memory,
/// [`Self::execution_base`] returns that alias with at least the same
/// alignment and size as `allocation`, valid until [`Self::free`].
/// Finalization must make written instructions visible to instruction fetch,
/// apply permissions supported by the platform and preserve region contents.
/// Memory must remain mapped until freed, including on finalization failure.
pub unsafe trait ExecutableMemory: Sync {
    fn allocate(&self, layout: Layout) -> Result<NonNull<u8>, Error>;

    /// Instruction-fetch base address aliasing `allocation`.
    ///
    /// Unified-address platforms inherit the default, which returns
    /// `allocation`. Split-bus platforms (such as ESP32-S2/S3 internal D/IRAM)
    /// override this to return the instruction-bus alias of the same physical
    /// bytes.
    fn execution_base(&self, allocation: NonNull<u8>) -> NonNull<u8> {
        allocation
    }

    /// Synchronize caches and apply final executable/data permissions.
    /// Return an error if the region layout cannot be supported.
    ///
    /// # Safety
    /// The allocation must have come from `allocate` with this layout. All
    /// writes by the loader are complete and no references to the bytes remain.
    unsafe fn finish_writes(
        &self,
        allocation: NonNull<u8>,
        layout: Layout,
        regions: &mut dyn Iterator<Item = Region>,
    ) -> Result<(), Error>;

    /// Release the allocation, regardless of whether finalization succeeded.
    ///
    /// # Safety
    /// The allocation must have come from `allocate` with this layout. No code
    /// may still be executing from or referencing it.
    unsafe fn free(&self, allocation: NonNull<u8>, layout: Layout);
}

/// The memory of an installed image and what must outlive it.
struct Mapping {
    memory: &'static dyn ExecutableMemory,
    allocation: NonNull<u8>,
    layout: Layout,
    #[cfg(shared_libraries)]
    dependencies: alloc::vec::Vec<library::Lease>,
    #[cfg(feature = "gdb-jit")]
    registration: Option<gdb_jit::Registration>,
}

/// An installed image. The input ELF bytes may be discarded after loading.
pub struct LoadedImage {
    mapping: Mapping,
    execution_base: NonNull<u8>,
    entry_offset: usize,
    lifecycle: lifecycle::Lifecycle,
    stack_size: Option<NonZeroU32>,
    /// Handles that the application opened. They outlive the mapping.
    #[cfg(dynamic_loading)]
    loading: Option<library::loading::Loading>,
}

impl LoadedImage {
    /// Validate, copy and relocate the ELF. Reject images whose full virtual
    /// span (including gaps and BSS) exceeds the caller's memory budget.
    pub fn load(
        bytes: &[u8],
        memory: &'static dyn ExecutableMemory,
        max_image_size: usize,
    ) -> Result<Self, Error> {
        let elf = Elf::<Native>::parse(bytes)?;
        Self::install(
            elf,
            memory,
            max_image_size,
            #[cfg(shared_libraries)]
            alloc::vec::Vec::new(),
        )
    }

    #[cfg_attr(not(shared_libraries), inline(always))]
    fn install(
        elf: Elf<'_, Native>,
        memory: &'static dyn ExecutableMemory,
        max_image_size: usize,
        #[cfg(shared_libraries)] dependencies: alloc::vec::Vec<library::Lease>,
    ) -> Result<Self, Error> {
        let notes = elf.check_abi()?;
        if elf.layout.size() > max_image_size {
            return Err(Error::ImageTooLarge);
        }
        let allocation = memory.allocate(elf.layout)?;
        let execution_base = memory.execution_base(allocation);
        let loaded = Self {
            mapping: Mapping {
                memory,
                allocation,
                layout: elf.layout,
                #[cfg(shared_libraries)]
                dependencies,
                #[cfg(feature = "gdb-jit")]
                registration: None,
            },
            execution_base,
            entry_offset: elf.entry_offset,
            lifecycle: lifecycle::Lifecycle::new(allocation, &elf.arrays),
            stack_size: notes.stack_size,
            #[cfg(dynamic_loading)]
            loading: None,
        };
        let data_addr = allocation.as_ptr().addr();
        // The lifecycle functions make their pointers from this exposed address.
        let exec_addr = execution_base.as_ptr().expose_provenance();
        if exec_addr != data_addr
            && (!exec_addr.is_multiple_of(elf.layout.align())
                || exec_addr.checked_add(elf.layout.size()).is_none())
        {
            return Err(Error::AllocationFailed);
        }
        let data_bias = data_addr.wrapping_sub(elf.start);
        let execution_bias = exec_addr.wrapping_sub(elf.start);
        // Initialize raw memory before constructing a byte slice.
        unsafe { allocation.as_ptr().write_bytes(0, elf.layout.size()) };
        let image =
            unsafe { core::slice::from_raw_parts_mut(allocation.as_ptr(), elf.layout.size()) };
        elf.copy_to(image)?;
        elf.relocate(image, data_bias, execution_bias)?;
        #[cfg(shared_libraries)]
        elf.bind(image, |id| {
            library::resolve(&loaded.mapping.dependencies, id)
        })?;
        if let Some(offset) = notes.startup_slot {
            let accessor = abi_application::__xila_current_startup as *const () as usize;
            image[offset..offset + size_of::<usize>()].copy_from_slice(&accessor.to_ne_bytes());
        }
        elf.check_array_entries(image, exec_addr)?;
        unsafe { memory.finish_writes(allocation, elf.layout, &mut elf.regions()) }?;
        #[cfg(feature = "gdb-jit")]
        let loaded = {
            let mut loaded = loaded;
            loaded.mapping.registration = gdb_jit::Registration::new(&elf, data_addr, exec_addr);
            loaded
        };
        Ok(loaded)
    }

    pub fn base(&self) -> NonNull<u8> {
        self.mapping.allocation
    }

    pub fn execution_base(&self) -> NonNull<u8> {
        self.execution_base
    }

    pub fn entry_address(&self) -> NonNull<u8> {
        // SAFETY: the ELF parser proved the entry lies in the allocation, and
        // `execution_base` aliases the same layout on the instruction bus.
        unsafe { self.execution_base.add(self.entry_offset) }
    }

    pub fn image_size(&self) -> usize {
        self.mapping.layout.size()
    }

    /// Usable stack bytes that the program declares, or `None` for the default of the
    /// board. See decision 0454.
    pub fn stack_size(&self) -> Option<NonZeroU32> {
        self.stack_size
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        #[cfg(feature = "gdb-jit")]
        drop(self.registration.take());
        unsafe { self.memory.free(self.allocation, self.layout) };
    }
}

#[cfg(stack_switching)]
mod run;
#[cfg(stack_switching)]
pub use run::{Process, Startup};

#[cfg(all(test, target_arch = "x86_64", target_endian = "little"))]
mod tests;
