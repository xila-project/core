# 0200. Build portable native applications outside the firmware

- Status: Accepted
- Date: 2026-10-16
- Source: Recorded ([Core #334](https://github.com/xila-project/core/issues/334))
- Crates: xila-abi-application, xila-native-loader, xila-sys
- Review trigger: A supported program requires shared libraries or cannot fit its installed image in executable memory.

## Context

Existing C, C++ and Rust programs need a common interface to Xila services.
Rebuilding the firmware for each program makes ports and updates depend on the
firmware build.

## Decision

Provide a public native application binary interface (ABI) and a prebuilt
software development kit (SDK) for each supported target. Provide a subset of
the Portable Operating System Interface (POSIX) so applications can reuse
standard library calls. First load static position-independent executables into
memory. Defer flash execution in place and dynamic linking.

## Impact on the design priorities

- RAM use is not measured.
- Flash use is not measured.
- Processor time is not measured.
- The loader runs trusted native code.
- The SDK lets applications build separately from the firmware.

## Alternatives that were rejected

Defer shared libraries and runtime symbol resolution until the static loading
contract works. Defer direct execution from flash because the first format fixes
the distance between code and data.

## Consequences

The first loader needs memory for the entire installed image. Core tracks shared
libraries and flash execution separately. The merged code uses the Rust table in
[0204](0204-generate-the-application-abi.md) in place of the proposed `abi.toml`
file.

## References

- [Native executable plan](https://github.com/xila-project/core/issues/334)
- [Flash execution in place](https://github.com/xila-project/core/issues/689)
- [Shared libraries](https://github.com/xila-project/core/issues/690)
