# 0062. Pass final metadata to the backend when creating an entry

- Status: Accepted
- Date: 2026-11-26
- Source: Recorded ([Pull request 878](https://github.com/xila-project/core/pull/878))
- Crates: `file_system`, `virtual_file_system`
- Review trigger: A power-loss test finds an entry with incorrect attributes after creation.

## Context

Creating entries and then applying ownership can leave incorrect permissions when power fails between writes.

## Decision

Pass final attributes in the file system creation call. Let LittleFS commit the attributes with the file structure. Publish write timestamps on data synchronization or close.

## Impact on the design priorities

- RAM: the open file context stays 160 bytes on 32-bit targets (200 bytes on 64-bit hosts), asserted at compile time ([pull request 878](https://github.com/xila-project/core/pull/878), 2026-11-26).
- Flash memory: Code size was not measured. The LittleFS change reduces file creation from three flash commits to two; twenty writes on one handle then close cost exactly one commit instead of about twenty.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Creating and then repairing the mode and owner adds a flash commit. Updating timestamps on every write also adds flash work.

## Consequences

The on-disk attribute format stays the same. Backends apply supported attributes at creation.

## References

- [Issue 870](https://github.com/xila-project/core/issues/870)
- [`libraries/file_system/src/operations/file_system.rs`](../../libraries/file_system/src/operations/file_system.rs)
- [`libraries/little_fs/src/file_system.rs`](../../libraries/little_fs/src/file_system.rs)
