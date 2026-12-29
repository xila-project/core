# 0085. Reserve a hash for accounts with login disabled

- Status: Accepted
- Date: 2026-11-30
- Source: Recorded ([Core #995](https://github.com/xila-project/core/issues/995), [Core #996](https://github.com/xila-project/core/issues/996))
- Crates: `xila-authentication`, `xila-users`
- Review trigger: A new password hash format or a need to enable and disable login at runtime.

## Context

The clock profile uses a service account to own files and run a task.
Its account record has `!` in the `hash` field. A password hash could
never match that value, but authentication did not check it explicitly.
The seeded administrator has an empty hash and needs first-password setup.

A duplicate user identifier could stop account loading. Authentication
reads files by name, so skipping a duplicate during boot also requires a
check against the registered account.

## Decision

Reserve `!` as the disabled-login hash. Refuse authentication and password
changes for that state. Keep the empty hash for first-password setup.
Record the disabled-login state in the users manager so that elevation
can check the target without reading its account file.

Keep the first account registered for an identifier. Log the duplicate
identifier and continue loading. Require the file name and identifier to
match a registered account before authentication or password changes.
The built-in root identity cannot get credentials from an account file.

## Impact on the design priorities

- RAM: on `riscv32imac-unknown-none-elf`, a registry entry stays at 28 bytes.
  The load future stays at 1904 bytes. The authentication future grows
  from 1872 to 1880 bytes. The first-password and password change futures
  shrink by 8 and 16 bytes. The checks add no allocations.
- Flash memory: release archives for that target grow by 28 bytes of code
  and 39 bytes of read-only data in total for authentication and users.
  The linked cost depends on the firmware.
- Processor time: login and password updates check the name and identifier
  in the registry. A disabled record exits before hashing.
- Security and stability: the disabled state is independent of password
  hashing and empty passwords. A duplicate file cannot give access to
  the account that loaded.
- Maintainability: the account record stays at version 1 and the clock
  image already supplies the reserved value.

## Alternatives that were rejected

A separate field would need a record format change and updates to image
writers. An empty hash would permit first-password setup.

Stopping the load at a duplicate prevents other accounts from loading.
Replacing an account with a later record would change which account owns
the files and permissions associated with its identifier.

## Consequences

A service account still has a user identifier and a home. Trusted startup
configuration can run a task with that identity. Account and group records
remain on disk after a duplicate is reported. An operator must repair the
identifier conflict before the skipped record can load.

## References

- [Accounts without a password](../../libraries/authentication/README.md#accounts-without-a-password)
- 0084. Create the seeded administrator account without a password (superseded by 0340; see the index)
- [Clock profile account](https://github.com/xila-project/platforms/pull/293)
