#![no_main]

use file_system::{Path, PathOwned};
use libfuzzer_sys::fuzz_target;

// Path parsing and normalization on guest-supplied path text, as the Wasm
// host's `path_open` passes it to the virtual file system. The input is two
// paths separated by the first NUL byte. `std::path` is the reference.
fuzz_target!(|data: &[u8]| {
    let Ok(text) = core::str::from_utf8(data) else {
        return;
    };
    let (first, second) = text.split_once('\0').unwrap_or((text, ""));
    for text in [first, second] {
        exercise(text);
        canonicalize(text.into());
    }
    let (path, other) = (Path::new(first), Path::new(second));
    let standard = std::path::Path::new(first);
    match path.join(other) {
        Some(joined) => assert_eq!(standard.join(second), std::path::Path::new(joined.as_str())),
        None => assert!(other.is_absolute()),
    }
    let _ = path.strip_prefix_absolute(other);
    let stripped = path.strip_prefix(other).map(Path::as_str);
    // Only the text of the path with each component once is the same as the standard.
    if is_plain(first) && is_plain(second) {
        let standard = standard.strip_prefix(second).ok();
        assert_eq!(stripped.map(std::path::Path::new), standard);
    }
});

/// Whether a path has no `.` component and no repeated separator.
fn is_plain(path: &str) -> bool {
    !path.contains("//") && !path.split('/').any(|component| component == ".")
}

fn exercise(text: &str) {
    let path = Path::new(text);
    let standard = std::path::Path::new(text);
    let _ = (path.is_valid(), path.is_root());
    assert_eq!(path.is_absolute(), standard.is_absolute());
    if is_plain(text) {
        let name = standard.file_name().map(|name| name.to_str().unwrap());
        assert_eq!(path.get_file_name(), name);
        let parent = path.go_parent().map(|parent| parent.as_str().as_ref());
        assert_eq!(parent, standard.parent());
    }
    let mut parent = PathOwned::from(text);
    let mut steps = 0;
    while parent.pop() {
        steps += 1;
        assert!(steps <= path.get_length(), "the parents do not end");
    }
}

fn canonicalize(path: PathOwned) {
    let absolute = path.is_absolute();
    let canonical = path.canonicalize();
    assert_eq!(
        canonical.is_absolute(),
        absolute,
        "canonicalize changed the kind of path into {canonical:?}"
    );
    if canonical.is_root() || canonical.as_str() == "." {
        return;
    }
    let mut leading_parents = !absolute;
    for component in canonical.as_str()[usize::from(absolute)..].split('/') {
        match component {
            ".." if leading_parents => {}
            "" | "." | ".." => {
                panic!("component {component:?} left in canonical path {canonical:?}")
            }
            _ => leading_parents = false,
        }
    }
}
