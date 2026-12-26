# 0448. Keep a lower limit of the time from verified certificates

- Status: Proposed
- Date: 2026-12-26
- Source: Recorded ([Core #1008](https://github.com/xila-project/core/issues/1008), [Core #1556](https://github.com/xila-project/core/issues/1556))
- Crates: `network`
- Amends: [0338](0338-verified-tls-service.md)
- Review trigger: a maintained `no_std` client for Roughtime or Network Time Security exists, three independent public Roughtime servers support version 1, or a customer needs protection from a certificate that expired a short time ago.

## Context

TLS needs UTC to check the validity period of a certificate. The Simple Network Time Protocol (SNTP) gives UTC without authentication. An attacker on the network path can thus select the time. Record [0338](0338-verified-tls-service.md) set two lower limits: the build date of the firmware and, until the restart, the latest time that TLS used. The second limit was not authenticated. One false time in the future stopped TLS until UTC reached that time or the device restarted (#1556).

A false time gives access only with the private key of an expired certificate. The attacker moves the clock back into the validity period of that certificate. The build date becomes older each day. A device with firmware of three years ago accepts each certificate that was valid at some time in these three years.

These attacks do not need a false time, so authenticated time does not stop them:

- the key of a certificate that is still valid, because the device does not check revocation;
- a blocked connection.

## Decision

Keep SNTP. Replace the latest time that TLS used with a lower limit of UTC that comes from signed data and stays after a restart. The build date stays a limit.

- The limit is the start of the validity period (`notBefore`) of a server certificate. TLS takes it only after the complete verification of the chain, the name and the handshake. The certificate authority signs this date, so UTC is not before it.
- Each verified connection can raise the limit in memory. The latest time that TLS used is not a limit any more.
- TLS stores the limit as decimal Unix seconds in `/system/trust/minimum_time`. Only root can write the file. TLS reads it before the first connection after a start.
- TLS writes the file when a new date is at least one day after the stored one and after the build date. An application selects the servers, so without this step it could cause many writes.
- TLS never stores the network time. One false answer from the future would then stop TLS after each restart. The new limit cannot be after the time of the device at the connection, because WebPKI refuses a certificate that is not valid yet.
- A missing or damaged file, or a failed write, does not stop a connection. Without a usable file, the build date is the limit after a start.
- If the network time is before the limit, TLS writes a warning with the time, the limit and the path of the file.

A public certificate that was issued from 15 March 2026 is valid for at most 200 days. The maximum is 398 days for an older one, 100 days for one issued from 15 March 2027 and 47 days from 15 March 2029. The `notBefore` is within 48 hours of the signature. The certificate of a server is valid at the time of a connection with a correct clock, so its `notBefore` is at most one lifetime before that time. Thus the device then refuses each certificate that expired more than one lifetime, plus the step of one day, before that connection.

Do not add Network Time Security or Roughtime now.

## Comparison

"Remaining attack" is what an attacker on the path can still do. The sizes are estimates for a 32-bit target, unless the text says "measured".

| Source | Remaining attack | Start without a time | Change of a key | Code and RAM | Servers to trust or run |
|---|---|---|---|---|---|
| SNTP and the limits of 0338 (before) | Select each time after the build date. Until a restart, not before the last time that TLS used | Build date | No key | None | Any SNTP server |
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
- The public list of Roughtime servers had four entries. Requests with version 1 and with draft version `0x8000000c` went to each server on 26 December 2026. One server supported version 1. Two supported only the draft version. One did not answer, and the test cannot show if the server or the local network was the cause. The test did not check the signatures.
- Connections to three public servers for Network Time Security (TCP port 4460) had no answer from the test network. The test cannot show if the servers or the local network were the cause.
- The registry writes the time of the signature in the `version` of `index.json`, but the format only requires a number that increases.

## Impact on the design priorities

- RAM: about 24 bytes in the TLS service (estimate). The read after a start and each write use heap memory only while they run, so their state does not make the future of each connection larger. The size of this state is not measured.
- Flash memory: 1 to 3 KB with `transport_layer_security` (estimate, not measured). No change without this feature.
- CPU time: one read of a small file after a start. One write at most for each day of difference between two dates. Each connection reads the validity period one more time.
- Security and stability: after a connection to a server with a public certificate, the period for the attack is about one certificate lifetime, and not the age of the firmware. One false SNTP answer does not stop TLS after the correction of the clock.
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
- While the device runs, an attacker can move the time back to the last verified `notBefore`, and not only to the last time that TLS used. Before this decision, the attacker could move it back to the build date after each restart, so the protection that is lost was weak.
- A private authority can use long lifetimes. Its certificates then give an old limit.
- A limit in the future is possible, because the time of the device is not authenticated. If a trusted authority signs a future date while the device has the same false time, TLS stores this date. TLS then refuses each server, also after a restart and after a firmware update. The way back: root removes `/system/trust/minimum_time` and restarts the device. A device without access for root needs a new file system image. Do not put an authority in the trust store if its clock and the time server have the same source. A public authority cannot cause this case, because its `notBefore` is within 48 hours of the signature.
- A write uses the time limit of the connection. A slow write can thus end a connection with `TimedOut`, at most one time for each step.
- A device with only recovery anchors has no `/system/trust` directory. It stores no limit and logs a warning.
- The file is not a secret. A new file system image deletes it, and the build date is then the limit.
- WebPKI gives `notBefore` only in its error for a certificate that is not valid yet. A test checks this use. A new version of WebPKI can require a change.
- The limit identifies no algorithm because it is not a cryptographic value. The certificate has its own algorithm identifiers ([workspace 0020](https://github.com/xila-project/workspace/blob/main/documentation/decisions/0020-make-cryptographic-algorithms-replaceable.md)).

## References

- [Issue 1008](https://github.com/xila-project/core/issues/1008)
- [Issue 1556](https://github.com/xila-project/core/issues/1556)
- [`subsystems/network/src/tls/minimum_time.rs`](../../subsystems/network/src/tls/minimum_time.rs)
- [0061. Run network clock synchronization in the network subsystem](0061-network-time.md)
- [RFC 8915, Network Time Security for the Network Time Protocol](https://www.rfc-editor.org/rfc/rfc8915.html)
- [RFC 10049, Roughtime](https://www.rfc-editor.org/rfc/rfc10049.html)
- [Public list of Roughtime servers](https://github.com/cloudflare/roughtime/blob/master/ecosystem.json)
- [Baseline Requirements for public TLS certificates, sections 6.3.2 and 7.1.2.7](https://github.com/cabforum/servercert/blob/main/docs/BR.md)
