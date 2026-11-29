# 0219. Build linked examples from the SDK archive

- Status: Accepted
- Date: 2026-11-28
- Source: Recorded ([Core #915](https://github.com/xila-project/core/pull/915))
- Crates: xila-executable
- Review trigger: A packaged example needs a build option the common command cannot express.

## Context

Core and its consumers need to link the same C examples. Copying the source or
repeating compiler options can make the test and firmware builds differ.

## Decision

Use `link-example` to compile a packaged example and build a localized archive
with one public entry. Check that the requested target matches the SDK manifest.
Replace the output archive after a successful build.

## Impact on the design priorities

- This is a build-time change. Runtime RAM use and build time are not measured.
- The linked hexdump program added to board release builds: 25,536 bytes on
  ESP32-S3 QEMU, 15,584 bytes on ESP32-C6 QEMU and 21,216 bytes on the WT32-SC01
  Plus; the Nano 33 BLE `native-linked` build used 540,144 bytes in its
  589,824-byte slot with 49,680 bytes free (Platforms #255, 2026-11-28).
- A target mismatch fails before compilation.
- Core's verification and example callers use the same build path.

## Alternatives that were rejected

Reject duplicate example sources and compiler commands in callers. Reject adding
new objects to the previous archive because an old entry could remain.

## Consequences

The built SDK must contain the requested example. Core uses the command for its
linked hexdump test fixture.

## References

- [Packaged example build command](https://github.com/xila-project/core/pull/915)
- [Core hexdump migration](https://github.com/xila-project/core/pull/936)
- [Example tracking issue](https://github.com/xila-project/core/issues/913)
- [Board flash measurements](https://github.com/xila-project/platforms/pull/255)
- [Linked hexdump costs per target](https://github.com/xila-project/applications/pull/235)
- [Link example command](https://github.com/xila-project/core/blob/9192cac4/libraries/abi/application/sdk/README.md#link-an-sdk-example)
