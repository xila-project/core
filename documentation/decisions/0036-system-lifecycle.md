# 0036. Separate shutdown from hardware power control

- Status: Accepted
- Date: 2026-11-13
- Source: Recorded ([Pull request 621](https://github.com/xila-project/core/pull/621))
- Crates: `lifecycle`, `task`, `virtual_file_system`, `device`, `drivers_peripherals`
- Review trigger: A new target cannot finish the storage or driver stop phase within its power budget.

## Context

Changing power state before tasks and storage stop can leave incomplete writes or release live resources.

## Decision

Coordinate shutdown, restart and sleep in `lifecycle`. Admit the request through write access to `/devices/power`; exactly one request wins through an atomic compare-and-exchange. Invoke the device after task quiescence, storage synchronization and driver stop.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

A shutdown file or direct hardware operation would bypass the ordered lifecycle and its failures.

## Consequences

An unresponsive task can prevent normal shutdown. A failed stage stops the normal pipeline before the final power action.

## References

- [Issue 503](https://github.com/xila-project/core/issues/503)
- [`subsystems/lifecycle/README.md`](../../subsystems/lifecycle/README.md)
- [`devices/README.md`](../../devices/README.md)
