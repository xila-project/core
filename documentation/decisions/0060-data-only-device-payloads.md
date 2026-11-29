# 0060. Require plain data for device control payloads

- Status: Accepted
- Date: 2026-11-25
- Source: Recorded ([Pull request 881](https://github.com/xila-project/core/pull/881))
- Crates: `device`, `file_system`, `drivers_peripherals`
- Review trigger: A device command requires a payload that cannot use the plain-data contract.

## Context

A guest can supply bytes to a device control operation. A matching size and alignment do not prove that the bytes represent a valid Rust value.

## Decision

Require plain-data payload types and exact layouts at the raw control boundary. Represent values with restricted ranges as integers and validate them before use.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Casting bytes to an enum, pointer or boolean can create a value that Rust does not permit.

## Consequences

A device validates command-specific ranges after the layout check. Payload types must satisfy the plain-data contract.

## References

- [Issue 875](https://github.com/xila-project/core/issues/875)
- [Pull request 873](https://github.com/xila-project/core/pull/873)
- [Pull request 886](https://github.com/xila-project/core/pull/886)
- [`devices/README.md`](../../devices/README.md)
- [`libraries/shared/src/plain_data.rs`](../../libraries/shared/src/plain_data.rs)
