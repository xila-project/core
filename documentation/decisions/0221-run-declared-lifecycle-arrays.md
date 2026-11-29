# 0221. Run lifecycle arrays when the native entry declares support

- Status: Accepted
- Date: 2026-11-28
- Source: Recorded ([Core #917](https://github.com/xila-project/core/pull/917))
- Crates: xila-abi-application, xila-native-loader, xila-sys
- Review trigger: A supported language needs lifecycle behavior outside the declared array contract.

## Context

C++ static objects need initialization and finalization. A loader that calls
these functions before startup would run application code without an installed
runtime.

## Decision

Supersedes 0206. Require a `XILA` lifecycle note for a loaded image with
nonempty arrays. Validate relocated entries against executable segments. Run the
initialization arrays after runtime setup on the process coroutine. Run
finalization in reverse order on normal completion when no worker threads
remain.

## Impact on the design priorities

- The measured Cortex-M4F process allocation increased by 24 bytes. The combined
  change added no static loader RAM.
- The combined lifecycle and architecture change added 2,680 bytes of loader
  code and read-only data before firmware linking.
- Processor time is not measured.
- Reject invalid function addresses. Reject an image with nonempty arrays if it
  lacks the lifecycle note.
- The loader validates arrays. The SDK entry controls their timing.

## Alternatives that were rejected

Replace the blanket rejection of arrays. Keep legacy `DT_INIT` and `DT_FINI`
unsupported. Reject arrays in linked archives because the firmware could run
them outside the process.

## Consequences

The SDK supports constructors and normal finalization for loaded images.
Cancellation and abrupt exit skip finalization. A custom entry that declares
support must honor the lifecycle callback contract.

## References

- [Lifecycle implementation and measurements](https://github.com/xila-project/core/pull/917)
- [Lifecycle note and entry contract](https://github.com/xila-project/core/blob/9192cac4/libraries/native_loader/README.md#constructors-and-destructors)
