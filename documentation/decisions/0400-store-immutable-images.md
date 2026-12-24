# 0400. Store immutable images outside LittleFS

- Status: Accepted for the decisions from [Core #689](https://github.com/xila-project/core/issues/689) and [Core #1221](https://github.com/xila-project/core/issues/1221)
- Date: 2026-12-24
- Crate: xila-code-store
- Review trigger: The package journal or a board backend can enforce durability.

## Context and accepted decisions

LittleFS v2 cannot supply a contiguous executable file. Reserve the partition tail outside the file system.
Use partition offsets, a trusted layout identifier and 4 KiB granules. Keep installed bytes immutable.
Refuse an update without a contiguous hole. Do not compact or resize a live store.

Recover the package journal before launch. Protect reservations, staged, previous and trial images and every live mapping.
Retain the previous system generation through a successful trial. Check the image before first use after boot.
A record cannot authorize native code. Authenticate source identity, target, application binary interface, entry kind, bounds, relocation data, generation and digest policy.

## Proposed host lifecycle and alternatives

1. Reserve the first hole. One writer owns the journal through verification. Parallel writers would need a reservation table.
2. Stream program units and pad the last with erased bytes. Drop the writer to cancel. Synchronous calls leave no pending writes at suspension.
3. Verify length and hash the stored bytes in 256-byte chunks. Hashing the input alone would miss storage faults.
   Firmware suite 1 permits only SHA-256 under [workspace decision 0020](https://github.com/xila-project/workspace/blob/main/documentation/decisions/0020-make-cryptographic-algorithms-replaceable.md).
4. Activate a separate generation with the next transaction number. Leave name selection and rollback to the package manager.
5. Acquire by generation and expected digest. Cache one successful check per slot until retirement or reopen.
   Use `Check::Always` to detect later damage. Failed checks invalidate the cached result. Give the mapping owner a lease.
6. Retire explicitly. Refuse new leases. Reuse a slot and its extent only after the last of up to 255 readers releases it.
   Stable slot indices avoid a lookup on release. Erase on reservation to avoid cleanup writes.

## Proposed journal and recovery

Alternate two 4096-byte banks at the start of the region. Use the remainder for images.
A log would reduce writes but need garbage collection. Use little-endian integers and IEEE CRC-32 for damage detection.

- Bank header, 32 bytes. Reserve bytes 0-15 for the seal. Store the 32-bit layout identifier at 16, sequence at 20,
  occupied mask at 24 and CRC-32 of bytes 16-27 at 28.
- Slot N starts at 32 + 64 times N. Store 32-bit generation, offset and length at 0, 4 and 8.
  Store retirement flag at 12, suite at 15, digest at 16, 32-bit bank sequence at 48, slot number at 52 and CRC-32 of bytes 0-59 at 60.
  Write zeroes in unused record bytes.

Erase the other bank. Copy the occupied records with the change. Write the header body.
Seal with one program unit of `0xc2` at offset zero last. Start at sequence 1 in bank 1. Alternate by parity and reject overflow.
On a seal error stop operations until reopen. The seal may have reached flash.

Ignore banks with an erased seal area. Check sealed headers and every occupied record in the newest bank.
Reject damage because older snapshots can reference reused extents. Interrupted reservations need no cleanup. Restart ends all mappings.
Test cuts between operations. Torn hardware operations, loss of a complete seal and malicious rewrites need separate protection.

## Impact on the design priorities

On 2026-12-24 the Thumb probe used 172608 bytes of flash and 140 of static RAM at the base and with the feature off.
Increasing the limit from 16 to 32 slots added 8 bytes of flash and 20 bytes of state for the wider mask and extra readers.
With 32 slots it used 176496 bytes of flash without the check mask and 176552 with it. Static RAM stayed at 140.
The mask adds 56 bytes of flash and 4 bytes of caller state. The store uses 72 bytes, the writer 24, the verified guard 56 and a lease 16.
The original 16-slot scan saved 128 bytes of state and 136 bytes of flash against a range index. A scan now takes at most 33 passes.
The study measured 2964 bytes of text without records. This link adds 3904 bytes of text and 40 of constants.
Journal read, encode, find, commit, word and checksum symbols total 1282 bytes. Readback shares the hash implementation.
The study included relocation. Peak stack and processor time remain unmeasured.

## Open questions and recommendations

- How should package activation survive restart? Journal the proposed generation before activation. Reconcile it before another reservation can reuse an unpublished number. Authenticate the open executable as in 0218.
- Which images can run? Start with signed fixed-address seeds. Retain the checks of 0205 and reject writable storage. Defer relocation, package changes and replacement of the linked entries of 0213. Keep 0048 in force.
- Which geometry and failure guarantees can each board supply? Measure capacity and wear. Bound LittleFS to a trusted prefix before any write. Test interrupted offline host repair of both records and bytes. Leave board drivers, file system changes and the installer outside this experiment.
