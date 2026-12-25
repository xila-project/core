# xila-console-protocol

This crate encodes control, file transfer and debugging messages for a console
session. The same frames can pass over a serial console or a native Unix
socket.

- One printable line per message, with Base64 encoding and a CRC-32 checksum.
- No allocation, no dependencies and no standard library.
- One buffer of `MAXIMUM_LINE` bytes in each direction. `encode_frame` encodes
  in place. `LineDecoder` reports console text and decodes frames in place.

The optional `debugging` Cargo feature adds the debugging request and response
codec. It is off by default. An application must also check which services the
invoking user can access before it dispatches a request.

See [decision record 0370](../../documentation/decisions/0370-share-the-console-protocol.md)
and [0435](../../documentation/decisions/0435-negotiate-console-protocol-version-and-tag-digests.md)
for the wire format, version negotiation, authentication and build requirements.
