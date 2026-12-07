# 0349. Write a minimal multicast DNS responder

- Status: Accepted
- Date: 2026-12-06
- Source: Recorded ([Core #1094](https://github.com/xila-project/core/issues/1094))
- Crates: `xila-network`, `xila`
- Review trigger: DNS Service Discovery (DNS-SD) records for multiple services are required, or `edge-mdns` shrinks below the cost of this implementation.

## Context

A board is reachable only by its IP address. Reaching a board from a browser, `ping` or `ssh` without looking up a DHCP lease requires multicast DNS (RFC 6762) so the board responds to `<host name>.local`.

The network subsystem already enables smoltcp `multicast`, `proto-ipv4`, `proto-ipv6` and `socket-udp`. An evaluation of `edge-mdns` 0.9.0 (`no_std`, `no_alloc`) on `thumbv7em-none-eabihf` with the `release-embedded` profile and a stub socket measured 21,772 bytes of `.text` and 376 bytes of `.rodata`, before adding an `edge-nal` UDP socket adapter or probing and conflict detection. It also adds three dependency crates (`domain`, `heapless` 0.9, `rand_core` 0.10 alongside Core's `rand_core` 0.6) and requires two caller buffers of at least 512 bytes.

## Decision

Implement a minimal multicast DNS responder inside `xila-network`, gated behind the optional `multicast_dns` Cargo feature (`xila/multicast_dns`) and a run-time switch in `/configuration/system/multicast_dns.json`.

The responder serves A and AAAA records for one host name under `.local`. The label has up to 63 bytes as specified in RFC 1123. The default is `xila-` followed by three bytes of the hardware address or three random bytes in hexadecimal. The responder probes three times before it announces the name. It probes again after a detected address or link change or a conflict with its claimed name. It appends a four-digit hexadecimal suffix if a conflict occurs during probing.

The responder limits multicast answers to one per second. It can answer probes by multicast after 250 milliseconds. It suppresses known answers and sends unicast answers only to peers on a local subnet. A two-second transmit deadline clears the socket queues if the stack cannot dispatch a datagram.

All packet parsing and encoding operates on caller-provided buffers with no heap allocation during packet handling. The parser rejects forward or out-of-header name compression pointers, caps pointer jumps at eight and checks every slice access. Both the packet parser and the configuration parser have `cargo-fuzz` targets.

When `enabled` is `false` in `/configuration/system/multicast_dns.json`, `Service::start` returns `Ok(None)` without opening a UDP socket or spawning a task. It also disables the responder if the file is invalid or unreadable.

## Impact on the design priorities

Measured on 2026-12-07 with the Core size probe (`thumbv7em-none-eabihf`, `release-embedded`, Rust 1.97.0, Clang 22.1.8):

| Profile | `.text` | `.rodata` | `.data` | `.bss` | Flash | Static RAM |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `default` (feature off) | 182,476 B | 5,412 B | 152 B | 20 B | 188,040 B | 172 B |
| `multicast_dns` (feature on) | 198,916 B | 5,844 B | 152 B | 24 B | 204,912 B | 176 B |

- RAM: Zero static RAM and zero code when `multicast_dns` is disabled at compile time. When enabled at compile time, the probe links 4 extra bytes in `.bss` (`Manager::random_u32` one-time log flag). When running with a two-address interface limit, the responder keeps a 143-byte scratch buffer, the label string and one UDP socket. The socket uses a 768-byte receive buffer for three datagrams and a 286-byte transmit buffer for two datagrams.
- Flash memory: The feature adds 16,872 bytes to the Core size probe. This includes UDP socket operations, `miniserde`, `task::sleep`, `embassy_futures::select` and file statistics.
- CPU time: The task sleeps between UDP socket events and the probe, announcement, transmit and interface check deadlines.
- Security and stability: Configuration files are read only when root-owned and not writable by other users or non-root groups. Packet parsing bounds all lengths and pointer jumps and is fuzzed with libFuzzer and AddressSanitizer.
- Maintainability: Self-contained in `subsystems/network/src/multicast_dns/` with no new crate dependencies.

## Alternatives that were rejected

1. `edge-mdns`: Costs about 22 KB of flash before adding the `edge-nal` adapter and probing, duplicates `rand_core` and requires larger caller buffers for full DNS-SD support that Core does not yet need.
2. Wait for an upstream crate: No timeline.

## Consequences

Boards with tight flash budgets can leave `multicast_dns` disabled at compile time. Boards that enable it can switch it off at run time through `/configuration/system/multicast_dns.json`. The responder serves the first available network interface. Service discovery (PTR, SRV, TXT) remains outside the scope of this decision.

## References

- [Core #1094](https://github.com/xila-project/core/issues/1094)
- [Core #1128](https://github.com/xila-project/core/issues/1128)
- [`subsystems/network/src/multicast_dns.rs`](../../subsystems/network/src/multicast_dns.rs)
- [`fuzz/fuzz_targets/multicast_dns_message.rs`](../../fuzz/fuzz_targets/multicast_dns_message.rs)
- [`fuzz/fuzz_targets/multicast_dns_configuration.rs`](../../fuzz/fuzz_targets/multicast_dns_configuration.rs)
