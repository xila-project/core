# 0406. Restart an always service without a limit

- Status: Accepted
- Date: 2026-12-24
- Source: Recorded ([Core #1434](https://github.com/xila-project/core/issues/1434))
- Crates: `xila-services`
- Related: [0381. Start packaged services from one file each](0381-start-packaged-services-from-one-file-each.md)
- Review trigger: A service needs another limit than the other services with the same policy.

## Context

Decision 0381 stops each service after 5 consecutive restarts, with back-offs
of 1, 2, 4, 8 and 16 seconds. An unattended board starts its services before
Wi-Fi is connected. After a power cut, the board and the router start at the
same time. A service that ends on a failed connection then stops before the
router is ready, and nobody is there to start it again.

## Decision

A service with `"restart": "always"` has no restart limit. The back-off before
restart `n` is `2^(n - 1)` seconds, at most 5 minutes. `on_failure` keeps the
limit of 5 restarts. A run of 60 seconds or more sets the count back to zero,
as before.

The count of restarts is a byte that stops at 255. The back-off reaches its
limit at restart 10.

## Impact on the design priorities

- RAM: an entry keeps its size. The supervisor task and the entries stay for as
  long as an `always` service exists.
- Flash memory: not measured. The change is one branch and one constant.
- Processor time: a service that always fails starts again each 5 minutes. A
  start reads the metadata of the path, opens the three standard streams and
  loads the program. Not measured.
- Log: a program that does not start writes one error line at each attempt, at
  most 12 lines each hour for each service after the back-off reaches its limit.
  A program that starts and ends adds no line of the supervisor.
- Security and stability: a stop request ends a back-off at once. A service
  with a permanent error and `on_failure` stops, as before.

## Alternatives that were rejected

- No limit for `on_failure` too. It is the default policy, so a service with a
  wrong configuration would never stop.
- A field in the service file for the limit. It adds parser code and possibly
  bytes in each entry.
- Start the services after the network is up. A board without a network then
  needs a time limit, and a later loss of the network has the same problem.
- Silent attempts after the first ones. The error of a later attempt can
  differ from the first error, and nothing else reports it.

## Consequences

A package that selects `always` runs for as long as the system runs. The user
stops it with a change of its service file and a restart of the board.
