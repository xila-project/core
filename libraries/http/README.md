# xila_http

`no_std` HTTP/1 request writers and response framing with no allocation by
default. Enable `alloc` only for `format_url`; borrowed URL parsing is always
available. Rust 1.100 or later.

`parse_response_head::<N>` borrows contiguous caller storage. It returns `None`
for a partial head, and uses `N * size_of::<httparse::Header>()` stack bytes
while parsing. Bound the caller buffer separately; a partial result with a full
buffer means headers are too large. Informational responses must be skipped by
the caller before delivering the final response. Protocol upgrades are rejected.
Header field names and transfer coding names are matched without regard to case.

`BodyDecoder` consumes fragments of any size and compacts decoded payload in
place, returning the payload length. Its storage is constant (including an
18-byte chunk-size scratch area); call `finish` on EOF to detect truncation.
Chunk extensions and trailers are discarded. HEAD, 1xx, 204 and 304 take priority
over framing fields; Transfer-Encoding takes priority over Content-Length.
The caller supplies HEAD request context. Pipelining and protocol upgrades are
not supported. Transfer codings other than chunked and content encodings are
not decompressed.

The Xila VFS drivers publish the original response head, then **decoded body**
bytes on subsequent reads. Original Transfer-Encoding fields describe the wire
response, not framing remaining in the device body. Consumers must not decode
chunk framing a second time. Reads can split the head; collect until its blank
line. Each opening uses a single 2048-byte response buffer, shared between the
worker and reader with backpressure. HTTP message size does not increase that
allocation. Socket and TLS storage are separate; HTTPS keeps a 16 KiB + 256-byte receive record buffer and a 16 KiB write
record buffer on the heap while connected. Closing cancels the worker. Dropping its transport retires socket storage
for reclamation by the network runner after FIN/RST dispatch (abandoned shutdowns
are bounded to 15 seconds).

Validation: `cargo test -p xila_http --all-features` covers fragmentation,
truncation, framing precedence and allocation-free parsing/writing. Driver tests
exercise polling, buffer limits and peak heap for generated 4 KiB/4 MiB downloads.

## Server

Enable the `server` feature for HTTP/1.0 and HTTP/1.1 request parsing and
response writing. It is off by default. It requires no allocator or socket.
The application owns the connection, timeouts, body limits and buffers.

1. Accumulate bytes in a bounded buffer. Call `server::parse_request_head`
   with the received slice, the byte limit and a slice of `server::EMPTY_HEADER`
   slots. Each slot takes 16 bytes on a 32-bit target. The byte limit must
   not be larger than the input buffer. On `Ok(None)`, append more input. On error, send `error.response()` and close. A full partial
   head or too many fields returns 431.
2. Check the method, target, authority and body limit. The parser requires
   CRLF and a single nonempty Host for HTTP/1.1. It rejects repeated or
   comma-separated lengths, mixed framing and transfer codings other than
   a single `chunked`. It does not validate the full authority syntax.
3. If `expect_continue` is set, send `server::CONTINUE` before waiting for
   the body, or reject the request and close. Skip the interim response if
   the body has already arrived. Other expectations return 417.
4. Save `request.response_writer()` before reusing the input buffer. Clear
   `request.keep_alive` first to force a close. The body starts at
   `request.length`. Pass at most the remaining declared length to
   `BodyDecoder`. Preserve later bytes for the next request. The decoder
   discards bytes after the last chunk, so chunked requests always close.
   Close on a decoding error, timeout, truncation or unread body.
   For a chunked body, limit the received bytes, not only the decoded bytes:
   the decoder accepts chunk extensions and trailers without a total limit.
   Set a deadline for the complete request.
5. Call `writer.write` with a head buffer, a final status, extra fields and
   the body. Send the returned head and body in order. Discard the buffer
   on error. For HEAD supply the GET representation. The writer sends its
   length and omits the body. It also omits bodies for 204, 205 and 304.
   For a body that is not in one slice, call `writer.write_head` with its length.
   Send the returned `bytes`, then exactly this number of body bytes if `has_body`
   is true. Close the connection if you cannot send them all.
   It writes the framing and refuses `Content-Length`, `Transfer-Encoding`,
   `Connection`, `Trailer` and `Upgrade` as extra fields.
   Reuse the connection only when `keep_alive` is true and the exchange
   finished successfully.

[The stream test](tests/server.rs) serves two requests from one read.

## Design decisions

- [0309. Decode HTTP response bodies with bounded storage](../../documentation/decisions/0309-bounded-http-response-framing.md)
- [0331. Reject the full httparse parser replacement](../../documentation/decisions/0331-reject-full-httparse-replacement.md)
- [0403. Bound HTTP server request heads and responses](../../documentation/decisions/0403-bound-http-server-framing.md)
