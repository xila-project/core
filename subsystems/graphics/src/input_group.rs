use alloc::{alloc::alloc, boxed::Box};
use core::{alloc::Layout, cell::UnsafeCell, num::NonZeroU32, ptr::NonNull};
use lvgl_rust::Lvgl;

use crate::{Error, Result, lvgl};

type Identifier = NonZeroU32;

struct Entry {
    identifier: Identifier,
    group: NonNull<lvgl::lv_group_t>,
    next: Option<Box<Entry>>,
}

struct Registry {
    last: u32,
    first: Option<Box<Entry>>,
}

struct Groups(UnsafeCell<Registry>);

// SAFETY: all registry access holds the graphics lock. No registry borrow spans an LVGL call.
unsafe impl Sync for Groups {}

static GROUPS: Groups = Groups(UnsafeCell::new(Registry {
    last: 0,
    first: None,
}));

/// A group that Core can identify after a modal releases its input devices.
///
/// Use the raw pointer for LVGL operations other than deletion. Call
/// [`Self::delete`] in a graphics session to release the group.
#[must_use]
pub struct InputGroup {
    identifier: Identifier,
    group: NonNull<lvgl::lv_group_t>,
}

impl InputGroup {
    /// Create a group in the current graphics session.
    pub fn create(_session: &mut Lvgl) -> Result<Self> {
        // SAFETY: the session holds the graphics lock.
        unsafe { Self::create_locked() }
    }

    pub fn as_ptr(&self) -> *mut lvgl::lv_group_t {
        self.group.as_ptr()
    }

    /// Remove the group from the registry and delete it from LVGL.
    pub fn delete(self, _session: &mut Lvgl) {
        // SAFETY: the session holds the graphics lock.
        unsafe { self.delete_locked() };
    }

    pub(crate) unsafe fn create_locked() -> Result<Self> {
        unsafe {
            let registry = GROUPS.0.as_mut_unchecked();
            let identifier = registry
                .last
                .checked_add(1)
                .and_then(NonZeroU32::new)
                .ok_or(Error::NotAvailable)?;
            registry.last = identifier.get();

            let allocation = NonNull::new(alloc(Layout::new::<Entry>()).cast::<Entry>())
                .ok_or(Error::OutOfMemory)?;
            let Some(group) = NonNull::new(lvgl::lv_group_create()) else {
                alloc::alloc::dealloc(allocation.as_ptr().cast(), Layout::new::<Entry>());
                return Err(Error::OutOfMemory);
            };

            let registry = GROUPS.0.as_mut_unchecked();
            allocation.as_ptr().write(Entry {
                identifier,
                group,
                next: registry.first.take(),
            });
            registry.first = Some(Box::from_non_null(allocation));
            Ok(Self { identifier, group })
        }
    }

    pub(crate) unsafe fn delete_locked(self) {
        let mut link = unsafe { &mut GROUPS.0.as_mut_unchecked().first };
        while let Some(entry) = link {
            if entry.identifier == self.identifier {
                let mut removed = link.take().expect("group entry exists");
                *link = removed.next.take();
                // SAFETY: this entry owned the live group. Unlink it before callbacks run.
                unsafe { lvgl::lv_group_delete(removed.group.as_ptr()) };
                return;
            }
            link = &mut link.as_mut().expect("group entry exists").next;
        }
    }
}

/// Delete groups left by their owners before LVGL shuts down.
pub(crate) fn delete_all(_session: &mut Lvgl) {
    loop {
        // SAFETY: the session holds the graphics lock.
        let first = unsafe { &mut GROUPS.0.as_mut_unchecked().first };
        let Some(mut entry) = first.take() else {
            return;
        };
        *first = entry.next.take();
        // SAFETY: the entry owned the live group.
        unsafe { lvgl::lv_group_delete(entry.group.as_ptr()) };
    }
}

#[cfg(any(feature = "file_browser", feature = "modal_dialog"))]
#[derive(Clone, Copy)]
pub(crate) enum SavedGroup {
    Unassigned,
    Default,
    Managed(Identifier),
}

#[cfg(any(feature = "file_browser", feature = "modal_dialog"))]
impl SavedGroup {
    /// Save a group identity under the graphics lock.
    pub(crate) unsafe fn capture(group: *mut lvgl::lv_group_t) -> Self {
        if group.is_null() {
            return Self::Unassigned;
        }
        let mut entry = unsafe { GROUPS.0.as_ref_unchecked().first.as_deref() };
        while let Some(current) = entry {
            if current.group.as_ptr() == group {
                return Self::Managed(current.identifier);
            }
            entry = current.next.as_deref();
        }
        Self::Default
    }

    /// Resolve the saved identity under the graphics lock.
    pub(crate) unsafe fn resolve(self) -> *mut lvgl::lv_group_t {
        unsafe {
            match self {
                Self::Unassigned => return core::ptr::null_mut(),
                Self::Default => (),
                Self::Managed(identifier) => {
                    let mut entry = GROUPS.0.as_ref_unchecked().first.as_deref();
                    while let Some(current) = entry {
                        if current.identifier == identifier {
                            return current.group.as_ptr();
                        }
                        entry = current.next.as_deref();
                    }
                }
            }
            lvgl::lv_group_get_default()
        }
    }
}
