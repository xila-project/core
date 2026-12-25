# 0417. Resolve `.local` names with a one-shot multicast DNS query

- Status: Accepted
- Date: 2026-12-25
- Source: Recorded ([Core #1374](https://github.com/xila-project/core/issues/1374))
- Crates: `xila-network`, `xila`
- Review trigger: smoltcp asks both multicast groups at the same time and accepts the answers described below, or a program needs a cache of `.local` names.

## Context

Home Assistant uses the name `homeassistant.local`. The DNS servers do not know
the names under `.local`, so the user must type an address that can change.

The feature `socket-mdns` of smoltcp 0.14 resolves such a name, but it asks the
IPv6 group first and the IPv4 group 10 seconds later. On a network with IPv4
only, each lookup takes 10 seconds, and a name without an answer fails after 20
seconds ([smoltcp #1073](https://github.com/smoltcp-rs/smoltcp/issues/1073)). It
also refuses an answer that has the cache-flush bit, and it does not check that
the answer comes from the local network.

## Decision

The Cargo feature `multicast_dns_lookup` adds a lookup to `Manager::resolve` for
the names that end with `.local`. It is off by default. The lookup is a one-shot
query (RFC 6762 section 5.1). A temporary UDP socket sends the questions for the
address families of the interface to the group of each family at the same time.
It sends them again after 1 and 3 seconds. The lookup ends with `TimedOut` after
5 seconds. It must also work without the responder, so it has its own socket.

The lookup uses the name and record reader of the responder. The reader follows
at most eight compression pointers, and each pointer must go backward. An answer
is valid only if:

- its source is port 5353 of a host in a subnet of the interface or with a
  link-local address;
- it is a response without an error and has the identifier of the query;
- a record has the name and a type of the query and a time to live above zero;
- the address is not a loopback, multicast, broadcast or unspecified address.

The first valid answer is the result, with at most four addresses of each family.
There is no cache, so each connection asks again.

## Security

Multicast DNS has no authentication. A host of the local network can answer
first with an address that it chooses. With TLS, the client verifies the
certificate for the `.local` name before it sends data, so the credentials stay
secret. Without TLS, an MQTT client sends its credentials to the attacker.

## Alternatives that were rejected on 25 December 2026

- `smoltcp/socket-mdns`: see the context. A caller cannot change the waits.
- `edge-mdns` 0.9.0: a responder without a lookup of a host. It needs 22 KB of
  flash ([0349](0349-write-a-minimal-multicast-dns-responder.md)).
- `mdns-proto` 0.3.0 with `hick-smoltcp` 0.2.0: 28,000 lines with tests. It needs
  smoltcp 0.13, and Core uses 0.14. It adds `rand_core` 0.10 and `thiserror`.
- `anyway-dns` 0.1.0-beta.14 (license AGPL-3.0) and `opslag` 0.2.3 (adds `nom`).
- A cache: it needs memory all the time, for one name in most programs.

## Impact on the design priorities

The size probe (`thumbv7em-none-eabihf`, `release-embedded`, 25 December 2026)
with the MQTT client needs 212,512 bytes of flash without the lookup and 217,668
with it: 5,156 bytes more. Static RAM grows by 4 bytes, for the flag of the random
number generator. The `resolve` future grows from 224 to 232 bytes, because the
lookup future (464 bytes) is on the heap. With the feature off, it adds no code.

A lookup needs about 1.4 KB of heap memory for a short name and at most 1.9 KB:
its future, and the buffers from their sizes. The memory is free after the result.

## Consequences

- A lookup of an absent host, or of an address family that the host does not
  have, takes 5 seconds. The lookup does not read NSEC records.
- An answer of more than 512 bytes is dropped.
