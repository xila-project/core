# 0450. Answer negatively for a missing IPv6 address

- Status: Proposed
- Date: 2026-12-26
- Source: Recorded ([Core #1128](https://github.com/xila-project/core/issues/1128))
- Crates: `xila-network`
- Review trigger: a supported board has an interface with IPv6 addresses only, or the size limit of the multicast DNS responder gets room for a tie-break of probes.

## Context

The responder of [0349](0349-write-a-minimal-multicast-dns-responder.md) gave no answer for a record that the host does not have. A querier that asked for the AAAA record waited until its time limit. The responder also has no tie-break for simultaneous probes (RFC 6762 section 8.2).

## Decision

- A question for the AAAA record of a host without IPv6 address gets an NSEC record that lists the type A (RFC 6762 section 6.1). A legacy querier gets no NSEC record.
- A host without IPv4 address sends no NSEC record for the type A. A question for another type that the name does not have, for example TXT or HTTPS, gets no answer. Section 6.1 requires a negative answer in these two cases too.
- The responder has no tie-break. A probe of another host for the same name during the probes of the board is a conflict ([Core #1604](https://github.com/xila-project/core/issues/1604)).

This replaces the absence of negative answers in [0420](0420-announce-services-with-dns-sd.md).

## Alternatives that were rejected

- NSEC for a missing A record too. The largest message then grows by 14 bytes, and the buffers of the task by 42 bytes, for an interface that no board has.
- A tie-break of the address records and of the service records. It costs 1,280 bytes of flash. 176 bytes were free below the size limit.

## Impact on the design priorities

Flash on `thumbv7em-none-eabihf`, measured with the size probe: 96 bytes more with `multicast_dns` and 272 bytes more with `multicast_dns_services`. No new buffer and no new state.

## Consequences

Two hosts with the same configured name that probe at the same time both take another name.

A service instance has no NSEC record.
