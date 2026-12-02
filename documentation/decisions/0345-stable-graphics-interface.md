# 0345. Freeze the graphics call interface

- Date: 2026-12-02
- Status: Accepted
- Issue: [Core #1053](https://github.com/xila-project/core/issues/1053)

## Context

Sorting LVGL signatures to assign call identifiers can change identifiers
when LVGL adds a function. Native handles used different output widths
on 32-bit and 64-bit hosts. Split event outputs left the queued key
unavailable to callers.

## Decision

Assign identifiers in the graphics catalog. Freeze each public signature,
result kind and feature group. Keep retired identifiers reserved.
Use fixed-width scalar outputs and opaque 32-bit handles. The ABI
information call reports the major version, minor version and build features
before display lookup. Add compatible calls in minor versions. Change the
major version for an incompatible interface.

Use the current LVGL values for public keys, events, flags and enumerations.
Check those values during generation. Add a translation only if a later
LVGL version changes a frozen value.

Check output spans before writing, mutating graphics state or removing an
event. Report a short buffer through a separate required count. Encode
the event as 32 bytes directly in the caller's validated buffer. Keep the
existing queue and its close and release reservation.

## Consequences

The contract uses zero additional retained RAM. It permits up to 1,024
additional flash bytes on the Core Cortex-M size probe. The probe measured
777,204 bytes of graphics flash before the change and 777,036 bytes after.
Both builds used 1,252 bytes of static RAM.

WebAssembly applications must rebuild against the new catalog and replace the old event
and text length calls. The [graphics interface](../../subsystems/graphics/README.md#call-executor)
defines the wire layout and output rules.
