/// Home of the built-in root account, which has no account record.
pub const ROOT_HOME: &str = "/users/root";

/// Whether `home` is an acceptable recorded home: a single entry directly
/// below `/users`, such as `/users/alice` or the `/users/1000` of an older
/// account. The entry may not be `.` or `..`, nor contain `/`, NUL or control
/// characters, and is at most 255 bytes long.
pub fn is_valid_user_home(home: &str) -> bool {
    let Some(entry) = home.strip_prefix("/users/") else {
        return false;
    };
    !entry.is_empty()
        && entry.len() <= 255
        && !matches!(entry, "." | "..")
        && !entry
            .chars()
            .any(|character| character == '/' || character.is_control())
}

#[cfg(test)]
mod tests {
    use super::{ROOT_HOME, is_valid_user_home};

    #[test]
    fn homes_are_single_entries_below_users() {
        for home in ["/users/alice", "/users/1000", ROOT_HOME] {
            assert!(is_valid_user_home(home), "{home}");
        }
        for home in [
            "",
            "/users",
            "/users/",
            "/users/.",
            "/users/..",
            "/users/a/b",
            "/users/a/",
            "/users/a\0",
            "/users/a\n",
            "/system/users/alice",
            "users/alice",
            "/usersalice",
        ] {
            assert!(!is_valid_user_home(home), "{home:?}");
        }
    }
}
