use crate::PlainData;

/// Reinterpret a byte slice as a slice of `T`.
///
/// Return `None` and log a warning if the start address is not aligned for `T` or if the length is
/// not a multiple of the size of `T`. Otherwise return the slice without a copy.
pub fn align_slice_to<T: PlainData>(data: &[u8]) -> Option<&[T]> {
    // SAFETY: each bit pattern is a valid `T`, as `PlainData` requires.
    let (prefix, aligned, suffix) = unsafe { data.align_to::<T>() };

    if prefix.is_empty() && suffix.is_empty() {
        Some(aligned)
    } else {
        log::warning!(
            "Slice alignment failed: prefix size {}, suffix size {}",
            prefix.len(),
            suffix.len()
        );
        None
    }
}

/// Overwrite `data` with zeroes in place.
///
/// Every byte is written with a volatile write and the writes end with a
/// sequential-consistency compiler fence, so the compiler cannot remove the
/// clearing. Use this to clear a secret, for example a password hash buffer or
/// a hasher state, before its memory is released. Clearing happens in place: no
/// extra copy and no extra RAM.
///
/// Only call this on plain data: no pointers and no drop glue that the
/// overwrite would break. If the value has drop glue, take it out of its place
/// first with [`core::mem::replace`] and clear the taken-out value.
pub fn wipe_bytes(data: &mut [u8]) {
    for byte in data.iter_mut() {
        // SAFETY: `byte` is a mutable reference to one byte of `data`, so the
        // pointer is aligned, in bounds and valid for writes.
        unsafe { core::ptr::write_volatile(byte, 0) };
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn align_slice_to_accepts_only_whole_aligned_values() {
        #[repr(align(2))]
        struct Aligned([u8; 5]);
        let data = Aligned([1, 1, 2, 2, 3]);

        assert_eq!(
            align_slice_to::<u16>(&data.0[..4]),
            Some(&[0x0101, 0x0202][..])
        );
        // A rest after the last value, then a start that is not aligned.
        assert_eq!(align_slice_to::<u16>(&data.0[..3]), None);
        assert_eq!(align_slice_to::<u16>(&data.0[1..]), None);
    }

    #[test]
    fn wipe_bytes_clears_the_whole_slice() {
        let mut data = [0xAB_u8; 64];
        wipe_bytes(&mut data);
        assert_eq!(data, [0_u8; 64]);
    }

    #[test]
    fn wipe_bytes_clears_an_empty_slice() {
        let mut data: [u8; 0] = [];
        wipe_bytes(&mut data);
        assert_eq!(data, []);
    }
}
