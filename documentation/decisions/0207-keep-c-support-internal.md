# 0207. Remove the legacy public C interface and keep internal C support

- Status: Superseded by 0365
- Date: 2026-11-19
- Source: Recorded ([Core #739](https://github.com/xila-project/core/pull/739))
- Crates: xila-abi-application, xila-c-support
- Review trigger: A bundled C dependency requires a primitive outside the internal interface.

## Context

The startup-table interface replaces the legacy C interface before the first
release. Core still builds C dependencies that need memory and string functions.

## Decision

Remove the old ABI and its public headers. Keep only the C primitives that
Core's bundled C dependencies use in `xila-c-support`.

## Impact on the design priorities

- The measured Arduino Nano 33 BLE firmware link used 8 fewer bytes of RAM and
  1,488 fewer bytes of code and read-only data (405,600 to 404,112 bytes, text
  plus read-only data, LTO with `--gc-sections`) (Core #739, 2026-11-19).
- Processor time is not measured.
- Native programs use the one public application ABI.
- Core maintains a smaller internal interface for its C dependencies.

## Alternatives that were rejected

Reject a deprecation period and compatibility aliases: Xila is not released, so
the legacy ABI is removed outright (Core #739). Reject removing the C
primitives that bundled dependencies still use: the graphics library and
LittleFS call the memory and string functions, so they stay in the internal
`xila-c-support` crate as plain Rust functions (Core #739).

## Consequences

Applications migrate to `XilaStartup` and the SDK. LittleFS and the graphics
library call the internal allocation and string functions through their own C
bindings. The crate exports Rust functions.

## References

- [Legacy interface removal and measurements](https://github.com/xila-project/core/pull/739)
- [Internal C support](https://github.com/xila-project/core/blob/9192cac4/libraries/c_support/src/lib.rs)
