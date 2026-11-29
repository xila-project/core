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
  image RAM.
- The SDK links the C library into each application. Firmware flash impact is
  not measured.
- Processor time is not measured.
- Applications use the granted handles and the process heap.
- One C library and one SDK interface serve host and embedded builds.

## Alternatives that were rejected

Reject using the host C library on Linux. Limit the POSIX layer to operations
that fit the runtime. Omit `fork`, asynchronous signals and general `mmap`.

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
