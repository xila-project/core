# 0375. Add an MQTT client device

- Status: Accepted
- Date: 2026-12-16
- Source: Recorded ([Core #1258](https://github.com/xila-project/core/issues/1258))
- Crates: `xila-network`, `xila-device`, `xila`
- Review trigger: an application needs MQTT 5 properties, a will message, enhanced authentication or a result for each command ([Core #1276](https://github.com/xila-project/core/issues/1276)), or a maintained `no_std` MQTT client smaller than `minimq` appears.

## Context

Applications cannot talk to an MQTT broker. WebAssembly guests have no sockets, so they reach the network through device nodes, as they do for HTTP and HTTPS.

Core has TCP, DNS and an optional Transport Layer Security (TLS) stream (decision 0338). It has no MQTT client. A client needs the packet codec, the keep-alive timer and the acknowledgement handshakes for QoS 1 and 2. Writing these in Core costs flash memory and review time.

## Decision

Add the module `mqtt` to `xila-network`, gated behind the Cargo feature `mqtt` (`xila/mqtt`). Use the crate `minimq` 0.13 with `default-features = false`. It supports MQTT 3.1.1 and MQTT 5, uses `embedded-io-async` and needs no allocator inside the client: the caller gives the receive and transmit buffers.

Expose one character device, `MqttClientDevice`, mounted at `/devices/network/mqtt_client`. One opening is one session. The application writes command frames and reads event frames. One `write` carries one command (connect, subscribe, unsubscribe, publish, disconnect).

Define the frame layouts in the `device` crate (`device::mqtt`), as the I2C, CAN, ADC and PWM devices do. The connect command carries `ABI_VERSION` and a reserved field. The device rejects an unknown version, an unknown flag, a non-zero reserved field and a password without a user name with `InvalidArgument`. A guest library needs no copy of the numbers ([Applications #525](https://github.com/xila-project/applications/issues/525)).

A task of the task manager runs each session. It selects between the commands, the closing of the last opening and the incoming packets. A command comes first, so that a broker that never pauses cannot delay the commands. A single `Stream` type wraps a TCP socket or a TLS connection, so the client code exists once in flash memory. TLS needs the Cargo feature `transport_layer_security` and `MqttClientDevice::with_tls`. The device never falls back to plain TCP.

The session depends on two behaviours that the decision fixes:

- The TLS `write` is cancel safe ([Core #1274](https://github.com/xila-project/core/pull/1274)). The session drops the incoming packet future when a command arrives. A TLS write that consumed its bytes before a cancel would send them twice.
- When the application closes the device, the session sends the commands that the device accepted, then sends a `DISCONNECT` packet. The command that runs has two seconds to finish, and the commands that wait have two more. The packet has two seconds, and the close of the connection has two more. Thus a session with a connection ends at most eight seconds after the close, and at most four seconds after a `DISCONNECT` command. When a command does not finish in time, the session sends no packet and closes the connection, so that the broker gets the bytes that wait in the socket. The session does not wait for acknowledgements. A connection that is under way keeps its limit of fifteen seconds. The name resolution, the connection, the TLS handshake and the MQTT handshake share that limit, so a close during the connection takes at most 21 seconds.

A keep-alive time that is not zero also sets a time limit on the TCP socket, plain or TLS ([Core #1459](https://github.com/xila-project/core/issues/1459)). The client library counts the keep-alive time from the last packet that it sent, so it sends no ping while the application publishes often. It also waits without a limit for the TCP acknowledgement of what it wrote, a ping included. The limit is one and a half times the requested keep-alive time, the limit that an MQTT broker applies to a silent client. When it expires, the session ends with `ConnectionReset`, which releases a command that waits.

The smoltcp 0.14 socket aborts when no segment arrived from the peer for the limit. It does so also with an empty transmit buffer, although its documentation names that case only with TCP keep-alive. Therefore the session also sends a TCP keep-alive probe each half of the keep-alive time. A living broker answers it, also when it has no MQTT packet to send or when the application does not read its events. On a socket with a time limit, `TcpSocket::flush` returns `ConnectionReset` while the reset packet cannot leave, because a lost network can keep it forever. After the packet left, `flush` returns `Ok`, and the next `read` or `write` returns `ConnectionReset`. On a socket without a time limit, `flush` waits for the reset packet of an abort.

A broker can replace the keep-alive time (MQTT 5 Server Keep Alive). The client library does not report that value, so the socket limit uses the requested one. The TCP probes keep the session open in that case too. With a requested time of zero, the socket keeps the default limit of [0464](0464-limit-a-silent-tcp-connection.md).

A command waits while publications that wait for an acknowledgement fill the client buffer or its eight slots. The wait ends when the broker acknowledges them. The device checks the size of a frame when the application writes it, so that its packet fits an empty buffer. A command that still does not fit when nothing waits for an acknowledgement ends the session.

The final event (`DISCONNECTED`) needs no allocation. The reader takes it from the session state when the session ended and the event queue is empty. An empty frame in the queue only wakes a reader that waits. A reader cannot wait for ever after an allocation failure.

The buffer sizes are run-time values of `Configuration` (default 1,024 bytes each). A session allocates them when it starts. The event queue and the command queue each hold one frame.

A fuzz target (`mqtt_command`) checks the command parser, as for the other parsers of guest input.

## Impact on the design priorities

Flash memory and static RAM, measured on 2026-12-16 on the WT32-SC01 Plus firmware (`xtensa-esp32s3-none-elf`, `release-embedded`, Core patched to this change), as `tools/ci/size_report.py` counts the sections:

| Build | Flash | Static RAM |
| --- | ---: | ---: |
| Without `mqtt` | 2,830,069 B | 236,764 B |
| With `mqtt` | 2,874,717 B | 236,836 B |
| With `transport_layer_security` | 3,195,301 B | 238,940 B |
| With `transport_layer_security` and `mqtt` | 3,242,637 B | 239,012 B |

- Flash memory: the feature adds 44,648 B without TLS and 47,336 B with TLS. The client crate alone is 26,587 B of `.text` in an isolated probe on `riscv32imc-unknown-none-elf`. The rest is the session task, the frame codec, the TCP and DNS path and the device. With the feature off, the build adds no code and no static data.
- Static RAM: the feature adds 72 B.
- Heap RAM of one session, with the default buffers and a plain TCP connection. The figures count the largest case:

  | Part | Bytes |
  | --- | ---: |
  | Client buffers (receive and transmit) | 2,048 |
  | TCP socket buffers | 2,048 |
  | Three event frames (one queued, one read by the application, one waiting for room) of up to 1,030 B | 3,090 |
  | Two command frames (one queued, one run by the worker) of up to 1,016 B | 2,032 |
  | Credentials, only with a user name (up to 510 B) | 510 |
  | Session future (measured on x86_64, 64-bit pointers) | 3,104 |
  | Total, largest case | about 12.5 KiB |

  An idle session that waits for messages holds about 7.2 KiB (the buffers and the future). The connect frame lives only until the MQTT handshake ends. The password in the connect frame, in the credentials and in the transmit buffer (the client encodes the connect packet into it) is overwritten when the buffer is freed. The client keeps the credentials for the whole session, because `minimq` borrows them for a reconnection that the device never makes.
- Heap RAM of a TLS session: the same, without the TCP socket buffers, plus the buffers of one TLS slot (about 28 KiB: 16.6 KiB of inbound records, 3 KiB of outbound records and two socket buffers of 4 KiB). The connect future (about 3.9 KiB) lives on the heap during the handshake only. The session future is 3,584 B on x86_64. The TLS future was 7,848 B in the session before it moved to the heap.
- CPU time: the session task sleeps until a packet, a command or the keep-alive deadline.
- Security and stability: every length of a command frame is checked before use. A TLS request without the TLS service ends the session with `Unsupported`. The TLS connection verifies the certificate chain and the host name.
- Maintainability: the protocol code stays in a maintained crate. Core owns the device, the session and the frame codec.

## Alternatives that were rejected

1. `rust-mqtt` 0.6: supports MQTT 5 only and measured 48,867 B of `.text` in the same probe, 22,280 B more than `minimq`.
2. `mountain-mqtt`, `mqtt-async-embedded`, `mqtt-protocol-core`, `mqttrs`, `mqttbytes`, `embedded-mqtt`: unmaintained, synchronous or only a packet codec. Using one would mean writing the keep-alive and handshake logic in Core.
3. `rumqttc` and `ntex-mqtt`: need `std` and an allocator-heavy runtime.
4. A new client written in Core: costs more review and flash memory than reuse of `minimq`.
5. One device node for each topic: needs a mount for each subscription, and one session already has one stream of events.
6. Keep the frame constants private to `xila-network`: every guest library would copy the numbers, and no frame would carry a version.

## Consequences

Boards with tight flash memory leave `mqtt` disabled. A guest application opens `/devices/network/mqtt_client` and exchanges frames. The guest API and the shell command are tracked in [Applications #525](https://github.com/xila-project/applications/issues/525). The firmware mount is tracked in [Platforms #519](https://github.com/xila-project/platforms/issues/519).

The first version has these limits:

- No result for each command. Decision [0423](0423-give-a-result-for-each-mqtt-command.md) adds it. A refused subscription ends the session with `ProtocolError`.
- The device carries no MQTT 5 properties, will message or enhanced authentication, and one opening is one broker.
- Closing the device sends the accepted commands but does not wait for acknowledgements.
- TLS needs synchronized network time. Before the first synchronization, a TLS connect ends the session with `InvalidState`. A broker with a private certificate authority needs that authority in the trust store.
- A TLS session keeps one TLS connection slot for its whole life. The firmware shares the slots of the HTTPS client, so long TLS sessions can block HTTPS requests ([Platforms #519](https://github.com/xila-project/platforms/issues/519)).
- The session does not read from the broker while an event waits for the application. The broker can close a session that the application does not read.
- A blocking `write` can wait for ever when the application does not read events. While the event queue is full, the session waits for room in it and takes no commands. When the command queue is full, the next `write` waits. An application with one task and blocking reads and writes must open the device in non-blocking mode and poll it, or read and write from two tasks.

## References

- [Core #1258](https://github.com/xila-project/core/issues/1258)
- [Core #1274](https://github.com/xila-project/core/pull/1274)
- [Core #1276](https://github.com/xila-project/core/issues/1276)
- [Core #1277](https://github.com/xila-project/core/issues/1277)
- [Applications #525](https://github.com/xila-project/applications/issues/525)
- [Platforms #519](https://github.com/xila-project/platforms/issues/519)
- [`devices/src/mqtt.rs`](../../devices/src/mqtt.rs)
- [`subsystems/network/src/mqtt.rs`](../../subsystems/network/src/mqtt.rs)
- [Decision 0338](0338-verified-tls-service.md)
