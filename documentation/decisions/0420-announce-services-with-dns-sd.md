# 0420. Announce services with DNS-SD in the multicast DNS responder

- Status: Accepted
- Date: 2026-12-25
- Source: Recorded ([Core #1152](https://github.com/xila-project/core/issues/1152))
- Crates: `xila-network`, `xila`
- Review trigger: a program must add or remove a service at run time, or a board needs more services than one message can hold.

## Context

The responder of [0349](0349-write-a-minimal-multicast-dns-responder.md) answers only for `<host name>.local`. A tool cannot find a board without its name.

## Decision

The Cargo feature `multicast_dns_services` adds DNS-SD records (RFC 6763) to the responder: PTR, SRV and TXT records for each service, and the list of the types. It is off by default. The board gives a static list to `Service::with_announcements`, so the list needs no memory for entries and no lock. The task, the socket and the message buffer of the responder do the work.

- The instance name is the host name label. It is unique on the network after the probes, and a name conflict changes both names.
- An answer has all records of the service and the addresses. A client then needs one question, and the responder keeps no state for each record. The SRV and TXT records are in the answer section, not in the additional section that RFC 6763 section 12.1 recommends.
- All records fit one message of 1,232 bytes, so no IPv6 link divides it. The constructor refuses a longer list. It calculates with the longest host name, so there is room for about four services with a short text. The receive buffer has the same size. If not, a board could not read the answer of another board that defends the same name.

## Security

Each host of the local network can read the records, so the text must not have secrets, data that identify a person, or the firmware version. Multicast DNS has no authentication: a host can claim the name of the board or answer in its place. The announcement only helps to find a board. It does not prove its identity.

The source address of a question can be false, and an answer can be 40 times larger than its question. The responder sends at most ten unicast answers each second. A flood can thus stop the unicast answers to other clients, but not the multicast answers.

## Alternatives that were rejected

- The crates `edge-mdns` 0.9.0 and `mdns-proto` 0.3.0: they replace the responder. The first one needs 22 KB of flash ([0349](0349-write-a-minimal-multicast-dns-responder.md)). The second one has 28,000 lines and needs smoltcp 0.13, and Core uses 0.14.
- Services that programs register: this needs a lock, a limit for each program and a removal at its end. No program needs it now.

## Impact on the design priorities

The size probe (`thumbv7em-none-eabihf`, 25 December 2026) needs 191,164 bytes of flash with the responder and 194,460 with one service too: 3,296 bytes more. Static RAM does not change. The receive buffer needs 464 bytes more of heap memory. The two transmit messages and the message under construction grow with the names and the text: by about 0.4 KB in total for one `_http._tcp` service with a short text and the default name.

## Consequences

- The records have a time to live of 120 seconds instead of 75 minutes, because the responder sends no message when it stops or changes its name.
- The responder answers without the random delay of RFC 6762 section 6. One rate limit applies to all multicast answers, and one to all unicast answers. A client repeats a question without an answer.
- There are no subtypes and no negative answers. [Core #1128](https://github.com/xila-project/core/issues/1128) stays open.
