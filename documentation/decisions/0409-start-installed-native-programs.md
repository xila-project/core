# 0409. Start the native programs of installed packages

- Status: Accepted
- Date: 2026-12-24
- Source: [Core #762](https://github.com/xila-project/core/issues/762)
- Crates: xila-executable, xila-virtual-file-system
- Review trigger: The code store holds the installed programs, or a native program must start another installed program.

## Context

The package installer checks a native package and seals its programs with the mode `0555` ([Applications decision 0043](https://github.com/xila-project/applications/blob/main/documentation/decisions/0043-install-native-packages-like-webassembly-packages.md)). Only the feature `native-dev` starts them. This feature also starts each other ELF file that a user can execute, for example a file that the user wrote. Native code runs with full trust ([0048](0048-native-trust.md)), so a released firmware cannot enable `native-dev`. A user could install a native package and not start it.

## Decision

Add the feature `native-executables`. With it, `execute` starts an ELF file only if the two conditions are true:

1. Its path is `/applications/bundles/<package>/executables/<program>`. The names are not empty and do not start with a dot.
2. Root alone can write each directory of the path and the program, and none is a symbolic link.

The first condition selects the files that the installer wrote. The second makes sure that no other user can replace them, also between the check and the start. The rules for the execute permission, the set-user-ID bit and the granted identity do not change.

`native-dev` enables `native-executables` and removes the two conditions. It stays a feature for developers. `shared_libraries` now needs `native-executables` only.

`VirtualFileSystem::is_controlled_by_root` holds the second condition. The service supervisor and the library store use it too, in place of their own copies.

## Impact on the design priorities

- RAM: no static RAM. The launch future can hold one more path lookup. Not measured.
- Flash memory: no code when the feature is off. Not measured when it is on. The loader and the process runtime are the large part: 40516 bytes on Cortex-M4F ([0401](0401-run-native-images-from-the-code-store.md)).
- Processor time: six more metadata reads for each start of a native program.
- Security and stability: a released firmware can start native packages and refuses the other ELF files.
- Maintainability: one function replaces two loops.

## Alternatives that were rejected

- Check only the owner and the mode of the file. A memory card has its own metadata. A card from another computer can hold a file that belongs to root with the mode `0555`, and the firmware mounts it at `/media/sd_card`.
- Verify the package signature at each start. The installer verified it, and only root can change the files after this. A verification costs a hash of the complete package at each start.
- Give the handler of the format the rule. A handler gets an open file without its path.

## Consequences

- A firmware must still register a `NativeFormat`. No board enables `native-executables` yet.
- A native program cannot start another ELF file, because it opens the file below a directory handle and Core does not know the full path. It can start the mounted programs. `native-dev` permits both.
- An administrator who copies an ELF file to a different directory cannot start it. Build a package for it.
- The Linux host and the boards use the same rule.

## References

- [`libraries/native_loader/README.md`](../../libraries/native_loader/README.md#platform-registration)
- [0381](0381-start-packaged-services-from-one-file-each.md), the same check for services
- [0398](0398-share-immutable-native-libraries.md), the same check for library directories
