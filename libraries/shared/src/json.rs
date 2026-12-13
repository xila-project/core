/// The top-level object counts as one level. Group records and SNTP
/// configurations also contain a list. See Core #987.
pub const MAXIMUM_NESTING_DEPTH: usize = 2;

/// Check the depth of arrays and objects, including inside unknown fields.
///
/// Brackets and braces inside strings do not count. The JSON parser still
/// checks syntax. This check allocates no memory.
pub fn has_supported_nesting(text: &str) -> bool {
    let mut depth = 0_usize;
    let mut in_string = false;
    let mut escaped = false;
    for byte in text.bytes() {
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'[' | b'{' => {
                depth += 1;
                if depth > MAXIMUM_NESTING_DEPTH {
                    return false;
                }
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::has_supported_nesting;

    #[test]
    fn counts_open_arrays_and_objects() {
        assert!(has_supported_nesting(r#"{"array":[],"object":{}}"#));
        assert!(!has_supported_nesting(r#"{"array":[{}]}"#));
        assert!(!has_supported_nesting(r#"{"object":{"array":[]}}"#));
    }

    #[test]
    fn ignores_brackets_after_an_escaped_quote_until_the_string_ends() {
        assert!(has_supported_nesting(
            r#"{"array":["\"{{[","ends with \\"],"object":{}}"#
        ));
        assert!(!has_supported_nesting(
            r#"{"text":"ends with \\","array":[[]]}"#
        ));
    }
}
