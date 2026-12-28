# 0347. Transfer files over the console

- Date: 2026-12-06, updated 2026-12-25 (release images and scope of a session)
  and 2026-12-28 (sign-in with frames)
- Status: Accepted
- Updated by: [0370. Share the console protocol](0370-share-the-console-protocol.md),
  [0435. Negotiate the console protocol version range and tag digests](0435-negotiate-console-protocol-version-and-tag-digests.md),
  [0469. Identify a board and sign in with frames](0469-identify-a-board-and-sign-in-with-frames.md)
- Issue: [Tools #30](https://github.com/xila-project/tools/issues/30),
  [Core #1248](https://github.com/xila-project/core/issues/1248)
- Crates: `xila-console-protocol` (Core), the `transfer` executable (Applications), `xila device` (Tools)
- Review trigger: a board without a serial console needs transfers, a measured
  transfer rate blocks a development workflow, or the TCP transport is added.

## Context

To put a file or an application on a board, a developer rebuilds the seeded
storage image and flashes the board again. A developer cannot copy a file to
or from a running board, list a directory or start an application from the
developer computer.

Every board has a console: a serial port, a USB serial port or, on the native
runtime, the standard streams of the host process. The console also carries
log output and the command line shell. The Debug protocol
(`xila-debug-protocol`) uses a Unix socket of the native runtime, and nanoflash
talks to the boot loader, so neither gives a link to a running board.

Development live reload over HTTP
([Applications #31](https://github.com/xila-project/applications/issues/31))
needs a network and has a different scope: it replaces one running guest.

## Decision

### Responder and authentication

The board side is an executable, `transfer`, in Applications. The logged-in
console user starts it from the command line shell (`transfer serve`); the
`xila device` command types that line. The responder uses the standard streams
of the shell session, so it does not compete with the shell for console input,
and it runs as the session user. The console login of the shell (Core
authentication) is the authentication of the session.

Since 2026-12-28, a host can also sign in with frames, without a shell. The
password check, the retry limit and the condition (root or a member of the
`sudo` group) are the same. Record
[0469](0469-identify-a-board-and-sign-in-with-frames.md) has the rules.

- Statistics, list and read use the file system permissions of the session
  user.
- Write, remove and run require that the session user and the invoking task
  user are root or members of the `sudo` group. The responder keeps its
  identity, and the virtual file system checks each operation against the
  session user.

### Gates

Two gates control the responder:

1. Build time: a board crate in Platforms mounts the `transfer` executable only
   with a Cargo feature, `development_transfer`. Applications and Platforms
   rename it to `console_management` with record 0469, because release files
   contain it. The feature is off by default.
   Without it the firmware has no responder code. Release files may enable the
   feature (see [Release images](#release-images)).
2. Run time: `transfer serve` requires a regular file at
   `/configuration/system/device_transfer_enabled`. The file must be owned by
   root. The group and other users must have no write permission. Root creates
   the file with `transfer enable` and removes it with `transfer disable`. A
   member of the `sudo` group who signed in with frames creates it with the
   request `Enable`. A
   seeded image does not contain the marker, so the responder is off until an
   administrator enables it on the board.

The run-time gate was chosen over a shell command that only lasts for one boot,
so that a development board stays enabled across resets, and over an
environment variable, which any user could set.

### Scope of a session

A session that root starts has the full scope of root. A member of the `sudo`
group gets such a session with `sudo transfer serve`, or when this person signs
in with frames. The session can:

- read and write each file, the password hashes included;
- run each program with each argument, `package install --allow-untrusted`
  included;
- replace the trust files.

A session can therefore skip the package signature chain. The responder does
not limit this scope. The login, in the shell or with frames, the check of the
`sudo` group and the marker protect it.

### Release images

The first version of this record kept the responder out of release images.
Since 2026-12-25, release files may contain it
([#1248](https://github.com/xila-project/core/issues/1248)). The run-time gate
does not change: a fresh image has no marker, so the responder is off until
root enables it.

- The console is the only path to install a package on a board without a
  network path. Platforms records
  [0061](https://github.com/xila-project/platforms/blob/main/documentation/decisions/0061-console-file-transfer-in-plus-images.md)
  and
  [0088](https://github.com/xila-project/platforms/blob/main/documentation/decisions/0088-console-file-transfer-in-releases-without-a-network-path.md)
  name the boards.
- A person who has the board and its cable can write other firmware, because
  no board verifies its firmware at boot
  ([Platforms #350](https://github.com/xila-project/platforms/issues/350)).
  The responder gives this person no additional access.

A package installation over the console can keep the signature chain when the
installer reads signed registry files from the board
([Applications #516](https://github.com/xila-project/applications/issues/516)).

### Framing

One frame is one text line: `~XT`, the Base64 encoding of the payload, then a
line feed. The payload is a message kind byte, the message body and a
little-endian CRC-32 of the kind and body. Integers are little-endian; text and
byte fields have a two-byte length.

- Frames use printable characters only, so a terminal line discipline, flow
  control or the shell does not change or act on them.
- The decoder reports buffered console text when it sees a line feed or a
  frame prefix. Each prefix starts a new frame and discards any previous
  frame candidate on the same line. A prefix cannot occur inside Base64.
- The responder ends the session on Control+C (`0x03`), which Base64 never
  contains, and after 60 seconds without a valid frame, so a console is never
  left captured.

### Operations

The host sends one request and waits for its answer (stop and wait).

| Request | Answer |
|---|---|
| `Hello` | `Welcome`: version, whether the user is privileged, the data size |
| `Statistics` | `FileStatistics`: kind and size |
| `List` | One `Entry` for each directory entry, then `Done` |
| `Read` | `Data` frames, then `DataEnd` with the SHA-256 digest of the file |
| `WriteBegin`, `WriteData`, `WriteEnd` | `Done` for each frame; `WriteEnd` carries the SHA-256 digest |
| `Remove` | `Done` |
| `Run` | `Done`, `Data` frames with the output and the error output of the executable, then `Exited` with its status and the size of the output |
| `End` | `Done`, then the shell prompt returns |

`WriteBegin` can carry the permission bits of the file, at most `0o777`.
A responder must apply them to the temporary file before it accepts data.
Without them, the responder selects the bits. With them, a push of a new
program can keep its execute bits (Core #1132). No responder applies the
bits until the change in Applications. The protocol version is 3 with this
field.

The responder creates `<path>.transfer` exclusively for each write. If the
file already exists, the responder rejects the write. The responder checks
the size and the SHA-256 digest at `WriteEnd`, then replaces the target
with a rename. A failed or interrupted write leaves the target unchanged and
removes the temporary file.

A corrupted frame fails its checksum and is dropped. The host then times out.
Since version 5, each request has a number, and the host can repeat it (record
0469).

### TCP transport (later)

The same lines can run over a TCP stream. A `transfer serve --listen PORT`
mode would accept one connection with the Core network subsystem. The host can
sign in with `Authenticate` (record 0469). The link needs Transport Layer
Security or a trusted development network, and the retry limit of the network
logins.

## Impact on the design priorities

- RAM: the responder uses a line buffer (696 bytes), a decoded payload
  (519 bytes), an encoded response line (696 bytes), a file data buffer
  (512 bytes) and the temporary `encode_frame` payload (519 bytes). These
  buffers total 2942 bytes. The responder also holds the SHA-256 state,
  directory and file handles. Buffer sizes are independent of file size.
  Peak RAM still needs a 32-bit target measurement.
- Flash memory: the protocol crate has no dependency and no table: the CRC-32
  is computed bit by bit and the Base64 alphabet is 64 bytes. Boards without
  the Cargo feature add nothing. The responder adds 58,240 bytes to the
  WT32-SC01 Plus image (measured 2026-12-14).
- CPU time: a bit-by-bit CRC-32 of about 500 bytes for each frame. At 115,200
  baud a frame of 512 data bytes takes about 60 ms on the wire, so the console
  speed limits the rate, not the processor.
- Security: writes, removal and execution need root or the `sudo` group, a
  login in the shell or with frames, the Cargo feature and the run-time marker. A session that
  root starts has the full scope of root.

## Alternatives that were rejected

- Release files without the responder. The boards without a network path then
  have no path to install a package, and the website needs separate files for
  development.
- A smaller scope, for example writes only below a staging directory and no
  `Run`. The development tools use the full scope, and the user already has it
  in the shell.
- A service that reads the console device next to the shell. Two readers of
  one console input lose bytes, and the service would need its own
  authentication.
- Binary frames with COBS or SLIP. They are 20 % smaller than Base64, but a
  terminal line discipline or the shell can act on control bytes, and log text
  can fall inside a frame.
- Reusing the Debug protocol. It uses JSON with 16 KiB request and 64 KiB
  response limits, which do not fit the RAM of small boards, and its transport
  is a host socket.
- Only a development build. A Cargo feature alone lets every console user of
  such a firmware write files; the run-time marker and the privilege check keep
  that decision on the board.

## Consequences

- An administrator who enables the marker on a device in service accepts the
  scope above for each privileged console user. `transfer disable` removes the
  marker.
- A host that starts `transfer serve` must log in on the console first.
  `xila device` reports a login prompt instead of a frame.
- While `run` executes a program, the host shows its output. The host does not
  forward its own input to the program yet.
- A frame lost to a log line written in the middle of it fails the checksum,
  and the host reports a link error.

## References

- [Protocol crate](../../libraries/console_protocol/src/lib.rs)
- [Tools #30](https://github.com/xila-project/tools/issues/30)
- [Applications #31](https://github.com/xila-project/applications/issues/31)
