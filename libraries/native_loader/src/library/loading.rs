//! Optional capability appended to the host-owned startup block.
use super::{Failure, Lease, LibraryStore};
use crate::{Error, elf::linking::identifier};
use abi_application::{Status, XilaLoading};
use alloc::{string::String, vec::Vec};
use core::{
    cell::RefCell,
    ffi::{c_char, c_void},
    ptr,
};

#[repr(C)]
pub(crate) struct Loading {
    interface: XilaLoading,
    store: &'static LibraryStore,
    /// The number of a library is its index plus one.
    handles: RefCell<Vec<Option<Lease>>>,
}

impl Loading {
    pub(crate) fn new(store: &'static LibraryStore) -> Self {
        Self {
            interface: XilaLoading {
                size: size_of::<XilaLoading>() as u32,
                library_open,
                library_symbol,
                library_close,
            },
            store,
            handles: RefCell::new(Vec::new()),
        }
    }

    pub(crate) fn interface(&self) -> *const XilaLoading {
        // A pointer to the whole record: the functions read more than the first field.
        ptr::from_ref(self).cast()
    }

    async fn open(&self, name: String) -> Result<usize, Status> {
        let task = self
            .store
            .files
            .task_manager()
            .try_get_current_task_identifier()
            .await
            .map_err(|error| Status::from(io_error::Kind::from(error)))?;
        let mut budget = self.store.limit;
        let lease = self
            .store
            .open(task, &name, true, &[], &mut budget)
            .await
            .map_err(status)?;
        // Never hold the handle table across a suspension. Other threads
        // in this process can open and close handles while the file loads.
        let mut handles = self.handles.borrow_mut();
        if let Some(index) = handles.iter().position(Option::is_none) {
            handles[index] = Some(lease);
            return Ok(index + 1);
        }
        handles.try_reserve(1).map_err(|_| Status::OutOfMemory)?;
        handles.push(Some(lease));
        Ok(handles.len())
    }
}

/// The status that a failed load reports to the program.
fn status(error: Error) -> Status {
    match error {
        Error::Library(Failure::MissingLibrary) => Status::NotFound,
        Error::Library(Failure::Untrusted) => Status::PermissionDenied,
        Error::Library(Failure::Limit) | Error::AllocationFailed | Error::ImageTooLarge => {
            Status::OutOfMemory
        }
        _ => Status::ExecFormat,
    }
}

/// # Safety
/// The bytes must be readable for the length and must not change during the call.
unsafe fn bytes<'a>(name: *const c_char, length: usize) -> Result<&'a [u8], Status> {
    if name.is_null() || length == 0 || length > isize::MAX as usize {
        return Err(Status::InvalidArgument);
    }
    // SAFETY: checked above, and the caller guarantees the bytes.
    Ok(unsafe { core::slice::from_raw_parts(name.cast(), length) })
}

/// # Safety
/// Loading must be the live capability of the process, the name readable for its length
/// and a non-null output aligned and writable.
unsafe extern "C" fn library_open(
    loading: *const XilaLoading,
    name: *const c_char,
    length: usize,
    flags: u32,
    library: *mut usize,
) -> Status {
    let result = (|| {
        if flags != 0 || library.is_null() {
            return Err(Status::InvalidArgument);
        }
        // SAFETY: the caller guarantees the name.
        let name = core::str::from_utf8(unsafe { bytes(name, length)? })
            .map_err(|_| Status::InvalidArgument)?;
        let mut owned = String::new();
        owned
            .try_reserve_exact(length)
            .map_err(|_| Status::OutOfMemory)?;
        owned.push_str(name);
        // SAFETY: the interface starts the record of the loader, and the process owner
        // holds the image until all workers have stopped.
        let loading = unsafe { &*loading.cast::<Loading>() };
        // The suspended future owns the name, pending file and provisional mappings.
        stackful::suspend_on_cancellable(loading.open(owned))
    })();
    match result {
        Ok(value) => {
            // SAFETY: checked non-null above; the caller guarantees the output.
            unsafe { library.write(value) };
            Status::Ok
        }
        Err(error) => error,
    }
}

/// # Safety
/// As for [`library_open`].
unsafe extern "C" fn library_symbol(
    loading: *const XilaLoading,
    library: usize,
    name: *const c_char,
    length: usize,
    address: *mut *mut c_void,
) -> Status {
    // SAFETY: the caller guarantees the name.
    let name = match unsafe { bytes(name, length) } {
        Ok(name) if !address.is_null() => name,
        _ => return Status::InvalidArgument,
    };
    // SAFETY: as in `library_open`.
    let handles = unsafe { &*loading.cast::<Loading>() }.handles.borrow();
    let Some(lease) = handles
        .get(library.wrapping_sub(1))
        .and_then(Option::as_ref)
    else {
        return Status::InvalidArgument;
    };
    let Some(function) = lease.lookup(identifier(name)) else {
        return Status::NotFound;
    };
    // SAFETY: checked non-null above; the caller guarantees the output.
    unsafe { address.write(ptr::with_exposed_provenance_mut(function)) };
    Status::Ok
}

/// # Safety
/// Loading must be the live capability of the process.
unsafe extern "C" fn library_close(loading: *const XilaLoading, library: usize) -> Status {
    // SAFETY: as in `library_open`.
    let mut handles = unsafe { &*loading.cast::<Loading>() }.handles.borrow_mut();
    match handles
        .get_mut(library.wrapping_sub(1))
        .and_then(Option::take)
    {
        Some(_) => Status::Ok,
        None => Status::InvalidArgument,
    }
}
