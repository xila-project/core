# 0332. Keep trust material out of the firmware update API

- Status: Accepted
- Date: 2026-10-26
- Source: Recorded ([Core #532](https://github.com/xila-project/core/pull/532), [firmware update README](../../libraries/firmware_update/README.md))
- Crates: `xila-firmware-update`
- Review trigger: A backend needs a caller-supplied key or a caller-chosen slot to perform an update.

## Context

A firmware update must authenticate the staged image. The portable transaction owner in Core must not become a key-handling surface, because backends differ in image format, storage layout and boot control. See [0310](0310-explicit-firmware-update-transactions.md) for the split between verification and activation.

## Decision

The public API accepts only the image stream and its metadata. It never accepts a flash address, a caller-chosen slot, a trust key or a signing key. The backend owns image authentication and receives its public key through trusted native composition. Firmware signing does not authenticate provisioned file system or WebAssembly applications; their trust policy stays separate.

## Impact on the design priorities

- RAM: allocator instrumentation with a positive control recorded zero heap
  requests during the native provision, stream, verify, activate, boot and
  confirm path (Core #532, 2026-10-26).
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: key material stays inside the backend; a caller cannot redirect or re-key an update through the portable API.
- Maintainability: one portable contract; per-board trust setup lives in Platforms.

## Alternatives that were rejected

Accepting a trust key or a slot from the caller: rejected because any caller could then redirect or re-key updates. Authenticating provisioned applications with the firmware signature: rejected because applications have their own trust and compatibility policy.

## Consequences

Backends bring their own verification primitives and keys. The native simulator and its signed manifest live in Platforms, not in Core.

## References

- [Core #532](https://github.com/xila-project/core/pull/532)
- [Transaction and trust contract](../../libraries/firmware_update/README.md)
- [Core #526](https://github.com/xila-project/core/issues/526)
- [Core #324](https://github.com/xila-project/core/issues/324)
- [0310. Separate firmware verification from activation](0310-explicit-firmware-update-transactions.md)
