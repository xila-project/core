# 0044. Mount device nodes on a memory file system

- Status: Accepted
- Date: 2026-11-17
- Source: Recorded ([Pull request 640](https://github.com/xila-project/core/pull/640))
- Crates: `virtual_file_system`, `memory_file_system`
- Review trigger: A runtime needs to preserve device node metadata across resets.

## Context

Creating device entries on persistent storage writes flash during boot. A read-only root also cannot create the required device paths. Linux solves the same problem with a RAM file system mounted on `/dev`.

## Decision

Mount a memory file system at `/devices`. Store device nodes and their parent directories there for the current run.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: on an Arduino Nano 33 BLE with LittleFS in internal flash, device nodes on flash accounted for most of the about 184 flash writes and 5 page erases per normal boot measured on 2026-11-17; with `/devices` in RAM, the second and third boots over the same LittleFS device perform zero writes ([pull request 640](https://github.com/xila-project/core/pull/640) tests, 2026-11-17).
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Writing device entries into the root file system would retain stale entries across boots and require a writable root.

## Consequences

The platform mounts the devices on each boot. Device paths disappear when the system stops.

## References

- [Pull request 637](https://github.com/xila-project/core/pull/637)
- [`subsystems/virtual_file_system/README.md`](../../subsystems/virtual_file_system/README.md)
