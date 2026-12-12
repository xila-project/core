//! C library names for targets without a C library (`cfg(freestanding)`).
//!
//! The C libraries that Xila links (LVGL, LittleFS, WAMR) call these by their
//! C names. One definition of each serves all of them
//! (xila-project/core#1219):
//!
//! - `tinyrlibc`: `strcpy`, `strchr`, `strspn` and `strcspn` (LittleFS),
//!   `strcmp`, `abs` and `qsort` (WAMR), and `strlen` (WAMR and the ESP
//!   radio libraries);
//! - musl (`c/musl/`, compiled by `build.rs`): `bsearch` and `strtok_r`;
//! - `c/format.c`: `vsnprintf` and `snprintf` (see [`crate::format`]);
//! - this module: `abort`.
//!
//! The memory functions (`memcpy`, `memset`, `memmove`, `memcmp`) come from
//! `compiler_builtins` or from the ESP ROM.
//!
//! The ESP ROM linker scripts of `esp-rom-sys` assign some of these names to
//! ROM functions, for example `strcpy` on the ESP32-S3, ESP32-C6 and ESP32-P4.
//! The linker script wins and the Rust definition is discarded. Names that
//! the ROM only offers with `PROVIDE` (`strcmp` and `strchr` on the ESP32 and
//! ESP32-S3) use the definition of this crate.
//!
//! On hosted targets the system C library provides all of them, and this
//! module is empty.

// Link `tinyrlibc` for its exported C functions: nothing calls it from Rust.
#[cfg(freestanding)]
extern crate tinyrlibc;

/// Ends the program when C code calls `abort`, for example a failed WAMR
/// assertion, through the Rust panic handler.
#[cfg(freestanding)]
#[unsafe(no_mangle)]
extern "C" fn abort() -> ! {
    panic!("C code called abort")
}
