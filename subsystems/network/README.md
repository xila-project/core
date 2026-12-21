# Network

The `network` crate runs the network stack (smoltcp). It owns the interface manager, the sockets, the Simple Network Time Protocol (SNTP) service and the loopback interface. It mounts each interface at `/devices/network/<name>`.

## Interface controls

An interface accepts the generic controls of kind byte `b'n'` (`GET_KIND`, `SET_STATE`, `GET_IP_ADDRESS`, `ADD_ROUTE` and the others). Their payloads are the address and route types of this crate. The manager answers them from the live stack state. A blocking control waits while the interface runner or a socket holds the stack. A nonblocking or synchronous control returns `WouldBlock` in that case.

`SET_STATE` wakes the interface runner. A disabled interface suspends packet
processing and waits for socket activity or an interface change. Caller-owned
timers continue to run. The runner checks protocol deadlines when packet
processing resumes. It still frees dropped TCP sockets by their retirement
deadline while the interface is disabled.

## Device contracts

The portable device contracts are not in this crate. The Wi-Fi control contract is `device::wifi` in the [device layer](../../devices/README.md). A Wi-Fi driver implements it and a caller imports it from `device`. `network` does not re-export it. See [0075](../../documentation/decisions/0075-d6-network-device-contracts.md).

A driver reports the interface kind and the link state with `GET_KIND`,
`IS_LINK_UP` and `InterfaceKind`. A driver can call
`Manager::notify_link_change` after a link change. The call wakes the runner and
the readiness waiters. No driver calls it yet. A disabled interface processes no
packets after this call.

## Verified TLS

Enable `transport_layer_security` in the firmware. Configure the network
manager once with `Manager::configure_tls`. Supply the number of concurrent
connections, the trust store publisher's Ed25519 public key and the firmware
build epoch when available. Certificate validation requires a network time
sample since boot. System UTC must still come from the network and must be at
or after the build epoch and the latest time observed by TLS.

`Service::connect` waits for a slot, resolves and connects to the server, then
authenticates it before returning a byte stream. Use the host name from the
request as the server name. The stream implements `embedded_io_async`. The
caller limits read and write times and drops the stream when it cancels a
write. The slot remains in use until the network stack frees the TCP buffers.
A socket can remain in the stack for up to 15 seconds after drop.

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

An application writes one command frame for each `write` call (`CONNECT`, `SUBSCRIBE`, `UNSUBSCRIBE`, `PUBLISH`, `DISCONNECT`) and reads event frames (`CONNECTED`, `MESSAGE`, `DISCONNECTED`). The frame layouts are in the documentation of `device::mqtt`. The limits and the memory use are in the documentation of the `mqtt` module of this crate. `MqttClientDevice::new` takes the sizes of the receive and transmit buffers. A session allocates them when it starts, so an idle device uses no buffer memory.

A `CONNECT` can ask for TLS when the firmware enables `transport_layer_security` and passes the TLS service to `MqttClientDevice::with_tls`. The server certificate is then verified as for any other TLS connection.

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
