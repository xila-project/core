# 0370. Share the console protocol

- Date: 2026-12-12
- Status: Accepted
- Issue: [Platforms #450](https://github.com/xila-project/platforms/issues/450)
- Updates: [0347. Transfer files over the console](0347-transfer-files-over-the-console.md)
- Updated by: [0469. Identify a board and sign in with frames](0469-identify-a-board-and-sign-in-with-frames.md) (sign-in, numbered requests)
- Related: [0358. Optional graphics diagnostics](0358-optional-graphics-diagnostics.md)

## Context

The serial console is the only link available on every board. File transfer
already uses that link. The Debug application uses a private Unix socket and
can allocate a full RGBA8888 screenshot. A 320 by 480 pixel image needs
614,400 bytes in that format. Even a full RGB565 image needs 307,200 bytes.
Either exceeds the 256 KiB RAM budget of the smallest supported boards.

## Decision

### Framing and dispatch

Use one codec on the console and the native Unix socket. Rename the transfer
crate to `xila-console-protocol`, change the marker to `~XC` and set the
protocol version to 2. A frame contains the marker, the Base64 bytes and
a line feed. The decoded bytes contain one kind byte, the body and a
little-endian CRC-32 of the kind and body. Integers are little-endian. Text
fields contain a two-byte byte count followed by UTF-8 bytes.

The message kind identifies the service. Keep the existing file transfer
operations and control messages. Kind `0x40` carries a debugging request and
kind `0xC0` carries a debugging response. Each starts with a one-byte
operation or response type. This adds no dispatch byte to transfer frames.
The Welcome message adds one byte after its maximum data field. Bit 0
advertises file transfer and bit 1 advertises debugging. Send zero for
unassigned bits. When decoding, ignore unknown bits and keep the known
service flags. Advertise only services that the session user can
access.

Encode and decode Base64 in the line buffer. The buffer remains 696 bytes.
The encoder expands groups from the end of the buffer. The decoder compresses
groups from the start. This removes one 519-byte array from the encoder and
one from each decoder. The protocol crate does not allocate.

### Flow control

Use one request at a time, as in decision record 0347. Write data requires a
reply before the next write chunk. Read, list and debugging replies can send
multiple frames. The responder writes each frame before it generates the
next one. There is no queue of frames, retransmission, concurrent request or
new connection state. A bad checksum discards the frame and the host reports
the failed request on timeout.

A debugging operation finishes with Done or Failure. When it returns a
JSON result, the host joins the data frames into one UTF-8 document. A
screenshot sends its width, height and pixel format first. Data frames
then carry up to 512 pixel bytes each in row order without padding. A
frame boundary can fall within a row or pixel. Done is valid only after
the exact byte count for those dimensions and format. The host discards
a partial result after a failure or timeout.

A board must render or read a bounded part of the screenshot at a time.
RGB565 sends the native two-byte pixels of boards that render in that
format. The protocol also supports RGBA8888 for the native runtime.

### Access control

Keep the session attached to the authenticated shell. One responder owns
the session input. There is no second console reader or protocol login.
The existing root-owned transfer marker and file permissions still apply.
To prevent an existing transfer marker from granting access to the
graphical session, debugging requires its own root-owned marker at
`/configuration/system/device_debugging_enabled`. Apply the same file type,
ownership and write-permission checks to both markers. All debugging
operations require root or the `sudo` group, including screen capture
and UI inspection. The console responder also checks the invoking task's
parent identity as in decision record 0347.

The native socket retains the host operating system's private socket
permissions and also requires the debugging marker. It uses the same
message codec. The old JSON socket framing goes away with its consumers.

The `debugging` Cargo feature adds the debugging codec. The board remains
responsible for enabling its responder with an optional Cargo feature.
Boards that enable only transfer omit the debugging codec and graphics
features. Boards that enable neither leave the protocol crate out of the
firmware entirely.

## Alternatives

- A network service would need a network interface and separate
  authentication. Some boards expose a console only.
- An explicit service byte would grow every frame. Reserved message kinds
  give the same dispatch with no increase.
- The previous JSON request framing required a 16 KiB receive buffer.
  The bounded binary requests use the same receive buffer as file transfer.
- A full screenshot buffer makes a consistent capture straightforward.
  Neither full pixel format fits the smallest boards.
- A second UART would require additional hardware and would keep the
  console transport and its debugging client separate.

## Consequences

The wire format changes before 1.0. Applications, Tools and Platforms must
move to the new crate. The existing native debug crate stays in Core until
the native consumers move. Both public-facing transports then use the same
version and message kinds.

## Linked size measurement

Measured on 2026-12-12 with Rust 1.100.0 and Clang 22.1.8 on
`thumbv7em-none-eabihf`. Run `mise run size:probe -- --console-protocol`.
The probe decodes runtime input and encodes the resulting messages.
The default build has no console protocol dependency.
Flash counts `.text + .rodata + .data`. Static RAM counts `.data + .bss`.

| Build | Flash (bytes) | Static RAM (bytes) |
| --- | ---: | ---: |
| Default | 178,620 | 140 |
| Console and file transfer | 182,392 | 140 |
| Console, file transfer and debugging | 183,576 | 140 |

The console protocol adds 3,772 bytes of flash. The debugging codec adds
1,184 bytes more. Both add zero static RAM.

The decoder occupies 708 bytes on this target. It replaces the 1,228-byte
transfer decoder. The response line needs 696 bytes. The counts exclude
the application, graphics capture, called stack frames and board drivers.
