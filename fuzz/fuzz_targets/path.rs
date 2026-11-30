#![no_main]

use file_system::{Component, Path, PathOwned};
use libfuzzer_sys::fuzz_target;

// Path parsing and normalization on guest-supplied path text, as the Wasm
// host's `path_open` passes it to the virtual file system. The input is two
// paths separated by the first NUL byte.
fuzz_target!(|data: &[u8]| {
    let Ok(text) = core::str::from_utf8(data) else {
        return;
    };
    let (first, second) = text.split_once('\0').unwrap_or((text, ""));
    for text in [first, second] {
        exercise(Path::new(text));
        if let Some(owned) = PathOwned::new(text.to_owned()) {
            assert!(
                owned.is_valid(),
                "PathOwned::new accepted an invalid path {text:?}"
            );
            exercise_owned(owned);
        }
    }
    let (first, second) = (Path::new(first), Path::new(second));
    let _ = first.join(second);
    let _ = first.append(second.as_str());
    let _ = first.strip_prefix(second);
    let _ = first.strip_prefix_absolute(second);
    let _ = first.strip_suffix(second);
    let _ = first.set_extension(second.as_str());
    let _ = first
        .get_components()
        .strip_prefix(&second.get_components())
        .map(Iterator::count);
    let _ = first
        .get_components()
        .get_common_components(second.get_components());
});

fn exercise(path: &Path) {
    let _ = (
        path.is_valid(),
        path.is_absolute(),
        path.is_root(),
        path.is_canonical(),
    );
    let _ = (
        path.get_file_prefix(),
        path.get_file_name(),
        path.get_extension(),
    );
    let mut parent = path.go_parent();
    let mut steps = 0;
    while let Some(current) = parent {
        assert!(current.get_length() < path.get_length() || current.is_empty());
        steps += 1;
        assert!(steps <= path.get_length() + 1, "go_parent does not end");
        parent = current.go_parent();
    }
    let _ = path.get_components().count();
    let _ = path.get_components().rev().count();
}

fn exercise_owned(path: PathOwned) {
    let _ = path.get_extension();
    let _ = path.get_file_name();
    let _ = path.get_relative_to(&PathOwned::root());
    let mut parent = path.clone();
    parent.revert_parent_directory();
    assert!(parent.get_length() <= path.get_length());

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
    for component in canonical.get_components().skip(usize::from(absolute)) {
        match component {
            Component::Parent if leading_parents => {}
            Component::Normal(_) => leading_parents = false,
            _ => panic!("component {component:?} left in canonical path {canonical:?}"),
        }
    }
}
