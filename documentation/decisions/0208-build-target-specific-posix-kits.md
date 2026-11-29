# 0208. Build target-specific SDK archives with picolibc and a POSIX layer

- Status: Accepted
- Date: 2026-11-20
- Source: Recorded ([Core #758](https://github.com/xila-project/core/pull/758))
- Crates: xila-abi-application, xila-sys
- Review trigger: A new target requires a different C library or compiler runtime.

## Context

C applications need standard library functions and a reproducible link contract
outside the firmware. The native ABI exposes capabilities rather than POSIX file
descriptors.

## Decision

Use picolibc on every SDK target, including Linux. Link `libxila_posix.a` over
the startup table. Core builds per-target archives and verifies their output
with `tools/sdk/check_elf.py`. Include the headers, startup objects, linker
scripts and build configuration in the archives.

## Impact on the design priorities

- The first Cortex-M4F SDK hello program occupied 13,987 bytes of installed
  image RAM (text, data and BSS, `-Os`, llvm-size) (Core #758, 2026-11-20).
- The C library probe measured picolibc at 48 bytes of static RAM on ESP32-S3
  and 9.5 KB of flash (2 to 4 KB for an integer-only printf), 4 bytes per thread
  for `errno`, against newlib-nano at 608 to 640 bytes of RAM and 6.7 to 7.1 KB
  of flash plus a per-thread reent block, and full newlib at 2,572 bytes of RAM
  and 27.7 KB of flash (probe of `snprintf`, `malloc` and `puts` on Cortex-M4
  and ESP32-S3; Core #686 decision comment, 2026-11-19).
- The SDK links the C library into each application. Firmware flash impact is
  not measured.
- Processor time is not measured.
- Applications use the granted handles and the process heap.
- One C library and one SDK interface serve host and embedded builds.

## Alternatives that were rejected

Reject using the host C library on Linux: picolibc serves every target, so an
application behaves the same on the host and on devices (Core #686 decision
comment, 2026-11-19). Reject newlib-nano: slightly smaller flash but over ten
times the RAM plus a per-thread block, which matters more for the 256 KiB RAM
target. Reject musl or wasi-libc: buffered streams and the thread control block
are sized for Linux. Limit the POSIX layer to operations that fit the runtime:
omit `fork`, asynchronous signals and general `mmap` (Core #686).

## Consequences

Core builds archives for Linux x86-64 and AArch64, Cortex-M4F, RISC-V soft and
single-precision hard float, and ESP32-S3 Xtensa. Compiler runtimes differ by
target. The coordinated release publishes the archives separately from Core's
build artifacts.

## References

- [SDK and C library decision](https://github.com/xila-project/core/issues/686)
- [First SDK archives and measurements](https://github.com/xila-project/core/pull/758)
- [SDK follow-ups](https://github.com/xila-project/core/issues/762)
- [Soft-float RISC-V archive](https://github.com/xila-project/core/pull/773)
- [Additional target archives](https://github.com/xila-project/core/pull/894)
- [Current archive targets and POSIX coverage](https://github.com/xila-project/core/blob/9192cac4/libraries/abi/application/sdk/README.md)
