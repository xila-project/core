# 0013. Expose hashing as a character device

- Status: Accepted
- Date: 2025-11-30
- Source: Recorded ([Pull request 142](https://github.com/xila-project/core/pull/142))
- Crates: `device`, `drivers_core`
- Review trigger: A hardware hashing interface cannot use the current streaming contract.

## Context

Authentication needs a common hashing interface for software and hardware implementations. [Pull request 142](https://github.com/xila-project/core/pull/142) (2025-11-30) moved authentication password hashing off the linked `sha2` crate onto the character device registered at `/devices/hasher`, so software and hardware backends share one interface and the algorithm is selected through control commands.

## Decision

Use a virtual file system device to accept input and return digest bytes. Select the algorithm through a typed control command.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Linking a specific hash implementation into each caller would couple callers to its backend.

## Consequences

Clients can use the same file operations with a software or hardware implementation.

## References

- [Issue 134](https://github.com/xila-project/core/issues/134)
- [`devices/README.md`](../../devices/README.md)
- [`libraries/authentication/src/hash.rs`](../../libraries/authentication/src/hash.rs)
