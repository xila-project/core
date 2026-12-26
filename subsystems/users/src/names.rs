//! Account name rules shared by every account store.

/// Longest accepted user name, in bytes (the same limit as Linux `useradd`).
pub const MAXIMUM_USER_NAME_LENGTH: usize = 32;

/// Name of the group whose members may use `sudo` for system changes.
pub const SUDO_GROUP_NAME: &str = "sudo";

/// Start of the user name of a packaged service. The package identifier follows it.
/// The name of an account has no period, so it cannot start like this.
pub const SERVICE_NAME_PREFIX: &str = "service.";

/// Identifier of the group whose members may use `sudo` for system changes.
pub const SUDO_GROUP_IDENTIFIER: crate::GroupIdentifier = crate::GroupIdentifier::new(27);

/// Whether `name` may be given to a new or renamed account.
///
/// A user name becomes the final component of its account record path and of
/// its default home (`/users/<name>`), so the accepted set is deliberately
/// small: an ASCII letter followed by at most 31 ASCII letters, digits, `_` or
/// `-`. This rejects empty and overlong names, `/`, `.` and `..`, NUL and
/// control characters, whitespace and non-ASCII text. The leading letter also
/// keeps a name from colliding with the numeric `/users/<identifier>` homes of
/// accounts created before homes were named after users.
///
/// Names are case-sensitive. Existing accounts are not revalidated when they
/// are loaded, so older names keep working.
pub fn is_valid_user_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    name.len() <= MAXIMUM_USER_NAME_LENGTH
        && first.is_ascii_alphabetic()
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_documented_character_set() {
        for name in ["a", "administrator", "Alice", "build_bot-2", "z0"] {
            assert!(is_valid_user_name(name), "{name}");
        }
        assert!(is_valid_user_name(&"a".repeat(MAXIMUM_USER_NAME_LENGTH)));
    }

    #[test]
    fn rejects_names_that_could_escape_or_collide() {
        for name in [
            "",
            ".",
            "..",
            ".hidden",
            "a/b",
            "/",
            "../root",
            "a\0b",
            "a\nb",
            "tab\t",
            "with space",
            "1000",
            "0",
            "-option",
            "_private",
            "a.b",
            "é",
            "naïve",
        ] {
            assert!(!is_valid_user_name(name), "{name:?}");
        }
        assert!(!is_valid_user_name(
            &"a".repeat(MAXIMUM_USER_NAME_LENGTH + 1)
        ));
    }
}
