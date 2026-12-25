//! The string functions that Core gives to LVGL.
//!
//! This is not a unit test: the test build of the crate also links the crate that its
//! development dependencies use, so two copies of each exported function exist there.
#![cfg(target_os = "linux")]

testing_support::instantiate_global_allocator!();

use core::ffi::c_char;
use graphics as _;

unsafe extern "C" {
    fn lv_strlcpy(destination: *mut c_char, source: *const c_char, size: usize) -> usize;
}

/// Copies "Xila" to a buffer of 8 bytes and tells the function its `size`.
fn copy(size: usize) -> ([u8; 8], usize) {
    let mut buffer = [b'#'; 8];
    // SAFETY: The source is a C string, and each `size` is at most 8.
    let length = unsafe { lv_strlcpy(buffer.as_mut_ptr().cast(), c"Xila".as_ptr(), size) };
    (buffer, length)
}

#[test]
fn a_bounded_copy_fits_or_is_cut_and_always_has_an_end() {
    assert_eq!(copy(8), (*b"Xila\0###", 4));
    assert_eq!(copy(5), (*b"Xila\0###", 4));
    assert_eq!(copy(4), (*b"Xil\0####", 4));
    assert_eq!(copy(1), (*b"\0#######", 4));
    assert_eq!(copy(0), (*b"########", 4));
}
