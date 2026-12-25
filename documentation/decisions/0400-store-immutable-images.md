# 0400. Store immutable images outside LittleFS

- Status: Accepted
- Source: [Core #689](https://github.com/xila-project/core/issues/689) and [Core #1221](https://github.com/xila-project/core/issues/1221)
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

## Host lifecycle and alternatives

1. Reserve the first hole. One writer excludes other writers and retirement until activation or drop.
   It borrows the journal only for each call, so acquisitions continue. Parallel writers would need a reservation table.
2. Stream program units and pad the last with erased bytes. Erase each block when its first byte arrives.
   A chunk of at most one erase block causes at most one erase, so the installer can yield and reset a watchdog between two erases.
   On a part with a typical erase of 250 ms for each 4 KiB block, an erase of a complete 256 KiB extent in one call would take 16 s.
   A separate erase function needs one more counter in the writer and one more loop in each installer. It uses 74 bytes more of flash
   in the object file of the library for `thumbv7em-none-eabihf` (Rust 1.100.0, `opt-level=z`, 2026-12-24).
   Drop the writer to cancel. Synchronous calls leave no pending writes at suspension.
3. Verify length and hash the stored bytes in 256-byte chunks. Hashing the input alone would miss storage faults.
   Firmware suite 1 permits only SHA-256 under [workspace decision 0020](https://github.com/xila-project/workspace/blob/main/documentation/decisions/0020-make-cryptographic-algorithms-replaceable.md).
4. Activate a separate generation with the next transaction number. Leave name selection and rollback to the package manager.
5. Acquire by generation and expected digest. Cache one successful check per slot until retirement or reopen.
   Use `Check::Always` to detect later damage. Failed checks invalidate the cached result. Give the mapping owner a lease.
6. Retire explicitly, by generation and recorded digest. Refuse new leases. Reuse a slot and its extent only after the last of up to 255 readers releases it.
   Stable slot indices avoid a lookup on release. Erase during the write to avoid cleanup writes.
   Compare the digest of the record and do not hash the image. An owner can thus free the extent of a damaged image. A number that
   another image uses after a lost activation is refused. A second function without the comparison would permit that error.
7. Give the active images one at a time, in the order of their generations. The owner can lose its records, for example with a new root
   file system, and the store can return a retired generation. A single owner then retires each image that its records do not name.
   The call needs no list and no callback, so the owner can retire an image or yield between two calls.

## Journal and recovery

Alternate two 4096-byte banks at the start of the region. Use the remainder for images.
A log would reduce writes but need garbage collection. Use little-endian integers and IEEE CRC-32 for damage detection.

- Bank header, 32 bytes. Reserve bytes 0-15 for the seal. Store the 32-bit layout identifier at 16, sequence at 20,
  occupied mask at 24 and CRC-32 of bytes 16-27 at 28.
- Slot N starts at 32 + 64 times N. Store 32-bit generation, offset and length at 0, 4 and 8.
  Store retirement flag at 12, suite at 15, digest at 16, 32-bit bank sequence at 48, slot number at 52 and CRC-32 of bytes 0-59 at 60.
  Write zeroes in unused record bytes. [0438](0438-version-the-stored-records.md) adds a version at 13 and checks the unused bytes.

Erase the other bank. Copy the occupied records with the change. Write the header body.
Seal with one program unit of `0xc2` at offset zero last. Start at sequence 1 in bank 1. Alternate by parity and reject overflow.
On a seal error stop operations until reopen. The seal may have reached flash.

A power cut during an erase or a program can leave any mix of old and new bits. Some parts write zeros before an erase: a cut in the first activation can then need a new erase of both banks. Ignore a bank if its seal is not complete and
each seal byte keeps the bits of `0xc2`: its erase or its seal program did not finish. Check the header and every occupied record of a sealed bank.
Use the newest usable bank. Refuse to open the store only if a damaged bank exists and no bank is usable.
Interrupted reservations need no cleanup, because a write trusts no earlier erase. Restart ends all mappings. The tests cut each operation before, after and inside its change.

The store cannot tell a cut from later damage, so it prefers access to the images:

- If the newest bank is damaged, the store uses the previous snapshot. The last activation is then lost, or the last retired generation returns.
  The next activation can use a generation number again. The digest still refuses an image whose extent holds other bytes.
- If the seal of the only sealed bank gains bits, the store opens as blank.
- The package journal must compare the generations after each restart. Malicious rewrites need separate protection.

## Impact on the design priorities

On 2026-12-24 the Thumb probe used 172608 bytes of flash and 140 of static RAM at the base and with the feature off.
Increasing the limit from 16 to 32 slots added 8 bytes of flash and 20 bytes of state for the wider mask and extra readers.
The mask adds 56 bytes of flash and 4 bytes of caller state. The recovery rules did not change the total.
With all three, the probe uses 176640 bytes of flash. Static RAM stays at 140. The store uses 76 bytes, the writer 24, the verified guard 56 and a lease 12.
The original 16-slot scan saved 128 bytes of state and 136 bytes of flash against a range index. A scan now takes at most 33 passes.
The study measured 2964 bytes of text without records. This link adds 4008 bytes of text and 24 of constants.
Readback shares the hash implementation.
The study included relocation. Peak stack and processor time remain unmeasured.

## Open questions and recommendations

- How should package activation survive restart? Journal the proposed generation before activation. Reconcile it before another reservation can reuse an unpublished number. Authenticate the open executable as in 0218.
- Which images can run? Start with signed fixed-address seeds. Retain the checks of 0205 and reject writable storage. Defer relocation, package changes and replacement of the linked entries of 0213. Keep 0048 in force.
- Which geometry and failure guarantees can each board supply? Measure capacity and wear. Bound LittleFS to a trusted prefix before any write. Test interrupted offline host repair of both records and bytes. Leave board drivers, file system changes and the installer outside this experiment.
