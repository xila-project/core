# 0400. Store immutable images outside LittleFS

- Status: Proposed
- Date: 2026-12-24
- Source: [Core #689](https://github.com/xila-project/core/issues/689) and [Core #1221](https://github.com/xila-project/core/issues/1221)
- Crate: xila-code-store
- Review trigger: The package journal or a board backend can enforce durability.

## Context and accepted decisions

LittleFS v2 cannot supply a contiguous executable file. Reserve its partition
tail outside the file system. Use partition offsets, a trusted layout identifier
and 4 KiB granules. Keep installed bytes immutable. Refuse an update without
a contiguous hole. Do not compact or resize a live store.

Recover the package journal before launch. Protect reservations, staged,
previous and trial images and every live mapping. Retain the previous system
generation through a successful trial. A record cannot authorize native code.
Require authenticated source identity, target, application binary interface,
entry kind, bounds, relocation data, generation and digest policy.

## Proposed host lifecycle and alternatives

1. Reserve the first hole. One writer owns the journal through verification.
   Other operations return `Busy`. Parallel writers would need a reservation table.
2. Stream program units and pad the final unit with erased bytes. Drop the
   writer to cancel. Synchronous backend calls avoid a pending write after
   cancellation. A future can suspend between chunks or before activation.
3. Verify the exact length and hash the stored bytes in 256-byte chunks.
   Hashing the input alone would miss storage faults. Use firmware suite 1
   (SHA-256) under [workspace decision 0020](https://github.com/xila-project/workspace/blob/main/documentation/decisions/0020-make-cryptographic-algorithms-replaceable.md).
   Reject other identifiers and lengths. Keep the algorithm in `digest.rs`.
4. Activate the verified image as a separate generation. Its number is the
   next transaction sequence. Keep older generations available for rollback.
   Replacing a name here would duplicate the package manager's selection.
5. Acquire by generation and expected digest. Check the image on every
   acquisition. A boot cache would need invalidation and extra state.
   Give the mapping owner a lease. A lease holds one of 255 references per
   slot. Keep slot indices stable across commits so releases need no lookup.
6. Retire explicitly. Refuse new leases. Reuse a retired slot and its extent
   only after the last release. Erase on reservation to avoid cleanup writes.

## Proposed journal and recovery

Alternate two 4096-byte banks at the start of the region. Use the remainder
for images. A log would reduce writes but need garbage collection. Use
little-endian integers. Offsets below are byte offsets within each structure.

- Bank header, 32 bytes. Reserve bytes 0-15 for the seal. Store the 32-bit
  layout identifier at 16, 32-bit sequence at 20, 16-bit occupied mask at 24,
  ASCII `C1` at 26 and CRC-32 of bytes 16-27 at 28.
- Slot N starts at 32 + 64 times N. Store 32-bit generation, offset and
  length at 0, 4 and 8. Store the retirement flag at 12, suite at 15,
  digest at 16, 32-bit bank sequence at 48, slot number at 52 and CRC-32 of
  bytes 0-59 at 60. Write zeroes in unused record bytes. Use IEEE CRC-32
  to detect damage. It provides no authentication.

Erase the other bank. Copy the occupied records with the change. Write the
header body. Program one zero program unit at offset zero last. Start at
sequence 1 in bank 1. Alternate by parity and reject sequence overflow.
On a seal error stop operations until reopen. The seal may have reached flash.

Ignore unsealed banks with an erased seal area. Check sealed headers and
validate every occupied record in the newest bank before use. Reject damage
instead of reverting to a snapshot whose extents may have been reused.
An interrupted reservation has no record and needs no cleanup. A restart
ends all mappings. Test cuts between operations. A torn hardware operation,
loss of a complete seal or a malicious rewrite needs separate protection.

## Impact on the design priorities

On 2026-12-24 the Thumb size probe used 172608 bytes of flash and 140 bytes
of static RAM at the base and with the feature off. Scanning 16 slots used
176520 and 140. Caching their ranges used 176656 and 140. The caller-owned
store used 48 bytes versus 176 with the index. Choose scanning. It can take
17 passes. The writer uses 24 bytes, the verified guard 56 and a lease 16.
The readback buffer excludes hash state. Peak stack and time are unmeasured.

The increase is 3888 bytes of text and 24 of constants. The study measured
2964 bytes of text without records. Journal read, encode, find, commit, word
and checksum symbols total 1306 bytes. Readback uses 428 bytes and shares
the existing hash implementation. The study included relocation. These are
different links, so the symbol sizes do not give an exact decomposition.

## Open questions and recommendations

- How should package activation survive restart? Journal the proposed
  generation before activation. Reconcile it before another reservation can
  reuse an unpublished number. Authenticate the open executable as in 0218.
- Which images can run? Start with signed fixed-address seeds. Retain the
  checks of 0205 and reject writable storage. Defer relocation, package
  changes and replacement of the linked entries of 0213. Keep 0048 in force.
- Which geometry and failure guarantees can each board supply? Measure
  capacity and wear. Bound LittleFS to a trusted prefix before any write.
  Test interrupted offline host repair of both records and bytes. Leave
  board drivers, file system changes and the installer outside this experiment.
