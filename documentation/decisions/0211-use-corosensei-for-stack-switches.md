# 0211. Use corosensei for stack switching

- Status: Accepted
- Date: 2026-11-21
- Source: Recorded ([Core #794](https://github.com/xila-project/core/pull/794))
- Crates: xila-stackful
- Review trigger: Upstream corosensei includes both the Xtensa switch and the Cortex-M register fix.

## Context

Core maintained assembly switches for each supported architecture: 1,001 lines
with 189 assembly template lines in `libraries/stackful`. The original
implementation did not support Xtensa, which needs windowed register spill and
restore (Core #648). The decision is recorded in Core #794 (2026-11-21).

## Decision

Use corosensei as the switch backend on all architectures. Keep Core's
heap-backed stacks, painted guards and executor integration. Use the fork that
supplies Xtensa and the Cortex-M register preservation fix.

## Impact on the design priorities

- On the Cortex-M4F and RISC-V probes, `Control` occupies 88 bytes. The
  allocation occupies 96 bytes, including the reference-counting header.
  Both sizes are unchanged from the hand-written switch
  (`-Zprint-type-sizes`, Core #794).
- Probe flash (`.text` plus `.rodata`, release, opt-level 3, Rust 1.97.0, probe
  firmware from Core #729, base `fda8f089`) decreased by 270 bytes on Cortex-M4F
  and increased by 572 bytes on RISC-V (Core #794).
- The Linux x86-64 median switch probe (release, eight alternating runs) changed
  from about 124 to 88 nanoseconds. Xtensa round trip under QEMU measured 534
  ticks on ESP32 and 568 on ESP32-S3 (`CCOUNT`, not cycles). Real silicon timings
  were not measured (Core #794).
- Core retains overflow detection at switches: the painted 64-byte guard is
  checked on every switch. Bare-metal targets have no memory management unit, so
  no protected guard page exists (Core #612, Core #794).
- The change removed 188 lines from `libraries/stackful` (1,001 to 813 lines,
  189 to 16 assembly template lines, 63 to 42 unsafe lines) (Core #794).

## Alternatives that were rejected

Replace Core's hand-written switches with a port of the verified Xtensa windowed
protocol as a new architecture module: this was the recommendation of the
research prototype in Core #729, superseded by Core #794 once the fork carried
the Xtensa backend and the Cortex-M d8-d15 register fix. Keep the former guard
strategy because the bare-metal targets cannot provide protected guard pages.

## Consequences

The fork remains a dependency while Core needs its patches. Emulator results and
host timings do not establish timing or interrupt behavior on hardware.

## References

- [Original assembly switches](https://github.com/xila-project/core/pull/612)
- [Backend replacement and measurements](https://github.com/xila-project/core/pull/794)
- [Research prototype, superseded](https://github.com/xila-project/core/pull/729)
- [Xtensa support problem](https://github.com/xila-project/core/issues/648)
- [Xtensa hardware validation](https://github.com/xila-project/core/issues/795), closed with no recorded hardware run
- [Stack and backend contract](https://github.com/xila-project/core/blob/9192cac4/libraries/stackful/README.md)
