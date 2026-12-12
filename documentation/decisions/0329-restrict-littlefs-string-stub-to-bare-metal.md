# 0329. Restrict the LittleFS string stub to bare metal

- Status: Superseded by 0366
- Date: 2026-11-28
- Source: Recorded ([Core #933](https://github.com/xila-project/core/pull/933))
- Crates: `xila-little-fs`
- Review trigger: The bare-metal C support library provides the required symbol.

## Context

A global `strcpy` symbol in the LittleFS wrapper, exported on every target, took
precedence over the host C library's implementation for every shared library in
the process through ELF symbol interposition on hosted targets (Core #929,
2026-11-28). Bare-metal builds still need the symbol: the Xtensa, RISC-V and
Cortex-M CI targets link no C library, and the vendored binding compiles its
tiny C library support only with `strlen`, `strchr`, `strspn` and `strcspn`.

## Decision

Export the wrapper's `strcpy` only when `target_os = "none"`. Let hosted builds use the system C library.

## Impact on the design priorities

Symbol inspection with `nm` on the built libraries confirmed absence on the host
and presence on the Cortex-M target (Rust 1.97.0; Core #933, merged 2026-11-28).
`cargo test --locked -p xila-little-fs` passed 80 tests and the crate checks on
Cortex-M4F and riscv32imac. RAM, flash memory and processor time were not
measured. Hosted builds no longer replace the process-wide C library symbol.

## Alternatives that were rejected

Export the same stub on every target. The linker can select that stub for unrelated hosted code.

## Consequences

Bare-metal LittleFS builds keep the required fallback. A host directory-listing regression exercises the C library path.

## References

- [Bare-metal-only stub](https://github.com/xila-project/core/pull/933)
- [LittleFS C stubs](../../libraries/little_fs/src/stubs.rs)
- [Hosted symbol collision](https://github.com/xila-project/core/issues/929)
