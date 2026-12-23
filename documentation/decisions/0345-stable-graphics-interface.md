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
additional flash bytes on the Core Cortex-M size probe. The CI size gate
measured the change on 2 December 2026, on a GitHub `ubuntu-latest` x86_64
runner ([run 46949593922](https://github.com/xila-project/core/actions/runs/46949593922),
base `20493b28`, head `ea822875`). The graphics flash went from 777,204 to
777,020 bytes (-184). The default flash stayed at 188,056 bytes. The static RAM
did not change (172 bytes default, 1,252 bytes graphics). Another host can
give other figures, so compare only figures from one host.

WebAssembly applications must rebuild against the new catalog and replace the old event
and text length calls. The [graphics interface](../../subsystems/graphics/README.md#call-executor)
defines the wire layout and output rules.
