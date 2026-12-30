use abi_application::{Status, XILA_LIFECYCLE_FINALIZE, XilaLifecycle};
use core::{ops::Range, ptr, ptr::NonNull};

/// A constructor or a finalizer of the image.
type Function = unsafe extern "C" fn();

#[derive(Clone, Copy)]
struct Array {
    start: *const usize,
    count: usize,
}

impl Array {
    unsafe fn call(self, index: usize) {
        // The alignment of the image can be smaller than a word.
        // SAFETY: the caller gives the index of a slot, and the loader verified the slots.
        let address = unsafe { self.start.add(index).read_unaligned() };
        // The loader writes each slot as an integer, so the pointer takes the exposed
        // provenance of the code. A transmute of the integer gives a pointer without one.
        let code = ptr::with_exposed_provenance::<()>(address);
        // SAFETY: the loader verified that the address is in the code of the image and is
        // not zero.
        let function = unsafe { core::mem::transmute::<*const (), Function>(code) };
        // SAFETY: the entries of these arrays are functions without arguments or a result.
        unsafe { function() };
    }
}

#[repr(C)]
pub(crate) struct Lifecycle {
    interface: XilaLifecycle,
    arrays: [Array; 3],
}

impl Lifecycle {
    pub(crate) fn new(base: NonNull<u8>, ranges: &[Range<usize>; 3]) -> Self {
        Self {
            interface: XilaLifecycle { run: run_arrays },
            arrays: core::array::from_fn(|index| {
                let range = &ranges[index];
                Array {
                    start: base.as_ptr().wrapping_add(range.start).cast(),
                    count: range.len() / size_of::<usize>(),
                }
            }),
        }
    }

    pub(crate) fn interface(&self) -> *const XilaLifecycle {
        if self.arrays.iter().all(|array| array.count == 0) {
            ptr::null()
        } else {
            // A pointer to the whole record: `run_arrays` reads more than the
            // first field.
            ptr::from_ref(self).cast()
        }
    }
}

unsafe extern "C" fn run_arrays(lifecycle: *const XilaLifecycle, flags: u32) -> Status {
    if flags & !XILA_LIFECYCLE_FINALIZE != 0 {
        return Status::InvalidArgument;
    }
    // POSIX exit can longjmp from a constructor or finalizer. Keep this frame free of
    // values that need Drop.
    // SAFETY: the callback lives at offset zero in the loader's lifecycle record.
    let [preinitialize, initialize, finalize_array] =
        unsafe { (*lifecycle.cast::<Lifecycle>()).arrays };
    if flags == XILA_LIFECYCLE_FINALIZE {
        for index in (0..finalize_array.count).rev() {
            // SAFETY: the index is less than the count, and the image stays loaded.
            unsafe { finalize_array.call(index) };
        }
    } else {
        for array in [preinitialize, initialize] {
            for index in 0..array.count {
                // SAFETY: as above.
                unsafe { array.call(index) };
            }
        }
    }
    Status::Ok
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use core::cell::Cell;

    std::thread_local! {
        static CALLS: Cell<usize> = const { Cell::new(0) };
    }

    unsafe extern "C" fn initialize() {
        CALLS.set(CALLS.get() + 1);
    }

    unsafe extern "C" fn finalize() {
        CALLS.set(CALLS.get() + 10);
    }

    #[test]
    fn the_interface_runs_the_arrays_of_the_record() {
        // Integers, as the loader writes them.
        let slots = [
            initialize as Function as usize,
            finalize as Function as usize,
        ];
        let base = NonNull::from(&slots).cast::<u8>();
        let word = size_of::<usize>();
        let lifecycle = Lifecycle::new(base, &[0..0, 0..word, word..2 * word]);
        let interface = lifecycle.interface();
        assert!(!interface.is_null());

        let run = lifecycle.interface.run;

        // SAFETY: the interface belongs to `lifecycle`, and each slot of
        // `slots` holds the address of a function of the type of the array.
        assert_eq!(unsafe { run(interface, 0) }, Status::Ok);
        assert_eq!(CALLS.get(), 1);
        // SAFETY: as above.
        assert_eq!(
            unsafe { run(interface, XILA_LIFECYCLE_FINALIZE) },
            Status::Ok
        );
        assert_eq!(CALLS.get(), 11);
        // SAFETY: as above.
        assert_eq!(unsafe { run(interface, 2) }, Status::InvalidArgument);
        assert_eq!(CALLS.get(), 11);

        let empty = Lifecycle::new(base, &[0..0, 0..0, 0..0]);
        assert!(empty.interface().is_null());
    }
}
