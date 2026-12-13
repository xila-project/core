/// The text that replaces each invalid byte sequence.
///
/// The terminal font (Unscii) has no glyph for U+FFFD, the Unicode replacement
/// character. It has a glyph for `?` in every build. A new glyph for U+FFFD
/// costs 96 bytes of flash (issue #981).
const REPLACEMENT: &str = "?";

/// Splits `bytes` into non-empty UTF-8 text chunks without allocation.
///
/// The iterator yields each maximal valid prefix as a borrowed chunk. It yields
/// `?` for each invalid sequence. The sequences are those that
/// `String::from_utf8_lossy` replaces with U+FFFD. The iterator never yields an
/// empty chunk, so a consumer that stops at the first empty chunk does not lose
/// input.
///
/// An incomplete sequence at the end of `bytes` counts as invalid. The iterator
/// keeps no state between two calls, so a caller that receives a character in
/// two parts sees one `?` for each part.
pub fn utf8_chunks(bytes: &[u8]) -> impl Iterator<Item = &str> {
    let mut chunks = bytes.utf8_chunks();
    let mut replacement_pending = false;

    core::iter::from_fn(move || {
        loop {
            if core::mem::take(&mut replacement_pending) {
                return Some(REPLACEMENT);
            }

            let chunk = chunks.next()?;
            replacement_pending = !chunk.invalid().is_empty();
            if !chunk.valid().is_empty() {
                return Some(chunk.valid());
            }
        }
    })
}

#[cfg(test)]
mod tests {
    extern crate alloc;

    use super::*;
    use alloc::{string::String, vec::Vec};

    fn collect(bytes: &[u8]) -> Vec<&str> {
        utf8_chunks(bytes).collect()
    }

    #[test]
    fn empty_input_yields_nothing() {
        assert!(collect(b"").is_empty());
    }

    #[test]
    fn valid_input_is_one_chunk() {
        assert_eq!(collect("héllo ✓".as_bytes()), ["héllo ✓"]);
    }

    #[test]
    fn an_invalid_first_byte_does_not_end_the_iteration() {
        assert_eq!(collect(b"\xFFabc"), ["?", "abc"]);
    }

    #[test]
    fn an_invalid_sequence_after_a_valid_prefix_leaves_a_marker() {
        assert_eq!(collect(b"ab\xFFcd"), ["ab", "?", "cd"]);
    }

    #[test]
    fn each_invalid_sequence_has_its_own_marker() {
        assert_eq!(collect(b"\xFF\xFFa\xC0\x80"), ["?", "?", "a", "?", "?"]);
    }

    #[test]
    fn a_truncated_character_at_the_end_is_replaced() {
        // The first two bytes of the three-byte character U+2713.
        assert_eq!(collect(b"ok\xE2\x9C"), ["ok", "?"]);
        assert_eq!(collect(b"\xE2\x9C"), ["?"]);
    }

    #[test]
    fn no_chunk_is_empty() {
        let mut bytes = [0u8; 256];
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = (index * 7) as u8;
        }
        assert!(utf8_chunks(&bytes).all(|chunk| !chunk.is_empty()));
    }

    #[test]
    fn the_chunks_join_to_the_lossy_conversion() {
        let mut bytes = [0u8; 256];
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = (index * 7 + index / 3) as u8;
        }
        let joined: String = utf8_chunks(&bytes).collect();
        assert_eq!(
            joined,
            String::from_utf8_lossy(&bytes).replace('\u{FFFD}', "?")
        );
    }
}
