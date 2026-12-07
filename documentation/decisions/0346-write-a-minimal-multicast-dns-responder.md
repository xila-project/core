# 0346. Write a minimal multicast DNS responder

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

The responder handles one host name label under `.local` (RFC 1123, up to 63 bytes, defaulting to `xila-` plus three bytes of the hardware address or random bytes) and A and AAAA address records only. It probes three times, defends the name by appending a 4-hex-digit suffix on conflict, announces on start-up and address changes, enforces the 1-second multicast rate limit, honors known-answer suppression and answers legacy unicast queries.

All packet parsing and encoding operates on caller-provided buffers with no heap allocation during packet handling. The parser rejects forward or out-of-header name compression pointers, caps pointer jumps at eight and checks every slice access. Both the packet parser and the configuration parser have `cargo-fuzz` targets.

When `enabled` is `false` in `/configuration/system/multicast_dns.json`, `Service::start` returns `Ok(None)` without opening a UDP socket or spawning a task.

## Impact on the design priorities

Measured on 2026-12-07 with the Core size probe (`thumbv7em-none-eabihf`, `release-embedded`, Rust 1.97.0, Clang 22.1.8):

| Profile | `.text` | `.rodata` | `.data` | `.bss` | Flash | Static RAM |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `default` (feature off) | 182,436 B | 5,412 B | 152 B | 20 B | 188,000 B | 172 B |
| `multicast_dns` (feature on) | 197,556 B | 5,844 B | 152 B | 24 B | 203,552 B | 176 B |

- RAM: Zero static RAM and zero code when `multicast_dns` is disabled at compile time. When enabled at compile time, the probe links 4 extra bytes in `.bss` (`Manager::random_u32` one-time log flag). At run time, when `enabled` is `false`, `Service::start` allocates only a temporary 513-byte file read buffer and keeps no socket or task. When running, the responder keeps one 512-byte scratch buffer, the label string and one UDP socket (768-byte receive buffer for 3 datagrams, 512-byte transmit buffer for 2 datagrams).
- Flash memory: 15,552 bytes total in the Core size probe compared to `default` (which does not previously link UDP socket operations, `miniserde`, `task::sleep`, `embassy_futures::select` or file statistics).
- CPU time: Negligible; the task sleeps until UDP frames arrive or probe, announcement and 10-second address check timers expire.
- Security and stability: Configuration files are read only when root-owned and not writable by other users or non-root groups. Packet parsing bounds all lengths and pointer jumps and is fuzzed with libFuzzer and AddressSanitizer.
- Maintainability: Self-contained in `subsystems/network/src/multicast_dns/` with no new crate dependencies.

## Alternatives that were rejected

1. `edge-mdns`: Costs about 22 KB of flash before adding the `edge-nal` adapter and probing, duplicates `rand_core` and requires larger caller buffers for full DNS-SD support that Core does not yet need.
2. Wait for an upstream crate: No timeline.

## Consequences

Boards with tight flash budgets keep `multicast_dns` disabled at compile time. Boards that enable it can still switch it off at run time through `/configuration/system/multicast_dns.json`. Service discovery (PTR, SRV, TXT) remains deferred to a follow-up if needed.

## References

- [Core #1094](https://github.com/xila-project/core/issues/1094)
- [`subsystems/network/src/multicast_dns.rs`](../../subsystems/network/src/multicast_dns.rs)
- [`fuzz/fuzz_targets/multicast_dns_message.rs`](../../fuzz/fuzz_targets/multicast_dns_message.rs)
- [`fuzz/fuzz_targets/multicast_dns_configuration.rs`](../../fuzz/fuzz_targets/multicast_dns_configuration.rs)
