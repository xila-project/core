# 0317. Keep device nodes in a volatile file system

- Status: Accepted
- Date: 2026-11-17
- Source: Recorded ([Core #637](https://github.com/xila-project/core/pull/637))
- Crates: `xila-memory-file-system`
- Review trigger: Device nodes require persistent metadata or the table does not fit target memory.

## Context

A persistent device tree writes flash to register nodes that the system can
rebuild at boot. The idea followed the in-memory device file system model of
Linux, and the maintainer decided on 2026-11-17 to check on the Arduino Nano 33
BLE that a normal boot writes nothing.

## Decision

Provide a file system for directories and metadata-only device or pipe nodes in RAM. Mount it at `/devices` when the system must avoid persistent writes for those nodes.

## Impact on the design priorities

The node table uses RAM in proportion to its stored entries. The integration test observed zero root block-device writes after mounting the memory file system on `/devices` (Core #637, merged 2026-11-17). Three boots over the same LittleFS device that reset without unmounting wrote nothing on boots two and three, and creating the hierarchy twice wrote nothing on the second pass (Core #640, merged 2026-11-17). Flash code size and processor time were not measured. The mount retains ownership and permission metadata.

## Alternatives that were rejected

Store transient nodes on the persistent root file system. That stores state the system can recreate and writes flash during registration.

## Consequences

The file system supports node metadata and directory operations. It rejects regular file content operations. Device nodes disappear when the system restarts.

## References

- [Memory file system for `/devices`](https://github.com/xila-project/core/pull/637)
- [Memory file system implementation](../../libraries/memory_file_system/src/file_system.rs)
- [Repeated boot write checks](https://github.com/xila-project/core/pull/640)
