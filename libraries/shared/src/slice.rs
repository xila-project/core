/// Reinterpret a byte slice as a slice of `T`.
///
/// Return `None` and log a warning if the start address is not aligned for `T` or if the length is
/// not a multiple of the size of `T`. Otherwise return the slice without a copy.
///
/// The caller must make sure that every bit pattern is a valid `T`.
pub fn align_slice_to<T>(data: &[u8]) -> Option<&[T]> {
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
