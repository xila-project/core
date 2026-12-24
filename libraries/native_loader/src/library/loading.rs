//! Optional capability appended to the host-owned startup block.
use super::{Lease, LibraryStore};
use crate::elf::linking::identifier;
use alloc::{string::String, vec::Vec};
use core::cell::RefCell;

#[repr(C)]
pub(crate) struct Loading {
    call: unsafe extern "C" fn(*const Loading, usize, *const u8, usize) -> usize,
    store: &'static LibraryStore,
    handles: RefCell<Vec<Option<Lease>>>,
}

impl Loading {
    pub(crate) fn new(store: &'static LibraryStore) -> Self {
        Self {
            call,
            store,
            handles: RefCell::new(Vec::new()),
        }
    }

    async fn open(&self, name: String) -> Option<usize> {
        let task = self
            .store
            .files
            .task_manager()
            .try_get_current_task_identifier()
            .await
            .ok()?;
        let mut budget = self.store.limit;
        let lease = self
            .store
            .open(task, &name, true, &[], &mut budget)
            .await
            .ok()?;
        // Never hold the handle table across a suspension. Other threads
        // in this process can open and close handles while the file loads.
        let mut handles = self.handles.borrow_mut();
        if let Some(index) = handles.iter().position(Option::is_none) {
            handles[index] = Some(lease);
            return Some(index + 1);
        }
        handles.try_reserve(1).ok()?;
        handles.push(Some(lease));
        Some(handles.len())
    }
}

/// A zero handle selects open. A null name selects close. Otherwise look up a function.
/// The SDK supplies a live capability and a readable name for the duration of the call.
unsafe extern "C" fn call(
    loading: *const Loading,
    handle: usize,
    name: *const u8,
    length: usize,
) -> usize {
    // SAFETY: the process owner holds the image until all workers have stopped.
    let loading = unsafe { &*loading };
    if name.is_null() {
        let mut handles = loading.handles.borrow_mut();
        return usize::from(
            handles
                .get_mut(handle.wrapping_sub(1))
                .and_then(Option::take)
                .is_some(),
        );
    }
    if length == 0 || length > isize::MAX as usize {
        return 0;
    }
    // SAFETY: the SDK passes the bytes up to the terminating zero.
    let name = unsafe { core::slice::from_raw_parts(name, length) };
    if handle != 0 {
        return loading
            .handles
            .borrow()
            .get(handle - 1)
            .and_then(Option::as_ref)
            .and_then(|lease| lease.lookup(identifier(name)))
            .unwrap_or(0);
    }
    let Ok(name) = core::str::from_utf8(name) else {
        return 0;
    };
    let mut owned = String::new();
    if owned.try_reserve_exact(length).is_err() {
        return 0;
    }
    owned.push_str(name);
    // The suspended future owns the name, pending file and provisional mappings.
    stackful::suspend_on_cancellable(loading.open(owned)).unwrap_or(0)
}
