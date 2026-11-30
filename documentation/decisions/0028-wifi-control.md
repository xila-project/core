# 0028. Use bounded asynchronous Wi-Fi controls

- Status: Accepted
- Date: 2026-10-25
- Source: Recorded ([Pull request 529](https://github.com/xila-project/core/pull/529))
- Crates: `network`, `drivers_core`
- Review trigger: A supported wireless device needs more simultaneous radio operations.

## Context

Applications need a hardware-independent interface for scanning and joining a wireless network. Radio work can take much longer than a control call. [Issue 405](https://github.com/xila-project/core/issues/405) (2026-10-17) records the design principles: device control commands are synchronous while the Espressif Wi-Fi APIs are asynchronous, so scan and connect are short commands plus an asynchronous driver worker; credentials and known networks stay in user space and passwords are never logged.

## Decision

Use fixed-size payloads for wireless network identifiers, credentials and state. Queue scan and connection requests. Check a generation when reading scan results.

## Impact on the design priorities

- RAM: the published scan result array holds at most 16 access points and uses 672 bytes, with one pending operation ([pull request 529](https://github.com/xila-project/core/pull/529), 2026-10-25).
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Waiting inside the control call would hold the caller while the radio runs. Unbounded scan lists could consume heap without a limit.

## Consequences

The caller observes progress and reads results separately. A new publication can invalidate an enumeration in progress. The `GET_KIND` control command moved from command n/1 to n/21 because n/1 collided with `GET_STATE`; clients must be rebuilt ([pull request 529](https://github.com/xila-project/core/pull/529)).

## References

- [Issue 405](https://github.com/xila-project/core/issues/405)
- [`devices/src/wifi.rs`](../../devices/src/wifi.rs)
