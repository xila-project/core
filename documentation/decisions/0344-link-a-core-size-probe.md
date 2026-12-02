# 0344. Link a Cortex-M probe to check Core size

- Status: Accepted
- Date: 2026-12-02
- Source: Recorded ([Core #1061](https://github.com/xila-project/core/issues/1061))

## Context

The bare-metal checks compile the Core facade without linking a binary.
Changes to Core have exceeded a board's flash budget before review could
detect them. Core also supports boards with 256 KiB of RAM.

## Decision

Link a standalone Cortex-M4F binary using the Platforms release profile.
Use the default facade features for one build and add RGB565 graphics for
the second. The entry point calls representative Core runtime operations
with inputs supplied by its caller. This keeps those paths reachable under
link-time optimization and keeps board dependencies out of Core CI.

Compare `.text + .rodata + .data` and `.data + .bss` against a baseline for
each feature set. Permit up to 1,024 bytes of flash growth and zero bytes of
static RAM growth. When a pull request changes the baseline, require a
`Size baseline update: <reason>` line in its body. Use the same checksummed
Clang and libclang release locally and in CI to keep the C section sizes
reproducible.

## Consequences

The gate measures linked paths, so an unused feature or function can grow
without changing the report. The probe measures no run-time heap or stack
use. Board images have their own drivers, linker layouts and budgets.
Compiling a complete board in Core CI would require those dependencies and
duplicate the reports owned by Platforms.

## References

- [Graphics memory footprint](https://github.com/xila-project/core/issues/617)
- [Nano 33 BLE flash overflow](https://github.com/xila-project/core/issues/922)
- [Platforms board image reports](https://github.com/xila-project/platforms/issues/321)
