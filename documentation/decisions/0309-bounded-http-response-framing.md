# 0309. Decode HTTP response bodies with bounded storage

- Status: Accepted
- Date: 2026-10-25
- Source: Recorded ([Core #522](https://github.com/xila-project/core/pull/522))
- Crates: `xila_http`
- Review trigger: A supported HTTP response requires more header storage than the caller can supply.

## Context

Buffering an entire Hypertext Transfer Protocol (HTTP) response made peak heap use grow with download size.

## Decision

Use `httparse` for response headers and chunk sizes. Parse the head into one
fixed per-opening buffer (2 KiB, 32 headers; an oversized head maps to a
file-too-large error) and stream the body through an incremental decoder that
decodes in place (Core #522, 2026-10-25). Let each caller set the header limit
and supply the input buffer.

## Impact on the design priorities

The portable parser and decoder allocate no heap. The native exchange peak was 2,592 bytes for both generated 4 KiB and 4 MiB downloads on the host; that result excludes socket and TLS buffers and application-owned JSON, and it is not an embedded or whole-runtime peak (Core #319, Core #522). On an ESP32, a 1 to 2 KiB header buffer is negligible next to the 16 to 32 KiB TLS record buffers and the two 4,096-byte socket buffers (Core #319). Flash memory and processor time were not measured. The decoder checks incomplete bodies at end of input.

## Alternatives that were rejected

Collect the complete response before reading its body. That makes memory use
depend on the download size. Use `reqwless`: it expects to own the connection
and the TLS layer, which conflicts with the network manager and the device-file
model (Core #319). Use a bufferless event-driven parser: about 300 to 400 lines
to write and maintain, with no maintained pure-Rust `no_std` crate providing
it; revisit only for a target with about 32 to 64 KiB of RAM (Core #319).

## Consequences

Callers handle partial headers and supply request information when it changes framing. The decoder supports fixed length, chunked and close-delimited bodies.

## References

- [Bounded response implementation](https://github.com/xila-project/core/pull/522)
- [Response framing contract](../../libraries/http/README.md)
- [Bounded response design](https://github.com/xila-project/core/issues/319)
