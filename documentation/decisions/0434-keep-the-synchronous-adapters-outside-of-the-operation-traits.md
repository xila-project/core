# 0434. Keep the synchronous adapters outside of the operation traits

- Status: Proposed
- Date: 2026-12-26
- Source: Recorded
- Crates: `xila-file-system`
- Related: [0019. Use one polling contract for device input and output](0019-polling-input-output.md)
- Review trigger: A device needs its own version of a synchronous adapter, or a hot path needs an adapter without a virtual call.

## Context

`BaseOperations` and `DirectBaseOperations` had seven synchronous adapters as
default methods, for example `read_sync`. An adapter probes a polling operation
one time and returns `WouldBlock` when the operation is pending. No type replaced
an adapter.

A virtual table refers to each method of its trait. The compiler therefore built
the seven adapters again for each device and each file system, also when no
caller used them on that type.

## Decision

- The adapters are methods of two extension traits, `SynchronousOperations` and
  `DirectSynchronousOperations`.
- A blanket implementation gives them to each type that has the operations,
  including trait objects. A type cannot replace an adapter.
- A caller imports the extension trait.

## Impact on the design priorities

Setup: measured on 2026-12-26 on Core `6cf2305`, in the complete firmware of
Platforms `2ce11b9` (profile `release-embedded`, rustc 1.100.0). The numbers are
the sum of the code, the constants and the initial data, in bytes. No number
comes from hardware. Both ESP32-C3 builds also contain an integer SNTP log message.

| Flash memory | Before | After | Change |
| --- | ---: | ---: | ---: |
| ESP32-C3 generic | 1,192,240 | 1,186,414 | -5,826 |
| Arduino Nano 33 BLE | 374,080 | 369,112 | -4,968 |

- RAM: no change.
- CPU time: one more virtual call for each adapter call on a trait object. The
  numbers come from the code. Time was not measured. A display that is behind the
  backlight device makes four virtual calls instead of three. A complete frame of
  the WT32-SC01 Plus has 8 flushes with 2 adapter calls each. It makes 64 virtual
  calls instead of 48, during a transfer of at least 15.4 ms (calculated for
  20 MHz). One read of the touch panel makes 2 calls instead of 1. The display of
  the WT32-SC01 does not use the adapters. LittleFS makes one more call for each
  block operation.
- Security and stability: the behaviour of the adapters does not change.

## Alternatives that were rejected

- Add `where Self: Sized` to the methods. A caller with a trait object can then
  not use them, and most callers have a trait object.
- Use free functions. They give the same size, but each call changes its form.

## Consequences

A default method of an object-safe trait costs flash memory for each
implementation. Put a helper that no type replaces in an extension trait. Code
outside of Core that calls an adapter must import the extension trait. This
affects `tools` and Platforms.
