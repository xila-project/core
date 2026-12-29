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

- Measured on Cortex-M4F (release build of `xila-native-loader` for
  thumbv7em-none-eabihf, Rust 1.97.0, compared with `3f27bb4c`; Core #917,
  2026-11-28): loader object code and read-only data 5,857 to 8,537 bytes
  (+2,680), static loader RAM 0 bytes, heap record per loaded process 488 to
  512 bytes (+24), `LoadedImage::load` stack frame 208 to 272 bytes (+64), C
  hello ELF file 45,564 to 45,996 bytes (+432), loaded image span 17,469 to
  17,729 bytes (+260). The loader code figure comes from the archive before the
  final firmware link.
- Processor time is not measured.
- Reject invalid function addresses. Reject an image with nonempty arrays if it
  lacks the lifecycle note.
- The loader validates arrays. The SDK entry controls their timing.

## Alternatives that were rejected

Replace the blanket rejection of arrays (the first loader rejected nonempty
arrays before allocation so constructors were never silently skipped;
[Core #725](https://github.com/xila-project/core/pull/725), 2026-11-19; 0206).
Keep legacy `DT_INIT` and `DT_FINI` unsupported. Reject arrays in linked archives because the firmware could run
them outside the process.

## Consequences

The SDK supports constructors and normal finalization for loaded images.
Cancellation and abrupt exit skip finalization. A custom entry that declares
support must honor the lifecycle callback contract.

## References

- [Lifecycle implementation and measurements](https://github.com/xila-project/core/pull/917)
- [Lifecycle note and entry contract](https://github.com/xila-project/core/blob/9192cac4/libraries/native_loader/README.md#constructors-and-destructors)
