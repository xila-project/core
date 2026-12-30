//! C `vsnprintf` and `snprintf` for targets without a C library.
//!
//! The formatter is C code (`c/format.c` and eyalroz/printf in `c/printf/`),
//! compiled by `build.rs`. It has no Rust interface: LVGL (through
//! `graphics`' `lv_snprintf` and `lv_vsnprintf`) and WAMR call it by its C
//! names. The tests call the same formatter through `c_support_snprintf`,
//! which every target compiles, to check the configuration that `build.rs`
//! selects.

#[cfg(test)]
mod tests {
    extern crate std;

    use core::ffi::{CStr, c_char, c_int, c_long, c_longlong, c_uint, c_ulong, c_ulonglong};
    use core::ptr::null_mut;
    use std::string::String;

    unsafe extern "C" {
        fn c_support_snprintf(
            buffer: *mut c_char,
            count: usize,
            format: *const c_char,
            ...
        ) -> c_int;
    }

    /// Formats into a 64-byte buffer and returns the text and the length.
    macro_rules! formatted {
        ($format:expr $(, $argument:expr)*) => {{
            let mut buffer = [0 as c_char; 64];
            let length = unsafe {
                c_support_snprintf(buffer.as_mut_ptr(), buffer.len(), $format.as_ptr() $(, $argument)*)
            };
            let text = unsafe { CStr::from_ptr(buffer.as_ptr()) };
            (String::from(text.to_str().unwrap()), length)
        }};
    }

    #[cfg_attr(miri, ignore = "Miri cannot call the C formatter")]
    #[test]
    fn conversions_of_lvgl_and_wamr() {
        assert_eq!(formatted!(c"%d", -42 as c_int).0, "-42");
        assert_eq!(formatted!(c"%u", 42 as c_uint).0, "42");
        assert_eq!(formatted!(c"%s/%s", c"a".as_ptr(), c"b".as_ptr()).0, "a/b");
        assert_eq!(formatted!(c"%c%c", b'o' as c_int, b'k' as c_int).0, "ok");
        assert_eq!(formatted!(c"%zu", 7usize).0, "7");
        assert_eq!(formatted!(c"%zd", -7isize).0, "-7");
        assert_eq!(formatted!(c"%ld", -8 as c_long).0, "-8");
        assert_eq!(formatted!(c"%lu", 8 as c_ulong).0, "8");
        assert_eq!(formatted!(c"[%-4lu]", 7 as c_ulong).0, "[7   ]");
        assert_eq!(
            formatted!(c"%02x %02X %x", 10 as c_uint, 171 as c_uint, 255 as c_uint).0,
            "0a AB ff"
        );
        assert_eq!(
            formatted!(c"%llu", c_ulonglong::MAX).0,
            "18446744073709551615"
        );
        assert_eq!(
            formatted!(c"%lld", c_longlong::MIN).0,
            "-9223372036854775808"
        );
        assert_eq!(
            formatted!(c"%llX", 0xDEAD_BEEF_0000_0001u64 as c_ulonglong).0,
            "DEADBEEF00000001"
        );
        // eyalroz/printf pads a pointer to its full width.
        let digits = 2 * size_of::<usize>();
        assert_eq!(
            formatted!(c"%p", 0x1234usize as *const u8).0,
            std::format!("0x{:0digits$x}", 0x1234)
        );
        assert_eq!(formatted!(c"100%%").0, "100%");
    }

    #[cfg_attr(miri, ignore = "Miri cannot call the C formatter")]
    #[test]
    fn length_query_and_truncation() {
        // LVGL measures the text first (`lv_text_set_text_vfmt`).
        let length = unsafe { c_support_snprintf(null_mut(), 0, c"%d".as_ptr(), 12345 as c_int) };
        assert_eq!(length, 5);

        let mut buffer = [0x55 as c_char; 4];
        let length = unsafe {
            c_support_snprintf(
                buffer.as_mut_ptr(),
                buffer.len(),
                c"%s".as_ptr(),
                c"abcdef".as_ptr(),
            )
        };
        assert_eq!(length, 6);
        assert_eq!(unsafe { CStr::from_ptr(buffer.as_ptr()) }, c"abc");
    }
}
