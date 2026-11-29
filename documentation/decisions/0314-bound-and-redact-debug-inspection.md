# 0314. Bound and redact debug inspection

- Status: Accepted
- Date: 2026-11-09
- Source: Recorded ([Core #594](https://github.com/xila-project/core/pull/594))
- Crates: `xila-debug-protocol`, `xila-graphics`
- Review trigger: A new widget type can expose secrets or a supported scene regularly reaches a response limit.

## Context

Core's scene snapshots exposed password text and omitted controls on overlay
layers (Core #594, 2026-11-09). Unbounded inspection would allow a large scene
to increase the response size.

## Decision

Redact password values and descendant content. Use bounded tree and screenshot inspection. Validate screenshot dimensions against the exact payload length. Resolve semantic clicks against a unique visible target while holding the graphics lock.

## Impact on the design priorities

The protocol bounds tree responses, text and screenshot size: request limit
16 KiB, response limit 64 KiB, task tree up to 64 tasks; reported capabilities
cap the button matrices at 128 per tree and 64 per widget, the response at
65,536 bytes, the tree at 256 elements and depth 24 (Core #594). Peak RAM, flash
memory and processor time were not measured. Redaction prevents snapshots from
exposing password values. Hit testing verifies the target before Core queues
input.

## Alternatives that were rejected

Expose raw widget text or accept the first selector match. Those choices could disclose a password or activate the wrong control.

## Consequences

Inspection can omit details when it reaches a limit. A screenshot request has a separate limit from a tree response. Queue acknowledgment does not establish that the interface is idle.

## References

- [Bounded and redacted inspection](https://github.com/xila-project/core/pull/594)
- [Debug request and response validation](../../libraries/debug_protocol/src/lib.rs)
- [Bounded input and tree metadata](https://github.com/xila-project/core/pull/555)
