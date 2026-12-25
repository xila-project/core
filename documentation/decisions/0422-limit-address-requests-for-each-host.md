# 0422. Limit address requests for each host

- Status: Accepted
- Date: 2026-12-25
- Source: Recorded ([Core #1420](https://github.com/xila-project/core/issues/1420))
- Crates: `xila-network`, and each Cargo workspace that builds it
- Review trigger: a smoltcp release contains [smoltcp #1246](https://github.com/smoltcp-rs/smoltcp/pull/1246), or its reviewers select another correction.

## Context

An application that connects to several hosts, for example a gateway that reads Modbus TCP meters, waits for the hosts that do not answer. It must not wait for the others.

smoltcp 0.14.0 keeps one time limit for all address requests of an interface (ARP and neighbour discovery). After each request, it sends no request to any host for one second. The request to a silent host is sent again each second and starts the limit again. Each socket that waits for an address also waits for one second. The two waits have the same length, so the sockets of the other hosts can find the limit active each time, for as long as a connection to the silent host is open.

The limit also stops the request for the gateway when its address entry expires after 60 seconds. Then a silent local host also delays traffic to the Internet.

No lock of Core is involved. The public interface of smoltcp cannot change or clear the limit.

## Decision

Replace smoltcp with the commit of smoltcp #1246 in `[patch.crates-io]`, pinned with its full hash. The commit keeps the address of the last request with the time limit, and applies the limit only to that address (RFC 1122, section 2.3.2.1).

Add the same entry to `fuzz/Cargo.toml` and `tools/size_probe/Cargo.toml`, because Cargo reads this table only from the root of a workspace.

A test of the network manager opens a connection to a silent host, then a connection to a host that answers. The second connection must open while the first one waits.

## Consequences

- The correction needs no code in Core. The interface state grows by one address, less than 32 bytes for each interface.
- The commit is not in a release, and upstream has not merged it. It contains the changes of the upstream main branch after 0.14.0. Most of them are corrections of the TCP retransmission timer and of the zero-window probe. The other new interfaces are not used.
- Each firmware workspace, such as Platforms, needs the same entry. Without it, the firmware uses smoltcp 0.14.0 and keeps the delay, and Core still builds.
- Remove the three entries when a release contains the correction.

## Alternatives

- **Send the address requests from Core.** Core would build the ARP and neighbour discovery packets in the device layer. This is much more code, and it does not correct the request for the gateway.
- **Copy smoltcp into Core.** The copy needs maintenance for a change of about ten lines.
- **Keep a branch of smoltcp 0.14.0 with only this change.** It brings no other upstream change, but it needs a new repository. It is the fallback if the upstream commits cause a fault.
- **Wait for a release.** The delay stays, and upstream has no date for the release.
