# 0403. Bound HTTP server request heads and responses

- Status: Accepted
- Source: [Core #1289](https://github.com/xila-project/core/issues/1289)
- Date: 2026-12-24
- Crates: `xila_http`
- Review trigger: An application needs persistent connections after chunked uploads or streaming responses.

## Context

A board can accept a TCP connection without a display or a system web service.
Applications need one way to find the end of a request and write a response.
A mistaken boundary can turn unread body bytes into a second request.

## Decision

Add the optional `server` feature to `xila_http`. Keep the existing client
paths from [0331](0331-reject-full-httparse-replacement.md). Parse a contiguous
head with `httparse` and borrow the input and header slots from the caller.
Limit the head length and field count independently. Reject ambiguous framing.
Return the expectation to the application so it can check its body limit
before it sends 100 Continue.

Use the [existing body decoder](0309-bounded-http-response-framing.md).
Close after chunked uploads because the decoder consumes all supplied bytes.
For fixed lengths the caller can split the input at the declared boundary.
The response writer controls the status line, framing and connection fields.
It validates extra fields and returns a borrowed body and a separate head.

## Alternatives that were rejected

- A system service would impose a listener and access policy on applications.
- A routing framework would add code unrelated to HTTP framing.
- A second chunk decoder would duplicate the client state machine.
- An existing server crate would cost more flash or accept unsafe input. The
  table compares one small program for each crate, which parses one request and
  writes one response. The target and the date are those of the next section.

| Crate | Added flash (bytes) | Reason |
|---|---:|---|
| `xila_http` with `server` | 6724 | Selected |
| `nanofish` 0.18.0 | 17542 | Its framing module is private and it has a fixed limit of 16 fields |
| `picoserve` 0.21.0 | 20011 | Accepts a bare line feed and does not limit the number of fields |
| `edge-http` 0.9.0 | 20956 | Accepts conflicting lengths and writes line breaks in field values |
| `h1-proto` 0.0.1 | 26073 | Fixed limits of 16 KiB and 64 fields |

The `xila_http` and `edge-http` programs include `httparse`, which Core
already links for the client. Thus the first number is higher than the cost
in Core below. The public parser of `nanofish` alone adds 5500 bytes, without
body framing or a keep-alive decision.
Compare `h1-proto` again if an application needs a persistent connection after
a chunked upload.

## Impact on the design priorities

Measured on 2026-12-24 with the [size probe](../../tools/size_probe/README.md)
on `thumbv7em-none-eabihf`, Rust 1.100.0 and Clang 22.1.8.

| Build | Flash (bytes) | Static RAM (bytes) |
|---|---:|---:|
| Base and feature off | 172736 | 140 |
| Server | 177552 | 140 |

The request parser and response writer add 4816 bytes of flash and no static
RAM. The probe excludes the body decoder, stack, socket and application
storage. It uses 16 header slots and a 256-byte response buffer.

The parser allocates no heap. Each header slot costs 16 bytes on a 32-bit
target. The application sets the input and output capacities. Parsing again
after each byte can take quadratic time up to the head limit. The application
can collect larger fragments before each call.

## Consequences

The application must enforce a deadline for the complete request and a limit
on the received bytes. A limit on decoded bytes is not sufficient, because the
decoder accepts chunk extensions and trailers without a total limit. The
application must close after errors. It can reuse a connection after a complete fixed-length exchange.
The writer requires a known representation length. It cannot upgrade a
connection or establish a tunnel.

See the [server contract](../../libraries/http/README.md#server) and
[HTTP/1.1 message framing](https://www.rfc-editor.org/rfc/rfc9112#section-6.3).
