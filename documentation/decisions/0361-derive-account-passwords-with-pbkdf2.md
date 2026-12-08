# 0361. Derive account passwords with PBKDF2

- Status: Proposed
- Date: 2026-12-08
- Source: [Core #1164](https://github.com/xila-project/core/issues/1164)
- Crates: `xila-authentication`
- Review trigger: A faster board can set its own round count, board timing
  differs from the estimate, or hardware can reduce derivation time.

## Context

A stolen account record lets an attacker guess passwords offline. A single
SHA-512 digest makes each guess fast. Authentication needs a work factor
that fits 256 KiB boards.

## Decision

Use RustCrypto PBKDF2 with HMAC-SHA-256 and one 32-byte output block. Use the
same SHA-256 crate as the hash device. The digest type can change when a
hardware backend provides the required digest implementation. The
synchronous derivation calls the digest directly and keeps its work buffers
on the stack. Enable the SHA-2 crate's `zeroize` feature
to clear the digest state and block buffers when they are dropped.

Store the algorithm and iteration count in the `hash` field before the digest.
This keeps the account record structure and the two reserved hash values.
Encode all 16 bytes from the random device as 32 hexadecimal characters.
The shorter digest leaves space for the longer salt and the derivation
parameters while reducing the size of a password record.

Use 2,000 rounds. A release build with the Nano 33 BLE's compact SHA-256
back end executed 10,855 Thumb instructions per round in an emulator.
At 1.5 cycles per instruction and 64 MHz, 2,000 rounds take about 0.51 seconds.
The maintainer must confirm the time on the Nano 33 BLE and WT32-SC01.
This count is far below the [OWASP recommendation](https://cheatsheetseries.owasp.org/cheatsheets/Password_Storage_Cheat_Sheet.html#pbkdf2)
of 600,000 rounds for PBKDF2-HMAC-SHA-256. It limits login time on the
64 MHz board and leaves offline guessing practical. Review the count when
faster boards can set their own values. Accept counts from 2,000 to 8,192
to bound the work factor and the time spent in one executor poll.

## Impact on the design priorities

Paired release builds use Platforms `d96637b`, a local patch to Core
`8745b18e`, and the same versions of the existing dependencies.
Flash counts the bytes of the application image. Static RAM is `.data` plus `.bss`.

| Board | Flash before | Flash after | Static RAM before | Static RAM after |
| --- | ---: | ---: | ---: | ---: |
| WT32-SC01 | 2,963,904 | 2,965,072 | 135,204 | 135,204 |
| Nano 33 BLE | 378,648 | 379,640 | 2,140 | 2,140 |

Flash grows by 1,168 bytes on the WT32-SC01 and 992 bytes on the Nano 33 BLE.
A build of the derivation with digest state clearing disabled used 4,720
fewer flash bytes on the WT32-SC01. The final WT32-SC01 build exceeds the
original 1 KiB target by 144 bytes. The maintainer accepted this increase
because static RAM stays constant and peak login memory decreases.

The standalone Cortex-M size probe grows by 5,760 to 6,084 flash bytes
across its three feature sets. It links the SHA-256 compression function,
which occupies 7,100 bytes and was absent from the baseline probe. Static
RAM stays constant in all three feature sets.

In a desktop debug test, one login's stack watermark falls from 39,032 to
32,584 bytes. The peak heap allocation above the start of the login falls
from 1,328 to 944 bytes. The emulated Cortex-M derivation uses 1,316 bytes
of stack. The desktop release benchmark takes 350 ns per iteration on an
AMD Ryzen 9 3900X.

## Consequences

Accounts with SHA-512 credentials from before this change cannot log in.
Reinstall the storage image, or remove the account records with
`recovery::reset_accounts` (the `recovery` feature), then create the accounts
again. Existing records stay registered with their identifiers, names, homes
and groups. Their presence prevents first-account setup on an installed device.

The hash device still serves file-based digest callers, as in
[0013](0013-hashing-device.md). A device operation for each HMAC would add
file system overhead. Keeping the old verifier for one login would also
keep the old digest call path and allow existing credentials to remain weak
until their owners log in.
