#![no_std]

#[unsafe(no_mangle)]
pub extern "C" fn library_version() -> u32 {
    (xila_sys::XILA_VERSION_MAJOR << 16) | xila_sys::XILA_VERSION_MINOR
}
