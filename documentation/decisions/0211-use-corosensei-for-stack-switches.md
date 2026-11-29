# 0211. Use corosensei for stack switching

- Status: Accepted
- Date: 2026-11-21
- Source: Recorded ([Core #794](https://github.com/xila-project/core/pull/794))
- Crates: xila-stackful
- Review trigger: Upstream corosensei includes both the Xtensa switch and the Cortex-M register fix.

## Context

Core maintained assembly switches for each supported architecture. The original
implementation did not support Xtensa.

## Decision

Use corosensei as the switch backend on all architectures. Keep Core's
heap-backed stacks, painted guards and executor integration. Use the fork that
supplies Xtensa and the Cortex-M register preservation fix.

## Impact on the design priorities

- The measured control allocation stayed at 96 bytes on Cortex-M4F and RISC-V.
- Probe flash decreased by 270 bytes on Cortex-M4F and increased by 572 bytes on
  RISC-V.
- The Linux x86-64 median switch probe changed from about 124 to 88 nanoseconds.
- Core retains overflow detection at switches.
- The change removed 188 lines from the measured Core implementation.

## Alternatives that were rejected

Replace Core's hand-written switches. Keep the former guard strategy because the
bare-metal targets cannot provide protected guard pages.

## Consequences

The fork remains a dependency while Core needs its patches. Emulator results and
host timings do not establish timing or interrupt behavior on hardware.

## References

- [Original assembly switches](https://github.com/xila-project/core/pull/612)
- [Backend replacement and measurements](https://github.com/xila-project/core/pull/794)
- [Xtensa hardware validation](https://github.com/xila-project/core/issues/795)
- [Stack and backend contract](https://github.com/xila-project/core/blob/9192cac4/libraries/stackful/README.md)
