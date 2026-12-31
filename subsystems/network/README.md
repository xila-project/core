# Network

The `network` crate runs the network stack (smoltcp). It owns the interface manager, the sockets, the Simple Network Time Protocol (SNTP) service and the loopback interface. It mounts each interface at `/devices/network/<name>`.

The node of an interface has the mode 0664, the owner root and the group `sudo`. Each user who can reach the node can read the state of the interface. Only root and the members of `sudo` can change it: a control that changes the interface needs a file that is open for writing, and returns `BadDescriptor` on another file. A program that only reads the state must open the node with `AccessFlags::Read`. The mode of the directory refuses the packaged services without the `connect` right (decision [0429](../../documentation/decisions/0429-refuse-the-network-devices-to-services-without-the-right.md)).

## Interface controls

An interface accepts the generic controls of kind byte `b'n'` (`GET_KIND`, `SET_STATE`, `GET_IP_ADDRESS`, `ADD_ROUTE` and the others). Their payloads are the address and route types of this crate. The manager answers them from the live stack state. A blocking control waits while the interface runner or a socket holds the stack. A nonblocking or synchronous control returns `WouldBlock` in that case.

## Optional features

These features are off by default. The façade crate `xila` has the same features with the prefix `network_`.

| Feature | Adds |
| --- | --- |
| `ip_medium` | Interfaces that carry IP packets without Ethernet frames, such as a TUN device. Without it, such a device stops the program with `unsupported network medium`. |
| `ipv4_fragmentation` | The reassembly of received IPv4 fragments up to 1,500 bytes. Each interface holds a buffer of 1,500 bytes. Without it, the stack does not reassemble IPv4 fragments, and the checksum of the transport protocol rejects them. |
| `persistent_configuration` | A stored address configuration for each Ethernet and Wi-Fi interface. See [Stored configuration](#stored-configuration). |
| `stack_log` | The debug and trace messages of smoltcp and of the SNTP client for each packet. |

The stack configures no IPv6 address by router advertisement and has no raw sockets.

## Stored configuration

With the `persistent_configuration` feature, Core keeps one file for each Ethernet or Wi-Fi interface, `/configuration/system/network-<name>.json`. Only root can write it. Core is the owner of the address configuration of such an interface.

- `Manager::save_configuration(task, name)` stores the present configuration. It is either DHCP, or one IPv4 address with its prefix, at most one default gateway and at most one name server. The user of `task` must be root.
- It is a native function, not a device control, so a WebAssembly guest cannot start a save. The function stores the present values, whoever set them. A guest can change them before root saves. The caller must set or show the values immediately before the save.
- To return to DHCP, enable DHCP and save again.
- The mount of the interface applies the file. A missing file enables DHCP. A damaged file, or one that another user than root could have written, enables DHCP and adds one line to the log.
- `REMOVE_IP_ADDRESS` also removes the gateways that only the network of this address reaches. With the last IPv4 address, it removes each IPv4 route and name server.
- A driver must not start DHCP on an interface whose DHCP state is off.
- The mount asks the driver for `GET_HARDWARE_ADDRESS`. A driver that does not answer must accept that the first DHCP request can leave with a default address.
- A factory reset removes the files.

## TCP connections

A new TCP socket finds a peer that disappeared without a reset. A silent connection sends a keep-alive packet each 60 seconds. The connection ends when the peer sends nothing for 180 seconds, and the operation that waits returns `ConnectionReset`. A living peer answers the packets, so a silent connection stays open. `TcpSocket::set_keep_alive` and `TcpSocket::set_timeout` change the values. See decision [0464](../../documentation/decisions/0464-limit-a-silent-tcp-connection.md).

## Lease check

A driver that joins another access point does not know if the network is the same. `CHECK_DHCP_LEASE` asks the network for a DHCP lease again and keeps the present one until a server answers:

- The same address, router and name servers change nothing, so open connections continue.
- Another lease replaces the present one.
- Without an answer in 15 s, the present lease is removed. The DHCP client continues to ask, every 4 s.

The client starts a complete DHCP exchange, because smoltcp cannot verify a lease. The command fails with `InvalidState` when DHCP is off. `SET_DHCP_STATE` with 0 and then 1 still removes the lease first.

## Interface polling

A runner task processes the packets of each interface. Between two polls, the runner waits for:

- at most 20 ms when the interface is enabled and its link is up;
- at most 1 s otherwise.

`SET_STATE` and socket activity wake the runner before the wait ends. The runner reads the link state with `IS_LINK_UP`. When a controller returns `Unsupported`, the link counts as up. Any other error counts as a link that is down.

An enabled interface with a link that is down still processes packets. A disabled interface processes no packets. It does not act on protocol timers, such as a TCP timeout or the end of a DHCP lease, until it is enabled again. Timers of the caller continue. The runner still frees dropped TCP sockets after their 15 s limit.

The 1 s wait has these costs:

- The runner wakes once each second while the interface is disabled or its link is down.
- No driver signals a link change. The runner can see that the link came up 1 s late, so DHCP and packet reception can start 1 s late.
- The runner can free a dropped TCP socket up to 1 s after its limit.

## Device contracts

The portable device contracts are not in this crate. The Wi-Fi control contract is `device::wifi` in the [device layer](../../devices/README.md). A Wi-Fi driver implements it and a caller imports it from `device`. `network` does not re-export it. See [0075](../../documentation/decisions/0075-d6-network-device-contracts.md).

A driver that reports the interface kind or the link state still uses `GET_KIND`, `IS_LINK_UP` and `InterfaceKind` from this crate.

## Verified TLS

Enable `transport_layer_security` in the firmware. Configure the network
manager once with `Manager::configure_tls`. Supply the number of concurrent
connections, the trust store publisher's Ed25519 public key and the firmware
build epoch when available. Certificate validation requires a network time
sample since boot. System UTC must still come from the network and must be at
or after the build epoch and the limit from verified certificates.

This limit is the latest start of the validity period of a verified server
certificate. TLS stores it in `/system/trust/minimum_time`, which only root can
write, in steps of at least one day, so it stays after a restart. The network
time has no authentication, so an accepted network time is never a limit. If
the network time is before the limit, TLS refuses each connection and logs the
limit and the path. If the limit is in the future, root must remove the file
and restart the device. See
[0448](../../documentation/decisions/0448-keep-a-lower-limit-of-the-time-from-certificates.md).

`Service::connect` waits for a slot, resolves and connects to the server, then
authenticates it before returning a byte stream. A failed connection, the time
limit and a cancelled call abort the socket. Use the host name from the
request as the server name. The stream implements `embedded_io_async`. The
caller limits read and write times and drops the stream when it cancels a
write. Call `Connection::close` at the end of each connection, also after an
error or a cancellation. It sends `close_notify` and closes the socket within 2
seconds, else it aborts the socket. A drop sends no `close_notify`. The slot
remains in use until the network stack frees the TCP buffers.
A socket can remain in the stack for up to 15 seconds after drop, or 16 seconds while the interface is disabled or its link is down.

The service uses TLS 1.3 with AES-128-GCM, SHA-256 and P-256 key exchange. It
checks certificate time, identity, key usage, chain signatures and the
server's handshake signature. It supports DNS names and IP addresses.
ECDSA P-256 and P-384 and RSA 2048 to 4096 bit certificates are supported.
A server can send up to eight certificates, with 12 KiB of total DER and
2 KiB of total TLS certificate extensions. Exceeding these limits returns
`ProtocolError`. A certificate authentication failure returns
`PermissionDenied`. An
unavailable or rejected clock returns `InvalidState`. The service disables
certificate compression, session resumption and early data. It does not
check revocation or negotiate a reduced receive record size.

### Trust store

Create `/system/trust` and `/system/trust/anchors` as root with mode `0755`.
Each regular file in the latter directory has mode `0644`. Use a file
name of 64 lowercase hexadecimal digits equal to the SHA-256 digest of the
subject name in the anchor. Use the WebPKI representation of the subject
and public key, which omits the outer DER sequence tag and length. Keep
name constraints, when present, in the WebPKI representation.

Each file contains a 64-byte Ed25519 signature, then the signed bytes.
The signed bytes start with `XILA-TLS-ANCHORS-V1` and a zero byte. Append
one to eight anchor records. Each record contains three fields in order:
the subject, the public key and the name constraints. Each field starts
with its unsigned 16-bit big-endian length. Use length zero only for an
absent name constraint. The maximum file size is 4,096 bytes. All records
in a file must match the file name hash. The service checks the owner,
permissions and signature on each read.

The optional `transport_layer_security_recovery` feature lets firmware
supply a compiled recovery slice. The service uses it only if the store
directory is absent. An existing store with a missing, invalid or untrusted
anchor does not fall back to recovery. Both TLS features default to off.

For the crate choice and memory limits, see
[0338](../../documentation/decisions/0338-verified-tls-service.md).

## MQTT client

Enable the `mqtt` Cargo feature to build `mqtt::MqttClientDevice`. The feature defaults to off and adds no code or static data when disabled. The firmware mounts the device, for example at `/devices/network/mqtt_client`. Each opening of the device is one MQTT 3.1.1 or MQTT 5 session. The client is the `minimq` crate.

An application writes one command frame for each `write` call (`CONNECT`, `SUBSCRIBE`, `UNSUBSCRIBE`, `PUBLISH`, `DISCONNECT`) and reads event frames (`CONNECTED`, `MESSAGE`, `COMPLETED`, `DISCONNECTED`). A command can carry an identifier. The device returns it in `COMPLETED` when the broker acknowledged the command. A program that must know that a value reached the broker publishes it with QoS 1 or 2 and waits for this event. QoS 2 with MQTT 3.1.1 needs a clean session: without one, `write` fails with `Unsupported`. `write` fails with `MessageTooLarge` for a command that waits for an acknowledgement and is too long for the transmit buffer, and the session continues. The frame layouts are in the documentation of `device::mqtt`. The limits and the memory use are in the documentation of the `mqtt` module of this crate. `MqttClientDevice::new` takes the sizes of the receive and transmit buffers. A session allocates them when it starts, so an idle device uses no buffer memory.

A keep-alive time that is not zero also limits the TCP connection. The session ends with `ConnectionReset` when the broker sends no TCP segment for one and a half times that time. TCP probes each half of the keep-alive time keep a quiet connection with a living broker open. With a keep-alive time of zero, the TCP connection keeps the default limit of 180 seconds.

A `CONNECT` can ask for TLS when the firmware enables `transport_layer_security` and passes the TLS service to `MqttClientDevice::with_tls`. The server certificate is then verified as for any other TLS connection.

The Cargo feature `mqtt_last_will` adds a last will to `CONNECT`. It is off by default.

See the design decisions in [0375](../../documentation/decisions/0375-add-an-mqtt-client-device.md), [0407](../../documentation/decisions/0407-set-the-mqtt-last-will-in-the-connect-command.md) and [0423](../../documentation/decisions/0423-give-a-result-for-each-mqtt-command.md).

## TCP client

Enable the `tcp_client_device` Cargo feature to build `tcp_client::TcpClientDevice`. The feature defaults to off and adds no code or static data when disabled. The firmware mounts the device with `TcpClientDevice::mount` after it mounts an interface. The node is `/devices/network/tcp_client`, with read and write access for root and the group `network.clients` only. The packaged services with the `connect` right are the members of this group (decision [0410](../../documentation/decisions/0410-run-each-packaged-service-as-its-own-user.md)).

Each opening of the device is at most one plain TCP connection. An application sends the `CONNECT` control command with the host, the port and a time limit, then reads and writes the bytes. The interface is in the documentation of `device::tcp_client`. The memory use and the limits are in the documentation of the `tcp_client` module of this crate.

See the design decisions in [0399](../../documentation/decisions/0399-add-a-tcp-client-device.md).

## Multicast DNS

Enable the `multicast_dns` Cargo feature so the board answers multicast DNS queries for `<host name>.local` (A and AAAA records). The feature defaults to off and adds no code or static RAM when disabled.

The board must call `multicast_dns::Service::start` to start the responder. The service uses only the first available network interface.

The service reads `/configuration/system/multicast_dns.json` at startup. Root must own the file and be the only user who can write it.

```json
{
  "enabled": true,
  "host_name": "kitchen-display"
}
```

Both keys are optional. If the file is absent, the service uses the defaults. An invalid or unreadable file disables the responder, as does `"enabled": false`.

`host_name` is one label of up to 63 ASCII letters, digits or hyphens, with a letter or digit at each end. When absent, the label defaults to `xila-` and the last six lowercase hexadecimal digits of the interface hardware address. The service uses three random bytes if the interface has no hardware address. It appends `-` and four hexadecimal digits if it detects a name conflict during probing.

See the implementation decision and size measurements. [Decision 0349](../../documentation/decisions/0349-write-a-minimal-multicast-dns-responder.md)

### Names of other hosts

Enable the `multicast_dns_lookup` Cargo feature so that `Manager::resolve` finds a host of the local network by its `.local` name, for example `homeassistant.local`. The feature defaults to off and adds no code or static RAM when disabled. It needs about 5 KB of flash. It does not need the responder. Without the feature, these names go to the DNS servers, and most servers do not know them.

A lookup asks in one message for the addresses of the families that the interface has. It sends the message to the multicast group of each address family that the interface has. It asks at 0, 1 and 3 seconds. The first valid answer ends the lookup. The result has at most four addresses of each family, IPv4 first. Without an answer in five seconds, the lookup fails with `ResolveError::TimedOut`. A lookup uses the named interface or the first available one. Until its result, it needs about 1.4 KB of heap memory for a short name and at most 1.9 KB. It stores no answers. The board does not find its own `.local` name.

Multicast DNS has no authentication. The lookup drops messages from other networks and messages that do not match the query. But a host of the local network can still answer first with an address that it chooses. The effect depends on the connection:

- With TLS, the certificate must be valid for the `.local` name and must come from a trusted authority. Public authorities issue no certificates for these names, so the board needs the certificate of a private authority. If not, the connection fails before the client sends its credentials. An attacker can only prevent the connection.
- Without TLS, an MQTT client sends its user name and its password to the address of the attacker. The attacker can read them and can send false messages. Use TLS, or a fixed IP address on a network that you trust.

See the design decision in [0417](../../documentation/decisions/0417-resolve-local-names-with-a-one-shot-query.md).

### Service announcements

Enable the `multicast_dns_services` Cargo feature so that the responder also announces the network services of the board (DNS-SD, RFC 6763). A tool on the local network then finds the board without its host name, for example with `avahi-browse --resolve _http._tcp`. The feature defaults to off and adds no code or static RAM when disabled. It needs about 3.3 KB of flash. In heap memory, it needs 464 bytes to receive the longer messages, and about 0.4 KB for each service with a short text.

The board gives the list of its services at startup:

```rust,ignore
multicast_dns::Service::new(task_manager, network, time, virtual_file_system)
    .with_announcements(&[Announcement { service_type: "_http._tcp", port: 80, text: &["path=/"] }])?
    .start(task).await?;
```

The name of each service instance is the host name label. The list has one service for each type, and all records must fit a message of 1,232 bytes with the longest host name. This is enough for about four services with a short text. If they do not fit, `with_announcements` fails with `InvalidArgument`. The responder does not check that a program listens on the port.

Each host of the local network can read these records. Do not put a secret, a serial number or a user name in the text. Do not put the firmware version there either: it shows which boards have a known defect. Multicast DNS has no authentication: another host can announce the same service type, answer with a false address for this board, or claim its name so that the board selects a new one. A client must authenticate the board before it sends a secret, for example with TLS. See the design decision in [0420](../../documentation/decisions/0420-announce-services-with-dns-sd.md).
