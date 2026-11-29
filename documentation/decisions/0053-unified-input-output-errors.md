# 0053. Use one input and output error catalog

- Status: Accepted
- Date: 2026-11-20
- Source: Recorded ([Pull request 753](https://github.com/xila-project/core/pull/753))
- Crates: `io_error`, `file_system`, `virtual_file_system`, `network`
- Review trigger: The catalog cannot express a failure without discarding information at a boundary.

## Context

Separate file system, VFS and network errors required repeated conversion. Different layers could lose the reason for a failure.

## Decision

Use the fieldless 16-bit `io_error::Kind` with explicit identifiers in assigned ranges. Use a typed `ResolveError` for name resolution. Translate only at the external boundary.

## Impact on the design priorities

- RAM: A kind uses two bytes. The Cortex-M inventory found one-byte file system errors, eight-byte VFS errors and twelve-byte network errors before the change; all become two bytes.
- Flash memory: in a no-board ABI-table image (`thumbv7em-none-eabihf`, opt-level=z, fat LTO, panic=abort, locale en), `.text` shrank from 61,552 to 56,876 bytes (-4,676) and `.rodata` from 6,236 to 2,316 bytes (-3,920) once the `Display` and `Debug` of the three old error types were removed ([pull request 753](https://github.com/xila-project/core/pull/753), 2026-11-20).
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Keeping a separate error type in each input and output layer repeats mappings and can erase information.

## Consequences

Existing identifier values remain stable. Producers choose the kind where they know the failure. External status and error values are projections of the shared catalog.

## References

- [`libraries/io_error/README.md`](../../libraries/io_error/README.md)
- [Pull request 931](https://github.com/xila-project/core/pull/931)
