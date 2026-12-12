# 0366. Provide the C library names from `c_support` on targets without a C library

- Status: Proposed
- Date: 2026-12-12
- Source: Recorded ([Core #1219](https://github.com/xila-project/core/issues/1219))
- Crates: `xila-c-support`, `xila-little-fs`, `littlefs2-sys`
- Review trigger: tinyrlibc gains `bsearch` and `strtok_r`, a linked C library needs a name that `c_support` does not provide, or a board links a C library that defines one of these names with a strong symbol.

## Context

Record 0329 kept a `strcpy` stub in `xila-little-fs` on `target_os = "none"`,
until the bare-metal C support library provides the symbol. `littlefs2-sys`
linked tinyrlibc for `strlen`, `strchr`, `strspn` and `strcspn` on every
target, hosted targets included, where the exported names replace the system
C library for the whole process (Core #929). The WAMR SDK fork has its own
copies of `abort`, `abs`, `strcmp`, `strtok_r`, `bsearch` and `qsort`.

## Decision

Supersedes 0329.

On targets without a C library (`target_os = "none"` and
`wasm32-unknown-unknown`), `xila-c-support` provides the C names that LVGL,
LittleFS and WAMR call:

- tinyrlibc 0.5: `strlen`, `strcpy`, `strcmp`, `strchr`, `strspn`, `strcspn`,
  `abs` and `qsort`;
- musl 1.2.5 (MIT), vendored with its licence: `bsearch` and `strtok_r`;
- `c_support`: `abort`, which ends in the Rust panic handler.

`littlefs2-sys` drops its tinyrlibc feature and `xila-little-fs` drops its
`strcpy` stub. On hosted targets `xila-c-support` exports none of these names.
The memory functions stay with `compiler_builtins` and the ESP ROM.

## Impact on the design priorities

- Flash memory, WT32-SC01 firmware C symbols (control build of the review of
  Core #1222, 2026-12-12): -58 B. Section garbage collection removes `abort`,
  `qsort`, `strcmp`, `bsearch`, `strtok_r` and `abs` on that board, because
  nothing calls them without WAMR.
- RAM: no change in static RAM.
- CPU time: not measured.
- Security and stability: hosted builds no longer replace the system string
  functions. ESP ROM functions that the linker script assigns without
  `PROVIDE` still win over these definitions.
- Maintainability: one source for each name instead of one per C library.

## Alternatives that were rejected

- `LV_STDLIB_CLIB` for LVGL strings: the clang freestanding builds have no
  `<string.h>`.
- New C library functions written for Xila: tinyrlibc and musl are proven
  implementations.
- A contribution of `bsearch` and `strtok_r` to tinyrlibc: its contribution
  rules require that the maintainer writes it by hand. It can replace the musl
  copies later.

## Consequences

The WAMR SDK fork can remove its copies and use these names at link time
(xila-project/applications#471). An object definition replaces an ESP ROM
function that the linker script offers with `PROVIDE`, for example `strcpy`
on the ESP32.

## References

- [Design and measurements](https://github.com/xila-project/core/issues/1219)
- [C library names](../../libraries/c_support/src/c_library.rs)
- [musl sources](../../libraries/c_support/c/musl)
- [Hosted symbol collision](https://github.com/xila-project/core/issues/929)
