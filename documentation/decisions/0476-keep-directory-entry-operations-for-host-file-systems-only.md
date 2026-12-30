# 0476. Keep directory entry operations for host file systems only

- Status: Accepted
- Date: 2026-12-30
- Source: Recorded ([workspace #21](https://github.com/xila-project/workspace/issues/21))
- Crates: `xila-file-system`, `xila-virtual-file-system`
- Review trigger: A board needs a file system whose directories another program can change.

## Context

A backend can name an entry in an open parent directory, or take a path. Only the host file system of the desktop on Linux needs the first form: another program can replace a directory of the path between a permission check and the operation. All backends had the 11 entry operations in `FileSystemOperations`, and each operation of the virtual file system had one branch for each form.

## Decision

- The entry operations are in their own trait, `DirectoryEntryOperations`. A backend offers them with `FileSystemOperations::directory_entry_operations`.
- This method exists only with the Cargo feature `directory_entry_operations` of `xila-file-system`. The crate of the backend enables the feature. A backend that offers the operations does not compile without it.
- Only the type `Entry` of the virtual file system chooses between the name and the path.
- `supports_confined_namespace` is false by default. A backend states that its namespace is confined.

A backend that takes paths must be changed only by the virtual file system. The virtual file system holds the lock of the namespace from the resolution of the path to the end of the operation. Decision [0218](0218-confine-native-directory-capabilities.md) stays valid for the pinned directories.

## Impact on the design priorities

Measured on 2026-12-30 with Rust 1.100.0. The boards build without the feature.

| Build | Flash without the feature | Flash with the feature |
| --- | ---: | ---: |
| Size probe, default | -2,408 bytes | -780 bytes |
| Size probe, graphics | -2,608 bytes | -868 bytes |
| WT32-SC01 Plus, application image | -6,016 bytes | Not measured |

- RAM: the static RAM does not change.
- Security and stability: the necessary rights and the confined lookups do not change. For a backend that takes paths, a check now reads the attributes before the check of the write freeze. If both fail, the caller gets the error of the read.
- Maintainability: 299 lines of code less in Core.

## Alternatives that were rejected

- Paths for all backends. On the host, another program could then redirect an operation after its check.
- A second feature in the virtual file system. With only one of the two enabled, the virtual file system could use a host directory by path although the backend states that it is confined.
- No feature. The boards then keep 1,628 bytes of code that they cannot use.

## Consequences

A new backend for directories that another program can change must implement `DirectoryEntryOperations`. Otherwise it must keep the default `supports_confined_namespace`, and the virtual file system refuses each confined lookup on it.
