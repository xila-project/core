use super::*;

/// The rules of `std::path` on Unix are the reference.
#[cfg(unix)]
mod standard {
    extern crate std;

    use super::*;

    const PATHS: [&str; 14] = [
        "",
        "/",
        "a",
        "a/",
        "/a",
        "/a/",
        "a/b",
        "/a/b",
        "/a/b/c.txt",
        "/ab",
        "/ab/c",
        "/été/a b:*?\"<>|",
        "..",
        "/a/..",
    ];

    #[test]
    fn the_parts_of_a_path_are_the_standard_ones() {
        for text in PATHS.into_iter().chain(["//a", "/a//b//", "."]) {
            let (path, standard) = (Path::from_str(text), std::path::Path::new(text));
            let name = standard.file_name().map(|name| name.to_str().unwrap());
            assert_eq!(path.get_file_name(), name, "{text:?}");
            assert_eq!(path.is_absolute(), standard.is_absolute(), "{text:?}");
            // The standard comparison ignores the separators at the end.
            let parent = path.go_parent().map(|parent| parent.as_str().as_ref());
            assert_eq!(parent, standard.parent(), "{text:?}");

            let (mut path, mut standard) = (path.join("").unwrap(), standard.to_path_buf());
            assert_eq!(path.pop(), standard.pop(), "{text:?}");
            assert_eq!(std::path::Path::new(path.as_str()), standard, "{text:?}");
            assert_eq!(std::format!("{path}"), path.as_str());
        }
    }

    #[test]
    fn two_paths_are_joined_and_compared_by_component() {
        for first in PATHS {
            for second in PATHS {
                let (path, other) = (Path::from_str(first), Path::from_str(second));
                let standard = std::path::Path::new(first);

                let stripped = path.strip_prefix(other).map(|path| path.as_str().as_ref());
                let expected = standard.strip_prefix(second).ok();
                assert_eq!(stripped, expected, "{first:?} {second:?}");

                // The one difference: an absolute path does not replace the first one.
                let joined = path.join(other);
                assert_eq!(joined.is_none(), other.is_absolute());
                if let Some(joined) = joined {
                    let joined = std::path::Path::new(joined.as_str());
                    assert_eq!(joined, standard.join(second), "{first:?} {second:?}");
                }
            }
        }
    }
}

#[test]
fn a_path_below_a_mount_point_stays_absolute() {
    for (path, mount_point, relative) in [
        ("/", "/", Some("/")),
        ("/a/b", "/", Some("/a/b")),
        ("/a/b", "/a", Some("/b")),
        ("/a/b", "/a/b", Some("/")),
        ("/users2/b", "/users", None),
        ("/a", "/a/b", None),
        ("/a", "", None),
    ] {
        let relative = relative.map(Path::from_str);
        let mount_point = Path::from_str(mount_point);
        assert_eq!(
            Path::from_str(path).strip_prefix_absolute(mount_point),
            relative
        );
    }
}

#[test]
fn only_nul_is_not_valid() {
    assert!(Path::from_str("/a b/c:*?\"<>|\\\n/").is_valid());
    assert!(!Path::from_str("/a\0b").is_valid());
}

#[test]
fn canonicalize_keeps_absolute_paths_absolute_and_relative_paths_relative() {
    for (path, canonical) in [
        ("/home/../home/user/./file.txt", "/home/user/file.txt"),
        ("./home/../home/user/./file.txt", "home/user/file.txt"),
        ("/../b", "/b"),
        ("/./../b/", "/b"),
        ("/..", "/"),
        ("/a/../..", "/"),
        ("/", "/"),
        ("../a", "../a"),
        ("a/../../b", "../b"),
        ("a/..", "."),
        ("..", ".."),
        (".", "."),
    ] {
        assert_eq!(PathOwned::from(path).canonicalize().as_str(), canonical);
    }
}
