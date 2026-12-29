# 0365. Export a weak C formatter from `c_support`

- Status: Accepted
- Date: 2026-12-12
- Source: Recorded ([Core #1219](https://github.com/xila-project/core/issues/1219))
- Crates: `xila-c-support`, `xila-graphics`
- Review trigger: The freestanding builds get C library headers, a board links a second strong `vsnprintf`, or a C library that Xila links needs floating-point conversions.

## Context

LVGL formatted text was empty or uninitialised: `lv_snprintf` and
`lv_vsnprintf` were Rust stubs that wrote nothing (Core #1218, Core #986). WAMR
needs the same formatter, and its SDK fork has its own copy. The formatter must
be C: a Rust function that receives a `va_list` from C reads wrong data on
Xtensa (xila-project/applications#469).

Record 0207 kept `xila-c-support` as plain Rust functions with no C symbols
([Core #739](https://github.com/xila-project/core/pull/739), 2026-11-19, which
saved 8 B of RAM and 1,488 B of code and read-only data on Arduino Nano 33 BLE:
405,600 to 404,112 B). A C formatter cannot follow that rule.

On the ESP32 and ESP32-S3 with Wi-Fi, the radio libraries always link
`libprintf.a`, which defines the `printf` family with strong symbols. Hosted
targets have a system C library. Targets without a C library
(`target_os = "none"` and `wasm32-unknown-unknown`) have none.

## Decision

Supersedes 0207.

`xila-c-support` compiles eyalroz/printf 6.2.0 (MIT) with `cc`, without
floating point and with `long long`. On targets without a C library, it exports
weak `vsnprintf` and `snprintf`. A strong definition, such as `libprintf.a`,
replaces them at link time. The other names of eyalroz/printf have internal
linkage. On hosted targets, `xila-c-support` exports no C names and the system
C library formats.

LVGL keeps `LV_STDLIB_CUSTOM`. `xila-graphics` forwards `lv_snprintf` and
`lv_vsnprintf` to `vsnprintf` in C.

## Impact on the design priorities

- Flash memory, formatter alone in a linked probe (2026-12-12): 2,093 B on
  thumbv7em, 2,416 B on riscv32imac, 2,260 B on the ESP32-S3. LVGL's built-in
  formatter is 2,102 B, 2,254 B and 2,417 B.
- Flash memory, firmware C symbols (Core #1219, 2026-12-12): +2,639 B on the
  WT32-SC01, which has no Wi-Fi by default. +37 B on the WT32-SC01 Plus, where
  `libprintf.a` provides `vsnprintf`.
- RAM: no change in static RAM on either board.
- CPU time: not measured.
- Security and stability: LVGL formatted text is now initialised. The
  formatter has an upstream test suite.
- Maintainability: the formatter is vendored without changes.

## Alternatives that were rejected

- `LV_STDLIB_BUILTIN`: adds the formatter also to the boards that already link
  `libprintf.a`, and needs a change in the Platforms copy of `lv_conf.h`.
- `LV_STDLIB_CLIB`: the clang freestanding builds have no `<stdio.h>`.
- The WAMR fork's formatter: about 1.2 KB smaller, but it has no tests, no left
  alignment and no width for `%s`.
- tinyrlibc's `snprintf`: no `%p` and no left alignment.
- Strong definitions: they clash with `libprintf.a` on the radio boards.

## Consequences

Formatted LVGL text works on every target. Boards with `libprintf.a` keep one
formatter. `%f` prints a literal `f` because floating point is off. The
`c_support` archive is linked whole, because GNU ld reads each archive once in
link order. Section garbage collection removes what nothing calls.

## References

- [Design and measurements](https://github.com/xila-project/core/issues/1219)
- [Formatter](../../libraries/c_support/c/format.c)
- [LVGL forwarders](../../subsystems/graphics/c/format.c)
- [Xtensa `va_list` defect](https://github.com/xila-project/applications/issues/469)
