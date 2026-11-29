# 0309. Decode HTTP response bodies with bounded storage

- Status: Accepted
- Date: 2026-10-25
- Source: Recorded ([Core #522](https://github.com/xila-project/core/pull/522))
- Crates: `xila_http`
- Review trigger: A supported HTTP response requires more header storage than the caller can supply.

## Context

Buffering an entire Hypertext Transfer Protocol (HTTP) response made peak heap use grow with download size.

## Decision

Use `httparse` for response headers and chunk sizes. Keep body framing in an incremental decoder that decodes in place. Let each caller set the header limit and supply the input buffer.

## Impact on the design priorities

The portable parser and decoder allocate no heap. The native exchange peak was 2,592 bytes for both 4 KiB and 4 MiB downloads. That result excludes transport buffers and application storage. Flash memory and processor time were not measured. The decoder checks incomplete bodies at end of input.

## Alternatives that were rejected

Collect the complete response before reading its body. That makes memory use depend on the download size.

## Consequences

Callers handle partial headers and supply request information when it changes framing. The decoder supports fixed length, chunked and close-delimited bodies.

## References

- [Response framing contract](../../libraries/http/README.md)
- [Bounded response design](https://github.com/xila-project/core/issues/319)
