# 0338. Verify TLS in the network service

- Status: Proposed
- Open part: still pins `rustls-webpki = "=0.104.0-alpha.9"` (`subsystems/network/Cargo.toml:67`); requires a stable WebPKI release with Key Usage checks (Core #1011), registry publication of signed anchors, and a verified board build.
- Date: 2026-11-29
- Source: Recorded ([Core #822](https://github.com/xila-project/core/issues/822))
- Crates: `xila-network`, `xila`
- Amended by: [0448](0448-keep-a-lower-limit-of-the-time-from-certificates.md), for the lower limit of UTC
- Review trigger: A maintained TLS implementation provides equivalent certificate validation with a smaller measured footprint.

## Context

The HTTPS device needs to authenticate servers before it sends requests.
The same transport serves WebAssembly applications and the native package
installer. Registry downloads need RSA certificates and full-size TLS
records. Application requests already use the HTTPS device and share its
bounded HTTP response decoder.

## Decision

Use the unbuffered Rustls 0.23 TLS 1.3 client with WebPKI 0.104.0-alpha.9
for X.509 validation. Adapt RustCrypto primitives to Rustls so that the client needs
no standard library or operating system entropy provider. The network
manager owns the slot pool, the random device and the clock. TLS is optional.

Rustls checks the handshake signature with the leaf key. The transport
completes the asynchronous path checks before it sends the client Finished
message or yields an application stream. Use WebPKI for validity, server
name, certificate usage, signatures and name constraints. WebPKI enforces
`digitalSignature` on the leaf when it verifies the handshake signature and
`keyCertSign` on intermediates when it builds the certificate path. These
checks apply when the certificate contains a Key Usage extension. Rustls
still depends on WebPKI 0.103. That version does not enforce these checks.
Keep the exact alpha pin in this draft. Before a production release ships
verified HTTPS, use a stable WebPKI release with both checks or backport
[rustls/webpki#510](https://github.com/rustls/webpki/pull/510) and
[rustls/webpki#511](https://github.com/rustls/webpki/pull/511) to a stable
release. Track this requirement in [Core #1011](https://github.com/xila-project/core/issues/1011).

The file system stores compact trust anchors. The service verifies the detached signature
on each file it reads. A platform supplies the publisher key outside the
store.

Keep the plaintext that the caller did not read yet in the receive buffer, in
the place of its record (see [Unread plaintext](#unread-plaintext)). The buffer
keeps its full size for the life of the connection.

Require system UTC from network synchronization in this boot. If the active
clock source changes, wait for network synchronization again. Reject UTC
before the firmware build date or before the latest whole Unix second
observed by TLS. A backward correction can delay new TLS connections until
the clock reaches that second. The build date supplies a lower bound.

## Impact on the design priorities

- RAM: Each slot reserves 16,645 bytes for inbound ciphertext and 3,072
  bytes for outbound records, plus the socket and TLS session state. A TCP
  socket uses two 4,096-byte buffers. A failed, dropped or cancelled connection
  keeps its slot until the stack frees those buffers, for up to 15 seconds.
  Core retains at most eight certificates and 12 KiB of DER data during
  path validation. It holds one anchor file at a time, up to 4,096 bytes.
  Rustls also allocates the plaintext of one record at a time, up to 16 KiB,
  and frees it before the read returns. The record adapter limits the certificate list before
  Rustls decodes it.
- Flash memory: Firmware that disables TLS has no TLS code or anchor data.
  The experimental Xtensa build exceeds the WT32-SC01 Plus factory partition.
- Processor time: Not measured. The adapter uses software cryptography.
- Security and stability: TLS fails closed when verification fails. Full
  certificate chain validation includes intermediate authorization and name
  constraints. The firmware can omit the optional recovery slice. Simple
  Network Time Protocol (SNTP) is unauthenticated. An on-path attacker can
  move validation time into a certificate's validity period within the
  clock bounds. Track authenticated time in [Core #1008](https://github.com/xila-project/core/issues/1008).
- Maintainability: Core owns the transport and policy. The HTTP device keeps
  its existing request and response contract.

## Unread plaintext

Rustls 0.23 decrypts each record in place, but gives its plaintext as a separate
vector. The transport copies the part that the caller did not read back into the
receive buffer, over the record that Rustls processed:

```text
| read | unread plaintext | free | records not processed yet | zeros |
```

A record has at least 22 bytes more than its plaintext: the header, the type byte
and the tag. Thus the plaintext of all processed records always fits before the
next record.

The transport does not calculate the position of the plaintext inside the record.
TLS 1.3 padding and the type byte are at the end, so the plaintext does start
after the header. But the transport knows only the number of bytes that Rustls
processed, not the start of the last record. Rustls joins fragmented handshake
messages in place and can overwrite the headers that would give this start. The
copy costs the same processor time as the previous one.

Rustls borrows the receive buffer while it gives the plaintext. The transport
therefore leaves the plaintext in Rustls at the first call, marks the record as
processed and calls Rustls again. This is internal behavior of Rustls 0.23: the
second call gives the plaintext before it examines more records. The tests of
the transport cover it.

- **Writes.** A write that meets received records adds their plaintext to the
  unread part. After the handshake, a write never waits for a record, so a buffer
  full of unread plaintext cannot block it. A key update is a record as any other:
  the next write sends the answer. New records arrive only when the caller read
  all the plaintext.
- **Data in memory.** Before this change, a separate vector kept a record until
  its last byte was read. The vector was then freed without erasure, and a second
  copy stayed in the receive buffer until later records replaced it. Now the
  receive buffer has the only copy of the transport. It is erased when the caller
  reads the last byte of the unread plaintext. Rustls still frees its own copy
  without erasure, as before. A connection that closes with unread plaintext frees
  it without erasure, as before.

## Certificate decoder limits

The Rustls 0.23.46 unbuffered API calls the certificate verifier after it
decodes and owns the peer chain. It exposes no limit on entry count or
certificate bytes before that step. The previous decoder could allocate
up to 171,502 bytes for the list and certificate data on i686, based on
the receive buffer size, 24-byte list entries and 12-byte DER descriptors.

The AES-GCM adapter checks decrypted TLS 1.3 handshake fragments before
Rustls coalesces or decodes them. The check uses fixed state across records.
It accepts at most eight certificates, 12 KiB of total DER, and 2 KiB of
total per-certificate extensions, including any stapled status response.
The record reader permits only ServerHello and HelloRetryRequest in
cleartext handshake records. This also covers the path where Rustls
decodes a handshake message before checking its place in the handshake.
Core disables certificate compression and refuses compressed certificates.
Track upstream limits in [Core #1012](https://github.com/xila-project/core/issues/1012).

## Measurements

The local TLS server tests ran on x86-64 Linux with Rust 1.97.0. The
test allocator counted bytes allocated by the client thread from TLS
session creation through the first request and during response reads.
The server thread, TCP socket buffers, read destination and stack are
outside these counts.

| Server fixture | Heap retained after request | Handshake heap peak | Additional response heap peak | Anchor file |
|---|---:|---:|---:|---:|
| ECDSA P-256, 512-byte record limit | 24,032 B | 26,228 B | 1,011 B | 212 B |
| RSA, full-size response record | 24,431 B | 37,894 B | 32,765 B | 413 B |

The RSA test reached 57,196 bytes of client heap during reads. Those x86-64
results predate the Key Usage changes.

### 32-bit heap, 2026-12-26

These values replace the first 32-bit values of the record. They ran on
`i686-unknown-linux-gnu` with Rust 1.100.0, GCC 14.2.0 for the C code, the
unoptimized `test` profile, Rustls 0.23.48, WebPKI 0.104.0-alpha.9 and RSA
0.10.0. This command needs the 32-bit Rust library and a C compiler with
32-bit libraries:

```sh
cargo test --locked -p xila-network --lib --target i686-unknown-linux-gnu \
  --features transport_layer_security measure_tls_heap_peaks -- --ignored --nocapture
```

The test allocator adds the requested sizes of the heap allocations of the
client thread. The count starts before the creation of the TLS session and
stops after the response. A reallocation counts the old and the new block at
the same time. The count does not include:

- the stack, static data and memory that was allocated before the session;
- the headers, alignment and fragmentation of a device allocator;
- allocations of C code;
- the test server, which runs on its own thread of the same process;
- TCP socket buffers, because the test uses a socket of the host;
- the read destination of the caller.

Each range gives three runs. The test makes new keys in each run, so the
certificate sizes change by some bytes. All chains have a leaf, one
intermediate and a root anchor. All RSA keys are one 2,048-bit key.

| Server fixture | Heap retained after request | Handshake heap peak | Additional response heap peak | Heap peak during response |
|---|---:|---:|---:|---:|
| ECDSA P-256, 512-byte record limit | 22,846-22,847 B | 25,051-25,053 B | 555 B | 23,401-23,402 B |
| ECDSA P-256, full-size record | 22,844-22,846 B | 25,047-25,051 B | 16,432 B | 39,276-39,278 B |
| ECDSA P-256, chain near the 12 KiB limit, 512-byte record limit | 34,195-34,197 B | 47,749-47,753 B | 555 B | 34,750-34,752 B |
| RSA root and leaf, ECDSA intermediate, full-size record | 23,181-23,182 B | 31,994-31,996 B | 16,432 B | 39,613-39,614 B |
| RSA only, full-size record | 23,516 B | 32,664 B | 16,432 B | 39,948 B |

The anchor file is 241 bytes for ECDSA and 413 bytes for RSA. The first
connection of the service, which also writes the lower time limit, gives the
same values as the next one within 6 bytes.

The size of the response record sets the response peak, not the certificate
algorithm. The test reads 99 bytes in each call, so the client must keep the
rest of each record. With both 4,096-byte TCP buffers added, the largest
value during a response is 48,140 bytes.

With the separate vector for unread plaintext, the retained heap and the
handshake peak were the same. The response peak was higher:

| Response records | Additional peak before | Additional peak now | Difference |
|---|---:|---:|---:|
| 512 bytes | 963 B | 555 B | -408 B |
| Full size | 32,717 B | 16,432 B | -16,285 B |

The cost is 272 bytes of flash memory in the Core size probe with TLS
(`thumbv7em-none-eabihf`, 492,804 to 493,076 bytes) and no static RAM. Without
the TLS feature, the size does not change. The committed probe has no TLS
profile: the measurement used a local one that connects, writes and reads.

The first 32-bit measurement (Rust 1.97.0) used the ECDSA fixtures and the
fixture with the RSA root and leaf. It gave a retained heap of 22,494, 33,971
and 22,889 bytes, and a handshake peak of 24,268, 47,222 and 36,066 bytes. The
RSA handshake peak is now about 4 KB lower. The other values are 0.2 KB to
0.8 KB higher. The cause of the increase was not examined.

The first measurement also found that each chain above the byte or entry limit
peaked at 23,177 bytes before the guard rejected it. This case was not
measured again.

### Receive buffer with the size of the record, 2026-12-26

This variant is measured, not used. The buffer has 512 bytes. It grows to the
size of a longer record after its header arrives, and shrinks when no data waits.
One run on i686, compared with the present buffer of 16,645 bytes:

| Server fixture | Retained, full buffer | Retained, variant | Handshake peak, full buffer | Handshake peak, variant | Response peak, full buffer | Response peak, variant |
|---|---:|---:|---:|---:|---:|---:|
| ECDSA P-256, 512-byte record limit | 22,846 B | 6,712 B | 25,051 B | 9,260 B | 23,401 B | 7,289 B |
| ECDSA P-256, full-size record | 22,846 B | 6,713 B | 25,051 B | 9,219 B | 39,278 B | 39,039 B |
| ECDSA P-256, chain near the 12 KiB limit | 34,196 B | 18,061 B | 47,751 B | 43,793 B | 34,751 B | 18,638 B |
| RSA only, full-size record | 23,516 B | 7,383 B | 32,664 B | 17,869 B | 39,948 B | 39,709 B |

An idle connection holds about 16.1 KB less. The variant adds 128 bytes of flash
memory. A full-size record needs the same peak as before.

New failures of the variant:

- The growth needs a free block of up to 16,645 bytes in the middle of a
  connection. If the heap cannot extend the present block, the old and the new
  block exist at the same time. When it fails, the read returns `OutOfMemory`.
- Each full-size record allocates and frees such a block, so another task can
  take the memory between two records of one download.
- Rustls allocates the plaintext of a record without a check of the result. A
  failure there stops the firmware. This risk exists with both buffers. But with
  the full buffer, a connection without sufficient memory for the buffer fails
  at its start. With the variant, the buffer and the plaintext need their memory
  at the same moment.

For HTTPS, the variant is not recommended: connections are short, downloads use
full-size records, and the peak does not change. For a long MQTT connection, it
is recommended: messages are usually short, and the connection holds the memory
while it waits. A minimum size for each connection gives both: 16,645 bytes for
HTTPS and 512 bytes for MQTT. Fragmentation on a board was not measured.

In the initial WT32-SC01 Plus measurement, the Espressif Rust 1.97.0.0 compiler aborts with
`Cannot select: XtensaISD::PCREL_WRAPPER` when the TLS code is linked.
An experimental build with LLVM's DAG combiner disabled and Rustls
compiled with `opt-level = "s"` links but exceeds the 4 MiB factory
partition. The stock firmware uses the standard release-embedded profile.

| ELF measurement | Stock | Verified HTTPS with compiler workaround |
|---|---:|---:|
| Flash payload, excluding image padding | 3,889,096 B | 5,016,824 B |
| Static RAM, excluding main stack reservation | 295,720 B | 299,212 B |
| Main stack reservation | 46,040 B | 42,544 B |

The flash comparison includes the compiler workaround. It cannot isolate
the TLS code size. Board heap and stack high-water marks require a hardware
run. Track the compiler fix in [LLVM #227826](https://github.com/llvm/llvm-project/issues/227826).

## Alternatives

- The experiment in Core #822 used `embedded-tls` 0.19. It measured
  approximately 56.5 KB of flash on Thumb with ECDSA only. That release
  does not reassemble handshake messages across TLS records. Upstream also
  fixed its acceptance of Finished without server authentication after the
  0.19 release. The experiment did not cover the necessary RSA release
  download hosts.
- A Xila certificate parser and streaming signature walker would use less
  memory, but would also need to implement certificate usage and name
  constraint checks. This implementation keeps the bounded chain and uses
  WebPKI for those checks.
- Keep unread plaintext in its own vector. This needs up to 16 KiB more at the
  peak of a response, and a write that meets many records can fail because of
  memory.
- The published RustCrypto provider for Rustls uses operating system entropy
  in its key exchange. The Core adapter uses the runtime's random device and
  returns an error on a failed or short read.

## Consequences

Only TLS 1.3 and the selected cipher suite, key exchange and signature
schemes are available. The service does not check certificate revocation
or negotiate a reduced receive record size. It checks signatures on the
anchor files but does not track a minimum store version. The registry
publication and installation of signed anchor files require a subsequent
delivery step. The board still needs a production build that fits, followed by hardware verification.

## References

- [Authenticated network time for TLS](https://github.com/xila-project/core/issues/1008)
- [WebPKI issuer Key Usage check](https://github.com/rustls/webpki/pull/510)
- [WebPKI leaf Key Usage check](https://github.com/rustls/webpki/pull/511)
- [Buffers of one TLS record](https://github.com/xila-project/core/issues/1609)
- [HTTPS for every request](https://github.com/xila-project/core/issues/822)
- [HTTPS client certificate verification](https://github.com/xila-project/platforms/issues/186)
- [Upstream transport and authentication fixes](https://github.com/embassy-rs/embedded-tls/blob/7c765813db0cb031127dfcecda1dba13140d06ae/CHANGELOG.md)
- [Prefer existing maintained crates](https://github.com/xila-project/workspace/blob/main/documentation/decisions/0013-prefer-existing-maintained-crates.md)
