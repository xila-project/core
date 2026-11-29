# 0326. Commit LittleFS file attributes with data

- Status: Accepted
- Date: 2026-11-26
- Source: Recorded ([Core #878](https://github.com/xila-project/core/pull/878))
- Crates: `xila-little-fs`
- Review trigger: LittleFS can commit the entry and its final attributes together.

## Context

Separate creation and permission writes could leave a root-owned file after power loss. Setting modification time on open also wrote metadata when the caller wrote no data.

## Decision

Supply final attributes at creation. Use LittleFS's file attribute buffer to commit attributes with file data. Update modification time when data changes.

## Impact on the design priorities

RAM and processor time were not measured. File creation went from three flash commits to two. Opening for writing without a mutation needs no modification-time commit. Committing file data and attributes together avoids a separate default permission record.

## Alternatives that were rejected

Set default attributes and then rewrite the actual owner and mode. This needs a third commit and creates another power-loss window.

## Consequences

LittleFS can still leave an entry without attributes if power fails between the entry and attribute commits. The on-disk attribute format stays compatible.

## References

- [LittleFS attribute handling](../../libraries/little_fs/src/file_system.rs)
- [Power-loss and commit analysis](https://github.com/xila-project/core/issues/870)
