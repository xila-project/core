# 0449. Limit multicast DNS answers for each record

- Status: Proposed
- Date: 2026-12-26
- Source: Recorded ([Core #1128](https://github.com/xila-project/core/issues/1128))
- Crates: `xila-network`
- Review trigger: the responder gets a second socket for another reason, or one datagram can be removed from a send queue.

## Context

The responder of [0349](0349-write-a-minimal-multicast-dns-responder.md) has one socket and one multicast time. A unicast answer to a host that does not answer address requests stays at the head of the send queue. The multicast messages behind it wait until the transmit deadline discards them. An answer also delays each other answer for one second.

## Decision

- Before each multicast message, the responder discards the send queue if it is not empty and a unicast answer was queued after the last multicast message. The querier repeats its question. The multicast message leaves within one second.
- A probe that asks for a unicast answer gets a multicast answer while such a unicast answer waits.
- The responder keeps one time for the IPv4 addresses, the IPv6 addresses, the list of the service types and each service, for each of the two groups. An answer leaves out the records that the group got within the interval.
- A unicast question about a record without a multicast within 30 seconds gets a multicast answer (RFC 6762 section 5.4).

This replaces the one rate limit for all multicast answers of [0420](0420-announce-services-with-dns-sd.md).

## Alternatives that were rejected

- A second socket for unicast answers. It needs a socket entry and a second transmit buffer of up to 1,232 bytes, and it must not receive datagrams.
- One time for each record type of a service. The records of a service go in one answer.

## Impact on the design priorities

On a 32-bit target, the multicast times need 16 bytes, as the one time before them. With `multicast_dns_services` they need 88 bytes: 72 bytes more. These bytes are in the heap memory of the task. The flag for a queued unicast answer needs one byte. Flash memory: not measured. The job "Bare metal" measures it.

## Consequences

The responder cannot see which datagram blocks the send queue. Thus the discard can lose more than the answer to a silent host:

- The datagrams that wait in the receive buffer. A querier repeats its question.
- A unicast answer to a host that is not silent. For example, the responder reads a unicast question and a multicast question at the same time: the unicast answer does not leave.
- An earlier multicast answer that still waits, when a unicast answer is queued behind it. Its records stay marked as sent: for one second for a multicast question, and for 30 seconds for the unicast questions of section 5.4.
- The second announcement, on an interface with one address family only. Three events in one second are necessary: the socket waits for a silent host, a unicast answer is queued behind the announcement, and a probe for the name without the unicast bit arrives.

A host that asks for unicast answers and stays silent delays a multicast answer by up to one second. It can also delay the answer to a probe, because the socket can wait for up to one second. The other host decides after 750 ms, so it can take the name. The board then takes another name.

A probe that asks for a unicast answer about an old record gets a multicast answer. Section 5.4 says that a probe should get the unicast answer. The next probe, 250 ms later, gets it.
