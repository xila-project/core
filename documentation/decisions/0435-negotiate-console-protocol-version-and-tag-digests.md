# 0435. Negotiate the console protocol version range and tag digests

- Status: Accepted
- Source: [Core #1540](https://github.com/xila-project/core/issues/1540), [workspace #54](https://github.com/xila-project/workspace/issues/54)
- Date: 2026-12-26
- Crates: xila-console-protocol
- Amends: [0370. Share the console protocol](0370-share-the-console-protocol.md)
- Updated by: [0469. Identify a board and sign in with frames](0469-identify-a-board-and-sign-in-with-frames.md) (version 5)
- Review trigger: a second hash algorithm is added or the protocol version moves past 5.

## Context

`xila-console-protocol` version 3 sends one version byte in `Message::Hello` and matches that single version on both sides. A future version change would break communication between a host tool and a device that do not implement the exact same single version. `Message::WriteEnd` and `Message::DataEnd` also carry a raw 32-byte digest with no algorithm identifier, contrary to workspace decision 0020.

## Decision

Move the console protocol to version 4 with no support for version 3.

- `Message::Hello` (kind `0x01`) carries `minimum_version: u8` and `maximum_version: u8`. Both encoding and decoding reject `minimum_version > maximum_version`.
- `select_version(first_minimum, first_maximum, second_minimum, second_maximum)` selects the highest common version between two ranges, or returns `None` when the ranges do not overlap or either range is reversed. Both sides call this function.
- `Message::UnsupportedVersion` (kind `0x89`) carries `minimum_version: u8` and `maximum_version: u8`. A responder sends it in answer to `Message::Hello` when there is no common version. Both encoding and decoding reject `minimum_version > maximum_version`. The host tool uses those bounds to tell the user which side is older without parsing localized text.
- `Message::WriteEnd` (kind `0x07`) and `Message::DataEnd` (kind `0x87`) carry a one-byte `HashAlgorithm` identifier before the 32-byte digest. `HashAlgorithm::Sha256 = 1` matches `libraries/code_store/src/digest.rs`. Decoding rejects any other value.
- `Message::decode` continues to reject trailing bytes after a message. A new field requires a new protocol version.

## Alternatives that were rejected

- Put the responder's supported range in the text of `Message::Failure`. The host tool would have to parse human-readable text to decide which side is older, and the responder would need formatting code.
- Ignore trailing bytes in `Message::decode`. That would hide malformed frames and make message boundaries ambiguous.
- Keep support for version 3. There is no 1.0 release yet, so compatibility with version 3 is unnecessary.

## Impact on the design priorities

- RAM and flash memory: `Hello` grows by 1 byte on the wire, `WriteEnd` and `DataEnd` each grow by 1 byte on the wire, and `UnsupportedVersion` is 3 bytes on the wire. `MAXIMUM_BODY`, `MAXIMUM_PAYLOAD`, and `MAXIMUM_LINE` do not change. Static RAM does not change. Flash cost on a 32-bit target is not measured yet.
- CPU time: no measurable change.
- Security and stability: unknown hash algorithm bytes and reversed version ranges are rejected. Trailing bytes remain rejected.
- Maintainability: one `const fn` handles version selection for both sides.

## Consequences

- Breaking change before 1.0. Applications, Tools, and Platforms must update their `Hello`, `Welcome`, `WriteEnd`, and `DataEnd` handling at their next relock.
- `tools` decision record 0010 (open in `xila-project/tools#59`) lists a console protocol version change as its review trigger.
