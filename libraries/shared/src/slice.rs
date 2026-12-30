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
}
