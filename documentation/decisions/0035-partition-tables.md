# 0035. Delegate partition table handling to mbrman

- Status: Accepted
- Date: 2026-11-11
- Source: Recorded ([Pull request 604](https://github.com/xila-project/core/pull/604))
- Crates: `file_system`
- Review trigger: A required partition format cannot use the current block device interface.

## Context

The file system needs to parse and write Master Boot Record (MBR) partition tables on block devices. The maintainer decided on 2026-11-11 to reduce the code that Xila owns and its maintenance, so the MBR parsing and serialization moved to `mbrman` 0.7 (`no_std`, no dependencies, no heap); Xila keeps block-device input and output, partition kinds, validation and the create and format helpers ([pull request 604](https://github.com/xila-project/core/pull/604)).

## Decision

Use `mbrman` for MBR encoding and decoding. Keep the Xila block device and partition interfaces.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: delegating to `mbrman` costs about 250 bytes of additional `.text` on `thumbv7em-none-eabihf` with opt-level z and LTO, for the same operations ([pull request 604](https://github.com/xila-project/core/pull/604), 2026-11-11).
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: the owned MBR module shrank from 3,321 to 514 lines; the on-disk format is unchanged (golden-bytes round-trip test, 152 + 44 tests passed).

## Alternatives that were rejected

Keeping a private implementation would retain duplicate partition table parsing and serialization.

## Consequences

The adapter still translates storage operations and errors to the Xila contracts.

## References

- [`libraries/file_system/src/lib.rs`](../../libraries/file_system/src/lib.rs)
