# 0399. Add a TCP client device

- Status: Accepted
- Date: 2026-12-24
- Source: Recorded ([Core #1412](https://github.com/xila-project/core/issues/1412))
- Crates: `xila-device`, `xila-network`, `xila`
- Review trigger: Package manifests grant network capabilities to WebAssembly applications, or TLS is needed on a raw connection.

## Context

A WebAssembly application has no sockets. It reaches the network through the
HTTP, HTTPS and MQTT devices. An application cannot speak another protocol over
TCP, for example Modbus TCP.

## Decision

Add the character device `/devices/network/tcp_client` behind the Cargo feature
`tcp_client_device`, off by default. It is a client only: no listener and no
UDP. The protocol stays in the package, so an update of the protocol does not
change the firmware.

One opening is one connection. A control command gives the host, the port and a
time limit. Then `read` and `write` carry the bytes. The command structure has a
version, flags and a reserved field. One flag is reserved for TLS, which the
device refuses until it is implemented.

A short task resolves the name and connects, then ends. After that, `read` and
`write` poll the socket directly. The device has no queue and no buffer between
the application and the socket. The MQTT client and this device share the
connection code and the stream type.

`TcpClientDevice::mount` gives the node read and write access for the owner and
the group `network.clients`, and no access for other users (mode 0660, decision
[0410](0410-run-each-packaged-service-as-its-own-user.md)). The other network devices
use the default device mode, which lets every user read and write them.

## What a raw connection adds to an HTTP request

The HTTP device also connects to any host and port, but it writes an HTTP
request and reads an HTTP response. A raw connection lets the guest:

- send any first bytes, so it can speak any protocol over TCP, such as Modbus
  (which has no authentication), Telnet, SMTP, or a database protocol;
- keep the connection open and exchange messages in both directions for any
  length of time;
- send data that a server does not accept inside an HTTP request;
- find open ports and read the first bytes of services on the local network.

No list of allowed hosts or ports exists. The permissions of the node are the
only control (see [0224](0224-deny-network-access-unless-a-launch-grants-it.md),
which covers native processes only).

## Impact on the design priorities

Measured on 2026-12-24 for `thumbv7em-none-eabihf`.

- RAM: no static RAM. An open connection holds 2,524 bytes of heap: two socket
  buffers of 1,024 bytes, a socket slot of 416 bytes and 60 bytes of connection
  state (`-Zprint-type-sizes`), without allocator overhead. The connection task
  holds 2,008 bytes while it resolves and connects.
- Flash memory: the size probe with `xila/tcp_client_device` grows by 13,028
  bytes (`.text` +12,800, `.rodata` +228). The probe links a TCP connection
  but no name resolution and no transfer, so a board that already uses these
  grows less. With the feature off, the probe does not change.
- Processor time: not measured. The stack buffers each byte once.
- Security and stability: see above. The device does not limit the number of
  openings.

## Alternatives that were rejected

- A Modbus device in Core. It puts one protocol of an application into the
  firmware, so each correction needs a new firmware.
- WASI sockets for guests. A larger interface that each WebAssembly engine must
  support.
- A worker task and event frames for each connection, as for MQTT. A byte
  stream needs neither, and they cost heap for the whole connection.
- The default device mode. It gives each user a raw connection.
- Owner access only. A service that runs as another user of the same group
  could not use the device.

## Consequences

An application of a user outside the group of the node gets `PermissionDenied`
when it opens the node. The owner, which is root on the current boards, can
change the mode. The change lasts until the next boot, because device nodes are
volatile (see [0044](0044-volatile-device-mount.md)).

A readiness probe (`poll`) of the node reports the directions of the opening,
not the state of the connection, as for the MQTT client device.
