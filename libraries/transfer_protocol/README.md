# xila-transfer-protocol

Frames and messages of the Xila device transfer protocol. The `transfer`
executable of Applications answers the protocol on the board console, and the
`xila device` command of Tools sends it from the developer computer.

The design, the limits and the security rules are in
[decision record 0347](../../documentation/decisions/0347-transfer-files-over-the-console.md).

- `no_std`, no allocation, no dependency.
- `encode_frame` writes one message as a text line of at most `MAXIMUM_LINE`
  bytes.
- `LineDecoder` splits console bytes into lines, reports text and decodes
  frames with fixed buffers.

The crate has no Cargo feature. A board leaves the protocol out by not enabling
the `development_transfer` feature of its board crate in Platforms.
