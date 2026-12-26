# 0338. Verify TLS in the network service

- Status: Proposed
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
  Rustls can also allocate a plaintext record, and the adapter can keep its
  unread remainder. The record adapter limits the certificate list before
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
| ECDSA P-256, 512-byte record limit | 22,846-22,848 B | 25,051-25,055 B | 963 B | 23,809-23,811 B |
| ECDSA P-256, full-size record | 22,845-22,847 B | 25,049-25,053 B | 32,717 B | 55,562-55,564 B |
| ECDSA P-256, chain near the 12 KiB limit, 512-byte record limit | 34,194-34,198 B | 47,747-47,755 B | 963 B | 35,157-35,161 B |
| RSA root and leaf, ECDSA intermediate, full-size record | 23,181-23,182 B | 31,994-31,996 B | 32,717 B | 55,898-55,899 B |
| RSA only, full-size record | 23,516 B | 32,664 B | 32,717 B | 56,233 B |

The anchor file is 241 bytes for ECDSA and 413 bytes for RSA. The first
connection of the service, which also writes the lower time limit, gives the
same values as the next one within 6 bytes.

The size of the response record sets the response peak, not the certificate
algorithm. The test reads 99 bytes in each call, so the client must keep the
rest of each record. With both 4,096-byte TCP buffers added, the largest
value is 64,425 bytes.

The first 32-bit measurement (Rust 1.97.0) used the ECDSA fixtures and the
fixture with the RSA root and leaf. Compared with it:

| Server fixture | Heap retained | Handshake peak | Heap peak during response |
|---|---:|---:|---:|
| ECDSA, 512-byte records, first values | 22,494 B | 24,268 B | 23,457 B |
| ECDSA, chain near the limit, first values | 33,971 B | 47,222 B | 34,934 B |
| RSA root and leaf, first values | 22,889 B | 36,066 B | 55,606 B |

The RSA handshake peak is about 4 KB lower. All other values are 0.2 KB to
0.8 KB higher, so the first values are not an upper limit. The cause of the
increase was not examined.

The first measurement also found that each chain above the byte or entry limit
peaked at 23,177 bytes before the guard rejected it. This case was not
measured again.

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
- [HTTPS for every request](https://github.com/xila-project/core/issues/822)
- [HTTPS client certificate verification](https://github.com/xila-project/platforms/issues/186)
- [Upstream transport and authentication fixes](https://github.com/embassy-rs/embedded-tls/blob/7c765813db0cb031127dfcecda1dba13140d06ae/CHANGELOG.md)
- [Prefer existing maintained crates](https://github.com/xila-project/workspace/blob/main/documentation/decisions/0013-prefer-existing-maintained-crates.md)
