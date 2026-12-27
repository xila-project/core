# 0464. Limit a silent TCP connection

- Status: Accepted
- Date: 2026-12-27
- Source: Recorded ([Core #1601](https://github.com/xila-project/core/issues/1601))
- Crates: `xila-network`, `xila-abi-application`
- Review trigger: a program on a battery keeps a silent connection open, or a program needs a connection to a peer that sleeps for more than 180 seconds.

## Context

A TCP socket had no time limit and sent no keep-alive packet, unless the caller set them. A peer that disappeared without a reset was never found, so a read could wait for ever.

## Decision

`Manager::new_tcp_socket` sets a keep-alive of 60 seconds and a time limit of 180 seconds. The stack sends two keep-alive packets before the limit, so one of them can get lost. A living peer answers them, so a silent connection stays open. A caller can change or remove both values.

- **Listening socket**: a socket that waits for a client has no limit. A handshake has the shorter limit of 10 seconds of [0455](0455-limit-an-incomplete-tcp-handshake.md), and the socket then listens again. Keep both limits: the limit of 180 seconds alone closes a listening socket with an incomplete handshake.
- **MQTT**: a session sets its own values. With a keep-alive of zero, it now has the default, in place of no limit ([0375](0375-add-an-mqtt-client-device.md)).
- **Caller with a shorter limit**: a limit below 60 seconds without a shorter keep-alive ends a silent connection to a living peer, as before. The HTTP client of Platforms does this with 15 seconds.
- **HTTPS client of Platforms**: it sets no limit on the socket. Each wait on the network keeps its limit of 15 seconds. While the application does not read, the connection now has the default limit.
- **`flush`**: on a socket with a time limit, `flush` does not wait for the reset packet of an abort. Each socket now has a limit, so the listener of the native interface waits for this packet itself. Without this, a refused client of the other address family would not get the reset.

The native interface has no function to change the values. A connection attempt with a timeout of zero now ends after 180 seconds.

## Alternatives that were rejected

- A keep-alive of 10 seconds and a limit of 30 seconds. It finds a dead peer sooner, but each silent connection wakes the radio six times more often.
- A time limit without a keep-alive. It also ends silent, healthy connections.
- A limit in each program. Each program must know the defect.

## Impact on the design priorities

Measured on 2026-12-27 for `thumbv7em-none-eabihf` with the default size probe.

- Flash memory: 72 bytes less (189,460 to 189,388). The creation of the socket is now one ordinary function outside the asynchronous one, which saves more than the two values cost. The probe does not contain the native interface.
- RAM: no change.

- CPU time and power: one small packet and its answer each 60 seconds for each silent connection.

## Consequences

- A connection to a peer that cannot answer for 180 seconds ends, for example a computer that sleeps.
- `read`, `write` and `flush` return `ConnectionReset` at the limit, because the socket does not record why it closed.
