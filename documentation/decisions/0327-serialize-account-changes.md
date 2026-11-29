# 0327. Serialize persistent account changes

- Status: Accepted
- Date: 2026-11-27
- Source: Recorded ([Core #896](https://github.com/xila-project/core/pull/896))
- Crates: `xila-authentication`
- Review trigger: Concurrent account changes need more throughput or rollback cannot preserve consistency.

## Context

Account changes update both the persistent record and the users manager.
Concurrent changes can race for a record name or for a password change's
temporary file: a concurrent create and rename can overwrite a moved record
and lose the original credentials, and two password changes on one account share
the temporary file `/system/accounts/.user-<id>.tmp`, so the second rename can
fail although its contents were moved into place (Core #744, 2026-11-26).

## Decision

Use one asynchronous mutex for user and group changes. Create records with exclusive creation. Remove a new record if registration fails. Attempt to restore the old name after a failed manager rename.

## Impact on the design priorities

RAM, flash memory and processor time were not measured. Serial access protects each change across the persistent and in-memory steps. Exclusive creation also prevents truncating an existing record.

## Alternatives that were rejected

Guard only the users manager update or check for an existing name before a normal create. Both leave a window for a conflicting file operation.

## Consequences

Account writes wait for the active change. Error handling includes rollback where possible. A rollback failure can still require recovery.

## References

- [Serialized account changes](https://github.com/xila-project/core/pull/896)
- [Account mutation lock](../../libraries/authentication/src/lib.rs)
- [Account consistency analysis](https://github.com/xila-project/core/issues/744)
