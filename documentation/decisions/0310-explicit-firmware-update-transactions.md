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

The transaction owner needs no allocator. Board RAM, flash memory and processor time were not measured. The backend must reject stale proofs and changes after verification. A failed or abandoned stream cannot activate an image.

## Alternatives that were rejected

Activate on the last write or on close. That would make completion of a stream sufficient to request activation.

## Consequences

Core keeps the portable contract. The native simulator moved out of Core. A backend must report which boot and recovery guarantees it implements.

## References

- [Transaction and trust contract](../../libraries/firmware_update/README.md)
- [Simulator removal from Core](https://github.com/xila-project/core/pull/585)
