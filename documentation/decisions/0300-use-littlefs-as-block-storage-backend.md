# 0300. Use LittleFS as the block storage backend

- Status: Accepted
- Date: 2024-09-26
- Source: Inferred
- Crates: `xila-little-fs`
- Review trigger: A different file system meets the target memory, recovery and image requirements.

## Context

No recorded decision was found. This record is inferred from the code and the history; it states the probable reasons, not a recorded decision.

The first integration wired LittleFS to Xila's block device through callbacks. The earlier native file system used host file operations.

## Decision

Use LittleFS for block storage and adapt its operations to the Xila file system traits. Keep block access behind callbacks.

## Impact on the design priorities

RAM, flash memory and processor time for the initial choice were not measured. Reusing LittleFS probably reduced the need to design and maintain a persistent storage format.

## Alternatives that were rejected

The sources name no rejected alternative. The earlier native implementation depended on host file operations and could not serve as a raw block storage backend.

## Consequences

Xila must translate file attributes and errors at the file system boundary. The LittleFS implementation depends on the semantics of the block device callbacks.

## References

- [First LittleFS integration](https://github.com/xila-project/core/commit/3dcdd99c28a1159308ac6035f522eabcee39620e)
- [Current LittleFS callbacks](../../libraries/little_fs/src/callbacks.rs)
