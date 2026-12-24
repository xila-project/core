#[cfg(dynamic_loading)]
pub(crate) mod loading;

use crate::{
    Error, ExecutableMemory, LoadedImage, Mapping,
    elf::{
        Elf, Native,
        linking::{EXPORTS, EXPORTS_SIZE, lookup},
    },
};
use alloc::vec::Vec;
use core::{cell::RefCell, ptr::NonNull};
use critical_section::Mutex;
use file_system::{AccessFlags, Kind, Path};
use task::TaskIdentifier;
use virtual_file_system::VirtualFileSystem;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    MissingLibrary,
    MissingSymbol,
    AmbiguousSymbol,
    Untrusted,
    Cycle,
    Limit,
}

const DENIED: Error = Error::Library(Failure::Untrusted);
const LIMIT: Error = Error::Library(Failure::Limit);
type Result<T> = core::result::Result<T, Error>;

/// One immutable generation of the system and optional private library directories.
pub struct LibraryStore {
    files: &'static VirtualFileSystem,
    memory: &'static dyn ExecutableMemory,
    system: &'static str,
    package: Option<&'static str>,
    limit: usize,
    cache: Mutex<RefCell<Vec<Entry>>>,
}

struct Entry {
    mapping: Mapping,
    /// The library name inside the mapping.
    name: NonNull<[u8]>,
    users: usize,
    private: bool,
}

// SAFETY: only finalized, immutable libraries enter the cache. The name points
// into the mapping of the entry. The memory backend permits release on any executor.
unsafe impl Send for Entry {}

pub(crate) struct Lease {
    store: &'static LibraryStore,
    base: NonNull<u8>,
}

impl Lease {
    pub(crate) fn lookup(&self, id: u64) -> Option<usize> {
        let base = self.base.as_ptr();
        // SAFETY: Elf::exports checked the size and the complete table in a
        // readable segment. The mapping is aligned to a word. The lease pins the
        // immutable mapping through the last read.
        let table = unsafe {
            let size = base.add(EXPORTS_SIZE).cast::<u32>().read() as usize;
            core::slice::from_raw_parts(base.add(EXPORTS), size)
        };
        let offset = lookup::<Native>(table, id)?;
        Some(base.wrapping_add(offset).expose_provenance())
    }
}

/// Find the one direct dependency that exports the function `id`.
pub(crate) fn resolve(dependencies: &[Lease], id: u64) -> Result<usize> {
    let mut candidates = dependencies.iter().filter_map(|library| library.lookup(id));
    let address = candidates
        .next()
        .ok_or(Error::Library(Failure::MissingSymbol))?;
    if candidates.next().is_some() {
        return Err(Error::Library(Failure::AmbiguousSymbol));
    }
    Ok(address)
}

impl Drop for Lease {
    fn drop(&mut self) {
        let retired = critical_section::with(|token| {
            let mut entries = self.store.cache.borrow_ref_mut(token);
            let index = entries
                .iter()
                .position(|e| e.mapping.allocation == self.base)?;
            entries[index].users -= 1;
            if entries[index].users > 0 {
                return None;
            }
            let entry = entries.swap_remove(index);
            if entries.is_empty() {
                *entries = Vec::new();
            }
            Some(entry)
        });
        // Unmap before releasing dependencies. Their drops reenter the cache.
        drop(retired);
    }
}

/// Break the recursive future type with one fallible allocation.
fn pin_child<F: Future>(child: F) -> Result<core::pin::Pin<alloc::boxed::Box<F>>> {
    use alloc::{alloc::alloc, boxed::Box};
    use core::alloc::Layout;
    let layout = Layout::new::<F>();
    const { assert!(size_of::<F>() != 0) };
    // SAFETY: the layout has nonzero size.
    let pointer =
        NonNull::new(unsafe { alloc(layout) }.cast::<F>()).ok_or(Error::AllocationFailed)?;
    // SAFETY: the pointer is aligned for F and owns its exact layout.
    // Box uses the same allocator. The child stays pinned until drop.
    unsafe {
        pointer.write(child);
        Ok(Box::into_pin(Box::from_raw(pointer.as_ptr())))
    }
}

impl LibraryStore {
    /// Set a byte budget for library files and mapped spans per request.
    ///
    /// # Safety
    /// Supply trusted immutable directories that exist. Pass `None` for a package
    /// without private libraries. Use a new store after an update.
    /// Memory must use one address for code and data, keep read-only segments
    /// readable and permit release on any core.
    pub const unsafe fn new(
        files: &'static VirtualFileSystem,
        memory: &'static dyn ExecutableMemory,
        system: &'static str,
        package: Option<&'static str>,
        limit: usize,
    ) -> Self {
        Self {
            files,
            memory,
            system,
            package,
            limit,
            cache: Mutex::new(RefCell::new(Vec::new())),
        }
    }

    fn acquire(
        &'static self,
        name: &str,
        private: bool,
        mut new: Option<Entry>,
    ) -> Result<Option<Lease>> {
        critical_section::with(|token| {
            let mut entries = self.cache.borrow_ref_mut(token);
            let index = match entries.iter().position(|e| {
                // SAFETY: the entry owns the readable mapping that holds its name.
                e.private == private && unsafe { e.name.as_ref() } == name.as_bytes()
            }) {
                Some(index) => index,
                None => {
                    if new.is_none() {
                        return Ok(None);
                    }
                    entries
                        .try_reserve_exact(1)
                        .map_err(|_| Error::AllocationFailed)?;
                    entries.push(new.take().ok_or(LIMIT)?);
                    entries.len() - 1
                }
            };
            let entry = &mut entries[index];
            entry.users = entry.users.checked_add(1).ok_or(LIMIT)?;
            Ok(Some(Lease {
                store: self,
                base: entry.mapping.allocation,
            }))
        })
    }

    async fn read(
        &self,
        task: TaskIdentifier,
        directory: &str,
        name: &str,
        remaining: &mut usize,
    ) -> Result<Option<Vec<u8>>> {
        if !directory.starts_with('/')
            || directory
                .split('/')
                .skip(1)
                .any(|s| matches!(s, "" | "." | ".."))
        {
            return Err(DENIED);
        }
        // Pin the directory before the checks. Only root can change a path whose
        // components all pass, so the checked directory is the pinned one.
        let root = self
            .files
            .pin_directory(task, Path::new(directory))
            .await
            .map_err(|_| DENIED)?;
        for end in directory
            .match_indices('/')
            .map(|(i, _)| i.max(1))
            .chain([directory.len()])
        {
            let statistics = self
                .files
                .get_link_statistics_for_task(task, &Path::new(&directory[..end]))
                .await
                .map_err(|_| DENIED)?;
            if statistics.kind != Kind::Directory || !statistics.is_written_by_root_only() {
                return Err(DENIED);
            }
        }
        let mut file = match root
            .open_file(task, Path::new(name), AccessFlags::Read.into(), false)
            .await
        {
            Ok(file) => file,
            Err(io_error::Kind::NotFound | io_error::Kind::MissingFinalEntry) => return Ok(None),
            Err(_) => return Err(DENIED),
        };
        // Check the open file, so that a new directory entry cannot replace it.
        let statistics = file.get_statistics().await.map_err(|_| DENIED)?;
        if statistics.kind != Kind::File || !statistics.is_written_by_root_only() {
            return Err(DENIED);
        }
        let size = usize::try_from(statistics.size).map_err(|_| LIMIT)?;
        *remaining = remaining.checked_sub(size).ok_or(LIMIT)?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(size)
            .map_err(|_| Error::AllocationFailed)?;
        bytes.resize(size, 0);
        let mut rest = bytes.as_mut_slice();
        while !rest.is_empty() {
            let count = file.read(rest).await.map_err(|_| Error::Truncated)?;
            if count == 0 {
                return Err(Error::Truncated);
            }
            rest = &mut rest[count..];
        }
        if file.read(&mut [0]).await.map_err(|_| Error::Truncated)? != 0 {
            return Err(LIMIT);
        }
        Ok(Some(bytes))
    }

    // Eager binding and dlopen must use the same copy of the recursive loader.
    #[cfg_attr(dynamic_loading, inline(never))]
    pub(crate) fn open(
        &'static self,
        task: TaskIdentifier,
        name: &str,
        package: bool,
        chain: &[&str],
        remaining: &mut usize,
    ) -> impl Future<Output = Result<Lease>> {
        let future = self.open_body(task, name, package, chain, remaining);
        #[cfg(dynamic_loading)]
        let future = shared::future::single_copy(future);
        future
    }

    async fn open_body(
        &'static self,
        task: TaskIdentifier,
        name: &str,
        package: bool,
        chain: &[&str],
        remaining: &mut usize,
    ) -> Result<Lease> {
        let stem = name
            .strip_prefix("lib")
            .and_then(|name| name.strip_suffix(".so.1"))
            .ok_or(DENIED)?;
        if stem.is_empty() || !stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err(DENIED);
        }
        if chain.contains(&name) {
            return Err(Error::Library(Failure::Cycle));
        }
        if chain.len() >= 8 {
            return Err(LIMIT);
        }
        for (private, directory) in [
            (true, self.package.filter(|_| package)),
            (false, Some(self.system)),
        ] {
            let Some(directory) = directory else {
                continue;
            };
            if let Some(lease) = self.acquire(name, private, None)? {
                return Ok(lease);
            }
            let Some(bytes) = self.read(task, directory, name, remaining).await? else {
                continue;
            };
            let elf = Elf::linked(&bytes, true)?;
            let name_offset = elf.exports(name)?;
            *remaining = remaining.checked_sub(elf.layout.size()).ok_or(LIMIT)?;
            let mut path = [""; 8];
            path[..chain.len()].copy_from_slice(chain);
            path[chain.len()] = name;
            let child = self.link(
                task,
                elf,
                private,
                &path[..=chain.len()],
                remaining,
                self.limit,
            );
            let mapping = pin_child(child)?.await?.mapping;
            // SAFETY: Elf::exports found the name at this offset in a mapped segment.
            let start = unsafe { mapping.allocation.add(name_offset) };
            let entry = Entry {
                mapping,
                name: NonNull::slice_from_raw_parts(start, name.len()),
                users: 0,
                private,
            };
            // Another launch can finish the same library during an asynchronous read.
            return self.acquire(name, private, Some(entry))?.ok_or(LIMIT);
        }
        Err(Error::Library(Failure::MissingLibrary))
    }

    async fn link(
        &'static self,
        task: TaskIdentifier,
        elf: Elf<'_, Native>,
        package: bool,
        chain: &[&str],
        remaining: &mut usize,
        limit: usize,
    ) -> Result<LoadedImage> {
        let mut dependencies = Vec::new();
        for name in elf.needed() {
            if dependencies.len() >= 16 {
                return Err(LIMIT);
            }
            dependencies
                .try_reserve(1)
                .map_err(|_| Error::AllocationFailed)?;
            dependencies.push(self.open(task, name?, package, chain, remaining).await?);
            // Give other launches and cancellation a turn between mappings.
            task::yield_now().await;
        }
        LoadedImage::install(elf, self.memory, limit, dependencies)
    }

    /// Load a program and bind its direct imports before finalizing memory.
    pub async fn load(
        &'static self,
        bytes: &[u8],
        task: TaskIdentifier,
        limit: usize,
    ) -> Result<LoadedImage> {
        let mut remaining = self.limit;
        let elf = Elf::linked(bytes, false)?;
        let image = self.link(task, elf, true, &[], &mut remaining, limit);
        #[cfg(dynamic_loading)]
        return image.await.map(|mut image| {
            image.loading = Some(loading::Loading::new(self));
            image
        });
        #[cfg(not(dynamic_loading))]
        image.await
    }
}
