/// Rounds `size` in bytes up to a multiple of `page_size` in bytes.
///
/// Returns `None` if `page_size` is zero or is not a power of two, or if
/// the result exceeds `usize::MAX`.
pub const fn round_to_page_size(size: usize, page_size: usize) -> Option<usize> {
    if !page_size.is_power_of_two() {
        return None;
    }

    size.checked_next_multiple_of(page_size)
}

#[cfg(test)]
mod tests {
    use super::round_to_page_size;

    #[test]
    fn rounds_up_to_a_page_boundary() {
        assert_eq!(round_to_page_size(0, 2), Some(0));
        assert_eq!(round_to_page_size(1, 2), Some(2));
        assert_eq!(round_to_page_size(usize::MAX - 1, 2), Some(usize::MAX - 1));
        assert_eq!(round_to_page_size(usize::MAX, 1), Some(usize::MAX));
    }

    #[test]
    fn rejects_invalid_page_sizes_and_overflow() {
        assert_eq!(round_to_page_size(1, 0), None);
        assert_eq!(round_to_page_size(1, 3), None);
        assert_eq!(round_to_page_size(usize::MAX, 2), None);
    }
}
