# 0474. Follow the rules of the standard path type

- Status: Accepted
- Date: 2026-12-29
- Source: Recorded ([workspace #21](https://github.com/xila-project/workspace/issues/21))
- Crates: `xila-file-system`, `xila-virtual-file-system`
- Review trigger: `core` gets a path type, or a file system cannot store a name that the rules permit.

## Context

`core` has no path type, so `file_system` has `Path` and `PathOwned`. Some of their rules were those of another system. A path with a space or one of `: * ? " < > |` was not valid. Each lookup of the virtual file system checked this, but `Path::from_str` and `Path::new` did not, so the same name was valid in one place and refused in another. `strip_prefix` compared text, so `/users` was a prefix of `/users2`. Two functions with the same name gave different results.

## Decision

`Path` and `PathOwned` have the rules of `std::path` on Unix. The tests and a fuzz target compare them with the standard type. There are these differences:

- A path is UTF-8 text, and only NUL is not valid. The check in each lookup of the virtual file system now refuses only NUL.
- Two paths are equal when their text is equal.
- A `.` at the end is a component. The file name of `a/.` is `None` and its parent is `a`. The standard functions ignore this component: they give `a` and the empty path.
- `join` refuses an absolute path. The standard function replaces the first path, and a caller that joins the input of a program would then leave its directory.
- `canonicalize` removes `.` and `..` without the file system. `..` at the root is the root.

The virtual file system also refuses a separator at the end of a mount point, of a confinement root and of the target of a symbolic link, because a lookup compares these paths as text.

## Impact on the design priorities

- RAM: no change.
- Flash memory: 920 bytes less in the size probe with the default features, and 1,048 bytes less with graphics.
- CPU time: not measured. The search for the mount of a path compares each mount point one time and not each component.
- Security and stability: the confinement of a lookup does not change.
- Maintainability: 180 fewer lines of code in the path types.

## Alternatives that were rejected

- The crate `typed-path` 0.13. It has fewer lines on our side, but its algorithms need 1,180 to 1,964 bytes of flash more than ours in the size probe, measured before record 0476. It has no constructor for a constant, `join` replaces the path, and `normalize` changes `../a` to `a`.
- `std::path`: it needs the standard library.
- Rules for names that another system can store: a name on a Windows computer has other limits, and the copy to that computer reports them.

## Consequences

- A name with a space works in the shell with quotes, in the native interface and in a WebAssembly program.
- A program that builds a command line from a name must quote it.
