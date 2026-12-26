# 0441. Check the minor version of a loaded program only in the host

- Status: Accepted
- Date: 2026-12-26
- Source: [Core #1544](https://github.com/xila-project/core/issues/1544)
- Crates: xila-abi-application, xila-native-loader
- Amends: [0322](0322-derive-core-compatibility-from-version.md)
- Review trigger: a host can start a native image without a check of its version note, or a linked program gets a version that the host can read.

## Context

[0322](0322-derive-core-compatibility-from-version.md) gives the rule for the versions: before 1.0, the major and the minor version of a program and of Xila must be equal. Two places applied it to a native program. The loader compares the version note of the image with the running version. The startup code of the program, in C (`crt0.c`) and in Rust (`xila-sys`), compared its version with the version in the system table.

The second check is a part of each program that a developer builds. A loaded program for 0.1 would thus stop on 0.2, also if 0.2 kept the interface and its loader accepted the program. No firmware update could change that.

## Decision

The startup code of a loaded program checks three things: the major version of the system table, the size of the system table and the size of the startup block. Each size must be at least the size that the program was built with.

The host keeps the rule of 0322. It reads the version note each time it parses an image, from a file or from the code store. A later firmware can change the rule for the programs that exist.

A linked program has no version note, so its startup code keeps the rule of 0322. The SDK of `link-archive` and the `xila-sys` of the `linked` feature can come from an older revision of Core than the firmware, and no other code finds the difference. This check can be corrected, because a linked program is linked again with each firmware.

`xila-sys` contains this rule for packed versions. It no longer depends on `xila-version`, and the SDK archive no longer contains that crate.

## Impact on the design priorities

- RAM: no change.
- Flash memory: no code is added to the firmware. The startup code of each loaded program becomes smaller. Not measured.
- Security and stability: a program for a different minor version still does not start, because the loader or the startup code of a linked program refuses it.
- Maintainability: the SDK keeps a copy of the rule in C and in Rust, for linked programs. Tests use the same cases as `xila-version`.

## Alternatives that were rejected

- Add a field with the minimum compatible version to the system table. The host already makes the decision before it starts the program, so the field adds 4 bytes and no information.
- Keep the check in both places for a loaded program. The check in the program protects only against a host without a check, and it cannot be corrected after the release.

## Consequences

- A program for 0.x never starts on 1.0. Its startup code refuses another major version, and a firmware cannot change that. Build it again for 1.0.
- Xila 0.2 can accept programs for 0.1, if its interface permits that. This decision does not promise it: 0.x stays without a guarantee.
- A new way to start a native image must read the version note, as `Elf::parse` does.
