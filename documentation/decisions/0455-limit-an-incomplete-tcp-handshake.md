# 0455. Limit the time of an incomplete TCP handshake

- Status: Accepted
- Source: [Core #1581](https://github.com/xila-project/core/issues/1581)
- Date: 2026-12-26
- Crates: xila-network
- Review trigger: a listener gets a backlog of more than one socket, or a client on a slow network needs more than 10 s for its handshake.

## Context

A native listener has one socket. After a SYN, the socket is in the state SYN-RECEIVED. It leaves this state after an acknowledgement, a reset, the loss of the local address, or the time limit of the socket. smoltcp sends the SYN with acknowledgement again, but it has no default time limit. One SYN without an acknowledgement then refuses each other client.

## Decision

A listening socket that stays in SYN-RECEIVED for 10 s listens again. The device sends no packet for this. The stack poll of the network subsystem holds the deadline, so the limit applies also while the program does not wait in `accept`. `TcpSocket::listen` starts the limit, so a build without a listener does not contain its code.

The stack follows one handshake at a time. When several listeners have incomplete handshakes, they get their limits one after the other: listener number n waits for n times 10 s at most. An established connection has no limit from this decision. The time limit that a program sets on a socket does not change.

The value of 10 s permits some transmissions of the SYN with acknowledgement. It is also short for a client that waits for the listener.

## Alternatives that were rejected

- Keep a deadline for each socket in a list. It needs more flash memory, for a case with several listeners under attack.
- Set the time limit of the smoltcp socket, and remove it in `accept`. This limit also aborts an established connection without traffic, and that connection waits during an exchange of the program. The web server permits an exchange of 60 s.
- Set the time limit of the smoltcp socket, and remove it after the handshake. The stack cannot distinguish this limit from a limit that the program sets.
- Leave the limit to each program. Each program must know the defect, and a new listener also closes a handshake that is almost complete.

## Impact on the design priorities

- RAM: one deadline and one function pointer in each interface. No heap and no static RAM.
- CPU time: after the first listener, each stack poll reads the state of the TCP sockets. No timer.
- Security: one incomplete handshake holds one listener for 10 s at most. A sender that repeats its SYN can still take the listener again.

## Consequences

A client whose handshake needs more than 10 s cannot connect.
