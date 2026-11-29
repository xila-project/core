# 0200. Build portable native applications outside the firmware

- Status: Accepted
- Date: 2026-10-16
- Source: Recorded ([Core #334](https://github.com/xila-project/core/issues/334))
- Crates: xila-abi-application, xila-native-loader, xila-sys
- Review trigger: A supported program requires shared libraries or cannot fit its installed image in executable memory.

## Context

Existing C, C++ and Rust programs need a common interface to Xila services.
Rebuilding the firmware for each program makes ports and updates depend on the
firmware build. The plan is recorded in Core #334 (2026-10-16).

## Decision

Provide a public native application binary interface (ABI) and a prebuilt
software development kit (SDK) for each supported target. Provide a subset of
the Portable Operating System Interface (POSIX) so applications can reuse
standard library calls. First load static position-independent executables into
memory. Defer flash execution in place and dynamic linking.

## Impact on the design priorities

- RAM, flash memory and processor time on the 256 KiB RAM target are not
  measured yet. Core #334 lists these measurements as open acceptance criteria
  (status of 2026-11-27).
- The loader runs trusted native code.
- The SDK lets applications build separately from the firmware.

## Alternatives that were rejected

Defer shared libraries and runtime symbol resolution until the static loading
contract works. Defer direct execution from flash: a static position-independent
executable on ARM or RISC-V accesses its data PC-relatively at link-time-fixed
offsets with no dynamic relocations, so it cannot run from flash with a
heap-allocated data segment (Core #334, Core #689). The flash execution options
evaluated were a fixed RAM data window, ARM RWPI and `--emit-relocs` payloads
with an install-time linker; none was chosen (Core #689, status of 2026-11-27).
The shared-library designs with `DT_NEEDED` eager binding, hashed symbol
identifiers or opt-in `dlopen` are not implemented (Core #690).

## Consequences

The first loader needs memory for the entire installed image. Core tracks shared
libraries and flash execution separately. The merged code uses the Rust table in
[0204](0204-generate-the-application-abi.md) in place of the proposed `abi.toml`
file.

## References

- [Native executable plan](https://github.com/xila-project/core/issues/334)
- [Flash execution in place](https://github.com/xila-project/core/issues/689)
- [Shared libraries](https://github.com/xila-project/core/issues/690)
