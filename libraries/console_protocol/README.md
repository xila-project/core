# xila-console-protocol

This crate encodes control, sign-in, file transfer and debugging messages for a
console session. The same frames can pass over a serial console or a native Unix
socket.

- One printable line per message, with Base64 encoding and a CRC-32 checksum.
- No allocation, no dependencies and no standard library.
- One buffer of `MAXIMUM_LINE` bytes in each direction. `encode_frame` encodes
  in place. `LineDecoder` reports console text and decodes frames in place.
- Each request has a number, and its answer has the same number. A host can thus
  send a request again when a byte is lost, and ignore a late answer.
- `LineDecoder` overwrites its buffer when it loses a line and when it is
  dropped. After a frame that can hold a password, call `LineDecoder::erase`.
- [`vectors.txt`](vectors.txt) has a number and a frame for each message, for
  implementations in other languages. It does not have the messages of the
  `debugging` feature. The passwords in it are only examples.

The optional `debugging` Cargo feature adds the debugging request and response
codec. It is off by default. An application must also check which services the
invoking user can access before it dispatches a request.

See [decision record 0370](../../documentation/decisions/0370-share-the-console-protocol.md),
[0469](../../documentation/decisions/0469-identify-a-board-and-sign-in-with-frames.md)
and [0435](../../documentation/decisions/0435-negotiate-console-protocol-version-and-tag-digests.md)
for the wire format, version negotiation, authentication and build requirements.
