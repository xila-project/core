# 0448. Keep a lower limit of the time from verified certificates

- Status: Proposed
- Date: 2026-12-26
- Source: Recorded ([Core #1008](https://github.com/xila-project/core/issues/1008))
- Crates: `network`
- Review trigger: a maintained `no_std` client for Roughtime or Network Time Security exists, three independent public Roughtime servers support version 1, or a customer needs protection from a certificate that expired a short time ago.

## Context

TLS needs UTC to check the validity period of a certificate. The Simple Network Time Protocol (SNTP) gives UTC without authentication. An attacker on the network path can thus select the time, but not a time before the build date of the firmware or, until the restart, before the latest time that TLS used ([0338](0338-verified-tls-service.md)).

A false time gives access only with the private key of an expired certificate. The attacker moves the clock back into the validity period of that certificate. The build date becomes older each day. A device with firmware of three years ago accepts each certificate that was valid at some time in these three years.

These attacks do not need a false time, so authenticated time does not stop them:

- the key of a certificate that is still valid, because the device does not check revocation;
- a blocked connection.

## Decision

Keep SNTP. Add a lower limit of UTC that comes from signed data and stays after a restart.

- The limit is the start of the validity period (`notBefore`) of a server certificate. TLS takes it only after the complete verification of the chain, the name and the handshake. The certificate authority signs this date, so UTC is not before it.
- TLS stores the limit as decimal Unix seconds in `/system/trust/minimum_time`. Only root can write the file. TLS reads it before the first connection after a start.
- TLS writes the file when a new date is at least one day after the stored one and after the build date. An application selects the servers, so without this step it could cause many writes.
- TLS never stores the network time. One false answer from the future would then stop TLS after each restart. The new limit cannot be after the time of the connection, because WebPKI refuses a certificate that is not valid yet.
- A missing or damaged file, or a failed write, does not stop a connection. The build date is then the limit.

A public certificate from 15 March 2026 or later is valid for at most 200 days. This maximum is 100 days from 15 March 2027 and 47 days from 15 March 2029. The `notBefore` is within 48 hours of the signature. The certificate of a server is valid at the time of a connection with a correct clock, so its `notBefore` is at most one lifetime before that time. Thus the device then refuses each certificate that expired more than one lifetime, plus the step of one day, before that connection.

Do not add Network Time Security or Roughtime now.

## Comparison

"Remaining attack" is what an attacker on the path can still do. The sizes are estimates for a 32-bit target, unless the text says "measured".

| Source | Remaining attack | Start without a time | Change of a key | Code and RAM | Servers to trust or run |
|---|---|---|---|---|---|
| SNTP and the build date (before) | Select each time after the build date | Build date | No key | None | Any SNTP server |
| SNTP and `notBefore` (this decision) | Select each time after the newest `notBefore` | Build date, for the first connection | None: the trust anchors of TLS | 1 to 3 KB of flash memory, about 24 bytes of RAM | No new server |
| Signed registry index | Select each time after the newest index. The publication signs it each week | Build date | The rotation of the repository key exists | Less than 1 KB in Core, and a new interface for the package program | The registry. Each added registry could move the limit |
| Fleet list | No protection: the list has no date ([workspace 0025](https://github.com/xila-project/workspace/blob/main/documentation/decisions/0025-fleet-source-outside-the-registry.md)) | - | - | - | - |
| Network Time Security (RFC 8915) | Delay an answer, or use an expired certificate for the key exchange | Not solved: the key exchange needs TLS and thus a time (section 8.5) | None: the trust anchors of TLS | 8 to 15 KB of flash memory. One TLS slot during the key exchange, then about 1 KB | A server for the key exchange and the time. The operator can give a false time |
| Roughtime (RFC 10049) | Delay an answer. Send no answer | Solved: the server key is the only condition | No mechanism for the long-term key: a firmware update or a signed list | 2 to 4 KB of flash memory with the present Ed25519 and SHA-512 code. About 2 KB of RAM during a request | At least three independent servers (section 8.1) |
| `Date` header of an HTTPS server | Use an expired certificate of that server | Not solved: TLS needs a time first | The pin of the host key needs a firmware update | Less than 1 KB | The pinned host |
| Clock with a battery | Change it through SNTP, if SNTP can set it | Solved after the first setting | No key | A driver of 1 to 3 KB, and a component on each board | None |

## Evidence

- crates.io, 26 December 2026. No maintained `no_std` client exists for the two authenticated protocols. `ntp_usg-proto` 5.0.0 is `no_std`, but its features `nts` and `roughtime` need `std`. `roughenough-protocol` 2.2.0, `roughtime` 0.3.1, `rkik-nts` 1.4.0, `ntp-proto` 2.0.0-alpha, `statime` 2.0.0-beta and `rusty_time-nts` 0.3.3 use `std`. `aes-siv` 0.8.0 is `no_std` and supplies the cipher that Network Time Security requires. `sntpc` 0.11.0 has no authentication.
- Roughtime became RFC 10049 in October 2026, with the status Experimental. The document gives no procedure for the list of servers and calls it essential for security (section 9.6).
- The public list of Roughtime servers had four entries. One request with version 1 and one with draft version `0x8000000c` went to each server on 26 December 2026. One server supported version 1. Two supported only the draft version. One did not answer, and the test cannot show if the server or the local network was the cause. The test did not check the signatures.
- Connections to three public servers for Network Time Security (TCP port 4460) had no answer from the test network. This result says nothing about the servers. It shows that a network can block this port.
- The registry writes the time of the signature in the `version` of `index.json`, but the format only requires a number that increases.

## Impact on the design priorities

- RAM: about 24 bytes in the TLS service (estimate), and no memory for each connection.
- Flash memory: 1 to 3 KB with `transport_layer_security` (estimate, not measured). No change without this feature.
- CPU time: one read of a small file after a start. One write at most for each day of difference between two dates. Each connection reads the validity period one more time.
- Security and stability: the period for the attack is at most about one certificate lifetime, and not the age of the firmware. TLS refuses a connection if UTC is before the limit.
- Maintainability: one file of about 80 lines, without a new dependency, protocol, key or server.

## Alternatives that were rejected

- Network Time Security: it authenticates the time only after a TLS connection that needs the time. It needs a new protocol implementation in Xila. The limit of this decision would still be necessary for its first connection.
- Roughtime: it is the only protocol that solves the first start, and its code is small. Its public servers do not fulfil the condition of three independent operators with version 1. A device cannot get a new server key without a firmware update. A customer can run servers, but must then protect one more key for the life of each device.
- The signed registry index alone: a device that uses only MQTT reads no index. A device that reads an index first verifies the certificate of its server, so it already gets a limit. The index can add a later limit in the future.
- The `Date` header: it adds no protection to the certificate that authenticates it.
- The storage of the last network time, as RFC 8915 proposes in section 8.5: the network time is not authenticated here.
- A clock with a battery: [Platforms record 0032](https://github.com/xila-project/platforms/blob/main/documentation/decisions/0032-time-sources.md) lists no board clock that keeps its value without power. The clock would also get its time from SNTP.

## Consequences

- The attack stays possible with a certificate that expired after the limit. A device that connects to no TLS server keeps an old limit.
- A new device has only the build date until its first connection.
- A private authority can use long lifetimes. Its certificates then give an old limit. A private authority that signs a false future date can move the limit only up to the time of the device.
- The file is not a secret. A new file system image deletes it, and the build date is then the limit. If root writes a time in the future, TLS refuses each connection until root removes the file and restarts the device.
- WebPKI gives `notBefore` only in its error for a certificate that is not valid yet. A test checks this use. A new version of WebPKI can require a change.
- The limit identifies no algorithm because it is not a cryptographic value. The certificate has its own algorithm identifiers ([workspace 0020](https://github.com/xila-project/workspace/blob/main/documentation/decisions/0020-make-cryptographic-algorithms-replaceable.md)).

## References

- [Issue 1008](https://github.com/xila-project/core/issues/1008)
- [`subsystems/network/src/tls/minimum_time.rs`](../../subsystems/network/src/tls/minimum_time.rs)
- [0061. Run network clock synchronization in the network subsystem](0061-network-time.md)
- [RFC 8915, Network Time Security for the Network Time Protocol](https://www.rfc-editor.org/rfc/rfc8915.html)
- [RFC 10049, Roughtime](https://www.rfc-editor.org/rfc/rfc10049.html)
- [Public list of Roughtime servers](https://github.com/cloudflare/roughtime/blob/master/ecosystem.json)
- [Baseline Requirements for public TLS certificates, sections 6.3.2 and 7.1.2.7](https://github.com/cabforum/servercert/blob/main/docs/BR.md)
