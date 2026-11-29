# 0028. Use bounded asynchronous Wi-Fi controls

- Status: Accepted
- Date: 2026-10-25
- Source: Recorded ([Pull request 529](https://github.com/xila-project/core/pull/529))
- Crates: `network`, `drivers_core`
- Review trigger: A supported wireless device needs more simultaneous radio operations.

## Context

Applications need a hardware-independent interface for scanning and joining a wireless network. Radio work can take much longer than a control call.

## Decision

Use fixed-size payloads for wireless network identifiers, credentials and state. Queue scan and connection requests. Check a generation when reading scan results.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Waiting inside the control call would hold the caller while the radio runs. Unbounded scan lists could consume heap without a limit.

## Consequences

The caller observes progress and reads results separately. A new publication can invalidate an enumeration in progress.

## References

- [Issue 405](https://github.com/xila-project/core/issues/405)
- [`subsystems/network/src/device/wifi.rs`](../../subsystems/network/src/device/wifi.rs)
