# 0222. Check RISC-V image extensions against the firmware target

- Status: Superseded by 0335
- Date: 2026-11-28
- Source: Recorded ([Core #917](https://github.com/xila-project/core/pull/917))
- Crates: xila-native-loader
- Review trigger: A supported RISC-V target needs extension version checks.

## Context

ELF header flags describe only part of the instruction set an image uses. They
cannot show every extension that its code requires.

## Decision

Read `Tag_RISCV_arch` from `.riscv.attributes` when it exists. Reject malformed
attributes and extension names outside the firmware target's set. Use the same
rules in the loader and SDK verifier.

## Impact on the design priorities

- The combined lifecycle and architecture change added no static loader RAM.
- The source measured this check together with lifecycle support in
  [0221](0221-run-declared-lifecycle-arrays.md).
- Processor time is not measured.
- The loader can reject a requirement for an unavailable extension before
  entering the image.
- The verifier checks the same instruction set contract as the loader.

## Alternatives that were rejected

Reject relying only on header flags when the architecture attribute is present.
Keep header-only validation when the section is absent.

## Consequences

The loader compares extension names without requiring matching version numbers.
The firmware baseline includes `zicsr` and `zifencei`. Images must still match
the firmware's float calling convention.

## References

- [Architecture validation follow-up](https://github.com/xila-project/core/issues/762)
- [Architecture attribute validation](https://github.com/xila-project/core/pull/917)
- [Loader target checks](https://github.com/xila-project/core/blob/9192cac4/libraries/native_loader/README.md)
