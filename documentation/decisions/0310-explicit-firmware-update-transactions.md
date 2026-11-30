# 0310. Separate firmware verification from activation

- Status: Accepted
- Date: 2026-10-26
- Source: Recorded ([Core #532](https://github.com/xila-project/core/pull/532))
- Crates: `xila-firmware-update`
- Review trigger: A backend needs more than one image to change atomically.

## Context

A complete firmware stream alone does not prove that the stored image is authentic or ready to boot. Different backends use different image formats and boot mechanisms.

## Decision

Keep transaction state in allocator-independent Core code. Let `FirmwareBackend` own image authentication, durable staging and boot selection. Require a backend proof of the current staged image and a separate activation command.

## Impact on the design priorities

The transaction owner needs no allocator. Allocator instrumentation with a positive control recorded zero heap requests during the native provision, stream, verify, activate, boot and confirm path (Core #532, 2026-10-26). Native object sizes: simulator 368 bytes, transaction owner 608 bytes, simulated flash 8,704 bytes, stream scratch 64 bytes; these are not MCU, peak-stack or linked-flash measurements. Board RAM, flash memory and processor time were not measured. Validation: 22 firmware-update tests, 44 virtual file system integration tests and 1,101 workspace tests passed (Core #532). The backend must reject stale proofs and changes after verification. A failed or abandoned stream cannot activate an image.

## Alternatives that were rejected

Activate on the last write or on close. That would make completion of a stream
sufficient to request activation; `close` never activates (Core #532). Start
with a production secure bootloader in Core: the first backend is an experimental
native reference with a simulator, not a production secure bootloader; boot
chain, flash layout, signing and security policy stay platform-specific (Core
#526, Core #532).

## Consequences

Core keeps the portable contract. The native simulator moved out of Core. A backend must report which boot and recovery guarantees it implements.

## References

- [Transaction design](https://github.com/xila-project/core/issues/526)
- [Transaction implementation and zero-heap measurement](https://github.com/xila-project/core/pull/532)
- [Transaction and trust contract](../../libraries/firmware_update/README.md)
- [Simulator removal from Core](https://github.com/xila-project/core/pull/585)
- [Backend simulator in Platforms](https://github.com/xila-project/platforms/pull/59)
